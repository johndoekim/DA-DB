//! 스키마 전체의 구조(#174). 테이블이 몇 개든 네 번 묻는다: 관계, 열, 제약, 인덱스.

use dadb_core::{
    ForeignTarget, OutlinedColumn, OutlinedPart, OutlinedRelation, PartKind, RelationInfo,
    RelationKind, SchemaOutline, SqlDialect, created_body, foreign_key_text, key_text,
    quote_identifier, without_home,
};

use crate::catalog::{ask, referenced, written_terms};
use crate::ddl::{collations, column_details, stored};
use crate::engine::{Fault, Session};

const DIALECT: SqlDialect = SqlDialect::DuckDb;

/// 관계의 이름과 그 관계의 제약이나 인덱스.
type Owned = (Box<str>, OutlinedPart);

pub(crate) fn schema_outline(
    session: &Session,
    schema: &str,
    relation: Option<&str>,
) -> Result<SchemaOutline, Fault> {
    let home = |text: &str| -> Box<str> { without_home(text, schema, DIALECT).into() };
    let stored = stored(session, schema, relation)?;
    let columns = column_details(session, schema, relation)?;
    let mut parts = constraints(session, schema, relation)?;
    parts.extend(indexes(session, schema, relation)?);

    let columns: Vec<(Box<str>, OutlinedColumn)> = {
        // 열은 테이블 이름순이라 테이블마다 글을 한 번만 읽는다.
        let mut current = (Box::<str>::default(), std::collections::HashMap::new());
        columns
            .into_iter()
            .map(|(table, detail)| {
                if current.0 != table {
                    let create = stored
                        .iter()
                        .find(|stored| stored.name == table && !stored.is_view)
                        .map(|stored| collations(&stored.create));
                    current = (table.clone(), create.unwrap_or_default());
                }
                let column = OutlinedColumn {
                    collation: current.1.remove(&detail.meta.name),
                    detail,
                    extra: None,
                };
                (table, column)
            })
            .collect()
    };
    let relations = stored.into_iter().map(|stored| {
        let kind = if stored.is_view {
            RelationKind::View
        } else {
            RelationKind::Table
        };
        OutlinedRelation {
            comment: stored.comment,
            definition: created_body(&stored.create, "VIEW", DIALECT)
                .map(|body| home(body.trim_end_matches(';'))),
            ..OutlinedRelation::bare(RelationInfo {
                name: stored.name,
                kind,
            })
        }
    });
    Ok(SchemaOutline::of(relations, columns, parts))
}

fn quoted(names: &[Box<str>]) -> Vec<Box<str>> {
    names
        .iter()
        .map(|name| quote_identifier(name, DIALECT).into())
        .collect()
}

/// `$1` 스키마에서 `relation`(`$2`)만 남기는 조건.
fn only(relation: Option<&str>) -> &'static str {
    if relation.is_some() {
        "AND table_name = $2"
    } else {
        ""
    }
}

/// 제약. NOT NULL은 열 정보에 있어 뺀다.
///
/// 엔진이 주는 이름은 사용자가 적은 것이 아니라 테이블과 열의 이름으로 지은 것이라 담지 않는다.
fn constraints(
    session: &Session,
    schema: &str,
    relation: Option<&str>,
) -> Result<Vec<Owned>, Fault> {
    let sql = format!(
        "SELECT table_name, constraint_type, \
           array_to_string(constraint_column_names, chr(0)), {}, \
           array_to_string(referenced_column_names, chr(0)), expression \
         FROM duckdb_constraints() \
         WHERE database_name = current_database() AND schema_name = $1 {} \
         ORDER BY table_name, constraint_index",
        referenced!(),
        only(relation)
    );
    let values: Vec<&str> = std::iter::once(schema).chain(relation).collect();
    Ok(ask(session, &sql, &values)?
        .into_iter()
        .filter_map(|mut row| {
            let columns = row.list(2);
            let (kind, text) = match &*row.name(1) {
                "PRIMARY KEY" => (
                    PartKind::PrimaryKey,
                    key_text("PRIMARY KEY", &quoted(&columns)),
                ),
                "UNIQUE" => (PartKind::Unique, key_text("UNIQUE", &quoted(&columns))),
                "CHECK" => (
                    PartKind::Check,
                    format!("CHECK {}", without_home(&row.name(5), schema, DIALECT)).into(),
                ),
                "FOREIGN KEY" => {
                    let target = ForeignTarget {
                        schema: schema.into(),
                        relation: row.name(3),
                        columns: row.list(4),
                    };
                    // 엔진은 `NO ACTION`과 `RESTRICT`만 받고 둘을 똑같이 다룬다. 어느 쪽이었는지는 알려 주지 않는다.
                    let text = foreign_key_text(&columns, &target, ["", ""], schema, DIALECT);
                    (PartKind::ForeignKey, text)
                }
                _ => return None,
            };
            let part = OutlinedPart {
                kind,
                name: None,
                text,
            };
            Some((row.name(0), part))
        })
        .collect())
}

fn indexes(session: &Session, schema: &str, relation: Option<&str>) -> Result<Vec<Owned>, Fault> {
    let sql = format!(
        "SELECT table_name, index_name, is_unique, sql FROM duckdb_indexes() \
         WHERE database_name = current_database() AND schema_name = $1 {}",
        only(relation)
    );
    let values: Vec<&str> = std::iter::once(schema).chain(relation).collect();
    Ok(ask(session, &sql, &values)?
        .into_iter()
        .map(|mut row| {
            let keyword = if row.is(2) { "UNIQUE INDEX" } else { "INDEX" };
            let part = OutlinedPart {
                kind: PartKind::Index,
                name: row.text(1),
                text: key_text(keyword, &written_terms(&row.name(3))),
            };
            (row.name(0), part)
        })
        .collect())
}
