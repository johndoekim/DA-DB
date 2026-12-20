//! XLSX 내보내기의 칸과 고정 부분(#83 23-14).
//!
//! 파일 묶기(ZIP)와 압축은 앱이 한다. 여기서는 엑셀이 읽는 XML 글자만 만든다. 글자 칸은 공유 문자열표 없이 칸 안에
//! 넣는다(`inlineStr`). 표를 다 쓰기 전에 문자열표를 쓸 수 없어서다.
//!
//! [`XLSX_CONTENT_TYPES`]는 `.xml`의 기본 형식을 워크시트로 두고 통합 문서와 스타일만 따로 적는다. 시트가 몇 개인지
//! 몰라도 맨 앞에 쓸 수 있다.

use std::fmt::Write as _;

use super::json::is_json_number;
use crate::value::{MICROS_PER_DAY, UtcOffsetSource, Value, display_float};

/// 시트 하나의 최대 행 수(열 이름 행 포함).
pub const XLSX_MAX_ROWS: u32 = 1_048_576;
/// 시트 하나의 최대 열 수.
pub const XLSX_MAX_COLUMNS: usize = 16_384;
/// 칸 하나의 최대 글자 수(UTF-16 단위).
pub const XLSX_MAX_CELL_CHARS: usize = 32_767;

/// [`XLSX_STYLES`]의 칸 서식 번호.
const STYLE_HEADER: u8 = 1;
const STYLE_DATE: u8 = 2;
const STYLE_DATETIME: u8 = 3;
const STYLE_TIME: u8 = 4;

/// 1970-01-01의 엑셀 일련번호.
const SERIAL_1970: i64 = 25_569;
/// 일련번호로 쓰는 날짜 범위(1970-01-01부터의 일 수): 1900-03-01부터 9999-12-31까지. 엑셀은 1900년을 윤년으로 세어
/// (없는 1900-02-29) 그 앞 날짜의 일련번호가 하루 어긋나므로 그 앞은 글자로 쓴다.
const FIRST_SERIAL_DAY: i64 = -25_508;
const LAST_SERIAL_DAY: i64 = 2_932_896;
/// 마지막 날(9999-12-31)에 일련번호로 쓰는 시각의 끝(하루 안의 마이크로초, 23:59:59.5 앞). 엑셀은 초로 반올림해
/// 보이므로 그 뒤는 10000년이 되어 `####`로 보인다.
const LAST_DAY_MICROS: i64 = MICROS_PER_DAY - 500_000;
/// 엑셀이 지키는 수의 유효 자릿수.
const EXCEL_DIGITS: usize = 15;
/// 엑셀이 담는 가장 큰 수의 정수 자릿수(약 1.8e308).
const EXCEL_INT_DIGITS: usize = 308;

/// `[Content_Types].xml`.
pub const XLSX_CONTENT_TYPES: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    "\n",
    r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
    r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
    r#"<Default Extension="xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#,
    r#"<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>"#,
    r#"<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>"#,
    "</Types>"
);

/// `_rels/.rels`.
pub const XLSX_ROOT_RELS: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    "\n",
    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>"#,
    "</Relationships>"
);

/// `xl/styles.xml`. 칸 서식 0 기본, 1 굵게(열 이름), 2 날짜, 3 날짜와 시각, 4 시각.
pub const XLSX_STYLES: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    "\n",
    r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
    r#"<numFmts count="3">"#,
    r#"<numFmt numFmtId="164" formatCode="yyyy-mm-dd"/>"#,
    r#"<numFmt numFmtId="165" formatCode="yyyy-mm-dd hh:mm:ss"/>"#,
    r#"<numFmt numFmtId="166" formatCode="hh:mm:ss"/>"#,
    "</numFmts>",
    r#"<fonts count="2">"#,
    r#"<font><sz val="11"/><name val="Calibri"/><family val="2"/></font>"#,
    r#"<font><b/><sz val="11"/><name val="Calibri"/><family val="2"/></font>"#,
    "</fonts>",
    r#"<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>"#,
    r#"<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>"#,
    r#"<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>"#,
    r#"<cellXfs count="5">"#,
    r#"<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>"#,
    r#"<xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/>"#,
    r#"<xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>"#,
    r#"<xf numFmtId="165" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>"#,
    r#"<xf numFmtId="166" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>"#,
    "</cellXfs>",
    r#"<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>"#,
    "</styleSheet>"
);

/// 시트 XML의 머리. 첫 행(열 이름)을 고정한다. 뒤에 `<row>`들과 [`XLSX_SHEET_END`]가 온다.
pub const XLSX_SHEET_START: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    "\n",
    r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
    r#"<sheetViews><sheetView workbookViewId="0">"#,
    r#"<pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/>"#,
    "</sheetView></sheetViews><sheetData>"
);

/// 시트 XML의 끝.
pub const XLSX_SHEET_END: &str = "</sheetData></worksheet>";

/// `xl/workbook.xml`. `sheets`는 시트 이름이고 `n`번째(0부터)가 `xl/worksheets/sheet{n+1}.xml`이다.
#[must_use]
pub fn xlsx_workbook(sheets: &[String]) -> String {
    let mut out = String::from(concat!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        "\n",
        r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" "#,
        r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>"#
    ));
    for (index, name) in sheets.iter().enumerate() {
        out.push_str(r#"<sheet name=""#);
        write_xml_escaped(&mut out, name);
        let _ = write!(out, r#"" sheetId="{id}" r:id="rId{id}"/>"#, id = index + 1);
    }
    out.push_str("</sheets></workbook>");
    out
}

/// `xl/_rels/workbook.xml.rels`. 시트 `count`개와 스타일.
#[must_use]
pub fn xlsx_workbook_rels(count: usize) -> String {
    let mut out = String::from(concat!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        "\n",
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#
    ));
    for id in 1..=count {
        let _ = write!(
            out,
            r#"<Relationship Id="rId{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{id}.xml"/>"#
        );
    }
    let _ = write!(
        out,
        r#"<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#,
        count + 1
    );
    out.push_str("</Relationships>");
    out
}

/// 열 번호(0부터)의 엑셀 열 이름: `A`, …, `Z`, `AA`, …, `XFD`.
#[must_use]
pub fn xlsx_column_name(index: usize) -> String {
    const LETTERS: &[u8; 26] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut letters = Vec::new();
    let mut rest = index + 1;
    while rest > 0 {
        letters.push(char::from(LETTERS[(rest - 1) % 26]));
        rest = (rest - 1) / 26;
    }
    letters.iter().rev().collect()
}

/// 칸 하나를 쓴 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XlsxCell {
    /// 쓰지 않았다(NULL).
    Empty,
    /// 썼다.
    Written,
    /// 칸 한도([`XLSX_MAX_CELL_CHARS`])를 넘는 글자를 잘라 썼다.
    Cut,
}

/// 열 이름 칸을 굵게 쓴다. 열 이름 행은 늘 1행이다.
pub fn write_xlsx_header(out: &mut String, column: &str, name: &str) -> XlsxCell {
    write_text_cell(out, column, 1, name, Some(STYLE_HEADER))
}

/// 값 칸 하나를 `<c r="{column}{row}">…</c>`로 `out` 뒤에 쓴다.
///
/// - NULL은 쓰지 않는다(빈 칸).
/// - 불린은 엑셀 불린이다.
/// - 정수·소수는 유효 자릿수가 15 이하이면 수, 넘으면 자릿수를 잃지 않게 글자다. 유한한 실수는 수, NaN·무한대는 글자다.
/// - 날짜·시각은 일련번호와 표시 형식이다. `timestamptz`는 화면처럼 `zone`의 날짜·시각이다(엑셀에 시간대가 없다).
///   1900-03-01 앞이나 9999년 뒤의 날짜, `24:00:00`은 글자다.
/// - 그 밖은 [`Value::write_plain`] 글자다.
pub fn write_xlsx_cell(
    out: &mut String,
    column: &str,
    row: u32,
    value: &Value,
    zone: &dyn UtcOffsetSource,
) -> XlsxCell {
    match value {
        Value::Null => XlsxCell::Empty,
        Value::Bool(value) => {
            write_value_cell(
                out,
                column,
                row,
                Some("b"),
                None,
                if *value { "1" } else { "0" },
            );
            XlsxCell::Written
        }
        Value::Int(value) => {
            let text = value.to_string();
            write_number_or_text(out, column, row, &text)
        }
        Value::Float(value) if value.is_finite() => {
            write_value_cell(out, column, row, None, None, &display_float(*value));
            XlsxCell::Written
        }
        Value::Decimal(text) => write_number_or_text(out, column, row, text),
        Value::Date(date) => {
            let days = i64::from(date.days());
            if (FIRST_SERIAL_DAY..=LAST_SERIAL_DAY).contains(&days) {
                let serial = (days + SERIAL_1970).to_string();
                write_value_cell(out, column, row, None, Some(STYLE_DATE), &serial);
                XlsxCell::Written
            } else {
                write_plain_cell(out, column, row, value, zone)
            }
        }
        Value::Timestamp(timestamp) => {
            write_datetime(out, column, row, timestamp.micros(), value, zone)
        }
        // 엑셀의 날짜에는 오프셋이 없다. PC 시간대로 맞춘 값은 열 전체가 같은 시간대지만, 값마다 오프셋이 다르면 떼는 순간
        // 어느 시점인지 알 수 없어 글자로 쓴다.
        Value::TimestampTz(timestamp) if timestamp.offset_minutes().is_some() => {
            write_plain_cell(out, column, row, value, zone)
        }
        Value::TimestampTz(timestamp) => {
            let offset = i64::from(zone.offset_seconds(timestamp.micros()));
            match timestamp.micros().checked_add(offset * 1_000_000) {
                Some(local) => write_datetime(out, column, row, local, value, zone),
                None => write_plain_cell(out, column, row, value, zone),
            }
        }
        Value::Time(time) if time.micros() < MICROS_PER_DAY => {
            let fraction = fraction_of_day(time.micros()).to_string();
            write_value_cell(out, column, row, None, Some(STYLE_TIME), &fraction);
            XlsxCell::Written
        }
        Value::Text(text) | Value::Json(text) | Value::Other(text) => {
            write_text_cell(out, column, row, text, None)
        }
        other => write_plain_cell(out, column, row, other, zone),
    }
}

/// 날짜와 시각(`micros`는 1970-01-01 00:00:00부터의 마이크로초)을 일련번호로 쓴다. 범위 밖이면 `value`의 글자다.
fn write_datetime(
    out: &mut String,
    column: &str,
    row: u32,
    micros: i64,
    value: &Value,
    zone: &dyn UtcOffsetSource,
) -> XlsxCell {
    let days = micros.div_euclid(MICROS_PER_DAY);
    let in_day = micros.rem_euclid(MICROS_PER_DAY);
    if !(FIRST_SERIAL_DAY..=LAST_SERIAL_DAY).contains(&days)
        || (days == LAST_SERIAL_DAY && in_day >= LAST_DAY_MICROS)
    {
        return write_plain_cell(out, column, row, value, zone);
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "일련번호는 3백만보다 작아 정확하다. 하루 안의 몫은 마이크로초까지면 된다"
    )]
    let serial = (days + SERIAL_1970) as f64 + fraction_of_day(in_day);
    write_value_cell(
        out,
        column,
        row,
        None,
        Some(STYLE_DATETIME),
        &serial.to_string(),
    );
    XlsxCell::Written
}

/// 하루 안의 마이크로초를 하루에 대한 몫으로.
#[expect(
    clippy::cast_precision_loss,
    reason = "하루의 마이크로초(8.64e10)는 f64가 정확히 담는다"
)]
fn fraction_of_day(micros: i64) -> f64 {
    micros as f64 / MICROS_PER_DAY as f64
}

/// 10진 글자 `text`를 엑셀이 자릿수를 잃지 않으면 수로, 아니면 글자로 쓴다.
fn write_number_or_text(out: &mut String, column: &str, row: u32, text: &str) -> XlsxCell {
    if is_exact_in_excel(text) {
        write_value_cell(out, column, row, None, None, text);
        XlsxCell::Written
    } else {
        write_text_cell(out, column, row, text, None)
    }
}

/// 지수 없는 10진 수 글자이고, 유효 자릿수가 15 이하이며, 엑셀이 담는 크기인지.
fn is_exact_in_excel(text: &str) -> bool {
    if !is_json_number(text) || text.contains(['e', 'E']) {
        return false;
    }
    let digits = text.trim_start_matches('-');
    let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
    let int = int.trim_start_matches('0');
    if int.len() > EXCEL_INT_DIGITS {
        return false;
    }
    let significant: String = int.chars().chain(frac.chars()).collect();
    significant.trim_matches('0').len() <= EXCEL_DIGITS
}

/// `<c r=…[ t=…][ s=…]><v>{value}</v></c>`.
fn write_value_cell(
    out: &mut String,
    column: &str,
    row: u32,
    kind: Option<&str>,
    style: Option<u8>,
    value: &str,
) {
    open_cell(out, column, row, kind, style);
    out.push_str("<v>");
    out.push_str(value);
    out.push_str("</v></c>");
}

fn open_cell(out: &mut String, column: &str, row: u32, kind: Option<&str>, style: Option<u8>) {
    let _ = write!(out, r#"<c r="{column}{row}""#);
    if let Some(style) = style {
        let _ = write!(out, r#" s="{style}""#);
    }
    if let Some(kind) = kind {
        let _ = write!(out, r#" t="{kind}""#);
    }
    out.push('>');
}

/// 값의 [`Value::write_plain`] 글자를 글자 칸으로 쓴다.
fn write_plain_cell(
    out: &mut String,
    column: &str,
    row: u32,
    value: &Value,
    zone: &dyn UtcOffsetSource,
) -> XlsxCell {
    let mut plain = String::new();
    value.write_plain(&mut plain, zone);
    write_text_cell(out, column, row, &plain, None)
}

/// 글자 칸(`inlineStr`). 칸 한도를 넘으면 잘라 쓰고 [`XlsxCell::Cut`]을 돌려준다.
fn write_text_cell(
    out: &mut String,
    column: &str,
    row: u32,
    text: &str,
    style: Option<u8>,
) -> XlsxCell {
    let (kept, cut) = cut_utf16(text, XLSX_MAX_CELL_CHARS);
    open_cell(out, column, row, Some("inlineStr"), style);
    out.push_str("<is><t");
    let edges = [kept.chars().next(), kept.chars().next_back()];
    if edges.into_iter().flatten().any(char::is_whitespace) {
        out.push_str(r#" xml:space="preserve""#);
    }
    out.push('>');
    write_xml_text(out, kept);
    out.push_str("</t></is></c>");
    if cut {
        XlsxCell::Cut
    } else {
        XlsxCell::Written
    }
}

/// `text`의 앞에서 UTF-16 단위 `limit`개까지(글자 가운데서 자르지 않는다)와, 잘랐는지.
fn cut_utf16(text: &str, limit: usize) -> (&str, bool) {
    let mut units = 0;
    for (at, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > limit {
            return (&text[..at], true);
        }
    }
    (text, false)
}

/// 칸 글자를 XML 글자로 쓴다. `&`·`<`·`>`는 엔티티로, XML에 쓸 수 없는 제어 문자와 CR은 OOXML 이스케이프(`_x000D_`)로
/// 쓴다. 원래 글자에 든 `_xHHHH_`는 엑셀이 풀지 않게 밑줄을 `_x005F_`로 쓴다.
fn write_xml_text(out: &mut String, text: &str) {
    for (at, ch) in text.char_indices() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\t' | '\n' => out.push(ch),
            '_' if looks_escaped(&text[at..]) => out.push_str("_x005F_"),
            ch if u32::from(ch) < 0x20 || matches!(ch, '\u{fffe}' | '\u{ffff}') => {
                let _ = write!(out, "_x{:04X}_", u32::from(ch));
            }
            ch => out.push(ch),
        }
    }
}

/// `_x` 뒤에 16진 숫자 넷과 `_`가 오는지.
fn looks_escaped(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 7
        && bytes[1] == b'x'
        && bytes[2..6].iter().all(u8::is_ascii_hexdigit)
        && bytes[6] == b'_'
}

/// 속성 값에 쓸 글자(`&`, `<`, `>`, `"`).
fn write_xml_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            ch => out.push(ch),
        }
    }
}
