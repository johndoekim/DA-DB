//! 커서가 닿은 이름이 가리키는 것(#167).
//!
//! 자동완성과 같은 토크나이저, 문장 나누기, 관계 자리, 별칭·CTE 규칙을 쓴다. 문법을 다 알지 못하는 근사다. 이름이 정말
//! 있는지는 화면이 스키마 트리에서 찾는다.

use std::ops::Range;

use super::scope::{Reach, blocks, visible_relations};
use super::site::{cursor_statement, identifier_name, is_identifier, is_prefix, relation_slots};
use super::{DerivedKind, RelationPlace, RelationRef, RelationSource, same_name};
use crate::sql_check::SqlDialect;
use crate::sql_check::lexer::{Token, TokenKind, tokenize};

/// 커서가 닿은 이름.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameSite {
    /// 점으로 이은 이름 전체(`public.orders`, `o.id`)의 바이트 범위
    pub span: Range<usize>,
    /// 이름이 가리키는 것
    pub target: NameTarget,
}

/// 이름이 가리키는 것. 별칭은 그 관계로, `관계.열`은 그 관계로 바꾼다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameTarget {
    /// 트리에서 찾을 객체
    Object(ObjectName),
    /// 문장 안에서 만든 관계(CTE, 파생 테이블). 트리에 없다.
    Derived {
        /// CTE 이름이나 파생 테이블의 별칭
        name: Box<str>,
        /// CTE인지 파생 테이블인지
        kind: DerivedKind,
    },
}

/// 트리에서 찾을 객체의 이름. 서버가 읽는 이름이라 트리 이름과는 [`same_name`]으로 비교한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectName {
    /// 쓴 데이터베이스(`DB.스키마.이름`). 지금 연결의 데이터베이스가 아닐 수 있다.
    pub database: Option<Box<str>>,
    /// 쓴 스키마. 없으면 서버가 `search_path`로 찾는다.
    pub schema: Option<Box<str>>,
    /// 이름
    pub name: Box<str>,
    /// 먼저 찾을 종류
    pub expected: ExpectedObject,
}

/// 먼저 찾을 종류. 문법을 다 알지 못해 정하는 순서일 뿐이라, 없으면 다른 종류도 찾는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpectedObject {
    /// 테이블, 뷰 등
    Relation,
    /// 함수, 프로시저. 이름 뒤에 `(`가 온다.
    Routine,
}

/// `cursor`(바이트)가 닿은 이름. 이름의 처음과 끝에 놓인 커서도 닿은 것이다. 문자열, 주석, 예약어, 변수, 매개변수
/// 위이거나 이름이 없으면 `None`이다.
#[must_use]
pub fn name_at(sql: &str, cursor: usize, dialect: SqlDialect) -> Option<NameSite> {
    let tokens = tokenize(sql, dialect);
    let statement = cursor_statement(sql, &tokens, dialect, cursor);
    let touched = statement.iter().position(|token| {
        token.is_name() && token.span.start <= cursor && cursor <= token.span.end
    })?;
    let chain = Chain::around(sql, statement, touched, dialect);
    let first = &statement[chain.first];
    if !is_identifier(sql, first, dialect) || sql[first.span.clone()].starts_with('@') {
        return None;
    }
    let span = first.span.start..statement[chain.last].span.end;

    let slots = relation_slots(sql, statement, dialect).relation;
    let visible = visible_relations(
        sql,
        statement,
        &slots,
        &blocks(sql, statement, &slots),
        chain.first,
        &(span.end..span.end),
        span.start,
        dialect,
        Reach::Visible,
    );
    let context = Context {
        sql,
        tokens: statement,
        slots: &slots,
        relations: &visible.relations,
        ctes: &visible.ctes,
        dialect,
    };
    Some(NameSite {
        span,
        target: context.target(&chain)?,
    })
}

/// 점으로 이은 이름. T-SQL `DB..이름`처럼 비운 스키마는 빈 글이다.
struct Chain {
    first: usize,
    last: usize,
    parts: Vec<Box<str>>,
}

impl Chain {
    fn around(sql: &str, tokens: &[Token], touched: usize, dialect: SqlDialect) -> Self {
        let is = |at: Option<usize>, kind: &TokenKind| {
            at.and_then(|at| tokens.get(at))
                .is_some_and(|token| token.kind == *kind)
        };
        let named = |at: Option<usize>| at.filter(|at| tokens.get(*at).is_some_and(Token::is_name));
        let name = |at: usize| identifier_name(sql, &tokens[at], dialect);
        let may_skip_schema = dialect == SqlDialect::SqlServer;

        let (mut first, mut last) = (touched, touched);
        let mut before = Vec::new();
        while is(first.checked_sub(1), &TokenKind::Dot) {
            if let Some(at) = named(first.checked_sub(2)) {
                before.push(name(at));
                first = at;
            } else if may_skip_schema
                && is(first.checked_sub(2), &TokenKind::Dot)
                && let Some(at) = named(first.checked_sub(3))
            {
                before.extend([Box::default(), name(at)]);
                first = at;
            } else {
                break;
            }
        }
        let mut parts: Vec<Box<str>> = before.into_iter().rev().collect();
        parts.push(name(touched));
        while is(Some(last + 1), &TokenKind::Dot) {
            if let Some(at) = named(Some(last + 2)) {
                parts.push(name(at));
                last = at;
            } else if may_skip_schema
                && is(Some(last + 2), &TokenKind::Dot)
                && let Some(at) = named(Some(last + 3))
            {
                parts.extend([Box::default(), name(at)]);
                last = at;
            } else {
                break;
            }
        }
        Self { first, last, parts }
    }
}

/// 이름을 풀 때 보는 문장.
struct Context<'a> {
    sql: &'a str,
    tokens: &'a [Token],
    slots: &'a [Option<RelationPlace>],
    /// 이름의 자리에서 보이는 관계
    relations: &'a [RelationRef],
    ctes: &'a [Box<str>],
    dialect: SqlDialect,
}

impl Context<'_> {
    fn target(&self, chain: &Chain) -> Option<NameTarget> {
        let call = self
            .tokens
            .get(chain.last + 1)
            .is_some_and(|token| token.kind == TokenKind::LParen);
        // `FROM f(…)`는 함수다. `INTO t (열…)`, `TABLE t (…)`의 괄호는 열 목록이라 관계다.
        let slot = self.slot_before(chain.first);
        if slot.is_some_and(|place| !(call && place == RelationPlace::WithAlias)) {
            return self.in_relation_place(&chain.parts);
        }
        if let [name] = chain.parts.as_slice()
            && self.defines_cte(chain.first, name)
        {
            return Some(cte(name));
        }
        // `REFERENCES t (열…)`
        if call && !self.follows_word(chain.first, "references") {
            return object(&chain.parts, ExpectedObject::Routine);
        }
        if let Some(relation) = self.relation_named(&chain.parts) {
            return Some(of_relation(relation));
        }
        let (whole, column_of) = match (chain.parts.len(), self.dialect) {
            (3, SqlDialect::SqlServer) => (&chain.parts[..], &chain.parts[..2]),
            (len @ 3.., _) => (&chain.parts[..len - 1], &chain.parts[..len - 1]),
            (2, _) => (&chain.parts[..], &chain.parts[..1]),
            _ => (&chain.parts[..], &chain.parts[..0]),
        };
        if let Some(relation) = self.relation_named(column_of) {
            return Some(of_relation(relation));
        }
        object(whole, ExpectedObject::Relation)
    }

    /// 관계 이름이 오는 자리의 이름. 별칭보다 이름이 먼저다(`FROM orders users JOIN users u`).
    fn in_relation_place(&self, parts: &[Box<str>]) -> Option<NameTarget> {
        if let [name] = parts {
            if self.ctes.iter().any(|cte| self.same(name, cte)) {
                return Some(cte(name));
            }
            // T-SQL `UPDATE x SET … FROM t x`의 첫 `x`는 뒤에서 붙인 별칭이다. 관계로 세지 않는다.
            let known = self
                .relations
                .iter()
                .any(|relation| relation.schema.is_none() && self.same(name, &relation.name));
            if !known && let Some(relation) = self.relation_named(parts) {
                return Some(of_relation(relation));
            }
        }
        object(parts, ExpectedObject::Relation)
    }

    /// 문장의 관계를 별칭, 이름, `스키마.이름`, `DB.스키마.이름`으로 찾는다.
    fn relation_named(&self, parts: &[Box<str>]) -> Option<&RelationRef> {
        let same_part = |part: &str, written: Option<&str>| match written {
            Some(written) => self.same(part, written),
            None => part.is_empty(),
        };
        match parts {
            [name] => self
                .relations
                .iter()
                .find(|relation| {
                    relation
                        .alias
                        .as_deref()
                        .is_some_and(|alias| self.same(name, alias))
                })
                .or_else(|| {
                    self.relations
                        .iter()
                        .find(|relation| self.same(name, &relation.name))
                }),
            [schema, name] => self.relations.iter().find(|relation| {
                same_part(schema, relation.schema.as_deref()) && self.same(name, &relation.name)
            }),
            [database, schema, name] => self.relations.iter().find(|relation| {
                same_part(database, relation.database.as_deref())
                    && same_part(schema, relation.schema.as_deref())
                    && self.same(name, &relation.name)
            }),
            _ => None,
        }
    }

    /// `first` 토큰이 CTE를 정의하는 이름인지(`WITH c AS (…)`, `WITH a AS (…), b (x) AS (…)`).
    fn defines_cte(&self, first: usize, name: &str) -> bool {
        self.ctes.iter().any(|cte| self.same(name, cte))
            && first.checked_sub(1).is_some_and(|before| {
                let before = &self.tokens[before];
                before.kind == TokenKind::Comma
                    || before.is_word(self.sql, "with")
                    || before.is_word(self.sql, "recursive")
            })
    }

    fn follows_word(&self, first: usize, word: &str) -> bool {
        first
            .checked_sub(1)
            .is_some_and(|before| self.tokens[before].is_word(self.sql, word))
    }

    /// `first` 토큰이 관계 자리면 그 종류. `ONLY`, `LATERAL`은 건너뛴다.
    fn slot_before(&self, first: usize) -> Option<RelationPlace> {
        let mut at = first.checked_sub(1)?;
        while is_prefix(self.sql, &self.tokens[at]) {
            at = at.checked_sub(1)?;
        }
        self.slots[at]
    }

    fn same(&self, name: &str, stored: &str) -> bool {
        same_name(name, stored, self.dialect)
    }
}

fn cte(name: &str) -> NameTarget {
    NameTarget::Derived {
        name: name.into(),
        kind: DerivedKind::Cte,
    }
}

fn of_relation(relation: &RelationRef) -> NameTarget {
    match &relation.source {
        RelationSource::Catalog => NameTarget::Object(ObjectName {
            database: relation.database.clone(),
            schema: relation.schema.clone(),
            name: relation.name.clone(),
            expected: ExpectedObject::Relation,
        }),
        RelationSource::Derived(columns) => NameTarget::Derived {
            name: relation.name.clone(),
            kind: columns.kind,
        },
    }
}

/// `[[DB .] 스키마 .] 이름`. 더 길면(T-SQL의 연결된 서버) 이 연결에서 찾을 수 없다.
fn object(parts: &[Box<str>], expected: ExpectedObject) -> Option<NameTarget> {
    let (database, schema, name) = match parts {
        [name] => (None, None, name),
        [schema, name] => (None, Some(schema), name),
        [database, schema, name] => (Some(database), Some(schema), name),
        _ => return None,
    };
    let written = |part: Option<&Box<str>>| part.filter(|part| !part.is_empty()).cloned();
    Some(NameTarget::Object(ObjectName {
        database: written(database),
        schema: written(schema),
        name: name.clone(),
        expected,
    }))
}

#[cfg(test)]
mod tests {
    use super::{ExpectedObject, NameTarget, name_at};
    use crate::sql_check::SqlDialect::{self, MySql, Postgres, SqlServer, Sqlite};

    /// `|`가 있는 자리의 이름이 가리키는 것. 객체는 `스키마.이름`(함수를 먼저 찾으면 뒤에 `()`), CTE와 파생 테이블은
    /// `<이름>`이다.
    fn at(marked: &str, dialect: SqlDialect) -> Option<String> {
        let cursor = marked.find('|').expect("커서 표시 `|`가 있어야 한다");
        let sql = marked.replacen('|', "", 1);
        Some(match name_at(&sql, cursor, dialect)?.target {
            NameTarget::Derived { name, .. } => format!("<{name}>"),
            NameTarget::Object(object) => {
                let mut shown = [object.database, object.schema, Some(object.name)]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(".");
                if object.expected == ExpectedObject::Routine {
                    shown.push_str("()");
                }
                shown
            }
        })
    }

    #[track_caller]
    fn check(dialect: SqlDialect, cases: &[(&str, &str)]) {
        for (marked, expected) in cases {
            assert_eq!(at(marked, dialect).as_deref(), Some(*expected), "{marked}");
        }
    }

    #[test]
    fn relations_after_from_join_and_into() {
        check(
            Postgres,
            &[
                ("SELECT * FROM or|ders", "orders"),
                ("SELECT * FROM |orders WHERE id = 1", "orders"),
                ("SELECT * FROM orders| WHERE id = 1", "orders"),
                ("SELECT * FROM a, Sales.Ord|ers o", "sales.orders"),
                ("SELECT * FROM sa|les.orders o", "sales.orders"),
                ("SELECT 1 FROM a JOIN ONLY b| ON true", "b"),
                ("INSERT INTO ord|ers (id) VALUES (1)", "orders"),
                ("UPDATE ord|ers SET id = 1", "orders"),
                ("CREATE TABLE a (b_id int REFERENCES b| (id))", "b"),
                ("DROP VIEW reports.tot|als", "reports.totals"),
                ("SELECT 1; SELECT * FROM b|; SELECT 2", "b"),
            ],
        );
    }

    #[test]
    fn quoted_names_keep_case_and_dots() {
        check(
            Postgres,
            &[
                (r#"SELECT * FROM "My |Table""#, "My Table"),
                (r#"SELECT * FROM "S.1"."T""2"|"#, r#"S.1.T"2"#),
            ],
        );
        check(MySql, &[("SELECT * FROM `주문 |목록`", "주문 목록")]);
        check(
            SqlServer,
            &[("SELECT * FROM [dbo].[Order |Details]", "dbo.Order Details")],
        );
    }

    #[test]
    fn aliases_and_columns_point_to_their_relation() {
        check(
            Postgres,
            &[
                ("SELECT o|.id FROM sales.orders o", "sales.orders"),
                ("SELECT o.i|d FROM sales.orders AS o", "sales.orders"),
                ("SELECT o|.* FROM orders o", "orders"),
                ("SELECT 1 FROM orders o|", "orders"),
                ("SELECT orders.i|d FROM sales.orders", "sales.orders"),
                ("SELECT sales.orders.i|d FROM sales.orders", "sales.orders"),
                (
                    "SELECT 1 FROM orders o WHERE EXISTS (SELECT 1 FROM items i WHERE i.o = o|.id)",
                    "orders",
                ),
                // 안쪽 별칭이 바깥의 같은 별칭을 가린다.
                (
                    "SELECT 1 FROM orders x WHERE EXISTS (SELECT 1 FROM items x WHERE x|.id = 1)",
                    "items",
                ),
                // 관계 자리에서는 별칭이 아니라 이름이다.
                ("SELECT 1 FROM orders users JOIN users| u ON true", "users"),
                ("COMMENT ON COLUMN sales.orders.i|d IS 'x'", "sales.orders"),
            ],
        );
        check(
            SqlServer,
            &[("UPDATE x| SET a = 1 FROM dbo.orders x", "dbo.orders")],
        );
    }

    #[test]
    fn names_before_parentheses_are_routines() {
        check(
            Postgres,
            &[
                ("SELECT to|tal(1)", "total()"),
                ("SELECT * FROM sales.to|tal(1) t", "sales.total()"),
                ("CALL clo|se_day()", "close_day()"),
            ],
        );
        check(
            SqlServer,
            &[
                ("EXEC dbo.clo|se_day @d = 1", "dbo.close_day"),
                (
                    "SELECT 1 FROM a CROSS APPLY dbo.sp|lit(a.x) s",
                    "dbo.split()",
                ),
            ],
        );
    }

    #[test]
    fn names_made_in_the_statement_have_no_definition() {
        check(
            Postgres,
            &[
                ("WITH c AS (SELECT 1) SELECT * FROM c|", "<c>"),
                ("WITH c| AS (SELECT 1) SELECT * FROM c", "<c>"),
                ("WITH a AS (SELECT 1), c| (x) AS (SELECT 1) SELECT 1", "<c>"),
                ("WITH c AS (SELECT 1 AS n) SELECT x|.n FROM c x", "<c>"),
                ("SELECT s.i|d FROM (SELECT id FROM orders) s", "<s>"),
                // 스키마를 쓰면 같은 이름의 CTE가 아니라 테이블이다.
                ("WITH c AS (SELECT 1) SELECT * FROM public.c|", "public.c"),
            ],
        );
    }

    #[test]
    fn three_part_names_depend_on_the_database() {
        check(
            SqlServer,
            &[
                ("SELECT * FROM shop.dbo.ord|ers", "shop.dbo.orders"),
                ("SELECT * FROM shop..ord|ers", "shop.orders"),
                ("SELECT * FROM sh|op..orders", "shop.orders"),
                ("SELECT o|.id FROM shop.dbo.orders o", "shop.dbo.orders"),
                ("EXEC shop.dbo.clo|se_day", "shop.dbo.close_day"),
            ],
        );
        check(
            MySql,
            &[("SELECT shop.orders.i|d FROM shop.orders", "shop.orders")],
        );
        check(Sqlite, &[("SELECT * FROM main.ord|ers", "main.orders")]);
        // 연결된 서버의 이름은 이 연결에서 찾을 수 없다.
        assert_eq!(at("SELECT * FROM srv.shop.dbo.ord|ers", SqlServer), None);
    }

    #[test]
    fn nothing_under_keywords_strings_and_variables() {
        for (marked, dialect) in [
            ("SEL|ECT * FROM a", Postgres),
            ("SELECT 'or|ders'", Postgres),
            ("SELECT 1 -- or|ders", Postgres),
            ("SELECT /* or|ders */ 1", Postgres),
            ("SELECT 1 | FROM a", Postgres),
            ("SELECT 1|2 FROM a", Postgres),
            ("SELECT :na|me", Postgres),
            ("SELECT @na|me", SqlServer),
            ("|", Postgres),
        ] {
            assert_eq!(at(marked, dialect), None, "{marked}");
        }
        assert_eq!(name_at("a", 9, Postgres), None, "글 밖");
    }

    #[test]
    fn span_covers_the_whole_name() {
        let sql = r#"SELECT 1 FROM sales . "Or ders" o"#;
        let found = name_at(sql, 24, Postgres).expect("이름이 있다");
        assert_eq!(&sql[found.span], r#"sales . "Or ders""#);
    }
}
