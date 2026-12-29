//! SQL `INSERT` 내보내기의 값 리터럴과 문장 머리(#83 23-14).
//!
//! 값은 결과를 낸 연결의 방언으로 쓴다. 글자로 쓰는 값(날짜, 배열, 범위 등)은 DB 출력 글자를 따옴표로 감싼다. 열 타입이
//! 정해진 `INSERT`에서는 DB가 그 글자를 열 타입으로 바꾼다.

use std::fmt::Write as _;

use super::json::is_json_number;
use crate::ident::quote_identifier;
use crate::sql_check::SqlDialect;
use crate::value::{TimestampTz, UtcOffsetSource, Value, display_float, push_hex};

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
/// - `SQL Server`: 불린은 `1`/`0`, 바이트열은 `0x…`, 글자는 `N'…'`(열의 코드 페이지와 상관없이 유니코드를 지킨다)이다.
///   `\` 바로 뒤에 줄바꿈이 있는 글자는 `CAST(0x… AS nvarchar(max))`로 쓴다.
///   날짜와 시각 사이는 `T`로 잇고 오프셋은 `+09:00`으로 쓴다. `datetime` 열은 공백으로 이은 글자를 서버의 언어
///   설정(`DATEFORMAT`)대로 읽어 일과 월이 바뀔 수 있다.
/// - `ClickHouse`: 바이트열은 `x'…'`, 무한대와 `NaN`은 `inf`·`-inf`·`nan`, 시점은 `toDateTime('…', 'UTC')`나
///   `toDateTime64('…', 6, 'UTC')`다. 글자는 `MySQL`처럼 쓴다.
/// - 그 밖은 [`Value::write_plain`] 글자를 글자 리터럴로 쓴다. `'`는 `''`다. `MySQL`에는 기본 `sql_mode`(백슬래시
///   이스케이프)에 맞춰 `\`를 `\\`로, NUL을 `\0`으로 쓴다. `SQLite`에는 NUL을 `' || char(0) || '`로 잇는다. `SQLite`는
///   따옴표 글자 안의 NUL에서 문장을 끊어 읽기 때문이다.
pub fn write_sql_literal(
    out: &mut String,
    value: &Value,
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
) {
    write_literal(out, value, dialect, zone, Escapes::Export);
}

/// 글자 값 안의 백슬래시와 NUL을 쓰는 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Escapes {
    /// 서버 기본 설정을 따른다(내보내기 파일, [`write_sql_literal`]).
    Export,
    /// 서버 설정과 상관없이 같은 값이 되게 쓴다(셀 편집, #70). MySQL 서버의 `NO_BACKSLASH_ESCAPES`는 `\\`를 두 글자로,
    /// PostgreSQL 서버의 `standard_conforming_strings = off`는 `'\x…'`의 `\`를 이스케이프로 읽는다. 그래서
    /// - `PostgreSQL`: `\`가 든 글자와 바이트열은 `E'…'`로 쓰고 안의 `\`를 `\\`로 쓴다. `E'…'`는 두 설정에서 뜻이 같다.
    /// - `MySQL`: `\`나 NUL이 든 글자는 `_utf8mb4 X'…'`(UTF-8 바이트의 16진)로 쓴다.
    /// - 그 밖은 [`Escapes::Export`]와 같다.
    ModeIndependent,
}

/// [`write_sql_literal`]과 같되 글자 안의 백슬래시·NUL은 `escapes`대로 쓴다.
pub(crate) fn write_literal(
    out: &mut String,
    value: &Value,
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
    escapes: Escapes,
) {
    match value {
        Value::Null => out.push_str("NULL"),
        Value::Bool(value) if dialect == SqlDialect::SqlServer => {
            out.push(if *value { '1' } else { '0' });
        }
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
            SqlDialect::Postgres
            | SqlDialect::MySql
            | SqlDialect::SqlServer
            | SqlDialect::DuckDb => {
                write_text_literal(out, &display_float(*value), dialect, escapes);
            }
            SqlDialect::ClickHouse if value.is_nan() => out.push_str("nan"),
            SqlDialect::ClickHouse => out.push_str(if *value > 0.0 { "inf" } else { "-inf" }),
        },
        Value::Decimal(text) if is_json_number(text) => out.push_str(text),
        Value::Bytes(bytes) => {
            out.reserve(bytes.len() * 2 + 5);
            match (dialect, escapes) {
                (SqlDialect::Postgres, Escapes::Export) => out.push_str("'\\x"),
                (SqlDialect::Postgres, Escapes::ModeIndependent) => out.push_str("E'\\\\x"),
                (SqlDialect::MySql | SqlDialect::Sqlite | SqlDialect::DuckDb, _) => {
                    out.push_str("X'");
                }
                (SqlDialect::SqlServer, _) => out.push_str("0x"),
                (SqlDialect::ClickHouse, _) => out.push_str("x'"),
            }
            bytes.iter().for_each(|&byte| push_hex(out, byte));
            if dialect != SqlDialect::SqlServer {
                out.push('\'');
            }
        }
        Value::Decimal(text) | Value::Text(text) | Value::Json(text) | Value::Other(text) => {
            write_text_literal(out, text, dialect, escapes);
        }
        // 시점은 `TIMESTAMP` 열에만 넣는다(DB 간 복사, #170). 글자로 쓰면 서버가 세션의 시간대로 읽는다.
        Value::TimestampTz(at) if dialect == SqlDialect::MySql => {
            let micros = at.micros();
            let (seconds, rest) = (micros.div_euclid(1_000_000), micros.rem_euclid(1_000_000));
            let _ = write!(out, "FROM_UNIXTIME({seconds}.{rest:06})");
        }
        Value::TimestampTz(at) if dialect == SqlDialect::ClickHouse => {
            write_clickhouse_instant(out, *at, zone);
        }
        Value::Time(_) | Value::Timestamp(_) | Value::TimestampTz(_)
            if dialect == SqlDialect::SqlServer =>
        {
            let start = out.len();
            value.write_plain(out, zone);
            let plain = out.split_off(start);
            write_text_literal(out, &iso_8601(&plain), dialect, escapes);
        }
        other => {
            let start = out.len();
            other.write_plain(out, zone);
            let plain = out.split_off(start);
            let rewritten = match dialect {
                SqlDialect::MySql => mysql_year_zero(&plain),
                SqlDialect::DuckDb => duckdb_before_christ(&plain),
                _ => None,
            };
            write_text_literal(
                out,
                rewritten.as_deref().unwrap_or(&plain),
                dialect,
                escapes,
            );
        }
    }
}

/// 시점을 함수로 쓴 것. 글자로 쓰면 서버가 열이나 서버의 시간대로 읽는다.
///
/// 옛 서버(25.8)는 `DateTime` 열에 `toDateTime64(…)`를 넣지 못하고, 소수 초가 붙은 `toDateTime(…)`는 1970년으로 읽는다.
/// 그래서 `DateTime`에 들어가는 시점(1970~2106년의 초)만 `toDateTime`으로 쓴다. 이것은 `DateTime64` 열에도 들어간다.
fn write_clickhouse_instant(out: &mut String, at: TimestampTz, zone: &dyn UtcOffsetSource) {
    let mut plain = String::new();
    Value::Timestamp(at.utc()).write_plain(&mut plain, zone);
    let seconds = at.micros().div_euclid(1_000_000);
    // String에 쓰기는 실패하지 않는다.
    let _ = match plain.rsplit_once('.') {
        None if u32::try_from(seconds).is_ok() => write!(out, "toDateTime('{plain}', 'UTC')"),
        fraction => {
            let digits = fraction.map_or(0, |(_, digits)| digits.len());
            write!(out, "toDateTime64('{plain}', {digits}, 'UTC')")
        }
    };
}

/// 날짜·시각 글자(`write_plain`)가 천문 연도 0년이면 `0000-…`. MySQL 서버의 `0000`년 날짜는 드라이버가 천문 연도 0년으로
/// 읽어 `0001-01-01 BC`로 보이는데, MySQL 서버는 이 글자를 `0001`년으로 읽는다(#70 최종 검토). 그 밖은 `None`이다.
fn mysql_year_zero(plain: &str) -> Option<String> {
    let rest = plain.strip_prefix("0001-")?.strip_suffix(" BC")?;
    Some(format!("0000-{rest}"))
}

/// 기원전의 날짜·시각 글자(`0044-03-15 10:00:00 BC`)를 `DuckDB`가 읽는 꼴(`0044-03-15 (BC) 10:00:00`)로 바꾼 것. 그 밖은
/// `None`이다.
fn duckdb_before_christ(plain: &str) -> Option<String> {
    let rest = plain.strip_suffix(" BC")?;
    let date = rest.find(' ').unwrap_or(rest.len());
    Some(format!("{} (BC){}", &rest[..date], &rest[date..]))
}

/// 날짜·시각 글자(`2026-12-19 01:02:03+09`)를 ISO 8601로 바꾼 것(`2026-12-19T01:02:03+09:00`). SQL Server는 이 꼴을 언어
/// 설정과 상관없이 읽는다. 소수 초는 이 DB가 읽는 일곱 자리까지만 쓴다. 더 길면 오류다.
fn iso_8601(plain: &str) -> String {
    const DIGITS: usize = 7;
    let mut text = plain.replacen(' ', "T", 1);
    if let Some(point) = text.find('.') {
        let end = text[point + 1..]
            .find(|c: char| !c.is_ascii_digit())
            .map_or(text.len(), |len| point + 1 + len);
        if end > point + 1 + DIGITS {
            text.replace_range(point + 1 + DIGITS..end, "");
        }
    }
    let offset = text
        .find('T')
        .and_then(|at| text[at..].rfind(['+', '-']).map(|sign| at + sign));
    // 오프셋이 시간뿐이면 분을 붙인다.
    if offset.is_some_and(|at| !text[at..].contains(':')) {
        text.push_str(":00");
    }
    text
}

/// `text`를 `dialect`의 글자 리터럴(`'…'`, SQL Server는 `N'…'`)로 쓴다. 백슬래시·NUL은 `escapes`대로 쓴다.
pub(crate) fn write_text_literal(
    out: &mut String,
    text: &str,
    dialect: SqlDialect,
    escapes: Escapes,
) {
    if escapes == Escapes::ModeIndependent {
        match dialect {
            SqlDialect::Postgres if text.contains('\\') => {
                out.reserve(text.len() + 4);
                out.push_str("E'");
                for ch in text.chars() {
                    match ch {
                        '\'' => out.push_str("''"),
                        '\\' => out.push_str("\\\\"),
                        ch => out.push(ch),
                    }
                }
                out.push('\'');
                return;
            }
            SqlDialect::MySql if text.contains(['\\', '\0']) => {
                out.reserve(text.len() * 2 + 11);
                out.push_str("_utf8mb4 X'");
                text.bytes().for_each(|byte| push_hex(out, byte));
                out.push('\'');
                return;
            }
            _ => {}
        }
    }
    out.reserve(text.len() + 3);
    if dialect == SqlDialect::SqlServer {
        // 서버는 리터럴 안의 `\`와 바로 뒤의 줄바꿈을 함께 지운다. 그런 글은 UTF-16 바이트로 쓴다.
        if text.contains("\\\n") || text.contains("\\\r\n") {
            out.push_str("CAST(0x");
            text.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .for_each(|byte| push_hex(out, byte));
            out.push_str(" AS nvarchar(max))");
            return;
        }
        out.push('N');
    }
    out.push('\'');
    for ch in text.chars() {
        match (ch, dialect) {
            ('\'', _) => out.push_str("''"),
            ('\\', SqlDialect::MySql | SqlDialect::ClickHouse) => out.push_str("\\\\"),
            ('\0', SqlDialect::MySql | SqlDialect::ClickHouse) => out.push_str("\\0"),
            ('\0', SqlDialect::Sqlite) => out.push_str("' || char(0) || '"),
            ('\0', SqlDialect::DuckDb) => out.push_str("' || chr(0) || '"),
            (ch, _) => out.push(ch),
        }
    }
    out.push('\'');
}
