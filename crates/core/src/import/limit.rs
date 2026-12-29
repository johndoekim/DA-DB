//! 열이 담을 수 있는 값의 범위. 서버가 거절하지 않고 조용히 바꿔 넣는 DB에서 앱이 먼저 막는다.
//!
//! `ClickHouse`의 `INSERT`는 범위를 넘는 수를 비트만큼 잘라 넣는다. `UInt8`에 300을 넣으면 44가 되고, 정수 열에 1.5를 넣으면 1이 되며,
//! 날짜는 끝값이나 엉뚱한 날이 된다. 다른 DB는 서버가 거절하므로 범위를 두지 않는다.

use std::borrow::Cow;

use thiserror::Error;

use crate::sql_check::SqlDialect;
use crate::value::{FixedOffset, Value};
use crate::{tr, tr_format};

/// 열이 담을 수 있는 값의 범위.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueLimit {
    /// 부호가 있는 `bits` 비트 정수.
    Signed {
        /// 비트 수.
        bits: u16,
    },
    /// 부호가 없는 `bits` 비트 정수.
    Unsigned {
        /// 비트 수.
        bits: u16,
    },
    /// 32비트 실수. 넘으면 무한대가 된다.
    Float32,
    /// 날짜(`YYYY-MM-DD`).
    Days {
        /// 첫 날.
        first: &'static str,
        /// 마지막 날.
        last: &'static str,
    },
    /// 시각. UTC로 쓴 `YYYY-MM-DD HH:MM:SS`다.
    Instants {
        /// 처음.
        first: &'static str,
        /// 마지막.
        last: &'static str,
    },
}

/// 범위를 넘는 값이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("{}", limit_text(*.0))]
pub struct OutOfRange(pub ValueLimit);

/// `DateTime64`와 `Date32`가 어느 판에서나 담는 처음과 마지막 날. 새 판은 1년부터 9999년까지 담지만 옛 판은 이 밖의 날을 조용히
/// 바꾼다.
const FIRST_DAY: &str = "1900-01-01";
const LAST_DAY: &str = "2299-12-31";

impl ValueLimit {
    /// `type_name` 타입의 열이 담는 범위. 서버가 거절하는 DB와 범위가 없는 타입은 `None`이다.
    #[must_use]
    pub fn of(type_name: &str, dialect: SqlDialect) -> Option<Self> {
        if dialect != SqlDialect::ClickHouse {
            return None;
        }
        let name = plain_type(type_name);
        if let Some(limit) = whole(name) {
            return Some(limit);
        }
        let (name, arguments) = name.split_once('(').unwrap_or((name, ""));
        Some(match name {
            "Float32" => Self::Float32,
            "Date" => Self::Days {
                first: "1970-01-01",
                last: "2149-06-06",
            },
            "Date32" => Self::Days {
                first: FIRST_DAY,
                last: LAST_DAY,
            },
            "DateTime" => Self::Instants {
                first: "1970-01-01 00:00:00",
                last: "2106-02-07 06:28:15",
            },
            // 나노초는 64비트 정수에 2262년까지만 담긴다.
            "DateTime64" if arguments.starts_with('9') => Self::Instants {
                first: "1900-01-01 00:00:00",
                last: "2262-04-11 23:47:15",
            },
            "DateTime64" => Self::Instants {
                first: "1900-01-01 00:00:00",
                last: "2299-12-31 23:59:59",
            },
            _ => return None,
        })
    }

    /// 값이 범위에 드는지 본다. 종류가 다른 값은 서버에 맡긴다.
    ///
    /// # Errors
    ///
    /// 범위를 넘으면 그 범위.
    pub fn check(self, value: &Value) -> Result<(), OutOfRange> {
        let fits = match (self, value) {
            (Self::Signed { bits }, Value::Int(number)) => {
                bits >= 64 || (-(1 << (bits - 1))..1 << (bits - 1)).contains(number)
            }
            (Self::Unsigned { bits }, Value::Int(number)) => {
                *number >= 0 && (bits >= 63 || *number < 1 << bits)
            }
            (Self::Signed { .. } | Self::Unsigned { .. }, Value::Decimal(text)) => {
                self.holds_digits(text)
            }
            (Self::Signed { .. } | Self::Unsigned { .. }, Value::Float(number)) => {
                number.fract() == 0.0 && self.holds_digits(&format!("{number:.0}"))
            }
            (Self::Float32, Value::Float(number)) => is_single(*number),
            (Self::Float32, Value::Decimal(text)) => text.parse().is_ok_and(is_single),
            (Self::Days { first, last }, Value::Date(_)) => is_between(value, first, last),
            (Self::Instants { first, last }, Value::TimestampTz(_) | Value::Timestamp(_)) => {
                is_between(value, first, last)
            }
            _ => true,
        };
        if fits { Ok(()) } else { Err(OutOfRange(self)) }
    }

    /// 십진수로 쓴 정수가 범위에 드는지. 소수는 0만 받는다.
    fn holds_digits(self, text: &str) -> bool {
        let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
        let (is_negative, digits) = match whole.strip_prefix('-') {
            Some(digits) => (true, digits),
            None => (false, whole.strip_prefix('+').unwrap_or(whole)),
        };
        if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            // `1e3`처럼 쓴 수와 `NaN`.
            return text.parse::<f64>().is_ok_and(|number| {
                number.fract() == 0.0 && self.holds_digits(&format!("{number:.0}"))
            });
        }
        let digits = digits.trim_start_matches('0');
        let (least, most) = self.bounds();
        let bound = if is_negative {
            least.strip_prefix('-').unwrap_or("")
        } else {
            &*most
        };
        fraction.bytes().all(|byte| byte == b'0') && (digits.len(), digits) <= (bound.len(), bound)
    }

    /// 가장 작은 정수와 가장 큰 정수.
    fn bounds(self) -> (Cow<'static, str>, Cow<'static, str>) {
        match self {
            Self::Signed { bits: 256 } => (INT256_MIN.into(), INT256_MAX.into()),
            Self::Unsigned { bits: 256 } => ("0".into(), UINT256_MAX.into()),
            Self::Signed { bits } => {
                let most = i128::MAX >> 128_u16.saturating_sub(bits);
                ((-most - 1).to_string().into(), most.to_string().into())
            }
            Self::Unsigned { bits } => {
                let most = u128::MAX >> 128_u16.saturating_sub(bits);
                ("0".into(), most.to_string().into())
            }
            Self::Float32 => (Cow::Borrowed(""), Cow::Borrowed("")),
            Self::Days { first, last } | Self::Instants { first, last } => {
                (first.into(), last.into())
            }
        }
    }
}

const INT256_MIN: &str =
    "-57896044618658097711785492504343953926634992332820282019728792003956564819968";
const INT256_MAX: &str =
    "57896044618658097711785492504343953926634992332820282019728792003956564819967";
const UINT256_MAX: &str =
    "115792089237316195423570985008687907853269984665640564039457584007913129639935";

/// `Nullable(…)`처럼 감싼 것을 벗긴 타입.
pub(super) fn plain_type(type_name: &str) -> &str {
    let mut name = type_name.trim();
    loop {
        let inner = ["Nullable(", "LowCardinality("]
            .iter()
            .find_map(|wrapper| name.strip_prefix(wrapper))
            .or_else(|| {
                let (_, inner) = name
                    .strip_prefix("SimpleAggregateFunction(")?
                    .split_once(", ")?;
                Some(inner)
            });
        match inner.and_then(|inner| inner.strip_suffix(')')) {
            Some(inner) => name = inner,
            None => return name,
        }
    }
}

fn whole(name: &str) -> Option<ValueLimit> {
    let (digits, is_unsigned) = match name.strip_prefix("UInt") {
        Some(digits) => (digits, true),
        None => (name.strip_prefix("Int")?, false),
    };
    let bits = digits.parse().ok()?;
    matches!(bits, 8 | 16 | 32 | 64 | 128 | 256).then_some(if is_unsigned {
        ValueLimit::Unsigned { bits }
    } else {
        ValueLimit::Signed { bits }
    })
}

/// 32비트 실수가 되어도 무한대가 되지 않는지. 처음부터 무한대이거나 `NaN`이면 그대로 들어간다.
fn is_single(number: f64) -> bool {
    !number.is_finite() || number.abs() <= f64::from(f32::MAX)
}

/// 날짜와 시각은 쓴 글의 순서가 때의 순서다. 해가 네 자리일 때만 그렇다.
fn is_between(value: &Value, first: &str, last: &str) -> bool {
    let mut text = String::new();
    value.write_plain(&mut text, &FixedOffset::UTC);
    let years = text.find('-') == Some(4);
    let shown = text.get(..first.len());
    years && !text.contains("BC") && shown.is_some_and(|shown| (first..=last).contains(&shown))
}

fn limit_text(limit: ValueLimit) -> String {
    let (first, last) = limit.bounds();
    match limit {
        ValueLimit::Signed { .. } | ValueLimit::Unsigned { .. } => tr_format!(
            "{first}부터 {last}까지의 정수만 넣을 수 있습니다",
            "Only whole numbers from {first} to {last} fit"
        ),
        ValueLimit::Float32 => tr!(
            "이 열에 담기에 너무 큰 수입니다",
            "The number is too large for this column"
        )
        .into(),
        ValueLimit::Days { .. } => tr_format!(
            "{first}부터 {last}까지의 날짜만 넣을 수 있습니다",
            "Only dates from {first} to {last} fit"
        ),
        ValueLimit::Instants { .. } => tr_format!(
            "UTC로 {first}부터 {last}까지의 시각만 넣을 수 있습니다",
            "Only times from {first} to {last} (UTC) fit"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{INT256_MAX, INT256_MIN, UINT256_MAX, ValueLimit};
    use crate::sql_check::SqlDialect;
    use crate::value::{Date, Time, Timestamp, TimestampTz, Value};

    fn fits(type_name: &str, value: &Value) -> bool {
        ValueLimit::of(type_name, SqlDialect::ClickHouse)
            .unwrap_or_else(|| panic!("범위가 있다: {type_name}"))
            .check(value)
            .is_ok()
    }

    fn decimal(text: &str) -> Value {
        Value::Decimal(text.into())
    }

    #[test]
    fn whole_numbers_keep_their_width() {
        for (name, least, most) in [
            ("UInt8", 0, 255),
            ("Int8", -128, 127),
            ("Nullable(UInt16)", 0, 65_535),
            ("LowCardinality(Nullable(Int16))", -32_768, 32_767),
            ("SimpleAggregateFunction(sum, UInt32)", 0, 4_294_967_295),
            ("Int32", -2_147_483_648, 2_147_483_647),
        ] {
            for (number, held) in [
                (least, true),
                (most, true),
                (least - 1, false),
                (most + 1, false),
            ] {
                assert_eq!(fits(name, &Value::Int(number)), held, "{name}: {number}");
                assert_eq!(
                    fits(name, &decimal(&number.to_string())),
                    held,
                    "{name}: {number}"
                );
            }
        }
        assert!(fits("Int64", &Value::Int(i64::MIN)));
        assert!(!fits("UInt64", &Value::Int(-1)));
        assert!(fits("UInt64", &Value::Int(i64::MAX)));
        assert!(fits("UInt64", &decimal("18446744073709551615")));
        assert!(!fits("UInt64", &decimal("18446744073709551616")));
        assert!(!fits("Int64", &decimal("9223372036854775808")));
    }

    #[test]
    fn numbers_wider_than_a_machine_word_are_compared_by_digits() {
        assert!(fits("Int128", &decimal(&i128::MIN.to_string())));
        assert!(!fits("Int128", &decimal(&u128::MAX.to_string())));
        assert!(fits("UInt128", &decimal(&u128::MAX.to_string())));
        for (name, text) in [
            ("Int256", INT256_MIN),
            ("Int256", INT256_MAX),
            ("UInt256", UINT256_MAX),
            (
                "UInt256",
                "0000000000000000000000000000000000000000000000000000000000000000000000000000001",
            ),
        ] {
            assert!(fits(name, &decimal(text)), "{name}: {text}");
            assert!(!fits("Int128", &decimal(text)) || text.ends_with("001"));
        }
        assert!(!fits("Int256", &decimal(UINT256_MAX)));
        assert!(!fits("UInt256", &decimal(&format!("{UINT256_MAX}0"))));
        assert!(!fits("UInt256", &decimal("-1")));
    }

    #[test]
    fn fractions_do_not_go_into_whole_columns() {
        for (value, held) in [
            (decimal("1.5"), false),
            (decimal("1.000"), true),
            (decimal("1e3"), true),
            (decimal("1e-3"), false),
            (decimal("NaN"), false),
            (decimal("-0"), true),
            (Value::Float(2.0), true),
            (Value::Float(2.5), false),
            (Value::Float(1e300), false),
            (Value::Float(f64::NAN), false),
            (Value::Float(f64::INFINITY), false),
            (Value::Null, true),
        ] {
            assert_eq!(fits("Int256", &value), held, "{value:?}");
        }
    }

    #[test]
    fn floats_do_not_become_infinite() {
        assert!(fits("Float32", &Value::Float(3.4e38)));
        assert!(!fits("Float32", &Value::Float(1e39)));
        assert!(!fits("Float32", &decimal("1e39")));
        assert!(fits("Float32", &Value::Float(f64::INFINITY)));
    }

    #[test]
    fn days_and_times_stay_in_the_range_every_server_keeps() {
        let day = |year, month, day| Date::from_ymd(year, month, day).expect("있는 날이다");
        for (name, date, held) in [
            ("Date", day(1970, 1, 1), true),
            ("Date", day(1969, 12, 31), false),
            ("Date", day(2149, 6, 6), true),
            ("Date", day(2149, 6, 7), false),
            ("Date32", day(1900, 1, 1), true),
            ("Date32", day(1899, 12, 31), false),
            ("Nullable(Date32)", day(2300, 1, 1), false),
            ("Date32", day(12_026, 1, 1), false),
            ("Date32", day(-5, 1, 1), false),
        ] {
            assert_eq!(fits(name, &Value::Date(date)), held, "{name}: {date:?}");
        }
        let at = |date, hour, minute, second| {
            let time = Time::from_hms_micro(hour, minute, second, 999_999).expect("있는 시각이다");
            Value::TimestampTz(TimestampTz::from_utc(date, time).expect("담을 수 있다"))
        };
        for (name, value, held) in [
            ("DateTime", at(day(2106, 2, 7), 6, 28, 15), true),
            (
                "DateTime('Asia/Seoul')",
                at(day(2106, 2, 7), 6, 28, 16),
                false,
            ),
            ("DateTime", at(day(1969, 12, 31), 23, 59, 59), false),
            ("DateTime64(3)", at(day(2299, 12, 31), 23, 59, 59), true),
            ("DateTime64(3, 'UTC')", at(day(2300, 1, 1), 0, 0, 0), false),
            ("DateTime64(9, 'UTC')", at(day(2262, 4, 12), 0, 0, 0), false),
            (
                "DateTime64(6)",
                Value::Timestamp(Timestamp::from_micros(0)),
                true,
            ),
        ] {
            assert_eq!(fits(name, &value), held, "{name}: {value:?}");
        }
    }

    #[test]
    fn only_silent_servers_have_limits() {
        for (name, dialect) in [
            ("UInt8", SqlDialect::Postgres),
            ("Date", SqlDialect::MySql),
            ("String", SqlDialect::ClickHouse),
            ("Decimal(5, 2)", SqlDialect::ClickHouse),
            ("Float64", SqlDialect::ClickHouse),
            ("Array(UInt8)", SqlDialect::ClickHouse),
            ("IntervalDay", SqlDialect::ClickHouse),
        ] {
            assert_eq!(ValueLimit::of(name, dialect), None, "{name}");
        }
    }

    #[test]
    fn the_range_is_told() {
        let told = |name, value: Value| {
            ValueLimit::of(name, SqlDialect::ClickHouse)
                .and_then(|limit| limit.check(&value).err())
                .map(|err| err.to_string())
        };
        assert_eq!(
            told("UInt8", Value::Int(300)).as_deref(),
            Some("0부터 255까지의 정수만 넣을 수 있습니다")
        );
        assert_eq!(told("UInt8", Value::Int(200)), None);
    }
}
