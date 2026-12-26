//! `SQLite`의 문장. 이미 있는 테이블에는 열 더하기·지우기·이름 바꾸기와 인덱스만 된다.

use super::write::{
    Changes, constraints, create_table, default_text, ident, indexes, not_null, ordered_renames,
    primary_key,
};
use super::{ColumnDraft, Numbering, TableDraft};
use crate::ident::qualified_name;
use crate::sql_check::SqlDialect;

const DIALECT: SqlDialect = SqlDialect::Sqlite;

/// 자동 번호 열은 기본 키를 열에 바로 적어야 한다.
fn column_line(column: &ColumnDraft) -> String {
    let name = ident(&column.name, DIALECT);
    let type_text = match column.type_text.trim() {
        "" => String::new(),
        text => format!(" {text}"),
    };
    match column.numbering {
        Numbering::Auto => format!("{name}{type_text} PRIMARY KEY AUTOINCREMENT"),
        Numbering::None => format!(
            "{name}{type_text}{}{}",
            not_null(column),
            default_text(column)
        ),
    }
}

pub(super) fn create(schema: &str, draft: &TableDraft) -> Vec<String> {
    let table = qualified_name(schema, draft.name.trim(), DIALECT);
    let numbered = draft
        .columns
        .iter()
        .any(|column| column.numbering == Numbering::Auto);
    let lines = draft
        .columns
        .iter()
        .map(column_line)
        .chain((!numbered).then(|| primary_key(draft, DIALECT)).flatten())
        .chain(constraints(draft, DIALECT));
    std::iter::once(create_table(&table, lines))
        .chain(create_indexes(schema, draft.name.trim(), draft))
        .collect()
}

pub(super) fn alter(changes: &Changes<'_>) -> Vec<String> {
    let table = changes.table(DIALECT);
    let schema = &changes.design.schema;
    let drop_indexes = changes
        .dropped_indexes
        .iter()
        .filter_map(|index| index.name.as_deref())
        .map(|name| format!("DROP INDEX {}", qualified_name(schema, name, DIALECT)));
    let drop_columns = changes.dropped_columns.iter().map(|column| {
        format!(
            "ALTER TABLE {table} DROP COLUMN {}",
            ident(&column.name, DIALECT)
        )
    });
    let renames = ordered_renames(changes).into_iter().map(|(from, to)| {
        format!(
            "ALTER TABLE {table} RENAME COLUMN {} TO {}",
            ident(&from, DIALECT),
            ident(&to, DIALECT)
        )
    });
    let adds = changes
        .added
        .iter()
        .map(|column| format!("ALTER TABLE {table} ADD COLUMN {}", column_line(column)));
    drop_indexes
        .chain(drop_columns)
        .chain(renames)
        .chain(adds)
        .chain(create_indexes(schema, &changes.design.name, changes.draft))
        .chain(
            changes
                .renamed_table()
                .map(|name| format!("ALTER TABLE {table} RENAME TO {}", ident(name, DIALECT))),
        )
        .collect()
}

/// 스키마는 인덱스의 이름에 붙인다. 테이블의 이름에는 쓸 수 없다.
fn create_indexes<'a>(
    schema: &'a str,
    table: &'a str,
    draft: &'a TableDraft,
) -> impl Iterator<Item = String> + 'a {
    indexes(draft, DIALECT).map(move |(name, unique, columns)| {
        format!(
            "CREATE {unique}INDEX {}.{name} ON {} ({columns})",
            ident(schema, DIALECT),
            ident(table, DIALECT)
        )
    })
}
