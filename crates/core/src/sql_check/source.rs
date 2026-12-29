//! 결과를 낸 문장이 읽은 관계 하나의 이름(#83). SQL `INSERT`로 내보낼 때 테이블 이름 칸의 기본값이다.

use super::lexer::{Token, TokenKind, identifier_name, tokenize};
use super::{SqlDialect, Statement, code_tokens, statements};

/// 관계 이름 뒤에 와도 되는 절의 첫 낱말. 이 밖의 낱말은 별칭으로 보고, 별칭 뒤에는 이 낱말이나 문장 끝만 온다.
const CLAUSES: &[&str] = &[
    "WHERE", "GROUP", "HAVING", "ORDER", "LIMIT", "OFFSET", "FETCH", "WINDOW", "FOR", "LOCK",
];

/// T-SQL에서 관계 이름 뒤에 와도 되는 절의 첫 낱말. `LIMIT`, `LOCK` 등은 예약어가 아니어서 별칭일 수 있다.
const TSQL_CLAUSES: &[&str] = &["WHERE", "GROUP", "HAVING", "ORDER", "FOR", "OPTION"];

/// `ClickHouse`에서 관계 이름 뒤에 와도 되는 절의 첫 낱말.
const CLICKHOUSE_CLAUSES: &[&str] = &[
    "FINAL", "SAMPLE", "PREWHERE", "WHERE", "GROUP", "HAVING", "WINDOW", "QUALIFY", "ORDER",
    "LIMIT", "OFFSET", "FETCH", "SETTINGS", "FORMAT",
];

/// `DuckDB`에서 관계 이름 뒤에 와도 되는 절의 첫 낱말. `FROM t SELECT a`처럼 `SELECT`가 뒤에 올 수 있고, `USING SAMPLE`은 행을
/// 고르기만 한다.
const DUCKDB_CLAUSES: &[&str] = &[
    "SELECT", "WHERE", "GROUP", "HAVING", "WINDOW", "QUALIFY", "USING", "ORDER", "LIMIT", "OFFSET",
];

/// 관계를 더 잇는 낱말. 있으면 관계가 하나가 아니다.
const JOINS: &[&str] = &[
    "JOIN",
    "INNER",
    "LEFT",
    "RIGHT",
    "FULL",
    "CROSS",
    "NATURAL",
    "STRAIGHT_JOIN",
    "OUTER",
    "TABLESAMPLE",
];

/// `ClickHouse`에서 관계를 더 잇는 낱말. 다른 DB에서는 별칭일 수 있다.
const CLICKHOUSE_JOINS: &[&str] = &[
    "ALL", "ANTI", "ANY", "ARRAY", "ASOF", "GLOBAL", "PASTE", "SEMI",
];

/// `DuckDB`에서 관계를 더 잇거나, 행을 바꾸거나(`PIVOT`), 지난 행을 읽는(`AT (VERSION => 1)`) 낱말. 다른 DB에서는 별칭일 수 있다.
const DUCKDB_JOINS: &[&str] = &[
    "ANTI",
    "ASOF",
    "AT",
    "PIVOT",
    "POSITIONAL",
    "SEMI",
    "UNPIVOT",
];

/// 결과를 여러 조회에서 모으는 낱말.
const SET_OPERATORS: &[&str] = &["UNION", "INTERSECT", "EXCEPT", "MINUS"];

/// `statement`가 관계 하나만 읽는 문장이면 그 관계 이름의 글자(문장에 쓴 그대로, 따옴표·스키마 포함). 아니면 `None`.
///
/// 읽는 문장은 `SELECT … FROM <이름> [[AS] 별칭] [WHERE …]`와 `TABLE <이름>`이다. 조인·쉼표·서브쿼리·함수(`FROM f()`)·
/// `UNION`·`WITH`·`VALUES`·`FROM` 없는 `SELECT`·여러 문장이면 `None`이다. T-SQL의 힌트(`WITH (NOLOCK)`, `OPTION (…)`)는 있어도
/// 된다. `DuckDB`에서는 `FROM <이름> [SELECT …]`도 읽는다.
#[must_use]
pub fn source_relation(statement: &str, dialect: SqlDialect) -> Option<&str> {
    let tokens = tokenize(statement, dialect);
    let [raw] = statements(statement, &tokens, dialect)[..] else {
        return None;
    };
    let code = code_tokens(raw);
    let parsed = Statement::new(statement, &code, dialect);
    if !parsed.is_read() {
        return None;
    }
    let end = code.len();
    let start = if parsed.is(0, "TABLE") {
        1
    } else if parsed.is(0, "SELECT") || starts_with_from(&parsed) {
        let mut top = parsed.same_depth(0, end);
        if top.any(|index| parsed.is_any(index, SET_OPERATORS)) {
            return None;
        }
        parsed
            .same_depth(0, end)
            .find(|&index| parsed.is(index, "FROM"))?
            + 1
    } else {
        return None;
    };
    let (name, after) = qualified_name(&code, start)?;
    let mut rest = parsed.same_depth(after, end).collect::<Vec<_>>();
    let clauses = if dialect == SqlDialect::SqlServer {
        drop_table_hint(&parsed, &code, &mut rest);
        TSQL_CLAUSES
    } else if dialect == SqlDialect::ClickHouse {
        CLICKHOUSE_CLAUSES
    } else if dialect == SqlDialect::DuckDb {
        DUCKDB_CLAUSES
    } else {
        CLAUSES
    };
    let joins = match dialect {
        SqlDialect::ClickHouse => CLICKHOUSE_JOINS,
        SqlDialect::DuckDb => DUCKDB_JOINS,
        _ => &[],
    };
    // 시스템 버전 테이블의 지난 행(`FOR SYSTEM_TIME AS OF …`)은 지금 테이블의 행이 아니다.
    if dialect == SqlDialect::SqlServer
        && rest
            .first()
            .is_some_and(|&first| parsed.is(first, "FOR") && parsed.is(first + 1, "SYSTEM_TIME"))
    {
        return None;
    }
    let clean = match rest.first() {
        None => true,
        Some(&first) if parsed.is_any(first, clauses) => true,
        Some(&first) if parsed.is_any(first, JOINS) || parsed.is_any(first, joins) => false,
        Some(&first) if parsed.is(first, "AS") => {
            code.get(first + 1).is_some_and(Token::is_name)
                && ends_clean_after(&parsed, &rest, 2, clauses)
        }
        Some(&first) if code[first].is_name() => {
            !parsed.is_any(first, SET_OPERATORS) && ends_clean_after(&parsed, &rest, 1, clauses)
        }
        Some(_) => false,
    };
    clean.then(|| &statement[name])
}

/// [`source_relation`]의 이름을 서버가 읽는 이름([`identifier_name`])으로 나눈 것: (스키마, 관계). 스키마를 적지 않았으면
/// 스키마는 `None`이다. 이름이 셋 이상(`db.schema.t`)이면 `None`이다(#70). 다만 T-SQL의 `DB.스키마.관계`는 뒤의 둘을 준다. 다른
/// DB의 열에는 드라이버가 출처를 주지 않는다.
///
/// 결과 열 자리(맨 바깥 `FROM` 앞)에 서브쿼리가 있어도 `None`이다. 결과 행 하나가 테이블 행 하나에 대응하지 않는다. SQLite
/// 엔진은 `(SELECT name FROM t x WHERE x.id = t.id + 1)` 같은 열에도 `t.name`을 출처로 준다(#70 최종 검토).
pub(crate) fn source_relation_name(
    statement: &str,
    dialect: SqlDialect,
) -> Option<(Option<Box<str>>, Box<str>)> {
    if select_list_has_subquery(statement, dialect) {
        return None;
    }
    let text = source_relation(statement, dialect)?;
    let tokens = tokenize(text, dialect);
    let name = |token: &Token| identifier_name(text, token, dialect);
    let dots = tokens
        .iter()
        .filter(|token| token.kind == TokenKind::Dot)
        .count();
    let names: Vec<&Token> = tokens.iter().filter(|token| token.is_name()).collect();
    match (&names[..], dots) {
        ([relation], 0) => Some((None, name(relation))),
        ([schema, relation], 1) => Some((Some(name(schema)), name(relation))),
        ([_, schema, relation], 2) if dialect == SqlDialect::SqlServer => {
            Some((Some(name(schema)), name(relation)))
        }
        _ => None,
    }
}

/// `FROM t SELECT a`나 `FROM t`처럼 `FROM`으로 시작하는 `DuckDB`의 조회인지.
fn starts_with_from(parsed: &Statement<'_>) -> bool {
    parsed.dialect == SqlDialect::DuckDb && parsed.is(0, "FROM")
}

/// 문장 하나의 결과 열 자리에 `SELECT`가 또 있는지. 그 자리는 맨 바깥 `FROM` 앞이고, `FROM`으로 시작하는 문장이면 `SELECT`부터 다음
/// 절까지다.
fn select_list_has_subquery(statement: &str, dialect: SqlDialect) -> bool {
    let tokens = tokenize(statement, dialect);
    let [raw] = statements(statement, &tokens, dialect)[..] else {
        return false;
    };
    let code = code_tokens(raw);
    let parsed = Statement::new(statement, &code, dialect);
    let end = code.len();
    let next = |start: usize, words: &[&str]| {
        parsed
            .same_depth(start, end)
            .find(|&index| parsed.is_any(index, words))
            .unwrap_or(end)
    };
    let list = if starts_with_from(&parsed) {
        let start = (next(0, &["SELECT"]) + 1).min(end);
        start..next(start, DUCKDB_CLAUSES)
    } else {
        1..next(0, &["FROM"])
    };
    list.into_iter().any(|index| parsed.is(index, "SELECT"))
}

/// 이름(과 별칭) 바로 뒤의 T-SQL 잠금 힌트(`WITH (…)`)를 뺀다.
fn drop_table_hint(parsed: &Statement<'_>, code: &[Token], rest: &mut Vec<usize>) {
    // `[AS] 별칭`까지 많아야 둘이 앞에 온다.
    let hint = (0..=2).find(|&at| {
        rest.get(at).is_some_and(|&index| parsed.is(index, "WITH"))
            && rest
                .get(at + 1)
                .is_some_and(|&index| code[index].kind == TokenKind::LParen)
    });
    if let Some(at) = hint {
        rest.drain(at..at + 2);
    }
}

/// 별칭 뒤(`rest`의 `skip`번째부터)가 끝이거나 절로 시작하는지.
fn ends_clean_after(parsed: &Statement<'_>, rest: &[usize], skip: usize, clauses: &[&str]) -> bool {
    rest.get(skip)
        .is_none_or(|&index| parsed.is_any(index, clauses))
}

/// `start`부터의 `이름(.이름)*`. 그 바이트 범위와 다음 토큰 위치. 이름 바로 뒤가 `(`(함수)이면 `None`.
fn qualified_name(tokens: &[Token], start: usize) -> Option<(std::ops::Range<usize>, usize)> {
    let first = tokens.get(start).filter(|token| token.is_name())?;
    let mut last = start;
    while tokens.get(last + 1).map(|token| &token.kind) == Some(&TokenKind::Dot)
        && tokens.get(last + 2).is_some_and(Token::is_name)
    {
        last += 2;
    }
    if tokens.get(last + 1).map(|token| &token.kind) == Some(&TokenKind::LParen) {
        return None;
    }
    Some((first.span.start..tokens[last].span.end, last + 1))
}
