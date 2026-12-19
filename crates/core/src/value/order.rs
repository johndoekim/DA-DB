//! 정렬할 때 값끼리의 순서. 결과 표가 받은 행을 정렬할 때 쓴다.
//!
//! PostgreSQL `ORDER BY`의 순서와 맞추기 쉬운 것은 맞춘다. 문자열은 DB의 정렬 규칙(collation)이 아니라
//! 유니코드 코드 포인트 순서다.

use std::cmp::Ordering;
use std::net::IpAddr;

use super::nested::write_container;
use super::{FixedOffset, Inet, Interval, TimeTz, UtcOffsetSource, Value};

const MICROS_PER_SECOND: i128 = 1_000_000;
const MICROS_PER_DAY: i128 = 86_400 * MICROS_PER_SECOND;

/// 정렬할 때 `a`와 `b`의 순서. 오름차순 기준이고 NULL이 가장 크다.
///
/// 변형이 다르면 변형 순서(`Bool`, `Int`, `Float`, `Decimal`, `Text`, `Json`, `Bytes`, `Uuid`, `Date`,
/// `Time`, `TimeTz`, `Timestamp`, `TimestampTz`, `Interval`, `Inet`, `Array`, `Range`, `Multirange`,
/// `Composite`, `Other`, `Null`)로 가른다. 한 열에 다른 변형이 섞이는 것은 대개 특수 값(`date`의 `infinity`가
/// `Other`로 오는 것 등)이다.
///
/// `Int`와 `Float`는 수로 비교한다. SQLite 파일은 한 열(`DECIMAL` 등)에 정수와 실수를 섞어 저장한다. 둘은 근삿값 없이
/// 비교할 수 있어 전순서가 깨지지 않는다. `Decimal`과는 변형 순서로 가른다.
///
/// 같은 변형끼리는 다음과 같다.
/// - `Float`: `NaN`이 가장 크고 `NaN`끼리는 같다. `-0`과 `0`은 같다.
/// - `Decimal`: 수로 비교한다. `-Infinity` < 수 < `Infinity` < `NaN` < 수로 읽지 못하는 글자.
/// - 문자열(`Text`, `Json`, `Other`): 코드 포인트 순서. `Bytes`, `Uuid`: 바이트 순서.
/// - `TimestampTz`: 시점(값에 든 오프셋은 보지 않는다). `TimeTz`: UTC로 바꾼 시각, 같으면 동쪽 오프셋이 큰 쪽이 앞.
/// - `Interval`: 한 달을 30일로 친 전체 길이. `Inet`: 주소 종류, 짧은 접두어만큼의 주소, 접두어 길이,
///   주소 전체(PostgreSQL과 같다).
/// - 배열·범위·복합: 출력 글자의 순서(`timestamptz` 원소는 UTC로 쓴다).
#[must_use]
pub fn compare_values(a: &Value, b: &Value) -> Ordering {
    rank(a).cmp(&rank(b)).then_with(|| compare_same(a, b))
}

/// 출력 글자로 비교하는 값이면 그 글자. 정렬할 때 행마다 한 번만 만들려고 쓴다.
pub(crate) fn order_text(value: &Value, zone: &dyn UtcOffsetSource) -> Option<String> {
    match value {
        Value::Array(_) | Value::Range(_) | Value::Multirange(_) | Value::Composite(_) => {
            let mut text = String::new();
            // String에 쓰기는 실패하지 않는다.
            let _ = write_container(&mut text, value, zone, usize::MAX);
            Some(text)
        }
        Value::Null
        | Value::Bool(_)
        | Value::Int(_)
        | Value::Float(_)
        | Value::Decimal(_)
        | Value::Text(_)
        | Value::Bytes(_)
        | Value::Date(_)
        | Value::Time(_)
        | Value::Timestamp(_)
        | Value::TimestampTz(_)
        | Value::TimeTz(_)
        | Value::Interval(_)
        | Value::Inet(_)
        | Value::Json(_)
        | Value::Uuid(_)
        | Value::Other(_) => None,
    }
}

fn rank(value: &Value) -> u8 {
    match value {
        Value::Bool(_) => 0,
        // 정수와 실수는 같은 순위에서 수로 비교한다.
        Value::Int(_) | Value::Float(_) => 1,
        Value::Decimal(_) => 3,
        Value::Text(_) => 4,
        Value::Json(_) => 5,
        Value::Bytes(_) => 6,
        Value::Uuid(_) => 7,
        Value::Date(_) => 8,
        Value::Time(_) => 9,
        Value::TimeTz(_) => 10,
        Value::Timestamp(_) => 11,
        Value::TimestampTz(_) => 12,
        Value::Interval(_) => 13,
        Value::Inet(_) => 14,
        Value::Array(_) => 15,
        Value::Range(_) => 16,
        Value::Multirange(_) => 17,
        Value::Composite(_) => 18,
        Value::Other(_) => 19,
        Value::Null => 20,
    }
}

/// 같은 순위끼리 비교한다. 순위가 다르면 `Equal`이다(순위가 이미 갈랐다).
fn compare_same(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
        (Value::Int(a), Value::Int(b)) => a.cmp(b),
        (Value::Float(a), Value::Float(b)) => compare_float(*a, *b),
        (Value::Int(a), Value::Float(b)) => compare_int_float(*a, *b),
        (Value::Float(a), Value::Int(b)) => compare_int_float(*b, *a).reverse(),
        (Value::Decimal(a), Value::Decimal(b)) => decimal_key(a).cmp(&decimal_key(b)),
        (Value::Text(a), Value::Text(b))
        | (Value::Json(a), Value::Json(b))
        | (Value::Other(a), Value::Other(b)) => a.cmp(b),
        (Value::Bytes(a), Value::Bytes(b)) => a.cmp(b),
        (Value::Uuid(a), Value::Uuid(b)) => a.cmp(b),
        (Value::Date(a), Value::Date(b)) => a.days().cmp(&b.days()),
        (Value::Time(a), Value::Time(b)) => a.cmp(b),
        (Value::TimeTz(a), Value::TimeTz(b)) => compare_timetz(*a, *b),
        (Value::Timestamp(a), Value::Timestamp(b)) => a.cmp(b),
        (Value::TimestampTz(a), Value::TimestampTz(b)) => a.utc().cmp(&b.utc()),
        (Value::Interval(a), Value::Interval(b)) => interval_span(*a).cmp(&interval_span(*b)),
        (Value::Inet(a), Value::Inet(b)) => compare_inet(*a, *b),
        (Value::Array(_), Value::Array(_))
        | (Value::Range(_), Value::Range(_))
        | (Value::Multirange(_), Value::Multirange(_))
        | (Value::Composite(_), Value::Composite(_)) => {
            order_text(a, &FixedOffset::UTC).cmp(&order_text(b, &FixedOffset::UTC))
        }
        _ => Ordering::Equal,
    }
}

pub(crate) fn compare_float(a: f64, b: f64) -> Ordering {
    match (a.is_nan(), b.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        // NaN이 아니면 순서가 있다. -0과 0은 같다.
        (false, false) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
    }
}

/// 정수와 실수를 근삿값 없이 비교한다. `NaN`이 가장 크다. 정수를 실수로 바꿔 비교하면 2^53을 넘는 이웃한 정수가 같은
/// 실수가 되어 전순서가 깨진다.
fn compare_int_float(int: i64, float: f64) -> Ordering {
    /// `i64::MAX` 바로 다음 수(2^63). 실수로 정확히 나타낼 수 있다.
    const LIMIT: f64 = 9_223_372_036_854_775_808.0;
    if float.is_nan() || float >= LIMIT {
        return Ordering::Less;
    }
    if float < -LIMIT {
        return Ordering::Greater;
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "소수 자리를 버린 값이 i64 범위 안임을 위에서 확인했다"
    )]
    let whole = float.trunc() as i64;
    // 정수 부분이 같으면 실수의 소수 부분이 순서를 정한다.
    int.cmp(&whole)
        .then_with(|| compare_float(0.0, float.fract()))
}

fn compare_timetz(a: TimeTz, b: TimeTz) -> Ordering {
    let utc = |t: TimeTz| {
        i128::from(t.time().micros()) - i128::from(t.offset_seconds()) * MICROS_PER_SECOND
    };
    utc(a)
        .cmp(&utc(b))
        .then_with(|| b.offset_seconds().cmp(&a.offset_seconds()))
}

fn interval_span(interval: Interval) -> i128 {
    i128::from(interval.months()) * 30 * MICROS_PER_DAY
        + i128::from(interval.days()) * MICROS_PER_DAY
        + i128::from(interval.micros())
}

fn compare_inet(a: Inet, b: Inet) -> Ordering {
    let (family_a, bytes_a) = address(a.addr());
    let (family_b, bytes_b) = address(b.addr());
    family_a
        .cmp(&family_b)
        .then_with(|| compare_bits(&bytes_a, &bytes_b, a.prefix().min(b.prefix())))
        .then_with(|| a.prefix().cmp(&b.prefix()))
        .then_with(|| bytes_a.cmp(&bytes_b))
}

/// 주소 종류(v4가 앞)와 주소 바이트.
fn address(addr: IpAddr) -> (u8, Vec<u8>) {
    match addr {
        IpAddr::V4(v4) => (0, v4.octets().to_vec()),
        IpAddr::V6(v6) => (1, v6.octets().to_vec()),
    }
}

/// 앞 `bits`비트만 비교한다.
fn compare_bits(a: &[u8], b: &[u8], bits: u8) -> Ordering {
    let whole = usize::from(bits / 8);
    let rest = bits % 8;
    let head = a.iter().take(whole).cmp(b.iter().take(whole));
    if head != Ordering::Equal || rest == 0 {
        return head;
    }
    let mask = 0xff_u8 << (8 - rest);
    let byte = |bytes: &[u8]| bytes.get(whole).map_or(0, |byte| byte & mask);
    byte(a).cmp(&byte(b))
}

/// `Decimal` 글자를 비교할 수 있게 나눈 것. 변형 순서가 곧 순서다.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum DecimalKey<'a> {
    NegativeInfinity,
    Finite(Finite<'a>),
    Infinity,
    NaN,
    Unreadable(&'a str),
}

/// 유한한 수. `int`는 앞 0을, `frac`는 끝 0을 뺀 숫자열이다.
#[derive(Debug, PartialEq, Eq)]
struct Finite<'a> {
    negative: bool,
    int: &'a str,
    frac: &'a str,
}

impl Finite<'_> {
    fn magnitude_cmp(&self, other: &Self) -> Ordering {
        self.int
            .len()
            .cmp(&other.int.len())
            .then_with(|| self.int.cmp(other.int))
            .then_with(|| self.frac.cmp(other.frac))
    }
}

impl PartialOrd for Finite<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Finite<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.negative, other.negative) {
            (false, false) => self.magnitude_cmp(other),
            (true, true) => other.magnitude_cmp(self),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
        }
    }
}

/// `Decimal` 글자 둘을 수로 비교한다. [`compare_values`]가 `Decimal`끼리 쓰는 순서와 같다.
pub(crate) fn compare_decimal_text(a: &str, b: &str) -> Ordering {
    decimal_key(a).cmp(&decimal_key(b))
}

/// `text`가 유한한 십진수(`-12.50`, `+3`, `.5`)로 읽히는지. 지수(`1e5`)와 `NaN`·`Infinity`는 아니다.
pub(crate) fn is_finite_decimal(text: &str) -> bool {
    matches!(decimal_key(text), DecimalKey::Finite(_))
}

fn decimal_key(text: &str) -> DecimalKey<'_> {
    match text {
        "NaN" => return DecimalKey::NaN,
        "Infinity" | "+Infinity" => return DecimalKey::Infinity,
        "-Infinity" => return DecimalKey::NegativeInfinity,
        _ => {}
    }
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
    let all_digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if (int.is_empty() && frac.is_empty()) || !all_digits(int) || !all_digits(frac) {
        return DecimalKey::Unreadable(text);
    }
    let int = int.trim_start_matches('0');
    let frac = frac.trim_end_matches('0');
    // -0은 0과 같다.
    let negative = negative && !(int.is_empty() && frac.is_empty());
    DecimalKey::Finite(Finite {
        negative,
        int,
        frac,
    })
}

#[cfg(test)]
mod tests {
    use std::cmp::Ordering::{Equal, Greater, Less};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use std::sync::Arc;

    use super::compare_values;
    use crate::result::{ColumnInfo, ColumnKind, ResultChunk, ResultRows, SortDirection};
    use crate::value::{
        Array, ArrayDim, Date, Inet, InetKind, Interval, Time, TimeTz, Timestamp, TimestampTz,
        Value,
    };

    fn rows_of(values: Vec<Value>) -> ResultRows {
        let mut rows = ResultRows::new(Arc::from([ColumnInfo::new("v", "x", ColumnKind::Other)]));
        rows.push_chunk(ResultChunk::new(1, values).unwrap())
            .unwrap();
        rows
    }

    fn dec(text: &str) -> Value {
        Value::Decimal(text.into())
    }

    fn text(text: &str) -> Value {
        Value::Text(text.into())
    }

    fn date(year: i32, month: u32, day: u32) -> Value {
        Value::Date(Date::from_ymd(year, month, day).unwrap())
    }

    fn inet(addr: IpAddr, prefix: u8) -> Value {
        Value::Inet(Inet::new(addr, prefix, InetKind::Inet).unwrap())
    }

    #[test]
    fn nulls_sort_last_ascending_first_descending() {
        let rows = rows_of(vec![Value::Int(2), Value::Null, Value::Int(1)]);

        assert_eq!(rows.sorted_order(0, SortDirection::Ascending), [2, 0, 1]);
        assert_eq!(rows.sorted_order(0, SortDirection::Descending), [1, 0, 2]);
    }

    #[test]
    fn numbers_compare_by_value() {
        assert_eq!(compare_values(&dec("10"), &dec("9.5")), Greater);
        assert_eq!(compare_values(&dec("99"), &dec("100")), Less);
        assert_eq!(compare_values(&dec("-123"), &dec("-12")), Less);
        assert_eq!(compare_values(&dec("-1.50"), &dec("-1.5")), Equal);
        assert_eq!(compare_values(&dec("0.010"), &dec(".01")), Equal);
        assert_eq!(compare_values(&dec("-0.0"), &dec("0")), Equal);
        let ladder = ["-Infinity", "-123", "Infinity", "NaN", "1e"];
        for pair in ladder.windows(2) {
            assert_eq!(
                compare_values(&dec(pair[0]), &dec(pair[1])),
                Less,
                "{pair:?}"
            );
        }
        assert_eq!(
            compare_values(&Value::Float(f64::NAN), &Value::Float(f64::INFINITY)),
            Greater
        );
        assert_eq!(
            compare_values(&Value::Float(f64::NAN), &Value::Float(f64::NAN)),
            Equal
        );
        assert_eq!(
            compare_values(&Value::Float(-0.0), &Value::Float(0.0)),
            Equal
        );
        assert_eq!(compare_values(&Value::Int(-3), &Value::Int(2)), Less);
    }

    #[test]
    fn mixed_variants_sort_by_rank() {
        let rows = rows_of(vec![
            Value::Null,
            Value::Other("infinity".into()),
            date(2026, 1, 1),
            date(2025, 1, 1),
        ]);

        assert_eq!(rows.sorted_order(0, SortDirection::Ascending), [3, 2, 1, 0]);

        let values = [
            Value::Null,
            Value::Other("infinity".into()),
            date(2026, 1, 1),
            date(2025, 1, 1),
            Value::Int(1),
            dec("NaN"),
        ];
        for a in &values {
            for b in &values {
                assert_eq!(
                    compare_values(a, b),
                    compare_values(b, a).reverse(),
                    "{a:?} {b:?}"
                );
                for c in &values {
                    if compare_values(a, b) != Greater && compare_values(b, c) != Greater {
                        assert_ne!(compare_values(a, c), Greater, "{a:?} {b:?} {c:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn integers_and_floats_compare_as_numbers() {
        // 오름차순. 이웃끼리만이 아니라 모든 쌍이 이 순서여야 한다.
        let ascending = [
            Value::Float(f64::NEG_INFINITY),
            Value::Float(-9_223_372_036_854_777_856.0),
            Value::Int(i64::MIN),
            Value::Int(-2),
            Value::Float(-1.5),
            Value::Int(-1),
            Value::Float(-0.5),
            Value::Int(0),
            Value::Float(0.5),
            Value::Int(10),
            Value::Float(10.5),
            Value::Int(11),
            Value::Float(9_007_199_254_740_992.0),
            Value::Int(9_007_199_254_740_993),
            Value::Int(i64::MAX),
            Value::Float(9_223_372_036_854_775_808.0),
            Value::Float(f64::INFINITY),
            Value::Float(f64::NAN),
            dec("1"),
        ];
        for (i, a) in ascending.iter().enumerate() {
            for (j, b) in ascending.iter().enumerate() {
                assert_eq!(compare_values(a, b), i.cmp(&j), "{a:?} {b:?}");
            }
        }
        assert_eq!(compare_values(&Value::Int(1), &Value::Float(1.0)), Equal);
        assert_eq!(compare_values(&Value::Float(-0.0), &Value::Int(0)), Equal);
    }

    #[test]
    fn text_sorts_by_code_point() {
        let rows = rows_of(vec![text("b"), text("B"), text("가"), text("a")]);

        assert_eq!(rows.sorted_order(0, SortDirection::Ascending), [1, 3, 0, 2]);
    }

    #[test]
    fn equal_values_keep_received_order() {
        let rows = rows_of(vec![Value::Int(1), Value::Int(1), Value::Int(0)]);

        assert_eq!(rows.sorted_order(0, SortDirection::Ascending), [2, 0, 1]);
        assert_eq!(rows.sorted_order(0, SortDirection::Descending), [0, 1, 2]);
    }

    #[test]
    fn column_out_of_range_keeps_received_order() {
        let rows = rows_of(vec![Value::Int(2), Value::Int(1)]);

        assert_eq!(rows.sorted_order(1, SortDirection::Ascending), [0, 1]);
    }

    #[test]
    fn interval_and_timetz_follow_postgres() {
        let interval = |months, days, micros| Value::Interval(Interval::new(months, days, micros));
        assert_eq!(
            compare_values(&interval(1, 0, 0), &interval(0, 30, 0)),
            Equal
        );
        assert_eq!(
            compare_values(&interval(0, 1, 0), &interval(0, 0, 86_400_000_001)),
            Less
        );

        let timetz = |hour, offset| {
            Value::TimeTz(
                TimeTz::new(Time::from_hms_micro(hour, 0, 0, 0).unwrap(), offset).unwrap(),
            )
        };
        // 12:00+09는 UTC 03:00이라 UTC 12:00보다 앞이다.
        assert_eq!(compare_values(&timetz(12, 9 * 3600), &timetz(12, 0)), Less);
        // UTC로 같은 시각이면 동쪽 오프셋이 큰 쪽이 앞이다.
        assert_eq!(compare_values(&timetz(12, 9 * 3600), &timetz(3, 0)), Less);
    }

    /// 마이크로초가 같으면 100나노초 자리로 가른다. 시점이 같으면 값에 든 오프셋이 달라도 같다.
    #[test]
    fn times_compare_to_the_last_tick() {
        let day = Date::from_days(20_000);
        let time = |ticks| Time::from_ticks(ticks).unwrap();
        let at = |ticks| TimestampTz::from_utc(day, time(ticks)).unwrap();
        assert_eq!(
            compare_values(&Value::Time(time(11)), &Value::Time(time(12))),
            Less
        );
        assert_eq!(
            compare_values(
                &Value::Timestamp(Timestamp::new(day, time(11)).unwrap()),
                &Value::Timestamp(Timestamp::new(day, time(12)).unwrap())
            ),
            Less
        );
        let east = at(11).with_offset_minutes(540);
        assert_eq!(
            compare_values(&Value::TimestampTz(east), &Value::TimestampTz(at(12))),
            Less
        );
        assert_eq!(
            compare_values(
                &Value::TimestampTz(east),
                &Value::TimestampTz(at(11).with_offset_minutes(-60))
            ),
            Equal
        );
    }

    #[test]
    fn inet_follows_postgres_network_order() {
        let v4 = |a, b, c, d| IpAddr::V4(Ipv4Addr::new(a, b, c, d));
        // 짧은 접두어만큼 같으면 접두어가 짧은 쪽이 앞이다.
        assert_eq!(
            compare_values(&inet(v4(10, 0, 0, 1), 32), &inet(v4(10, 0, 0, 0), 8)),
            Greater
        );
        assert_eq!(
            compare_values(&inet(v4(10, 0, 0, 1), 32), &inet(v4(10, 0, 0, 2), 32)),
            Less
        );
        assert_eq!(
            compare_values(&inet(v4(9, 0, 0, 0), 32), &inet(v4(10, 0, 0, 0), 8)),
            Less
        );
        assert_eq!(
            compare_values(
                &inet(v4(255, 255, 255, 255), 32),
                &inet(IpAddr::V6(Ipv6Addr::LOCALHOST), 128)
            ),
            Less
        );
    }

    #[test]
    fn container_column_sorts_by_output_text() {
        let array = |element: &str| {
            Value::Array(Box::new(
                Array::new(vec![ArrayDim { lower: 1, len: 1 }], vec![text(element)]).unwrap(),
            ))
        };
        let rows = rows_of(vec![array("b"), Value::Null, array("a")]);

        assert_eq!(rows.sorted_order(0, SortDirection::Ascending), [2, 0, 1]);
        assert_eq!(compare_values(&array("b"), &array("a")), Greater);
    }
}
