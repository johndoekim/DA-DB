//! 스키마 트리 조회. 데이터베이스가 화면의 스키마다. `system.tables`와 `system.columns`는 누구나 읽을 수 있고, 서버가 권한이 있는
//! 테이블과 열만 돌려준다.
//!
//! `ClickHouse`의 `SELECT`에서는 별칭이 `WHERE`와 `ORDER BY`의 열 이름까지 이긴다. 여기 문장에는 별칭을 쓰지 않는다.

use dadb_core::{
    ColumnFill, ColumnKey, ColumnMeta, ConstraintKind, FoundKind, FoundName, GroupParent, IndexKey,
    NameQuery, NameScope, Nullability, ObjectDetail, ObjectGroup, ObjectInfo, ObjectScope,
    QueryError, RelationInfo, RelationKind, RoutineKind, SchemaInfo, SchemaMap, rank_names,
    sort_objects,
};

use crate::ask::{Row, ask, literal};
use crate::connection::ClickHouseConnection;
use crate::definition::{Definition, columns as key_columns, index_columns};

/// 트리에 보이지 않는 시스템 데이터베이스. `information_schema`는 이름이 둘이다.
const SYSTEM: &str = "('system', 'information_schema', 'INFORMATION_SCHEMA')";

/// 구체화 뷰가 행을 두려고 스스로 만든 테이블과 이 세션의 임시 테이블은 보이지 않는다. 앞의 것은 뷰와 함께 만들어지고 지워지며, 이름이 뷰의
/// 번호라 알아볼 수도 없다.
pub(crate) const SHOWN: &str = "NOT is_temporary AND NOT startsWith(name, '.inner_id.') \
                     AND NOT startsWith(name, '.inner.') AND NOT startsWith(name, '.tmp.inner')";

/// 열을 읽는 칸. [`column_meta`]의 순서다.
pub(crate) const COLUMN_FIELDS: &str = "name, type, default_kind, is_in_primary_key";

pub(crate) async fn schemas(
    conn: &mut ClickHouseConnection,
) -> Result<Vec<SchemaInfo>, QueryError> {
    let sql = format!("SELECT name FROM system.databases WHERE name NOT IN {SYSTEM} ORDER BY name");
    Ok(ask(conn, &sql).await?.iter().map(schema_info).collect())
}

/// 데이터베이스 없이 쓴 이름을 찾는 곳: 지금 데이터베이스. 지워졌거나 볼 권한이 없으면 빈 목록이다.
pub(crate) async fn search_path(
    conn: &mut ClickHouseConnection,
) -> Result<Vec<SchemaInfo>, QueryError> {
    let sql = "SELECT name FROM system.databases WHERE name = currentDatabase()";
    Ok(ask(conn, sql).await?.iter().map(schema_info).collect())
}

fn schema_info(row: &Row) -> SchemaInfo {
    SchemaInfo { name: row.text(0) }
}

/// 관계의 종류를 정하는 칸. 화면에서 만든 딕셔너리(`CREATE DICTIONARY`)에는 엔진의 글이 없고, 딕셔너리를 읽는 테이블
/// (`ENGINE = Dictionary(…)`)에는 있다. 뒤의 것은 `DROP TABLE`로 지우는 보통 테이블이다.
pub(crate) const KIND_FIELDS: &str = "engine, engine_full = ''";

/// [`KIND_FIELDS`]의 두 칸으로 정하는 종류. 딕셔너리는 다른 곳의 값을 읽어 오므로 외부 테이블로 보인다.
pub(crate) fn relation_kind(row: &Row, at: usize) -> RelationKind {
    match &*row.text(at) {
        "View" | "LiveView" | "WindowView" => RelationKind::View,
        "MaterializedView" => RelationKind::MaterializedView,
        "Dictionary" if row.is(at + 1) => RelationKind::ForeignTable,
        _ => RelationKind::Table,
    }
}

pub(crate) async fn relations(
    conn: &mut ClickHouseConnection,
    schema: &str,
) -> Result<Vec<RelationInfo>, QueryError> {
    let sql = format!(
        "SELECT name, {KIND_FIELDS} FROM system.tables WHERE database = {} AND {SHOWN} ORDER BY name",
        literal(schema)
    );
    let info = |row: &Row| RelationInfo {
        name: row.text(0),
        kind: relation_kind(row, 1),
    };
    Ok(ask(conn, &sql).await?.iter().map(info).collect())
}

pub(crate) async fn columns(
    conn: &mut ClickHouseConnection,
    schema: &str,
    relation: &str,
) -> Result<Vec<ColumnMeta>, QueryError> {
    let sql = format!(
        "SELECT {COLUMN_FIELDS} FROM system.columns WHERE {} ORDER BY position",
        columns_of(schema, relation)
    );
    let rows = ask(conn, &sql).await?;
    Ok(rows.iter().map(|row| column_meta(row, 0)).collect())
}

/// `system.columns`와 다른 카탈로그 표에서 테이블 하나를 고르는 조건.
pub(crate) fn columns_of(schema: &str, relation: &str) -> String {
    format!(
        "database = {} AND table = {}",
        literal(schema),
        literal(relation)
    )
}

/// `at`부터 [`COLUMN_FIELDS`]인 줄의 열.
pub(crate) fn column_meta(row: &Row, at: usize) -> ColumnMeta {
    let type_name = row.text(at + 1);
    ColumnMeta {
        name: row.text(at),
        nullability: nullability(&type_name),
        type_name,
        key: if row.is(at + 3) {
            ColumnKey::Primary
        } else {
            ColumnKey::Plain
        },
        fill: ColumnFill::from_server(matches!(&*row.text(at + 2), "MATERIALIZED" | "ALIAS")),
    }
}

/// NULL을 받는지는 타입에 적혀 있다. 아무 타입이나 담는 두 타입도 NULL을 담는다.
fn nullability(type_name: &str) -> Nullability {
    let inner = type_name
        .strip_prefix("LowCardinality(")
        .unwrap_or(type_name);
    let holds_null = ["Nullable(", "Variant(", "Dynamic"]
        .iter()
        .any(|wrapper| inner.starts_with(wrapper));
    if holds_null {
        Nullability::Nullable
    } else {
        Nullability::NotNull
    }
}

/// 함수는 서버 전체에 하나라 데이터베이스마다 같은 목록이 보인다. 인덱스와 제약은 테이블에만 있다.
pub(crate) fn object_groups(parent: GroupParent) -> &'static [ObjectGroup] {
    match parent {
        GroupParent::Schema => &[ObjectGroup::Functions],
        GroupParent::Relation(RelationKind::Table) => {
            &[ObjectGroup::Constraints, ObjectGroup::Indexes]
        }
        GroupParent::Relation(_) => &[],
    }
}

pub(crate) fn name_scope(group: ObjectGroup) -> NameScope {
    match group {
        ObjectGroup::Functions | ObjectGroup::Procedures => NameScope::Server,
        ObjectGroup::Sequences => NameScope::Schema,
        ObjectGroup::Constraints | ObjectGroup::Indexes | ObjectGroup::Triggers => {
            NameScope::Relation
        }
    }
}

pub(crate) async fn objects(
    conn: &mut ClickHouseConnection,
    scope: ObjectScope<'_>,
    group: ObjectGroup,
) -> Result<Vec<ObjectInfo>, QueryError> {
    let mut found = match (scope, group) {
        (ObjectScope::Schema(_), ObjectGroup::Functions) => functions(conn).await?,
        (
            ObjectScope::Relation { schema, relation },
            ObjectGroup::Constraints | ObjectGroup::Indexes,
        ) => {
            let Some(created) = created(conn, schema, relation).await? else {
                return Ok(Vec::new());
            };
            let definition = Definition::parse(&created.sql);
            if group == ObjectGroup::Constraints {
                constraints(&definition)
            } else {
                indexes(&definition, &created.primary_key)
            }
        }
        // 이 서버에 없거나 자리에 없는 묶음.
        _ => Vec::new(),
    };
    sort_objects(&mut found);
    Ok(found)
}

/// 테이블의 정의.
pub(crate) struct Created {
    /// 볼 권한이 없으면 빈 글이다.
    pub(crate) sql: Box<str>,
    pub(crate) primary_key: Box<str>,
}

pub(crate) async fn created(
    conn: &mut ClickHouseConnection,
    schema: &str,
    relation: &str,
) -> Result<Option<Created>, QueryError> {
    let sql = format!(
        "SELECT create_table_query, primary_key FROM system.tables WHERE {}",
        table_of(schema, relation)
    );
    Ok(ask(conn, &sql).await?.first().map(|row| Created {
        sql: row.text(0),
        primary_key: row.text(1),
    }))
}

/// `system.tables`에서 테이블 하나를 고르는 조건.
pub(crate) fn table_of(schema: &str, relation: &str) -> String {
    format!(
        "database = {} AND name = {}",
        literal(schema),
        literal(relation)
    )
}

/// 검사(`CHECK`)와 가정(`ASSUME`). 가정은 서버가 확인하지 않고 믿는 조건이다.
fn constraints(definition: &Definition<'_>) -> Vec<ObjectInfo> {
    definition
        .constraints()
        .map(|part| ObjectInfo {
            name: Some(part.name),
            detail: ObjectDetail::Constraint {
                kind: ConstraintKind::Check,
                columns: Box::default(),
            },
        })
        .collect()
}

/// 데이터 건너뛰기 인덱스와 기본 키. 기본 키에는 이름이 없고, 고유하다는 뜻도 아니다.
fn indexes(definition: &Definition<'_>, primary_key: &str) -> Vec<ObjectInfo> {
    let index = |name, key, columns| ObjectInfo {
        name,
        detail: ObjectDetail::Index { key, columns },
    };
    let primary = Some(key_columns(primary_key))
        .filter(|columns| !columns.is_empty())
        .map(|columns| index(None, IndexKey::Primary, columns));
    definition
        .indexes()
        .map(|part| index(Some(part.name), IndexKey::Plain, index_columns(part.rest)))
        .chain(primary)
        .collect()
}

/// 사용자가 만든 함수. 서버에 넣어 둔 실행 파일로 도는 함수(`executable`)도 든다.
const USER_FUNCTIONS: &str = "FROM system.functions WHERE origin != 'System'";

async fn functions(conn: &mut ClickHouseConnection) -> Result<Vec<ObjectInfo>, QueryError> {
    let sql = format!("SELECT name, is_aggregate, create_query {USER_FUNCTIONS}");
    let info = |row: &Row| ObjectInfo {
        name: Some(row.text(0)),
        detail: ObjectDetail::Routine {
            kind: routine_kind(row, 1),
            arguments: lambda_arguments(&row.text(2)),
        },
    };
    Ok(ask(conn, &sql).await?.iter().map(info).collect())
}

fn routine_kind(row: &Row, at: usize) -> RoutineKind {
    if row.is(at) {
        RoutineKind::Aggregate
    } else {
        RoutineKind::Function
    }
}

/// 함수 `name`의 정의. 없으면 `None`이고, 정의를 서버의 설정 파일이 가진 함수면 빈 글이다.
pub(crate) async fn function_sql(
    conn: &mut ClickHouseConnection,
    name: &str,
) -> Result<Option<Box<str>>, QueryError> {
    let sql = format!(
        "SELECT create_query {USER_FUNCTIONS} AND name = {}",
        literal(name)
    );
    Ok(ask(conn, &sql).await?.first().map(|row| row.text(0)))
}

/// `CREATE FUNCTION f AS (a, b) -> a + b`의 `a, b`.
fn lambda_arguments(create: &str) -> Box<str> {
    let Some((head, _)) = create.split_once(" -> ") else {
        return Box::default();
    };
    let arguments = head.rsplit_once(" AS ").map_or("", |(_, found)| found);
    arguments
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(arguments)
        .into()
}

/// 이름 찾기(#168)의 조건과 순서. `name`과 `schema`는 이름과 데이터베이스의 칸이다. 정확히 같은 이름, 그 글로 시작하는 이름, 나머지의
/// 순서로 자른다.
fn named_like(name: &str, schema: Option<&str>, query: NameQuery<'_>) -> String {
    let text = literal(query.text);
    let limit = query.limit;
    let (place, then) = match schema {
        Some(schema) => (
            format!("{schema} NOT IN {SYSTEM} AND "),
            format!(", {schema}"),
        ),
        None => (String::new(), String::new()),
    };
    format!(
        "{place}positionCaseInsensitiveUTF8({name}, {text}) > 0 \
         ORDER BY lowerUTF8({name}) != lowerUTF8({text}), \
                  positionCaseInsensitiveUTF8({name}, {text}) != 1, {name}{then} \
         LIMIT {limit}"
    )
}

pub(crate) async fn find_names(
    conn: &mut ClickHouseConnection,
    query: NameQuery<'_>,
) -> Result<Vec<FoundName>, QueryError> {
    let relations = format!(
        "SELECT database, name, {KIND_FIELDS} FROM system.tables WHERE {SHOWN} AND {}",
        named_like("name", Some("database"), query)
    );
    let mut found: Vec<FoundName> = ask(conn, &relations)
        .await?
        .iter()
        .map(|row| FoundName {
            schema: row.text(0),
            name: row.text(1),
            kind: FoundKind::Relation(relation_kind(row, 2)),
        })
        .collect();

    let functions = format!(
        "SELECT name, is_aggregate {USER_FUNCTIONS} AND {}",
        named_like("name", None, query)
    );
    let functions = ask(conn, &functions).await?;
    if !functions.is_empty()
        && let Some(schema) = home(conn).await?
    {
        found.extend(functions.iter().map(|row| FoundName {
            schema: schema.clone(),
            name: row.text(0),
            kind: FoundKind::Routine {
                kind: routine_kind(row, 1),
                arguments: None,
            },
        }));
    }

    let hidden = SHOWN
        .replace("NOT is_temporary AND ", "")
        .replace("name", "table");
    let columns = format!(
        "SELECT database, name, table, type FROM system.columns WHERE {hidden} AND {}",
        named_like("name", Some("database"), query)
    );
    let columns = ask(conn, &columns).await?;
    if !columns.is_empty() {
        let others = other_kinds(conn).await?;
        found.extend(columns.iter().map(|row| {
            let (schema, relation) = (row.text(0), row.text(2));
            let relation_kind = others
                .iter()
                .find(|(place, name, _)| *place == schema && *name == relation)
                .map_or(RelationKind::Table, |(_, _, kind)| *kind);
            FoundName {
                schema,
                name: row.text(1),
                kind: FoundKind::Column {
                    relation,
                    relation_kind,
                    type_name: row.text(3),
                },
            }
        }));
    }
    rank_names(&mut found, query);
    Ok(found)
}

/// 함수를 찾아 트리에서 보일 데이터베이스. 지금 데이터베이스이고, 트리에 없으면 첫 데이터베이스다.
async fn home(conn: &mut ClickHouseConnection) -> Result<Option<Box<str>>, QueryError> {
    let sql = format!(
        "SELECT name FROM system.databases WHERE name NOT IN {SYSTEM} \
         ORDER BY name != currentDatabase(), name LIMIT 1"
    );
    Ok(ask(conn, &sql).await?.first().map(|row| row.text(0)))
}

/// 보통 테이블이 아닌 관계 모두. `system.columns`는 어떤 관계의 열인지 알려 주지 않는다.
async fn other_kinds(
    conn: &mut ClickHouseConnection,
) -> Result<Vec<(Box<str>, Box<str>, RelationKind)>, QueryError> {
    let sql = format!(
        "SELECT database, name, {KIND_FIELDS} FROM system.tables WHERE database NOT IN {SYSTEM} \
         AND engine IN ('View', 'LiveView', 'WindowView', 'MaterializedView', 'Dictionary')"
    );
    let found = ask(conn, &sql).await?;
    Ok(found
        .iter()
        .map(|row| (row.text(0), row.text(1), relation_kind(row, 2)))
        .collect())
}

/// 외래 키가 없어 테이블과 열뿐이다.
pub(crate) async fn schema_map(
    conn: &mut ClickHouseConnection,
    schema: &str,
) -> Result<SchemaMap, QueryError> {
    let relations = relations(conn, schema).await?;
    let sql = format!(
        "SELECT table, {COLUMN_FIELDS} FROM system.columns WHERE database = {} \
         ORDER BY table, position",
        literal(schema)
    );
    let rows = ask(conn, &sql).await?;
    let columns = rows.iter().map(|row| (row.text(0), column_meta(row, 1)));
    Ok(SchemaMap::of(relations, columns, Vec::new()))
}

#[cfg(test)]
mod tests {
    use dadb_core::Nullability;

    use super::{lambda_arguments, nullability};

    #[test]
    fn null_is_part_of_the_type() {
        for (name, expected) in [
            ("UInt8", Nullability::NotNull),
            ("Nullable(UInt8)", Nullability::Nullable),
            ("LowCardinality(Nullable(String))", Nullability::Nullable),
            ("LowCardinality(String)", Nullability::NotNull),
            ("Array(Nullable(Int8))", Nullability::NotNull),
            ("Tuple(x UInt8, y Nullable(String))", Nullability::NotNull),
            ("Variant(String, UInt64)", Nullability::Nullable),
            ("Dynamic(max_types=5)", Nullability::Nullable),
        ] {
            assert_eq!(nullability(name), expected, "{name}");
        }
    }

    #[test]
    fn functions_show_their_parameters() {
        for (create, expected) in [
            ("CREATE FUNCTION plus_one AS x -> (x + 1)", "x"),
            (
                "CREATE FUNCTION two AS (a, b) -> concat(a, ' -> ', b)",
                "a, b",
            ),
            ("CREATE FUNCTION zero AS () -> 1", ""),
            ("CREATE FUNCTION `odd AS f` AS x -> x", "x"),
            ("", ""),
        ] {
            assert_eq!(&*lambda_arguments(create), expected, "{create}");
        }
    }
}
