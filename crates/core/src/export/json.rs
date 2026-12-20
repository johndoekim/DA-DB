//! JSON 내보내기의 값과 열 이름(#83 23-14).
//!
//! 파일은 행마다 객체 하나인 배열이다. 객체의 키는 열 이름이고, 이름이 겹치면 [`json_keys`]가 뒤의 이름을 바꾼다.

use std::collections::HashSet;
use std::fmt::Write as _;

use crate::value::{UtcOffsetSource, Value, display_float};

/// 값 하나를 JSON 값으로 `out` 뒤에 쓴다.
///
/// - NULL은 `null`, 불린은 `true`/`false`다.
/// - 정수와 유한한 실수는 수다. 실수 NaN·무한대는 JSON 수가 아니므로 `"NaN"`, `"Infinity"` 글자다.
/// - 소수(`Decimal`)는 JSON 수 문법에 맞으면 받은 글자 그대로 수로 쓴다(자릿수를 잃지 않는다). `NaN` 같은 것은 글자다.
/// - JSON 열은 DB가 준 글자를 그대로 넣는다(DB가 JSON으로 검사한 글자다).
/// - 그 밖은 [`Value::write_plain`]의 글자를 JSON 글자로 쓴다.
pub fn write_json_value(out: &mut String, value: &Value, zone: &dyn UtcOffsetSource) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
        Value::Int(value) => {
            // String에 쓰기는 실패하지 않는다.
            let _ = write!(out, "{value}");
        }
        Value::Float(value) if value.is_finite() => out.push_str(&display_float(*value)),
        Value::Decimal(text) if is_json_number(text) => out.push_str(text),
        Value::Json(text) if !text.trim().is_empty() => out.push_str(text),
        Value::Decimal(text) | Value::Text(text) | Value::Other(text) | Value::Json(text) => {
            write_json_string(out, text);
        }
        other => {
            let start = out.len();
            other.write_plain(out, zone);
            let plain = out.split_off(start);
            write_json_string(out, &plain);
        }
    }
}

/// `text`를 따옴표로 감싼 JSON 글자로 `out` 뒤에 쓴다. `"`, `\`, U+0000~U+001F를 이스케이프한다. 그 밖의 글자는
/// UTF-8 그대로다.
pub fn write_json_string(out: &mut String, text: &str) {
    out.reserve(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ch if u32::from(ch) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(ch));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

/// 열 이름마다 겹치지 않는 JSON 키. 처음 나온 이름은 그대로 두고, 다시 나온 이름에는 `_2`, `_3`, …을 붙인다. 붙인
/// 이름이 다른 열 이름이나 앞서 붙인 이름과 겹치면 다음 번호를 쓴다(`a`, `a`, `a_2` → `a`, `a_3`, `a_2`).
#[must_use]
pub fn json_keys<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let names: Vec<&str> = names.into_iter().collect();
    let mut taken: HashSet<String> = names.iter().map(|name| (*name).to_owned()).collect();
    let mut seen: HashSet<&str> = HashSet::with_capacity(names.len());
    names
        .iter()
        .map(|&name| {
            if seen.insert(name) {
                return name.to_owned();
            }
            // 번호를 하나씩 올리면 쓴 이름 수를 넘기 전에 빈 이름이 나온다.
            let mut number = 2_usize;
            let key = loop {
                let key = format!("{name}_{number}");
                if !taken.contains(&key) {
                    break key;
                }
                number += 1;
            };
            taken.insert(key.clone());
            key
        })
        .collect()
}

/// JSON 수 문법(RFC 8259)에 맞는지: `-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?`.
pub(crate) fn is_json_number(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut at = usize::from(bytes.first() == Some(&b'-'));
    let digits = |at: usize| {
        bytes[at..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let int = digits(at);
    if int == 0 || (int > 1 && bytes[at] == b'0') {
        return false;
    }
    at += int;
    if bytes.get(at) == Some(&b'.') {
        let frac = digits(at + 1);
        if frac == 0 {
            return false;
        }
        at += 1 + frac;
    }
    if matches!(bytes.get(at), Some(b'e' | b'E')) {
        at += 1;
        if matches!(bytes.get(at), Some(b'+' | b'-')) {
            at += 1;
        }
        let exp = digits(at);
        if exp == 0 {
            return false;
        }
        at += exp;
    }
    at == bytes.len()
}
