//! 저장된 `CREATE` 글에서 트리에 보일 정보를 읽는다(#68). DB가 표 모양으로 알려 주지 않는 것만 읽는다: SQLite
//! 트리거의 때와 사건, 식 인덱스의 식.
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
    use super::{create_index_terms, create_trigger_shape};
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
}
