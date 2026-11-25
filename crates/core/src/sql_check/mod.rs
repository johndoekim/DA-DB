//! 실행하기 전에 SQL을 보고 판단한다: 위험한 문장인지, 읽기 문장인지, 읽기 전용을 푸는 문장인지.
//!
//! I/O가 없는 순수 함수다. 화면은 Ctrl+Enter를 누를 때 한 번 부른다. 입력 길이에 선형이다.
//!
//! 판정은 거짓 경보보다 놓치는 쪽이 비싸다는 기준으로 보수적으로 둔다. 그래도 SQL 문자열만 보므로 다음은
//! 잡지 못한다.
//! - 함수·프로시저 호출(`SELECT f()`, `CALL p()`) 안의 쓰기, 트리거·룰이 만드는 쓰기. 운영 DB는 읽기
//!   전용 연결로 막는다.
//! - `MERGE`. `ON` 조건이 늘 있어 "WHERE 없는" 문장이 아니다.
//! - `standard_conforming_strings = off`인 서버. 일반 문자열의 `\'`를 서버와 다르게 읽는다. 판별은
//!   PostgreSQL 기본값(`on`)을 기준으로 한다.

mod lexer;

use std::ops::Range;

use lexer::{Token, TokenKind, tokenize};

/// SQL 방언. 드라이버가 알려 주고, 화면은 받은 값을 판별 함수에 넘기기만 한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqlDialect {
    /// PostgreSQL.
    Postgres,
}

/// 실행 전에 확인을 받을 문장의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskKind {
    /// WHERE 없는 `UPDATE`.
    UpdateWithoutWhere,
    /// WHERE 없는 `DELETE`.
    DeleteWithoutWhere,
    /// `DROP`(모든 객체).
    Drop,
    /// `TRUNCATE`.
    Truncate,
    /// `ALTER TABLE … DROP COLUMN`. 열의 데이터도 사라진다.
    DropColumn,
    /// 본문에 `UPDATE`·`DELETE`·`DROP`·`TRUNCATE`가 있는 `DO` 블록. 본문은 PL/pgSQL이라 위 규칙을 그대로
    /// 쓸 수 없어 단어만 본다.
    DoBlock,
}

/// 확인을 받을 문장 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Risk {
    /// 종류.
    pub kind: RiskKind,
    /// SQL 안에서 그 문장의 바이트 범위. 첫 토큰 시작부터 마지막 토큰 끝까지이고 `;`는 넣지 않는다.
    pub statement: Range<usize>,
    /// 대상 이름. 쓴 그대로(`public."Orders"`)이고, 여러 개면 첫 이름이다. 모르면 `None`.
    pub target: Option<String>,
}

/// 확인을 받을 문장을 SQL에 나온 순서대로 찾는다.
#[must_use]
pub fn find_risks(sql: &str, dialect: SqlDialect) -> Vec<Risk> {
    let tokens = tokenize(sql, dialect);
    statements(&tokens)
        .into_iter()
        .flat_map(|statement| Statement::new(sql, statement, dialect).risks())
        .collect()
}

/// 모든 문장이 읽기 문장이면 `true`다. 문장이 없으면(빈 SQL, 주석만) `true`다.
///
/// 읽기 문장은 `INTO` 없는 `SELECT`, `VALUES`, `TABLE`, `SHOW`, 실행하지 않는 `EXPLAIN`, 이들을 본문으로
/// 하는 `WITH`다. 괄호 안에 `INSERT`·`UPDATE`·`DELETE`·`MERGE`가 있으면 읽기 문장이 아니다. 그 밖은 모두
/// 쓰기로 본다. `SELECT f()`는 읽기로 본다(함수 안은 알 수 없다).
#[must_use]
pub fn is_read_only_sql(sql: &str, dialect: SqlDialect) -> bool {
    let tokens = tokenize(sql, dialect);
    statements(&tokens)
        .into_iter()
        .all(|statement| Statement::new(sql, statement, dialect).is_read())
}

/// 읽기 전용 연결을 풀 수 있는 문장이 있으면 `true`다.
///
/// `SHOW`가 아닌 문장의 단어·식별자·문자열에 `transaction_read_only`가 들어 있거나(`SET …`,
/// `set_config(…)`), `READ WRITE`가 이어서 나오면(`BEGIN READ WRITE` 등) 그렇게 본다.
#[must_use]
pub fn lifts_read_only(sql: &str, dialect: SqlDialect) -> bool {
    let tokens = tokenize(sql, dialect);
    statements(&tokens)
        .into_iter()
        .any(|statement| Statement::new(sql, statement, dialect).lifts_read_only())
}

/// 최상위 `;`로 나눈 문장들. 빈 문장은 버린다.
fn statements(tokens: &[Token]) -> Vec<&[Token]> {
    let mut out = Vec::new();
    let mut depth = 0_usize;
    let mut start = 0;
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::LParen => depth += 1,
            TokenKind::RParen => depth = depth.saturating_sub(1),
            TokenKind::Semicolon if depth == 0 => {
                out.push(&tokens[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    out.push(&tokens[start..]);
    out.retain(|statement| !statement.is_empty());
    out
}

/// `DROP` 뒤에서 객체 종류로 보고 건너뛰는 단어.
const DROP_KIND_WORDS: [&str; 20] = [
    "TABLE",
    "VIEW",
    "MATERIALIZED",
    "INDEX",
    "SCHEMA",
    "DATABASE",
    "SEQUENCE",
    "FUNCTION",
    "PROCEDURE",
    "TYPE",
    "DOMAIN",
    "EXTENSION",
    "TRIGGER",
    "ROLE",
    "USER",
    "FOREIGN",
    "UNLOGGED",
    "CONCURRENTLY",
    "IF",
    "EXISTS",
];

/// `ALTER TABLE … DROP` 뒤에 오면 열 삭제가 아닌 단어.
const NOT_COLUMN_DROP: [&str; 5] = ["CONSTRAINT", "DEFAULT", "NOT", "IDENTITY", "EXPRESSION"];

/// 본문이 될 수 있는 첫 단어. `WITH` 뒤 본문 문장을 찾을 때 쓴다.
const MAIN_STATEMENT_WORDS: [&str; 7] = [
    "SELECT", "INSERT", "UPDATE", "DELETE", "MERGE", "VALUES", "TABLE",
];

/// `EXPLAIN`을 실행하게 하는 옵션. PostgreSQL 서버는 영국식 철자도 받는다.
const ANALYZE_WORDS: [&str; 2] = ["ANALYZE", "ANALYSE"];

/// 괄호 안에서 시작하면 쓰기인 단어.
const WRITE_WORDS: [&str; 4] = ["INSERT", "UPDATE", "DELETE", "MERGE"];

/// 문장 하나. `close[i]`는 `i`번째 토큰이 `(`일 때 짝인 `)`의 위치(없으면 문장 끝)다.
struct Statement<'a> {
    sql: &'a str,
    tokens: &'a [Token],
    close: Vec<usize>,
    dialect: SqlDialect,
}

impl<'a> Statement<'a> {
    fn new(sql: &'a str, tokens: &'a [Token], dialect: SqlDialect) -> Self {
        let mut close = vec![tokens.len(); tokens.len()];
        let mut open = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            match token.kind {
                TokenKind::LParen => open.push(index),
                TokenKind::RParen => {
                    if let Some(start) = open.pop() {
                        close[start] = index;
                    }
                }
                _ => {}
            }
        }
        Self {
            sql,
            tokens,
            close,
            dialect,
        }
    }

    fn is(&self, index: usize, word: &str) -> bool {
        self.tokens
            .get(index)
            .is_some_and(|token| token.is_word(self.sql, word))
    }

    fn is_any(&self, index: usize, words: &[&str]) -> bool {
        words.iter().any(|word| self.is(index, word))
    }

    fn text(&self, token: &Token) -> &'a str {
        &self.sql[token.span.clone()]
    }

    /// 문장 전체의 바이트 범위.
    fn range(&self) -> Range<usize> {
        let start = self.tokens.first().map_or(0, |t| t.span.start);
        let end = self.tokens.last().map_or(0, |t| t.span.end);
        start..end
    }

    /// `from`부터 `end` 앞까지, `from`과 같은 깊이의 토큰 위치들. 괄호 묶음은 건너뛴다.
    fn same_depth(&self, from: usize, end: usize) -> impl Iterator<Item = usize> + '_ {
        let mut index = from;
        std::iter::from_fn(move || {
            if index >= end {
                return None;
            }
            let current = index;
            index = match self.tokens[current].kind {
                TokenKind::LParen => self.close[current] + 1,
                _ => current + 1,
            };
            Some(current)
        })
    }

    /// 판정 규칙을 적용할 시작점과 그 범위의 끝: 문장의 처음, 그리고 `UPDATE`·`DELETE`·`WITH`로
    /// 시작하는 괄호 묶음(CTE 본문, `COPY (…)`).
    fn starts(&self) -> Vec<(usize, usize)> {
        let mut starts = vec![(0, self.tokens.len())];
        for (index, token) in self.tokens.iter().enumerate() {
            if token.kind == TokenKind::LParen
                && self.is_any(index + 1, &["UPDATE", "DELETE", "WITH"])
            {
                starts.push((index + 1, self.close[index]));
            }
        }
        starts
    }

    fn risks(&self) -> Vec<Risk> {
        self.starts()
            .into_iter()
            .filter_map(|(start, end)| self.risk_at(start, end))
            .map(|(kind, target)| Risk {
                kind,
                statement: self.range(),
                target,
            })
            .collect()
    }

    /// `start`에서 시작하는 문장(범위 끝 `end`)의 판정.
    fn risk_at(&self, start: usize, end: usize) -> Option<(RiskKind, Option<String>)> {
        let start = self.effective_start(start, end)?;
        if self.is(start, "UPDATE") || self.is(start, "DELETE") {
            let has_where = self
                .same_depth(start + 1, end)
                .any(|index| self.is(index, "WHERE"));
            if has_where {
                return None;
            }
            let (kind, name_at) = if self.is(start, "UPDATE") {
                (RiskKind::UpdateWithoutWhere, start + 1)
            } else {
                let after = start + 1;
                (
                    RiskKind::DeleteWithoutWhere,
                    after + usize::from(self.is(after, "FROM")),
                )
            };
            return Some((kind, self.name_after_skipping(name_at, &["ONLY"])));
        }
        if self.is(start, "TRUNCATE") {
            let target = self.name_after_skipping(start + 1, &["TABLE", "ONLY"]);
            return Some((RiskKind::Truncate, target));
        }
        if self.is(start, "DROP") {
            let skipped = (start + 1..end)
                .take_while(|&index| self.is_any(index, &DROP_KIND_WORDS))
                .count();
            let target = (skipped > 0)
                .then(|| self.name_at(start + 1 + skipped))
                .flatten();
            return Some((RiskKind::Drop, target));
        }
        if self.is(start, "ALTER") && self.is(start + 1, "TABLE") {
            return self.drops_column(start + 2, end).then(|| {
                let target = self.name_after_skipping(start + 2, &["IF", "EXISTS", "ONLY"]);
                (RiskKind::DropColumn, target)
            });
        }
        if self.is(start, "DO") && self.do_body_writes(start + 1, end) {
            return Some((RiskKind::DoBlock, None));
        }
        None
    }

    /// 앞에 붙은 `WITH`, `EXPLAIN ANALYZE`, `PREPARE … AS`를 건너뛴 실제 문장의 시작. `EXPLAIN`이
    /// 실행하지 않으면(`ANALYZE` 없음) `None`이다.
    fn effective_start(&self, start: usize, end: usize) -> Option<usize> {
        if self.is(start, "WITH") {
            let main = self.with_main(start + 1, end)?;
            return self.effective_start(main, end);
        }
        if self.is(start, "EXPLAIN") {
            let (analyze, next) = self.explain_options(start + 1, end);
            return if analyze {
                self.effective_start(next, end)
            } else {
                None
            };
        }
        if self.is(start, "PREPARE") {
            let as_at = self
                .same_depth(start + 1, end)
                .find(|&index| self.is(index, "AS"))?;
            return self.effective_start(as_at + 1, end);
        }
        Some(start)
    }

    /// `WITH` 절 뒤의 본문 문장 시작: 같은 깊이에서 `)` 뒤에 처음 나오는 본문 단어.
    fn with_main(&self, from: usize, end: usize) -> Option<usize> {
        let mut seen_group = false;
        for index in self.same_depth(from, end) {
            if self.tokens[index].kind == TokenKind::LParen {
                seen_group = true;
            } else if seen_group && self.is_any(index, &MAIN_STATEMENT_WORDS) {
                return Some(index);
            }
        }
        None
    }

    /// `EXPLAIN` 옵션을 읽고 (실행하는지, 옵션 다음 위치)를 돌려준다. `ANALYZE false`·`off`·`0`은 실행하지
    /// 않는다.
    fn explain_options(&self, from: usize, end: usize) -> (bool, usize) {
        let mut analyze = false;
        let mut index = from;
        while index < end {
            if self.is_any(index, &ANALYZE_WORDS) || self.is(index, "VERBOSE") {
                analyze |= self.is_any(index, &ANALYZE_WORDS);
                index += 1;
            } else if self.tokens[index].kind == TokenKind::LParen {
                let close = self.close[index];
                analyze |= (index + 1..close).any(|at| {
                    self.is_any(at, &ANALYZE_WORDS)
                        && !self.is_any(at + 1, &["FALSE", "OFF"])
                        && self.tokens.get(at + 1).is_none_or(|t| self.text(t) != "0")
                });
                index = close + 1;
            } else {
                break;
            }
        }
        (analyze, index)
    }

    /// `ALTER TABLE` 뒤 같은 깊이의 `DROP`이 열을 지우는지.
    fn drops_column(&self, from: usize, end: usize) -> bool {
        self.same_depth(from, end).any(|index| {
            self.is(index, "DROP")
                && self.tokens.get(index + 1).is_some_and(Token::is_name)
                && !self.is_any(index + 1, &NOT_COLUMN_DROP)
        })
    }

    /// `DO` 본문 문자열에 `UPDATE`·`DELETE`·`DROP`·`TRUNCATE` 단어가 있는지.
    fn do_body_writes(&self, from: usize, end: usize) -> bool {
        self.tokens[from.min(end)..end]
            .iter()
            .any(|token| match &token.kind {
                TokenKind::Str { body } => mentions_write(&self.sql[body.clone()], self.dialect),
                _ => false,
            })
    }

    /// `index`부터 `skip` 단어를 건너뛴 뒤의 이름.
    fn name_after_skipping(&self, index: usize, skip: &[&str]) -> Option<String> {
        let skipped = (index..self.tokens.len())
            .take_while(|&at| self.is_any(at, skip))
            .count();
        self.name_at(index + skipped)
    }

    /// `index`에서 시작하는, 점으로 이은 이름(`a`, `a.b`, `"A".b`)을 쓴 그대로.
    fn name_at(&self, index: usize) -> Option<String> {
        let first = self.tokens.get(index).filter(|t| t.is_name())?;
        let mut last = first;
        let mut at = index + 1;
        while self
            .tokens
            .get(at)
            .is_some_and(|t| t.kind == TokenKind::Dot)
            && let Some(next) = self.tokens.get(at + 1).filter(|t| t.is_name())
        {
            last = next;
            at += 2;
        }
        Some(self.sql[first.span.start..last.span.end].to_owned())
    }

    fn is_read(&self) -> bool {
        let writes_in_group = self.tokens.iter().enumerate().any(|(index, token)| {
            token.kind == TokenKind::LParen && self.is_any(index + 1, &WRITE_WORDS)
        });
        if writes_in_group {
            return false;
        }
        self.is_read_at(0, self.tokens.len())
    }

    fn is_read_at(&self, start: usize, end: usize) -> bool {
        if self.is(start, "WITH") {
            return self
                .with_main(start + 1, end)
                .is_some_and(|main| self.is_read_at(main, end));
        }
        if self.is(start, "EXPLAIN") {
            let (analyze, next) = self.explain_options(start + 1, end);
            return !analyze || self.is_read_at(next, end);
        }
        if self.is(start, "SELECT") {
            return !self
                .same_depth(start + 1, end)
                .any(|index| self.is(index, "INTO"));
        }
        self.is_any(start, &["VALUES", "TABLE", "SHOW"])
    }

    fn lifts_read_only(&self) -> bool {
        if self.is(0, "SHOW") {
            return false;
        }
        let mentions_setting = self.tokens.iter().any(|token| {
            let text = match &token.kind {
                TokenKind::Str { body } => &self.sql[body.clone()],
                TokenKind::Word | TokenKind::QuotedIdent => self.text(token),
                _ => return false,
            };
            contains_ignore_ascii_case(text, "transaction_read_only")
        });
        mentions_setting
            || (0..self.tokens.len())
                .any(|index| self.is(index, "READ") && self.is(index + 1, "WRITE"))
    }
}

/// `DO` 본문(PL/pgSQL)에 쓰기 단어가 있는지. 본문 안의 문자열·달러 따옴표도 들여다본다. 동적 SQL
/// (`EXECUTE 'DROP TABLE ' || …`, `EXECUTE format('TRUNCATE %I', …)`)이 흔한 모양이기 때문이다.
fn mentions_write(body: &str, dialect: SqlDialect) -> bool {
    tokenize(body, dialect)
        .iter()
        .any(|token| match &token.kind {
            TokenKind::Word => ["UPDATE", "DELETE", "DROP", "TRUNCATE"]
                .iter()
                .any(|word| token.is_word(body, word)),
            TokenKind::Str { body: inner } => mentions_write(&body[inner.clone()], dialect),
            _ => false,
        })
}

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

#[cfg(test)]
mod tests;
