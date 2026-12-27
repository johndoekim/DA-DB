//! DDL과 관계 정보(#69).
//!
//! DDL은 SQLite 엔진이 `sqlite_schema`에 저장한 `CREATE` 글 그대로다. 저장된 글에는 스키마가 없어(붙인 DB의 것도)
//! 연결의 `main`에서 실행하는 글이다. 테이블 DDL 뒤에는 그 테이블의 인덱스(이름순)와 트리거(만든 순서. 같은 사건의
//! 트리거가 실행되는 순서는 만든 순서로 정해진다)가, 뷰 DDL 뒤에는 트리거가 온다. 테이블 정의가 만든 인덱스(글이
//! NULL인 `sqlite_autoindex_…`)와 제약은 따로 된 문장이 없다. 이름은 SQLite 엔진처럼 ASCII 대소문자를 가리지 않고
//! 견준다.

use dadb_core::{
    ColumnClauses, ColumnDetail, ColumnShape, ColumnSource, Ddl, DdlGap, DdlTarget, IdentityKind,
    ObjectGroup, ObjectScope, RelationDetails, SqlDialect, TableShape, create_table_columns,
};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension as _};

use crate::catalog::{self, SCHEMA_EXISTS_SQL, schema_table, text};

/// 열의 기본값 글과 숨김 표시(`hidden` 2는 읽을 때 계산하는 생성 열, 3은 저장하는 생성 열). 트리의 열 정보와 같은
/// 줄이다(`catalog::columns`).
const SOURCES_SQL: &str = "SELECT dflt_value, hidden FROM pragma_table_xinfo(?2, ?1) \
     WHERE hidden <> 1 ORDER BY cid";

/// 연결 스레드로 보낼 대상. [`DdlTarget`]의 이름을 가진다.
pub(crate) enum Wanted {
    Relation {
        schema: String,
        name: String,
    },
    Index {
        schema: String,
        relation: String,
        name: String,
    },
    /// 제약은 이름이 없어(`catalog::constraints`) 관계만 본다.
    Constraint {
        schema: String,
        relation: String,
    },
    Trigger {
        schema: String,
        relation: String,
        name: String,
    },
    /// SQLite 엔진에 없는 묶음(함수, 프로시저, 시퀀스)이나 스키마 자리의 묶음.
    Nothing,
}

impl Wanted {
    pub(crate) fn of(target: DdlTarget<'_>) -> Self {
        let DdlTarget::Object {
            scope: ObjectScope::Relation { schema, relation },
            group,
            name,
            ..
        } = target
        else {
            return match target {
                DdlTarget::Relation { schema, name, .. } => Self::Relation {
                    schema: schema.into(),
                    name: name.into(),
                },
                DdlTarget::Object { .. } => Self::Nothing,
            };
        };
        let (schema, relation, name) = (schema.into(), relation.into(), name.into());
        match group {
            ObjectGroup::Indexes => Self::Index {
                schema,
                relation,
                name,
            },
            ObjectGroup::Constraints => Self::Constraint { schema, relation },
            ObjectGroup::Triggers => Self::Trigger {
                schema,
                relation,
                name,
            },
            ObjectGroup::Functions | ObjectGroup::Procedures | ObjectGroup::Sequences => {
                Self::Nothing
            }
        }
    }

    fn schema(&self) -> Option<&str> {
        match self {
            Self::Relation { schema, .. }
            | Self::Index { schema, .. }
            | Self::Constraint { schema, .. }
            | Self::Trigger { schema, .. } => Some(schema),
            Self::Nothing => None,
        }
    }
}

fn schema_exists(conn: &Connection, schema: &str) -> rusqlite::Result<bool> {
    conn.query_row(SCHEMA_EXISTS_SQL, [schema], |row| row.get(0))
}

/// 관계의 종류(`table`, `view`)와 저장된 글.
type RelationRow = (Box<str>, Option<Box<str>>);

fn relation_row(
    conn: &Connection,
    schema: &str,
    name: &str,
) -> rusqlite::Result<Option<RelationRow>> {
    let sql = format!(
        "SELECT type, sql FROM {} WHERE type IN ('table', 'view') AND name = ?1 COLLATE NOCASE",
        schema_table(schema)
    );
    conn.query_row(&sql, [name], |row| Ok((row.get(0)?, text(row, 1)?)))
        .optional()
}

/// 관계에 딸린 객체의 저장된 글.
enum Stored {
    Missing,
    /// 글이 NULL이다(테이블 정의가 만든 인덱스).
    Implicit,
    Text(Box<str>),
}

/// 관계에 딸린 객체(`kind`는 `index`나 `trigger`)의 저장된 글.
fn stored(
    conn: &Connection,
    schema: &str,
    kind: &str,
    relation: &str,
    name: &str,
) -> rusqlite::Result<Stored> {
    let sql = format!(
        "SELECT sql FROM {} WHERE type = ?1 AND name = ?2 COLLATE NOCASE \
           AND tbl_name = ?3 COLLATE NOCASE",
        schema_table(schema)
    );
    Ok(
        match conn
            .query_row(&sql, [kind, name, relation], |row| text(row, 0))
            .optional()?
        {
            None => Stored::Missing,
            Some(None) => Stored::Implicit,
            Some(Some(sql)) => Stored::Text(sql),
        },
    )
}

pub(crate) fn ddl(conn: &Connection, wanted: &Wanted) -> rusqlite::Result<Ddl> {
    // 없는 스키마를 넣으면 빈 결과가 아니라 에러(`unknown database`)다.
    match wanted.schema() {
        Some(schema) if schema_exists(conn, schema)? => {}
        _ => return Ok(Ddl::Missing),
    }
    Ok(match wanted {
        Wanted::Relation { schema, name } => relation_ddl(conn, schema, name)?,
        Wanted::Index {
            schema,
            relation,
            name,
        } => match stored(conn, schema, "index", relation, name)? {
            Stored::Text(sql) => Ddl::from_statements(SqlDialect::Sqlite, [sql]),
            Stored::Implicit => Ddl::Unavailable(DdlGap::PartOfTable),
            Stored::Missing => Ddl::Missing,
        },
        Wanted::Constraint { schema, relation } => match relation_row(conn, schema, relation)? {
            Some((kind, _)) if &*kind == "table" => Ddl::Unavailable(DdlGap::PartOfTable),
            _ => Ddl::Missing,
        },
        Wanted::Trigger {
            schema,
            relation,
            name,
        } => match stored(conn, schema, "trigger", relation, name)? {
            Stored::Text(sql) => Ddl::from_statements(SqlDialect::Sqlite, [sql]),
            Stored::Implicit | Stored::Missing => Ddl::Missing,
        },
        Wanted::Nothing => Ddl::Missing,
    })
}

fn relation_ddl(conn: &Connection, schema: &str, name: &str) -> rusqlite::Result<Ddl> {
    let Some((kind, create)) = relation_row(conn, schema, name)? else {
        return Ok(Ddl::Missing);
    };
    // SQLite 엔진의 내부 테이블(`sqlite_schema`)만 글이 없다.
    let Some(create) = create else {
        return Ok(Ddl::Unavailable(DdlGap::Unsupported));
    };
    let mut statements = vec![create];
    let table = schema_table(schema);
    if &*kind == "table" {
        let sql = format!(
            "SELECT sql FROM {table} WHERE type = 'index' AND tbl_name = ?1 COLLATE NOCASE \
               AND sql IS NOT NULL ORDER BY name"
        );
        statements.extend(stored_list(conn, &sql, name)?);
    }
    let sql = format!(
        "SELECT sql FROM {table} WHERE type = 'trigger' AND tbl_name = ?1 COLLATE NOCASE \
           AND sql IS NOT NULL ORDER BY rowid"
    );
    statements.extend(stored_list(conn, &sql, name)?);
    Ok(Ddl::from_statements(SqlDialect::Sqlite, statements))
}

fn stored_list(conn: &Connection, sql: &str, relation: &str) -> rusqlite::Result<Vec<Box<str>>> {
    conn.prepare(sql)?
        .query_map([relation], |row| text(row, 0))?
        .filter_map(Result::transpose)
        .collect()
}

/// 관계 정보. 행 수 어림은 `ANALYZE`가 만든 `sqlite_stat1`이 있을 때만 있다. 크기(`dbstat` 가상 테이블은 빌드에 따라
/// 없다), 저장 방식, 주석은 SQLite 엔진에 없다.
pub(crate) fn relation_details(
    conn: &Connection,
    schema: &str,
    relation: &str,
) -> rusqlite::Result<Option<RelationDetails>> {
    if !schema_exists(conn, schema)? {
        return Ok(None);
    }
    let Some((kind, create)) = relation_row(conn, schema, relation)? else {
        return Ok(None);
    };
    let columns = column_details(conn, schema, relation, create.as_deref())?;
    let estimated_rows = if &*kind == "table" {
        estimated_rows(conn, schema, relation)?
    } else {
        None
    };
    Ok(Some(RelationDetails {
        columns,
        estimated_rows,
        sizes: None,
        storage: None,
        comment: None,
    }))
}

/// 열의 정보. `create`는 관계의 저장된 글이다.
pub(crate) fn column_details(
    conn: &Connection,
    schema: &str,
    relation: &str,
    create: Option<&str>,
) -> rusqlite::Result<Vec<ColumnDetail>> {
    let metas = catalog::columns(conn, schema, relation)?;
    let sources: Vec<(Option<Box<str>>, i64)> = conn
        .prepare(SOURCES_SQL)?
        .query_map([schema, relation], |row| Ok((text(row, 0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    // 저장된 글에서 읽은 열 정의. 수가 다르면(읽지 못함) 쓰지 않는다.
    let clauses = create
        .and_then(|sql| create_table_columns(sql, SqlDialect::Sqlite))
        .filter(|clauses| clauses.len() == metas.len())
        .unwrap_or_default();
    Ok(metas
        .into_iter()
        .zip(sources)
        .enumerate()
        .map(|(position, (meta, (default, hidden)))| ColumnDetail {
            meta,
            source: column_source(default, hidden, clauses.get(position)),
            comment: None,
        })
        .collect())
}

/// 고칠 테이블의 구조(#172). SQLite 엔진에는 주석이 없다.
pub(crate) fn table_shape(
    conn: &Connection,
    schema: &str,
    table: &str,
) -> rusqlite::Result<Option<TableShape>> {
    if !schema_exists(conn, schema)? {
        return Ok(None);
    }
    let Some((kind, create)) = relation_row(conn, schema, table)? else {
        return Ok(None);
    };
    if &*kind != "table" {
        return Ok(None);
    }
    let columns = column_details(conn, schema, table, create.as_deref())?;
    Ok(Some(TableShape {
        comment: None,
        columns: columns.into_iter().map(ColumnShape::from).collect(),
    }))
}

/// 열의 값이 어디서 오는지. 생성 열의 식과 `AUTOINCREMENT`는 저장된 `CREATE TABLE` 글(`clause`)에서 읽는다. 식을
/// 읽지 못하면 `?`다.
fn column_source(
    default: Option<Box<str>>,
    hidden: i64,
    clause: Option<&ColumnClauses<'_>>,
) -> Option<ColumnSource> {
    if hidden == 2 || hidden == 3 {
        return Some(ColumnSource::Generated {
            expression: clause
                .and_then(|clause| clause.generated)
                .unwrap_or("?")
                .into(),
            stored: hidden == 3,
        });
    }
    if clause.is_some_and(|clause| clause.autoincrement) {
        return Some(ColumnSource::Identity(IdentityKind::AutoIncrement));
    }
    default.map(ColumnSource::Default)
}

/// `sqlite_stat1`의 테이블 행 수(어느 줄이든 `stat`의 첫 수). 인덱스 없는 테이블의 줄(`idx` NULL)을 먼저 본다.
fn estimated_rows(
    conn: &Connection,
    schema: &str,
    relation: &str,
) -> rusqlite::Result<Option<u64>> {
    let exists = format!(
        "SELECT EXISTS (SELECT 1 FROM {} WHERE type = 'table' AND name = 'sqlite_stat1')",
        schema_table(schema)
    );
    if !conn.query_row(&exists, [], |row| row.get::<_, bool>(0))? {
        return Ok(None);
    }
    let sql = format!(
        "SELECT stat FROM \"{}\".sqlite_stat1 WHERE tbl = ?1 COLLATE NOCASE \
         ORDER BY idx IS NOT NULL LIMIT 1",
        schema.replace('"', "\"\"")
    );
    Ok(conn
        .query_row(&sql, [relation], |row| {
            Ok(match row.get_ref(0)? {
                ValueRef::Integer(count) => u64::try_from(count).ok(),
                ValueRef::Text(stat) => std::str::from_utf8(stat).ok().and_then(first_count),
                _ => None,
            })
        })
        .optional()?
        .flatten())
}

/// `stat` 글(`행수 인덱스열마다평균…`)의 첫 수.
fn first_count(stat: &str) -> Option<u64> {
    stat.split_ascii_whitespace().next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use dadb_core::{ColumnClauses, ColumnSource, IdentityKind};

    use super::{column_source, first_count};

    fn clause(generated: Option<&str>, autoincrement: bool) -> ColumnClauses<'_> {
        ColumnClauses {
            name: "c",
            generated,
            collation: None,
            autoincrement,
        }
    }

    #[test]
    fn column_source_prefers_generation_then_autoincrement_then_default() {
        let generated = clause(Some("a * 2"), false);
        assert_eq!(
            column_source(None, 3, Some(&generated)),
            Some(ColumnSource::Generated {
                expression: "a * 2".into(),
                stored: true
            })
        );
        assert_eq!(
            column_source(None, 2, None),
            Some(ColumnSource::Generated {
                expression: "?".into(),
                stored: false
            })
        );
        assert_eq!(
            column_source(None, 0, Some(&clause(None, true))),
            Some(ColumnSource::Identity(IdentityKind::AutoIncrement))
        );
        assert_eq!(
            column_source(Some("'x'".into()), 0, Some(&clause(None, false))),
            Some(ColumnSource::Default("'x'".into()))
        );
        assert_eq!(column_source(None, 0, None), None);
    }

    #[test]
    fn row_count_is_the_first_number_of_stat() {
        assert_eq!(first_count("1200 3 1"), Some(1200));
        assert_eq!(first_count("7"), Some(7));
        assert_eq!(first_count(""), None);
        assert_eq!(first_count("x 1"), None);
    }
}
