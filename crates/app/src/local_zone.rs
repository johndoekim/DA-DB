//! PC(OS) 시간대. 결과 표가 `timestamptz`를 PC 시간대로 보이도록 core에 넘긴다(#21).

use std::cell::RefCell;
use std::collections::HashMap;

use chrono::{DateTime, Local, Offset as _, TimeZone as _};
use dadb_core::UtcOffsetSource;

/// 한 시간의 마이크로초.
const MICROS_PER_HOUR: i64 = 3_600_000_000;
/// 캐시에 두는 시간 수. 넘으면 비운다. 10만 행을 1초 간격으로 늘어놓아도 28시간이다.
const MAX_CACHED_HOURS: usize = 4_096;

/// 오프셋 조회를 한 시간 단위로 기억한다. 보이는 셀마다 OS 시간대를 조회하지 않으려고 쓴다
/// (chrono는 Windows에서 부를 때마다 `GetTimeZoneInformationForYear`를 부른다).
///
/// 그 시간의 처음과 끝이 같은 오프셋일 때만 기억한다. 서머타임 전환이 그 시간 안에 있으면(정시가 아닌
/// 전환 포함) 기억하지 않고 시각마다 조회한다. UI 스레드에서만 쓰므로 `RefCell`이다.
pub struct OffsetCache<F: Fn(i64) -> i32> {
    lookup: F,
    hours: RefCell<HashMap<i64, i32>>,
}

impl<F: Fn(i64) -> i32> OffsetCache<F> {
    /// `lookup`은 UTC 마이크로초 → UTC 오프셋(초, 동쪽이 +)이다.
    pub fn new(lookup: F) -> Self {
        Self {
            lookup,
            hours: RefCell::new(HashMap::new()),
        }
    }
}

impl<F: Fn(i64) -> i32> UtcOffsetSource for OffsetCache<F> {
    fn offset_seconds(&self, utc_micros: i64) -> i32 {
        let hour = utc_micros.div_euclid(MICROS_PER_HOUR);
        if let Some(&offset) = self.hours.borrow().get(&hour) {
            return offset;
        }
        let start = hour.saturating_mul(MICROS_PER_HOUR);
        let first = (self.lookup)(start);
        let last = (self.lookup)(start.saturating_add(MICROS_PER_HOUR - 1));
        if first != last {
            return (self.lookup)(utc_micros);
        }
        let mut hours = self.hours.borrow_mut();
        if hours.len() >= MAX_CACHED_HOURS {
            hours.clear();
        }
        hours.insert(hour, first);
        first
    }
}

/// PC 시간대. 결과마다 새로 만들어, PC 시간대를 바꾸면 다음 실행 결과부터 반영된다.
pub type PcTimeZone = OffsetCache<fn(i64) -> i32>;

/// PC 시간대를 만든다.
pub fn pc_time_zone() -> PcTimeZone {
    OffsetCache::new(chrono_local_offset)
}

/// chrono의 `Local`로 그 시각의 PC 시간대 오프셋을 구한다. chrono가 다루지 못하는 시각(약 ±26만 년
/// 밖)이면 0(UTC)이다.
fn chrono_local_offset(utc_micros: i64) -> i32 {
    DateTime::from_timestamp_micros(utc_micros).map_or(0, |utc| {
        Local
            .offset_from_utc_datetime(&utc.naive_utc())
            .fix()
            .local_minus_utc()
    })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Instant;

    use chrono::{Local, Offset as _, TimeZone as _};
    use dadb_core::UtcOffsetSource;

    use super::{OffsetCache, pc_time_zone};

    const HOUR: i64 = 3_600_000_000;
    /// 2026-03-08 00:00:00 UTC
    const MARCH_8: i64 = 1_772_928_000_000_000;

    /// 부른 횟수를 세는 조회.
    fn counting(offset: impl Fn(i64) -> i32) -> (Rc<Cell<u32>>, impl Fn(i64) -> i32) {
        let calls = Rc::new(Cell::new(0));
        let counter = Rc::clone(&calls);
        (calls, move |micros| {
            counter.set(counter.get() + 1);
            offset(micros)
        })
    }

    #[test]
    fn cached_offset_matches_lookup() {
        let (calls, lookup) = counting(|_| 32_400);
        let zone = OffsetCache::new(lookup);

        let offsets: Vec<i32> = (0..100)
            .map(|ix| zone.offset_seconds(MARCH_8 + ix * 1_000_000))
            .collect();

        assert!(offsets.iter().all(|&offset| offset == 32_400));
        assert_eq!(calls.get(), 2, "시간의 처음과 끝만 조회한다");
    }

    #[test]
    fn hour_with_transition_is_not_cached() {
        // 06:59:59.999 UTC(정시가 아님)부터 −4시간, 그 전은 −5시간
        let switch = MARCH_8 + 7 * HOUR - 1_000;
        let (calls, lookup) = counting(
            move |micros| {
                if micros < switch { -18_000 } else { -14_400 }
            },
        );
        let zone = OffsetCache::new(lookup);

        assert_eq!(zone.offset_seconds(MARCH_8 + 5 * HOUR + HOUR / 2), -18_000);
        assert_eq!(zone.offset_seconds(MARCH_8 + 6 * HOUR + HOUR / 2), -18_000);
        assert_eq!(zone.offset_seconds(switch + 500), -14_400);
        assert_eq!(zone.offset_seconds(MARCH_8 + 7 * HOUR + HOUR / 2), -14_400);

        let before = calls.get();
        zone.offset_seconds(MARCH_8 + 5 * HOUR + 1);
        zone.offset_seconds(MARCH_8 + 7 * HOUR + 1);
        assert_eq!(calls.get(), before, "05시대와 07시대는 캐시한다");
        zone.offset_seconds(MARCH_8 + 6 * HOUR + 1);
        assert_eq!(
            calls.get(),
            before + 3,
            "06시대는 캐시하지 않고 처음·끝·그 시각을 다시 조회한다"
        );
    }

    #[test]
    fn pc_zone_matches_chrono_local() {
        let zone = pc_time_zone();
        for (year, month) in [
            (2000, 1),
            (2000, 7),
            (2026, 1),
            (2026, 7),
            (1960, 1),
            (1960, 7),
        ] {
            let utc = chrono::Utc
                .with_ymd_and_hms(year, month, 15, 12, 0, 0)
                .unwrap();
            let expected = Local
                .offset_from_utc_datetime(&utc.naive_utc())
                .fix()
                .local_minus_utc();

            assert_eq!(
                zone.offset_seconds(utc.timestamp_micros()),
                expected,
                "{year}-{month}"
            );
        }
    }

    /// 셀 하나에 드는 조회 비용. release에서 손으로 돌린다:
    /// `cargo test -p dadb-app --release pc_zone_lookup_cost -- --ignored --nocapture`
    #[test]
    #[ignore = "시간 측정용. release에서 손으로 돌린다"]
    fn pc_zone_lookup_cost() {
        let zone = pc_time_zone();
        let start = Instant::now();
        let mut sum = 0_i64;
        for ix in 0..1_000_000 {
            sum += i64::from(zone.offset_seconds(MARCH_8 + ix % HOUR));
        }
        let cached = start.elapsed();

        let start = Instant::now();
        for ix in 0..10_000 {
            sum += i64::from(super::chrono_local_offset(MARCH_8 + ix * HOUR));
        }
        let uncached = start.elapsed();

        println!("캐시 조회 100만 번: {cached:?}, chrono 조회 1만 번: {uncached:?} (합 {sum})");
    }
}
