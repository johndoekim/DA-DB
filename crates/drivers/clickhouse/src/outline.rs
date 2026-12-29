//! 데이터베이스 전체의 구조(#174). 테이블이 몇 개든 두 번 묻는다: 관계와 그 정의, 열.

use std::collections::HashMap;

use dadb_core::{
    OutlinedColumn, OutlinedPart, OutlinedRelation, PartKind, QueryError, RelationInfo,
    RelationKind, SchemaOutline, SqlDialect, without_home,
};

use crate::ask::{ask, literal};
use crate::catalog::{COLUMN_FIELDS, KIND_FIELDS, SHOWN, relation_kind};
use crate::connection::ClickHouseConnection;
use crate::ddl::{DETAIL_FIELDS, column_detail};
use crate::definition::Definition;

pub(crate) async fn schema_outline(
    conn: &mut ClickHouseConnection,
    schema: &str,
    relation: Option<&str>,
) -> Result<SchemaOutline, QueryError> {
    let home =
        |text: &str| -> Box<str> { without_home(text, schema, SqlDialect::ClickHouse).into() };
    let only = |column: &str| {
        relation.map_or_else(String::new, |name| {
            format!(" AND {column} = {}", literal(name))
        })
    };
    let tables = ask(
        conn,
        &format!(
            "SELECT name, {KIND_FIELDS}, engine_full, create_table_query, as_select, comment \
             FROM system.tables WHERE database = {}{} AND {SHOWN} ORDER BY name",
            literal(schema),
            only("name")
        ),
    )
    .await?;
    let columns = ask(
        conn,
        &format!(
            "SELECT table, {COLUMN_FIELDS}, {DETAIL_FIELDS} FROM system.columns \
             WHERE database = {}{} ORDER BY table, position",
            literal(schema),
            only("table")
        ),
    )
    .await?;

    let created: HashMap<Box<str>, Box<str>> = tables
        .iter()
        .map(|table| (table.text(0), table.text(4)))
        .collect();
    let definitions: HashMap<&str, Definition<'_>> = created
        .iter()
        .map(|(name, sql)| (&**name, Definition::parse(sql)))
        .collect();

    let relations = tables.iter().map(|table| {
        let (name, kind) = (table.text(0), relation_kind(table, 1));
        let options = match kind {
            RelationKind::Table => table.filled(3).map(|engine| format!("ENGINE = {engine}")),
            _ => definitions.get(&*name).and_then(Definition::options),
        };
        OutlinedRelation {
            comment: table.filled(6),
            options: options.as_deref().map(home),
            definition: table.filled(5).as_deref().map(home),
            ..OutlinedRelation::bare(RelationInfo { name, kind })
        }
    });
    let columns = columns.iter().map(|row| {
        let table = row.text(0);
        let detail = column_detail(row, 1);
        let extra = definitions
            .get(&*table)
            .and_then(|definition| definition.column_extra(&detail.meta.name));
        let column = OutlinedColumn {
            detail,
            collation: None,
            extra: extra.as_deref().map(home),
        };
        (table, column)
    });
    let parts = definitions.iter().flat_map(|(table, definition)| {
        let part = |kind, name, text: String| {
            let part = OutlinedPart {
                kind,
                name: Some(name),
                text: home(&text),
            };
            (Box::<str>::from(*table), part)
        };
        let checks = definition
            .constraints()
            .map(move |found| part(PartKind::Check, found.name, found.rest.to_owned()));
        // 프로젝션은 다른 순서나 집계로 미리 저장해 둔 것이라 인덱스와 같은 몫을 한다.
        let indexes = definition.indexes().map(|found| ("INDEX", found));
        let projections = definition.projections().map(|found| ("PROJECTION", found));
        let indexes = indexes.chain(projections).map(move |(word, found)| {
            part(
                PartKind::Index,
                found.name,
                format!("{word} {}", found.rest),
            )
        });
        checks.chain(indexes)
    });
    Ok(SchemaOutline::of(relations, columns, parts))
}
