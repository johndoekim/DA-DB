//! 셀 편집 2(#71): 편집기에 넣을 글과, 사용자가 쓴 글을 결과 열 종류의 값으로 읽기.
//!
//! 편집기의 처음 글은 [`edit_text`]다. 화면 글과 같은 꼴이되 자르지 않고 제어 문자를 그대로 둔다. [`edit_value`]는 그
//! 꼴을 다시 읽으므로 고치지 않은 글은 원래 값으로 돌아온다.
//!
//! 종류마다 그 종류의 값을 만든다. 값 표기는 바꾸는 SQL(`write_literal`)이 방언·시간대별로 맞춘다. 파서가 없는
//! 종류(간격, 주소, 배열, 범위, 복합, 기타)는 [`Value::Other`]로 두고 서버가 열 타입으로 바꾸게 한다.
//!
//! 읽을 종류는 셀의 지금 값으로 정한다([`edit_kind`]). SQLite 드라이버는 선언 타입이 없는 열의 종류를 첫 행으로
//! 짐작해, 한 열에 정수·실수·글이 섞인다. `PostgreSQL`의 `infinity` 날짜도 [`Value::Other`]로 온다.

use thiserror::Error;

use crate::result::ColumnKind;
use crate::sql_check::SqlDialect;
use crate::tr;
use crate::value::{
    Date, MICROS_PER_DAY, Time, TimeTz, Timestamp, TimestampTz, UtcOffsetSource, Value,
    is_finite_decimal,
};

#[cfg(test)]
mod tests;

/// 편집기에 넣을 처음 글. 화면 글([`Value::display_text`])과 같은 꼴이되 자르지 않고 제어 문자를 그대로 둔다.
/// [`Value::TimestampTz`]는 `zone`의 오프셋으로 쓴다. NULL은 빈 글이다(편집기가 NULL을 따로 보인다).
#[must_use]
pub fn edit_text(value: &Value, zone: &dyn UtcOffsetSource) -> String {
    let mut out = String::new();
    value.write_plain(&mut out, zone);
    out
}

/// 사용자가 쓴 글을 읽지 못한 까닭. 글은 화면에 그대로 보인다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum EditValueError {
    /// 글자 열이 아닌데 비었다.
    #[error("{}", tr!(
        "이 열에는 빈 값을 쓸 수 없습니다. NULL로 바꾸려면 메뉴의 `NULL로 바꾸기`를 쓰세요",
        "This column cannot be empty. To set it to NULL, use `Set to NULL` in the menu"
    ))]
    Empty,
    /// 참거짓 열.
    #[error("{}", tr!("참/거짓은 true나 false로 입력하세요", "Enter true or false"))]
    Bool,
    /// 정수 열(`i64`).
    #[error("{}", tr!("정수가 아니거나 범위를 넘습니다", "Not an integer, or out of range"))]
    Int,
    /// 실수 열.
    #[error("{}", tr!("실수가 아닙니다", "Not a floating-point number"))]
    Float,
    /// 십진수 열.
    #[error("{}", tr!("십진수가 아닙니다", "Not a decimal number"))]
    Decimal,
    /// 바이트 열(`\x` 16진).
    #[error("{}", tr!(
        "바이트는 \\x 뒤에 16진수를 두 자리씩 입력하세요",
        "Enter bytes as \\x followed by pairs of hexadecimal digits"
    ))]
    Bytes,
    /// UUID 열.
    #[error("{}", tr!(
        "UUID는 16진수 8-4-4-4-12 형식으로 입력하세요",
        "Enter a UUID as hexadecimal digits in the form 8-4-4-4-12"
    ))]
    Uuid,
    /// 날짜 열.
    #[error("{}", tr!(
        "날짜는 YYYY-MM-DD 형식으로 입력하세요(기원전은 끝에 BC)",
        "Enter a date as YYYY-MM-DD (add BC at the end for years before 1 AD)"
    ))]
    Date,
    /// 시각 열.
    #[error("{}", tr!(
        "시각은 HH:MM:SS 형식으로 입력하세요(소수 초는 6자리까지, SQL Server는 7자리까지)",
        "Enter a time as HH:MM:SS (up to 6 fractional digits, or 7 on SQL Server)"
    ))]
    Time,
    /// 날짜와 시각 열.
    #[error("{}", tr!(
        "날짜와 시각은 YYYY-MM-DD HH:MM:SS 형식으로 입력하세요",
        "Enter a date and time as YYYY-MM-DD HH:MM:SS"
    ))]
    Timestamp,
    /// 시간대 있는 날짜와 시각 열. 오프셋이 있어야 한다.
    #[error("{}", tr!(
        "시간대가 있는 날짜와 시각은 끝에 오프셋을 붙이세요(YYYY-MM-DD HH:MM:SS+09)",
        "Add the offset at the end of a date and time with time zone (YYYY-MM-DD HH:MM:SS+09)"
    ))]
    TimestampTz,
    /// 시간대 있는 시각 열.
    #[error("{}", tr!(
        "시간대가 있는 시각은 HH:MM:SS+09 형식으로 입력하세요",
        "Enter a time with time zone as HH:MM:SS+09"
    ))]
    TimeTz,
}

/// 셀을 고칠 때 글을 읽을 종류. 셀의 지금 값의 종류이고, NULL이면 열의 종류다.
#[must_use]
pub const fn edit_kind(original: &Value, column: ColumnKind) -> ColumnKind {
    match original {
        Value::Null => column,
        Value::Bool(_) => ColumnKind::Bool,
        Value::Int(_) => ColumnKind::Int,
        Value::Float(_) => ColumnKind::Float,
        Value::Decimal(_) => ColumnKind::Decimal,
        Value::Text(_) => ColumnKind::Text,
        Value::Bytes(_) => ColumnKind::Bytes,
        Value::Date(_) => ColumnKind::Date,
        Value::Time(_) => ColumnKind::Time,
        Value::Timestamp(_) => ColumnKind::Timestamp,
        Value::TimestampTz(_) => ColumnKind::TimestampTz,
        Value::TimeTz(_) => ColumnKind::TimeTz,
        Value::Interval(_) => ColumnKind::Interval,
        Value::Inet(_) => ColumnKind::Inet,
        Value::Array(_) => ColumnKind::Array,
        Value::Range(_) => ColumnKind::Range,
        Value::Multirange(_) => ColumnKind::Multirange,
        Value::Composite(_) => ColumnKind::Composite,
        Value::Json(_) => ColumnKind::Json,
        Value::Uuid(_) => ColumnKind::Uuid,
        Value::Other(_) => ColumnKind::Other,
    }
}

/// 사용자가 쓴 글을 `kind`([`edit_kind`])의 값으로 읽는다. 글자 열은 그대로다(빈 글도 된다). 다른 열은 앞뒤 공백을 뗀다.
///
/// SQLite 방언이면 그 종류로 읽지 못한 글(빈 글은 빼고)을 글자 값으로 둔다. SQLite 엔진은 열마다 값의 종류를 정하지
/// 않고, 숫자로 읽히는 글은 열의 타입 친화도대로 숫자로 바꿔 둔다(정수 열에 `2.5`, 짐작한 종류와 다른 값).
///
/// # Errors
///
/// 그 종류로 읽지 못하면 까닭([`EditValueError`]).
pub fn edit_value(
    text: &str,
    kind: ColumnKind,
    dialect: SqlDialect,
) -> Result<Value, EditValueError> {
    match (read_as(text, kind, dialect), dialect) {
        (Err(error), SqlDialect::Sqlite) if error != EditValueError::Empty => {
            Ok(Value::Text(text.into()))
        }
        (read, _) => read,
    }
}

/// `text`를 `kind`의 값으로 읽는다.
fn read_as(text: &str, kind: ColumnKind, dialect: SqlDialect) -> Result<Value, EditValueError> {
    // 글자 열이 아니면 앞뒤 공백을 떼고, 빈 글은 받지 않는다.
    let filled = || {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            Err(EditValueError::Empty)
        } else {
            Ok(trimmed)
        }
    };
    match kind {
        ColumnKind::Text => Ok(Value::Text(text.into())),
        // 사용자 정의 타입(enum, citext 등)은 빈 글이 맞는 값일 수 있다. 서버가 정한다.
        ColumnKind::Other => Ok(Value::Other(text.into())),
        ColumnKind::Json => filled().map(|_| Value::Json(text.into())),
        ColumnKind::Bool => read_bool(filled()?),
        ColumnKind::Int => filled()?
            .parse()
            .map(Value::Int)
            .map_err(|_| EditValueError::Int),
        ColumnKind::Float => read_float(filled()?),
        ColumnKind::Decimal => read_decimal(filled()?),
        ColumnKind::Bytes => read_bytes(filled()?).map(|bytes| Value::Bytes(bytes.into())),
        ColumnKind::Uuid => read_uuid(filled()?).map(Value::Uuid),
        ColumnKind::Date => read_date(filled()?).map(Value::Date),
        ColumnKind::Time => read_time(filled()?, dialect)
            .map(Value::Time)
            .ok_or(EditValueError::Time),
        ColumnKind::Timestamp => read_timestamp(filled()?, dialect).map(Value::Timestamp),
        ColumnKind::TimestampTz => read_timestamp_tz(filled()?, dialect).map(Value::TimestampTz),
        ColumnKind::TimeTz => read_time_tz(filled()?, dialect).map(Value::TimeTz),
        ColumnKind::Interval
        | ColumnKind::Inet
        | ColumnKind::Array
        | ColumnKind::Range
        | ColumnKind::Multirange
        | ColumnKind::Composite => filled().map(|trimmed| Value::Other(trimmed.into())),
    }
}

fn read_bool(text: &str) -> Result<Value, EditValueError> {
    match text.to_ascii_lowercase().as_str() {
        "true" | "t" => Ok(Value::Bool(true)),
        "false" | "f" => Ok(Value::Bool(false)),
        _ => Err(EditValueError::Bool),
    }
}

fn read_float(text: &str) -> Result<Value, EditValueError> {
    // 화면은 `NaN`, `Infinity`, `-Infinity`, `1e-05`, `6.02e+23`을 쓴다. 표준 파서가 모두 읽는다.
    text.parse()
        .map(Value::Float)
        .map_err(|_| EditValueError::Float)
}

fn read_decimal(text: &str) -> Result<Value, EditValueError> {
    let special = matches!(text, "NaN" | "Infinity" | "+Infinity" | "-Infinity");
    if special || is_finite_decimal(text) {
        Ok(Value::Decimal(text.into()))
    } else {
        Err(EditValueError::Decimal)
    }
}

fn read_bytes(text: &str) -> Result<Vec<u8>, EditValueError> {
    let hex = text
        .strip_prefix("\\x")
        .or_else(|| text.strip_prefix("\\X"))
        .ok_or(EditValueError::Bytes)?;
    let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return Err(EditValueError::Bytes);
    }
    pairs
        .iter()
        .map(|&[high, low]| Some(hex_digit(high)? << 4 | hex_digit(low)?))
        .collect::<Option<Vec<u8>>>()
        .ok_or(EditValueError::Bytes)
}

fn hex_digit(byte: u8) -> Option<u8> {
    char::from(byte)
        .to_digit(16)
        .and_then(|digit| u8::try_from(digit).ok())
}

fn read_uuid(text: &str) -> Result<[u8; 16], EditValueError> {
    // 하이픈 없는 32자리와 8-4-4-4-12 꼴만 받는다.
    let hyphens: Vec<usize> = text.match_indices('-').map(|(ix, _)| ix).collect();
    let digits: String = match hyphens.as_slice() {
        [] => text.to_owned(),
        [8, 13, 18, 23] => text.replace('-', ""),
        _ => return Err(EditValueError::Uuid),
    };
    if digits.len() != 32 {
        return Err(EditValueError::Uuid);
    }
    let bytes = read_bytes(&format!("\\x{digits}")).map_err(|_| EditValueError::Uuid)?;
    bytes.try_into().map_err(|_| EditValueError::Uuid)
}

/// 끝의 ` BC`를 떼고 기원전인지 돌려준다(대소문자 무시).
fn strip_bc(text: &str) -> (&str, bool) {
    let len = text.len();
    if len >= 3 && text.is_char_boundary(len - 3) && text[len - 3..].eq_ignore_ascii_case(" bc") {
        (text[..len - 3].trim_end(), true)
    } else {
        (text, false)
    }
}

fn read_date(text: &str) -> Result<Date, EditValueError> {
    let (text, bc) = strip_bc(text);
    read_ymd(text, bc).ok_or(EditValueError::Date)
}

/// `YYYY-MM-DD`(연도는 넷 이상의 숫자). `bc`면 화면 연도 `n`을 천문 연도 `1 - n`으로 읽는다.
fn read_ymd(text: &str, bc: bool) -> Option<Date> {
    let mut parts = text.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some()
        || year.len() < 4
        || month.len() != 2
        || day.len() != 2
        || ![year, month, day]
            .iter()
            .all(|part| part.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let shown: i32 = year.parse().ok()?;
    let year = if bc {
        if shown == 0 {
            return None;
        }
        1 - shown
    } else {
        shown
    };
    Date::from_ymd(year, month.parse().ok()?, day.parse().ok()?)
}

/// `HH:MM:SS[.소수]`. 소수는 그 DB의 시각이 담는 자릿수까지다. `24:00:00`도 받는다(PostgreSQL과 같다).
fn read_time(text: &str, dialect: SqlDialect) -> Option<Time> {
    /// 나노초까지의 소수 초 자릿수.
    const NANO_DIGITS: usize = 9;
    let max_digits = match dialect {
        SqlDialect::ClickHouse => NANO_DIGITS,
        SqlDialect::SqlServer => 7,
        SqlDialect::Postgres | SqlDialect::MySql | SqlDialect::Sqlite | SqlDialect::DuckDb => 6,
    };
    let (clock, fraction) = match text.split_once('.') {
        Some((clock, fraction)) => (clock, Some(fraction)),
        None => (text, None),
    };
    let mut parts = clock.split(':');
    let (hour, minute, second) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some()
        || ![hour, minute, second]
            .iter()
            .all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let nanos = match fraction {
        None => 0,
        Some(digits)
            if (1..=max_digits).contains(&digits.len())
                && digits.bytes().all(|b| b.is_ascii_digit()) =>
        {
            let value: i64 = digits.parse().ok()?;
            let scale = 10i64.pow(u32::try_from(NANO_DIGITS - digits.len()).ok()?);
            value * scale
        }
        Some(_) => return None,
    };
    let (hour, minute, second): (u32, u32, u32) = (
        hour.parse().ok()?,
        minute.parse().ok()?,
        second.parse().ok()?,
    );
    if (hour, minute, second, nanos) == (24, 0, 0, 0) {
        return Time::from_micros(MICROS_PER_DAY);
    }
    let whole = Time::from_hms_micro(hour, minute, second, 0)?;
    Time::from_nanos(whole.nanos() + nanos)
}

/// 시각 뒤의 오프셋(`+09`, `+05:30`, `-00:19:32`)을 떼어 (시각 글, 초)를 돌려준다.
fn split_offset(text: &str) -> Option<(&str, i32)> {
    let at = text.rfind(['+', '-'])?;
    let (clock, offset) = text.split_at(at);
    let sign = if offset.starts_with('-') { -1 } else { 1 };
    let mut parts = offset[1..].split(':');
    let mut seconds = 0i32;
    for (ix, scale) in [3600, 60, 1].into_iter().enumerate() {
        match parts.next() {
            Some(part) if part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit()) => {
                let value: i32 = part.parse().ok()?;
                if ix > 0 && value > 59 {
                    return None;
                }
                seconds += value * scale;
            }
            Some(_) => return None,
            None if ix == 0 => return None,
            None => break,
        }
    }
    if parts.next().is_some() {
        return None;
    }
    Some((clock, sign * seconds))
}

/// `YYYY-MM-DD HH:MM:SS[.소수]`과 그 날짜·시각.
fn read_date_time(text: &str, bc: bool, dialect: SqlDialect) -> Option<(Date, Time)> {
    let (date, time) = text.split_once(' ')?;
    Some((read_ymd(date, bc)?, read_time(time.trim_start(), dialect)?))
}

fn read_timestamp(text: &str, dialect: SqlDialect) -> Result<Timestamp, EditValueError> {
    let (text, bc) = strip_bc(text);
    read_date_time(text, bc, dialect)
        .and_then(|(date, time)| Timestamp::new(date, time))
        .ok_or(EditValueError::Timestamp)
}

fn read_timestamp_tz(text: &str, dialect: SqlDialect) -> Result<TimestampTz, EditValueError> {
    let (text, bc) = strip_bc(text);
    // 날짜의 `-`와 헷갈리지 않게 시각 쪽(첫 공백 뒤)에서 오프셋을 찾는다.
    let (date, rest) = text.split_once(' ').ok_or(EditValueError::TimestampTz)?;
    let (clock, offset) = split_offset(rest).ok_or(EditValueError::TimestampTz)?;
    let (date, time) = read_date_time(&format!("{date} {clock}"), bc, dialect)
        .ok_or(EditValueError::TimestampTz)?;
    let at = TimestampTz::from_local(date, time, offset).ok_or(EditValueError::TimestampTz)?;
    if dialect != SqlDialect::SqlServer {
        return Ok(at);
    }
    // `datetimeoffset`은 쓴 오프셋을 분 단위로 저장한다.
    match (offset % 60, i16::try_from(offset / 60)) {
        (0, Ok(minutes)) => Ok(at.with_offset_minutes(minutes)),
        _ => Err(EditValueError::TimestampTz),
    }
}

fn read_time_tz(text: &str, dialect: SqlDialect) -> Result<TimeTz, EditValueError> {
    let (clock, offset) = split_offset(text).ok_or(EditValueError::TimeTz)?;
    read_time(clock, dialect)
        .and_then(|time| TimeTz::new(time, offset))
        .ok_or(EditValueError::TimeTz)
}
