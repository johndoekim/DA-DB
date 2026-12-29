//! 객체의 DDL과 관계 정보.

use dadb_core::{
    ColumnDetail, ColumnSource, Ddl, DdlGap, DdlTarget, ObjectGroup, ObjectScope, QueryError,
    RelationDetails, RelationKind, RelationSizes, SqlDialect, qualified_name,
};

use crate::ask::{Row, ask};
use crate::catalog::{
    COLUMN_FIELDS, KIND_FIELDS, column_meta, columns_of, created, function_sql, relation_kind,
    table_of,
};
use crate::connection::ClickHouseConnection;
use crate::definition::Definition;

const DIALECT: SqlDialect = SqlDialect::ClickHouse;

/// 테이블이 없다. 서버는 정의를 보일 때와 다른 문장에서 다른 번호를 쓴다.
const NO_TABLE: [i32; 3] = [60, 81, 390];

/// 권한이 없다.
const ACCESS_DENIED: i32 = 497;

/// 열의 값과 주석을 읽는 칸. [`column_detail`]의 순서다.
pub(crate) const DETAIL_FIELDS: &str = "default_kind, default_expression, comment";

pub(crate) async fn ddl(
    conn: &mut ClickHouseConnection,
    target: DdlTarget<'_>,
) -> Result<Ddl, QueryError> {
    match target {
        DdlTarget::Relation { schema, name, .. } => relation_ddl(conn, schema, name).await,
        DdlTarget::Object {
            scope: ObjectScope::Relation { schema, relation },
            group: group @ (ObjectGroup::Constraints | ObjectGroup::Indexes),
            name,
            ..
        } => part_ddl(conn, schema, relation, group, name).await,
        DdlTarget::Object {
            group: ObjectGroup::Functions,
            name,
            ..
        } => Ok(match function_sql(conn, name).await? {
            None => Ddl::Missing,
            // 서버의 설정 파일에 적은 함수에는 문장이 없다.
            Some(sql) if sql.is_empty() => Ddl::Unavailable(DdlGap::Unsupported),
            Some(sql) => Ddl::from_statements(DIALECT, [sql]),
        }),
        DdlTarget::Object { .. } => Ok(Ddl::Missing),
    }
}

/// 서버가 줄을 나눠 쓴 글을 그대로 보인다. 딕셔너리의 비밀번호는 서버가 가린다.
async fn relation_ddl(
    conn: &mut ClickHouseConnection,
    schema: &str,
    name: &str,
) -> Result<Ddl, QueryError> {
    let sql = format!(
        "SHOW CREATE TABLE {}",
        qualified_name(schema, name, DIALECT)
    );
    match ask(conn, &sql).await {
        Ok(rows) => Ok(rows.first().map_or(Ddl::Missing, |row| {
            Ddl::from_statements(DIALECT, [row.text(0)])
        })),
        Err(QueryError::Server(err)) if err.native_code == Some(ACCESS_DENIED) => {
            Ok(Ddl::Unavailable(DdlGap::NoPrivilege))
        }
        Err(QueryError::Server(err))
            if err.native_code.is_some_and(|code| NO_TABLE.contains(&code)) =>
        {
            Ok(Ddl::Missing)
        }
        Err(err) => Err(err),
    }
}

/// 테이블에 더하는 문장으로 쓴다.
async fn part_ddl(
    conn: &mut ClickHouseConnection,
    schema: &str,
    relation: &str,
    group: ObjectGroup,
    name: &str,
) -> Result<Ddl, QueryError> {
    let Some(created) = created(conn, schema, relation).await? else {
        return Ok(Ddl::Missing);
    };
    if created.sql.is_empty() {
        return Ok(Ddl::Unavailable(DdlGap::NoPrivilege));
    }
    let definition = Definition::parse(&created.sql);
    let found = if group == ObjectGroup::Constraints {
        definition.constraints().find(|part| *part.name == *name)
    } else {
        definition.indexes().find(|part| *part.name == *name)
    };
    Ok(found.map_or(Ddl::Missing, |part| {
        let table = qualified_name(schema, relation, DIALECT);
        Ddl::from_statements(DIALECT, [format!("ALTER TABLE {table} ADD {}", part.whole)])
    }))
}

pub(crate) async fn relation_details(
    conn: &mut ClickHouseConnection,
    schema: &str,
    relation: &str,
) -> Result<Option<RelationDetails>, QueryError> {
    let sql = format!(
        "SELECT {KIND_FIELDS}, engine_full, create_table_query, comment, \
                toInt64(total_rows), toInt64(total_bytes) \
         FROM system.tables WHERE {}",
        table_of(schema, relation)
    );
    let rows = ask(conn, &sql).await?;
    let Some(table) = rows.first() else {
        return Ok(None);
    };
    let create = table.text(3);
    let definition = Definition::parse(&create);
    let count = |at| table.number(at).and_then(|count| u64::try_from(count).ok());
    let sizes = match count(6) {
        Some(total) if relation_kind(table, 0) != RelationKind::View => {
            let indexes = if definition.indexes().next().is_some() {
                index_bytes(conn, schema, relation).await?
            } else {
                Some(0)
            };
            indexes.map(|indexes| RelationSizes {
                table: total.saturating_sub(indexes),
                indexes,
                total,
            })
        }
        _ => None,
    };

    let sql = format!(
        "SELECT {COLUMN_FIELDS}, {DETAIL_FIELDS} FROM system.columns WHERE {} ORDER BY position",
        columns_of(schema, relation)
    );
    let columns = ask(conn, &sql).await?;
    Ok(Some(RelationDetails {
        columns: columns.iter().map(|row| column_detail(row, 0)).collect(),
        estimated_rows: count(5),
        sizes,
        storage: storage(table, &definition),
        comment: table.filled(4),
    }))
}

/// 엔진과 그 설정(파티션, 정렬 키, TTL). 엔진이 없는 뷰와 딕셔너리는 정의에 적힌 설정이다.
fn storage(table: &Row, definition: &Definition<'_>) -> Option<Box<str>> {
    let options = || {
        let options = definition.options()?;
        Some(options.strip_prefix("ENGINE = ").unwrap_or(&options).into())
    };
    match relation_kind(table, 0) {
        RelationKind::View => None,
        RelationKind::Table => table.filled(2).or_else(|| table.filled(0)),
        _ => options(),
    }
}

/// 데이터 건너뛰기 인덱스가 디스크에서 차지하는 바이트. 이 표를 읽을 권한이 없으면 `None`이다.
async fn index_bytes(
    conn: &mut ClickHouseConnection,
    schema: &str,
    relation: &str,
) -> Result<Option<u64>, QueryError> {
    let sql = format!(
        "SELECT toInt64(sum(data_compressed_bytes + marks_bytes)) \
         FROM system.data_skipping_indices WHERE {}",
        columns_of(schema, relation)
    );
    match ask(conn, &sql).await {
        Ok(rows) => Ok(rows
            .first()
            .and_then(|row| row.number(0))
            .and_then(|bytes| u64::try_from(bytes).ok())),
        Err(QueryError::Server(err)) if err.native_code == Some(ACCESS_DENIED) => Ok(None),
        Err(err) => Err(err),
    }
}

/// `at`부터 [`COLUMN_FIELDS`]와 [`DETAIL_FIELDS`]인 줄의 열.
pub(crate) fn column_detail(row: &Row, at: usize) -> ColumnDetail {
    let expression = row.text(at + 5);
    let source = match &*row.text(at + 4) {
        "DEFAULT" => Some(ColumnSource::Default(expression)),
        // 넣을 때만 있고 저장하지 않는 열이다. 넣는 값의 기본값으로 보인다.
        "EPHEMERAL" => Some(ColumnSource::Default(
            format!("EPHEMERAL {expression}").trim_end().into(),
        )),
        kind @ ("MATERIALIZED" | "ALIAS") => Some(ColumnSource::Generated {
            expression,
            stored: kind == "MATERIALIZED",
        }),
        _ => None,
    };
    ColumnDetail {
        meta: column_meta(row, at),
        source,
        comment: row.filled(at + 6),
    }
}
