//! 파일의 칸을 열의 값으로 읽는다(#169). 셀 편집([`edit_value`])이 받는 꼴에, 다른 프로그램이 쓰는 꼴을 더 받는다.
//!
//! 뜻이 하나로 정해지는 것만 받는다. `01/05/2026`은 월과 일을 알 수 없어 받지 않는다.

use std::borrow::Cow;

use crate::edit::{EditValueError, edit_value};
use crate::result::ColumnKind;
use crate::sql_check::SqlDialect;
use crate::value::{UtcOffsetSource, Value, local_instant};

/// 칸의 글을 `kind` 열의 값으로 읽는다. 빈 칸과 NULL은 부르기 전에 가른다.
///
/// - 참·거짓: `1`/`0`, `yes`/`no`, `y`/`n`, `on`/`off`도 받는다.
/// - 정수: `3.0`처럼 소수가 0뿐인 것도 받는다. 빈 칸이 섞인 정수 열을 이렇게 쓰는 프로그램이 있다. 참·거짓 타입이 없는 DB
///   (`MySQL`의 `BOOL`은 `TINYINT(1)`이다)에서는 `true`/`false`를 1과 0으로 읽는다.
/// - 날짜: `2026/1/5`, `2026.01.05`, `2026. 1. 5.`, `20260105`, 뒤에 자정이 붙은 것.
/// - 시각: 초가 없어도 되고 시는 한 자리도 된다. DB가 담는 자리를 넘는 소수 초는 버린다.
/// - 날짜와 시각: 사이가 `T`여도 되고, 시각이 없으면 자정이다. 시간대가 없는 열에 붙은 `Z`와 오프셋은 떼고 쓴 시각을 그대로
///   넣는다(PostgreSQL과 같다). 시간대가 있는 열에 오프셋이 없으면 `zone`의 시각으로 읽는다.
/// - 바이트: `0x…`도 받는다.
///
/// # Errors
///
/// 그 종류로 읽지 못하면 까닭.
pub fn read_import_value(
    text: &str,
    kind: ColumnKind,
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
) -> Result<Value, EditValueError> {
    let trimmed = text.trim();
    let read = |text: &str| edit_value(text, kind, dialect);
    match kind {
        ColumnKind::Bool => read(loose_bool(trimmed)),
        ColumnKind::Int => read(whole_number(trimmed)).or_else(|error| {
            if let Some(number) = bool_number(trimmed, dialect) {
                return Ok(Value::Int(number));
            }
            // MySQL의 `BIGINT UNSIGNED`는 `i64`보다 크다.
            match trimmed.parse::<u64>() {
                Ok(_) => Ok(Value::Decimal(trimmed.into())),
                Err(_) => Err(error),
            }
        }),
        ColumnKind::Bytes => read(&loose_bytes(trimmed)),
        // PostgreSQL과 DuckDB의 `infinity` 날짜는 종류가 없는 값으로 다룬다.
        ColumnKind::Date | ColumnKind::Timestamp | ColumnKind::TimestampTz
            if matches!(dialect, SqlDialect::Postgres | SqlDialect::DuckDb)
                && is_infinity(trimmed) =>
        {
            Ok(Value::Other(trimmed.into()))
        }
        ColumnKind::Date => read(&loose_date(trimmed).unwrap_or(Cow::Borrowed(trimmed))),
        ColumnKind::Time => match loose_time(trimmed, dialect) {
            Some(time) => read(&time),
            None => read(trimmed),
        },
        ColumnKind::Timestamp => match split_moment(trimmed, dialect) {
            Some(moment) => read(&format!("{} {}", moment.date, moment.time)),
            None => read(trimmed),
        },
        ColumnKind::TimestampTz => match split_moment(trimmed, dialect) {
            Some(Moment {
                date,
                time,
                offset: Some(offset),
            }) => read(&format!("{date} {time}{offset}")),
            Some(Moment { date, time, .. }) => {
                let local = edit_value(&format!("{date} {time}"), ColumnKind::Timestamp, dialect);
                match local {
                    Ok(Value::Timestamp(local)) => local_instant(local.micros(), zone)
                        .map(Value::TimestampTz)
                        .ok_or(EditValueError::TimestampTz),
                    _ => Err(EditValueError::TimestampTz),
                }
            }
            None => read(trimmed),
        },
        _ => read(text),
    }
}

/// 날짜와 시각에 오프셋이나 `Z`가 붙었는지.
pub(super) fn has_offset(text: &str, dialect: SqlDialect) -> bool {
    split_moment(text.trim(), dialect).is_some_and(|moment| moment.offset.is_some())
}

fn is_infinity(text: &str) -> bool {
    text.trim_start_matches(['+', '-'])
        .eq_ignore_ascii_case("infinity")
}

fn loose_bool(text: &str) -> &str {
    let is = |words: [&str; 4]| words.iter().any(|word| text.eq_ignore_ascii_case(word));
    if is(["1", "yes", "y", "on"]) {
        "true"
    } else if is(["0", "no", "n", "off"]) {
        "false"
    } else {
        text
    }
}

/// 참·거짓 타입이 없는 DB에서 `true`와 `false`의 수.
fn bool_number(text: &str, dialect: SqlDialect) -> Option<i64> {
    let no_bool = matches!(dialect, SqlDialect::MySql | SqlDialect::Sqlite);
    if no_bool && text.eq_ignore_ascii_case("true") {
        Some(1)
    } else if no_bool && text.eq_ignore_ascii_case("false") {
        Some(0)
    } else {
        None
    }
}

/// 소수가 0뿐이면 정수 부분.
fn whole_number(text: &str) -> &str {
    match text.split_once('.') {
        Some((whole, zeros)) if !zeros.is_empty() && zeros.bytes().all(|digit| digit == b'0') => {
            whole
        }
        _ => text,
    }
}

fn loose_bytes(text: &str) -> Cow<'_, str> {
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => Cow::Owned(format!("\\x{hex}")),
        None => Cow::Borrowed(text),
    }
}

/// `YYYY-MM-DD`로 고친 날짜. 년이 앞에 있는 꼴만이다. 뒤에 자정이 붙었으면 뗀다. 모르는 꼴이면 `None`이다.
fn loose_date(text: &str) -> Option<Cow<'_, str>> {
    if let Some((date, time)) = text.split_once(['T', ' '])
        && !time.is_empty()
        && time.bytes().all(|byte| matches!(byte, b'0' | b':' | b'.'))
        && time.contains(':')
    {
        return loose_date(date);
    }
    if text.len() == 8 && text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(Cow::Owned(format!(
            "{}-{}-{}",
            &text[..4],
            &text[4..6],
            &text[6..]
        )));
    }
    let separator = text.chars().find(|ch| !ch.is_ascii_digit())?;
    if !matches!(separator, '-' | '/' | '.') {
        return None;
    }
    let body = match separator {
        // 한국어 엑셀의 `2026. 1. 5.`
        '.' => text.strip_suffix('.').unwrap_or(text),
        _ => text,
    };
    let mut parts = body.split(separator).map(str::trim);
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    let digits = |part: &str, len: std::ops::RangeInclusive<usize>| {
        len.contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
    };
    if parts.next().is_some()
        || !digits(year, 4..=6)
        || !digits(month, 1..=2)
        || !digits(day, 1..=2)
    {
        return None;
    }
    Some(Cow::Owned(format!("{year}-{month:0>2}-{day:0>2}")))
}

/// `HH:MM:SS[.소수]`로 고친 시각. 모르는 꼴이면 `None`이다.
fn loose_time(text: &str, dialect: SqlDialect) -> Option<String> {
    let max_digits = if dialect == SqlDialect::SqlServer {
        7
    } else {
        6
    };
    let (clock, fraction) = match text.split_once('.') {
        Some((clock, fraction)) => (clock, Some(fraction)),
        None => (text, None),
    };
    let parts: Vec<&str> = clock.split(':').collect();
    let (hour, minute, second) = match parts.as_slice() {
        [hour, minute] if fraction.is_none() => (*hour, *minute, "00"),
        [hour, minute, second] => (*hour, *minute, *second),
        _ => return None,
    };
    let mut out = format!("{hour:0>2}:{minute}:{second}");
    if let Some(fraction) = fraction {
        if fraction.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        out.push('.');
        out.push_str(&fraction[..fraction.len().min(max_digits)]);
    }
    Some(out)
}

/// 날짜와 시각을 나눈 것. 셀 편집이 읽는 꼴로 고쳐져 있다.
struct Moment {
    date: String,
    time: String,
    /// `+09`, `+09:30` 꼴. 쓰지 않았으면 없다.
    offset: Option<String>,
}

fn split_moment(text: &str, dialect: SqlDialect) -> Option<Moment> {
    // `2026. 1. 5. 9:30`의 날짜에는 빈칸이 있다. 시각은 `:`가 처음 나오는 토막이다.
    let (date, rest) = match text.find(':') {
        Some(colon) => {
            let cut = text[..colon].rfind(['T', ' '])?;
            (text[..cut].trim_end(), &text[cut + 1..])
        }
        None => (text, "00:00:00"),
    };
    let date = loose_date(date)?.into_owned();
    let (time, offset) = split_offset(rest);
    Some(Moment {
        date,
        time: loose_time(time.trim_end(), dialect)?,
        offset,
    })
}

/// 시각 뒤의 오프셋을 떼어 `+HH[:MM[:SS]]` 꼴로 고친다. `Z`와 `UTC`는 `+00`, `+0930`은 `+09:30`이다.
fn split_offset(text: &str) -> (&str, Option<String>) {
    for utc in ["Z", "z", " UTC", " GMT"] {
        if let Some(time) = text.strip_suffix(utc) {
            return (time, Some("+00".to_owned()));
        }
    }
    let Some(at) = text.rfind(['+', '-']) else {
        return (text, None);
    };
    let (time, offset) = text.split_at(at);
    let (sign, digits) = offset.split_at(1);
    let offset = match digits.len() {
        1 => format!("{sign}0{digits}"),
        4 if digits.bytes().all(|byte| byte.is_ascii_digit()) => {
            format!("{sign}{}:{}", &digits[..2], &digits[2..])
        }
        _ => offset.to_owned(),
    };
    // 읽을 수 없는 오프셋은 셀 편집의 읽기가 거절한다.
    (time, Some(offset))
}

#[cfg(test)]
mod tests {
    use super::read_import_value;
    use crate::edit::EditValueError;
    use crate::result::ColumnKind::{
        self, Bool, Bytes, Date, Int, Text, Time, Timestamp, TimestampTz,
    };
    use crate::sql_check::SqlDialect::{self, MySql, Postgres, SqlServer};
    use crate::value::{FixedOffset, Value};

    const SEOUL: FixedOffset = FixedOffset::from_seconds(9 * 3600);

    /// 읽은 값의 글. 읽지 못하면 까닭의 이름.
    fn read_as(text: &str, kind: ColumnKind, dialect: SqlDialect) -> String {
        match read_import_value(text, kind, dialect, &SEOUL) {
            Ok(value) => {
                let mut out = String::new();
                value.write_plain(&mut out, &SEOUL);
                out
            }
            Err(error) => format!("{error:?}"),
        }
    }

    #[track_caller]
    fn check(kind: ColumnKind, cases: &[(&str, &str)]) {
        for (text, expected) in cases {
            assert_eq!(read_as(text, kind, Postgres), *expected, "{text}");
        }
    }

    #[test]
    fn booleans_and_numbers_take_other_spellings() {
        check(
            Bool,
            &[
                ("1", "true"),
                ("No", "false"),
                ("TRUE", "true"),
                (" y ", "true"),
                ("2", "Bool"),
            ],
        );
        check(
            Int,
            &[
                ("3.0", "3"),
                ("-12.00", "-12"),
                (" 7 ", "7"),
                ("3.5", "Int"),
                ("1,234", "Int"),
                ("18446744073709551615", "18446744073709551615"),
                ("18446744073709551616", "Int"),
            ],
        );
    }

    /// `MySQL`의 `BOOL`은 정수라, 다른 DB에서 내보낸 `true`를 받지 않으면 넣을 수 없다.
    #[test]
    fn booleans_are_numbers_where_there_is_no_bool() {
        for (text, number) in [("true", "1"), ("FALSE", "0"), ("yes", "Int")] {
            assert_eq!(read_as(text, Int, MySql), number);
        }
        assert_eq!(read_as("true", Int, Postgres), "Int");
    }

    #[test]
    fn dates_start_with_the_year() {
        check(
            Date,
            &[
                ("2026-01-05", "2026-01-05"),
                ("2026/1/5", "2026-01-05"),
                ("2026.01.05", "2026-01-05"),
                ("2026. 1. 5.", "2026-01-05"),
                ("20260105", "2026-01-05"),
                ("2026-01-05 00:00:00", "2026-01-05"),
                ("2026-01-05T00:00:00.000", "2026-01-05"),
                ("2026-01-05 09:30:00", "Date"),
                ("01/05/2026", "Date"),
                ("2026-02-30", "Date"),
                ("infinity", "infinity"),
            ],
        );
        assert_eq!(read_as("infinity", Date, MySql), "Date");
    }

    #[test]
    fn times_may_leave_out_seconds() {
        check(
            Time,
            &[
                ("9:30", "09:30:00"),
                ("09:30:15.5", "09:30:15.5"),
                ("09:30:15.123456789", "09:30:15.123456"),
                ("9시", "Time"),
            ],
        );
        assert_eq!(
            read_as("09:30:15.123456789", Time, SqlServer),
            "09:30:15.1234567"
        );
    }

    #[test]
    fn moments_take_iso_forms() {
        check(
            Timestamp,
            &[
                ("2026-01-05T09:30:00", "2026-01-05 09:30:00"),
                ("2026/1/5 9:30", "2026-01-05 09:30:00"),
                ("2026. 1. 5. 9:30", "2026-01-05 09:30:00"),
                ("2026-01-05", "2026-01-05 00:00:00"),
                // 시간대가 없는 열에는 쓴 시각이 그대로 들어간다.
                ("2026-01-05T09:30:00.250Z", "2026-01-05 09:30:00.25"),
                ("2026-01-05 09:30:00+02:00", "2026-01-05 09:30:00"),
                ("05/01/2026 09:30", "Timestamp"),
            ],
        );
        check(
            TimestampTz,
            &[
                ("2026-01-05T00:30:00Z", "2026-01-05 09:30:00+09"),
                ("2026-01-05 00:30:00 UTC", "2026-01-05 09:30:00+09"),
                ("2026-01-05T09:30:00+0900", "2026-01-05 09:30:00+09"),
                ("2026-01-05 09:30:00+09:00", "2026-01-05 09:30:00+09"),
                ("2026-01-05 03:30:00-3", "2026-01-05 15:30:00+09"),
                // 오프셋이 없으면 PC의 시간대다.
                ("2026-01-05 09:30", "2026-01-05 09:30:00+09"),
                ("2026-01-05", "2026-01-05 00:00:00+09"),
                ("2026-01-05 09:30+xx", "TimestampTz"),
            ],
        );
    }

    #[test]
    fn other_kinds_are_read_like_cell_edits() {
        assert_eq!(read_as(" a ", Text, Postgres), " a ");
        assert_eq!(
            read_import_value("0xCAFE", Bytes, SqlServer, &SEOUL),
            Ok(Value::Bytes([0xca, 0xfe].into()))
        );
        assert_eq!(
            read_import_value("\\xZZ", Bytes, Postgres, &SEOUL),
            Err(EditValueError::Bytes)
        );
    }
}
