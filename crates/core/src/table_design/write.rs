//! 방언들이 함께 쓰는 것: 처음과 달라진 것 모으기, 제약의 글, 이름 바꾸는 차례.

use std::borrow::Cow;
use std::collections::BTreeSet;

use super::{
    ColumnDraft, ColumnId, ColumnShape, DefaultShape, ForeignDraft, KeyDraft, KeySpec,
    ReferentialAction, ShapeValue, TableDesign, TableDraft,
};
use crate::catalog::{ColumnKey, ConstraintKind, Nullability, ObjectDetail, ObjectInfo};
use crate::export::{Escapes, write_text_literal};
use crate::ident::{qualified_name, quote_identifier};
use crate::sql_check::SqlDialect;

/// 이미 있는 테이블에서 달라진 것.
pub(super) struct Changes<'a> {
    pub design: &'a TableDesign,
    pub draft: &'a TableDraft,
    pub dropped_columns: Vec<&'a ColumnShape>,
    /// 기본 키는 넣지 않는다([`Self::primary`]).
    pub dropped_constraints: Vec<&'a ObjectInfo>,
    pub dropped_indexes: Vec<&'a ObjectInfo>,
    /// 남아 있고 무엇이든 달라진 열.
    pub changed: Vec<ColumnChange<'a>>,
    pub added: Vec<&'a ColumnDraft>,
    pub primary: PrimaryChange,
}

/// 이미 있는 열 하나의 처음과 지금.
#[derive(Clone, Copy)]
pub(super) struct ColumnChange<'a> {
    pub was: &'a ColumnShape,
    pub now: &'a ColumnDraft,
}

/// 기본 키가 달라졌는지.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PrimaryChange {
    Same,
    /// 처음 것을 지우고(있었으면) 새로 만든다(열이 있으면).
    Replaced {
        had: bool,
    },
}

impl<'a> Changes<'a> {
    pub fn new(design: &'a TableDesign, draft: &'a TableDraft) -> Self {
        let kept: BTreeSet<usize> = draft.columns.iter().filter_map(|c| c.origin).collect();
        let columns = &design.shape.columns;
        let dropped_columns = columns
            .iter()
            .enumerate()
            .filter(|(ix, _)| !kept.contains(ix))
            .map(|(_, column)| column)
            .collect();
        let pick = |objects: &'a [ObjectInfo], chosen: &BTreeSet<usize>| {
            let picked = chosen.iter().filter_map(|ix| objects.get(*ix));
            picked.collect::<Vec<_>>()
        };
        let mut dropped_constraints = pick(&design.constraints, &draft.dropped_constraints);
        dropped_constraints
            .retain(|constraint| constraint_kind(constraint) != Some(&ConstraintKind::PrimaryKey));
        let changed = draft
            .columns
            .iter()
            .filter_map(|now| {
                let was = columns.get(now.origin?)?;
                Some(ColumnChange { was, now })
            })
            .filter(ColumnChange::is_any)
            .collect();
        Self {
            design,
            draft,
            dropped_columns,
            dropped_constraints,
            dropped_indexes: pick(&design.indexes, &draft.dropped_indexes),
            changed,
            added: draft
                .columns
                .iter()
                .filter(|column| column.origin.is_none())
                .collect(),
            primary: primary_change(columns, draft),
        }
    }

    /// 바꾸기 전의 이름.
    pub fn table(&self, dialect: SqlDialect) -> String {
        qualified_name(&self.design.schema, &self.design.name, dialect)
    }

    /// 새 테이블 이름. 그대로면 `None`이다.
    pub fn renamed_table(&self) -> Option<&'a str> {
        let name = self.draft.name.trim();
        (name != &*self.design.name).then_some(name)
    }

    /// 새 테이블 주석. 그대로면 `None`이고, 지우면 빈 글이다.
    pub fn new_comment(&self) -> Option<&'a str> {
        let was = self.design.shape.comment.as_deref().unwrap_or_default();
        (self.draft.comment != was).then_some(&*self.draft.comment)
    }

    /// 새 기본 키의 글(`PRIMARY KEY (…)`). 만들지 않으면 `None`이다.
    pub fn new_primary(&self, dialect: SqlDialect) -> Option<String> {
        match self.primary {
            PrimaryChange::Same => None,
            PrimaryChange::Replaced { .. } => primary_key(self.draft, dialect),
        }
    }

    /// 지울 기본 키가 있는지.
    pub fn drops_primary(&self) -> bool {
        self.primary == PrimaryChange::Replaced { had: true }
    }
}

fn primary_change(was: &[ColumnShape], draft: &TableDraft) -> PrimaryChange {
    let is_primary = |key: ColumnKey| key == ColumnKey::Primary;
    let before: BTreeSet<Option<usize>> = was
        .iter()
        .enumerate()
        .filter(|(_, column)| is_primary(column.key))
        .map(|(ix, _)| Some(ix))
        .collect();
    let now: Vec<Option<usize>> = draft
        .columns
        .iter()
        .filter(|column| is_primary(column.key))
        .map(|column| column.origin)
        .collect();
    let same = now.len() == before.len() && now.iter().all(|origin| before.contains(origin));
    if same {
        PrimaryChange::Same
    } else {
        PrimaryChange::Replaced {
            had: !before.is_empty(),
        }
    }
}

impl<'a> ColumnChange<'a> {
    fn is_any(&self) -> bool {
        self.renamed() || self.redefined() || self.new_comment().is_some()
    }

    pub fn renamed(&self) -> bool {
        self.now.name.trim() != &*self.was.name
    }

    pub fn retyped(&self) -> bool {
        self.now.type_text.trim() != &*self.was.type_text
    }

    pub fn null_changed(&self) -> bool {
        self.now.accepts() != self.was.nullability
    }

    /// 처음 기본값.
    pub fn old_default(&self) -> Option<&'a DefaultShape> {
        match &self.was.value {
            ShapeValue::Given(default) => default.as_ref(),
            ShapeValue::AutoNumber | ShapeValue::Computed => None,
        }
    }

    pub fn default_changed(&self) -> bool {
        let was = self.old_default().map_or("", |default| &*default.text);
        self.now.default.trim() != was
    }

    /// 타입, NULL, 기본값 가운데 달라진 것이 있는지.
    pub fn redefined(&self) -> bool {
        self.retyped() || self.null_changed() || self.default_changed()
    }

    /// 새 주석. 그대로면 `None`이고, 지우면 빈 글이다.
    pub fn new_comment(&self) -> Option<&'a str> {
        let was = self.was.comment.as_deref().unwrap_or_default();
        (self.now.comment != was).then_some(&*self.now.comment)
    }
}

pub(super) fn constraint_kind(constraint: &ObjectInfo) -> Option<&ConstraintKind> {
    match &constraint.detail {
        ObjectDetail::Constraint { kind, .. } => Some(kind),
        _ => None,
    }
}

pub(super) fn ident(name: &str, dialect: SqlDialect) -> Cow<'_, str> {
    quote_identifier(name.trim(), dialect)
}

/// 글 리터럴. `MySQL`의 `COMMENT`는 16진 글(`X'…'`)을 받지 않아 보통 글로 쓴다.
pub(super) fn text_literal(text: &str, dialect: SqlDialect) -> String {
    let escapes = match dialect {
        SqlDialect::MySql => Escapes::Export,
        SqlDialect::Postgres
        | SqlDialect::Sqlite
        | SqlDialect::SqlServer
        | SqlDialect::ClickHouse
        | SqlDialect::DuckDb => Escapes::ModeIndependent,
    };
    let mut out = String::new();
    write_text_literal(&mut out, text, dialect, escapes);
    out
}

/// `a, b`. 지운 열은 건너뛴다.
pub(super) fn column_list(draft: &TableDraft, columns: &[ColumnId], dialect: SqlDialect) -> String {
    join(
        columns
            .iter()
            .filter_map(|id| draft.column(*id))
            .map(|column| ident(&column.name, dialect)),
    )
}

pub(super) fn join<S: AsRef<str>>(items: impl Iterator<Item = S>) -> String {
    let mut out = String::new();
    for item in items {
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push_str(item.as_ref());
    }
    out
}

/// `PRIMARY KEY (a, b)`. 기본 키가 없으면 `None`이다.
pub(super) fn primary_key(draft: &TableDraft, dialect: SqlDialect) -> Option<String> {
    let names = join(
        draft
            .columns
            .iter()
            .filter(|column| column.key == ColumnKey::Primary)
            .map(|column| ident(&column.name, dialect)),
    );
    (!names.is_empty()).then(|| format!("PRIMARY KEY ({names})"))
}

/// 새 제약의 글(`CONSTRAINT 이름 …`). 인덱스는 `None`이다.
pub(super) fn constraint_text(
    draft: &TableDraft,
    key: &KeyDraft,
    dialect: SqlDialect,
) -> Option<String> {
    let body = match &key.spec {
        KeySpec::Unique(columns) => format!("UNIQUE ({})", column_list(draft, columns, dialect)),
        KeySpec::Check(condition) => format!("CHECK ({})", condition.trim()),
        KeySpec::Foreign(foreign) => foreign_text(draft, foreign, dialect),
        KeySpec::Index { .. } => return None,
    };
    let name = key.name.trim();
    Some(if name.is_empty() {
        body
    } else {
        format!("CONSTRAINT {} {body}", ident(name, dialect))
    })
}

fn foreign_text(draft: &TableDraft, foreign: &ForeignDraft, dialect: SqlDialect) -> String {
    // SQLite의 외래 키는 같은 파일의 테이블만 가리키고 스키마를 쓸 수 없다.
    let relation = if dialect == SqlDialect::Sqlite {
        ident(&foreign.relation, dialect).into_owned()
    } else {
        qualified_name(&foreign.schema, &foreign.relation, dialect)
    };
    let columns: Vec<ColumnId> = foreign.pairs.iter().filter_map(|pair| pair.from).collect();
    let mut out = format!(
        "FOREIGN KEY ({}) REFERENCES {relation} ({})",
        column_list(draft, &columns, dialect),
        join(foreign.pairs.iter().map(|pair| ident(&pair.to, dialect)))
    );
    for (event, action) in [("DELETE", foreign.on_delete), ("UPDATE", foreign.on_update)] {
        if action != ReferentialAction::NoAction {
            out.push_str(" ON ");
            out.push_str(event);
            out.push(' ');
            out.push_str(action.sql());
        }
    }
    out
}

/// 새 제약들의 글.
pub(super) fn constraints(
    draft: &TableDraft,
    dialect: SqlDialect,
) -> impl Iterator<Item = String> + '_ {
    draft
        .keys
        .iter()
        .filter_map(move |key| constraint_text(draft, key, dialect))
}

/// 새 인덱스마다 이름, `UNIQUE ` 또는 빈 글, 열.
pub(super) fn indexes(
    draft: &TableDraft,
    dialect: SqlDialect,
) -> impl Iterator<Item = (String, &'static str, String)> + '_ {
    draft.keys.iter().filter_map(move |key| {
        let KeySpec::Index { columns, kind } = &key.spec else {
            return None;
        };
        let unique = match kind {
            super::IndexKind::Plain => "",
            super::IndexKind::Unique => "UNIQUE ",
        };
        Some((
            ident(&draft.index_name(key), dialect).into_owned(),
            unique,
            column_list(draft, columns, dialect),
        ))
    })
}

/// `CREATE TABLE 이름 (줄, …)`.
pub(super) fn create_table(table: &str, lines: impl Iterator<Item = String>) -> String {
    let lines: Vec<String> = lines.collect();
    format!("CREATE TABLE {table} (\n    {}\n)", lines.join(",\n    "))
}

/// `ALTER TABLE 이름` 뒤에 할 일을 쉼표로 이은 한 문장. 할 일이 없으면 `None`이다.
pub(super) fn alter_table(table: &str, actions: &[String]) -> Option<String> {
    match actions {
        [] => None,
        [action] => Some(format!("ALTER TABLE {table} {action}")),
        actions => Some(format!(
            "ALTER TABLE {table}\n    {}",
            actions.join(",\n    ")
        )),
    }
}

/// 기본값과 NULL의 글(` DEFAULT x`, ` NOT NULL`).
pub(super) fn not_null(column: &ColumnDraft) -> &'static str {
    match column.accepts() {
        Nullability::NotNull => " NOT NULL",
        Nullability::Nullable => "",
    }
}

pub(super) fn default_text(column: &ColumnDraft) -> String {
    match column.default.trim() {
        "" => String::new(),
        default => format!(" DEFAULT {default}"),
    }
}

/// 이름을 하나씩 바꿀 차례. 새 이름을 아직 다른 열이 쓰고 있으면 그 열을 먼저 바꾼다. 서로 맞바꾸면 하나를 잠깐 다른 이름으로
/// 둔다.
pub(super) fn ordered_renames(changes: &Changes<'_>) -> Vec<(String, String)> {
    let mut waiting: Vec<(String, String)> = changes
        .changed
        .iter()
        .filter(|change| change.renamed())
        .map(|change| {
            (
                change.was.name.to_string(),
                change.now.name.trim().to_owned(),
            )
        })
        .collect();
    let mut ordered = Vec::with_capacity(waiting.len());
    while !waiting.is_empty() {
        let taken = |name: &str, except: usize| {
            waiting
                .iter()
                .enumerate()
                .any(|(ix, (from, _))| ix != except && from.eq_ignore_ascii_case(name))
        };
        let free = (0..waiting.len()).find(|&ix| !taken(&waiting[ix].1, ix));
        if let Some(ix) = free {
            ordered.push(waiting.remove(ix));
        } else {
            let (from, _) = &mut waiting[0];
            let parked = format!("dadb_moving_{}", ordered.len());
            ordered.push((std::mem::replace(from, parked.clone()), parked));
        }
    }
    ordered
}
