//! CSV 읽기(#169). 글을 조각으로 받아 줄(레코드)마다 끊는다. 파일을 메모리에 다 올리지 않으려고 조각이 칸 한가운데서
//! 끊겨도 이어 읽는다.
//!
//! RFC 4180과 같되 너그럽다. 따옴표로 시작하지 않은 칸의 `"`는 글자이고, 닫는 따옴표 뒤의 글자는 값에 잇는다. 줄 끝은
//! `\r\n`, `\n`, `\r` 모두 받는다.

use thiserror::Error;

use crate::export::CsvSeparator;
use crate::tr_format;

/// 줄 하나의 크기 한도(바이트). 닫는 따옴표가 빠진 파일은 끝까지가 한 칸이 되므로 여기서 멈춘다.
const MAX_RECORD_BYTES: usize = 64 * 1024 * 1024;

/// CSV로 읽지 못한 까닭. 줄 번호는 1부터다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum CsvError {
    /// 파일이 끝났는데 따옴표가 닫히지 않았다.
    #[error("{}", tr_format!(
        "{line}번째 줄에서 연 따옴표가 닫히지 않았습니다",
        "The quotation mark opened on line {line} is never closed"
    ))]
    OpenQuote {
        /// 줄이 시작한 곳.
        line: u64,
    },
    /// 줄 하나가 한도를 넘는다.
    #[error("{}", tr_format!(
        "{line}번째 줄이 64 MB를 넘습니다. 닫는 따옴표가 빠졌는지 확인하세요",
        "Line {line} is larger than 64 MB. Check for a missing closing quotation mark"
    ))]
    TooLong {
        /// 줄이 시작한 곳.
        line: u64,
    },
}

impl CsvError {
    /// 읽지 못한 줄.
    #[must_use]
    pub const fn line(self) -> u64 {
        match self {
            Self::OpenQuote { line } | Self::TooLong { line } => line,
        }
    }
}

/// 칸을 따옴표로 감쌌는지. `,,`와 `,"",`를 가른다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quoting {
    /// 감싸지 않았다.
    Plain,
    /// 감쌌다.
    Quoted,
}

/// 칸 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CsvField<'r> {
    /// 따옴표를 벗긴 값.
    pub text: &'r str,
    /// 감쌌는지.
    pub quoting: Quoting,
}

/// 줄 하나. 값에 줄바꿈이 들면 파일에서는 여러 줄일 수 있다.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CsvRecord {
    /// 칸의 값을 이은 글.
    text: String,
    /// 칸마다 `text`에서 끝나는 자리.
    ends: Vec<(usize, Quoting)>,
    line: u64,
}

impl CsvRecord {
    /// 칸 수.
    #[must_use]
    pub fn width(&self) -> usize {
        self.ends.len()
    }

    /// 파일에서 시작한 줄(1부터).
    #[must_use]
    pub const fn line(&self) -> u64 {
        self.line
    }

    /// `index`번째 칸.
    #[must_use]
    pub fn field(&self, index: usize) -> Option<CsvField<'_>> {
        let &(end, quoting) = self.ends.get(index)?;
        let start = match index {
            0 => 0,
            after => self.ends[after - 1].0,
        };
        Some(CsvField {
            text: &self.text[start..end],
            quoting,
        })
    }

    /// 모든 칸.
    pub fn fields(&self) -> impl Iterator<Item = CsvField<'_>> {
        (0..self.width()).filter_map(|index| self.field(index))
    }

    /// 아무것도 없는 줄인지.
    #[must_use]
    pub fn is_blank(&self) -> bool {
        matches!(self.ends.as_slice(), [(0, Quoting::Plain)])
    }
}

/// 읽던 자리.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    /// 줄의 처음. 읽은 것이 없다.
    RecordStart,
    /// `\r`로 끝난 줄의 다음. 바로 뒤의 `\n`은 그 줄의 끝이다.
    AfterReturn,
    /// 칸의 처음.
    FieldStart,
    /// 감싸지 않은 칸, 또는 닫는 따옴표 뒤의 글자.
    Plain(Quoting),
    /// 따옴표 안.
    Quoted,
    /// 따옴표 안에서 `"`를 만났다. 하나 더 오면 글자이고, 아니면 닫힌 것이다.
    QuoteSeen,
}

/// CSV를 조각으로 읽는다.
#[derive(Debug, Clone)]
pub struct CsvReader {
    separator: u8,
    record: CsvRecord,
    at: At,
    /// 지금 읽는 파일의 줄(1부터).
    line: u64,
}

impl CsvReader {
    /// `separator`로 나눈 글을 읽는다.
    #[must_use]
    pub fn new(separator: CsvSeparator) -> Self {
        Self {
            separator: separator.byte(),
            record: CsvRecord::default(),
            at: At::RecordStart,
            line: 1,
        }
    }

    /// `text`를 이어 읽는다. 줄 하나가 끝나면 거기서 멈추고 남은 글을 준다. 줄은 [`Self::record`]에 있다. 글이 줄 가운데서
    /// 끝나면 `None`이고, 다음 조각으로 다시 부른다.
    ///
    /// # Errors
    ///
    /// 줄 하나가 한도를 넘으면 [`CsvError::TooLong`].
    pub fn read<'t>(&mut self, text: &'t str) -> Result<Option<&'t str>, CsvError> {
        let mut rest = text;
        while let Some(&byte) = rest.as_bytes().first() {
            match self.at {
                At::AfterReturn => {
                    self.at = At::RecordStart;
                    if byte == b'\n' {
                        rest = &rest[1..];
                    }
                }
                At::RecordStart => {
                    self.record.text.clear();
                    self.record.ends.clear();
                    self.record.line = self.line;
                    self.at = At::FieldStart;
                }
                At::FieldStart if byte == b'"' => {
                    self.at = At::Quoted;
                    rest = &rest[1..];
                }
                At::FieldStart => self.at = At::Plain(Quoting::Plain),
                At::Quoted => {
                    let end = rest.find('"').unwrap_or(rest.len());
                    let (inside, after) = rest.split_at(end);
                    self.push(inside)?;
                    self.line += count_lines(inside);
                    rest = after;
                    if let Some(after) = rest.strip_prefix('"') {
                        self.at = At::QuoteSeen;
                        rest = after;
                    }
                }
                At::QuoteSeen if byte == b'"' => {
                    self.push("\"")?;
                    self.at = At::Quoted;
                    rest = &rest[1..];
                }
                At::QuoteSeen => self.at = At::Plain(Quoting::Quoted),
                At::Plain(quoting) => {
                    let separator = self.separator;
                    let end = rest
                        .bytes()
                        .position(|byte| byte == separator || matches!(byte, b'\n' | b'\r'))
                        .unwrap_or(rest.len());
                    let (inside, after) = rest.split_at(end);
                    self.push(inside)?;
                    let Some(&stop) = after.as_bytes().first() else {
                        return Ok(None);
                    };
                    rest = &after[1..];
                    self.record.ends.push((self.record.text.len(), quoting));
                    if stop == separator {
                        self.at = At::FieldStart;
                        continue;
                    }
                    self.line += 1;
                    self.at = if stop == b'\r' {
                        At::AfterReturn
                    } else {
                        At::RecordStart
                    };
                    return Ok(Some(rest));
                }
            }
        }
        Ok(None)
    }

    /// 글이 끝났다. 줄바꿈 없이 끝난 마지막 줄이 있으면 `true`이고, 줄은 [`Self::record`]에 있다.
    ///
    /// # Errors
    ///
    /// 따옴표가 닫히지 않았으면 [`CsvError::OpenQuote`].
    pub fn finish(&mut self) -> Result<bool, CsvError> {
        let quoting = match std::mem::replace(&mut self.at, At::RecordStart) {
            At::RecordStart | At::AfterReturn => return Ok(false),
            At::Quoted => {
                return Err(CsvError::OpenQuote {
                    line: self.record.line,
                });
            }
            At::FieldStart => Quoting::Plain,
            At::Plain(quoting) => quoting,
            At::QuoteSeen => Quoting::Quoted,
        };
        self.record.ends.push((self.record.text.len(), quoting));
        Ok(true)
    }

    /// 지금 읽는 줄이 파일에서 시작한 곳(1부터). 줄과 줄 사이면 다음 줄이다.
    #[must_use]
    pub const fn line(&self) -> u64 {
        match self.at {
            At::RecordStart | At::AfterReturn => self.line,
            At::FieldStart | At::Plain(_) | At::Quoted | At::QuoteSeen => self.record.line,
        }
    }

    /// 방금 끝난 줄. 다음 [`Self::read`]가 지운다.
    #[must_use]
    pub const fn record(&self) -> &CsvRecord {
        &self.record
    }

    fn push(&mut self, text: &str) -> Result<(), CsvError> {
        if self.record.text.len() + text.len() > MAX_RECORD_BYTES {
            return Err(CsvError::TooLong {
                line: self.record.line,
            });
        }
        self.record.text.push_str(text);
        Ok(())
    }
}

/// 따옴표 안의 줄바꿈 수. `\r\n`은 하나다.
fn count_lines(text: &str) -> u64 {
    text.bytes().filter(|&byte| byte == b'\n').count() as u64
}

/// 앞부분의 줄들. 미리 보기와 짐작에 쓴다.
///
/// `text`가 파일의 앞부분만이면(`whole`이 거짓) 가운데서 끊긴 마지막 줄은 뺀다. 읽지 못하는 줄을 만나면 그 앞까지다.
#[must_use]
pub fn csv_sample(
    text: &str,
    separator: CsvSeparator,
    max_records: usize,
    whole: bool,
) -> Vec<CsvRecord> {
    let mut reader = CsvReader::new(separator);
    let (mut records, mut rest) = (Vec::new(), text);
    while records.len() < max_records {
        match reader.read(rest) {
            Ok(Some(after)) => {
                records.push(reader.record().clone());
                rest = after;
            }
            Ok(None) => {
                if whole && reader.finish() == Ok(true) {
                    records.push(reader.record().clone());
                }
                break;
            }
            Err(_) => break,
        }
    }
    records
}

#[cfg(test)]
mod tests {
    use super::{CsvError, CsvReader, CsvRecord, Quoting, csv_sample};
    use crate::export::CsvSeparator::{self, Comma, Semicolon, Tab};

    /// `chunk`바이트쯤씩 나눠 읽은 줄들.
    fn read(text: &str, separator: CsvSeparator, chunk: usize) -> Result<Vec<CsvRecord>, CsvError> {
        let mut reader = CsvReader::new(separator);
        let (mut records, mut text) = (Vec::new(), text);
        while !text.is_empty() {
            let at = (chunk..=text.len())
                .find(|&at| text.is_char_boundary(at))
                .unwrap_or(text.len());
            let (mut part, after) = text.split_at(at);
            while let Some(rest) = reader.read(part)? {
                records.push(reader.record().clone());
                part = rest;
            }
            text = after;
        }
        if reader.finish()? {
            records.push(reader.record().clone());
        }
        Ok(records)
    }

    /// 줄마다 `줄 번호: 칸|칸`. 감싼 칸은 `<>`로 묶는다.
    fn shown(records: &[CsvRecord]) -> Vec<String> {
        records
            .iter()
            .map(|record| {
                let fields: Vec<String> = record
                    .fields()
                    .map(|field| match field.quoting {
                        Quoting::Plain => field.text.to_owned(),
                        Quoting::Quoted => format!("<{}>", field.text),
                    })
                    .collect();
                format!("{}: {}", record.line(), fields.join("|"))
            })
            .collect()
    }

    /// 한 번에 읽어도, 어디서 끊어 읽어도 같다.
    #[track_caller]
    fn check(text: &str, separator: CsvSeparator, expected: &[&str]) {
        for chunk in [1, 2, 3, 7, 1_000] {
            let records = read(text, separator, chunk).unwrap();
            assert_eq!(shown(&records), expected, "{chunk}바이트씩");
        }
    }

    #[test]
    fn fields_and_records_are_split() {
        check("a,b\n1,한글\n", Comma, &["1: a|b", "2: 1|한글"]);
        check("a;b\r\n1,5;2\r\n", Semicolon, &["1: a|b", "2: 1,5|2"]);
        check("a\tb\r1\t2", Tab, &["1: a|b", "2: 1|2"]);
        check("a,\n,b\n,", Comma, &["1: a|", "2: |b", "3: |"]);
        check("", Comma, &[]);
    }

    #[test]
    fn quoted_fields_keep_separators_newlines_and_quotes() {
        check(
            "\"a,b\",\"say \"\"hi\"\"\"\n\"one\r\ntwo\",3\nx,\"\"\n",
            Comma,
            &["1: <a,b>|<say \"hi\">", "2: <one\r\ntwo>|3", "4: x|<>"],
        );
    }

    #[test]
    fn stray_quotes_are_text() {
        check(
            "5\" pipe,a\"b\"\n\"ab\"cd,\"x\" \n",
            Comma,
            &["1: 5\" pipe|a\"b\"", "2: <abcd>|<x >"],
        );
    }

    #[test]
    fn blank_lines_are_records_with_one_empty_field() {
        let records = read("a\n\n\"\"\n", Comma, 100).unwrap();
        assert_eq!(shown(&records), ["1: a", "2: ", "3: <>"]);
        assert_eq!(
            records.iter().map(CsvRecord::is_blank).collect::<Vec<_>>(),
            [false, true, false]
        );
    }

    #[test]
    fn open_quote_is_an_error_at_its_line() {
        assert_eq!(
            read("a,b\n1,\"open\n2,3\n", Comma, 4),
            Err(CsvError::OpenQuote { line: 2 })
        );
    }

    #[test]
    fn sample_leaves_out_the_cut_record() {
        let shown_sample =
            |text, max, whole| shown(&csv_sample(text, CsvSeparator::Comma, max, whole));
        assert_eq!(
            shown_sample("a,b\n1,2\n3,", 10, false),
            ["1: a|b", "2: 1|2"]
        );
        assert_eq!(
            shown_sample("a,b\n1,2\n3,", 10, true),
            ["1: a|b", "2: 1|2", "3: 3|"]
        );
        assert_eq!(shown_sample("a,b\n1,2\n", 1, true), ["1: a|b"]);
        assert_eq!(shown_sample("a,b\n\"1,2\n", 10, true), ["1: a|b"]);
    }
}
