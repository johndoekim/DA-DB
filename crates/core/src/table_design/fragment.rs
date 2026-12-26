//! 사용자가 쓴 SQL 조각(타입, 기본값, 조건)이 다른 글을 먹지 않는지 본다. 문법이 맞는지는 서버가 본다.

use super::FragmentProblem;
use crate::sql_check::SqlDialect;
use crate::sql_check::lexer::{TokenKind, lex};

/// 조각을 문장에 그대로 넣으면 안 되는 이유. 넣어도 되면 `None`이다.
pub(super) fn fragment_problem(text: &str, dialect: SqlDialect) -> Option<FragmentProblem> {
    let lexed = lex(text, dialect);
    if !lexed.comments.is_empty() {
        return Some(FragmentProblem::Comment);
    }
    // 열린 괄호마다 닫을 글자. PostgreSQL의 배열(`ARRAY[1, 2]`)은 대괄호를 쓴다.
    let mut open: Vec<char> = Vec::new();
    for token in &lexed.tokens {
        match token.kind {
            TokenKind::LParen | TokenKind::RParen | TokenKind::Other => {
                for ch in text[token.span.clone()].chars() {
                    match ch {
                        '(' => open.push(')'),
                        '[' => open.push(']'),
                        ')' | ']' if open.pop() != Some(ch) => {
                            return Some(FragmentProblem::Parentheses);
                        }
                        _ => {}
                    }
                }
            }
            TokenKind::Semicolon | TokenKind::Separator => {
                return Some(FragmentProblem::Semicolon);
            }
            TokenKind::ExecutableComment => return Some(FragmentProblem::Comment),
            TokenKind::Comma if open.is_empty() => return Some(FragmentProblem::Comma),
            _ => {}
        }
    }
    if !open.is_empty() {
        return Some(FragmentProblem::Parentheses);
    }
    open_quote(text, dialect).then_some(FragmentProblem::Quote)
}

/// 끝에서 따옴표가 닫히지 않았는지. 토큰 나누기는 닫히지 않은 따옴표를 끝까지로 본다. 뒤에 글을 붙여 그 글이 따로 된 토큰으로
/// 나오는지 본다.
fn open_quote(text: &str, dialect: SqlDialect) -> bool {
    const MARK: &str = "\ndadb_end";
    let marked = format!("{text}{MARK}");
    !lex(&marked, dialect)
        .tokens
        .last()
        .is_some_and(|last| last.is_word(&marked, MARK.trim_start()))
}

/// `text`에서 이름 앞의 `스키마.`을 뺀 글. 따옴표 안의 글(`'app.seq'::regclass`)도 뺀다. 같은 식을 다른 `search_path`로 읽은 두
/// 글이 같은지 볼 때만 쓴다.
pub(super) fn without_schemas(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let length = name_length(rest);
        if length == 0 {
            kept.push(first);
            rest = &rest[first.len_utf8()..];
            continue;
        }
        let (name, after) = rest.split_at(length);
        rest = match after.strip_prefix('.') {
            Some(named) if name_length(named) > 0 => named,
            _ => {
                kept.push_str(name);
                after
            }
        };
    }
    kept
}

/// `text`가 이름으로 시작하면 그 길이. 아니면 0이다.
fn name_length(text: &str) -> usize {
    if let Some(quoted) = text.strip_prefix('"') {
        // 이름 안의 `""`는 짝수로 이어진다. 닫는 따옴표 바로 뒤에는 따옴표가 없다.
        let mut quotes = quoted.match_indices('"').peekable();
        while let Some((at, _)) = quotes.next() {
            if quotes.next_if(|(next, _)| *next == at + 1).is_none() {
                return at + 2;
            }
        }
        return 0;
    }
    if !text.starts_with(|ch: char| ch.is_alphabetic() || ch == '_') {
        return 0;
    }
    text.find(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '_' | '$')))
        .unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use super::without_schemas;

    #[test]
    fn schemas_are_left_out() {
        for (with, without) in [
            ("app.mood[]", "mood[]"),
            ("\"내 \"\"앱\"\"\".\"My.Type\"", "\"My.Type\""),
            (
                "nextval('app.users_id_seq'::regclass)",
                "nextval('users_id_seq'::regclass)",
            ),
            ("app.f(1.5, x) + 2.25", "f(1.5, x) + 2.25"),
            ("numeric(12,2)", "numeric(12,2)"),
            ("'끝.'::text", "'끝.'::text"),
            ("\"안 닫힘", "\"안 닫힘"),
        ] {
            assert_eq!(without_schemas(with), without);
        }
    }
}
