//! `COPY … TO STDOUT` 문장 읽기(PostgreSQL, #82): 출력 형식 선택지와, 같은 행을 내는 조회.
//!
//! 선택지는 새 문법(`WITH (FORMAT csv, HEADER)`)과 옛 문법(`WITH CSV HEADER`, `BINARY`)을 모두 읽는다. 모르는 선택지가
//! 있으면 줄을 나누지 않는다([`CopyLayout::Lines`]). 출력에 영향이 없는 선택지(`FREEZE`, `FORCE_QUOTE` 등)는 건너뛴다.
//! `ENCODING`은 UTF8일 때만 건너뛴다. 다른 인코딩이면 서버가 그 인코딩으로 보내 글자로 풀 수 없다
//! ([`CopyLayout::OtherEncoding`]).

use super::lexer::TokenKind;
use super::{SqlDialect, Statement};
use crate::copy_out::{CopyFormat, CopyLayout, CopyOptions};

/// 출력 모양에 영향이 없어 건너뛰는 새 문법 선택지.
const IGNORED_OPTIONS: [&str; 9] = [
    "FREEZE",
    "FORCE_QUOTE",
    "FORCE_NOT_NULL",
    "FORCE_NULL",
    "ON_ERROR",
    "LOG_VERBOSITY",
    "REJECT_LIMIT",
    "DEFAULT",
    "OIDS",
];

/// 읽은 선택지. 지정하지 않은 것은 형식의 기본값을 쓴다.
#[derive(Default)]
struct Choices {
    format: Option<Format>,
    delimiter: Option<u8>,
    null: Option<String>,
    header: bool,
    quote: Option<u8>,
    escape: Option<u8>,
    /// `ENCODING`이 UTF8이 아니다.
    other_encoding: bool,
}

#[derive(Clone, Copy)]
enum Format {
    Text,
    Csv,
    Binary,
}

impl Choices {
    fn layout(self) -> CopyLayout {
        let format = match self.format.unwrap_or(Format::Text) {
            Format::Binary => return CopyLayout::Binary,
            Format::Text => CopyFormat::Text,
            Format::Csv => CopyFormat::Csv,
        };
        if self.other_encoding {
            return CopyLayout::OtherEncoding;
        }
        let defaults = CopyOptions::defaults(format);
        let quote = self.quote.unwrap_or(defaults.quote);
        CopyLayout::Columns(CopyOptions {
            format,
            delimiter: self.delimiter.unwrap_or(defaults.delimiter),
            null: self.null.unwrap_or(defaults.null),
            header: self.header,
            quote,
            // 이스케이프의 기본값은 따옴표다(따옴표를 바꾸면 따라간다).
            escape: self.escape.unwrap_or(quote),
        })
    }
}

impl Statement<'_> {
    /// `COPY … TO STDOUT`의 `STDOUT` 위치. PostgreSQL `COPY` 문장이 아니거나 `TO STDOUT`이 없으면 `None`.
    pub(super) fn stdout_at(&self) -> Option<usize> {
        if self.dialect != SqlDialect::Postgres || !self.is(0, "COPY") {
            return None;
        }
        let mut previous = None;
        for index in self.same_depth(1, self.tokens.len()) {
            if previous.is_some_and(|previous| self.is(previous, "TO")) && self.is(index, "STDOUT")
            {
                return Some(index);
            }
            previous = Some(index);
        }
        None
    }

    /// `COPY … TO STDOUT`의 출력 모양. `COPY … TO STDOUT` 문장이 아니면 `None`.
    pub(super) fn copy_layout(&self) -> Option<CopyLayout> {
        let stdout = self.stdout_at()?;
        let mut choices = Choices::default();
        // 아주 옛 문법: `COPY BINARY t TO STDOUT`.
        if self.is(1, "BINARY") {
            choices.format = Some(Format::Binary);
        }
        let end = self.tokens.len();
        let mut index = stdout + 1;
        if self.is(index, "WITH") {
            index += 1;
        }
        let read = if self.tokens.get(index).map(|token| &token.kind) == Some(&TokenKind::LParen)
            && self.close[index] + 1 == end
        {
            self.read_option_list(index + 1, self.close[index], &mut choices)
        } else {
            self.read_old_options(index, end, &mut choices)
        };
        Some(if read {
            choices.layout()
        } else {
            CopyLayout::Lines
        })
    }

    /// 새 문법 `( 선택지 [값] [, …] )`의 안쪽(`from..end`)을 읽는다. 모르는 선택지가 있으면 `false`.
    fn read_option_list(&self, from: usize, end: usize, choices: &mut Choices) -> bool {
        let mut item = Vec::new();
        for index in self.same_depth(from, end) {
            if self.tokens[index].kind == TokenKind::Comma {
                if !self.read_option(&item, choices) {
                    return false;
                }
                item.clear();
            } else {
                item.push(index);
            }
        }
        item.is_empty() || self.read_option(&item, choices)
    }

    /// 새 문법의 선택지 하나(토큰 위치들: 이름, 값).
    fn read_option(&self, item: &[usize], choices: &mut Choices) -> bool {
        let [name, rest @ ..] = item else {
            return false;
        };
        let value = rest.first().copied();
        let one_value = rest.len() <= 1;
        if self.is(*name, "FORMAT") {
            choices.format = value.and_then(|value| self.format_value(value));
            return choices.format.is_some() && one_value;
        }
        if self.is(*name, "HEADER") {
            return match value {
                None => {
                    choices.header = true;
                    true
                }
                Some(value) => self.bool_value(value).is_some_and(|header| {
                    choices.header = header;
                    one_value
                }),
            };
        }
        let slot = if self.is(*name, "DELIMITER") {
            &mut choices.delimiter
        } else if self.is(*name, "QUOTE") {
            &mut choices.quote
        } else if self.is(*name, "ESCAPE") {
            &mut choices.escape
        } else if self.is(*name, "NULL") {
            choices.null = value.and_then(|value| self.string_value(value));
            return choices.null.is_some() && one_value;
        } else if self.is(*name, "ENCODING") {
            let Some(encoding) = value.and_then(|value| self.word_or_string(value)) else {
                return false;
            };
            choices.other_encoding = !is_utf8_name(&encoding);
            return one_value;
        } else {
            return self.is_any(*name, &IGNORED_OPTIONS);
        };
        *slot = value.and_then(|value| self.byte_value(value));
        slot.is_some() && one_value
    }

    /// 옛 문법 `[BINARY] [DELIMITER [AS] 'c'] [NULL [AS] 's'] [CSV [HEADER] [QUOTE [AS] 'c'] [ESCAPE [AS] 'c']
    /// [FORCE QUOTE …]]`(`from..end`)을 읽는다. 모르는 단어가 있으면 `false`.
    fn read_old_options(&self, from: usize, end: usize, choices: &mut Choices) -> bool {
        let mut index = from;
        while index < end {
            let word = index;
            index += 1;
            // `DELIMITER AS ','`처럼 값 앞에 `AS`가 올 수 있다.
            let value_at = |index: usize| {
                if self.is(index, "AS") {
                    index + 1
                } else {
                    index
                }
            };
            if self.is(word, "BINARY") {
                choices.format = Some(Format::Binary);
            } else if self.is(word, "CSV") {
                choices.format = Some(Format::Csv);
            } else if self.is(word, "HEADER") {
                choices.header = true;
            } else if self.is_any(word, &["DELIMITER", "QUOTE", "ESCAPE", "NULL"]) {
                let at = value_at(index);
                index = at + 1;
                if self.is(word, "NULL") {
                    choices.null = self.string_value(at);
                    if choices.null.is_none() {
                        return false;
                    }
                    continue;
                }
                let Some(byte) = self.byte_value(at) else {
                    return false;
                };
                if self.is(word, "DELIMITER") {
                    choices.delimiter = Some(byte);
                } else if self.is(word, "QUOTE") {
                    choices.quote = Some(byte);
                } else {
                    choices.escape = Some(byte);
                }
            } else if self.is(word, "FORCE") && self.is_any(index, &["QUOTE", "NOT"]) {
                // `FORCE QUOTE a, b`·`FORCE QUOTE *`·`FORCE NOT NULL a`: 출력 모양은 같다. 열 이름들을 건너뛴다.
                index += if self.is(index, "NOT") { 2 } else { 1 };
                while index < end && !self.is_old_option_word(index) {
                    index += 1;
                }
            } else {
                return false;
            }
        }
        true
    }

    fn is_old_option_word(&self, index: usize) -> bool {
        self.is_any(
            index,
            &[
                "BINARY",
                "CSV",
                "HEADER",
                "DELIMITER",
                "QUOTE",
                "ESCAPE",
                "NULL",
                "FORCE",
            ],
        )
    }

    fn format_value(&self, index: usize) -> Option<Format> {
        let value = self.word_or_string(index)?;
        if value.eq_ignore_ascii_case("text") {
            Some(Format::Text)
        } else if value.eq_ignore_ascii_case("csv") {
            Some(Format::Csv)
        } else if value.eq_ignore_ascii_case("binary") {
            Some(Format::Binary)
        } else {
            None
        }
    }

    /// `HEADER`의 값. `MATCH`는 `COPY FROM`에서만 뜻이 있고 출력에는 머리글이 있다.
    fn bool_value(&self, index: usize) -> Option<bool> {
        let value = self.word_or_string(index)?;
        let is = |words: &[&str]| words.iter().any(|word| value.eq_ignore_ascii_case(word));
        if is(&["true", "on", "1", "match"]) {
            Some(true)
        } else if is(&["false", "off", "0"]) {
            Some(false)
        } else {
            None
        }
    }

    /// 단어·숫자는 그대로, 문자열은 값으로.
    fn word_or_string(&self, index: usize) -> Option<String> {
        let token = self.tokens.get(index)?;
        match token.kind {
            TokenKind::Word | TokenKind::Other => Some(self.text(token).to_owned()),
            TokenKind::Str { .. } => self.string_value(index),
            _ => None,
        }
    }

    /// 한 바이트 글자 문자열(`','`, `E'\t'`). 서버도 구분자·따옴표·이스케이프는 한 바이트 글자만 받는다.
    fn byte_value(&self, index: usize) -> Option<u8> {
        match self.string_value(index)?.as_bytes() {
            [byte] => Some(*byte),
            _ => None,
        }
    }

    /// 문자열 토큰의 값. `'…'`(`''`는 `'`), `E'…'`(백슬래시 이스케이프), 달러 따옴표. 그 밖(`U&'…'` 등)은 `None`.
    fn string_value(&self, index: usize) -> Option<String> {
        let token = self.tokens.get(index)?;
        let TokenKind::Str { body } = &token.kind else {
            return None;
        };
        let text = self.text(token);
        let body = &self.sql[body.clone()];
        if text.starts_with('\'') {
            Some(body.replace("''", "'"))
        } else if text.starts_with('$') {
            Some(body.to_owned())
        } else if text.starts_with(['E', 'e']) {
            Some(unescape_e_string(body))
        } else {
            None
        }
    }

    /// `COPY … TO STDOUT`과 같은 행을 내는 조회. `COPY (쿼리)`는 그 쿼리, `COPY t (a, b)`는 `SELECT a, b FROM t`,
    /// `COPY t`는 `SELECT * FROM t`다. 열 이름을 얻으려고 준비만 한다. 모양이 그렇지 않으면(`COPY f(1) TO STDOUT`)
    /// `None`이다. 서버가 `COPY`의 문법 오류를 알린다.
    pub(super) fn copy_source(&self) -> Option<String> {
        self.stdout_at()?;
        let first = if self.is(1, "BINARY") { 2 } else { 1 };
        let token = self.tokens.get(first)?;
        if token.kind == TokenKind::LParen {
            let close = self.tokens.get(self.close[first])?;
            let query = self.sql[token.span.end..close.span.start].trim();
            return (!query.is_empty()).then(|| query.to_owned());
        }
        // 이름: `t`, `s.t`, `"S"."T"`.
        if !token.is_name() {
            return None;
        }
        let mut index = first;
        while self.tokens.get(index + 1).map(|token| &token.kind) == Some(&TokenKind::Dot) {
            index += 2;
        }
        let name_end = self.tokens.get(index).filter(|token| token.is_name())?;
        let name = &self.sql[token.span.start..name_end.span.end];
        let after = index + 1;
        let (columns, to) = match self.tokens.get(after) {
            Some(open) if open.kind == TokenKind::LParen => {
                let close_at = self.close[after];
                let close = self.tokens.get(close_at)?;
                // 열 목록은 이름과 쉼표가 번갈아 온다.
                let names_only = (close_at - after).is_multiple_of(2)
                    && (after + 1..close_at).all(|at| {
                        let token = &self.tokens[at];
                        if (at - after).is_multiple_of(2) {
                            token.kind == TokenKind::Comma
                        } else {
                            token.is_name()
                        }
                    });
                if !names_only {
                    return None;
                }
                (
                    self.sql[open.span.end..close.span.start].trim(),
                    close_at + 1,
                )
            }
            _ => ("*", after),
        };
        self.is(to, "TO")
            .then(|| format!("SELECT {columns} FROM {name}"))
    }

    /// `COPY t TO STDOUT`과 `COPY (읽기 쿼리) TO STDOUT`은 읽기다.
    pub(super) fn copy_reads(&self) -> bool {
        if self.stdout_at().is_none() {
            return false;
        }
        let first = if self.is(1, "BINARY") { 2 } else { 1 };
        match self.tokens.get(first).map(|token| &token.kind) {
            Some(TokenKind::LParen) => self.is_read_at(first + 1, self.close[first]),
            Some(_) => true,
            None => false,
        }
    }
}

/// 인코딩 이름이 UTF8인지. 서버처럼 영문자·숫자만 남겨 대소문자 없이 견준다(`UTF-8`, `utf8`, `Unicode`).
fn is_utf8_name(name: &str) -> bool {
    let cleaned: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|letter| letter.to_ascii_lowercase())
        .collect();
    matches!(cleaned.as_str(), "utf8" | "unicode")
}

/// `E'…'` 문자열의 백슬래시 이스케이프를 푼다. `\b \f \n \r \t`, 8진수(세 자리까지), `\x`(두 자리까지), `\u`(네
/// 자리)·`\U`(여덟 자리), 그 밖의 `\글자`는 그 글자다.
fn unescape_e_string(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\'' && chars.peek() == Some(&'\'') {
            chars.next();
            out.push('\'');
            continue;
        }
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let Some(next) = chars.next() else {
            out.push('\\');
            break;
        };
        let mut digits = |radix: u32, max: usize, first: Option<char>| {
            let mut value = 0u32;
            let mut count = 0;
            if let Some(first) = first.and_then(|first| first.to_digit(radix)) {
                value = first;
                count = 1;
            }
            while count < max {
                match chars.peek().and_then(|ch| ch.to_digit(radix)) {
                    Some(digit) => {
                        value = value * radix + digit;
                        count += 1;
                        chars.next();
                    }
                    None => break,
                }
            }
            if count == 0 {
                None
            } else {
                char::from_u32(value)
            }
        };
        // 자리가 하나도 없으면(`\x`, `\u`) 그 글자다.
        let decoded = match next {
            'b' => Some('\u{8}'),
            'f' => Some('\u{c}'),
            'n' => Some('\n'),
            'r' => Some('\r'),
            't' => Some('\t'),
            '0'..='7' => digits(8, 3, Some(next)),
            'x' => digits(16, 2, None).or(Some('x')),
            'u' => digits(16, 4, None).or(Some('u')),
            'U' => digits(16, 8, None).or(Some('U')),
            other => Some(other),
        };
        out.extend(decoded);
    }
    out
}
