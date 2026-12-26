//! Markdown 표의 칸(#164). `GitHub`의 확장 문법을 쓴다.

use crate::value::{UtcOffsetSource, Value};

/// 값 하나를 표의 칸 글로 `out` 뒤에 쓴다. NULL은 `NULL`이다.
///
/// 받은 글자가 그대로 보이게, 표나 꾸밈으로 읽힐 글자(`|`, `*`, `<` 등)는 이스케이프하고 줄바꿈은 `<br>`로 쓴다.
pub fn write_markdown_cell(out: &mut String, value: &Value, zone: &dyn UtcOffsetSource) {
    if matches!(value, Value::Null) {
        out.push_str("NULL");
        return;
    }
    let start = out.len();
    value.write_plain(out, zone);
    let plain = out.split_off(start);
    write_markdown_text(out, &plain);
}

/// 글 하나(열 이름)를 표의 칸 글로 `out` 뒤에 쓴다. [`write_markdown_cell`]과 같이 이스케이프한다.
pub fn write_markdown_text(out: &mut String, text: &str) {
    out.reserve(text.len());
    let mut before = None;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => out.push_str("<br>"),
            '<' => out.push_str("&lt;"),
            '&' => out.push_str("&amp;"),
            '\\' | '|' | '*' | '`' | '~' | '[' | ']' => {
                out.push('\\');
                out.push(ch);
            }
            // 낱말 안의 `_`(`user_id`)는 꾸밈으로 읽히지 않는다.
            '_' if !(before.is_some_and(char::is_alphanumeric)
                && chars.peek().copied().is_some_and(char::is_alphanumeric)) =>
            {
                out.push_str("\\_");
            }
            ch => out.push(ch),
        }
        before = Some(ch);
    }
}

#[cfg(test)]
mod tests {
    use super::write_markdown_cell;
    use crate::value::{FixedOffset, Value};

    fn cell(value: &Value) -> String {
        let mut out = String::new();
        write_markdown_cell(&mut out, value, &FixedOffset::UTC);
        out
    }

    fn text(text: &str) -> String {
        cell(&Value::Text(text.into()))
    }

    #[test]
    fn plain_values_are_written_as_they_are() {
        assert_eq!(cell(&Value::Int(-5)), "-5");
        assert_eq!(cell(&Value::Null), "NULL");
        assert_eq!(text("김철수 user_id 3.5"), "김철수 user_id 3.5");
    }

    /// 표의 칸이나 꾸밈으로 읽힐 글자가 값 그대로 보인다.
    #[test]
    fn marks_are_escaped() {
        assert_eq!(text("a|b"), "a\\|b");
        assert_eq!(text("a\\|b"), "a\\\\\\|b");
        assert_eq!(
            text("*굵게* `코드` ~~줄~~"),
            "\\*굵게\\* \\`코드\\` \\~\\~줄\\~\\~"
        );
        assert_eq!(text("[글](주소)"), "\\[글\\](주소)");
        assert_eq!(text("<b>&amp;"), "&lt;b>&amp;amp;");
        assert_eq!(text("__init__ a_b"), "\\_\\_init\\_\\_ a_b");
    }

    #[test]
    fn line_breaks_stay_in_the_cell() {
        assert_eq!(text("a\nb\r\nc\rd"), "a<br>b<br>c<br>d");
    }
}
