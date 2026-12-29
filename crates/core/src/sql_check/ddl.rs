//! 저장된 `CREATE` 글에서 트리와 객체 정보에 보일 정보를 읽는다(#68, #69). DB가 표 모양으로 알려 주지 않는 것만
//! 읽는다: SQLite 트리거의 때와 사건, 식 인덱스의 식, 생성 열의 식과 `AUTOINCREMENT`.
//!
//! I/O가 없는 순수 함수다. 낱말은 실행 전 판별과 같은 토큰 나누기로 나누므로 따옴표 안의 단어는 키워드로 보지 않는다.

use super::SqlDialect;
use super::lexer::{Token, TokenKind, tokenize};
use crate::catalog::{TriggerEvent, TriggerTiming};

/// `CREATE TRIGGER` 글에서 때와 사건을 읽는다. 때를 적지 않았으면 `BEFORE`다(SQLite). 모양이 다르면 `None`.
///
/// `CREATE [TEMP] TRIGGER [IF NOT EXISTS] [스키마.]이름 [BEFORE | AFTER | INSTEAD OF] {INSERT | UPDATE [OF …] | DELETE} …`
#[must_use]
pub fn create_trigger_shape(
    sql: &str,
    dialect: SqlDialect,
) -> Option<(TriggerTiming, TriggerEvent)> {
    let tokens = tokenize(sql, dialect);
    let mut rest = tokens
        .iter()
        .skip_while(|token| !token.is_word(sql, "TRIGGER"))
        .skip(1)
        .peekable();
    if rest.next_if(|token| token.is_word(sql, "IF")).is_some() {
        expect_word(sql, rest.next(), "NOT")?;
        expect_word(sql, rest.next(), "EXISTS")?;
    }
    if !rest.next()?.is_name() {
        return None;
    }
    if rest.next_if(|token| token.kind == TokenKind::Dot).is_some() && !rest.next()?.is_name() {
        return None;
    }
    let timing = if rest.next_if(|token| token.is_word(sql, "BEFORE")).is_some() {
        TriggerTiming::Before
    } else if rest.next_if(|token| token.is_word(sql, "AFTER")).is_some() {
        TriggerTiming::After
    } else if rest
        .next_if(|token| token.is_word(sql, "INSTEAD"))
        .is_some()
    {
        expect_word(sql, rest.next(), "OF")?;
        TriggerTiming::InsteadOf
    } else {
        TriggerTiming::Before
    };
    let event = rest.next()?;
    [
        ("INSERT", TriggerEvent::Insert),
        ("UPDATE", TriggerEvent::Update),
        ("DELETE", TriggerEvent::Delete),
    ]
    .into_iter()
    .find(|(word, _)| event.is_word(sql, word))
    .map(|(_, event)| (timing, event))
}

fn expect_word(sql: &str, token: Option<&Token>, word: &str) -> Option<()> {
    token.filter(|token| token.is_word(sql, word)).map(|_| ())
}

/// `CREATE INDEX` 글의 키 항목: 첫 괄호 안을 최상위 `,`로 나눈 글. 항목 끝의 `ASC`·`DESC`와 `COLLATE 이름`은 뺀다.
/// 괄호가 닫히지 않았거나 빈 항목이 있으면 `None`.
///
/// 인덱스 이름과 테이블 이름에 든 괄호는 따옴표 안이라 첫 괄호로 보지 않는다.
#[must_use]
pub fn create_index_terms(sql: &str, dialect: SqlDialect) -> Option<Vec<&str>> {
    let tokens = tokenize(sql, dialect);
    let open = tokens
        .iter()
        .position(|token| token.kind == TokenKind::LParen)?;
    let mut depth = 0_usize;
    let mut terms = Vec::new();
    let mut start = open + 1;
    for (index, token) in tokens.iter().enumerate().skip(open + 1) {
        match token.kind {
            TokenKind::LParen => depth += 1,
            TokenKind::RParen if depth == 0 => {
                terms.push(index_term(sql, &tokens[start..index])?);
                return Some(terms);
            }
            TokenKind::RParen => depth -= 1,
            TokenKind::Comma if depth == 0 => {
                terms.push(index_term(sql, &tokens[start..index])?);
                start = index + 1;
            }
            _ => {}
        }
    }
    None
}

/// `CREATE TABLE` 글의 열 정의 하나에서 읽은 것(#69). SQLite 엔진은 생성 열의 식과 `AUTOINCREMENT`를 표 모양으로
/// 알려 주지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnClauses<'a> {
    /// 열 이름 글(따옴표 포함).
    pub name: &'a str,
    /// `[GENERATED ALWAYS] AS (식)`의 괄호 안 글.
    pub generated: Option<&'a str>,
    /// `AUTOINCREMENT`가 있다.
    pub autoincrement: bool,
    /// `COLLATE 이름`의 이름(따옴표 포함).
    pub collation: Option<&'a str>,
}

/// `CREATE [TEMP] TABLE [IF NOT EXISTS] [스키마.]이름 (열 정의, 테이블 제약) …` 글의 열 정의를 적은 순서로 읽는다.
/// 테이블 제약(`CONSTRAINT`, `PRIMARY KEY`, `UNIQUE`, `CHECK`, `FOREIGN KEY`)은 뺀다. 다른 문장, `CREATE TABLE … AS
/// SELECT`, 괄호가 닫히지 않은 글은 `None`이다.
#[must_use]
pub fn create_table_columns(sql: &str, dialect: SqlDialect) -> Option<Vec<ColumnClauses<'_>>> {
    create_table_items(sql, dialect)?
        .iter()
        .filter(|item| !is_table_constraint(sql, item))
        .map(|item| column_clauses(sql, item))
        .collect()
}

/// `CREATE TABLE` 글의 괄호 안을 최상위 `,`로 나눈 토큰. 열 정의와 테이블 제약이 적은 순서로 온다.
pub(crate) fn create_table_items(sql: &str, dialect: SqlDialect) -> Option<Vec<Vec<Token>>> {
    let tokens = tokenize(sql, dialect);
    let at = after_name(sql, &tokens, "TABLE")?;
    if tokens.get(at)?.kind != TokenKind::LParen {
        return None;
    }
    let items = top_level_items(&tokens[at + 1..])?;
    Some(items.into_iter().map(<[Token]>::to_vec).collect())
}

/// `CREATE TABLE` 글의 열 정의와 테이블 제약을 한 줄에 하나씩 놓은 글(#186). DDL을 한 줄로 알려 주는 DB(`DuckDB`)에 쓴다. 다른
/// 문장이거나 괄호가 닫히지 않은 글은 `None`이다.
#[must_use]
pub fn create_table_by_line(sql: &str, dialect: SqlDialect) -> Option<String> {
    let items = create_table_items(sql, dialect)?;
    let span = |item: &[Token]| Some(item.first()?.span.start..item.last()?.span.end);
    let first = span(items.first()?)?;
    let last = span(items.last()?)?;
    let mut out = sql.get(..first.start)?.trim_end().to_owned();
    for (at, item) in items.iter().enumerate() {
        out.push_str(if at == 0 { "\n    " } else { ",\n    " });
        out.push_str(sql.get(span(item)?)?);
    }
    out.push('\n');
    out.push_str(sql.get(last.end..)?.trim_start());
    Some(out)
}

/// `CREATE [TEMP] [VIRTUAL] <kind> [IF NOT EXISTS] [스키마.]이름` 바로 뒤 토큰의 번호. 모양이 다르면 `None`이다.
fn after_name(sql: &str, tokens: &[Token], kind: &str) -> Option<usize> {
    let word = |index: usize, word: &str| tokens.get(index).is_some_and(|t| t.is_word(sql, word));
    if !word(0, "CREATE") {
        return None;
    }
    let mut at = 1;
    if word(at, "TEMP") || word(at, "TEMPORARY") || word(at, "VIRTUAL") {
        at += 1;
    }
    if !word(at, kind) {
        return None;
    }
    at += 1;
    if word(at, "IF") {
        if !(word(at + 1, "NOT") && word(at + 2, "EXISTS")) {
            return None;
        }
        at += 3;
    }
    if !tokens.get(at)?.is_name() {
        return None;
    }
    at += 1;
    if tokens.get(at)?.kind == TokenKind::Dot {
        if !tokens.get(at + 1)?.is_name() {
            return None;
        }
        at += 2;
    }
    Some(at)
}

/// `CREATE [VIRTUAL] <kind> … 이름` 글에서 이름 뒤의 글(#174): 뷰의 `AS SELECT …`, 가상 테이블의 `USING fts5(…)`. 모양이 다르면
/// `None`이다.
#[must_use]
pub fn created_body<'a>(sql: &'a str, kind: &str, dialect: SqlDialect) -> Option<&'a str> {
    let tokens = tokenize(sql, dialect);
    let first = tokens.get(after_name(sql, &tokens, kind)?)?;
    sql.get(first.span.start..).map(str::trim_end)
}

/// `CREATE TABLE` 글에만 있어 SQLite 엔진이 표 모양으로 알려 주지 않는 것(#174).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableClauses<'a> {
    /// 검사 제약의 괄호 안 글. 열에 적은 것과 테이블에 적은 것을 적은 순서로 담는다.
    pub checks: Vec<&'a str>,
    /// 제약에 붙은 `ON CONFLICT …`과 `DEFERRABLE …`, 닫는 괄호 뒤의 테이블 옵션(`STRICT`, `WITHOUT ROWID`). 적은 순서다.
    pub options: Vec<&'a str>,
}

/// `CREATE TABLE` 글의 [`TableClauses`]. 다른 문장이거나 괄호가 닫히지 않은 글은 `None`이다.
#[must_use]
pub fn create_table_clauses(sql: &str, dialect: SqlDialect) -> Option<TableClauses<'_>> {
    let tokens = tokenize(sql, dialect);
    let open = after_name(sql, &tokens, "TABLE")?;
    if tokens.get(open)?.kind != TokenKind::LParen {
        return None;
    }
    let word = |at: usize, word: &str| tokens.get(at).is_some_and(|token| token.is_word(sql, word));
    let text = |from: usize, to: usize| sql.get(tokens[from].span.start..tokens.get(to)?.span.end);
    let mut found = TableClauses::default();
    let mut depth = 0_usize;
    for (at, token) in tokens.iter().enumerate().skip(open + 1) {
        match token.kind {
            TokenKind::LParen => depth += 1,
            TokenKind::RParen if depth == 0 => {
                let options = tokens[at + 1..].split(|token| token.kind == TokenKind::Comma);
                found.options.extend(options.filter_map(|option| {
                    sql.get(option.first()?.span.start..option.last()?.span.end)
                }));
                return Some(found);
            }
            TokenKind::RParen => depth -= 1,
            _ if depth > 0 => {}
            _ if token.is_word(sql, "CHECK")
                && tokens
                    .get(at + 1)
                    .is_some_and(|next| next.kind == TokenKind::LParen) =>
            {
                found.checks.push(parenthesized(sql, &tokens[at + 1..])?);
            }
            _ if token.is_word(sql, "ON") && word(at + 1, "CONFLICT") => {
                found.options.extend(text(at, at + 2));
            }
            _ if token.is_word(sql, "DEFERRABLE") => {
                let from = if word(at - 1, "NOT") { at - 1 } else { at };
                let to = if word(at + 1, "INITIALLY") {
                    at + 2
                } else {
                    at
                };
                found.options.extend(text(from, to));
            }
            _ => {}
        }
    }
    None
}

/// `CREATE INDEX` 글의 `WHERE` 뒤 조건(#174). 없으면 `None`이다.
#[must_use]
pub fn create_index_condition(sql: &str, dialect: SqlDialect) -> Option<&str> {
    let tokens = tokenize(sql, dialect);
    let mut depth = 0_usize;
    let condition = tokens.iter().position(|token| {
        match token.kind {
            TokenKind::LParen => depth += 1,
            TokenKind::RParen => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0 && token.is_word(sql, "WHERE")
    })? + 1;
    sql.get(tokens.get(condition)?.span.start..tokens.last()?.span.end)
}

/// 여는 괄호 뒤의 토큰을 닫는 괄호까지 최상위 `,`로 나눈다. 닫히지 않으면 `None`.
fn top_level_items(tokens: &[Token]) -> Option<Vec<&[Token]>> {
    let mut depth = 0_usize;
    let mut items = Vec::new();
    let mut start = 0;
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::LParen => depth += 1,
            TokenKind::RParen if depth == 0 => {
                items.push(&tokens[start..index]);
                return Some(items);
            }
            TokenKind::RParen => depth -= 1,
            TokenKind::Comma if depth == 0 => {
                items.push(&tokens[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    None
}

fn is_table_constraint(sql: &str, item: &[Token]) -> bool {
    item.first().is_some_and(|first| {
        ["CONSTRAINT", "PRIMARY", "UNIQUE", "CHECK", "FOREIGN"]
            .into_iter()
            .any(|word| first.is_word(sql, word))
    })
}

/// 열 정의 하나. 최상위의 `AS (…)`가 생성 식이다(괄호 안의 `CAST(x AS …)`는 아니다).
fn column_clauses<'a>(sql: &'a str, item: &[Token]) -> Option<ColumnClauses<'a>> {
    let (name, rest) = item.split_first()?;
    if !name.is_name() {
        return None;
    }
    let mut generated = None;
    let mut collation = None;
    let mut depth = 0_usize;
    for (index, token) in rest.iter().enumerate() {
        match token.kind {
            TokenKind::LParen => depth += 1,
            TokenKind::RParen => depth = depth.saturating_sub(1),
            _ if depth == 0 && token.is_word(sql, "COLLATE") => {
                collation = rest
                    .get(index + 1)
                    .and_then(|name| sql.get(name.span.clone()));
            }
            _ if depth == 0
                && token.is_word(sql, "AS")
                && rest
                    .get(index + 1)
                    .is_some_and(|next| next.kind == TokenKind::LParen) =>
            {
                generated = Some(parenthesized(sql, &rest[index + 1..])?);
            }
            _ => {}
        }
    }
    Some(ColumnClauses {
        name: sql.get(name.span.clone())?,
        generated,
        autoincrement: rest.iter().any(|token| token.is_word(sql, "AUTOINCREMENT")),
        collation,
    })
}

/// 여는 괄호 토큰부터 짝이 맞는 닫는 괄호 앞까지의 글.
fn parenthesized<'a>(sql: &'a str, tokens: &[Token]) -> Option<&'a str> {
    let open = tokens.first()?;
    let mut depth = 0_usize;
    for token in tokens {
        match token.kind {
            TokenKind::LParen => depth += 1,
            TokenKind::RParen => {
                depth -= 1;
                if depth == 0 {
                    return sql.get(open.span.end..token.span.start).map(str::trim);
                }
            }
            _ => {}
        }
    }
    None
}

/// 키 항목 하나의 글. 끝의 정렬 방향과 정렬 규칙은 뺀다.
fn index_term<'a>(sql: &'a str, mut tokens: &[Token]) -> Option<&'a str> {
    if let [rest @ .., last] = tokens
        && (last.is_word(sql, "ASC") || last.is_word(sql, "DESC"))
    {
        tokens = rest;
    }
    if let [rest @ .., collate, _] = tokens
        && collate.is_word(sql, "COLLATE")
    {
        tokens = rest;
    }
    let first = tokens.first()?;
    let last = tokens.last()?;
    sql.get(first.span.start..last.span.end)
}

#[cfg(test)]
mod tests {
    use super::{
        ColumnClauses, TableClauses, create_index_condition, create_index_terms,
        create_table_by_line, create_table_clauses, create_table_columns, create_trigger_shape,
        created_body,
    };
    use crate::catalog::{TriggerEvent, TriggerTiming};
    use crate::sql_check::SqlDialect;

    fn shape(sql: &str) -> Option<(TriggerTiming, TriggerEvent)> {
        create_trigger_shape(sql, SqlDialect::Sqlite)
    }

    #[test]
    fn trigger_timing_and_event_are_read_from_the_head() {
        use TriggerEvent::{Delete, Insert, Update};
        use TriggerTiming::{After, Before, InsteadOf};
        assert_eq!(
            shape("CREATE TRIGGER t AFTER INSERT ON x BEGIN SELECT 1; END"),
            Some((After, Insert))
        );
        assert_eq!(
            shape(
                "create temp trigger if not exists main.\"before\" instead of update of a on v \
                 begin select 1; end"
            ),
            Some((InsteadOf, Update))
        );
        // 때를 적지 않으면 BEFORE다.
        assert_eq!(
            shape("CREATE TRIGGER t DELETE ON x BEGIN SELECT 1; END"),
            Some((Before, Delete))
        );
        // 따옴표 이름과 주석 안의 단어는 키워드가 아니다.
        assert_eq!(
            shape(
                "CREATE TRIGGER /* AFTER */ \"after insert\" BEFORE DELETE ON x BEGIN SELECT 1; END"
            ),
            Some((Before, Delete))
        );
        assert_eq!(
            shape("CREATE TRIGGER [a b] AFTER UPDATE ON x BEGIN SELECT 1; END"),
            Some((After, Update))
        );
    }

    #[test]
    fn other_statements_have_no_trigger_shape() {
        assert_eq!(shape("CREATE TABLE x(a)"), None);
        assert_eq!(shape("CREATE TRIGGER"), None);
        assert_eq!(shape("CREATE TRIGGER t AFTER ON x"), None);
        assert_eq!(shape("CREATE TRIGGER IF EXISTS t AFTER INSERT ON x"), None);
    }

    #[test]
    fn index_terms_split_at_top_level_commas() {
        let sql = "CREATE UNIQUE INDEX \"i(1)\" ON \"t(2)\" \
                   (a, lower(b) COLLATE NOCASE DESC, \"c, d\" ASC, (a + b), substr(b, 1, 2)) \
                   WHERE a > 0";
        assert_eq!(
            create_index_terms(sql, SqlDialect::Sqlite),
            Some(vec![
                "a",
                "lower(b)",
                "\"c, d\"",
                "(a + b)",
                "substr(b, 1, 2)"
            ])
        );
    }

    #[test]
    fn broken_index_text_has_no_terms() {
        assert_eq!(
            create_index_terms("CREATE INDEX i ON t (a, ", SqlDialect::Sqlite),
            None
        );
        assert_eq!(
            create_index_terms("CREATE INDEX i ON t (a, , b)", SqlDialect::Sqlite),
            None
        );
        assert_eq!(
            create_index_terms("CREATE INDEX i ON t", SqlDialect::Sqlite),
            None
        );
    }

    fn clauses<'a>(
        name: &'a str,
        generated: Option<&'a str>,
        autoincrement: bool,
    ) -> ColumnClauses<'a> {
        ColumnClauses {
            name,
            generated,
            collation: None,
            autoincrement,
        }
    }

    /// 생성 식은 `AS` 뒤 괄호 안(겹친 괄호 포함), `AUTOINCREMENT`는 그 열에만 있다. 테이블 제약은 열이 아니다.
    #[test]
    fn table_columns_carry_generation_and_autoincrement() {
        let sql = "CREATE TABLE IF NOT EXISTS main.\"주문\" (\n\
                   id INTEGER PRIMARY KEY AUTOINCREMENT,\n\
                   price REAL DEFAULT (1 + 2) CHECK (price > 0),\n\
                   total REAL GENERATED ALWAYS AS (price * (1 + tax)) STORED,\n\
                   [half price] REAL AS (price / 2),\n\
                   `note` TEXT COLLATE NOCASE, -- AS (x) 주석은 보지 않는다\n\
                   tax REAL DEFAULT 0.1,\n\
                   CONSTRAINT price_ok CHECK (price < 1000),\n\
                   UNIQUE (price, tax),\n\
                   FOREIGN KEY (id) REFERENCES other (id)\n\
                   ) WITHOUT ROWID";
        assert_eq!(
            create_table_columns(sql, SqlDialect::Sqlite),
            Some(vec![
                clauses("id", None, true),
                clauses("price", None, false),
                clauses("total", Some("price * (1 + tax)"), false),
                clauses("[half price]", Some("price / 2"), false),
                ColumnClauses {
                    collation: Some("NOCASE"),
                    ..clauses("`note`", None, false)
                },
                clauses("tax", None, false),
            ])
        );
        assert_eq!(
            create_table_columns("create temp table t(a)", SqlDialect::Sqlite),
            Some(vec![clauses("a", None, false)])
        );
    }

    #[test]
    fn other_statements_have_no_table_columns() {
        for sql in [
            "CREATE TABLE t AS SELECT (1) AS a",
            "CREATE VIEW v (a) AS SELECT 1",
            "CREATE VIRTUAL TABLE d USING fts5(body)",
            "CREATE TABLE t (a, b",
        ] {
            assert_eq!(create_table_columns(sql, SqlDialect::Sqlite), None, "{sql}");
        }
    }

    #[test]
    fn table_clauses_are_read_in_order() {
        let read = |sql| create_table_clauses(sql, SqlDialect::Sqlite);
        assert_eq!(
            read(
                "CREATE TABLE t (a INT CHECK (a IN (1, 2)) UNIQUE ON CONFLICT ignore, \
                 b DEFAULT (x) REFERENCES u NOT DEFERRABLE, \"check\" TEXT DEFAULT 'CHECK (1)', \
                 CONSTRAINT c CHECK (a > b), \
                 FOREIGN KEY (a) REFERENCES u DEFERRABLE INITIALLY DEFERRED) WITHOUT ROWID, STRICT"
            ),
            Some(TableClauses {
                checks: vec!["a IN (1, 2)", "a > b"],
                options: vec![
                    "ON CONFLICT ignore",
                    "NOT DEFERRABLE",
                    "DEFERRABLE INITIALLY DEFERRED",
                    "WITHOUT ROWID",
                    "STRICT"
                ],
            })
        );
        assert_eq!(read("CREATE TABLE t (a)"), Some(TableClauses::default()));
        for other in ["CREATE TABLE t (a", "CREATE VIEW v AS SELECT 1", ""] {
            assert_eq!(read(other), None, "{other}");
        }
    }

    #[test]
    fn columns_are_put_on_their_own_lines() {
        let by_line = |sql| create_table_by_line(sql, SqlDialect::DuckDb);
        assert_eq!(
            by_line(
                "CREATE TABLE s.\"a(b\"(id INTEGER DEFAULT(1), s STRUCT(a INTEGER, \"b c\" VARCHAR), \
                 PRIMARY KEY(id, s), CHECK((s != ', ')));"
            )
            .as_deref(),
            Some(
                "CREATE TABLE s.\"a(b\"(\n    id INTEGER DEFAULT(1),\n    \
                 s STRUCT(a INTEGER, \"b c\" VARCHAR),\n    PRIMARY KEY(id, s),\n    \
                 CHECK((s != ', '))\n);"
            )
        );
        for other in [
            "CREATE TABLE t (a",
            "CREATE VIEW v AS SELECT 1",
            "CREATE TABLE t ()",
        ] {
            assert_eq!(by_line(other), None, "{other}");
        }
    }

    #[test]
    fn body_follows_the_created_name() {
        let view = |sql| created_body(sql, "VIEW", SqlDialect::Sqlite);
        assert_eq!(
            view("CREATE TEMP VIEW IF NOT EXISTS main.\"v 1\" (a) AS SELECT 1 "),
            Some("(a) AS SELECT 1")
        );
        assert_eq!(view("CREATE TABLE t (a)"), None);
        assert_eq!(
            created_body(
                "create virtual table w using fts5(a)",
                "TABLE",
                SqlDialect::Sqlite
            ),
            Some("using fts5(a)")
        );
    }

    #[test]
    fn index_condition_is_outside_the_terms() {
        let read = |sql| create_index_condition(sql, SqlDialect::Sqlite);
        assert_eq!(
            read("CREATE INDEX i ON t (a, (SELECT 1 WHERE 1)) where a > 0 AND b IN (1)"),
            Some("a > 0 AND b IN (1)")
        );
        assert_eq!(read("CREATE INDEX \"where\" ON t (a)"), None);
    }
}
