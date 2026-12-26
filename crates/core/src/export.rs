//! 결과를 파일·클립보드에 쓰는 값 글자. I/O가 없는 순수 함수다.
//!
//! 글자 표(탭 구분, CSV)는 이 파일에 있다. 칸에 나누는 글자, 줄바꿈, `"`가 있으면 `"`로 감싸고 안의 `"`는 `""`로
//! 쓴다(RFC 4180). 엑셀에 붙여 넣거나 열 때 칸이 어긋나지 않게 하기 위해서다. JSON, SQL `INSERT`, XLSX(#83)와
//! Markdown(#164)은 하위 모듈에 있다.

#[cfg(test)]
mod format_tests;
mod json;
mod markdown;
mod sql;
mod xlsx;

pub(crate) use json::is_json_number;
pub use json::{json_keys, write_json_string, write_json_value};
pub use markdown::{write_markdown_cell, write_markdown_text};
pub(crate) use sql::{Escapes, write_literal, write_text_literal};
pub use sql::{insert_prefix, write_sql_literal};
pub use xlsx::{
    XLSX_CONTENT_TYPES, XLSX_MAX_CELL_CHARS, XLSX_MAX_COLUMNS, XLSX_MAX_ROWS, XLSX_ROOT_RELS,
    XLSX_SHEET_END, XLSX_SHEET_START, XLSX_STYLES, XlsxCell, write_xlsx_cell, write_xlsx_header,
    xlsx_column_name, xlsx_workbook, xlsx_workbook_rels,
};

use crate::tr;
use crate::value::{UtcOffsetSource, Value};

/// CSV 파일 맨 앞에 쓰는 UTF-8 BOM. 엑셀이 이것을 보고 UTF-8로 읽어 한글이 깨지지 않는다.
pub const CSV_BOM: &str = "\u{feff}";

/// 칸을 나누는 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextTable {
    /// 탭으로 나누고 줄은 `\n`으로 끝낸다. 클립보드에 쓴다.
    Tsv,
    /// 고른 글자로 나누고 줄은 `\r\n`으로 끝낸다(RFC 4180). 파일에 쓴다.
    Csv(CsvSeparator),
}

/// CSV 파일의 칸 나누는 글자(#83 23-16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CsvSeparator {
    /// 쉼표. RFC 4180과 같다.
    #[default]
    Comma,
    /// 세미콜론. 소수점이 쉼표인 지역의 엑셀이 쓴다.
    Semicolon,
    /// 탭.
    Tab,
    /// 세로 막대(`|`).
    Pipe,
}

impl CsvSeparator {
    /// 모든 구분자(고르는 창의 순서).
    pub const ALL: [Self; 4] = [Self::Comma, Self::Semicolon, Self::Tab, Self::Pipe];

    /// 나누는 글자.
    #[must_use]
    pub const fn char(self) -> char {
        self.byte() as char
    }

    /// 구분자 바이트. 모두 ASCII다.
    pub(crate) const fn byte(self) -> u8 {
        match self {
            Self::Comma => b',',
            Self::Semicolon => b';',
            Self::Tab => b'\t',
            Self::Pipe => b'|',
        }
    }
}

/// 내보낼 파일 형식(#83).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportFormat {
    /// 구분자로 나눈 글.
    #[default]
    Csv,
    /// 행마다 객체 하나인 배열.
    Json,
    /// 행마다 `INSERT` 문장 하나.
    Sql,
    /// 엑셀 통합 문서.
    Xlsx,
}

impl ExportFormat {
    /// 모든 형식(고르는 창의 순서).
    pub const ALL: [Self; 4] = [Self::Csv, Self::Json, Self::Sql, Self::Xlsx];

    /// 파일 이름의 확장자.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Json => "json",
            Self::Sql => "sql",
            Self::Xlsx => "xlsx",
        }
    }

    /// 고르는 창의 이름.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Json => "JSON",
            Self::Sql => "SQL INSERT",
            Self::Xlsx => tr!("XLSX(엑셀)", "XLSX (Excel)"),
        }
    }

    /// 알림의 이름. 뒤에 조사가 붙는다.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Json => "JSON",
            Self::Sql => "SQL INSERT",
            Self::Xlsx => "XLSX",
        }
    }

    /// 이름과 `(으)로`: `CSV로`, `JSON으로`.
    #[must_use]
    pub fn with_ro(self) -> &'static str {
        match self {
            Self::Csv => tr!("CSV로", "CSV"),
            Self::Json => tr!("JSON으로", "JSON"),
            Self::Sql => tr!("SQL INSERT로", "SQL INSERT"),
            Self::Xlsx => tr!("XLSX로", "XLSX"),
        }
    }

    /// 이름과 `을/를`: `CSV를`, `JSON을`.
    #[must_use]
    pub fn with_object(self) -> &'static str {
        match self {
            Self::Csv => tr!("CSV를", "CSV"),
            Self::Json => tr!("JSON을", "JSON"),
            Self::Sql => tr!("SQL INSERT를", "SQL INSERT"),
            Self::Xlsx => tr!("XLSX를", "XLSX"),
        }
    }
}

/// CSV 파일의 인코딩(#83 23-16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CsvEncoding {
    /// UTF-8, 맨 앞에 BOM. 엑셀이 한글을 깨뜨리지 않고 연다.
    #[default]
    Utf8Bom,
    /// UTF-8, BOM 없음. 다른 프로그램이 BOM을 글자로 읽을 때.
    Utf8,
    /// CP949(windows-949, EUC-KR 확장). 바꿀 수 없는 글자는 `?`로 쓴다.
    Cp949,
}

impl CsvEncoding {
    /// 모든 인코딩(고르는 창의 순서).
    pub const ALL: [Self; 3] = [Self::Utf8Bom, Self::Utf8, Self::Cp949];

    /// 고르는 창의 이름.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8Bom => tr!("UTF-8(BOM)", "UTF-8 (BOM)"),
            Self::Utf8 => "UTF-8",
            Self::Cp949 => tr!("CP949(EUC-KR)", "CP949 (EUC-KR)"),
        }
    }
}

impl TextTable {
    /// 쉼표로 나누는 CSV.
    pub const CSV: Self = Self::Csv(CsvSeparator::Comma);

    /// 칸을 나누는 글자.
    #[must_use]
    pub const fn separator(self) -> char {
        match self {
            Self::Tsv => '\t',
            Self::Csv(separator) => separator.char(),
        }
    }

    /// 줄 끝.
    #[must_use]
    pub const fn line_end(self) -> &'static str {
        match self {
            Self::Tsv => "\n",
            Self::Csv(_) => "\r\n",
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
        assert_eq!(field(&text("a,b"), TextTable::CSV), "\"a,b\"");
        assert_eq!(field(&text("줄\n바꿈"), TextTable::CSV), "\"줄\n바꿈\"");
        assert_eq!(field(&text("a\rb"), TextTable::CSV), "\"a\rb\"");
        assert_eq!(field(&text("x\"y"), TextTable::CSV), "\"x\"\"y\"");
        assert_eq!(field(&text("a\tb"), TextTable::CSV), "a\tb");
        assert_eq!(field(&Value::Null, TextTable::CSV), "");

        let mut name = String::new();
        write_name(&mut name, "x,y", TextTable::CSV);
        assert_eq!(name, "\"x,y\"");
    }

    #[test]
    fn fields_append_to_existing_text() {
        let mut out = "id,".to_owned();

        write_field(&mut out, &text("a,b"), TextTable::CSV, &FixedOffset::UTC);
        out.push(TextTable::CSV.separator());
        write_name(&mut out, "plain", TextTable::CSV);

        assert_eq!(out, "id,\"a,b\",plain");
    }
}
