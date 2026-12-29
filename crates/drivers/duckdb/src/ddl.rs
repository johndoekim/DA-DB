//! DDL과 관계 정보(#69).
//!
//! 테이블, 뷰, 인덱스, 트리거의 DDL은 엔진이 만들어 준 `CREATE` 글이다. 시퀀스의 글에는 스키마가 없고 매크로의 글은 없어서 칸으로 짓는다.
//! 테이블 DDL 뒤에는 주석과 그 테이블의 인덱스(이름순), 트리거가 온다.

use std::fmt::Write as _;

use std::collections::HashMap;

use dadb_core::{
    ColumnDetail, ColumnShape, ColumnSource, Ddl, DdlGap, DdlTarget, ObjectGroup, ObjectScope,
    RelationDetails, SqlDialect, TableShape, create_table_by_line, create_table_columns,
    qualified_name, quote_identifier, tr_format,
};

use crate::catalog::{MACROS_SQL, Row, ask, macro_arguments, unquoted};
use crate::engine::{Fault, Session};

const DIALECT: SqlDialect = SqlDialect::DuckDb;

/// 연결 스레드로 보낼 대상. [`DdlTarget`]의 이름을 가진다.
pub(crate) enum Wanted {
    Relation {
        schema: String,
        name: String,
    },
    Object {
        schema: String,
        /// 스키마 자리의 객체면 `None`이다.
        relation: Option<String>,
        group: ObjectGroup,
        name: String,
        arguments: Option<String>,
    },
}

impl Wanted {
    pub(crate) fn of(target: DdlTarget<'_>) -> Self {
        match target {
            DdlTarget::Relation { schema, name, .. } => Self::Relation {
                schema: schema.into(),
                name: name.into(),
            },
            DdlTarget::Object {
                scope,
                group,
                name,
                arguments,
            } => {
                let (schema, relation) = match scope {
                    ObjectScope::Schema(schema) => (schema, None),
                    ObjectScope::Relation { schema, relation } => (schema, Some(relation)),
                };
                Self::Object {
                    schema: schema.into(),
                    relation: relation.map(Into::into),
                    group,
                    name: name.into(),
                    arguments: arguments.map(Into::into),
                }
            }
        }
    }
}

pub(crate) fn ddl(session: &Session, wanted: &Wanted) -> Result<Ddl, Fault> {
    let statements = match wanted {
        Wanted::Relation { schema, name } => relation(session, schema, name)?,
        Wanted::Object {
            schema,
            relation: Some(relation),
            group,
            name,
            ..
        } => match group {
            ObjectGroup::Indexes => indexes(session, schema, relation, Some(name))?,
            ObjectGroup::Triggers => triggers(session, schema, relation, Some(name))?,
            // 제약을 따로 더하거나 지우는 문장이 없다.
            ObjectGroup::Constraints => return Ok(Ddl::Unavailable(DdlGap::PartOfTable)),
            _ => Vec::new(),
        },
        Wanted::Object {
            schema,
            relation: None,
            group,
            name,
            arguments,
        } => match group {
            ObjectGroup::Functions => macros(session, schema, name, arguments.as_deref())?,
            ObjectGroup::Sequences => sequence(session, schema, name)?,
            _ => Vec::new(),
        },
    };
    Ok(if statements.is_empty() {
        Ddl::Missing
    } else {
        Ddl::from_statements(DIALECT, statements)
    })
}

/// `COMMENT ON … IS '…'`.
fn comment_on(what: &str, name: &str, comment: &str) -> String {
    format!(
        "COMMENT ON {what} {name} IS '{}'",
        comment.replace('\'', "''")
    )
}

/// 테이블이나 뷰의 저장된 글.
pub(crate) struct Stored {
    pub(crate) name: Box<str>,
    pub(crate) is_view: bool,
    pub(crate) create: Box<str>,
    pub(crate) comment: Option<Box<str>>,
    pub(crate) rows: Option<u64>,
}

/// 스키마의 테이블과 뷰. `relation`을 주면 그것만 읽는다. 이름순이다.
pub(crate) fn stored(
    session: &Session,
    schema: &str,
    relation: Option<&str>,
) -> Result<Vec<Stored>, Fault> {
    let only = |column: &str| match relation {
        Some(_) => format!(" AND {column} = $2"),
        None => String::new(),
    };
    let sql = format!(
        "SELECT * FROM (SELECT table_name AS name, false, sql, comment, estimated_size \
           FROM duckdb_tables() WHERE database_name = current_database() AND NOT internal AND schema_name = $1{} \
         UNION ALL SELECT view_name, true, sql, comment, NULL FROM duckdb_views() \
         WHERE database_name = current_database() AND NOT internal AND schema_name = $1{}) \
         ORDER BY lower(name), name",
        only("table_name"),
        only("view_name"),
    );
    let values: Vec<&str> = std::iter::once(schema).chain(relation).collect();
    Ok(ask(session, &sql, &values)?
        .into_iter()
        .map(|mut row| Stored {
            name: row.name(0),
            is_view: row.is(1),
            create: row.name(2),
            comment: row.text(3),
            rows: row.int(4).and_then(|rows| u64::try_from(rows).ok()),
        })
        .collect())
}

fn relation(session: &Session, schema: &str, name: &str) -> Result<Vec<String>, Fault> {
    let Some(stored) = stored(session, schema, Some(name))?.pop() else {
        return Ok(Vec::new());
    };
    let full = qualified_name(schema, name, DIALECT);
    let (what, create) = if stored.is_view {
        ("VIEW", None)
    } else {
        ("TABLE", create_table_by_line(&stored.create, DIALECT))
    };
    let mut statements = vec![create.unwrap_or_else(|| stored.create.into())];
    statements.extend(
        stored
            .comment
            .map(|comment| comment_on(what, &full, &comment)),
    );
    for (_, column) in column_details(session, schema, Some(name))? {
        if let Some(comment) = &column.comment {
            let column = quote_identifier(&column.meta.name, DIALECT);
            statements.push(comment_on("COLUMN", &format!("{full}.{column}"), comment));
        }
    }
    if !stored.is_view {
        statements.extend(indexes(session, schema, name, None)?);
        statements.extend(triggers(session, schema, name, None)?);
    }
    Ok(statements)
}

fn indexes(
    session: &Session,
    schema: &str,
    relation: &str,
    name: Option<&str>,
) -> Result<Vec<String>, Fault> {
    const SQL: &str = "SELECT index_name, sql, comment FROM duckdb_indexes() \
         WHERE database_name = current_database() AND schema_name = $1 AND table_name = $2 \
         ORDER BY index_name";
    let rows = ask(session, SQL, &[schema, relation])?;
    Ok(rows
        .into_iter()
        .map(|mut row| (row.name(0), row.name(1), row.text(2)))
        .filter(|(index, ..)| name.is_none_or(|name| name == &**index))
        .flat_map(|(index, create, comment)| {
            let comment = comment.map(|comment| {
                comment_on("INDEX", &qualified_name(schema, &index, DIALECT), &comment)
            });
            std::iter::once(String::from(create)).chain(comment)
        })
        .collect())
}

fn triggers(
    session: &Session,
    schema: &str,
    relation: &str,
    name: Option<&str>,
) -> Result<Vec<String>, Fault> {
    const SQL: &str = "SELECT trigger_name, sql FROM duckdb_triggers() \
         WHERE database_name = current_database() AND schema_name = $1 AND table_name = $2 \
         ORDER BY trigger_name";
    Ok(ask(session, SQL, &[schema, relation])?
        .into_iter()
        .map(|mut row| (row.name(0), row.name(1)))
        .filter(|(trigger, _)| name.is_none_or(|name| name == &**trigger))
        .map(|(_, create)| create.into())
        .collect())
}

/// 매크로 전체의 글. 겹쳐 정의한 것은 문장 하나로 함께 만들어야 하므로 모두 적는다. `arguments`와 같은 것이 없으면 비어 있다.
///
/// 엔진은 매개변수의 기본값(`y := 2`)을 알려 주지 않는다. 있었는지도 알 수 없어, 매개변수가 있으면 그렇다고 앞에 적는다.
fn macros(
    session: &Session,
    schema: &str,
    name: &str,
    arguments: Option<&str>,
) -> Result<Vec<String>, Fault> {
    let sql = format!("{MACROS_SQL} AND schema_name = $1 AND function_name = $2");
    let rows = ask(session, &sql, &[schema, name])?;
    let mut found = arguments.is_none();
    let mut comment = None;
    let mut has_parameters = false;
    let bodies: Vec<String> = rows
        .into_iter()
        .map(|mut row| {
            comment = row.text(5).or_else(|| comment.take());
            let body = row.name(4);
            let body = if row.is(3) {
                format!("TABLE {body}")
            } else {
                body.into()
            };
            let (parameters, shown) = parameters(&mut row);
            has_parameters |= !parameters.is_empty();
            found |= arguments == Some(&*shown);
            format!("({parameters}) AS {body}")
        })
        .collect();
    if !found || bodies.is_empty() {
        return Ok(Vec::new());
    }
    let full = qualified_name(schema, name, DIALECT);
    let note = if has_parameters {
        tr_format!(
            "-- DuckDB는 매개변수의 기본값을 알려 주지 않습니다. 기본값이 있었다면 다시 적어야 합니다\n",
            "-- DuckDB does not report default values of parameters. Add them back if there were any\n"
        )
    } else {
        String::new()
    };
    let create = format!("{note}CREATE MACRO {full}{}", bodies.join(", "));
    let comment = comment.map(|comment| comment_on("MACRO", &full, &comment));
    Ok(std::iter::once(create).chain(comment).collect())
}

/// 매크로의 매개변수: SQL로 쓴 것과 트리에 보이는 것([`macro_arguments`]).
fn parameters(row: &mut Row) -> (String, Box<str>) {
    let (names, types) = (row.list(1), row.list(2));
    let quoted: Vec<Box<str>> = names
        .iter()
        .map(|name| quote_identifier(name, DIALECT).into())
        .collect();
    (
        macro_arguments(&quoted, &types).into(),
        macro_arguments(&names, &types),
    )
}

fn sequence(session: &Session, schema: &str, name: &str) -> Result<Vec<String>, Fault> {
    const SQL: &str = "SELECT increment_by, min_value, max_value, start_value, cycle, comment \
         FROM duckdb_sequences() \
         WHERE database_name = current_database() AND schema_name = $1 AND sequence_name = $2";
    let Some(mut row) = ask(session, SQL, &[schema, name])?.pop() else {
        return Ok(Vec::new());
    };
    let full = qualified_name(schema, name, DIALECT);
    let mut create = format!("CREATE SEQUENCE {full}");
    for (word, at) in [
        ("INCREMENT BY", 0),
        ("MINVALUE", 1),
        ("MAXVALUE", 2),
        ("START WITH", 3),
    ] {
        if let Some(number) = row.int(at) {
            let _ = write!(create, " {word} {number}");
        }
    }
    if row.is(4) {
        create.push_str(" CYCLE");
    }
    let comment = row
        .text(5)
        .map(|comment| comment_on("SEQUENCE", &full, &comment));
    Ok(std::iter::once(create).chain(comment).collect())
}

/// 스키마의 열과 그 테이블. `relation`을 주면 그것만 읽는다. 관계 안에서는 정의 순서다.
pub(crate) fn column_details(
    session: &Session,
    schema: &str,
    relation: Option<&str>,
) -> Result<Vec<(Box<str>, ColumnDetail)>, Fault> {
    let only = if relation.is_some() {
        " AND c.table_name = $2"
    } else {
        ""
    };
    let sql = format!(
        "SELECT c.table_name, c.column_name, c.data_type, c.is_nullable, \
           k.column_name IS NOT NULL, c.is_generated, c.column_default, c.generation_expression, \
           c.comment \
         {}{only} ORDER BY c.table_name, c.column_index",
        crate::catalog::COLUMN_ROWS
    );
    let values: Vec<&str> = std::iter::once(schema).chain(relation).collect();
    Ok(ask(session, &sql, &values)?
        .into_iter()
        .map(|mut row| {
            // 엔진은 계산하는 열을 저장하지 않는다(`STORED`를 받지 않는다). 계산하는 열은 기본값 칸에도 같은 식이 든다.
            let source = if row.is(5) {
                Some(ColumnSource::Generated {
                    expression: row.name(7),
                    stored: false,
                })
            } else {
                row.text(6).map(ColumnSource::Default)
            };
            let comment = row.text(8);
            let (table, meta) = crate::catalog::column(row);
            (
                table,
                ColumnDetail {
                    meta,
                    source,
                    comment,
                },
            )
        })
        .collect())
}

pub(crate) fn relation_details(
    session: &Session,
    schema: &str,
    relation: &str,
) -> Result<Option<RelationDetails>, Fault> {
    let Some(stored) = stored(session, schema, Some(relation))?.pop() else {
        return Ok(None);
    };
    Ok(Some(RelationDetails {
        columns: column_details(session, schema, Some(relation))?
            .into_iter()
            .map(|(_, column)| column)
            .collect(),
        estimated_rows: stored.rows,
        // 엔진은 테이블의 크기를 알려 주지 않는다. 저장된 조각을 모두 읽어 더할 수는 있지만 큰 테이블에서 오래 걸린다.
        sizes: None,
        storage: None,
        comment: stored.comment,
    }))
}

/// 저장된 `CREATE TABLE` 글의 열마다 기본과 다른 정렬 규칙. 열 정보에는 없다.
pub(crate) fn collations(create: &str) -> HashMap<Box<str>, Box<str>> {
    create_table_columns(create, DIALECT)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|column| {
            let name = unquoted(column.name).unwrap_or_else(|| column.name.into());
            Some((name, column.collation?.into()))
        })
        .collect()
}

/// 고칠 테이블의 구조(#172).
pub(crate) fn table_shape(
    session: &Session,
    schema: &str,
    table: &str,
) -> Result<Option<TableShape>, Fault> {
    let Some(stored) = stored(session, schema, Some(table))?
        .pop()
        .filter(|stored| !stored.is_view)
    else {
        return Ok(None);
    };
    let collations = collations(&stored.create);
    let columns = column_details(session, schema, Some(table))?
        .into_iter()
        .map(|(_, mut column)| {
            if let Some(collation) = collations.get(&column.meta.name) {
                column.meta.type_name =
                    format!("{} COLLATE {collation}", column.meta.type_name).into();
            }
            ColumnShape::from(column)
        })
        .collect();
    Ok(Some(TableShape {
        comment: stored.comment,
        columns,
    }))
}

#[cfg(test)]
mod tests {
    use super::collations;

    #[test]
    fn collations_are_read_from_the_stored_table() {
        let found = collations(
            "CREATE TABLE a.p(id INTEGER PRIMARY KEY, \"b c\" VARCHAR COLLATE nocase, d VARCHAR);",
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found.get("b c").map(|name| &**name), Some("nocase"));
    }
}
