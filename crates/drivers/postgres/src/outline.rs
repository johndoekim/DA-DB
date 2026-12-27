//! 스키마 전체의 구조(#174). 테이블이 몇 개든 네 번 묻는다: 관계, 열, 제약, 인덱스.
//!
//! 서버 함수(`pg_get_constraintdef`, `pg_get_viewdef`, `format_type`, `pg_get_expr`)는 `search_path`에서 보이는 이름을
//! 스키마 없이 쓴다. 그대로 두면 `public.users`를 가리키는 외래 키와 `staging.users`를 가리키는 외래 키가 같은 글로 온다.
//! 그래서 `search_path`를 비워 모든 이름에 스키마를 붙이게 한 뒤, 읽는 스키마의 것만 뺀다([`without_home`]).
//!
//! `search_path`는 트랜잭션 안에서만 바꾼다(`SET LOCAL`). 풀러(pgbouncer)가 서버 연결을 다른 세션에 넘겨도 남지 않는다.

use dadb_core::{
    ColumnDetail, ColumnFill, ColumnKey, ColumnMeta, ColumnSource, Nullability, OutlinedColumn,
    OutlinedPart, OutlinedRelation, PartKind, QueryError, RelationInfo, SchemaOutline, SqlDialect,
    TransactionStatus, without_home,
};
use tokio_postgres::types::{ToSql, Type};
use tokio_postgres::{Client, Row};

use crate::cancel::PgCancelHandle;
use crate::catalog::{query, relation_kind, unexpected};
use crate::connection::settled;
use crate::ddl::{code, column_source, get};
use crate::error::query_error;
use crate::ready::ReadyLog;

/// 관계와 뷰의 본문. `$2`가 NULL이면 스키마의 모든 관계다. 파티션은 부모만 읽는다(`catalog::RELATIONS_SQL`과 같다).
const RELATIONS_SQL: &str = "SELECT c.relname::text, c.relkind, \
            pg_catalog.obj_description(c.oid, 'pg_class'), \
            CASE WHEN c.relkind IN ('v', 'm') THEN pg_catalog.pg_get_viewdef(c.oid) END, \
            pg_catalog.concat_ws(', ', \
                CASE c.relpersistence WHEN 'u' THEN 'UNLOGGED' END, \
                CASE WHEN c.relkind = 'p' \
                     THEN 'PARTITION BY ' || pg_catalog.pg_get_partkeydef(c.oid) END, \
                'WITH (' || (SELECT string_agg(option, ', ' ORDER BY option) \
                             FROM unnest(c.reloptions) AS option) || ')') \
     FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND ($2::text IS NULL OR c.relname = $2) \
       AND c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition \
     ORDER BY c.relname";

/// 열. 생성 열(`attgenerated`)은 12부터라 행을 JSON으로 바꿔 읽는다(`catalog::COLUMNS_SQL`과 같다).
const COLUMNS_SQL: &str = "SELECT c.relname::text, a.attname::text, \
            pg_catalog.format_type(a.atttypid, a.atttypmod), a.attnotnull, \
            EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k \
                    WHERE k.conrelid = c.oid AND k.contype = 'p' AND a.attnum = ANY (k.conkey)), \
            a.attidentity, \
            COALESCE(pg_catalog.to_jsonb(a) ->> 'attgenerated', ''), \
            pg_catalog.pg_get_expr(d.adbin, d.adrelid), \
            CASE WHEN a.attcollation <> t.typcollation THEN \
                 CASE WHEN cn.nspname = 'pg_catalog' THEN co.collname::text \
                      ELSE cn.nspname::text || '.' || co.collname::text END END, \
            pg_catalog.col_description(a.attrelid, a.attnum) \
     FROM pg_catalog.pg_attribute a \
     JOIN pg_catalog.pg_class c ON c.oid = a.attrelid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     JOIN pg_catalog.pg_type t ON t.oid = a.atttypid \
     LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
     LEFT JOIN pg_catalog.pg_collation co ON co.oid = a.attcollation \
     LEFT JOIN pg_catalog.pg_namespace cn ON cn.oid = co.collnamespace \
     WHERE n.nspname = $1 AND ($2::text IS NULL OR c.relname = $2) \
       AND c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition \
       AND a.attnum > 0 AND NOT a.attisdropped \
     ORDER BY c.oid, a.attnum";

/// 제약. NOT NULL 제약(`n`, 18+)은 열에 있고 제약 트리거(`t`)는 비교하지 않는다. 부모 제약이 있는 것은 뺀다
/// (`catalog::CONSTRAINTS_SQL`과 같다).
const CONSTRAINTS_SQL: &str = "SELECT c.relname::text, con.conname::text, con.contype, \
            pg_catalog.pg_get_constraintdef(con.oid) \
     FROM pg_catalog.pg_constraint con \
     JOIN pg_catalog.pg_class c ON c.oid = con.conrelid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND ($2::text IS NULL OR c.relname = $2) AND NOT c.relispartition \
       AND con.contype IN ('p', 'u', 'f', 'c', 'x') AND con.conparentid = 0";

/// 제약이 만들지 않은 인덱스. 뒤의 세 칸은 `pg_get_indexdef`의 머리(`CREATE INDEX 이름 ON 스키마.테이블`)를 떼는 데 쓴다.
/// `CONCURRENTLY`가 실패해 쓰이지 않는 인덱스는 `indisvalid`가 거짓이다.
const INDEXES_SQL: &str = "SELECT c.relname::text, ic.relname::text, i.indisunique, i.indisvalid, \
            pg_catalog.pg_get_indexdef(i.indexrelid), pg_catalog.quote_ident(ic.relname), \
            pg_catalog.quote_ident(n.nspname), pg_catalog.quote_ident(c.relname) \
     FROM pg_catalog.pg_index i \
     JOIN pg_catalog.pg_class ic ON ic.oid = i.indexrelid \
     JOIN pg_catalog.pg_class c ON c.oid = i.indrelid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND ($2::text IS NULL OR c.relname = $2) AND NOT c.relispartition \
       AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint con \
                       WHERE con.conrelid = i.indrelid AND con.conindid = i.indexrelid \
                         AND con.contype IN ('p', 'u', 'x'))";

/// 끝내는 문장을 보내 볼 횟수. 늦게 닿은 취소가 `ROLLBACK`을 멈출 수 있다.
const END_TRIES: usize = 3;

pub(crate) async fn schema_outline(
    client: &Client,
    cancel: &PgCancelHandle,
    ready: &ReadyLog,
    schema: &str,
    relation: Option<&str>,
) -> Result<SchemaOutline, QueryError> {
    // 사용자의 트랜잭션 안이면 끝내지 않고 저장점으로 되돌린다.
    let (begin, end) = if ready.server_status() == TransactionStatus::Idle {
        (
            "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY; SET LOCAL search_path = ''",
            "ROLLBACK",
        )
    } else {
        (
            "SAVEPOINT dadb_outline; SET LOCAL search_path = ''",
            "ROLLBACK TO SAVEPOINT dadb_outline; RELEASE SAVEPOINT dadb_outline",
        )
    };
    let run = async |sql: &str| {
        let done = client
            .batch_execute(sql)
            .await
            .map_err(|err| query_error(err, cancel));
        settled(done, ready).await
    };
    let outline = match run(begin).await {
        Ok(()) => read(client, cancel, schema, relation).await,
        Err(err) => Err(err),
    };
    let mut ended = run(end).await;
    for _ in 1..END_TRIES {
        if ended.is_ok() {
            break;
        }
        ended = run(end).await;
    }
    let outline = outline?;
    ended?;
    Ok(outline)
}

async fn read(
    client: &Client,
    cancel: &PgCancelHandle,
    schema: &str,
    relation: Option<&str>,
) -> Result<SchemaOutline, QueryError> {
    let scope: [(&(dyn ToSql + Sync), Type); 2] = [(&schema, Type::TEXT), (&relation, Type::TEXT)];
    let home = |text: &str| -> Box<str> { without_home(text, schema, SqlDialect::Postgres).into() };
    let relations = query(client, cancel, RELATIONS_SQL, &scope)
        .await?
        .iter()
        .map(|row| {
            let mut relation = OutlinedRelation::bare(RelationInfo {
                name: get(row, 0)?,
                kind: relation_kind(get(row, 1)?)?,
            });
            relation.comment = get(row, 2)?;
            relation.definition = get::<Option<&str>>(row, 3)?.map(home);
            // 뷰의 옵션(`security_invoker`, `check_option` 등)은 본문에 없다.
            relation.options = Some(home(get(row, 4)?)).filter(|options| !options.is_empty());
            Ok(relation)
        })
        .collect::<Result<Vec<_>, QueryError>>()?;
    let columns = query(client, cancel, COLUMNS_SQL, &scope)
        .await?
        .iter()
        .map(|row| Ok((get(row, 0)?, column(row, &home)?)))
        .collect::<Result<Vec<_>, QueryError>>()?;
    let constraints = query(client, cancel, CONSTRAINTS_SQL, &scope)
        .await?
        .iter()
        .map(|row| {
            let kind = match code(row, 2)? {
                'p' => PartKind::PrimaryKey,
                'u' => PartKind::Unique,
                'f' => PartKind::ForeignKey,
                'c' => PartKind::Check,
                'x' => PartKind::Exclusion,
                other => return Err(unexpected(format!("contype {other}"))),
            };
            let part = OutlinedPart {
                kind,
                name: Some(get(row, 1)?),
                text: home(get(row, 3)?),
            };
            Ok((get(row, 0)?, part))
        })
        .collect::<Result<Vec<_>, QueryError>>()?;
    let indexes = query(client, cancel, INDEXES_SQL, &scope)
        .await?
        .iter()
        .map(|row| Ok((get(row, 0)?, index(row, &home)?)))
        .collect::<Result<Vec<_>, QueryError>>()?;
    let parts = constraints.into_iter().chain(indexes);
    Ok(SchemaOutline::of(relations, columns, parts))
}

/// [`COLUMNS_SQL`] 한 줄.
fn column(row: &Row, home: &impl Fn(&str) -> Box<str>) -> Result<OutlinedColumn, QueryError> {
    let generated: &str = get(row, 6)?;
    let expression = get::<Option<&str>>(row, 7)?.map(|text| home(text).into_string());
    let source = column_source(
        code(row, 5)?,
        generated.chars().next().unwrap_or('\0'),
        expression,
    );
    Ok(OutlinedColumn {
        detail: ColumnDetail {
            meta: ColumnMeta {
                name: get(row, 1)?,
                type_name: home(get(row, 2)?),
                nullability: if get(row, 3)? {
                    Nullability::NotNull
                } else {
                    Nullability::Nullable
                },
                key: if get(row, 4)? {
                    ColumnKey::Primary
                } else {
                    ColumnKey::Plain
                },
                fill: source
                    .as_ref()
                    .map_or(ColumnFill::Client, ColumnSource::fill),
            },
            source,
            comment: get(row, 9)?,
        },
        collation: get::<Option<&str>>(row, 8)?.map(home),
        extra: None,
    })
}

/// [`INDEXES_SQL`] 한 줄. 정의는 `CREATE INDEX 이름 ON 스키마.테이블 USING btree (…)`에서 이름과 테이블을 뺀 것이다.
fn index(row: &Row, home: &impl Fn(&str) -> Box<str>) -> Result<OutlinedPart, QueryError> {
    let (unique, valid): (bool, bool) = (get(row, 2)?, get(row, 3)?);
    let definition: &str = get(row, 4)?;
    let [name, schema, table]: [&str; 3] = [get(row, 5)?, get(row, 6)?, get(row, 7)?];
    let head = if unique { "UNIQUE INDEX" } else { "INDEX" };
    let body = index_body(definition, head, name, schema, table);
    let mut text = format!("{head} {}", home(body));
    if !valid {
        text.push_str(" INVALID");
    }
    Ok(OutlinedPart {
        kind: PartKind::Index,
        name: Some(get(row, 1)?),
        text: text.into(),
    })
}

/// 정의에서 머리를 뗀 글(`USING btree (a)`). 머리가 생각과 다르면 정의를 그대로 준다.
fn index_body<'a>(
    definition: &'a str,
    head: &str,
    name: &str,
    schema: &str,
    table: &str,
) -> &'a str {
    let after = |text: &'a str, part: &str| text.strip_prefix(part)?.strip_prefix(' ');
    after(definition, "CREATE")
        .and_then(|rest| after(rest, head))
        .and_then(|rest| after(rest, name))
        .and_then(|rest| after(rest, "ON"))
        // 파티션 테이블의 부모에만 건 인덱스는 `ON ONLY`다.
        .map(|rest| after(rest, "ONLY").unwrap_or(rest))
        .and_then(|rest| after(rest, &format!("{schema}.{table}")))
        .unwrap_or(definition)
}

#[cfg(test)]
mod tests {
    use super::index_body;

    #[test]
    fn index_head_is_cut() {
        let cut = |definition, head| index_body(definition, head, "\"By Name\"", "s", "\"T\"");
        assert_eq!(
            cut(
                "CREATE INDEX \"By Name\" ON s.\"T\" USING btree (a) WHERE (b > 0)",
                "INDEX"
            ),
            "USING btree (a) WHERE (b > 0)"
        );
        assert_eq!(
            cut(
                "CREATE UNIQUE INDEX \"By Name\" ON ONLY s.\"T\" USING btree (a)",
                "UNIQUE INDEX"
            ),
            "USING btree (a)"
        );
        // 모르는 모양이면 그대로 견준다.
        let other = "CREATE INDEX other ON s.t USING btree (a)";
        assert_eq!(cut(other, "INDEX"), other);
    }
}
