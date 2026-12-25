//! PostgreSQL 바이너리 값을 [`Value`]로 바꾼다. I/O가 없는 순수 함수다.
//!
//! 열마다 실행할 때 한 번 [`decoder_for`]로 [`Decoder`]를 정해 두고, 셀마다 [`Decoder::decode`]를
//! 부른다. 셀마다 타입을 다시 따지지 않기 위해서다.

use std::fmt::{self, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use dadb_core::{
    ColumnKind, Date, Inet, InetKind, Interval, Time, TimeTz, Timestamp, TimestampTz, Value, tr,
    tr_format,
};
use tokio_postgres::types::{Kind, Type};

mod nested;
mod other;

use other::Shown;

/// PostgreSQL 서버의 날짜 기준(2000-01-01)을 1970-01-01 기준으로 바꿀 때 더하는 일 수.
const PG_EPOCH_DAYS: i32 = 10_957;
/// 같은 기준 차이를 마이크로초로 나타낸 값.
const PG_EPOCH_MICROS: i64 = 946_684_800_000_000;
/// 하루의 마이크로초.
const MICROS_PER_DAY: i64 = 86_400_000_000;

/// 배열·범위·복합 값을 이만큼까지 겹쳐 담는다. 익명 `record`는 필드 타입이 값마다 와서 서버가 보내는 대로 끝없이
/// 겹칠 수 있다(#75).
const MAX_NESTING: u8 = 32;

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
    Interval,
    TimeTz,
    /// `inet`과 `cidr`. 바이너리에 cidr인지가 들어 있다.
    Inet,
    /// money. 바이너리는 가장 작은 화폐 단위의 정수라, 서버 locale의 소수 자리(`scale`)로 나눈다.
    Money(u8),
    /// 배열. 원소의 디코더를 담는다.
    Array(Box<Decoder>),
    /// 범위. 경계 값의 디코더를 담는다.
    Range(Box<Decoder>),
    /// 다중 범위. 경계 값의 디코더를 담는다.
    Multirange(Box<Decoder>),
    /// 이름 있는 복합 타입. 필드 순서대로 (타입 OID, 디코더)를 담는다. 서버가 보낸 필드가 이와 다르면
    /// (같은 연결에서 `ALTER TYPE` 등으로 바뀜) 값마다 오는 OID로 읽는다.
    Composite(Box<[(u32, Decoder)]>),
    /// 익명 `record`. 필드 타입은 값마다 OID로 온다.
    Record,
    /// PostgreSQL 출력 글로 보이는 타입(하드웨어 주소, 비트 문자열, WAL 위치, 기하 타입, `tsvector`).
    Shown(Shown),
    /// 해석하지 않는 타입. 보여 줄 문자열(`(macaddr)` 꼴)을 미리 만들어 둔다.
    Unsupported(Box<str>),
}

/// 서버가 준 바이트가 그 타입의 형식과 맞지 않는다.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum DecodeError {
    #[error("{}", tr_format!(
        "{type_name} 값의 길이가 맞지 않습니다: {len}바이트",
        "The length of a {type_name} value is not valid: {len} bytes"
    ))]
    BadLength { type_name: &'static str, len: usize },
    #[error("{}", tr!("UTF-8이 아닌 문자열입니다", "The string is not valid UTF-8"))]
    InvalidUtf8,
    #[error("{}", tr_format!("모르는 jsonb 버전입니다: {0}", "Unknown jsonb version: {0}", .0))]
    UnknownJsonbVersion(u8),
    #[error("{}", tr!(
        "numeric 값의 형식이 잘못되었습니다",
        "The format of a numeric value is not valid"
    ))]
    BadNumeric,
    #[error("{}", tr_format!("{0} 값이 범위를 벗어났습니다", "A {0} value is out of range", .0))]
    OutOfRange(&'static str),
    #[error("{}", tr_format!(
        "{type_name} 값의 형식이 잘못되었습니다",
        "The format of a {type_name} value is not valid"
    ))]
    Malformed { type_name: &'static str },
    #[error("{}", tr!("값이 너무 깊이 겹쳐 있습니다", "The value is nested too deeply"))]
    TooDeep,
}

/// 열의 타입 안 어디에든 money가 있는지 본다. 있으면 실행 전에 서버에 소수 자리를 묻는다.
pub(crate) fn needs_money_scale(ty: &Type) -> bool {
    if *ty == Type::MONEY {
        return true;
    }
    match ty.kind() {
        Kind::Array(inner) | Kind::Range(inner) | Kind::Multirange(inner) | Kind::Domain(inner) => {
            needs_money_scale(inner)
        }
        Kind::Composite(fields) => fields.iter().any(|field| needs_money_scale(field.type_())),
        // `Kind`는 갈래가 늘 수 있다(non_exhaustive). 나머지(Simple, Enum, Pseudo 등)는 money가 아니다.
        _ => false,
    }
}

/// `money_scale`은 서버 locale의 money 소수 자리다. `None`이면 money를 해석하지 않는다(타입 이름으로 보인다).
pub(crate) fn decoder_for(ty: &Type, money_scale: Option<u8>) -> Decoder {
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
        Type::INTERVAL => Decoder::Interval,
        Type::TIMETZ => Decoder::TimeTz,
        Type::INET | Type::CIDR => Decoder::Inet,
        Type::MACADDR => Decoder::Shown(Shown::MacAddr),
        Type::MACADDR8 => Decoder::Shown(Shown::MacAddr8),
        Type::BIT | Type::VARBIT => Decoder::Shown(Shown::Bits),
        Type::PG_LSN => Decoder::Shown(Shown::Lsn),
        Type::POINT => Decoder::Shown(Shown::Point),
        Type::LINE => Decoder::Shown(Shown::Line),
        Type::LSEG => Decoder::Shown(Shown::Lseg),
        Type::BOX => Decoder::Shown(Shown::Box),
        Type::PATH => Decoder::Shown(Shown::Path),
        Type::POLYGON => Decoder::Shown(Shown::Polygon),
        Type::CIRCLE => Decoder::Shown(Shown::Circle),
        Type::TS_VECTOR => Decoder::Shown(Shown::TsVector),
        Type::MONEY => {
            money_scale.map_or_else(|| Decoder::Unsupported("(money)".into()), Decoder::Money)
        }
        Type::RECORD => Decoder::Record,
        _ => match ty.kind() {
            // enum의 바이너리 형식은 라벨 문자열이다.
            Kind::Enum(_) => Decoder::Text,
            Kind::Domain(base) => decoder_for(base, money_scale),
            // 안의 타입을 하나라도 해석하지 못하면 바깥도 타입 이름으로 보인다.
            Kind::Array(element) => contain(ty, decoder_for(element, money_scale), |inner| {
                Decoder::Array(Box::new(inner))
            }),
            Kind::Range(bound) => contain(ty, decoder_for(bound, money_scale), |inner| {
                Decoder::Range(Box::new(inner))
            }),
            Kind::Multirange(bound) => contain(ty, decoder_for(bound, money_scale), |inner| {
                Decoder::Multirange(Box::new(inner))
            }),
            Kind::Composite(fields) => {
                let fields: Box<[(u32, Decoder)]> = fields
                    .iter()
                    .map(|field| (field.type_().oid(), decoder_for(field.type_(), money_scale)))
                    .collect();
                if fields
                    .iter()
                    .any(|(_, field)| matches!(field, Decoder::Unsupported(_)))
                {
                    unsupported(ty)
                } else {
                    Decoder::Composite(fields)
                }
            }
            // citext는 확장 타입이라 OID가 정해져 있지 않다. 바이너리 형식은 text와 같다.
            _ if ty.name() == "citext" => Decoder::Text,
            _ => unsupported(ty),
        },
    }
}

fn unsupported(ty: &Type) -> Decoder {
    Decoder::Unsupported(format!("({})", ty.name()).into())
}

/// 안의 디코더로 바깥 디코더를 만든다. 안을 해석하지 못하면 바깥 타입 이름으로 보인다.
fn contain(ty: &Type, inner: Decoder, wrap: impl FnOnce(Decoder) -> Decoder) -> Decoder {
    if matches!(inner, Decoder::Unsupported(_)) {
        unsupported(ty)
    } else {
        wrap(inner)
    }
}

impl Decoder {
    pub(crate) fn kind(&self) -> ColumnKind {
        match self {
            Self::Bool => ColumnKind::Bool,
            Self::Int2 | Self::Int4 | Self::Int8 | Self::Oid => ColumnKind::Int,
            Self::Float4 | Self::Float8 => ColumnKind::Float,
            Self::Numeric | Self::Money(_) => ColumnKind::Decimal,
            Self::Text | Self::Void | Self::Char => ColumnKind::Text,
            Self::Json | Self::Jsonb => ColumnKind::Json,
            Self::Bytea => ColumnKind::Bytes,
            Self::Uuid => ColumnKind::Uuid,
            Self::Date => ColumnKind::Date,
            Self::Time => ColumnKind::Time,
            Self::Timestamp => ColumnKind::Timestamp,
            Self::TimestampTz => ColumnKind::TimestampTz,
            Self::Interval => ColumnKind::Interval,
            Self::TimeTz => ColumnKind::TimeTz,
            Self::Inet => ColumnKind::Inet,
            Self::Array(_) => ColumnKind::Array,
            Self::Range(_) => ColumnKind::Range,
            Self::Multirange(_) => ColumnKind::Multirange,
            Self::Composite(_) | Self::Record => ColumnKind::Composite,
            Self::Shown(_) | Self::Unsupported(_) => ColumnKind::Other,
        }
    }

    /// `raw`가 `None`이면 NULL이다.
    pub(crate) fn decode(&self, raw: Option<&[u8]>) -> Result<Value, DecodeError> {
        self.decode_in(raw, 0)
    }

    /// `depth`는 이 값을 담은 바깥 값(배열·범위·복합)의 수다. 담는 값을 읽을 때 [`MAX_NESTING`]을 넘으면 에러다.
    pub(super) fn decode_in(&self, raw: Option<&[u8]>, depth: u8) -> Result<Value, DecodeError> {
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
                    Moment::Beyond(shown) => Value::Other(shown.into()),
                })
            }
            Self::TimestampTz => {
                let micros = i64::from_be_bytes(fixed(raw, "timestamptz")?);
                Ok(match epoch_micros(micros, "timestamptz")? {
                    Moment::At(micros) => Value::TimestampTz(TimestampTz::from_micros(micros)),
                    Moment::Infinite(shown) => Value::Other(shown.into()),
                    // UTC로 보인다. PC 시간대의 오프셋은 시각 값으로만 구한다.
                    Moment::Beyond(shown) => Value::Other(format!("{shown}+00").into()),
                })
            }
            Self::Void => Ok(Value::Text("".into())),
            Self::Char => Ok(Value::Text(char_text(fixed::<1>(raw, "char")?[0]))),
            Self::Interval => {
                let raw: [u8; 16] = fixed(raw, "interval")?;
                let (micros, rest) = raw.split_at(8);
                let (days, months) = rest.split_at(4);
                Ok(Value::Interval(Interval::new(
                    i32::from_be_bytes(be(months)),
                    i32::from_be_bytes(be(days)),
                    i64::from_be_bytes(be(micros)),
                )))
            }
            Self::TimeTz => {
                let raw: [u8; 12] = fixed(raw, "timetz")?;
                let (micros, zone) = raw.split_at(8);
                let time = Time::from_micros(i64::from_be_bytes(be(micros)))
                    .ok_or(DecodeError::OutOfRange("timetz"))?;
                // 서버는 UTC 서쪽을 +로 보낸다.
                i32::from_be_bytes(be(zone))
                    .checked_neg()
                    .and_then(|offset| TimeTz::new(time, offset))
                    .map(Value::TimeTz)
                    .ok_or(DecodeError::OutOfRange("timetz"))
            }
            Self::Inet => inet(raw).map(Value::Inet),
            Self::Money(scale) => Ok(Value::Decimal(money_text(
                i64::from_be_bytes(fixed(raw, "money")?),
                *scale,
            ))),
            Self::Array(element) => nested::array(element, raw, depth),
            Self::Range(bound) => {
                nested::range(bound, raw, depth).map(|range| Value::Range(Box::new(range)))
            }
            Self::Multirange(bound) => nested::multirange(bound, raw, depth),
            Self::Composite(fields) => nested::composite(fields, raw, depth),
            Self::Record => nested::record(raw, depth),
            Self::Shown(kind) => kind.decode(raw).map(Value::Other),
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

/// 길이가 맞는 조각을 고정 길이 배열로 바꾼다. 부르는 쪽이 `split_at`으로 길이를 맞춰 넘긴다.
fn be<const N: usize>(raw: &[u8]) -> [u8; N] {
    let mut out = [0; N];
    out.copy_from_slice(raw);
    out
}

/// 바이너리 형식: 주소족(2 = IPv4, 3 = IPv6), 접두사 길이, cidr 여부, 주소 길이, 주소.
fn inet(raw: &[u8]) -> Result<Inet, DecodeError> {
    const MALFORMED: DecodeError = DecodeError::Malformed { type_name: "inet" };
    let (&[family, prefix, is_cidr, len], addr) = raw.split_first_chunk::<4>().ok_or(MALFORMED)?;
    let addr = match (family, len, addr) {
        (2, 4, &[a, b, c, d]) => IpAddr::V4(Ipv4Addr::new(a, b, c, d)),
        (3, 16, bytes) => {
            let octets: [u8; 16] = bytes.try_into().map_err(|_| MALFORMED)?;
            IpAddr::V6(Ipv6Addr::from(octets))
        }
        _ => return Err(MALFORMED),
    };
    let kind = if is_cidr == 0 {
        InetKind::Inet
    } else {
        InetKind::Cidr
    };
    Inet::new(addr, prefix, kind).ok_or(MALFORMED)
}

/// money 정수(가장 작은 화폐 단위)를 소수 `scale`자리의 십진 문자열로 바꾼다: `100000, 2` → `1000.00`.
pub(crate) fn money_text(minor: i64, scale: u8) -> Box<str> {
    let digits = minor.unsigned_abs().to_string();
    let scale = usize::from(scale);
    // 정수 부분이 적어도 한 자리가 되도록 앞을 0으로 채운다: 5 → "005"(scale 2)
    let padded = if digits.len() <= scale {
        format!("{}{digits}", "0".repeat(scale + 1 - digits.len()))
    } else {
        digits
    };
    let (integer, fraction) = padded.split_at(padded.len() - scale);
    let sign = if minor < 0 { "-" } else { "" };
    if fraction.is_empty() {
        format!("{sign}{integer}").into()
    } else {
        format!("{sign}{integer}.{fraction}").into()
    }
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
    /// epoch 기준 `i64` 마이크로초에 담기지 않는 시각(294247년 뒤)의 글. 서버 상한은 294276년이다(#75).
    Beyond(String),
}

fn epoch_micros(micros: i64, type_name: &'static str) -> Result<Moment, DecodeError> {
    match micros {
        i64::MAX => Ok(Moment::Infinite("infinity")),
        i64::MIN => Ok(Moment::Infinite("-infinity")),
        _ => match micros.checked_add(PG_EPOCH_MICROS) {
            Some(at) => Ok(Moment::At(at)),
            None => beyond(micros, type_name).map(Moment::Beyond),
        },
    }
}

/// 2000년 기준 마이크로초를 날짜(일 수)와 하루 안 시각으로 나눠 `날짜 시각` 글로 만든다. 일 수는 `i32`에 담긴다.
fn beyond(micros: i64, type_name: &'static str) -> Result<String, DecodeError> {
    let days = i32::try_from(micros.div_euclid(MICROS_PER_DAY))
        .ok()
        .and_then(|days| days.checked_add(PG_EPOCH_DAYS))
        .ok_or(DecodeError::OutOfRange(type_name))?;
    let time = Time::from_micros(micros.rem_euclid(MICROS_PER_DAY))
        .ok_or(DecodeError::OutOfRange(type_name))?;
    Ok(format!("{} {time}", Date::from_days(days)))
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
        .as_chunks::<2>()
        .0
        .iter()
        .all(|pair| numeric_digit(pair.as_slice()).is_some())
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
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use dadb_core::{
        ColumnKind, Date, Inet, InetKind, Interval, Time, TimeTz, Timestamp, TimestampTz, Value,
    };
    use tokio_postgres::types::{Field, Kind, Type};

    use super::{DecodeError, Decoder, decoder_for, money_text, needs_money_scale};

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
    }

    /// 1970년 기준 `i64` 마이크로초에 담기지 않는 시각(294247-01-10 04:00:54.775808부터 서버 상한
    /// 294276-12-31까지)은 글로 보인다. 결과 전체를 에러로 두지 않는다(#75, 21-1).
    #[test]
    fn timestamp_beyond_i64_epoch_shows_text() {
        let raw = |micros: i64| micros.to_be_bytes();
        let last = 9_223_371_331_199_999_999;
        let first_beyond = i64::MAX - 946_684_800_000_000 + 1;

        assert_eq!(
            Decoder::Timestamp.decode(Some(&raw(last))),
            Ok(other("294276-12-31 23:59:59.999999"))
        );
        assert_eq!(
            Decoder::TimestampTz.decode(Some(&raw(last))),
            Ok(other("294276-12-31 23:59:59.999999+00"))
        );
        assert_eq!(
            Decoder::Timestamp.decode(Some(&raw(first_beyond))),
            Ok(other("294247-01-10 04:00:54.775808"))
        );
        // 하나 앞은 시각 값이다.
        assert!(matches!(
            Decoder::Timestamp.decode(Some(&raw(first_beyond - 1))),
            Ok(Value::Timestamp(_))
        ));
    }

    /// 글로 보이는 새 타입(#75, 21-9)은 열 종류가 `Other`이고 배열 안에서도 읽힌다.
    #[test]
    fn shown_types_decode_to_text() {
        let decoder = decoder_for(&Type::MACADDR, None);
        assert_eq!(decoder.kind(), ColumnKind::Other);
        assert_eq!(
            decoder.decode(Some(&[0x08, 0x00, 0x2b, 0x01, 0x02, 0x03])),
            Ok(other("08:00:2b:01:02:03"))
        );
        for ty in [
            Type::MACADDR8,
            Type::BIT,
            Type::VARBIT,
            Type::PG_LSN,
            Type::POINT,
            Type::LINE,
            Type::LSEG,
            Type::BOX,
            Type::PATH,
            Type::POLYGON,
            Type::CIRCLE,
            Type::TS_VECTOR,
        ] {
            assert!(
                matches!(decoder_for(&ty, None), Decoder::Shown(_)),
                "{}",
                ty.name()
            );
        }
        assert_eq!(
            decoder_for(&Type::MACADDR_ARRAY, None).kind(),
            ColumnKind::Array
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

        assert_eq!(decoder_for(&domain, None).kind(), ColumnKind::Int);
        assert_eq!(
            decoder_for(&domain, None).decode(Some(&5_i32.to_be_bytes())),
            Ok(Value::Int(5))
        );
        assert_eq!(decoder_for(&mood, None).kind(), ColumnKind::Text);
        assert_eq!(
            decoder_for(&mood, None).decode(Some(b"happy")),
            Ok(Value::Text("happy".into()))
        );
        assert_eq!(decoder_for(&citext, None).kind(), ColumnKind::Text);
    }

    #[test]
    fn char_high_bit_is_octal() {
        let char_of = |raw: &[u8]| decoder_for(&Type::CHAR, None).decode(Some(raw));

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
        let decoder = decoder_for(&Type::TSQUERY, None);

        assert_eq!(decoder.kind(), ColumnKind::Other);
        assert_eq!(decoder.decode(Some(&[0; 6])), Ok(other("(tsquery)")));
    }

    #[test]
    fn interval_parts_are_read() {
        let mut raw = Vec::new();
        raw.extend(14_706_500_000_i64.to_be_bytes());
        raw.extend(3_i32.to_be_bytes());
        raw.extend(14_i32.to_be_bytes());
        let decoder = decoder_for(&Type::INTERVAL, None);

        assert_eq!(decoder.kind(), ColumnKind::Interval);
        assert_eq!(
            decoder.decode(Some(&raw)),
            Ok(Value::Interval(Interval::new(14, 3, 14_706_500_000)))
        );
        assert_eq!(
            decoder.decode(Some(&raw[..12])),
            Err(DecodeError::BadLength {
                type_name: "interval",
                len: 12
            })
        );
    }

    #[test]
    fn timetz_zone_is_west_of_utc() {
        let mut raw = Vec::new();
        raw.extend(43_200_000_000_i64.to_be_bytes());
        // 서버는 UTC 서쪽을 +로 보낸다. +09:00은 -32400이다.
        raw.extend((-32_400_i32).to_be_bytes());
        let decoder = decoder_for(&Type::TIMETZ, None);
        let noon = Time::from_hms_micro(12, 0, 0, 0).unwrap();

        assert_eq!(decoder.kind(), ColumnKind::TimeTz);
        assert_eq!(
            decoder.decode(Some(&raw)),
            Ok(Value::TimeTz(TimeTz::new(noon, 32_400).unwrap()))
        );
        assert_eq!(
            decoder.decode(Some(&raw[..8])),
            Err(DecodeError::BadLength {
                type_name: "timetz",
                len: 8
            })
        );
    }

    #[test]
    fn inet_and_cidr_are_read() {
        let inet = decoder_for(&Type::INET, None);
        let cidr = decoder_for(&Type::CIDR, None);
        let mut v6 = vec![3, 32, 1, 16, 0x20, 0x01, 0x0d, 0xb8];
        v6.extend([0; 12]);

        assert_eq!(inet.kind(), ColumnKind::Inet);
        assert_eq!(
            inet.decode(Some(&[2, 24, 0, 4, 192, 168, 1, 5])),
            Ok(Value::Inet(
                Inet::new(
                    IpAddr::V4(Ipv4Addr::new(192, 168, 1, 5)),
                    24,
                    InetKind::Inet
                )
                .unwrap()
            ))
        );
        assert_eq!(
            cidr.decode(Some(&v6)),
            Ok(Value::Inet(
                Inet::new(
                    IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0)),
                    32,
                    InetKind::Cidr
                )
                .unwrap()
            ))
        );
        let malformed = Err(DecodeError::Malformed { type_name: "inet" });
        assert_eq!(inet.decode(Some(&[2, 33, 0, 4, 1, 2, 3, 4])), malformed);
        assert_eq!(inet.decode(Some(&[2, 32, 0, 4, 1, 2, 3])), malformed);
        assert_eq!(inet.decode(Some(&[2, 32, 0, 16, 1, 2, 3, 4])), malformed);
        assert_eq!(inet.decode(Some(&[9, 32, 0, 4, 1, 2, 3, 4])), malformed);
    }

    #[test]
    fn money_uses_given_scale() {
        assert_eq!(&*money_text(100_000, 2), "1000.00");
        assert_eq!(&*money_text(-5, 2), "-0.05");
        assert_eq!(&*money_text(1000, 0), "1000");
        assert_eq!(&*money_text(i64::MIN, 2), "-92233720368547758.08");

        let with_scale = decoder_for(&Type::MONEY, Some(2));
        assert_eq!(with_scale.kind(), ColumnKind::Decimal);
        assert_eq!(
            with_scale.decode(Some(&100_000_i64.to_be_bytes())),
            Ok(decimal("1000.00"))
        );
        assert_eq!(
            decoder_for(&Type::MONEY, None).decode(Some(&100_000_i64.to_be_bytes())),
            Ok(other("(money)"))
        );
    }

    #[test]
    fn money_scale_is_needed_anywhere_inside() {
        let pair = Type::new(
            "pair".into(),
            99_996,
            Kind::Composite(vec![
                Field::new("a".into(), Type::INT4),
                Field::new("b".into(), Type::MONEY),
            ]),
            "public".into(),
        );
        let price = Type::new(
            "price".into(),
            99_995,
            Kind::Domain(Type::MONEY),
            "public".into(),
        );

        assert!(needs_money_scale(&Type::MONEY));
        assert!(needs_money_scale(&Type::MONEY_ARRAY));
        assert!(needs_money_scale(&pair));
        assert!(needs_money_scale(&price));
        assert!(!needs_money_scale(&Type::INT4));
        assert!(!needs_money_scale(&Type::INT4_ARRAY));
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
            Decoder::Interval,
            Decoder::TimeTz,
            Decoder::Inet,
            Decoder::Money(2),
            Decoder::Array(Box::new(Decoder::Int4)),
            Decoder::Range(Box::new(Decoder::Int4)),
            Decoder::Multirange(Box::new(Decoder::Int4)),
            Decoder::Composite(Box::new([(23, Decoder::Int4)])),
            Decoder::Record,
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
