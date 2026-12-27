//! ClickHouse 문장의 판별(#185). 나누기는 `;`와 괄호만 본다. 본문이 있는 문장이 없다.
//!
//! - 지우고 고치는 문장(`DELETE FROM`, `UPDATE`, `ALTER TABLE … DELETE`·`UPDATE`)에는 `WHERE`가 꼭 있어야 해서, 모든 행을
//!   바꾸려면 `WHERE 1`이나 `WHERE true`를 쓴다. 이런 조건은 `WHERE`가 없는 것으로 본다.
//! - `WITH`에 괄호 없는 값이 온다(`WITH 1 AS x SELECT x`).
//! - `SELECT` 없이 `FROM`으로 시작할 수 있다(`FROM t`, `FROM t SELECT a`).
//! - `EXPLAIN ANALYZE`만 문장을 실행한다.
//! - 읽기 전용은 요청마다 걸려 SQL로 풀 수 없다.

use std::ops::Range;

use super::lexer::{Token, TokenKind};
use super::{Found, RiskKind, Statement};

/// `EXPLAIN` 뒤에 오는 종류의 낱말.
const EXPLAIN_KINDS: [&str; 8] = [
    "ANALYZE", "AST", "SYNTAX", "QUERY", "TREE", "PLAN", "PIPELINE", "ESTIMATE",
];

/// `WITH` 뒤에서 본문을 시작하는 낱말.
const MAIN_WORDS: [&str; 5] = ["SELECT", "FROM", "INSERT", "DELETE", "UPDATE"];

/// `DROP` 뒤에서 객체 종류로 보고 건너뛰는 낱말.
const DROP_KIND_WORDS: [&str; 22] = [
    "TEMPORARY",
    "TABLE",
    "VIEW",
    "DICTIONARY",
    "DATABASE",
    "FUNCTION",
    "INDEX",
    "USER",
    "ROLE",
    "ROW",
    "POLICY",
    "MASKING",
    "QUOTA",
    "SETTINGS",
    "PROFILE",
    "NAMED",
    "COLLECTION",
    "WORKLOAD",
    "RESOURCE",
    "IF",
    "EXISTS",
    "EMPTY",
];

/// `ALTER TABLE` 안에서 명령을 시작하는 낱말.
const ALTER_COMMANDS: [&str; 19] = [
    "ADD",
    "APPLY",
    "ATTACH",
    "CLEAR",
    "COMMENT",
    "DELETE",
    "DETACH",
    "DROP",
    "FETCH",
    "FORGET",
    "FREEZE",
    "MATERIALIZE",
    "MODIFY",
    "MOVE",
    "RENAME",
    "REPLACE",
    "RESET",
    "UNFREEZE",
    "UPDATE",
];

/// 결과만 돌려주는 문장을 시작하는 낱말. `SELECT`는 따로 본다.
const READ_WORDS: [&str; 5] = ["SHOW", "DESCRIBE", "DESC", "EXISTS", "CHECK"];

/// 괄호 밖의 `;`에서 나눈다.
pub(super) fn statement_ranges(tokens: &[Token]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut parens = 0_usize;
    let mut start = 0;
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::LParen => parens += 1,
            TokenKind::RParen => parens = parens.saturating_sub(1),
            TokenKind::Semicolon if parens == 0 => {
                out.push(start..index);
                start = index + 1;
            }
            _ => {}
        }
    }
    out.push(start..tokens.len());
    out.retain(|range| !range.is_empty());
    out
}

/// `EXPLAIN` 옵션을 읽고 (실행하는지, 옵션 다음 위치)를 돌려준다. `from`은 `EXPLAIN` 다음이다.
pub(super) fn explain_options(statement: &Statement<'_>, from: usize) -> (bool, usize) {
    let mut analyze = false;
    let mut at = from;
    while statement.is_any(at, &EXPLAIN_KINDS) {
        analyze |= statement.is(at, "ANALYZE");
        at += 1;
    }
    // `indexes = 1, actions = 1`
    while is_text(statement, at + 1, "=") {
        at += 3;
        at += usize::from(is_kind(statement, at, &TokenKind::Comma));
    }
    (analyze, at)
}

/// `WITH` 뒤 본문의 시작. `from`은 `WITH` 다음이다. 쉼표나 `AS` 바로 뒤와 맨 앞의 낱말은 이름이거나 값이다.
pub(super) fn with_main(statement: &Statement<'_>, from: usize, end: usize) -> Option<usize> {
    let mut previous = None;
    for index in statement.same_depth(from, end) {
        let names = previous.is_none_or(|previous| {
            is_kind(statement, previous, &TokenKind::Comma) || statement.is(previous, "AS")
        });
        if !names && statement.is_any(index, &MAIN_WORDS) {
            return Some(index);
        }
        previous = Some(index);
    }
    None
}

/// 확인을 받을 것. `PARALLEL WITH`로 이은 문장은 저마다 본다.
pub(super) fn risks(statement: &Statement<'_>) -> Vec<Found> {
    let end = statement.tokens.len();
    let joined = (0..end)
        .filter(|&index| statement.is(index, "PARALLEL") && statement.is(index + 1, "WITH"))
        .map(|index| index + 2);
    std::iter::once(0)
        .chain(joined)
        .filter_map(|start| {
            let start = statement.effective_start(start, end)?;
            risk_at(statement, start, end)
        })
        .collect()
}

fn risk_at(statement: &Statement<'_>, start: usize, end: usize) -> Option<Found> {
    let found = |kind, at, target| Found {
        kind,
        at: statement.byte_at(at),
        target,
    };
    if statement.is_any(start, &["DELETE", "UPDATE"]) {
        let (kind, name) = if statement.is(start, "UPDATE") {
            (RiskKind::UpdateWithoutWhere, start + 1)
        } else {
            let from = usize::from(statement.is(start + 1, "FROM"));
            (RiskKind::DeleteWithoutWhere, start + 1 + from)
        };
        return (!narrows(statement, start + 1, end))
            .then(|| found(kind, start, statement.name_at(name)));
    }
    if statement.is(start, "TRUNCATE") {
        let skip = [
            "TEMPORARY",
            "ALL",
            "TABLE",
            "TABLES",
            "DATABASE",
            "FROM",
            "IF",
            "EXISTS",
        ];
        let target = statement.name_after_skipping(start + 1, &skip);
        return Some(found(RiskKind::Truncate, start, target));
    }
    if statement.is(start, "DROP") {
        let target = statement.name_after_skipping(start + 1, &DROP_KIND_WORDS);
        return Some(found(RiskKind::Drop, start, target));
    }
    if statement.is(start, "ALTER") && statement.is_any(start + 1, &["TABLE", "TEMPORARY"]) {
        let skip = ["TEMPORARY", "TABLE", "IF", "EXISTS"];
        return alter_commands(statement, start + 2, end)
            .into_iter()
            .find_map(|command| {
                let kind = alter_risk(statement, &command)?;
                let target = statement.name_after_skipping(start + 1, &skip);
                Some(found(kind, command.start, target))
            });
    }
    None
}

/// `ALTER TABLE 이름` 뒤 명령들의 범위. 괄호로 감싼 명령(`(DROP COLUMN a), (DELETE WHERE …)`)은 그 안이다.
fn alter_commands(statement: &Statement<'_>, from: usize, end: usize) -> Vec<Range<usize>> {
    // `=`이 이어지면 `UPDATE a = 1, comment = 'x'`의 열이다.
    let command =
        |at: usize| statement.is_any(at, &ALTER_COMMANDS) && !is_text(statement, at + 1, "=");
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut previous = None;
    for index in statement.same_depth(from, end) {
        let separated = previous.is_some_and(|at| is_kind(statement, at, &TokenKind::Comma));
        if is_kind(statement, index, &TokenKind::LParen) && command(index + 1) {
            out.push(index + 1..statement.close[index]);
        } else if command(index) && (out.is_empty() || separated) {
            if let Some(last) = out.last_mut() {
                last.end = last.end.min(index);
            }
            out.push(index..end);
        }
        previous = Some(index);
    }
    out
}

/// `ALTER TABLE`의 명령 하나가 확인을 받을 것인지.
fn alter_risk(statement: &Statement<'_>, command: &Range<usize>) -> Option<RiskKind> {
    let at = command.start;
    if statement.is_any(at, &["DROP", "CLEAR"]) && statement.is(at + 1, "COLUMN") {
        return Some(RiskKind::DropColumn);
    }
    if statement.is(at, "DROP") {
        let detached = usize::from(statement.is(at + 1, "DETACHED"));
        return statement
            .is_any(at + 1 + detached, &["PARTITION", "PART"])
            .then_some(RiskKind::Drop);
    }
    let kind = if statement.is(at, "DELETE") {
        RiskKind::DeleteWithoutWhere
    } else if statement.is(at, "UPDATE") {
        RiskKind::UpdateWithoutWhere
    } else {
        return None;
    };
    (!narrows(statement, at + 1, command.end)).then_some(kind)
}

/// 같은 깊이에 행을 고르는 `WHERE`가 있는지. 늘 참인 조건은 고르지 않는 것이다.
fn narrows(statement: &Statement<'_>, from: usize, end: usize) -> bool {
    let find = |word| {
        statement
            .same_depth(from, end)
            .find(|&index| statement.is(index, word))
    };
    let Some(condition) = find("WHERE") else {
        return false;
    };
    // 문장 끝의 `SETTINGS mutations_sync = 1`은 조건이 아니다.
    let end = find("SETTINGS").filter(|at| *at > condition).unwrap_or(end);
    // 명령 사이의 쉼표
    let last = end.saturating_sub(1);
    let end = if is_kind(statement, last, &TokenKind::Comma) {
        last
    } else {
        end
    };
    !always_true(statement, condition + 1..end)
}

/// `1`, `true`, `1 = 1`, `(1)`처럼 늘 참인 조건인지.
fn always_true(statement: &Statement<'_>, condition: Range<usize>) -> bool {
    let Range { mut start, mut end } = condition;
    while is_kind(statement, start, &TokenKind::LParen) && statement.close[start] + 1 == end {
        start += 1;
        end -= 1;
    }
    let texts: Vec<&str> = statement
        .tokens
        .get(start..end)
        .unwrap_or_default()
        .iter()
        .map(|token| statement.text(token))
        .collect();
    match texts[..] {
        [value] => value == "1" || value.eq_ignore_ascii_case("true"),
        [left, "=", right] | [left, "=", "=", right] => left == right,
        _ => false,
    }
}

/// 읽기 문장인지.
pub(super) fn is_read(statement: &Statement<'_>) -> bool {
    reads_at(statement, 0, statement.tokens.len())
}

fn reads_at(statement: &Statement<'_>, start: usize, end: usize) -> bool {
    // `(SELECT 1) UNION ALL (SELECT 2)`
    if is_kind(statement, start, &TokenKind::LParen) {
        return reads_at(statement, start + 1, statement.close[start]);
    }
    if statement.is(start, "WITH") {
        return with_main(statement, start + 1, end)
            .is_some_and(|main| reads_at(statement, main, end));
    }
    if statement.is(start, "EXPLAIN") {
        let (analyze, next) = explain_options(statement, start + 1);
        return !analyze || reads_at(statement, next, end);
    }
    if statement.is_any(start, &["SELECT", "FROM"]) {
        return !has_outer(statement, start, "INTO");
    }
    statement.is_any(start, &READ_WORDS)
}

/// 감싸서 서버에서 정렬하고 필터할 수 있는 문장인지. `FORMAT`은 맨 바깥에만 쓸 수 있다.
pub(super) fn wraps(statement: &Statement<'_>) -> bool {
    let end = statement.tokens.len();
    let main = if statement.is(0, "WITH") {
        with_main(statement, 1, end)
    } else {
        Some(0)
    };
    main.is_some_and(|main| {
        statement.is_any(main, &["SELECT", "FROM"]) || is_kind(statement, main, &TokenKind::LParen)
    }) && is_read(statement)
        && !has_outer(statement, 0, "FORMAT")
}

fn has_outer(statement: &Statement<'_>, from: usize, word: &str) -> bool {
    statement
        .same_depth(from, statement.tokens.len())
        .any(|index| statement.is(index, word))
}

fn is_kind(statement: &Statement<'_>, index: usize, kind: &TokenKind) -> bool {
    statement
        .tokens
        .get(index)
        .is_some_and(|token| token.kind == *kind)
}

fn is_text(statement: &Statement<'_>, index: usize, text: &str) -> bool {
    statement
        .tokens
        .get(index)
        .is_some_and(|token| statement.text(token) == text)
}
