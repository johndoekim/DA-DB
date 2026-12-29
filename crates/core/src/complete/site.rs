//! 커서 자리의 맥락 판정([`completion_site`](super::completion_site)).
//!
//! 문법을 다 알지 못하는 근사다. 위험 SQL 판별과 같은 토크나이저를 써서 문자열·주석 안의 글자는 보지 않고,
//! 관계가 오는 자리는 바로 앞 키워드와 절로 가린다. 서브쿼리·CTE의 범위는 [`super::scope`]가 가린다.

use std::ops::Range;

use super::scope::{Reach, blocks, visible_relations};
use super::statement_index::boundaries;
use super::{CompletionSite, KeywordCase, Place, RelationPlace, StarSources, TypeSlot};
use crate::ident::is_quoted_keyword;
use crate::parameters::is_parameter;
use crate::sql_check::SqlDialect;
pub(super) use crate::sql_check::lexer::identifier_name;
use crate::sql_check::lexer::{Lexed, Token, TokenKind, lex, quoted_ident_closed};
use crate::sql_check::tsql::creates_module;

/// 절을 여는 키워드. 쉼표가 `FROM` 목록 안인지 가릴 때 같은 괄호 깊이에서 가장 가까운 것을 본다.
const CLAUSE_WORDS: &[&str] = &[
    "select",
    "from",
    "where",
    "group",
    "having",
    "order",
    "limit",
    "offset",
    "join",
    "on",
    "using",
    "set",
    "values",
    "returning",
    "union",
    "intersect",
    "except",
    "window",
    "into",
    "update",
];

/// 쉼표 앞의 가장 가까운 절 키워드가 이것이면 그 쉼표는 `FROM` 목록 안이다. `JOIN … ON 조건, 다음_관계`처럼
/// 조인 뒤에도 쉼표로 관계를 이을 수 있다.
const FROM_LIST_WORDS: &[&str] = &["from", "join", "on", "using"];

/// 관계 이름 앞에 올 수 있어 건너뛰는 키워드.
const RELATION_PREFIXES: &[&str] = &["only", "lateral"];

/// 예약어가 아니지만 관계 뒤에 와서 별칭으로 읽으면 안 되는 단어(`UPDATE t SET …`).
const NOT_ALIASES: &[&str] = &["set"];

/// T-SQL의 것(`MERGE t USING s`, `DELETE t OUTPUT …`).
const TSQL_NOT_ALIASES: &[&str] = &["using", "output"];

/// `ClickHouse`의 `ALTER TABLE t …`에서 명령을 시작하는 단어.
const CLICKHOUSE_NOT_ALIASES: &[&str] = &[
    "add",
    "clear",
    "delete",
    "drop",
    "materialize",
    "modify",
    "move",
    "rename",
    "update",
];

/// 이 단어 뒤의 `UPDATE`는 문장이 아니다(`FOR UPDATE`, `FOR NO KEY UPDATE`, `DO UPDATE`, `ON UPDATE`, MERGE
/// `THEN UPDATE`, 트리거 `BEFORE`·`AFTER`·`INSERT OR UPDATE`, `GRANT UPDATE`).
const NOT_UPDATE_STATEMENT_AFTER: &[&str] = &[
    "for", "key", "do", "on", "then", "before", "after", "or", "grant", "revoke",
];

/// 키워드 대소문자를 정할 때 보는 낱말. 절과 연산자 키워드만이다. 리터럴(`true`, `null`), 타입(`int`, `varchar`),
/// 함수형 키워드(`cast`, `interval`)는 대문자로 키워드를 쓰는 사람도 흔히 소문자로 쓴다(최종 검토).
const CASE_KEYWORDS: &[&str] = &[
    "select",
    "from",
    "where",
    "and",
    "or",
    "not",
    "join",
    "inner",
    "left",
    "right",
    "full",
    "outer",
    "cross",
    "on",
    "using",
    "group",
    "by",
    "order",
    "having",
    "limit",
    "offset",
    "as",
    "in",
    "is",
    "like",
    "between",
    "exists",
    "union",
    "intersect",
    "except",
    "all",
    "distinct",
    "insert",
    "into",
    "values",
    "update",
    "set",
    "delete",
    "returning",
    "with",
    "case",
    "when",
    "then",
    "else",
    "end",
    "create",
    "alter",
    "drop",
    "table",
    "view",
    "index",
];

/// 이 절의 `AS` 뒤는 열 별칭 자리다.
const COLUMN_ALIAS_CLAUSES: &[&str] = &["select", "returning"];

/// 테이블 정의 괄호 안에서 열 정의가 아닌 요소(테이블 제약)를 여는 낱말. `ALTER TABLE … ADD` 뒤에서도 열이 아니다.
/// `COLUMN`·`IF`는 `ADD COLUMN IF NOT EXISTS`의 낱말이다.
const NOT_COLUMN_WORDS: &[&str] = &[
    "primary",
    "unique",
    "constraint",
    "foreign",
    "check",
    "column",
    "if",
];

/// 방언마다 더하는 [`NOT_COLUMN_WORDS`]. PostgreSQL `EXCLUDE`·`LIKE`, MySQL·MariaDB 인덱스(`INDEX`, `KEY`,
/// `FULLTEXT`, `SPATIAL`)와 `LIKE`, MariaDB `PERIOD FOR`·`ADD SYSTEM VERSIONING`, `ADD PARTITION`, SQL Server `INDEX`·
/// `PERIOD FOR`, ClickHouse `INDEX`·`PROJECTION`·`STATISTICS`. 다른 방언에서는
/// 따옴표 없는 열 이름일 수 있다(PostgreSQL·SQLite의 `key`, `index`).
fn not_column_words(dialect: SqlDialect) -> &'static [&'static str] {
    match dialect {
        SqlDialect::Postgres => &["exclude", "like"],
        SqlDialect::MySql => &[
            "index",
            "key",
            "fulltext",
            "spatial",
            "period",
            "partition",
            "system",
            "like",
        ],
        SqlDialect::Sqlite | SqlDialect::DuckDb => &[],
        // `PERIOD FOR SYSTEM_TIME`, 테이블 안의 인덱스
        SqlDialect::SqlServer => &["index", "period"],
        SqlDialect::ClickHouse => &["index", "projection", "statistics"],
    }
}

pub(super) fn completion_site(sql: &str, cursor: usize, dialect: SqlDialect) -> CompletionSite {
    let nothing = CompletionSite {
        typed: cursor..cursor,
        place: Place::Nothing,
        relations: Vec::new(),
        keyword_case: KeywordCase::Upper,
    };
    if !sql.is_char_boundary(cursor) {
        return nothing;
    }
    let Lexed {
        tokens,
        comments,
        open_comment,
    } = lex(sql, dialect);
    if inside_comment(sql, &comments, open_comment, cursor)
        || inside_quoted_token(sql, &tokens, cursor, dialect)
        || inside_parameter(sql, &tokens, cursor, dialect)
    {
        return nothing;
    }
    let mut typed = typed_word(sql, cursor, dialect);
    if sql[typed.clone()].starts_with(|c: char| c.is_ascii_digit()) {
        return nothing;
    }

    let statement = cursor_statement(sql, &tokens, dialect, cursor);

    let slots = relation_slots(sql, statement, dialect);
    let before = statement
        .iter()
        .take_while(|token| token.span.end <= typed.start)
        .count();
    let keyword_case = keyword_case(sql, &statement[..before], &sql[typed.clone()]);
    let star = star_at(sql, statement, before, cursor, dialect).filter(|_| typed.is_empty());
    let (mut place, reach) = match star {
        Some((span, qualifier)) => {
            typed = span;
            let reach = if qualifier.is_some() {
                Reach::Visible
            } else {
                Reach::OwnBlock
            };
            let place = Place::Star {
                qualifier,
                sources: StarSources::Known,
            };
            (place, reach)
        }
        None => (
            place_at(sql, statement, &slots, before, dialect),
            Reach::Visible,
        ),
    };
    let blocks = blocks(sql, statement, &slots.relation);
    let visible = visible_relations(
        sql,
        statement,
        &slots.relation,
        &blocks,
        before,
        &typed,
        cursor,
        dialect,
        reach,
    );
    if let Place::Star { sources, .. } = &mut place {
        *sources = visible.sources;
    }
    let relations = visible.relations;
    CompletionSite {
        typed,
        place,
        relations,
        keyword_case,
    }
}

/// 키워드를 넣을 대소문자.
///
/// - 친 단어에 대문자가 있으면 대문자다.
/// - 아니면 `before`(커서 앞 토큰)에서 가장 가까운 절·연산자 키워드([`CASE_KEYWORDS`])를 따른다. 대문자로 키워드를
///   쓰는 사람도 열 이름은 소문자로 치므로(`SELECT e`) 친 소문자만 보면 키워드가 소문자로 바뀐다. 리터럴·타입·함수
///   키워드(`true`, `int`, `cast`)와 `name` 같은 비예약 키워드는 보지 않는다.
/// - 그런 키워드가 없으면(문장 맨 앞) 친 단어가 소문자일 때 소문자, 아니면 대문자다.
fn keyword_case(sql: &str, before: &[Token], typed: &str) -> KeywordCase {
    let case_of = |word: &str| {
        let mut letters = word.bytes().filter(u8::is_ascii_alphabetic).peekable();
        letters.peek()?;
        Some(if letters.all(|byte| byte.is_ascii_lowercase()) {
            KeywordCase::Lower
        } else {
            KeywordCase::Upper
        })
    };
    let typed_case = case_of(typed);
    if typed_case == Some(KeywordCase::Upper) {
        return KeywordCase::Upper;
    }
    before
        .iter()
        .rev()
        .filter(|token| token.kind == TokenKind::Word)
        .map(|token| &sql[token.span.clone()])
        .find(|word| {
            CASE_KEYWORDS
                .iter()
                .any(|keyword| word.eq_ignore_ascii_case(keyword))
        })
        .and_then(case_of)
        .or(typed_case)
        .unwrap_or_default()
}

/// 커서 바로 앞이 `SELECT` 목록의 `*`나 `[스키마.]이름.*`이면 그 범위(바이트)와 이름. 목록 자리는 `*`(또는 이름)
/// 앞이 `SELECT`·`DISTINCT`·`ALL`·쉼표이거나 `DISTINCT ON (…)`의 닫는 괄호인 것으로 본다. T-SQL은 `TOP (…)`도
/// 건너뛴다. 곱하기(`a *`)와 `count(*)`는 아니다.
fn star_at(
    sql: &str,
    tokens: &[Token],
    before: usize,
    cursor: usize,
    dialect: SqlDialect,
) -> Option<(Range<usize>, Option<Box<str>>)> {
    let star_index = before.checked_sub(1)?;
    let star = &tokens[star_index];
    if star.kind != TokenKind::Other || &sql[star.span.clone()] != "*" || star.span.end != cursor {
        return None;
    }
    let list_start = |at: Option<usize>| {
        let top = at.filter(|_| dialect == SqlDialect::SqlServer);
        let at = top.and_then(|at| before_top(sql, tokens, at)).or(at);
        at.is_some_and(|at| {
            let token = &tokens[at];
            token.kind == TokenKind::Comma
                || ["select", "distinct", "all"]
                    .iter()
                    .any(|word| token.is_word(sql, word))
                || (token.kind == TokenKind::RParen && closes_distinct_on(sql, tokens, at))
        })
    };
    let previous = star_index.checked_sub(1);
    if list_start(previous) {
        return Some((star.span.clone(), None));
    }
    let dot = previous?;
    let name = dot.checked_sub(1)?;
    if tokens[dot].kind != TokenKind::Dot || !tokens[name].is_name() {
        return None;
    }
    // `스키마.이름.*`면 스키마 앞을 본다. 한정자는 마지막 이름이다.
    let mut start = name;
    if start >= 2 && tokens[start - 1].kind == TokenKind::Dot && tokens[start - 2].is_name() {
        start -= 2;
    }
    if !list_start(start.checked_sub(1)) {
        return None;
    }
    Some((
        tokens[start].span.start..star.span.end,
        Some(identifier_name(sql, &tokens[name], dialect)),
    ))
}

/// `close`(닫는 괄호)가 `DISTINCT ON (…)`의 괄호를 닫는지.
fn closes_distinct_on(sql: &str, tokens: &[Token], close: usize) -> bool {
    element_paren(tokens, close).is_some_and(|open| {
        open >= 2
            && tokens[open - 1].is_word(sql, "on")
            && tokens[open - 2].is_word(sql, "distinct")
    })
}

/// `last` 토큰이 T-SQL `TOP 수`·`TOP (식)`과 뒤의 `PERCENT`·`WITH TIES`를 끝내면 `TOP` 앞의 토큰.
fn before_top(sql: &str, tokens: &[Token], last: usize) -> Option<usize> {
    let is = |at: usize, word: &str| tokens[at].is_word(sql, word);
    let mut at = last;
    if is(at, "ties") && at >= 2 && is(at - 1, "with") {
        at -= 2;
    }
    if is(at, "percent") {
        at = at.checked_sub(1)?;
    }
    let count = match tokens[at].kind {
        TokenKind::RParen => element_paren(tokens, at)?,
        _ => at,
    };
    let top = count.checked_sub(1)?;
    is(top, "top").then(|| top.checked_sub(1))?
}

/// 커서의 문장. 커서 앞의 마지막 경계(`;`, 구분 줄) 뒤부터 커서 뒤의 첫 경계 앞까지다.
pub(super) fn cursor_statement<'t>(
    sql: &str,
    tokens: &'t [Token],
    dialect: SqlDialect,
    cursor: usize,
) -> &'t [Token] {
    let boundaries = boundaries(sql, tokens, dialect, cursor);
    let after = boundaries.partition_point(|boundary| boundary.at <= cursor);
    let start = boundaries[..after].last().map_or(0, |last| last.next);
    let end = boundaries
        .get(after)
        .map_or(tokens.len(), |boundary| boundary.end);
    &tokens[start..end]
}

/// 커서가 주석 안인지. 줄 주석은 줄 끝(주석 끝)도 안이고, 블록 주석은 닫혔으면 끝이 밖이다. 닫히지 않은 블록
/// 주석은 늘 마지막 주석이다(`open_comment`).
fn inside_comment(sql: &str, comments: &[Range<usize>], open_comment: bool, cursor: usize) -> bool {
    let last = comments.len().checked_sub(1);
    comments.iter().enumerate().any(|(index, comment)| {
        let block = sql[comment.clone()].starts_with("/*");
        let closed = block && !(open_comment && Some(index) == last);
        comment.start < cursor && (cursor < comment.end || (cursor == comment.end && !closed))
    })
}

/// 커서가 문자열(달러 따옴표 포함)이나 따옴표 식별자 안인지. 닫히지 않은 것은 끝(글 끝)도 안이다.
fn inside_quoted_token(sql: &str, tokens: &[Token], cursor: usize, dialect: SqlDialect) -> bool {
    tokens.iter().any(|token| {
        let closed = match &token.kind {
            TokenKind::Str { body } => body.end < token.span.end,
            TokenKind::QuotedIdent => quoted_ident_closed(&sql[token.span.clone()], dialect),
            _ => return false,
        };
        token.span.start < cursor
            && (cursor < token.span.end || (cursor == token.span.end && !closed))
    })
}

/// 커서가 매개변수(`:이름`, #165) 안이나 바로 뒤인지. 이름은 사용자가 짓는 것이라 후보가 없다.
fn inside_parameter(sql: &str, tokens: &[Token], cursor: usize, dialect: SqlDialect) -> bool {
    tokens
        .get(tokens.partition_point(|token| token.span.end < cursor))
        .is_some_and(|token| {
            token.span.start < cursor && is_parameter(token, &sql[token.span.clone()], dialect)
        })
}

/// 커서 바로 앞의 단어 글자 범위. 단어 글자는 토크나이저와 같다(ASCII 영숫자, `_`, `$`, 비ASCII). T-SQL은 변수(`@x`)와
/// 임시 테이블(`#t`)의 첫 글자도 단어라, 앞 글자를 뺀 이름으로 후보를 내지 않는다.
fn typed_word(sql: &str, cursor: usize, dialect: SqlDialect) -> Range<usize> {
    let tsql = dialect == SqlDialect::SqlServer;
    let start = sql[..cursor]
        .bytes()
        .rposition(|byte| {
            !(byte.is_ascii_alphanumeric()
                || byte == b'_'
                || byte == b'$'
                || byte >= 0x80
                || (tsql && matches!(byte, b'@' | b'#')))
        })
        .map_or(0, |at| at + 1);
    start..cursor
}

/// 토큰마다의 자리. [`relation_slots`]가 만든다.
pub(super) struct Slots {
    /// 토큰 바로 뒤에 관계 이름이 올 수 있으면 그 자리의 종류.
    pub relation: Vec<Option<RelationPlace>>,
    /// 토큰(`AS`) 바로 뒤가 열 별칭 자리다.
    column_alias: Vec<bool>,
}

/// 괄호 깊이 하나의 상태.
struct Frame {
    /// 가장 가까운 절 키워드.
    clause: Option<&'static str>,
    /// 이 깊이에 쿼리(`SELECT`, `DELETE`, 문장 `UPDATE`)가 나왔다. 맨 바깥은 늘 참이다. 함수 괄호(`extract(… FROM`,
    /// `trim(… FROM`)에는 쿼리가 없어 그 안의 `FROM`을 관계 자리로 보지 않는다(#65 25-3).
    query: bool,
}

/// `index`의 `UPDATE`가 고칠 테이블이 뒤따르는 문장의 시작인지. `FOR UPDATE`, `ON UPDATE` 같은 것은 아니다.
/// `ClickHouse`에서 문장 가운데의 `UPDATE`는 `ALTER TABLE t UPDATE a = 1`의 명령이다.
fn update_starts(sql: &str, tokens: &[Token], index: usize, dialect: SqlDialect) -> bool {
    let Some(before) = index.checked_sub(1) else {
        return true;
    };
    dialect != SqlDialect::ClickHouse
        && !NOT_UPDATE_STATEMENT_AFTER
            .iter()
            .any(|word| tokens[before].is_word(sql, word))
}

/// 토큰마다, 그 바로 뒤에 관계 이름이 올 수 있으면 그 자리의 종류와 열 별칭 자리. 괄호 깊이마다 지금 절과 쿼리가
/// 나왔는지를 들고 앞에서부터 본다.
///
/// - `FROM`은 같은 깊이에 쿼리가 있을 때만 관계 자리다. `IS [NOT] DISTINCT FROM`은 아니다.
/// - `UPDATE`는 `FOR`·`KEY`·`DO`·`ON` 뒤가 아닐 때만 관계 자리다.
/// - 관계 자리가 아닌 `FROM`·`UPDATE`와 `DISTINCT ON`의 `ON`은 절을 바꾸지 않는다(#65 25-2).
/// - MySQL 방언은 `STRAIGHT_JOIN` 뒤(별칭을 붙인다)와 문장을 시작하는 `DESCRIBE`·`DESC` 뒤(붙이지 않는다)도 관계
///   자리다. 문장 중간의 `DESC`는 정렬 방향이다.
/// - T-SQL은 [`tsql_slot`]도 본다.
/// - `ClickHouse`와 `DuckDB`의 쿼리는 `FROM`으로 시작할 수 있다(`(FROM t SELECT a)`). `ClickHouse`의 `ARRAY JOIN` 뒤는 관계가
///   아니라 배열 열이다.
/// - `DuckDB`는 `SUMMARIZE`, `PIVOT`, `UNPIVOT` 뒤도 관계 자리다.
pub(super) fn relation_slots(sql: &str, tokens: &[Token], dialect: SqlDialect) -> Slots {
    let mysql = dialect == SqlDialect::MySql;
    let clickhouse = dialect == SqlDialect::ClickHouse;
    let duckdb = dialect == SqlDialect::DuckDb;
    let mut frames = vec![Frame {
        clause: None,
        query: true,
    }];
    let mut relation = Vec::with_capacity(tokens.len());
    let mut column_alias = vec![false; tokens.len()];
    for (index, token) in tokens.iter().enumerate() {
        let after = |word: &str| {
            index
                .checked_sub(1)
                .is_some_and(|before| tokens[before].is_word(sql, word))
        };
        let place = match token.kind {
            TokenKind::LParen => {
                frames.push(Frame {
                    clause: None,
                    query: false,
                });
                None
            }
            TokenKind::RParen => {
                if frames.len() > 1 {
                    frames.pop();
                }
                None
            }
            TokenKind::Comma => frames
                .last()
                .and_then(|frame| frame.clause)
                .filter(|clause| FROM_LIST_WORDS.contains(clause))
                .map(|_| RelationPlace::WithAlias),
            TokenKind::Word => {
                let Some(frame) = frames.last_mut() else {
                    relation.push(None);
                    continue;
                };
                let from = token.is_word(sql, "from");
                let update = token.is_word(sql, "update");
                let describes = (mysql || clickhouse || duckdb)
                    && index == 0
                    && (token.is_word(sql, "describe") || token.is_word(sql, "desc"));
                // `IS [NOT] DISTINCT FROM`은 비교다. `SELECT DISTINCT FROM`(목록을 나중에 채움)은 관계 자리다.
                let distinct_from = after("distinct") && compares(sql, tokens, index);
                let starts_query = (clickhouse || duckdb)
                    && index
                        .checked_sub(1)
                        .is_some_and(|before| tokens[before].kind == TokenKind::LParen);
                let array_join = clickhouse && token.is_word(sql, "join") && after("array");
                let place = if from {
                    ((frame.query || starts_query) && !distinct_from)
                        .then_some(RelationPlace::WithAlias)
                } else if array_join {
                    None
                } else if token.is_word(sql, "join")
                    || (mysql && token.is_word(sql, "straight_join"))
                {
                    Some(RelationPlace::WithAlias)
                } else if update {
                    update_starts(sql, tokens, index, dialect).then_some(RelationPlace::Plain)
                } else if describes
                    || token.is_word(sql, "into")
                    || token.is_word(sql, "table")
                    || (duckdb && reads_whole_relation(sql, token))
                {
                    Some(RelationPlace::Plain)
                } else if dialect == SqlDialect::SqlServer {
                    tsql_slot(sql, token)
                } else {
                    None
                };
                let keeps_clause = ((from || update) && place.is_none())
                    || (token.is_word(sql, "on") && after("distinct"));
                if !keeps_clause
                    && let Some(clause) = CLAUSE_WORDS.iter().find(|word| token.is_word(sql, word))
                {
                    // 배열 열의 목록이라 쉼표 뒤도 관계가 아니다.
                    frame.clause = (!array_join).then_some(*clause);
                }
                if token.is_word(sql, "select")
                    || token.is_word(sql, "delete")
                    || (starts_query && from)
                    || (update && place.is_some())
                {
                    frame.query = true;
                }
                column_alias[index] = token.is_word(sql, "as")
                    && frame
                        .clause
                        .is_some_and(|clause| COLUMN_ALIAS_CLAUSES.contains(&clause));
                place
            }
            _ => None,
        };
        relation.push(place);
    }
    Slots {
        relation,
        column_alias,
    }
}

/// `at`의 `FROM`이 `IS [NOT] DISTINCT FROM`의 것인지. 바로 앞이 `DISTINCT`일 때 묻는다.
fn compares(sql: &str, tokens: &[Token], at: usize) -> bool {
    at.checked_sub(2)
        .is_some_and(|at| tokens[at].is_word(sql, "is") || tokens[at].is_word(sql, "not"))
}

/// 뒤에 온 관계를 통째로 읽는 `DuckDB`의 낱말인지: `SUMMARIZE t`, `PIVOT t ON …`, `UNPIVOT t ON …`.
fn reads_whole_relation(sql: &str, token: &Token) -> bool {
    ["summarize", "pivot", "unpivot"]
        .iter()
        .any(|word| token.is_word(sql, word))
}

/// T-SQL에만 있는 관계 자리. `MERGE [INTO] t USING s`, `INTO`·`FROM` 없는 `INSERT t`·`DELETE t`, `APPLY (…) 별칭`이다.
fn tsql_slot(sql: &str, token: &Token) -> Option<RelationPlace> {
    let is_any = |words: &[&str]| words.iter().any(|word| token.is_word(sql, word));
    if is_any(&["using", "apply"]) {
        Some(RelationPlace::WithAlias)
    } else if is_any(&["merge", "insert", "delete"]) {
        Some(RelationPlace::Plain)
    } else {
        None
    }
}

/// 뒤의 관계를 읽기는 하지만 치는 중에는 관계만 내지 않는 T-SQL 낱말. `INSERT` 뒤에는 `INTO`가, `APPLY` 뒤에는 함수가
/// 더 흔하다.
const READ_ONLY_SLOTS: &[&str] = &["insert", "delete", "apply"];

/// `at` 토큰 바로 뒤가 관계 자리인지. `ONLY`, `LATERAL`은 건너뛰고 그 앞을 본다.
fn slot_before(
    sql: &str,
    tokens: &[Token],
    slots: &[Option<RelationPlace>],
    mut at: usize,
) -> Option<RelationPlace> {
    while is_prefix(sql, &tokens[at]) {
        at = at.checked_sub(1)?;
    }
    slots[at].filter(|_| {
        !READ_ONLY_SLOTS
            .iter()
            .any(|word| tokens[at].is_word(sql, word))
    })
}

/// `at` 토큰 바로 뒤가 `FROM`·`JOIN` 관계의 별칭 자리인지. 관계 이름(`[스키마 .] 이름`) 바로 뒤나 그 뒤의 `AS`
/// 뒤다. `UPDATE`·`INTO`·`TABLE` 뒤의 관계는 별칭을 거의 쓰지 않고 `SET`·`VALUES`가 이어 오므로 넣지 않는다.
fn is_alias_slot(
    sql: &str,
    tokens: &[Token],
    slots: &Slots,
    mut at: usize,
    dialect: SqlDialect,
) -> bool {
    if tokens[at].is_word(sql, "as") {
        let Some(before) = at.checked_sub(1) else {
            return false;
        };
        at = before;
    }
    if !is_identifier(sql, &tokens[at], dialect) {
        return false;
    }
    let start = if at >= 2
        && tokens[at - 1].kind == TokenKind::Dot
        && is_identifier(sql, &tokens[at - 2], dialect)
    {
        at - 2
    } else {
        at
    };
    start
        .checked_sub(1)
        .and_then(|before| slot_before(sql, tokens, &slots.relation, before))
        == Some(RelationPlace::WithAlias)
}

pub(super) fn is_prefix(sql: &str, token: &Token) -> bool {
    RELATION_PREFIXES
        .iter()
        .any(|word| token.is_word(sql, word))
}

/// 친 단어 앞의 `before`개 토큰으로 커서 자리의 종류를 정한다.
fn place_at(
    sql: &str,
    tokens: &[Token],
    slots: &Slots,
    before: usize,
    dialect: SqlDialect,
) -> Place {
    let Some(last) = before.checked_sub(1) else {
        return Place::General;
    };
    if let Some(slot) = type_slot(sql, tokens, last, dialect) {
        return Place::Type(slot);
    }
    if tokens[last].kind != TokenKind::Dot {
        if is_alias_slot(sql, tokens, slots, last, dialect) {
            return Place::RelationAlias;
        }
        if slots.column_alias[last] {
            return Place::ColumnAlias;
        }
        return match slot_before(sql, tokens, &slots.relation, last) {
            Some(place) => Place::Relation(place),
            None => Place::General,
        };
    }
    // `a.`이나 `a.b.`. 점 앞의 이름을 두 개까지 모은다.
    let mut path = Vec::new();
    let mut first = None;
    let mut dot = last;
    while path.len() < 2
        && dot >= 1
        && tokens[dot].kind == TokenKind::Dot
        && tokens[dot - 1].is_name()
    {
        path.push(identifier_name(sql, &tokens[dot - 1], dialect));
        first = Some(dot - 1);
        if dot < 2 {
            break;
        }
        dot -= 2;
    }
    let Some(first) = first else {
        return Place::General;
    };
    path.reverse();
    let relation = first
        .checked_sub(1)
        .and_then(|at| slot_before(sql, tokens, &slots.relation, at));
    Place::Member { path, relation }
}

/// 괄호 안에 다른 타입을 적는 ClickHouse 타입. 이름이 같은 함수(`array(…)`, `map(…)`)와는 대소문자로 갈린다.
const CLICKHOUSE_TYPE_WRAPPERS: [&str; 6] = [
    "Array",
    "LowCardinality",
    "Map",
    "Nullable",
    "Tuple",
    "Variant",
];

/// `last` 토큰 바로 뒤가 타입 이름 자리([`Place::Type`])면 그 종류.
fn type_slot(sql: &str, tokens: &[Token], last: usize, dialect: SqlDialect) -> Option<TypeSlot> {
    if dialect == SqlDialect::SqlServer
        && let Some(slot) = tsql_type_slot(sql, tokens, last)
    {
        return Some(slot);
    }
    let token = &tokens[last];
    if dialect == SqlDialect::ClickHouse
        && token.kind == TokenKind::LParen
        && last
            .checked_sub(1)
            .is_some_and(|name| CLICKHOUSE_TYPE_WRAPPERS.contains(&&sql[tokens[name].span.clone()]))
    {
        return Some(TypeSlot::Column);
    }
    if token.kind == TokenKind::Other {
        // `::`. 토크나이저는 `:`를 하나씩 낸다. 붙어 있어야 한다.
        let cast = matches!(
            dialect,
            SqlDialect::Postgres | SqlDialect::ClickHouse | SqlDialect::DuckDb
        ) && &sql[token.span.clone()] == ":"
            && last.checked_sub(1).is_some_and(|at| {
                let colon = &tokens[at];
                colon.kind == TokenKind::Other
                    && &sql[colon.span.clone()] == ":"
                    && colon.span.end == token.span.start
            });
        return cast.then_some(TypeSlot::Conversion);
    }
    // `type`은 열 이름일 수도 있다(`CREATE TABLE t (type `).
    if (token.is_word(sql, "as") && casts_to(sql, tokens, last))
        || (token.is_word(sql, "type") && alters_column_type(sql, tokens, last))
    {
        return Some(TypeSlot::Conversion);
    }
    defines_column(sql, tokens, last, dialect).then_some(TypeSlot::Column)
}

/// T-SQL에만 있는 타입 자리. `CONVERT(타입, 식)`, `DECLARE @x 타입`과 프로시저·함수의 매개변수, `ALTER COLUMN 이름 타입`.
fn tsql_type_slot(sql: &str, tokens: &[Token], last: usize) -> Option<TypeSlot> {
    let previous = last.checked_sub(1)?;
    let is_any = |at: usize, words: &[&str]| words.iter().any(|word| tokens[at].is_word(sql, word));
    if tokens[last].kind == TokenKind::LParen {
        return is_any(previous, &["convert", "try_convert"]).then_some(TypeSlot::Conversion);
    }
    let name = if is_any(last, &["as"]) {
        previous
    } else {
        last
    };
    let alters_column = tokens[last].is_name()
        && previous > 0
        && is_any(previous, &["column"])
        && is_any(previous - 1, &["alter"])
        && alters_table(sql, tokens);
    (alters_column || declares_variable(sql, tokens, name)).then_some(TypeSlot::Column)
}

/// 토큰 `at`이 타입을 붙여 선언하는 변수(`DECLARE @a int, @b`)나 매개변수(`CREATE PROCEDURE p @a int, @b`)인지.
fn declares_variable(sql: &str, tokens: &[Token], at: usize) -> bool {
    let is_variable = |at: usize| {
        tokens[at].kind == TokenKind::Other && sql[tokens[at].span.clone()].starts_with('@')
    };
    let Some(previous) = at.checked_sub(1).filter(|_| is_variable(at)) else {
        return false;
    };
    let after_comma = tokens[previous].kind == TokenKind::Comma;
    if tokens[0].is_word(sql, "declare") {
        return previous == 0 || (after_comma && element_paren(tokens, previous).is_none());
    }
    // 본문은 매개변수의 `AS`(`@a AS int`)가 아닌 `AS` 뒤다.
    let in_body = (1..at).any(|at| tokens[at].is_word(sql, "as") && !is_variable(at - 1));
    creates_module(sql, tokens)
        && !in_body
        && (after_comma || tokens[previous].kind == TokenKind::LParen || tokens[previous].is_name())
}

/// `as`(토큰 `at`)가 `CAST(… AS`의 `AS`인지. 같은 괄호 깊이를 거슬러 올라가 여는 괄호 앞이 `CAST`(T-SQL은 `TRY_CAST`,
/// `PARSE`, `TRY_PARSE`도)여야 한다. 이 이름들은 다른 방언에 없어 방언을 가리지 않는다.
fn casts_to(sql: &str, tokens: &[Token], at: usize) -> bool {
    opening_paren(tokens, at).is_some_and(|open| {
        open.checked_sub(1).is_some_and(|name| {
            ["cast", "try_cast", "parse", "try_parse"]
                .iter()
                .any(|word| tokens[name].is_word(sql, word))
        })
    })
}

/// `at` 토큰을 둘러싼 괄호의 여는 괄호. 같은 깊이의 쉼표를 넘으면 함수 인자 목록이라 없다고 본다.
fn opening_paren(tokens: &[Token], at: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for index in (0..at).rev() {
        match tokens[index].kind {
            TokenKind::RParen => depth += 1,
            TokenKind::LParen if depth == 0 => return Some(index),
            TokenKind::LParen => depth -= 1,
            TokenKind::Comma if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

/// `name`(토큰 `at`)이 정의하는 열의 이름인지. `CREATE … TABLE 이름 (` 안 요소의 첫 낱말이거나
/// `ALTER TABLE … ADD [COLUMN] [IF NOT EXISTS]` 뒤의 낱말이다.
fn defines_column(sql: &str, tokens: &[Token], at: usize, dialect: SqlDialect) -> bool {
    let name = &tokens[at];
    if !name.is_name()
        || NOT_COLUMN_WORDS
            .iter()
            .chain(not_column_words(dialect))
            .any(|word| name.is_word(sql, word))
    {
        return false;
    }
    let Some(previous) = at.checked_sub(1) else {
        return false;
    };
    match tokens[previous].kind {
        TokenKind::LParen => creates_table(sql, tokens, previous),
        TokenKind::Comma => {
            element_paren(tokens, previous).is_some_and(|open| creates_table(sql, tokens, open))
        }
        _ => adds_column(sql, tokens, previous),
    }
}

/// 토큰 `at`(쉼표나 닫는 괄호)을 담은 괄호의 여는 괄호.
fn element_paren(tokens: &[Token], at: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for index in (0..at).rev() {
        match tokens[index].kind {
            TokenKind::RParen => depth += 1,
            TokenKind::LParen if depth == 0 => return Some(index),
            TokenKind::LParen => depth -= 1,
            _ => {}
        }
    }
    None
}

/// 여는 괄호(토큰 `open`)가 `CREATE [낱말…] TABLE [IF NOT EXISTS] [스키마.]이름 (`의 괄호인지. 괄호 없는
/// `CREATE TABLE … AS`, `CREATE INDEX … ON t (`, `REFERENCES t (`는 아니다. T-SQL은 이름 없는 `TABLE (`도 맞다
/// (`DECLARE @t TABLE (`, `CREATE TYPE … AS TABLE (`).
fn creates_table(sql: &str, tokens: &[Token], open: usize) -> bool {
    let Some(mut at) = open.checked_sub(1) else {
        return false;
    };
    if at > 0 && tokens[at].is_word(sql, "table") {
        return true;
    }
    if !tokens[at].is_name() {
        return false;
    }
    if at >= 2 && tokens[at - 1].kind == TokenKind::Dot && tokens[at - 2].is_name() {
        at -= 2;
    }
    if at >= 3
        && tokens[at - 1].is_word(sql, "exists")
        && tokens[at - 2].is_word(sql, "not")
        && tokens[at - 3].is_word(sql, "if")
    {
        at -= 3;
    }
    let Some(table) = at.checked_sub(1) else {
        return false;
    };
    tokens[table].is_word(sql, "table")
        && tokens[0].is_word(sql, "create")
        && tokens[1..table]
            .iter()
            .all(|token| token.kind == TokenKind::Word)
}

/// 열 이름 바로 앞(토큰 `at`)이 `ALTER TABLE … ADD [COLUMN] [IF NOT EXISTS]`인지. 열을 고치는
/// `ALTER [COLUMN] 이름 ADD`(PostgreSQL `ADD GENERATED`)는 아니다.
fn adds_column(sql: &str, tokens: &[Token], mut at: usize) -> bool {
    if at >= 2
        && tokens[at].is_word(sql, "exists")
        && tokens[at - 1].is_word(sql, "not")
        && tokens[at - 2].is_word(sql, "if")
    {
        let Some(before) = at.checked_sub(3) else {
            return false;
        };
        at = before;
    }
    if tokens[at].is_word(sql, "column") {
        let Some(before) = at.checked_sub(1) else {
            return false;
        };
        at = before;
    }
    let alters_column = at >= 2
        && (tokens[at - 2].is_word(sql, "alter")
            || (at >= 3
                && tokens[at - 2].is_word(sql, "column")
                && tokens[at - 3].is_word(sql, "alter")));
    tokens[at].is_word(sql, "add") && !alters_column && alters_table(sql, tokens)
}

/// `type`(토큰 `at`)이 `ALTER [COLUMN] 이름 [SET DATA] TYPE`의 `TYPE`인지. `ALTER TYPE` 문장은 아니다.
fn alters_column_type(sql: &str, tokens: &[Token], at: usize) -> bool {
    let Some(mut name) = at.checked_sub(1) else {
        return false;
    };
    if name >= 2 && tokens[name].is_word(sql, "data") && tokens[name - 1].is_word(sql, "set") {
        name -= 2;
    }
    let column = &tokens[name];
    if !column.is_name() || column.is_word(sql, "alter") || column.is_word(sql, "column") {
        return false;
    }
    let Some(mut before) = name.checked_sub(1) else {
        return false;
    };
    if tokens[before].is_word(sql, "column") {
        let Some(earlier) = before.checked_sub(1) else {
            return false;
        };
        before = earlier;
    }
    before > 0 && tokens[before].is_word(sql, "alter") && alters_table(sql, tokens)
}

/// 문장이 `ALTER [낱말…] TABLE`로 시작하는지(MariaDB `ALTER ONLINE IGNORE TABLE`).
fn alters_table(sql: &str, tokens: &[Token]) -> bool {
    tokens
        .first()
        .is_some_and(|token| token.is_word(sql, "alter"))
        && tokens
            .iter()
            .skip(1)
            .take(3)
            .take_while(|token| token.kind == TokenKind::Word)
            .any(|token| token.is_word(sql, "table"))
}

/// 관계 이름으로 읽을 수 있는 토큰. 따옴표 식별자이거나 예약어가 아닌 단어다.
pub(super) fn is_identifier(sql: &str, token: &Token, dialect: SqlDialect) -> bool {
    match token.kind {
        TokenKind::QuotedIdent => true,
        TokenKind::Word => {
            !is_quoted_keyword(&sql[token.span.clone()].to_ascii_lowercase(), dialect)
        }
        _ => false,
    }
}

pub(super) fn is_alias(sql: &str, token: &Token, dialect: SqlDialect) -> bool {
    let is_any = |words: &[&str]| words.iter().any(|word| token.is_word(sql, word));
    let not_aliases = match dialect {
        SqlDialect::SqlServer => TSQL_NOT_ALIASES,
        SqlDialect::ClickHouse => CLICKHOUSE_NOT_ALIASES,
        SqlDialect::Postgres | SqlDialect::MySql | SqlDialect::Sqlite | SqlDialect::DuckDb => &[],
    };
    is_identifier(sql, token, dialect) && !is_any(NOT_ALIASES) && !is_any(not_aliases)
}
