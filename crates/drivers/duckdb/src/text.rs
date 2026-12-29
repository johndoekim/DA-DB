//! 엔진이 중첩 값(목록, 구조체, 맵)을 글로 쓰는 모양.
//!
//! `x::VARCHAR`와 같은 글을 만든다. 이 모양은 다시 그 타입으로 읽히므로, 셀을 고치거나 `INSERT`로 내보낸 글을 엔진이 받고, 필터가
//! 화면의 글과 견주는 것도 맞는다. 중첩 값 밖의 값은 앱의 다른 DB와 같은 모양이라 여기 없다.

use std::fmt::Write as _;

/// 있으면 따옴표로 감싸는 글자.
const SPECIAL: [char; 13] = [
    '"', '\'', '(', ')', ',', ':', '=', '[', '\\', ']', '{', '}', '\0',
];

/// 이 자릿수부터 지수로 쓴다.
const LARGE_EXPONENT: i32 = 16;
/// 이보다 작으면 지수로 쓴다.
const SMALL_EXPONENT: i32 = -4;

const MICROS_PER_SECOND: u64 = 1_000_000;

/// 글을 쓴다. 다시 읽을 때 헷갈릴 글이면 따옴표로 감싼다.
pub(crate) fn write_text(text: &str, out: &mut String) {
    let edge = |ch: Option<char>| ch.is_none_or(|ch| matches!(ch, ' ' | '\t'..='\r'));
    let quotes = edge(text.chars().next())
        || edge(text.chars().next_back())
        || text.eq_ignore_ascii_case("null")
        || text.contains(SPECIAL);
    if quotes {
        write_quoted(text, out);
    } else {
        out.push_str(text);
    }
}

/// 따옴표로 감싼 글. 구조체의 칸 이름은 늘 이렇게 쓴다.
pub(crate) fn write_quoted(text: &str, out: &mut String) {
    out.push('\'');
    for ch in text.chars() {
        if matches!(ch, '\'' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('\'');
}

/// 실수. `plain`은 `{value}`, `scientific`은 `{value:e}`다. 가장 짧은 자릿수는 `f32`와 `f64`가 달라 글로 받는다.
pub(crate) fn float(plain: &str, scientific: &str) -> String {
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        // `inf`, `-inf`, `NaN`
        return plain.to_ascii_lowercase();
    };
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if (SMALL_EXPONENT..LARGE_EXPONENT).contains(&exponent) {
        let point = if plain.contains('.') { "" } else { ".0" };
        return format!("{plain}{point}");
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}e{sign}{:02}", exponent.unsigned_abs())
}

/// 바이트열. 보이는 ASCII는 그대로 쓴다.
pub(crate) fn blob(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, &byte| {
        match byte {
            b'\\' | b'\'' | b'"' => {
                let _ = write!(out, "\\x{byte:02X}");
            }
            b' '..=b'~' => out.push(char::from(byte)),
            _ => {
                let _ = write!(out, "\\x{byte:02X}");
            }
        }
        out
    })
}

/// `1 year 2 months 3 days 04:05:06.7`
pub(crate) fn interval(months: i32, days: i32, micros: i64) -> String {
    let mut out = String::new();
    for (count, name) in [(months / 12, "year"), (months % 12, "month"), (days, "day")] {
        if count != 0 {
            let space = if out.is_empty() { "" } else { " " };
            let plural = if count.unsigned_abs() == 1 { "" } else { "s" };
            let _ = write!(out, "{space}{count} {name}{plural}");
        }
    }
    if micros != 0 || out.is_empty() {
        let space = if out.is_empty() { "" } else { " " };
        let sign = if micros < 0 { "-" } else { "" };
        let total = micros.unsigned_abs();
        let seconds = total / MICROS_PER_SECOND;
        let _ = write!(
            out,
            "{space}{sign}{:02}:{:02}:{:02}",
            seconds / 3_600,
            seconds / 60 % 60,
            seconds % 60
        );
        let fraction = total % MICROS_PER_SECOND;
        if fraction != 0 {
            let digits = format!("{fraction:06}");
            let _ = write!(out, ".{}", digits.trim_end_matches('0'));
        }
    }
    out
}

/// 날짜와 시각. 앱의 `0044-03-15 10:00:00 BC`를 엔진은 `0044-03-15 (BC) 10:00:00`로 쓴다.
pub(crate) fn moment(plain: String) -> String {
    let Some(rest) = plain.strip_suffix(" BC") else {
        return plain;
    };
    let date = rest.find(' ').unwrap_or(rest.len());
    format!("{} (BC){}", &rest[..date], &rest[date..])
}

#[cfg(test)]
mod tests {
    use super::{float, interval, write_text};

    #[test]
    fn only_confusing_text_is_quoted() {
        let written = |text: &str| {
            let mut out = String::new();
            write_text(text, &mut out);
            out
        };
        for same in ["a b", "true", "12", "한글", "nulls", "a/b"] {
            assert_eq!(written(same), same);
        }
        for (text, expected) in [
            ("", "''"),
            (" a", "' a'"),
            ("a\n", "'a\n'"),
            ("Null", "'Null'"),
            ("a,b", "'a,b'"),
            (r"it's \", r"'it\'s \\'"),
        ] {
            assert_eq!(written(text), expected);
        }
    }

    #[test]
    fn floats_look_like_the_engine_writes_them() {
        let written = |value: f64| float(&value.to_string(), &format!("{value:e}"));
        for (value, expected) in [
            (1.0, "1.0"),
            (-0.0, "-0.0"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (1e15, "1000000000000000.0"),
            (1e16, "1e+16"),
            (1.5e300, "1.5e+300"),
            (f64::NAN, "nan"),
            (f64::NEG_INFINITY, "-inf"),
        ] {
            assert_eq!(written(value), expected);
        }
    }

    #[test]
    fn intervals_name_every_part() {
        assert_eq!(interval(14, 1, 0), "1 year 2 months 1 day");
        assert_eq!(interval(0, 0, 0), "00:00:00");
        assert_eq!(interval(-1, 0, -500_000), "-1 month -00:00:00.5");
        assert_eq!(interval(0, 0, 360_000_000_000), "100:00:00");
    }
}
