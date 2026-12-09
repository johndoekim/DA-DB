//! 비밀값이 든 문장을 가린다(#64). 실행 기록처럼 SQL을 파일에 남기기 전에 부른다(CLAUDE.md 7절).
//!
//! 판별은 낱말로 한다. 비밀번호 낱말(`PASSWORD`, `…_PASSWORD`, MySQL `IDENTIFIED`, SQLite `PRAGMA key`·`rekey`·
//! `hexkey`·`hexrekey`, `ATTACH … KEY`)이 있는 문장은 모든 문자열 값을 `'***'`로 바꾼다. 그 밖의 문장에서는 연결
//! 문자열처럼 보이는 값(`password=`·`pwd=`가 들었거나 `scheme://user:secret@host` 꼴)만 바꾼다. 문장 꼴은 남아
//! 다시 쓸 수 있다.
//!
//! 한계: 비밀번호 낱말 없이 값만 넘기는 경우(`SELECT set_secret('…')`)와 주석 안의 비밀번호는 가리지 않는다.
//! `password`라는 열을 읽는 문장(`SELECT password FROM users WHERE name = 'kim'`)은 값을 가려 지나치게 가린다
//! (안전한 쪽이다).

use std::borrow::Cow;
use std::ops::Range;

use super::SqlDialect;
use super::lexer::{Token, TokenKind, tokenize};

/// 가린 문자열 값.
pub const MASKED_VALUE: &str = "'***'";

/// SQLite 확장(`SQLCipher` 등)에서 암호화 키를 넣는 `PRAGMA` 이름.
const SQLITE_KEY_PRAGMAS: [&str; 4] = ["KEY", "REKEY", "HEXKEY", "HEXREKEY"];

/// `sql`에서 비밀값일 수 있는 문자열 값을 `'***'`로 바꾼다. 바꿀 것이 없으면 그대로 빌려 준다.
#[must_use]
pub fn mask_secrets(sql: &str, dialect: SqlDialect) -> Cow<'_, str> {
    let tokens = tokenize(sql, dialect);
    let mut masked: Vec<Range<usize>> = Vec::new();
    for statement in tokens.split(|token| token.kind == TokenKind::Semicolon) {
        let secret = has_secret_word(sql, statement, dialect);
        masked.extend(statement.iter().filter_map(|token| match &token.kind {
            TokenKind::Str { body } if secret || looks_like_credentials(&sql[body.clone()]) => {
                Some(token.span.clone())
            }
            _ => None,
        }));
    }
    if masked.is_empty() {
        return Cow::Borrowed(sql);
    }
    let mut out = String::with_capacity(sql.len());
    let mut last = 0;
    for span in masked {
        out.push_str(&sql[last..span.start]);
        out.push_str(MASKED_VALUE);
        last = span.end;
    }
    out.push_str(&sql[last..]);
    Cow::Owned(out)
}

/// 문장에 비밀번호 낱말이 있는지.
fn has_secret_word(sql: &str, statement: &[Token], dialect: SqlDialect) -> bool {
    let words = || {
        statement
            .iter()
            .filter(|token| token.kind == TokenKind::Word)
            .map(|token| &sql[token.span.clone()])
    };
    let password = words().any(|word| {
        word.eq_ignore_ascii_case("PASSWORD")
            || (word.len() > "_PASSWORD".len()
                && word[word.len() - "_PASSWORD".len()..].eq_ignore_ascii_case("_PASSWORD"))
    });
    if password {
        return true;
    }
    let first = statement.iter().find(|token| token.kind == TokenKind::Word);
    match dialect {
        SqlDialect::MySql => words().any(|word| word.eq_ignore_ascii_case("IDENTIFIED")),
        SqlDialect::Sqlite => {
            let pragma_key = first.is_some_and(|token| token.is_word(sql, "PRAGMA"))
                && words().any(|word| {
                    SQLITE_KEY_PRAGMAS
                        .iter()
                        .any(|name| word.eq_ignore_ascii_case(name))
                });
            let attach_key = first.is_some_and(|token| token.is_word(sql, "ATTACH"))
                && words().any(|word| word.eq_ignore_ascii_case("KEY"));
            pragma_key || attach_key
        }
        SqlDialect::Postgres => false,
    }
}

/// 문자열 값이 비밀번호가 든 연결 문자열처럼 보이는지: `password=`·`pwd=`(사이 공백 허용)이 들었거나
/// `scheme://user:secret@host` 꼴이다.
fn looks_like_credentials(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let assigned = ["password", "pwd"].iter().any(|key| {
        lower
            .match_indices(key)
            .any(|(at, _)| lower[at + key.len()..].trim_start().starts_with('='))
    });
    assigned || has_uri_credentials(&lower)
}

/// `scheme://user:secret@host`처럼 주소에 비밀번호가 든 꼴인지.
fn has_uri_credentials(value: &str) -> bool {
    value.match_indices("://").any(|(at, _)| {
        let rest = &value[at + 3..];
        let authority = rest.split(['/', '?', '#', ' ']).next().unwrap_or_default();
        authority
            .rsplit_once('@')
            .is_some_and(|(user_info, _)| user_info.contains(':'))
    })
}
