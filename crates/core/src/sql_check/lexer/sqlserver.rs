//! SQL Server(T-SQL) 낱말 나누기.
//!
//! - 문자열: `'…'`, `N'…'`. 겹친 따옴표(`''`)는 따옴표 하나이고 백슬래시는 보통 글자다.
//! - 식별자: `[…]`(겹친 `]]`는 `]` 하나), `"…"`(`QUOTED_IDENTIFIER`가 켜진 서버 기본값. 드라이버가 켠다).
//!   따옴표 없는 이름에는 `#`(임시 테이블), `@`, `$`가 들 수 있다. 변수(`@x`, `@@ROWCOUNT`)는 단어가 아니다.
//! - 주석: `--`부터 줄 끝까지, `/* … */`(중첩된다).
//! - 배치 구분 `GO [숫자]`: 줄 하나를 차지할 때만 [`TokenKind::Separator`]다. 서버는 이 줄을 모르고 클라이언트가
//!   나눈다. 문자열과 주석 안의 `GO` 줄은 글자일 뿐이다.

use super::{Lexed, Token, TokenKind, is_word_start};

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
            let kind = match byte {
                b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c => {
                    self.pos += 1;
                    continue;
                }
                _ if self.sql[start..].starts_with(BOM) => {
                    self.pos += BOM.len();
                    continue;
                }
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
                // 변수와 `$action`·`$partition`·`$1.5`(돈 리터럴).
                b'@' | b'$' => {
                    self.pos += 1;
                    self.skip_while(is_name_continue);
                    TokenKind::Other
                }
                byte if is_word_start(byte) || byte == b'#' => {
                    self.pos += 1;
                    self.skip_while(is_name_continue);
                    match self.separator_end(start) {
                        Some(end) => {
                            self.pos = end;
                            TokenKind::Separator
                        }
                        None => TokenKind::Word,
                    }
                }
                byte if byte.is_ascii_digit() => {
                    self.skip_while(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.');
                    TokenKind::Other
                }
                _ => self.single(TokenKind::Other),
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

fn is_name_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'#' | b'@') || byte >= 0x80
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
                "$1",
                ".",
                "5"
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
