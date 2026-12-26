//! 고른 셀의 통계(#160): 셀 수, 합계, 평균, 최소, 최대.
//!
//! 수는 십진수 그대로 더해 자릿수를 잃지 않는다. 실수가 섞이면 보이는 값(`0.1`)을 더한 뒤 실수로 한 번만 어림한다.

use std::cmp::Ordering;
use std::mem::discriminant;

use crate::value::{Value, compare_decimal_text, compare_values, display_float};

mod exact;

use exact::{Decimal, ExactSum};

/// 평균은 더한 값의 소수 자릿수보다 이만큼 더 구한다.
const AVERAGE_EXTRA_SCALE: usize = 6;
/// 실수로 어림할 평균은 이만큼 더 구한다. 실수의 유효 숫자(17자리)보다 많다.
const FLOAT_EXTRA_SCALE: usize = 25;

/// 고른 셀의 통계.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CellStats {
    /// 셀 수. NULL도 센다.
    pub cells: usize,
    /// 수인 셀(`Int`, `Float`, `Decimal`)의 통계. 하나도 없으면 `None`.
    pub numbers: Option<NumberStats>,
    /// 수가 없고 NULL이 아닌 셀이 모두 같은 종류의 날짜나 시각이면 가장 이른 값과 늦은 값.
    pub span: Option<(Value, Value)>,
}

/// 수인 셀의 통계. 합계와 평균은 보일 글자다.
#[derive(Debug, Clone, PartialEq)]
pub struct NumberStats {
    /// 수인 셀의 수.
    pub count: usize,
    /// 합계. 실수가 없으면 정확한 값이고, 소수 자릿수는 더한 값 중 가장 긴 것이다.
    pub sum: String,
    /// 평균. 나누어떨어지지 않으면 반올림한 값이다.
    pub average: String,
    /// 가장 작은 값.
    pub min: Value,
    /// 가장 큰 값.
    pub max: Value,
}

/// 셀을 하나씩 받아 [`CellStats`]를 만든다.
#[derive(Debug, Default)]
pub struct StatsBuilder<'a> {
    cells: usize,
    numbers: usize,
    sum: ExactSum,
    /// 소수(`Decimal`)와 실수의 소수점 아래 자릿수 중 가장 긴 것.
    scale: usize,
    /// 실수가 섞였다.
    floats: bool,
    special: Special,
    range: Option<(&'a Value, &'a Value)>,
    times: Times<'a>,
}

/// 유한하지 않은 수. 합과 평균이 이것으로 정해진다.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum Special {
    #[default]
    None,
    /// 무한대이거나 `NaN`이다.
    Is(f64),
}

/// 날짜·시각 셀의 범위.
#[derive(Debug, Default)]
enum Times<'a> {
    /// 아직 NULL이 아닌 셀을 받지 않았다.
    #[default]
    Empty,
    /// 모두 같은 종류다.
    Span(&'a Value, &'a Value),
    /// 다른 종류가 섞였다.
    Mixed,
}

impl<'a> StatsBuilder<'a> {
    /// 셀 하나를 더한다. 값이 없는 칸은 `None`이나 [`Value::Null`]이다.
    pub fn add(&mut self, value: Option<&'a Value>) {
        self.cells += 1;
        let Some(value) = value.filter(|value| !matches!(value, Value::Null)) else {
            return;
        };
        if self.add_number(value) {
            self.times = Times::Mixed;
            self.numbers += 1;
            self.range = Some(match self.range {
                None => (value, value),
                Some((min, max)) => (
                    if compare_numbers(value, min).is_lt() {
                        value
                    } else {
                        min
                    },
                    if compare_numbers(value, max).is_gt() {
                        value
                    } else {
                        max
                    },
                ),
            });
        } else {
            self.times.add(value);
        }
    }

    /// 수면 더하고 `true`다.
    fn add_number(&mut self, value: &Value) -> bool {
        match value {
            Value::Int(value) => self.sum.add_int(*value),
            Value::Float(value) if value.is_finite() => {
                self.floats = true;
                self.add_text(&display_float(*value));
            }
            Value::Float(value) => {
                self.floats = true;
                self.special.add(*value);
            }
            Value::Decimal(text) => match &**text {
                "NaN" => self.special.add(f64::NAN),
                "Infinity" => self.special.add(f64::INFINITY),
                "-Infinity" => self.special.add(f64::NEG_INFINITY),
                text => return self.add_text(text),
            },
            _ => return false,
        }
        true
    }

    fn add_text(&mut self, text: &str) -> bool {
        let Some(number) = Decimal::parse(text) else {
            return false;
        };
        self.scale = self.scale.max(number.scale());
        self.sum.add_text(text)
    }

    /// 지금까지 받은 셀의 통계.
    #[must_use]
    pub fn finish(&self) -> CellStats {
        CellStats {
            cells: self.cells,
            numbers: self.range.map(|(min, max)| {
                let (sum, average) = self.sum_and_average();
                NumberStats {
                    count: self.numbers,
                    sum,
                    average,
                    min: min.clone(),
                    max: max.clone(),
                }
            }),
            span: match self.times {
                Times::Span(min, max) => Some((min.clone(), max.clone())),
                Times::Empty | Times::Mixed => None,
            },
        }
    }

    fn sum_and_average(&self) -> (String, String) {
        if let Special::Is(value) = self.special {
            return (display_float(value), display_float(value));
        }
        let count = u64::try_from(self.numbers).unwrap_or(u64::MAX);
        if self.floats {
            let float = |text: String| text.parse().map_or(text, |value: f64| display_float(value));
            return (
                float(self.sum.text(self.scale)),
                float(
                    self.sum
                        .quotient_text(count, self.scale + FLOAT_EXTRA_SCALE),
                ),
            );
        }
        let average = self
            .sum
            .quotient_text(count, self.scale + AVERAGE_EXTRA_SCALE);
        let average = average.trim_end_matches('0').trim_end_matches('.');
        (self.sum.text(self.scale), average.to_owned())
    }
}

impl Special {
    fn add(&mut self, value: f64) {
        *self = Self::Is(match *self {
            Self::None => value,
            // 부호가 다른 무한대나 `NaN`이 섞이면 `NaN`이다.
            Self::Is(before) => before + value,
        });
    }
}

impl<'a> Times<'a> {
    fn add(&mut self, value: &'a Value) {
        let is_time = matches!(
            value,
            Value::Date(_)
                | Value::Time(_)
                | Value::TimeTz(_)
                | Value::Timestamp(_)
                | Value::TimestampTz(_)
        );
        *self = match *self {
            Self::Empty if is_time => Self::Span(value, value),
            Self::Span(min, max) if discriminant(min) == discriminant(value) => Self::Span(
                if compare_values(value, min).is_lt() {
                    value
                } else {
                    min
                },
                if compare_values(value, max).is_gt() {
                    value
                } else {
                    max
                },
            ),
            Self::Empty | Self::Span(..) | Self::Mixed => Self::Mixed,
        };
    }
}

/// 수끼리의 순서. [`compare_values`]는 소수를 정수·실수와 종류로 가르므로, 섞이면 글자로 바꿔 수로 견준다.
fn compare_numbers(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Decimal(a), Value::Decimal(b)) => compare_decimal_text(a, b),
        (Value::Decimal(a), b) => compare_decimal_text(a, &number_text(b)),
        (a, Value::Decimal(b)) => compare_decimal_text(&number_text(a), b),
        _ => compare_values(a, b),
    }
}

/// 정수나 실수를 지수 없는 십진수로 쓴다.
fn number_text(value: &Value) -> String {
    match value {
        Value::Int(value) => value.to_string(),
        // `to_string`은 지수를 쓰지 않는다.
        Value::Float(value) if value.is_finite() => value.to_string(),
        Value::Float(value) => display_float(*value),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{CellStats, NumberStats, StatsBuilder};
    use crate::value::{Date, Timestamp, Value};

    fn stats(values: &[Value]) -> CellStats {
        let mut builder = StatsBuilder::default();
        for value in values {
            builder.add(Some(value));
        }
        builder.finish()
    }

    fn numbers(values: &[Value]) -> NumberStats {
        stats(values).numbers.expect("수가 있다")
    }

    fn decimal(text: &str) -> Value {
        Value::Decimal(text.into())
    }

    fn expect(count: usize, sum: &str, average: &str, min: Value, max: Value) -> NumberStats {
        NumberStats {
            count,
            sum: sum.to_owned(),
            average: average.to_owned(),
            min,
            max,
        }
    }

    #[test]
    fn only_numbers_are_counted() {
        let values = [
            Value::Int(3),
            Value::Null,
            Value::Text("100".into()),
            Value::Bool(true),
            Value::Int(4),
        ];
        assert_eq!(stats(&values).cells, 5);
        assert_eq!(
            numbers(&values),
            expect(2, "7", "3.5", Value::Int(3), Value::Int(4))
        );
        assert_eq!(
            stats(&[Value::Text("100".into()), Value::Null]).numbers,
            None
        );
        let mut builder = StatsBuilder::default();
        builder.add(None);
        assert_eq!(
            builder.finish(),
            CellStats {
                cells: 1,
                ..CellStats::default()
            }
        );
    }

    #[test]
    fn decimals_keep_their_scale_and_precision() {
        assert_eq!(
            numbers(&[decimal("1.50"), decimal("2.50"), Value::Int(1)]),
            expect(3, "5.00", "1.66666667", Value::Int(1), decimal("2.50"))
        );
        let big = "99999999999999999999999999999.99";
        assert_eq!(
            numbers(&[decimal(big), decimal("0.01")]),
            expect(
                2,
                "100000000000000000000000000000.00",
                "50000000000000000000000000000",
                decimal("0.01"),
                decimal(big)
            )
        );
    }

    #[test]
    fn floats_add_as_shown_and_round_once() {
        assert_eq!(
            numbers(&[Value::Float(0.1), Value::Float(0.2)]),
            expect(2, "0.3", "0.15", Value::Float(0.1), Value::Float(0.2))
        );
        assert_eq!(
            numbers(&[
                Value::Float(1e300),
                Value::Float(-1e300),
                Value::Float(1e-7)
            ]),
            expect(
                3,
                "1e-07",
                "3.3333333333333334e-08",
                Value::Float(-1e300),
                Value::Float(1e300)
            )
        );
        // SQLite는 한 열에 정수와 실수가 섞인다. 서버마다 소수도 섞일 수 있다.
        assert_eq!(
            numbers(&[Value::Int(1), Value::Float(1.5), decimal("1.25")]),
            expect(3, "3.75", "1.25", Value::Int(1), Value::Float(1.5))
        );
    }

    #[test]
    fn not_a_number_and_infinity_take_over() {
        let sums = |values: &[Value]| {
            let numbers = numbers(values);
            (numbers.sum, numbers.average)
        };
        let both = |text: &str| (text.to_owned(), text.to_owned());
        let infinity = Value::Float(f64::INFINITY);
        assert_eq!(sums(&[Value::Int(1), infinity.clone()]), both("Infinity"));
        assert_eq!(sums(&[infinity, decimal("-Infinity")]), both("NaN"));
        assert_eq!(sums(&[decimal("NaN"), decimal("1")]), both("NaN"));
    }

    #[test]
    fn dates_of_one_kind_show_their_span() {
        let day = |day| Value::Date(Date::from_ymd(2026, 12, day).expect("있는 날짜다"));
        assert_eq!(
            stats(&[day(26), Value::Null, day(3), day(9)]).span,
            Some((day(3), day(26)))
        );
        let noon = Value::Timestamp(Timestamp::from_micros(43_200_000_000));
        assert_eq!(stats(&[day(1), noon]).span, None);
        assert_eq!(stats(&[day(1), Value::Int(1)]).span, None);
        assert_eq!(stats(&[day(1), Value::Text("x".into())]).span, None);
        assert_eq!(stats(&[Value::Null]).span, None);
    }
}
