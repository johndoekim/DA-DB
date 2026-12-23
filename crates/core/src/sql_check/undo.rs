//! 되돌려도 잃을 것이 없는 PostgreSQL 읽기인지(#122).
//!
//! 서버는 트랜잭션 안의 문장이 취소되면 트랜잭션 전체를 실패시킨다. 읽기 앞에 저장점을 두면 취소한 뒤 그 앞으로
//! 되돌릴 수 있다. 그때 그 읽기가 남긴 것도 함께 사라지므로, 남기는 것이 없는 읽기에만 쓴다. 모르면 아니라고 본다.
//!
//! SQL만 보므로 뷰, 연산자, 형 변환, `행.함수` 표기 뒤에 숨은 함수와, 내장 함수와 이름이 같은 사용자 함수(`log(text)`)가
//! 쓰는 것은 가리지 못한다.

use super::lexer::{TokenKind, tokenize};
use super::{SqlDialect, Statement, code_tokens, statements};
use crate::complete::{TypeSlot, builtin_functions, builtin_types};

/// 내장 함수 가운데 데이터가 아닌 것(다른 세션, 설정)을 건드리는 것. 읽기로 보지 않는다.
const ACTING_FUNCTIONS: [&str; 3] = ["PG_CANCEL_BACKEND", "PG_TERMINATE_BACKEND", "SET_CONFIG"];

/// 뒤에 여는 괄호가 와도 함수 호출이 아닌 키워드. 함수 이름으로 쓸 수 없거나 쓰지 않는 것만 둔다.
const GROUP_KEYWORDS: [&str; 39] = [
    "ALL",
    "AND",
    "ANY",
    "ARRAY",
    "AS",
    "BETWEEN",
    "CASE",
    "CAST",
    "DISTINCT",
    "ELSE",
    "EXCEPT",
    "EXISTS",
    "FROM",
    "GROUP",
    "GROUPING",
    "HAVING",
    "ILIKE",
    "IN",
    "INTERSECT",
    "JOIN",
    "LATERAL",
    "LIKE",
    "LIMIT",
    "NOT",
    "OFFSET",
    "ON",
    "ONLY",
    "OR",
    "ROW",
    "SELECT",
    "SOME",
    "SYMMETRIC",
    "THEN",
    "TO",
    "UNION",
    "USING",
    "VALUES",
    "WHEN",
    "WHERE",
];

/// 되돌려도 잃을 것이 없는 PostgreSQL 읽기면 `true`다. 읽기 문장([`super::is_read_only_sql`])이면서 행을 잠그지 않고
/// (`FOR UPDATE`, `FOR SHARE` 등), 부르는 함수가 모두 아는 내장 함수([`builtin_functions`])여야 한다.
///
/// 문장이 없으면(빈 SQL, 주석만) 거짓이다.
#[must_use]
pub fn is_undoable_read(sql: &str) -> bool {
    let tokens = tokenize(sql, SqlDialect::Postgres);
    let found = statements(sql, &tokens, SqlDialect::Postgres);
    !found.is_empty()
        && found.into_iter().all(|statement| {
            Statement::new(sql, &code_tokens(statement), SqlDialect::Postgres).is_undoable_read()
        })
}

impl Statement<'_> {
    fn is_undoable_read(&self) -> bool {
        self.is_read()
            && !self.locks_rows()
            && (self.copies_table() || (0..self.tokens.len()).all(|index| self.passes_paren(index)))
    }

    /// `COPY 표 [(열, …)] TO …`. 부르는 함수가 없다.
    fn copies_table(&self) -> bool {
        self.is(0, "COPY")
            && self
                .tokens
                .get(1)
                .is_some_and(|token| token.kind != TokenKind::LParen)
    }

    /// `index`가 여는 괄호면, 함수 호출이 아니거나 아는 함수의 호출인지. 여는 괄호가 아니면 참이다.
    fn passes_paren(&self, index: usize) -> bool {
        if self.tokens[index].kind != TokenKind::LParen {
            return true;
        }
        let Some(name) = index.checked_sub(1) else {
            return true;
        };
        !self.tokens[name].is_name()
            || self.is_group_keyword(name)
            || self.names_columns(name)
            || self.is_known_function(name)
    }

    /// 단어가 괄호로 묶은 식이나 목록을 여는 키워드인지. 함수 이름으로도 쓸 수 있는 것은 앞의 단어까지 본다.
    fn is_group_keyword(&self, name: usize) -> bool {
        let before = name.checked_sub(1);
        let after = |words: &[&str]| before.is_some_and(|before| self.is_any(before, words));
        let after_kind = |kind| before.is_some_and(|at| self.tokens[at].kind == kind);
        let after_paren = after_kind(TokenKind::RParen);
        // 점 뒤의 단어는 스키마를 붙인 이름이다(`app.any(1)`).
        if after_kind(TokenKind::Dot) {
            return false;
        }
        self.is_any(name, &GROUP_KEYWORDS)
            || (name == 0 && self.is_any(name, &["EXPLAIN", "COPY"]))
            || (after_paren && self.is_any(name, &["FILTER", "OVER", "REPEATABLE", "WITH"]))
            || (self.is(name, "BY") && after(&["GROUP", "ORDER", "PARTITION"]))
            || (self.is_any(name, &["CUBE", "ROLLUP"]) && after(&["BY"]))
            || (self.is(name, "SETS") && after(&["GROUPING"]))
            || (self.is(name, "MATERIALIZED") && after(&["AS", "NOT"]))
            || (self.is_any(name, &["BERNOULLI", "SYSTEM"]) && after(&["TABLESAMPLE"]))
            || (self.is(name, "WITH") && after(&["STDOUT"]))
    }

    /// 별칭이나 `WITH` 이름 뒤의 열 목록인지(`AS t (a, b)`, `WITH t (a) AS …`).
    fn names_columns(&self, name: usize) -> bool {
        name.checked_sub(1)
            .is_some_and(|before| self.is_any(before, &["AS", "WITH", "RECURSIVE"]))
    }

    /// 아는 내장 함수나 길이를 붙인 타입(`varchar(10)`, `date(at)`)인지. 스키마는 `pg_catalog`만 안다.
    fn is_known_function(&self, name: usize) -> bool {
        let token = &self.tokens[name];
        let qualified = name
            .checked_sub(1)
            .is_some_and(|dot| self.tokens[dot].kind == TokenKind::Dot);
        let in_catalog = name
            .checked_sub(2)
            .is_some_and(|schema| self.is(schema, "PG_CATALOG"));
        if token.kind != TokenKind::Word || (qualified && !in_catalog) {
            return false;
        }
        let word = self.text(token).to_ascii_uppercase();
        let function = builtin_functions(SqlDialect::Postgres)
            .binary_search_by(|function| function.name.cmp(&word))
            .is_ok();
        (function && !ACTING_FUNCTIONS.contains(&word.as_str()))
            || word == "VARYING"
            || builtin_types(SqlDialect::Postgres, TypeSlot::Column).any(|name| name == word)
    }
}

#[cfg(test)]
mod tests {
    use super::is_undoable_read;

    #[test]
    fn reads_that_leave_nothing() {
        for sql in [
            "SELECT * FROM big",
            "select id, lower(name) from t where (a = 1 or b in (1, 2)) and not (c)",
            "SELECT count(*), sum(a) FILTER (WHERE a > 0) OVER (PARTITION BY (b) ORDER BY c) FROM t",
            "SELECT percentile_cont(0.5) WITHIN GROUP (ORDER BY a) FROM t",
            "SELECT pg_catalog.lower('A'), coalesce(a, 'x'), extract(year from at) FROM t",
            "SELECT CAST(a AS varchar(10)), a::numeric(10, 2), a::character varying(5), date(at) FROM t",
            "SELECT * FROM generate_series(1, 10) AS g(n)",
            "WITH a (x) AS (SELECT 1), b AS MATERIALIZED (SELECT 2) SELECT * FROM a, b",
            "WITH RECURSIVE r (n) AS (VALUES (1) UNION ALL SELECT n + 1 FROM r) SELECT * FROM r",
            "SELECT * FROM t TABLESAMPLE SYSTEM (10) REPEATABLE (1)",
            "SELECT a FROM t GROUP BY GROUPING SETS ((a), ())",
            "SELECT a, grouping(a) FROM t GROUP BY ROLLUP (a, b)",
            "SELECT a FROM t GROUP BY CUBE (a, b)",
            "SELECT * FROM a JOIN b USING (id) WHERE EXISTS (SELECT 1) LIMIT (5)",
            "SELECT substring(a from 1 for 2) FROM t",
            "SELECT 'nextval(1)', \"for\", $$ f() $$ /* f() */ FROM t",
            "VALUES (1), (2)",
            "TABLE t",
            "SHOW search_path",
            "EXPLAIN (COSTS OFF) SELECT 1",
            "COPY app.t (id, name) TO STDOUT WITH (FORMAT csv)",
            "COPY (SELECT lower(a) FROM t) TO STDOUT WITH (FORMAT csv)",
            "SELECT pg_sleep(1);",
        ] {
            assert!(is_undoable_read(sql), "{sql}");
        }
    }

    /// 되돌리면 잃는 것이 있거나, 있을 수 있는 문장. 모르는 함수는 쓸 수도 있다.
    #[test]
    fn statements_that_may_leave_something() {
        for sql in [
            "SELECT * FROM t FOR UPDATE",
            "SELECT * FROM t FOR NO KEY UPDATE SKIP LOCKED",
            "SELECT * FROM t FOR SHARE",
            "SELECT * FROM (SELECT * FROM t FOR KEY SHARE) x",
            "SELECT f(id) FROM t",
            "SELECT * FROM app.lower(1)",
            "SELECT \"lower\"(a) FROM t",
            "SELECT nextval('s')",
            "SELECT pg_advisory_xact_lock(1)",
            "SELECT set_config('a.b', 'c', true)",
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity",
            "SELECT system('x'), filter (a) FROM t",
            "SELECT DISTINCT ON (a) f(b) FROM t",
            "SELECT rollup('2026-12'), cube(1, 2)",
            "SELECT app.any(1), app.coalesce(a), app.over (b) FROM t",
            "COPY (SELECT f(a) FROM t) TO STDOUT",
            "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
            "SELECT * INTO u FROM t",
            "INSERT INTO t VALUES (1)",
            "FETCH 10 FROM c",
            "SAVEPOINT a",
            "COMMIT",
            "SELECT 1; DELETE FROM t",
            "",
            "-- 주석만",
        ] {
            assert!(!is_undoable_read(sql), "{sql}");
        }
    }
}
