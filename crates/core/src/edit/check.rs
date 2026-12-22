//! 받은 값과 DB의 지금 값 견주기(#121). 저장하기 바로 전에 다시 읽은 값([`EditTarget::current_sql`])을 견준다.
//!
//! 두 값은 같은 드라이버가 같은 열에서 읽은 것이라 바뀌지 않았으면 같은 [`Value`]다. SQL로 견주지 않으므로 비교가 없는
//! 타입(`json`), 대소문자를 가리지 않는 정렬, 글로 쓰면 값이 달라지는 실수가 문제되지 않는다.
//!
//! [`EditTarget::current_sql`]: super::EditTarget::current_sql

use crate::value::{Range, RangeBound, Value};

/// 받은 값과 지금 값이 같은지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sameness {
    /// 같다.
    Same,
    /// 다르다. 받은 뒤 바뀌었다.
    Different,
    /// 알 수 없다. 드라이버가 값 대신 타입 이름을 준다([`shows_type_only`]).
    Unknown,
}

/// 받은 값(`received`)과 지금 값(`current`)을 견준다. `NaN`끼리는 같고, 소수는 끝의 0이 달라도 같다(`1.5`와 `1.50`).
#[must_use]
pub fn sameness(received: &Value, current: &Value) -> Sameness {
    let both_other = matches!((received, current), (Value::Other(_), Value::Other(_)));
    if both_other && (shows_type_only(received) || shows_type_only(current)) {
        Sameness::Unknown
    } else if same(received, current) {
        Sameness::Same
    } else {
        Sameness::Different
    }
}

/// 드라이버가 해석하지 않아 값 대신 타입 이름을 보이는지(`(tsquery)` 꼴). 값이 바뀌어도 같은 글이다.
///
/// 괄호로 시작하는 진짜 값은 점과 도형뿐이고(`(1,2)`) 쉼표가 있다.
#[must_use]
pub fn shows_type_only(value: &Value) -> bool {
    let Value::Other(text) = value else {
        return false;
    };
    text.strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .is_some_and(|name| !name.is_empty() && !name.contains(','))
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Float(a), Value::Float(b)) if a.is_nan() && b.is_nan() => true,
        (Value::Decimal(a), Value::Decimal(b)) => without_end_zeros(a) == without_end_zeros(b),
        (Value::Array(a), Value::Array(b)) => {
            a.dims() == b.dims() && all_same(a.elements(), b.elements())
        }
        (Value::Composite(a), Value::Composite(b)) => all_same(a, b),
        (Value::Range(a), Value::Range(b)) => same_range(a, b),
        (Value::Multirange(a), Value::Multirange(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_range(a, b))
        }
        _ => a == b,
    }
}

fn all_same(a: &[Value], b: &[Value]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
}

fn same_range(a: &Range, b: &Range) -> bool {
    match (a, b) {
        (
            Range::Bounded {
                lower: a_lower,
                upper: a_upper,
            },
            Range::Bounded {
                lower: b_lower,
                upper: b_upper,
            },
        ) => same_bound(a_lower, b_lower) && same_bound(a_upper, b_upper),
        (Range::Empty, Range::Empty) => true,
        (Range::Empty, Range::Bounded { .. }) | (Range::Bounded { .. }, Range::Empty) => false,
    }
}

fn same_bound(a: &RangeBound, b: &RangeBound) -> bool {
    match (a, b) {
        (RangeBound::Inclusive(a), RangeBound::Inclusive(b))
        | (RangeBound::Exclusive(a), RangeBound::Exclusive(b)) => same(a, b),
        _ => a == b,
    }
}

/// 소수점 아래 끝의 0을 뺀 글. 지수가 붙은 글은 그대로다.
fn without_end_zeros(text: &str) -> &str {
    if text.contains('.') && !text.contains(['e', 'E']) {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::{Sameness, sameness, shows_type_only};
    use crate::value::{Array, ArrayDim, Range, RangeBound, Value};

    fn text(value: &str) -> Value {
        Value::Text(value.into())
    }

    fn decimal(value: &str) -> Value {
        Value::Decimal(value.into())
    }

    fn other(value: &str) -> Value {
        Value::Other(value.into())
    }

    fn array(elements: Vec<Value>) -> Value {
        let dim = ArrayDim {
            lower: 1,
            len: elements.len(),
        };
        Value::Array(Box::new(Array::new(vec![dim], elements).unwrap()))
    }

    fn range(lower: Value, upper: Value) -> Value {
        Value::Range(Box::new(Range::Bounded {
            lower: RangeBound::Inclusive(lower),
            upper: RangeBound::Exclusive(upper),
        }))
    }

    #[test]
    fn unchanged_values_are_same() {
        for value in [
            Value::Null,
            Value::Int(1),
            Value::Float(f64::NAN),
            text("a"),
            decimal("NaN"),
            other("(1,2)"),
            Value::Json("{\"a\": 1}".into()),
            array(vec![Value::Float(f64::NAN), Value::Null]),
            Value::Composite([Value::Float(f64::NAN), text("a")].into()),
            range(Value::Float(f64::NAN), Value::Float(1.0)),
        ] {
            assert_eq!(
                sameness(&value, &value.clone()),
                Sameness::Same,
                "{value:?}"
            );
        }
    }

    #[test]
    fn changed_values_are_different() {
        for (received, current) in [
            (Value::Null, text("")),
            (text("a"), Value::Null),
            (text("a"), text("A")),
            (text("a"), text("a ")),
            (Value::Float(0.5), Value::Float(f64::NAN)),
            (decimal("1.5"), decimal("1.05")),
            (decimal("10"), decimal("1")),
            (other("(1,2)"), other("(1,3)")),
            (other("(tsquery)"), Value::Null),
            (Value::Null, other("(tsquery)")),
            (Value::Int(1), text("1")),
            (array(vec![Value::Int(1)]), array(vec![Value::Int(2)])),
            (
                array(vec![Value::Int(1)]),
                array(vec![Value::Int(1), Value::Int(1)]),
            ),
            (
                range(Value::Int(1), Value::Int(2)),
                range(Value::Int(1), Value::Int(3)),
            ),
            (
                range(Value::Int(1), Value::Int(2)),
                Value::Range(Box::new(Range::Empty)),
            ),
        ] {
            assert_eq!(
                sameness(&received, &current),
                Sameness::Different,
                "{received:?} {current:?}"
            );
        }
    }

    /// DB가 자릿수를 채워도 같은 수다. 정수의 끝 0은 자릿수가 아니다.
    #[test]
    fn end_zeros_of_decimals_do_not_matter() {
        for (received, current) in [("1.5", "1.50"), ("2", "2.00"), ("-0.10", "-0.1")] {
            assert_eq!(
                sameness(&decimal(received), &decimal(current)),
                Sameness::Same,
                "{received} {current}"
            );
        }
    }

    /// 값 대신 타입 이름만 있으면 바뀌었는지 알 수 없다.
    #[test]
    fn type_names_cannot_be_compared() {
        for (received, current) in [("(tsquery)", "(tsquery)"), ("'a'", "(tsquery)")] {
            assert_eq!(
                sameness(&other(received), &other(current)),
                Sameness::Unknown,
                "{received} {current}"
            );
        }
        assert!(shows_type_only(&other("(public.my type)")));
        assert!(!shows_type_only(&other("()")));
        assert!(!shows_type_only(&other("((0,0),(1,1))")));
        assert!(!shows_type_only(&text("(tsquery)")));
    }
}
