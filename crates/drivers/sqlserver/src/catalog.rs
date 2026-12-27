//! 스키마 트리 조회. 모두 카탈로그 뷰(`sys.*`)를 읽는다. 로그인이 볼 수 있는 객체만 나온다.
//!
//! 트리 연결은 커밋하지 않은 카탈로그도 읽는다([`SESSION`]). SQL Server의 카탈로그에는 행 버전이 없어, 다른 연결이 열린 트랜잭션에서
//! 테이블을 만들거나 고치면 그 트랜잭션이 끝날 때까지 목록 조회가 멈춘다. 수동 커밋으로 `CREATE TABLE`을 실행한 사용자는 스스로
//! 트리와 자동완성을 멈추게 된다. 대가로 롤백될 테이블이 잠깐 보일 수 있다.
//!
//! 같은 까닭으로 `OBJECT_ID`, `OBJECT_NAME` 같은 함수는 쓰지 않는다. 격리 수준을 따르지 않고 잠금을 기다린다.

use std::fmt::Write as _;
use std::sync::Arc;

use dadb_core::{
    ChunkLimit, ColumnFill, ColumnInfo, ColumnKey, ColumnMeta, ColumnOrigin, Connection as _,
    ConstraintKind, DatabaseInfo, DescribedStatement, Execution, ForeignTarget, FoundKind,
    FoundName, GroupParent, IndexKey, LinkRow, NameQuery, NameScope, Nullability, ObjectDetail,
    ObjectGroup, ObjectInfo, ObjectScope, OriginName, QueryError, ReferencingKey, RelationInfo,
    RelationKind, RoutineKind, SchemaInfo, SchemaMap, ServerError, SqlDialect, TriggerEvent,
    TriggerTiming, Value, links_of, quote_identifier, rank_names, sort_objects, source_relation,
    tr,
};

use crate::connection::SqlServerConnection;
use crate::error::unexpected;

/// 트리 연결의 설정. 그래도 기다려야 하는 잠금(글이나 크기를 읽는 객체를 지금 고치는 중)은 10초 뒤에 에러로 끝낸다.
pub(crate) const SESSION: &str =
    "SET TRANSACTION ISOLATION LEVEL READ UNCOMMITTED; SET LOCK_TIMEOUT 10000";

const ROWS: ChunkLimit = ChunkLimit {
    rows: 1_000,
    bytes: 4 * 1024 * 1024,
};

/// `sys`, `INFORMATION_SCHEMA`, `guest`와 고정 역할의 스키마(`db_owner` 등, 번호 16384부터)는 뺀다.
const SCHEMAS_SQL: &str = "SELECT name FROM sys.schemas \
     WHERE schema_id NOT IN (2, 3, 4) AND schema_id < 16384 \
     ORDER BY name COLLATE Latin1_General_100_BIN2";

/// 스키마 없이 쓴 이름은 로그인의 기본 스키마 다음 `dbo`(번호 1)에서 찾는다.
const SEARCH_PATH_SQL: &str = "SELECT name FROM sys.schemas WHERE schema_id IN (SCHEMA_ID(), 1) \
     ORDER BY CASE WHEN schema_id = SCHEMA_ID() THEN 0 ELSE 1 END";

/// 글자로 받은 행. NULL은 `None`이다.
pub(crate) type TextRow = Vec<Option<Box<str>>>;

/// 글을 SQL에 넣을 `N'…'` 리터럴. 이름은 서버가 DB의 정렬 규칙으로 견준다. 그 규칙으로 같은 이름은 한 스키마에 둘 있을 수 없어 다른
/// 객체가 걸리지 않는다.
///
/// 서버는 리터럴 안의 `\`와 바로 뒤의 줄바꿈을 함께 지운다. 둘을 한 번 더 쓰면 지운 뒤에 남는다. 프로시저의 인자 자리에는 식을 쓸 수
/// 없어 `CAST(0x… AS nvarchar(max))`로 피하지 못한다.
pub(crate) fn text_literal(text: &str) -> String {
    let text = text
        .replace('\'', "''")
        .replace("\\\r\n", "\\\\\r\n\r\n")
        .replace("\\\n", "\\\\\n\n");
    format!("N'{text}'")
}

/// `o`(`sys.objects`)를 스키마와 이름으로 고르는 조건. `s`는 `sys.schemas`다.
pub(crate) fn object_filter(schema: &str, name: &str) -> String {
    format!(
        "s.name = {} AND o.name = {}",
        text_literal(schema),
        text_literal(name)
    )
}

/// 결과의 모든 행을 글자로 받는다.
pub(crate) async fn text_rows(
    conn: &mut SqlServerConnection,
    sql: &str,
) -> Result<Vec<TextRow>, QueryError> {
    let Execution::Rows(mut stream) = conn.execute(sql).await? else {
        return Err(unexpected(tr!(
            "카탈로그 조회 결과에 열이 없습니다",
            "The catalog query result has no columns"
        )));
    };
    let mut rows = Vec::new();
    while let Some(chunk) = stream.next_chunk(ROWS).await? {
        rows.extend(
            (0..chunk.row_count())
                .filter_map(|index| chunk.row(index))
                .map(|row| row.iter().map(text_of).collect::<TextRow>()),
        );
    }
    Ok(rows)
}

fn text_of(value: &Value) -> Option<Box<str>> {
    match value {
        Value::Null => None,
        Value::Text(text) | Value::Decimal(text) => Some(text.clone()),
        Value::Int(number) => Some(number.to_string().into()),
        Value::Bool(flag) => Some(if *flag { "1" } else { "0" }.into()),
        other => Some(format!("{other:?}").into()),
    }
}

pub(crate) fn cell(row: &TextRow, index: usize) -> Option<&str> {
    row.get(index).and_then(Option::as_deref)
}

pub(crate) fn number(row: &TextRow, index: usize) -> i64 {
    cell(row, index)
        .and_then(|text| text.parse().ok())
        .unwrap_or_default()
}

pub(crate) fn flag(row: &TextRow, index: usize) -> bool {
    cell(row, index) == Some("1")
}

async fn schema_names(
    conn: &mut SqlServerConnection,
    sql: &str,
) -> Result<Vec<SchemaInfo>, QueryError> {
    Ok(text_rows(conn, sql)
        .await?
        .iter()
        .filter_map(|row| cell(row, 0))
        .map(|name| SchemaInfo { name: name.into() })
        .collect())
}

pub(crate) async fn schemas(conn: &mut SqlServerConnection) -> Result<Vec<SchemaInfo>, QueryError> {
    schema_names(conn, SCHEMAS_SQL).await
}

/// 들어갈 수 있는 다른 DB. 시스템 DB(번호 1~4)와 배포 DB, 온라인이 아닌 DB는 뺀다. Azure SQL Database는 `master`와 지금 DB만
/// 알려 주어 비어 있다.
const DATABASES_SQL: &str = "SELECT name FROM sys.databases \
     WHERE database_id > 4 AND is_distributor = 0 AND state = 0 AND database_id <> DB_ID() \
       AND HAS_DBACCESS(name) = 1 \
     ORDER BY name COLLATE Latin1_General_100_BIN2";

pub(crate) async fn databases(
    conn: &mut SqlServerConnection,
) -> Result<Vec<DatabaseInfo>, QueryError> {
    Ok(text_rows(conn, DATABASES_SQL)
        .await?
        .iter()
        .filter_map(|row| cell(row, 0))
        .map(|name| DatabaseInfo { name: name.into() })
        .collect())
}

pub(crate) async fn search_path(
    conn: &mut SqlServerConnection,
) -> Result<Vec<SchemaInfo>, QueryError> {
    schema_names(conn, SEARCH_PATH_SQL).await
}

/// 외부 테이블은 2016부터 있다. 안쪽 표에 `is_external`이 없는 서버는 바깥(`missing`)의 같은 이름을 쓴다.
fn relations_sql(schema: &str) -> String {
    format!(
        "SELECT o.name, o.type, x.outside \
         FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
         CROSS JOIN (SELECT 0) missing (is_external) \
         OUTER APPLY (SELECT is_external AS outside FROM sys.tables t \
                      WHERE t.object_id = o.object_id) x \
         WHERE s.name = {} AND o.type IN ('U', 'V', 'ET') AND o.is_ms_shipped = 0 \
         ORDER BY o.name COLLATE Latin1_General_100_BIN2",
        text_literal(schema)
    )
}

/// `row`의 `first`번째 칸부터 놓인 `sys.objects.type`과 외부 테이블 표시로 정한 종류.
pub(crate) fn relation_kind(row: &TextRow, first: usize) -> Option<RelationKind> {
    // `type`은 `char(2)`라 빈칸이 붙어 온다.
    Some(match cell(row, first)?.trim_end() {
        "V" => RelationKind::View,
        _ if flag(row, first + 1) => RelationKind::ForeignTable,
        _ => RelationKind::Table,
    })
}

pub(crate) async fn relations(
    conn: &mut SqlServerConnection,
    schema: &str,
) -> Result<Vec<RelationInfo>, QueryError> {
    Ok(text_rows(conn, &relations_sql(schema))
        .await?
        .iter()
        .filter_map(|row| {
            Some(RelationInfo {
                name: cell(row, 0)?.into(),
                kind: relation_kind(row, 1)?,
            })
        })
        .collect())
}

/// 타입 글을 지을 칸들([`type_text`]이 이 순서로 읽는다). `c`는 타입을 쓰는 것(`sys.columns`, `sys.parameters`)이다.
pub(crate) fn type_cells(c: &str) -> String {
    format!("{TYPE_NAME_CELLS}, {c}.max_length, {c}.precision, {c}.scale")
}

/// [`type_cells`]의 앞 세 칸: 이름, 사용자가 만든 타입인지, 그 스키마. 로그인이 볼 수 없는 타입이면 바탕 타입의 이름이다.
pub(crate) const TYPE_NAME_CELLS: &str = "COALESCE(t.name, tb.name), t.is_user_defined, ts.name";

/// [`type_cells`]가 읽는 표들을 잇는 글. `t`는 타입, `ts`는 그 스키마, `tb`는 바탕 타입이다.
///
/// 사용자가 만든 타입은 그 타입의 권한(`REFERENCES` 등)이 있어야 보인다. 테이블을 읽고 쓸 수 있는 로그인(`db_datareader`,
/// `db_datawriter`)에게도 그 타입의 줄은 없으므로 `LEFT JOIN`으로 잇는다.
pub(crate) fn type_joins(c: &str) -> String {
    format!(
        "LEFT JOIN sys.types t ON t.user_type_id = {c}.user_type_id \
         LEFT JOIN sys.schemas ts ON ts.schema_id = t.schema_id \
         LEFT JOIN sys.types tb ON tb.user_type_id = {c}.system_type_id"
    )
}

/// `row`의 `first`번째 칸부터 놓인 [`type_cells`]로 T-SQL 타입 글을 짓는다. 사용자가 만든 타입은 `스키마.이름`이다. 볼 수 없는
/// 타입은 바탕 타입이고, 바탕이 없으면(테이블 타입, CLR 타입) 볼 수 없다고 적는다.
pub(crate) fn type_text(row: &TextRow, first: usize) -> String {
    let Some(name) = cell(row, first) else {
        return tr!(
            "(볼 권한이 없는 타입)",
            "(type you do not have permission to view)"
        )
        .to_owned();
    };
    if flag(row, first + 1) {
        let schema = cell(row, first + 2).unwrap_or_default();
        return format!(
            "{}.{}",
            quote_identifier(schema, SqlDialect::SqlServer),
            quote_identifier(name, SqlDialect::SqlServer)
        );
    }
    let (length, precision, scale) = (
        number(row, first + 3),
        number(row, first + 4),
        number(row, first + 5),
    );
    let sized = |unit: i64| match length {
        -1 => format!("{name}(max)"),
        bytes => format!("{name}({})", bytes / unit),
    };
    match name {
        "char" | "varchar" | "binary" | "varbinary" => sized(1),
        // 길이는 바이트로 온다.
        "nchar" | "nvarchar" => sized(2),
        "decimal" | "numeric" => format!("{name}({precision},{scale})"),
        "datetime2" | "datetimeoffset" | "time" => format!("{name}({scale})"),
        // 8바이트 머리글 뒤에 4바이트 실수가 이어진다.
        "vector" => format!("{name}({})", (length - 8) / 4),
        _ => name.to_owned(),
    }
}

/// 열 하나: 이름, NULL 여부, 기본 키 여부, 서버가 값을 정하는지, 타입 칸들.
///
/// 서버가 값을 정하는 열은 `IDENTITY`, 계산 열, `rowversion`(시스템 타입 189), 시스템 버전 테이블의 기간 열이다(#157).
/// 기간 열의 표시는 2016부터 있어 [`relations_sql`]처럼 없으면 바깥(`missing`)의 이름을 쓴다. `COLUMNPROPERTY`로 물으면 격리
/// 수준과 상관없이 스키마 잠금을 기다려, 다른 연결이 고치고 커밋하지 않은 테이블에서 멈춘다.
///
/// `filter`는 `o`(`sys.objects`)와 `s`(`sys.schemas`)를 고르는 조건이다. 마지막 칸은 관계의 이름이다.
fn columns_sql(filter: &str) -> String {
    format!(
        "SELECT c.name, c.is_nullable, \
                CASE WHEN EXISTS (SELECT 1 FROM sys.indexes i \
                     JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
                     WHERE i.object_id = c.object_id AND i.is_primary_key = 1 \
                       AND ic.column_id = c.column_id AND ic.key_ordinal > 0) THEN 1 ELSE 0 END, \
                CASE WHEN c.is_identity = 1 OR c.is_computed = 1 OR c.system_type_id = 189 \
                       OR period.kind > 0 THEN 1 ELSE 0 END, \
                {}, o.name \
         FROM sys.columns c JOIN sys.objects o ON o.object_id = c.object_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id {} \
         CROSS JOIN (SELECT 0) missing (generated_always_type) \
         OUTER APPLY (SELECT generated_always_type AS kind FROM sys.columns p \
                      WHERE p.object_id = c.object_id AND p.column_id = c.column_id) period \
         WHERE {filter} AND o.type IN ('U', 'V', 'ET') ORDER BY c.column_id",
        type_cells("c"),
        type_joins("c"),
    )
}

pub(crate) async fn columns(
    conn: &mut SqlServerConnection,
    schema: &str,
    relation: &str,
) -> Result<Vec<ColumnMeta>, QueryError> {
    Ok(
        text_rows(conn, &columns_sql(&object_filter(schema, relation)))
            .await?
            .iter()
            .filter_map(column_meta)
            .collect(),
    )
}

fn column_meta(row: &TextRow) -> Option<ColumnMeta> {
    Some(ColumnMeta {
        name: cell(row, 0)?.into(),
        type_name: type_text(row, 4).into(),
        nullability: if flag(row, 1) {
            Nullability::Nullable
        } else {
            Nullability::NotNull
        },
        key: if flag(row, 2) {
            ColumnKey::Primary
        } else {
            ColumnKey::Plain
        },
        fill: ColumnFill::from_server(flag(row, 3)),
    })
}

/// 이름 찾기(#168)의 `WHERE` 뒤. `name`은 이름의 칸이고 `s`는 `sys.schemas`다. 스키마의 조건은 [`SCHEMAS_SQL`]과 같다.
fn named_like(name: &str, query: NameQuery<'_>) -> String {
    let text = format!("LOWER({})", text_literal(query.text));
    format!(
        "s.schema_id NOT IN (2, 3, 4) AND s.schema_id < 16384 AND o.is_ms_shipped = 0 \
         AND CHARINDEX({text}, LOWER({name})) > 0 \
         ORDER BY CASE WHEN LOWER({name}) = {text} THEN 0 \
                       WHEN CHARINDEX({text}, LOWER({name})) = 1 THEN 1 ELSE 2 END, \
                  {name}, s.name"
    )
}

/// 이름 찾기(#168). 종류마다 따로 묻는다. 외부 테이블은 [`relations_sql`]처럼 가른다.
pub(crate) async fn find_names(
    conn: &mut SqlServerConnection,
    query: NameQuery<'_>,
) -> Result<Vec<FoundName>, QueryError> {
    const OUTSIDE: &str = "CROSS JOIN (SELECT 0) missing (is_external) \
         OUTER APPLY (SELECT is_external AS outside FROM sys.tables t \
                      WHERE t.object_id = o.object_id) x";
    let limit = query.limit;
    let relations = format!(
        "SELECT TOP ({limit}) s.name, o.name, o.type, x.outside \
         FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id {OUTSIDE} \
         WHERE o.type IN ('U', 'V', 'ET') AND {}",
        named_like("o.name", query)
    );
    let mut found: Vec<FoundName> = text_rows(conn, &relations)
        .await?
        .iter()
        .filter_map(|row| found_name(row, FoundKind::Relation(relation_kind(row, 2)?)))
        .collect();

    let routines = format!(
        "SELECT TOP ({limit}) s.name, o.name, o.type \
         FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
         WHERE o.type IN ({FUNCTION_TYPES}, {PROCEDURE_TYPES}) AND {}",
        named_like("o.name", query)
    );
    found.extend(text_rows(conn, &routines).await?.iter().filter_map(|row| {
        let kind = match cell(row, 2)?.trim_end() {
            "P" | "PC" => RoutineKind::Procedure,
            "AF" => RoutineKind::Aggregate,
            _ => RoutineKind::Function,
        };
        // 같은 스키마에 이름이 하나라 인자는 필요 없다.
        let arguments = None;
        found_name(row, FoundKind::Routine { kind, arguments })
    }));

    let columns = format!(
        "SELECT TOP ({limit}) s.name, c.name, o.type, x.outside, o.name, {} \
         FROM sys.columns c JOIN sys.objects o ON o.object_id = c.object_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id {} {OUTSIDE} \
         WHERE o.type IN ('U', 'V', 'ET') AND {}",
        type_cells("c"),
        type_joins("c"),
        named_like("c.name", query)
    );
    found.extend(text_rows(conn, &columns).await?.iter().filter_map(|row| {
        let column = FoundKind::Column {
            relation: cell(row, 4)?.into(),
            relation_kind: relation_kind(row, 2)?,
            type_name: type_text(row, 5).into(),
        };
        found_name(row, column)
    }));
    rank_names(&mut found, query);
    Ok(found)
}

/// 앞 두 칸이 스키마와 이름인 줄.
fn found_name(row: &TextRow, kind: FoundKind) -> Option<FoundName> {
    Some(FoundName {
        schema: cell(row, 0)?.into(),
        name: cell(row, 1)?.into(),
        kind,
    })
}

/// 인덱스 이름은 테이블마다 따로고(`DROP INDEX 이름 ON 테이블`), 제약은 테이블을 고치는 문장 안에서 이름만 쓴다. 나머지는 스키마
/// 안에서 하나다.
pub(crate) fn name_scope(group: ObjectGroup) -> NameScope {
    match group {
        ObjectGroup::Functions
        | ObjectGroup::Procedures
        | ObjectGroup::Sequences
        | ObjectGroup::Triggers => NameScope::Schema,
        ObjectGroup::Constraints | ObjectGroup::Indexes => NameScope::Relation,
    }
}

/// 부모마다 트리에 보일 묶음. 뷰에도 인덱스(인덱싱된 뷰)와 `INSTEAD OF` 트리거가 있다.
pub(crate) fn object_groups(parent: GroupParent) -> &'static [ObjectGroup] {
    match parent {
        GroupParent::Schema => &[
            ObjectGroup::Functions,
            ObjectGroup::Procedures,
            ObjectGroup::Sequences,
        ],
        GroupParent::Relation(RelationKind::Table) => &[
            ObjectGroup::Constraints,
            ObjectGroup::Indexes,
            ObjectGroup::Triggers,
        ],
        GroupParent::Relation(RelationKind::View) => &[ObjectGroup::Indexes, ObjectGroup::Triggers],
        // 외부 테이블과, 이 서버에 없는 관계 종류.
        GroupParent::Relation(_) => &[],
    }
}

/// 함수로 보는 객체 종류(`sys.objects.type`). 스칼라, 인라인과 여러 문장 테이블 함수, CLR 함수, CLR 집계.
const FUNCTION_TYPES: &str = "'FN', 'IF', 'TF', 'FS', 'FT', 'AF'";
/// 프로시저. T-SQL과 CLR.
const PROCEDURE_TYPES: &str = "'P', 'PC'";

/// 스키마 안의 함수나 프로시저와 그 매개변수. 매개변수가 없는 것도 한 줄 나온다. 함수의 반환 값(0번)은 뺀다.
fn routines_sql(schema: &str, types: &str) -> String {
    format!(
        "SELECT o.name, o.type, p.name, p.is_output, p.is_readonly, {} \
         FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
         LEFT JOIN (sys.parameters p {}) ON p.object_id = o.object_id AND p.parameter_id > 0 \
         WHERE s.name = {} AND o.type IN ({types}) AND o.is_ms_shipped = 0 \
         ORDER BY o.name, p.parameter_id",
        type_cells("p"),
        type_joins("p"),
        text_literal(schema)
    )
}

/// `sys.sequences`는 커밋하지 않은 `CREATE SEQUENCE`를 기다린다([`SESSION`]).
fn sequences_sql(schema: &str) -> String {
    format!(
        "SELECT o.name FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
         WHERE s.name = {} AND o.type = 'SO' AND o.is_ms_shipped = 0",
        text_literal(schema)
    )
}

/// 인덱스의 열. 열 저장 인덱스와 XML·공간 인덱스는 키 순서가 없어(`key_ordinal` 0) 놓인 순서로 센다. 클러스터 열 저장 인덱스는
/// 모든 열이라 열을 적지 않는다.
fn indexes_sql(schema: &str, relation: &str) -> String {
    format!(
        "SELECT i.name, i.is_primary_key, i.is_unique, c.name \
         FROM sys.indexes i JOIN sys.objects o ON o.object_id = i.object_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         LEFT JOIN (sys.index_columns ic JOIN sys.columns c \
                    ON c.object_id = ic.object_id AND c.column_id = ic.column_id) \
           ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
          AND (ic.key_ordinal > 0 OR i.type NOT IN (1, 2, 5, 7)) \
         WHERE {} AND o.type IN ('U', 'V') AND i.type > 0 AND i.is_hypothetical = 0 \
         ORDER BY i.name, ic.key_ordinal, ic.index_column_id",
        object_filter(schema, relation)
    )
}

/// 제약과 그 열: 이름, 종류(`PK`, `UQ`, `F`, `C`), 열, 외래 키의 대상 스키마·테이블·열.
///
/// 기본값 제약은 넣지 않는다. 열에 딸린 속성이라 열 정보와 DDL에서 보인다.
fn constraints_sql(schema: &str, relation: &str) -> String {
    let table = object_filter(schema, relation);
    format!(
        "SELECT k.name, k.type, c.name, NULL, NULL, NULL, ic.key_ordinal \
         FROM sys.key_constraints k JOIN sys.objects o ON o.object_id = k.parent_object_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         JOIN sys.index_columns ic ON ic.object_id = k.parent_object_id \
          AND ic.index_id = k.unique_index_id AND ic.key_ordinal > 0 \
         JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
         WHERE {table} \
         UNION ALL \
         SELECT f.name, 'F', c.name, rs.name, r.name, rc.name, fc.constraint_column_id \
         FROM sys.foreign_keys f JOIN sys.objects o ON o.object_id = f.parent_object_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         JOIN sys.foreign_key_columns fc ON fc.constraint_object_id = f.object_id \
         JOIN sys.columns c ON c.object_id = fc.parent_object_id AND c.column_id = fc.parent_column_id \
         JOIN sys.objects r ON r.object_id = f.referenced_object_id \
         JOIN sys.schemas rs ON rs.schema_id = r.schema_id \
         JOIN sys.columns rc ON rc.object_id = fc.referenced_object_id \
          AND rc.column_id = fc.referenced_column_id \
         WHERE {table} \
         UNION ALL \
         SELECT k.name, 'C', c.name, NULL, NULL, NULL, 0 \
         FROM sys.check_constraints k JOIN sys.objects o ON o.object_id = k.parent_object_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         LEFT JOIN sys.columns c ON c.object_id = k.parent_object_id AND c.column_id = k.parent_column_id \
         WHERE {table} \
         ORDER BY 1, 7"
    )
}

/// 관계를 참조하는 외래 키의 열(#158). 외래 키의 번호로 묶는다.
fn referencing_sql(schema: &str, relation: &str) -> String {
    format!(
        "SELECT f.object_id, ps.name, p.name, c.name, rc.name \
         FROM sys.foreign_keys f JOIN sys.objects o ON o.object_id = f.referenced_object_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         JOIN sys.objects p ON p.object_id = f.parent_object_id \
         JOIN sys.schemas ps ON ps.schema_id = p.schema_id \
         JOIN sys.foreign_key_columns fc ON fc.constraint_object_id = f.object_id \
         JOIN sys.columns c ON c.object_id = fc.parent_object_id AND c.column_id = fc.parent_column_id \
         JOIN sys.columns rc ON rc.object_id = fc.referenced_object_id \
          AND rc.column_id = fc.referenced_column_id \
         WHERE {} ORDER BY ps.name, p.name, f.name, f.object_id, fc.constraint_column_id",
        object_filter(schema, relation)
    )
}

fn triggers_sql(schema: &str, relation: &str) -> String {
    format!(
        "SELECT tr.name, tr.is_instead_of_trigger, te.type_desc \
         FROM sys.triggers tr JOIN sys.objects o ON o.object_id = tr.parent_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         JOIN sys.trigger_events te ON te.object_id = tr.object_id \
         WHERE {} AND tr.is_ms_shipped = 0 ORDER BY tr.name",
        object_filter(schema, relation)
    )
}

pub(crate) async fn objects(
    conn: &mut SqlServerConnection,
    scope: ObjectScope<'_>,
    group: ObjectGroup,
) -> Result<Vec<ObjectInfo>, QueryError> {
    let mut found = match (scope, group) {
        (ObjectScope::Schema(schema), ObjectGroup::Functions) => {
            routines_from(&text_rows(conn, &routines_sql(schema, FUNCTION_TYPES)).await?)
        }
        (ObjectScope::Schema(schema), ObjectGroup::Procedures) => {
            routines_from(&text_rows(conn, &routines_sql(schema, PROCEDURE_TYPES)).await?)
        }
        (ObjectScope::Schema(schema), ObjectGroup::Sequences) => {
            text_rows(conn, &sequences_sql(schema))
                .await?
                .iter()
                .filter_map(|row| cell(row, 0))
                .map(|name| ObjectInfo {
                    name: Some(name.into()),
                    detail: ObjectDetail::Sequence,
                })
                .collect()
        }
        (ObjectScope::Relation { schema, relation }, ObjectGroup::Constraints) => {
            constraints_from(&text_rows(conn, &constraints_sql(schema, relation)).await?)
        }
        (ObjectScope::Relation { schema, relation }, ObjectGroup::Indexes) => {
            indexes_from(&text_rows(conn, &indexes_sql(schema, relation)).await?)
        }
        (ObjectScope::Relation { schema, relation }, ObjectGroup::Triggers) => {
            triggers_from(&text_rows(conn, &triggers_sql(schema, relation)).await?)
        }
        // 자리에 없는 묶음(스키마의 인덱스 등)은 빈 목록이다.
        _ => Vec::new(),
    };
    sort_objects(&mut found);
    Ok(found)
}

/// 첫 칸의 이름이 같은 이어진 줄끼리 묶는다. 조회가 이름 순으로 놓아 두었다.
pub(crate) fn by_name(rows: &[TextRow]) -> impl Iterator<Item = (&str, &[TextRow])> {
    rows.chunk_by(|a, b| cell(a, 0) == cell(b, 0))
        .filter_map(|members| Some((cell(members.first()?, 0)?, members)))
}

/// `members`의 `index`번째 칸 가운데 비지 않은 것.
fn names(members: &[TextRow], index: usize) -> Box<[Box<str>]> {
    members
        .iter()
        .filter_map(|row| cell(row, index))
        .map(Into::into)
        .collect()
}

/// 함수·프로시저 줄(이름, 종류, 매개변수 이름, `OUTPUT`, `READONLY`, 타입 칸들)을 객체로. 인자 표기는 만들 때 쓴 글과 같다
/// (`@a int, @b nvarchar(20) OUTPUT`).
fn routines_from(rows: &[TextRow]) -> Vec<ObjectInfo> {
    by_name(rows)
        .map(|(name, members)| {
            let kind = match cell(&members[0], 1).map(str::trim_end) {
                Some("P" | "PC") => RoutineKind::Procedure,
                Some("AF") => RoutineKind::Aggregate,
                _ => RoutineKind::Function,
            };
            let mut arguments = String::new();
            for row in members {
                let Some(parameter) = cell(row, 2) else {
                    continue;
                };
                if !arguments.is_empty() {
                    arguments.push_str(", ");
                }
                let _ = write!(arguments, "{parameter} {}", type_text(row, 5));
                if flag(row, 3) {
                    arguments.push_str(" OUTPUT");
                }
                if flag(row, 4) {
                    arguments.push_str(" READONLY");
                }
            }
            ObjectInfo {
                name: Some(name.into()),
                detail: ObjectDetail::Routine {
                    kind,
                    arguments: arguments.into(),
                },
            }
        })
        .collect()
}

/// 인덱스 줄(이름, 기본 키, 고유, 열)을 객체로.
fn indexes_from(rows: &[TextRow]) -> Vec<ObjectInfo> {
    by_name(rows)
        .map(|(name, members)| {
            let first = &members[0];
            let key = if flag(first, 1) {
                IndexKey::Primary
            } else if flag(first, 2) {
                IndexKey::Unique
            } else {
                IndexKey::Plain
            };
            ObjectInfo {
                name: Some(name.into()),
                detail: ObjectDetail::Index {
                    key,
                    columns: names(members, 3),
                },
            }
        })
        .collect()
}

/// 제약 줄([`constraints_sql`])을 객체로. 제약 이름은 스키마 안에서 하나라 이름으로만 묶는다.
fn constraints_from(rows: &[TextRow]) -> Vec<ObjectInfo> {
    by_name(rows)
        .filter_map(|(name, members)| {
            let first = &members[0];
            let kind = match cell(first, 1)?.trim_end() {
                "PK" => ConstraintKind::PrimaryKey,
                "UQ" => ConstraintKind::Unique,
                "F" => ConstraintKind::ForeignKey(ForeignTarget {
                    schema: cell(first, 3)?.into(),
                    relation: cell(first, 4)?.into(),
                    columns: names(members, 5),
                }),
                "C" => ConstraintKind::Check,
                _ => return None,
            };
            Some(ObjectInfo {
                name: Some(name.into()),
                detail: ObjectDetail::Constraint {
                    kind,
                    columns: names(members, 2),
                },
            })
        })
        .collect()
}

/// 트리거 줄(이름, `INSTEAD OF`, 사건)을 객체로. 한 트리거가 사건마다 한 줄이다.
fn triggers_from(rows: &[TextRow]) -> Vec<ObjectInfo> {
    by_name(rows)
        .map(|(name, members)| {
            let mut events: Vec<TriggerEvent> = members
                .iter()
                .filter_map(|row| match cell(row, 2)? {
                    "INSERT" => Some(TriggerEvent::Insert),
                    "UPDATE" => Some(TriggerEvent::Update),
                    "DELETE" => Some(TriggerEvent::Delete),
                    _ => None,
                })
                .collect();
            events.sort_unstable();
            ObjectInfo {
                name: Some(name.into()),
                detail: ObjectDetail::Trigger {
                    timing: if flag(&members[0], 1) {
                        TriggerTiming::InsteadOf
                    } else {
                        TriggerTiming::After
                    },
                    events: events.into(),
                },
            }
        })
        .collect()
}

pub(crate) async fn referencing_keys(
    conn: &mut SqlServerConnection,
    schema: &str,
    relation: &str,
) -> Result<Vec<ReferencingKey>, QueryError> {
    let rows = text_rows(conn, &referencing_sql(schema, relation)).await?;
    Ok(by_name(&rows)
        .filter_map(|(_, members)| {
            let first = &members[0];
            Some(ReferencingKey {
                schema: cell(first, 1)?.into(),
                relation: cell(first, 2)?.into(),
                columns: names(members, 3),
                targets: names(members, 4),
            })
        })
        .collect())
}

/// 한쪽이 그 스키마에 있는 외래 키의 열(#173).
fn map_links_sql(schema: &str) -> String {
    format!(
        "SELECT f.object_id, ps.name, p.name, c.name, s.name, o.name, rc.name \
         FROM sys.foreign_keys f JOIN sys.objects o ON o.object_id = f.referenced_object_id \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         JOIN sys.objects p ON p.object_id = f.parent_object_id \
         JOIN sys.schemas ps ON ps.schema_id = p.schema_id \
         JOIN sys.foreign_key_columns fc ON fc.constraint_object_id = f.object_id \
         JOIN sys.columns c ON c.object_id = fc.parent_object_id AND c.column_id = fc.parent_column_id \
         JOIN sys.columns rc ON rc.object_id = fc.referenced_object_id \
          AND rc.column_id = fc.referenced_column_id \
         WHERE s.name = {schema} OR ps.name = {schema} \
         ORDER BY ps.name, p.name, f.name, f.object_id, fc.constraint_column_id",
        schema = text_literal(schema)
    )
}

pub(crate) async fn schema_map(
    conn: &mut SqlServerConnection,
    schema: &str,
) -> Result<SchemaMap, QueryError> {
    let relations = relations(conn, schema).await?;
    let filter = format!("s.name = {}", text_literal(schema));
    let columns = text_rows(conn, &columns_sql(&filter)).await?;
    let columns = columns
        .iter()
        .filter_map(|row| Some((cell(row, 10)?.into(), column_meta(row)?)));
    let links = text_rows(conn, &map_links_sql(schema)).await?;
    let links = links_of(links.iter().filter_map(|row| {
        let end = |first: usize| -> Option<[Box<str>; 3]> {
            Some([
                cell(row, first)?.into(),
                cell(row, first + 1)?.into(),
                cell(row, first + 2)?.into(),
            ])
        };
        Some(LinkRow {
            key: number(row, 0),
            from: end(1)?,
            to: end(4)?,
        })
    }));
    Ok(SchemaMap::of(relations, columns, links))
}

/// 결과 열마다 출처를 묻는 조회: 에러 번호와 글, DB, 스키마, 테이블, 열.
///
/// 다음 열에는 스키마를 주지 않아 출처가 없는 것으로 본다.
///
/// - 다른 DB나 연결된 서버의 열.
/// - 문장에 적은 이름(`written`)이 출처 테이블과 같은데 서버는 다른 객체로 푸는 것. 뷰의 열은 그 아래 테이블이 출처로 오므로, 로그인의
///   기본 스키마에 테이블과 이름이 같은 뷰가 있으면 이름만으로는 알 수 없다. 그 뷰가 테이블을 둘 읽으면 다른 행을 고친다.
/// - 값을 가린 열(`MASKED`)인데 이 로그인에게 가린 값만 오는 것. 가린 값은 여러 행이 같아서, 키로 쓰면 다른 행을 고친다.
fn origins_sql(statement: &DescribedStatement) -> String {
    let written =
        source_relation(&statement.sql, SqlDialect::SqlServer).map_or_else(String::new, |name| {
            let name = text_literal(name);
            format!(
                "AND (PARSENAME({name}, 1) <> n.[table] OR OBJECT_ID({name}) = \
                      OBJECT_ID(QUOTENAME(n.[schema]) + N'.' + QUOTENAME(n.[table]))) "
            )
        });
    // 1은 뷰 아래 테이블의 열까지 달라는 뜻이다. 결과에 없는 키 열이 숨긴 열로 따라온다.
    // 이 함수가 주는 이름은 서버의 정렬 규칙을 따른다. DB의 규칙이 다르면 `sys.objects`의 이름과 바로 견줄 수 없다.
    format!(
        "SELECT r.error_number, r.error_message, DB_NAME(), \
                CASE WHEN r.source_server IS NULL AND r.source_database = DB_NAME() {written}\
                      AND NOT EXISTS (\
                         SELECT 1 FROM sys.columns c JOIN sys.objects o ON o.object_id = c.object_id \
                         JOIN sys.schemas s ON s.schema_id = o.schema_id \
                         CROSS JOIN (SELECT 0) missing (is_masked) \
                         CROSS APPLY (SELECT is_masked AS masked FROM sys.columns y \
                                      WHERE y.object_id = c.object_id AND y.column_id = c.column_id) x \
                         WHERE s.name = n.[schema] AND o.name = n.[table] \
                           AND c.name = n.[column] AND x.masked = 1 \
                           AND COALESCE(HAS_PERMS_BY_NAME(QUOTENAME(DB_NAME()), 'DATABASE', 'UNMASK'), 0) = 0 \
                           AND COALESCE(HAS_PERMS_BY_NAME(QUOTENAME(s.name) + N'.' + QUOTENAME(o.name), \
                                        'OBJECT', 'UNMASK', QUOTENAME(c.name), 'COLUMN'), 0) = 0) \
                     THEN n.[schema] END, \
                n.[table], n.[column] \
         FROM sys.dm_exec_describe_first_result_set({}, NULL, 1) r \
         CROSS APPLY (SELECT r.source_schema COLLATE CATALOG_DEFAULT, r.source_table COLLATE CATALOG_DEFAULT, \
                             r.source_column COLLATE CATALOG_DEFAULT) n ([schema], [table], [column]) \
         WHERE DB_ID({}) = DB_ID() AND COALESCE(r.is_hidden, 0) = 0 ORDER BY r.column_ordinal",
        text_literal(&statement.sql),
        text_literal(&statement.database),
    )
}

/// 결과 열마다 출처의 이름. 서버는 결과에 출처를 싣지 않으므로, 실행한 글을 주고 첫 결과의 열이 어디서 오는지 묻는다(실행하지는
/// 않는다).
///
/// 서버가 글을 풀지 못하면(임시 테이블, 다른 DB에서 실행한 글) 출처가 없는 것으로 둔다. 잠금에 걸렸을 때만 에러다.
///
/// 출처에는 DB도 넣는다. 결과를 받은 뒤 에디터가 `USE`로 DB를 바꿨을 수 있다.
pub(crate) async fn column_origins(
    conn: &mut SqlServerConnection,
    columns: &[ColumnInfo],
) -> Result<Vec<Option<OriginName>>, QueryError> {
    const LOCK_TIMEOUT: i32 = 1222;
    let described = |column: &ColumnInfo| match &column.origin {
        Some(ColumnOrigin::Described { statement, column }) => {
            Some((Arc::clone(statement), *column))
        }
        _ => None,
    };
    let unknown = vec![None; columns.len()];
    let Some((statement, _)) = columns.iter().find_map(described) else {
        return Ok(unknown);
    };
    let rows = text_rows(conn, &origins_sql(&statement)).await?;
    for row in &rows {
        let code = cell(row, 0).and_then(|code| code.parse::<i32>().ok());
        if code == Some(LOCK_TIMEOUT) {
            return Err(QueryError::Server(ServerError {
                sqlstate: Box::default(),
                message: cell(row, 1).unwrap_or_default().into(),
                detail: None,
                hint: None,
                position: None,
                native_code: code,
            }));
        }
    }
    if rows.len() != columns.len() {
        return Ok(unknown);
    }
    let name = |row: &TextRow| {
        let origin = OriginName::new(cell(row, 3)?, cell(row, 4)?, cell(row, 5)?);
        Some(origin.in_database(cell(row, 2)?))
    };
    Ok(columns
        .iter()
        .map(|column| rows.get(described(column)?.1).and_then(name))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::{TextRow, text_literal, type_text};

    fn type_of(name: &str, length: i64, precision: i64, scale: i64) -> String {
        let row: TextRow = [
            name,
            "0",
            "sys",
            &length.to_string(),
            &precision.to_string(),
            &scale.to_string(),
        ]
        .map(|cell| Some(cell.into()))
        .into();
        type_text(&row, 0)
    }

    #[test]
    fn types_are_written_as_in_create_table() {
        for (made, expected) in [
            (type_of("int", 4, 10, 0), "int"),
            (type_of("nvarchar", 100, 0, 0), "nvarchar(50)"),
            (type_of("nvarchar", -1, 0, 0), "nvarchar(max)"),
            (type_of("nchar", 20, 0, 0), "nchar(10)"),
            (type_of("varchar", 100, 0, 0), "varchar(100)"),
            (type_of("varbinary", -1, 0, 0), "varbinary(max)"),
            (type_of("decimal", 9, 18, 2), "decimal(18,2)"),
            (type_of("datetime2", 7, 23, 3), "datetime2(3)"),
            (type_of("datetime2", 6, 19, 0), "datetime2(0)"),
            (type_of("float", 8, 53, 0), "float"),
            (type_of("sysname", 256, 0, 0), "sysname"),
            (type_of("xml", -1, 0, 0), "xml"),
            (type_of("vector", 20, 0, 0), "vector(3)"),
        ] {
            assert_eq!(made, expected);
        }
        let alias: TextRow = ["Code", "1", "my app", "10", "0", "0"]
            .map(|cell| Some(cell.into()))
            .into();
        assert_eq!(type_text(&alias, 0), "[my app].Code");
        assert_eq!(type_text(&vec![None; 6], 0), "(볼 권한이 없는 타입)");
    }

    #[test]
    fn literals_survive_the_server() {
        assert_eq!(text_literal("a'b]c\\"), "N'a''b]c\\'");
        // 서버가 `\`와 줄바꿈 한 쌍을 지운다.
        assert_eq!(text_literal("a\\\nb"), "N'a\\\\\n\nb'");
        assert_eq!(text_literal("a\\\r\nb"), "N'a\\\\\r\n\r\nb'");
    }
}
