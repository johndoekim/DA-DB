//! 커서 자리의 맥락 판정([`completion_site`](super::completion_site)).
//!
//! 문법을 다 알지 못하는 근사다. 위험 SQL 판별과 같은 토크나이저를 써서 문자열·주석 안의 글자는 보지 않고,
//! 관계가 오는 자리는 바로 앞 키워드와 절로 가린다. 서브쿼리·CTE의 범위는 가리지 않는다.

use std::ops::Range;

use super::{CompletionSite, Place, RelationPlace, RelationRef};
use crate::ident::is_quoted_keyword;
use crate::sql_check::SqlDialect;
use crate::sql_check::lexer::{Lexed, Token, TokenKind, lex};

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

/// 이 단어 뒤의 `UPDATE`는 문장이 아니다(`FOR UPDATE`, `FOR NO KEY UPDATE`, `DO UPDATE`, `ON UPDATE`).
const NOT_UPDATE_STATEMENT_AFTER: &[&str] = &["for", "key", "do", "on"];

/// 이 절의 `AS` 뒤는 열 별칭 자리다.
const COLUMN_ALIAS_CLAUSES: &[&str] = &["select", "returning"];

pub(super) fn completion_site(sql: &str, cursor: usize, dialect: SqlDialect) -> CompletionSite {
    let nothing = CompletionSite {
        typed: cursor..cursor,
        place: Place::Nothing,
        relations: Vec::new(),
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
        || inside_quoted_token(sql, &tokens, cursor)
    {
        return nothing;
    }
    let typed = typed_word(sql, cursor);
    if sql[typed.clone()].starts_with(|c: char| c.is_ascii_digit()) {
        return nothing;
    }

    // 커서 앞의 마지막 `;` 뒤부터 커서 뒤의 첫 `;` 앞까지가 커서의 문장이다.
    let start = tokens
        .iter()
        .rposition(|token| token.kind == TokenKind::Semicolon && token.span.end <= cursor)
        .map_or(0, |at| at + 1);
    let end = tokens[start..]
        .iter()
        .position(|token| token.kind == TokenKind::Semicolon)
        .map_or(tokens.len(), |at| start + at);
    let statement = &tokens[start..end];

    let slots = relation_slots(sql, statement, dialect);
    let before = statement
        .iter()
        .take_while(|token| token.span.end <= typed.start)
        .count();
    let place = place_at(sql, statement, &slots, before, dialect);
    let relations = collect_relations(sql, statement, &slots.relation, &typed, dialect);
    CompletionSite {
        typed,
        place,
        relations,
    }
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
fn inside_quoted_token(sql: &str, tokens: &[Token], cursor: usize) -> bool {
    tokens.iter().any(|token| {
        let closed = match &token.kind {
            TokenKind::Str { body } => body.end < token.span.end,
            TokenKind::QuotedIdent => quoted_ident_closed(&sql[token.span.clone()]),
            _ => return false,
        };
        token.span.start < cursor
            && (cursor < token.span.end || (cursor == token.span.end && !closed))
    })
}

/// 따옴표 식별자(`"…"`, `` `…` ``, SQLite `[…]`)가 닫는 따옴표로 끝나는지. 안의 겹친 따옴표는 따옴표 하나다(`[…]`에는
/// 이스케이프가 없다).
fn quoted_ident_closed(text: &str) -> bool {
    let bytes = text.as_bytes();
    let Some(&quote) = bytes.first() else {
        return false;
    };
    if quote == b'[' {
        return bytes.ends_with(b"]");
    }
    let mut at = 1;
    while at < bytes.len() {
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

/// 커서 바로 앞의 단어 글자 범위. 단어 글자는 토크나이저와 같다(ASCII 영숫자, `_`, `$`, 비ASCII).
fn typed_word(sql: &str, cursor: usize) -> Range<usize> {
    let start = sql[..cursor]
        .bytes()
        .rposition(|byte| {
            !(byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80)
        })
        .map_or(0, |at| at + 1);
    start..cursor
}

/// 토큰마다의 자리. [`relation_slots`]가 만든다.
struct Slots {
    /// 토큰 바로 뒤에 관계 이름이 올 수 있으면 그 자리의 종류.
    relation: Vec<Option<RelationPlace>>,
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

/// 토큰마다, 그 바로 뒤에 관계 이름이 올 수 있으면 그 자리의 종류와 열 별칭 자리. 괄호 깊이마다 지금 절과 쿼리가
/// 나왔는지를 들고 앞에서부터 본다.
///
/// - `FROM`은 같은 깊이에 쿼리가 있을 때만 관계 자리다. `IS [NOT] DISTINCT FROM`은 아니다.
/// - `UPDATE`는 `FOR`·`KEY`·`DO`·`ON` 뒤가 아닐 때만 관계 자리다.
/// - 관계 자리가 아닌 `FROM`·`UPDATE`와 `DISTINCT ON`의 `ON`은 절을 바꾸지 않는다(#65 25-2).
/// - MySQL 방언은 `STRAIGHT_JOIN` 뒤(별칭을 붙인다)와 문장을 시작하는 `DESCRIBE`·`DESC` 뒤(붙이지 않는다)도 관계
///   자리다. 문장 중간의 `DESC`는 정렬 방향이다.
fn relation_slots(sql: &str, tokens: &[Token], dialect: SqlDialect) -> Slots {
    let mysql = dialect == SqlDialect::MySql;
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
                let describes = mysql
                    && index == 0
                    && (token.is_word(sql, "describe") || token.is_word(sql, "desc"));
                let place = if from {
                    (frame.query && !after("distinct")).then_some(RelationPlace::WithAlias)
                } else if token.is_word(sql, "join")
                    || (mysql && token.is_word(sql, "straight_join"))
                {
                    Some(RelationPlace::WithAlias)
                } else if update {
                    (!NOT_UPDATE_STATEMENT_AFTER.iter().any(|word| after(word)))
                        .then_some(RelationPlace::Plain)
                } else if describes || token.is_word(sql, "into") || token.is_word(sql, "table") {
                    Some(RelationPlace::Plain)
                } else {
                    None
                };
                let keeps_clause = ((from || update) && place.is_none())
                    || (token.is_word(sql, "on") && after("distinct"));
                if !keeps_clause
                    && let Some(clause) = CLAUSE_WORDS.iter().find(|word| token.is_word(sql, word))
                {
                    frame.clause = Some(clause);
                }
                if token.is_word(sql, "select")
                    || token.is_word(sql, "delete")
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
    slots[at]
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

fn is_prefix(sql: &str, token: &Token) -> bool {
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

/// 관계 자리 뒤의 `[스키마 .] 이름 [AS] [별칭]`을 나온 순서대로 모은다. 친 단어와 겹치는 토큰은 모으지 않는다.
fn collect_relations(
    sql: &str,
    tokens: &[Token],
    slots: &[Option<RelationPlace>],
    typed: &Range<usize>,
    dialect: SqlDialect,
) -> Vec<RelationRef> {
    let usable = |token: &Token| !overlaps(&token.span, typed);
    let mut found = Vec::new();
    for (slot, place) in slots
        .iter()
        .enumerate()
        .filter_map(|(slot, place)| place.map(|place| (slot, place)))
    {
        let mut at = slot + 1;
        while tokens.get(at).is_some_and(|token| is_prefix(sql, token)) {
            at += 1;
        }
        let Some(first) = tokens
            .get(at)
            .filter(|token| is_identifier(sql, token, dialect) && usable(token))
        else {
            continue;
        };
        let mut schema = None;
        let mut name = identifier_name(sql, first, dialect);
        at += 1;
        if tokens
            .get(at)
            .is_some_and(|token| token.kind == TokenKind::Dot)
        {
            let Some(second) = tokens
                .get(at + 1)
                .filter(|token| is_identifier(sql, token, dialect) && usable(token))
            else {
                continue;
            };
            schema = Some(name);
            name = identifier_name(sql, second, dialect);
            at += 2;
        }
        // `FROM f(…)`는 함수다. `INTO t (열…)`, `TABLE t (…)`의 괄호는 열 목록이라 관계다.
        if place == RelationPlace::WithAlias
            && tokens
                .get(at)
                .is_some_and(|token| token.kind == TokenKind::LParen)
        {
            continue;
        }
        if tokens.get(at).is_some_and(|token| token.is_word(sql, "as")) {
            at += 1;
        }
        let alias = tokens
            .get(at)
            .filter(|token| is_alias(sql, token, dialect) && usable(token))
            .map(|token| identifier_name(sql, token, dialect));
        found.push(RelationRef {
            schema,
            name,
            alias,
        });
    }
    found
}

fn overlaps(span: &Range<usize>, typed: &Range<usize>) -> bool {
    span.start < typed.end && typed.start < span.end
}

/// 관계 이름으로 읽을 수 있는 토큰. 따옴표 식별자이거나 예약어가 아닌 단어다.
fn is_identifier(sql: &str, token: &Token, dialect: SqlDialect) -> bool {
    match token.kind {
        TokenKind::QuotedIdent => true,
        TokenKind::Word => {
            !is_quoted_keyword(&sql[token.span.clone()].to_ascii_lowercase(), dialect)
        }
        _ => false,
    }
}

fn is_alias(sql: &str, token: &Token, dialect: SqlDialect) -> bool {
    is_identifier(sql, token, dialect) && !NOT_ALIASES.iter().any(|word| token.is_word(sql, word))
}

/// 서버가 읽는 이름. 따옴표 식별자는 따옴표를 벗기고 겹친 따옴표를 하나로 쓴다. 따옴표 없는 단어는
/// PostgreSQL 방언은 ASCII 소문자로 바꾸고, MySQL·SQLite 방언은 그대로 둔다(접지 않는 DB다. 비교는 `same_name`).
fn identifier_name(sql: &str, token: &Token, dialect: SqlDialect) -> Box<str> {
    let text = &sql[token.span.clone()];
    if token.kind == TokenKind::QuotedIdent {
        if let Some(inner) = text.strip_prefix('[') {
            return inner.strip_suffix(']').unwrap_or(inner).into();
        }
        let quote = &text[..1];
        let inner = &text[1..];
        let inner = if quoted_ident_closed(text) {
            inner.strip_suffix(quote).unwrap_or(inner)
        } else {
            inner
        };
        inner.replace(&quote.repeat(2), quote).into()
    } else {
        match dialect {
            SqlDialect::Postgres => text.to_ascii_lowercase().into(),
            SqlDialect::MySql | SqlDialect::Sqlite => text.into(),
        }
    }
}
