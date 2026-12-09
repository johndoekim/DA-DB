//! 값 패널(#66)에 보일 값 글자: 자르지 않은 값, JSON·XML 정리, 바이트 16진 덤프.
//!
//! 셀 하나의 값만 만든다. 큰 값은 [`ViewLimits`]까지만 글자로 만든다(CLAUDE.md 5절).
//!
//! 정리는 글자를 한 번 훑으며 줄을 바꾸고 들여 쓴다. 트리를 만들지 않아 키 순서와 수 표기가 원래대로이고
//! 메모리는 결과 글자만큼이다. 짝이 맞는지만 보고 문법을 다 따지지는 않는다.

use super::{UtcOffsetSource, Value};

/// 값 글자를 만들 최대 크기.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewLimits {
    /// 글자 값을 이 바이트(UTF-8)까지만 만든다.
    pub text_bytes: usize,
    /// 바이트열을 이 바이트까지만 16진으로 만든다.
    pub bytes: usize,
}

/// 값 패널의 한도: 글자 1 MiB, 바이트 64 KiB(16진 약 300 KB).
pub const VIEW_LIMITS: ViewLimits = ViewLimits {
    text_bytes: 1 << 20,
    bytes: 64 << 10,
};

/// 값 패널에 보일 것.
#[derive(Debug, Clone, PartialEq)]
pub enum ValueView {
    /// SQL `NULL`.
    Null,
    /// 길이 0인 글자나 바이트열. NULL과 가른다.
    Empty(ValueSize),
    /// 보일 글자가 있다.
    Shown(ShownValue),
}

/// 보일 값 글자.
#[derive(Debug, Clone, PartialEq)]
pub struct ShownValue {
    /// 원문 글자. 바이트열은 16진 덤프다. 한도를 넘었으면 앞부분이다.
    pub raw: String,
    /// JSON·XML로 읽혀 들여 쓴 글자. 자른 값은 짝이 깨지므로 정리하지 않는다.
    pub pretty: Option<String>,
    /// 보이는 형식. 정리한 글자가 있으면 그 종류다.
    pub format: ViewFormat,
    /// 자르지 않은 값의 크기.
    pub size: ValueSize,
    /// 한도를 넘어 앞부분만 만들었다.
    pub truncated: bool,
}

/// 값 글자의 형식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewFormat {
    /// 그대로 보이는 글자.
    Text,
    /// JSON으로 읽혀 정리할 수 있다.
    Json,
    /// XML로 읽혀 정리할 수 있다.
    Xml,
    /// 바이트열의 16진 덤프.
    Hex,
}

/// 값의 크기.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueSize {
    /// 글자(`char`) 수.
    Chars(usize),
    /// 바이트 수.
    Bytes(usize),
}

impl ValueView {
    /// 셀 값 하나를 패널에 보일 것으로 바꾼다. `db_type`은 열의 DB 타입 이름이다(`xml`이면 XML로 정리해
    /// 본다). [`Value::TimestampTz`]는 `zone`의 오프셋으로 쓴다.
    #[must_use]
    pub fn of(
        value: &Value,
        db_type: &str,
        zone: &dyn UtcOffsetSource,
        limits: ViewLimits,
    ) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bytes(bytes) if bytes.is_empty() => Self::Empty(ValueSize::Bytes(0)),
            Value::Bytes(bytes) => {
                let shown = &bytes[..bytes.len().min(limits.bytes)];
                Self::Shown(ShownValue {
                    raw: hex_dump(shown),
                    pretty: None,
                    format: ViewFormat::Hex,
                    size: ValueSize::Bytes(bytes.len()),
                    truncated: shown.len() < bytes.len(),
                })
            }
            Value::Text(text) | Value::Json(text) | Value::Other(text) if text.is_empty() => {
                Self::Empty(ValueSize::Chars(0))
            }
            Value::Text(text) | Value::Json(text) | Value::Other(text) => {
                let json = matches!(value, Value::Json(_));
                Self::Shown(shown_text(text, json, db_type, limits))
            }
            other => {
                let mut text = String::new();
                other.write_plain(&mut text, zone);
                Self::Shown(shown_text(&text, false, db_type, limits))
            }
        }
    }
}

/// 글자 값을 한도까지 자르고, 자르지 않았으면 JSON·XML 정리를 해 본다. `json`이면 JSON 값이다(글자가 `{`·`[`로
/// 시작하지 않아도 정리한다).
fn shown_text(text: &str, json: bool, db_type: &str, limits: ViewLimits) -> ShownValue {
    let size = ValueSize::Chars(text.chars().count());
    if text.len() > limits.text_bytes {
        return ShownValue {
            raw: text[..text.floor_char_boundary(limits.text_bytes)].to_owned(),
            pretty: None,
            format: ViewFormat::Text,
            size,
            truncated: true,
        };
    }
    let start = text.trim_start();
    let (pretty, format) = if json || start.starts_with(['{', '[']) {
        (pretty_json(text), ViewFormat::Json)
    } else if db_type.eq_ignore_ascii_case("xml") || start.starts_with('<') {
        (pretty_xml(text), ViewFormat::Xml)
    } else {
        (None, ViewFormat::Text)
    };
    ShownValue {
        raw: text.to_owned(),
        format: if pretty.is_some() {
            format
        } else {
            ViewFormat::Text
        },
        pretty,
        size,
        truncated: false,
    }
}

/// 들여 쓰기 한 단계.
const INDENT: &str = "  ";

fn new_line(out: &mut String, depth: usize) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str(INDENT);
    }
}

/// JSON 글자를 두 칸씩 들여 쓴다. 키 순서, 수 표기, 문자열은 원래대로이고 문자열 밖의 공백은 다시 쓴다. 빈
/// 객체·배열은 `{}`·`[]` 한 줄이다. 객체·배열이 아닌 값은 앞뒤 공백만 뗀다.
///
/// 괄호 짝이 맞지 않거나, 문자열이 닫히지 않았거나, 최상위 값 뒤에 글자가 더 있으면 `None`.
#[must_use]
pub fn pretty_json(text: &str) -> Option<String> {
    let text = text.trim();
    if !text.starts_with(['{', '[']) {
        return Some(text.to_owned());
    }
    let mut out = String::with_capacity(text.len() + text.len() / 2);
    let mut open: Vec<char> = Vec::new();
    // 여는 괄호를 쓴 뒤 다음 글자를 아직 쓰지 않았다. 닫는 괄호가 바로 오면 한 줄(`{}`)로 둔다.
    let mut just_opened = false;
    let mut in_string = false;
    let mut escaped = false;
    let mut done = false;
    for ch in text.chars() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if ch.is_ascii_whitespace() {
            continue;
        }
        if done {
            return None;
        }
        match ch {
            '}' | ']' => {
                let opener = open.pop()?;
                if (opener, ch) != ('{', '}') && (opener, ch) != ('[', ']') {
                    return None;
                }
                if !just_opened {
                    new_line(&mut out, open.len());
                }
                just_opened = false;
                out.push(ch);
                done = open.is_empty();
                continue;
            }
            _ if just_opened => {
                new_line(&mut out, open.len());
                just_opened = false;
            }
            _ => {}
        }
        match ch {
            '{' | '[' => {
                out.push(ch);
                open.push(ch);
                just_opened = true;
            }
            ',' => {
                if open.is_empty() {
                    return None;
                }
                out.push(',');
                new_line(&mut out, open.len());
            }
            ':' => out.push_str(": "),
            '"' => {
                out.push('"');
                in_string = true;
            }
            _ => out.push(ch),
        }
    }
    (done && !in_string).then_some(out)
}

/// XML 조각 하나.
#[derive(Debug, PartialEq)]
enum XmlPiece<'a> {
    /// 여는 태그(`<a x="1">`)와 이름.
    Open(&'a str, &'a str),
    /// 닫는 태그(`</a>`)와 이름.
    Close(&'a str, &'a str),
    /// 빈 요소(`<a/>`), 주석, CDATA, 처리 지시, 선언. 줄 하나로 둔다.
    Single(&'a str),
    /// 태그 사이 글자(앞뒤 공백을 뗐다).
    Text(&'a str),
}

/// XML 글자를 조각으로 나눈다. 태그가 닫히지 않았으면 `None`.
fn xml_pieces(text: &str) -> Option<Vec<XmlPiece<'_>>> {
    let mut pieces = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            push_xml_text(&mut pieces, rest);
            break;
        };
        push_xml_text(&mut pieces, &rest[..lt]);
        rest = &rest[lt..];
        let (end_marker, single) = if rest.starts_with("<!--") {
            ("-->", true)
        } else if rest.starts_with("<![CDATA[") {
            ("]]>", true)
        } else if rest.starts_with("<?") {
            ("?>", true)
        } else {
            ("", false)
        };
        let len = if single {
            rest.find(end_marker)? + end_marker.len()
        } else {
            tag_len(rest)?
        };
        let tag = &rest[..len];
        rest = &rest[len..];
        let piece = if single || tag.starts_with("<!") || tag.ends_with("/>") {
            XmlPiece::Single(tag)
        } else if let Some(name) = tag.strip_prefix("</") {
            XmlPiece::Close(tag, tag_name(name))
        } else {
            XmlPiece::Open(tag, tag_name(&tag[1..]))
        };
        pieces.push(piece);
    }
    Some(pieces)
}

/// `<`로 시작하는 태그의 길이(`>`까지). 따옴표 안의 `>`는 건너뛴다. 닫히지 않았으면 `None`.
fn tag_len(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (ix, ch) in tag.char_indices() {
        match (quote, ch) {
            (None, '"' | '\'') => quote = Some(ch),
            (Some(q), _) if q == ch => quote = None,
            (None, '>') => return Some(ix + 1),
            _ => {}
        }
    }
    None
}

/// 태그 이름: 공백, `/`, `>` 앞까지.
fn tag_name(rest: &str) -> &str {
    let end = rest
        .find(|ch: char| ch.is_whitespace() || ch == '/' || ch == '>')
        .unwrap_or(rest.len());
    &rest[..end]
}

fn push_xml_text<'a>(pieces: &mut Vec<XmlPiece<'a>>, text: &'a str) {
    let text = text.trim();
    if !text.is_empty() {
        pieces.push(XmlPiece::Text(text));
    }
}

/// XML 글자를 두 칸씩 들여 쓴다. 글자만 든 요소(`<a>x</a>`)와 빈 요소는 한 줄이고, 주석·CDATA·처리 지시는 줄
/// 하나다. 글자와 요소가 섞이면 글자를 줄 하나로 두고 앞뒤 공백을 뗀다.
///
/// 닫는 태그가 여는 태그와 맞지 않거나, 닫히지 않은 요소·태그가 있으면 `None`.
#[must_use]
pub fn pretty_xml(text: &str) -> Option<String> {
    let pieces = xml_pieces(text)?;
    let mut out = String::with_capacity(text.len() + text.len() / 2);
    let mut open: Vec<&str> = Vec::new();
    let mut ix = 0;
    while let Some(piece) = pieces.get(ix) {
        if !out.is_empty() {
            new_line(
                &mut out,
                open.len()
                    .saturating_sub(usize::from(matches!(piece, XmlPiece::Close(..)))),
            );
        }
        match *piece {
            XmlPiece::Open(tag, name) => {
                out.push_str(tag);
                // 글자 하나와 닫는 태그, 또는 바로 닫는 태그가 오면 한 줄로 둔다.
                match (pieces.get(ix + 1), pieces.get(ix + 2)) {
                    (Some(XmlPiece::Text(inner)), Some(XmlPiece::Close(close, end)))
                        if *end == name =>
                    {
                        out.push_str(inner);
                        out.push_str(close);
                        ix += 3;
                        continue;
                    }
                    (Some(XmlPiece::Close(close, end)), _) if *end == name => {
                        out.push_str(close);
                        ix += 2;
                        continue;
                    }
                    _ => open.push(name),
                }
            }
            XmlPiece::Close(tag, name) => {
                if open.pop()? != name {
                    return None;
                }
                out.push_str(tag);
            }
            XmlPiece::Single(text) | XmlPiece::Text(text) => out.push_str(text),
        }
        ix += 1;
    }
    open.is_empty().then_some(out)
}

/// 바이트열의 16진 덤프. 줄마다 주소(8자리), 16바이트(8바이트마다 한 칸 더), 출력할 수 있는 ASCII 글자(그 밖은
/// `.`)다. 줄은 `\n`으로 잇고 끝에 붙이지 않는다.
#[must_use]
pub fn hex_dump(bytes: &[u8]) -> String {
    const WIDTH: usize = 16;
    // 주소 10 + 바이트 50 + 글자 칸 18 + 줄바꿈 1
    let mut out = String::with_capacity(bytes.len().div_ceil(WIDTH) * 79);
    for (line, chunk) in bytes.chunks(WIDTH).enumerate() {
        if line > 0 {
            out.push('\n');
        }
        let offset = line * WIDTH;
        for shift in (0..8).rev() {
            out.push(char::from(super::HEX_DIGITS[(offset >> (shift * 4)) & 0xf]));
        }
        out.push_str("  ");
        for ix in 0..WIDTH {
            match chunk.get(ix) {
                Some(&byte) => {
                    super::push_hex(&mut out, byte);
                    out.push(' ');
                }
                None => out.push_str("   "),
            }
            if ix == 7 {
                out.push(' ');
            }
        }
        out.push_str(" |");
        out.extend(chunk.iter().map(|&byte| {
            if byte.is_ascii_graphic() || byte == b' ' {
                char::from(byte)
            } else {
                '.'
            }
        }));
        out.push('|');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::FixedOffset;

    const UTC: FixedOffset = FixedOffset::UTC;

    fn shown(view: ValueView) -> ShownValue {
        match view {
            ValueView::Shown(shown) => shown,
            other => panic!("보이는 값이 아니다: {other:?}"),
        }
    }

    fn of(value: &Value, db_type: &str) -> ValueView {
        ValueView::of(value, db_type, &UTC, VIEW_LIMITS)
    }

    #[test]
    fn json_object_and_array_are_indented() {
        let text = r#"{"b":1,"a":[1,2,{"c":null}],"d":{}}"#;
        assert_eq!(
            pretty_json(text).as_deref(),
            Some(
                "{\n  \"b\": 1,\n  \"a\": [\n    1,\n    2,\n    {\n      \"c\": null\n    }\n  ],\n  \"d\": {}\n}"
            )
        );
    }

    /// 키 순서, 수 표기, 문자열 안의 괄호·쉼표·이스케이프한 따옴표는 그대로다.
    #[test]
    fn json_keeps_order_numbers_and_strings() {
        let text = r#"{"z":1.50,"y":1e3,"s":"a{b},[c]: \"q\" \\"}"#;
        assert_eq!(
            pretty_json(text).as_deref(),
            Some("{\n  \"z\": 1.50,\n  \"y\": 1e3,\n  \"s\": \"a{b},[c]: \\\"q\\\" \\\\\"\n}")
        );
    }

    /// 원문의 공백과 줄바꿈은 버리고 다시 쓴다. 빈 객체·배열은 한 줄이다.
    #[test]
    fn json_whitespace_is_rewritten() {
        let text = "[ {\n\t\"a\" :  [ ] } ,\r\n {  } ]";
        assert_eq!(
            pretty_json(text).as_deref(),
            Some("[\n  {\n    \"a\": []\n  },\n  {}\n]")
        );
    }

    #[test]
    fn broken_json_is_refused() {
        for text in [
            r#"{"a":1"#,
            r#"{"a":1]"#,
            r#"{"a":"x}"#,
            r#"{"a":1}}"#,
            r#"{"a":1} {"b":2}"#,
            "[1,2]x",
        ] {
            assert_eq!(pretty_json(text), None, "{text}");
        }
    }

    /// 객체·배열이 아닌 JSON 값은 앞뒤 공백만 떼고 그대로 둔다.
    #[test]
    fn json_scalar_is_kept() {
        assert_eq!(pretty_json(" \"x\" ").as_deref(), Some("\"x\""));
        assert_eq!(pretty_json("12").as_deref(), Some("12"));
    }

    #[test]
    fn xml_elements_are_indented() {
        let text = r#"<?xml version="1.0"?><root a="1"><item>x</item><empty/><!-- note --><list><v>1</v><v></v></list></root>"#;
        assert_eq!(
            pretty_xml(text).as_deref(),
            Some(
                "<?xml version=\"1.0\"?>\n<root a=\"1\">\n  <item>x</item>\n  <empty/>\n  <!-- note -->\n  <list>\n    <v>1</v>\n    <v></v>\n  </list>\n</root>"
            )
        );
    }

    /// 속성 값 안의 `>`는 태그 끝이 아니다. CDATA는 안의 `<`·`>`와 함께 줄 하나다.
    #[test]
    fn xml_quotes_and_cdata_are_kept() {
        let text = "<a t='x>y'><![CDATA[<b> & </b>]]></a>";
        assert_eq!(
            pretty_xml(text).as_deref(),
            Some("<a t='x>y'>\n  <![CDATA[<b> & </b>]]>\n</a>")
        );
    }

    /// 글자와 요소가 섞인 요소는 글자를 줄 하나로 둔다. 글자의 앞뒤 공백은 뗀다.
    #[test]
    fn xml_mixed_content_gets_own_lines() {
        let text = "<p>\n  hello <b>bold</b> end </p>";
        assert_eq!(
            pretty_xml(text).as_deref(),
            Some("<p>\n  hello\n  <b>bold</b>\n  end\n</p>")
        );
    }

    #[test]
    fn broken_xml_is_refused() {
        for text in [
            "<a><b></a></b>",
            "<a>",
            "<a",
            "</a>",
            "<a></a><b",
            "<a x='1></a>",
        ] {
            assert_eq!(pretty_xml(text), None, "{text}");
        }
    }

    #[test]
    fn hex_dump_has_offset_bytes_and_text() {
        let bytes = b"Hello, world!\n\x00\xffABCDEFGH";
        assert_eq!(
            hex_dump(bytes),
            "00000000  48 65 6c 6c 6f 2c 20 77  6f 72 6c 64 21 0a 00 ff  |Hello, world!...|\n\
             00000010  41 42 43 44 45 46 47 48                           |ABCDEFGH|"
        );
        assert_eq!(hex_dump(&[]), "");
    }

    #[test]
    fn null_and_empty_are_told_apart() {
        assert_eq!(of(&Value::Null, "text"), ValueView::Null);
        assert_eq!(
            of(&Value::Text("".into()), "text"),
            ValueView::Empty(ValueSize::Chars(0))
        );
        assert_eq!(
            of(&Value::Bytes(Box::new([])), "bytea"),
            ValueView::Empty(ValueSize::Bytes(0))
        );
    }

    #[test]
    fn text_keeps_line_breaks() {
        let view = shown(of(&Value::Text("a\nb\t한".into()), "text"));
        assert_eq!(view.raw, "a\nb\t한");
        assert_eq!(view.pretty, None);
        assert_eq!(view.format, ViewFormat::Text);
        assert_eq!(view.size, ValueSize::Chars(5));
        assert!(!view.truncated);
    }

    #[test]
    fn json_value_and_json_text_are_pretty() {
        let view = shown(of(&Value::Json(r#"{"a":1}"#.into()), "jsonb"));
        assert_eq!(view.raw, r#"{"a":1}"#);
        assert_eq!(view.pretty.as_deref(), Some("{\n  \"a\": 1\n}"));
        assert_eq!(view.format, ViewFormat::Json);

        let text = shown(of(&Value::Text(" [1,2] ".into()), "text"));
        assert_eq!(text.pretty.as_deref(), Some("[\n  1,\n  2\n]"));
        assert_eq!(text.format, ViewFormat::Json);

        let plain = shown(of(&Value::Text("{not json".into()), "text"));
        assert_eq!(plain.pretty, None);
        assert_eq!(plain.format, ViewFormat::Text);
    }

    #[test]
    fn xml_type_and_xml_text_are_pretty() {
        let view = shown(of(&Value::Other("<a><b>1</b></a>".into()), "xml"));
        assert_eq!(view.pretty.as_deref(), Some("<a>\n  <b>1</b>\n</a>"));
        assert_eq!(view.format, ViewFormat::Xml);

        let text = shown(of(&Value::Text("<a/>".into()), "varchar"));
        assert_eq!(text.format, ViewFormat::Xml);

        let less = shown(of(&Value::Text("< 3".into()), "text"));
        assert_eq!(less.format, ViewFormat::Text);
    }

    #[test]
    fn bytes_are_shown_as_hex() {
        let view = shown(of(&Value::Bytes(Box::new(*b"AB")), "bytea"));
        assert_eq!(
            view.raw,
            "00000000  41 42                                             |AB|"
        );
        assert_eq!(view.format, ViewFormat::Hex);
        assert_eq!(view.size, ValueSize::Bytes(2));
    }

    /// 한도를 넘으면 앞부분만(글자 경계에서) 만들고 정리하지 않는다. 크기는 전체 값이다.
    #[test]
    fn large_values_are_cut() {
        let limits = ViewLimits {
            text_bytes: 5,
            bytes: 3,
        };
        let text = Value::Text("가나다".into()); // 9바이트
        let view = shown(ValueView::of(&text, "text", &UTC, limits));
        assert_eq!(view.raw, "가");
        assert_eq!(view.size, ValueSize::Chars(3));
        assert!(view.truncated);

        let json = Value::Json(r#"{"a":1}"#.into());
        let view = shown(ValueView::of(&json, "json", &UTC, limits));
        assert_eq!(view.raw, r#"{"a":"#);
        assert_eq!(view.pretty, None);
        assert_eq!(view.format, ViewFormat::Text);

        let bytes = Value::Bytes(Box::new(*b"ABCD"));
        let view = shown(ValueView::of(&bytes, "bytea", &UTC, limits));
        assert_eq!(view.raw, hex_dump(b"ABC"));
        assert_eq!(view.size, ValueSize::Bytes(4));
        assert!(view.truncated);
    }

    #[test]
    fn other_values_use_plain_text() {
        let view = shown(of(&Value::Int(42), "int8"));
        assert_eq!(view.raw, "42");
        assert_eq!(view.size, ValueSize::Chars(2));
        assert_eq!(view.format, ViewFormat::Text);
    }
}
