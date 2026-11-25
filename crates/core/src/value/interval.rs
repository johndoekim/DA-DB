//! 시간 간격(`interval`).

use std::fmt::{self, Write as _};

const MICROS_PER_SECOND: i64 = 1_000_000;
const MICROS_PER_MINUTE: i64 = 60 * MICROS_PER_SECOND;
const MICROS_PER_HOUR: i64 = 60 * MICROS_PER_MINUTE;

/// 시간 간격. 월, 일, 마이크로초를 따로 둔다(PostgreSQL 방식). 한 달과 30일, 하루와 24시간은 서머타임과
/// 달마다 길이가 달라 서로 바꾸지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    months: i32,
    days: i32,
    micros: i64,
}

impl Interval {
    /// 월, 일, 마이크로초로 만든다. 셋 다 최대값이면 `infinity`, 셋 다 최소값이면 `-infinity`다
    /// (PostgreSQL 17+).
    #[must_use]
    pub const fn new(months: i32, days: i32, micros: i64) -> Self {
        Self {
            months,
            days,
            micros,
        }
    }

    /// 월.
    #[must_use]
    pub const fn months(self) -> i32 {
        self.months
    }

    /// 일.
    #[must_use]
    pub const fn days(self) -> i32 {
        self.days
    }

    /// 마이크로초.
    #[must_use]
    pub const fn micros(self) -> i64 {
        self.micros
    }
}

/// PostgreSQL 기본 출력 형식(`IntervalStyle = postgres`)과 같게 쓴다. 예: `1 year 2 mons 3 days 04:05:06.5`,
/// `-1 days +02:00:00`.
impl fmt::Display for Interval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.months, self.days, self.micros) {
            (i32::MAX, i32::MAX, i64::MAX) => return f.write_str("infinity"),
            (i32::MIN, i32::MIN, i64::MIN) => return f.write_str("-infinity"),
            _ => {}
        }
        // 나눗셈은 0 쪽으로 버린다(PostgreSQL과 같다). 그래서 부분마다 부호가 원래 값과 같다.
        let parts = [
            (self.months / 12, "year"),
            (self.months % 12, "mon"),
            (self.days, "day"),
        ];
        let mut is_zero = true;
        let mut is_before = false;
        for (value, unit) in parts {
            if value == 0 {
                continue;
            }
            if !is_zero {
                f.write_char(' ')?;
            }
            if is_before && value > 0 {
                f.write_char('+')?;
            }
            let plural = if value == 1 { "" } else { "s" };
            write!(f, "{value} {unit}{plural}")?;
            is_before = value < 0;
            is_zero = false;
        }
        if is_zero || self.micros != 0 {
            if !is_zero {
                f.write_char(' ')?;
            }
            if self.micros < 0 {
                f.write_char('-')?;
            } else if is_before {
                f.write_char('+')?;
            }
            let abs = self.micros.unsigned_abs();
            let hours = abs / MICROS_PER_HOUR.unsigned_abs();
            let minutes = abs % MICROS_PER_HOUR.unsigned_abs() / MICROS_PER_MINUTE.unsigned_abs();
            let seconds = abs % MICROS_PER_MINUTE.unsigned_abs() / MICROS_PER_SECOND.unsigned_abs();
            write!(f, "{hours:02}:{minutes:02}:{seconds:02}")?;
            write_fraction(f, abs % MICROS_PER_SECOND.unsigned_abs())?;
        }
        Ok(())
    }
}

/// 마이크로초 소수 부분을 끝의 0을 빼고 쓴다: 500000 → `.5`. 0이면 쓰지 않는다.
fn write_fraction(f: &mut fmt::Formatter<'_>, fraction: u64) -> fmt::Result {
    if fraction == 0 {
        return Ok(());
    }
    let mut digits = fraction;
    let mut width = 6;
    while digits.is_multiple_of(10) {
        digits /= 10;
        width -= 1;
    }
    write!(f, ".{digits:0width$}")
}

#[cfg(test)]
mod tests {
    use super::Interval;

    #[test]
    fn interval_displays_like_postgres() {
        let cases = [
            ((14, 3, 14_706_500_000), "1 year 2 mons 3 days 04:05:06.5"),
            ((0, -1, 7_200_000_000), "-1 days +02:00:00"),
            ((0, 0, 0), "00:00:00"),
            ((-14, 0, 0), "-1 years -2 mons"),
            ((1, -1, 0), "1 mon -1 days"),
            ((0, 0, 360_000_000_000), "100:00:00"),
            ((0, 0, -1_500_000), "-00:00:01.5"),
            ((0, 1, -1_000_000), "1 day -00:00:01"),
            ((12, 1, 0), "1 year 1 day"),
            ((i32::MAX, i32::MAX, i64::MAX), "infinity"),
            ((i32::MIN, i32::MIN, i64::MIN), "-infinity"),
        ];
        for ((months, days, micros), expected) in cases {
            assert_eq!(
                Interval::new(months, days, micros).to_string(),
                expected,
                "{months} {days} {micros}"
            );
        }
    }

    #[test]
    fn interval_keeps_its_parts() {
        let interval = Interval::new(1, -2, 3);

        assert_eq!(
            (interval.months(), interval.days(), interval.micros()),
            (1, -2, 3)
        );
    }
}
