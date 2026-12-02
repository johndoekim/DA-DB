//! 스키마 트리 조회. 모두 `information_schema`를 읽는다.
//!
//! MySQL 서버에는 PostgreSQL 시스템 카탈로그처럼 권한과 상관없이 읽을 곳이 없어, 권한이 있는 객체만 보인다. MariaDB 서버는
//! 테이블 파일을 열어야 하는 열(`TABLE_ROWS` 등)을 고르면 느려지므로 이름과 종류만 읽는다.
//!
//! 이름은 SQL 문자열에 16진 리터럴로 넣는다(`CONVERT(X'…' USING utf8mb4) COLLATE utf8mb4_bin`). 서버의
//! `sql_mode`(백슬래시 이스케이프 여부)와 상관없이 같은 이름이고, 바이트로 비교해 대소문자만 다른 이름(리눅스
//! 서버의 테이블)을 가른다.

use std::fmt::Write as _;

use dadb_core::{
    ChunkLimit, ColumnKey, ColumnMeta, Connection, Execution, Nullability, QueryError,
    RelationInfo, RelationKind, SchemaInfo, Value,
};

use crate::connection::MySqlConnection;
use crate::error::unexpected;

/// 트리에 보이지 않는 시스템 DB.
const SCHEMAS_SQL: &str = "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA \
     WHERE SCHEMA_NAME NOT IN ('mysql', 'information_schema', 'performance_schema', 'sys') \
     ORDER BY SCHEMA_NAME";

const SEARCH_PATH_SQL: &str = "SELECT DATABASE()";

const ROWS: ChunkLimit = ChunkLimit {
    rows: 1_000,
    bytes: 4 * 1024 * 1024,
};

/// 이름을 SQL에 넣을 리터럴.
fn name_literal(name: &str) -> String {
    let mut hex = String::with_capacity(name.len() * 2);
    for byte in name.bytes() {
        let _ = write!(hex, "{byte:02X}");
    }
    format!("CONVERT(X'{hex}' USING utf8mb4) COLLATE utf8mb4_bin")
}

fn relations_sql(schema: &str) -> String {
    format!(
        "SELECT TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES \
         WHERE TABLE_SCHEMA = {} ORDER BY TABLE_NAME",
        name_literal(schema)
    )
}

fn columns_sql(schema: &str, relation: &str) -> String {
    format!(
        "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_KEY FROM information_schema.COLUMNS \
         WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {} ORDER BY ORDINAL_POSITION",
        name_literal(schema),
        name_literal(relation)
    )
}

/// 결과의 모든 행을 글자로 받는다. NULL은 `None`이다.
async fn text_rows(
    conn: &mut MySqlConnection,
    sql: &str,
) -> Result<Vec<Vec<Option<Box<str>>>>, QueryError> {
    let Execution::Rows(mut stream) = conn.execute(sql).await? else {
        return Err(unexpected("조회가 열 있는 결과를 내지 않았다"));
    };
    let mut rows = Vec::new();
    while let Some(chunk) = stream.next_chunk(ROWS).await? {
        for index in 0..chunk.row_count() {
            let row = chunk.row(index).unwrap_or_default();
            rows.push(row.iter().map(text_of).collect());
        }
    }
    Ok(rows)
}

fn text_of(value: &Value) -> Option<Box<str>> {
    match value {
        Value::Null => None,
        Value::Text(text) => Some(text.clone()),
        Value::Bytes(bytes) => Some(String::from_utf8_lossy(bytes).into()),
        Value::Int(number) => Some(number.to_string().into()),
        other => Some(format!("{other:?}").into()),
    }
}

fn cell(row: &[Option<Box<str>>], index: usize) -> Option<&str> {
    row.get(index).and_then(Option::as_deref)
}

pub(crate) async fn schemas(conn: &mut MySqlConnection) -> Result<Vec<SchemaInfo>, QueryError> {
    Ok(text_rows(conn, SCHEMAS_SQL)
        .await?
        .iter()
        .filter_map(|row| cell(row, 0))
        .map(|name| SchemaInfo { name: name.into() })
        .collect())
}

/// 관계 종류. MariaDB 시퀀스는 트리에 넣지 않는다(PostgreSQL에서도 시퀀스 노드는 없다).
fn relation_kind(table_type: &str) -> Option<RelationKind> {
    match table_type {
        "VIEW" | "SYSTEM VIEW" => Some(RelationKind::View),
        "SEQUENCE" => None,
        _ => Some(RelationKind::Table),
    }
}

pub(crate) async fn relations(
    conn: &mut MySqlConnection,
    schema: &str,
) -> Result<Vec<RelationInfo>, QueryError> {
    Ok(text_rows(conn, &relations_sql(schema))
        .await?
        .iter()
        .filter_map(|row| {
            let name = cell(row, 0)?;
            let kind = relation_kind(cell(row, 1).unwrap_or_default())?;
            Some(RelationInfo {
                name: name.into(),
                kind,
            })
        })
        .collect())
}

pub(crate) async fn columns(
    conn: &mut MySqlConnection,
    schema: &str,
    relation: &str,
) -> Result<Vec<ColumnMeta>, QueryError> {
    Ok(text_rows(conn, &columns_sql(schema, relation))
        .await?
        .iter()
        .filter_map(|row| {
            Some(ColumnMeta {
                name: cell(row, 0)?.into(),
                type_name: cell(row, 1).unwrap_or_default().into(),
                nullability: if cell(row, 2) == Some("NO") {
                    Nullability::NotNull
                } else {
                    Nullability::Nullable
                },
                key: if cell(row, 3) == Some("PRI") {
                    ColumnKey::Primary
                } else {
                    ColumnKey::Plain
                },
            })
        })
        .collect())
}

/// 스키마 없이 쓴 이름을 찾는 곳: 지금 DB(`DATABASE()`). 고른 DB가 없으면 빈 목록이다.
pub(crate) async fn search_path(conn: &mut MySqlConnection) -> Result<Vec<SchemaInfo>, QueryError> {
    Ok(text_rows(conn, SEARCH_PATH_SQL)
        .await?
        .iter()
        .filter_map(|row| cell(row, 0))
        .map(|name| SchemaInfo { name: name.into() })
        .collect())
}

#[cfg(test)]
mod tests {
    use dadb_core::RelationKind;

    use super::{name_literal, relation_kind};

    #[test]
    fn names_are_hex_literals() {
        assert_eq!(
            name_literal("a'b\\"),
            "CONVERT(X'6127625C' USING utf8mb4) COLLATE utf8mb4_bin"
        );
        assert_eq!(
            name_literal("한"),
            "CONVERT(X'ED959C' USING utf8mb4) COLLATE utf8mb4_bin"
        );
    }

    #[test]
    fn table_types_map_to_kinds() {
        assert_eq!(relation_kind("BASE TABLE"), Some(RelationKind::Table));
        assert_eq!(relation_kind("SYSTEM VERSIONED"), Some(RelationKind::Table));
        assert_eq!(relation_kind("VIEW"), Some(RelationKind::View));
        assert_eq!(relation_kind("SYSTEM VIEW"), Some(RelationKind::View));
        assert_eq!(relation_kind("SEQUENCE"), None);
    }
}
