//! 텍스트 프로토콜 값을 `Value`로 바꾼다. I/O가 없는 순수 함수다.
//!
//! 서버는 값을 문자열로 보낸다. 열 정의의 타입·플래그·문자셋으로 `Value` 변형을 정한다. 값은 타입대로 넣고
//! 표시는 core 규칙을 따르므로 mysql CLI와 다르게 보이는 값이 있다(소수 초 끝의 0, `ZEROFILL`, `YEAR 0000`,
//! 지수 표기). 0이 든 날짜와 하루를 넘는 `TIME`은 서버 문자열 그대로 `Other`다.

use dadb_core::{ColumnKind, Date, Time, Timestamp, Value, tr};
use mysql_common::constants::{ColumnFlags, ColumnType};

use crate::columns::ColumnDef;

/// 문자셋 `binary`. 이 문자셋의 문자열 열은 바이트열이다.
const BINARY_CHARSET: u16 = 63;

const MICROS_PER_SECOND: i64 = 1_000_000;

/// 값을 해석하지 못한 까닭.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct DecodeError(&'static str);

fn is_binary(column: &ColumnDef) -> bool {
    column.charset == BINARY_CHARSET
}

/// 열의 값이 주로 오는 `Value` 변형.
pub(crate) fn column_kind(column: &ColumnDef) -> ColumnKind {
    use ColumnType as T;
    match column.column_type {
        T::MYSQL_TYPE_TINY
        | T::MYSQL_TYPE_SHORT
        | T::MYSQL_TYPE_INT24
        | T::MYSQL_TYPE_LONG
        | T::MYSQL_TYPE_LONGLONG
        | T::MYSQL_TYPE_YEAR => ColumnKind::Int,
        T::MYSQL_TYPE_DECIMAL | T::MYSQL_TYPE_NEWDECIMAL => ColumnKind::Decimal,
        T::MYSQL_TYPE_FLOAT | T::MYSQL_TYPE_DOUBLE => ColumnKind::Float,
        T::MYSQL_TYPE_DATE | T::MYSQL_TYPE_NEWDATE => ColumnKind::Date,
        T::MYSQL_TYPE_DATETIME
        | T::MYSQL_TYPE_DATETIME2
        | T::MYSQL_TYPE_TIMESTAMP
        | T::MYSQL_TYPE_TIMESTAMP2 => ColumnKind::Timestamp,
        T::MYSQL_TYPE_TIME | T::MYSQL_TYPE_TIME2 => ColumnKind::Time,
        T::MYSQL_TYPE_JSON => ColumnKind::Json,
        T::MYSQL_TYPE_BIT => ColumnKind::Bytes,
        T::MYSQL_TYPE_VARCHAR
        | T::MYSQL_TYPE_VAR_STRING
        | T::MYSQL_TYPE_STRING
        | T::MYSQL_TYPE_ENUM
        | T::MYSQL_TYPE_SET
        | T::MYSQL_TYPE_TINY_BLOB
        | T::MYSQL_TYPE_MEDIUM_BLOB
        | T::MYSQL_TYPE_LONG_BLOB
        | T::MYSQL_TYPE_BLOB => {
            if is_binary(column) {
                ColumnKind::Bytes
            } else {
                ColumnKind::Text
            }
        }
        T::MYSQL_TYPE_NULL => ColumnKind::Text,
        T::MYSQL_TYPE_GEOMETRY
        | T::MYSQL_TYPE_VECTOR
        | T::MYSQL_TYPE_TYPED_ARRAY
        | T::MYSQL_TYPE_UNKNOWN => ColumnKind::Other,
    }
}

/// 열의 DB 타입 이름. `information_schema.COLUMNS.DATA_TYPE`과 같은 소문자 이름이고, 부호 없는 숫자는
/// ` unsigned`를 붙인다.
pub(crate) fn type_name(column: &ColumnDef) -> Box<str> {
    use ColumnType as T;
    let binary = is_binary(column);
    let flag = |f: ColumnFlags| column.flags.contains(f);
    let (base, numeric) = match column.column_type {
        T::MYSQL_TYPE_TINY => ("tinyint", true),
        T::MYSQL_TYPE_SHORT => ("smallint", true),
        T::MYSQL_TYPE_INT24 => ("mediumint", true),
        T::MYSQL_TYPE_LONG => ("int", true),
        T::MYSQL_TYPE_LONGLONG => ("bigint", true),
        T::MYSQL_TYPE_DECIMAL | T::MYSQL_TYPE_NEWDECIMAL => ("decimal", true),
        T::MYSQL_TYPE_FLOAT => ("float", true),
        T::MYSQL_TYPE_DOUBLE => ("double", true),
        T::MYSQL_TYPE_YEAR => ("year", false),
        T::MYSQL_TYPE_DATE | T::MYSQL_TYPE_NEWDATE => ("date", false),
        T::MYSQL_TYPE_DATETIME | T::MYSQL_TYPE_DATETIME2 => ("datetime", false),
        T::MYSQL_TYPE_TIMESTAMP | T::MYSQL_TYPE_TIMESTAMP2 => ("timestamp", false),
        T::MYSQL_TYPE_TIME | T::MYSQL_TYPE_TIME2 => ("time", false),
        T::MYSQL_TYPE_JSON => ("json", false),
        T::MYSQL_TYPE_BIT => ("bit", false),
        T::MYSQL_TYPE_GEOMETRY => ("geometry", false),
        T::MYSQL_TYPE_VECTOR => ("vector", false),
        T::MYSQL_TYPE_NULL => ("null", false),
        T::MYSQL_TYPE_VARCHAR | T::MYSQL_TYPE_VAR_STRING if binary => ("varbinary", false),
        T::MYSQL_TYPE_VARCHAR | T::MYSQL_TYPE_VAR_STRING => ("varchar", false),
        T::MYSQL_TYPE_ENUM => ("enum", false),
        T::MYSQL_TYPE_SET => ("set", false),
        T::MYSQL_TYPE_STRING if flag(ColumnFlags::ENUM_FLAG) => ("enum", false),
        T::MYSQL_TYPE_STRING if flag(ColumnFlags::SET_FLAG) => ("set", false),
        T::MYSQL_TYPE_STRING if binary => ("binary", false),
        T::MYSQL_TYPE_STRING => ("char", false),
        T::MYSQL_TYPE_TINY_BLOB
        | T::MYSQL_TYPE_MEDIUM_BLOB
        | T::MYSQL_TYPE_LONG_BLOB
        | T::MYSQL_TYPE_BLOB => (if binary { "blob" } else { "text" }, false),
        T::MYSQL_TYPE_TYPED_ARRAY | T::MYSQL_TYPE_UNKNOWN => ("unknown", false),
    };
    if numeric && flag(ColumnFlags::UNSIGNED_FLAG) {
        format!("{base} unsigned").into()
    } else {
        base.into()
    }
}

/// 서버가 보낸 값 하나(NULL이 아닌 것)를 `Value`로 바꾼다.
pub(crate) fn decode_text(column: &ColumnDef, bytes: &[u8]) -> Result<Value, DecodeError> {
    let text = || {
        std::str::from_utf8(bytes)
            .map_err(|_| DecodeError(tr!("UTF-8 문자열이 아닙니다", "Not a UTF-8 string")))
    };
    Ok(match column_kind(column) {
        ColumnKind::Int => integer(column, text()?)?,
        ColumnKind::Decimal => Value::Decimal(text()?.into()),
        ColumnKind::Float => Value::Float(
            text()?
                .parse()
                .map_err(|_| DecodeError(tr!("실수가 아닙니다", "Not a floating-point number")))?,
        ),
        ColumnKind::Date => {
            let text = text()?;
            date(text)?.map_or_else(|| Value::Other(text.into()), Value::Date)
        }
        ColumnKind::Timestamp => {
            let text = text()?;
            datetime(text)?.map_or_else(|| Value::Other(text.into()), Value::Timestamp)
        }
        ColumnKind::Time => {
            let text = text()?;
            time_of_day(text)?.map_or_else(|| Value::Other(text.into()), Value::Time)
        }
        ColumnKind::Json => Value::Json(text()?.into()),
        ColumnKind::Bytes => Value::Bytes(bytes.into()),
        ColumnKind::Text => Value::Text(text()?.into()),
        _ => Value::Other(format!("({})", type_name(column)).into()),
    })
}

/// 정수. `i64`에 들어가지 않는 부호 없는 값은 `Decimal`이다.
fn integer(column: &ColumnDef, text: &str) -> Result<Value, DecodeError> {
    if let Ok(value) = text.parse::<i64>() {
        return Ok(Value::Int(value));
    }
    if column.flags.contains(ColumnFlags::UNSIGNED_FLAG) && text.parse::<u64>().is_ok() {
        return Ok(Value::Decimal(text.into()));
    }
    Err(DecodeError(tr!("정수가 아닙니다", "Not an integer")))
}

/// 숫자만으로 된 조각.
fn digits(part: &str) -> Result<u32, DecodeError> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DecodeError(tr!(
            "날짜·시각 형식이 아닙니다",
            "Not a valid date and time"
        )));
    }
    part.parse().map_err(|_| {
        DecodeError(tr!(
            "날짜·시각 형식이 아닙니다",
            "Not a valid date and time"
        ))
    })
}

/// `YYYY-MM-DD`. 월이나 일이 0이거나 없는 날짜(`ALLOW_INVALID_DATES`)는 `None`(서버 문자열로 둔다).
fn date(text: &str) -> Result<Option<Date>, DecodeError> {
    let mut parts = text.split('-');
    let (Some(year), Some(month), Some(day), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(DecodeError(tr!("날짜 형식이 아닙니다", "Not a valid date")));
    };
    let (year, month, day) = (digits(year)?, digits(month)?, digits(day)?);
    let year = i32::try_from(year)
        .map_err(|_| DecodeError(tr!("연도가 너무 큽니다", "The year is too large")))?;
    Ok(Date::from_ymd(year, month, day))
}

/// `HH:MM:SS[.ffffff]`의 마이크로초. 시는 몇 자리든 받는다. 마이크로초가 `i64`에 담기지 않을 만큼 크면 `None`
/// (서버가 엉뚱하게 큰 시간을 보냄, #75).
fn clock_micros(text: &str) -> Result<Option<i64>, DecodeError> {
    let (clock, fraction) = text.split_once('.').unwrap_or((text, ""));
    let mut parts = clock.split(':');
    let (Some(hours), Some(minutes), Some(seconds), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(DecodeError(tr!("시각 형식이 아닙니다", "Not a valid time")));
    };
    let (hours, minutes, seconds) = (digits(hours)?, digits(minutes)?, digits(seconds)?);
    let micros = if fraction.is_empty() {
        0
    } else if fraction.len() <= 6 {
        digits(fraction)? * 10_u32.pow(6 - u32::try_from(fraction.len()).unwrap_or(6))
    } else {
        return Err(DecodeError(tr!(
            "소수 초가 너무 깁니다",
            "Too many fractional second digits"
        )));
    };
    Ok(i64::from(hours)
        .checked_mul(3600)
        .and_then(|total| total.checked_add(i64::from(minutes) * 60 + i64::from(seconds)))
        .and_then(|total| total.checked_mul(MICROS_PER_SECOND))
        .and_then(|total| total.checked_add(i64::from(micros))))
}

/// `TIME`. 음수이거나 하루(24시) 이상이면 `None`(서버 문자열로 둔다).
fn time_of_day(text: &str) -> Result<Option<Time>, DecodeError> {
    if let Some(negative) = text.strip_prefix('-') {
        clock_micros(negative)?;
        return Ok(None);
    }
    Ok(clock_micros(text)?
        .and_then(Time::from_micros)
        .filter(|time| time.micros() < 24 * 3600 * MICROS_PER_SECOND))
}

/// `YYYY-MM-DD HH:MM:SS[.ffffff]`. 날짜에 0이 있으면 `None`.
fn datetime(text: &str) -> Result<Option<Timestamp>, DecodeError> {
    let (day, clock) = text.split_once(' ').ok_or(DecodeError(tr!(
        "날짜·시각 형식이 아닙니다",
        "Not a valid date and time"
    )))?;
    let Some(day) = date(day)? else {
        clock_micros(clock)?;
        return Ok(None);
    };
    let time = clock_micros(clock)?.and_then(Time::from_micros);
    Ok(time.and_then(|time| Timestamp::new(day, time)))
}

#[cfg(test)]
mod tests {
    use dadb_core::{ColumnKind, Date, FixedOffset, Time, Timestamp, Value};
    use mysql_common::constants::{ColumnFlags as F, ColumnType as T};

    use super::{column_kind, decode_text, type_name};
    use crate::columns::ColumnDef;

    const UTF8MB4: u16 = 255;
    const BINARY: u16 = 63;

    fn def(column_type: T, flags: F, charset: u16) -> ColumnDef {
        ColumnDef {
            name: "c".into(),
            column_type,
            flags,
            charset,
            origin: None,
        }
    }

    fn num(column_type: T) -> ColumnDef {
        def(column_type, F::empty(), BINARY)
    }

    fn text(column_type: T) -> ColumnDef {
        def(column_type, F::empty(), UTF8MB4)
    }

    fn shown(value: &Value) -> String {
        value.display_text(200, &FixedOffset::UTC)
    }

    #[test]
    fn integers() {
        let long = num(T::MYSQL_TYPE_LONGLONG);
        assert_eq!(decode_text(&long, b"-128").unwrap(), Value::Int(-128));
        let unsigned = def(T::MYSQL_TYPE_LONGLONG, F::UNSIGNED_FLAG, BINARY);
        assert_eq!(
            decode_text(&unsigned, b"9223372036854775807").unwrap(),
            Value::Int(i64::MAX)
        );
        assert_eq!(
            decode_text(&unsigned, b"18446744073709551615").unwrap(),
            Value::Decimal("18446744073709551615".into())
        );
        assert_eq!(
            decode_text(&num(T::MYSQL_TYPE_TINY), b"1").unwrap(),
            Value::Int(1)
        );
        assert_eq!(
            decode_text(&num(T::MYSQL_TYPE_YEAR), b"2026").unwrap(),
            Value::Int(2026)
        );
        let zerofill = def(T::MYSQL_TYPE_LONG, F::ZEROFILL_FLAG, BINARY);
        assert_eq!(decode_text(&zerofill, b"00042").unwrap(), Value::Int(42));
        assert!(decode_text(&long, b"abc").is_err());
    }

    #[test]
    fn decimals_and_floats() {
        assert_eq!(
            decode_text(&num(T::MYSQL_TYPE_NEWDECIMAL), b"-12.50").unwrap(),
            Value::Decimal("-12.50".into())
        );
        assert_eq!(
            decode_text(&num(T::MYSQL_TYPE_DOUBLE), b"0.1").unwrap(),
            Value::Float(0.1)
        );
        assert_eq!(
            decode_text(&num(T::MYSQL_TYPE_FLOAT), b"1e20").unwrap(),
            Value::Float(1e20)
        );
        assert!(decode_text(&num(T::MYSQL_TYPE_DOUBLE), b"x").is_err());
    }

    #[test]
    fn strings_bytes_and_json() {
        assert_eq!(
            decode_text(&text(T::MYSQL_TYPE_VAR_STRING), "한글😀".as_bytes()).unwrap(),
            Value::Text("한글😀".into())
        );
        assert_eq!(
            decode_text(&num(T::MYSQL_TYPE_VAR_STRING), &[0, 255]).unwrap(),
            Value::Bytes(vec![0, 255].into())
        );
        assert_eq!(
            decode_text(&num(T::MYSQL_TYPE_BIT), &[5]).unwrap(),
            Value::Bytes(vec![5].into())
        );
        assert_eq!(
            decode_text(
                &def(T::MYSQL_TYPE_JSON, F::empty(), UTF8MB4),
                br#"{"a": 1}"#
            )
            .unwrap(),
            Value::Json(r#"{"a": 1}"#.into())
        );
        let enum_column = def(T::MYSQL_TYPE_STRING, F::ENUM_FLAG, UTF8MB4);
        assert_eq!(
            decode_text(&enum_column, b"small").unwrap(),
            Value::Text("small".into())
        );
        assert!(decode_text(&text(T::MYSQL_TYPE_VAR_STRING), &[0xFF]).is_err());
    }

    #[test]
    fn dates_and_times() {
        let date = Date::from_ymd(2026, 12, 2).unwrap();
        assert_eq!(
            decode_text(&num(T::MYSQL_TYPE_DATE), b"2026-12-02").unwrap(),
            Value::Date(date)
        );
        for zero in ["0000-00-00", "2026-00-10", "2026-12-00"] {
            assert_eq!(
                decode_text(&num(T::MYSQL_TYPE_DATE), zero.as_bytes()).unwrap(),
                Value::Other(zero.into()),
                "{zero}"
            );
        }
        let datetime =
            decode_text(&num(T::MYSQL_TYPE_DATETIME), b"2026-12-02 10:20:30.500000").unwrap();
        let time = Time::from_micros(((10 * 60 + 20) * 60 + 30) * 1_000_000 + 500_000).unwrap();
        assert_eq!(
            datetime,
            Value::Timestamp(Timestamp::new(date, time).unwrap())
        );
        assert_eq!(shown(&datetime), "2026-12-02 10:20:30.5");
        assert_eq!(
            shown(&decode_text(&num(T::MYSQL_TYPE_TIMESTAMP), b"2026-12-02 10:20:30").unwrap()),
            "2026-12-02 10:20:30"
        );
        assert_eq!(
            decode_text(&num(T::MYSQL_TYPE_DATETIME), b"0000-00-00 00:00:00").unwrap(),
            Value::Other("0000-00-00 00:00:00".into())
        );
        assert_eq!(
            shown(&decode_text(&num(T::MYSQL_TYPE_TIME), b"10:20:30").unwrap()),
            "10:20:30"
        );
        // 서버가 엉뚱하게 큰 시간을 보내도 넘치지 않고 서버 글로 둔다(#75).
        for outside in [
            "25:00:00",
            "-01:00:00",
            "838:59:59.000000",
            "4294967295:59:59",
            "-4294967295:00:00",
        ] {
            assert_eq!(
                decode_text(&num(T::MYSQL_TYPE_TIME), outside.as_bytes()).unwrap(),
                Value::Other(outside.into()),
                "{outside}"
            );
        }
        assert!(decode_text(&num(T::MYSQL_TYPE_DATE), b"2026/12/02").is_err());
        // 시각이 i64 마이크로초를 넘으면 오류 대신 서버 글자 그대로 보인다(#75, 27-17).
        assert_eq!(
            decode_text(&num(T::MYSQL_TYPE_DATETIME), b"2026-01-01 4294967295:00:00").unwrap(),
            Value::Other("2026-01-01 4294967295:00:00".into())
        );
    }

    #[test]
    fn spatial_and_unknown_types_show_type_name() {
        assert_eq!(
            decode_text(&num(T::MYSQL_TYPE_GEOMETRY), &[1, 2, 3]).unwrap(),
            Value::Other("(geometry)".into())
        );
        assert_eq!(
            decode_text(&num(T::MYSQL_TYPE_VECTOR), &[1, 2, 3, 4]).unwrap(),
            Value::Other("(vector)".into())
        );
    }

    #[test]
    fn column_kinds() {
        let cases = [
            (num(T::MYSQL_TYPE_LONG), ColumnKind::Int),
            (
                def(T::MYSQL_TYPE_LONGLONG, F::UNSIGNED_FLAG, BINARY),
                ColumnKind::Int,
            ),
            (num(T::MYSQL_TYPE_NEWDECIMAL), ColumnKind::Decimal),
            (num(T::MYSQL_TYPE_DOUBLE), ColumnKind::Float),
            (text(T::MYSQL_TYPE_VAR_STRING), ColumnKind::Text),
            (num(T::MYSQL_TYPE_VAR_STRING), ColumnKind::Bytes),
            (num(T::MYSQL_TYPE_BIT), ColumnKind::Bytes),
            (
                def(T::MYSQL_TYPE_JSON, F::empty(), UTF8MB4),
                ColumnKind::Json,
            ),
            (num(T::MYSQL_TYPE_DATE), ColumnKind::Date),
            (num(T::MYSQL_TYPE_DATETIME), ColumnKind::Timestamp),
            (num(T::MYSQL_TYPE_TIMESTAMP), ColumnKind::Timestamp),
            (num(T::MYSQL_TYPE_TIME), ColumnKind::Time),
            (num(T::MYSQL_TYPE_GEOMETRY), ColumnKind::Other),
            (num(T::MYSQL_TYPE_NULL), ColumnKind::Text),
        ];
        for (column, expected) in cases {
            assert_eq!(column_kind(&column), expected, "{:?}", column.column_type);
        }
    }

    #[test]
    fn type_names() {
        let cases = [
            (
                def(T::MYSQL_TYPE_LONG, F::UNSIGNED_FLAG, BINARY),
                "int unsigned",
            ),
            (num(T::MYSQL_TYPE_LONGLONG), "bigint"),
            (num(T::MYSQL_TYPE_NEWDECIMAL), "decimal"),
            (text(T::MYSQL_TYPE_VAR_STRING), "varchar"),
            (num(T::MYSQL_TYPE_VAR_STRING), "varbinary"),
            (text(T::MYSQL_TYPE_STRING), "char"),
            (def(T::MYSQL_TYPE_STRING, F::ENUM_FLAG, UTF8MB4), "enum"),
            (def(T::MYSQL_TYPE_STRING, F::SET_FLAG, UTF8MB4), "set"),
            (text(T::MYSQL_TYPE_BLOB), "text"),
            (num(T::MYSQL_TYPE_BLOB), "blob"),
            (num(T::MYSQL_TYPE_DATETIME), "datetime"),
            (num(T::MYSQL_TYPE_JSON), "json"),
        ];
        for (column, expected) in cases {
            assert_eq!(&*type_name(&column), expected, "{:?}", column.column_type);
        }
    }
}
