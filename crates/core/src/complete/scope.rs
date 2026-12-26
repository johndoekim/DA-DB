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

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use super::site::{identifier_name, is_alias, is_identifier, is_prefix};
use super::{
    Completeness, DerivedColumn, DerivedColumns, DerivedKind, RelationPlace, RelationRef,
    RelationRole, RelationSource, StarSources, same_name,
};
use crate::ident::is_quoted_keyword;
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
/// 괄호)은 보지 않는다. `LATERAL (`, T-SQL `APPLY (`와 식 안의 괄호는 본다.
fn sees_outside(sql: &str, tokens: &[Token], slots: &[Option<RelationPlace>], open: usize) -> bool {
    let Some(before) = open.checked_sub(1) else {
        return true;
    };
    let previous = &tokens[before];
    if previous.is_word(sql, "lateral") || previous.is_word(sql, "apply") {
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
    /// 커서 블록만(`*` 펼치기). 쓰는 대상(`INSERT INTO t`)은 뺀다.
    OwnBlock,
}

/// 커서에서 보이는 관계와, 커서 블록의 `FROM` 항목을 다 읽었는지.
pub(super) struct Visible {
    pub relations: Vec<RelationRef>,
    /// 문장의 CTE 이름. 정의한 순서다.
    pub ctes: Vec<Box<str>>,
    pub sources: StarSources,
}

/// 커서에서 보이는 관계. 커서 블록부터 바깥으로, 블록 안에서는 나온 순서다. `before`는 친 단어 앞의 토큰 수다.
#[expect(
    clippy::too_many_arguments,
    reason = "맥락 판정의 같은 값들을 넘긴다. 묶음 구조체를 만들면 site.rs와 두 곳에 같은 칸이 \
        생긴다"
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
) -> Visible {
    let mut finder = Finder {
        sql,
        tokens,
        slots,
        blocks,
        typed,
        cursor,
        dialect,
        ctes: Vec::new(),
        select_lists: RefCell::default(),
    };
    finder.define_ctes();
    let block = blocks.at(before);
    let (mut relations, sources): (Vec<RelationRef>, _) = match reach {
        Reach::Visible => (
            blocks
                .visible(block)
                .into_iter()
                .flat_map(|block| finder.relations_in(block).relations)
                .collect(),
            StarSources::Known,
        ),
        Reach::OwnBlock => {
            let found = finder.relations_in(block);
            let relations = found
                .relations
                .into_iter()
                .filter(|relation| relation.role == RelationRole::Source)
                .collect();
            (relations, found.sources)
        }
    };
    if dialect == SqlDialect::SqlServer {
        drop_alias_targets(&mut relations);
    }
    Visible {
        relations,
        ctes: finder.ctes.into_iter().map(|(name, _)| name).collect(),
        sources,
    }
}

/// T-SQL `UPDATE x SET … FROM t x`, `DELETE x FROM t x`의 첫 `x`는 관계가 아니라 뒤에서 붙인 별칭이다.
fn drop_alias_targets(relations: &mut Vec<RelationRef>) {
    let aliases: Vec<Box<str>> = relations
        .iter()
        .filter_map(|relation| relation.alias.clone())
        .collect();
    relations.retain(|relation| {
        relation.alias.is_some()
            || relation.schema.is_some()
            || !aliases
                .iter()
                .any(|alias| same_name(alias, &relation.name, SqlDialect::SqlServer))
    });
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
    /// 블록마다 계산한 `SELECT` 목록의 열. 중첩된 파생 테이블의 `*`가 안쪽을 거듭 다시 계산하지 않게 한다(최종 검토).
    select_lists: RefCell<HashMap<usize, DerivedColumns>>,
}

/// 블록 하나의 관계.
struct InBlock {
    relations: Vec<RelationRef>,
    sources: StarSources,
}

/// 관계 자리 하나를 읽은 것.
enum Read {
    Relation(RelationRef),
    /// 관계로 읽지 못한 `FROM` 항목(함수, 별칭 없는 서브쿼리)
    Unknown,
    /// 읽을 것이 없다(치는 중, 글 끝)
    Nothing,
}

/// `SELECT` 목록 항목 하나.
enum Item {
    Name(Box<str>),
    /// `*`나 `이름.*`
    Star(Option<Box<str>>),
}

/// 이 예약어 뒤의 이름은 별칭(식 뒤의 이름)이다. 그 밖의 예약어 뒤 이름(`a AND b`, `COLLATE "C"`)은 식의 일부다.
const ALIAS_AFTER_KEYWORDS: &[&str] = &["as", "distinct", "all", "end"];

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

    /// `block`에 든 관계 자리의 관계(나온 순서)와 `FROM` 항목을 다 읽었는지. `NATURAL`·`USING` 조인이 있으면
    /// 서버의 `*`가 같은 열을 한 번만 내므로 다 읽지 못한 것으로 본다.
    fn relations_in(&self, block: usize) -> InBlock {
        let mut found = InBlock {
            relations: Vec::new(),
            sources: StarSources::Known,
        };
        for (slot, place) in self.slots.iter().enumerate() {
            if self.blocks.after[slot] != block {
                continue;
            }
            let token = &self.tokens[slot];
            if token.is_word(self.sql, "natural") || token.is_word(self.sql, "using") {
                found.sources = StarSources::Unknown;
            }
            let Some(place) = place else {
                continue;
            };
            match self.read_slot(slot, *place) {
                Read::Relation(relation) => found.relations.push(relation),
                Read::Unknown => found.sources = StarSources::Unknown,
                Read::Nothing => {}
            }
        }
        found
    }

    /// 관계 자리 `slot` 뒤의 `[스키마 .] 이름 [AS] [별칭]`이나 파생 테이블. 조인 묶음 괄호(`FROM (a JOIN b)`)는
    /// 들어가서 읽는다.
    fn read_slot(&self, slot: usize, place: RelationPlace) -> Read {
        let (sql, tokens, dialect) = (self.sql, self.tokens, self.dialect);
        let mut at = slot + 1;
        while tokens.get(at).is_some_and(|token| is_prefix(sql, token)) {
            at += 1;
        }
        at = self.after_top(at);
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
        let Some(first) = tokens.get(at) else {
            return Read::Nothing;
        };
        if !self.usable(first) {
            return Read::Nothing;
        }
        if !is_identifier(sql, first, dialect) {
            // `FROM unnest(…)`처럼 예약어 함수이거나 읽지 못하는 항목이다.
            return if place == RelationPlace::WithAlias {
                Read::Unknown
            } else {
                Read::Nothing
            };
        }
        let mut database = None;
        let mut schema = None;
        let mut name = identifier_name(sql, first, dialect);
        at += 1;
        if tokens
            .get(at)
            .is_some_and(|token| token.kind == TokenKind::Dot)
        {
            let Some(second) = tokens
                .get(at + 1)
                .filter(|token| is_identifier(sql, token, dialect) && self.usable(token))
            else {
                return Read::Nothing;
            };
            schema = Some(name);
            name = identifier_name(sql, second, dialect);
            at += 2;
        }
        // `DB.스키마.이름`
        if dialect == SqlDialect::SqlServer
            && schema.is_some()
            && tokens
                .get(at)
                .is_some_and(|token| token.kind == TokenKind::Dot)
            && let Some(third) = tokens
                .get(at + 1)
                .filter(|token| is_identifier(sql, token, dialect) && self.usable(token))
        {
            database = schema.replace(name);
            name = identifier_name(sql, third, dialect);
            at += 2;
        }
        at = self.after_hint(at);
        // `FROM f(…)`는 함수다. `INTO t (열…)`, `TABLE t (…)`의 괄호는 열 목록이라 관계다.
        if place == RelationPlace::WithAlias
            && tokens
                .get(at)
                .is_some_and(|token| token.kind == TokenKind::LParen)
        {
            return Read::Unknown;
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
        Read::Relation(RelationRef {
            database,
            schema,
            name,
            alias,
            source,
            role: self.role_of(slot),
        })
    }

    /// `at`이 T-SQL `TOP (식)`·`TOP 수`와 뒤의 `PERCENT`면 그 뒤(`DELETE TOP (10) t`), 아니면 `at`.
    fn after_top(&self, at: usize) -> usize {
        if self.dialect != SqlDialect::SqlServer || !self.word_at(at, "top") {
            return at;
        }
        let after = self.after_parens(at + 1).unwrap_or(at + 2);
        after + usize::from(self.word_at(after, "percent"))
    }

    /// `at`이 T-SQL 잠금 힌트 `WITH (…)`면 그 뒤, 아니면 `at`. `MERGE t WITH (HOLDLOCK) AS x`는 별칭이 힌트 뒤에 온다.
    fn after_hint(&self, at: usize) -> usize {
        if self.dialect != SqlDialect::SqlServer || !self.word_at(at, "with") {
            return at;
        }
        self.after_parens(at + 1).unwrap_or(at)
    }

    /// `open`이 여는 괄호면 짝이 맞는 닫는 괄호의 뒤. 닫지 않았으면 글의 끝이다.
    fn after_parens(&self, open: usize) -> Option<usize> {
        let tokens = self.tokens.get(open..)?;
        if tokens.first()?.kind != TokenKind::LParen {
            return None;
        }
        let mut depth = 0_usize;
        let close = tokens.iter().position(|token| {
            match token.kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => depth -= 1,
                _ => {}
            }
            depth == 0
        });
        Some(close.map_or(self.tokens.len(), |close| open + close + 1))
    }

    /// 관계 자리 토큰이 쓰는 대상을 여는지. `INTO`(`INSERT INTO`, `SELECT … INTO`), T-SQL `INSERT t`와 문장 첫 낱말이
    /// 아닌 `TABLE`(`CREATE TABLE`)이다. 문장 첫 `TABLE t`(PostgreSQL)는 읽는다.
    fn role_of(&self, slot: usize) -> RelationRole {
        let target = self.word_at(slot, "into")
            || self.word_at(slot, "insert")
            || (slot > 0 && self.word_at(slot, "table"));
        if target {
            RelationRole::Target
        } else {
            RelationRole::Source
        }
    }

    /// `open` 괄호로 연 파생 테이블 `(…) [AS] 별칭 [(열…)]`. 커서가 그 안이면 아직 만드는 중이라 읽을 것이 없다
    /// (`LATERAL (SELECT |`). 별칭이 없으면 읽지 못한 항목이다.
    fn derived_at(&self, open: usize) -> Read {
        let Some(&body) = self.blocks.opened.get(&open) else {
            return Read::Unknown;
        };
        let close = self.blocks.closing.get(&open).copied();
        let inside = self.tokens[open].span.start < self.cursor
            && close.is_none_or(|close| self.cursor <= self.tokens[close].span.start);
        let Some(close) = close.filter(|_| !inside) else {
            return Read::Nothing;
        };
        let mut at = close + 1;
        if self.word_at(at, "as") {
            at += 1;
        }
        let Some(alias) = self
            .tokens
            .get(at)
            .filter(|token| is_alias(self.sql, token, self.dialect) && self.usable(token))
        else {
            return Read::Unknown;
        };
        let name = identifier_name(self.sql, alias, self.dialect);
        let mut columns = match self.column_list(at + 1) {
            Some((names, _)) => DerivedColumns {
                kind: DerivedKind::Subquery,
                columns: names.into_iter().map(DerivedColumn::Name).collect(),
                completeness: Completeness::Complete,
            },
            None => self.select_list(body),
        };
        columns.kind = DerivedKind::Subquery;
        Read::Relation(RelationRef {
            database: None,
            schema: None,
            name,
            alias: None,
            source: RelationSource::Derived(columns),
            role: RelationRole::Source,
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
            (Some(names), _) => DerivedColumns {
                kind: DerivedKind::Cte,
                columns: names.into_iter().map(DerivedColumn::Name).collect(),
                completeness: Completeness::Complete,
            },
            (None, Some(&body)) => self.select_list(body),
            (None, None) => DerivedColumns {
                kind: DerivedKind::Cte,
                columns: Vec::new(),
                completeness: Completeness::Partial,
            },
        };
        columns.kind = DerivedKind::Cte;
        self.ctes.push((name, columns));
        let close = self.blocks.closing.get(&at).copied()?;
        (self.tokens.get(close + 1)?.kind == TokenKind::Comma).then_some(close + 2)
    }

    /// `block`의 첫 `SELECT` 목록이 내는 열. 블록마다 한 번만 계산한다.
    fn select_list(&self, block: usize) -> DerivedColumns {
        if let Some(found) = self.select_lists.borrow().get(&block) {
            return found.clone();
        }
        let found = self.compute_select_list(block);
        self.select_lists.borrow_mut().insert(block, found.clone());
        found
    }

    fn compute_select_list(&self, block: usize) -> DerivedColumns {
        let mut columns = DerivedColumns {
            kind: DerivedKind::Subquery,
            columns: Vec::new(),
            completeness: Completeness::Complete,
        };
        let Some(select) = (0..self.tokens.len())
            .find(|at| self.blocks.after[*at] == block && self.word_at(*at, "select"))
        else {
            // `VALUES`처럼 열 이름을 모르는 본문이다.
            columns.completeness = Completeness::Partial;
            return columns;
        };
        // 블록의 관계는 `*` 항목이 있을 때 한 번만 모은다.
        let mut in_block: Option<InBlock> = None;
        for item in self.select_items(select) {
            match self.item(&self.tokens[item]) {
                Some(Item::Name(name)) => columns.columns.push(DerivedColumn::Name(name)),
                Some(Item::Star(qualifier)) => {
                    let found = in_block.get_or_insert_with(|| self.relations_in(block));
                    if found.sources == StarSources::Unknown && qualifier.is_none() {
                        columns.completeness = Completeness::Partial;
                    }
                    let mut matched = false;
                    for relation in &found.relations {
                        let name = relation.alias.as_deref().unwrap_or(&relation.name);
                        if qualifier
                            .as_deref()
                            .is_some_and(|qualifier| !same_name(qualifier, name, self.dialect))
                        {
                            continue;
                        }
                        matched = true;
                        match &relation.source {
                            RelationSource::Derived(inner) => {
                                columns.columns.extend(inner.columns.iter().cloned());
                                if inner.completeness == Completeness::Partial {
                                    columns.completeness = Completeness::Partial;
                                }
                            }
                            RelationSource::Catalog => {
                                columns.columns.push(DerivedColumn::AllOf(relation.clone()));
                            }
                        }
                    }
                    if !matched {
                        columns.completeness = Completeness::Partial;
                    }
                }
                None => columns.completeness = Completeness::Partial,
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

    /// 목록 항목이 내는 열. `AS 별칭`, 별칭(식 뒤의 이름), 열 참조의 마지막 이름 순서로 본다. 연산자나 예약어 뒤의
    /// 이름(`a + b`, `a AND b`, `COLLATE "C"`)과 별칭 없는 식은 이름을 모른다.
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
                TokenKind::Word => {
                    let word = sql[previous.span.clone()].to_ascii_lowercase();
                    !is_quoted_keyword(&word, dialect) || ALIAS_AFTER_KEYWORDS.contains(&&*word)
                }
                _ => true,
            },
            [] => false,
        };
        named.then(|| Item::Name(identifier_name(sql, last, dialect)))
    }
}
