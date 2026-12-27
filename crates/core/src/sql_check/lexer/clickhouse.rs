//! ClickHouse 낱말 나누기(#185).
//!
//! - 문자열: `'…'`. `\` 다음 글자는 건너뛰고 `''`는 따옴표 하나다. `x'…'`(16진)와 `b'…'`(2진)도 문자열 하나다.
//!   달러 따옴표(`$태그$…$태그$`)는 `PostgreSQL`과 같다.
//! - 식별자: `` `…` ``와 `"…"`. 문자열처럼 `\`와 겹친 따옴표를 읽는다.
//! - 주석: `--`와 `//`부터 줄 끝, `#` 뒤에 공백이나 `!`가 오면 줄 끝까지, `/* … */`(중첩한다).
//! - `$`는 단어의 글자다(`a$b`, `$a`).

use super::{Lexed, Token, TokenKind, is_word_continue, is_word_start, starts_parameter};

/// SQL을 ClickHouse 규칙으로 나누고 주석 범위도 남긴다.
pub(super) fn lex_clickhouse(sql: &str) -> Lexed {
    ClickHouseLexer {
        sql: sql.as_bytes(),
        pos: 0,
    }
    .run()
}

struct ClickHouseLexer<'a> {
    sql: &'a [u8],
    pos: usize,
}

impl ClickHouseLexer<'_> {
    fn run(mut self) -> Lexed {
        let mut tokens = Vec::new();
        let mut comments = Vec::new();
        let mut open_comment = false;
        while let Some(&byte) = self.sql.get(self.pos) {
            let start = self.pos;
            let next = self.peek(1);
            let kind = match byte {
                b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c => {
                    self.pos += 1;
                    continue;
                }
                b'-' | b'/' if next == Some(byte) => {
                    self.skip_line_comment();
                    comments.push(start..self.pos);
                    continue;
                }
                b'#' if matches!(next, Some(b' ' | b'!')) => {
                    self.skip_line_comment();
                    comments.push(start..self.pos);
                    continue;
                }
                b'/' if next == Some(b'*') => {
                    open_comment = !self.skip_block_comment();
                    comments.push(start..self.pos);
                    continue;
                }
                b'\'' => self.string(),
                b'x' | b'X' | b'b' | b'B' if next == Some(b'\'') => {
                    self.pos += 1;
                    self.string()
                }
                b'`' | b'"' => {
                    self.quoted(byte);
                    TokenKind::QuotedIdent
                }
                b'$' => self.dollar(),
                b'(' => self.single(TokenKind::LParen),
                b')' => self.single(TokenKind::RParen),
                b';' => self.single(TokenKind::Semicolon),
                b',' => self.single(TokenKind::Comma),
                b'.' => self.single(TokenKind::Dot),
                b':' if starts_parameter(self.sql, start, &tokens) => {
                    self.pos += 1;
                    self.skip_while(is_word_continue);
                    TokenKind::Other
                }
                byte if is_word_start(byte) => {
                    self.skip_while(is_word_continue);
                    TokenKind::Word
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
        while self.peek(0).is_some_and(&keep) {
            self.pos += 1;
        }
    }

    fn skip_line_comment(&mut self) {
        self.skip_while(|b| b != b'\n');
    }

    /// 블록 주석은 중첩된다. 닫혔으면 `true`다.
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

    /// `self.pos`의 여는 `'`부터 닫는 따옴표까지.
    fn string(&mut self) -> TokenKind {
        let body = self.pos + 1;
        let end = self.quoted(b'\'');
        TokenKind::Str { body: body..end }
    }

    /// `self.pos`의 여는 `quote`부터 닫는 따옴표까지 지나간다. 안쪽 글의 끝을 준다. 닫히지 않으면 입력 끝까지다.
    fn quoted(&mut self, quote: u8) -> usize {
        self.pos += 1;
        while let Some(byte) = self.peek(0) {
            if byte == b'\\' || (byte == quote && self.peek(1) == Some(quote)) {
                self.pos += 2;
            } else if byte == quote {
                self.pos += 1;
                return self.pos - 1;
            } else {
                self.pos += 1;
            }
        }
        self.pos = self.sql.len();
        self.pos
    }

    /// 달러 따옴표(`$$…$$`, `$태그$…$태그$`)거나 `$`로 시작하는 단어다.
    fn dollar(&mut self) -> TokenKind {
        let start = self.pos;
        self.pos += 1;
        self.skip_while(|b| is_word_continue(b) && b != b'$');
        if self.peek(0) != Some(b'$') {
            return TokenKind::Word;
        }
        self.pos += 1;
        let tag = &self.sql[start..self.pos];
        let body = self.pos;
        let end = self.sql[body..]
            .windows(tag.len())
            .position(|window| window == tag)
            .map_or(self.sql.len(), |found| body + found);
        self.pos = (end + tag.len()).min(self.sql.len());
        TokenKind::Str { body: body..end }
    }
}

/// 따옴표 안의 글(`inner`)에서 서버가 읽는 이름. `\` 뒤의 글자와 겹친 따옴표를 푼다.
pub(super) fn unescaped(inner: &str, quote: char) -> String {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == quote {
            chars.next_if_eq(&quote);
            out.push(ch);
            continue;
        }
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('0') => out.push('\0'),
            Some(escaped) => out.push(escaped),
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::lex_clickhouse;
    use crate::sql_check::SqlDialect;
    use crate::sql_check::lexer::{TokenKind, identifier_name, quoted_ident_closed};

    fn texts(sql: &str) -> Vec<&str> {
        lex_clickhouse(sql)
            .tokens
            .into_iter()
            .map(|token| &sql[token.span])
            .collect()
    }

    #[test]
    fn comments_are_skipped_like_the_server() {
        for sql in [
            "a -- x\nb",
            "a --x\nb",
            "a // x\nb",
            "a # x\nb",
            "a #! x\nb",
            "a /* x /* y */ z */ b",
        ] {
            assert_eq!(texts(sql), ["a", "b"], "{sql}");
        }
        assert!(lex_clickhouse("a /* x /* y */").open_comment);
        assert!(!lex_clickhouse("a /* x */").open_comment);
        assert_eq!(texts("a #x"), ["a", "#", "x"]);
    }

    #[test]
    fn strings_end_where_the_server_ends_them() {
        for (sql, body) in [
            (r"'a\'b;'", r"a\'b;"),
            ("'a''b'", "a''b"),
            (r"'a\\'", r"a\\"),
            ("x'4142'", "4142"),
            ("$$x'y;$$", "x'y;"),
            ("$t$x$$y$t$", "x$$y"),
        ] {
            let tokens = lex_clickhouse(sql).tokens;
            let [token] = &tokens[..] else {
                panic!("{sql}: {tokens:?}");
            };
            assert_eq!(token.span, 0..sql.len(), "{sql}");
            let TokenKind::Str { body: found } = &token.kind else {
                panic!("{sql}: {token:?}");
            };
            assert_eq!(&sql[found.clone()], body, "{sql}");
        }
    }

    #[test]
    fn unclosed_quotes_reach_the_end() {
        for sql in ["'a\\'", "'한글", "`a\\`", "\"a", "$t$x", "'\\"] {
            let tokens = lex_clickhouse(sql).tokens;
            assert_eq!(tokens.len(), 1, "{sql}");
            assert_eq!(tokens[0].span, 0..sql.len(), "{sql}");
        }
    }

    #[test]
    fn dollar_signs_belong_to_words() {
        assert_eq!(texts("a$b, $c"), ["a$b", ",", "$c"]);
    }

    #[test]
    fn quoted_names_are_read_like_the_server() {
        for (sql, name) in [
            ("`a``b`", "a`b"),
            (r"`a\`b`", "a`b"),
            (r#""a\"b""#, "a\"b"),
            (r"`a\\`", r"a\"),
            ("Events", "Events"),
        ] {
            let tokens = lex_clickhouse(sql).tokens;
            assert_eq!(tokens.len(), 1, "{sql}");
            assert_eq!(
                &*identifier_name(sql, &tokens[0], SqlDialect::ClickHouse),
                name,
                "{sql}"
            );
        }
        assert!(quoted_ident_closed(r"`a\``", SqlDialect::ClickHouse));
        assert!(!quoted_ident_closed(r"`a\`", SqlDialect::ClickHouse));
    }

    /// 서버의 매개변수(`{이름:타입}`)와 형변환(`::`)은 앱의 매개변수(`:이름`)가 아니다.
    #[test]
    fn colons_of_the_server_are_not_parameters() {
        assert_eq!(
            texts("{id:UInt32} a::Date :day"),
            ["{", "id", ":", "UInt32", "}", "a", ":", ":", "Date", ":day"]
        );
    }
}
