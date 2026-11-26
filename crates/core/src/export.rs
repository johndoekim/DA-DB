//! 결과를 글자 표(탭 구분, CSV)로 쓰는 칸 하나. 복사(탭 구분)와 CSV 내보내기가 쓴다.
//!
//! 칸에 나누는 글자, 줄바꿈, `"`가 있으면 `"`로 감싸고 안의 `"`는 `""`로 쓴다(RFC 4180). 엑셀에 붙여
//! 넣거나 열 때 칸이 어긋나지 않게 하기 위해서다.

use crate::value::{UtcOffsetSource, Value};

/// CSV 파일 맨 앞에 쓰는 UTF-8 BOM. 엑셀이 이것을 보고 UTF-8로 읽어 한글이 깨지지 않는다.
pub const CSV_BOM: &str = "\u{feff}";

/// 칸을 나누는 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextTable {
    /// 탭으로 나누고 줄은 `\n`으로 끝낸다. 클립보드에 쓴다.
    Tsv,
    /// 쉼표로 나누고 줄은 `\r\n`으로 끝낸다(RFC 4180). 파일에 쓴다.
    Csv,
}

impl TextTable {
    /// 칸을 나누는 글자.
    #[must_use]
    pub const fn separator(self) -> char {
        match self {
            Self::Tsv => '\t',
            Self::Csv => ',',
        }
    }

    /// 줄 끝.
    #[must_use]
    pub const fn line_end(self) -> &'static str {
        match self {
            Self::Tsv => "\n",
            Self::Csv => "\r\n",
        }
    }

    /// 이 글자가 든 칸은 감싸야 한다.
    const fn needs_quote(self, ch: char) -> bool {
        matches!(ch, '"' | '\n' | '\r') || ch == self.separator()
    }
}

/// 값 하나를 칸으로 `out` 뒤에 쓴다. 값은 [`Value::write_plain`]의 자르지 않은 글자다. NULL은 빈 칸이다.
pub fn write_field(out: &mut String, value: &Value, table: TextTable, zone: &dyn UtcOffsetSource) {
    let start = out.len();
    value.write_plain(out, zone);
    quote_from(out, start, table);
}

/// 열 이름을 칸으로 `out` 뒤에 쓴다.
pub fn write_name(out: &mut String, name: &str, table: TextTable) {
    let start = out.len();
    out.push_str(name);
    quote_from(out, start, table);
}

/// `out[start..]`에 감쌀 글자가 있으면 감싼다. 감쌀 때만 그 부분을 한 번 옮겨 쓴다.
fn quote_from(out: &mut String, start: usize, table: TextTable) {
    if !out[start..].chars().any(|ch| table.needs_quote(ch)) {
        return;
    }
    let raw = out.split_off(start);
    out.reserve(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        if ch == '"' {
            out.push('"');
        }
        out.push(ch);
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::{TextTable, write_field, write_name};
    use crate::value::{FixedOffset, Value};

    fn field(value: &Value, table: TextTable) -> String {
        let mut out = String::new();
        write_field(&mut out, value, table, &FixedOffset::UTC);
        out
    }

    fn text(text: &str) -> Value {
        Value::Text(text.into())
    }

    #[test]
    fn tsv_quotes_tabs_newlines_and_quotes() {
        assert_eq!(field(&text("a\tb"), TextTable::Tsv), "\"a\tb\"");
        assert_eq!(field(&text("a\nb"), TextTable::Tsv), "\"a\nb\"");
        assert_eq!(field(&text("a\rb"), TextTable::Tsv), "\"a\rb\"");
        assert_eq!(
            field(&text("say \"hi\""), TextTable::Tsv),
            "\"say \"\"hi\"\"\""
        );
        assert_eq!(field(&text("a,b"), TextTable::Tsv), "a,b");
        assert_eq!(field(&Value::Null, TextTable::Tsv), "");
        assert_eq!(field(&Value::Int(-5), TextTable::Tsv), "-5");
    }

    #[test]
    fn csv_quotes_commas_and_newlines() {
        assert_eq!(field(&text("a,b"), TextTable::Csv), "\"a,b\"");
        assert_eq!(field(&text("줄\n바꿈"), TextTable::Csv), "\"줄\n바꿈\"");
        assert_eq!(field(&text("a\rb"), TextTable::Csv), "\"a\rb\"");
        assert_eq!(field(&text("x\"y"), TextTable::Csv), "\"x\"\"y\"");
        assert_eq!(field(&text("a\tb"), TextTable::Csv), "a\tb");
        assert_eq!(field(&Value::Null, TextTable::Csv), "");

        let mut name = String::new();
        write_name(&mut name, "x,y", TextTable::Csv);
        assert_eq!(name, "\"x,y\"");
    }

    #[test]
    fn fields_append_to_existing_text() {
        let mut out = "id,".to_owned();

        write_field(&mut out, &text("a,b"), TextTable::Csv, &FixedOffset::UTC);
        out.push(TextTable::Csv.separator());
        write_name(&mut out, "plain", TextTable::Csv);

        assert_eq!(out, "id,\"a,b\",plain");
    }
}
