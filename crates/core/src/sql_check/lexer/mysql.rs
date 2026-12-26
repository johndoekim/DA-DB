//! MySQL·MariaDB 낱말 나누기. 기본 `sql_mode`(백슬래시 이스케이프 켬, `ANSI_QUOTES` 끔)를 기준으로 한다.
//!
//! - 문자열: `'…'`, `"…"`. `\` 다음 글자는 건너뛰고, 겹친 따옴표(`''`, `""`)는 따옴표 하나다. `X'…'`,
//!   `B'…'`, `N'…'`도 문자열 하나다.
//! - 식별자: `` `…` ``. 겹친 백틱은 백틱 하나다.
//! - 주석: `#`부터 줄 끝, `--` 뒤에 공백이나 제어 문자가 오면 줄 끝까지(입력 끝은 아니다), `/* … */`(중첩하지
//!   않는다).
//! - 실행 주석(`/*!`, `/*!50001`, MariaDB `/*M!100101`): 서버가 안을 실행한다. 그래서 여는 표시와 닫는 `*/`는
//!   [`TokenKind::ExecutableComment`]로 두고 안은 코드로 나눈다. 그 안의 `DROP`도 판별에 걸린다.
//! - `DELIMITER 글자`(#76, 27-7): 서버가 모르는 mysql 클라이언트의 명령이다. 문장이 시작할 자리의 줄 처음에서만 보고
//!   [`TokenKind::Separator`]로 둔다. 그 뒤로는 그 글자가 문장을 끝내고(역시 [`TokenKind::Separator`]) `;`는 보통
//!   글자다. `DELIMITER ;`로 되돌린다.

use std::ops::Range;

use super::{Lexed, Token, TokenKind, is_word_continue, is_word_start, starts_parameter};

/// SQL을 MySQL 규칙으로 나누고 주석 범위도 남긴다.
pub(super) fn lex_mysql(sql: &str) -> Lexed {
    MySqlLexer {
        sql: sql.as_bytes(),
        pos: 0,
        in_executable: false,
        delimiter: None,
    }
    .run()
}

struct MySqlLexer<'a> {
    sql: &'a [u8],
    pos: usize,
    /// 실행 주석 안이다. 그 안의 `*/`가 실행 주석을 닫는다.
    in_executable: bool,
    /// `DELIMITER`로 바꾼 구분 글자의 자리. `;`이면 `None`이다.
    delimiter: Option<Range<usize>>,
}

impl MySqlLexer<'_> {
    fn run(mut self) -> Lexed {
        let mut tokens = Vec::new();
        let mut comments = Vec::new();
        while let Some(&byte) = self.sql.get(self.pos) {
            let start = self.pos;
            if let Some(end) = self.delimiter_end() {
                self.pos = end;
                tokens.push(Token {
                    kind: TokenKind::Separator,
                    span: start..end,
                });
                continue;
            }
            let kind = match byte {
                b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c => {
                    self.pos += 1;
                    continue;
                }
                b'#' => {
                    self.skip_line_comment();
                    comments.push(start..self.pos);
                    continue;
                }
                b'-' if self.peek(1) == Some(b'-')
                    && self.peek(2).is_some_and(|next| next <= b' ') =>
                {
                    self.skip_line_comment();
                    comments.push(start..self.pos);
                    continue;
                }
                b'/' if self.peek(1) == Some(b'*') => {
                    if let Some(end) = self.executable_marker_end() {
                        self.pos = end;
                        self.in_executable = true;
                        TokenKind::ExecutableComment
                    } else {
                        self.skip_block_comment();
                        comments.push(start..self.pos);
                        continue;
                    }
                }
                b'*' if self.in_executable && self.peek(1) == Some(b'/') => {
                    self.pos += 2;
                    self.in_executable = false;
                    TokenKind::ExecutableComment
                }
                b'\'' | b'"' => self.string(byte),
                b'X' | b'x' | b'B' | b'b' | b'N' | b'n' if self.peek(1) == Some(b'\'') => {
                    self.pos += 1;
                    self.string(b'\'')
                }
                b'`' => self.backtick(),
                b'(' => self.single(TokenKind::LParen),
                b')' => self.single(TokenKind::RParen),
                b';' if self.delimiter.is_none() => self.single(TokenKind::Semicolon),
                b',' => self.single(TokenKind::Comma),
                b'.' => self.single(TokenKind::Dot),
                b':' if starts_parameter(self.sql, start, &tokens) => {
                    self.skip_until_delimiter(is_word_continue);
                    TokenKind::Other
                }
                byte if is_word_start(byte) => {
                    self.skip_until_delimiter(is_word_continue);
                    let starts_statement = tokens.last().is_none_or(|last: &Token| {
                        matches!(last.kind, TokenKind::Semicolon | TokenKind::Separator)
                    });
                    if starts_statement && self.delimiter_command(start) {
                        TokenKind::Separator
                    } else {
                        TokenKind::Word
                    }
                }
                byte if byte.is_ascii_digit() => {
                    self.skip_until_delimiter(|b| {
                        b.is_ascii_alphanumeric() || b == b'_' || b == b'.'
                    });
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

    /// 첫 글자와, `keep`인 글자들을 지나간다. 클라이언트처럼 단어 안이라도 구분 글자 앞에서 멈춘다(`END$$`).
    fn skip_until_delimiter(&mut self, keep: impl Fn(u8) -> bool) {
        self.pos += 1;
        while self.peek(0).is_some_and(&keep) && self.delimiter_end().is_none() {
            self.pos += 1;
        }
    }

    /// 지금 자리가 `DELIMITER`로 바꾼 구분 글자면 그 끝.
    fn delimiter_end(&self) -> Option<usize> {
        let delimiter = &self.sql[self.delimiter.clone()?];
        self.sql[self.pos..]
            .starts_with(delimiter)
            .then_some(self.pos + delimiter.len())
    }

    /// 방금 읽은 단어(`start..self.pos`)가 줄 처음의 `DELIMITER 글자`면 구분 글자를 바꾸고 줄 끝으로 간다. 구분 글자는 첫
    /// 공백까지이고, 클라이언트처럼 줄의 나머지는 버린다.
    fn delimiter_command(&mut self, start: usize) -> bool {
        let is_blank = |b: &u8| matches!(b, b' ' | b'\t');
        let is_newline = |b: &u8| matches!(b, b'\n' | b'\r');
        let line_start = self.sql[..start]
            .iter()
            .rposition(&is_newline)
            .map_or(0, |at| at + 1);
        if !self.sql[start..self.pos].eq_ignore_ascii_case(b"DELIMITER")
            || !self.sql[line_start..start].iter().all(&is_blank)
        {
            return false;
        }
        let rest = &self.sql[self.pos..];
        let line = &rest[..rest.iter().position(is_newline).unwrap_or(rest.len())];
        let blanks = line.iter().take_while(|b| is_blank(b)).count();
        let length = line[blanks..].iter().take_while(|b| !is_blank(b)).count();
        if blanks == 0 || length == 0 {
            return false;
        }
        let delimiter = self.pos + blanks..self.pos + blanks + length;
        self.delimiter = (&self.sql[delimiter.clone()] != b";").then_some(delimiter);
        self.pos += line.len();
        true
    }

    fn skip_line_comment(&mut self) {
        self.skip_while(|b| b != b'\n' && b != b'\r');
    }

    /// `/* … */`. MySQL 블록 주석은 중첩하지 않는다. 닫히지 않으면 입력 끝까지다.
    fn skip_block_comment(&mut self) {
        let body = self.pos + 2;
        self.pos = self.sql[body.min(self.sql.len())..]
            .windows(2)
            .position(|pair| pair == b"*/")
            .map_or(self.sql.len(), |found| body + found + 2);
    }

    /// `/*!`·`/*!버전`·`/*M!`·`/*M!버전`이면 표시가 끝나는 자리.
    fn executable_marker_end(&self) -> Option<usize> {
        let after_open = self.pos + 2;
        let bang = match (self.sql.get(after_open), self.sql.get(after_open + 1)) {
            (Some(b'!'), _) => after_open,
            (Some(b'M'), Some(b'!')) => after_open + 1,
            _ => return None,
        };
        let digits = self.sql[bang + 1..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        Some(bang + 1 + digits)
    }

    /// `quote`로 여는 문자열. `self.pos`는 여는 따옴표에 있다.
    fn string(&mut self, quote: u8) -> TokenKind {
        let body_start = self.pos + 1;
        self.pos = body_start;
        let body_end = loop {
            match self.sql.get(self.pos) {
                None => break self.sql.len(),
                Some(b'\\') => self.pos += 2,
                Some(&b) if b == quote && self.peek(1) == Some(quote) => self.pos += 2,
                Some(&b) if b == quote => {
                    self.pos += 1;
                    break self.pos - 1;
                }
                Some(_) => self.pos += 1,
            }
        };
        self.pos = self.pos.min(self.sql.len());
        TokenKind::Str {
            body: body_start..body_end.min(self.sql.len()),
        }
    }

    /// `` `…` ``. 겹친 백틱은 백틱 하나다.
    fn backtick(&mut self) -> TokenKind {
        self.pos += 1;
        loop {
            match self.sql.get(self.pos) {
                None => break,
                Some(b'`') if self.peek(1) == Some(b'`') => self.pos += 2,
                Some(b'`') => {
                    self.pos += 1;
                    break;
                }
                Some(_) => self.pos += 1,
            }
        }
        TokenKind::QuotedIdent
    }
}

#[cfg(test)]
mod tests {
    use super::lex_mysql;
    use crate::sql_check::lexer::TokenKind;

    fn kinds(sql: &str) -> Vec<(TokenKind, &str)> {
        lex_mysql(sql)
            .tokens
            .into_iter()
            .map(|token| (token.kind, &sql[token.span]))
            .collect()
    }

    #[test]
    fn strings_identifiers_and_comments() {
        let sql = r#"SELECT `a``b`, 'it''s', "q\"d", X'0A' # c
-- d
FROM t--x"#;
        let words: Vec<_> = kinds(sql)
            .into_iter()
            .map(|(kind, text)| match kind {
                TokenKind::Str { .. } => format!("str:{text}"),
                TokenKind::QuotedIdent => format!("ident:{text}"),
                _ => text.to_owned(),
            })
            .collect();

        assert_eq!(
            words,
            [
                "SELECT",
                "ident:`a``b`",
                ",",
                "str:'it''s'",
                ",",
                r#"str:"q\"d""#,
                ",",
                "str:X'0A'",
                "FROM",
                "t",
                "-",
                "-",
                "x"
            ]
        );
    }

    #[test]
    fn executable_comment_markers_are_tokens() {
        let sql = "/*!40101 SET x */ /*M!100101 SET y */ /*! SET z */ /* SET w */";
        let lexed = lex_mysql(sql);
        let words: Vec<_> = lexed
            .tokens
            .iter()
            .map(|token| {
                let text = &sql[token.span.clone()];
                if token.kind == TokenKind::ExecutableComment {
                    format!("<{text}>")
                } else {
                    text.to_owned()
                }
            })
            .collect();

        assert_eq!(
            words,
            [
                "</*!40101>",
                "SET",
                "x",
                "<*/>",
                "</*M!100101>",
                "SET",
                "y",
                "<*/>",
                "</*!>",
                "SET",
                "z",
                "<*/>"
            ]
        );
        assert_eq!(lexed.comments.len(), 1);
        assert_eq!(&sql[lexed.comments[0].clone()], "/* SET w */");
    }

    #[test]
    fn unclosed_tokens_run_to_end() {
        assert_eq!(lex_mysql("SELECT 'a\\").tokens.len(), 2);
        assert_eq!(lex_mysql("SELECT `a").tokens.len(), 2);
        let lexed = lex_mysql("SELECT /* a");
        assert_eq!(lexed.comments.len(), 1);
        assert_eq!(lexed.comments[0], 7..11);
    }
}
