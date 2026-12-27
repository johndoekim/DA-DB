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
    ChunkLimit, ColumnFill, ColumnKey, ColumnMeta, Connection, ConstraintKind, Execution,
    ForeignTarget, FoundKind, FoundName, GroupParent, IndexKey, LinkRow, NameQuery, NameScope,
    Nullability, ObjectDetail, ObjectGroup, ObjectInfo, ObjectScope, QueryError, ReferencingKey,
    RelationInfo, RelationKind, RoutineKind, SchemaInfo, SchemaMap, TriggerEvent, TriggerTiming,
    Value, links_of, rank_names, sort_objects, tr,
};

use crate::connection::MySqlConnection;
use crate::error::unexpected;
use crate::handshake::Flavor;

/// 트리에 보이지 않는 시스템 DB.
///
/// MariaDB 서버의 `information_schema` 이름 열은 대소문자를 무시해 견주므로, 대소문자만 다른 이름(`R`, `r`)은 순서가
/// 정해지지 않아 읽을 때마다 바뀔 수 있다. 바이트 순서로 한 번 더 늘어놓아 트리의 순서를 고정한다(관계도 같다).
const SCHEMAS_SQL: &str = "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA \
     WHERE SCHEMA_NAME NOT IN ('mysql', 'information_schema', 'performance_schema', 'sys') \
     ORDER BY SCHEMA_NAME, CAST(SCHEMA_NAME AS BINARY)";

const SEARCH_PATH_SQL: &str = "SELECT DATABASE()";

const ROWS: ChunkLimit = ChunkLimit {
    rows: 1_000,
    bytes: 4 * 1024 * 1024,
};

/// 이름을 SQL에 넣을 리터럴.
pub(crate) fn name_literal(name: &str) -> String {
    collated_literal(name, "utf8mb4_bin")
}

fn collated_literal(text: &str, collation: &str) -> String {
    let mut hex = String::with_capacity(text.len() * 2);
    for byte in text.bytes() {
        let _ = write!(hex, "{byte:02X}");
    }
    format!("CONVERT(X'{hex}' USING utf8mb4) COLLATE {collation}")
}

/// 이름 찾기(#168)의 `WHERE` 뒤. `schema`와 `name`은 스키마와 이름의 칸이다. 시스템 DB는 [`SCHEMAS_SQL`]처럼 뺀다.
///
/// `information_schema`의 이름 칸은 서버와 버전마다 정렬이 다르고 어떤 것은 정렬을 못 박아 두었다. 같은 정렬로 바꿔 견준다.
fn named_like(schema: &str, name: &str, query: NameQuery<'_>) -> String {
    const COLLATION: &str = "utf8mb4_general_ci";
    let text = collated_literal(query.text, COLLATION);
    let name = format!("CONVERT({name} USING utf8mb4) COLLATE {COLLATION}");
    let limit = query.limit;
    format!(
        "{schema} NOT IN ('mysql', 'information_schema', 'performance_schema', 'sys') \
         AND LOCATE({text}, {name}) > 0 \
         ORDER BY CASE WHEN {name} = {text} THEN 0 WHEN LOCATE({text}, {name}) = 1 THEN 1 ELSE 2 END, \
                  {name}, {schema} \
         LIMIT {limit}"
    )
}

fn relations_sql(schema: &str) -> String {
    format!(
        "SELECT TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES \
         WHERE TABLE_SCHEMA = {} ORDER BY TABLE_NAME, CAST(TABLE_NAME AS BINARY)",
        name_literal(schema)
    )
}

fn columns_sql(schema: &str, relation: &str) -> String {
    format!(
        "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_KEY, EXTRA \
         FROM information_schema.COLUMNS \
         WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {} ORDER BY ORDINAL_POSITION",
        name_literal(schema),
        name_literal(relation)
    )
}

/// 결과의 모든 행을 글자로 받는다. NULL은 `None`이다.
pub(crate) async fn text_rows(
    conn: &mut MySqlConnection,
    sql: &str,
) -> Result<Vec<TextRow>, QueryError> {
    let Execution::Rows(mut stream) = conn.execute(sql).await? else {
        return Err(unexpected(tr!(
            "조회 결과에 열이 없습니다",
            "The query result has no columns"
        )));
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
        Value::Text(text) | Value::Decimal(text) => Some(text.clone()),
        Value::Bytes(bytes) => Some(String::from_utf8_lossy(bytes).into()),
        Value::Int(number) => Some(number.to_string().into()),
        other => Some(format!("{other:?}").into()),
    }
}

pub(crate) fn cell(row: &[Option<Box<str>>], index: usize) -> Option<&str> {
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
pub(crate) fn relation_kind(table_type: &str) -> Option<RelationKind> {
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
        .filter_map(|row| column_meta(row, cell(row, 4).unwrap_or_default()))
        .collect())
}

/// 이름 찾기(#168). 종류마다 따로 묻는다. 한 문장으로 이으면 `information_schema`의 칸마다 정렬이 달라 서버가 거절할 수
/// 있다.
pub(crate) async fn find_names(
    conn: &mut MySqlConnection,
    query: NameQuery<'_>,
) -> Result<Vec<FoundName>, QueryError> {
    let relations = format!(
        "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES WHERE {}",
        named_like("TABLE_SCHEMA", "TABLE_NAME", query)
    );
    let mut found: Vec<FoundName> = text_rows(conn, &relations)
        .await?
        .iter()
        .filter_map(|row| {
            let kind = relation_kind(cell(row, 2).unwrap_or_default())?;
            found_name(row, FoundKind::Relation(kind))
        })
        .collect();

    // MariaDB의 `PACKAGE`는 함수도 프로시저도 아니다. 같은 스키마에 이름이 하나라 인자는 필요 없다.
    let routines = format!(
        "SELECT ROUTINE_SCHEMA, ROUTINE_NAME, ROUTINE_TYPE FROM information_schema.ROUTINES \
         WHERE ROUTINE_TYPE IN ('FUNCTION', 'PROCEDURE') AND {}",
        named_like("ROUTINE_SCHEMA", "ROUTINE_NAME", query)
    );
    found.extend(text_rows(conn, &routines).await?.iter().filter_map(|row| {
        let kind = match cell(row, 2) {
            Some("PROCEDURE") => RoutineKind::Procedure,
            _ => RoutineKind::Function,
        };
        let arguments = None;
        found_name(row, FoundKind::Routine { kind, arguments })
    }));

    let columns = format!(
        "SELECT TABLE_SCHEMA, COLUMN_NAME, TABLE_NAME, COLUMN_TYPE FROM information_schema.COLUMNS \
         WHERE {}",
        named_like("TABLE_SCHEMA", "COLUMN_NAME", query)
    );
    let columns = text_rows(conn, &columns).await?;
    if !columns.is_empty() {
        let views = views(conn).await?;
        found.extend(columns.iter().filter_map(|row| {
            let (schema, relation) = (cell(row, 0)?, cell(row, 2)?);
            let is_view = views
                .iter()
                .any(|view| cell(view, 0) == Some(schema) && cell(view, 1) == Some(relation));
            let column = FoundKind::Column {
                relation: relation.into(),
                relation_kind: if is_view {
                    RelationKind::View
                } else {
                    RelationKind::Table
                },
                type_name: cell(row, 3).unwrap_or_default().into(),
            };
            found_name(row, column)
        }));
    }
    rank_names(&mut found, query);
    Ok(found)
}

/// 모든 뷰의 스키마와 이름. `information_schema.COLUMNS`는 테이블의 열인지 뷰의 열인지 알려 주지 않는다. `TABLES`와 이으면
/// 옛 서버가 테이블마다 파일을 다시 연다.
async fn views(conn: &mut MySqlConnection) -> Result<Vec<TextRow>, QueryError> {
    let sql = "SELECT TABLE_SCHEMA, TABLE_NAME FROM information_schema.TABLES \
               WHERE TABLE_TYPE = 'VIEW'";
    text_rows(conn, sql).await
}

/// 앞 두 칸이 스키마와 이름인 줄.
fn found_name(row: &[Option<Box<str>>], kind: FoundKind) -> Option<FoundName> {
    Some(FoundName {
        schema: cell(row, 0)?.into(),
        name: cell(row, 1)?.into(),
        kind,
    })
}

/// `COLUMN_NAME`, `COLUMN_TYPE`, `IS_NULLABLE`, `COLUMN_KEY`로 시작하는 줄의 열 정보. 관계 정보(`ddl.rs`)도 쓴다.
///
/// `extra`는 `EXTRA` 칸이다. 식으로 된 기본값의 `DEFAULT_GENERATED`는 값을 줄 수 있는 열이라 계산하는 열이 아니다.
pub(crate) fn column_meta(row: &[Option<Box<str>>], extra: &str) -> Option<ColumnMeta> {
    let extra = extra.to_ascii_lowercase();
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
        fill: ColumnFill::from_server(
            [
                "auto_increment",
                "virtual generated",
                "stored generated",
                "persistent generated",
            ]
            .iter()
            .any(|word| extra.contains(word)),
        ),
    })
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

/// 묶음마다 이름의 범위(#69 수행계획서 3.5절). 루틴·시퀀스·트리거는 DB(스키마) 안에서 하나고, 인덱스와 제약은
/// 테이블마다 따로다(`ALTER TABLE … DROP INDEX 이름`). MariaDB 서버도 같다.
pub(crate) fn name_scope(group: ObjectGroup) -> NameScope {
    match group {
        ObjectGroup::Functions
        | ObjectGroup::Procedures
        | ObjectGroup::Sequences
        | ObjectGroup::Triggers => NameScope::Schema,
        ObjectGroup::Constraints | ObjectGroup::Indexes => NameScope::Relation,
    }
}

/// 부모마다 트리에 보일 묶음(#68 수행계획서 3.2절). 시퀀스는 MariaDB 서버에만 있다. 뷰에는 트리거를 걸 수 없다.
pub(crate) fn object_groups(flavor: Flavor, parent: GroupParent) -> &'static [ObjectGroup] {
    match (parent, flavor) {
        (GroupParent::Schema, Flavor::MySql) => &[ObjectGroup::Functions, ObjectGroup::Procedures],
        (GroupParent::Schema, Flavor::MariaDb) => &[
            ObjectGroup::Functions,
            ObjectGroup::Procedures,
            ObjectGroup::Sequences,
        ],
        (GroupParent::Relation(RelationKind::Table), _) => &[
            ObjectGroup::Constraints,
            ObjectGroup::Indexes,
            ObjectGroup::Triggers,
        ],
        // 뷰와, 이 서버에 없는 관계 종류.
        (GroupParent::Relation(_), _) => &[],
    }
}

/// 스키마 안의 함수나 프로시저와 그 매개변수. 매개변수가 없는 것도 한 줄 나오게 `LEFT JOIN`한다. 함수의 반환 값
/// (`ORDINAL_POSITION` 0)은 뺀다.
///
/// 두 표의 스키마 열끼리 잇지 않고 둘 다 이름 리터럴과 비교한다. MariaDB 서버의 `information_schema` 열은 대소문자를
/// 무시하는 정렬이라, 열끼리 이으면 대소문자만 다른 DB(`R`, `r`)의 같은 이름 함수 인자가 섞인다.
fn routines_sql(schema: &str, routine_type: &str) -> String {
    let schema = name_literal(schema);
    format!(
        "SELECT r.ROUTINE_NAME, p.PARAMETER_MODE, p.PARAMETER_NAME, p.DTD_IDENTIFIER \
         FROM information_schema.ROUTINES r \
         LEFT JOIN information_schema.PARAMETERS p \
           ON p.SPECIFIC_SCHEMA = {schema} AND p.SPECIFIC_NAME = r.SPECIFIC_NAME \
          AND p.ROUTINE_TYPE = r.ROUTINE_TYPE AND p.ORDINAL_POSITION > 0 \
         WHERE r.ROUTINE_SCHEMA = {schema} AND r.ROUTINE_TYPE = '{routine_type}' \
         ORDER BY r.ROUTINE_NAME, p.ORDINAL_POSITION"
    )
}

fn sequences_sql(schema: &str) -> String {
    format!(
        "SELECT TABLE_NAME FROM information_schema.TABLES \
         WHERE TABLE_SCHEMA = {} AND TABLE_TYPE = 'SEQUENCE'",
        name_literal(schema)
    )
}

/// 서버가 인덱스의 식(`STATISTICS.EXPRESSION` 열)을 알려 주는지.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IndexExpressions {
    Listed,
    Absent,
}

impl IndexExpressions {
    /// 식 인덱스는 MySQL 8.0.13부터이고 그때 `STATISTICS.EXPRESSION` 열이 생겼다. MariaDB 서버에는 식 인덱스도 그
    /// 열도 없다.
    pub(crate) fn of(flavor: Flavor, version: (u16, u16, u16)) -> Self {
        if flavor == Flavor::MySql && version >= (8, 0, 13) {
            Self::Listed
        } else {
            Self::Absent
        }
    }
}

/// 인덱스의 열. 식 인덱스는 `COLUMN_NAME`이 NULL이고 `EXPRESSION`에 식이 든다. 그 열이 없는 서버에서는 NULL을
/// 고른다.
fn indexes_sql(expressions: IndexExpressions, schema: &str, relation: &str) -> String {
    let expression = match expressions {
        IndexExpressions::Listed => "EXPRESSION",
        IndexExpressions::Absent => "NULL",
    };
    format!(
        "SELECT INDEX_NAME, NON_UNIQUE, COLUMN_NAME, {expression} \
         FROM information_schema.STATISTICS \
         WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {} \
         ORDER BY INDEX_NAME, SEQ_IN_INDEX",
        name_literal(schema),
        name_literal(relation)
    )
}

/// 제약과 그 열.
///
/// 외래 키의 열은 `KEY_COLUMN_USAGE`에서 읽는다. 거기에는 제약 종류가 없어 이름으로 잇는데, 종류가 다른 제약은 이름이
/// 같을 수 있다(외래 키와 그 유일 인덱스, MySQL 서버의 검사 제약과 인덱스). 그래서 대상 테이블이 있는 줄을 외래 키에만
/// 잇는다.
///
/// 기본 키와 유일 제약의 열은 같은 이름의 인덱스(`STATISTICS`)에서 읽는다. MySQL 서버는 `KEY_COLUMN_USAGE`에 함수 키
/// 부분(`UNIQUE (a, (lower(b)))`의 `lower(b)`)을 넣지 않아(8.4·9.7에서 확인, #70) 열이 실제보다 적어 보인다. 셀 편집은
/// 유일 제약을 행을 가리키는 키로 쓰므로 모자란 열 목록은 다른 행을 가리킨다. 인덱스에서는 함수 키 부분이 식 글자로
/// 온다([`indexes_sql`]와 같다). 검사 제약은 열이 없어 잇지 않는다.
///
/// 스키마와 테이블은 열끼리 잇지 않고 이름 리터럴과 비교한다([`routines_sql`]와 같은 까닭).
fn constraints_sql(expressions: IndexExpressions, schema: &str, relation: &str) -> String {
    let schema = name_literal(schema);
    let relation = name_literal(relation);
    let expression = match expressions {
        IndexExpressions::Listed => "s.EXPRESSION",
        IndexExpressions::Absent => "NULL",
    };
    format!(
        "SELECT tc.CONSTRAINT_NAME, tc.CONSTRAINT_TYPE, \
                COALESCE(k.COLUMN_NAME, s.COLUMN_NAME, {expression}), \
                k.REFERENCED_TABLE_SCHEMA, k.REFERENCED_TABLE_NAME, k.REFERENCED_COLUMN_NAME \
         FROM information_schema.TABLE_CONSTRAINTS tc \
         LEFT JOIN information_schema.KEY_COLUMN_USAGE k \
           ON tc.CONSTRAINT_TYPE = 'FOREIGN KEY' \
          AND k.CONSTRAINT_SCHEMA = {schema} AND k.CONSTRAINT_NAME = tc.CONSTRAINT_NAME \
          AND k.TABLE_SCHEMA = {schema} AND k.TABLE_NAME = {relation} \
          AND k.REFERENCED_TABLE_NAME IS NOT NULL \
         LEFT JOIN information_schema.STATISTICS s \
           ON tc.CONSTRAINT_TYPE IN ('PRIMARY KEY', 'UNIQUE') \
          AND s.TABLE_SCHEMA = {schema} AND s.TABLE_NAME = {relation} \
          AND s.INDEX_NAME = tc.CONSTRAINT_NAME \
         WHERE tc.TABLE_SCHEMA = {schema} AND tc.TABLE_NAME = {relation} \
         ORDER BY tc.CONSTRAINT_NAME, tc.CONSTRAINT_TYPE, k.ORDINAL_POSITION, s.SEQ_IN_INDEX"
    )
}

/// 관계를 참조하는 외래 키의 열(#158). 외래 키의 이름은 스키마 안에서 하나다.
fn referencing_sql(schema: &str, relation: &str) -> String {
    format!(
        "SELECT TABLE_SCHEMA, TABLE_NAME, CONSTRAINT_NAME, COLUMN_NAME, REFERENCED_COLUMN_NAME \
         FROM information_schema.KEY_COLUMN_USAGE \
         WHERE REFERENCED_TABLE_SCHEMA = {} AND REFERENCED_TABLE_NAME = {} \
         ORDER BY TABLE_SCHEMA, TABLE_NAME, CONSTRAINT_NAME, ORDINAL_POSITION",
        name_literal(schema),
        name_literal(relation)
    )
}

fn triggers_sql(schema: &str, relation: &str) -> String {
    format!(
        "SELECT TRIGGER_NAME, ACTION_TIMING, EVENT_MANIPULATION FROM information_schema.TRIGGERS \
         WHERE EVENT_OBJECT_SCHEMA = {} AND EVENT_OBJECT_TABLE = {} \
         ORDER BY TRIGGER_NAME",
        name_literal(schema),
        name_literal(relation)
    )
}

pub(crate) async fn objects(
    conn: &mut MySqlConnection,
    index_expressions: IndexExpressions,
    scope: ObjectScope<'_>,
    group: ObjectGroup,
) -> Result<Vec<ObjectInfo>, QueryError> {
    let mut found = match (scope, group) {
        (ObjectScope::Schema(schema), ObjectGroup::Functions) => routines_from(
            &text_rows(conn, &routines_sql(schema, "FUNCTION")).await?,
            RoutineKind::Function,
        ),
        (ObjectScope::Schema(schema), ObjectGroup::Procedures) => routines_from(
            &text_rows(conn, &routines_sql(schema, "PROCEDURE")).await?,
            RoutineKind::Procedure,
        ),
        // MySQL 서버에는 시퀀스가 없어 빈 목록이다(트리는 묶음 표를 보고 부르지 않는다).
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
        (ObjectScope::Relation { schema, relation }, ObjectGroup::Constraints) => constraints_from(
            &text_rows(conn, &constraints_sql(index_expressions, schema, relation)).await?,
        ),
        (ObjectScope::Relation { schema, relation }, ObjectGroup::Indexes) => {
            indexes_from(&text_rows(conn, &indexes_sql(index_expressions, schema, relation)).await?)
        }
        (ObjectScope::Relation { schema, relation }, ObjectGroup::Triggers) => {
            triggers_from(&text_rows(conn, &triggers_sql(schema, relation)).await?)
        }
        // 자리에 없는 묶음(스키마의 인덱스 등)은 빈 목록이다.
        _ => Vec::new(),
    };
    // `information_schema`의 이름 정렬은 대소문자를 무시한다. 바이트 순으로 다시 놓는다.
    sort_objects(&mut found);
    Ok(found)
}

pub(crate) async fn referencing_keys(
    conn: &mut MySqlConnection,
    schema: &str,
    relation: &str,
) -> Result<Vec<ReferencingKey>, QueryError> {
    let rows = text_rows(conn, &referencing_sql(schema, relation)).await?;
    Ok(runs(&rows, |row| {
        Some((cell(row, 0)?, cell(row, 1)?, cell(row, 2)?))
    })
    .into_iter()
    .map(|((schema, relation, _), members)| {
        let columns = |index: usize| {
            members
                .iter()
                .filter_map(|row| cell(row, index))
                .map(Into::into)
                .collect()
        };
        ReferencingKey {
            schema: schema.into(),
            relation: relation.into(),
            columns: columns(3),
            targets: columns(4),
        }
    })
    .collect())
}

/// 스키마의 모든 테이블과 뷰의 열(#173). 앞의 칸은 [`columns_sql`]과 같고 마지막이 테이블이다.
fn map_columns_sql(schema: &str) -> String {
    format!(
        "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_KEY, EXTRA, TABLE_NAME \
         FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = {} ORDER BY ORDINAL_POSITION",
        name_literal(schema)
    )
}

/// 한쪽이 그 스키마에 있는 외래 키의 열(#173).
fn map_links_sql(schema: &str) -> String {
    format!(
        "SELECT CONSTRAINT_NAME, TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME, \
                REFERENCED_TABLE_SCHEMA, REFERENCED_TABLE_NAME, REFERENCED_COLUMN_NAME \
         FROM information_schema.KEY_COLUMN_USAGE \
         WHERE (TABLE_SCHEMA = {schema} OR REFERENCED_TABLE_SCHEMA = {schema}) \
           AND REFERENCED_TABLE_NAME IS NOT NULL \
         ORDER BY TABLE_SCHEMA, TABLE_NAME, CONSTRAINT_NAME, ORDINAL_POSITION",
        schema = name_literal(schema)
    )
}

pub(crate) async fn schema_map(
    conn: &mut MySqlConnection,
    schema: &str,
) -> Result<SchemaMap, QueryError> {
    let relations = relations(conn, schema).await?;
    let columns = text_rows(conn, &map_columns_sql(schema)).await?;
    let columns = columns.iter().filter_map(|row| {
        let extra = cell(row, 4).unwrap_or_default();
        Some((cell(row, 5)?.into(), column_meta(row, extra)?))
    });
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
            // 외래 키의 이름은 스키마 안에서 하나다. MariaDB 12부터는 테이블 안에서 하나다.
            key: (cell(row, 1)?, cell(row, 2)?, cell(row, 0)?),
            from: end(1)?,
            to: end(4)?,
        })
    }));
    Ok(SchemaMap::of(relations, columns, links))
}

pub(crate) type TextRow = Vec<Option<Box<str>>>;

/// 같은 열쇠가 이어진 줄끼리 묶는다. 조회가 열쇠 순으로 정렬해 두었다.
pub(crate) fn runs<'a, K: PartialEq>(
    rows: &'a [TextRow],
    key: impl Fn(&'a TextRow) -> Option<K>,
) -> Vec<(K, Vec<&'a TextRow>)> {
    let mut found: Vec<(K, Vec<&TextRow>)> = Vec::new();
    for row in rows {
        let Some(this) = key(row) else {
            continue;
        };
        match found.last_mut() {
            Some((last, members)) if *last == this => members.push(row),
            _ => found.push((this, vec![row])),
        }
    }
    found
}

/// 함수·프로시저 줄(이름, 매개변수 방식, 매개변수 이름, 타입)을 객체로. 인자 표기는 `IN n int, OUT s varchar(20)`처럼
/// 방식, 이름, 타입을 띄어 쓴다. 함수의 매개변수는 늘 `IN`이라(서버는 그래도 알려 준다) 방식을 뺀다.
fn routines_from(rows: &[TextRow], kind: RoutineKind) -> Vec<ObjectInfo> {
    runs(rows, |row| cell(row, 0))
        .into_iter()
        .map(|(name, members)| {
            let arguments: Vec<String> = members
                .iter()
                .filter(|row| cell(row, 3).is_some())
                .map(|row| {
                    let mode = cell(row, 1).filter(|_| kind == RoutineKind::Procedure);
                    [mode, cell(row, 2), cell(row, 3)]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect();
            ObjectInfo {
                name: Some(name.into()),
                detail: ObjectDetail::Routine {
                    kind,
                    arguments: arguments.join(", ").into(),
                },
            }
        })
        .collect()
}

/// 인덱스 줄(이름, `NON_UNIQUE`, 열, 식)을 객체로. 기본 키 인덱스의 이름은 늘 `PRIMARY`다.
fn indexes_from(rows: &[TextRow]) -> Vec<ObjectInfo> {
    runs(rows, |row| cell(row, 0))
        .into_iter()
        .map(|(name, members)| {
            let key = if name == "PRIMARY" {
                IndexKey::Primary
            } else if members.first().and_then(|row| cell(row, 1)) == Some("0") {
                IndexKey::Unique
            } else {
                IndexKey::Plain
            };
            ObjectInfo {
                name: Some(name.into()),
                detail: ObjectDetail::Index {
                    key,
                    columns: members
                        .iter()
                        .filter_map(|row| cell(row, 2).or_else(|| cell(row, 3)))
                        .map(Into::into)
                        .collect(),
                },
            }
        })
        .collect()
}

/// 제약 줄(이름, 종류, 열, 대상 스키마, 대상 테이블, 대상 열)을 객체로. 종류가 다르면 이름이 같아도 다른 제약이다.
fn constraints_from(rows: &[TextRow]) -> Vec<ObjectInfo> {
    runs(rows, |row| Some((cell(row, 0)?, cell(row, 1)?)))
        .into_iter()
        .filter_map(|((name, kind), members)| {
            let columns = |index: usize| -> Box<[Box<str>]> {
                members
                    .iter()
                    .filter_map(|row| cell(row, index))
                    .map(Into::into)
                    .collect()
            };
            // 기본 키·고유 제약의 열 칸이 빈 줄(식 글자를 읽지 못한 서버)이 있으면 그 제약은 내지 않는다. 열이 모자란
            // 키는 행 하나를 가리키지 못한다(#70 최종 검토).
            let whole = || members.iter().all(|row| cell(row, 2).is_some());
            let kind = match kind {
                "PRIMARY KEY" if whole() => ConstraintKind::PrimaryKey,
                "UNIQUE" if whole() => ConstraintKind::Unique,
                "FOREIGN KEY" => {
                    let first = members.first()?;
                    ConstraintKind::ForeignKey(ForeignTarget {
                        schema: cell(first, 3)?.into(),
                        relation: cell(first, 4)?.into(),
                        columns: columns(5),
                    })
                }
                "CHECK" => ConstraintKind::Check,
                _ => return None,
            };
            Some(ObjectInfo {
                name: Some(name.into()),
                detail: ObjectDetail::Constraint {
                    kind,
                    columns: columns(2),
                },
            })
        })
        .collect()
}

/// 트리거 줄(이름, 때, 사건)을 객체로. 사건은 줄마다 하나지만, 한 트리거가 여러 줄이거나 한 칸에 여럿이어도
/// 모은다.
fn triggers_from(rows: &[TextRow]) -> Vec<ObjectInfo> {
    runs(rows, |row| cell(row, 0))
        .into_iter()
        .filter_map(|(name, members)| {
            let timing = match members.first().and_then(|row| cell(row, 1))? {
                "BEFORE" => TriggerTiming::Before,
                "AFTER" => TriggerTiming::After,
                _ => return None,
            };
            let mut events: Vec<TriggerEvent> = members
                .iter()
                .filter_map(|row| cell(row, 2))
                .flat_map(|text| text.split(|c: char| !c.is_ascii_alphabetic()))
                .filter_map(trigger_event)
                .collect();
            events.sort_unstable();
            events.dedup();
            Some(ObjectInfo {
                name: Some(name.into()),
                detail: ObjectDetail::Trigger {
                    timing,
                    events: events.into(),
                },
            })
        })
        .collect()
}

fn trigger_event(word: &str) -> Option<TriggerEvent> {
    match word {
        "INSERT" => Some(TriggerEvent::Insert),
        "UPDATE" => Some(TriggerEvent::Update),
        "DELETE" => Some(TriggerEvent::Delete),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{
        ConstraintKind, ForeignTarget, GroupParent, IndexKey, NameScope, ObjectDetail, ObjectGroup,
        ObjectInfo, RelationKind, RoutineKind, TriggerEvent, TriggerTiming,
    };

    use super::{
        IndexExpressions, TextRow, constraints_from, indexes_from, name_literal, name_scope,
        object_groups, relation_kind, routines_from, triggers_from,
    };

    /// #69 수행계획서 3.5절의 MySQL·MariaDB 줄.
    #[test]
    fn name_scopes_follow_mysql_namespaces() {
        use ObjectGroup::{Constraints, Functions, Indexes, Procedures, Sequences, Triggers};
        for group in [Functions, Procedures, Sequences, Triggers] {
            assert_eq!(name_scope(group), NameScope::Schema, "{group:?}");
        }
        for group in [Constraints, Indexes] {
            assert_eq!(name_scope(group), NameScope::Relation, "{group:?}");
        }
    }
    use crate::handshake::Flavor;

    fn rows(cells: &[&[Option<&str>]]) -> Vec<TextRow> {
        cells
            .iter()
            .map(|row| row.iter().map(|cell| cell.map(Into::into)).collect())
            .collect()
    }

    fn texts(items: &[&str]) -> Box<[Box<str>]> {
        items.iter().map(|item| (*item).into()).collect()
    }

    #[test]
    fn flavor_comes_from_server_version() {
        assert_eq!(Flavor::of(b"9.7.0"), Flavor::MySql);
        assert_eq!(Flavor::of(b"8.4.6-log"), Flavor::MySql);
        assert_eq!(Flavor::of(b"11.8.2-MariaDB-ubu2404"), Flavor::MariaDb);
        assert_eq!(Flavor::of(b"5.5.5-10.11.6-MariaDB-log"), Flavor::MariaDb);
    }

    #[test]
    fn index_expressions_start_at_mysql_8_0_13() {
        use IndexExpressions::{Absent, Listed};
        assert_eq!(IndexExpressions::of(Flavor::MySql, (5, 7, 44)), Absent);
        assert_eq!(IndexExpressions::of(Flavor::MySql, (8, 0, 12)), Absent);
        assert_eq!(IndexExpressions::of(Flavor::MySql, (8, 0, 13)), Listed);
        assert_eq!(IndexExpressions::of(Flavor::MySql, (9, 7, 0)), Listed);
        assert_eq!(IndexExpressions::of(Flavor::MariaDb, (11, 8, 2)), Absent);
    }

    /// #68 수행계획서 3.2절의 MySQL·MariaDB 줄.
    #[test]
    fn object_groups_follow_flavor_and_relation_kind() {
        use ObjectGroup::{Constraints, Functions, Indexes, Procedures, Sequences, Triggers};
        assert_eq!(
            object_groups(Flavor::MySql, GroupParent::Schema),
            [Functions, Procedures]
        );
        assert_eq!(
            object_groups(Flavor::MariaDb, GroupParent::Schema),
            [Functions, Procedures, Sequences]
        );
        for flavor in [Flavor::MySql, Flavor::MariaDb] {
            assert_eq!(
                object_groups(flavor, GroupParent::Relation(RelationKind::Table)),
                [Constraints, Indexes, Triggers]
            );
            assert_eq!(
                object_groups(flavor, GroupParent::Relation(RelationKind::View)),
                []
            );
        }
    }

    #[test]
    fn function_arguments_drop_the_mode() {
        let found = routines_from(
            &rows(&[
                &[Some("touch"), Some("IN"), Some("a"), Some("int")],
                &[Some("touch"), Some("IN"), Some("s"), Some("varchar(10)")],
            ]),
            RoutineKind::Function,
        );
        assert_eq!(
            found,
            [ObjectInfo {
                name: Some("touch".into()),
                detail: ObjectDetail::Routine {
                    kind: RoutineKind::Function,
                    arguments: "a int, s varchar(10)".into(),
                },
            }]
        );
    }

    #[test]
    fn routine_rows_gather_arguments() {
        let found = routines_from(
            &rows(&[
                &[Some("none"), None, None, None],
                &[Some("reset"), Some("IN"), Some("n"), Some("int")],
                &[Some("reset"), Some("OUT"), Some("m"), Some("varchar(10)")],
            ]),
            RoutineKind::Procedure,
        );
        let arguments: Vec<(&str, &str)> = found
            .iter()
            .map(|object| match &object.detail {
                ObjectDetail::Routine { arguments, .. } => {
                    (object.name.as_deref().unwrap_or_default(), &**arguments)
                }
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            arguments,
            [("none", ""), ("reset", "IN n int, OUT m varchar(10)")]
        );
    }

    #[test]
    fn index_rows_gather_columns_and_key() {
        let found = indexes_from(&rows(&[
            &[Some("PRIMARY"), Some("0"), Some("id"), None],
            &[Some("by_expr"), Some("1"), None, Some("lower(`code`)")],
            &[Some("pair"), Some("0"), Some("a"), None],
            &[Some("pair"), Some("0"), Some("b"), None],
        ]));
        let index = |name: &str, key, columns: &[&str]| ObjectInfo {
            name: Some(name.into()),
            detail: ObjectDetail::Index {
                key,
                columns: texts(columns),
            },
        };
        assert_eq!(
            found,
            [
                index("PRIMARY", IndexKey::Primary, &["id"]),
                index("by_expr", IndexKey::Plain, &["lower(`code`)"]),
                index("pair", IndexKey::Unique, &["a", "b"]),
            ]
        );
    }

    #[test]
    fn constraint_rows_keep_kind_and_targets() {
        let found = constraints_from(&rows(&[
            &[
                Some("fk"),
                Some("FOREIGN KEY"),
                Some("pb"),
                Some("s"),
                Some("p"),
                Some("b"),
            ],
            &[
                Some("fk"),
                Some("FOREIGN KEY"),
                Some("pa"),
                Some("s"),
                Some("p"),
                Some("a"),
            ],
            // 이름이 같아도 종류가 다르면 다른 제약이다.
            &[Some("fk"), Some("UNIQUE"), Some("pb"), None, None, None],
            &[Some("ck"), Some("CHECK"), None, None, None, None],
            &[Some("odd"), Some("SOMETHING"), None, None, None, None],
            // 열 칸이 빈 키 부분이 있는 고유 제약은 내지 않는다(열이 모자란 키가 된다).
            &[Some("uq"), Some("UNIQUE"), Some("a"), None, None, None],
            &[Some("uq"), Some("UNIQUE"), None, None, None, None],
        ]));
        let constraint = |name: &str, kind, columns: &[&str]| ObjectInfo {
            name: Some(name.into()),
            detail: ObjectDetail::Constraint {
                kind,
                columns: texts(columns),
            },
        };
        assert_eq!(
            found,
            [
                constraint(
                    "fk",
                    ConstraintKind::ForeignKey(ForeignTarget {
                        schema: "s".into(),
                        relation: "p".into(),
                        columns: texts(&["b", "a"]),
                    }),
                    &["pb", "pa"]
                ),
                constraint("fk", ConstraintKind::Unique, &["pb"]),
                constraint("ck", ConstraintKind::Check, &[]),
            ]
        );
    }

    #[test]
    fn trigger_rows_map_timing_and_events() {
        let found = triggers_from(&rows(&[
            &[Some("a"), Some("AFTER"), Some("DELETE")],
            &[Some("b"), Some("BEFORE"), Some("UPDATE")],
            &[Some("b"), Some("BEFORE"), Some("INSERT")],
            &[Some("c"), Some("BEFORE"), Some("UPDATE,INSERT")],
            &[Some("d"), Some("SOMETIME"), Some("INSERT")],
        ]));
        let trigger = |name: &str, timing, events: &[TriggerEvent]| ObjectInfo {
            name: Some(name.into()),
            detail: ObjectDetail::Trigger {
                timing,
                events: events.into(),
            },
        };
        assert_eq!(
            found,
            [
                trigger("a", TriggerTiming::After, &[TriggerEvent::Delete]),
                trigger(
                    "b",
                    TriggerTiming::Before,
                    &[TriggerEvent::Insert, TriggerEvent::Update]
                ),
                trigger(
                    "c",
                    TriggerTiming::Before,
                    &[TriggerEvent::Insert, TriggerEvent::Update]
                ),
            ]
        );
    }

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
