//! DDL 글과 관계 정보(#69). 시스템 카탈로그와 서버의 `pg_get_*def` 함수로 만든다.
//!
//! 테이블 DDL은 서버에 함수가 없어 카탈로그로 짓는다(#69 수행계획서 3.2절).
//! - 넣는 것: 열(타입, 기본과 다른 정렬, identity, 생성 열, 기본값, NOT NULL), 테이블 제약, 상속, 파티션 키와
//!   파티션(하위 파티션까지), 접근 방법, 저장 옵션, 외부 서버와 옵션, 제약이 만들지 않은 인덱스, 트리거, 주석
//! - 넣지 않는 것: 소유자, 권한, 행 보안 정책, 규칙, 확장 통계, 발행, 테이블스페이스, 파티션에만 있는
//!   인덱스·제약·트리거, `serial` 열의 시퀀스(시퀀스 DDL로 본다)
//!
//! 서버 함수(`pg_get_constraintdef`, `pg_get_viewdef`, `format_type`, `pg_get_expr`)는 연결의 `search_path`에서
//! 보이는 이름을 스키마 없이 쓴다(psql `\d+`와 같다). 드라이버가 짓는 이름(테이블, 인덱스, 시퀀스 등)은 늘
//! 스키마를 붙인다. 문장은 `;`로 끝내고 문장 사이에 빈 줄 하나를 둔다.
//!
//! 조회는 `catalog.rs`처럼 이름 없는 문장(`query_typed`)이다(pgbouncer, #68).

use std::borrow::Cow;

use dadb_core::{
    ColumnDetail, ColumnFill, ColumnKey, ColumnMeta, ColumnShape, ColumnSource, Ddl, DdlGap,
    DdlTarget, IdentityKind, Nullability, ObjectGroup, ObjectScope, QueryError, RelationDetails,
    RelationSizes, SqlDialect, TableShape, qualified_name, quote_identifier,
};
use tokio_postgres::types::{FromSql, ToSql, Type};
use tokio_postgres::{Client, Row};

use crate::cancel::PgCancelHandle;
use crate::catalog::{query, unexpected};

const DIALECT: SqlDialect = SqlDialect::Postgres;

/// 관계 하나. 상속 부모는 `inhseqno` 순이고, 파티션이면 부모가 하나다.
const RELATION_SQL: &str = "SELECT c.oid, c.relkind, c.relpersistence = 'u', \
        COALESCE(c.reloptions, '{}'::text[]), am.amname::text, \
        CASE WHEN c.relkind = 'p' THEN pg_catalog.pg_get_partkeydef(c.oid) END, \
        CASE WHEN c.relkind IN ('v', 'm') THEN pg_catalog.pg_get_viewdef(c.oid, true) END, \
        c.relispopulated, \
        ARRAY(SELECT pn.nspname::text FROM pg_catalog.pg_inherits i \
              JOIN pg_catalog.pg_class pc ON pc.oid = i.inhparent \
              JOIN pg_catalog.pg_namespace pn ON pn.oid = pc.relnamespace \
              WHERE i.inhrelid = c.oid ORDER BY i.inhseqno), \
        ARRAY(SELECT pc.relname::text FROM pg_catalog.pg_inherits i \
              JOIN pg_catalog.pg_class pc ON pc.oid = i.inhparent \
              WHERE i.inhrelid = c.oid ORDER BY i.inhseqno), \
        CASE WHEN c.relispartition THEN pg_catalog.pg_get_expr(c.relpartbound, c.oid) END, \
        fs.srvname::text, COALESCE(ft.ftoptions, '{}'::text[]), \
        pg_catalog.obj_description(c.oid, 'pg_class') \
     FROM pg_catalog.pg_class c \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     LEFT JOIN pg_catalog.pg_am am ON am.oid = c.relam \
     LEFT JOIN pg_catalog.pg_foreign_table ft ON ft.ftrelid = c.oid \
     LEFT JOIN pg_catalog.pg_foreign_server fs ON fs.oid = ft.ftserver \
     WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r', 'p', 'v', 'm', 'f')";

/// 관계의 열(DDL과 관계 정보). 정의 순서이고, 지운 열과 시스템 열은 뺀다. 앞 넷은 트리의 열 조회
/// (`catalog.rs`)와 같다. 정렬은 타입의 기본과 다를 때만 온다. identity 열이면 그 시퀀스(`pg_depend`의 `i`)의 이름과
/// 값이 오고, 이름이 서버가 지었을 기본 이름(`테이블_열_seq`)인지도 온다.
const COLUMNS_SQL: &str = "SELECT a.attname::text, pg_catalog.format_type(a.atttypid, a.atttypmod), \
        a.attnotnull, \
        EXISTS (SELECT 1 FROM pg_catalog.pg_index i \
                WHERE i.indrelid = a.attrelid AND i.indisprimary AND a.attnum = ANY (i.indkey)), \
        a.attidentity, a.attgenerated, pg_catalog.pg_get_expr(d.adbin, d.adrelid, true), \
        CASE WHEN a.attcollation <> t.typcollation THEN cn.nspname::text END, \
        CASE WHEN a.attcollation <> t.typcollation THEN co.collname::text END, \
        a.attislocal, COALESCE(a.attfdwoptions, '{}'::text[]), \
        pg_catalog.col_description(a.attrelid, a.attnum), \
        seq.default_name, seq.schema, seq.name, seq.type_name, seq.seqstart, seq.seqincrement, \
        seq.seqmin, seq.seqmax, seq.seqcache, seq.seqcycle \
     FROM pg_catalog.pg_attribute a \
     JOIN pg_catalog.pg_type t ON t.oid = a.atttypid \
     LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
     LEFT JOIN pg_catalog.pg_collation co ON co.oid = a.attcollation \
     LEFT JOIN pg_catalog.pg_namespace cn ON cn.oid = co.collnamespace \
     LEFT JOIN LATERAL (SELECT sc.relnamespace = tc.relnamespace \
                AND sc.relname::text = tc.relname::text || '_' || a.attname::text || '_seq' AS default_name, \
              sn.nspname::text AS schema, sc.relname::text AS name, \
              pg_catalog.format_type(s.seqtypid, NULL) AS type_name, s.seqstart, s.seqincrement, \
              s.seqmin, s.seqmax, s.seqcache, s.seqcycle \
         FROM pg_catalog.pg_depend sd \
         JOIN pg_catalog.pg_sequence s ON s.seqrelid = sd.objid \
         JOIN pg_catalog.pg_class sc ON sc.oid = s.seqrelid \
         JOIN pg_catalog.pg_namespace sn ON sn.oid = sc.relnamespace \
         JOIN pg_catalog.pg_class tc ON tc.oid = a.attrelid \
        WHERE a.attidentity IN ('a', 'd') \
          AND sd.classid = 'pg_catalog.pg_class'::pg_catalog.regclass AND sd.objsubid = 0 \
          AND sd.refclassid = 'pg_catalog.pg_class'::pg_catalog.regclass \
          AND sd.refobjid = a.attrelid AND sd.refobjsubid = a.attnum AND sd.deptype = 'i' \
        LIMIT 1) seq ON true \
     WHERE a.attrelid = $1 AND a.attnum > 0 AND NOT a.attisdropped \
     ORDER BY a.attnum";

/// 테이블 DDL에 넣을 제약. NOT NULL 제약(`n`, 18+)은 열에, 제약 트리거(`t`)는 트리거에 있다. 물려받은
/// 제약(`conislocal` 거짓)과 부모 제약에 딸린 제약(`conparentid`)은 부모의 DDL에 있다.
const CONSTRAINTS_SQL: &str = "SELECT con.conname::text, con.contype, \
        pg_catalog.pg_get_constraintdef(con.oid, true), con.convalidated, \
        pg_catalog.obj_description(con.oid, 'pg_constraint') \
     FROM pg_catalog.pg_constraint con \
     WHERE con.conrelid = $1 AND con.contype IN ('p', 'u', 'f', 'c', 'x') \
       AND con.conparentid = 0 AND con.conislocal \
     ORDER BY con.conname";

/// 파티션 트리(`pg_partition_tree`, 12+)의 파티션. 부모가 먼저 오게 깊이 순이다. 파티션마다 저장 방식(UNLOGGED,
/// 저장 옵션, 접근 방법)이 부모와 다를 수 있다.
const PARTITIONS_SQL: &str = "SELECT n.nspname::text, c.relname::text, c.relkind, \
        pg_catalog.pg_get_expr(c.relpartbound, c.oid), \
        CASE WHEN c.relkind = 'p' THEN pg_catalog.pg_get_partkeydef(c.oid) END, \
        pn.nspname::text, pc.relname::text, \
        fs.srvname::text, COALESCE(ft.ftoptions, '{}'::text[]), \
        c.relpersistence = 'u', COALESCE(c.reloptions, '{}'::text[]), am.amname::text \
     FROM pg_catalog.pg_partition_tree($1::pg_catalog.regclass) t \
     JOIN pg_catalog.pg_class c ON c.oid = t.relid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     JOIN pg_catalog.pg_class pc ON pc.oid = t.parentrelid \
     JOIN pg_catalog.pg_namespace pn ON pn.oid = pc.relnamespace \
     LEFT JOIN pg_catalog.pg_am am ON am.oid = c.relam \
     LEFT JOIN pg_catalog.pg_foreign_table ft ON ft.ftrelid = c.oid \
     LEFT JOIN pg_catalog.pg_foreign_server fs ON fs.oid = ft.ftserver \
     WHERE t.level > 0 \
     ORDER BY t.level, n.nspname, c.relname";

/// 관계의 인덱스 가운데 제약(기본 키, 고유, 배제)이 만들지 않았고 부모 인덱스에 딸리지 않은 것.
const INDEXES_SQL: &str = "SELECT ic.relname::text, pg_catalog.pg_get_indexdef(i.indexrelid), \
        pg_catalog.obj_description(i.indexrelid, 'pg_class') \
     FROM pg_catalog.pg_index i \
     JOIN pg_catalog.pg_class ic ON ic.oid = i.indexrelid \
     WHERE i.indrelid = $1 AND NOT ic.relispartition \
       AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint con \
                       WHERE con.conrelid = i.indrelid AND con.conindid = i.indexrelid \
                         AND con.contype IN ('p', 'u', 'x')) \
     ORDER BY ic.relname";

/// 관계의 트리거. 내부 트리거와 부모 트리거에 딸린 트리거(`tgparentid`, 13+)는 뺀다. `pg_get_triggerdef`는 예쁘게
/// 쓰기를 끄면 테이블에 늘 스키마를 붙인다.
const TRIGGERS_SQL: &str = "SELECT t.tgname::text, pg_catalog.pg_get_triggerdef(t.oid), \
        pg_catalog.obj_description(t.oid, 'pg_trigger') \
     FROM pg_catalog.pg_trigger t \
     WHERE t.tgrelid = $1 AND NOT t.tgisinternal AND t.tgparentid = 0 \
     ORDER BY t.tgname";

/// 함수나 프로시저(`$3`) 하나. 인자 표기(`$4`)가 없으면 같은 이름의 첫 함수다. 집계 함수는
/// `pg_get_functiondef`가 받지 않는다.
const ROUTINE_SQL: &str = "SELECT CASE WHEN p.prokind <> 'a' \
             THEN pg_catalog.pg_get_functiondef(p.oid) END, \
        pg_catalog.pg_get_function_identity_arguments(p.oid), \
        pg_catalog.obj_description(p.oid, 'pg_proc') \
     FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace \
     WHERE n.nspname = $1 AND p.proname = $2 AND (p.prokind = 'p') = $3 \
       AND ($4::text IS NULL OR pg_catalog.pg_get_function_identity_arguments(p.oid) = $4) \
     ORDER BY pg_catalog.pg_get_function_identity_arguments(p.oid) COLLATE \"C\" \
     LIMIT 1";

/// 시퀀스 하나와 그 시퀀스를 가진 열(`OWNED BY`는 `a`, identity는 `i`).
const SEQUENCE_SQL: &str = "SELECT pg_catalog.format_type(s.seqtypid, NULL), s.seqstart, \
        s.seqincrement, s.seqmin, s.seqmax, s.seqcache, s.seqcycle, c.relpersistence = 'u', \
        d.deptype, dn.nspname::text, dc.relname::text, da.attname::text, \
        pg_catalog.obj_description(c.oid, 'pg_class') \
     FROM pg_catalog.pg_class c \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     JOIN pg_catalog.pg_sequence s ON s.seqrelid = c.oid \
     LEFT JOIN pg_catalog.pg_depend d \
       ON d.classid = 'pg_catalog.pg_class'::pg_catalog.regclass AND d.objid = c.oid \
      AND d.objsubid = 0 AND d.refclassid = 'pg_catalog.pg_class'::pg_catalog.regclass \
      AND d.refobjsubid > 0 AND d.deptype IN ('a', 'i') \
     LEFT JOIN pg_catalog.pg_class dc ON dc.oid = d.refobjid \
     LEFT JOIN pg_catalog.pg_namespace dn ON dn.oid = dc.relnamespace \
     LEFT JOIN pg_catalog.pg_attribute da ON da.attrelid = d.refobjid AND da.attnum = d.refobjsubid \
     WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind = 'S'";

/// 관계(`$1`, `$2`)의 인덱스(`$3`) 하나. 제약이 만든 인덱스면 그 제약도 온다.
const INDEX_SQL: &str = "SELECT pg_catalog.pg_get_indexdef(i.indexrelid), con.conname::text, \
        CASE WHEN con.oid IS NOT NULL THEN pg_catalog.pg_get_constraintdef(con.oid, true) END, \
        pg_catalog.obj_description(i.indexrelid, 'pg_class') \
     FROM pg_catalog.pg_index i \
     JOIN pg_catalog.pg_class ic ON ic.oid = i.indexrelid \
     JOIN pg_catalog.pg_class c ON c.oid = i.indrelid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     LEFT JOIN pg_catalog.pg_constraint con \
       ON con.conrelid = i.indrelid AND con.conindid = i.indexrelid \
      AND con.contype IN ('p', 'u', 'x') \
     WHERE n.nspname = $1 AND c.relname = $2 AND ic.relname = $3";

/// 관계(`$1`, `$2`)의 제약(`$3`) 하나. 제약 트리거는 트리거로 본다.
const CONSTRAINT_SQL: &str = "SELECT pg_catalog.pg_get_constraintdef(con.oid, true), \
        pg_catalog.obj_description(con.oid, 'pg_constraint') \
     FROM pg_catalog.pg_constraint con \
     JOIN pg_catalog.pg_class c ON c.oid = con.conrelid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND c.relname = $2 AND con.conname = $3 AND con.contype <> 't'";

/// 관계(`$1`, `$2`)의 트리거(`$3`) 하나.
const TRIGGER_SQL: &str = "SELECT pg_catalog.pg_get_triggerdef(t.oid), \
        pg_catalog.obj_description(t.oid, 'pg_trigger') \
     FROM pg_catalog.pg_trigger t \
     JOIN pg_catalog.pg_class c ON c.oid = t.tgrelid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND c.relname = $2 AND t.tgname = $3 AND NOT t.tgisinternal";

/// 관계 정보. 행 수 어림(`reltuples`)은 `VACUUM`·`ANALYZE` 전이면 음수다(14+). 파티션 테이블은 행과 페이지가
/// 없어 파티션 트리의 합을 쓴다.
const DETAILS_SQL: &str = "SELECT c.oid, c.relkind, c.reltuples::float8, \
        CASE WHEN c.relkind IN ('r', 'm') THEN pg_catalog.pg_table_size(c.oid) END, \
        CASE WHEN c.relkind IN ('r', 'm') THEN pg_catalog.pg_indexes_size(c.oid) END, \
        CASE WHEN c.relkind IN ('r', 'm') THEN pg_catalog.pg_total_relation_size(c.oid) END, \
        tree.tuples, tree.table_size, tree.index_size, tree.total_size, \
        am.amname::text, pg_catalog.obj_description(c.oid, 'pg_class') \
     FROM pg_catalog.pg_class c \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     LEFT JOIN pg_catalog.pg_am am ON am.oid = c.relam \
     CROSS JOIN LATERAL ( \
         SELECT sum(p.reltuples::float8) FILTER (WHERE t.isleaf AND p.reltuples >= 0) AS tuples, \
                sum(pg_catalog.pg_table_size(t.relid))::bigint AS table_size, \
                sum(pg_catalog.pg_indexes_size(t.relid))::bigint AS index_size, \
                sum(pg_catalog.pg_total_relation_size(t.relid))::bigint AS total_size \
         FROM pg_catalog.pg_partition_tree(c.oid) t \
         JOIN pg_catalog.pg_class p ON p.oid = t.relid \
         WHERE c.relkind = 'p') tree \
     WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r', 'p', 'v', 'm', 'f')";

/// 고칠 테이블(#172). 외부 테이블은 문장이 달라 뺀다.
const TABLE_SQL: &str = "SELECT c.oid, pg_catalog.obj_description(c.oid, 'pg_class') \
     FROM pg_catalog.pg_class c \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r', 'p')";

pub(crate) async fn ddl(
    client: &Client,
    cancel: &PgCancelHandle,
    target: DdlTarget<'_>,
) -> Result<Ddl, QueryError> {
    match target {
        DdlTarget::Relation { schema, name, .. } => {
            relation_ddl(client, cancel, schema, name).await
        }
        DdlTarget::Object {
            scope: ObjectScope::Schema(schema),
            group,
            name,
            arguments,
        } => match group {
            ObjectGroup::Functions | ObjectGroup::Procedures => {
                let procedure = group == ObjectGroup::Procedures;
                routine_ddl(client, cancel, schema, name, arguments, procedure).await
            }
            ObjectGroup::Sequences => sequence_ddl(client, cancel, schema, name).await,
            // 스키마에는 없는 묶음이다.
            ObjectGroup::Constraints | ObjectGroup::Indexes | ObjectGroup::Triggers => {
                Ok(Ddl::Missing)
            }
        },
        DdlTarget::Object {
            scope: ObjectScope::Relation { schema, relation },
            group,
            name,
            ..
        } => {
            let place = Place {
                schema,
                relation,
                name,
            };
            match group {
                ObjectGroup::Indexes => index_ddl(client, cancel, place).await,
                ObjectGroup::Constraints => constraint_ddl(client, cancel, place).await,
                ObjectGroup::Triggers => trigger_ddl(client, cancel, place).await,
                // 관계에는 없는 묶음이다.
                ObjectGroup::Functions | ObjectGroup::Procedures | ObjectGroup::Sequences => {
                    Ok(Ddl::Missing)
                }
            }
        }
    }
}

pub(crate) async fn relation_details(
    client: &Client,
    cancel: &PgCancelHandle,
    schema: &str,
    relation: &str,
) -> Result<Option<RelationDetails>, QueryError> {
    let rows = query(
        client,
        cancel,
        DETAILS_SQL,
        &[(&schema, Type::TEXT), (&relation, Type::TEXT)],
    )
    .await?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let oid: u32 = get(row, 0)?;
    let kind = code(row, 1)?;
    let own_tuples: f64 = get(row, 2)?;
    let estimated_rows = match kind {
        'p' => get::<Option<f64>>(row, 6)?.map(estimate),
        'r' | 'm' | 'f' if own_tuples >= 0.0 => Some(estimate(own_tuples)),
        _ => None,
    };
    let sizes = match kind {
        'r' | 'm' => sizes(row, 3)?,
        'p' => sizes(row, 7)?,
        _ => None,
    };
    let columns = columns(client, cancel, oid)
        .await?
        .into_iter()
        .map(column_detail)
        .collect();
    Ok(Some(RelationDetails {
        columns,
        estimated_rows,
        sizes,
        storage: get::<Option<String>>(row, 10)?.map(String::into_boxed_str),
        comment: get::<Option<String>>(row, 11)?.map(String::into_boxed_str),
    }))
}

/// 고칠 테이블의 구조(#172).
pub(crate) async fn table_shape(
    client: &Client,
    cancel: &PgCancelHandle,
    schema: &str,
    table: &str,
) -> Result<Option<TableShape>, QueryError> {
    let rows = query(
        client,
        cancel,
        TABLE_SQL,
        &[(&schema, Type::TEXT), (&table, Type::TEXT)],
    )
    .await?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let columns = columns(client, cancel, get(row, 0)?).await?;
    Ok(Some(TableShape {
        comment: get::<Option<String>>(row, 1)?.map(String::into_boxed_str),
        columns: columns.into_iter().map(column_shape).collect(),
    }))
}

fn column_shape(column: ColumnRow) -> ColumnShape {
    let collation = column
        .collation
        .as_ref()
        .map(|name| format!(" COLLATE {name}"));
    let mut shape = ColumnShape::from(column_detail(column));
    if let Some(collation) = collation {
        shape.type_text = (shape.type_text.into_string() + &collation).into();
    }
    shape
}

fn column_detail(column: ColumnRow) -> ColumnDetail {
    ColumnDetail {
        meta: column.meta,
        source: column.source,
        comment: column.comment.map(String::into_boxed_str),
    }
}

/// 어림 행 수를 정수로. 서버 값은 0 이상이고 u64 범위 안이다([`DETAILS_SQL`]이 음수를 거른다).
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "0 이상으로 자른 뒤 반올림한 행 수 어림이다"
)]
fn estimate(tuples: f64) -> u64 {
    tuples.max(0.0).round() as u64
}

/// `start`부터 세 칸(테이블, 인덱스, 전체 바이트). 하나라도 없으면 `None`이다.
fn sizes(row: &Row, start: usize) -> Result<Option<RelationSizes>, QueryError> {
    let byte = |index: usize| -> Result<Option<u64>, QueryError> {
        get::<Option<i64>>(row, index)?
            .map(|value| u64::try_from(value).map_err(unexpected))
            .transpose()
    };
    Ok(match (byte(start)?, byte(start + 1)?, byte(start + 2)?) {
        (Some(table), Some(indexes), Some(total)) => Some(RelationSizes {
            table,
            indexes,
            total,
        }),
        _ => None,
    })
}

// ---- 관계 DDL ----

/// [`RELATION_SQL`] 한 줄.
#[derive(Debug, Default)]
struct RelationRow {
    oid: u32,
    /// `relkind`: `r` 테이블, `p` 파티션 테이블, `v` 뷰, `m` 구체화된 뷰, `f` 외부 테이블
    kind: char,
    unlogged: bool,
    /// `k=v` 꼴의 저장 옵션(`reloptions`)
    options: Vec<String>,
    access_method: Option<String>,
    partition_key: Option<String>,
    view_definition: Option<String>,
    populated: bool,
    /// 상속 부모(스키마를 붙이고 따옴표로 감싼 이름)
    parents: Vec<String>,
    /// 파티션이면 그 경계(`FOR VALUES …`, `DEFAULT`)
    partition_bound: Option<String>,
    server: Option<String>,
    /// `k=v` 꼴의 외부 테이블 옵션
    server_options: Vec<String>,
    comment: Option<String>,
}

fn relation_row(row: &Row) -> Result<RelationRow, QueryError> {
    let parent_schemas: Vec<String> = get(row, 8)?;
    let parent_names: Vec<String> = get(row, 9)?;
    Ok(RelationRow {
        oid: get(row, 0)?,
        kind: code(row, 1)?,
        unlogged: get(row, 2)?,
        options: get(row, 3)?,
        access_method: get(row, 4)?,
        partition_key: get(row, 5)?,
        view_definition: get(row, 6)?,
        populated: get(row, 7)?,
        parents: parent_schemas
            .iter()
            .zip(&parent_names)
            .map(|(schema, name)| qualified(schema, name))
            .collect(),
        partition_bound: get(row, 10)?,
        server: get(row, 11)?,
        server_options: get(row, 12)?,
        comment: get(row, 13)?,
    })
}

/// [`COLUMNS_SQL`] 한 줄.
#[derive(Debug)]
struct ColumnRow {
    meta: ColumnMeta,
    source: Option<ColumnSource>,
    /// 타입의 기본과 다른 정렬(스키마를 붙이고 따옴표로 감싼 이름)
    collation: Option<String>,
    /// 이 관계에 적은 열이다. 물려받기만 한 열은 거짓이다.
    local: bool,
    /// `k=v` 꼴의 외부 테이블 열 옵션
    fdw_options: Vec<String>,
    comment: Option<String>,
    /// identity 열의 시퀀스. identity 열이 아니면 `None`이다.
    identity: Option<IdentitySequence>,
}

/// identity 열의 시퀀스(`CREATE TABLE`의 `AS IDENTITY ( … )`에 적는다).
#[derive(Debug)]
struct IdentitySequence {
    /// 서버가 지었을 기본 이름이 아니면 스키마를 붙이고 따옴표로 감싼 이름. 기본 이름이면 `None`이다.
    name: Option<String>,
    type_name: String,
    start: i64,
    increment: i64,
    min: i64,
    max: i64,
    cache: i64,
    cycle: bool,
}

async fn columns(
    client: &Client,
    cancel: &PgCancelHandle,
    oid: u32,
) -> Result<Vec<ColumnRow>, QueryError> {
    query(client, cancel, COLUMNS_SQL, &[(&oid, Type::OID)])
        .await?
        .iter()
        .map(column_row)
        .collect()
}

fn column_row(row: &Row) -> Result<ColumnRow, QueryError> {
    let name: String = get(row, 0)?;
    let type_name: String = get(row, 1)?;
    let not_null: bool = get(row, 2)?;
    let primary: bool = get(row, 3)?;
    let collation_schema: Option<String> = get(row, 7)?;
    let collation_name: Option<String> = get(row, 8)?;
    let source = column_source(code(row, 4)?, code(row, 5)?, get(row, 6)?);
    Ok(ColumnRow {
        meta: ColumnMeta {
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
            fill: source
                .as_ref()
                .map_or(ColumnFill::Client, ColumnSource::fill),
        },
        source,
        collation: collation_schema
            .zip(collation_name)
            .map(|(schema, name)| qualified(&schema, &name)),
        local: get(row, 9)?,
        fdw_options: get(row, 10)?,
        comment: get(row, 11)?,
        identity: identity_sequence(row)?,
    })
}

/// [`COLUMNS_SQL`]의 identity 시퀀스 칸(12~21).
fn identity_sequence(row: &Row) -> Result<Option<IdentitySequence>, QueryError> {
    let Some(default_name) = get::<Option<bool>>(row, 12)? else {
        return Ok(None);
    };
    let schema: String = get(row, 13)?;
    let name: String = get(row, 14)?;
    Ok(Some(IdentitySequence {
        name: (!default_name).then(|| qualified(&schema, &name)),
        type_name: get(row, 15)?,
        start: get(row, 16)?,
        increment: get(row, 17)?,
        min: get(row, 18)?,
        max: get(row, 19)?,
        cache: get(row, 20)?,
        cycle: get(row, 21)?,
    }))
}

/// `attidentity`(`a` 늘, `d` 기본), `attgenerated`(`s` 저장, `v` 가상, 18+), 기본값 식으로 값의 출처를 정한다.
/// 생성 열의 식은 기본값 자리(`pg_attrdef`)에 있다.
pub(crate) fn column_source(
    identity: char,
    generated: char,
    expression: Option<String>,
) -> Option<ColumnSource> {
    match identity {
        'a' => return Some(ColumnSource::Identity(IdentityKind::Always)),
        'd' => return Some(ColumnSource::Identity(IdentityKind::ByDefault)),
        _ => {}
    }
    let expression = expression?.into_boxed_str();
    Some(match generated {
        's' => ColumnSource::Generated {
            expression,
            stored: true,
        },
        'v' => ColumnSource::Generated {
            expression,
            stored: false,
        },
        _ => ColumnSource::Default(expression),
    })
}

/// [`CONSTRAINTS_SQL`] 한 줄.
#[derive(Debug)]
struct ConstraintRow {
    name: String,
    /// `contype`
    kind: char,
    /// `pg_get_constraintdef`. 검증하지 않은 제약은 `NOT VALID`로 끝난다.
    definition: String,
    validated: bool,
    comment: Option<String>,
}

/// [`PARTITIONS_SQL`] 한 줄(파티션 하나).
#[derive(Debug)]
struct PartitionRow {
    /// 스키마를 붙이고 따옴표로 감싼 이름
    name: String,
    foreign: bool,
    bound: String,
    partition_key: Option<String>,
    parent: String,
    server: Option<String>,
    server_options: Vec<String>,
    unlogged: bool,
    /// `k=v` 꼴의 저장 옵션(`reloptions`)
    options: Vec<String>,
    access_method: Option<String>,
}

impl PartitionRow {
    fn partition(&self) -> Partition<'_> {
        Partition {
            name: &self.name,
            foreign: self.foreign,
            unlogged: self.unlogged,
            bound: &self.bound,
            key: self.partition_key.as_deref(),
            parent: &self.parent,
            access_method: self.access_method.as_deref(),
            options: &self.options,
            server: self.server.as_deref(),
            server_options: &self.server_options,
        }
    }
}

/// `CREATE … PARTITION OF`로 적을 파티션 하나(빌린 값).
#[derive(Debug)]
struct Partition<'a> {
    /// 스키마를 붙이고 따옴표로 감싼 이름
    name: &'a str,
    foreign: bool,
    unlogged: bool,
    bound: &'a str,
    /// 이 파티션을 다시 나누는 키(`PARTITION BY` 뒤)
    key: Option<&'a str>,
    parent: &'a str,
    access_method: Option<&'a str>,
    options: &'a [String],
    server: Option<&'a str>,
    server_options: &'a [String],
}

async fn relation_ddl(
    client: &Client,
    cancel: &PgCancelHandle,
    schema: &str,
    name: &str,
) -> Result<Ddl, QueryError> {
    let rows = query(
        client,
        cancel,
        RELATION_SQL,
        &[(&schema, Type::TEXT), (&name, Type::TEXT)],
    )
    .await?;
    let Some(row) = rows.first() else {
        return Ok(Ddl::Missing);
    };
    let relation = relation_row(row)?;
    let oid: [(&(dyn ToSql + Sync), Type); 1] = [(&relation.oid, Type::OID)];
    let columns = columns(client, cancel, relation.oid).await?;
    let table = qualified(schema, name);
    let mut script = Script::default();

    let constraints = if matches!(relation.kind, 'v' | 'm') {
        script.push(create_view(&table, &relation));
        Vec::new()
    } else {
        let constraints: Vec<ConstraintRow> = query(client, cancel, CONSTRAINTS_SQL, &oid)
            .await?
            .iter()
            .map(|row| {
                Ok(ConstraintRow {
                    name: get(row, 0)?,
                    kind: code(row, 1)?,
                    definition: get(row, 2)?,
                    validated: get(row, 3)?,
                    comment: get(row, 4)?,
                })
            })
            .collect::<Result<_, QueryError>>()?;
        // 파티션은 열과 제약을 부모에게서 받는다. 파티션에만 있는 제약은 뒤에 붙인다.
        let later: Vec<&ConstraintRow> = if let Some(head) = partition_of_parent(&table, &relation)
        {
            script.push(head);
            constraints.iter().collect()
        } else {
            script.push(create_table(&table, &relation, &columns, &constraints));
            constraints.iter().filter(|c| !c.validated).collect()
        };
        for constraint in later {
            script.push(add_constraint(
                &table,
                &constraint.name,
                &constraint.definition,
            ));
        }
        constraints
    };

    script.comment(
        &format!("{} {table}", relation_word(relation.kind)),
        relation.comment.as_deref(),
    );
    for column in &columns {
        script.comment(
            &format!("COLUMN {table}.{}", ident(&column.meta.name)),
            column.comment.as_deref(),
        );
    }
    for constraint in &constraints {
        script.comment(
            &format!("CONSTRAINT {} ON {table}", ident(&constraint.name)),
            constraint.comment.as_deref(),
        );
    }
    if relation.kind == 'p' {
        for row in query(client, cancel, PARTITIONS_SQL, &oid).await? {
            script.push(partition_of(&partition_row(&row)?.partition()));
        }
    }
    if matches!(relation.kind, 'r' | 'p' | 'm') {
        for row in query(client, cancel, INDEXES_SQL, &oid).await? {
            let index: String = get(&row, 0)?;
            script.push(index_statement(&get::<String>(&row, 1)?));
            script.comment(
                &format!("INDEX {}", qualified(schema, &index)),
                get::<Option<String>>(&row, 2)?.as_deref(),
            );
        }
    }
    if matches!(relation.kind, 'r' | 'p' | 'v' | 'f') {
        for row in query(client, cancel, TRIGGERS_SQL, &oid).await? {
            let trigger: String = get(&row, 0)?;
            script.push(get::<String>(&row, 1)?);
            script.comment(
                &format!("TRIGGER {} ON {table}", ident(&trigger)),
                get::<Option<String>>(&row, 2)?.as_deref(),
            );
        }
    }
    Ok(script.finish())
}

fn partition_row(row: &Row) -> Result<PartitionRow, QueryError> {
    let schema: String = get(row, 0)?;
    let name: String = get(row, 1)?;
    let parent_schema: String = get(row, 5)?;
    let parent_name: String = get(row, 6)?;
    Ok(PartitionRow {
        name: qualified(&schema, &name),
        foreign: code(row, 2)? == 'f',
        bound: get(row, 3)?,
        partition_key: get(row, 4)?,
        parent: qualified(&parent_schema, &parent_name),
        server: get(row, 7)?,
        server_options: get(row, 8)?,
        unlogged: get(row, 9)?,
        options: get(row, 10)?,
        access_method: get(row, 11)?,
    })
}

/// `COMMENT ON` 뒤에 오는 관계 종류.
fn relation_word(kind: char) -> &'static str {
    match kind {
        'v' => "VIEW",
        'm' => "MATERIALIZED VIEW",
        'f' => "FOREIGN TABLE",
        _ => "TABLE",
    }
}

/// 테이블에 적는 제약의 차례: 기본 키, 고유, 배제, 검사, 외래 키. 외래 키가 같은 테이블의 키를 가리켜도 된다.
fn constraint_rank(kind: char) -> u8 {
    match kind {
        'p' => 0,
        'u' => 1,
        'x' => 2,
        'c' => 3,
        _ => 4,
    }
}

/// `CREATE [UNLOGGED | FOREIGN] TABLE`. 물려받기만 한 열과 검증하지 않은 제약은 넣지 않는다. 검증하지 않은 제약은
/// 테이블을 만들 때 검사하므로(빈 테이블이라 통과한다) 뒤에 `ALTER TABLE`로 붙인다.
fn create_table(
    table: &str,
    relation: &RelationRow,
    columns: &[ColumnRow],
    constraints: &[ConstraintRow],
) -> String {
    let mut valid: Vec<&ConstraintRow> = constraints.iter().filter(|c| c.validated).collect();
    valid.sort_by_key(|constraint| constraint_rank(constraint.kind));
    let lines: Vec<String> = columns
        .iter()
        .filter(|column| column.local)
        .map(column_line)
        .chain(valid.iter().map(|constraint| {
            format!(
                "CONSTRAINT {} {}",
                ident(&constraint.name),
                constraint.definition
            )
        }))
        .collect();
    let kind = if relation.kind == 'f' {
        "FOREIGN "
    } else if relation.unlogged {
        "UNLOGGED "
    } else {
        ""
    };
    let body = if lines.is_empty() {
        String::new()
    } else {
        format!("\n    {}", lines.join(",\n    "))
    };
    let mut clauses = vec![format!("CREATE {kind}TABLE {table} ({body}\n)")];
    if !relation.parents.is_empty() {
        clauses.push(format!("INHERITS ({})", relation.parents.join(", ")));
    }
    if let Some(key) = &relation.partition_key {
        clauses.push(format!("PARTITION BY {key}"));
    }
    if let Some(method) = table_access_method(relation) {
        clauses.push(format!("USING {}", ident(method)));
    }
    if !relation.options.is_empty() {
        clauses.push(format!("WITH ({})", storage_options(&relation.options)));
    }
    clauses.extend(server_clauses(
        relation.server.as_deref(),
        &relation.server_options,
    ));
    clauses.join("\n") + ";"
}

/// 기본(`heap`)이 아닌 접근 방법. 접근 방법이 없는 관계(외부 테이블, 17 앞의 파티션 테이블)는 `None`이다.
fn table_access_method(relation: &RelationRow) -> Option<&str> {
    non_default_method(relation.access_method.as_deref())
}

fn non_default_method(method: Option<&str>) -> Option<&str> {
    method.filter(|method| *method != "heap")
}

/// 외부 테이블의 `SERVER`와 `OPTIONS` 줄.
fn server_clauses(server: Option<&str>, options: &[String]) -> Vec<String> {
    let Some(server) = server else {
        return Vec::new();
    };
    let mut clauses = vec![format!("SERVER {}", ident(server))];
    if !options.is_empty() {
        clauses.push(format!("OPTIONS ({})", fdw_options(options)));
    }
    clauses
}

/// 열 한 줄. 문법의 차례대로 타입, 외부 열 옵션, 정렬, 값의 출처, NOT NULL이다.
fn column_line(column: &ColumnRow) -> String {
    let mut parts = vec![
        ident(&column.meta.name).into_owned(),
        column.meta.type_name.to_string(),
    ];
    if !column.fdw_options.is_empty() {
        parts.push(format!("OPTIONS ({})", fdw_options(&column.fdw_options)));
    }
    if let Some(collation) = &column.collation {
        parts.push(format!("COLLATE {collation}"));
    }
    match &column.source {
        Some(ColumnSource::Identity(kind)) => {
            let when = if *kind == IdentityKind::Always {
                "ALWAYS"
            } else {
                "BY DEFAULT"
            };
            let options = column
                .identity
                .as_ref()
                .map_or_else(String::new, identity_options);
            parts.push(format!("GENERATED {when} AS IDENTITY{options}"));
        }
        Some(ColumnSource::Generated { expression, stored }) => {
            let storage = if *stored { "STORED" } else { "VIRTUAL" };
            parts.push(format!("GENERATED ALWAYS AS ({expression}) {storage}"));
        }
        Some(ColumnSource::Default(expression)) => parts.push(format!("DEFAULT {expression}")),
        None => {}
    }
    if column.meta.nullability == Nullability::NotNull {
        parts.push("NOT NULL".to_owned());
    }
    parts.join(" ")
}

/// identity 시퀀스의 옵션 가운데 서버 기본과 다른 것(` ( … )`). 모두 기본이면 빈 글이다. 서버 기본: 증가 1,
/// 오름차순이면 최솟값 1·최댓값 타입의 최대, 내림차순이면 최솟값 타입의 최소·최댓값 -1, 시작은 오름차순이면
/// 최솟값·내림차순이면 최댓값, 캐시 1, 순환 없음. 이름은 기본 이름이 아닐 때만 적는다.
fn identity_options(sequence: &IdentitySequence) -> String {
    let (type_min, type_max) = match sequence.type_name.as_str() {
        "smallint" => (i64::from(i16::MIN), i64::from(i16::MAX)),
        "integer" => (i64::from(i32::MIN), i64::from(i32::MAX)),
        _ => (i64::MIN, i64::MAX),
    };
    let ascending = sequence.increment > 0;
    let (min, max) = if ascending {
        (1, type_max)
    } else {
        (type_min, -1)
    };
    let start = if ascending {
        sequence.min
    } else {
        sequence.max
    };
    let mut options = Vec::new();
    if let Some(name) = &sequence.name {
        options.push(format!("SEQUENCE NAME {name}"));
    }
    if sequence.start != start {
        options.push(format!("START WITH {}", sequence.start));
    }
    if sequence.increment != 1 {
        options.push(format!("INCREMENT BY {}", sequence.increment));
    }
    if sequence.min != min {
        options.push(format!("MINVALUE {}", sequence.min));
    }
    if sequence.max != max {
        options.push(format!("MAXVALUE {}", sequence.max));
    }
    if sequence.cache != 1 {
        options.push(format!("CACHE {}", sequence.cache));
    }
    if sequence.cycle {
        options.push("CYCLE".to_owned());
    }
    if options.is_empty() {
        String::new()
    } else {
        format!(" ({})", options.join(" "))
    }
}

/// 대상이 파티션이면 부모에 붙는 꼴의 머리 문장. 파티션이 아니면 `None`이다.
fn partition_of_parent(table: &str, relation: &RelationRow) -> Option<String> {
    Some(partition_of(&Partition {
        name: table,
        foreign: relation.kind == 'f',
        unlogged: relation.unlogged,
        bound: relation.partition_bound.as_deref()?,
        key: relation.partition_key.as_deref(),
        parent: relation.parents.first()?,
        access_method: relation.access_method.as_deref(),
        options: &relation.options,
        server: relation.server.as_deref(),
        server_options: &relation.server_options,
    }))
}

/// `CREATE [UNLOGGED | FOREIGN] TABLE … PARTITION OF …`. 하위 파티션이 있으면 파티션 키를 붙이고, 그 파티션의
/// 접근 방법과 저장 옵션을 적는다.
fn partition_of(partition: &Partition<'_>) -> String {
    let kind = if partition.foreign {
        "FOREIGN "
    } else if partition.unlogged {
        "UNLOGGED "
    } else {
        ""
    };
    let mut clauses = vec![format!(
        "CREATE {kind}TABLE {} PARTITION OF {} {}",
        partition.name, partition.parent, partition.bound
    )];
    if let Some(key) = partition.key {
        clauses.push(format!("PARTITION BY {key}"));
    }
    if let Some(method) = non_default_method(partition.access_method) {
        clauses.push(format!("USING {}", ident(method)));
    }
    if !partition.options.is_empty() {
        clauses.push(format!("WITH ({})", storage_options(partition.options)));
    }
    clauses.extend(server_clauses(partition.server, partition.server_options));
    clauses.join("\n") + ";"
}

/// `CREATE [MATERIALIZED] VIEW`. 뷰의 검사 옵션은 저장 옵션(`check_option`)에 있지만 문법은 뒤에 쓴다.
fn create_view(view: &str, relation: &RelationRow) -> String {
    let materialized = relation.kind == 'm';
    let (check, options): (Vec<&String>, Vec<&String>) = relation
        .options
        .iter()
        .partition(|option| split_option(option).0 == "check_option");
    let mut head = vec![format!(
        "CREATE {}VIEW {view}",
        if materialized { "MATERIALIZED " } else { "" }
    )];
    if materialized && let Some(method) = table_access_method(relation) {
        head.push(format!("USING {}", ident(method)));
    }
    if !options.is_empty() {
        head.push(format!("WITH ({})", storage_options(options)));
    }
    head.push("AS".to_owned());
    let definition = relation.view_definition.as_deref().unwrap_or_default();
    let mut lines = vec![
        head.join(" "),
        definition.trim_end().trim_end_matches(';').to_owned(),
    ];
    if let Some(check) = check.first() {
        let level = split_option(check).1.to_uppercase();
        lines.push(format!("  WITH {level} CHECK OPTION"));
    }
    if materialized && !relation.populated {
        lines.push("WITH NO DATA".to_owned());
    }
    lines.join("\n") + ";"
}

/// 파티션 테이블의 인덱스는 `pg_get_indexdef`가 `ON ONLY`로 쓴다(파티션에 인덱스를 만들지 않는 꼴, `pg_dump`가
/// 파티션 인덱스를 따로 붙일 때 쓴다). 이 DDL은 파티션을 먼저 만들므로 파티션까지 만드는 꼴로 바꾼다. 이름은
/// 서버가 쓴 토큰 그대로 건너뛴다(`quote_all_identifiers`나 서버 버전의 키워드로 따옴표가 달라도 된다).
fn index_statement(definition: &str) -> String {
    const INDEX: &str = "INDEX ";
    let Some(start) = definition.find(INDEX).map(|at| at + INDEX.len()) else {
        return definition.to_owned();
    };
    let name_end = start + identifier_len(&definition[start..]);
    match definition[name_end..].strip_prefix(" ON ONLY ") {
        Some(rest) => format!("{} ON {rest}", &definition[..name_end]),
        None => definition.to_owned(),
    }
}

/// `text` 맨 앞 이름 토큰의 바이트 길이. 따옴표 이름은 닫는 따옴표까지(안의 `""`는 글자), 아니면 공백 앞까지다.
fn identifier_len(text: &str) -> usize {
    let Some(quoted) = text.strip_prefix('"') else {
        return text.find(' ').unwrap_or(text.len());
    };
    let mut from = 0;
    while let Some(at) = quoted[from..].find('"').map(|at| from + at) {
        if quoted[at + 1..].starts_with('"') {
            from = at + 2;
        } else {
            return at + 2;
        }
    }
    text.len()
}

fn add_constraint(table: &str, name: &str, definition: &str) -> String {
    format!(
        "ALTER TABLE {table} ADD CONSTRAINT {} {definition}",
        ident(name)
    )
}

// ---- 객체 하나의 DDL ----

/// 관계 안의 객체 하나.
#[derive(Debug, Clone, Copy)]
struct Place<'a> {
    schema: &'a str,
    relation: &'a str,
    name: &'a str,
}

impl Place<'_> {
    fn table(&self) -> String {
        qualified(self.schema, self.relation)
    }

    async fn query(
        &self,
        client: &Client,
        cancel: &PgCancelHandle,
        sql: &str,
    ) -> Result<Option<Row>, QueryError> {
        let params: [(&(dyn ToSql + Sync), Type); 3] = [
            (&self.schema, Type::TEXT),
            (&self.relation, Type::TEXT),
            (&self.name, Type::TEXT),
        ];
        Ok(query(client, cancel, sql, &params)
            .await?
            .into_iter()
            .next())
    }
}

async fn routine_ddl(
    client: &Client,
    cancel: &PgCancelHandle,
    schema: &str,
    name: &str,
    arguments: Option<&str>,
    procedure: bool,
) -> Result<Ddl, QueryError> {
    let params: [(&(dyn ToSql + Sync), Type); 4] = [
        (&schema, Type::TEXT),
        (&name, Type::TEXT),
        (&procedure, Type::BOOL),
        (&arguments, Type::TEXT),
    ];
    let rows = query(client, cancel, ROUTINE_SQL, &params).await?;
    let Some(row) = rows.first() else {
        return Ok(Ddl::Missing);
    };
    // 집계 함수(`CREATE AGGREGATE`)는 서버 함수가 없어 보이지 않는다(수행계획서 2절).
    let Some(definition) = get::<Option<String>>(row, 0)? else {
        return Ok(Ddl::Unavailable(DdlGap::Unsupported));
    };
    let arguments: String = get(row, 1)?;
    let word = if procedure { "PROCEDURE" } else { "FUNCTION" };
    let mut script = Script::default();
    script.push(definition);
    script.comment(
        &format!("{word} {}({arguments})", qualified(schema, name)),
        get::<Option<String>>(row, 2)?.as_deref(),
    );
    Ok(script.finish())
}

/// [`SEQUENCE_SQL`]의 시퀀스 값.
#[derive(Debug)]
struct SequenceRow {
    type_name: String,
    start: i64,
    increment: i64,
    min: i64,
    max: i64,
    cache: i64,
    cycle: bool,
    unlogged: bool,
}

async fn sequence_ddl(
    client: &Client,
    cancel: &PgCancelHandle,
    schema: &str,
    name: &str,
) -> Result<Ddl, QueryError> {
    let rows = query(
        client,
        cancel,
        SEQUENCE_SQL,
        &[(&schema, Type::TEXT), (&name, Type::TEXT)],
    )
    .await?;
    let Some(row) = rows.first() else {
        return Ok(Ddl::Missing);
    };
    let owner = code(row, 8)?;
    // identity 열의 시퀀스는 열 정의(`GENERATED … AS IDENTITY`)가 만든다.
    if owner == 'i' {
        return Ok(Ddl::Unavailable(DdlGap::PartOfTable));
    }
    let sequence = SequenceRow {
        type_name: get(row, 0)?,
        start: get(row, 1)?,
        increment: get(row, 2)?,
        min: get(row, 3)?,
        max: get(row, 4)?,
        cache: get(row, 5)?,
        cycle: get(row, 6)?,
        unlogged: get(row, 7)?,
    };
    let qualified_name = qualified(schema, name);
    let mut script = Script::default();
    script.push(create_sequence(&qualified_name, &sequence));
    if owner == 'a' {
        let owner_schema: String = get(row, 9)?;
        let owner_table: String = get(row, 10)?;
        let owner_column: String = get(row, 11)?;
        script.push(format!(
            "ALTER SEQUENCE {qualified_name} OWNED BY {}.{}",
            qualified(&owner_schema, &owner_table),
            ident(&owner_column)
        ));
    }
    script.comment(
        &format!("SEQUENCE {qualified_name}"),
        get::<Option<String>>(row, 12)?.as_deref(),
    );
    Ok(script.finish())
}

/// 시퀀스의 값을 모두 적는다(기본값도 적어 서버 기본이 달라도 같은 시퀀스가 된다).
fn create_sequence(name: &str, sequence: &SequenceRow) -> String {
    format!(
        "CREATE {}SEQUENCE {name}\n    AS {}\n    START WITH {}\n    INCREMENT BY {}\n    \
         MINVALUE {}\n    MAXVALUE {}\n    CACHE {}{};",
        if sequence.unlogged { "UNLOGGED " } else { "" },
        sequence.type_name,
        sequence.start,
        sequence.increment,
        sequence.min,
        sequence.max,
        sequence.cache,
        if sequence.cycle { "\n    CYCLE" } else { "" },
    )
}

/// 인덱스 하나. 제약(기본 키, 고유, 배제)이 만든 인덱스는 그 제약으로 적는다(`CREATE INDEX`로는 제약이 되지
/// 않는다).
async fn index_ddl(
    client: &Client,
    cancel: &PgCancelHandle,
    place: Place<'_>,
) -> Result<Ddl, QueryError> {
    let Some(row) = place.query(client, cancel, INDEX_SQL).await? else {
        return Ok(Ddl::Missing);
    };
    let mut script = Script::default();
    let constraint: Option<String> = get(&row, 1)?;
    let constraint_definition: Option<String> = get(&row, 2)?;
    match constraint.zip(constraint_definition) {
        Some((name, definition)) => {
            script.push(add_constraint(&place.table(), &name, &definition));
        }
        None => script.push(index_statement(&get::<String>(&row, 0)?)),
    }
    script.comment(
        &format!("INDEX {}", qualified(place.schema, place.name)),
        get::<Option<String>>(&row, 3)?.as_deref(),
    );
    Ok(script.finish())
}

async fn constraint_ddl(
    client: &Client,
    cancel: &PgCancelHandle,
    place: Place<'_>,
) -> Result<Ddl, QueryError> {
    let Some(row) = place.query(client, cancel, CONSTRAINT_SQL).await? else {
        return Ok(Ddl::Missing);
    };
    let table = place.table();
    let mut script = Script::default();
    script.push(add_constraint(&table, place.name, &get::<String>(&row, 0)?));
    script.comment(
        &format!("CONSTRAINT {} ON {table}", ident(place.name)),
        get::<Option<String>>(&row, 1)?.as_deref(),
    );
    Ok(script.finish())
}

async fn trigger_ddl(
    client: &Client,
    cancel: &PgCancelHandle,
    place: Place<'_>,
) -> Result<Ddl, QueryError> {
    let Some(row) = place.query(client, cancel, TRIGGER_SQL).await? else {
        return Ok(Ddl::Missing);
    };
    let mut script = Script::default();
    script.push(get::<String>(&row, 0)?);
    script.comment(
        &format!("TRIGGER {} ON {}", ident(place.name), place.table()),
        get::<Option<String>>(&row, 1)?.as_deref(),
    );
    Ok(script.finish())
}

// ---- 글 도우미 ----

/// 문장 목록. 글로 만들 때 문장마다 `;`로 끝내고 문장 사이에 빈 줄 하나를 둔다([`Ddl::from_statements`]).
#[derive(Debug, Default)]
struct Script(Vec<String>);

impl Script {
    fn push(&mut self, statement: impl Into<String>) {
        self.0.push(statement.into());
    }

    /// 주석이 있으면 `COMMENT ON {what} IS '…';`를 넣는다.
    fn comment(&mut self, what: &str, comment: Option<&str>) {
        if let Some(comment) = comment {
            self.push(format!("COMMENT ON {what} IS {}", literal(comment)));
        }
    }

    fn finish(self) -> Ddl {
        Ddl::from_statements(DIALECT, self.0)
    }
}

/// 서버 `quote_literal`과 같은 문자열 리터럴. 역슬래시가 있으면 `E'…'`로 써서 `standard_conforming_strings`와
/// 상관없이 같은 값이 된다.
fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 3);
    if text.contains('\\') {
        out.push('E');
    }
    out.push('\'');
    for ch in text.chars() {
        if matches!(ch, '\'' | '\\') {
            out.push(ch);
        }
        out.push(ch);
    }
    out.push('\'');
    out
}

/// `k=v` 꼴(`reloptions`, `ftoptions`)을 이름과 값으로 나눈다.
fn split_option(option: &str) -> (&str, &str) {
    option.split_once('=').unwrap_or((option, ""))
}

/// 저장 옵션을 `k='v', …`로(`pg_dump`와 같다).
fn storage_options<'a>(options: impl IntoIterator<Item = &'a String>) -> String {
    options
        .into_iter()
        .map(|option| {
            let (key, value) = split_option(option);
            format!("{key}={}", literal(value))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// 외부 데이터 래퍼 옵션을 `k 'v', …`로. 이름은 래퍼마다 달라 따옴표 규칙을 따른다.
fn fdw_options(options: &[String]) -> String {
    options
        .iter()
        .map(|option| {
            let (key, value) = split_option(option);
            format!("{} {}", ident(key), literal(value))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn ident(name: &str) -> Cow<'_, str> {
    quote_identifier(name, DIALECT)
}

fn qualified(schema: &str, name: &str) -> String {
    qualified_name(schema, name, DIALECT)
}

pub(crate) fn get<'a, T: FromSql<'a>>(row: &'a Row, index: usize) -> Result<T, QueryError> {
    row.try_get(index).map_err(unexpected)
}

/// `"char"` 열을 글자로. NULL과 빈 값(`attidentity` 등)은 `'\0'`이다.
pub(crate) fn code(row: &Row, index: usize) -> Result<char, QueryError> {
    let value: Option<i8> = get(row, index)?;
    Ok(value
        .and_then(|value| u8::try_from(value).ok())
        .map_or('\0', char::from))
}

#[cfg(test)]
mod tests {
    use dadb_core::{ColumnFill, ColumnKey, ColumnMeta, ColumnSource, IdentityKind, Nullability};

    use super::{
        ColumnRow, ConstraintRow, IdentitySequence, Partition, RelationRow, Script, SequenceRow,
        column_source, create_sequence, create_table, create_view, identity_options,
        index_statement, literal, partition_of,
    };

    fn column(name: &str, type_name: &str) -> ColumnRow {
        ColumnRow {
            meta: ColumnMeta {
                name: name.into(),
                type_name: type_name.into(),
                nullability: Nullability::Nullable,
                key: ColumnKey::Plain,
                fill: ColumnFill::Client,
            },
            source: None,
            collation: None,
            local: true,
            fdw_options: Vec::new(),
            comment: None,
            identity: None,
        }
    }

    fn not_null(mut column: ColumnRow) -> ColumnRow {
        column.meta.nullability = Nullability::NotNull;
        column
    }

    fn constraint(name: &str, kind: char, definition: &str) -> ConstraintRow {
        ConstraintRow {
            name: name.into(),
            kind,
            definition: definition.into(),
            validated: true,
            comment: None,
        }
    }

    #[test]
    fn table_text_lists_columns_then_constraints_by_kind() {
        let relation = RelationRow {
            kind: 'r',
            options: vec!["fillfactor=70".into(), "autovacuum_enabled=false".into()],
            access_method: Some("heap".into()),
            ..RelationRow::default()
        };
        let mut email = not_null(column("email", "text"));
        email.collation = Some("pg_catalog.\"C\"".into());
        let mut inherited = column("from_parent", "integer");
        inherited.local = false;
        let columns = [
            ColumnRow {
                source: Some(ColumnSource::Identity(IdentityKind::Always)),
                ..not_null(column("id", "bigint"))
            },
            email,
            ColumnRow {
                source: Some(ColumnSource::Default("now()".into())),
                ..not_null(column("created", "timestamp with time zone"))
            },
            ColumnRow {
                source: Some(ColumnSource::Generated {
                    expression: "price * 2".into(),
                    stored: true,
                }),
                ..column("total", "numeric")
            },
            ColumnRow {
                source: Some(ColumnSource::Generated {
                    expression: "price / 2".into(),
                    stored: false,
                }),
                ..column("half", "numeric")
            },
            ColumnRow {
                source: Some(ColumnSource::Identity(IdentityKind::ByDefault)),
                ..not_null(column("Mixed Case", "integer"))
            },
            inherited,
        ];
        let mut not_valid = constraint("late", 'c', "CHECK (id > 0) NOT VALID");
        not_valid.validated = false;
        let constraints = [
            constraint("fk", 'f', "FOREIGN KEY (id) REFERENCES t(id)"),
            constraint("b_check", 'c', "CHECK (id > 1)"),
            constraint("a_check", 'c', "CHECK (id > 2)"),
            not_valid,
            constraint("excl", 'x', "EXCLUDE USING gist (r WITH &&)"),
            constraint("uniq", 'u', "UNIQUE (email)"),
            constraint("pk", 'p', "PRIMARY KEY (id)"),
        ];

        assert_eq!(
            create_table("s.t", &relation, &columns, &constraints),
            "CREATE TABLE s.t (\n    \
             id bigint GENERATED ALWAYS AS IDENTITY NOT NULL,\n    \
             email text COLLATE pg_catalog.\"C\" NOT NULL,\n    \
             created timestamp with time zone DEFAULT now() NOT NULL,\n    \
             total numeric GENERATED ALWAYS AS (price * 2) STORED,\n    \
             half numeric GENERATED ALWAYS AS (price / 2) VIRTUAL,\n    \
             \"Mixed Case\" integer GENERATED BY DEFAULT AS IDENTITY NOT NULL,\n    \
             CONSTRAINT pk PRIMARY KEY (id),\n    \
             CONSTRAINT uniq UNIQUE (email),\n    \
             CONSTRAINT excl EXCLUDE USING gist (r WITH &&),\n    \
             CONSTRAINT b_check CHECK (id > 1),\n    \
             CONSTRAINT a_check CHECK (id > 2),\n    \
             CONSTRAINT fk FOREIGN KEY (id) REFERENCES t(id)\n\
             )\n\
             WITH (fillfactor='70', autovacuum_enabled='false');"
        );
    }

    #[test]
    fn table_text_has_inheritance_partition_key_and_access_method() {
        let child = RelationRow {
            kind: 'r',
            unlogged: true,
            parents: vec!["s.a".into(), "s.\"B\"".into()],
            access_method: Some("columnar".into()),
            ..RelationRow::default()
        };
        let mut inherited = column("id", "integer");
        inherited.local = false;
        assert_eq!(
            create_table("s.child", &child, &[inherited], &[]),
            "CREATE UNLOGGED TABLE s.child (\n)\nINHERITS (s.a, s.\"B\")\nUSING columnar;"
        );

        let partitioned = RelationRow {
            kind: 'p',
            partition_key: Some("RANGE (at)".into()),
            ..RelationRow::default()
        };
        assert_eq!(
            create_table("s.events", &partitioned, &[column("at", "date")], &[]),
            "CREATE TABLE s.events (\n    at date\n)\nPARTITION BY RANGE (at);"
        );
    }

    #[test]
    fn foreign_table_text_has_server_and_options() {
        let relation = RelationRow {
            kind: 'f',
            server: Some("Remote".into()),
            server_options: vec!["table_name=it's".into(), "user=x".into()],
            ..RelationRow::default()
        };
        let mut id = not_null(column("id", "integer"));
        id.fdw_options = vec!["column_name=item_id".into()];
        assert_eq!(
            create_table("s.f", &relation, &[id], &[]),
            "CREATE FOREIGN TABLE s.f (\n    \
             id integer OPTIONS (column_name 'item_id') NOT NULL\n\
             )\n\
             SERVER \"Remote\"\n\
             OPTIONS (table_name 'it''s', \"user\" 'x');"
        );
    }

    #[test]
    fn partition_text_names_parent_bound_and_sub_key() {
        let mut partition = Partition {
            name: "s.p1",
            foreign: false,
            unlogged: false,
            bound: "FOR VALUES FROM (1) TO (10)",
            key: Some("LIST (kind)"),
            parent: "s.p",
            access_method: Some("heap"),
            options: &[],
            server: None,
            server_options: &[],
        };
        assert_eq!(
            partition_of(&partition),
            "CREATE TABLE s.p1 PARTITION OF s.p FOR VALUES FROM (1) TO (10)\nPARTITION BY LIST (kind);"
        );
        // 파티션 자신의 UNLOGGED, 접근 방법, 저장 옵션(부모와 다를 수 있다).
        let options = ["fillfactor=60".to_owned()];
        partition.unlogged = true;
        partition.key = None;
        partition.access_method = Some("columnar");
        partition.options = &options;
        assert_eq!(
            partition_of(&partition),
            "CREATE UNLOGGED TABLE s.p1 PARTITION OF s.p FOR VALUES FROM (1) TO (10)\n\
             USING columnar\nWITH (fillfactor='60');"
        );
        partition.foreign = true;
        partition.access_method = None;
        partition.options = &[];
        partition.bound = "DEFAULT";
        partition.server = Some("remote");
        assert_eq!(
            partition_of(&partition),
            "CREATE FOREIGN TABLE s.p1 PARTITION OF s.p DEFAULT\nSERVER remote;"
        );
    }

    fn sequence(
        type_name: &str,
        start: i64,
        increment: i64,
        min: i64,
        max: i64,
    ) -> IdentitySequence {
        IdentitySequence {
            name: None,
            type_name: type_name.into(),
            start,
            increment,
            min,
            max,
            cache: 1,
            cycle: false,
        }
    }

    /// identity 시퀀스는 서버 기본과 다른 옵션만 적는다. 기본은 타입과 증가 방향을 따른다.
    #[test]
    fn identity_options_list_only_non_defaults() {
        let int_max = i64::from(i32::MAX);
        assert_eq!(identity_options(&sequence("integer", 1, 1, 1, int_max)), "");
        assert_eq!(identity_options(&sequence("bigint", 1, 1, 1, i64::MAX)), "");
        assert_eq!(
            identity_options(&sequence("smallint", 1, 1, 1, i64::from(i16::MAX))),
            ""
        );
        // 내림차순: 증가만 적는다. 최솟값(타입의 최소), 최댓값(-1), 시작(최댓값)은 기본이다
        assert_eq!(
            identity_options(&sequence("integer", -1, -1, i64::from(i32::MIN), -1)),
            " (INCREMENT BY -1)"
        );
        let mut custom = sequence("bigint", 1000, 10, 1, i64::MAX);
        custom.cycle = true;
        custom.cache = 20;
        assert_eq!(
            identity_options(&custom),
            " (START WITH 1000 INCREMENT BY 10 CACHE 20 CYCLE)"
        );
        // 최솟값을 바꾸면 시작의 기본도 그 값이다.
        assert_eq!(
            identity_options(&sequence("integer", 5, 1, 5, 100)),
            " (MINVALUE 5 MAXVALUE 100)"
        );
        let mut renamed = sequence("integer", 1, 1, 1, int_max);
        renamed.name = Some("s.\"Q\"".into());
        assert_eq!(identity_options(&renamed), " (SEQUENCE NAME s.\"Q\")");
    }

    #[test]
    fn view_text_moves_check_option_after_query() {
        let view = RelationRow {
            kind: 'v',
            options: vec!["security_barrier=true".into(), "check_option=local".into()],
            view_definition: Some(" SELECT 1;".into()),
            ..RelationRow::default()
        };
        assert_eq!(
            create_view("s.v", &view),
            "CREATE VIEW s.v WITH (security_barrier='true') AS\n SELECT 1\n  WITH LOCAL CHECK OPTION;"
        );
        let matview = RelationRow {
            kind: 'm',
            access_method: Some("heap".into()),
            view_definition: Some(" SELECT 1;".into()),
            populated: false,
            ..RelationRow::default()
        };
        assert_eq!(
            create_view("s.m", &matview),
            "CREATE MATERIALIZED VIEW s.m AS\n SELECT 1\nWITH NO DATA;"
        );
    }

    #[test]
    fn sequence_text_lists_every_value() {
        let sequence = SequenceRow {
            type_name: "bigint".into(),
            start: 1,
            increment: -1,
            min: -9_223_372_036_854_775_808,
            max: -1,
            cache: 20,
            cycle: false,
            unlogged: true,
        };
        assert_eq!(
            create_sequence("s.\"Q\"", &sequence),
            "CREATE UNLOGGED SEQUENCE s.\"Q\"\n    AS bigint\n    START WITH 1\n    \
             INCREMENT BY -1\n    MINVALUE -9223372036854775808\n    MAXVALUE -1\n    CACHE 20;"
        );
    }

    #[test]
    fn partitioned_index_drops_only() {
        assert_eq!(
            index_statement("CREATE INDEX ix ON ONLY s.p USING btree (a)"),
            "CREATE INDEX ix ON s.p USING btree (a)"
        );
        assert_eq!(
            index_statement("CREATE UNIQUE INDEX \"Ix ON ONLY\" ON ONLY s.p USING btree (a)"),
            "CREATE UNIQUE INDEX \"Ix ON ONLY\" ON s.p USING btree (a)"
        );
        // 서버가 우리와 다르게 따옴표를 붙여도(`quote_all_identifiers`, 버전마다 다른 키워드) 바꾼다.
        assert_eq!(
            index_statement("CREATE INDEX \"ix\" ON ONLY \"s\".\"p\" USING btree (a)"),
            "CREATE INDEX \"ix\" ON \"s\".\"p\" USING btree (a)"
        );
        assert_eq!(
            index_statement("CREATE INDEX \"a\"\" ON ONLY\" ON ONLY s.p USING btree (a)"),
            "CREATE INDEX \"a\"\" ON ONLY\" ON s.p USING btree (a)"
        );
        let plain = "CREATE INDEX ix ON s.t USING btree (a)";
        assert_eq!(index_statement(plain), plain);
        let quoted_plain = "CREATE INDEX \"ON ONLY\" ON s.t USING btree (a)";
        assert_eq!(index_statement(quoted_plain), quoted_plain);
    }

    #[test]
    fn literals_match_quote_literal() {
        assert_eq!(literal("plain"), "'plain'");
        assert_eq!(literal("it's"), "'it''s'");
        assert_eq!(literal(r"a\b'c"), r"E'a\\b''c'");
        assert_eq!(literal("한글"), "'한글'");
    }

    #[test]
    fn script_ends_each_statement_and_leaves_one_blank_line() {
        let mut script = Script::default();
        script.push("CREATE OR REPLACE FUNCTION f()\nAS $$x$$\n");
        script.push("SELECT 1;");
        script.comment("TABLE t", None);
        script.comment("TABLE t", Some("note"));
        assert_eq!(
            script.finish(),
            dadb_core::Ddl::Text(
                "CREATE OR REPLACE FUNCTION f()\nAS $$x$$;\n\nSELECT 1;\n\n\
                 COMMENT ON TABLE t IS 'note';"
                    .into()
            )
        );
    }

    #[test]
    fn column_source_follows_catalog_codes() {
        assert_eq!(
            column_source('a', '\0', None),
            Some(ColumnSource::Identity(IdentityKind::Always))
        );
        assert_eq!(
            column_source('d', '\0', None),
            Some(ColumnSource::Identity(IdentityKind::ByDefault))
        );
        assert_eq!(
            column_source('\0', 's', Some("a + 1".into())),
            Some(ColumnSource::Generated {
                expression: "a + 1".into(),
                stored: true
            })
        );
        assert_eq!(
            column_source('\0', 'v', Some("a + 1".into())),
            Some(ColumnSource::Generated {
                expression: "a + 1".into(),
                stored: false
            })
        );
        assert_eq!(
            column_source('\0', '\0', Some("0".into())),
            Some(ColumnSource::Default("0".into()))
        );
        assert_eq!(column_source('\0', '\0', None), None);
    }
}
