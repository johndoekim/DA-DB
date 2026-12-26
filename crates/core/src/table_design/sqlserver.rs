//! SQL Server의 문장.
//!
//! 기본값은 이름이 있는 제약이다. 열의 타입을 바꾸거나 열을 지우려면 먼저 지워야 한다. 이름은 `sp_rename`으로, 주석은
//! `MS_Description` 확장 속성으로 바꾼다.

use super::write::{
    Changes, ColumnChange, alter_table, constraints, create_table, ident, indexes, join,
    ordered_renames, primary_key, text_literal,
};
use super::{ColumnDraft, NamedBy, Numbering, TableDraft};
use crate::catalog::Nullability;
use crate::ident::qualified_name;
use crate::sql_check::SqlDialect;

const DIALECT: SqlDialect = SqlDialect::SqlServer;

/// 서버는 적지 않은 NULL을 세션의 설정대로 정하므로 늘 적는다.
fn null_text(column: &ColumnDraft) -> &'static str {
    match column.accepts() {
        Nullability::NotNull => " NOT NULL",
        Nullability::Nullable => " NULL",
    }
}

fn column_line(column: &ColumnDraft) -> String {
    let numbering = match column.numbering {
        Numbering::None => "",
        Numbering::Auto => " IDENTITY(1,1)",
    };
    format!(
        "{} {}{numbering}{}{}",
        ident(&column.name, DIALECT),
        column.type_text.trim(),
        null_text(column),
        super::write::default_text(column)
    )
}

pub(super) fn create(schema: &str, draft: &TableDraft) -> Vec<String> {
    let name = draft.name.trim();
    let table = qualified_name(schema, name, DIALECT);
    let lines = draft
        .columns
        .iter()
        .map(column_line)
        .chain(primary_key(draft, DIALECT))
        .chain(constraints(draft, DIALECT));
    let place = CommentPlace {
        schema,
        table: name,
    };
    let comments = draft
        .columns
        .iter()
        .filter(|column| !column.comment.is_empty())
        .map(|column| place.set(Some(&column.name), None, &column.comment));
    std::iter::once(create_table(&table, lines))
        .chain(create_indexes(&table, draft))
        .chain((!draft.comment.is_empty()).then(|| place.set(None, None, &draft.comment)))
        .chain(comments)
        .collect()
}

pub(super) fn alter(changes: &Changes<'_>) -> Vec<String> {
    let table = changes.table(DIALECT);
    let mut out: Vec<String> = Vec::new();
    let index_names = changes
        .dropped_indexes
        .iter()
        .filter_map(|index| index.name.as_deref());
    out.extend(index_names.map(|name| format!("DROP INDEX {} ON {table}", ident(name, DIALECT))));
    let old_primary = changes.design.primary_name();
    // 지울 열의 기본값도 제약이라 먼저 지운다.
    let doomed_defaults = changes.dropped_columns.iter().filter_map(|column| {
        let super::ShapeValue::Given(Some(default)) = &column.value else {
            return None;
        };
        Some(&*default.constraint.as_ref()?.name)
    });
    let dropped = join(
        changes
            .drops_primary()
            .then_some(old_primary)
            .flatten()
            .into_iter()
            .chain(
                changes
                    .dropped_constraints
                    .iter()
                    .filter_map(|constraint| constraint.name.as_deref()),
            )
            .chain(doomed_defaults)
            .map(|name| ident(name, DIALECT)),
    );
    if !dropped.is_empty() {
        out.push(format!("ALTER TABLE {table} DROP CONSTRAINT {dropped}"));
    }
    let columns = join(
        changes
            .dropped_columns
            .iter()
            .map(|column| ident(&column.name, DIALECT)),
    );
    if !columns.is_empty() {
        out.push(format!("ALTER TABLE {table} DROP COLUMN {columns}"));
    }
    out.extend(ordered_renames(changes).into_iter().map(|(from, to)| {
        rename(
            &format!("{table}.{}", bracketed(&from)),
            &to,
            Some("COLUMN"),
        )
    }));
    out.extend(
        changes
            .changed
            .iter()
            .flat_map(|change| column_statements(&table, change)),
    );
    let added = join(changes.added.iter().map(|column| column_line(column)));
    if !added.is_empty() {
        out.push(format!("ALTER TABLE {table} ADD {added}"));
    }
    // 서버가 지은 이름(`PK__…`)은 새로 짓게 둔다.
    let kept_name = old_primary.filter(|name| !name.starts_with("PK__"));
    let keys: Vec<String> = changes
        .new_primary(DIALECT)
        .map(|key| {
            kept_name.map_or(key.clone(), |name| {
                format!("CONSTRAINT {} {key}", ident(name, DIALECT))
            })
        })
        .into_iter()
        .chain(constraints(changes.draft, DIALECT))
        .collect();
    out.extend(
        keys.iter()
            .filter_map(|key| alter_table(&table, &[format!("ADD {key}")])),
    );
    out.extend(create_indexes(&table, changes.draft));
    out.extend(comments(changes));
    out.extend(
        changes
            .renamed_table()
            .map(|name| rename(&table, name, None)),
    );
    out
}

/// 열 하나의 타입, NULL, 기본값. 이름은 이미 바꿨다.
fn column_statements(table: &str, change: &ColumnChange<'_>) -> Vec<String> {
    let mut out = Vec::new();
    let name = ident(&change.now.name, DIALECT);
    let redefined = change.retyped() || change.null_changed();
    // 기본값이 걸린 열은 타입을 바꿀 수 없다.
    let rebinds = change.default_changed() || change.retyped();
    let constraint = change
        .old_default()
        .and_then(|default| default.constraint.as_ref());
    if let Some(constraint) = constraint
        && rebinds
    {
        out.push(format!(
            "ALTER TABLE {table} DROP CONSTRAINT {}",
            ident(&constraint.name, DIALECT)
        ));
    }
    if redefined {
        out.push(format!(
            "ALTER TABLE {table} ALTER COLUMN {name} {}{}",
            change.now.type_text.trim(),
            null_text(change.now)
        ));
    }
    let default = change.now.default.trim();
    if rebinds && !default.is_empty() {
        let named = constraint
            .filter(|constraint| constraint.named_by == NamedBy::User)
            .map_or_else(String::new, |constraint| {
                format!("CONSTRAINT {} ", ident(&constraint.name, DIALECT))
            });
        out.push(format!(
            "ALTER TABLE {table} ADD {named}DEFAULT {default} FOR {name}"
        ));
    }
    out
}

fn create_indexes<'a>(table: &'a str, draft: &'a TableDraft) -> impl Iterator<Item = String> + 'a {
    indexes(draft, DIALECT).map(move |(name, unique, columns)| {
        format!("CREATE {unique}INDEX {name} ON {table} ({columns})")
    })
}

/// `sp_rename`이 받는 이름. 늘 대괄호로 감싼다.
fn bracketed(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

/// 이름을 바꾸는 문장. `path`는 지금 이름의 SQL 글이고 `to`는 이름 그대로다.
pub(super) fn rename(path: &str, to: &str, kind: Option<&str>) -> String {
    let kind = kind.map_or_else(String::new, |kind| format!(", N'{kind}'"));
    format!(
        "EXEC sp_rename {}, {}{kind}",
        text_literal(path, DIALECT),
        text_literal(to, DIALECT)
    )
}

fn comments(changes: &Changes<'_>) -> Vec<String> {
    // 테이블의 이름은 마지막에 바꾼다.
    let place = CommentPlace {
        schema: &changes.design.schema,
        table: &changes.design.name,
    };
    let table = changes
        .new_comment()
        .map(|comment| place.set(None, changes.design.shape.comment.as_deref(), comment));
    let kept = changes.changed.iter().filter_map(|change| {
        let comment = change.new_comment()?;
        Some(place.set(
            Some(&change.now.name),
            change.was.comment.as_deref(),
            comment,
        ))
    });
    let added = changes
        .added
        .iter()
        .filter(|column| !column.comment.is_empty())
        .map(|column| place.set(Some(&column.name), None, &column.comment));
    table.into_iter().chain(kept).chain(added).collect()
}

/// 주석을 달 자리.
struct CommentPlace<'a> {
    schema: &'a str,
    table: &'a str,
}

impl CommentPlace<'_> {
    /// `column`(없으면 테이블)의 주석을 바꾸는 문장. 있던 것은 고치고, 빈 글이면 지운다.
    fn set(&self, column: Option<&str>, was: Option<&str>, comment: &str) -> String {
        let procedure = match (was, comment) {
            (_, "") => "sp_dropextendedproperty",
            (Some(_), _) => "sp_updateextendedproperty",
            (None, _) => "sp_addextendedproperty",
        };
        let literal = text_literal(comment, DIALECT);
        // 프로시저의 인자에는 식을 쓰지 못한다. 리터럴로 적지 못하는 글은 변수에 담는다.
        let computed = !literal.starts_with('N');
        let value = match comment {
            "" => String::new(),
            _ if computed => ", @text".to_owned(),
            _ => format!(", {literal}"),
        };
        let mut out = format!(
            "EXEC {procedure} N'MS_Description'{value}, N'SCHEMA', {}, N'TABLE', {}",
            text_literal(self.schema, DIALECT),
            text_literal(self.table, DIALECT)
        );
        if let Some(column) = column {
            out.push_str(", N'COLUMN', ");
            out.push_str(&text_literal(column.trim(), DIALECT));
        }
        if computed {
            // 확장 속성은 7500바이트까지다. 넘으면 서버가 거절하게 변수는 그보다 크게 둔다.
            let batch = format!("DECLARE @text nvarchar(4000) = {literal}; {out}");
            out = format!("EXEC sp_executesql {}", text_literal(&batch, DIALECT));
        }
        out
    }
}
