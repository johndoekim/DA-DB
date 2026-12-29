//! 묶음의 열 벡터에서 값을 꺼내 core의 [`Value`]로 바꾼다.
//!
//! 벡터는 엔진의 메모리를 그대로 가리킨다. 묶음([`Chunk`])을 빌린 동안만 읽고, 값은 모두 옮겨 온다. 중첩 값(목록, 구조체, 맵)은
//! 엔진이 쓰는 글([`crate::text`])로 만든다.

use std::ffi::c_void;
use std::fmt::Write as _;
use std::marker::PhantomData;

use dadb_core::{Date, FixedOffset, Interval, Time, TimeTz, Timestamp, TimestampTz, Value};

use crate::engine::Chunk;
use crate::ffi::{Api, Handle, ListEntry, RawInterval, RawString};
use crate::kind::{Kind, Unit, Width};
use crate::text;

/// 구조체 안에 들어 있는 글의 최대 길이.
const INLINE_BYTES: usize = 12;

/// `TIMETZ`의 오프셋이 놓인 비트 수와, 거기에 더해 둔 값(15:59:59).
const OFFSET_BITS: u32 = 24;
const MAX_OFFSET_SECONDS: i64 = 16 * 60 * 60 - 1;

const NANOS_PER_MICRO: i64 = 1_000;
const NANOS_PER_DAY: i64 = 86_400 * 1_000_000_000;

/// 열 하나의 값들. 묶음을 빌린다.
pub(crate) struct Column<'c> {
    kind: &'c Kind,
    data: *const c_void,
    /// 값이 있는 행의 비트. 비어 있으면 모두 있다.
    validity: *const u64,
    /// 목록과 배열은 원소, 구조체와 공용체는 칸마다 하나.
    children: Vec<Column<'c>>,
    _chunk: PhantomData<&'c ()>,
}

impl<'c> Column<'c> {
    /// `chunk`의 모든 열. `kinds`는 그 열들의 타입이다.
    pub(crate) fn all(chunk: &'c Chunk, kinds: &'c [Kind]) -> Vec<Self> {
        (0..)
            .zip(kinds)
            .map(|(index, kind)| Self::of(chunk.engine().api(), chunk.vector(index), kind))
            .collect()
    }

    fn of(api: &Api, vector: Handle, kind: &'c Kind) -> Self {
        // SAFETY: 살아 있는 묶음의 벡터다.
        let (data, validity) = unsafe {
            (
                (api.vector_get_data)(vector).cast_const(),
                (api.vector_get_validity)(vector).cast_const(),
            )
        };
        // SAFETY: 아래 두 함수는 목록과 맵의 벡터에만, 배열의 벡터에만 부른다.
        let items = || unsafe { (api.list_vector_get_child)(vector) };
        // SAFETY: 위와 같다.
        let elements = || unsafe { (api.array_vector_get_child)(vector) };
        // SAFETY: 구조체, 공용체, 맵이 든 구조체의 벡터에만 부르고, `index`는 그 칸의 수보다 작다.
        let part = |vector: Handle, index: usize| unsafe {
            (api.struct_vector_get_child)(vector, index as u64)
        };
        let children = match kind {
            Kind::List(item) => vec![Self::of(api, items(), item)],
            Kind::Array(item, _) => vec![Self::of(api, elements(), item)],
            Kind::Struct(fields) => fields
                .iter()
                .enumerate()
                .map(|(index, (_, kind))| Self::of(api, part(vector, index), kind))
                .collect(),
            // 맵은 (열쇠, 값) 구조체의 목록이다.
            Kind::Map(entry) => {
                let pairs = items();
                vec![
                    Self::of(api, part(pairs, 0), &entry.0),
                    Self::of(api, part(pairs, 1), &entry.1),
                ]
            }
            // 공용체의 첫 칸은 어느 갈래인지다.
            Kind::Union(members) => {
                std::iter::once(Self::of(api, part(vector, 0), &Kind::Int(Width::U8)))
                    .chain(
                        members
                            .iter()
                            .enumerate()
                            .map(|(index, (_, kind))| Self::of(api, part(vector, index + 1), kind)),
                    )
                    .collect()
            }
            _ => Vec::new(),
        };
        Self {
            kind,
            data,
            validity,
            children,
            _chunk: PhantomData,
        }
    }

    fn is_null(&self, row: usize) -> bool {
        if self.validity.is_null() {
            return false;
        }
        // SAFETY: 비트 지도는 벡터의 행 수만큼 있고 `row`는 그 안이다.
        let bits = unsafe { self.validity.add(row / 64).read() };
        bits & (1 << (row % 64)) == 0
    }

    /// `row`번째 자리의 원래 값.
    ///
    /// # Safety
    ///
    /// `T`가 이 열의 타입이 벡터에 놓인 모양과 같고, `row`가 벡터의 행 수보다 작아야 한다.
    unsafe fn at<T: Copy>(&self, row: usize) -> T {
        // SAFETY: 부르는 쪽이 보장한다. 128비트 정수의 정렬이 엔진과 다를 수 있어 정렬을 믿지 않는다.
        unsafe { self.data.cast::<T>().add(row).read_unaligned() }
    }

    /// 글이나 바이트열. 묶음이 살아 있는 동안 유효하다.
    fn bytes(&self, row: usize) -> &'c [u8] {
        // SAFETY: 글과 바이트열의 벡터는 이 구조체로 놓인다. 짧은 글은 구조체 안을, 긴 글은 묶음이 든 메모리를 가리킨다.
        unsafe {
            let raw = self.data.cast::<RawString>().add(row);
            let length = (&raw const (*raw).length).read_unaligned() as usize;
            let inline = (&raw const (*raw).rest).cast::<u8>();
            let start = if length <= INLINE_BYTES {
                inline
            } else {
                inline.add(4).cast::<*const u8>().read_unaligned()
            };
            std::slice::from_raw_parts(start, length)
        }
    }

    fn list(&self, row: usize) -> std::ops::Range<usize> {
        // SAFETY: 목록과 맵의 벡터는 이 구조체로 놓인다.
        let entry: ListEntry = unsafe { self.at(row) };
        let start = usize::try_from(entry.offset).unwrap_or(0);
        start..start + usize::try_from(entry.length).unwrap_or(0)
    }

    /// 정수. 부호 없는 128비트만 `i128`을 넘을 수 있어 따로 다룬다.
    fn int(&self, row: usize, width: Width) -> Result<i128, u128> {
        // SAFETY: `width`는 엔진이 알려 준 크기다.
        unsafe {
            Ok(match width {
                Width::I8 => i128::from(self.at::<i8>(row)),
                Width::I16 => i128::from(self.at::<i16>(row)),
                Width::I32 => i128::from(self.at::<i32>(row)),
                Width::I64 => i128::from(self.at::<i64>(row)),
                Width::I128 => self.at::<i128>(row),
                Width::U8 => i128::from(self.at::<u8>(row)),
                Width::U16 => i128::from(self.at::<u16>(row)),
                Width::U32 => i128::from(self.at::<u32>(row)),
                Width::U64 => i128::from(self.at::<u64>(row)),
                Width::U128 => {
                    let value = self.at::<u128>(row);
                    return i128::try_from(value).map_err(|_| value);
                }
            })
        }
    }

    /// `row`번째 값.
    pub(crate) fn value(&self, row: usize) -> Value {
        if self.is_null(row) {
            return Value::Null;
        }
        match self.kind {
            Kind::Null => Value::Null,
            // SAFETY: 참거짓은 한 바이트다. `bool`로 읽지 않아 0과 1이 아닌 값도 안전하다.
            Kind::Bool => Value::Bool(unsafe { self.at::<u8>(row) } != 0),
            Kind::Int(width) => match self.int(row, *width) {
                Ok(value) if self.is_wide() => Value::Decimal(value.to_string().into()),
                Ok(value) => i64::try_from(value)
                    .map_or_else(|_| Value::Decimal(value.to_string().into()), Value::Int),
                Err(value) => Value::Decimal(value.to_string().into()),
            },
            // SAFETY: 엔진이 알려 준 타입이다.
            Kind::Float => Value::Float(widen(unsafe { self.at(row) })),
            // SAFETY: 위와 같다.
            Kind::Double => Value::Float(unsafe { self.at(row) }),
            Kind::Decimal { scale, width, .. } => {
                let digits = self.int(row, *width).unwrap_or_default();
                Value::Decimal(decimal(digits, *scale).into())
            }
            Kind::Bignum => bignum(self.bytes(row)).map_or_else(
                || Value::Other("(BIGNUM)".into()),
                |text| Value::Decimal(text.into()),
            ),
            Kind::Text => text_or_bytes(self.bytes(row), Value::Text),
            Kind::Json => text_or_bytes(self.bytes(row), Value::Json),
            Kind::Blob => Value::Bytes(self.bytes(row).into()),
            Kind::Bit => Value::Other(bits(self.bytes(row)).into()),
            Kind::Uuid => {
                // SAFETY: 위와 같다. 엔진은 크기로 견주려고 맨 위 비트를 뒤집어 둔다.
                let stored = unsafe { self.at::<u128>(row) };
                Value::Uuid((stored ^ (1 << 127)).to_be_bytes())
            }
            // SAFETY: 위와 같다.
            Kind::Date => date(unsafe { self.at(row) }),
            Kind::Time(unit) => {
                // SAFETY: 위와 같다.
                let raw: i64 = unsafe { self.at(row) };
                let time = match unit {
                    Unit::Nanos => Time::from_nanos(raw),
                    _ => Time::from_micros(raw),
                };
                time.map_or_else(|| Value::Other(raw.to_string().into()), Value::Time)
            }
            // SAFETY: 위와 같다.
            Kind::TimeTz => time_tz(unsafe { self.at(row) }),
            Kind::Timestamp(unit) => {
                // SAFETY: 위와 같다.
                match moment(unsafe { self.at(row) }, *unit) {
                    Ok((days, time)) => Timestamp::new(days, time).map(Value::Timestamp),
                    Err(text) => Some(Value::Other(text.into())),
                }
                .unwrap_or_else(|| self.unread())
            }
            Kind::TimestampTz(unit) => {
                // SAFETY: 위와 같다.
                match moment(unsafe { self.at(row) }, *unit) {
                    Ok((days, time)) => TimestampTz::from_utc(days, time).map(Value::TimestampTz),
                    Err(text) => Some(Value::Other(text.into())),
                }
                .unwrap_or_else(|| self.unread())
            }
            Kind::Interval => {
                // SAFETY: 위와 같다.
                let raw: RawInterval = unsafe { self.at(row) };
                Value::Interval(Interval::new(raw.months, raw.days, raw.micros))
            }
            Kind::Enum { labels, width, .. } => {
                let index = self.int(row, *width).unwrap_or(-1);
                usize::try_from(index)
                    .ok()
                    .and_then(|index| labels.get(index))
                    .map_or_else(|| self.unread(), |label| Value::Text(label.clone()))
            }
            Kind::List(_) | Kind::Array(..) | Kind::Struct(_) | Kind::Map(_) | Kind::Union(_) => {
                let mut out = String::new();
                self.write(row, &mut out);
                Value::Other(out.into())
            }
            Kind::Unread(_) => self.unread(),
        }
    }

    /// 열 전체를 소수로 다루는 정수 타입인지. 행마다 값 종류가 달라지지 않게 한다.
    fn is_wide(&self) -> bool {
        matches!(self.kind, Kind::Int(Width::U64 | Width::I128 | Width::U128))
    }

    /// 읽지 않은 값 자리에 보일 타입 이름.
    fn unread(&self) -> Value {
        Value::Other(format!("({})", self.kind).into())
    }

    /// 중첩 값 안의 값을 엔진이 쓰는 모양으로 쓴다.
    fn write(&self, row: usize, out: &mut String) {
        if self.is_null(row) {
            out.push_str("NULL");
            return;
        }
        let items = |out: &mut String, rows: std::ops::Range<usize>, child: &Self| {
            out.push('[');
            for (index, row) in rows.enumerate() {
                separate(index, out);
                child.write(row, out);
            }
            out.push(']');
        };
        match (self.kind, self.children.as_slice()) {
            // JSON의 목록은 그대로 JSON으로 읽히게 쓴다.
            (Kind::List(item), [child]) if matches!(**item, Kind::Json) => {
                out.push('[');
                for (index, row) in self.list(row).enumerate() {
                    separate(index, out);
                    match child.value(row) {
                        Value::Null => out.push_str("NULL"),
                        value => value.write_plain(out, &FixedOffset::UTC),
                    }
                }
                out.push(']');
            }
            (Kind::List(_), [child]) => items(out, self.list(row), child),
            (Kind::Array(_, size), [child]) => {
                let size = usize::try_from(*size).unwrap_or(0);
                items(out, row * size..(row + 1) * size, child);
            }
            (Kind::Struct(fields), children) => {
                // 칸에 이름이 없으면(`ROW(1, 2)`) 값만 괄호로 묶는다.
                let named = fields.iter().any(|(name, _)| !name.is_empty());
                out.push(if named { '{' } else { '(' });
                for (index, ((name, _), child)) in fields.iter().zip(children).enumerate() {
                    separate(index, out);
                    if named {
                        text::write_quoted(name, out);
                        out.push_str(": ");
                    }
                    child.write(row, out);
                }
                out.push(if named { '}' } else { ')' });
            }
            (Kind::Map(_), [keys, values]) => {
                out.push('{');
                for (index, row) in self.list(row).enumerate() {
                    separate(index, out);
                    keys.write(row, out);
                    out.push('=');
                    values.write(row, out);
                }
                out.push('}');
            }
            (Kind::Union(_), [tag, members @ ..]) => {
                // SAFETY: 갈래 번호는 부호 없는 한 바이트다.
                let tag = usize::from(unsafe { tag.at::<u8>(row) });
                match members.get(tag) {
                    Some(member) => member.write(row, out),
                    None => out.push_str("NULL"),
                }
            }
            (Kind::Float, _) => {
                // SAFETY: 엔진이 알려 준 타입이다.
                let value: f32 = unsafe { self.at(row) };
                out.push_str(&text::float(&value.to_string(), &format!("{value:e}")));
            }
            (Kind::Double, _) => {
                // SAFETY: 위와 같다.
                let value: f64 = unsafe { self.at(row) };
                out.push_str(&text::float(&value.to_string(), &format!("{value:e}")));
            }
            (Kind::Interval, _) => {
                // SAFETY: 위와 같다.
                let raw: RawInterval = unsafe { self.at(row) };
                text::write_text(&text::interval(raw.months, raw.days, raw.micros), out);
            }
            (Kind::Blob, _) => text::write_text(&text::blob(self.bytes(row)), out),
            _ => {
                let mut plain = String::new();
                self.value(row).write_plain(&mut plain, &FixedOffset::UTC);
                if matches!(self.kind, Kind::Date | Kind::Timestamp(_)) {
                    plain = text::moment(plain);
                }
                text::write_text(&plain, out);
            }
        }
    }
}

fn separate(index: usize, out: &mut String) {
    if index > 0 {
        out.push_str(", ");
    }
}

/// 글이면 `make`로, UTF-8이 아니면 바이트로 둔다.
fn text_or_bytes(raw: &[u8], make: impl FnOnce(Box<str>) -> Value) -> Value {
    std::str::from_utf8(raw).map_or_else(|_| Value::Bytes(raw.into()), |text| make(text.into()))
}

/// `f32`를 가장 짧은 십진 표기 그대로 넓힌다. 그냥 넓히면 `0.1`이 `0.10000000149011612`로 보인다.
fn widen(value: f32) -> f64 {
    value.to_string().parse().unwrap_or(f64::from(value))
}

/// 소수점 아래 `scale`자리인 수를 글로 쓴다.
fn decimal(digits: i128, scale: u8) -> String {
    let scale = usize::from(scale);
    let sign = if digits < 0 { "-" } else { "" };
    let digits = digits.unsigned_abs().to_string();
    if scale == 0 {
        return format!("{sign}{digits}");
    }
    let padded = format!("{digits:0>width$}", width = scale + 1);
    let (whole, fraction) = padded.split_at(padded.len() - scale);
    format!("{sign}{whole}.{fraction}")
}

/// 자릿수에 한도가 없는 정수. 앞 세 바이트가 길이이고(맨 위 비트가 1이면 0 이상), 음수는 모든 비트를 뒤집어 둔다.
fn bignum(raw: &[u8]) -> Option<String> {
    const HEADER: usize = 3;
    /// 한 번에 나누는 크기. 아홉 자리다.
    const BASE: u64 = 1_000_000_000;
    let negative = raw.first()? & 0x80 == 0;
    let mut digits: Vec<u8> = raw
        .get(HEADER..)?
        .iter()
        .map(|&byte| if negative { !byte } else { byte })
        .collect();
    let mut parts = Vec::new();
    while digits.iter().any(|&digit| digit != 0) {
        let mut rest = 0_u64;
        for digit in &mut digits {
            let value = (rest << 8) | u64::from(*digit);
            *digit = u8::try_from(value / BASE).ok()?;
            rest = value % BASE;
        }
        parts.push(rest);
    }
    let mut out = String::from(if negative { "-" } else { "" });
    let Some(first) = parts.pop() else {
        return Some("0".into());
    };
    let _ = write!(out, "{first}");
    for part in parts.iter().rev() {
        let _ = write!(out, "{part:09}");
    }
    Some(out)
}

/// 비트열. 첫 바이트가 앞에서 버릴 비트 수다.
fn bits(raw: &[u8]) -> String {
    let Some((&padding, bytes)) = raw.split_first() else {
        return String::new();
    };
    bytes
        .iter()
        .flat_map(|byte| (0..8).rev().map(move |bit| byte >> bit & 1))
        .skip(usize::from(padding))
        .map(|bit| if bit == 1 { '1' } else { '0' })
        .collect()
}

/// 엔진은 가장 큰 값과 그 음수를 무한대로 쓴다.
fn date(days: i32) -> Value {
    match days {
        i32::MAX => Value::Other("infinity".into()),
        days if days == -i32::MAX => Value::Other("-infinity".into()),
        days => Value::Date(Date::from_days(days)),
    }
}

/// 날짜와 시각. 무한대면 그 글을 돌려준다.
fn moment(raw: i64, unit: Unit) -> Result<(Date, Time), &'static str> {
    if raw == i64::MAX {
        return Err("infinity");
    }
    if raw == -i64::MAX {
        return Err("-infinity");
    }
    let per_unit = match unit {
        Unit::Seconds => NANOS_PER_MICRO * 1_000_000,
        Unit::Millis => NANOS_PER_MICRO * 1_000,
        Unit::Micros => NANOS_PER_MICRO,
        Unit::Nanos => 1,
    };
    let per_day = NANOS_PER_DAY / per_unit;
    // 가장 먼 날짜도 `i32` 일 수 안이다(초 단위의 값은 엔진이 그 안으로 막는다).
    let days = i32::try_from(raw.div_euclid(per_day)).map_err(|_| "(out of range)")?;
    let time = Time::from_nanos(raw.rem_euclid(per_day) * per_unit).ok_or("(out of range)")?;
    Ok((Date::from_days(days), time))
}

fn time_tz(raw: u64) -> Value {
    let micros = i64::try_from(raw >> OFFSET_BITS).unwrap_or(i64::MAX);
    let stored = i64::try_from(raw & ((1 << OFFSET_BITS) - 1)).unwrap_or(0);
    i32::try_from(MAX_OFFSET_SECONDS - stored)
        .ok()
        .and_then(|offset| TimeTz::new(Time::from_micros(micros)?, offset))
        .map_or_else(|| Value::Other(format!("({raw})").into()), Value::TimeTz)
}
