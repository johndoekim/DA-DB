//! 스키마 트리가 쓰는 카탈로그 조회. 시스템 카탈로그(`pg_namespace`, `pg_class`, `pg_attribute`,
//! `pg_index`)를 직접 읽는다.
//!
//! `information_schema`는 쓰지 않는다. 권한이 있는 객체만 보여 주고, 뷰가 무거워 큰 카탈로그에서 느리고,
//! 구체화 뷰가 없다. 이름은 SQL에 붙이지 않고 매개변수로 넘긴다.

use dadb_core::{
    BoxError, ColumnKey, ColumnMeta, Nullability, QueryError, RelationInfo, RelationKind,
    SchemaInfo,
};
use tokio_postgres::Client;
use tokio_postgres::types::ToSql;

use crate::cancel::PgCancelHandle;
use crate::error::query_error;

/// 스키마 목록. 시스템 스키마와 세션마다 생기는 임시 스키마를 뺀다. `name` 타입은 C 정렬이라 바이트
/// 순서다.
const SCHEMAS_SQL: &str = "SELECT nspname::text FROM pg_catalog.pg_namespace \
     WHERE nspname NOT IN ('pg_catalog', 'information_schema', 'pg_toast') \
       AND nspname !~ '^pg_temp_' AND nspname !~ '^pg_toast_temp_' \
     ORDER BY nspname";

/// 스키마 안의 관계. 파티션(`relispartition`, PostgreSQL 10+)은 부모만 보인다.
const RELATIONS_SQL: &str = "SELECT c.relname::text, c.relkind \
     FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition \
     ORDER BY c.relname";

/// 관계의 열. 정의 순서이고, 지운 열과 시스템 열(`attnum <= 0`)은 뺀다. 타입은 psql `\d`와 같은 표기다.
const COLUMNS_SQL: &str = "SELECT a.attname::text, pg_catalog.format_type(a.atttypid, a.atttypmod), \
            a.attnotnull, \
            EXISTS (SELECT 1 FROM pg_catalog.pg_index i \
                    WHERE i.indrelid = c.oid AND i.indisprimary AND a.attnum = ANY (i.indkey)) \
     FROM pg_catalog.pg_attribute a \
     JOIN pg_catalog.pg_class c ON c.oid = a.attrelid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND c.relname = $2 AND a.attnum > 0 AND NOT a.attisdropped \
     ORDER BY a.attnum";

pub(crate) async fn schemas(
    client: &Client,
    cancel: &PgCancelHandle,
) -> Result<Vec<SchemaInfo>, QueryError> {
    let rows = query(client, cancel, SCHEMAS_SQL, &[]).await?;
    rows.iter()
        .map(|row| {
            Ok(SchemaInfo {
                name: row.try_get::<_, String>(0).map_err(unexpected)?.into(),
            })
        })
        .collect()
}

/// 서버가 이름을 찾는 스키마. `current_schemas(false)`는 `$user`를 풀고 없는 스키마와 암묵적 `pg_catalog`를
/// 뺀다. 배열 순서가 찾는 순서라 `WITH ORDINALITY`로 순서를 지킨다.
const SEARCH_PATH_SQL: &str = "SELECT s::text \
     FROM unnest(pg_catalog.current_schemas(false)) WITH ORDINALITY AS t(s, n) \
     ORDER BY n";

pub(crate) async fn search_path(
    client: &Client,
    cancel: &PgCancelHandle,
) -> Result<Vec<SchemaInfo>, QueryError> {
    let rows = query(client, cancel, SEARCH_PATH_SQL, &[]).await?;
    rows.iter()
        .map(|row| {
            Ok(SchemaInfo {
                name: row.try_get::<_, String>(0).map_err(unexpected)?.into(),
            })
        })
        .collect()
}

pub(crate) async fn relations(
    client: &Client,
    cancel: &PgCancelHandle,
    schema: &str,
) -> Result<Vec<RelationInfo>, QueryError> {
    let rows = query(client, cancel, RELATIONS_SQL, &[&schema]).await?;
    rows.iter()
        .map(|row| {
            let name: String = row.try_get(0).map_err(unexpected)?;
            let kind: i8 = row.try_get(1).map_err(unexpected)?;
            Ok(RelationInfo {
                name: name.into(),
                kind: relation_kind(kind)?,
            })
        })
        .collect()
}

pub(crate) async fn columns(
    client: &Client,
    cancel: &PgCancelHandle,
    schema: &str,
    relation: &str,
) -> Result<Vec<ColumnMeta>, QueryError> {
    let rows = query(client, cancel, COLUMNS_SQL, &[&schema, &relation]).await?;
    rows.iter()
        .map(|row| {
            let name: String = row.try_get(0).map_err(unexpected)?;
            let type_name: String = row.try_get(1).map_err(unexpected)?;
            let not_null: bool = row.try_get(2).map_err(unexpected)?;
            let primary: bool = row.try_get(3).map_err(unexpected)?;
            Ok(ColumnMeta {
                name: name.into(),
                type_name: type_name.into(),
                nullability: if not_null {
                    Nullability::NotNull
                } else {
                    Nullability::Nullable
                },
                key: if primary {
                    ColumnKey::Primary
                } else {
                    ColumnKey::Plain
                },
            })
        })
        .collect()
}

async fn query(
    client: &Client,
    cancel: &PgCancelHandle,
    sql: &str,
    params: &[&(dyn ToSql + Sync)],
) -> Result<Vec<tokio_postgres::Row>, QueryError> {
    client
        .query(sql, params)
        .await
        .map_err(|err| query_error(err, cancel.was_requested()))
}

/// `pg_class.relkind`(`"char"`)를 관계 종류로 바꾼다.
fn relation_kind(kind: i8) -> Result<RelationKind, QueryError> {
    match u8::try_from(kind).map(char::from) {
        Ok('r') => Ok(RelationKind::Table),
        Ok('p') => Ok(RelationKind::PartitionedTable),
        Ok('v') => Ok(RelationKind::View),
        Ok('m') => Ok(RelationKind::MaterializedView),
        Ok('f') => Ok(RelationKind::ForeignTable),
        _ => Err(unexpected(format!("모르는 관계 종류(relkind): {kind}"))),
    }
}

fn unexpected(err: impl Into<BoxError>) -> QueryError {
    QueryError::Unexpected(err.into())
}

#[cfg(test)]
mod tests {
    use dadb_core::{QueryError, RelationKind};

    use super::relation_kind;

    #[test]
    fn relation_kinds_map_from_relkind() {
        let cases = [
            (b'r', RelationKind::Table),
            (b'p', RelationKind::PartitionedTable),
            (b'v', RelationKind::View),
            (b'm', RelationKind::MaterializedView),
            (b'f', RelationKind::ForeignTable),
        ];
        for (code, kind) in cases {
            assert_eq!(relation_kind(i8::try_from(code).unwrap()).unwrap(), kind);
        }
        assert!(matches!(
            relation_kind(i8::try_from(b'S').unwrap()),
            Err(QueryError::Unexpected(_))
        ));
    }
}
