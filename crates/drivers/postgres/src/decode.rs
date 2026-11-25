//! PostgreSQL 바이너리 값을 [`Value`]로 바꾼다. I/O가 없는 순수 함수다.
//!
//! 열마다 실행할 때 한 번 [`decoder_for`]로 [`Decoder`]를 정해 두고, 셀마다 [`Decoder::decode`]를
//! 부른다. 셀마다 타입을 다시 따지지 않기 위해서다.

use std::fmt::{self, Write as _};

use dadb_core::{ColumnKind, Date, Time, Timestamp, TimestampTz, Value};
use tokio_postgres::types::{Kind, Type};

/// PostgreSQL 서버의 날짜 기준(2000-01-01)을 1970-01-01 기준으로 바꿀 때 더하는 일 수.
const PG_EPOCH_DAYS: i32 = 10_957;
/// 같은 기준 차이를 마이크로초로 나타낸 값.
const PG_EPOCH_MICROS: i64 = 946_684_800_000_000;

/// numeric 부호 칸의 값.
const NUMERIC_POSITIVE: u16 = 0x0000;
const NUMERIC_NEGATIVE: u16 = 0x4000;
const NUMERIC_NAN: u16 = 0xC000;
const NUMERIC_INFINITY: u16 = 0xD000;
const NUMERIC_NEG_INFINITY: u16 = 0xF000;

/// 열 하나의 값을 바꾸는 방법.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Decoder {
    Bool,
    Int2,
    Int4,
    Int8,
    Oid,
    Float4,
    Float8,
    Numeric,
    Text,
    Json,
    Jsonb,
    Bytea,
    Uuid,
    Date,
    Time,
    Timestamp,
    TimestampTz,
    /// `pg_sleep` 같은 함수의 결과. psql처럼 빈칸으로 보여 준다.
    Void,
    /// `"char"`(1바이트 타입). 상위 비트 값은 UTF-8이 아니라서 text와 따로 읽는다.
    Char,
    /// 해석하지 않는 타입. 보여 줄 문자열(`(interval)` 꼴)을 미리 만들어 둔다.
    Unsupported(Box<str>),
}

/// 서버가 준 바이트가 그 타입의 형식과 맞지 않는다.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum DecodeError {
    #[error("{type_name} 값의 길이가 맞지 않습니다: {len}바이트")]
    BadLength { type_name: &'static str, len: usize },
    #[error("UTF-8이 아닌 문자열입니다")]
    InvalidUtf8,
    #[error("모르는 jsonb 버전입니다: {0}")]
    UnknownJsonbVersion(u8),
    #[error("numeric 값의 형식이 잘못되었습니다")]
    BadNumeric,
    #[error("{0} 값이 범위를 벗어났습니다")]
    OutOfRange(&'static str),
}

pub(crate) fn decoder_for(ty: &Type) -> Decoder {
    match *ty {
        Type::BOOL => Decoder::Bool,
        Type::INT2 => Decoder::Int2,
        Type::INT4 => Decoder::Int4,
        Type::INT8 => Decoder::Int8,
        Type::OID => Decoder::Oid,
        Type::FLOAT4 => Decoder::Float4,
        Type::FLOAT8 => Decoder::Float8,
        Type::NUMERIC => Decoder::Numeric,
        Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME | Type::XML | Type::UNKNOWN => {
            Decoder::Text
        }
        Type::JSON => Decoder::Json,
        Type::JSONB => Decoder::Jsonb,
        Type::BYTEA => Decoder::Bytea,
        Type::UUID => Decoder::Uuid,
        Type::DATE => Decoder::Date,
        Type::TIME => Decoder::Time,
        Type::TIMESTAMP => Decoder::Timestamp,
        Type::TIMESTAMPTZ => Decoder::TimestampTz,
        Type::VOID => Decoder::Void,
        Type::CHAR => Decoder::Char,
        _ => match ty.kind() {
            // enum의 바이너리 형식은 라벨 문자열이다.
            Kind::Enum(_) => Decoder::Text,
            Kind::Domain(base) => decoder_for(base),
            // citext는 확장 타입이라 OID가 정해져 있지 않다. 바이너리 형식은 text와 같다.
            _ if ty.name() == "citext" => Decoder::Text,
            _ => Decoder::Unsupported(format!("({})", ty.name()).into()),
        },
    }
}

impl Decoder {
    pub(crate) fn kind(&self) -> ColumnKind {
        match self {
            Self::Bool => ColumnKind::Bool,
            Self::Int2 | Self::Int4 | Self::Int8 | Self::Oid => ColumnKind::Int,
            Self::Float4 | Self::Float8 => ColumnKind::Float,
            Self::Numeric => ColumnKind::Decimal,
            Self::Text | Self::Void | Self::Char => ColumnKind::Text,
            Self::Json | Self::Jsonb => ColumnKind::Json,
            Self::Bytea => ColumnKind::Bytes,
            Self::Uuid => ColumnKind::Uuid,
            Self::Date => ColumnKind::Date,
            Self::Time => ColumnKind::Time,
            Self::Timestamp => ColumnKind::Timestamp,
            Self::TimestampTz => ColumnKind::TimestampTz,
            Self::Unsupported(_) => ColumnKind::Other,
        }
    }

    /// `raw`가 `None`이면 NULL이다.
    pub(crate) fn decode(&self, raw: Option<&[u8]>) -> Result<Value, DecodeError> {
        let Some(raw) = raw else {
            return Ok(Value::Null);
        };
        match self {
            Self::Bool => Ok(Value::Bool(fixed::<1>(raw, "bool")? != [0])),
            Self::Int2 => Ok(Value::Int(i64::from(i16::from_be_bytes(fixed(
                raw, "int2",
            )?)))),
            Self::Int4 => Ok(Value::Int(i64::from(i32::from_be_bytes(fixed(
                raw, "int4",
            )?)))),
            Self::Int8 => Ok(Value::Int(i64::from_be_bytes(fixed(raw, "int8")?))),
            Self::Oid => Ok(Value::Int(i64::from(u32::from_be_bytes(fixed(
                raw, "oid",
            )?)))),
            Self::Float4 => Ok(Value::Float(widen_f32(f32::from_be_bytes(fixed(
                raw, "float4",
            )?)))),
            Self::Float8 => Ok(Value::Float(f64::from_be_bytes(fixed(raw, "float8")?))),
            Self::Numeric => numeric_text(raw).map(Value::Decimal),
            Self::Text => text(raw).map(Value::Text),
            Self::Json => text(raw).map(Value::Json),
            Self::Jsonb => match raw.split_first() {
                Some((1, json)) => text(json).map(Value::Json),
                Some((&version, _)) => Err(DecodeError::UnknownJsonbVersion(version)),
                None => Err(DecodeError::BadLength {
                    type_name: "jsonb",
                    len: 0,
                }),
            },
            Self::Bytea => Ok(Value::Bytes(raw.into())),
            Self::Uuid => Ok(Value::Uuid(fixed(raw, "uuid")?)),
            Self::Date => date(i32::from_be_bytes(fixed(raw, "date")?)),
            Self::Time => Time::from_micros(i64::from_be_bytes(fixed(raw, "time")?))
                .map(Value::Time)
                .ok_or(DecodeError::OutOfRange("time")),
            Self::Timestamp => {
                let micros = i64::from_be_bytes(fixed(raw, "timestamp")?);
                Ok(match epoch_micros(micros, "timestamp")? {
                    Moment::At(micros) => Value::Timestamp(Timestamp::from_micros(micros)),
                    Moment::Infinite(shown) => Value::Other(shown.into()),
                })
            }
            Self::TimestampTz => {
                let micros = i64::from_be_bytes(fixed(raw, "timestamptz")?);
                Ok(match epoch_micros(micros, "timestamptz")? {
                    Moment::At(micros) => Value::TimestampTz(TimestampTz::from_micros(micros)),
                    Moment::Infinite(shown) => Value::Other(shown.into()),
                })
            }
            Self::Void => Ok(Value::Text("".into())),
            Self::Char => Ok(Value::Text(char_text(fixed::<1>(raw, "char")?[0]))),
            Self::Unsupported(shown) => Ok(Value::Other(shown.clone())),
        }
    }
}

fn fixed<const N: usize>(raw: &[u8], type_name: &'static str) -> Result<[u8; N], DecodeError> {
    raw.try_into().map_err(|_| DecodeError::BadLength {
        type_name,
        len: raw.len(),
    })
}

fn text(raw: &[u8]) -> Result<Box<str>, DecodeError> {
    std::str::from_utf8(raw)
        .map(Box::from)
        .map_err(|_| DecodeError::InvalidUtf8)
}

/// `"char"` 한 바이트를 PostgreSQL 15+의 출력과 같은 문자열로 바꾼다. 0은 빈 문자열, ASCII는 그 글자,
/// 상위 비트 값은 `\` 뒤에 8진수 세 자리(`0x80` → `\200`)다.
fn char_text(byte: u8) -> Box<str> {
    match byte {
        0 => "".into(),
        0x01..=0x7F => char::from(byte).to_string().into(),
        _ => format!("\\{byte:03o}").into(),
    }
}

fn date(days: i32) -> Result<Value, DecodeError> {
    match days {
        i32::MAX => Ok(Value::Other("infinity".into())),
        i32::MIN => Ok(Value::Other("-infinity".into())),
        _ => days
            .checked_add(PG_EPOCH_DAYS)
            .map(|days| Value::Date(Date::from_days(days)))
            .ok_or(DecodeError::OutOfRange("date")),
    }
}

/// 시각 하나. PostgreSQL 서버의 `infinity`, `-infinity`는 시각이 아니라 표시 문자열로 둔다.
enum Moment {
    /// epoch(1970-01-01 00:00 UTC)부터의 마이크로초
    At(i64),
    Infinite(&'static str),
}

fn epoch_micros(micros: i64, type_name: &'static str) -> Result<Moment, DecodeError> {
    match micros {
        i64::MAX => Ok(Moment::Infinite("infinity")),
        i64::MIN => Ok(Moment::Infinite("-infinity")),
        _ => micros
            .checked_add(PG_EPOCH_MICROS)
            .map(Moment::At)
            .ok_or(DecodeError::OutOfRange(type_name)),
    }
}

/// `f32`를 가장 짧은 십진 표기 그대로 `f64`로 넓힌다. 그냥 넓히면 `0.1`이 `0.10000000149011612`로
/// 보인다. 셀마다 부르므로 힙 할당 없이 스택 버퍼에 쓴다.
fn widen_f32(value: f32) -> f64 {
    let mut shortest = StackText::default();
    if !value.is_finite() || write!(shortest, "{value:e}").is_err() {
        return f64::from(value);
    }
    shortest.as_str().parse().unwrap_or(f64::from(value))
}

/// 짧은 문자열을 쓰는 스택 버퍼. `f32`의 지수 표기(예: `-3.4028235e38`)는 32바이트 안에 든다.
#[derive(Default)]
struct StackText {
    bytes: [u8; 32],
    len: usize,
}

impl StackText {
    fn as_str(&self) -> &str {
        self.bytes
            .get(..self.len)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .unwrap_or_default()
    }
}

impl fmt::Write for StackText {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let end = self.len.checked_add(s.len()).ok_or(fmt::Error)?;
        self.bytes
            .get_mut(self.len..end)
            .ok_or(fmt::Error)?
            .copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// numeric 바이너리를 PostgreSQL 출력과 같은 십진 문자열로 바꾼다.
///
/// 형식: 자리 수(`i16`), weight(`i16`), 부호(`u16`), 소수 자리 수(`u16`) 뒤에 10000진수 자리
/// (`i16`, 0~9999)가 자리 수만큼 온다. 값은 `Σ digit[i] × 10000^(weight − i)`이고, 소수점 아래는
/// 정확히 소수 자리 수만큼 쓴다.
fn numeric_text(raw: &[u8]) -> Result<Box<str>, DecodeError> {
    let word = |ix: usize| -> Result<[u8; 2], DecodeError> {
        raw.get(ix..ix + 2)
            .and_then(|pair| pair.try_into().ok())
            .ok_or(DecodeError::BadNumeric)
    };
    let ndigits =
        usize::try_from(i16::from_be_bytes(word(0)?)).map_err(|_| DecodeError::BadNumeric)?;
    let weight = i32::from(i16::from_be_bytes(word(2)?));
    let sign = u16::from_be_bytes(word(4)?);
    let dscale = usize::from(u16::from_be_bytes(word(6)?));
    match sign {
        NUMERIC_NAN => return Ok("NaN".into()),
        NUMERIC_INFINITY => return Ok("Infinity".into()),
        NUMERIC_NEG_INFINITY => return Ok("-Infinity".into()),
        NUMERIC_POSITIVE | NUMERIC_NEGATIVE => {}
        _ => return Err(DecodeError::BadNumeric),
    }
    let body = raw.get(8..).ok_or(DecodeError::BadNumeric)?;
    if body.len() != ndigits * 2 {
        return Err(DecodeError::BadNumeric);
    }
    // 셀마다 부르므로 자리 값을 따로 모으지 않는다. 먼저 한 번 훑어 검증하고, 쓸 때 바이트에서 바로 읽는다.
    let numeric_digit = |pair: &[u8]| match pair {
        &[high, low] => u16::try_from(i16::from_be_bytes([high, low]))
            .ok()
            .filter(|digit| *digit <= 9999),
        _ => None,
    };
    if !body
        .chunks_exact(2)
        .all(|pair| numeric_digit(pair).is_some())
    {
        return Err(DecodeError::BadNumeric);
    }
    // 자리 번호가 범위 밖이면(앞뒤로 생략된 자리) 0이다.
    let digit_at = |ix: i32| {
        usize::try_from(ix)
            .ok()
            .and_then(|ix| body.get(ix * 2..ix * 2 + 2))
            .and_then(numeric_digit)
            .unwrap_or(0)
    };

    let mut out = String::with_capacity(ndigits * 4 + dscale + 3);
    if sign == NUMERIC_NEGATIVE {
        out.push('-');
    }
    if weight < 0 {
        out.push('0');
    } else {
        for ix in 0..=weight {
            let digit = digit_at(ix);
            if ix == 0 {
                write!(out, "{digit}").map_err(|_| DecodeError::BadNumeric)?;
            } else {
                push_four_digits(&mut out, digit, 4);
            }
        }
    }
    if dscale > 0 {
        out.push('.');
        let mut written = 0;
        let mut ix = weight + 1;
        while written < dscale {
            let take = (dscale - written).min(4);
            push_four_digits(&mut out, digit_at(ix), take);
            written += take;
            ix += 1;
        }
    }
    Ok(out.into())
}

/// 0~9999 자리를 네 글자(앞을 0으로 채움)로 보고 앞에서 `take`글자만 쓴다.
fn push_four_digits(out: &mut String, digit: u16, take: usize) {
    for place in [1000, 100, 10, 1].into_iter().take(take) {
        let decimal = u32::from(digit / place % 10);
        out.push(char::from_digit(decimal, 10).unwrap_or('0'));
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{ColumnKind, Date, Timestamp, TimestampTz, Value};
    use tokio_postgres::types::{Kind, Type};

    use super::{DecodeError, Decoder, decoder_for};

    /// numeric 바이너리: 자리 수, weight, sign, dscale 뒤에 10000진수 자리.
    fn numeric(weight: i16, sign: u16, dscale: u16, digits: &[i16]) -> Vec<u8> {
        let mut raw = Vec::new();
        raw.extend(i16::try_from(digits.len()).unwrap().to_be_bytes());
        raw.extend(weight.to_be_bytes());
        raw.extend(sign.to_be_bytes());
        raw.extend(dscale.to_be_bytes());
        for digit in digits {
            raw.extend(digit.to_be_bytes());
        }
        raw
    }

    fn decimal(text: &str) -> Value {
        Value::Decimal(text.into())
    }

    fn other(text: &str) -> Value {
        Value::Other(text.into())
    }

    #[test]
    fn numeric_binary_becomes_decimal_text() {
        let cases = [
            (numeric(0, 0, 0, &[]), "0".to_string()),
            (numeric(0, 0, 2, &[]), "0.00".to_string()),
            (numeric(1, 0, 4, &[1, 2345, 6789]), "12345.6789".to_string()),
            (numeric(-1, 0x4000, 3, &[10]), "-0.001".to_string()),
            (numeric(5, 0, 0, &[1]), format!("1{}", "0".repeat(20))),
            (numeric(-1, 0, 4, &[1]), "0.0001".to_string()),
            (numeric(-5, 0, 20, &[1]), format!("0.{}1", "0".repeat(19))),
        ];
        for (raw, expected) in cases {
            assert_eq!(Decoder::Numeric.decode(Some(&raw)), Ok(decimal(&expected)));
        }
    }

    #[test]
    fn numeric_special_values() {
        assert_eq!(
            Decoder::Numeric.decode(Some(&numeric(0, 0xC000, 0, &[]))),
            Ok(decimal("NaN"))
        );
        assert_eq!(
            Decoder::Numeric.decode(Some(&numeric(0, 0xD000, 0, &[]))),
            Ok(decimal("Infinity"))
        );
        assert_eq!(
            Decoder::Numeric.decode(Some(&numeric(0, 0xF000, 0, &[]))),
            Ok(decimal("-Infinity"))
        );
        assert_eq!(
            Decoder::Numeric.decode(Some(&numeric(0, 0x1234, 0, &[]))),
            Err(DecodeError::BadNumeric)
        );
        assert_eq!(
            Decoder::Numeric.decode(Some(&numeric(0, 0, 0, &[10_000]))),
            Err(DecodeError::BadNumeric)
        );
        assert_eq!(
            Decoder::Numeric.decode(Some(&[0, 1])),
            Err(DecodeError::BadNumeric)
        );
    }

    #[test]
    fn date_shifts_epoch_and_keeps_infinity() {
        let date = |days: i32| Decoder::Date.decode(Some(&days.to_be_bytes()));

        assert_eq!(
            date(0),
            Ok(Value::Date(Date::from_ymd(2000, 1, 1).unwrap()))
        );
        assert_eq!(date(-10_957), Ok(Value::Date(Date::from_days(0))));
        assert_eq!(date(i32::MAX), Ok(other("infinity")));
        assert_eq!(date(i32::MIN), Ok(other("-infinity")));
        assert_eq!(date(i32::MAX - 1), Err(DecodeError::OutOfRange("date")));
    }

    #[test]
    fn timestamp_shifts_epoch_and_keeps_infinity() {
        let raw = |micros: i64| micros.to_be_bytes();

        assert_eq!(
            Decoder::Timestamp.decode(Some(&raw(0))),
            Ok(Value::Timestamp(Timestamp::from_micros(
                946_684_800_000_000
            )))
        );
        assert_eq!(
            Decoder::TimestampTz.decode(Some(&raw(0))),
            Ok(Value::TimestampTz(TimestampTz::from_micros(
                946_684_800_000_000
            )))
        );
        assert_eq!(
            Decoder::Timestamp.decode(Some(&raw(i64::MAX))),
            Ok(other("infinity"))
        );
        assert_eq!(
            Decoder::TimestampTz.decode(Some(&raw(i64::MIN))),
            Ok(other("-infinity"))
        );
        assert_eq!(
            Decoder::Timestamp.decode(Some(&raw(i64::MAX - 1))),
            Err(DecodeError::OutOfRange("timestamp"))
        );
    }

    #[test]
    fn time_out_of_range_is_an_error() {
        assert_eq!(
            Decoder::Time.decode(Some(&(-1_i64).to_be_bytes())),
            Err(DecodeError::OutOfRange("time"))
        );
    }

    #[test]
    fn float4_keeps_shortest_decimal() {
        assert_eq!(
            Decoder::Float4.decode(Some(&0.1_f32.to_be_bytes())),
            Ok(Value::Float(0.1))
        );
        assert_eq!(
            Decoder::Float4.decode(Some(&f32::MAX.to_be_bytes())),
            Ok(Value::Float(3.402_823_5e38))
        );
        let Ok(Value::Float(nan)) = Decoder::Float4.decode(Some(&f32::NAN.to_be_bytes())) else {
            panic!("NaN도 실수다");
        };
        assert!(nan.is_nan());
    }

    #[test]
    fn jsonb_drops_version_byte() {
        assert_eq!(
            Decoder::Jsonb.decode(Some(&[1, b'{', b'}'])),
            Ok(Value::Json("{}".into()))
        );
        assert_eq!(
            Decoder::Jsonb.decode(Some(&[2, b'{', b'}'])),
            Err(DecodeError::UnknownJsonbVersion(2))
        );
    }

    #[test]
    fn uuid_and_bytea_are_copied() {
        let bytes: [u8; 16] = std::array::from_fn(|ix| u8::try_from(ix).unwrap());

        assert_eq!(Decoder::Uuid.decode(Some(&bytes)), Ok(Value::Uuid(bytes)));
        assert_eq!(
            Decoder::Bytea.decode(Some(&[])),
            Ok(Value::Bytes(Box::default()))
        );
    }

    #[test]
    fn domain_enum_and_citext_use_their_base() {
        let domain = Type::new(
            "posint".into(),
            99_999,
            Kind::Domain(Type::INT4),
            "public".into(),
        );
        let mood = Type::new(
            "mood".into(),
            99_998,
            Kind::Enum(vec!["happy".into()]),
            "public".into(),
        );
        let citext = Type::new("citext".into(), 99_997, Kind::Simple, "public".into());

        assert_eq!(decoder_for(&domain).kind(), ColumnKind::Int);
        assert_eq!(
            decoder_for(&domain).decode(Some(&5_i32.to_be_bytes())),
            Ok(Value::Int(5))
        );
        assert_eq!(decoder_for(&mood).kind(), ColumnKind::Text);
        assert_eq!(
            decoder_for(&mood).decode(Some(b"happy")),
            Ok(Value::Text("happy".into()))
        );
        assert_eq!(decoder_for(&citext).kind(), ColumnKind::Text);
    }

    #[test]
    fn char_high_bit_is_octal() {
        let char_of = |raw: &[u8]| decoder_for(&Type::CHAR).decode(Some(raw));

        assert_eq!(char_of(&[0x61]), Ok(Value::Text("a".into())));
        assert_eq!(char_of(&[0x00]), Ok(Value::Text("".into())));
        assert_eq!(char_of(&[0x80]), Ok(Value::Text(r"\200".into())));
        assert_eq!(char_of(&[0xFF]), Ok(Value::Text(r"\377".into())));
        assert_eq!(
            char_of(&[]),
            Err(DecodeError::BadLength {
                type_name: "char",
                len: 0
            })
        );
        assert_eq!(
            char_of(&[1, 2]),
            Err(DecodeError::BadLength {
                type_name: "char",
                len: 2
            })
        );
    }

    #[test]
    fn unknown_type_shows_its_name() {
        let decoder = decoder_for(&Type::INTERVAL);

        assert_eq!(decoder.kind(), ColumnKind::Other);
        assert_eq!(decoder.decode(Some(&[0; 16])), Ok(other("(interval)")));
    }

    #[test]
    fn null_is_null_for_every_decoder() {
        let all = [
            Decoder::Bool,
            Decoder::Int2,
            Decoder::Int4,
            Decoder::Int8,
            Decoder::Oid,
            Decoder::Float4,
            Decoder::Float8,
            Decoder::Numeric,
            Decoder::Text,
            Decoder::Json,
            Decoder::Jsonb,
            Decoder::Bytea,
            Decoder::Uuid,
            Decoder::Date,
            Decoder::Time,
            Decoder::Timestamp,
            Decoder::TimestampTz,
            Decoder::Void,
            Decoder::Char,
            Decoder::Unsupported("(x)".into()),
        ];
        for decoder in all {
            assert_eq!(decoder.decode(None), Ok(Value::Null), "{decoder:?}");
        }
    }

    #[test]
    fn wrong_length_and_bad_text_are_errors() {
        assert_eq!(
            Decoder::Int4.decode(Some(&[0, 0, 1])),
            Err(DecodeError::BadLength {
                type_name: "int4",
                len: 3
            })
        );
        assert_eq!(
            Decoder::Text.decode(Some(&[0xff])),
            Err(DecodeError::InvalidUtf8)
        );
    }
}
