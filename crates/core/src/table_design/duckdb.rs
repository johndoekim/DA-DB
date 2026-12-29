//! `DuckDB`의 문장(#186).
//!
//! `ALTER TABLE` 한 문장은 한 가지만 바꾼다. 인덱스가 있는 테이블은 고칠 수 없어, 지울 인덱스를 먼저 지우고 새 인덱스는 테이블
//! 이름까지 바꾼 뒤 맨 끝에 만든다.

use super::write::{
    Changes, ColumnChange, constraints, create_table, default_text, ident, indexes, not_null,
    ordered_renames, primary_key, text_literal,
};
use super::{ColumnDraft, TableDraft};
use crate::catalog::Nullability;
use crate::ident::qualified_name;
use crate::sql_check::SqlDialect;

const DIALECT: SqlDialect = SqlDialect::DuckDb;

fn column_line(column: &ColumnDraft) -> String {
    format!(
        "{} {}{}{}",
        ident(&column.name, DIALECT),
        column.type_text.trim(),
        default_text(column),
        not_null(column)
    )
}

pub(super) fn create(schema: &str, draft: &TableDraft) -> Vec<String> {
    let table = qualified_name(schema, draft.name.trim(), DIALECT);
    let lines = draft
        .columns
        .iter()
        .map(column_line)
        .chain(primary_key(draft, DIALECT))
        .chain(constraints(draft, DIALECT));
    let comments = draft
        .columns
        .iter()
        .filter(|column| !column.comment.is_empty())
        .map(|column| column_comment(&table, &column.name, &column.comment));
    std::iter::once(create_table(&table, lines))
        .chain((!draft.comment.is_empty()).then(|| table_comment(&table, &draft.comment)))
        .chain(comments)
        .chain(create_indexes(&table, draft))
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
    let drop_columns = changes
        .dropped_columns
        .iter()
        .map(|column| format!("DROP COLUMN {}", ident(&column.name, DIALECT)));
    let renames = ordered_renames(changes).into_iter().map(|(from, to)| {
        format!(
            "RENAME COLUMN {} TO {}",
            ident(&from, DIALECT),
            ident(&to, DIALECT)
        )
    });
    let adds = changes
        .added
        .iter()
        .map(|column| format!("ADD COLUMN {}", column_line(column)));
    let actions = drop_columns
        .chain(renames)
        .chain(changes.changed.iter().flat_map(column_actions))
        .chain(adds)
        .map(|action| format!("ALTER TABLE {table} {action}"));
    let comments = changes
        .changed
        .iter()
        .filter_map(|change| Some((change.now, change.new_comment()?)))
        .chain(
            changes
                .added
                .iter()
                .filter(|column| !column.comment.is_empty())
                .map(|column| (*column, &*column.comment)),
        )
        .map(|(column, comment)| column_comment(&table, &column.name, comment));
    let new_name = changes.renamed_table();
    let new_table = new_name.map_or_else(
        || table.clone(),
        |name| qualified_name(schema, name, DIALECT),
    );
    drop_indexes
        .chain(actions)
        .chain(
            changes
                .new_comment()
                .map(|comment| table_comment(&table, comment)),
        )
        .chain(comments)
        .chain(
            new_name.map(|name| format!("ALTER TABLE {table} RENAME TO {}", ident(name, DIALECT))),
        )
        .chain(create_indexes(&new_table, changes.draft))
        .collect()
}

/// 열 하나의 타입, 기본값, NULL. 이름은 이미 바꿨다.
fn column_actions(change: &ColumnChange<'_>) -> Vec<String> {
    let name = ident(&change.now.name, DIALECT);
    let mut actions = Vec::new();
    let default_changed = change.default_changed();
    if change.retyped() {
        // 처음 기본값은 옛 타입의 값이다. 바꿀 기본값이면 먼저 지운다.
        if default_changed && change.old_default().is_some() {
            actions.push(format!("ALTER COLUMN {name} DROP DEFAULT"));
        }
        let using = match change.now.conversion.trim() {
            "" => String::new(),
            conversion => format!(" USING {conversion}"),
        };
        actions.push(format!(
            "ALTER COLUMN {name} TYPE {}{using}",
            change.now.type_text.trim()
        ));
    }
    if default_changed {
        match change.now.default.trim() {
            "" if change.retyped() => {}
            "" => actions.push(format!("ALTER COLUMN {name} DROP DEFAULT")),
            default => actions.push(format!("ALTER COLUMN {name} SET DEFAULT {default}")),
        }
    }
    if change.null_changed() {
        let verb = match change.now.accepts() {
            Nullability::NotNull => "SET",
            Nullability::Nullable => "DROP",
        };
        actions.push(format!("ALTER COLUMN {name} {verb} NOT NULL"));
    }
    actions
}

/// 인덱스의 이름에는 스키마를 붙일 수 없다. 테이블의 스키마에 만들어진다.
fn create_indexes<'a>(table: &'a str, draft: &'a TableDraft) -> impl Iterator<Item = String> + 'a {
    indexes(draft, DIALECT).map(move |(name, unique, columns)| {
        format!("CREATE {unique}INDEX {name} ON {table} ({columns})")
    })
}

/// 주석을 달거나, 빈 글이면 지운다.
fn comment_text(comment: &str) -> String {
    if comment.is_empty() {
        "NULL".to_owned()
    } else {
        text_literal(comment, DIALECT)
    }
}

fn table_comment(table: &str, comment: &str) -> String {
    format!("COMMENT ON TABLE {table} IS {}", comment_text(comment))
}

fn column_comment(table: &str, column: &str, comment: &str) -> String {
    format!(
        "COMMENT ON COLUMN {table}.{} IS {}",
        ident(column, DIALECT),
        comment_text(comment)
    )
}
