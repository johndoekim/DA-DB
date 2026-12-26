//! SQL Server(T-SQL) 낱말 나누기.
//!
//! - 문자열: `'…'`, `N'…'`. 겹친 따옴표(`''`)는 따옴표 하나이고 백슬래시는 보통 글자다.
//! - 식별자: `[…]`(겹친 `]]`는 `]` 하나), `"…"`(`QUOTED_IDENTIFIER`가 켜진 서버 기본값. 드라이버가 켠다).
//!   따옴표 없는 이름에는 `#`(임시 테이블), `@`, `$`가 들 수 있다. 변수(`@x`, `@@ROWCOUNT`)는 단어가 아니다.
//! - 주석: `--`부터 줄 끝까지, `/* … */`(중첩된다).
//! - 공백: ASCII 제어 문자와 유니코드 공백([`space_len`]). 웹에서 붙여 넣은 글에 U+00A0이 흔하고, 놓치면 뒤의 예약어가
//!   앞 글자에 붙어 판별을 빠져나간다.
//! - 숫자는 글자 바로 앞에서 끝난다. 서버는 `1DELETE`를 `1`과 `DELETE`로 읽는다. 통화 기호(`$`, `£`, `₩`…)는 숫자 없이도
//!   돈 리터럴이라 그 자체로 토큰이다.
//! - 배치 구분 `GO [숫자]`: 줄 하나를 차지할 때만 [`TokenKind::Separator`]다. 서버는 이 줄을 모르고 클라이언트가
//!   나눈다. 문자열과 주석 안의 `GO` 줄은 글자일 뿐이다.

use super::{Lexed, Token, TokenKind, starts_parameter};

/// `GO 숫자`의 상한. 넘으면 구분으로 보지 않아 서버가 문법 에러를 낸다. 잘못 친 수로 배치를 끝없이 되풀이하지 않는다.
pub(crate) const MAX_REPEAT: usize = 10_000;

const BOM: &[u8] = "\u{feff}".as_bytes();

/// SQL을 T-SQL 규칙으로 나누고 주석 범위도 남긴다.
pub(super) fn lex_sqlserver(sql: &str) -> Lexed {
    SqlServerLexer {
        sql: sql.as_bytes(),
        pos: 0,
    }
    .run()
}

/// `GO 숫자` 줄(구분 토큰의 글자)이 앞 배치를 되풀이하는 수. 숫자가 없으면 1이다.
pub(crate) fn repeat_count(separator: &str) -> usize {
    let digits = separator.get(2..).unwrap_or_default().trim();
    if digits.is_empty() {
        1
    } else {
        digits.parse().unwrap_or(1)
    }
}

struct SqlServerLexer<'a> {
    sql: &'a [u8],
    pos: usize,
}

impl SqlServerLexer<'_> {
    fn run(mut self) -> Lexed {
        let mut tokens = Vec::new();
        let mut comments = Vec::new();
        let mut open_comment = false;
        while let Some(&byte) = self.sql.get(self.pos) {
            let start = self.pos;
            let space = space_len(&self.sql[start..]);
            if space > 0 {
                self.pos += space;
                continue;
            }
            let kind = match byte {
                b'-' if self.peek(1) == Some(b'-') => {
                    self.skip_while(|b| b != b'\n' && b != b'\r');
                    comments.push(start..self.pos);
                    continue;
                }
                b'/' if self.peek(1) == Some(b'*') => {
                    open_comment = !self.skip_block_comment();
                    comments.push(start..self.pos);
                    continue;
                }
                b'\'' => self.string(),
                b'N' | b'n' if self.peek(1) == Some(b'\'') => {
                    self.pos += 1;
                    self.string()
                }
                b'"' => {
                    self.doubled(b'"');
                    TokenKind::QuotedIdent
                }
                b'[' => {
                    self.doubled(b']');
                    TokenKind::QuotedIdent
                }
                b'(' => self.single(TokenKind::LParen),
                b')' => self.single(TokenKind::RParen),
                b';' => self.single(TokenKind::Semicolon),
                b',' => self.single(TokenKind::Comma),
                b'.' => self.single(TokenKind::Dot),
                b':' if starts_parameter(self.sql, start, &tokens)
                    && space_len(&self.sql[start + 1..]) == 0 =>
                {
                    self.pos += 1;
                    self.skip_name();
                    TokenKind::Other
                }
                // `$1.5`(돈 리터럴). 기호만 떼고 숫자는 다음 토큰이다.
                b'$' if !self.peek(1).is_some_and(|b| b.is_ascii_alphabetic()) => {
                    self.single(TokenKind::Other)
                }
                // 변수와 `$action`·`$partition`.
                b'@' | b'$' => {
                    self.pos += 1;
                    self.skip_name();
                    TokenKind::Other
                }
                b'0'..=b'9' => {
                    self.number();
                    TokenKind::Other
                }
                byte if self.word_starts(byte) => {
                    self.skip_name();
                    match self.separator_end(start) {
                        Some(end) => {
                            self.pos = end;
                            TokenKind::Separator
                        }
                        None => TokenKind::Word,
                    }
                }
                _ => {
                    self.pos += char_len(byte);
                    TokenKind::Other
                }
            };
            tokens.push(Token {
                kind,
                span: start..self.pos,
            });
        }
        Lexed {
            tokens,
            comments,
            open_comment,
        }
    }

    fn peek(&self, ahead: usize) -> Option<u8> {
        self.sql.get(self.pos + ahead).copied()
    }

    fn single(&mut self, kind: TokenKind) -> TokenKind {
        self.pos += 1;
        kind
    }

    fn skip_while(&mut self, keep: impl Fn(u8) -> bool) {
        while self.sql.get(self.pos).is_some_and(|&b| keep(b)) {
            self.pos += 1;
        }
    }

    /// 이름의 나머지. 유니코드 공백 앞에서 멈춘다.
    fn skip_name(&mut self) {
        while let Some(&byte) = self.sql.get(self.pos) {
            let more = if byte.is_ascii() {
                byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'#' | b'@')
            } else {
                space_len(&self.sql[self.pos..]) == 0
            };
            if !more {
                return;
            }
            self.pos += 1;
        }
    }

    /// 이름이 시작하는 자리인지. ASCII가 아니면 글자(통화 기호나 문장 부호가 아닌 것)여야 한다.
    fn word_starts(&self, byte: u8) -> bool {
        if byte.is_ascii() {
            return byte.is_ascii_alphabetic() || matches!(byte, b'_' | b'#');
        }
        self.sql[self.pos..]
            .get(..char_len(byte))
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .and_then(|text| text.chars().next())
            .is_some_and(char::is_alphabetic)
    }

    /// `12`, `1.5`, `1.`, `1e-3`, `0xFF`. 서버는 `e`와 `0x` 뒤에 숫자가 없어도 숫자로 읽는다.
    fn number(&mut self) {
        if self.sql[self.pos] == b'0' && matches!(self.peek(1), Some(b'x' | b'X')) {
            self.pos += 2;
            self.skip_while(|b| b.is_ascii_hexdigit());
            return;
        }
        self.skip_while(|b| b.is_ascii_digit());
        if self.peek(0) == Some(b'.') {
            self.pos += 1;
            self.skip_while(|b| b.is_ascii_digit());
        }
        if matches!(self.peek(0), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(0), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            self.skip_while(|b| b.is_ascii_digit());
        }
    }

    /// 방금 읽은 단어(`start..self.pos`)가 줄 하나를 차지하는 `GO [숫자]`면 그 끝(숫자가 있으면 숫자 뒤). 뒤에는 공백과
    /// 줄 주석만 올 수 있다.
    fn separator_end(&self, start: usize) -> Option<usize> {
        if !self.sql[start..self.pos].eq_ignore_ascii_case(b"GO") {
            return None;
        }
        let line_start = self.sql[..start]
            .iter()
            .rposition(|&b| b == b'\n' || b == b'\r')
            .map_or(0, |at| at + 1);
        let before = &self.sql[line_start..start];
        let before = before.strip_prefix(BOM).unwrap_or(before);
        if !before.iter().all(|&b| is_blank(b)) {
            return None;
        }
        let skip = |from: usize, keep: fn(u8) -> bool| {
            from + self.sql[from..].iter().take_while(|&&b| keep(b)).count()
        };
        let digits = skip(self.pos, is_blank);
        let after_digits = skip(digits, |b| b.is_ascii_digit());
        let end = if after_digits == digits {
            self.pos
        } else {
            let count: usize = std::str::from_utf8(&self.sql[digits..after_digits])
                .ok()?
                .parse()
                .ok()?;
            if count > MAX_REPEAT {
                return None;
            }
            after_digits
        };
        let rest = &self.sql[skip(end, is_blank)..];
        let line_ends = matches!(rest.first(), None | Some(b'\n' | b'\r'));
        (line_ends || rest.starts_with(b"--")).then_some(end)
    }

    /// `/* … */`. 중첩된다. 닫혔으면 `true`다.
    fn skip_block_comment(&mut self) -> bool {
        self.pos += 2;
        let mut depth = 1_usize;
        while depth > 0 && self.pos < self.sql.len() {
            match (self.sql[self.pos], self.peek(1)) {
                (b'/', Some(b'*')) => {
                    depth += 1;
                    self.pos += 2;
                }
                (b'*', Some(b'/')) => {
                    depth -= 1;
                    self.pos += 2;
                }
                _ => self.pos += 1,
            }
        }
        depth == 0
    }

    /// `'…'`. `self.pos`는 여는 따옴표에 있다.
    fn string(&mut self) -> TokenKind {
        let body_start = self.pos + 1;
        let closed = self.doubled(b'\'');
        TokenKind::Str {
            body: body_start..self.pos - usize::from(closed),
        }
    }

    /// 여는 글자 뒤부터 `close`까지 건너뛴다. 안의 겹친 `close`는 하나다. 닫혔으면 `true`다.
    fn doubled(&mut self, close: u8) -> bool {
        self.pos += 1;
        loop {
            match self.sql.get(self.pos) {
                None => return false,
                Some(&b) if b == close && self.peek(1) == Some(close) => self.pos += 2,
                Some(&b) => {
                    self.pos += 1;
                    if b == close {
                        return true;
                    }
                }
            }
        }
    }
}

/// 줄 안의 공백.
fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t')
}

/// `first`로 시작하는 UTF-8 글자의 바이트 수.
fn char_len(first: u8) -> usize {
    match first {
        0xF0.. => 4,
        0xE0.. => 3,
        0xC0.. => 2,
        _ => 1,
    }
}

/// 서버가 공백으로 읽는 글자로 시작하면 그 바이트 수, 아니면 0. 서버에 글자를 하나씩 보내 확인한 목록이다(드라이버 테스트
/// `separators_match_the_server`가 버전마다 견준다). 파일 앞의 BOM도 공백으로 본다.
fn space_len(rest: &[u8]) -> usize {
    match rest {
        [0x00..=0x20, ..] => 1,
        // U+0085, U+00A0
        [0xC2, 0x85 | 0xA0, ..] => 2,
        // U+1680
        [0xE1, 0x9A, 0x80, ..]
        // U+2000~U+200B, U+2028, U+2029, U+202F
        | [0xE2, 0x80, 0x80..=0x8B | 0xA8 | 0xA9 | 0xAF, ..]
        // U+205F
        | [0xE2, 0x81, 0x9F, ..]
        // U+3000
        | [0xE3, 0x80, 0x80, ..] => 3,
        _ if rest.starts_with(BOM) => BOM.len(),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_REPEAT, lex_sqlserver, repeat_count};
    use crate::sql_check::lexer::TokenKind;

    fn kinds(sql: &str) -> Vec<(TokenKind, &str)> {
        lex_sqlserver(sql)
            .tokens
            .into_iter()
            .map(|token| (token.kind, &sql[token.span]))
            .collect()
    }

    fn texts(sql: &str) -> Vec<&str> {
        kinds(sql).into_iter().map(|(_, text)| text).collect()
    }

    /// `GO`로 읽힌 줄들.
    fn separators(sql: &str) -> Vec<&str> {
        kinds(sql)
            .into_iter()
            .filter(|(kind, _)| *kind == TokenKind::Separator)
            .map(|(_, text)| text)
            .collect()
    }

    #[test]
    fn names_strings_and_variables() {
        let sql = "[a]]b].\"c\"\"d\" N'it''s' 'x' @v @@ROWCOUNT #t ##g col$1 0xFF $1.5";
        assert_eq!(
            texts(sql),
            [
                "[a]]b]",
                ".",
                "\"c\"\"d\"",
                "N'it''s'",
                "'x'",
                "@v",
                "@@ROWCOUNT",
                "#t",
                "##g",
                "col$1",
                "0xFF",
                "$",
                "1.5"
            ]
        );
        let body = |index: usize| match &kinds(sql)[index].0 {
            TokenKind::Str { body } => &sql[body.clone()],
            other => panic!("문자열이 아니다: {other:?}"),
        };
        assert_eq!(body(3), "it''s");
        assert_eq!(kinds("[a]")[0].0, TokenKind::QuotedIdent);
        assert_eq!(kinds("@select")[0].0, TokenKind::Other);
        assert_eq!(kinds("#t")[0].0, TokenKind::Word);
    }

    /// 서버가 나누는 자리에서 똑같이 나눈다. 붙은 채로 읽으면 뒤의 예약어가 판별을 빠져나간다.
    #[test]
    fn numbers_and_odd_spaces_end_before_words() {
        for (sql, expected) in [
            ("1DELETE", vec!["1", "DELETE"]),
            ("1.DELETE", vec!["1.", "DELETE"]),
            ("1.5e-3DELETE", vec!["1.5e-3", "DELETE"]),
            ("1eDELETE", vec!["1e", "DELETE"]),
            ("0xDELETE", vec!["0xDE", "LETE"]),
            ("0x1ROLLBACK", vec!["0x1", "ROLLBACK"]),
            ("$1DELETE", vec!["$", "1", "DELETE"]),
            ("$action", vec!["$action"]),
            ("£ROLLBACK", vec!["£", "ROLLBACK"]),
            ("₩1DELETE", vec!["₩", "1", "DELETE"]),
            ("a\u{a0}DELETE\u{3000}t", vec!["a", "DELETE", "t"]),
            ("\u{200b}ROLLBACK\u{85}\u{1}x", vec!["ROLLBACK", "x"]),
            ("@v\u{2003}ROLLBACK", vec!["@v", "ROLLBACK"]),
            ("이름1 테이블", vec!["이름1", "테이블"]),
        ] {
            assert_eq!(texts(sql), expected, "{sql:?}");
        }
    }

    #[test]
    fn comments_nest_and_line_comment_ends_at_either_newline() {
        assert_eq!(
            texts("/* a /* b */ GO */ SELECT -- x\r1 -- y\n2"),
            ["SELECT", "1", "2"]
        );
        assert!(lex_sqlserver("SELECT 1 /* a /* b */").open_comment);
        assert!(!lex_sqlserver("SELECT 1 /* a /* b */ */").open_comment);
    }

    #[test]
    fn go_is_a_separator_only_on_its_own_line() {
        assert_eq!(
            separators("GO\nSELECT 1\n  go\t\r\nSELECT 2\nGo 3 -- 세 번\nGO"),
            ["GO", "go", "Go 3", "GO"]
        );
        for sql in [
            "SELECT 1 GO",
            "SELECT 1\nGO;",
            "SELECT 1\nGO SELECT 2",
            "GOAL",
            "SELECT '\nGO\n'",
            "/*\nGO\n*/",
            "SELECT [\nGO\n]",
            "SELECT 1 AS\nGO.x",
            "GO -1",
            "GO 1x",
        ] {
            assert_eq!(separators(sql), [""; 0], "{sql}");
        }
        assert_eq!(separators("\u{feff}GO\nSELECT 1"), ["GO"]);
    }

    #[test]
    fn go_count_has_a_limit() {
        assert_eq!(repeat_count("GO"), 1);
        assert_eq!(repeat_count("go  12"), 12);
        assert_eq!(repeat_count("GO 0"), 0);
        assert_eq!(separators(&format!("GO {MAX_REPEAT}")).len(), 1);
        assert_eq!(separators(&format!("GO {}", MAX_REPEAT + 1)).len(), 0);
        assert_eq!(separators("GO 99999999999999999999999").len(), 0);
    }
}
