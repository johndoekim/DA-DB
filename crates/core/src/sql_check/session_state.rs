//! 연결의 세션 상태를 바꾸는 문장인지(#160).
//!
//! 결과의 전체 행 수는 다른 연결(트리 연결)에서 센다. 에디터 연결에서 찾는 스키마, 지금 DB, 변수, 역할을 바꿨거나 임시 테이블을
//! 만들었으면 같은 문장이 다른 테이블이나 다른 행을 보고, 에러 없이 틀린 수가 나온다. 모르면 바꿨다고 보는 쪽으로 넉넉히 잡는다.
//!
//! SQL만 보므로 함수나 프로시저 안에서 바꾸는 것은 가리지 못한다.

use super::lexer::tokenize;
use super::{SqlDialect, Statement, code_tokens, duckdb, statements};

/// 다른 연결에서는 보이지 않는 세션 상태를 바꾸는 문장이 있으면 `true`다.
///
/// - 모든 방언: 임시 테이블·뷰를 만드는 문장(`CREATE TEMP …`, `SELECT … INTO TEMP …`)
/// - PostgreSQL: `SET`(`SET TRANSACTION`·`SET CONSTRAINTS`는 뺀다), `RESET`, `DISCARD`, `DO`, `set_config(…)`
/// - MySQL: `USE`, `SET`(`SET TRANSACTION`은 뺀다), 변수에 넣는 `:=`·`INTO @변수`
/// - SQLite: `ATTACH`, `DETACH`, 값을 주는 `PRAGMA`
/// - ClickHouse: `USE`, `SET`
/// - DuckDB: `USE`, `SET`, `RESET`, `ATTACH`, `DETACH`, 조회가 아닌 `PRAGMA`
/// - T-SQL: `USE`, `SET`(`SET NOCOUNT`와 지역 변수는 뺀다), `EXECUTE AS`, `REVERT`, 세션 값을 정하는 시스템 프로시저
#[must_use]
pub fn changes_session(sql: &str, dialect: SqlDialect) -> bool {
    let tokens = tokenize(sql, dialect);
    statements(sql, &tokens, dialect)
        .into_iter()
        .any(|statement| Statement::new(sql, &code_tokens(statement), dialect).changes_session())
}

impl Statement<'_> {
    fn changes_session(&self) -> bool {
        self.makes_temporary()
            || match self.dialect {
                SqlDialect::Postgres => {
                    (self.is(0, "SET") && !self.is_any(1, &["TRANSACTION", "CONSTRAINTS"]))
                        || self.is_any(0, &["RESET", "DISCARD", "DO"])
                        || self.mentions(&["SET_CONFIG"])
                }
                SqlDialect::MySql => {
                    self.is(0, "USE")
                        || (self.is(0, "SET") && !self.is(1, "TRANSACTION"))
                        || self.assigns_variable()
                }
                SqlDialect::Sqlite => {
                    self.is_any(0, &["ATTACH", "DETACH"])
                        || (self.is(0, "PRAGMA")
                            && (self.has_text("=") || self.mentions(&["CASE_SENSITIVE_LIKE"])))
                }
                SqlDialect::ClickHouse => self.is_any(0, &["USE", "SET"]),
                SqlDialect::DuckDb => {
                    self.is_any(0, &["USE", "SET", "RESET", "ATTACH", "DETACH"])
                        || (self.is(0, "PRAGMA")
                            && !duckdb::pragma_reads(self, 1, self.tokens.len()))
                }
                SqlDialect::SqlServer => {
                    self.is_any(0, &["REVERT", "SETUSER"])
                        || (self.is(0, "SET") && !self.is(1, "NOCOUNT") && !self.names_variable(1))
                        || self.tsql_changes_midway()
                        || (self.is_any(0, &["EXEC", "EXECUTE"]) && self.is(1, "AS"))
                        || self.mentions(&["SP_SET_SESSION_CONTEXT", "SP_SETAPPROLE"])
                }
            }
    }

    /// T-SQL은 문장 사이에 `;`가 없어도 된다(`SELECT 1 USE shop`). 문장 가운데에 나와도 다른 뜻이 아닌 것만 본다.
    fn tsql_changes_midway(&self) -> bool {
        (0..self.tokens.len()).any(|index| {
            // `OPTION (USE HINT (…))`, `USE PLAN`은 조회의 힌트다.
            (self.is(index, "USE") && !self.is_any(index + 1, &["HINT", "PLAN"]))
                || (self.is(index, "SET")
                    && self.is_any(
                        index + 1,
                        &["ROWCOUNT", "LANGUAGE", "DATEFORMAT", "DATEFIRST"],
                    ))
        })
    }

    /// `CREATE [OR REPLACE] [GLOBAL | LOCAL] TEMP …`, `SELECT … INTO TEMP …`.
    fn makes_temporary(&self) -> bool {
        const BEFORE: [&str; 5] = ["CREATE", "REPLACE", "GLOBAL", "LOCAL", "INTO"];
        self.is_any(0, &["CREATE", "SELECT", "WITH"])
            && (1..self.tokens.len()).any(|index| {
                self.is_any(index, &["TEMP", "TEMPORARY"]) && self.is_any(index - 1, &BEFORE)
            })
    }

    /// `@변수 := 값`이나 `INTO @변수`.
    fn assigns_variable(&self) -> bool {
        self.has_text(":=")
            || (0..self.tokens.len())
                .any(|index| self.is(index, "INTO") && self.names_variable(index + 1))
    }

    fn names_variable(&self, index: usize) -> bool {
        self.tokens
            .get(index)
            .is_some_and(|token| self.sql[token.span.start..].starts_with('@'))
    }

    fn mentions(&self, words: &[&str]) -> bool {
        (0..self.tokens.len()).any(|index| self.is_any(index, words))
    }

    /// 코드 토큰이 `text`로 시작하는지. 기호는 한 글자씩 토큰일 수 있어 토큰이 시작하는 자리의 글을 본다.
    fn has_text(&self, text: &str) -> bool {
        self.tokens
            .iter()
            .any(|token| self.sql[token.span.start..].starts_with(text))
    }
}

#[cfg(test)]
mod tests {
    use super::changes_session;
    use crate::sql_check::SqlDialect::{self, MySql, Postgres, SqlServer, Sqlite};

    fn check(dialect: SqlDialect, changing: &[&str], keeping: &[&str]) {
        for sql in changing {
            assert!(changes_session(sql, dialect), "{dialect:?}: {sql}");
        }
        for sql in keeping {
            assert!(!changes_session(sql, dialect), "{dialect:?}: {sql}");
        }
    }

    #[test]
    fn postgres_settings_and_temporary_tables() {
        check(
            Postgres,
            &[
                "SET search_path = app",
                "select 1; set role reader",
                "SET LOCAL app.tenant = '5'",
                "RESET ALL",
                "DISCARD ALL",
                "SELECT set_config('search_path', 'app', false)",
                "DO $$ BEGIN SET search_path = app; END $$",
                "CREATE TEMP TABLE t (id int)",
                "CREATE LOCAL TEMPORARY TABLE t AS SELECT 1",
                "CREATE OR REPLACE TEMP VIEW v AS SELECT 1",
                "SELECT * INTO TEMP t FROM users",
            ],
            &[
                "",
                "SELECT 1 -- SET search_path",
                "UPDATE t SET a = 1",
                "SET TRANSACTION ISOLATION LEVEL SERIALIZABLE",
                "SET CONSTRAINTS ALL DEFERRED",
                "SELECT 'set_config'",
                "SELECT temp FROM weather",
                "CREATE TABLE temp (id int)",
                "BEGIN; INSERT INTO t VALUES (1); COMMIT",
            ],
        );
    }

    #[test]
    fn mysql_default_database_and_variables() {
        check(
            MySql,
            &[
                "USE shop",
                "SET @x = 1",
                "SET sql_mode = ''",
                "SELECT @n := @n + 1 FROM t",
                "SELECT COUNT(*) INTO @total FROM t",
                "CREATE TEMPORARY TABLE t (id INT)",
            ],
            &[
                "SELECT @x",
                "UPDATE t SET a = 1",
                "SET TRANSACTION READ ONLY",
                "INSERT INTO t VALUES (1)",
                "SELECT ':='",
                "SELECT * FROM t USE INDEX (i)",
            ],
        );
    }

    #[test]
    fn sqlite_attached_files_and_pragmas() {
        check(
            Sqlite,
            &[
                "ATTACH 'other.db' AS o",
                "DETACH o",
                "PRAGMA case_sensitive_like = ON",
                "PRAGMA case_sensitive_like(1)",
                "CREATE TEMP TABLE t (id)",
            ],
            &[
                "PRAGMA table_info(t)",
                "SELECT * FROM t WHERE a = 1",
                "UPDATE t SET a = 1",
            ],
        );
    }

    #[test]
    fn tsql_database_settings_and_impersonation() {
        check(
            SqlServer,
            &[
                "USE shop",
                "USE shop\nGO\nSELECT 1",
                "SELECT 1 USE shop",
                "SET ROWCOUNT 10",
                "SET NOCOUNT ON SET ROWCOUNT 10",
                "EXECUTE AS USER = 'reader'",
                "REVERT",
                "EXEC sp_set_session_context 'tenant', 5",
            ],
            &[
                "SET NOCOUNT ON; SELECT 1",
                "DECLARE @x int; SET @x = 1; SELECT @x",
                "UPDATE t SET a = 1",
                "SELECT * INTO #t FROM users",
                "EXEC sp_help 't'",
                "SELECT * FROM t OPTION (USE HINT ('FORCE_ORDER'))",
            ],
        );
    }
}
