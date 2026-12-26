//! `MySQL`과 `MariaDB`의 문장.
//!
//! 서버는 DDL마다 바로 커밋한다. 테이블 하나의 변경을 `ALTER TABLE` 한 문장에 모아, 모두 되거나 하나도 되지 않게 한다.
//!
//! 열 하나를 고치려면 정의 전체를 다시 적는다(`MODIFY`, `CHANGE`). 적지 않은 속성은 사라지므로 처음 정의에서 읽은
//! 속성([`KeptAttributes`](super::KeptAttributes))을 그대로 옮긴다.

use super::write::{
    Changes, ColumnChange, alter_table, constraint_kind, constraints, create_table, default_text,
    ident, indexes, primary_key, text_literal,
};
use super::{ColumnDraft, KeptAttributes, Numbering, TableDraft};
use crate::catalog::{ConstraintKind, Nullability, ObjectInfo};
use crate::ident::qualified_name;
use crate::sql_check::SqlDialect;

const DIALECT: SqlDialect = SqlDialect::MySql;

fn column_line(column: &ColumnDraft, kept: Option<&KeptAttributes>) -> String {
    let type_text = column.type_text.trim();
    let mut line = format!("{} {type_text}", ident(&column.name, DIALECT));
    match column.accepts() {
        Nullability::NotNull => line.push_str(" NOT NULL"),
        // 옛 설정의 서버는 NULL을 적지 않은 `timestamp`를 `NOT NULL`로 만든다.
        Nullability::Nullable if starts_with(type_text, "timestamp") => line.push_str(" NULL"),
        Nullability::Nullable => {}
    }
    line.push_str(&default_text(column));
    if column.numbering == Numbering::Auto {
        line.push_str(" AUTO_INCREMENT");
    }
    let mut push = |text: &str| {
        if !text.is_empty() {
            line.push(' ');
            line.push_str(text);
        }
    };
    if let Some(kept) = kept {
        push(&kept.attributes);
    }
    if !column.comment.is_empty() {
        push("COMMENT");
        push(&text_literal(&column.comment, DIALECT));
    }
    if let Some(kept) = kept {
        push(&kept.check);
    }
    line
}

fn starts_with(text: &str, word: &str) -> bool {
    text.get(..word.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(word))
}

pub(super) fn create(schema: &str, draft: &TableDraft) -> Vec<String> {
    let table = qualified_name(schema, draft.name.trim(), DIALECT);
    let lines = draft
        .columns
        .iter()
        .map(|column| column_line(column, None))
        .chain(primary_key(draft, DIALECT))
        .chain(constraints(draft, DIALECT))
        .chain(index_lines(draft));
    let mut statement = create_table(&table, lines);
    if !draft.comment.is_empty() {
        statement.push_str(" COMMENT = ");
        statement.push_str(&text_literal(&draft.comment, DIALECT));
    }
    vec![statement]
}

fn index_lines(draft: &TableDraft) -> impl Iterator<Item = String> + '_ {
    indexes(draft, DIALECT)
        .map(|(name, unique, columns)| format!("{unique}INDEX {name} ({columns})"))
}

pub(super) fn alter(changes: &Changes<'_>) -> Vec<String> {
    let mut actions: Vec<String> = Vec::new();
    actions.extend(
        changes
            .dropped_constraints
            .iter()
            .filter_map(|constraint| drop_constraint(constraint)),
    );
    let index_names = changes
        .dropped_indexes
        .iter()
        .filter_map(|index| index.name.as_deref());
    actions.extend(index_names.map(|name| format!("DROP INDEX {}", ident(name, DIALECT))));
    if changes.drops_primary() {
        actions.push("DROP PRIMARY KEY".to_owned());
    }
    actions.extend(
        changes
            .dropped_columns
            .iter()
            .map(|column| format!("DROP COLUMN {}", ident(&column.name, DIALECT))),
    );
    actions.extend(changes.changed.iter().map(column_action));
    actions.extend(
        changes
            .added
            .iter()
            .map(|column| format!("ADD COLUMN {}", column_line(column, None))),
    );
    let added = changes
        .new_primary(DIALECT)
        .into_iter()
        .chain(constraints(changes.draft, DIALECT))
        .chain(index_lines(changes.draft));
    actions.extend(added.map(|key| format!("ADD {key}")));
    actions.extend(
        changes
            .new_comment()
            .map(|comment| format!("COMMENT = {}", text_literal(comment, DIALECT))),
    );
    actions.extend(changes.renamed_table().map(|name| {
        format!(
            "RENAME TO {}",
            qualified_name(&changes.design.schema, name, DIALECT)
        )
    }));
    alter_table(&changes.table(DIALECT), &actions)
        .into_iter()
        .collect()
}

/// 제약마다 지우는 말이 다르다.
pub(super) fn drop_constraint(constraint: &ObjectInfo) -> Option<String> {
    let name = ident(constraint.name.as_deref()?, DIALECT);
    Some(match constraint_kind(constraint)? {
        ConstraintKind::PrimaryKey => "DROP PRIMARY KEY".to_owned(),
        ConstraintKind::Unique => format!("DROP INDEX {name}"),
        ConstraintKind::ForeignKey(_) => format!("DROP FOREIGN KEY {name}"),
        ConstraintKind::Check | ConstraintKind::Exclusion => format!("DROP CONSTRAINT {name}"),
    })
}

fn column_action(change: &ColumnChange<'_>) -> String {
    let (was, now) = (ident(&change.was.name, DIALECT), change.now);
    if !change.redefined() && change.new_comment().is_none() {
        return format!("RENAME COLUMN {was} TO {}", ident(&now.name, DIALECT));
    }
    // 열의 `CHECK`는 제 이름을 가리킨다.
    let quoted = |name: &str| format!("`{}`", name.trim().replace('`', "``"));
    let kept = KeptAttributes {
        attributes: change.was.kept.attributes.clone(),
        check: change
            .was
            .kept
            .check
            .replace(&quoted(&change.was.name), &quoted(&now.name))
            .into(),
    };
    let line = column_line(now, Some(&kept));
    if change.renamed() {
        format!("CHANGE COLUMN {was} {line}")
    } else {
        format!("MODIFY COLUMN {line}")
    }
}
