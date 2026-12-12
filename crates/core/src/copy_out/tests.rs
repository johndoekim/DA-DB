use super::{CopyFormat, CopyLayout, CopyOptions, decode_copy_line};
use crate::value::Value;

fn text(text: &str) -> Value {
    Value::Text(text.into())
}

fn decode(line: &[u8], layout: &CopyLayout) -> Vec<Value> {
    let mut out = Vec::new();
    decode_copy_line(line, layout, &mut out);
    out
}

fn text_layout() -> CopyLayout {
    CopyLayout::Columns(CopyOptions::defaults(CopyFormat::Text))
}

fn csv_layout() -> CopyLayout {
    CopyLayout::Columns(CopyOptions::defaults(CopyFormat::Csv))
}

#[test]
fn text_splits_on_tab_and_reads_null() {
    assert_eq!(
        decode(b"1\tkim\t\\N\n", &text_layout()),
        [text("1"), text("kim"), Value::Null]
    );
    // 빈 칸은 빈 글자다.
    assert_eq!(decode(b"\t\n", &text_layout()), [text(""), text("")]);
}

#[test]
fn text_unescapes_backslashes() {
    assert_eq!(
        decode(b"a\\tb\\nc\\\\d\\\te", &text_layout()),
        [text("a\tb\nc\\d\te")],
        "이스케이프한 탭은 값 안의 글자다"
    );
    assert_eq!(
        decode(b"\\b\\f\\r\\v\\x41\\101\\q", &text_layout()),
        [text("\u{8}\u{c}\r\u{b}AAq")]
    );
    // 8진수 바이트 여러 개가 UTF-8 글자 하나다(é = C3 A9).
    assert_eq!(decode(b"\\303\\251", &text_layout()), [text("é")]);
    // `\N`이 다른 글자와 붙으면 NULL이 아니다(서버는 `\\N`으로 보낸다).
    assert_eq!(decode(b"\\\\N", &text_layout()), [text("\\N")]);
}

#[test]
fn text_with_custom_delimiter_and_null() {
    let options = CopyOptions {
        delimiter: b'|',
        null: String::new(),
        ..CopyOptions::defaults(CopyFormat::Text)
    };
    let layout = CopyLayout::Columns(options);
    assert_eq!(
        decode("한글|\\|x||끝".as_bytes(), &layout),
        [text("한글"), text("|x"), Value::Null, text("끝")]
    );
}

#[test]
fn csv_reads_quotes_and_null() {
    assert_eq!(
        decode(b"1,\"a,b\",,\"\"\n", &csv_layout()),
        [text("1"), text("a,b"), Value::Null, text("")],
        "따옴표 없는 빈 칸은 NULL, 따옴표로 감싼 빈 칸은 빈 글자"
    );
    assert_eq!(
        decode(b"\"say \"\"hi\"\"\",\"two\nlines\"\n", &csv_layout()),
        [text("say \"hi\""), text("two\nlines")]
    );
    assert_eq!(decode(b"", &csv_layout()), [Value::Null]);
}

#[test]
fn csv_with_escape_other_than_quote() {
    let options = CopyOptions {
        escape: b'\\',
        null: "NULL".to_owned(),
        delimiter: b';',
        ..CopyOptions::defaults(CopyFormat::Csv)
    };
    let layout = CopyLayout::Columns(options);
    assert_eq!(
        decode(b"\"a\\\"b\";\"c\\\\d\";NULL;\"NULL\"", &layout),
        [text("a\"b"), text("c\\d"), Value::Null, text("NULL")]
    );
}

#[test]
fn lines_keep_whole_line() {
    assert_eq!(
        decode(b"1\t2\n", &CopyLayout::Lines),
        [text("1\t2")],
        "줄 끝 줄바꿈만 뗀다"
    );
    // 잘못된 UTF-8 바이트는 대체 글자다.
    assert_eq!(decode(b"a\xffb", &CopyLayout::Lines), [text("a\u{fffd}b")]);
}
