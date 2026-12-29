//! 다른 DB에서 읽은 값을 받는 열의 값으로 바꾼다(#170).
//!
//! 값이 조용히 달라지지 않게 한다. 그대로 담을 수 없는 값은 바꾸지 않고 까닭을 준다. 소수 자리와 소수 초만 서버의 규칙(반올림)에
//! 맡긴다. 두 열의 종류만 보고 알 수 있는 것은 [`kind_fit`]이 옮기기 전에 알린다.

use std::borrow::Cow;

use thiserror::Error;

use super::value::{has_offset, read_import_value};
use crate::edit::{EditValueError, edit_kind};
use crate::result::ColumnKind;
use crate::sql_check::SqlDialect;
use crate::tr;
use crate::value::{UtcOffsetSource, Value};

/// `MySQL`의 `TIMESTAMP`가 담는 시점(마이크로초). `1970-01-01 00:00:01`부터 `2038-01-19 03:14:07.999999`까지다. 벗어난 시점은
/// 서버의 `FROM_UNIXTIME`이 NULL로 바꿀 수 있어 보내지 않는다.
const MYSQL_INSTANTS: std::ops::Range<i64> = 1_000_000..(1 << 31) * 1_000_000;

/// 배정밀도 실수가 늘 정확히 담는 정수의 자릿수.
const EXACT_DIGITS: usize = 15;

/// 두 열의 종류로 본, 옮기는 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyFit {
    /// 그대로 넣는다.
    Same,
    /// 값마다 바꿔 넣는다. 바꿀 수 없는 값을 만나면 멈춘다.
    Converted,
    /// 옮길 수 없다.
    Blocked(CopyBlock),
}

/// 옮길 수 없는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyBlock {
    /// 두 종류 사이에 바꾸는 규칙이 없다.
    Kinds,
    /// 앱이 값을 읽지 못하는 타입이다. 값 대신 타입 이름만 받는다.
    Unreadable,
    /// [`Self::Unreadable`]과 같지만 쿼리에서 글자로 바꾸면(`::text`) 옮길 수 있다.
    NeedsText,
}

/// 값을 받는 열의 값으로 바꾸지 못한 까닭.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CopyValueError {
    /// 글을 그 종류로 읽지 못했다.
    #[error(transparent)]
    Read(EditValueError),
    /// 두 종류 사이에 바꾸는 규칙이 없다.
    #[error("{}", tr!(
        "이 열의 형식으로 바꿀 수 없는 값입니다",
        "This value cannot be converted to the type of the column"
    ))]
    Kind,
    /// 실수 열이 정확히 담지 못하는 큰 수다.
    #[error("{}", tr!(
        "실수 열에는 정수 부분이 15자리를 넘는 수를 정확히 담을 수 없습니다",
        "A floating-point column cannot hold numbers with more than 15 integer digits exactly"
    ))]
    Precision,
    /// `MySQL`의 `TIMESTAMP`가 담지 못하는 시점이다.
    #[error("{}", tr!(
        "MySQL의 TIMESTAMP에는 1970년부터 2038년 1월까지의 시각만 담을 수 있습니다",
        "A MySQL TIMESTAMP holds only times from 1970 to January 2038"
    ))]
    Range,
    /// 받는 DB에 없는 값이다(SQLite의 `NaN`).
    #[error("{}", tr!(
        "받는 데이터베이스에 없는 값입니다",
        "The target database has no such value"
    ))]
    Unsupported,
}

/// `from` 열의 값을 `to` 열에 옮기는 방법. 값마다의 규칙은 [`copy_value`]와 같다.
#[must_use]
pub fn kind_fit(from: ColumnKind, to: ColumnKind) -> CopyFit {
    use ColumnKind::{
        Bool, Bytes, Date, Decimal, Float, Int, Interval, Json, Other, Text, Time, Timestamp,
        TimestampTz,
    };
    match (from, to) {
        (from, to) if from == to => CopyFit::Same,
        (Bytes, _) | (_, Bytes) => CopyFit::Blocked(CopyBlock::Kinds),
        (_, Text | Other)
        | (Text | Json | Other, _)
        | (Int | Float | Decimal, Int | Float | Decimal)
        | (Bool, Int)
        | (Int, Bool)
        | (Bool | Int | Float | Decimal, Json)
        | (Date | Timestamp | TimestampTz, Date | Timestamp | TimestampTz)
        | (Time, Interval) => CopyFit::Converted,
        _ => CopyFit::Blocked(CopyBlock::Kinds),
    }
}

/// `value`를 `dialect` DB의 `kind` 열에 넣을 값으로 바꾼다. 바꿀 것이 없으면 빌린 채 준다. 시간대가 있는 시각과 없는 시각은
/// `zone`의 시각(화면에 보이는 시각)으로 잇는다.
///
/// `MySQL`의 `TIMESTAMP` 열은 `kind`가 `TimestampTz`다. 시점은 시점으로 넣고, 시간대를 모르는 시각은 쓴 그대로 넣어 세션의
/// 시간대로 읽게 한다.
///
/// # Errors
///
/// 그 열에 그대로 담을 수 없으면 까닭.
pub fn copy_value<'v>(
    value: &'v Value,
    kind: ColumnKind,
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
) -> Result<Cow<'v, Value>, CopyValueError> {
    let value = converted(value, kind, dialect, zone)?;
    match &*value {
        Value::TimestampTz(at)
            if dialect == SqlDialect::MySql && !MYSQL_INSTANTS.contains(&at.micros()) =>
        {
            Err(CopyValueError::Range)
        }
        _ => Ok(value),
    }
}

fn converted<'v>(
    value: &'v Value,
    kind: ColumnKind,
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
) -> Result<Cow<'v, Value>, CopyValueError> {
    let kind = match (value, kind) {
        (Value::Date(_) | Value::Timestamp(_), ColumnKind::TimestampTz)
            if dialect == SqlDialect::MySql =>
        {
            ColumnKind::Timestamp
        }
        (Value::Text(text) | Value::Json(text) | Value::Other(text), ColumnKind::TimestampTz)
            if dialect == SqlDialect::MySql && !has_offset(text, dialect) =>
        {
            ColumnKind::Timestamp
        }
        _ => kind,
    };
    let read = |text: &str| {
        read_import_value(text, kind, dialect, zone)
            .map(Cow::Owned)
            .map_err(CopyValueError::Read)
    };
    if goes_as_is(value, kind, dialect) {
        return Ok(Cow::Borrowed(value));
    }
    match (value, kind) {
        (Value::Bytes(_), _) | (_, ColumnKind::Bytes) => Err(CopyValueError::Kind),
        (Value::Float(number), _) if number.is_nan() && dialect == SqlDialect::Sqlite => {
            Err(CopyValueError::Unsupported)
        }
        (Value::Decimal(text), ColumnKind::Float) if whole_digits(text) > EXACT_DIGITS => {
            Err(CopyValueError::Precision)
        }
        (Value::Text(text) | Value::Json(text) | Value::Other(text), _)
        | (Value::Decimal(text), ColumnKind::Int | ColumnKind::Float) => read(text),
        (Value::Bool(flag), ColumnKind::Int) => Ok(Cow::Owned(Value::Int(i64::from(*flag)))),
        (Value::Int(0 | 1), ColumnKind::Bool) => {
            Ok(Cow::Owned(Value::Bool(matches!(value, Value::Int(1)))))
        }
        (Value::Int(_), ColumnKind::Bool) => Err(CopyValueError::Read(EditValueError::Bool)),
        (Value::Int(_), ColumnKind::Float) => Err(CopyValueError::Precision),
        (Value::Float(number), ColumnKind::Int) => read(&format!("{number:.1}"))
            .ok()
            .filter(|_| number.fract() == 0.0)
            .ok_or(CopyValueError::Read(EditValueError::Int)),
        _ => copy_other(value, kind, dialect, zone),
    }
}

/// 바꾸지 않고 넣는 값인지. 글로 넣는 종류에는 글을 그대로 넣는다.
fn goes_as_is(value: &Value, kind: ColumnKind, dialect: SqlDialect) -> bool {
    match (value, kind) {
        (Value::Null, _)
        | (Value::Bytes(_), ColumnKind::Bytes)
        | (Value::Int(_), ColumnKind::Decimal)
        | (
            Value::Text(_) | Value::Json(_) | Value::Other(_),
            ColumnKind::Text
            | ColumnKind::Json
            | ColumnKind::Other
            | ColumnKind::Interval
            | ColumnKind::Inet
            | ColumnKind::Array
            | ColumnKind::Range
            | ColumnKind::Multirange
            | ColumnKind::Composite,
        ) => true,
        (Value::Int(number), ColumnKind::Float) => is_exact_in_double(*number),
        (Value::Float(number), ColumnKind::Decimal) => {
            !number.is_nan() || dialect != SqlDialect::Sqlite
        }
        // `String`은 바이트를 담는다. 다른 DB의 글자 열은 담지 못한다.
        (Value::Bytes(_), ColumnKind::Text) => dialect == SqlDialect::ClickHouse,
        // SQLite의 `TRUE`는 1이다. 숫자 친화도인 `BOOLEAN` 열은 종류를 알 수 없어 글자 열로 온다.
        (Value::Bool(_), _) => dialect == SqlDialect::Sqlite && kind != ColumnKind::Bytes,
        _ => false,
    }
}

/// 숫자와 글이 아닌 값.
fn copy_other<'v>(
    value: &'v Value,
    kind: ColumnKind,
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
) -> Result<Cow<'v, Value>, CopyValueError> {
    if edit_kind(value, kind) == kind {
        return Ok(Cow::Borrowed(value));
    }
    let shown = || {
        let mut text = String::new();
        value.write_plain(&mut text, zone);
        text
    };
    match (value, kind) {
        // 값마다 오프셋이 다르면(SQL Server) 그대로 떼었을 때 시각의 앞뒤가 바뀐다. 모두 `zone`의 시각으로 맞춘다.
        (Value::TimestampTz(at), ColumnKind::Date | ColumnKind::Timestamp)
            if at.offset_minutes().is_some() =>
        {
            let at = Value::TimestampTz(at.without_offset());
            copy_other(&at, kind, dialect, zone).map(|value| Cow::Owned(value.into_owned()))
        }
        (_, ColumnKind::Text | ColumnKind::Other)
        | (
            Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Decimal(_),
            ColumnKind::Json,
        )
        | (Value::Time(_), ColumnKind::Interval) => {
            Ok(Cow::Owned(Value::Text(shown().into_boxed_str())))
        }
        (
            Value::Date(_) | Value::Timestamp(_) | Value::TimestampTz(_),
            ColumnKind::Date | ColumnKind::Timestamp | ColumnKind::TimestampTz,
        ) => read_import_value(&shown(), kind, dialect, zone)
            .map(Cow::Owned)
            .map_err(CopyValueError::Read),
        _ => Err(CopyValueError::Kind),
    }
}

/// 배정밀도 실수가 정확히 담는 정수인지.
fn is_exact_in_double(number: i64) -> bool {
    let magnitude = number.unsigned_abs();
    magnitude == 0 || (magnitude >> magnitude.trailing_zeros()) < 1 << 53
}

/// 십진수 글에서 정수 부분의 자릿수. 앞의 0은 세지 않는다.
fn whole_digits(text: &str) -> usize {
    text.trim_start_matches(['+', '-'])
        .trim_start_matches('0')
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count()
}

#[cfg(test)]
mod tests {
    use super::{CopyBlock, CopyFit, CopyValueError, copy_value, kind_fit};
    use crate::edit::{EditValueError, edit_value};
    use crate::result::ColumnKind::{self, *};
    use crate::sql_check::SqlDialect;
    use crate::value::{FixedOffset, Value};

    const KST: FixedOffset = FixedOffset::from_seconds(9 * 3600);

    fn value(text: &str, kind: ColumnKind) -> Value {
        edit_value(text, kind, SqlDialect::Postgres).unwrap()
    }

    /// 바꾼 값의 종류와 글, 또는 까닭.
    fn copied(
        value: &Value,
        kind: ColumnKind,
        dialect: SqlDialect,
    ) -> Result<String, CopyValueError> {
        copy_value(value, kind, dialect, &KST).map(|value| {
            let mut text = String::new();
            value.write_plain(&mut text, &KST);
            text
        })
    }

    #[test]
    fn values_that_mean_the_same_are_converted() {
        for (from, text, to, expected) in [
            (Bool, "true", Int, "1"),
            (Bool, "false", Text, "false"),
            (Int, "1", Bool, "true"),
            (Int, "9007199254740992", Float, "9007199254740992"),
            (Float, "3", Int, "3"),
            (Float, "1e15", Int, "1000000000000000"),
            (Decimal, "3.00", Int, "3"),
            (Decimal, "0.10", Text, "0.10"),
            (Decimal, "123456789012345.67", Float, "123456789012345.67"),
            (Text, " 2026/1/5 ", Date, "2026-01-05"),
            (Text, "yes", Bool, "true"),
            (Date, "2026-01-05", Timestamp, "2026-01-05 00:00:00"),
            (Date, "2026-01-05", TimestampTz, "2026-01-05 00:00:00+09"),
            (Timestamp, "2026-01-05 00:00:00", Date, "2026-01-05"),
            (
                Timestamp,
                "2026-01-05 09:30:00.5",
                TimestampTz,
                "2026-01-05 09:30:00.5+09",
            ),
            (
                TimestampTz,
                "2026-01-05 00:30:00+00",
                Timestamp,
                "2026-01-05 09:30:00",
            ),
            (
                TimestampTz,
                "2026-01-05 00:30:00+00",
                Text,
                "2026-01-05 09:30:00+09",
            ),
            (Time, "09:30:00", Interval, "09:30:00"),
            (Int, "5", Json, "5"),
        ] {
            assert_eq!(
                copied(&value(text, from), to, SqlDialect::Postgres).as_deref(),
                Ok(expected),
                "{from:?} {text} → {to:?}"
            );
        }
    }

    /// 담을 수 없는 값은 잘리거나 반올림되지 않고 까닭이 된다.
    #[test]
    fn values_that_would_change_are_refused() {
        for (from, text, to, error) in [
            (Int, "2", Bool, CopyValueError::Read(EditValueError::Bool)),
            (Int, "9007199254740993", Float, CopyValueError::Precision),
            (
                Decimal,
                "1234567890123456.5",
                Float,
                CopyValueError::Precision,
            ),
            (Float, "3.5", Int, CopyValueError::Read(EditValueError::Int)),
            (
                Float,
                "1e30",
                Int,
                CopyValueError::Read(EditValueError::Int),
            ),
            (Float, "NaN", Int, CopyValueError::Read(EditValueError::Int)),
            (
                Decimal,
                "3.5",
                Int,
                CopyValueError::Read(EditValueError::Int),
            ),
            (Text, "", Int, CopyValueError::Read(EditValueError::Empty)),
            (
                Timestamp,
                "2026-01-05 09:30:00",
                Date,
                CopyValueError::Read(EditValueError::Date),
            ),
            (Timestamp, "2026-01-05 09:30:00", Time, CopyValueError::Kind),
            (Bytes, "\\x00ff", Text, CopyValueError::Kind),
            (Text, "a", Bytes, CopyValueError::Kind),
        ] {
            assert_eq!(
                copied(&value(text, from), to, SqlDialect::Postgres),
                Err(error),
                "{from:?} {text} → {to:?}"
            );
        }
        assert_eq!(
            copied(&Value::Float(f64::NAN), Float, SqlDialect::Sqlite),
            Err(CopyValueError::Unsupported)
        );
    }

    /// 종류만 보고 옮길 수 없다고 한 짝은 값도 옮기지 못하고, 옮길 수 있다고 한 짝은 종류를 까닭으로 멈추지 않는다.
    #[test]
    fn fit_agrees_with_values() {
        let samples = [
            (Bool, "true"),
            (Int, "1"),
            (Float, "1"),
            (Decimal, "1"),
            (Text, "1"),
            (Json, "1"),
            (Bytes, "\\x01"),
            (Uuid, "00000000-0000-0000-0000-000000000001"),
            (Date, "2026-01-05"),
            (Time, "09:30:00"),
            (Timestamp, "2026-01-05 00:00:00"),
            (TimestampTz, "2026-01-05 00:00:00+09"),
            (TimeTz, "09:30:00+09"),
        ];
        let targets = samples.map(|(kind, _)| kind).into_iter();
        for to in targets.chain([Interval, Inet, Array, Range, Multirange, Composite, Other]) {
            for (from, text) in samples {
                let value = value(text, from);
                let refused = copied(&value, to, SqlDialect::Postgres) == Err(CopyValueError::Kind);
                let blocked = kind_fit(from, to) == CopyFit::Blocked(CopyBlock::Kinds);
                assert_eq!(refused, blocked, "{from:?} → {to:?}");
            }
        }
    }

    /// SQL Server의 `datetimeoffset`은 값마다 오프셋이 있다. 시간대가 없는 열에는 모두 같은 시간대의 시각으로 넣고, 글자로는 보이는
    /// 그대로 넣는다.
    #[test]
    fn own_offsets_meet_in_one_zone() {
        let at = |text| edit_value(text, TimestampTz, SqlDialect::SqlServer).unwrap();
        let (utc, own) = (at("2026-01-05 00:30:00+00"), at("2026-01-05 08:30:00+08"));
        for (value, shown) in [
            (utc, "2026-01-05 00:30:00+00"),
            (own, "2026-01-05 08:30:00+08"),
        ] {
            let copied = |kind| copied(&value, kind, SqlDialect::Postgres);
            assert_eq!(copied(Timestamp).as_deref(), Ok("2026-01-05 09:30:00"));
            assert_eq!(copied(Text).as_deref(), Ok(shown));
            assert_eq!(copied(TimestampTz).as_deref(), Ok(shown));
        }
    }

    /// `MySQL`의 `TIMESTAMP`에는 시간대를 아는 시각만 시점으로 들어간다.
    #[test]
    fn mysql_reads_times_without_a_zone_in_its_session() {
        for (from, text, expected) in [
            (Text, "2026-01-05T00:30:00Z", "2026-01-05 09:30:00+09"),
            (Text, "2026-01-05 00:30:00", "2026-01-05 00:30:00"),
            (Timestamp, "2026-01-05 00:30:00", "2026-01-05 00:30:00"),
            (Date, "2026-01-05", "2026-01-05 00:00:00"),
        ] {
            assert_eq!(
                copied(&value(text, from), TimestampTz, SqlDialect::MySql).as_deref(),
                Ok(expected),
                "{from:?} {text}"
            );
        }
    }

    #[test]
    fn mysql_instants_have_a_range() {
        let copied = |text| copied(&value(text, TimestampTz), TimestampTz, SqlDialect::MySql);
        for text in ["1970-01-01 00:00:01+00", "2038-01-19 03:14:07.999999+00"] {
            assert_eq!(copied(text).map(|_| ()), Ok(()), "{text}");
        }
        for text in ["1970-01-01 00:00:00+00", "2038-01-19 03:14:08+00"] {
            assert_eq!(copied(text), Err(CopyValueError::Range), "{text}");
        }
    }

    #[test]
    fn null_goes_anywhere() {
        for kind in [Bytes, Int, Text, Array] {
            assert_eq!(
                copy_value(&Value::Null, kind, SqlDialect::MySql, &KST)
                    .unwrap()
                    .as_ref(),
                &Value::Null
            );
        }
    }
}
