//! 비밀값이 든 문장을 가린다(#64). 실행 기록처럼 SQL을 파일에 남기기 전에 부른다(CLAUDE.md 7절).
//!
//! 판별은 낱말로 한다. 비밀번호 낱말(`PASSWORD`, `…_PASSWORD`, MySQL `IDENTIFIED`, SQLite `PRAGMA key`·`rekey`·
//! `hexkey`·`hexrekey`, `ATTACH … KEY`, ClickHouse `IDENTIFIED`와 다른 서버에 붙는 함수·엔진(`remote(…)`, `MySQL(…)`, `S3(…)`), T-SQL의 비밀번호를 받는 시스템 프로시저·암호 함수와 `@password` 같은 이름)이 있는
//! 문장은 모든 문자열 값을 `'***'`로 바꾼다(SQLite 키 문장은 큰따옴표 값도, T-SQL은 `PASSWORD = 0x… HASHED`의 해시도). 그 밖의
//! 문장에서는 다음 값만 바꾼다.
//! - 연결 문자열처럼 보이는 값: `password=`·`pwd=`가 들었거나 `scheme://user:secret@host` 꼴
//! - 안에 든 SQL이 비밀번호 값을 넘기는 값: `password`나 `identified by` 바로 뒤에 따옴표가 오는 문자열
//!   (`dblink_exec` 안의 `ALTER ROLE … PASSWORD`). 그 값을 통째로 바꾼다.
//! - PostgreSQL 달러 따옴표 본문(`DO $$ … $$`, 함수 본문)은 본문을 같은 규칙으로 가린다. 마이그레이션의
//!   `DO $$ BEGIN CREATE ROLE … PASSWORD …; … $$`가 흔하다(최종 검토).
//!
//! 문장 꼴은 남아 다시 쓸 수 있다.
//!
//! 한계: 비밀번호 낱말 없이 값만 넘기는 경우(`SELECT set_secret('…')`), 주석 안의 비밀번호, 따옴표 없는 값(SQLite
//! `PRAGMA key = word`)은 가리지 않는다. `password`라는 열을 읽는 문장(`SELECT password FROM users WHERE name =
//! 'kim'`)은 값을 가려 지나치게 가린다(안전한 쪽이다).

use std::borrow::Cow;
use std::ops::Range;

use super::SqlDialect;
use super::lexer::{Token, TokenKind, identifier_name, tokenize};

/// 가린 문자열 값.
pub const MASKED_VALUE: &str = "'***'";

/// SQLite 확장(`SQLCipher` 등)에서 암호화 키를 넣는 `PRAGMA` 이름.
const SQLITE_KEY_PRAGMAS: [&str; 4] = ["KEY", "REKEY", "HEXKEY", "HEXREKEY"];

/// 비밀번호나 키를 인수로 받는 `ClickHouse`의 테이블 함수와 테이블 엔진, 딕셔너리 소스(대문자). 이름 바로 뒤에 `(`가 올 때만 본다.
const CLICKHOUSE_SECRET_CALLS: [&str; 24] = [
    "AZUREBLOBSTORAGE",
    "AZUREBLOBSTORAGECLUSTER",
    "AZUREQUEUE",
    "COSN",
    "DELTALAKE",
    "DELTALAKES3",
    "GCS",
    "HUDI",
    "ICEBERG",
    "ICEBERGS3",
    "JDBC",
    "MATERIALIZEDPOSTGRESQL",
    "MONGODB",
    "MYSQL",
    "NATS",
    "ODBC",
    "OSS",
    "POSTGRESQL",
    "RABBITMQ",
    "REDIS",
    "REMOTE",
    "REMOTESECURE",
    "S3",
    "S3QUEUE",
];

/// T-SQL에서 비밀값을 인수로 받는 시스템 프로시저와 암호 함수(대문자).
const SQLSERVER_SECRET_WORDS: [&str; 7] = [
    "SP_ADDAPPROLE",
    "SP_ADDLINKEDSRVLOGIN",
    "SP_ADDLOGIN",
    "SP_CHANGE_USERS_LOGIN",
    "SP_SETAPPROLE",
    "ENCRYPTBYPASSPHRASE",
    "DECRYPTBYPASSPHRASE",
];

/// T-SQL의 이름에 들면 비밀값으로 보는 낱말. 프로시저에 값을 넘기는 매개변수와 변수(`@password`, `@UserPwd`)는 이름으로만 알
/// 수 있다. `SECRET = '…'`, `sp_password`, `PWDENCRYPT`도 여기에 걸린다.
const SQLSERVER_SECRET_PARTS: [&str; 4] = ["password", "passwd", "pwd", "secret"];

/// `DuckDB`의 이름에 들면 비밀값으로 보는 낱말: `SECRET`, `KEY_ID`, `s3_secret_access_key`, `ENCRYPTION_KEY`,
/// `motherduck_token`, `PASSWORD`.
const DUCKDB_SECRET_PARTS: [&str; 6] = ["password", "passwd", "secret", "token", "key_id", "_key"];

/// 비밀값이 들 수 있는 글에만 있는 조각. 하나도 없으면 낱말을 나누지 않고 그대로 돌려준다(큰 SQL의 빠른 길).
const HINTS: [&str; 11] = [
    "password",
    "passwd",
    "identified",
    "key",
    "pwd",
    "://",
    "secret",
    "approle",
    "login",
    "passphrase",
    "token",
];

/// `sql`에서 비밀값일 수 있는 문자열 값을 `'***'`로 바꾼다. 바꿀 것이 없으면 그대로 빌려 준다.
#[must_use]
pub fn mask_secrets(sql: &str, dialect: SqlDialect) -> Cow<'_, str> {
    let hinted = HINTS
        .iter()
        .any(|hint| contains_ignore_ascii_case(sql, hint));
    // 값만 넘기는 부름(`mysql('h', 'db', 't', 'u', '…')`)에는 비밀번호 낱말이 없다.
    if !hinted && dialect != SqlDialect::ClickHouse {
        return Cow::Borrowed(sql);
    }
    let tokens = tokenize(sql, dialect);
    let mut replaced: Vec<(Range<usize>, Cow<'_, str>)> = Vec::new();
    for statement in
        tokens.split(|token| matches!(token.kind, TokenKind::Semicolon | TokenKind::Separator))
    {
        let secret = has_secret_word(sql, statement, dialect);
        for (index, token) in statement.iter().enumerate() {
            match &token.kind {
                TokenKind::Str { body } => {
                    let value = &sql[body.clone()];
                    if secret {
                        replaced.push((token.span.clone(), Cow::Borrowed(MASKED_VALUE)));
                    } else if sql[token.span.clone()].starts_with('$') {
                        // 달러 따옴표 본문은 SQL이다. 본문을 가리고 따옴표는 둔다.
                        if let Cow::Owned(inner) = mask_secrets(value, dialect) {
                            let quoted = format!(
                                "{}{inner}{}",
                                &sql[token.span.start..body.start],
                                &sql[body.end..token.span.end]
                            );
                            replaced.push((token.span.clone(), Cow::Owned(quoted)));
                        }
                    } else if looks_like_credentials(value) || passes_secret_value(value) {
                        replaced.push((token.span.clone(), Cow::Borrowed(MASKED_VALUE)));
                    }
                }
                // SQLite 키 문장의 큰따옴표 값(SQLCipher 원시 키 `"x'…'"`).
                TokenKind::QuotedIdent if secret && dialect == SqlDialect::Sqlite => {
                    replaced.push((token.span.clone(), Cow::Borrowed(MASKED_VALUE)));
                }
                // 값에 따옴표를 붙이지 않아도 된다: `CREATE SECRET (TYPE s3, SECRET abc)`, `SET s3_secret_access_key = abc`.
                TokenKind::Word | TokenKind::QuotedIdent
                    if secret
                        && dialect == SqlDialect::DuckDb
                        && follows_duckdb_secret(sql, statement, index) =>
                {
                    replaced.push((token.span.clone(), Cow::Borrowed(MASKED_VALUE)));
                }
                // T-SQL `PASSWORD = 0x… HASHED`
                TokenKind::Other
                    if secret
                        && dialect == SqlDialect::SqlServer
                        && sql[token.span.clone()]
                            .get(..2)
                            .is_some_and(|head| head.eq_ignore_ascii_case("0x")) =>
                {
                    replaced.push((token.span.clone(), Cow::Borrowed(MASKED_VALUE)));
                }
                _ => {}
            }
        }
    }
    if replaced.is_empty() {
        return Cow::Borrowed(sql);
    }
    let mut out = String::with_capacity(sql.len());
    let mut last = 0;
    for (span, text) in replaced {
        out.push_str(&sql[last..span.start]);
        out.push_str(&text);
        last = span.end;
    }
    out.push_str(&sql[last..]);
    Cow::Owned(out)
}

/// `haystack`에 `needle`(ASCII 소문자)이 드는지. ASCII 대소문자는 가리지 않는다.
fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

/// 문장에 비밀번호 낱말이 있는지.
fn has_secret_word(sql: &str, statement: &[Token], dialect: SqlDialect) -> bool {
    if dialect == SqlDialect::SqlServer {
        return statement
            .iter()
            .any(|token| is_sqlserver_secret(sql, token));
    }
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
        SqlDialect::ClickHouse => {
            words().any(|word| word.eq_ignore_ascii_case("IDENTIFIED"))
                || statement.windows(2).any(|pair| {
                    pair[1].kind == TokenKind::LParen
                        && CLICKHOUSE_SECRET_CALLS
                            .iter()
                            .any(|name| pair[0].is_word(sql, name))
                })
        }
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
        SqlDialect::DuckDb => {
            let starts = |word| first.is_some_and(|token| token.is_word(sql, word));
            // `CREATE OR REPLACE PERSISTENT SECRET s (…)`. 테이블의 이름이 `secret`인 것은 아니다.
            let kind = words().skip(1).find(|word| {
                !["OR", "REPLACE", "PERSISTENT", "TEMPORARY"]
                    .iter()
                    .any(|before| word.eq_ignore_ascii_case(before))
            });
            let creates =
                starts("CREATE") && kind.is_some_and(|word| word.eq_ignore_ascii_case("SECRET"));
            let sets = ["ATTACH", "SET", "PRAGMA", "COPY"].into_iter().any(starts)
                && statement.iter().any(|token| is_duckdb_secret(sql, token));
            // `ATTACH 'md:shop?motherduck_token=…'`
            let attaches_with_token = starts("ATTACH")
                && statement.iter().any(|token| {
                    matches!(token.kind, TokenKind::Str { .. })
                        && contains_ignore_ascii_case(&sql[token.span.clone()], "token=")
                });
            creates || sets || attaches_with_token
        }
        SqlDialect::Postgres | SqlDialect::SqlServer => false,
    }
}

/// 비밀값을 받는 이름인지.
fn is_duckdb_secret(sql: &str, token: &Token) -> bool {
    token.kind == TokenKind::Word
        && DUCKDB_SECRET_PARTS
            .iter()
            .any(|part| contains_ignore_ascii_case(&sql[token.span.clone()], part))
}

/// `statement[index]`가 비밀값을 받는 이름의 값인지: `(SECRET 값`, `, KEY_ID 값`, `이름 = 값`, `이름 TO 값`.
fn follows_duckdb_secret(sql: &str, statement: &[Token], index: usize) -> bool {
    let before = |distance: usize| index.checked_sub(distance).map(|at| &statement[at]);
    let (Some(last), Some(second)) = (before(1), before(2)) else {
        return false;
    };
    let assigns = &sql[last.span.clone()] == "=" || last.is_word(sql, "TO");
    let in_list = matches!(second.kind, TokenKind::LParen | TokenKind::Comma);
    (assigns && is_duckdb_secret(sql, second)) || (in_list && is_duckdb_secret(sql, last))
}

/// 비밀값을 받는 이름인지. 변수(`@…`)와 따옴표 이름(`[sp_addlogin]`)도 본다.
fn is_sqlserver_secret(sql: &str, token: &Token) -> bool {
    let name = match token.kind {
        TokenKind::Word | TokenKind::QuotedIdent => {
            identifier_name(sql, token, SqlDialect::SqlServer)
        }
        TokenKind::Other if sql[token.span.clone()].starts_with('@') => {
            sql[token.span.clone()].into()
        }
        _ => return false,
    };
    SQLSERVER_SECRET_WORDS
        .iter()
        .any(|word| name.eq_ignore_ascii_case(word))
        || SQLSERVER_SECRET_PARTS
            .iter()
            .any(|part| contains_ignore_ascii_case(&name, part))
}

/// 문자열 값이 비밀번호가 든 연결 문자열처럼 보이는지: `password=`·`passwd=`·`pwd=`(사이 공백 허용)이 들었거나
/// `scheme://user:secret@host` 꼴이다.
fn looks_like_credentials(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let assigned = ["password", "passwd", "pwd"].iter().any(|key| {
        lower
            .match_indices(key)
            .any(|(at, _)| lower[at + key.len()..].trim_start().starts_with('='))
    });
    assigned || has_uri_credentials(&lower)
}

/// 문자열 값 안의 SQL이 비밀번호 값을 넘기는지: `password`나 `identified by` 바로 뒤(공백, `=` 허용)에 따옴표가 온다.
/// `SELECT 'password'`처럼 낱말만 든 값은 아니다.
fn passes_secret_value(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    ["password", "identified by"].iter().any(|key| {
        lower.match_indices(key).any(|(at, _)| {
            let rest = lower[at + key.len()..].trim_start();
            let rest = rest.strip_prefix('=').map_or(rest, str::trim_start);
            rest.starts_with(['\'', '"'])
        })
    })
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
