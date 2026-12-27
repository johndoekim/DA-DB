//! 스키마 트리 조회. SQLite 엔진의 표 모양 `PRAGMA`(`pragma_table_list` 등)를 읽는다.
//!
//! 트리거는 `PRAGMA`가 없어 그 스키마의 `sqlite_schema`를 읽고, 때와 사건은 저장된 `CREATE TRIGGER` 글에서 읽는다.
//! 식 인덱스의 식도 저장된 `CREATE INDEX` 글에서 읽는다(core `create_trigger_shape`, `create_index_terms`).

use dadb_core::{
    ColumnFill, ColumnKey, ColumnMeta, ConstraintKind, ForeignTarget, FoundKind, FoundName,
    GroupParent, IndexKey, MappedTable, NameQuery, NameScope, Nullability, ObjectDetail,
    ObjectGroup, ObjectInfo, ReferencingKey, RelationInfo, RelationKind, SchemaInfo, SchemaMap,
    SqlDialect, TableLink, TriggerTiming, create_index_terms, create_trigger_shape, rank_names,
    sort_objects,
};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, ErrorCode, OptionalExtension as _, Row};

/// 붙인 DB. 임시 테이블이 사는 `temp`는 뺀다.
const SCHEMAS_SQL: &str = "SELECT name FROM pragma_database_list WHERE name <> 'temp' ORDER BY seq";

/// `sqlite_`로 시작하는 이름은 SQLite 엔진이 쓰는 내부 테이블이고, 그림자 테이블(`shadow`)은 가상 테이블의 속이다.
pub(crate) const RELATIONS_SQL: &str = "SELECT name, type FROM pragma_table_list \
     WHERE schema = ?1 COLLATE NOCASE AND type IN ('table', 'virtual', 'view') \
       AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
     ORDER BY name COLLATE NOCASE, name";

/// 숨은 열(`hidden` 1, 가상 테이블의 명령용 열)은 빼고 생성 열(2, 3)은 넣는다.
const COLUMNS_SQL: &str = "SELECT name, type, \"notnull\", pk, hidden \
     FROM pragma_table_xinfo(?2, ?1) \
     WHERE hidden <> 1 ORDER BY cid";

pub(crate) const SCHEMA_EXISTS_SQL: &str =
    "SELECT EXISTS (SELECT 1 FROM pragma_database_list WHERE name = ?1 COLLATE NOCASE)";

/// 이름 칸. SQLite 엔진은 이름이 UTF-8인지 검사하지 않으므로 깨진 글자는 `U+FFFD`로 바꾼다. 하나 때문에 목록 전체가
/// 실패하면 안 된다.
pub(crate) fn name(row: &Row<'_>, index: usize) -> rusqlite::Result<Box<str>> {
    let bytes = row.get_ref(index)?.as_bytes()?;
    Ok(String::from_utf8_lossy(bytes).into())
}

pub(crate) fn schemas(conn: &Connection) -> rusqlite::Result<Vec<SchemaInfo>> {
    conn.prepare(SCHEMAS_SQL)?
        .query_map([], |row| {
            Ok(SchemaInfo {
                name: name(row, 0)?,
            })
        })?
        .collect()
}

/// `pragma_table_list`의 `type`.
pub(crate) fn relation_kind(listed: &str) -> RelationKind {
    if listed == "view" {
        RelationKind::View
    } else {
        RelationKind::Table
    }
}

pub(crate) fn relations(conn: &Connection, schema: &str) -> rusqlite::Result<Vec<RelationInfo>> {
    conn.prepare(RELATIONS_SQL)?
        .query_map([schema], |row| {
            Ok(RelationInfo {
                name: name(row, 0)?,
                kind: relation_kind(row.get_ref(1)?.as_str()?),
            })
        })?
        .collect()
}

/// 이름 찾기(#168). `SQLite`에는 함수를 담는 카탈로그가 없어 관계와 열만 있다.
///
/// 관계 목록을 읽는 문장을 연 채로 관계마다 열을 읽는다. 취소는 도는 문장이 있는 동안에만 남아, 문장 사이에 온 취소를
/// 놓치지 않는다.
pub(crate) fn find_names(
    conn: &Connection,
    query: NameQuery<'_>,
) -> rusqlite::Result<Vec<FoundName>> {
    let text = query.text.to_lowercase();
    let matches = |name: &str| name.to_lowercase().contains(&text);
    let mut relations = conn.prepare(RELATIONS_SQL)?;
    let mut columns = conn.prepare(COLUMNS_SQL)?;
    let mut found = Vec::new();
    for SchemaInfo { name: schema } in schemas(conn)? {
        let mut rows = relations.query([&schema])?;
        while let Some(row) = rows.next()? {
            let relation = name(row, 0)?;
            let kind = relation_kind(row.get_ref(1)?.as_str()?);
            let read = columns
                .query_map([&schema, &relation], |row| {
                    Ok((name(row, 0)?, name(row, 1)?))
                })
                .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>);
            let read = match read {
                Ok(read) => read,
                // 없어진 테이블을 가리키는 뷰는 열을 읽지 못한다. 그 뷰의 이름은 찾는다.
                Err(err) if err.sqlite_error_code() == Some(ErrorCode::OperationInterrupted) => {
                    return Err(err);
                }
                Err(_) => Vec::new(),
            };
            found.extend(read.into_iter().filter(|(column, _)| matches(column)).map(
                |(column, type_name)| FoundName {
                    schema: schema.clone(),
                    name: column,
                    kind: FoundKind::Column {
                        relation: relation.clone(),
                        relation_kind: kind,
                        type_name,
                    },
                },
            ));
            if matches(&relation) {
                found.push(FoundName {
                    schema: schema.clone(),
                    name: relation,
                    kind: FoundKind::Relation(kind),
                });
            }
        }
    }
    rank_names(&mut found, query);
    Ok(found)
}

pub(crate) fn columns(
    conn: &Connection,
    schema: &str,
    relation: &str,
) -> rusqlite::Result<Vec<ColumnMeta>> {
    // 없는 스키마를 넣으면 빈 결과가 아니라 에러(`unknown database`)다.
    if !conn.query_row(SCHEMA_EXISTS_SQL, [schema], |row| row.get::<_, bool>(0))? {
        return Ok(Vec::new());
    }
    let mut found: Vec<ColumnMeta> = conn
        .prepare(COLUMNS_SQL)?
        .query_map([schema, relation], |row| {
            Ok(ColumnMeta {
                name: name(row, 0)?,
                type_name: name(row, 1)?,
                nullability: if row.get(2)? {
                    Nullability::NotNull
                } else {
                    Nullability::Nullable
                },
                key: if row.get::<_, i64>(3)? > 0 {
                    ColumnKey::Primary
                } else {
                    ColumnKey::Plain
                },
                fill: ColumnFill::from_server(row.get::<_, i64>(4)? > 1),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    mark_rowid_key(&mut found);
    Ok(found)
}

/// 묶음마다 이름의 범위(#69 수행계획서 3.5절). 인덱스와 트리거는 스키마(`sqlite_schema`) 안에서 하나다
/// (`DROP INDEX 스키마.이름`). 제약은 이름이 없지만 테이블 정의 안의 것이다. 함수·프로시저·시퀀스는 SQLite
/// 엔진에 없어 묶음 높이를 따른다.
pub(crate) fn name_scope(group: ObjectGroup) -> NameScope {
    match group {
        ObjectGroup::Constraints => NameScope::Relation,
        ObjectGroup::Functions
        | ObjectGroup::Procedures
        | ObjectGroup::Sequences
        | ObjectGroup::Indexes
        | ObjectGroup::Triggers => NameScope::Schema,
    }
}

/// 부모마다 트리에 보일 묶음(#68 수행계획서 3.2절). SQLite 엔진에는 함수·프로시저·시퀀스가 없고, 뷰에는 트리거만 걸 수
/// 있다. 가상 테이블도 테이블이라 폴더는 같지만 객체가 없다.
pub(crate) fn object_groups(parent: GroupParent) -> &'static [ObjectGroup] {
    match parent {
        GroupParent::Relation(RelationKind::Table) => &[
            ObjectGroup::Constraints,
            ObjectGroup::Indexes,
            ObjectGroup::Triggers,
        ],
        GroupParent::Relation(RelationKind::View) => &[ObjectGroup::Triggers],
        _ => &[],
    }
}

/// 관계의 인덱스. `origin`은 `c`(`CREATE INDEX`), `u`(`UNIQUE` 제약), `pk`(기본 키)다. 나중에 만든 것이 앞에 온다.
const INDEX_LIST_SQL: &str = "SELECT name, \"unique\", origin FROM pragma_index_list(?2, ?1)";

/// 인덱스의 키 열(`key` 1). 식 항목은 이름이 NULL이다.
const INDEX_COLUMNS_SQL: &str =
    "SELECT name FROM pragma_index_xinfo(?2, ?1) WHERE key = 1 ORDER BY seqno";

/// 기본 키 열. 적은 순서(`pk` 1부터)다.
const PRIMARY_KEY_SQL: &str = "SELECT name FROM pragma_table_info(?2, ?1) WHERE pk > 0 ORDER BY pk";

/// 외래 키. `id`가 제약 하나(나중에 적은 것이 작다), `seq`가 그 안의 열 순서다. 대상 열(`to`)을 적지 않았으면
/// NULL이다(대상의 기본 키).
const FOREIGN_KEYS_SQL: &str = "SELECT id, \"table\", \"from\", \"to\" \
     FROM pragma_foreign_key_list(?2, ?1) ORDER BY id DESC, seq";

/// 관계를 참조하는 외래 키의 열(#158). SQLite 엔진의 외래 키는 같은 DB 안에서만 가리키고, 대상 이름은 ASCII 대소문자를
/// 가리지 않는다.
const REFERENCING_SQL: &str = "SELECT t.name, f.id, f.\"from\", f.\"to\" \
     FROM pragma_table_list t JOIN pragma_foreign_key_list(t.name, t.schema) f \
     WHERE t.schema = ?1 COLLATE NOCASE AND t.type = 'table' AND f.\"table\" = ?2 COLLATE NOCASE \
     ORDER BY t.name COLLATE NOCASE, t.name, f.id DESC, f.seq";

pub(crate) fn objects(
    conn: &Connection,
    schema: &str,
    relation: &str,
    group: ObjectGroup,
) -> rusqlite::Result<Vec<ObjectInfo>> {
    // 없는 스키마를 넣으면 빈 결과가 아니라 에러(`unknown database`)다.
    if !conn.query_row(SCHEMA_EXISTS_SQL, [schema], |row| row.get::<_, bool>(0))? {
        return Ok(Vec::new());
    }
    let mut found = match group {
        ObjectGroup::Indexes => indexes(conn, schema, relation)?,
        ObjectGroup::Constraints => constraints(conn, schema, relation)?,
        ObjectGroup::Triggers => triggers(conn, schema, relation)?,
        // 스키마 묶음은 SQLite에 없다.
        ObjectGroup::Functions | ObjectGroup::Procedures | ObjectGroup::Sequences => Vec::new(),
    };
    sort_objects(&mut found);
    Ok(found)
}

/// 이 스키마의 `sqlite_schema`. 스키마 이름은 매개변수로 넘길 수 없어 큰따옴표로 감싸 붙인다. `objects`가 먼저
/// 있는 스키마인지 확인한다.
pub(crate) fn schema_table(schema: &str) -> String {
    format!("\"{}\".sqlite_schema", schema.replace('"', "\"\""))
}

/// 글 칸. 이름 칸처럼 깨진 UTF-8은 `U+FFFD`로 바꾼다. NULL은 `None`이다.
pub(crate) fn text(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<Box<str>>> {
    match row.get_ref(index)? {
        ValueRef::Null => Ok(None),
        value => Ok(Some(String::from_utf8_lossy(value.as_bytes()?).into())),
    }
}

/// 인덱스 목록의 한 줄: 이름, 고유한지, 만든 곳(`origin`).
type IndexEntry = (Box<str>, bool, Box<str>);

/// 인덱스 목록. 만든 순서다.
pub(crate) fn index_list(
    conn: &Connection,
    schema: &str,
    relation: &str,
) -> rusqlite::Result<Vec<IndexEntry>> {
    let mut list: Vec<_> = conn
        .prepare(INDEX_LIST_SQL)?
        .query_map([schema, relation], |row| {
            Ok((name(row, 0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    list.reverse();
    Ok(list)
}

/// 인덱스 키 열. 식 항목은 저장된 `CREATE INDEX` 글에서 그 자리의 식을 읽는다. 읽지 못하면 `?`를 둔다.
pub(crate) fn index_columns(
    conn: &Connection,
    schema: &str,
    index: &str,
) -> rusqlite::Result<Box<[Box<str>]>> {
    let entries: Vec<Option<Box<str>>> = conn
        .prepare(INDEX_COLUMNS_SQL)?
        .query_map([schema, index], |row| text(row, 0))?
        .collect::<rusqlite::Result<_>>()?;
    let stored = if entries.iter().any(Option::is_none) {
        let lookup = format!(
            "SELECT sql FROM {} WHERE type = 'index' AND name = ?1",
            schema_table(schema)
        );
        conn.query_row(&lookup, [index], |row| text(row, 0))
            .optional()?
            .flatten()
    } else {
        None
    };
    let terms = stored
        .as_deref()
        .and_then(|sql| create_index_terms(sql, SqlDialect::Sqlite))
        .unwrap_or_default();
    Ok(entries
        .into_iter()
        .enumerate()
        .map(|(position, column)| {
            column
                .or_else(|| terms.get(position).map(|term| (*term).into()))
                .unwrap_or_else(|| "?".into())
        })
        .collect())
}

fn indexes(conn: &Connection, schema: &str, relation: &str) -> rusqlite::Result<Vec<ObjectInfo>> {
    index_list(conn, schema, relation)?
        .into_iter()
        .map(|(index, unique, origin)| {
            let key = if &*origin == "pk" {
                IndexKey::Primary
            } else if unique {
                IndexKey::Unique
            } else {
                IndexKey::Plain
            };
            let columns = index_columns(conn, schema, &index)?;
            Ok(ObjectInfo {
                name: Some(index),
                detail: ObjectDetail::Index { key, columns },
            })
        })
        .collect()
}

/// 관계를 참조하는 외래 키. 대상 열을 적지 않은 외래 키는 대상의 기본 키를 가리킨다.
pub(crate) fn referencing_keys(
    conn: &Connection,
    schema: &str,
    relation: &str,
) -> rusqlite::Result<Vec<ReferencingKey>> {
    let mut keys: Vec<ForeignKeyRow> = Vec::new();
    let mut statement = conn.prepare(REFERENCING_SQL)?;
    let mut rows = statement.query([schema, relation])?;
    while let Some(row) = rows.next()? {
        let (table, id) = (name(row, 0)?, row.get(1)?);
        let (from, to) = (name(row, 2)?, text(row, 3)?);
        match keys.last_mut() {
            Some((last, from_table, columns, targets)) if *last == id && *from_table == table => {
                columns.push(from);
                targets.extend(to);
            }
            _ => keys.push((id, table, vec![from], to.into_iter().collect())),
        }
    }
    let primary = primary_key(conn, schema, relation)?;
    Ok(keys
        .into_iter()
        .map(|(_, table, columns, targets)| ReferencingKey {
            schema: schema.into(),
            relation: table,
            columns: columns.into(),
            targets: if targets.is_empty() {
                primary.clone()
            } else {
                targets.into()
            },
        })
        .collect())
}

/// 기본 키의 열. 키의 차례다.
pub(crate) fn primary_key(
    conn: &Connection,
    schema: &str,
    relation: &str,
) -> rusqlite::Result<Box<[Box<str>]>> {
    conn.prepare(PRIMARY_KEY_SQL)?
        .query_map([schema, relation], |row| name(row, 0))?
        .collect()
}

/// 스키마의 모든 외래 키의 열(#173). 순서는 [`FOREIGN_KEYS_SQL`]과 같다.
const MAP_LINKS_SQL: &str = "SELECT t.name, f.id, f.\"table\", f.\"from\", f.\"to\" \
     FROM pragma_table_list t JOIN pragma_foreign_key_list(t.name, t.schema) f \
     WHERE t.schema = ?1 COLLATE NOCASE AND t.type = 'table' \
     ORDER BY t.name COLLATE NOCASE, t.name, f.id DESC, f.seq";

/// 모으는 중인 외래 키: 번호, 두 테이블, 열, 대상 열.
type OpenLink = (i64, TableLink, Vec<Box<str>>, Vec<Box<str>>);

/// 스키마의 테이블과 외래 키 전체(#173). 파일을 읽는 것이라 테이블마다 읽는다.
///
/// 외래 키에 적은 이름은 대소문자가 실제와 다를 수 있고 없는 테이블일 수도 있다. 있는 테이블이면 실제 이름으로 바꾼다.
///
/// 테이블 목록을 읽는 문장을 연 채로 열을 읽는다. 취소는 도는 문장이 있는 동안에만 남는다([`find_names`]와 같다).
pub(crate) fn schema_map(conn: &Connection, schema: &str) -> rusqlite::Result<SchemaMap> {
    let mut statement = conn.prepare(RELATIONS_SQL)?;
    let mut rows = statement.query([schema])?;
    let mut tables: Vec<MappedTable> = Vec::new();
    while let Some(row) = rows.next()? {
        let kind = relation_kind(row.get_ref(1)?.as_str()?);
        if kind == RelationKind::View {
            continue;
        }
        let name = name(row, 0)?;
        let columns = match columns(conn, schema, &name) {
            Ok(columns) => columns,
            Err(err) if err.sqlite_error_code() == Some(ErrorCode::OperationInterrupted) => {
                return Err(err);
            }
            // 이 앱에 없는 모듈로 만든 가상 테이블은 열을 읽지 못한다. 이름은 보인다.
            Err(_) => Vec::new(),
        };
        tables.push(MappedTable {
            name,
            kind,
            columns,
        });
    }

    let mut statement = conn.prepare(MAP_LINKS_SQL)?;
    let mut rows = statement.query([schema])?;
    let mut keys: Vec<OpenLink> = Vec::new();
    while let Some(row) = rows.next()? {
        let (table, id) = (name(row, 0)?, row.get(1)?);
        let (from, to) = (name(row, 3)?, text(row, 4)?);
        match keys.last_mut() {
            Some((last, link, columns, targets)) if *last == id && link.table == table => {
                columns.push(from);
                targets.extend(to);
            }
            _ => {
                let link = TableLink {
                    schema: schema.into(),
                    table,
                    columns: Box::default(),
                    target: ForeignTarget {
                        schema: schema.into(),
                        relation: name(row, 2)?,
                        columns: Box::default(),
                    },
                };
                keys.push((id, link, vec![from], to.into_iter().collect()));
            }
        }
    }
    let links = keys
        .into_iter()
        .map(|(_, mut link, columns, mut targets)| {
            link.columns = columns.into();
            let target = tables
                .iter()
                .find(|table| table.name.eq_ignore_ascii_case(&link.target.relation));
            if let Some(table) = target {
                link.target.relation = table.name.clone();
                if targets.is_empty() {
                    targets = primary_key(conn, schema, &table.name)?.into_vec();
                }
                for column in &mut targets {
                    let actual = table
                        .columns
                        .iter()
                        .find(|found| found.name.eq_ignore_ascii_case(column));
                    if let Some(actual) = actual {
                        column.clone_from(&actual.name);
                    }
                }
            }
            link.target.columns = targets.into();
            Ok(link)
        })
        .collect::<rusqlite::Result<_>>()?;
    Ok(SchemaMap { tables, links })
}

/// 외래 키 하나: `pragma_foreign_key_list`의 번호, 테이블(가리키는 쪽이나 가진 쪽), 열, 대상 열.
type ForeignKeyRow = (i64, Box<str>, Vec<Box<str>>, Vec<Box<str>>);

fn unnamed(kind: ConstraintKind, columns: Box<[Box<str>]>) -> ObjectInfo {
    ObjectInfo {
        name: None,
        detail: ObjectDetail::Constraint { kind, columns },
    }
}

/// 기본 키, 고유, 외래 키. SQLite 엔진은 제약 이름을 알려 주지 않아 모두 이름이 없다(`CONSTRAINT 이름`으로 적었어도).
/// 검사 제약은 알려 주지 않아 빠진다. 순서는 기본 키, 고유(적은 순서), 외래 키(적은 순서)다.
fn constraints(
    conn: &Connection,
    schema: &str,
    relation: &str,
) -> rusqlite::Result<Vec<ObjectInfo>> {
    let mut found = Vec::new();
    let primary = primary_key(conn, schema, relation)?;
    if !primary.is_empty() {
        found.push(unnamed(ConstraintKind::PrimaryKey, primary));
    }
    for (index, _, origin) in index_list(conn, schema, relation)? {
        if &*origin == "u" {
            found.push(unnamed(
                ConstraintKind::Unique,
                index_columns(conn, schema, &index)?,
            ));
        }
    }
    // 번호마다 모은다.
    let mut keys: Vec<ForeignKeyRow> = Vec::new();
    let mut statement = conn.prepare(FOREIGN_KEYS_SQL)?;
    let mut rows = statement.query([schema, relation])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let (from, to) = (name(row, 2)?, text(row, 3)?);
        match keys.last_mut() {
            Some((last, _, columns, targets)) if *last == id => {
                columns.push(from);
                targets.extend(to);
            }
            _ => keys.push((id, name(row, 1)?, vec![from], to.into_iter().collect())),
        }
    }
    found.extend(keys.into_iter().map(|(_, table, columns, targets)| {
        unnamed(
            ConstraintKind::ForeignKey(ForeignTarget {
                schema: schema.into(),
                relation: table,
                columns: targets.into(),
            }),
            columns.into(),
        )
    }));
    Ok(found)
}

/// 관계의 트리거. 때와 사건은 저장된 `CREATE TRIGGER` 글의 머리에서 읽는다. 관계 이름은 SQLite 엔진처럼 ASCII 대소문자를
/// 가리지 않고 견준다.
fn triggers(conn: &Connection, schema: &str, relation: &str) -> rusqlite::Result<Vec<ObjectInfo>> {
    let sql = format!(
        "SELECT name, sql FROM {} WHERE type = 'trigger' AND tbl_name = ?1 COLLATE NOCASE",
        schema_table(schema)
    );
    conn.prepare(&sql)?
        .query_map([relation], |row| {
            let stored = text(row, 1)?;
            // 읽지 못하면(저장된 글의 모양이 다름) 사건 없이 `BEFORE`로 둔다. 이름은 보인다.
            let (timing, events) = stored
                .as_deref()
                .and_then(|sql| create_trigger_shape(sql, SqlDialect::Sqlite))
                .map_or(
                    (TriggerTiming::Before, Box::default()),
                    |(timing, event)| (timing, Box::from([event])),
                );
            Ok(ObjectInfo {
                name: Some(name(row, 0)?),
                detail: ObjectDetail::Trigger { timing, events },
            })
        })?
        .collect()
}

/// `INTEGER PRIMARY KEY` 하나짜리 기본 키는 rowid라 NULL이 들어가지 않는다. 그 밖의 기본 키 열은 SQLite 엔진이 NULL을 받으므로
/// (`WITHOUT ROWID` 제외, 그때는 `notnull`이 1이다) 그대로 둔다.
fn mark_rowid_key(columns: &mut [ColumnMeta]) {
    let mut keys = columns
        .iter_mut()
        .filter(|column| column.key == ColumnKey::Primary);
    if let (Some(key), None) = (keys.next(), keys.next())
        && key.type_name.eq_ignore_ascii_case("INTEGER")
    {
        key.nullability = Nullability::NotNull;
    }
}
