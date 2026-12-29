//! SQL을 읽기 좋게 정리한다(#162). 에디터의 `Ctrl+Shift+F`가 쓴다. I/O가 없는 순수 함수다.
//!
//! 공백과 줄바꿈만 바꾼다. 토큰 나누기(`sql_check/lexer`)로 읽어 낱말 사이만 다시 정하고, 쓴 글을 다시 나눠 처음과 같은지
//! 확인한다. 다르면 바꾸지 않는다. 그래서 문자열, 주석, 따옴표 이름, `$$` 본문, `GO`·`DELIMITER` 줄은 그대로다.

mod atoms;
mod layout;
mod print;
#[cfg(test)]
mod tests;

use std::ops::Range;

use crate::complete::KeywordCase;
use crate::sql_check::lexer::{Lexed, TokenKind, lex};
use crate::sql_check::{SqlDialect, statement_token_ranges, statement_tokens_at, tsql};
use layout::Texts;
pub(crate) use print::{LINE_WIDTH, width};
use print::{Place, print};

/// 연결이 없을 때 모두 맞춰 볼 방언.
const DIALECTS: [SqlDialect; 5] = [
    SqlDialect::Postgres,
    SqlDialect::MySql,
    SqlDialect::Sqlite,
    SqlDialect::SqlServer,
    SqlDialect::ClickHouse,
];

/// 정리한 글. 위치는 모두 바이트다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatEdit {
    /// 바꿀 구간(바꾸기 전 글의 위치).
    pub range: Range<usize>,
    /// 그 자리에 넣을 글.
    pub text: String,
    /// 바꾼 뒤에 고를 곳. 커서였으면 같은 낱말의 같은 자리다.
    pub selection: Range<usize>,
}

/// 정리한 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatOutcome {
    /// 이 구간을 바꾼다.
    Changed(FormatEdit),
    /// 이미 정리된 글이다.
    Unchanged,
    /// 정리하지 못했다.
    Skipped(FormatGap),
}

/// 정리하지 못한 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatGap {
    /// 고른 곳에 문장이 없다.
    Empty,
    /// 정리하는 종류의 문장이 아니다.
    Unsupported,
    /// 괄호의 짝이 맞지 않거나 너무 깊다.
    Unreadable,
    /// 정리한 글이 처음과 다르게 읽힌다. 연결이 없어 방언을 모를 때 방언마다 다르게 읽히는 글도 그렇다.
    Unsafe,
}

/// 고른 곳의 문장들을 정리한다. `selection`이 비어 있으면 그 자리의 문장 하나다([`statements_to_run`]이 고르는 문장).
///
/// - 문장의 일부만 골랐으면 고른 낱말까지만 정리한다. 낱말의 중간에서 자르지 않는다.
/// - `case`가 있으면 예약어의 대소문자를 맞춘다.
/// - `dialect`를 모르면(연결이 없으면) `PostgreSQL`로 정리하고, 모든 방언에서 뜻이 같을 때만 바꾼다. 대소문자도 모든 방언의
///   예약어만 맞춘다. 한 방언의 예약어가 다른 방언에서는 테이블 이름일 수 있다.
/// - `selection`이 `sql` 밖이거나 글자 경계가 아니면 [`FormatGap::Empty`]다.
///
/// [`statements_to_run`]: crate::statements_to_run
#[must_use]
pub fn format_sql(
    sql: &str,
    selection: Range<usize>,
    dialect: Option<SqlDialect>,
    case: Option<KeywordCase>,
) -> FormatOutcome {
    if sql.get(selection.clone()).is_none() {
        return FormatOutcome::Skipped(FormatGap::Empty);
    }
    let read = dialect.unwrap_or(SqlDialect::Postgres);
    let dialects = dialect.as_ref().map_or(&DIALECTS[..], std::slice::from_ref);
    let lexed = lex(sql, read);
    let mut parts = Vec::new();
    let mut gap = FormatGap::Empty;
    for tokens in chosen(sql, &lexed, &selection, read) {
        gap = FormatGap::Unsupported;
        parts.extend(sub_statements(sql, &lexed, tokens, read));
    }
    let mut formatter = Formatter {
        sql,
        lexed: &lexed,
        dialect: read,
        dialects,
        case,
        newline: newline_of(sql),
        edit: None,
        cursor: selection.start,
        cursor_after: None,
    };
    for part in parts {
        // 여러 문장 가운데 하나를 못 읽어도 나머지는 정리한다.
        if formatter.add(part) == Err(FormatGap::Unreadable) {
            gap = FormatGap::Unreadable;
        }
    }
    let Some((range, text)) = formatter.edit else {
        return FormatOutcome::Skipped(gap);
    };
    if sql[range.clone()] == text {
        return FormatOutcome::Unchanged;
    }
    let mut changed = String::with_capacity(sql.len() + text.len() - range.len());
    changed.push_str(&sql[..range.start]);
    changed.push_str(&text);
    changed.push_str(&sql[range.end..]);
    if !dialects
        .iter()
        .all(|dialect| reads_same(sql, &changed, *dialect))
    {
        return FormatOutcome::Skipped(FormatGap::Unsafe);
    }
    let moved = |position: usize| match position {
        before if before <= range.start => before,
        after if after >= range.end => after - range.end + range.start + text.len(),
        _ => range.start + text.len(),
    };
    let selection = if selection.is_empty() {
        let cursor = formatter
            .cursor_after
            .map_or_else(|| moved(selection.start), |after| range.start + after);
        cursor..cursor
    } else {
        selection.start.min(range.start)..moved(selection.end)
    };
    FormatOutcome::Changed(FormatEdit {
        range,
        text,
        selection,
    })
}

/// 고른 문장들의 토큰 범위.
fn chosen(
    sql: &str,
    lexed: &Lexed,
    selection: &Range<usize>,
    dialect: SqlDialect,
) -> Vec<Range<usize>> {
    let tokens = &lexed.tokens;
    if selection.is_empty() {
        return statement_tokens_at(sql, tokens, selection.start, dialect)
            .into_iter()
            .collect();
    }
    let first = tokens.partition_point(|token| token.span.end <= selection.start);
    let last = tokens.partition_point(|token| token.span.start < selection.end);
    statement_token_ranges(sql, tokens, dialect)
        .into_iter()
        .map(|range| range.start.max(first)..range.end.min(last))
        .filter(|range| !range.is_empty())
        .collect()
}

/// 문장 안에서 따로 정리할 조각들. T-SQL은 `;` 없이 이어 쓴 문장과 블록·프로시저 안의 문장이 한 문장으로 묶여 있어, 문장을
/// 시작하는 예약어마다 나눈다.
fn sub_statements(
    sql: &str,
    lexed: &Lexed,
    range: Range<usize>,
    dialect: SqlDialect,
) -> Vec<Range<usize>> {
    if dialect != SqlDialect::SqlServer {
        return vec![range];
    }
    let tokens = &lexed.tokens[range.clone()];
    let mut starts = tsql::statement_starts(sql, tokens);
    if starts.first() != Some(&0) {
        starts.insert(0, 0);
    }
    starts.push(tokens.len());
    starts
        .windows(2)
        .map(|pair| {
            let mut cases = 0_usize;
            let mut parens = 0_usize;
            let end = (pair[0]..pair[1]).find(|index| {
                let token = &tokens[*index];
                match token.kind {
                    TokenKind::LParen => parens += 1,
                    TokenKind::RParen => parens = parens.saturating_sub(1),
                    TokenKind::Semicolon | TokenKind::Separator => return true,
                    TokenKind::Word if token.is_word(sql, "CASE") => cases += 1,
                    TokenKind::Word if token.is_word(sql, "END") && cases > 0 => cases -= 1,
                    // `CASE`의 것이 아닌 `END`와 `ELSE`는 블록과 `IF`의 것이다.
                    TokenKind::Word if cases == 0 && parens == 0 => {
                        return token.is_word(sql, "END") || token.is_word(sql, "ELSE");
                    }
                    _ => {}
                }
                false
            });
            range.start + pair[0]..range.start + end.unwrap_or(pair[1])
        })
        .filter(|part| !part.is_empty())
        .collect()
}

/// 글이 쓰는 줄바꿈.
fn newline_of(sql: &str) -> &'static str {
    match sql.find('\n') {
        Some(at) if sql[..at].ends_with('\r') => "\r\n",
        _ => "\n",
    }
}

struct Formatter<'a> {
    sql: &'a str,
    lexed: &'a Lexed,
    /// 읽는 방언.
    dialect: SqlDialect,
    /// 이 글이 쓰일 수 있는 방언들.
    dialects: &'a [SqlDialect],
    case: Option<KeywordCase>,
    newline: &'static str,
    /// 지금까지 바꾼 구간과 그 글. 처음 정리한 문장의 시작부터 마지막으로 정리한 문장의 끝까지다.
    edit: Option<(Range<usize>, String)>,
    cursor: usize,
    /// 커서가 있던 낱말의 새 자리(`edit` 글 안의 위치).
    cursor_after: Option<usize>,
}

impl Formatter<'_> {
    /// 토큰 범위 하나를 정리해 덧붙인다.
    fn add(&mut self, range: Range<usize>) -> Result<(), FormatGap> {
        let tokens = &self.lexed.tokens[range];
        let (Some(first), Some(last)) = (tokens.first(), tokens.last()) else {
            return Err(FormatGap::Empty);
        };
        let span = first.span.start..last.span.end;
        let comments = &self.lexed.comments;
        let from = comments.partition_point(|comment| comment.start < span.start);
        let to = comments.partition_point(|comment| comment.start < span.end);
        let atoms = atoms::atoms(self.sql, tokens, &comments[from..to], self.dialect)?;
        let (docs, cases) =
            layout::layout(self.sql, &atoms, self.dialect, self.dialects, self.case)
                .ok_or(FormatGap::Unsupported)?;

        let line_start = self.sql[..span.start]
            .rfind(['\n', '\r'])
            .map_or(0, |newline| newline + 1);
        let line = &self.sql[line_start..span.start];
        let base = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
        let sql = self.sql;
        // 앞 문장과 같은 줄에 있으면 줄을 바꾼다.
        let (between, column) = match &self.edit {
            Some((done, _)) => {
                let between = &sql[done.end..span.start];
                if between.contains(['\n', '\r']) || !between.contains(';') {
                    (between.to_owned(), width(line))
                } else {
                    let kept = between.trim_end();
                    (format!("{kept}{}{base}", self.newline), width(base))
                }
            }
            None => (String::new(), width(line)),
        };
        let words = Texts {
            sql,
            atoms: &atoms,
            cases,
        };
        let place = Place {
            base,
            column,
            newline: self.newline,
        };
        let printed = print(&docs, &words, place);

        let (done, text) = self
            .edit
            .get_or_insert_with(|| (span.start..span.start, String::new()));
        text.push_str(&between);
        let at = text.len();
        text.push_str(&printed.text);
        done.end = span.end;
        if (span.start..=span.end).contains(&self.cursor) {
            // 커서가 낱말 안이면 그 자리, 낱말 사이면 앞 낱말의 끝이다.
            let index = atoms.partition_point(|atom| atom.span.start <= self.cursor) - 1;
            let inside = self.cursor.min(atoms[index].span.end) - atoms[index].span.start;
            self.cursor_after = Some(at + printed.starts[index] + inside);
        }
        Ok(())
    }
}

/// 두 글의 토큰과 주석이 글자와 차례까지 같고, 문장이 같은 자리에서 나뉘는지. 단어는 대소문자를 가리지 않는다(바꾸는 단어는
/// 예약어뿐이다).
fn reads_same(before: &str, after: &str, dialect: SqlDialect) -> bool {
    let (old, new) = (lex(before, dialect), lex(after, dialect));
    let same_tokens = old.tokens.len() == new.tokens.len()
        && old.tokens.iter().zip(&new.tokens).all(|(old, new)| {
            let (a, b) = (&before[old.span.clone()], &after[new.span.clone()]);
            std::mem::discriminant(&old.kind) == std::mem::discriminant(&new.kind)
                && (a == b || (old.kind == TokenKind::Word && a.eq_ignore_ascii_case(b)))
        });
    // 주석마다 그 앞의 토큰 수가 같으면 차례가 같다.
    let place = |lexed: &Lexed, comment: &Range<usize>| {
        lexed
            .tokens
            .partition_point(|token| token.span.start < comment.start)
    };
    let same_comments = old.comments.len() == new.comments.len()
        && old.comments.iter().zip(&new.comments).all(|(a, b)| {
            before[a.clone()] == after[b.clone()] && place(&old, a) == place(&new, b)
        });
    same_tokens
        && same_comments
        && statement_token_ranges(before, &old.tokens, dialect)
            == statement_token_ranges(after, &new.tokens, dialect)
}
