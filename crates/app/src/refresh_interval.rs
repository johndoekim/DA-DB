//! 서버를 지켜보는 화면(세션과 락, 서버 상태)이 저절로 다시 읽는 주기.

use std::time::Duration;

use dadb_core::tr;

/// 자동 새로고침의 주기.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Interval {
    Off,
    Seconds(u8),
}

pub(crate) const INTERVALS: [Interval; 5] = [
    Interval::Off,
    Interval::Seconds(2),
    Interval::Seconds(5),
    Interval::Seconds(10),
    Interval::Seconds(30),
];

impl Interval {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Off => tr!("자동 새로고침 끔", "Auto-refresh off"),
            Self::Seconds(2) => tr!("2초마다", "Every 2 s"),
            Self::Seconds(5) => tr!("5초마다", "Every 5 s"),
            Self::Seconds(10) => tr!("10초마다", "Every 10 s"),
            Self::Seconds(_) => tr!("30초마다", "Every 30 s"),
        }
    }

    pub(crate) fn duration(self) -> Option<Duration> {
        match self {
            Self::Off => None,
            Self::Seconds(seconds) => Some(Duration::from_secs(seconds.into())),
        }
    }
}
