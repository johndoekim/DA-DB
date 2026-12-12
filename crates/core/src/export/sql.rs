//! SQL `INSERT` 내보내기의 값 리터럴과 문장 머리(#83 23-14).
//!
//! 값은 결과를 낸 연결의 방언으로 쓴다. 글자로 쓰는 값(날짜, 배열, 범위 등)은 DB 출력 글자를 따옴표로 감싼다. 열 타입이
//! 정해진 `INSERT`에서는 DB가 그 글자를 열 타입으로 바꾼다.

use std::fmt::Write as _;

use super::json::is_json_number;
use crate::ident::quote_identifier;
use crate::sql_check::SqlDialect;
use crate::value::{UtcOffsetSource, Value, display_float, push_hex};

/// `INSERT INTO <table> (<열>, …) VALUES (`. `table`은 넣은 글자 그대로 쓰고(따옴표·스키마는 사용자 몫), 열 이름은
/// [`quote_identifier`]로 필요할 때만 감싼다.
#[must_use]
pub fn insert_prefix<'a>(
    table: &str,
    names: impl IntoIterator<Item = &'a str>,
    dialect: SqlDialect,
) -> String {
    let mut out = format!("INSERT INTO {table} (");
    for (index, name) in names.into_iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        out.push_str(&quote_identifier(name, dialect));
    }
    out.push_str(") VALUES (");
    out
}

/// 값 하나를 `dialect`의 SQL 리터럴로 `out` 뒤에 쓴다.
///
/// - NULL은 `NULL`, 불린은 `TRUE`/`FALSE`, 정수와 유한한 실수는 수다. `SQLite`에는 소수점 없는 실수(`2`)에 `.0`을
///   붙인다. 타입 없는 열에 넣으면 정수가 되기 때문이다.
/// - 실수 `NaN`·무한대: `PostgreSQL`·`MySQL`에는 `'NaN'`·`'Infinity'`·`'-Infinity'`로 쓴다(`MySQL`에는 넣을 때
///   실패한다. `MySQL` 결과에는 없다). `SQLite`에는 무한대를 `9e999`·`-9e999`로, `NaN`을 `NULL`로 쓴다(`SQLite`가
///   `NaN`을 `NULL`로 넣는다).
/// - 소수는 수 문법에 맞으면 받은 글자 그대로, 아니면(`NaN` 등) 글자다.
/// - 바이트열: `PostgreSQL`에는 `'\x…'`(bytea 16진 입력), `MySQL`·`SQLite`에는 `X'…'`.
/// - 그 밖은 [`Value::write_plain`] 글자를 글자 리터럴로 쓴다. `'`는 `''`다. `MySQL`에는 기본 `sql_mode`(백슬래시
///   이스케이프)에 맞춰 `\`를 `\\`로, NUL을 `\0`으로 쓴다. `SQLite`에는 NUL을 `' || char(0) || '`로 잇는다. `SQLite`는
///   따옴표 글자 안의 NUL에서 문장을 끊어 읽기 때문이다.
pub fn write_sql_literal(
    out: &mut String,
    value: &Value,
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
) {
    match value {
        Value::Null => out.push_str("NULL"),
        Value::Bool(value) => out.push_str(if *value { "TRUE" } else { "FALSE" }),
        Value::Int(value) => {
            // String에 쓰기는 실패하지 않는다.
            let _ = write!(out, "{value}");
        }
        Value::Float(value) if value.is_finite() => {
            let text = display_float(*value);
            out.push_str(&text);
            if dialect == SqlDialect::Sqlite && !text.contains(['.', 'e', 'E']) {
                out.push_str(".0");
            }
        }
        Value::Float(value) => match dialect {
            SqlDialect::Sqlite if value.is_nan() => out.push_str("NULL"),
            SqlDialect::Sqlite if *value > 0.0 => out.push_str("9e999"),
            SqlDialect::Sqlite => out.push_str("-9e999"),
            SqlDialect::Postgres | SqlDialect::MySql => {
                write_text_literal(out, &display_float(*value), dialect);
            }
        },
        Value::Decimal(text) if is_json_number(text) => out.push_str(text),
        Value::Bytes(bytes) => {
            out.reserve(bytes.len() * 2 + 5);
            match dialect {
                SqlDialect::Postgres => out.push_str("'\\x"),
                SqlDialect::MySql | SqlDialect::Sqlite => out.push_str("X'"),
            }
            bytes.iter().for_each(|&byte| push_hex(out, byte));
            out.push('\'');
        }
        Value::Decimal(text) | Value::Text(text) | Value::Json(text) | Value::Other(text) => {
            write_text_literal(out, text, dialect);
        }
        other => {
            let start = out.len();
            other.write_plain(out, zone);
            let plain = out.split_off(start);
            write_text_literal(out, &plain, dialect);
        }
    }
}

/// `text`를 `dialect`의 글자 리터럴(`'…'`)로 쓴다.
fn write_text_literal(out: &mut String, text: &str, dialect: SqlDialect) {
    out.reserve(text.len() + 2);
    out.push('\'');
    for ch in text.chars() {
        match (ch, dialect) {
            ('\'', _) => out.push_str("''"),
            ('\\', SqlDialect::MySql) => out.push_str("\\\\"),
            ('\0', SqlDialect::MySql) => out.push_str("\\0"),
            ('\0', SqlDialect::Sqlite) => out.push_str("' || char(0) || '"),
            (ch, _) => out.push(ch),
        }
    }
    out.push('\'');
}
