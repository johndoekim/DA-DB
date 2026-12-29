//! 사용자가 고른 표시 형식(#189). 날짜의 순서와 숫자의 자리 구분만 바꾼다.
//!
//! 화면에 보이는 글에만 쓴다. 복사, 편집, 내보내기, 만든 SQL은 [`Value::write_plain`]과 편집 글을 그대로 쓴다. 바꾼 형식은 DB가
//! 읽지 못하거나 다른 날로 읽을 수 있다(`03/04/2026`).

use super::{UtcOffsetSource, Value};

/// 화면에 보일 형식. 기본값은 DB의 출력과 같은 꼴이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DisplayFormat {
    /// 날짜의 순서와 구분 글자
    pub date: DateStyle,
    /// 숫자의 자리 구분
    pub digits: DigitGrouping,
}

/// 날짜를 보일 형식. 시각, 초 아래 자리, 시간대 오프셋은 어느 형식이든 그대로 보인다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DateStyle {
    /// `2026-12-30`
    #[default]
    Dash,
    /// `2026.12.30`
    Dot,
    /// `2026/12/30`
    Slash,
    /// `30/12/2026`
    DayFirst,
    /// `12/30/2026`
    MonthFirst,
}

impl DateStyle {
    /// 고르는 목록의 순서.
    pub const ALL: [Self; 5] = [
        Self::Dash,
        Self::Dot,
        Self::Slash,
        Self::DayFirst,
        Self::MonthFirst,
    ];
}

/// 정수 자리를 셋씩 나눌 글자. 소수점은 바꾸지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DigitGrouping {
    /// `1234567.5`
    #[default]
    None,
    /// `1,234,567.5`
    Comma,
    /// `1 234 567.5`
    Space,
}

impl DigitGrouping {
    /// 고르는 목록의 순서.
    pub const ALL: [Self; 3] = [Self::None, Self::Comma, Self::Space];

    const fn separator(self) -> Option<char> {
        match self {
            Self::None => None,
            Self::Comma => Some(','),
            Self::Space => Some(' '),
        }
    }
}

impl Value {
    /// [`Value::display_text`]와 같되 날짜와 숫자를 `format`으로 보인다.
    ///
    /// 셀 자체의 값에만 쓴다. 문자열과 JSON, 배열과 복합 값 안의 날짜와 숫자는 DB가 보낸 모양이 뜻이 있어 그대로 둔다.
    #[must_use]
    pub fn display_with(
        &self,
        max_chars: usize,
        zone: &dyn UtcOffsetSource,
        format: DisplayFormat,
    ) -> String {
        match self {
            // 자르기 전에 나눈다. 자른 뒤에는 몇 자리 수였는지 모른다.
            Self::Decimal(text) => match format.digits.separator() {
                Some(separator) => group_digits(text, separator, max_chars),
                None => self.display_text(max_chars, zone),
            },
            Self::Int(_) | Self::Float(_) => {
                let text = self.display_text(max_chars, zone);
                match format.digits.separator() {
                    Some(separator) => group_digits(&text, separator, usize::MAX),
                    None => text,
                }
            }
            Self::Date(_) | Self::Timestamp(_) | Self::TimestampTz(_) => {
                reorder_date(self.display_text(max_chars, zone), format.date)
            }
            _ => self.display_text(max_chars, zone),
        }
    }
}

/// `2026-12-30`으로 시작하는 글의 날짜를 `style`로 바꾼다. 뒤의 시각, 오프셋, ` BC`는 그대로다. 날짜로 시작하지 않으면 그대로
/// 돌려준다.
fn reorder_date(text: String, style: DateStyle) -> String {
    let (date, rest) = text.split_at(text.find(' ').unwrap_or(text.len()));
    let mut parts = date.split('-');
    let (Some(year), Some(month), Some(day), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return text;
    };
    match style {
        DateStyle::Dash => text,
        DateStyle::Dot => format!("{year}.{month}.{day}{rest}"),
        DateStyle::Slash => format!("{year}/{month}/{day}{rest}"),
        DateStyle::DayFirst => format!("{day}/{month}/{year}{rest}"),
        DateStyle::MonthFirst => format!("{month}/{day}/{year}{rest}"),
    }
}

/// `text`의 정수 자리를 셋씩 나누고 `max_chars`글자까지 쓴다. 넘으면 `…`를 붙인다. 지수로 쓴 수와 수가 아닌 글(`NaN`)은
/// 나누지 않는다.
fn group_digits(text: &str, separator: char, max_chars: usize) -> String {
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    let sign = text.len() - unsigned.len();
    let whole = unsigned
        .bytes()
        .position(|byte| !byte.is_ascii_digit())
        .unwrap_or(unsigned.len());
    let plain_number = unsigned[whole..]
        .strip_prefix('.')
        .unwrap_or(&unsigned[whole..])
        .bytes()
        .all(|byte| byte.is_ascii_digit());
    // 숫자 앞의 구분 글자. 첫 자리 앞에는 두지 않는다.
    let starts_group = |ix: usize| {
        plain_number && ix > sign && ix < sign + whole && (sign + whole - ix).is_multiple_of(3)
    };
    let mut out = String::with_capacity(text.len().min(max_chars) * 4 / 3 + 3);
    let grouped = text.char_indices().flat_map(|(ix, ch)| {
        starts_group(ix)
            .then_some(separator)
            .into_iter()
            .chain(std::iter::once(ch))
    });
    for (count, ch) in grouped.enumerate() {
        if count == max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{Array, ArrayDim, Date, FixedOffset, Time, Timestamp, TimestampTz, Value};
    use super::{DateStyle, DigitGrouping, DisplayFormat};

    fn with_digits(value: &Value, digits: DigitGrouping, max_chars: usize) -> String {
        let format = DisplayFormat {
            digits,
            ..DisplayFormat::default()
        };
        value.display_with(max_chars, &FixedOffset::UTC, format)
    }

    fn with_date(value: &Value, date: DateStyle) -> String {
        let format = DisplayFormat {
            date,
            ..DisplayFormat::default()
        };
        value.display_with(200, &FixedOffset::UTC, format)
    }

    fn commas(value: &Value) -> String {
        with_digits(value, DigitGrouping::Comma, 200)
    }

    #[test]
    fn whole_digits_are_grouped() {
        let ints = [
            (0, "0"),
            (999, "999"),
            (-999, "-999"),
            (1_000, "1,000"),
            (-1_234_567, "-1,234,567"),
            (i64::MIN, "-9,223,372,036,854,775,808"),
        ];
        for (value, expected) in ints {
            assert_eq!(commas(&Value::Int(value)), expected);
        }
        let decimals = [
            ("1234567.891234", "1,234,567.891234"),
            ("-1234.5", "-1,234.5"),
            ("0.12345", "0.12345"),
            ("170141183460469231731", "170,141,183,460,469,231,731"),
            ("NaN", "NaN"),
            ("-Infinity", "-Infinity"),
            ("1234e10", "1234e10"),
        ];
        for (text, expected) in decimals {
            assert_eq!(commas(&Value::Decimal(text.into())), expected);
        }
        assert_eq!(commas(&Value::Float(1_234_567.5)), "1,234,567.5");
        assert_eq!(commas(&Value::Float(1e20)), "1e+20");
        assert_eq!(commas(&Value::Float(f64::NAN)), "NaN");
        assert_eq!(
            with_digits(&Value::Int(1_234_567), DigitGrouping::Space, 200),
            "1 234 567"
        );
    }

    /// 긴 소수는 전체 자릿수로 나눈 뒤에 자른다.
    #[test]
    fn long_decimals_are_grouped_before_cutting() {
        let value = Value::Decimal("12345678901".into());
        assert_eq!(with_digits(&value, DigitGrouping::Comma, 6), "12,345…");
        assert_eq!(with_digits(&value, DigitGrouping::None, 6), "123456…");
        assert_eq!(commas(&value), "12,345,678,901");
    }

    #[test]
    fn only_the_order_of_the_date_changes() {
        let day = Date::from_ymd(2026, 3, 4).unwrap();
        let at = Time::from_hms_micro(14, 5, 9, 120_000).unwrap();
        let date = Value::Date(day);
        let shown = DateStyle::ALL.map(|style| with_date(&date, style));
        assert_eq!(
            shown,
            [
                "2026-03-04",
                "2026.03.04",
                "2026/03/04",
                "04/03/2026",
                "03/04/2026"
            ]
        );
        assert_eq!(
            with_date(
                &Value::Timestamp(Timestamp::new(day, at).unwrap()),
                DateStyle::DayFirst
            ),
            "04/03/2026 14:05:09.12"
        );
        assert_eq!(
            with_date(
                &Value::TimestampTz(TimestampTz::from_utc(day, at).unwrap()),
                DateStyle::Slash
            ),
            "2026/03/04 14:05:09.12+00"
        );
        assert_eq!(
            with_date(&Value::Time(at), DateStyle::DayFirst),
            "14:05:09.12"
        );
    }

    #[test]
    fn far_dates_keep_their_year() {
        let bc = Value::Date(Date::from_ymd(-43, 3, 15).unwrap());
        assert_eq!(with_date(&bc, DateStyle::Dash), "0044-03-15 BC");
        assert_eq!(with_date(&bc, DateStyle::MonthFirst), "03/15/0044 BC");
        let far = Value::Date(Date::from_ymd(12_026, 1, 2).unwrap());
        assert_eq!(with_date(&far, DateStyle::Dot), "12026.01.02");
    }

    /// 다른 값 안에 든 날짜와 숫자, 문자열은 그대로다. 복사하는 글도 그대로다.
    #[test]
    fn other_text_is_left_alone() {
        let format = DisplayFormat {
            date: DateStyle::DayFirst,
            digits: DigitGrouping::Comma,
        };
        let shown = |value: &Value| value.display_with(200, &FixedOffset::UTC, format);
        assert_eq!(shown(&Value::Text("1234567".into())), "1234567");
        assert_eq!(shown(&Value::Text("2026-03-04".into())), "2026-03-04");
        assert_eq!(shown(&Value::Json("[1234567]".into())), "[1234567]");
        let dims = vec![ArrayDim { lower: 1, len: 1 }];
        let array = Array::new(dims, vec![Value::Int(1_234_567)]).unwrap();
        assert_eq!(shown(&Value::Array(Box::new(array))), "{1234567}");
        assert_eq!(shown(&Value::Null), "NULL");

        let mut copied = String::new();
        Value::Int(1_234_567).write_plain(&mut copied, &FixedOffset::UTC);
        assert_eq!(copied, "1234567");
    }

    #[test]
    fn default_format_is_the_plain_text() {
        let values = [
            Value::Int(-1_234_567),
            Value::Float(1_234.5),
            Value::Decimal("1234567.10".into()),
            Value::Date(Date::from_ymd(2026, 12, 30).unwrap()),
        ];
        for value in values {
            assert_eq!(
                value.display_with(200, &FixedOffset::UTC, DisplayFormat::default()),
                value.display_text(200, &FixedOffset::UTC)
            );
        }
    }
}
