//! 스키마 트리 조회. 엔진의 표 함수(`duckdb_tables()` 등)를 읽는다.
//!
//! 표 함수는 임시 테이블과 붙인 DB의 것도 준다. 트리는 연 파일의 것만 보이므로 늘 지금 DB로 거른다. 트리 연결은 `USE`를 실행하지
//! 않아 지금 DB가 늘 연 파일이다.
//!
//! 목록 칸은 `chr(0)`으로 이은 글로 받아 나눈다. 이름에는 이 글자가 들 수 없다.

use dadb_core::{
    ColumnFill, ColumnKey, ColumnMeta, ConstraintKind, ForeignTarget, FoundKind, FoundName,
    GroupParent, IndexKey, NameQuery, NameScope, Nullability, ObjectDetail, ObjectGroup,
    ObjectInfo, ReferencingKey, RelationInfo, RelationKind, RoutineKind, SchemaInfo, SchemaMap,
    SqlDialect, TableLink, TriggerEvent, TriggerTiming, Value, create_index_terms, rank_names,
    sort_objects,
};

use crate::engine::{Fault, Session};

/// 목록 칸을 잇는 글자.
const BETWEEN: char = '\0';

/// 연 파일의 것만 남기는 조건. 임시 테이블은 `temp` DB에 있어 여기서 빠진다.
macro_rules! own {
    () => {
        "database_name = current_database()"
    };
}

/// 외래 키(`$1` 스키마)가 가리키는 테이블의 이름. 엔진의 `referenced_table`은 만들 때 적은 글자라, 대소문자가 다르면 실제 이름과
/// 다르다.
macro_rules! referenced {
    () => {
        "coalesce((SELECT arg_max(t.table_name, t.table_name = referenced_table) \
           FROM duckdb_tables() t WHERE t.database_name = current_database() \
           AND t.schema_name = $1 AND lower(t.table_name) = lower(referenced_table)), \
           referenced_table)"
    };
}
pub(crate) use referenced;

const SCHEMAS_SQL: &str = concat!(
    "SELECT schema_name FROM duckdb_schemas() WHERE ",
    own!(),
    " ORDER BY lower(schema_name), schema_name"
);

/// 테이블과 뷰. 둘째 칸은 뷰인지다. 이름의 대소문자를 가리지 않는 엔진이라 순서도 그렇게 둔다.
const RELATIONS_SQL: &str = concat!(
    "SELECT name, is_view FROM ( \
     SELECT table_name AS name, false AS is_view FROM duckdb_tables() WHERE ",
    own!(),
    " AND schema_name = $1 AND NOT internal \
     UNION ALL SELECT view_name, true FROM duckdb_views() WHERE ",
    own!(),
    " AND schema_name = $1 AND NOT internal) ORDER BY lower(name), name"
);

/// 열과 기본 키를 이은 줄. 스키마는 `$1`이다. `c`는 열, `k`는 기본 키에 드는 열이다.
pub(crate) const COLUMN_ROWS: &str = concat!(
    "FROM duckdb_columns() c LEFT JOIN ( \
       SELECT schema_name, table_name, unnest(constraint_column_names) AS column_name \
       FROM duckdb_constraints() WHERE ",
    own!(),
    " AND constraint_type = 'PRIMARY KEY') k \
     ON k.schema_name = c.schema_name AND k.table_name = c.table_name \
       AND k.column_name = c.column_name \
     WHERE c.database_name = current_database() AND c.schema_name = $1"
);

/// 열의 칸: 테이블, 이름, 타입, NULL을 받는지, 기본 키인지, 계산하는 열인지.
const COLUMN_FIELDS: &str = "SELECT c.table_name, c.column_name, c.data_type, c.is_nullable, \
     k.column_name IS NOT NULL, c.is_generated";

/// 외래 키의 칸: 가진 테이블, 열, 가리키는 테이블, 가리키는 열. 엔진은 같은 스키마 안에서만 외래 키를 받는다.
const LINKS_SQL: &str = concat!(
    "SELECT table_name, array_to_string(constraint_column_names, chr(0)), ",
    referenced!(),
    ", array_to_string(referenced_column_names, chr(0)) \
     FROM duckdb_constraints() WHERE ",
    own!(),
    " AND schema_name = $1 AND constraint_type = 'FOREIGN KEY' ORDER BY table_name, constraint_index"
);

/// 결과의 한 줄. 칸을 꺼내 쓴다.
pub(crate) struct Row(Vec<Value>);

impl Row {
    /// 글 칸. NULL이면 `None`이다.
    pub(crate) fn text(&mut self, at: usize) -> Option<Box<str>> {
        match self
            .0
            .get_mut(at)
            .map(|value| std::mem::replace(value, Value::Null))
        {
            Some(Value::Text(text)) => Some(text),
            _ => None,
        }
    }

    /// 이름 칸. NULL일 수 없는 칸이다.
    pub(crate) fn name(&mut self, at: usize) -> Box<str> {
        self.text(at).unwrap_or_default()
    }

    /// `chr(0)`으로 이은 목록 칸. 빈 목록과 NULL은 비어 있다.
    pub(crate) fn list(&mut self, at: usize) -> Box<[Box<str>]> {
        match self.text(at) {
            Some(joined) if !joined.is_empty() => joined.split(BETWEEN).map(Into::into).collect(),
            _ => Box::default(),
        }
    }

    pub(crate) fn is(&self, at: usize) -> bool {
        matches!(self.0.get(at), Some(Value::Bool(true)))
    }

    pub(crate) fn int(&self, at: usize) -> Option<i64> {
        match self.0.get(at) {
            Some(Value::Int(number)) => Some(*number),
            _ => None,
        }
    }
}

/// 조회 하나의 모든 줄.
pub(crate) fn ask(session: &Session, sql: &str, values: &[&str]) -> Result<Vec<Row>, Fault> {
    Ok(session.rows(sql, values)?.into_iter().map(Row).collect())
}

pub(crate) fn schemas(session: &Session) -> Result<Vec<SchemaInfo>, Fault> {
    Ok(ask(session, SCHEMAS_SQL, &[])?
        .into_iter()
        .map(|mut row| SchemaInfo { name: row.name(0) })
        .collect())
}

/// 스키마 없이 쓴 이름을 찾는 스키마. 트리 연결은 `USE`를 실행하지 않아 늘 엔진의 기본(`main`)이다.
pub(crate) fn search_path(session: &Session) -> Result<Vec<SchemaInfo>, Fault> {
    let sql = format!("SELECT array_to_string({SEARCHED}, chr(0))");
    let mut found: Vec<SchemaInfo> = Vec::new();
    for name in ask(session, &sql, &[])?
        .into_iter()
        .flat_map(|mut row| row.list(0))
    {
        if !found.iter().any(|schema| schema.name == name) {
            found.push(SchemaInfo { name });
        }
    }
    Ok(found)
}

/// 스키마 없이 쓴 이름을 찾는 스키마의 목록. 엔진이 알려 주는 것은 사용자가 정한 것뿐이고, 그 뒤에 늘 `main`도 찾는다.
pub(crate) const SEARCHED: &str = "list_append(current_schemas(false), 'main')";

fn relation_kind(is_view: bool) -> RelationKind {
    if is_view {
        RelationKind::View
    } else {
        RelationKind::Table
    }
}

pub(crate) fn relations(session: &Session, schema: &str) -> Result<Vec<RelationInfo>, Fault> {
    Ok(ask(session, RELATIONS_SQL, &[schema])?
        .into_iter()
        .map(|mut row| RelationInfo {
            name: row.name(0),
            kind: relation_kind(row.is(1)),
        })
        .collect())
}

/// [`COLUMN_FIELDS`]로 시작하는 한 줄: 테이블과 열.
pub(crate) fn column(mut row: Row) -> (Box<str>, ColumnMeta) {
    let meta = ColumnMeta {
        name: row.name(1),
        type_name: row.name(2),
        nullability: if row.is(3) {
            Nullability::Nullable
        } else {
            Nullability::NotNull
        },
        key: if row.is(4) {
            ColumnKey::Primary
        } else {
            ColumnKey::Plain
        },
        fill: ColumnFill::from_server(row.is(5)),
    };
    (row.name(0), meta)
}

pub(crate) fn columns(
    session: &Session,
    schema: &str,
    relation: &str,
) -> Result<Vec<ColumnMeta>, Fault> {
    let sql =
        format!("{COLUMN_FIELDS} {COLUMN_ROWS} AND c.table_name = $2 ORDER BY c.column_index");
    Ok(ask(session, &sql, &[schema, relation])?
        .into_iter()
        .map(|row| column(row).1)
        .collect())
}

/// 외래 키 하나([`LINKS_SQL`]의 한 줄).
fn link(schema: &str, mut row: Row) -> TableLink {
    TableLink {
        schema: schema.into(),
        table: row.name(0),
        columns: row.list(1),
        target: ForeignTarget {
            schema: schema.into(),
            relation: row.name(2),
            columns: row.list(3),
        },
    }
}

fn links(session: &Session, schema: &str) -> Result<impl Iterator<Item = TableLink>, Fault> {
    let rows = ask(session, LINKS_SQL, &[schema])?;
    Ok(rows.into_iter().map(move |row| link(schema, row)))
}

pub(crate) fn schema_map(session: &Session, schema: &str) -> Result<SchemaMap, Fault> {
    let relations = relations(session, schema)?;
    let sql = format!("{COLUMN_FIELDS} {COLUMN_ROWS} ORDER BY c.table_name, c.column_index");
    let columns = ask(session, &sql, &[schema])?;
    let links = links(session, schema)?.collect();
    Ok(SchemaMap::of(
        relations,
        columns.into_iter().map(column),
        links,
    ))
}

/// 관계를 가리키는 외래 키. 엔진이 같은 스키마 안에서만 받으므로 그 스키마만 본다.
pub(crate) fn referencing_keys(
    session: &Session,
    schema: &str,
    relation: &str,
) -> Result<Vec<ReferencingKey>, Fault> {
    Ok(links(session, schema)?
        .filter(|link| &*link.target.relation == relation)
        .map(|link| ReferencingKey {
            schema: link.schema,
            relation: link.table,
            columns: link.columns,
            targets: link.target.columns,
        })
        .collect())
}

/// 부모마다 트리에 보일 묶음. 프로시저가 없고, 트리거는 테이블에만 건다.
pub(crate) fn object_groups(parent: GroupParent) -> &'static [ObjectGroup] {
    match parent {
        GroupParent::Schema => &[ObjectGroup::Functions, ObjectGroup::Sequences],
        GroupParent::Relation(RelationKind::Table) => &[
            ObjectGroup::Constraints,
            ObjectGroup::Indexes,
            ObjectGroup::Triggers,
        ],
        GroupParent::Relation(_) => &[],
    }
}

/// 이름의 범위. 인덱스는 스키마 안에서 하나다(`DROP INDEX 스키마.이름`). 트리거는 테이블마다 따로다(`DROP TRIGGER 이름 ON 테이블`).
pub(crate) fn name_scope(group: ObjectGroup) -> NameScope {
    match group {
        ObjectGroup::Constraints | ObjectGroup::Triggers => NameScope::Relation,
        ObjectGroup::Functions
        | ObjectGroup::Procedures
        | ObjectGroup::Sequences
        | ObjectGroup::Indexes => NameScope::Schema,
    }
}

/// 사용자가 만든 함수(매크로). 겹쳐 정의한 것마다 한 줄이다. 칸: 이름, 매개변수 이름들, 타입들(적지 않은 것은 빈 글).
pub(crate) const MACROS_SQL: &str = concat!(
    "SELECT function_name, array_to_string(parameters, chr(0)), \
       array_to_string(list_transform(parameter_types, lambda t: coalesce(t, '')), chr(0)), \
       function_type = 'table_macro', macro_definition, comment, schema_name \
     FROM duckdb_functions() WHERE ",
    own!(),
    " AND NOT internal AND function_type IN ('macro', 'table_macro')"
);

/// 매크로의 인자 표기: `x, y INTEGER`. 같은 이름으로 겹쳐 정의한 것을 가른다.
pub(crate) fn macro_arguments(names: &[Box<str>], types: &[Box<str>]) -> Box<str> {
    let arguments: Vec<String> = names
        .iter()
        .enumerate()
        .map(|(at, name)| match types.get(at) {
            Some(type_name) if !type_name.is_empty() => format!("{name} {type_name}"),
            _ => name.to_string(),
        })
        .collect();
    arguments.join(", ").into()
}

pub(crate) fn schema_objects(
    session: &Session,
    schema: &str,
    group: ObjectGroup,
) -> Result<Vec<ObjectInfo>, Fault> {
    let mut found: Vec<ObjectInfo> = match group {
        ObjectGroup::Functions => ask(
            session,
            &format!("{MACROS_SQL} AND schema_name = $1"),
            &[schema],
        )?
        .into_iter()
        .map(|mut row| ObjectInfo {
            name: row.text(0),
            detail: ObjectDetail::Routine {
                kind: RoutineKind::Function,
                arguments: macro_arguments(&row.list(1), &row.list(2)),
            },
        })
        .collect(),
        ObjectGroup::Sequences => {
            const SQL: &str = concat!(
                "SELECT sequence_name FROM duckdb_sequences() WHERE ",
                own!(),
                " AND schema_name = $1"
            );
            ask(session, SQL, &[schema])?
                .into_iter()
                .map(|mut row| ObjectInfo {
                    name: row.text(0),
                    detail: ObjectDetail::Sequence,
                })
                .collect()
        }
        _ => Vec::new(),
    };
    sort_objects(&mut found);
    Ok(found)
}

pub(crate) fn relation_objects(
    session: &Session,
    schema: &str,
    relation: &str,
    group: ObjectGroup,
) -> Result<Vec<ObjectInfo>, Fault> {
    let mut found = match group {
        ObjectGroup::Constraints => constraints(session, schema, relation)?,
        ObjectGroup::Indexes => indexes(session, schema, relation)?,
        ObjectGroup::Triggers => triggers(session, schema, relation)?,
        _ => Vec::new(),
    };
    sort_objects(&mut found);
    Ok(found)
}

/// 관계의 제약. NOT NULL은 열 정보에 있어 뺀다. 이름은 엔진이 지은 것이다. 사용자가 적은 이름은 엔진이 저장하지 않는다.
fn constraints(session: &Session, schema: &str, relation: &str) -> Result<Vec<ObjectInfo>, Fault> {
    const SQL: &str = concat!(
        "SELECT constraint_name, constraint_type, \
           array_to_string(constraint_column_names, chr(0)), ",
        referenced!(),
        ", array_to_string(referenced_column_names, chr(0)) \
         FROM duckdb_constraints() WHERE ",
        own!(),
        " AND schema_name = $1 AND table_name = $2 AND constraint_type <> 'NOT NULL' \
         ORDER BY constraint_index"
    );
    Ok(ask(session, SQL, &[schema, relation])?
        .into_iter()
        .filter_map(|mut row| {
            let kind = match &*row.name(1) {
                "PRIMARY KEY" => ConstraintKind::PrimaryKey,
                "UNIQUE" => ConstraintKind::Unique,
                "CHECK" => ConstraintKind::Check,
                "FOREIGN KEY" => ConstraintKind::ForeignKey(ForeignTarget {
                    schema: schema.into(),
                    relation: row.name(3),
                    columns: row.list(4),
                }),
                _ => return None,
            };
            Some(ObjectInfo {
                name: row.text(0),
                detail: ObjectDetail::Constraint {
                    kind,
                    columns: row.list(2),
                },
            })
        })
        .collect())
}

/// 인덱스의 키를 적은 대로: 저장된 `CREATE INDEX` 글의 괄호 안이다.
pub(crate) fn written_terms(create: &str) -> Vec<Box<str>> {
    create_index_terms(create, SqlDialect::DuckDb)
        .unwrap_or_default()
        .into_iter()
        .map(Into::into)
        .collect()
}

/// 인덱스의 키. 따옴표로 감싼 이름은 벗기고 식은 그대로 둔다.
fn index_terms(create: &str) -> Box<[Box<str>]> {
    written_terms(create)
        .into_iter()
        .map(|term| unquoted(&term).unwrap_or(term))
        .collect()
}

/// `"이름"` 하나로 된 글의 이름. 다른 글이면 `None`이다.
pub(crate) fn unquoted(term: &str) -> Option<Box<str>> {
    let inner = term.strip_prefix('"')?.strip_suffix('"')?;
    let name = inner.replace("\"\"", "\0");
    (!name.contains('"')).then(|| name.replace('\0', "\"").into())
}

fn indexes(session: &Session, schema: &str, relation: &str) -> Result<Vec<ObjectInfo>, Fault> {
    const SQL: &str = concat!(
        "SELECT index_name, is_unique, sql FROM duckdb_indexes() WHERE ",
        own!(),
        " AND schema_name = $1 AND table_name = $2"
    );
    Ok(ask(session, SQL, &[schema, relation])?
        .into_iter()
        .map(|mut row| ObjectInfo {
            name: row.text(0),
            detail: ObjectDetail::Index {
                key: if row.is(1) {
                    IndexKey::Unique
                } else {
                    IndexKey::Plain
                },
                columns: index_terms(&row.name(2)),
            },
        })
        .collect())
}

fn triggers(session: &Session, schema: &str, relation: &str) -> Result<Vec<ObjectInfo>, Fault> {
    const SQL: &str = concat!(
        "SELECT trigger_name, action_timing, event_manipulation FROM duckdb_triggers() WHERE ",
        own!(),
        " AND schema_name = $1 AND table_name = $2"
    );
    Ok(ask(session, SQL, &[schema, relation])?
        .into_iter()
        .map(|mut row| ObjectInfo {
            name: row.text(0),
            detail: ObjectDetail::Trigger {
                timing: match &*row.name(1) {
                    "BEFORE" => TriggerTiming::Before,
                    "INSTEAD OF" => TriggerTiming::InsteadOf,
                    _ => TriggerTiming::After,
                },
                events: match &*row.name(2) {
                    "INSERT" => Box::new([TriggerEvent::Insert]),
                    "UPDATE" => Box::new([TriggerEvent::Update]),
                    "DELETE" => Box::new([TriggerEvent::Delete]),
                    _ => Box::default(),
                },
            },
        })
        .collect())
}

/// 이름 찾기(#168)의 조건과 순서. `$1`은 찾는 글이다. 정확히 같은 이름, 그 글로 시작하는 이름, 나머지의 순서로 자른다.
fn named_like(name: &str, limit: usize) -> String {
    format!(
        "contains(lower({name}), lower($1)) \
         ORDER BY lower({name}) <> lower($1), NOT starts_with(lower({name}), lower($1)), \
           {name}, schema_name LIMIT {limit}"
    )
}

pub(crate) fn find_names(session: &Session, query: NameQuery<'_>) -> Result<Vec<FoundName>, Fault> {
    let limit = query.limit;
    let relations = format!(
        "SELECT schema_name, name, is_view FROM ( \
           SELECT schema_name, table_name AS name, false AS is_view FROM duckdb_tables() \
           WHERE {own} AND NOT internal \
           UNION ALL SELECT schema_name, view_name, true FROM duckdb_views() \
           WHERE {own} AND NOT internal) \
         WHERE {}",
        named_like("name", limit),
        own = own!(),
    );
    let mut found: Vec<FoundName> = ask(session, &relations, &[query.text])?
        .into_iter()
        .map(|mut row| FoundName {
            schema: row.name(0),
            name: row.name(1),
            kind: FoundKind::Relation(relation_kind(row.is(2))),
        })
        .collect();

    let macros = format!("{MACROS_SQL} AND {}", named_like("function_name", limit));
    found.extend(
        ask(session, &macros, &[query.text])?
            .into_iter()
            .map(|mut row| FoundName {
                schema: row.name(6),
                name: row.name(0),
                kind: FoundKind::Routine {
                    kind: RoutineKind::Function,
                    arguments: Some(macro_arguments(&row.list(1), &row.list(2))),
                },
            }),
    );

    let columns = format!(
        "SELECT schema_name, column_name, table_name, data_type, \
           (schema_name, table_name) IN (SELECT (schema_name, view_name) FROM duckdb_views() \
             WHERE {own}) \
         FROM duckdb_columns() WHERE {own} AND NOT internal AND {}",
        named_like("column_name", limit),
        own = own!(),
    );
    found.extend(
        ask(session, &columns, &[query.text])?
            .into_iter()
            .map(|mut row| FoundName {
                schema: row.name(0),
                name: row.name(1),
                kind: FoundKind::Column {
                    relation: row.name(2),
                    relation_kind: relation_kind(row.is(4)),
                    type_name: row.name(3),
                },
            }),
    );
    rank_names(&mut found, query);
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::{index_terms, unquoted};

    /// 이름 하나를 감싼 따옴표만 벗긴다. 식 안의 따옴표는 그대로다.
    #[test]
    fn index_keys_show_names_without_quotes() {
        assert_eq!(unquoted("\"a b\"").as_deref(), Some("a b"));
        assert_eq!(unquoted("\"a\"\"b\"").as_deref(), Some("a\"b"));
        assert_eq!(unquoted("\"a\" || \"b\""), None);
        assert_eq!(unquoted("a"), None);
        assert_eq!(
            index_terms("CREATE INDEX \"i (x\" ON a.p((lower(b)), \"c d\", id);"),
            ["(lower(b))".into(), "c d".into(), "id".into()].into()
        );
    }
}
