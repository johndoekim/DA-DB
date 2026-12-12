//! `COPY … TO STDOUT`이 보내는 줄을 값으로 푼다(PostgreSQL, #82).
//!
//! 서버는 `COPY TO`의 줄을 `CopyData` 메시지 하나에 한 행씩 보낸다. 줄 끝은 늘 `\n`이다. 형식과 선택지는 서버가
//! 알려 주지 않아 문장에서 읽는다([`copy_layout`](crate::copy_layout)). 값은 모두 글자(`Value::Text`)이고 NULL만
//! NULL이다. 바이트는 UTF-8로 읽고 잘못된 바이트는 대체 글자로 바꾼다.

use crate::value::Value;

/// `COPY`의 출력 형식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyFormat {
    /// `text`(기본): 구분자로 나누고, 특수 글자는 백슬래시로 이스케이프한다.
    Text,
    /// `csv`: 구분자로 나누고, 특수 글자가 든 값은 따옴표로 감싼다.
    Csv,
}

/// 줄을 열로 나누는 데 필요한 선택지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyOptions {
    /// 형식.
    pub format: CopyFormat,
    /// 열 구분자(한 바이트 글자). `text`는 탭, `csv`는 쉼표가 기본이다.
    pub delimiter: u8,
    /// NULL을 나타내는 글자. `text`는 `\N`, `csv`는 따옴표 없는 빈 칸이 기본이다.
    pub null: String,
    /// 첫 줄이 열 이름이다.
    pub header: bool,
    /// `csv` 따옴표(기본 `"`).
    pub quote: u8,
    /// `csv` 따옴표 안의 이스케이프(기본은 따옴표와 같다).
    pub escape: u8,
}

impl CopyOptions {
    /// `format`의 기본 선택지.
    #[must_use]
    pub fn defaults(format: CopyFormat) -> Self {
        match format {
            CopyFormat::Text => Self {
                format,
                delimiter: b'\t',
                null: "\\N".to_owned(),
                header: false,
                quote: b'"',
                escape: b'"',
            },
            CopyFormat::Csv => Self {
                format,
                delimiter: b',',
                null: String::new(),
                header: false,
                quote: b'"',
                escape: b'"',
            },
        }
    }
}

/// `COPY … TO STDOUT`의 줄을 어떻게 보일지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyLayout {
    /// 선택지대로 줄을 열로 나눈다.
    Columns(CopyOptions),
    /// 선택지를 읽지 못했다. 줄 하나를 한 칸에 그대로 보인다.
    Lines,
    /// `binary` 형식. 글자로 보일 수 없다.
    Binary,
    /// `ENCODING`이 UTF8이 아니다. 서버가 그 인코딩으로 바꿔 보내 글자로 풀 수 없다(SJIS 등은 글자 가운데 바이트가
    /// `\`, `|`일 수 있어 칸도 잘못 나눈다).
    OtherEncoding,
}

/// 줄 하나(`\n`으로 끝날 수 있다)를 값으로 풀어 `out`에 더한다. `Lines`면 줄 전체가 한 값이다.
pub fn decode_copy_line(line: &[u8], layout: &CopyLayout, out: &mut Vec<Value>) {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    match layout {
        CopyLayout::Columns(options) => match options.format {
            CopyFormat::Text => decode_text(line, options, out),
            CopyFormat::Csv => decode_csv(line, options, out),
        },
        CopyLayout::Lines | CopyLayout::Binary | CopyLayout::OtherEncoding => {
            out.push(text_value(line));
        }
    }
}

fn text_value(bytes: &[u8]) -> Value {
    Value::Text(String::from_utf8_lossy(bytes).into())
}

/// `text` 형식. 구분자로 나누고, 이스케이프를 풀기 전의 글자가 NULL 글자와 같으면 NULL이다. 값 안의 구분자는
/// `\`로 이스케이프되어 온다.
fn decode_text(line: &[u8], options: &CopyOptions, out: &mut Vec<Value>) {
    let mut start = 0;
    let mut index = 0;
    loop {
        match line.get(index) {
            Some(b'\\') => index += 2,
            Some(&byte) if byte != options.delimiter => index += 1,
            _ => {
                let end = index.min(line.len());
                let raw = &line[start..end];
                if raw == options.null.as_bytes() {
                    out.push(Value::Null);
                } else {
                    out.push(text_value(&unescape_text(raw)));
                }
                if end == line.len() {
                    break;
                }
                index = end + 1;
                start = index;
            }
        }
    }
}

/// `text` 형식의 백슬래시 이스케이프를 푼다. `\b \f \n \r \t \v`, 8진수(`\123`, 세 자리까지), 16진수(`\x41`,
/// 두 자리까지), 그 밖의 `\글자`는 그 글자다. 8진·16진은 바이트라 여러 개가 UTF-8 글자 하나가 될 수 있다.
fn unescape_text(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut index = 0;
    while let Some(&byte) = raw.get(index) {
        index += 1;
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        let Some(&next) = raw.get(index) else {
            // 끝의 홀로 남은 `\`는 그대로 둔다(서버는 보내지 않는다).
            out.push(byte);
            break;
        };
        index += 1;
        match next {
            b'b' => out.push(0x08),
            b'f' => out.push(0x0c),
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'v' => out.push(0x0b),
            b'0'..=b'7' => {
                let mut value = u32::from(next - b'0');
                for _ in 0..2 {
                    match raw.get(index) {
                        Some(&digit @ b'0'..=b'7') => {
                            value = value * 8 + u32::from(digit - b'0');
                            index += 1;
                        }
                        _ => break,
                    }
                }
                // 세 자리 8진수는 0o777까지라 한 바이트로 자른다(서버와 같다).
                out.push(value.to_le_bytes()[0]);
            }
            b'x' if raw.get(index).is_some_and(u8::is_ascii_hexdigit) => {
                let mut value = 0u8;
                for _ in 0..2 {
                    match raw
                        .get(index)
                        .and_then(|&digit| char::from(digit).to_digit(16))
                    {
                        Some(digit) => {
                            value = value * 16 + u8::try_from(digit).unwrap_or(0);
                            index += 1;
                        }
                        None => break,
                    }
                }
                out.push(value);
            }
            other => out.push(other),
        }
    }
    out
}

/// `csv` 형식. 따옴표로 감싼 값 안의 구분자·줄바꿈은 값이다. 따옴표 안에서 이스케이프 글자 뒤의 따옴표(이스케이프가
/// 따옴표와 같으면 `""`)는 따옴표 글자다. 따옴표 없는 칸이 NULL 글자와 같으면 NULL이고, 따옴표로 감싼 빈 칸은 빈
/// 글자다.
fn decode_csv(line: &[u8], options: &CopyOptions, out: &mut Vec<Value>) {
    let mut index = 0;
    loop {
        let mut value = Vec::new();
        let mut quoted = false;
        // 칸 하나: 따옴표 밖의 글자와 따옴표 안의 글자가 섞일 수 있다(서버는 칸 전체를 감싼다).
        while let Some(&byte) = line.get(index) {
            if byte == options.delimiter {
                break;
            }
            index += 1;
            if byte != options.quote {
                value.push(byte);
                continue;
            }
            quoted = true;
            while let Some(&inner) = line.get(index) {
                index += 1;
                let next = line.get(index).copied();
                if inner == options.escape
                    && (next == Some(options.quote)
                        || (next == Some(options.escape) && options.escape != options.quote))
                {
                    value.extend(next);
                    index += 1;
                } else if inner == options.quote {
                    break;
                } else {
                    value.push(inner);
                }
            }
        }
        if !quoted && value == options.null.as_bytes() {
            out.push(Value::Null);
        } else {
            out.push(text_value(&value));
        }
        if line.get(index) == Some(&options.delimiter) {
            index += 1;
        } else {
            break;
        }
    }
}

#[cfg(test)]
mod tests;
