//! SQLite 낱말 나누기. SQLite 토크나이저(`tokenize.c`)의 규칙을 따른다.
//!
//! - 문자열: `'…'`. 겹친 따옴표(`''`)는 따옴표 하나이고 백슬래시는 보통 글자다. `X'…'`도 문자열 하나다.
//! - 식별자: `"…"`, `` `…` ``(겹친 따옴표는 하나), `[…]`(이스케이프가 없다).
//! - 주석: `--`부터 `\n`까지(`\r`에서 끝나지 않는다), `/* … */`(중첩하지 않는다).
//! - 파일 앞의 BOM은 공백이다. 단어에 붙이면 `DELETE`를 알아보지 못해 확인 없이 실행된다.

use super::{Lexed, Token, TokenKind, is_word_continue, is_word_start};

const BOM: &[u8] = "\u{feff}".as_bytes();

/// SQL을 SQLite 규칙으로 나누고 주석 범위도 남긴다.
pub(super) fn lex_sqlite(sql: &str) -> Lexed {
    SqliteLexer {
        sql: sql.as_bytes(),
        pos: 0,
    }
    .run()
}

struct SqliteLexer<'a> {
    sql: &'a [u8],
    pos: usize,
}

impl SqliteLexer<'_> {
    fn run(mut self) -> Lexed {
        let mut tokens = Vec::new();
        let mut comments = Vec::new();
        while let Some(&byte) = self.sql.get(self.pos) {
            let start = self.pos;
            let kind = match byte {
                b' ' | b'\t' | b'\n' | b'\r' | 0x0c => {
                    self.pos += 1;
                    continue;
                }
                _ if self.sql[start..].starts_with(BOM) => {
                    self.pos += BOM.len();
                    continue;
                }
                b'-' if self.peek(1) == Some(b'-') => {
                    self.skip_while(|b| b != b'\n');
                    comments.push(start..self.pos);
                    continue;
                }
                b'/' if self.peek(1) == Some(b'*') => {
                    self.skip_block_comment();
                    comments.push(start..self.pos);
                    continue;
                }
                b'\'' => self.string(),
                b'X' | b'x' if self.peek(1) == Some(b'\'') => {
                    self.pos += 1;
                    self.string()
                }
                b'"' | b'`' => {
                    self.doubled(byte);
                    TokenKind::QuotedIdent
                }
                b'[' => {
                    self.skip_while(|b| b != b']');
                    self.pos = (self.pos + 1).min(self.sql.len());
                    TokenKind::QuotedIdent
                }
                b'(' => self.single(TokenKind::LParen),
                b')' => self.single(TokenKind::RParen),
                b';' => self.single(TokenKind::Semicolon),
                b',' => self.single(TokenKind::Comma),
                b'.' => self.single(TokenKind::Dot),
                // 매개변수(`?1`, `:a`, `@a`, `$a`)의 이름은 단어가 아니다.
                b'?' | b':' | b'@' | b'$' => {
                    self.pos += 1;
                    self.skip_while(is_word_continue);
                    TokenKind::Other
                }
                byte if is_word_start(byte) => {
                    self.pos += 1;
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
        let open_comment = super::last_flat_comment_open(self.sql, &comments);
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

    /// `/* … */`. 중첩하지 않고, 닫히지 않으면 입력 끝까지다.
    fn skip_block_comment(&mut self) {
        let body = self.pos + 2;
        self.pos = self.sql[body..]
            .windows(2)
            .position(|pair| pair == b"*/")
            .map_or(self.sql.len(), |found| body + found + 2);
    }

    /// `'…'`. `self.pos`는 여는 따옴표에 있다.
    fn string(&mut self) -> TokenKind {
        let body_start = self.pos + 1;
        let closed = self.doubled(b'\'');
        TokenKind::Str {
            body: body_start..self.pos - usize::from(closed),
        }
    }

    /// `quote`로 여닫고 안의 겹친 `quote`는 하나인 토큰을 건너뛴다. 닫혔으면 `true`다.
    fn doubled(&mut self, quote: u8) -> bool {
        self.pos += 1;
        loop {
            match self.sql.get(self.pos) {
                None => return false,
                Some(&b) if b == quote && self.peek(1) == Some(quote) => self.pos += 2,
                Some(&b) => {
                    self.pos += 1;
                    if b == quote {
                        return true;
                    }
                }
            }
        }
    }
}
