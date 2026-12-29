//! 문장 하나를 절, 목록, 조건, 괄호로 나눠 문서 조각([`Doc`])으로 만든다.
//!
//! 낱말의 차례는 바꾸지 않고 사이의 공백과 줄바꿈 자리만 정한다. 절을 잘못 알아봐도 모양만 어색해지고 뜻은 같다.

use std::borrow::Cow;
use std::ops::Range;

use super::atoms::{Atom, Gap, Kind};
use super::print::{Doc, Words, broken, group, indent};
use crate::complete::KeywordCase;
use crate::ident::is_quoted_keyword;
use crate::sql_check::SqlDialect;

/// 붙여 쓴 `(` 앞을 띄우는 키워드. 같은 이름의 함수가 없는 것만 둔다. `MySQL`은 함수 이름과 `(` 사이를 띄우면 오류로 읽는다.
const SPACED_BEFORE_PAREN: [&str; 17] = [
    "ALL", "AND", "AS", "BY", "ELSE", "EXISTS", "FROM", "HAVING", "IN", "JOIN", "NOT", "ON", "OR",
    "THEN", "USING", "WHEN", "WHERE",
];

/// 조인 앞에 붙는 단어.
const JOIN_WORDS: [&str; 11] = [
    "NATURAL", "LEFT", "RIGHT", "FULL", "INNER", "CROSS", "OUTER", "LOOP", "HASH", "MERGE",
    "REMOTE",
];

/// `ClickHouse`에서 `JOIN` 앞에 더 올 수 있는 단어.
const CLICKHOUSE_JOIN_WORDS: [&str; 8] = [
    "ALL", "ANTI", "ANY", "ARRAY", "ASOF", "GLOBAL", "PASTE", "SEMI",
];

/// 예약어가 아닌데 정해진 자리에서는 키워드인 단어. 그 자리에서만 대소문자를 맞춘다.
const PLACED_WORDS: [&str; 27] = [
    "CONFLICT",
    "CURRENT",
    "DO",
    "DUPLICATE",
    "FETCH",
    "FIRST",
    "FOLLOWING",
    "GROUPS",
    "INSERT",
    "KEY",
    "LAST",
    "LOCKED",
    "MATCHED",
    "MODE",
    "NEXT",
    "NOTHING",
    "NOWAIT",
    "ONLY",
    "PARTITION",
    "PRECEDING",
    "RANGE",
    "ROW",
    "ROWS",
    "SHARE",
    "SKIP",
    "TIES",
    "UNBOUNDED",
];

/// `CREATE … TABLE` 사이에 올 수 있는 단어. 다른 단어가 오면 다른 객체다.
const TABLE_WORDS: [&str; 9] = [
    "OR",
    "REPLACE",
    "TEMP",
    "TEMPORARY",
    "GLOBAL",
    "LOCAL",
    "UNLOGGED",
    "FOREIGN",
    "EXTERNAL",
];

/// `CREATE` 뒤에서 `VIEW`보다 먼저 나오면 뷰가 아닌 객체.
const OTHER_OBJECTS: [&str; 14] = [
    "DATABASE",
    "EVENT",
    "FUNCTION",
    "INDEX",
    "PROC",
    "PROCEDURE",
    "ROLE",
    "RULE",
    "SCHEMA",
    "SEQUENCE",
    "STATISTICS",
    "TABLE",
    "TRIGGER",
    "TYPE",
];

/// 배치와, 낱말마다 맞출 대소문자(`case`, 키워드가 아니면 `None`). 정리하는 문장이 아니면 `None`이다. `dialects`는 이 글이
/// 쓰일 수 있는 방언들이고, 그 모두의 예약어이거나 자리로 보아 분명해야 키워드다.
pub(super) fn layout(
    sql: &str,
    atoms: &[Atom],
    dialect: SqlDialect,
    dialects: &[SqlDialect],
    case: Option<KeywordCase>,
) -> Option<(Vec<Doc>, Vec<Option<KeywordCase>>)> {
    let mut layout = Layout {
        sql,
        atoms,
        dialect,
        placed: vec![false; atoms.len()],
    };
    let docs = layout.statement()?;
    let cases = (0..atoms.len())
        .map(|index| case.filter(|_| layout.is_keyword(index, dialects)))
        .collect();
    Some((docs, cases))
}

/// 출력기에 줄 낱말의 글.
pub(super) struct Texts<'a> {
    pub sql: &'a str,
    pub atoms: &'a [Atom],
    pub cases: Vec<Option<KeywordCase>>,
}

impl Words for Texts<'_> {
    fn count(&self) -> usize {
        self.atoms.len()
    }

    fn text(&self, index: usize) -> Cow<'_, str> {
        let text = &self.sql[self.atoms[index].span.clone()];
        match self.cases[index] {
            None => Cow::Borrowed(text),
            Some(KeywordCase::Upper) => Cow::Owned(text.to_ascii_uppercase()),
            Some(KeywordCase::Lower) => Cow::Owned(text.to_ascii_lowercase()),
        }
    }
}

/// 절의 내용을 놓는 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// 쉼표로 나눈 목록. 넘치면 항목마다 줄을 바꾼다.
    List,
    /// 목록이되 항목이 하나면 절 머리에 붙인다(`FROM`, `UPDATE`).
    Tables,
    /// `AND`·`OR`로 나눈 조건.
    Conditions,
    /// `테이블 ON 조건`.
    Join,
    /// `이름 AS (…)`의 목록.
    Ctes,
    /// `WHEN … THEN` 뒤에 할 일.
    Action,
    Inline,
}

/// 지금 절의 종류. 다음 단어가 새 절인지 가리는 데 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tag {
    Start,
    Prefix,
    With,
    Select,
    /// `INSERT INTO …`, `UPDATE …`, `DELETE FROM …`처럼 대상을 적는 절.
    Target,
    Output,
    Values,
    Set,
    Limit,
    Offset,
    Rest,
}

/// 문장의 동사.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verb {
    Query,
    Insert,
    Update,
    Delete,
    Merge,
}

/// 절의 단어를 찾는 자리.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Statement,
    /// `OVER (…)` 안.
    Window,
}

#[derive(Debug)]
struct Clause {
    /// 절 바로 앞에 혼자 있는 줄의 주석.
    lead: Range<usize>,
    head: Range<usize>,
    body: Range<usize>,
    shape: Shape,
}

/// 절을 찾아 가는 상태.
struct Walk {
    verb: Verb,
    tag: Tag,
}

/// 새 절.
struct Head {
    end: usize,
    shape: Shape,
    tag: Tag,
}

struct Layout<'a> {
    sql: &'a str,
    atoms: &'a [Atom],
    dialect: SqlDialect,
    /// 자리로 보아 키워드인 단어: [`PLACED_WORDS`], 절의 첫 단어, 짝이 있는 `CASE … END`.
    placed: Vec<bool>,
}

impl Layout<'_> {
    fn text(&self, index: usize) -> &str {
        &self.sql[self.atoms[index].span.clone()]
    }

    /// `index`가 키워드 자리의 `word`인지.
    fn is(&self, index: usize, word: &str) -> bool {
        self.atoms.get(index).is_some_and(|atom| atom.key)
            && self.text(index).eq_ignore_ascii_case(word)
    }

    fn is_any(&self, index: usize, words: &[&str]) -> bool {
        self.atoms.get(index).is_some_and(|atom| atom.key)
            && words
                .iter()
                .any(|word| self.text(index).eq_ignore_ascii_case(word))
    }

    fn is_open(&self, index: usize) -> bool {
        self.atoms
            .get(index)
            .is_some_and(|atom| atom.kind == Kind::Open)
    }

    fn is_keyword(&self, index: usize, dialects: &[SqlDialect]) -> bool {
        if self.placed[index] || !self.atoms[index].key {
            return self.placed[index];
        }
        let word = self.text(index).to_ascii_lowercase();
        dialects
            .iter()
            .all(|dialect| is_quoted_keyword(&word, *dialect))
    }

    /// 같은 깊이의 다음 낱말. 괄호와 `CASE … END`는 하나로 센다.
    fn next(&self, index: usize) -> usize {
        self.atoms[index].mate.unwrap_or(index) + 1
    }

    /// `range`에서 같은 깊이의 낱말들.
    fn elements(&self, range: Range<usize>) -> impl Iterator<Item = usize> {
        let inside = move |index: &usize| *index < range.end;
        std::iter::successors(Some(range.start).filter(inside), move |index| {
            Some(self.next(*index)).filter(inside)
        })
    }

    /// `index`부터 `words`가 이어지는 끝.
    fn skip(&self, mut index: usize, words: &[&str]) -> usize {
        while self.is_any(index, words) {
            index += 1;
        }
        index
    }

    /// `range`가 쿼리나 `FILTER (WHERE …)`의 절로 시작하는지. 앞의 괄호와 주석은 지나간다.
    fn starts_query(&self, range: Range<usize>) -> bool {
        range
            .clone()
            .find(|index| !self.is_open(*index) && !self.atoms[*index].is_comment())
            .is_some_and(|first| {
                self.is_any(first, &["SELECT", "WITH", "VALUES", "WHERE"])
                    || (first == range.start
                        && self.is_any(first, &["INSERT", "UPDATE", "DELETE", "MERGE"])
                        && !self.is_open(first + 1))
            })
    }

    fn statement(&mut self) -> Option<Vec<Doc>> {
        let all = 0..self.atoms.len();
        if self.is_any(0, &["CREATE", "ALTER"]) {
            return self.definition();
        }
        let first = [
            "SELECT", "WITH", "VALUES", "INSERT", "REPLACE", "UPDATE", "DELETE", "MERGE", "EXPLAIN",
        ];
        let known = self.is_any(0, &first)
            || (self.is_open(0) && self.starts_query(all.clone()))
            || (matches!(self.dialect, SqlDialect::ClickHouse | SqlDialect::DuckDb)
                && self.is(0, "FROM"));
        (known && !self.carries_data()).then(|| self.block(all, Scope::Statement))
    }

    /// `ClickHouse`의 `INSERT INTO t FORMAT CSV`처럼 뒤에 SQL이 아닌 자료가 붙은 문장인지. 자료에서는 줄바꿈도 값이다.
    fn carries_data(&self) -> bool {
        self.dialect == SqlDialect::ClickHouse
            && self.is(0, "INSERT")
            && self.elements(0..self.atoms.len()).any(|index| {
                self.is(index, "FORMAT")
                    && self
                        .atoms
                        .get(index + 2)
                        .is_some_and(|after| after.kind != Kind::Semicolon)
            })
    }

    /// `CREATE TABLE`과 `CREATE VIEW … AS`.
    fn definition(&mut self) -> Option<Vec<Doc>> {
        let end = self.atoms.len();
        let named = self.skip(1, &TABLE_WORDS);
        let table = self.is(0, "CREATE") && self.is(named, "TABLE");
        if !table {
            let kinds = OTHER_OBJECTS;
            self.elements(0..end)
                .find(|index| self.is(*index, "VIEW") || self.is_any(*index, &kinds))
                .filter(|index| self.is(*index, "VIEW"))?;
        }
        let query = self
            .elements(0..end)
            .find(|index| self.is(*index, "AS") && self.starts_query(index + 1..end))
            .map(|index| index + 1);
        let columns = self
            .elements(0..query.unwrap_or(end))
            .find(|index| table && self.is_open(*index));
        let mut docs = match (columns, query) {
            (Some(open), _) => {
                let close = self.next(open);
                let mut docs = self.flow(0..open);
                docs.push(Doc::Space);
                docs.push(self.paren(open, Fold::Always));
                docs.extend(self.flow_after(close..query.unwrap_or(end)));
                docs
            }
            (None, Some(query)) => self.flow(0..query),
            (None, None) => return None,
        };
        if let Some(query) = query {
            docs.push(Doc::Line);
            docs.extend(self.block(query..end, Scope::Statement));
        }
        Some(docs)
    }

    /// 절마다 줄을 나눈다.
    fn block(&mut self, range: Range<usize>, scope: Scope) -> Vec<Doc> {
        let mut docs = Vec::new();
        for clause in self.clauses(range, scope) {
            if !docs.is_empty() {
                docs.push(Doc::Line);
            }
            self.clause(&clause, &mut docs);
        }
        docs
    }

    fn clauses(&mut self, range: Range<usize>, scope: Scope) -> Vec<Clause> {
        let mut clauses = vec![Clause {
            lead: range.start..range.start,
            head: range.start..range.start,
            body: range.clone(),
            shape: Shape::Inline,
        }];
        let mut walk = Walk {
            verb: Verb::Query,
            tag: Tag::Start,
        };
        let mut index = range.start;
        while index < range.end {
            let head = match scope {
                Scope::Statement => self.head(index, &range, &mut walk),
                Scope::Window => self.window_head(index, &range),
            };
            let Some(head) = head else {
                index = self.next(index);
                continue;
            };
            self.placed[index] = true;
            let previous = clauses.last_mut().expect("첫 절을 넣고 시작한다");
            let lead = (previous.body.start..index)
                .rev()
                .take_while(|at| self.atoms[*at].is_comment())
                .filter(|at| self.atoms[*at].gap == Gap::Newline)
                .last()
                .unwrap_or(index);
            previous.body.end = lead;
            if previous.head.is_empty() && previous.body.is_empty() {
                clauses.pop();
            }
            let end = head.end.min(range.end);
            clauses.push(Clause {
                lead: lead..index,
                head: index..end,
                body: end..range.end,
                shape: head.shape,
            });
            walk.tag = head.tag;
            index = end;
        }
        clauses
    }

    /// `index`에서 새 절이 시작하면 그 머리. 문장의 동사가 바뀌면 `walk`에 적는다.
    fn head(&mut self, index: usize, range: &Range<usize>, walk: &mut Walk) -> Option<Head> {
        if !self.atoms[index].key {
            return None;
        }
        let before = index.checked_sub(1).filter(|before| *before >= range.start);
        let after = |words: &[&str]| before.is_some_and(|before| self.is_any(before, words));
        let at = |end, shape, tag| Some(Head { end, shape, tag });
        let next = index + 1;
        let clickhouse = self.dialect == SqlDialect::ClickHouse;
        let word = self.text(index).to_ascii_uppercase();
        match word.as_str() {
            "EXPLAIN" if index == range.start => at(next, Shape::Inline, Tag::Prefix),
            "WITH" if index == range.start || self.names_cte(next) => {
                at(self.skip(next, &["RECURSIVE"]), Shape::Ctes, Tag::With)
            }
            "SELECT" => at(self.select_head(next), Shape::List, Tag::Select),
            // `ORDER BY a WITH FILL FROM 1 TO 9`의 `FROM`은 절이 아니다.
            "FROM" if after(&["FILL"]) && index >= 2 && self.is(index - 2, "WITH") => None,
            "FROM" if !after(&["DISTINCT"]) => at(next, Shape::Tables, Tag::Rest),
            "WHERE" | "HAVING" => at(next, Shape::Conditions, Tag::Rest),
            "PREWHERE" if clickhouse => at(next, Shape::Conditions, Tag::Rest),
            "QUALIFY" if clickhouse || self.dialect == SqlDialect::DuckDb => {
                at(next, Shape::Conditions, Tag::Rest)
            }
            "SETTINGS" if clickhouse && self.is_symbol(next + 1, "=") => {
                at(next, Shape::List, Tag::Rest)
            }
            "FORMAT" if clickhouse && self.names_format(next, range.end) => {
                at(next, Shape::Inline, Tag::Rest)
            }
            "GROUP" | "ORDER" if self.is(next, "BY") => {
                self.placed[next] = true;
                at(next + 1, Shape::List, Tag::Rest)
            }
            "UNION" | "INTERSECT" | "EXCEPT" => at(
                self.skip(next, &["ALL", "DISTINCT"]),
                Shape::Inline,
                Tag::Rest,
            ),
            "LIMIT" if self.dialect != SqlDialect::SqlServer => {
                let offset = self
                    .elements(next..range.end)
                    .find(|at| self.is(*at, "OFFSET") && self.takes_count(at + 1));
                if let Some(offset) = offset {
                    self.placed[offset] = true;
                }
                at(next, Shape::Inline, Tag::Limit)
            }
            "OFFSET" if walk.tag != Tag::Limit && self.takes_count(next) => {
                self.placed[index] = true;
                self.place(next..range.end);
                at(next, Shape::Inline, Tag::Offset)
            }
            "FETCH" if walk.tag != Tag::Offset && self.is_any(next, &["FIRST", "NEXT"]) => {
                self.place(index..range.end);
                at(next, Shape::Inline, Tag::Offset)
            }
            "FOR"
                if self.is_any(
                    next,
                    &["UPDATE", "SHARE", "NO", "KEY", "JSON", "XML", "BROWSE"],
                ) =>
            {
                self.place(next..range.end);
                at(
                    self.skip(next, &["NO", "KEY", "UPDATE", "SHARE"]),
                    Shape::Inline,
                    Tag::Rest,
                )
            }
            "LOCK" if self.is(next, "IN") => {
                self.place(next..range.end);
                at(next, Shape::Inline, Tag::Rest)
            }
            "WINDOW" if self.is(next + 1, "AS") => at(next, Shape::List, Tag::Rest),
            "OPTION" if self.is_open(next) && self.dialect == SqlDialect::SqlServer => {
                at(next, Shape::Inline, Tag::Rest)
            }
            "RETURNING" => at(next, Shape::List, Tag::Rest),
            "OUTPUT" if self.dialect == SqlDialect::SqlServer && walk.verb != Verb::Query => {
                at(next, Shape::List, Tag::Output)
            }
            "INTO" if walk.tag == Tag::Select => at(next, Shape::Inline, Tag::Rest),
            _ => self
                .join_head(index, walk)
                .or_else(|| self.change_head(&word, index, range, walk)),
        }
    }

    /// `INSERT`·`UPDATE`·`DELETE`·`MERGE`의 절.
    fn change_head(
        &mut self,
        word: &str,
        index: usize,
        range: &Range<usize>,
        walk: &mut Walk,
    ) -> Option<Head> {
        let next = index + 1;
        let first = index == range.start;
        let after = |words: &[&str]| !first && self.is_any(index - 1, words);
        let calls = self.is_open(next);
        let (verb, end, shape) = match word {
            "INSERT" | "REPLACE"
                if !calls && !after(&["THEN", "OR"]) && (first || word == "INSERT") =>
            {
                let into = (next..range.end.min(next + 4)).find(|at| self.is(*at, "INTO"));
                (
                    Verb::Insert,
                    into.map_or(next, |into| into + 1),
                    Shape::Inline,
                )
            }
            "UPDATE" if !calls && !after(&["DO", "FOR", "KEY", "ON", "THEN"]) => {
                (Verb::Update, next, Shape::Tables)
            }
            "DELETE" if !after(&["ON", "THEN"]) => {
                (Verb::Delete, self.skip(next, &["FROM"]), Shape::Tables)
            }
            "MERGE" if first || walk.tag == Tag::With => {
                (Verb::Merge, self.skip(next, &["INTO"]), Shape::Inline)
            }
            _ => return self.part_head(word, index, range, walk),
        };
        walk.verb = verb;
        Some(Head {
            end,
            shape,
            tag: Tag::Target,
        })
    }

    /// 동사를 따르는 절(`VALUES`, `SET`, `ON CONFLICT`, `USING`, `WHEN`).
    fn part_head(
        &mut self,
        word: &str,
        index: usize,
        range: &Range<usize>,
        walk: &Walk,
    ) -> Option<Head> {
        let next = index + 1;
        let first = index == range.start;
        let waits = matches!(walk.tag, Tag::Target | Tag::Output);
        let (end, shape, tag) = match (word, walk.verb) {
            // `DEFAULT VALUES`는 한 낱말처럼 붙여 둔다.
            ("VALUES", Verb::Insert) if waits && self.is(index - 1, "DEFAULT") => return None,
            ("VALUES", verb) if first || (verb == Verb::Insert && waits) => {
                (next, Shape::Tables, Tag::Values)
            }
            ("SET", Verb::Update) if walk.tag != Tag::Set => (next, Shape::List, Tag::Set),
            ("SET", Verb::Insert) if walk.tag == Tag::Target => (next, Shape::List, Tag::Set),
            ("ON", Verb::Insert) if self.is_any(next, &["CONFLICT", "DUPLICATE"]) => {
                self.place(next..range.end);
                let sets = |at: &usize| {
                    (self.is(*at, "SET") && self.is(at - 1, "UPDATE"))
                        || (self.is(*at, "UPDATE") && self.is(at - 1, "KEY"))
                };
                match self.elements(next..range.end).find(sets) {
                    Some(at) => (at + 1, Shape::List, Tag::Set),
                    None => (next, Shape::Inline, Tag::Rest),
                }
            }
            ("USING", Verb::Merge) if walk.tag == Tag::Target => (next, Shape::Join, Tag::Rest),
            ("USING", Verb::Delete) if walk.tag == Tag::Target => (next, Shape::Tables, Tag::Rest),
            ("WHEN", Verb::Merge) => {
                self.place(next..range.end);
                let then = self
                    .elements(next..range.end)
                    .find(|at| self.is(*at, "THEN"))?;
                (then + 1, Shape::Action, Tag::Rest)
            }
            _ => return None,
        };
        Some(Head { end, shape, tag })
    }

    /// `[LEFT …] JOIN`, `CROSS APPLY`, `STRAIGHT_JOIN`. `LEFT(…)` 같은 함수는 뒤에 `JOIN`이 없다.
    fn join_head(&self, index: usize, walk: &Walk) -> Option<Head> {
        if walk.tag == Tag::Select {
            return None;
        }
        let mut join = self.skip(index, &JOIN_WORDS);
        if self.dialect == SqlDialect::ClickHouse {
            let words = [&JOIN_WORDS[..], &CLICKHOUSE_JOIN_WORDS].concat();
            join = self.skip(index, &words);
        }
        self.is_any(join, &["JOIN", "APPLY", "STRAIGHT_JOIN"])
            .then_some(Head {
                end: join + 1,
                shape: Shape::Join,
                tag: Tag::Rest,
            })
            .filter(|_| join - index <= 4)
    }

    /// `OVER (…)` 안의 절.
    fn window_head(&mut self, index: usize, range: &Range<usize>) -> Option<Head> {
        let next = index + 1;
        let by = self.is_any(index, &["PARTITION", "ORDER"]) && self.is(next, "BY");
        let frame = self.is_any(index, &["ROWS", "RANGE", "GROUPS"])
            && self.is_any(next, &["BETWEEN", "UNBOUNDED", "CURRENT"])
            || self.is(index, "ROWS") && self.takes_count(next);
        if by {
            self.placed[index..=next].fill(true);
        } else if frame {
            self.place(index..range.end);
        }
        (by || frame).then_some(Head {
            end: if by { next + 1 } else { next },
            shape: if by { Shape::List } else { Shape::Inline },
            tag: Tag::Rest,
        })
    }

    /// `SELECT` 뒤에서 목록 앞까지: `DISTINCT [ON (…)]`, `TOP (…) [PERCENT] [WITH TIES]`, `SQL_NO_CACHE` 따위.
    fn select_head(&mut self, index: usize) -> usize {
        let words = [
            "ALL",
            "DISTINCT",
            "DISTINCTROW",
            "STRAIGHT_JOIN",
            "HIGH_PRIORITY",
        ];
        let mut end = self.skip(index, &words);
        while self.atoms.get(end).is_some_and(|atom| atom.key)
            && self.text(end).to_ascii_uppercase().starts_with("SQL_")
            && self.dialect == SqlDialect::MySql
        {
            end += 1;
        }
        if end > index && self.is(end, "ON") && self.is_open(end + 1) {
            end = self.next(end + 1);
        }
        if self.dialect == SqlDialect::SqlServer && self.is(end, "TOP") && self.takes_count(end + 1)
        {
            end = self.skip(self.next(end + 1), &["PERCENT"]);
            if self.is(end, "WITH") && self.is(end + 1, "TIES") {
                self.placed[end + 1] = true;
                end += 2;
            }
        }
        end
    }

    fn is_symbol(&self, index: usize, symbol: &str) -> bool {
        self.atoms
            .get(index)
            .is_some_and(|atom| atom.kind == Kind::Symbol)
            && self.text(index) == symbol
    }

    /// `FORMAT` 뒤가 형식 이름 하나이고 그 뒤에 `SETTINGS`나 문장 끝만 오는지. 함수(`format(…)`)와 열 이름을 가린다.
    fn names_format(&self, index: usize, end: usize) -> bool {
        self.atoms
            .get(index)
            .is_some_and(|atom| atom.kind == Kind::Word)
            && (index + 1 >= end
                || self.atoms[index + 1].kind == Kind::Semicolon
                || self.is(index + 1, "SETTINGS"))
    }

    /// `index`가 행 수의 시작(숫자, 매개변수, 변수, 괄호)인지. 열 이름으로 쓴 `offset`을 가린다.
    fn takes_count(&self, index: usize) -> bool {
        self.atoms.get(index).is_some_and(|atom| match atom.kind {
            Kind::Open | Kind::Other => true,
            Kind::Symbol => matches!(self.text(index), "?" | ":" | "@"),
            Kind::Word => self.text(index).starts_with('@'),
            _ => false,
        })
    }

    /// `[RECURSIVE] 이름 [(열)] AS [NOT] [MATERIALIZED] (`인지.
    fn names_cte(&self, index: usize) -> bool {
        let name = self.skip(index, &["RECURSIVE"]);
        let named = matches!(
            self.atoms.get(name).map(|atom| atom.kind),
            Some(Kind::Word | Kind::Quoted)
        );
        let after = if self.is_open(name + 1) {
            self.next(name + 1)
        } else {
            name + 1
        };
        named
            && self.is(after, "AS")
            && self.is_open(self.skip(after + 1, &["NOT", "MATERIALIZED"]))
    }

    /// `range`에서 같은 깊이의 [`PLACED_WORDS`]를 키워드로 적는다.
    fn place(&mut self, range: Range<usize>) {
        let found: Vec<usize> = self
            .elements(range)
            .take_while(|index| self.atoms[*index].kind != Kind::Semicolon)
            .filter(|index| self.is_any(*index, &PLACED_WORDS))
            .collect();
        for index in found {
            self.placed[index] = true;
        }
    }

    fn clause(&mut self, clause: &Clause, docs: &mut Vec<Doc>) {
        if !clause.lead.is_empty() {
            docs.extend(self.flow(clause.lead.clone()));
            docs.push(Doc::Hard);
        }
        if clause.head.is_empty() {
            docs.extend(self.flow(clause.body.clone()));
            return;
        }
        let mut head = self.flow(clause.head.clone());
        let tail = self.tail(&clause.body);
        let mut body = clause.body.start..tail;
        body.start = self.attach_comments(&body, &mut head);
        if !body.is_empty() {
            self.clause_body(clause.shape, body, &mut head);
        }
        docs.append(&mut head);
        docs.extend(self.flow_after(tail..clause.body.end));
    }

    fn clause_body(&mut self, shape: Shape, body: Range<usize>, docs: &mut Vec<Doc>) {
        match shape {
            Shape::Inline => {
                docs.push(Doc::Space);
                docs.extend(self.flow(body));
            }
            Shape::Conditions => {
                docs.push(Doc::Space);
                docs.push(indent(self.conditions(body)));
            }
            Shape::Ctes => {
                docs.push(Doc::Space);
                docs.extend(self.list(body, || Doc::Hard));
            }
            Shape::Join => {
                let on = self
                    .elements(body.clone())
                    .find(|index| self.is(*index, "ON"));
                docs.push(Doc::Space);
                docs.extend(self.flow(body.start..on.unwrap_or(body.end)));
                if let Some(on) = on {
                    docs.extend([Doc::Space, Doc::Atom(on), Doc::Space]);
                    docs.push(group(vec![indent(self.conditions(on + 1..body.end))]));
                }
            }
            Shape::List | Shape::Tables | Shape::Action => {
                let single = !self.has_comma(body.clone());
                if single && (shape == Shape::Tables || self.is_open(body.start)) {
                    docs.push(Doc::Space);
                    docs.extend(self.flow(body));
                    return;
                }
                let mut inner = vec![Doc::Line];
                inner.extend(self.list(body, || Doc::Line));
                let mut whole = std::mem::take(docs);
                whole.push(indent(inner));
                docs.push(group(whole));
            }
        }
    }

    /// 끝에 붙은 주석들의 시작. 마지막 줄 끝에 단 주석 때문에 절의 목록이 풀리지 않게 따로 놓는다.
    fn tail(&self, body: &Range<usize>) -> usize {
        body.clone()
            .rev()
            .take_while(|index| self.atoms[*index].is_comment())
            .last()
            .unwrap_or(body.end)
    }

    /// `range` 앞의, 앞 낱말과 같은 줄에 있는 주석을 그 낱말에 붙인다. 남은 범위의 시작을 돌려준다. 블록 주석은 줄이 그
    /// 뒤에서 끝날 때만이다(`a, /* 다음 */ b`의 주석은 `b`의 것이다).
    fn attach_comments(&self, range: &Range<usize>, docs: &mut Vec<Doc>) -> usize {
        let mut index = range.start;
        while index < range.end {
            let atom = &self.atoms[index];
            let ends_line = atom.kind == Kind::LineComment
                || (atom.kind == Kind::BlockComment
                    && self
                        .atoms
                        .get(index + 1)
                        .is_some_and(|after| after.gap == Gap::Newline));
            if !ends_line || atom.gap == Gap::Newline {
                break;
            }
            docs.extend([Doc::Space, Doc::Atom(index)]);
            if atom.kind == Kind::LineComment {
                docs.push(Doc::Hard);
            }
            index += 1;
        }
        index
    }

    fn has_comma(&self, range: Range<usize>) -> bool {
        self.elements(range)
            .any(|index| self.atoms[index].kind == Kind::Comma)
    }

    /// 쉼표로 나눈 항목들. 쉼표 뒤마다 `separator`를 놓는다.
    fn list(&mut self, range: Range<usize>, separator: fn() -> Doc) -> Vec<Doc> {
        let commas: Vec<usize> = self
            .elements(range.clone())
            .filter(|index| self.atoms[*index].kind == Kind::Comma)
            .collect();
        let mut docs = Vec::new();
        let mut start = range.start;
        for comma in commas {
            docs.extend(self.flow(start..comma));
            docs.push(Doc::Atom(comma));
            start = self.attach_comments(&(comma + 1..range.end), &mut docs);
            // `a -- 첫째⏎, b`. 줄 주석 뒤의 쉼표는 다음 줄 맨 앞에 오므로 항목을 바로 잇는다.
            let leading = comma > range.start && self.atoms[comma - 1].kind == Kind::LineComment;
            docs.push(if leading { Doc::Space } else { separator() });
        }
        docs.extend(self.flow(start..range.end));
        docs
    }

    /// `AND`·`OR` 앞마다 줄바꿈 자리를 둔다. `BETWEEN a AND b`의 `AND`는 아니다.
    fn conditions(&mut self, range: Range<usize>) -> Vec<Doc> {
        let mut between = false;
        let mut cuts = Vec::new();
        for index in self.elements(range.clone()) {
            if self.is(index, "BETWEEN") {
                between = true;
            } else if self.is(index, "AND") && between {
                between = false;
            } else if index > range.start && self.is_any(index, &["AND", "OR"]) {
                cuts.push(index);
            }
        }
        cuts.push(range.end);
        let mut docs = Vec::new();
        let mut start = range.start;
        for cut in cuts {
            if start > range.start {
                docs.push(Doc::Line);
            }
            docs.extend(self.flow(start..cut));
            start = cut;
        }
        docs
    }

    /// 낱말들을 쓴 대로 잇는다. 괄호와 `CASE`는 묶음으로 만든다.
    fn flow(&mut self, range: Range<usize>) -> Vec<Doc> {
        let mut docs = Vec::new();
        let mut index = range.start;
        while index < range.end {
            let own_line = self.atoms[index].is_comment() && self.atoms[index].gap == Gap::Newline;
            if index > range.start || own_line {
                docs.extend(self.gap(index));
            }
            docs.push(self.element(index));
            if self.atoms[index].kind == Kind::LineComment {
                docs.push(Doc::Hard);
            }
            index = self.next(index);
        }
        docs
    }

    /// 앞 낱말과의 사이까지 넣은 [`Self::flow`].
    fn flow_after(&mut self, range: Range<usize>) -> Vec<Doc> {
        if range.is_empty() {
            return Vec::new();
        }
        let mut docs: Vec<Doc> = self.gap(range.start).into_iter().collect();
        docs.extend(self.flow(range));
        docs
    }

    /// `index`와 앞 낱말 사이.
    fn gap(&self, index: usize) -> Option<Doc> {
        let atom = &self.atoms[index];
        let before = &self.atoms[index.checked_sub(1)?];
        let comment = atom.is_comment() || before.is_comment();
        match (before.kind, atom.kind) {
            (_, Kind::Comma | Kind::Semicolon) => None,
            (Kind::Comma, _) if !comment => Some(Doc::Space),
            // PostgreSQL은 줄바꿈을 사이에 둔 두 문자열만 잇는다.
            (Kind::Str, Kind::Str) if atom.gap == Gap::Newline => Some(Doc::Hard),
            _ => match atom.gap {
                Gap::Newline if comment => Some(Doc::Hard),
                Gap::Newline => Some(Doc::Wrap),
                Gap::Space => Some(Doc::Space),
                Gap::None => (atom.kind == Kind::Open
                    && self.is_any(index - 1, &SPACED_BEFORE_PAREN))
                .then_some(Doc::Space),
            },
        }
    }

    fn element(&mut self, index: usize) -> Doc {
        let atom = &self.atoms[index];
        match (atom.kind, atom.mate) {
            (Kind::Open, Some(_)) => self.paren(index, Fold::Fits),
            (Kind::Word, Some(end)) => self.case(index, end),
            _ => {
                if self.is_any(index, &["FIRST", "LAST"]) && self.is_nulls(index) {
                    self.placed[index] = true;
                }
                Doc::Atom(index)
            }
        }
    }

    /// `NULLS FIRST`의 앞 단어인지. 맞으면 두 단어 모두 키워드다.
    fn is_nulls(&mut self, index: usize) -> bool {
        let nulls = index > 0 && self.is(index - 1, "NULLS");
        if nulls {
            self.placed[index - 1] = true;
        }
        nulls
    }

    fn paren(&mut self, open: usize, fold: Fold) -> Doc {
        let close = self.next(open) - 1;
        let mut docs = vec![Doc::Atom(open)];
        let start = self.attach_comments(&(open + 1..close), &mut docs);
        let inside = start..close;
        // 비었거나 하나뿐인 괄호는 풀어도 짧아지지 않는다.
        let single = inside.is_empty() || self.next(start) >= close;
        if single && fold == Fold::Fits {
            docs.extend(self.flow(inside));
            docs.push(Doc::Atom(close));
            return group(docs);
        }
        let first = self
            .elements(inside.clone())
            .find(|index| !self.atoms[*index].is_comment());
        let window = first.is_some_and(|first| {
            self.is_any(first, &["PARTITION", "ORDER"]) && self.is(first + 1, "BY")
        });
        let mut inner = vec![Doc::Soft];
        inner.extend(if fold == Fold::Always {
            self.list(inside, || Doc::Line)
        } else if window {
            self.block(inside, Scope::Window)
        } else if self.starts_query(inside.clone()) {
            self.block(inside, Scope::Statement)
        } else if self.is_literals(inside.clone()) {
            self.list(inside, || Doc::Wrap)
        } else if self.has_comma(inside.clone()) {
            self.list(inside, || Doc::Line)
        } else {
            self.conditions(inside)
        });
        docs.extend([indent(inner), Doc::Soft, Doc::Atom(close)]);
        match fold {
            Fold::Always => broken(docs),
            Fold::Fits => group(docs),
        }
    }

    /// 숫자와 문자열만 든 목록인지. 긴 `IN` 목록은 줄을 채운다.
    fn is_literals(&self, range: Range<usize>) -> bool {
        self.has_comma(range.clone())
            && range.into_iter().all(|index| match self.atoms[index].kind {
                Kind::Str | Kind::Other | Kind::Comma => true,
                Kind::Symbol => matches!(self.text(index), "-" | "+"),
                Kind::Word => self.is(index, "NULL"),
                _ => false,
            })
    }

    fn case(&mut self, start: usize, end: usize) -> Doc {
        self.placed[start] = true;
        self.placed[end] = true;
        let mut cuts: Vec<usize> = self
            .elements(start + 1..end)
            .filter(|index| self.is_any(*index, &["WHEN", "ELSE"]))
            .collect();
        cuts.push(end);
        let mut docs = vec![Doc::Atom(start)];
        if cuts[0] > start + 1 {
            docs.push(Doc::Space);
            docs.extend(self.flow(start + 1..cuts[0]));
        }
        let mut parts = Vec::new();
        for pair in cuts.windows(2) {
            parts.push(Doc::Line);
            parts.extend(self.flow(pair[0]..pair[1]));
        }
        docs.extend([indent(parts), Doc::Line, Doc::Atom(end)]);
        group(docs)
    }
}

/// 괄호를 푸는 때.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fold {
    /// 넘칠 때만.
    Fits,
    /// 늘. `CREATE TABLE`의 열 목록이다.
    Always,
}
