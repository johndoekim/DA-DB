//! SQL을 판정에 필요한 만큼만 토큰으로 나눈다.
//!
//! 주석은 버리고, 문자열·따옴표 식별자·달러 따옴표는 한 토큰으로 묶는다. 그래서 그 안의 단어는
//! 키워드로 보지 않는다. 닫히지 않은 문자열·주석은 입력 끝까지로 본다.
//!
//! 바이트 단위로 읽지만 ASCII 문자에서만 자르므로 토큰 범위는 늘 UTF-8 글자 경계에 있다.

mod clickhouse;
mod duckdb;
mod mysql;
mod sqlite;
mod sqlserver;

use std::ops::Range;

use super::SqlDialect;
pub(crate) use sqlserver::repeat_count;

/// 토큰 종류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TokenKind {
    /// 키워드나 따옴표 없는 식별자.
    Word,
    /// 따옴표 식별자. PostgreSQL 방언은 `"…"`, MySQL 방언은 `` `…` ``, SQLite 방언은 `"…"`, `` `…` ``, `[…]`, SQL Server
    /// 방언은 `[…]`, `"…"`, ClickHouse 방언은 `` `…` ``, `"…"`, DuckDB 방언은 `"…"`, `` `…` ``.
    QuotedIdent,
    /// 문자열. `PostgreSQL`과 `DuckDB` 방언은 `'…'`, `E'…'`, 달러 따옴표, MySQL 방언은 `'…'`, `"…"`, SQLite 방언은 `'…'`, SQL Server
    /// 방언은 `'…'`, `N'…'`, ClickHouse 방언은 `'…'`, `x'…'`, 달러 따옴표.
    /// `body`는 따옴표 안쪽 범위다.
    Str {
        body: Range<usize>,
    },
    LParen,
    RParen,
    Semicolon,
    Comma,
    Dot,
    /// 숫자, 연산자, `$1`·`:이름` 같은 매개변수 등 판정에 쓰지 않는 것.
    Other,
    /// MySQL 실행 주석의 여는 표시(`/*!50001`, `/*M!`)나 닫는 `*/`. 서버에 보낼 문장 글에는 들어가야 하지만(버전
    /// 조건이 사라지면 안 된다) 판별에서는 뺀다. 안의 코드는 따로 토큰이 된다.
    ExecutableComment,
    /// 서버에 보내지 않고 클라이언트가 읽는 줄: T-SQL 배치 구분 `GO [숫자]`, MySQL `DELIMITER …`와 그 줄로 바꾼 구분
    /// 글자. 어느 문장에도 들지 않고 늘 문장을 끝낸다.
    Separator,
}

/// 토큰 하나. `span`은 SQL 안의 바이트 범위다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Token {
    pub kind: TokenKind,
    pub span: Range<usize>,
}

impl Token {
    /// 이 토큰이 `word`(대소문자 무시)인 단어인지.
    pub fn is_word(&self, sql: &str, word: &str) -> bool {
        self.kind == TokenKind::Word && sql[self.span.clone()].eq_ignore_ascii_case(word)
    }

    /// 이름(단어나 따옴표 식별자)인지.
    pub fn is_name(&self) -> bool {
        matches!(self.kind, TokenKind::Word | TokenKind::QuotedIdent)
    }
}

/// SQL을 토큰으로 나눈다.
pub(crate) fn tokenize(sql: &str, dialect: SqlDialect) -> Vec<Token> {
    lex(sql, dialect).tokens
}

/// 토큰과 버린 주석의 범위. 자동완성은 커서가 주석 안인지 알아야 한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lexed {
    pub tokens: Vec<Token>,
    /// 주석의 바이트 범위. 줄 주석은 줄바꿈을 넣지 않고, 닫히지 않은 블록 주석은 입력 끝까지다.
    pub comments: Vec<Range<usize>>,
    /// 마지막 주석이 닫히지 않은 블록 주석이다(입력 끝까지). PostgreSQL 방언은 블록 주석이 중첩되어 `*/`로 끝나도 닫히지
    /// 않았을 수 있다(`/* a /* b */`, #65 25-9).
    pub open_comment: bool,
}

/// 중첩이 없는 방언(MySQL, SQLite)에서 마지막 주석이 닫히지 않은 블록 주석인지.
fn last_flat_comment_open(sql: &[u8], comments: &[Range<usize>]) -> bool {
    comments.last().is_some_and(|comment| {
        let text = &sql[comment.clone()];
        text.starts_with(b"/*") && !(text.len() >= 4 && text.ends_with(b"*/"))
    })
}

/// SQL을 토큰으로 나누고 주석 범위도 남긴다.
pub(crate) fn lex(sql: &str, dialect: SqlDialect) -> Lexed {
    match dialect {
        SqlDialect::Postgres => Lexer::new(sql, Flavor::Postgres).run(),
        SqlDialect::DuckDb => Lexer::new(sql, Flavor::DuckDb).run(),
        SqlDialect::MySql => mysql::lex_mysql(sql),
        SqlDialect::Sqlite => sqlite::lex_sqlite(sql),
        SqlDialect::SqlServer => sqlserver::lex_sqlserver(sql),
        SqlDialect::ClickHouse => clickhouse::lex_clickhouse(sql),
    }
}

fn is_word_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80
}

fn is_word_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
}

/// `pos`의 `:`이 매개변수 `:이름`(#165)의 처음인지. 이름은 예약어로 보지 않게 `:`과 한 토큰으로 묶는다. `tokens`는 그 앞의
/// 토큰이다.
///
/// 이름이나 값에 붙은 `:`은 매개변수가 아니다: `a::text`, 라벨 `done:SELECT`, 배열의 일부 `a[1:n]`. 배열 첨자의 여는 괄호
/// 바로 뒤도 `a[:n]`(처음부터 `n`까지)이라 아니다. 값을 늘어놓는 `ARRAY[:a, :b]`에서는 매개변수다. `ClickHouse`의 JSON 경로에
/// 타입을 붙이는 `json.a.:String`도 아니다.
fn starts_parameter(sql: &[u8], pos: usize, tokens: &[Token]) -> bool {
    if !sql.get(pos + 1).is_some_and(|&next| is_word_start(next)) {
        return false;
    }
    let text = |token: &Token| &sql[token.span.clone()];
    let ends_value = |token: &Token| match token.kind {
        TokenKind::Word | TokenKind::QuotedIdent | TokenKind::Str { .. } | TokenKind::RParen => {
            true
        }
        TokenKind::Other => text(token)
            .last()
            .is_some_and(|&last| last == b']' || is_word_continue(last)),
        _ => false,
    };
    let Some((last, before)) = tokens.split_last() else {
        return true;
    };
    if last.span.end == pos && (ends_value(last) || matches!(text(last), b":" | b".")) {
        return false;
    }
    let subscript = last.kind == TokenKind::Other
        && text(last) == b"["
        && before
            .last()
            .is_some_and(|array| ends_value(array) && !text(array).eq_ignore_ascii_case(b"ARRAY"));
    !subscript
}

/// [`Lexer`]가 나누는 글. `DuckDB`의 토큰은 `PostgreSQL`에서 왔고 몇 가지만 다르다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flavor {
    Postgres,
    /// 유니코드 공백([`duckdb::blank`]), `` `…` `` 이름, `$이름` 매개변수가 더 있다.
    DuckDb,
}

struct Lexer<'a> {
    sql: &'a [u8],
    pos: usize,
    flavor: Flavor,
}

impl<'a> Lexer<'a> {
    fn new(sql: &'a str, flavor: Flavor) -> Self {
        Self {
            sql: sql.as_bytes(),
            pos: 0,
            flavor,
        }
    }

    fn run(mut self) -> Lexed {
        let mut tokens = Vec::new();
        let mut comments = Vec::new();
        let mut open_comment = false;
        while let Some(&byte) = self.sql.get(self.pos) {
            let start = self.pos;
            let blank = self.blank();
            if blank > 0 {
                self.pos += blank;
                continue;
            }
            let kind = match byte {
                b'-' if self.peek(1) == Some(b'-') => {
                    self.skip_line_comment();
                    comments.push(start..self.pos);
                    continue;
                }
                b'/' if self.peek(1) == Some(b'*') => {
                    // 닫히지 않은 블록 주석은 입력 끝까지라 늘 마지막 주석이다.
                    open_comment = !self.skip_block_comment();
                    comments.push(start..self.pos);
                    continue;
                }
                b'\'' => self.string(start + 1, false),
                b'E' | b'e' if self.peek(1) == Some(b'\'') => self.string(start + 2, true),
                b'"' => self.quoted_ident(b'"'),
                b'`' if self.flavor == Flavor::DuckDb => self.quoted_ident(b'`'),
                b'$' => self.dollar(),
                b'(' => self.single(TokenKind::LParen),
                b')' => self.single(TokenKind::RParen),
                b';' => self.single(TokenKind::Semicolon),
                b',' => self.single(TokenKind::Comma),
                b'.' => self.single(TokenKind::Dot),
                b':' if starts_parameter(self.sql, start, &tokens) => {
                    self.pos += 1;
                    self.skip_word();
                    TokenKind::Other
                }
                byte if is_word_start(byte) => {
                    self.skip_word();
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

    /// 지금 자리의 공백 글자의 길이. 공백이 아니면 0이다.
    fn blank(&self) -> usize {
        match self.flavor {
            Flavor::Postgres => usize::from(matches!(
                self.sql.get(self.pos),
                Some(b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
            )),
            Flavor::DuckDb => duckdb::blank(&self.sql[self.pos..]),
        }
    }

    /// 단어의 나머지를 지난다. 유니코드 공백도 단어의 글자(0x80부터)로 시작하므로 거기서 멈춘다.
    fn skip_word(&mut self) {
        while self.sql.get(self.pos).is_some_and(|&b| is_word_continue(b)) && self.blank() == 0 {
            self.pos += 1;
        }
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

    /// 줄 주석은 `\n`이나 `\r`에서 끝난다(PostgreSQL의 줄바꿈은 둘 다다).
    fn skip_line_comment(&mut self) {
        self.skip_while(|b| b != b'\n' && b != b'\r');
    }

    /// PostgreSQL 블록 주석은 중첩된다. 닫혔으면 `true`다.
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
        self.pos = self.pos.min(self.sql.len());
        depth == 0
    }

    /// `body_start`부터 닫는 `'`까지. `''`는 따옴표 하나다. `escapes`면 `\` 다음 글자를 건너뛴다(`E'…'`).
    fn string(&mut self, body_start: usize, escapes: bool) -> TokenKind {
        self.pos = body_start;
        let body_end = loop {
            match self.sql.get(self.pos) {
                None => break self.sql.len(),
                Some(b'\\') if escapes => self.pos += 2,
                Some(b'\'') if self.peek(1) == Some(b'\'') => self.pos += 2,
                Some(b'\'') => {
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

    /// `"…"`이나 `` `…` ``. 겹친 따옴표는 따옴표 하나다.
    fn quoted_ident(&mut self, quote: u8) -> TokenKind {
        self.pos += 1;
        loop {
            match self.sql.get(self.pos) {
                None => break,
                Some(&byte) if byte == quote => {
                    if self.peek(1) == Some(quote) {
                        self.pos += 2;
                        continue;
                    }
                    self.pos += 1;
                    break;
                }
                Some(_) => self.pos += 1,
            }
        }
        TokenKind::QuotedIdent
    }

    /// 달러 따옴표(`$$…$$`, `$태그$…$태그$`). 태그가 아니면(`$1` 등) `Other`다.
    fn dollar(&mut self) -> TokenKind {
        let start = self.pos;
        let mut end = start + 1;
        if self.sql.get(end).is_some_and(|&b| is_word_start(b)) {
            end += 1;
            while self
                .sql
                .get(end)
                .is_some_and(|&b| is_word_continue(b) && b != b'$')
            {
                end += 1;
            }
        }
        if self.sql.get(end) != Some(&b'$') {
            self.pos += 1;
            match self.flavor {
                Flavor::Postgres => self.skip_while(|b| b.is_ascii_digit()),
                Flavor::DuckDb => self.skip_word(),
            }
            return TokenKind::Other;
        }
        let tag = &self.sql[start..=end];
        let body_start = end + 1;
        let body_end = self.sql[body_start..]
            .windows(tag.len())
            .position(|window| window == tag)
            .map_or(self.sql.len(), |found| body_start + found);
        self.pos = (body_end + tag.len()).min(self.sql.len());
        TokenKind::Str {
            body: body_start..body_end,
        }
    }
}

/// 따옴표 식별자(`"…"`, `` `…` ``, `[…]`)가 닫는 따옴표로 끝나는지. 안의 겹친 따옴표는 따옴표 하나다. `[…]`는 SQL Server
/// 방언에서만 `]]`가 `]` 하나이고, SQLite 방언의 토큰은 첫 `]`에서 끝나 `]`가 겹치지 않는다. ClickHouse 방언은 `\` 뒤의 글자를
/// 건너뛴다.
pub(crate) fn quoted_ident_closed(text: &str, dialect: SqlDialect) -> bool {
    let bytes = text.as_bytes();
    let Some(&quote) = bytes.first() else {
        return false;
    };
    let quote = if quote == b'[' { b']' } else { quote };
    let mut at = 1;
    while at < bytes.len() {
        if dialect == SqlDialect::ClickHouse && bytes[at] == b'\\' {
            at += 2;
            continue;
        }
        if bytes[at] == quote {
            if bytes.get(at + 1) == Some(&quote) {
                at += 2;
                continue;
            }
            return at + 1 == bytes.len();
        }
        at += 1;
    }
    false
}

/// 서버가 읽는 이름. 따옴표 식별자는 따옴표를 벗기고 겹친 따옴표를 하나로 쓴다. 따옴표 없는 단어는
/// PostgreSQL 방언은 ASCII 소문자로 바꾸고, 다른 방언은 그대로 둔다(접지 않는 DB다. 비교는 `same_name`).
pub(crate) fn identifier_name(sql: &str, token: &Token, dialect: SqlDialect) -> Box<str> {
    let text = &sql[token.span.clone()];
    if token.kind == TokenKind::QuotedIdent {
        if let Some(inner) = text.strip_prefix('[') {
            return if quoted_ident_closed(text, dialect) {
                inner.strip_suffix(']').unwrap_or(inner)
            } else {
                inner
            }
            .replace("]]", "]")
            .into();
        }
        let quote = &text[..1];
        let inner = &text[1..];
        let inner = if quoted_ident_closed(text, dialect) {
            inner.strip_suffix(quote).unwrap_or(inner)
        } else {
            inner
        };
        if dialect == SqlDialect::ClickHouse {
            let quote = if quote == "`" { '`' } else { '"' };
            return clickhouse::unescaped(inner, quote).into();
        }
        inner.replace(&quote.repeat(2), quote).into()
    } else {
        match dialect {
            SqlDialect::Postgres => text.to_ascii_lowercase().into(),
            SqlDialect::MySql
            | SqlDialect::Sqlite
            | SqlDialect::SqlServer
            | SqlDialect::ClickHouse
            | SqlDialect::DuckDb => text.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{TokenKind, lex, tokenize};
    use crate::sql_check::SqlDialect;

    fn label(kind: &TokenKind) -> &'static str {
        match kind {
            TokenKind::Word => "word",
            TokenKind::QuotedIdent => "quoted",
            TokenKind::Str { .. } => "str",
            TokenKind::LParen => "(",
            TokenKind::RParen => ")",
            TokenKind::Semicolon => ";",
            TokenKind::Comma => ",",
            TokenKind::Dot => ".",
            TokenKind::Other => "other",
            TokenKind::ExecutableComment => "exec",
            TokenKind::Separator => "sep",
        }
    }

    /// 마지막 블록 주석이 닫혔는지. 중첩은 PostgreSQL 방언에만 있다(#65 25-9).
    #[test]
    fn open_block_comment_is_reported() {
        let open = |sql: &str, dialect| lex(sql, dialect).open_comment;
        assert!(open("SELECT 1 /* a /* b */", SqlDialect::Postgres));
        assert!(!open("SELECT 1 /* a /* b */ */", SqlDialect::Postgres));
        assert!(!open("SELECT 1 -- x", SqlDialect::Postgres));
        for dialect in [SqlDialect::MySql, SqlDialect::Sqlite] {
            assert!(!open("SELECT 1 /* a /* b */", dialect), "{dialect:?}");
            assert!(open("SELECT 1 /* a", dialect), "{dialect:?}");
            assert!(open("SELECT 1 /*/", dialect), "{dialect:?}");
        }
    }

    #[test]
    fn lexer_skips_comments_and_strings() {
        let sql = "SELECT /* a /* b */ c */ 'it''s' -- x\n \"q\"\"d\" $t$ x $ y $t$ E'a\\'b' $1;";

        let tokens = tokenize(sql, SqlDialect::Postgres);

        let labels: Vec<&str> = tokens.iter().map(|token| label(&token.kind)).collect();
        assert_eq!(
            labels,
            ["word", "str", "quoted", "str", "str", "other", ";"]
        );
        let bodies: Vec<&str> = tokens
            .iter()
            .filter_map(|token| match &token.kind {
                TokenKind::Str { body } => Some(&sql[body.clone()]),
                _ => None,
            })
            .collect();
        assert_eq!(bodies, ["it''s", " x $ y ", "a\\'b"]);
        assert_eq!(&sql[tokens[2].span.clone()], "\"q\"\"d\"");
    }

    #[test]
    fn words_include_korean_and_dollar() {
        let sql = "주문.a$1 (x)";

        let tokens = tokenize(sql, SqlDialect::Postgres);

        let texts: Vec<&str> = tokens.iter().map(|t| &sql[t.span.clone()]).collect();
        assert_eq!(texts, ["주문", ".", "a$1", "(", "x", ")"]);
    }

    #[test]
    fn lex_reports_comment_spans() {
        let sql = "SELECT 1 -- a\n/* b /* c */ */ 2";
        let lexed = lex(sql, SqlDialect::Postgres);
        assert_eq!(lexed.comments, [9..13, 14..29]);
        assert_eq!(lexed.tokens, tokenize(sql, SqlDialect::Postgres));
        assert_eq!(&sql[29..], " 2");
    }
}
