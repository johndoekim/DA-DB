//! `timestamptz`를 보여 줄 시간대.
//!
//! core는 시간대 DB를 갖지 않는다. 화면(app)이 "UTC 시각 → 그때의 UTC 오프셋"을 알려 주는
//! [`UtcOffsetSource`]를 넘긴다.

use std::fmt;

use super::{MICROS_PER_SECOND, TimestampTz};

/// UTC 시각마다 그때의 UTC 오프셋을 알려 준다. 화면이 PC 시간대로 구현해 [`Value::display_text`]에
/// 넘긴다. 서머타임처럼 시각마다 오프셋이 다를 수 있다.
///
/// [`Value::display_text`]: crate::Value::display_text
pub trait UtcOffsetSource {
    /// `utc_micros`(1970-01-01 00:00:00 UTC부터의 마이크로초) 시각의 UTC 오프셋. 초 단위이고 동쪽이 +다
    /// (한국은 `32_400`).
    fn offset_seconds(&self, utc_micros: i64) -> i32;
}

/// 어느 시각에나 같은 UTC 오프셋. 테스트와, 시간대를 알 수 없을 때 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedOffset(i32);

impl FixedOffset {
    /// UTC(오프셋 0).
    pub const UTC: Self = Self(0);

    /// 초 단위 오프셋(동쪽이 +)으로 만든다.
    #[must_use]
    pub const fn from_seconds(seconds: i32) -> Self {
        Self(seconds)
    }
}

impl UtcOffsetSource for FixedOffset {
    fn offset_seconds(&self, _utc_micros: i64) -> i32 {
        self.0
    }
}

/// `zone`의 시각(1970-01-01 00:00:00부터의 마이크로초)이 가리키는 시점. 오프셋은 시점마다 다를 수 있어(서머타임) 어림한
/// 시점의 오프셋으로 한 번 더 구한다.
pub(crate) fn local_instant(local_micros: i64, zone: &dyn UtcOffsetSource) -> Option<TimestampTz> {
    let utc = |offset: i32| local_micros.checked_sub(i64::from(offset) * MICROS_PER_SECOND);
    let guess = utc(zone.offset_seconds(local_micros))?;
    utc(zone.offset_seconds(guess)).map(TimestampTz::from_micros)
}

/// UTC 오프셋을 PostgreSQL 출력과 같은 꼴로 쓴다: `+09`, 분이 있으면 `+05:30`, 초까지 있으면 `+00:19:32`.
pub(crate) fn write_offset<W: fmt::Write + ?Sized>(f: &mut W, seconds: i32) -> fmt::Result {
    let sign = if seconds < 0 { '-' } else { '+' };
    let abs = seconds.unsigned_abs();
    let (hours, minutes, secs) = (abs / 3600, abs / 60 % 60, abs % 60);
    write!(f, "{sign}{hours:02}")?;
    if minutes != 0 || secs != 0 {
        write!(f, ":{minutes:02}")?;
    }
    if secs != 0 {
        write!(f, ":{secs:02}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{FixedOffset, UtcOffsetSource, write_offset};

    fn offset_text(seconds: i32) -> String {
        let mut out = String::new();
        write_offset(&mut out, seconds).unwrap();
        out
    }

    #[test]
    fn offsets_display_like_postgres() {
        assert_eq!(offset_text(0), "+00");
        assert_eq!(offset_text(32_400), "+09");
        assert_eq!(offset_text(19_800), "+05:30");
        assert_eq!(offset_text(-12_600), "-03:30");
        assert_eq!(offset_text(1_172), "+00:19:32");
        assert_eq!(offset_text(-18_000), "-05");
    }

    #[test]
    fn fixed_offset_is_the_same_everywhere() {
        let kolkata = FixedOffset::from_seconds(19_800);

        assert_eq!(kolkata.offset_seconds(i64::MIN), 19_800);
        assert_eq!(kolkata.offset_seconds(0), 19_800);
        assert_eq!(FixedOffset::UTC.offset_seconds(i64::MAX), 0);
    }
}
