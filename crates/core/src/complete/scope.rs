//! 쿼리 블록과 커서에서 보이는 관계(#65 25-14).
//!
//! 괄호로 쿼리 블록을 나눈다. `SELECT`·`WITH`·`VALUES`·`INSERT`·`UPDATE`·`DELETE`로 시작하는 괄호가 블록이다. 그 밖의
//! 괄호(함수 인자, 조인 묶음, 열 목록)는 감싼 블록에 든다. `UNION`·`INTERSECT`·`EXCEPT`는 같은 깊이에서 새 블록을
//! 연다.
//!
//! 커서에서는 커서 블록의 관계와, 그 블록이 바깥을 보면 바깥 블록의 관계가 보인다. 식 안의 서브쿼리(`IN (…)`,
//! `EXISTS (…)`)와 `LATERAL (…)`은 바깥을 보고, CTE 본문과 파생 테이블(`FROM (…) 별칭`)은 보지 않는다(서버와 같다).
//!
//! CTE와 파생 테이블은 그 `SELECT` 목록이 내는 열 이름을 가진 관계다([`DerivedColumns`]).

use std::collections::HashMap;
use std::ops::Range;

use super::site::{identifier_name, is_alias, is_identifier, is_prefix};
use super::{DerivedColumns, RelationPlace, RelationRef, RelationSource, same_name};
use crate::sql_check::SqlDialect;
use crate::sql_check::lexer::{Token, TokenKind};

/// 이 낱말로 시작하는 괄호는 쿼리 블록이다.
const QUERY_STARTS: &[&str] = &["select", "with", "values", "insert", "update", "delete"];

/// 같은 깊이에서 새 쿼리 블록을 여는 낱말.
const SET_OPERATORS: &[&str] = &["union", "intersect", "except"];

/// `SELECT` 목록을 끝내는 낱말.
const SELECT_LIST_ENDS: &[&str] = &[
    "from",
    "into",
    "where",
    "group",
    "having",
    "order",
    "limit",
    "offset",
    "union",
    "intersect",
    "except",
    "window",
    "fetch",
    "for",
];

#[derive(Debug, Clone, Copy)]
struct Block {
    parent: Option<usize>,
    /// 바깥(부모) 블록의 관계를 본다.
    inherits: bool,
}

/// 문장의 쿼리 블록. 블록 0은 문장이다.
pub(super) struct Blocks {
    list: Vec<Block>,
    /// 토큰마다, 그 토큰 바로 뒤의 블록.
    after: Vec<usize>,
    /// 쿼리 블록을 연 괄호 토큰 → 그 블록(`UNION`이 있으면 첫 가지).
    opened: HashMap<usize, usize>,
    /// 여는 괄호 토큰 → 짝 닫는 괄호 토큰. 닫히지 않은 괄호는 없다.
    closing: HashMap<usize, usize>,
}

/// 괄호 깊이 하나.
struct Frame {
    /// 지금 블록
    block: usize,
    /// 여는 괄호 토큰. 문장은 없다.
    open: Option<usize>,
    /// 괄호를 감싼 블록
    enclosing: usize,
    /// 이 괄호가 블록이면 바깥을 보는지
    inherits: bool,
    /// 쿼리 블록이다(문장이거나 쿼리로 시작한 괄호)
    query: bool,
}

/// 문장 토큰을 쿼리 블록으로 나눈다. `slots`는 토큰마다의 관계 자리다(파생 테이블 괄호를 가린다).
pub(super) fn blocks(sql: &str, tokens: &[Token], slots: &[Option<RelationPlace>]) -> Blocks {
    let mut blocks = vec![Block {
        parent: None,
        inherits: false,
    }];
    let mut after = Vec::with_capacity(tokens.len());
    let mut opened = HashMap::new();
    let mut closing = HashMap::new();
    let mut frames = vec![Frame {
        block: 0,
        open: None,
        enclosing: 0,
        inherits: false,
        query: true,
    }];
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::LParen => {
                let enclosing = frames.last().map_or(0, |frame| frame.block);
                frames.push(Frame {
                    block: enclosing,
                    open: Some(index),
                    enclosing,
                    inherits: sees_outside(sql, tokens, slots, index),
                    query: false,
                });
            }
            TokenKind::RParen => {
                if frames.len() > 1
                    && let Some(frame) = frames.pop()
                    && let Some(open) = frame.open
                {
                    closing.insert(open, index);
                }
            }
            TokenKind::Word => {
                if let Some(frame) = frames.last_mut() {
                    let first = frame.open.is_some_and(|open| open + 1 == index);
                    if first && QUERY_STARTS.iter().any(|word| token.is_word(sql, word)) {
                        let id = blocks.len();
                        blocks.push(Block {
                            parent: Some(frame.enclosing),
                            inherits: frame.inherits,
                        });
                        frame.block = id;
                        frame.query = true;
                        if let Some(open) = frame.open {
                            opened.insert(open, id);
                        }
                    } else if frame.query
                        && SET_OPERATORS.iter().any(|word| token.is_word(sql, word))
                    {
                        let sibling = blocks[frame.block];
                        frame.block = blocks.len();
                        blocks.push(sibling);
                    }
                }
            }
            _ => {}
        }
        after.push(frames.last().map_or(0, |frame| frame.block));
    }
    Blocks {
        list: blocks,
        after,
        opened,
        closing,
    }
}

/// `open` 괄호가 블록이면 바깥 관계를 보는지. CTE 본문(`AS (`, `AS MATERIALIZED (`)과 파생 테이블(관계 자리 바로 뒤의
/// 괄호)은 보지 않는다. `LATERAL (`과 식 안의 괄호는 본다.
fn sees_outside(sql: &str, tokens: &[Token], slots: &[Option<RelationPlace>], open: usize) -> bool {
    let Some(before) = open.checked_sub(1) else {
        return true;
    };
    let previous = &tokens[before];
    if previous.is_word(sql, "lateral") {
        return true;
    }
    !(previous.is_word(sql, "as")
        || previous.is_word(sql, "materialized")
        || slots[before] == Some(RelationPlace::WithAlias))
}

impl Blocks {
    /// 문장 앞 `before`개 토큰 뒤의 블록.
    fn at(&self, before: usize) -> usize {
        before.checked_sub(1).map_or(0, |last| self.after[last])
    }

    /// `block`에서 보이는 블록. 가까운 것부터다.
    fn visible(&self, block: usize) -> Vec<usize> {
        let mut chain = vec![block];
        let mut current = block;
        while self.list[current].inherits
            && let Some(parent) = self.list[current].parent
        {
            chain.push(parent);
            current = parent;
        }
        chain
    }
}

/// 관계를 모을 블록.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reach {
    /// 커서 블록과 그 블록이 보는 바깥 블록
    Visible,
    /// 커서 블록만(`*` 펼치기)
    OwnBlock,
}

/// 커서에서 보이는 관계. 커서 블록부터 바깥으로, 블록 안에서는 나온 순서다. `before`는 친 단어 앞의 토큰 수다.
#[expect(
    clippy::too_many_arguments,
    reason = "맥락 판정의 같은 값들을 넘긴다. 묶음 구조체를 만들면 site.rs와 두 곳에 같은 칸이 생긴다"
)]
pub(super) fn visible_relations(
    sql: &str,
    tokens: &[Token],
    slots: &[Option<RelationPlace>],
    blocks: &Blocks,
    before: usize,
    typed: &Range<usize>,
    cursor: usize,
    dialect: SqlDialect,
    reach: Reach,
) -> Vec<RelationRef> {
    let mut finder = Finder {
        sql,
        tokens,
        slots,
        blocks,
        typed,
        cursor,
        dialect,
        ctes: Vec::new(),
    };
    finder.define_ctes();
    let block = blocks.at(before);
    let chosen = match reach {
        Reach::Visible => blocks.visible(block),
        Reach::OwnBlock => vec![block],
    };
    chosen
        .into_iter()
        .flat_map(|block| finder.relations_in(block))
        .collect()
}

/// 관계를 찾는 데 쓰는 값.
struct Finder<'a> {
    sql: &'a str,
    tokens: &'a [Token],
    slots: &'a [Option<RelationPlace>],
    blocks: &'a Blocks,
    typed: &'a Range<usize>,
    cursor: usize,
    dialect: SqlDialect,
    /// 문장의 CTE. 정의한 순서다.
    ctes: Vec<(Box<str>, DerivedColumns)>,
}

/// `SELECT` 목록 항목 하나.
enum Item {
    Name(Box<str>),
    /// `*`나 `이름.*`
    Star(Option<Box<str>>),
}

impl Finder<'_> {
    /// 친 단어와 겹치지 않는 토큰.
    fn usable(&self, token: &Token) -> bool {
        !(token.span.start < self.typed.end && self.typed.start < token.span.end)
    }

    fn word_at(&self, at: usize, word: &str) -> bool {
        self.tokens
            .get(at)
            .is_some_and(|token| token.is_word(self.sql, word))
    }

    /// `block`에 든 관계 자리의 관계. 나온 순서다.
    fn relations_in(&self, block: usize) -> Vec<RelationRef> {
        self.slots
            .iter()
            .enumerate()
            .filter(|(slot, _)| self.blocks.after[*slot] == block)
            .filter_map(|(slot, place)| place.and_then(|place| self.relation_at(slot, place)))
            .collect()
    }

    /// 관계 자리 `slot` 뒤의 `[스키마 .] 이름 [AS] [별칭]`이나 파생 테이블. 조인 묶음 괄호(`FROM (a JOIN b)`)는
    /// 들어가서 읽는다.
    fn relation_at(&self, slot: usize, place: RelationPlace) -> Option<RelationRef> {
        let (sql, tokens, dialect) = (self.sql, self.tokens, self.dialect);
        let mut at = slot + 1;
        while tokens.get(at).is_some_and(|token| is_prefix(sql, token)) {
            at += 1;
        }
        while place == RelationPlace::WithAlias
            && tokens
                .get(at)
                .is_some_and(|token| token.kind == TokenKind::LParen)
        {
            if self.blocks.opened.contains_key(&at) {
                return self.derived_at(at);
            }
            at += 1;
        }
        let first = tokens
            .get(at)
            .filter(|token| is_identifier(sql, token, dialect) && self.usable(token))?;
        let mut schema = None;
        let mut name = identifier_name(sql, first, dialect);
        at += 1;
        if tokens
            .get(at)
            .is_some_and(|token| token.kind == TokenKind::Dot)
        {
            let second = tokens
                .get(at + 1)
                .filter(|token| is_identifier(sql, token, dialect) && self.usable(token))?;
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
            return None;
        }
        if self.word_at(at, "as") {
            at += 1;
        }
        let alias = tokens
            .get(at)
            .filter(|token| is_alias(sql, token, dialect) && self.usable(token))
            .map(|token| identifier_name(sql, token, dialect));
        let source = match schema {
            None => self.cte(&name).map_or(RelationSource::Catalog, |columns| {
                RelationSource::Derived(columns.clone())
            }),
            Some(_) => RelationSource::Catalog,
        };
        Some(RelationRef {
            schema,
            name,
            alias,
            source,
        })
    }

    /// `open` 괄호로 연 파생 테이블 `(…) [AS] 별칭 [(열…)]`. 커서가 그 안이면 아직 만드는 중이라 없다
    /// (`LATERAL (SELECT |`). 별칭이 없으면 없다.
    fn derived_at(&self, open: usize) -> Option<RelationRef> {
        let body = *self.blocks.opened.get(&open)?;
        let close = self.blocks.closing.get(&open).copied();
        let inside = self.tokens[open].span.start < self.cursor
            && close.is_none_or(|close| self.cursor <= self.tokens[close].span.start);
        if inside {
            return None;
        }
        let mut at = close? + 1;
        if self.word_at(at, "as") {
            at += 1;
        }
        let alias = self
            .tokens
            .get(at)
            .filter(|token| is_alias(self.sql, token, self.dialect) && self.usable(token))?;
        let name = identifier_name(self.sql, alias, self.dialect);
        let columns = match self.column_list(at + 1) {
            Some((columns, _)) => DerivedColumns {
                cte: false,
                columns,
                stars: Vec::new(),
            },
            None => self.select_list(body),
        };
        Some(RelationRef {
            schema: None,
            name,
            alias: None,
            source: RelationSource::Derived(columns),
        })
    }

    /// `at`의 열 목록 `(a, b)`과 닫는 괄호 다음 자리. 괄호가 아니면 없다.
    fn column_list(&self, at: usize) -> Option<(Vec<Box<str>>, usize)> {
        let tokens = self.tokens;
        if tokens.get(at)?.kind != TokenKind::LParen {
            return None;
        }
        let close = self.blocks.closing.get(&at).copied()?;
        let columns = tokens[at + 1..close]
            .iter()
            .filter(|token| is_identifier(self.sql, token, self.dialect))
            .map(|token| identifier_name(self.sql, token, self.dialect))
            .collect();
        Some((columns, close + 1))
    }

    /// 이름이 `name`인 CTE의 열. 나중에 정의한 것이 먼저다.
    fn cte(&self, name: &str) -> Option<&DerivedColumns> {
        self.ctes
            .iter()
            .rev()
            .find(|(cte, _)| same_name(name, cte, self.dialect))
            .map(|(_, columns)| columns)
    }

    /// 문장의 `WITH [RECURSIVE] 이름 [(열…)] AS [[NOT] MATERIALIZED] (…) [, …]`를 정의한 순서대로 모은다. 앞 CTE를
    /// 쓰는 뒤 CTE(`SELECT * FROM 앞`)는 앞 CTE의 열로 펼친다.
    fn define_ctes(&mut self) {
        for with in 0..self.tokens.len() {
            if !self.word_at(with, "with") {
                continue;
            }
            let mut at = with + 1;
            if self.word_at(at, "recursive") {
                at += 1;
            }
            while let Some(next) = self.define_cte(at) {
                at = next;
            }
        }
    }

    /// `at`에서 CTE 하나를 정의하고, 뒤에 쉼표로 다음 CTE가 이어지면 그 자리를 돌려준다.
    fn define_cte(&mut self, mut at: usize) -> Option<usize> {
        let (sql, dialect) = (self.sql, self.dialect);
        let name = self
            .tokens
            .get(at)
            .filter(|token| is_identifier(sql, token, dialect))
            .map(|token| identifier_name(sql, token, dialect))?;
        at += 1;
        let explicit = self.column_list(at).map(|(columns, next)| {
            at = next;
            columns
        });
        if !self.word_at(at, "as") {
            return None;
        }
        at += 1;
        if self.word_at(at, "not") {
            at += 1;
        }
        if self.word_at(at, "materialized") {
            at += 1;
        }
        if self.tokens.get(at)?.kind != TokenKind::LParen {
            return None;
        }
        let mut columns = match (explicit, self.blocks.opened.get(&at)) {
            (Some(columns), _) => DerivedColumns {
                cte: true,
                columns,
                stars: Vec::new(),
            },
            (None, Some(&body)) => self.select_list(body),
            (None, None) => DerivedColumns {
                cte: true,
                columns: Vec::new(),
                stars: Vec::new(),
            },
        };
        columns.cte = true;
        self.ctes.push((name, columns));
        let close = self.blocks.closing.get(&at).copied()?;
        (self.tokens.get(close + 1)?.kind == TokenKind::Comma).then_some(close + 2)
    }

    /// `block`의 첫 `SELECT` 목록이 내는 열.
    fn select_list(&self, block: usize) -> DerivedColumns {
        let mut columns = DerivedColumns {
            cte: false,
            columns: Vec::new(),
            stars: Vec::new(),
        };
        let Some(select) = (0..self.tokens.len())
            .find(|at| self.blocks.after[*at] == block && self.word_at(*at, "select"))
        else {
            return columns;
        };
        for item in self.select_items(select) {
            match self.item(&self.tokens[item]) {
                Some(Item::Name(name)) => columns.columns.push(name),
                Some(Item::Star(qualifier)) => {
                    for relation in self.relations_in(block) {
                        let matches = qualifier.as_deref().is_none_or(|qualifier| {
                            let name = relation.alias.as_deref().unwrap_or(&relation.name);
                            same_name(qualifier, name, self.dialect)
                        });
                        if !matches {
                            continue;
                        }
                        match relation.source {
                            RelationSource::Derived(inner) => {
                                columns.columns.extend(inner.columns);
                                columns.stars.extend(inner.stars);
                            }
                            RelationSource::Catalog => columns.stars.push(relation),
                        }
                    }
                }
                None => {}
            }
        }
        columns
    }

    /// `select` 토큰 뒤의 목록 항목들(토큰 범위). 같은 깊이의 쉼표로 나누고 `FROM` 등이나 블록을 닫는 괄호에서 끝난다.
    fn select_items(&self, select: usize) -> Vec<Range<usize>> {
        let mut items = Vec::new();
        let mut start = select + 1;
        let mut depth = 0_usize;
        let mut at = start;
        while let Some(token) = self.tokens.get(at) {
            match token.kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen if depth == 0 => break,
                TokenKind::RParen => depth -= 1,
                TokenKind::Comma if depth == 0 => {
                    items.push(start..at);
                    start = at + 1;
                }
                TokenKind::Word
                    if depth == 0
                        && SELECT_LIST_ENDS
                            .iter()
                            .any(|word| token.is_word(self.sql, word)) =>
                {
                    break;
                }
                _ => {}
            }
            at += 1;
        }
        items.push(start..at);
        items
    }

    /// 목록 항목이 내는 열. `AS 별칭`, 별칭(식 뒤의 이름), 열 참조의 마지막 이름 순서로 본다. 연산자 뒤의 이름
    /// (`a + b`)과 별칭 없는 식은 이름을 모른다.
    fn item(&self, item: &[Token]) -> Option<Item> {
        let (sql, dialect) = (self.sql, self.dialect);
        let last = item.last()?;
        if last.kind == TokenKind::Other && &sql[last.span.clone()] == "*" {
            let qualifier = match item {
                [.., name, dot, _] if dot.kind == TokenKind::Dot && name.is_name() => {
                    Some(identifier_name(sql, name, dialect))
                }
                _ => None,
            };
            return Some(Item::Star(qualifier));
        }
        if !is_identifier(sql, last, dialect) {
            return None;
        }
        let named = match item {
            [_] => true,
            [.., previous, _] => match previous.kind {
                TokenKind::Other => {
                    sql[previous.span.clone()].starts_with(|c: char| c.is_ascii_digit())
                }
                _ => true,
            },
            [] => false,
        };
        named.then(|| Item::Name(identifier_name(sql, last, dialect)))
    }
}
