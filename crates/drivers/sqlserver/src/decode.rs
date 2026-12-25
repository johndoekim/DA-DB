//! 값의 바이트를 core의 [`Value`]로 바꾼다.

use dadb_core::{Date, Time, Timestamp, TimestampTz, Value, tr};

use crate::cursor::{Cursor, ReadError, utf16};
use crate::types::{Encoding, Long, Type, bytes as byte_text, fixed_type, scale, wide};

/// 1970-01-01에서 0001-01-01까지의 일 수. `date`와 `datetime2`의 시작이다.
const YEAR_ONE: i32 = -719_162;
/// 1970-01-01에서 1900-01-01까지의 일 수. `datetime`과 `smalldatetime`의 시작이다.
const YEAR_1900: i32 = -25_567;
/// 시각 눈금(100나노초)으로 센 1밀리초와 1분.
const TICKS_PER_MILLI: i64 = 10_000;
const TICKS_PER_MINUTE: i64 = 60_000 * TICKS_PER_MILLI;

/// 값을 읽지 못한 까닭.
pub(crate) type DecodeError = &'static str;

fn wrong_size() -> DecodeError {
    tr!(
        "값의 길이가 타입과 맞지 않습니다",
        "The length of the value does not match its type"
    )
}

fn out_of_range() -> DecodeError {
    tr!(
        "날짜나 시각이 범위를 넘습니다",
        "The date or time is out of range"
    )
}

/// NULL이 아닌 값 하나.
pub(crate) fn value(ty: &Type, bytes: &[u8]) -> Result<Value, DecodeError> {
    Ok(match ty {
        Type::Null => Value::Null,
        Type::Bit(_) => match bytes {
            [bit] => Value::Bool(*bit != 0),
            _ => return Err(wrong_size()),
        },
        Type::Int { .. } => Value::Int(match bytes {
            // `tinyint`만 부호가 없다.
            [byte] => i64::from(*byte),
            _ if bytes.len() == 2 => i16::from_le_bytes(array(bytes)?).into(),
            _ if bytes.len() == 4 => i32::from_le_bytes(array(bytes)?).into(),
            _ => i64::from_le_bytes(array(bytes)?),
        }),
        Type::Float { .. } if bytes.len() == 4 => {
            Value::Float(widen(f32::from_le_bytes(array(bytes)?)))
        }
        Type::Float { .. } => Value::Float(f64::from_le_bytes(array(bytes)?)),
        Type::Money { .. } => {
            let units = if bytes.len() == 4 {
                i32::from_le_bytes(array(bytes)?).into()
            } else {
                // 위 4바이트가 먼저 온다.
                let mut wide = array::<8>(bytes)?;
                wide.rotate_left(4);
                i64::from_le_bytes(wide)
            };
            decimal_text(units < 0, u128::from(units.unsigned_abs()), 4)
        }
        Type::Decimal { scale, .. } => {
            let (&sign, magnitude) = bytes.split_first().ok_or_else(wrong_size)?;
            let mut wide = [0; 16];
            wide.get_mut(..magnitude.len())
                .ok_or_else(wrong_size)?
                .copy_from_slice(magnitude);
            decimal_text(sign == 0, u128::from_le_bytes(wide), *scale)
        }
        Type::DateTime { .. } => Value::Timestamp(old_datetime(bytes)?),
        Type::Date => Value::Date(date(bytes)?),
        Type::Time { scale } => Value::Time(time(bytes, *scale)?),
        Type::DateTime2 { scale } => {
            let (clock, day) = split_tail::<3>(bytes)?;
            Value::Timestamp(timestamp(date(&day)?, time(clock, *scale)?)?)
        }
        Type::DateTimeOffset { scale } => {
            let (rest, offset) = split_tail::<2>(bytes)?;
            let (clock, day) = split_tail::<3>(rest)?;
            // 날짜와 시각은 UTC이고 오프셋이 따로 온다.
            let at = TimestampTz::from_utc(date(&day)?, time(clock, *scale)?)
                .ok_or_else(out_of_range)?;
            Value::TimestampTz(at.with_offset_minutes(i16::from_le_bytes(offset)))
        }
        Type::Guid => {
            // 앞의 세 부분(4, 2, 2바이트)은 리틀 엔디언이다.
            let mut id = array::<16>(bytes)?;
            id[..4].reverse();
            id[4..6].reverse();
            id[6..8].reverse();
            Value::Uuid(id)
        }
        Type::Text { encoding, .. } => Value::Text(match encoding {
            Encoding::Utf16 => utf16(bytes),
            Encoding::Bytes(charset) => charset.decode(bytes).into(),
        }),
        Type::Xml => Value::Text(utf16(bytes)),
        Type::Binary { .. } | Type::Udt { .. } => Value::Bytes(bytes.into()),
        Type::Variant => variant(bytes)?,
    })
}

/// `sql_variant`: 안의 타입, 타입 정보의 길이, 타입 정보, 값.
fn variant(bytes: &[u8]) -> Result<Value, DecodeError> {
    let mut cursor = Cursor::new(bytes);
    let mut read = || -> Result<(Type, &[u8]), ReadError> {
        let token = cursor.u8()?;
        let info_len = usize::from(cursor.u8()?);
        let mut info = Cursor::new(cursor.take(info_len)?);
        let text = |name, info: &mut Cursor<'_>, encoding: fn([u8; 5]) -> Encoding| {
            Ok(Type::Text {
                name,
                long: Long::Short,
                encoding: encoding(info.array()?),
            })
        };
        let ty = match token {
            0x24 => Type::Guid,
            0x28 => Type::Date,
            0x29 => Type::Time {
                scale: scale(&mut info)?,
            },
            0x2A => Type::DateTime2 {
                scale: scale(&mut info)?,
            },
            0x2B => Type::DateTimeOffset {
                scale: scale(&mut info)?,
            },
            0x6A | 0x6C => Type::Decimal {
                name: "decimal",
                precision: info.u8()?,
                scale: info.u8()?,
            },
            0xA5 | 0xAD => Type::Binary {
                name: "varbinary",
                long: Long::Short,
            },
            0xA7 | 0xAF => text("varchar", &mut info, byte_text)?,
            0xE7 | 0xEF => text("nvarchar", &mut info, wide)?,
            other => fixed_type(other)
                .ok_or(ReadError::Invalid(tr!("모르는 타입입니다", "Unknown type")))?,
        };
        let left = cursor.left();
        Ok((ty, cursor.take(left)?))
    };
    let (ty, body) = read().map_err(|_| {
        tr!(
            "sql_variant의 타입을 읽지 못했습니다",
            "Could not read the type of a sql_variant value"
        )
    })?;
    value(&ty, body)
}

/// `f32`를 가장 짧은 십진 표기 그대로 `f64`로 넓힌다. 그냥 넓히면 `0.1`이 `0.10000000149011612`로 보인다.
fn widen(value: f32) -> f64 {
    value.to_string().parse().unwrap_or_else(|_| value.into())
}

/// 소수점 아래 `scale`자리인 수.
fn decimal_text(negative: bool, magnitude: u128, scale: u8) -> Value {
    let scale = usize::from(scale);
    let digits = format!("{magnitude:0width$}", width = scale + 1);
    let (whole, fraction) = digits.split_at(digits.len() - scale);
    let sign = if negative { "-" } else { "" };
    let point = if scale == 0 { "" } else { "." };
    Value::Decimal(format!("{sign}{whole}{point}{fraction}").into())
}

/// 길이가 맞아야 하는 바이트열.
fn array<const N: usize>(bytes: &[u8]) -> Result<[u8; N], DecodeError> {
    bytes.try_into().map_err(|_| wrong_size())
}

/// 뒤의 `N`바이트를 떼어 낸다.
fn split_tail<const N: usize>(bytes: &[u8]) -> Result<(&[u8], [u8; N]), DecodeError> {
    bytes
        .split_last_chunk::<N>()
        .map(|(rest, tail)| (rest, *tail))
        .ok_or_else(wrong_size)
}

fn date(bytes: &[u8]) -> Result<Date, DecodeError> {
    let &[a, b, c] = bytes else {
        return Err(wrong_size());
    };
    let days = i32::from_le_bytes([a, b, c, 0]);
    Ok(Date::from_days(days + YEAR_ONE))
}

/// 자정부터 `10^-scale`초 단위로 센 수.
fn time(bytes: &[u8], scale: u8) -> Result<Time, DecodeError> {
    let mut wide = [0; 8];
    if !(3..=5).contains(&bytes.len()) {
        return Err(wrong_size());
    }
    wide[..bytes.len()].copy_from_slice(bytes);
    let units = i64::from_le_bytes(wide);
    let per_unit = 10_i64.pow(7_u32.saturating_sub(scale.into()));
    units
        .checked_mul(per_unit)
        .and_then(Time::from_ticks)
        .ok_or_else(out_of_range)
}

fn timestamp(date: Date, time: Time) -> Result<Timestamp, DecodeError> {
    Timestamp::new(date, time).ok_or_else(out_of_range)
}

/// `datetime`(일 수와 1/300초)과 `smalldatetime`(일 수와 분).
fn old_datetime(bytes: &[u8]) -> Result<Timestamp, DecodeError> {
    let (days, ticks) = if bytes.len() == 4 {
        let (days, minutes) = split_tail::<2>(bytes)?;
        (
            u16::from_le_bytes(array(days)?).into(),
            i64::from(u16::from_le_bytes(minutes)) * TICKS_PER_MINUTE,
        )
    } else {
        let (days, units) = split_tail::<4>(bytes)?;
        let units = i64::from(u32::from_le_bytes(units));
        // 서버는 1/300초를 밀리초로 반올림해 보인다(.000, .003, .007).
        (
            i32::from_le_bytes(array(days)?),
            (units * 10 + 1) / 3 * TICKS_PER_MILLI,
        )
    };
    let date = days.checked_add(YEAR_1900).map(Date::from_days);
    timestamp(
        date.ok_or_else(out_of_range)?,
        Time::from_ticks(ticks).ok_or_else(out_of_range)?,
    )
}
