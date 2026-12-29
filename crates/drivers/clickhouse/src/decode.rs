//! `RowBinary`로 온 값을 읽는다. I/O가 없는 순수 함수다.
//!
//! 값은 원래 타입의 [`Value`]로 둔다. 배열, 맵, 튜플은 서버가 쓰는 모양의 글(`['a','b']`)로 만든다. 다만 그 안의 시각은
//! 서버처럼 열의 시간대로 쓰지 않고 UTC로 쓰고 `+00`을 붙인다. 드라이버는 시간대의 규칙을 모른다.

use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use dadb_core::{Date, Inet, InetKind, Time, TimestampTz, Value};

use crate::types::{JsonForm, Type, Unreadable};

const NANOS_PER_SECOND: i64 = 1_000_000_000;
const SECONDS_PER_DAY: i64 = 86_400;

/// 자리를 차지하지 않는 원소의 최대 개수. 서버가 보낸 수만큼 끝없이 돌지 않게 한다.
const MAX_EMPTY_ITEMS: usize = 1_000_000;

/// 값을 다 읽지 못한 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    /// 바이트가 모자라다. 더 받아서 처음부터 다시 읽는다.
    Short,
    /// `Dynamic` 값의 타입을 읽을 수 없다.
    Unreadable,
    /// 형식에 맞지 않는다.
    Broken,
}

impl From<Unreadable> for Stop {
    fn from(_: Unreadable) -> Self {
        Self::Unreadable
    }
}

/// 받은 바이트에서 앞으로 나아가며 읽는 자리.
pub(crate) struct Cursor<'a> {
    data: &'a [u8],
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    /// 아직 읽지 않은 바이트 수.
    pub(crate) fn left(&self) -> usize {
        self.data.len()
    }

    pub(crate) fn take(&mut self, len: usize) -> Result<&'a [u8], Stop> {
        let (taken, rest) = self.data.split_at_checked(len).ok_or(Stop::Short)?;
        self.data = rest;
        Ok(taken)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], Stop> {
        let (taken, rest) = self.data.split_first_chunk().ok_or(Stop::Short)?;
        self.data = rest;
        Ok(*taken)
    }

    pub(crate) fn byte(&mut self) -> Result<u8, Stop> {
        self.array::<1>().map(|[byte]| byte)
    }

    /// 7비트씩 나눠 온 정수(LEB128). 개수와 길이에 쓴다.
    pub(crate) fn count(&mut self) -> Result<usize, Stop> {
        let mut value = 0_u64;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7F) << shift;
            if byte & 0x80 == 0 {
                return usize::try_from(value).map_err(|_| Stop::Broken);
            }
        }
        Err(Stop::Broken)
    }

    /// 길이가 앞에 붙은 글자나 바이트.
    pub(crate) fn string(&mut self) -> Result<&'a [u8], Stop> {
        let len = self.count()?;
        self.take(len)
    }
}

/// `String`인 값만 이어진 자료.
pub(crate) fn strings(data: &[u8]) -> Result<Vec<String>, Stop> {
    let mut cursor = Cursor::new(data);
    let mut all = Vec::new();
    while cursor.left() > 0 {
        all.push(String::from_utf8_lossy(cursor.string()?).into_owned());
    }
    Ok(all)
}

/// 값 하나를 읽는다.
pub(crate) fn value(kind: &Type, cursor: &mut Cursor<'_>, json: JsonForm) -> Result<Value, Stop> {
    Ok(match kind {
        Type::Nothing => Value::Null,
        Type::Nullable(inner) => match cursor.byte()? {
            0 => value(inner, cursor, json)?,
            1 => Value::Null,
            _ => return Err(Stop::Broken),
        },
        Type::Variant(kinds) => match variant(kinds, cursor)? {
            Some(kind) => value(kind, cursor, json)?,
            None => Value::Null,
        },
        Type::Dynamic => value(&Type::from_binary(cursor, json)?, cursor, json)?,
        Type::Bool => Value::Bool(cursor.byte()? != 0),
        Type::Int(bytes) | Type::UInt(bytes) => {
            let signed = matches!(kind, Type::Int(_));
            let raw = cursor.take(usize::from(*bytes))?;
            match small_integer(raw, signed) {
                Some(value) => Value::Int(value),
                None => Value::Decimal(integer_text(raw, signed).into()),
            }
        }
        Type::Decimal { bytes, scale } => {
            let raw = cursor.take(usize::from(*bytes))?;
            Value::Decimal(decimal_text(raw, *scale).into())
        }
        Type::Float64 => Value::Float(f64::from_le_bytes(cursor.array()?)),
        // `f32`를 바로 `f64`로 넓히면 0.1이 0.10000000149011612로 보인다.
        Type::Float32 | Type::BFloat16 => {
            let value = short_float(kind, cursor)?;
            Value::Float(format!("{value:e}").parse().unwrap_or(f64::from(value)))
        }
        Type::String => bytes_or_text(cursor.string()?),
        Type::FixedString(len) => {
            // 길이만큼 0으로 채워 온다. 글자가 아니면(해시 등) 채운 것인지 알 수 없어 그대로 둔다.
            let raw = cursor.take(*len)?;
            let end = raw
                .iter()
                .rposition(|byte| *byte != 0)
                .map_or(0, |at| at + 1);
            match std::str::from_utf8(&raw[..end]) {
                Ok(text) => Value::Text(text.into()),
                Err(_) => Value::Bytes(raw.into()),
            }
        }
        Type::Enum { bytes, labels } => {
            let number = enum_number(*bytes, cursor)?;
            Value::Text(label(labels, number).map_or_else(|| number.to_string().into(), Into::into))
        }
        Type::Json => match bytes_or_text(cursor.string()?) {
            Value::Text(text) => Value::Json(text),
            other => other,
        },
        Type::Date => Value::Date(Date::from_days(u16::from_le_bytes(cursor.array()?).into())),
        Type::Date32 => Value::Date(Date::from_days(i32::from_le_bytes(cursor.array()?))),
        Type::DateTime | Type::DateTime64(_) => {
            let (units, scale) = instant(kind, cursor)?;
            timestamp(units, scale).map_or_else(
                || Value::Other(units.to_string().into()),
                Value::TimestampTz,
            )
        }
        Type::Time | Type::Time64(_) => {
            let (units, scale) = clock(kind, cursor)?;
            units
                .checked_mul(10_i64.pow(9 - u32::from(scale)))
                .and_then(Time::from_nanos)
                .map_or_else(
                    || Value::Other(clock_text(units, scale).into()),
                    Value::Time,
                )
        }
        Type::Uuid => Value::Uuid(uuid(cursor.array()?)),
        Type::Ipv4 => address(
            Ipv4Addr::from_bits(u32::from_le_bytes(cursor.array()?)).into(),
            32,
        )?,
        Type::Ipv6 => address(Ipv6Addr::from(cursor.array::<16>()?).into(), 128)?,
        Type::Array(_) | Type::Map(_) | Type::Tuple(_) => {
            let mut text = String::new();
            write_item(kind, cursor, json, &mut text)?;
            Value::Other(text.into())
        }
    })
}

/// 배열, 맵, 튜플 안의 값을 서버처럼 쓴다. 수가 아닌 값은 따옴표로 감싼다.
fn write_item(
    kind: &Type,
    cursor: &mut Cursor<'_>,
    json: JsonForm,
    out: &mut String,
) -> Result<(), Stop> {
    match kind {
        Type::Nullable(inner) => match cursor.byte()? {
            0 => write_item(inner, cursor, json, out)?,
            1 => out.push_str("NULL"),
            _ => return Err(Stop::Broken),
        },
        Type::Variant(kinds) => match variant(kinds, cursor)? {
            Some(kind) => write_item(kind, cursor, json, out)?,
            None => out.push_str("NULL"),
        },
        Type::Dynamic => {
            let kind = Type::from_binary(cursor, json)?;
            write_item(&kind, cursor, json, out)?;
        }
        Type::Array(inner) => {
            write_many(cursor, out, ['[', ']'], |cursor, out| {
                write_item(inner, cursor, json, out)
            })?;
        }
        Type::Map(entry) => {
            let (key, value) = &**entry;
            write_many(cursor, out, ['{', '}'], |cursor, out| {
                write_item(key, cursor, json, out)?;
                out.push(':');
                write_item(value, cursor, json, out)
            })?;
        }
        Type::Tuple(fields) => {
            out.push('(');
            for (index, field) in fields.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_item(field, cursor, json, out)?;
            }
            out.push(')');
        }
        Type::Float64 => {
            let value = f64::from_le_bytes(cursor.array()?);
            write_float(&format!("{value:e}"), out);
        }
        Type::Float32 | Type::BFloat16 => {
            let value = short_float(kind, cursor)?;
            write_float(&format!("{value:e}"), out);
        }
        Type::String | Type::Json => write_quoted(cursor.string()?, out),
        Type::FixedString(len) => write_quoted(cursor.take(*len)?, out),
        Type::Time | Type::Time64(_) => {
            let (units, scale) = clock(kind, cursor)?;
            write_quoted(clock_text(units, scale).as_bytes(), out);
        }
        Type::Enum { .. }
        | Type::Date
        | Type::Date32
        | Type::DateTime
        | Type::DateTime64(_)
        | Type::Uuid
        | Type::Ipv4
        | Type::Ipv6 => {
            let mut plain = String::new();
            value(kind, cursor, json)?.write_plain(&mut plain, &dadb_core::FixedOffset::UTC);
            write_quoted(plain.as_bytes(), out);
        }
        Type::Nothing | Type::Bool | Type::Int(_) | Type::UInt(_) | Type::Decimal { .. } => {
            match value(kind, cursor, json)? {
                Value::Null => out.push_str("NULL"),
                value => value.write_plain(out, &dadb_core::FixedOffset::UTC),
            }
        }
    }
    Ok(())
}

/// 개수가 앞에 붙은 원소들을 쉼표로 이어 쓴다.
fn write_many(
    cursor: &mut Cursor<'_>,
    out: &mut String,
    [open, close]: [char; 2],
    mut each: impl FnMut(&mut Cursor<'_>, &mut String) -> Result<(), Stop>,
) -> Result<(), Stop> {
    let count = cursor.count()?;
    out.push(open);
    for index in 0..count {
        if index > 0 {
            out.push(',');
        }
        let before = cursor.left();
        each(cursor, out)?;
        if cursor.left() == before && count > MAX_EMPTY_ITEMS {
            return Err(Stop::Broken);
        }
    }
    out.push(close);
    Ok(())
}

/// `Variant` 값의 타입. 없으면 `NULL`이다.
fn variant<'t>(kinds: &'t [Type], cursor: &mut Cursor<'_>) -> Result<Option<&'t Type>, Stop> {
    match cursor.byte()? {
        0xFF => Ok(None),
        index => kinds.get(usize::from(index)).map(Some).ok_or(Stop::Broken),
    }
}

pub(crate) fn bytes_or_text(raw: &[u8]) -> Value {
    match std::str::from_utf8(raw) {
        Ok(text) => Value::Text(text.into()),
        // 서버의 `String`은 아무 바이트나 담는다.
        Err(_) => Value::Bytes(raw.into()),
    }
}

fn short_float(kind: &Type, cursor: &mut Cursor<'_>) -> Result<f32, Stop> {
    Ok(if *kind == Type::BFloat16 {
        // `f32`의 앞쪽 두 바이트다.
        f32::from_bits(u32::from(u16::from_le_bytes(cursor.array()?)) << 16)
    } else {
        f32::from_le_bytes(cursor.array()?)
    })
}

/// `1.5e300`, `-1e-7`처럼 가장 짧은 자릿수로 쓴 실수를 서버처럼 쓴다. 0.000001부터 1e21 앞까지는 지수 없이 쓴다.
fn write_float(shortest: &str, out: &mut String) {
    let Some((digits, exponent)) = shortest.split_once('e') else {
        // `NaN`, `inf`.
        out.push_str(&shortest.to_lowercase());
        return;
    };
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if !(-6..21).contains(&exponent) {
        out.push_str(shortest);
        return;
    }
    let (sign, digits) = match digits.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", digits),
    };
    let digits: String = digits.chars().filter(|c| *c != '.').collect();
    out.push_str(sign);
    let Ok(whole) = usize::try_from(exponent) else {
        let zeros = usize::try_from(-exponent - 1).unwrap_or(0);
        let _ = write!(out, "0.{}{digits}", "0".repeat(zeros));
        return;
    };
    if digits.len() <= whole + 1 {
        let _ = write!(out, "{digits}{}", "0".repeat(whole + 1 - digits.len()));
    } else {
        let (whole, fraction) = digits.split_at(whole + 1);
        let _ = write!(out, "{whole}.{fraction}");
    }
}

/// 따옴표로 감싸 쓴다. 글자가 아닌 바이트는 `\xFF`로 쓴다.
fn write_quoted(raw: &[u8], out: &mut String) {
    out.push('\'');
    for part in raw.utf8_chunks() {
        for c in part.valid().chars() {
            match c {
                '\'' => out.push_str("\\'"),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                '\0' => out.push_str("\\0"),
                '\u{8}' => out.push_str("\\b"),
                '\u{c}' => out.push_str("\\f"),
                c => out.push(c),
            }
        }
        for byte in part.invalid() {
            let _ = write!(out, "\\x{byte:02X}");
        }
    }
    out.push('\'');
}

fn enum_number(bytes: u8, cursor: &mut Cursor<'_>) -> Result<i16, Stop> {
    Ok(if bytes == 1 {
        i8::from_le_bytes(cursor.array()?).into()
    } else {
        i16::from_le_bytes(cursor.array()?)
    })
}

fn label(labels: &[(i16, Box<str>)], number: i16) -> Option<&str> {
    labels
        .iter()
        .find(|(value, _)| *value == number)
        .map(|(_, label)| &**label)
}

/// 리틀 엔디언 정수. `i64`에 들지 않으면 `None`이다.
fn small_integer(raw: &[u8], signed: bool) -> Option<i64> {
    if raw.len() > 8 {
        return None;
    }
    let fill = if signed && is_negative(raw) { 0xFF } else { 0 };
    let mut wide = [fill; 16];
    wide[..raw.len()].copy_from_slice(raw);
    i64::try_from(i128::from_le_bytes(wide)).ok()
}

fn is_negative(raw: &[u8]) -> bool {
    raw.last().is_some_and(|byte| byte & 0x80 != 0)
}

/// 32바이트까지의 정수를 십진수로 쓴다.
fn integer_text(raw: &[u8], signed: bool) -> String {
    const LIMB: u64 = 1_000_000_000;
    let negative = signed && is_negative(raw);
    // 큰 자리부터 4바이트씩. 음수면 부호를 뒤집는다(모두 뒤집고 1을 더한다).
    let mut carry = negative;
    let mut limbs: Vec<u32> = raw
        .chunks(4)
        .map(|part| {
            let fill = if negative { 0xFF } else { 0 };
            let mut limb = [fill; 4];
            limb[..part.len()].copy_from_slice(part);
            let limb = u32::from_le_bytes(limb);
            if !negative {
                return limb;
            }
            let (limb, over) = (!limb).overflowing_add(u32::from(carry));
            carry = over;
            limb
        })
        .collect();
    limbs.reverse();
    // 아홉 자리씩 나눈 나머지. 작은 자리부터다.
    let mut parts = Vec::new();
    while limbs.iter().any(|limb| *limb != 0) {
        let rest = limbs.iter_mut().fold(0_u64, |rest, limb| {
            let whole = rest << 32 | u64::from(*limb);
            *limb = u32::try_from(whole / LIMB).unwrap_or(u32::MAX);
            whole % LIMB
        });
        parts.push(rest);
    }
    let mut text = String::from(if negative { "-" } else { "" });
    let mut parts = parts.into_iter().rev();
    let _ = write!(text, "{}", parts.next().unwrap_or(0));
    for part in parts {
        let _ = write!(text, "{part:09}");
    }
    text
}

/// 서버처럼 끝의 0을 떼고 쓴다(`1.50`은 `1.5`).
fn decimal_text(raw: &[u8], scale: u8) -> String {
    let whole = integer_text(raw, true);
    let (sign, digits) = match whole.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", &*whole),
    };
    let scale = usize::from(scale);
    let digits = format!("{digits:0>width$}", width = scale + 1);
    let (whole, fraction) = digits.split_at(digits.len() - scale);
    let fraction = fraction.trim_end_matches('0');
    if fraction.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    }
}

/// 1970년부터 센 수와 소수 초의 자릿수.
fn instant(kind: &Type, cursor: &mut Cursor<'_>) -> Result<(i64, u8), Stop> {
    Ok(match kind {
        Type::DateTime64(scale) => (i64::from_le_bytes(cursor.array()?), *scale),
        _ => (u32::from_le_bytes(cursor.array()?).into(), 0),
    })
}

fn timestamp(units: i64, scale: u8) -> Option<TimestampTz> {
    let per_second = 10_i64.pow(scale.into());
    let per_day = SECONDS_PER_DAY * per_second;
    let date = Date::from_days(i32::try_from(units.div_euclid(per_day)).ok()?);
    let nanos = units.rem_euclid(per_day) * (NANOS_PER_SECOND / per_second);
    TimestampTz::from_utc(date, Time::from_nanos(nanos)?)
}

/// 자정부터 센 수와 소수 초의 자릿수. 음수와 하루가 넘는 값도 있다.
fn clock(kind: &Type, cursor: &mut Cursor<'_>) -> Result<(i64, u8), Stop> {
    Ok(match kind {
        Type::Time64(scale) => (i64::from_le_bytes(cursor.array()?), *scale),
        _ => (i32::from_le_bytes(cursor.array()?).into(), 0),
    })
}

/// `-01:02:03.500`, `100:00:00`.
fn clock_text(units: i64, scale: u8) -> String {
    let per_second = 10_u64.pow(scale.into());
    let (seconds, fraction) = (
        units.unsigned_abs() / per_second,
        units.unsigned_abs() % per_second,
    );
    let mut text = format!(
        "{}{:02}:{:02}:{:02}",
        if units < 0 { "-" } else { "" },
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    );
    if scale > 0 {
        let _ = write!(text, ".{fraction:0width$}", width = usize::from(scale));
    }
    text
}

/// 여덟 바이트씩 뒤집혀 온다.
fn uuid(raw: [u8; 16]) -> [u8; 16] {
    let mut bytes = raw;
    let (high, low) = bytes.split_at_mut(8);
    high.reverse();
    low.reverse();
    bytes
}

fn address(addr: IpAddr, prefix: u8) -> Result<Value, Stop> {
    Inet::new(addr, prefix, InetKind::Inet)
        .map(Value::Inet)
        .ok_or(Stop::Broken)
}

#[cfg(test)]
mod tests {
    use dadb_core::{FixedOffset, Value};

    use super::{Cursor, Stop, strings, value};
    use crate::types::{JsonForm, Type};

    fn read(name: &str, data: &[u8]) -> Result<Value, Stop> {
        let kind = Type::parse(name, JsonForm::Text).unwrap();
        let mut cursor = Cursor::new(data);
        let read = value(&kind, &mut cursor, JsonForm::Text)?;
        assert_eq!(cursor.left(), 0, "{name}: 값을 끝까지 읽어야 한다");
        Ok(read)
    }

    fn shown(name: &str, data: &[u8]) -> String {
        let mut text = String::new();
        read(name, data)
            .unwrap()
            .write_plain(&mut text, &FixedOffset::UTC);
        text
    }

    #[test]
    fn strings_are_length_prefixed() {
        assert_eq!(
            strings(b"\x02ab\x00\x03\xea\xb0\x80").unwrap(),
            ["ab", "", "가"]
        );
        assert_eq!(strings(b""), Ok(Vec::new()));
        assert_eq!(strings(b"\x05ab"), Err(Stop::Short));
    }

    #[test]
    fn counts_are_little_endian_base_128() {
        let read = |data: &[u8]| Cursor::new(data).count();
        assert_eq!(read(&[0x7F]), Ok(127));
        assert_eq!(read(&[0xAC, 0x02]), Ok(300));
        assert_eq!(read(&[0x80]), Err(Stop::Short));
        assert_eq!(read(&[0xFF; 10]), Err(Stop::Broken));
    }

    /// 자릿수의 경계. 값이 어느 폭으로 오든 정확한 수로 보인다.
    #[test]
    fn integers_of_every_width() {
        assert_eq!(read("Int8", &[0x80]), Ok(Value::Int(-128)));
        assert_eq!(read("UInt8", &[0xFF]), Ok(Value::Int(255)));
        assert_eq!(
            read("Int64", &i64::MIN.to_le_bytes()),
            Ok(Value::Int(i64::MIN))
        );
        assert_eq!(shown("UInt64", &[0xFF; 8]), "18446744073709551615");
        for number in [
            0,
            1,
            -1,
            999_999_999,
            1_000_000_000,
            -1_000_000_000_000_000_000,
            i128::MAX,
            i128::MIN,
        ] {
            assert_eq!(shown("Int128", &number.to_le_bytes()), number.to_string());
            let mut wide = [if number < 0 { 0xFF } else { 0 }; 32];
            wide[..16].copy_from_slice(&number.to_le_bytes());
            assert_eq!(shown("Int256", &wide), number.to_string());
        }
        assert_eq!(
            shown("UInt256", &[0xFF; 32]),
            "115792089237316195423570985008687907853269984665640564039457584007913129639935"
        );
    }

    #[test]
    fn decimals_drop_trailing_zeros() {
        let shown =
            |units: i64, scale: u8| shown(&format!("Decimal(18, {scale})"), &units.to_le_bytes());
        assert_eq!(shown(1_500, 3), "1.5");
        assert_eq!(shown(-50, 3), "-0.05");
        assert_eq!(shown(0, 3), "0");
        assert_eq!(shown(10_000, 2), "100");
        assert_eq!(shown(-7, 0), "-7");
    }

    /// 서버는 0.000001부터 1e21 앞까지 지수 없이 쓴다.
    #[test]
    fn floats_in_arrays_are_written_like_the_server() {
        let numbers = [
            (1e21, "1e21"),
            (1e20, "100000000000000000000"),
            (1e-6, "0.000001"),
            (1.25e-7, "1.25e-7"),
            (0.1, "0.1"),
            (1234.5, "1234.5"),
            (-0.0, "-0"),
            (1.5e300, "1.5e300"),
            (f64::NAN, "nan"),
            (f64::NEG_INFINITY, "-inf"),
        ];
        let mut data = vec![u8::try_from(numbers.len()).unwrap()];
        data.extend(numbers.iter().flat_map(|(number, _)| number.to_le_bytes()));
        let texts: Vec<_> = numbers.iter().map(|(_, text)| *text).collect();
        assert_eq!(
            shown("Array(Float64)", &data),
            format!("[{}]", texts.join(","))
        );
        assert_eq!(
            read("Float32", &0.1_f32.to_le_bytes()),
            Ok(Value::Float(0.1))
        );
    }

    #[test]
    fn times_outside_one_day_are_text() {
        assert_eq!(shown("Time", &45_296_i32.to_le_bytes()), "12:34:56");
        assert_eq!(shown("Time", &(-3_661_i32).to_le_bytes()), "-01:01:01");
        assert_eq!(shown("Time", &360_000_i32.to_le_bytes()), "100:00:00");
        assert_eq!(
            shown("Time64(3)", &(-3_723_500_i64).to_le_bytes()),
            "-01:02:03.500"
        );
    }

    #[test]
    fn instants_keep_their_digits() {
        assert_eq!(
            shown("DateTime", &1_767_323_045_u32.to_le_bytes()),
            "2026-01-02 03:04:05+00"
        );
        assert_eq!(
            shown("DateTime64(9)", &(-1_i64).to_le_bytes()),
            "1969-12-31 23:59:59.999999999+00"
        );
        assert_eq!(
            shown("DateTime64(3, 'Asia/Seoul')", &1_500_i64.to_le_bytes()),
            "1970-01-01 00:00:01.5+00"
        );
        // 날짜로 셀 수 없는 값도 잃지 않는다.
        assert_eq!(
            shown("DateTime64(0)", &i64::MAX.to_le_bytes()),
            i64::MAX.to_string()
        );
    }

    #[test]
    fn text_that_is_not_utf8_is_bytes() {
        assert_eq!(
            read("String", b"\x02\xff\x00"),
            Ok(Value::Bytes(Box::new([0xFF, 0])))
        );
        assert_eq!(
            read("FixedString(4)", b"ab\0\0"),
            Ok(Value::Text("ab".into()))
        );
        assert_eq!(
            read("FixedString(3)", b"\xffa\0"),
            Ok(Value::Bytes(Box::new([0xFF, b'a', 0])))
        );
        assert_eq!(
            shown("Array(String)", b"\x02\x05a'\\\n\0\x02\xffA"),
            r"['a\'\\\n\0','\xFFA']"
        );
    }

    #[test]
    fn values_with_their_own_type() {
        let variant = "Variant(String, UInt8)";
        assert_eq!(read(variant, b"\x00\x01x"), Ok(Value::Text("x".into())));
        assert_eq!(read(variant, b"\x01\x07"), Ok(Value::Int(7)));
        assert_eq!(read(variant, b"\xff"), Ok(Value::Null));
        assert_eq!(read(variant, b"\x02"), Err(Stop::Broken));
        assert_eq!(read("Dynamic", b"\x00"), Ok(Value::Null));
        assert_eq!(read("Dynamic", b"\x15\x01x"), Ok(Value::Text("x".into())));
        assert_eq!(read("Dynamic", b"\x25"), Err(Stop::Unreadable));
        assert_eq!(
            shown(
                "Map(String, Tuple(Nullable(UInt8), Bool))",
                b"\x01\x01k\x01\x01"
            ),
            "{'k':(NULL,true)}"
        );
        assert_eq!(
            shown("Enum8('a' = 1)", b"\x01") + &shown("Enum8('a' = 1)", b"\x05"),
            "a5"
        );
    }

    /// 어디서 잘려도 더 받아야 하는 것으로 안다.
    #[test]
    fn cut_values_ask_for_more() {
        let name = "Tuple(String, Array(Nullable(Int32)), UUID, Map(String, DateTime64(3)))";
        let mut data = b"\x02ab\x02\x01\x00\x01\x02\x03\x04".to_vec();
        data.extend(0..16);
        data.extend(b"\x01\x01k\x00\x00\x00\x00\x00\x00\x00\x00");
        assert_eq!(
            shown(name, &data),
            "('ab',[NULL,67305985],'07060504-0302-0100-0f0e-0d0c0b0a0908',\
             {'k':'1970-01-01 00:00:00+00'})"
        );
        for cut in 0..data.len() {
            assert_eq!(read(name, &data[..cut]), Err(Stop::Short), "{cut}");
        }
    }

    /// 서버가 보낸 개수만 믿고 메모리를 잡거나 끝없이 돌지 않는다.
    #[test]
    fn hostile_counts_stop() {
        let count = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F];
        assert_eq!(read("Array(UInt8)", &count), Err(Stop::Short));
        assert_eq!(read("String", &count), Err(Stop::Short));
        assert_eq!(read("Array(Nothing)", &count), Err(Stop::Broken));
        assert_eq!(read("Array(Tuple())", &count), Err(Stop::Broken));
        assert_eq!(shown("Array(Nothing)", &[2]), "[NULL,NULL]");
    }
}
