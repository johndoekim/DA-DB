//! 결과 셀 하나의 값과 날짜·시간 타입.
//!
//! 값은 DB에서 받은 타입 그대로 두고, 화면에 그릴 때만 [`Value::display_text`]로 문자열로 바꾼다.

use std::fmt::{self, Write as _};

use unicode_segmentation::UnicodeSegmentation as _;

mod interval;
mod nested;
mod network;
mod order;
mod style;
mod view;
mod zone;

pub use interval::Interval;
pub use nested::{Array, ArrayDim, Range, RangeBound};
pub use network::{Inet, InetKind};
pub use order::compare_values;
pub(crate) use order::{compare_decimal_text, compare_float, is_finite_decimal, order_text};
pub use style::{DateStyle, DigitGrouping, DisplayFormat};
pub use view::{
    ShownValue, VIEW_LIMITS, ValueSize, ValueView, ViewFormat, ViewLimits, cut_long_line, hex_dump,
    pretty_json, pretty_xml,
};
pub(crate) use zone::local_instant;
use zone::write_offset;
pub use zone::{FixedOffset, UtcOffsetSource};

/// 하루의 마이크로초 수.
pub(crate) const MICROS_PER_DAY: i64 = 86_400_000_000;
const MICROS_PER_SECOND: i64 = 1_000_000;
const NANOS_PER_MICRO: i64 = 1_000;
const NANOS_PER_SECOND: i64 = MICROS_PER_SECOND * NANOS_PER_MICRO;
/// 100나노초 눈금 하나의 나노초. SQL Server의 시각은 이 눈금까지 잰다.
const NANOS_PER_TICK: i64 = 100;

/// 결과 셀 하나의 값.
///
/// 셀 수가 많으므로(10만 행 × 20열 = 200만) 한 값을 24바이트 이하로 둔다.
/// 만든 뒤 바뀌지 않으므로 문자열과 바이트는 `Box`로 들고 있는다.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// SQL `NULL`.
    Null,
    /// 불린.
    Bool(bool),
    /// 64비트 정수. 여기에 들어가지 않는 정수는 [`Value::Decimal`]로 넣는다.
    Int(i64),
    /// 64비트 실수. `NaN`과 무한대도 담는다.
    Float(f64),
    /// 정밀도를 지키려고 문자열로 둔 소수. DB의 출력 형식과 같은 문자열이다(드라이버가 바이너리에서
    /// 만들기도 한다).
    Decimal(Box<str>),
    /// 문자열.
    Text(Box<str>),
    /// 바이트열.
    Bytes(Box<[u8]>),
    /// 날짜.
    Date(Date),
    /// 하루 안의 시각.
    Time(Time),
    /// 시간대 없는 날짜와 시각.
    Timestamp(Timestamp),
    /// UTC 기준 날짜와 시각.
    TimestampTz(TimestampTz),
    /// 시간대 오프셋이 붙은 하루 안의 시각. 오프셋은 값에 든 그대로 보인다.
    TimeTz(TimeTz),
    /// 시간 간격.
    Interval(Interval),
    /// 네트워크 주소.
    Inet(Inet),
    /// 배열.
    Array(Box<Array>),
    /// 범위.
    Range(Box<Range>),
    /// 다중 범위(범위 목록).
    Multirange(Box<[Range]>),
    /// 복합 타입(행) 값. 필드 순서대로 담는다.
    Composite(Box<[Value]>),
    /// JSON 문서를 DB가 준 문자열 그대로.
    Json(Box<str>),
    /// UUID 16바이트.
    Uuid([u8; 16]),
    /// 따로 다루지 않는 타입(macaddr, tsvector 등)의 표시 문자열. 드라이버가 만든다. 바이너리로 받는
    /// 드라이버는 DB가 만든 문자열을 얻을 수 없어 `(macaddr)`처럼 타입 이름을 넣기도 한다.
    Other(Box<str>),
}

impl Value {
    /// 이 값이 메모리에서 차지하는 대략의 바이트: 값 자리(`size_of::<Value>()`)에 문자열·바이트열 길이와 중첩 값의
    /// 크기를 더한다. 할당기의 여유와 배열 차원 정보는 세지 않는다. 결과 전체 메모리 상한을 셀 때 쓴다(#62).
    #[must_use]
    pub fn approx_bytes(&self) -> usize {
        let heap = match self {
            Self::Null
            | Self::Bool(_)
            | Self::Int(_)
            | Self::Float(_)
            | Self::Date(_)
            | Self::Time(_)
            | Self::Timestamp(_)
            | Self::TimestampTz(_)
            | Self::TimeTz(_)
            | Self::Interval(_)
            | Self::Inet(_)
            | Self::Uuid(_) => 0,
            Self::Decimal(text) | Self::Text(text) | Self::Json(text) | Self::Other(text) => {
                text.len()
            }
            Self::Bytes(bytes) => bytes.len(),
            Self::Array(array) => array.elements().iter().map(Self::approx_bytes).sum(),
            Self::Range(range) => range_bytes(range),
            Self::Multirange(ranges) => ranges.iter().map(range_bytes).sum(),
            Self::Composite(fields) => fields.iter().map(Self::approx_bytes).sum(),
        };
        size_of::<Self>() + heap
    }

    /// 셀에 보여 줄 문자열을 만든다.
    ///
    /// 문자열, 소수, JSON, 바이트처럼 길이가 정해지지 않은 값은 `max_chars`글자(`char` 개수)까지만
    /// 보여 주고 뒤에 `…`를 붙인다. 줄바꿈과 탭 같은 제어 문자는 공백 하나로 바꾼다.
    ///
    /// [`Value::TimestampTz`]는 `zone`이 알려 주는 그 시각의 오프셋으로 바꿔 보이고 끝에 오프셋을 붙인다
    /// (`2026-11-21 11:02:53+09`). 값에 오프셋이 들었으면 그 오프셋으로 보인다.
    #[must_use]
    pub fn display_text(&self, max_chars: usize, zone: &dyn UtcOffsetSource) -> String {
        match self {
            Self::Null => "NULL".to_owned(),
            Self::Bool(value) => value.to_string(),
            Self::Int(value) => value.to_string(),
            Self::Float(value) => display_float(*value),
            Self::Decimal(text) | Self::Text(text) | Self::Json(text) | Self::Other(text) => {
                display_str(text, max_chars)
            }
            Self::Bytes(bytes) => display_bytes(bytes, max_chars),
            Self::Date(date) => date.to_string(),
            Self::Time(time) => time.to_string(),
            Self::Timestamp(timestamp) => timestamp.to_string(),
            Self::TimestampTz(timestamp) => timestamp.display_in(zone).to_string(),
            Self::Uuid(bytes) => display_uuid(bytes),
            Self::TimeTz(time) => time.to_string(),
            Self::Interval(interval) => interval.to_string(),
            Self::Inet(inet) => inet.to_string(),
            Self::Array(_) | Self::Range(_) | Self::Multirange(_) | Self::Composite(_) => {
                nested::display_container(self, max_chars, zone)
            }
        }
    }

    /// 자르지 않은 값 글자를 `out` 뒤에 쓴다. 복사와 CSV 내보내기에 쓴다.
    ///
    /// [`Value::display_text`]와 같은 모양이지만 자르지 않고 제어 문자도 그대로 둔다. NULL은 아무것도
    /// 쓰지 않는다. [`Value::TimestampTz`]는 `zone`의 오프셋으로 쓴다.
    pub fn write_plain(&self, out: &mut String, zone: &dyn UtcOffsetSource) {
        // String에 쓰기는 실패하지 않는다.
        let _ = match self {
            Self::Null => Ok(()),
            Self::Bool(value) => write!(out, "{value}"),
            Self::Int(value) => write!(out, "{value}"),
            Self::Float(value) => {
                out.push_str(&display_float(*value));
                Ok(())
            }
            Self::Decimal(text) | Self::Text(text) | Self::Json(text) | Self::Other(text) => {
                out.push_str(text);
                Ok(())
            }
            Self::Bytes(bytes) => {
                out.reserve(2 + bytes.len() * 2);
                out.push_str("\\x");
                bytes.iter().for_each(|&byte| push_hex(out, byte));
                Ok(())
            }
            Self::Date(date) => write!(out, "{date}"),
            Self::Time(time) => write!(out, "{time}"),
            Self::Timestamp(timestamp) => write!(out, "{timestamp}"),
            Self::TimestampTz(timestamp) => write!(out, "{}", timestamp.display_in(zone)),
            Self::Uuid(bytes) => {
                out.push_str(&display_uuid(bytes));
                Ok(())
            }
            Self::TimeTz(time) => write!(out, "{time}"),
            Self::Interval(interval) => write!(out, "{interval}"),
            Self::Inet(inet) => write!(out, "{inet}"),
            Self::Array(_) | Self::Range(_) | Self::Multirange(_) | Self::Composite(_) => {
                nested::write_container(out, self, zone, usize::MAX)
            }
        };
    }

    /// PostgreSQL 출력 함수가 내는 글자를 쓴다. 배열·범위·복합 값 안의 원소를 쓸 때 쓴다.
    ///
    /// [`Value::display_text`]와 달리 자르지 않고 제어 문자도 그대로 둔다. 불린은 `t`/`f`다(최상위 표시는
    /// `true`/`false`). `limit`은 안에 든 배열·복합 값의 원소 하나를 만들 때의 최대 글자 수다.
    pub(crate) fn write_output_text(
        &self,
        w: &mut dyn fmt::Write,
        zone: &dyn UtcOffsetSource,
        limit: usize,
    ) -> fmt::Result {
        match self {
            Self::Null => Ok(()),
            Self::Bool(value) => w.write_str(if *value { "t" } else { "f" }),
            Self::Int(value) => write!(w, "{value}"),
            Self::Float(value) => w.write_str(&display_float(*value)),
            Self::Decimal(text) | Self::Text(text) | Self::Json(text) | Self::Other(text) => {
                w.write_str(text)
            }
            Self::Bytes(bytes) => {
                w.write_str("\\x")?;
                bytes.iter().try_for_each(|&byte| {
                    w.write_char(char::from(HEX_DIGITS[usize::from(byte >> 4)]))?;
                    w.write_char(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]))
                })
            }
            Self::Date(date) => write!(w, "{date}"),
            Self::Time(time) => write!(w, "{time}"),
            Self::Timestamp(timestamp) => write!(w, "{timestamp}"),
            Self::TimestampTz(timestamp) => write!(w, "{}", timestamp.display_in(zone)),
            Self::Uuid(bytes) => w.write_str(&display_uuid(bytes)),
            Self::TimeTz(time) => write!(w, "{time}"),
            Self::Interval(interval) => write!(w, "{interval}"),
            Self::Inet(inet) => write!(w, "{inet}"),
            Self::Array(_) | Self::Range(_) | Self::Multirange(_) | Self::Composite(_) => {
                nested::write_container(w, self, zone, limit)
            }
        }
    }
}

/// 날짜. 1970-01-01부터의 일 수로 둔다.
///
/// 연도는 천문 연도(0년 = 기원전 1년)로 다루고, 그레고리력을 과거로 늘려 계산한다(PostgreSQL과 같다).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Date(i32);

impl Date {
    /// 1970-01-01부터의 일 수로 만든다.
    #[must_use]
    pub const fn from_days(days: i32) -> Self {
        Self(days)
    }

    /// 연월일로 만든다. 없는 날짜(2월 30일 등)나 `i32` 일 수를 넘는 날짜면 `None`.
    #[must_use]
    pub fn from_ymd(year: i32, month: u32, day: u32) -> Option<Self> {
        let year = i64::from(year);
        if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
            return None;
        }
        i32::try_from(days_from_civil(year, month, day))
            .ok()
            .map(Self)
    }

    /// 1970-01-01부터의 일 수.
    #[must_use]
    pub const fn days(self) -> i32 {
        self.0
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_date(f, i64::from(self.0))
    }
}

/// 하루 안의 시각. 자정부터의 나노초로 두며 `24:00:00`까지 담는다(PostgreSQL과 같다). 마이크로초 아래 자리는 SQL Server의
/// `time(7)`과 `ClickHouse`의 `DateTime64(9)`에 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Time(i64);

impl Time {
    /// 자정부터의 마이크로초로 만든다. `0..=86_400_000_000` 밖이면 `None`.
    #[must_use]
    pub fn from_micros(micros: i64) -> Option<Self> {
        Self::from_nanos(micros.checked_mul(NANOS_PER_MICRO)?)
    }

    /// 자정부터의 100나노초 눈금으로 만든다. `0..=864_000_000_000` 밖이면 `None`.
    #[must_use]
    pub fn from_ticks(ticks: i64) -> Option<Self> {
        Self::from_nanos(ticks.checked_mul(NANOS_PER_TICK)?)
    }

    /// 자정부터의 나노초로 만든다. `0..=86_400_000_000_000` 밖이면 `None`.
    #[must_use]
    pub fn from_nanos(nanos: i64) -> Option<Self> {
        (0..=MICROS_PER_DAY * NANOS_PER_MICRO)
            .contains(&nanos)
            .then_some(Self(nanos))
    }

    /// 시, 분, 초, 마이크로초로 만든다. 범위(23시, 59분, 59초, 999,999마이크로초)를 넘으면 `None`.
    #[must_use]
    pub fn from_hms_micro(hour: u32, minute: u32, second: u32, micro: u32) -> Option<Self> {
        if hour > 23 || minute > 59 || second > 59 || micro > 999_999 {
            return None;
        }
        let seconds = (i64::from(hour) * 60 + i64::from(minute)) * 60 + i64::from(second);
        Self::from_micros(seconds * MICROS_PER_SECOND + i64::from(micro))
    }

    /// 자정부터의 마이크로초. 그 아래 자리는 버린다.
    #[must_use]
    pub const fn micros(self) -> i64 {
        self.0 / NANOS_PER_MICRO
    }

    /// 자정부터의 100나노초 눈금. 그 아래 자리는 버린다.
    #[must_use]
    pub const fn ticks(self) -> i64 {
        self.0 / NANOS_PER_TICK
    }

    /// 자정부터의 나노초.
    #[must_use]
    pub const fn nanos(self) -> i64 {
        self.0
    }
}

impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_time_of_day(f, self.0)
    }
}

/// 시간대 오프셋이 붙은 하루 안의 시각(`timetz`). 오프셋은 값에 든 그대로 두고 PC 시간대로 바꾸지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeTz {
    time: Time,
    offset_seconds: i32,
}

/// `timetz` 오프셋의 한계(16시간). PostgreSQL 서버는 ±15:59:59까지 받는다.
const MAX_TIMETZ_OFFSET: u32 = 16 * 3600;

impl TimeTz {
    /// 시각과 UTC 오프셋(초, 동쪽이 +)으로 만든다. 오프셋이 ±16시간 이상이면 `None`.
    #[must_use]
    pub const fn new(time: Time, offset_seconds: i32) -> Option<Self> {
        if offset_seconds.unsigned_abs() >= MAX_TIMETZ_OFFSET {
            return None;
        }
        Some(Self {
            time,
            offset_seconds,
        })
    }

    /// 시각.
    #[must_use]
    pub const fn time(self) -> Time {
        self.time
    }

    /// UTC 오프셋(초, 동쪽이 +).
    #[must_use]
    pub const fn offset_seconds(self) -> i32 {
        self.offset_seconds
    }
}

impl fmt::Display for TimeTz {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_time_of_day(f, self.time.0)?;
        write_offset(f, self.offset_seconds)
    }
}

/// 시간대 없는 날짜와 시각. 1970-01-01 00:00:00부터의 마이크로초와 그 아래 나노초 자리로 둔다. 나노초로만 세면 먼
/// 연도(PostgreSQL은 294276년까지 담는다)가 `i64`를 넘는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp {
    micros: i64,
    /// 마이크로초 아래 나노초 자리(0~999).
    nanos: u16,
}

impl Timestamp {
    /// 1970-01-01 00:00:00부터의 마이크로초로 만든다.
    #[must_use]
    pub const fn from_micros(micros: i64) -> Self {
        Self { micros, nanos: 0 }
    }

    /// 날짜와 시각으로 만든다. 마이크로초가 `i64`를 넘으면 `None`.
    #[must_use]
    pub fn new(date: Date, time: Time) -> Option<Self> {
        Some(Self {
            micros: micros_of(date, time)?,
            nanos: nanos_of(time),
        })
    }

    /// 1970-01-01 00:00:00부터의 마이크로초. 그 아래 자리는 뺀다(내림).
    #[must_use]
    pub const fn micros(self) -> i64 {
        self.micros
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_timestamp(f, *self, None)
    }
}

/// 시점. UTC의 날짜와 시각으로 두고, DB가 값마다 오프셋을 저장하면(SQL Server `datetimeoffset`) 그 오프셋도 든다.
///
/// 화면은 [`Value::display_text`]로 값에 든 오프셋에, 없으면 PC 시간대에 맞춰 보인다. `Display`는 PC 시간대를 모르므로
/// 값에 든 오프셋이 없으면 UTC로 쓰고 끝에 `+00`을 붙인다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimestampTz {
    /// UTC의 날짜와 시각. [`Timestamp`]를 넣으면 채움 바이트 때문에 [`Value`]가 24바이트를 넘는다.
    micros: i64,
    nanos: u16,
    /// 값에 든 오프셋(분, 동쪽이 +).
    offset_minutes: Option<i16>,
}

impl TimestampTz {
    /// 1970-01-01 00:00:00 UTC부터의 마이크로초로 만든다.
    #[must_use]
    pub const fn from_micros(micros: i64) -> Self {
        Self::at(Timestamp::from_micros(micros))
    }

    /// UTC 날짜와 시각으로 만든다. 마이크로초가 `i64`를 넘으면 `None`.
    #[must_use]
    pub fn from_utc(date: Date, time: Time) -> Option<Self> {
        Timestamp::new(date, time).map(Self::at)
    }

    /// UTC보다 `offset_seconds`초(동쪽이 +) 앞선 곳의 날짜와 시각으로 만든다. 값에 오프셋을 붙이지는 않는다.
    #[must_use]
    pub fn from_local(date: Date, time: Time, offset_seconds: i32) -> Option<Self> {
        let local = Timestamp::new(date, time)?;
        let micros = local
            .micros
            .checked_sub(i64::from(offset_seconds) * MICROS_PER_SECOND)?;
        Some(Self::at(Timestamp { micros, ..local }))
    }

    const fn at(utc: Timestamp) -> Self {
        Self {
            micros: utc.micros,
            nanos: utc.nanos,
            offset_minutes: None,
        }
    }

    /// 같은 시점에 값의 오프셋(분, 동쪽이 +)을 붙인다.
    #[must_use]
    pub const fn with_offset_minutes(self, minutes: i16) -> Self {
        Self {
            offset_minutes: Some(minutes),
            ..self
        }
    }

    /// 같은 시점에서 값에 든 오프셋을 뺀다.
    #[must_use]
    pub const fn without_offset(self) -> Self {
        Self {
            offset_minutes: None,
            ..self
        }
    }

    /// 1970-01-01 00:00:00 UTC부터의 마이크로초. 그 아래 자리는 뺀다(내림).
    #[must_use]
    pub const fn micros(self) -> i64 {
        self.micros
    }

    /// UTC 날짜와 시각. 오프셋과 상관없이 시점의 앞뒤를 비교할 때 쓴다.
    #[must_use]
    pub const fn utc(self) -> Timestamp {
        Timestamp {
            micros: self.micros,
            nanos: self.nanos,
        }
    }

    /// 값에 든 오프셋(분, 동쪽이 +).
    #[must_use]
    pub const fn offset_minutes(self) -> Option<i16> {
        self.offset_minutes
    }

    /// 값에 든 오프셋으로, 없으면 `zone`이 알려 주는 그 시각의 오프셋으로 쓰는 표시. 끝에 그 오프셋을 붙인다.
    pub(crate) fn display_in(self, zone: &dyn UtcOffsetSource) -> ZonedTimestamp {
        ZonedTimestamp {
            utc: self.utc(),
            offset_seconds: self.offset_minutes.map_or_else(
                || zone.offset_seconds(self.micros()),
                |minutes| i32::from(minutes) * 60,
            ),
        }
    }
}

impl fmt::Display for TimestampTz {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.display_in(&FixedOffset::UTC).fmt(f)
    }
}

/// 오프셋을 정한 `timestamptz` 표시. [`TimestampTz::display_in`]이 만든다.
pub(crate) struct ZonedTimestamp {
    utc: Timestamp,
    offset_seconds: i32,
}

impl fmt::Display for ZonedTimestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // i64 끝 근처라 로컬 시각을 셀 수 없으면 UTC로 쓴다.
        let shifted = self
            .utc
            .micros
            .checked_add(i64::from(self.offset_seconds) * MICROS_PER_SECOND)
            .map(|micros| (Timestamp { micros, ..self.utc }, self.offset_seconds));
        let (local, offset) = shifted.unwrap_or((self.utc, 0));
        write_timestamp(f, local, Some(offset))
    }
}

fn micros_of(date: Date, time: Time) -> Option<i64> {
    i64::from(date.0)
        .checked_mul(MICROS_PER_DAY)?
        .checked_add(time.micros())
}

#[expect(
    clippy::cast_sign_loss,
    reason = "시각의 나노초는 0 이상이라 1000으로 나눈 나머지는 0~999다"
)]
const fn nanos_of(time: Time) -> u16 {
    (time.0 % NANOS_PER_MICRO) as u16
}

/// `at`은 그 시간대의 날짜와 시각이다. `offset`(초, 동쪽이 +)이 있으면 시각 뒤에 붙인다.
fn write_timestamp(f: &mut fmt::Formatter<'_>, at: Timestamp, offset: Option<i32>) -> fmt::Result {
    // epoch 이전도 날짜는 내림, 시각은 0 이상이 되도록 나눈다.
    let days = at.micros.div_euclid(MICROS_PER_DAY);
    let time_of_day = at.micros.rem_euclid(MICROS_PER_DAY) * NANOS_PER_MICRO + i64::from(at.nanos);
    let before_common_era = write_ymd(f, days)?;
    f.write_char(' ')?;
    write_time_of_day(f, time_of_day)?;
    if let Some(offset) = offset {
        write_offset(f, offset)?;
    }
    // 기원전 표시는 맨 끝에 붙인다(PostgreSQL: "0044-03-15 12:00:00+00 BC").
    if before_common_era {
        f.write_str(" BC")?;
    }
    Ok(())
}

fn write_date(f: &mut fmt::Formatter<'_>, days: i64) -> fmt::Result {
    if write_ymd(f, days)? {
        f.write_str(" BC")?;
    }
    Ok(())
}

/// 연월일을 쓰고 기원전인지 돌려준다. 기원전이면 연도를 `1 - 천문 연도`로 쓴다(" BC"는 부르는 쪽이 붙인다).
fn write_ymd(f: &mut fmt::Formatter<'_>, days: i64) -> Result<bool, fmt::Error> {
    let (year, month, day) = civil_from_days(days);
    let before_common_era = year <= 0;
    let shown_year = if before_common_era { 1 - year } else { year };
    write!(f, "{shown_year:04}-{month:02}-{day:02}")?;
    Ok(before_common_era)
}

/// 자정부터의 나노초를 `HH:MM:SS[.소수]`로 쓴다.
fn write_time_of_day(f: &mut fmt::Formatter<'_>, nanos: i64) -> fmt::Result {
    let seconds = nanos / NANOS_PER_SECOND;
    let fraction = nanos % NANOS_PER_SECOND;
    write!(
        f,
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )?;
    if fraction != 0 {
        // 끝의 0을 뺀다: 1200000 → ".12"
        let mut digits = fraction;
        let mut width = 9;
        while digits % 10 == 0 {
            digits /= 10;
            width -= 1;
        }
        write!(f, ".{digits:0width$}")?;
    }
    Ok(())
}

fn is_leap_year(year: i64) -> bool {
    (year.rem_euclid(4) == 0 && year.rem_euclid(100) != 0) || year.rem_euclid(400) == 0
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        2 if is_leap_year(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// 그레고리력 연월일 → 1970-01-01부터의 일 수 (Howard Hinnant, `days_from_civil`).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted_month = (i64::from(month) + 9) % 12; // 3월 = 0
    let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// 1970-01-01부터의 일 수 → 그레고리력 (천문 연도, 월, 일) (Howard Hinnant, `civil_from_days`).
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "알고리즘이 월을 1~12, 일을 1~31로 보장한다"
)]
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153; // 3월 = 0
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

/// PostgreSQL 출력과 같이 쓴다. 10의 지수가 -4보다 작거나 15 이상이면 지수 표기(`1.6e-19`, `6.02e+23`)를 쓴다.
/// 그러지 않으면 `1e-19`가 `0.000…`로 잘려 0처럼 보이고, 큰 수는 자릿수를 알 수 없다. 드라이버가 실수를 담은
/// 값(기하 타입 등)을 글로 만들 때도 쓴다(#75).
#[must_use]
pub fn display_float(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    // `{:e}`는 가장 짧게 되돌아오는 가수를 쓴다: 1.6e-19, 6.02e23, 0e0
    let scientific = format!("{value:e}");
    let exponent = scientific
        .split_once('e')
        .and_then(|(mantissa, exponent)| Some((mantissa, exponent.parse::<i32>().ok()?)));
    match exponent {
        Some((mantissa, exponent)) if !(-4..15).contains(&exponent) => {
            let sign = if exponent < 0 { '-' } else { '+' };
            format!("{mantissa}e{sign}{:02}", exponent.unsigned_abs())
        }
        _ => value.to_string(),
    }
}

/// 셀이 아닌 곳(스키마 트리의 이름 등)에 그릴 글자. 셀 글자와 규칙이 같다.
///
/// `max_chars`개 글자 묶음까지 쓰고 넘으면 `…`를 붙인다. 제어 문자와 줄 구분 문자는 공백으로 바꾸고, 방향
/// 제어 문자는 그리지 않는다. 보이는 순서를 바꿔 다른 이름처럼 보이게 할 수 있어서다. SQL에 넣거나 복사할
/// 때는 원래 글자를 쓴다.
#[must_use]
pub fn display_label(text: &str, max_chars: usize) -> String {
    display_str(text, max_chars)
}

/// 셀에 보일 글자로 `max_chars`개 글자 묶음(grapheme cluster)까지 쓴다. 결합 문자와 NFD 한글을 글자
/// 중간에서 자르지 않으려고 묶음으로 센다. 묶음은 앞에서부터만 읽어 긴 값 전체를 훑지 않는다.
fn display_str(text: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max_chars.saturating_mul(4)) + 3);
    let mut count = 0;
    for cluster in text.graphemes(true) {
        if cluster.chars().all(is_bidi_control) {
            continue;
        }
        if count == max_chars {
            out.push('…');
            break;
        }
        out.extend(cluster.chars().filter_map(display_char));
        count += 1;
    }
    out
}

/// 셀에 그릴 글자. 줄을 바꾸는 글자(제어 문자, U+2028, U+2029)는 공백으로 바꾸고, 방향 제어 문자는
/// 그리지 않는다(`None`).
fn display_char(ch: char) -> Option<char> {
    if is_bidi_control(ch) {
        None
    } else if ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}') {
        Some(' ')
    } else {
        Some(ch)
    }
}

/// 방향 제어 문자(U+202A–U+202E, U+2066–U+2069). 셀 글자가 보이는 순서를 바꿔 다른 값처럼 보이게 할 수
/// 있어 셀에 그리지 않는다.
fn is_bidi_control(ch: char) -> bool {
    matches!(ch, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// 범위 경계 값들의 대략 바이트([`Value::approx_bytes`]).
fn range_bytes(range: &Range) -> usize {
    let bound = |bound: &RangeBound| match bound {
        RangeBound::Unbounded => 0,
        RangeBound::Inclusive(value) | RangeBound::Exclusive(value) => value.approx_bytes(),
    };
    match range {
        Range::Empty => 0,
        Range::Bounded { lower, upper } => bound(lower) + bound(upper),
    }
}

pub(crate) fn push_hex(out: &mut String, byte: u8) {
    out.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
    out.push(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]));
}

/// PostgreSQL `bytea`의 16진 출력 형식(`\x0102...`). `\x`까지 `max_chars`글자에 넣는다.
fn display_bytes(bytes: &[u8], max_chars: usize) -> String {
    let fits = max_chars.saturating_sub(2) / 2;
    let shown = bytes.len().min(fits);
    let mut out = String::with_capacity(2 + shown * 2 + 3);
    out.push_str("\\x");
    for &byte in &bytes[..shown] {
        push_hex(&mut out, byte);
    }
    if shown < bytes.len() {
        out.push('…');
    }
    out
}

fn display_uuid(bytes: &[u8; 16]) -> String {
    let mut out = String::with_capacity(36);
    for (ix, &byte) in bytes.iter().enumerate() {
        if matches!(ix, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        push_hex(&mut out, byte);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Date, FixedOffset, Time, TimeTz, Timestamp, TimestampTz, UtcOffsetSource, Value};

    fn date(year: i32, month: u32, day: u32) -> Date {
        Date::from_ymd(year, month, day).unwrap()
    }

    fn time(hour: u32, minute: u32, second: u32, micro: u32) -> Time {
        Time::from_hms_micro(hour, minute, second, micro).unwrap()
    }

    fn shown(value: &Value) -> String {
        value.display_text(200, &FixedOffset::UTC)
    }

    /// 2026-03-08 07:00:00 UTC부터 −4시간, 그 전은 −5시간인 테스트용 규칙(미국 동부 서머타임 시작).
    struct NewYork2026;

    impl UtcOffsetSource for NewYork2026 {
        fn offset_seconds(&self, utc_micros: i64) -> i32 {
            let switch = TimestampTz::from_utc(date(2026, 3, 8), time(7, 0, 0, 0))
                .unwrap()
                .micros();
            if utc_micros < switch {
                -18_000
            } else {
                -14_400
            }
        }
    }

    #[test]
    fn value_fits_in_24_bytes() {
        let size = std::mem::size_of::<Value>();
        assert!(size <= 24, "Value is {size} bytes");
    }

    #[test]
    fn date_displays_iso_and_round_trips_days() {
        assert_eq!(date(2026, 11, 21).to_string(), "2026-11-21");
        assert_eq!(Date::from_days(0).to_string(), "1970-01-01");
        assert_eq!(date(1969, 12, 31).days(), -1);
        assert_eq!(date(2024, 2, 29).to_string(), "2024-02-29");
    }

    #[test]
    fn date_rejects_impossible_days() {
        assert_eq!(Date::from_ymd(2023, 2, 29), None);
        assert_eq!(Date::from_ymd(2026, 13, 1), None);
        assert_eq!(Date::from_ymd(2026, 4, 31), None);
    }

    #[test]
    fn date_before_year_one_displays_bc() {
        assert_eq!(date(0, 1, 1).to_string(), "0001-01-01 BC");
        assert_eq!(date(-43, 3, 15).to_string(), "0044-03-15 BC");
    }

    #[test]
    fn time_trims_trailing_fraction_zeros() {
        assert_eq!(time(0, 0, 0, 0).to_string(), "00:00:00");
        assert_eq!(time(13, 45, 30, 120_000).to_string(), "13:45:30.12");
        assert_eq!(time(23, 59, 59, 999_999).to_string(), "23:59:59.999999");
        assert_eq!(
            Time::from_micros(86_400_000_000).unwrap().to_string(),
            "24:00:00"
        );
        assert_eq!(Time::from_micros(-1), None);
        assert_eq!(Time::from_micros(86_400_000_001), None);
    }

    #[test]
    fn timetz_displays_its_own_offset() {
        let noon = TimeTz::new(time(12, 0, 0, 0), 32_400).unwrap();
        let late = TimeTz::new(time(23, 59, 59, 500_000), -12_600).unwrap();

        assert_eq!(noon.to_string(), "12:00:00+09");
        assert_eq!(late.to_string(), "23:59:59.5-03:30");
        assert_eq!(
            shown(&Value::TimeTz(noon)),
            "12:00:00+09",
            "PC 시간대로 바꾸지 않는다"
        );
        assert_eq!(
            (noon.time(), noon.offset_seconds()),
            (time(12, 0, 0, 0), 32_400)
        );
        assert_eq!(TimeTz::new(time(0, 0, 0, 0), 57_600), None);
        assert_eq!(TimeTz::new(time(0, 0, 0, 0), -57_600), None);
    }

    #[test]
    fn timestamp_displays_date_and_time() {
        let timestamp = Timestamp::new(date(2026, 11, 21), time(2, 2, 53, 123_456)).unwrap();
        assert_eq!(timestamp.to_string(), "2026-11-21 02:02:53.123456");
        assert_eq!(
            Timestamp::from_micros(-500_000).to_string(),
            "1969-12-31 23:59:59.5"
        );
    }

    #[test]
    fn timestamptz_displays_utc_offset() {
        let timestamp = TimestampTz::from_utc(date(2026, 11, 21), time(2, 2, 53, 123_456)).unwrap();
        assert_eq!(timestamp.to_string(), "2026-11-21 02:02:53.123456+00");
    }

    #[test]
    fn timestamptz_displays_in_given_zone() {
        let value = Value::TimestampTz(
            TimestampTz::from_utc(date(2026, 11, 21), time(2, 2, 53, 123_456)).unwrap(),
        );
        let ancient =
            Value::TimestampTz(TimestampTz::from_utc(date(-43, 3, 15), time(12, 0, 0, 0)).unwrap());

        assert_eq!(
            value.display_text(200, &FixedOffset::from_seconds(32_400)),
            "2026-11-21 11:02:53.123456+09"
        );
        assert_eq!(
            value.display_text(200, &FixedOffset::from_seconds(-18_000)),
            "2026-11-20 21:02:53.123456-05"
        );
        assert_eq!(
            ancient.display_text(200, &FixedOffset::from_seconds(19_800)),
            "0044-03-15 17:30:00+05:30 BC"
        );
    }

    #[test]
    fn timestamptz_zone_follows_each_instant() {
        let before = Value::TimestampTz(
            TimestampTz::from_utc(date(2026, 3, 8), time(6, 59, 59, 0)).unwrap(),
        );
        let after =
            Value::TimestampTz(TimestampTz::from_utc(date(2026, 3, 8), time(7, 0, 0, 0)).unwrap());

        assert_eq!(
            before.display_text(200, &NewYork2026),
            "2026-03-08 01:59:59-05"
        );
        assert_eq!(
            after.display_text(200, &NewYork2026),
            "2026-03-08 03:00:00-04"
        );
    }

    /// SQL Server의 `time(7)`, `datetime2(7)`은 100나노초까지 잰다(#76).
    #[test]
    fn seventh_fraction_digit_is_kept() {
        let tick = |ticks| Time::from_ticks(ticks).unwrap();
        let at = tick(time(1, 2, 3, 456_789).ticks() + 1);
        assert_eq!(at.to_string(), "01:02:03.4567891");
        assert_eq!(at.micros(), time(1, 2, 3, 456_789).micros());
        assert_eq!(tick(1).to_string(), "00:00:00.0000001");
        assert_eq!(tick(864_000_000_000).to_string(), "24:00:00");
        assert_eq!(Time::from_ticks(864_000_000_001), None);
        assert_eq!(Time::from_ticks(-1), None);

        assert_eq!(
            Timestamp::new(date(1, 1, 1), at).unwrap().to_string(),
            "0001-01-01 01:02:03.4567891"
        );
        let utc = Value::TimestampTz(TimestampTz::from_utc(date(2026, 12, 19), at).unwrap());
        assert_eq!(
            utc.display_text(200, &FixedOffset::from_seconds(32_400)),
            "2026-12-19 10:02:03.4567891+09"
        );
    }

    /// `ClickHouse`의 `DateTime64(9)`는 나노초까지 잰다(#185).
    #[test]
    fn nanoseconds_are_kept() {
        let at = Time::from_nanos(3_723_456_789_012).unwrap();
        assert_eq!(at.to_string(), "01:02:03.456789012");
        assert_eq!((at.micros(), at.ticks()), (3_723_456_789, 37_234_567_890));
        assert_eq!(
            Time::from_nanos(1).unwrap().to_string(),
            "00:00:00.000000001"
        );
        assert_eq!(Time::from_nanos(86_400_000_000_001), None);

        let old = Timestamp::new(date(1969, 12, 31), at).unwrap();
        assert_eq!(old.to_string(), "1969-12-31 01:02:03.456789012");
        assert!(
            old < Timestamp::new(
                date(1969, 12, 31),
                Time::from_nanos(at.nanos() + 1).unwrap()
            )
            .unwrap()
        );
    }

    /// 값에 든 오프셋(SQL Server `datetimeoffset`)이 PC 시간대를 이긴다. 셀, 복사 글, 배열 안이 같다.
    #[test]
    fn value_offset_wins_over_zone() {
        let seoul = FixedOffset::from_seconds(32_400);
        let at = TimestampTz::from_local(date(2026, 12, 19), time(10, 0, 0, 0), -12_600).unwrap();
        assert_eq!(at.to_string(), "2026-12-19 13:30:00+00");
        assert_eq!(
            Value::TimestampTz(at).display_text(200, &seoul),
            "2026-12-19 22:30:00+09"
        );

        let own = at.with_offset_minutes(-210);
        assert_eq!(own.micros(), at.micros());
        assert_eq!(own.to_string(), "2026-12-19 10:00:00-03:30");
        let value = Value::TimestampTz(own);
        assert_eq!(value.display_text(200, &seoul), "2026-12-19 10:00:00-03:30");
        let mut plain = String::new();
        value.write_plain(&mut plain, &seoul);
        assert_eq!(plain, "2026-12-19 10:00:00-03:30");
        let mut output = String::new();
        value.write_output_text(&mut output, &seoul, 200).unwrap();
        assert_eq!(output, "2026-12-19 10:00:00-03:30");
    }

    #[test]
    fn timestamps_before_year_one_put_bc_last() {
        let date = date(-43, 3, 15);
        let noon = time(12, 0, 0, 0);

        assert_eq!(
            Timestamp::new(date, noon).unwrap().to_string(),
            "0044-03-15 12:00:00 BC"
        );
        assert_eq!(
            TimestampTz::from_utc(date, noon).unwrap().to_string(),
            "0044-03-15 12:00:00+00 BC"
        );
    }

    #[test]
    fn extreme_floats_use_exponent_like_postgres() {
        let cases = [
            (1.6e-19, "1.6e-19"),
            (6.02e23, "6.02e+23"),
            (1e300, "1e+300"),
            (5e-324, "5e-324"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (123_456_789_012_345.0, "123456789012345"),
            (1e15, "1e+15"),
            (-2.5e-7, "-2.5e-07"),
            (0.0, "0"),
        ];
        for (value, expected) in cases {
            assert_eq!(shown(&Value::Float(value)), expected, "{value:e}");
        }
    }

    #[test]
    fn scalars_display_like_postgres_clients() {
        assert_eq!(shown(&Value::Null), "NULL");
        assert_eq!(shown(&Value::Bool(true)), "true");
        assert_eq!(shown(&Value::Int(-42)), "-42");
        assert_eq!(shown(&Value::Float(1.5)), "1.5");
        assert_eq!(shown(&Value::Float(f64::NAN)), "NaN");
        assert_eq!(shown(&Value::Float(f64::INFINITY)), "Infinity");
        assert_eq!(shown(&Value::Float(f64::NEG_INFINITY)), "-Infinity");
        let uuid: [u8; 16] = std::array::from_fn(|i| u8::try_from(i).unwrap());
        assert_eq!(
            shown(&Value::Uuid(uuid)),
            "00010203-0405-0607-0809-0a0b0c0d0e0f"
        );
        assert_eq!(shown(&Value::Bytes(Box::new([0x01, 0xab]))), "\\x01ab");
    }

    #[test]
    fn text_control_characters_become_spaces() {
        assert_eq!(shown(&Value::Text("a\nb\tc\r\nd".into())), "a b c  d");
    }

    #[test]
    fn long_text_is_cut_by_characters_not_bytes() {
        let text = "가".repeat(300);

        let cut = Value::Text(text.into()).display_text(200, &FixedOffset::UTC);

        assert_eq!(cut.chars().count(), 201);
        assert!(cut.starts_with("가가"));
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn long_bytes_are_cut() {
        let bytes: Box<[u8]> = (1..=200).collect();

        let cut = Value::Bytes(bytes).display_text(10, &FixedOffset::UTC);

        assert_eq!(cut, "\\x01020304…");
        assert_eq!(cut.chars().count(), 11);
    }

    #[test]
    fn decimal_json_other_display_their_text() {
        assert_eq!(shown(&Value::Decimal("12345.67".into())), "12345.67");
        assert_eq!(shown(&Value::Json("{\"a\":1}".into())), "{\"a\":1}");
        assert_eq!(shown(&Value::Other("1 day".into())), "1 day");
    }

    fn plain(value: &Value, zone: &dyn UtcOffsetSource) -> String {
        let mut out = String::new();
        value.write_plain(&mut out, zone);
        out
    }

    #[test]
    fn write_plain_keeps_whole_long_text() {
        let long = "가나다라".repeat(262_144);
        assert_eq!(long.chars().count(), 1_048_576);

        assert_eq!(
            plain(&Value::Text(long.as_str().into()), &FixedOffset::UTC),
            long
        );
        assert_eq!(
            plain(&Value::Text("a\tb\nc".into()), &FixedOffset::UTC),
            "a\tb\nc"
        );
        assert_eq!(plain(&Value::Null, &FixedOffset::UTC), "");
        assert_eq!(plain(&Value::Bool(true), &FixedOffset::UTC), "true");
        assert_eq!(
            plain(&Value::Bytes(Box::new([0x0a, 0xff])), &FixedOffset::UTC),
            "\\x0aff"
        );
        let bytes: Box<[u8]> = (0..=255).collect();
        assert_eq!(
            plain(&Value::Bytes(bytes), &FixedOffset::UTC).len(),
            2 + 256 * 2
        );
        let at = TimestampTz::from_utc(date(2026, 11, 21), time(2, 2, 53, 0)).unwrap();
        assert_eq!(
            plain(
                &Value::TimestampTz(at),
                &FixedOffset::from_seconds(9 * 3600)
            ),
            "2026-11-21 11:02:53+09"
        );
        let element = "x".repeat(300);
        let array = super::Array::new(
            vec![super::ArrayDim { lower: 1, len: 1 }],
            vec![Value::Text(element.as_str().into())],
        )
        .unwrap();
        assert_eq!(
            plain(&Value::Array(Box::new(array)), &FixedOffset::UTC),
            format!("{{{element}}}")
        );
    }

    #[test]
    fn write_plain_appends() {
        let mut out = "id=".to_owned();

        Value::Int(7).write_plain(&mut out, &FixedOffset::UTC);

        assert_eq!(out, "id=7");
    }

    #[test]
    fn display_keeps_combining_marks_with_base() {
        let text = "e\u{301}".repeat(10);

        let cut = Value::Text(text.into()).display_text(3, &FixedOffset::UTC);

        assert_eq!(cut, "e\u{301}e\u{301}e\u{301}…");
    }

    #[test]
    fn display_keeps_nfd_hangul_whole() {
        let text = "\u{1112}\u{1161}\u{11AB}".repeat(10);

        let cut = Value::Text(text.into()).display_text(3, &FixedOffset::UTC);

        assert_eq!(cut, format!("{}…", "\u{1112}\u{1161}\u{11AB}".repeat(3)));
        assert_eq!(cut.chars().count(), 10);
    }

    #[test]
    fn display_replaces_line_separators() {
        assert_eq!(shown(&Value::Text("a\u{2028}b\u{2029}c".into())), "a b c");
    }

    #[test]
    fn display_drops_bidi_controls() {
        assert_eq!(shown(&Value::Text("abc\u{202E}def".into())), "abcdef");
        assert_eq!(shown(&Value::Text("\u{2066}x\u{2069}".into())), "x");
        // 그리지 않는 글자는 글자 수에 넣지 않는다.
        let cut = Value::Text("\u{202E}\u{202E}abcd".into()).display_text(3, &FixedOffset::UTC);
        assert_eq!(cut, "abc…");
    }

    #[test]
    fn display_of_containers_drops_bidi_controls() {
        let array = super::Array::new(
            vec![super::ArrayDim { lower: 1, len: 1 }],
            vec![Value::Text("a\u{202E}b\u{2028}c".into())],
        )
        .unwrap();

        assert_eq!(shown(&Value::Array(Box::new(array))), "{ab c}");
    }

    #[test]
    fn display_label_follows_cell_rules() {
        assert_eq!(super::display_label("a\u{202E}b\nc", 10), "ab c");

        let long = "n".repeat(70);
        let cut = super::display_label(&long, 64);
        assert_eq!(cut, format!("{}…", "n".repeat(64)));
    }
}
