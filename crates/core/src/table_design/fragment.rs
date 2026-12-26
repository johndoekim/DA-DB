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
