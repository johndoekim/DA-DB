//! SQL의 매개변수(#165): `:이름`, PostgreSQL `$1`, 그 밖의 DB의 `?`. 자리를 찾고, 사용자가 넣은 값을 SQL 글로 끼운다.
//!
//! 서버 매개변수로 보내지 않는다. 실행 계획, 서버에서 정렬, 다시 실행해 내보내기 등이 모두 문장 글로 움직이고, 테이블 이름이나
//! 목록도 넣을 수 있어야 한다. 그래서 값이 문장의 다른 부분을 바꾸지 않는지 끼운 글을 다시 읽어 확인한다([`BindError`]).

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

use crate::export::{Escapes, is_json_number, write_literal};
use crate::sql_check::SqlDialect;
use crate::sql_check::lexer::{Token, TokenKind, lex, quoted_ident_closed, tokenize};
use crate::tr;
use crate::value::{FixedOffset, Value};

#[cfg(test)]
mod tests;

/// 값을 물을 매개변수 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    /// SQL에 쓴 이름(`:id`, `$1`). 이름이 없는 `?`는 문장 안의 차례를 붙인다(`?1`, `?2`).
    pub name: String,
    /// 같은 값을 쓰는 범위.
    pub scope: ParameterScope,
}

/// 매개변수의 뜻이 같은 범위.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParameterScope {
    /// 이름이 있다. 함께 실행하는 문장들에서 같은 이름은 같은 값이다.
    Shared,
    /// 번호(`$1`, `?`)다. 문장마다 뜻이 다르다. 그 문장의 글 안 범위다.
    Statement(Range<usize>),
}

impl Parameter {
    /// 이름이 비밀번호나 토큰을 뜻하는지. 그런 값은 기억하거나 기록하지 않는다.
    #[must_use]
    pub fn is_secret(&self) -> bool {
        const PARTS: [&str; 12] = [
            "password",
            "passwd",
            "pwd",
            "passphrase",
            "secret",
            "token",
            "apikey",
            "api_key",
            "credential",
            "비밀번호",
            "암호",
            "토큰",
        ];
        const WORDS: [&str; 3] = ["pw", "pass", "pin"];
        let name = self.name.to_lowercase();
        PARTS.iter().any(|part| name.contains(part))
            || name
                .split(|ch: char| !ch.is_alphanumeric())
                .any(|word| WORDS.contains(&word))
    }
}

/// 문장들에 든 매개변수와 그 자리.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Parameters {
    /// 처음 나온 순서다.
    list: Vec<Parameter>,
    /// 글 안의 자리와 `list`의 번호. 앞에서부터다.
    uses: Vec<(Range<usize>, usize)>,
}

/// `source`의 `statements` 문장들에서 매개변수를 찾는다. `statements`는 앞에서부터이고, T-SQL의 `GO 3`처럼 같은 범위가
/// 되풀이될 수 있다.
#[must_use]
pub fn find_parameters(
    source: &str,
    statements: &[Range<usize>],
    dialect: SqlDialect,
) -> Parameters {
    let mut found = Parameters::default();
    for range in once_each(statements) {
        let Some(sql) = source.get(range.clone()) else {
            continue;
        };
        // 매개변수에 쓰는 글자가 없으면 낱말로 나누지 않는다.
        if !sql.contains([':', '?', '$', '@']) {
            continue;
        }
        let mut last_number = 0;
        for token in tokenize(sql, dialect) {
            let text = &sql[token.span.clone()];
            let Some(place) = place_of(&token, text, dialect) else {
                continue;
            };
            let parameter = match place {
                PlaceName::Named => Parameter {
                    name: text.to_owned(),
                    scope: ParameterScope::Shared,
                },
                PlaceName::Numbered(number) => {
                    last_number = last_number.max(number);
                    Parameter {
                        name: text.to_owned(),
                        scope: ParameterScope::Statement(range.clone()),
                    }
                }
                // SQLite처럼 앞에 나온 가장 큰 번호의 다음이다.
                PlaceName::Next => {
                    last_number += 1;
                    Parameter {
                        name: format!("?{last_number}"),
                        scope: ParameterScope::Statement(range.clone()),
                    }
                }
            };
            let index = found.index_of(parameter);
            let span = range.start + token.span.start..range.start + token.span.end;
            found.uses.push((span, index));
        }
    }
    found
}

/// 자리의 이름.
enum PlaceName {
    Named,
    Numbered(u32),
    /// 이름 없는 `?`
    Next,
}

/// `token`이 매개변수인지. `text`는 토큰의 글이다.
pub(crate) fn is_parameter(token: &Token, text: &str, dialect: SqlDialect) -> bool {
    place_of(token, text, dialect).is_some()
}

fn place_of(token: &Token, text: &str, dialect: SqlDialect) -> Option<PlaceName> {
    if token.kind != TokenKind::Other {
        return None;
    }
    let mut chars = text.chars();
    let mark = chars.next()?;
    let rest = chars.as_str();
    match (mark, dialect) {
        (':', _) | ('@' | '$', SqlDialect::Sqlite) => {
            (!rest.is_empty()).then_some(PlaceName::Named)
        }
        // `DuckDB`는 `$이름`과 `$1`을 함께 쓴다.
        ('$', SqlDialect::DuckDb) if !rest.is_empty() => {
            Some(rest.parse().map_or(PlaceName::Named, PlaceName::Numbered))
        }
        (
            '?',
            SqlDialect::MySql | SqlDialect::SqlServer | SqlDialect::Sqlite | SqlDialect::DuckDb,
        ) if rest.is_empty() => Some(PlaceName::Next),
        ('$', SqlDialect::Postgres) | ('?', SqlDialect::Sqlite) => {
            rest.parse().ok().map(PlaceName::Numbered)
        }
        // PostgreSQL과 ClickHouse의 `?`는 연산자, MySQL과 T-SQL의 `@`와 `$`는 변수다.
        _ => None,
    }
}

/// 되풀이하는 범위를 한 번씩만. 되풀이는 이미 지난 자리로 돌아가는 범위다.
fn once_each(statements: &[Range<usize>]) -> impl Iterator<Item = &Range<usize>> {
    let mut seen_to = 0;
    statements.iter().filter(move |range| {
        let new = range.end > seen_to;
        seen_to = seen_to.max(range.end);
        new
    })
}

impl Parameters {
    fn index_of(&mut self, parameter: Parameter) -> usize {
        self.list
            .iter()
            .position(|known| *known == parameter)
            .unwrap_or_else(|| {
                self.list.push(parameter);
                self.list.len() - 1
            })
    }

    /// 값을 물을 것이 없는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// 값을 물을 것들. 처음 나온 순서다.
    #[must_use]
    pub fn list(&self) -> &[Parameter] {
        &self.list
    }

    /// `statement` 문장에 든 자리들.
    fn uses_in(&self, statement: &Range<usize>) -> &[(Range<usize>, usize)] {
        let at = |offset| self.uses.partition_point(|(span, _)| span.start < offset);
        &self.uses[at(statement.start)..at(statement.end)]
    }

    /// 자리마다 값을 끼운다. `values`는 [`Self::list`]와 같은 순서의 SQL 글이다([`ParameterValue::to_sql`]).
    ///
    /// # Errors
    ///
    /// 값을 끼우면 문장의 다른 부분이 달리 읽힐 때.
    pub fn bind(
        &self,
        source: &str,
        statements: &[Range<usize>],
        values: &[String],
        dialect: SqlDialect,
    ) -> Result<BoundSql, BindError> {
        let filled = self.fill(source, values);
        for range in once_each(statements) {
            let after = &filled.text[filled.range(range)];
            if !self.keeps_tokens(source, range, after, values, dialect) {
                return Err(BindError);
            }
        }
        let recorded = self.list.iter().any(Parameter::is_secret).then(|| {
            let shown: Vec<String> = self
                .list
                .iter()
                .zip(values)
                .map(|(parameter, value)| {
                    if parameter.is_secret() {
                        parameter.name.clone()
                    } else {
                        value.clone()
                    }
                })
                .collect();
            let secrets = once_each(statements)
                .filter(|range| {
                    self.uses_in(range)
                        .iter()
                        .any(|(_, index)| self.list[*index].is_secret())
                })
                .map(|range| range.start)
                .collect();
            Recorded {
                filled: self.fill(source, &shown),
                secrets,
            }
        });
        Ok(BoundSql { filled, recorded })
    }

    fn fill(&self, source: &str, values: &[String]) -> Filled {
        let mut text = String::with_capacity(source.len());
        let mut places = Vec::with_capacity(self.uses.len());
        let mut copied = 0;
        for (span, index) in &self.uses {
            text.push_str(&source[copied..span.start]);
            let start = text.len();
            let value = values.get(*index).map_or("NULL", String::as_str);
            if joins(text.chars().next_back(), value.chars().next()) {
                text.push(' ');
            }
            text.push_str(value);
            if joins(text.chars().next_back(), source[span.end..].chars().next()) {
                text.push(' ');
            }
            places.push((span.clone(), start..text.len()));
            copied = span.end;
        }
        text.push_str(&source[copied..]);
        Filled { text, places }
    }

    /// 끼운 문장(`after`)이 자리만 값으로 바뀐 것으로 읽히는지.
    fn keeps_tokens(
        &self,
        source: &str,
        range: &Range<usize>,
        after: &str,
        values: &[String],
        dialect: SqlDialect,
    ) -> bool {
        let before = &source[range.clone()];
        let (old, new) = (lex(before, dialect), lex(after, dialect));
        let mut uses = self.uses_in(range).iter().peekable();
        let mut expected: Vec<Cow<'_, str>> = Vec::with_capacity(old.tokens.len());
        for token in &old.tokens {
            let place = uses.next_if(|(span, _)| span.start == range.start + token.span.start);
            match place {
                Some((_, index)) => {
                    let value = values.get(*index).map_or("NULL", String::as_str);
                    expected.extend(
                        tokenize(value, dialect)
                            .iter()
                            .map(|token| Cow::Owned(value[token.span.clone()].to_owned())),
                    );
                }
                None => expected.push(Cow::Borrowed(&before[token.span.clone()])),
            }
        }
        old.comments.len() == new.comments.len()
            && expected
                .iter()
                .map(|text| &**text)
                .eq(new.tokens.iter().map(|token| &after[token.span.clone()]))
    }
}

/// 두 글자를 붙이면 한 낱말이나 한 연산자로 읽힐 수 있는지: `LIMIT ?OFFSET ?`, `a-` 뒤의 `-5`(주석이 된다).
fn joins(before: Option<char>, after: Option<char>) -> bool {
    let word = |ch: char| ch.is_alphanumeric() || "_$'\"`".contains(ch);
    let symbol = |ch: char| "+-*/<>=~!@#%^&|?:".contains(ch);
    match (before, after) {
        (Some(before), Some(after)) => {
            (word(before) && word(after)) || (symbol(before) && symbol(after))
        }
        _ => false,
    }
}

/// 값을 끼우면 문장의 다른 부분이 달리 읽힌다(주석이 생기는 등).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{}", tr!(
    "넣은 값 때문에 SQL의 다른 부분이 달라집니다. 값 앞뒤의 SQL을 확인하세요",
    "The values change how the rest of the SQL is read. Check the SQL around them"
))]
pub struct BindError;

/// 값을 끼운 글과, 앞의 글과 맞춰 볼 자리.
#[derive(Clone, PartialEq, Eq)]
struct Filled {
    text: String,
    /// 앞의 글에서의 자리와 끼운 글에서의 자리. 앞에서부터다.
    places: Vec<(Range<usize>, Range<usize>)>,
}

impl Filled {
    fn range(&self, source: &Range<usize>) -> Range<usize> {
        let at = |offset| {
            let before = self.places.partition_point(|(from, _)| from.end <= offset);
            match before.checked_sub(1).map(|last| &self.places[last]) {
                Some((from, to)) => to.end + (offset - from.end),
                None => offset,
            }
        };
        at(source.start)..at(source.end)
    }
}

/// 비밀번호 이름의 자리에 값 대신 이름을 둔 글.
#[derive(Clone, PartialEq, Eq)]
struct Recorded {
    filled: Filled,
    /// 그런 자리가 있는 문장들의 처음(앞의 글 기준). 앞에서부터다.
    secrets: Vec<usize>,
}

/// 값을 끼운 글([`Parameters::bind`]). 앞의 글과 자리를 맞춰 볼 수 있다.
#[derive(Clone, PartialEq, Eq)]
pub struct BoundSql {
    filled: Filled,
    recorded: Option<Recorded>,
}

/// 넣은 값은 비밀번호일 수 있어 보이지 않는다.
impl fmt::Debug for BoundSql {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BoundSql")
            .field("places", &self.filled.places)
            .finish_non_exhaustive()
    }
}

impl BoundSql {
    /// 값을 끼운 글 전체.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.filled.text
    }

    /// 앞의 글에서 `statement`이던 문장이 끼운 글에서 있는 곳.
    #[must_use]
    pub fn range(&self, statement: &Range<usize>) -> Range<usize> {
        self.filled.range(statement)
    }

    /// 끼운 글의 `bound` 자리가 앞의 글에서 있는 곳. 끼운 값 안이면 매개변수의 처음이다.
    #[must_use]
    pub fn source_offset(&self, bound: usize) -> usize {
        let places = &self.filled.places;
        let before = places.partition_point(|(_, to)| to.start <= bound);
        match before.checked_sub(1).map(|last| &places[last]) {
            Some((from, to)) if bound < to.end => from.start,
            Some((from, to)) => from.end + (bound - to.end),
            None => bound,
        }
    }

    /// 비밀번호 이름의 매개변수가 든 문장이면, 그 값 대신 이름을 둔 글. 실행 기록에는 이것을 남긴다. `statement`는 앞의 글의
    /// 범위다.
    #[must_use]
    pub fn without_secrets(&self, statement: &Range<usize>) -> Option<&str> {
        let recorded = self.recorded.as_ref()?;
        recorded.secrets.binary_search(&statement.start).ok()?;
        recorded.filled.text.get(recorded.filled.range(statement))
    }
}

/// 값을 SQL에 넣는 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParameterKind {
    /// 수로 쓴 것은 수, `'…'`로 쓴 것은 그대로, 나머지는 따옴표로 감싼 글자.
    #[default]
    Auto,
    /// 늘 따옴표로 감싼 글자.
    Text,
    /// `NULL`. 친 글은 쓰지 않는다.
    Null,
    /// 친 그대로.
    Sql,
}

/// 사용자가 넣은 값.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct ParameterValue {
    /// 넣는 방식.
    pub kind: ParameterKind,
    /// 칸에 친 글.
    pub text: String,
}

/// 넣은 값은 비밀번호일 수 있어 보이지 않는다.
impl fmt::Debug for ParameterValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParameterValue")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// 값을 SQL에 넣을 수 없는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ParameterError {
    /// 칸이 비었다.
    #[error("{}", tr!("값을 입력하세요", "Enter a value"))]
    Empty,
    /// 주석이나 `;`이 들었거나 따옴표나 괄호의 짝이 맞지 않는다.
    #[error("{}", tr!(
        "주석, 세미콜론, 짝이 맞지 않는 따옴표나 괄호는 넣을 수 없습니다",
        "Comments, semicolons and unbalanced quotes or parentheses are not allowed"
    ))]
    Unbalanced,
}

impl ParameterValue {
    /// SQL에 넣을 글.
    ///
    /// # Errors
    ///
    /// 칸이 비었거나, 넣으면 문장의 다른 부분이 달라질 SQL일 때.
    pub fn to_sql(&self, dialect: SqlDialect) -> Result<String, ParameterError> {
        let trimmed = self.text.trim();
        match self.kind {
            ParameterKind::Null => Ok("NULL".to_owned()),
            ParameterKind::Text => Ok(text_literal(&self.text, dialect)),
            ParameterKind::Auto | ParameterKind::Sql if trimmed.is_empty() => {
                Err(ParameterError::Empty)
            }
            ParameterKind::Sql => is_whole(trimmed, dialect)
                .then(|| trimmed.to_owned())
                .ok_or(ParameterError::Unbalanced),
            ParameterKind::Auto => Ok(if is_plain_number(trimmed) {
                // 음수는 괄호로 감싼다. `a-:n`이 주석이 되지 않고, `:n::int`가 부호까지 바꾼다.
                if trimmed.starts_with('-') {
                    format!("({trimmed})")
                } else {
                    trimmed.to_owned()
                }
            } else if is_quoted(trimmed, dialect) {
                quoted(trimmed, dialect)
            } else {
                text_literal(&self.text, dialect)
            }),
        }
    }
}

/// `42`, `-1.5`처럼 쓴 수. `007`이나 `1e5`는 번호나 코드일 수 있어 수로 보지 않는다.
fn is_plain_number(text: &str) -> bool {
    is_json_number(text) && !text.contains(['e', 'E'])
}

/// 글 전체가 닫힌 `'…'` 하나인지.
fn is_quoted(text: &str, dialect: SqlDialect) -> bool {
    text.starts_with('\'')
        && matches!(
            tokenize(text, dialect).as_slice(),
            [Token { kind: TokenKind::Str { body }, span }]
                if body.end < span.end && span.end == text.len()
        )
}

/// 사용자가 친 `'…'`. SQL Server는 `N`이 없으면 열의 코드 페이지에 없는 글자를 잃는다.
fn quoted(text: &str, dialect: SqlDialect) -> String {
    if dialect == SqlDialect::SqlServer && !text.is_ascii() {
        format!("N{text}")
    } else {
        text.to_owned()
    }
}

/// `text`를 글자 리터럴로 쓴다. 서버 설정과 상관없이 같은 글자가 된다.
fn text_literal(text: &str, dialect: SqlDialect) -> String {
    let mut out = String::new();
    write_literal(
        &mut out,
        &Value::Text(text.into()),
        dialect,
        &FixedOffset::UTC,
        Escapes::ModeIndependent,
    );
    // ASCII면 `N`이 없어도 같은 글자다. `N'…'`과 견주면 `varchar` 열의 인덱스를 못 쓸 수 있다.
    if text.is_ascii()
        && let Some(plain) = out.strip_prefix("N'")
    {
        return format!("'{plain}");
    }
    out
}

/// SQL 조각이 스스로 끝나는지. 주석과 `;`이 없고 따옴표와 괄호의 짝이 맞는다.
fn is_whole(sql: &str, dialect: SqlDialect) -> bool {
    let lexed = lex(sql, dialect);
    if !lexed.comments.is_empty() {
        return false;
    }
    let mut depth = 0_usize;
    lexed.tokens.iter().all(|token| {
        let text = &sql[token.span.clone()];
        match &token.kind {
            TokenKind::Str { body } => body.end < token.span.end,
            TokenKind::QuotedIdent => quoted_ident_closed(text, dialect),
            TokenKind::LParen => {
                depth += 1;
                true
            }
            TokenKind::RParen => match depth.checked_sub(1) {
                Some(left) => {
                    depth = left;
                    true
                }
                None => false,
            },
            TokenKind::Semicolon | TokenKind::Separator | TokenKind::ExecutableComment => false,
            TokenKind::Word | TokenKind::Comma | TokenKind::Dot | TokenKind::Other => true,
        }
    }) && depth == 0
}
