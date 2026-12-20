//! 여러 값을 담는 값: 배열, 범위, 다중 범위, 복합(행) 타입.
//!
//! 원소는 [`Value`] 그대로 담고, 그릴 때 PostgreSQL 출력(`array_out`, `range_out`, `record_out`)과 같은
//! 꼴로 쓴다. 원소 안의 `timestamptz`도 PC 시간대로 보인다. 그리는 글자 수를 넘으면 멈추므로 원소가 아주
//! 많은 배열도 보이는 만큼만 문자열로 바꾼다.

use std::fmt;

use unicode_segmentation::UnicodeSegmentation as _;

use super::{UtcOffsetSource, Value, display_char};

/// 배열 한 차원의 하한과 길이.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArrayDim {
    /// 첫 원소의 번호. PostgreSQL 배열은 보통 1부터 센다.
    pub lower: i32,
    /// 원소 수.
    pub len: usize,
}

/// 배열. 원소는 행 우선(마지막 차원이 가장 빨리 바뀐다)으로 펼쳐 둔다.
#[derive(Debug, Clone, PartialEq)]
pub struct Array {
    dims: Box<[ArrayDim]>,
    elements: Box<[Value]>,
}

impl Array {
    /// 차원과 원소로 만든다. 차원 길이의 곱이 원소 수와 다르면 `None`. 차원이 없으면 빈 배열이고 원소도
    /// 없어야 한다. 길이 0인 차원이 있으면 차원이 없는 빈 배열로 둔다(`PostgreSQL`이 빈 배열을 두는 모양이다).
    #[must_use]
    pub fn new(dims: Vec<ArrayDim>, elements: Vec<Value>) -> Option<Self> {
        if dims.iter().any(|dim| dim.len == 0) {
            return elements.is_empty().then(|| Self {
                dims: Box::default(),
                elements: Box::default(),
            });
        }
        let count = if dims.is_empty() {
            0
        } else {
            dims.iter()
                .try_fold(1_usize, |count, dim| count.checked_mul(dim.len))?
        };
        (count == elements.len()).then(|| Self {
            dims: dims.into(),
            elements: elements.into(),
        })
    }

    /// 차원. 빈 배열이면 비어 있다.
    #[must_use]
    pub fn dims(&self) -> &[ArrayDim] {
        &self.dims
    }

    /// 원소(행 우선).
    #[must_use]
    pub fn elements(&self) -> &[Value] {
        &self.elements
    }
}

/// 범위.
#[derive(Debug, Clone, PartialEq)]
pub enum Range {
    /// 빈 범위(`empty`).
    Empty,
    /// 경계가 있는 범위.
    Bounded {
        /// 하한.
        lower: RangeBound,
        /// 상한.
        upper: RangeBound,
    },
}

/// 범위의 한쪽 경계.
#[derive(Debug, Clone, PartialEq)]
pub enum RangeBound {
    /// 경계 없음(무한).
    Unbounded,
    /// 경계 값을 포함한다(`[`, `]`).
    Inclusive(Value),
    /// 경계 값을 포함하지 않는다(`(`, `)`).
    Exclusive(Value),
}

/// 원소를 따옴표로 감싸는 규칙. 구분 문자와 이스케이프가 출력 함수마다 다르다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quoting {
    /// `array_out`: `{}`도 감싼다. `"`와 `\` 앞에 `\`를 붙인다. `NULL`이라는 글자도 감싼다.
    Array,
    /// `record_out`: `()`도 감싼다. `"`와 `\`는 두 번 쓴다.
    Composite,
    /// `range_out`: `()[]`도 감싼다. `"`와 `\`는 두 번 쓴다.
    Range,
}

/// 원소 글자를 따옴표로 감싸야 하는지 본다. 공백 문자는 C의 `isspace`와 같다.
fn needs_quotes(text: &str, quoting: Quoting) -> bool {
    text.is_empty()
        || (quoting == Quoting::Array && text.eq_ignore_ascii_case("NULL"))
        || text.chars().any(|ch| {
            matches!(
                ch,
                '"' | '\\' | ',' | ' ' | '\t' | '\n' | '\r' | '\u{0B}' | '\u{0C}'
            ) || match quoting {
                Quoting::Array => matches!(ch, '{' | '}'),
                Quoting::Composite => matches!(ch, '(' | ')'),
                Quoting::Range => matches!(ch, '(' | ')' | '[' | ']'),
            }
        })
}

/// 제어 문자를 어떻게 쓸지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Controls {
    /// 그대로 둔다(원소 글자를 따옴표 규칙으로 볼 때).
    Keep,
    /// 공백 하나로 바꾼다(화면에 그릴 때).
    ToSpace,
}

/// 글자 수를 세며 쓰는 곳. `max_chars`글자를 넘겨 쓰려고 하면 [`fmt::Error`]로 멈춘다.
struct Bounded {
    out: String,
    chars: usize,
    max_chars: usize,
    truncated: bool,
    controls: Controls,
}

impl Bounded {
    fn new(max_chars: usize, controls: Controls) -> Self {
        Self {
            out: String::new(),
            chars: 0,
            max_chars,
            truncated: false,
            controls,
        }
    }

    /// 쓴 글자. 넘쳐서 멈췄으면 끝에 `…`를 붙인다.
    fn finish(mut self) -> String {
        if self.truncated {
            self.out.push('…');
        }
        self.out
    }
}

impl fmt::Write for Bounded {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for ch in s.chars() {
            let shown = match self.controls {
                Controls::ToSpace => display_char(ch),
                Controls::Keep => Some(ch),
            };
            if self.chars >= self.max_chars {
                // 앞 글자와 한 글자 묶음인 글자(결합 문자, 한글 자모)는 한도를 넘어도 마저 쓴다. 떼면 앞 글자만
                // 남아 다른 글자로 보인다.
                if let Some(shown) = shown.filter(|&shown| joins_last(&self.out, shown)) {
                    self.out.push(shown);
                    continue;
                }
                self.truncated = true;
                return Err(fmt::Error);
            }
            // 그리지 않는 글자(방향 제어 문자)는 글자 수에 넣지 않는다.
            if let Some(shown) = shown {
                self.out.push(shown);
                self.chars += 1;
            }
        }
        Ok(())
    }
}

/// `ch`를 `out` 뒤에 붙이면 마지막 글자와 한 글자 묶음(grapheme cluster)이 되는지. 자르는 자리에서만 부른다.
fn joins_last(out: &str, ch: char) -> bool {
    let Some(last) = out.chars().next_back() else {
        return false;
    };
    let mut pair = [0; 8];
    let len = last.len_utf8();
    last.encode_utf8(&mut pair);
    ch.encode_utf8(&mut pair[len..]);
    std::str::from_utf8(&pair[..len + ch.len_utf8()])
        .is_ok_and(|pair| pair.graphemes(true).nth(1).is_none())
}

/// 배열·범위·복합 값을 화면에 보일 문자열로 만든다. `max_chars`글자를 넘으면 자르고 `…`를 붙인다.
pub(crate) fn display_container(
    value: &Value,
    max_chars: usize,
    zone: &dyn UtcOffsetSource,
) -> String {
    let mut out = Bounded::new(max_chars, Controls::ToSpace);
    // 글자 수를 넘으면 쓰기가 에러로 멈춘다. 그때까지 쓴 것이 보일 문자열이다.
    let _ = write_container(&mut out, value, zone, max_chars);
    out.finish()
}

/// 배열·범위·복합 값의 출력 글자를 쓴다. `limit`은 원소 하나를 만들 때의 최대 글자 수다(보일 글자 수).
pub(crate) fn write_container(
    w: &mut dyn fmt::Write,
    value: &Value,
    zone: &dyn UtcOffsetSource,
    limit: usize,
) -> fmt::Result {
    match value {
        Value::Array(array) => write_array(w, array, zone, limit),
        Value::Range(range) => write_range(w, range, zone, limit),
        Value::Multirange(ranges) => {
            w.write_char('{')?;
            for (ix, range) in ranges.iter().enumerate() {
                if ix > 0 {
                    w.write_char(',')?;
                }
                write_range(w, range, zone, limit)?;
            }
            w.write_char('}')
        }
        Value::Composite(fields) => {
            w.write_char('(')?;
            for (ix, field) in fields.iter().enumerate() {
                if ix > 0 {
                    w.write_char(',')?;
                }
                write_element(w, field, zone, Quoting::Composite, limit)?;
            }
            w.write_char(')')
        }
        _ => value.write_output_text(w, zone, limit),
    }
}

fn write_array(
    w: &mut dyn fmt::Write,
    array: &Array,
    zone: &dyn UtcOffsetSource,
    limit: usize,
) -> fmt::Result {
    if array.dims.is_empty() {
        return w.write_str("{}");
    }
    // 하한이 하나라도 1이 아니면 차원마다 `[하한:상한]`을 앞에 쓴다.
    if array.dims.iter().any(|dim| dim.lower != 1) {
        for dim in &array.dims {
            let len = i64::try_from(dim.len).unwrap_or(i64::MAX);
            let upper = i64::from(dim.lower).saturating_add(len).saturating_sub(1);
            write!(w, "[{}:{upper}]", dim.lower)?;
        }
        w.write_char('=')?;
    }
    write_dims(w, &array.dims, &array.elements, zone, limit)
}

/// 차원 하나를 `{…}`로 쓴다. 마지막 차원이면 원소를, 아니면 안쪽 차원을 쓴다.
fn write_dims(
    w: &mut dyn fmt::Write,
    dims: &[ArrayDim],
    elements: &[Value],
    zone: &dyn UtcOffsetSource,
    limit: usize,
) -> fmt::Result {
    let Some((_, inner)) = dims.split_first() else {
        return Ok(());
    };
    w.write_char('{')?;
    if inner.is_empty() {
        for (ix, element) in elements.iter().enumerate() {
            if ix > 0 {
                w.write_char(',')?;
            }
            write_element(w, element, zone, Quoting::Array, limit)?;
        }
    } else {
        // 원소 수가 맞는 배열이면 넘치지 않는다. 넘치면 쓸 원소가 없다.
        let step = inner
            .iter()
            .try_fold(1_usize, |step, dim| step.checked_mul(dim.len))
            .unwrap_or(0);
        if step > 0 {
            for (ix, chunk) in elements.chunks(step).enumerate() {
                if ix > 0 {
                    w.write_char(',')?;
                }
                write_dims(w, inner, chunk, zone, limit)?;
            }
        }
    }
    w.write_char('}')
}

fn write_range(
    w: &mut dyn fmt::Write,
    range: &Range,
    zone: &dyn UtcOffsetSource,
    limit: usize,
) -> fmt::Result {
    let Range::Bounded { lower, upper } = range else {
        return w.write_str("empty");
    };
    w.write_char(if matches!(lower, RangeBound::Inclusive(_)) {
        '['
    } else {
        '('
    })?;
    write_bound(w, lower, zone, limit)?;
    w.write_char(',')?;
    write_bound(w, upper, zone, limit)?;
    w.write_char(if matches!(upper, RangeBound::Inclusive(_)) {
        ']'
    } else {
        ')'
    })
}

fn write_bound(
    w: &mut dyn fmt::Write,
    bound: &RangeBound,
    zone: &dyn UtcOffsetSource,
    limit: usize,
) -> fmt::Result {
    match bound {
        RangeBound::Unbounded => Ok(()),
        RangeBound::Inclusive(value) | RangeBound::Exclusive(value) => {
            write_element(w, value, zone, Quoting::Range, limit)
        }
    }
}

/// 원소 하나를 출력 글자로 쓰고, 규칙에 따라 따옴표로 감싸고 이스케이프한다.
///
/// 원소 글자는 `limit + 1`글자까지만 만든다. 그만큼 길면 어차피 보일 글자 수를 넘으므로, 따옴표를 열고
/// 넘칠 때까지 쓴 뒤 멈춘다(긴 문자열은 대개 공백이 있어 서버도 따옴표로 감싼다).
fn write_element(
    w: &mut dyn fmt::Write,
    value: &Value,
    zone: &dyn UtcOffsetSource,
    quoting: Quoting,
    limit: usize,
) -> fmt::Result {
    if matches!(value, Value::Null) {
        return match quoting {
            Quoting::Array => w.write_str("NULL"),
            Quoting::Composite | Quoting::Range => Ok(()),
        };
    }
    let mut text = Bounded::new(limit.saturating_add(1), Controls::Keep);
    let complete = value.write_output_text(&mut text, zone, limit).is_ok();
    let quote = !complete || needs_quotes(&text.out, quoting);
    if quote {
        w.write_char('"')?;
    }
    for ch in text.out.chars() {
        if matches!(ch, '"' | '\\') {
            w.write_char(match quoting {
                Quoting::Array => '\\',
                Quoting::Composite | Quoting::Range => ch,
            })?;
        }
        w.write_char(ch)?;
    }
    if !complete {
        return Err(fmt::Error);
    }
    if quote {
        w.write_char('"')?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{Array, ArrayDim, Range, RangeBound};
    use crate::value::{Date, FixedOffset, Time, TimestampTz, Value};

    fn shown(value: &Value) -> String {
        value.display_text(200, &FixedOffset::UTC)
    }

    fn list(elements: Vec<Value>) -> Value {
        let len = elements.len();
        Value::Array(Box::new(
            Array::new(vec![ArrayDim { lower: 1, len }], elements).unwrap(),
        ))
    }

    fn text(value: &str) -> Value {
        Value::Text(value.into())
    }

    fn int_range(lower: RangeBound, upper: RangeBound) -> Range {
        Range::Bounded { lower, upper }
    }

    /// 23-7: 자르는 자리에 결합 문자가 걸려도 앞 글자와 떼지 않는다.
    #[test]
    fn cut_keeps_combining_marks_with_their_letter() {
        let accented = list(vec![text("abce\u{301}x")]);
        // `{abce`까지 5글자에서 자른다. 다음 U+0301은 e에 붙는다.
        assert_eq!(accented.display_text(5, &FixedOffset::UTC), "{abce\u{301}…");

        // 한글 자모(NFD)도 첫 자모에서 자르지 않는다.
        let hangul = list(vec![text("ab"), text("\u{1112}\u{1161}\u{11AB}")]);
        assert_eq!(
            hangul.display_text(5, &FixedOffset::UTC),
            "{ab,\u{1112}\u{1161}\u{11AB}…"
        );

        // 묶음이 아닌 다음 글자에서는 그대로 자른다.
        assert_eq!(
            list(vec![text("abcdef")]).display_text(5, &FixedOffset::UTC),
            "{abcd…"
        );
    }

    #[test]
    fn arrays_quote_like_postgres() {
        assert_eq!(
            shown(&list(vec![Value::Int(1), Value::Int(2), Value::Null])),
            "{1,2,NULL}"
        );
        let square = Array::new(
            vec![ArrayDim { lower: 1, len: 2 }, ArrayDim { lower: 1, len: 2 }],
            (1..=4).map(Value::Int).collect(),
        )
        .unwrap();
        assert_eq!(shown(&Value::Array(Box::new(square))), "{{1,2},{3,4}}");
        assert_eq!(
            shown(&list(vec![
                text("a b"),
                text(""),
                text("NULL"),
                text("x\"y"),
                text("b\\c"),
            ])),
            r#"{"a b","","NULL","x\"y","b\\c"}"#
        );
        let from_zero = Array::new(
            vec![ArrayDim { lower: 0, len: 2 }],
            vec![Value::Int(1), Value::Int(2)],
        )
        .unwrap();
        assert_eq!(shown(&Value::Array(Box::new(from_zero))), "[0:1]={1,2}");
        assert_eq!(
            shown(&Value::Array(Box::new(Array::new(vec![], vec![]).unwrap()))),
            "{}"
        );
        assert_eq!(
            shown(&list(vec![Value::Bool(true), Value::Bool(false)])),
            "{t,f}"
        );
        // 줄바꿈은 공백 문자라 따옴표로 감싸고, 그 뒤에 화면용으로 공백 하나로 바뀐다.
        assert_eq!(shown(&list(vec![text("a\nb")])), r#"{"a b"}"#);
    }

    #[test]
    fn composites_and_ranges_quote_like_postgres() {
        assert_eq!(
            shown(&Value::Composite(Box::new([
                Value::Int(1),
                text("a b"),
                Value::Null
            ]))),
            r#"(1,"a b",)"#
        );
        assert_eq!(
            shown(&Value::Composite(Box::new([text("x\"y")]))),
            r#"("x""y")"#
        );
        assert_eq!(
            shown(&Value::Range(Box::new(int_range(
                RangeBound::Inclusive(Value::Int(1)),
                RangeBound::Exclusive(Value::Int(5)),
            )))),
            "[1,5)"
        );
        assert_eq!(shown(&Value::Range(Box::new(Range::Empty))), "empty");
        assert_eq!(
            shown(&Value::Range(Box::new(int_range(
                RangeBound::Unbounded,
                RangeBound::Inclusive(Value::Int(5)),
            )))),
            "(,5]"
        );
        assert_eq!(
            shown(&Value::Multirange(Box::new([
                int_range(
                    RangeBound::Inclusive(Value::Int(1)),
                    RangeBound::Exclusive(Value::Int(3)),
                ),
                int_range(
                    RangeBound::Inclusive(Value::Int(5)),
                    RangeBound::Exclusive(Value::Int(7)),
                ),
            ]))),
            "{[1,3),[5,7)}"
        );
        assert_eq!(shown(&Value::Multirange(Box::new([]))), "{}");
    }

    #[test]
    fn nested_values_follow_the_zone_and_each_other() {
        let at = TimestampTz::from_utc(
            Date::from_ymd(2026, 11, 21).unwrap(),
            Time::from_hms_micro(2, 2, 53, 0).unwrap(),
        )
        .unwrap();
        let kolkata = FixedOffset::from_seconds(19_800);

        assert_eq!(
            list(vec![Value::TimestampTz(at)]).display_text(200, &kolkata),
            r#"{"2026-11-21 07:32:53+05:30"}"#
        );
        assert_eq!(
            shown(&list(vec![Value::Composite(Box::new([
                Value::Int(1),
                text("a")
            ]))])),
            r#"{"(1,a)"}"#
        );
        assert_eq!(
            shown(&Value::Composite(Box::new([list(vec![
                Value::Int(1),
                Value::Int(2)
            ])]))),
            r#"("{1,2}")"#
        );
        assert_eq!(
            shown(&list(vec![Value::Bytes(Box::new([1]))])),
            r#"{"\\x01"}"#
        );
    }

    #[test]
    fn huge_array_display_stops_early() {
        let huge = list((0..1_000_000).map(Value::Int).collect());

        let start = Instant::now();
        let cut = huge.display_text(200, &FixedOffset::UTC);
        let took = start.elapsed();

        assert_eq!(cut.chars().count(), 201, "{cut}");
        assert!(cut.starts_with("{0,1,2,"), "{cut}");
        assert!(cut.ends_with('…'), "{cut}");
        assert!(took < Duration::from_millis(10), "{took:?}");
    }

    #[test]
    fn long_element_is_cut_inside_the_quote() {
        let long = list(vec![text(&"가 ".repeat(300))]);

        let cut = long.display_text(10, &FixedOffset::UTC);

        // `{"` 두 글자 뒤 여덟 글자("가 " × 4)까지 쓰고 자른다.
        assert_eq!(cut, "{\"가 가 가 가 …");
    }

    #[test]
    fn array_new_checks_shape() {
        assert!(Array::new(vec![ArrayDim { lower: 1, len: 2 }], vec![Value::Int(1)]).is_none());
        assert!(Array::new(vec![], vec![Value::Int(1)]).is_none());
        let array = Array::new(vec![ArrayDim { lower: 3, len: 1 }], vec![Value::Int(1)]).unwrap();
        // 길이 0인 차원이 있으면 원소가 없는 빈 배열(차원 0개)이다. 안쪽 차원 길이의 곱이 넘쳐도 된다(#75).
        let huge = ArrayDim {
            lower: 1,
            len: usize::MAX,
        };
        let empty = Array::new(vec![ArrayDim { lower: 1, len: 0 }, huge, huge], vec![]).unwrap();
        assert_eq!(empty.dims(), &[]);
        assert!(
            Array::new(
                vec![huge, ArrayDim { lower: 1, len: 0 }],
                vec![Value::Int(1)]
            )
            .is_none()
        );
        assert_eq!(array.dims(), &[ArrayDim { lower: 3, len: 1 }]);
        assert_eq!(array.elements(), &[Value::Int(1)]);
    }
}
