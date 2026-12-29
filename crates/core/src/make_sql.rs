//! 테이블의 `INSERT`·`UPDATE`·`DELETE` 틀과 `IN` 목록(#164). I/O가 없는 순수 함수다. 만든 글은 실행하지 않는다.
//!
//! 결과 행을 가리키는 `UPDATE`·`DELETE`·`SELECT`는 [`EditTarget`](crate::EditTarget)이 만든다.

use std::collections::HashSet;

use crate::catalog::{ColumnFill, ColumnKey, ColumnMeta};
use crate::edit::{default_row_sql, write_compared};
use crate::export::json_keys;
use crate::format::{FormatOutcome, LINE_WIDTH, format_sql, width};
use crate::ident::{qualified_name, quote_identifier};
use crate::sql_check::SqlDialect;
use crate::value::{UtcOffsetSource, Value};

#[cfg(test)]
mod tests;

/// 틀을 만들 문장.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementKind {
    /// 새 행 하나를 넣는다.
    Insert,
    /// 키로 가리킨 행을 바꾼다.
    Update,
    /// 키로 가리킨 행을 지운다.
    Delete,
}

/// `schema.relation`의 문장 틀. 값 자리는 `:열이름`이고 `;`로 끝난다. `columns`는 테이블의 열 순서다.
///
/// - 값 자리를 채우지 않고 실행하면 어느 방언에서나 오류다. 빈 값이 들어가지 않는다.
/// - `INSERT`에는 서버가 정하는 열([`ColumnFill::Server`])을 넣지 않는다.
/// - `UPDATE`·`DELETE`의 조건은 기본 키다. 기본 키가 없으면 조건을 비운 `WHERE`로 끝난다. 채우기 전에는 문법 오류라 모든
///   행을 바꾸지 못한다.
/// - `UPDATE`가 바꿀 열이 없으면(모두 키이거나 서버가 정한다) 모든 열을 쓰고, 새 값의 자리는 `:new_열이름`이다.
#[must_use]
pub fn statement_template(
    kind: StatementKind,
    (schema, relation): (&str, &str),
    columns: &[ColumnMeta],
    dialect: SqlDialect,
) -> String {
    let table = qualified_name(schema, relation, dialect);
    let slots = Slots::new(columns, dialect);
    let is_key = |ix: usize| columns[ix].key == ColumnKey::Primary;
    let is_given = |ix: usize| columns[ix].fill == ColumnFill::Client;
    let all = 0..columns.len();
    let (head, filtered) = match kind {
        StatementKind::Insert => {
            let given: Vec<usize> = all.clone().filter(|&ix| is_given(ix)).collect();
            if given.is_empty() {
                (default_row_sql(&table, dialect), false)
            } else {
                let names = join(given.iter().map(|&ix| slots.name(ix)), ", ");
                let values = join(given.iter().map(|&ix| slots.value(ix)), ", ");
                (
                    format!("INSERT INTO {table} ({names}) VALUES ({values})"),
                    false,
                )
            }
        }
        StatementKind::Update => {
            let changed: Vec<String> = all
                .clone()
                .filter(|&ix| is_given(ix) && !is_key(ix))
                .map(|ix| format!("{} = {}", slots.name(ix), slots.value(ix)))
                .collect();
            let changed = if changed.is_empty() {
                all.clone()
                    .map(|ix| format!("{} = {}", slots.name(ix), slots.new_value(ix)))
                    .collect()
            } else {
                changed
            };
            (format!("UPDATE {table} SET {}", changed.join(", ")), true)
        }
        StatementKind::Delete => (format!("DELETE FROM {table}"), true),
    };
    let conditions: Vec<String> = all
        .filter(|&ix| filtered && is_key(ix))
        .map(|ix| format!("{} = {}", slots.name(ix), slots.value(ix)))
        .collect();
    let mut out = if conditions.is_empty() {
        tidy(head, dialect)
    } else {
        tidy(
            format!("{head} WHERE {}", conditions.join(" AND ")),
            dialect,
        )
    };
    if filtered && conditions.is_empty() {
        out.push_str("\nWHERE ");
    }
    // ClickHouse의 `UPDATE … SET`은 새 서버의 일부 테이블만 받는다. 어느 테이블이든 받는 문장으로 쓴다.
    if dialect == SqlDialect::ClickHouse
        && let Some(rest) = out.strip_prefix(&format!("UPDATE {table}\nSET"))
    {
        out = format!("ALTER TABLE {table}\nUPDATE{rest}");
    }
    out.push(';');
    out
}

/// 열마다 이름과 값 자리.
struct Slots<'a> {
    columns: &'a [ColumnMeta],
    dialect: SqlDialect,
    /// 열마다 값 자리의 이름, 그 뒤에 열마다 `new_`를 붙인 이름. 겹치지 않는다.
    parameters: Vec<String>,
}

impl<'a> Slots<'a> {
    fn new(columns: &'a [ColumnMeta], dialect: SqlDialect) -> Self {
        let plain: Vec<String> = columns
            .iter()
            .map(|column| parameter_name(&column.name))
            .collect();
        let new: Vec<String> = plain.iter().map(|name| format!("new_{name}")).collect();
        Self {
            columns,
            dialect,
            parameters: json_keys(plain.iter().chain(&new).map(String::as_str)),
        }
    }

    fn name(&self, ix: usize) -> String {
        quote_identifier(&self.columns[ix].name, self.dialect).into_owned()
    }

    fn value(&self, ix: usize) -> String {
        format!(":{}", self.parameters[ix])
    }

    fn new_value(&self, ix: usize) -> String {
        format!(":{}", self.parameters[self.columns.len() + ix])
    }
}

/// 열 이름으로 만든 값 자리의 이름. 글자·숫자·`_`만 쓰고 숫자로 시작하지 않는다.
fn parameter_name(column: &str) -> String {
    let mut name: String = column
        .chars()
        .map(|ch| if ch.is_alphanumeric() { ch } else { '_' })
        .collect();
    if name.chars().next().is_none_or(char::is_numeric) {
        name.insert(0, '_');
    }
    name
}

fn join(items: impl Iterator<Item = String>, separator: &str) -> String {
    items.collect::<Vec<_>>().join(separator)
}

/// 줄을 SQL 정리(#162)와 같은 규칙으로 나눈다. 정리하지 못하면 한 줄 그대로다.
fn tidy(sql: String, dialect: SqlDialect) -> String {
    match format_sql(&sql, 0..0, Some(dialect), None) {
        FormatOutcome::Changed(edit) => {
            let mut out = sql;
            out.replace_range(edit.range, &edit.text);
            out
        }
        FormatOutcome::Unchanged | FormatOutcome::Skipped(_) => sql,
    }
}

/// 값들로 만든 `IN` 목록.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InList {
    /// `(1, 2, 3)`. 긴 목록은 여러 줄이다.
    pub text: String,
    /// 목록에 든 값의 수. 겹치는 값은 하나로 센다.
    pub values: usize,
    /// 뺀 NULL의 수. `IN`은 NULL과 맞지 않고, `NOT IN`에 NULL이 있으면 한 행도 나오지 않는다.
    pub nulls: usize,
}

/// `IN` 뒤에 쓸 목록. 처음 나온 순서이고 겹치는 값과 NULL은 뺀다. 값은 열과 견주는 표기로 쓴다.
#[must_use]
pub fn in_list<'v>(
    values: impl IntoIterator<Item = &'v Value>,
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
) -> InList {
    let mut seen = HashSet::new();
    let mut nulls = 0;
    let mut out = String::new();
    let mut list = ListWriter::open(&mut out);
    for value in values {
        if matches!(value, Value::Null) {
            nulls += 1;
            continue;
        }
        let mut literal = String::new();
        write_compared(&mut literal, value, dialect, zone);
        if !seen.contains(&literal) {
            list.push(&mut out, &literal);
            seen.insert(literal);
        }
    }
    out.push(')');
    InList {
        text: out,
        values: seen.len(),
        nulls,
    }
}

/// `(`로 연 목록에 항목을 쓴다. 한 줄이 [`LINE_WIDTH`]를 넘으면 그 항목부터 새 줄에 쓴다.
pub(crate) struct ListWriter {
    /// 지금 줄에 쓴 글자 수.
    width: usize,
    empty: bool,
}

impl ListWriter {
    /// `out` 끝에 `(`를 쓴다.
    pub(crate) fn open(out: &mut String) -> Self {
        out.push('(');
        let line = out.rfind('\n').map_or(0, |at| at + 1);
        Self {
            width: width(&out[line..]),
            empty: true,
        }
    }

    pub(crate) fn push(&mut self, out: &mut String, item: &str) {
        let added = width(item);
        if self.empty {
            self.empty = false;
            self.width += added;
        } else if self.width + ", ".len() + added < LINE_WIDTH {
            // 뒤에 올 쉼표나 닫는 괄호까지 한 줄에 든다.
            out.push_str(", ");
            self.width += ", ".len() + added;
        } else {
            out.push_str(",\n  ");
            self.width = "  ".len() + added;
        }
        out.push_str(item);
    }
}
