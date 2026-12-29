//! 실행하기 전에 SQL을 보고 판단한다: 위험한 문장인지, 읽기 문장인지, 읽기 전용을 푸는 문장인지.
//!
//! I/O가 없는 순수 함수다. 화면은 Ctrl+Enter를 누를 때 한 번 부른다. 입력 길이에 선형이다.
//!
//! 문장은 최상위 `;`에서 나눈다. 문자열, 따옴표 식별자, 달러 따옴표, 주석, 괄호 안의 `;`에서는 나누지 않고,
//! `BEGIN ATOMIC … END` 함수 본문(PostgreSQL 14+) 안의 `;`에서도 나누지 않는다. 빈 줄은 구분이 아니다.
//! 실행할 문장을 고르는 일([`statements_to_run`])과 판별이 같은 나누기를 쓴다.
//!
//! 판정은 거짓 경보보다 놓치는 쪽이 비싸다는 기준으로 보수적으로 둔다. 그래도 SQL 문자열만 보므로 다음은
//! 잡지 못한다.
//! - 함수·프로시저 호출(`SELECT f()`, `CALL p()`) 안의 쓰기, 트리거·룰이 만드는 쓰기. 운영 DB는 읽기
//!   전용 연결로 막는다.
//! - `MERGE`. `ON` 조건이 늘 있어 "WHERE 없는" 문장이 아니다.
//! - `standard_conforming_strings = off`인 서버. 일반 문자열의 `\'`를 서버와 다르게 읽는다. 판별은
//!   PostgreSQL 기본값(`on`)을 기준으로 한다.
//!
//! MySQL·MariaDB([`SqlDialect::MySql`])는 기본 `sql_mode`(백슬래시 이스케이프 켬, `ANSI_QUOTES` 끔)를 기준으로
//! 한다. 저장 프로그램(`CREATE PROCEDURE` 등) 본문의 `BEGIN … END`와 `BEGIN NOT ATOMIC … END` 안에서는 나누지 않고,
//! 실행 주석(`/*! … */`) 안은 코드로 본다. `NO_BACKSLASH_ESCAPES`·`ANSI_QUOTES`인 서버는 문자열을 다르게 읽는다.
//! 드라이버가 다중 문장을 끄므로 잘못 나눈 문장은 서버가 문법 오류로 거절하지만, `\`로 끝나는 문자열은
//! `WHERE` 판별을 속일 수 있다.
//!
//! SQLite([`SqlDialect::Sqlite`])는 `CREATE TRIGGER`의 `BEGIN … END` 본문 안에서 나누지 않는다. 드라이버가 둘째 문장이
//! 든 SQL을 거절하므로 잘못 나눈 문장은 실행되지 않는다.
//!
//! SQL Server([`SqlDialect::SqlServer`])의 나누기와 판별은 규칙이 달라 `tsql` 모듈에 있다(#76). ClickHouse
//! ([`SqlDialect::ClickHouse`])의 판별은 `clickhouse` 모듈에 있다(#185).
//!
//! 클라이언트만 아는 줄(T-SQL `GO`, MySQL `DELIMITER`)은 어느 문장에도 들지 않고 늘 문장을 끝낸다.

mod clickhouse;
mod copy;
mod ddl;
mod duckdb;
pub(crate) mod lexer;
mod module_name;
mod secrets;
mod server_view;
mod session_state;
mod source;
pub(crate) mod tsql;
mod undo;

pub(crate) use ddl::create_table_items;
pub use ddl::{
    ColumnClauses, TableClauses, create_index_condition, create_index_terms, create_table_by_line,
    create_table_clauses, create_table_columns, create_trigger_shape, created_body,
};
pub use module_name::{module_body, rename_module};
pub use secrets::{MASKED_VALUE, mask_secrets};
pub(crate) use server_view::server_condition;
pub use server_view::{
    CountScope, ServerMatching, ServerSql, ServerView, ServerViewGap, can_query_on_server,
    server_count_sql, server_view_sql,
};
pub use session_state::changes_session;
pub use source::source_relation;
pub(crate) use source::source_relation_name;
pub use undo::is_undoable_read;

use std::borrow::Cow;
use std::ops::Range;

use lexer::{Token, TokenKind, repeat_count, tokenize};

use crate::copy_out::CopyLayout;

/// SQL 방언. 드라이버가 알려 주고, 화면은 받은 값을 판별 함수에 넘기기만 한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqlDialect {
    /// PostgreSQL.
    Postgres,
    /// MySQL 서버와 MariaDB 서버.
    MySql,
    /// SQLite.
    Sqlite,
    /// SQL Server(T-SQL).
    SqlServer,
    /// ClickHouse.
    ClickHouse,
    /// DuckDB.
    DuckDb,
}

impl SqlDialect {
    /// 화면에 보일 이름(#83 SQL `INSERT` 내보내기 창).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Postgres => "PostgreSQL",
            Self::MySql => "MySQL·MariaDB",
            Self::Sqlite => "SQLite",
            Self::SqlServer => "SQL Server",
            Self::ClickHouse => "ClickHouse",
            Self::DuckDb => "DuckDB",
        }
    }

    /// 여러 문장을 묶어 커밋하거나 되돌릴 수 있는지(#185). 없으면 문장마다 바로 저장된다. 화면은 수동 커밋을 고르는 칸과
    /// 단추를 보이지 않고, 저장하기 전에 되돌릴 수 있어야 하는 셀 편집을 하지 않는다.
    #[must_use]
    pub const fn has_transactions(self) -> bool {
        !matches!(self, Self::ClickHouse)
    }

    /// 열린 트랜잭션 안에 저장점을 찍을 수 있는지(#186). 없으면 문장 하나의 실패가 앞서 실행한 문장까지 못 쓰게 만든다. 그래서
    /// 열린 트랜잭션 안에서는 셀을 저장하지 않는다.
    #[must_use]
    pub const fn has_savepoints(self) -> bool {
        self.has_transactions() && !matches!(self, Self::DuckDb)
    }
}

/// 실행 전에 확인을 받을 문장의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskKind {
    /// WHERE 없는 `UPDATE`.
    UpdateWithoutWhere,
    /// WHERE 없는 `DELETE`.
    DeleteWithoutWhere,
    /// `DROP`(모든 객체).
    Drop,
    /// `TRUNCATE`.
    Truncate,
    /// `ALTER TABLE … DROP COLUMN`. 열의 데이터도 사라진다.
    DropColumn,
    /// 본문에 `UPDATE`·`DELETE`·`DROP`·`TRUNCATE`가 있는 `DO` 블록. 본문은 PL/pgSQL이라 위 규칙을 그대로
    /// 쓸 수 없어 단어만 본다.
    DoBlock,
}

/// 확인을 받을 문장 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Risk {
    /// 종류.
    pub kind: RiskKind,
    /// SQL 안에서 그 문장의 바이트 범위. 첫 토큰 시작부터 마지막 토큰 끝까지이고 `;`는 넣지 않는다.
    pub statement: Range<usize>,
    /// SQL 안에서 위험한 키워드(`UPDATE`·`DELETE`·`DROP`·`TRUNCATE`·`DO`)의 바이트 위치. `statement` 안에 있다. 확인
    /// 창은 긴 `WITH` 뒤에 있어도 이 줄을 보인다(#75).
    pub at: usize,
    /// 대상 이름. 쓴 그대로(`public."Orders"`)이고, 여러 개면 첫 이름이다. 모르면 `None`.
    pub target: Option<String>,
}

/// 문장 안에서 찾은 판정 하나. 문장 범위는 [`Risk`]를 만들 때 붙인다.
struct Found {
    kind: RiskKind,
    /// 키워드의 SQL 안 바이트 위치([`Risk::at`]).
    at: usize,
    target: Option<String>,
}

/// 클라이언트와 데이터를 주고받는 `COPY`의 방향. 앱에는 보낼 데이터도, 받은 데이터를 둘 곳도 없다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientCopy {
    /// `COPY … FROM STDIN`
    FromStdin,
    /// `COPY … TO STDOUT`. PostgreSQL 드라이버는 받은 줄을 결과로 보인다(#82).
    ToStdout,
    /// `binary` 형식의 `COPY … TO STDOUT`. 글자로 보일 수 없어 실행하지 않는다.
    BinaryToStdout,
    /// UTF8이 아닌 `ENCODING`의 `COPY … TO STDOUT`. 글자로 풀 수 없어 실행하지 않는다.
    OtherEncodingToStdout,
}

/// SQL을 문장으로 나눈다. 범위는 첫 토큰 시작부터 마지막 토큰 끝까지이고 `;`는 넣지 않는다
/// ([`Risk::statement`]와 같다). 빈 문장(주석만 있는 것 포함)은 없다.
///
/// T-SQL의 뷰·프로시저·함수·트리거는 앞뒤 주석과 끝 `;`까지 넣는다. 서버가 보낸 글을 그대로 저장하므로, 빼면 머리말 주석이
/// 서버에 남지 않는다.
#[must_use]
pub fn split_statements(sql: &str, dialect: SqlDialect) -> Vec<Range<usize>> {
    let tokens = tokenize(sql, dialect);
    statement_ranges(sql, &tokens, dialect)
        .into_iter()
        .map(|range| statement_span(sql, &tokens, range, dialect))
        .collect()
}

/// 실행할 문장들의 범위(`sql` 기준)를 고른다.
///
/// - `selection`이 비어 있지 않으면 그 안의 글자만 나눈다. 문장 중간부터 골라도 고른 그대로다.
/// - 비어 있으면 `selection.start`를 커서로 보고 문장 하나를 고른다. 커서가 문장 영역(첫 토큰부터 끝
///   `;`까지) 안에 있으면 그 문장이고, 두 영역에 걸치면 앞 문장이다. 문장 사이나 마지막 문장 뒤면 바로
///   앞 문장, 첫 문장 앞이면 첫 문장이다.
/// - T-SQL `GO 숫자`는 고른 영역에서만 앞 배치의 문장들을 그 수만큼 되풀이한다(같은 범위가 이어서 다시 나온다).
/// - `selection`이 `sql` 밖이거나 글자 경계가 아니면 빈 목록이다. 실행할 문장이 없을 때도 그렇다.
#[must_use]
pub fn statements_to_run(
    sql: &str,
    selection: Range<usize>,
    dialect: SqlDialect,
) -> Vec<Range<usize>> {
    let Some(selected) = sql.get(selection.clone()) else {
        return Vec::new();
    };
    if !selected.is_empty() {
        return repeated_statements(selected, dialect)
            .into_iter()
            .map(|range| range.start + selection.start..range.end + selection.start)
            .collect();
    }
    let tokens = tokenize(sql, dialect);
    let areas = statement_areas(sql, &tokens, dialect);
    area_at(&areas, selection.start)
        .map(|area| area.span.clone())
        .into_iter()
        .collect()
}

/// [`split_statements`]와 같되, `GO 숫자`로 끝난 배치의 문장들을 그 수만큼 되풀이한다.
fn repeated_statements(sql: &str, dialect: SqlDialect) -> Vec<Range<usize>> {
    if dialect != SqlDialect::SqlServer {
        return split_statements(sql, dialect);
    }
    let tokens = tokenize(sql, dialect);
    let mut out = Vec::new();
    let mut start = 0;
    for batch in tokens.split(|token| token.kind == TokenKind::Separator) {
        let spans: Vec<Range<usize>> = tsql::batch_ranges(sql, batch)
            .into_iter()
            .map(|range| range.start + start..range.end + start)
            .map(|range| statement_span(sql, &tokens, range, dialect))
            .collect();
        let end = start + batch.len();
        let count = tokens
            .get(end)
            .map_or(1, |go| repeat_count(&sql[go.span.clone()]));
        out.extend(std::iter::repeat_n(spans, count).flatten());
        start = end + 1;
    }
    out
}

/// 에디터에 넣을 글자와 넣을 자리. [`insert_after_statement`]가 돌려준다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementInsertion {
    /// 넣을 자리(`sql` 안의 바이트 위치).
    pub at: usize,
    /// 넣을 글자. 앞 문장과 붙지 않게 줄바꿈과, 필요하면 `;`가 앞에 붙는다.
    pub text: String,
}

/// 커서가 있는 문장의 끝 뒤에 새 줄로 `statement`를 넣을 자리와 글자를 정한다.
///
/// - 커서가 있는 문장은 [`statements_to_run`]이 커서로 고르는 문장과 같다. 여러 줄짜리 문장 중간에
///   끼어 그 문장을 자르지 않는다.
/// - 그 문장이 `;`로 끝나면 `;` 뒤에 `"\n" + statement`를, 아니면 마지막 토큰 뒤에 `";\n" + statement`를
///   넣는다. 빈 줄은 문장 구분이 아니라서 `;` 없이 넣으면 앞 문장과 한 문장이 된다. 사용자가 쓴 글자는
///   바꾸지 않는다.
/// - T-SQL의 뷰·프로시저·함수·트리거는 배치 끝까지 본문이므로, 구분 줄이 없으면 `GO` 줄을 앞에 붙인다.
/// - 문장이 없으면(빈 글, 공백, 주석만 있음) 커서 자리에 넣는다. 커서 앞 글자가 줄바꿈이 아니면 앞에
///   줄바꿈을 붙인다. 줄 주석 뒤에 붙어 주석이 되지 않게 하려는 것이다.
/// - 커서가 글자 경계가 아니거나 `sql` 밖이면 글 끝을 커서로 본다.
///
/// 넣은 뒤 커서를 `at + text.len()`에 두면 [`statements_to_run`]이 넣은 문장을 고른다.
#[must_use]
pub fn insert_after_statement(
    sql: &str,
    cursor: usize,
    statement: &str,
    dialect: SqlDialect,
) -> StatementInsertion {
    let cursor = if sql.is_char_boundary(cursor) {
        cursor
    } else {
        sql.len()
    };
    let tokens = tokenize(sql, dialect);
    let areas = statement_areas(sql, &tokens, dialect);
    if let Some(area) = area_at(&areas, cursor) {
        let separator = match area.ending {
            Ending::Closed => "\n",
            Ending::Open => ";\n",
            Ending::OpenModule => "\nGO\n",
        };
        return StatementInsertion {
            at: area.end,
            text: format!("{separator}{statement}"),
        };
    }
    let needs_line = sql[..cursor]
        .chars()
        .next_back()
        .is_some_and(|ch| ch != '\n');
    StatementInsertion {
        at: cursor,
        text: if needs_line {
            format!("\n{statement}")
        } else {
            statement.to_owned()
        },
    }
}

/// 문장 하나의 영역. 커서로 문장을 고를 때 쓴다.
struct StatementArea {
    tokens: Range<usize>,
    /// 실행할 글([`statement_span`]).
    span: Range<usize>,
    /// 영역 끝. 문장이 `;`나 구분 줄(`GO`)로 끝나면 그 뒤, 아니면 `span.end`다.
    end: usize,
    /// 문장이 `;`나 구분 줄로 끝나는지.
    ending: Ending,
}

/// 문장 끝의 모양.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// `;`나 구분 줄로 끝난다.
    Closed,
    /// `;` 없이 끝난다(글 끝의 문장, 빈 줄로 나눈 T-SQL 문장).
    Open,
    /// 배치 끝까지 본문인 T-SQL 객체. `;`로 끝나지 않고 구분 줄이 있어야 끝난다.
    OpenModule,
}

/// 문장마다의 토큰 범위.
pub(crate) fn statement_token_ranges(
    sql: &str,
    tokens: &[Token],
    dialect: SqlDialect,
) -> Vec<Range<usize>> {
    statement_ranges(sql, tokens, dialect)
}

/// 커서가 있는 문장([`statements_to_run`]이 고르는 문장)의 토큰 범위.
pub(crate) fn statement_tokens_at(
    sql: &str,
    tokens: &[Token],
    cursor: usize,
    dialect: SqlDialect,
) -> Option<Range<usize>> {
    let areas = statement_areas(sql, tokens, dialect);
    area_at(&areas, cursor).map(|area| area.tokens.clone())
}

/// 문장마다의 영역. 나누기는 `;` 바로 앞에서 끊으므로 문장 다음 토큰이 그 `;`다.
fn statement_areas(sql: &str, tokens: &[Token], dialect: SqlDialect) -> Vec<StatementArea> {
    statement_ranges(sql, tokens, dialect)
        .into_iter()
        .map(|range| {
            let span = statement_span(sql, tokens, range.clone(), dialect);
            if tsql_module(sql, &tokens[range.clone()], dialect) {
                let go = next_separator(tokens, range.end);
                return StatementArea {
                    tokens: range,
                    end: go.map_or(span.end, |go| go.span.end),
                    ending: go.map_or(Ending::OpenModule, |_| Ending::Closed),
                    span,
                };
            }
            let is_end =
                |token: &&Token| matches!(token.kind, TokenKind::Semicolon | TokenKind::Separator);
            // T-SQL `MERGE`는 문장이 끝 `;`를 품는다.
            let inside = tokens[range.clone()]
                .last()
                .is_some_and(|token| is_end(&token));
            let after = tokens
                .get(range.end)
                .filter(|token| !inside && is_end(token));
            StatementArea {
                tokens: range,
                end: after.map_or(span.end, |token| token.span.end),
                ending: if inside || after.is_some() {
                    Ending::Closed
                } else {
                    Ending::Open
                },
                span,
            }
        })
        .collect()
}

/// 커서가 고르는 문장. 영역 안이면 그 문장이고, 두 영역에 걸치면 앞 문장이다. 문장 사이나 마지막 문장
/// 뒤면 바로 앞 문장, 첫 문장 앞이면 첫 문장이다.
fn area_at(areas: &[StatementArea], cursor: usize) -> Option<&StatementArea> {
    areas
        .iter()
        .find(|area| area.span.start <= cursor && cursor <= area.end)
        .or_else(|| areas.iter().rev().find(|area| area.end < cursor))
        .or_else(|| areas.first())
}

/// 클라이언트와 데이터를 주고받는 `COPY`(`FROM STDIN`, `TO STDOUT`)를 찾는다. 여러 문장이면 처음 찾은
/// 것이다. 서버 파일(`FROM '/경로'`)이나 `PROGRAM`은 `None`이다.
#[must_use]
pub fn client_copy(sql: &str, dialect: SqlDialect) -> Option<ClientCopy> {
    let tokens = tokenize(sql, dialect);
    statements(sql, &tokens, dialect)
        .into_iter()
        .find_map(|statement| Statement::new(sql, &code_tokens(statement), dialect).client_copy())
}

/// PostgreSQL `COPY … TO STDOUT` 문장이 보낼 줄의 모양. 처음 찾은 `COPY … TO STDOUT` 문장을 보고, 없으면 `None`이다.
///
/// 선택지는 새 문법(`WITH (FORMAT csv, HEADER)`)과 옛 문법(`WITH CSV HEADER`, `BINARY`)을 읽는다. 모르는 선택지가 있으면
/// [`CopyLayout::Lines`]다.
#[must_use]
pub fn copy_layout(sql: &str) -> Option<CopyLayout> {
    let dialect = SqlDialect::Postgres;
    let tokens = tokenize(sql, dialect);
    statements(sql, &tokens, dialect)
        .into_iter()
        .find_map(|statement| Statement::new(sql, &code_tokens(statement), dialect).copy_layout())
}

/// PostgreSQL `COPY … TO STDOUT`과 같은 열을 내는 조회. 드라이버가 열 이름을 얻으려고 준비만 한다. 처음 찾은
/// `COPY … TO STDOUT` 문장을 본다.
///
/// `COPY (쿼리) TO STDOUT`은 그 쿼리, `COPY t (a, b) TO STDOUT`은 `SELECT a, b FROM t`, `COPY t TO STDOUT`은
/// `SELECT * FROM t`다.
#[must_use]
pub fn copy_source_query(sql: &str) -> Option<String> {
    let dialect = SqlDialect::Postgres;
    let tokens = tokenize(sql, dialect);
    statements(sql, &tokens, dialect)
        .into_iter()
        .find_map(|statement| Statement::new(sql, &code_tokens(statement), dialect).copy_source())
}

/// 트랜잭션을 커밋하는 문장이면 `true`다. 첫 문장의 첫 단어로 본다.
///
/// `COMMIT`(`WORK`, `AND CHAIN` 등이 붙어도 된다)과 `END`다. MySQL 서버는 `END`를 커밋 문장으로 받지 않아 보지
/// 않는다. 2단계 커밋의 `COMMIT PREPARED`(PostgreSQL 서버)는 다른 문장이라 아니다. 드라이버는 서버가 커밋 대신
/// 롤백했다는 응답이 이 문장의 것일 때만
/// [`CommandOutcome::CommitRolledBack`](crate::CommandOutcome::CommitRolledBack)으로 알린다.
#[must_use]
pub fn is_commit(sql: &str, dialect: SqlDialect) -> bool {
    let tokens = tokenize(sql, dialect);
    statements(sql, &tokens, dialect)
        .first()
        .is_some_and(|statement| Statement::new(sql, &code_tokens(statement), dialect).is_commit())
}

/// 수동 커밋(#63)에서 트랜잭션 밖의 이 문장 앞에 `BEGIN`을 보낼지. 첫 문장의 앞 단어로 본다.
///
/// psql `AUTOCOMMIT off`와 같은 규칙이다. 트랜잭션 명령(`BEGIN`, `START`, `COMMIT`, `END`, `ROLLBACK`, `ABORT`,
/// `SAVEPOINT`, `RELEASE`, `PREPARE TRANSACTION`)과, 트랜잭션 블록 안에서 실행할 수 없는 문장은 붙이지 않는다.
/// 그런 문장은 수동 커밋에서도 바로 커밋된다.
/// - PostgreSQL: `VACUUM`, 대상 없는 `CLUSTER`, `CREATE`·`DROP DATABASE`, `CREATE`·`DROP TABLESPACE`,
///   `ALTER SYSTEM`, `DISCARD ALL`, `CREATE`·`DROP INDEX CONCURRENTLY`, `REINDEX`의 `CONCURRENTLY`·`DATABASE`·
///   `SYSTEM`, `CREATE`·`ALTER`·`DROP SUBSCRIPTION`
/// - SQLite: `VACUUM`
/// - MySQL 드라이버는 서버의 `autocommit`을, SQL Server 드라이버는 `IMPLICIT_TRANSACTIONS`를 쓰므로 부르지 않는다(트랜잭션
///   명령만 거짓이다).
///
/// 빈 문장과 주석만 있는 문장은 거짓이다.
#[must_use]
pub fn begins_implicitly(sql: &str, dialect: SqlDialect) -> bool {
    let tokens = tokenize(sql, dialect);
    statements(sql, &tokens, dialect)
        .first()
        .is_some_and(|statement| {
            Statement::new(sql, &code_tokens(statement), dialect).begins_implicitly()
        })
}

/// 확인을 받을 문장을 SQL에 나온 순서대로 찾는다.
#[must_use]
pub fn find_risks(sql: &str, dialect: SqlDialect) -> Vec<Risk> {
    let tokens = tokenize(sql, dialect);
    statements(sql, &tokens, dialect)
        .into_iter()
        .flat_map(|statement| Statement::new(sql, &code_tokens(statement), dialect).risks())
        .collect()
}

/// 모든 문장이 읽기 문장이면 `true`다. 문장이 없으면(빈 SQL, 주석만) `true`다.
///
/// 읽기 문장은 `INTO` 없는 `SELECT`, `VALUES`, `TABLE`, `SHOW`, 실행하지 않는 `EXPLAIN`, 이들을 본문으로
/// 하는 `WITH`, 그리고 테이블이나 읽기 쿼리를 내보내는 PostgreSQL `COPY … TO STDOUT`이다. 괄호 안에 `INSERT`·`UPDATE`·`DELETE`·`MERGE`가 있으면 읽기 문장이 아니다. 그 밖은 모두
/// 쓰기로 본다. `SELECT f()`는 읽기로 본다(함수 안은 알 수 없다).
#[must_use]
pub fn is_read_only_sql(sql: &str, dialect: SqlDialect) -> bool {
    let tokens = tokenize(sql, dialect);
    statements(sql, &tokens, dialect)
        .into_iter()
        .all(|statement| Statement::new(sql, &code_tokens(statement), dialect).is_read())
}

/// 읽기 전용 연결을 풀 수 있는 문장이 있으면 `true`다.
///
/// `SHOW`가 아닌 문장의 단어·식별자·문자열에 `transaction_read_only`가 들어 있거나(`SET …`,
/// `set_config(…)`), `READ WRITE`가 이어서 나오면(`BEGIN READ WRITE` 등) 그렇게 본다. T-SQL은 `ROLLBACK`과, 조회만 하는
/// 시스템 프로시저나 문자열로 바로 쓴 SQL이 아닌 `EXEC`다(`tsql` 모듈).
#[must_use]
pub fn lifts_read_only(sql: &str, dialect: SqlDialect) -> bool {
    let tokens = tokenize(sql, dialect);
    statements(sql, &tokens, dialect)
        .into_iter()
        .any(|statement| Statement::new(sql, &code_tokens(statement), dialect).lifts_read_only())
}

/// 최상위 `;`로 나눈 문장들. 빈 문장은 버린다.
fn statements<'t>(sql: &str, tokens: &'t [Token], dialect: SqlDialect) -> Vec<&'t [Token]> {
    statement_ranges(sql, tokens, dialect)
        .into_iter()
        .map(|range| &tokens[range])
        .collect()
}

/// 문장마다 토큰 위치 범위. 구분 줄(`GO`, `DELIMITER`)에서는 늘 나눈다. 괄호 안과 본문(PostgreSQL `BEGIN ATOMIC … END`,
/// MySQL 저장 프로그램과 SQLite 트리거의 `BEGIN … END`) 안의 `;`에서는 나누지 않는다. 빈 문장은 버린다.
fn statement_ranges(sql: &str, tokens: &[Token], dialect: SqlDialect) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for batch in tokens.split(|token| token.kind == TokenKind::Separator) {
        let ranges = match dialect {
            // `DuckDB`에는 `;`가 든 본문이 없다. 트리거의 본문도 문장 하나다.
            SqlDialect::Postgres | SqlDialect::DuckDb => postgres_statement_ranges(sql, batch),
            SqlDialect::MySql => mysql_statement_ranges(sql, batch),
            SqlDialect::Sqlite => sqlite_statement_ranges(sql, batch),
            SqlDialect::SqlServer => tsql::batch_ranges(sql, batch),
            SqlDialect::ClickHouse => clickhouse::statement_ranges(batch),
        };
        out.extend(
            ranges
                .into_iter()
                .map(|range| range.start + start..range.end + start),
        );
        start += batch.len() + 1;
    }
    out
}

/// PostgreSQL. `BEGIN ATOMIC … END` 본문 안의 `CASE … END`도 세어 본문의 `END`와 구분한다.
fn postgres_statement_ranges(sql: &str, tokens: &[Token]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut parens = 0_usize;
    let mut atomic = 0_usize;
    let mut cases = 0_usize;
    let mut start = 0;
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::LParen => parens += 1,
            TokenKind::RParen => parens = parens.saturating_sub(1),
            TokenKind::Semicolon if parens == 0 && atomic == 0 => {
                out.push(start..index);
                start = index + 1;
            }
            TokenKind::Word => {
                let after_begin = index
                    .checked_sub(1)
                    .is_some_and(|previous| tokens[previous].is_word(sql, "BEGIN"));
                if after_begin && token.is_word(sql, "ATOMIC") {
                    atomic += 1;
                } else if atomic > 0 && token.is_word(sql, "CASE") {
                    cases += 1;
                } else if atomic > 0 && token.is_word(sql, "END") {
                    if cases > 0 {
                        cases -= 1;
                    } else {
                        atomic -= 1;
                    }
                }
            }
            _ => {}
        }
    }
    out.push(start..tokens.len());
    out.retain(|range| !range.is_empty());
    out
}

/// 판별에 쓰는 토큰. 실행 주석의 여닫는 표시는 뺀다(안의 코드는 남는다).
fn code_tokens(tokens: &[Token]) -> Cow<'_, [Token]> {
    if tokens
        .iter()
        .any(|token| token.kind == TokenKind::ExecutableComment)
    {
        Cow::Owned(
            tokens
                .iter()
                .filter(|token| token.kind != TokenKind::ExecutableComment)
                .cloned()
                .collect(),
        )
    } else {
        Cow::Borrowed(tokens)
    }
}

/// 저장 프로그램을 만드는 문장에서 본문을 여는 `BEGIN` 앞에 오는 단어.
const PROGRAM_WORDS: [&str; 4] = ["PROCEDURE", "FUNCTION", "TRIGGER", "EVENT"];

/// 본문 안에서 `END` 뒤에 오면 본문 블록을 닫지 않는 단어(`END IF` 등). 이 블록을 여는 단어는 세지 않는다.
const UNCOUNTED_BLOCKS: [&str; 4] = ["IF", "LOOP", "WHILE", "REPEAT"];

/// MySQL. 본문은 객체 종류가 [`PROGRAM_WORDS`]인 `CREATE`·`ALTER` 문장([`creates_program`])의 괄호 밖 `BEGIN`,
/// 또는 문장을 시작하는 `BEGIN NOT ATOMIC`(MariaDB 익명 블록)이 연다. 문장을 시작하는 그냥 `BEGIN`은 트랜잭션
/// 시작이다. 본문 안에서는 `BEGIN`·`CASE`가 열고 `END`가 닫는다(`END CASE`는 한 번). `.` 뒤의 이름(`NEW.end`)은
/// 블록 단어가 아니다(#75).
fn mysql_statement_ranges(sql: &str, tokens: &[Token]) -> Vec<Range<usize>> {
    let is = |index: usize, word: &str| tokens.get(index).is_some_and(|t| t.is_word(sql, word));
    let mut out = Vec::new();
    let mut parens = 0_usize;
    let mut body = 0_usize;
    let mut program = false;
    let mut start = 0;
    // 문장의 첫 코드 토큰(실행 주석 표시는 건너뛴다).
    let mut lead = None;
    for (index, token) in tokens.iter().enumerate() {
        if lead.is_none()
            && !matches!(
                token.kind,
                TokenKind::ExecutableComment | TokenKind::Semicolon
            )
        {
            lead = Some(index);
        }
        let after_dot = index
            .checked_sub(1)
            .is_some_and(|previous| tokens[previous].kind == TokenKind::Dot);
        match token.kind {
            TokenKind::LParen => parens += 1,
            TokenKind::RParen => parens = parens.saturating_sub(1),
            TokenKind::Semicolon if parens == 0 && body == 0 => {
                out.push(start..index);
                start = index + 1;
                program = false;
                lead = None;
            }
            TokenKind::Word if body == 0 => {
                if lead == Some(index) && (is(index, "CREATE") || is(index, "ALTER")) {
                    program = creates_program(sql, &tokens[index + 1..]);
                }
                let anonymous =
                    lead == Some(index) && is(index + 1, "NOT") && is(index + 2, "ATOMIC");
                if token.is_word(sql, "BEGIN")
                    && parens == 0
                    && !after_dot
                    && (program || anonymous)
                {
                    body = 1;
                }
            }
            TokenKind::Word if after_dot => {}
            TokenKind::Word => {
                let after_end = index
                    .checked_sub(1)
                    .is_some_and(|previous| is(previous, "END"));
                if token.is_word(sql, "BEGIN") || (token.is_word(sql, "CASE") && !after_end) {
                    body += 1;
                } else if token.is_word(sql, "END")
                    && !UNCOUNTED_BLOCKS.iter().any(|word| is(index + 1, word))
                {
                    body -= 1;
                }
            }
            _ => {}
        }
    }
    out.push(start..tokens.len());
    out.retain(|range| !range.is_empty());
    out
}

/// `CREATE`·`ALTER` 다음(`after`) 객체 종류가 [`PROGRAM_WORDS`]인지. 저장 프로그램 앞에 붙는 말(`OR REPLACE`,
/// `AGGREGATE`, `DEFINER = 사용자`)은 건너뛴다. 실행 주석 표시(mysqldump의 `/*!50003 CREATE*/ /*!50017 DEFINER=…*/
/// /*!50003 TRIGGER`)도 건너뛴다. 종류 자리에 다른 말이 오면(`TABLE event`, 뷰에만 붙는 `ALGORITHM = …`·`SQL
/// SECURITY …`) 저장 프로그램이 아니다(#75).
fn creates_program(sql: &str, after: &[Token]) -> bool {
    let mut code = after
        .iter()
        .filter(|token| token.kind != TokenKind::ExecutableComment)
        .peekable();
    while let Some(token) = code.next() {
        if PROGRAM_WORDS.iter().any(|word| token.is_word(sql, word)) {
            return true;
        }
        if ["OR", "REPLACE", "AGGREGATE"]
            .iter()
            .any(|word| token.is_word(sql, word))
        {
            continue;
        }
        if token.is_word(sql, "DEFINER") {
            // `= 사용자`, 그리고 `@호스트`나 `()`(`CURRENT_USER()`).
            code.nth(1);
            if code.next_if(|t| &sql[t.span.clone()] == "@").is_some() {
                code.next();
            }
            if code.next_if(|t| t.kind == TokenKind::LParen).is_some() {
                code.next();
            }
            continue;
        }
        return false;
    }
    false
}

/// SQLite. `CREATE [TEMP|TEMPORARY] TRIGGER` 문장의 `BEGIN`이 본문을 열고, `;` 바로 뒤의 `END`가 닫는다. 본문의 문장은
/// 모두 `;`로 끝나야 하므로 `CASE … END`의 `END`와 섞이지 않는다. 문장을 시작하는 `BEGIN`은 트랜잭션 시작이다.
fn sqlite_statement_ranges(sql: &str, tokens: &[Token]) -> Vec<Range<usize>> {
    let is = |index: usize, word: &str| tokens.get(index).is_some_and(|t| t.is_word(sql, word));
    let creates_trigger = |start: usize| {
        let mut at = start;
        if is(at, "EXPLAIN") {
            at += 1;
            if is(at, "QUERY") && is(at + 1, "PLAN") {
                at += 2;
            }
        }
        let modifier = usize::from(is(at + 1, "TEMP") || is(at + 1, "TEMPORARY"));
        is(at, "CREATE") && is(at + 1 + modifier, "TRIGGER")
    };
    let mut out = Vec::new();
    let mut parens = 0_usize;
    let mut start = 0;
    let mut in_body = false;
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::LParen => parens += 1,
            TokenKind::RParen => parens = parens.saturating_sub(1),
            TokenKind::Semicolon if parens == 0 && !in_body => {
                out.push(start..index);
                start = index + 1;
            }
            TokenKind::Word if parens == 0 => {
                if in_body {
                    let after_semicolon = index
                        .checked_sub(1)
                        .is_some_and(|previous| tokens[previous].kind == TokenKind::Semicolon);
                    in_body = !(after_semicolon && token.is_word(sql, "END"));
                } else {
                    in_body = token.is_word(sql, "BEGIN") && creates_trigger(start);
                }
            }
            _ => {}
        }
    }
    out.push(start..tokens.len());
    out.retain(|range| !range.is_empty());
    out
}

/// 실행할 문장의 바이트 범위. 첫 토큰부터 마지막 토큰까지이고, T-SQL 모듈은 앞뒤 주석과 끝 `;`까지다
/// ([`split_statements`]).
fn statement_span(
    sql: &str,
    tokens: &[Token],
    range: Range<usize>,
    dialect: SqlDialect,
) -> Range<usize> {
    let span = byte_span(&tokens[range.clone()]);
    if !tsql_module(sql, &tokens[range.clone()], dialect) {
        return span;
    }
    // 모듈이 배치의 첫 문장이 아니면 서버가 거절한다. 그때 앞 주석은 앞 문장의 것일 수 있다.
    let start = match tokens[..range.start].last() {
        None => 0,
        // 구분 줄에 단 주석(`GO -- 다음은 p`)은 모듈의 것이 아니다.
        Some(before) if before.kind == TokenKind::Separator => {
            let line_end = sql[before.span.end..].find(['\r', '\n']);
            before.span.end + line_end.unwrap_or(0)
        }
        Some(_) => span.start,
    };
    let end = next_separator(tokens, range.end).map_or(sql.len(), |go| go.span.start);
    let text = &sql[start..end];
    // 파일에서 붙여 넣은 글의 첫 글자는 BOM일 수 있다.
    let blank = text.len()
        - text
            .trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
            .len();
    start + blank..start + text.trim_end().len()
}

/// 배치 끝까지 본문인 T-SQL 객체(뷰, 프로시저, 함수, 트리거)를 만드는 문장인지.
fn tsql_module(sql: &str, statement: &[Token], dialect: SqlDialect) -> bool {
    dialect == SqlDialect::SqlServer && tsql::creates_module(sql, statement)
}

/// `index`나 그 뒤의 첫 구분 줄.
fn next_separator(tokens: &[Token], index: usize) -> Option<&Token> {
    tokens[index..]
        .iter()
        .find(|token| token.kind == TokenKind::Separator)
}

/// 토큰들의 바이트 범위. 첫 토큰 시작부터 마지막 토큰 끝까지다.
fn byte_span(tokens: &[Token]) -> Range<usize> {
    let start = tokens.first().map_or(0, |t| t.span.start);
    let end = tokens.last().map_or(0, |t| t.span.end);
    start..end
}

/// `DROP` 뒤에서 객체 종류로 보고 건너뛰는 단어.
const DROP_KIND_WORDS: [&str; 20] = [
    "TABLE",
    "VIEW",
    "MATERIALIZED",
    "INDEX",
    "SCHEMA",
    "DATABASE",
    "SEQUENCE",
    "FUNCTION",
    "PROCEDURE",
    "TYPE",
    "DOMAIN",
    "EXTENSION",
    "TRIGGER",
    "ROLE",
    "USER",
    "FOREIGN",
    "UNLOGGED",
    "CONCURRENTLY",
    "IF",
    "EXISTS",
];

/// MySQL 방언에서 `DROP` 뒤에 더 오는 객체 종류 단어.
const MYSQL_DROP_KIND_WORDS: [&str; 4] = ["TEMPORARY", "EVENT", "TABLESPACE", "SERVER"];

/// `ALTER TABLE … DROP` 뒤에 오면 열 삭제가 아닌 단어.
const NOT_COLUMN_DROP: [&str; 5] = ["CONSTRAINT", "DEFAULT", "NOT", "IDENTITY", "EXPRESSION"];

/// MySQL 방언에서 `ALTER TABLE … DROP` 뒤에 더 오는, 열 삭제가 아닌 단어. `PARTITION`은 따로 `Drop`으로 본다.
const MYSQL_NOT_COLUMN_DROP: [&str; 8] = [
    "INDEX",
    "KEY",
    "PRIMARY",
    "FOREIGN",
    "CHECK",
    "PARTITION",
    "SYSTEM",
    "PERIOD",
];

/// `SQLite`와 `DuckDB` 방언에서 `ALTER TABLE … DROP` 뒤에 오면 열 삭제가 아닌 단어. 다른 방언의 단어(`IDENTITY` 등)는 이 방언에서 열
/// 이름이 될 수 있어 따로 둔다. 셋 다 예약어라 따옴표 없는 열 이름이 될 수 없다.
const SQLITE_NOT_COLUMN_DROP: [&str; 3] = ["CONSTRAINT", "DEFAULT", "NOT"];

/// 값을 넣지 않고 부르면 무언가를 실행하는 SQLite `PRAGMA`. 그 밖의 `PRAGMA`는 이름만 쓰면 설정이나 상태를 읽는다.
const SQLITE_ACTION_PRAGMAS: [&str; 4] = [
    "incremental_vacuum",
    "optimize",
    "shrink_memory",
    "wal_checkpoint",
];

/// 괄호로 넣은 값이 조회할 대상인 SQLite `PRAGMA`. 그 밖의 `PRAGMA`에 넣은 값은 설정을 바꾼다.
const SQLITE_QUERY_PRAGMAS: [&str; 10] = [
    "foreign_key_check",
    "foreign_key_list",
    "index_info",
    "index_list",
    "index_xinfo",
    "integrity_check",
    "quick_check",
    "table_info",
    "table_list",
    "table_xinfo",
];

/// MySQL `UPDATE`·`DELETE` 뒤 대상 이름 앞에 올 수 있는 수식어.
const MYSQL_DML_MODIFIERS: [&str; 3] = ["LOW_PRIORITY", "QUICK", "IGNORE"];

/// 본문이 될 수 있는 첫 단어. `WITH` 뒤 본문 문장을 찾을 때 쓴다.
const MAIN_STATEMENT_WORDS: [&str; 7] = [
    "SELECT", "INSERT", "UPDATE", "DELETE", "MERGE", "VALUES", "TABLE",
];

/// `EXPLAIN`을 실행하게 하는 옵션. PostgreSQL 서버는 영국식 철자도 받는다.
const ANALYZE_WORDS: [&str; 2] = ["ANALYZE", "ANALYSE"];

/// 괄호 안에서 시작하면 쓰기인 단어.
const WRITE_WORDS: [&str; 4] = ["INSERT", "UPDATE", "DELETE", "MERGE"];

/// 문장 하나. `close[i]`는 `i`번째 토큰이 `(`일 때 짝인 `)`의 위치(없으면 문장 끝)다.
struct Statement<'a> {
    sql: &'a str,
    tokens: &'a [Token],
    close: Vec<usize>,
    dialect: SqlDialect,
}

impl<'a> Statement<'a> {
    fn new(sql: &'a str, tokens: &'a [Token], dialect: SqlDialect) -> Self {
        let mut close = vec![tokens.len(); tokens.len()];
        let mut open = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            match token.kind {
                TokenKind::LParen => open.push(index),
                TokenKind::RParen => {
                    if let Some(start) = open.pop() {
                        close[start] = index;
                    }
                }
                _ => {}
            }
        }
        Self {
            sql,
            tokens,
            close,
            dialect,
        }
    }

    fn is(&self, index: usize, word: &str) -> bool {
        self.tokens
            .get(index)
            .is_some_and(|token| token.is_word(self.sql, word))
    }

    fn is_any(&self, index: usize, words: &[&str]) -> bool {
        words.iter().any(|word| self.is(index, word))
    }

    fn text(&self, token: &Token) -> &'a str {
        &self.sql[token.span.clone()]
    }

    /// 문장 전체의 바이트 범위.
    fn range(&self) -> Range<usize> {
        byte_span(self.tokens)
    }

    /// `COPY` 문장이면, 같은 깊이(괄호 밖)에서 `FROM STDIN`이나 `TO STDOUT`을 찾는다.
    fn client_copy(&self) -> Option<ClientCopy> {
        if self.dialect != SqlDialect::Postgres || !self.is(0, "COPY") {
            return None;
        }
        let mut previous = None;
        for index in self.same_depth(1, self.tokens.len()) {
            if let Some(previous) = previous {
                if self.is(previous, "FROM") && self.is(index, "STDIN") {
                    return Some(ClientCopy::FromStdin);
                }
                if self.is(previous, "TO") && self.is(index, "STDOUT") {
                    return Some(match self.copy_layout() {
                        Some(CopyLayout::Binary) => ClientCopy::BinaryToStdout,
                        Some(CopyLayout::OtherEncoding) => ClientCopy::OtherEncodingToStdout,
                        _ => ClientCopy::ToStdout,
                    });
                }
            }
            previous = Some(index);
        }
        None
    }

    /// 수동 커밋에서 앞에 `BEGIN`을 붙일 문장인지([`begins_implicitly`]).
    fn begins_implicitly(&self) -> bool {
        if self.tokens.is_empty() {
            return false;
        }
        let transaction_word = self.is_any(
            0,
            &[
                "BEGIN",
                "START",
                "COMMIT",
                "END",
                "ROLLBACK",
                "ABORT",
                "SAVEPOINT",
                "RELEASE",
            ],
        ) || (self.is(0, "PREPARE") && self.is(1, "TRANSACTION"));
        if transaction_word {
            return false;
        }
        match self.dialect {
            SqlDialect::Postgres => !self.postgres_outside_block(),
            // `ATTACH`·`DETACH`와 `PRAGMA journal_mode`는 트랜잭션 안에서 에러가 나고, `PRAGMA foreign_keys`는 아무 일도
            // 하지 않는다(최종 검토). 그래서 `PRAGMA`는 모두 트랜잭션 없이 실행한다.
            SqlDialect::Sqlite => !self.is_any(0, &["VACUUM", "ATTACH", "DETACH", "PRAGMA"]),
            // `DuckDB`는 `CHECKPOINT`, `VACUUM`, `ATTACH`, `PRAGMA`도 트랜잭션 안에서 된다.
            SqlDialect::MySql | SqlDialect::SqlServer | SqlDialect::DuckDb => true,
            SqlDialect::ClickHouse => false,
        }
    }

    /// PostgreSQL 서버에서 트랜잭션 블록 안에 둘 수 없는 문장인지.
    fn postgres_outside_block(&self) -> bool {
        // 같은 깊이의 앞 몇 단어 안의 `CONCURRENTLY`(`CREATE UNIQUE INDEX CONCURRENTLY`, `REINDEX (VERBOSE, TABLESPACE x)
        // TABLE CONCURRENTLY`). 괄호 묶음은 한 단어로 센다.
        let concurrently = self
            .same_depth(1, self.tokens.len())
            .take(4)
            .any(|index| self.is(index, "CONCURRENTLY"));
        if self.is(0, "VACUUM") || (self.is(0, "ALTER") && self.is(1, "SYSTEM")) {
            return true;
        }
        if self.is(0, "DISCARD") && self.is(1, "ALL") {
            return true;
        }
        // 대상 없는 `CLUSTER`(`CLUSTER`, `CLUSTER VERBOSE`, `CLUSTER (VERBOSE)`)만 블록 밖이다.
        if self.is(0, "CLUSTER")
            && self.same_depth(1, self.tokens.len()).all(|index| {
                self.is(index, "VERBOSE") || self.tokens[index].kind == TokenKind::LParen
            })
        {
            return true;
        }
        if self.is_any(0, &["CREATE", "DROP"]) && self.is_any(1, &["DATABASE", "TABLESPACE"]) {
            return true;
        }
        if self.is_any(0, &["CREATE", "ALTER", "DROP"]) && self.is(1, "SUBSCRIPTION") {
            return true;
        }
        if self.is_any(0, &["CREATE", "DROP"]) && concurrently {
            return true;
        }
        self.is(0, "REINDEX")
            && (concurrently || (1..4).any(|index| self.is_any(index, &["DATABASE", "SYSTEM"])))
    }

    /// 커밋 문장인지([`is_commit`]). MySQL 서버에서 문장 처음의 `END`는 저장 프로그램 본문 밖에서 쓸 수 없다.
    fn is_commit(&self) -> bool {
        let end = match self.dialect {
            SqlDialect::Postgres | SqlDialect::Sqlite | SqlDialect::DuckDb => self.is(0, "END"),
            SqlDialect::MySql | SqlDialect::SqlServer | SqlDialect::ClickHouse => false,
        };
        end || (self.is(0, "COMMIT") && !self.is(1, "PREPARED"))
    }

    /// `from`부터 `end` 앞까지, `from`과 같은 깊이의 토큰 위치들. 괄호 묶음은 건너뛴다.
    fn same_depth(&self, from: usize, end: usize) -> impl Iterator<Item = usize> + '_ {
        let mut index = from;
        std::iter::from_fn(move || {
            if index >= end {
                return None;
            }
            let current = index;
            index = match self.tokens[current].kind {
                TokenKind::LParen => self.close[current] + 1,
                _ => current + 1,
            };
            Some(current)
        })
    }

    /// 판정 규칙을 적용할 시작점과 그 범위의 끝: 문장의 처음, 그리고 `UPDATE`·`DELETE`·`WITH`로
    /// 시작하는 괄호 묶음(CTE 본문, `COPY (…)`).
    fn starts(&self) -> Vec<(usize, usize)> {
        let mut starts = vec![(0, self.tokens.len())];
        for (index, token) in self.tokens.iter().enumerate() {
            if token.kind == TokenKind::LParen
                && self.is_any(index + 1, &["UPDATE", "DELETE", "WITH"])
            {
                starts.push((index + 1, self.close[index]));
            }
        }
        starts
    }

    fn risks(&self) -> Vec<Risk> {
        let found = match self.dialect {
            SqlDialect::SqlServer => tsql::risks(self),
            SqlDialect::ClickHouse => clickhouse::risks(self),
            SqlDialect::Postgres | SqlDialect::MySql | SqlDialect::Sqlite | SqlDialect::DuckDb => {
                self.starts()
                    .into_iter()
                    .filter_map(|(start, end)| self.risk_at(start, end))
                    .collect()
            }
        };
        found
            .into_iter()
            .map(|found| Risk {
                kind: found.kind,
                statement: self.range(),
                at: found.at,
                target: found.target,
            })
            .collect()
    }

    /// `index` 토큰의 SQL 안 바이트 위치.
    fn byte_at(&self, index: usize) -> usize {
        self.tokens[index].span.start
    }

    /// `start`에서 시작하는 문장(범위 끝 `end`)의 판정. T-SQL과 `ClickHouse`는 저마다의 모듈이 본다.
    fn risk_at(&self, start: usize, end: usize) -> Option<Found> {
        let mysql = self.dialect == SqlDialect::MySql;
        if mysql && self.is(start, "PREPARE") {
            return self.prepared_risk(start, end);
        }
        let start = self.effective_start(start, end)?;
        if self.is(start, "UPDATE") || self.is(start, "DELETE") {
            let has_where = self
                .same_depth(start + 1, end)
                .any(|index| self.is(index, "WHERE"));
            if has_where {
                return None;
            }
            let modifiers = match self.dialect {
                SqlDialect::Postgres
                | SqlDialect::SqlServer
                | SqlDialect::ClickHouse
                | SqlDialect::DuckDb => 0,
                SqlDialect::MySql => (start + 1..end)
                    .take_while(|&index| self.is_any(index, &MYSQL_DML_MODIFIERS))
                    .count(),
                // `UPDATE OR IGNORE t`
                SqlDialect::Sqlite => 2 * usize::from(self.is(start + 1, "OR")),
            };
            let after = start + 1 + modifiers;
            let (kind, name_at) = if self.is(start, "UPDATE") {
                (RiskKind::UpdateWithoutWhere, after)
            } else {
                (
                    RiskKind::DeleteWithoutWhere,
                    after + usize::from(self.is(after, "FROM")),
                )
            };
            return Some(Found {
                kind,
                at: self.byte_at(start),
                target: self.name_after_skipping(name_at, &["ONLY"]),
            });
        }
        if self.is(start, "TRUNCATE") {
            return Some(Found {
                kind: RiskKind::Truncate,
                at: self.byte_at(start),
                target: self.name_after_skipping(start + 1, &["TABLE", "ONLY"]),
            });
        }
        if self.is(start, "DROP") {
            if mysql && self.is(start + 1, "PREPARE") {
                return None;
            }
            let skipped = (start + 1..end)
                .take_while(|&index| self.is_drop_kind(index))
                .count();
            let target = (skipped > 0)
                .then(|| self.name_at(start + 1 + skipped))
                .flatten();
            return Some(Found {
                kind: RiskKind::Drop,
                at: self.byte_at(start),
                target,
            });
        }
        if self.is(start, "ALTER") && self.is(start + 1, "TABLE") {
            let target = || self.name_after_skipping(start + 2, &["IF", "EXISTS", "ONLY"]);
            if let Some(drop) = self.column_drop(start + 2, end) {
                return Some(Found {
                    kind: RiskKind::DropColumn,
                    at: self.byte_at(drop),
                    target: target(),
                });
            }
            // MySQL 파티션 지우기·비우기(`DROP PARTITION`, `TRUNCATE PARTITION`).
            let partition = self.same_depth(start + 2, end).find(|&index| {
                mysql
                    && self.is_any(index, &["DROP", "TRUNCATE"])
                    && self.is(index + 1, "PARTITION")
            })?;
            let kind = if self.is(partition, "DROP") {
                RiskKind::Drop
            } else {
                RiskKind::Truncate
            };
            return Some(Found {
                kind,
                at: self.byte_at(partition),
                target: target(),
            });
        }
        if self.dialect == SqlDialect::Postgres
            && self.is(start, "DO")
            && self.do_body_writes(start + 1, end)
        {
            return Some(Found {
                kind: RiskKind::DoBlock,
                at: self.byte_at(start),
                target: None,
            });
        }
        None
    }

    /// `DROP` 뒤에서 이름 앞에 오는 단어인지.
    fn is_drop_kind(&self, index: usize) -> bool {
        let own: &[&str] = match self.dialect {
            SqlDialect::MySql => &MYSQL_DROP_KIND_WORDS,
            SqlDialect::DuckDb => &duckdb::DROP_KIND_WORDS,
            _ => &[],
        };
        self.is_any(index, &DROP_KIND_WORDS) || self.is_any(index, own)
    }

    /// 앞에 붙은 `WITH`, `EXPLAIN ANALYZE`, `PREPARE … AS`를 건너뛴 실제 문장의 시작. `EXPLAIN`이
    /// 실행하지 않으면(`ANALYZE` 없음) `None`이다.
    fn effective_start(&self, start: usize, end: usize) -> Option<usize> {
        if self.dialect == SqlDialect::MySql
            && let Some(next) = self.mariadb_analyze(start, end)
        {
            return self.effective_start(next, end);
        }
        if self.is(start, "WITH") {
            let main = self.with_main(start + 1, end)?;
            return self.effective_start(main, end);
        }
        if self.is_explain(start) {
            let (analyze, next) = self.explain_options(start + 1, end);
            return if analyze {
                self.effective_start(next, end)
            } else {
                None
            };
        }
        if matches!(self.dialect, SqlDialect::Postgres | SqlDialect::DuckDb)
            && self.is(start, "PREPARE")
        {
            let as_at = self
                .same_depth(start + 1, end)
                .find(|&index| self.is(index, "AS"))?;
            return self.effective_start(as_at + 1, end);
        }
        Some(start)
    }

    /// `WITH` 절 뒤의 본문 문장 시작: 같은 깊이에서 `)` 뒤에 처음 나오는 본문 단어. 쉼표 바로 뒤의 단어는 CTE 이름이다
    /// (`merge`는 예약어가 아니라 이름이 될 수 있다).
    fn with_main(&self, from: usize, end: usize) -> Option<usize> {
        if self.dialect == SqlDialect::ClickHouse {
            return clickhouse::with_main(self, from, end);
        }
        let mut seen_group = false;
        let mut after_comma = false;
        for index in self.same_depth(from, end) {
            let kind = &self.tokens[index].kind;
            if *kind == TokenKind::LParen {
                seen_group = true;
            } else if seen_group
                && !after_comma
                && (self.is_any(index, &MAIN_STATEMENT_WORDS)
                    || (self.dialect == SqlDialect::DuckDb
                        && self.is_any(index, &duckdb::MAIN_STATEMENT_WORDS)))
            {
                return Some(index);
            }
            after_comma = *kind == TokenKind::Comma;
        }
        None
    }

    /// `index`가 `EXPLAIN`인지. MySQL 방언에서는 `DESCRIBE`·`DESC`가 `EXPLAIN`과 같은 낱말이라
    /// (`DESC ANALYZE DELETE …`는 실행한다) 같이 본다. 뒤가 옵션이 아니면(`DESC t`) 실행하지 않는다.
    fn is_explain(&self, index: usize) -> bool {
        self.is(index, "EXPLAIN")
            || (self.dialect == SqlDialect::MySql && self.is_any(index, &["DESCRIBE", "DESC"]))
    }

    /// `EXPLAIN` 옵션을 읽고 (실행하는지, 옵션 다음 위치)를 돌려준다. `ANALYZE false`·`off`·`0`은 실행하지
    /// 않는다. SQLite `EXPLAIN`에는 실행하는 옵션이 없다(`EXPLAIN ANALYZE t`는 `ANALYZE t`의 설명이다). `DuckDB`는 `ANALYZE false`도
    /// 실행한다.
    fn explain_options(&self, from: usize, end: usize) -> (bool, usize) {
        if self.dialect == SqlDialect::Sqlite {
            return (false, from);
        }
        if self.dialect == SqlDialect::ClickHouse {
            return clickhouse::explain_options(self, from);
        }
        let mut analyze = false;
        let mut index = from;
        while index < end {
            if let Some(next) = self.mysql_format_option(index) {
                index = next;
            } else if self.dialect == SqlDialect::MySql
                && self.is_any(index, &["EXTENDED", "PARTITIONS"])
            {
                index += 1;
            } else if self.is_any(index, &ANALYZE_WORDS) || self.is(index, "VERBOSE") {
                analyze |= self.is_any(index, &ANALYZE_WORDS);
                index += 1;
            } else if self.tokens[index].kind == TokenKind::LParen {
                let close = self.close[index];
                analyze |= (index + 1..close).any(|at| {
                    self.is_any(at, &ANALYZE_WORDS)
                        && (self.dialect == SqlDialect::DuckDb
                            || (!self.is_any(at + 1, &["FALSE", "OFF"])
                                && self.tokens.get(at + 1).is_none_or(|t| self.text(t) != "0")))
                });
                index = close + 1;
            } else {
                break;
            }
        }
        (analyze, index)
    }

    /// MySQL `FORMAT = 이름` 옵션이 `index`에서 시작하면 그 다음 위치.
    fn mysql_format_option(&self, index: usize) -> Option<usize> {
        let equals = self
            .tokens
            .get(index + 1)
            .is_some_and(|token| self.text(token) == "=");
        (self.dialect == SqlDialect::MySql && self.is(index, "FORMAT") && equals)
            .then_some(index + 3)
    }

    /// MariaDB 서버의 `ANALYZE [FORMAT = …] 문장`은 문장을 실행하고 실행 통계를 보인다. 그 문장의 시작 위치.
    /// `ANALYZE TABLE`(통계 갱신)은 `None`이다.
    fn mariadb_analyze(&self, start: usize, end: usize) -> Option<usize> {
        if !self.is(start, "ANALYZE")
            || self.is_any(start + 1, &["TABLE", "NO_WRITE_TO_BINLOG", "LOCAL"])
        {
            return None;
        }
        let next = self.mysql_format_option(start + 1).unwrap_or(start + 1);
        (next < end).then_some(next)
    }

    /// MySQL `PREPARE 이름 FROM '문장'`이면 그 문자열 안의 문장을 판별한다. 변수(`FROM @sql`)는 알 수 없다.
    fn prepared_risk(&self, start: usize, end: usize) -> Option<Found> {
        let from = self
            .same_depth(start + 1, end)
            .find(|&index| self.is(index, "FROM"))?;
        let TokenKind::Str { body } = &self.tokens.get(from + 1)?.kind else {
            return None;
        };
        find_risks(&self.sql[body.clone()], self.dialect)
            .into_iter()
            .next()
            .map(|risk| Found {
                kind: risk.kind,
                at: body.start + risk.at,
                target: risk.target,
            })
    }

    /// `ALTER TABLE` 뒤 같은 깊이에서 열을 지우는 `DROP`의 위치.
    fn column_drop(&self, from: usize, end: usize) -> Option<usize> {
        let not_column = |index: usize| match self.dialect {
            SqlDialect::Postgres | SqlDialect::SqlServer | SqlDialect::ClickHouse => {
                self.is_any(index, &NOT_COLUMN_DROP)
            }
            SqlDialect::MySql => {
                self.is_any(index, &NOT_COLUMN_DROP) || self.is_any(index, &MYSQL_NOT_COLUMN_DROP)
            }
            SqlDialect::Sqlite | SqlDialect::DuckDb => self.is_any(index, &SQLITE_NOT_COLUMN_DROP),
        };
        // SQLite 문법은 이름 자리에 작은따옴표 문자열도 받는다.
        let is_name = |token: &Token| {
            token.is_name()
                || (self.dialect == SqlDialect::Sqlite
                    && matches!(token.kind, TokenKind::Str { .. }))
        };
        self.same_depth(from, end).find(|&index| {
            self.is(index, "DROP")
                && self.tokens.get(index + 1).is_some_and(is_name)
                && !not_column(index + 1)
        })
    }

    /// `DO` 본문 문자열에 `UPDATE`·`DELETE`·`DROP`·`TRUNCATE` 단어가 있는지.
    fn do_body_writes(&self, from: usize, end: usize) -> bool {
        self.tokens[from.min(end)..end]
            .iter()
            .any(|token| match &token.kind {
                TokenKind::Str { body } => mentions_write(&self.sql[body.clone()], self.dialect),
                _ => false,
            })
    }

    /// `index`부터 `skip` 단어를 건너뛴 뒤의 이름.
    fn name_after_skipping(&self, index: usize, skip: &[&str]) -> Option<String> {
        let skipped = (index..self.tokens.len())
            .take_while(|&at| self.is_any(at, skip))
            .count();
        self.name_at(index + skipped)
    }

    /// `index`에서 시작하는, 점으로 이은 이름(`a`, `a.b`, `"A".b`)을 쓴 그대로.
    fn name_at(&self, index: usize) -> Option<String> {
        let first = self.tokens.get(index).filter(|t| t.is_name())?;
        let mut last = first;
        let mut at = index + 1;
        while self
            .tokens
            .get(at)
            .is_some_and(|t| t.kind == TokenKind::Dot)
            && let Some(next) = self.tokens.get(at + 1).filter(|t| t.is_name())
        {
            last = next;
            at += 2;
        }
        Some(self.sql[first.span.start..last.span.end].to_owned())
    }

    fn is_read(&self) -> bool {
        if self.dialect == SqlDialect::SqlServer {
            return tsql::is_read(self);
        }
        if self.dialect == SqlDialect::ClickHouse {
            return clickhouse::is_read(self);
        }
        let writes_in_group = self.tokens.iter().enumerate().any(|(index, token)| {
            token.kind == TokenKind::LParen && self.is_any(index + 1, &WRITE_WORDS)
        });
        if writes_in_group {
            return false;
        }
        self.is_read_at(0, self.tokens.len())
    }

    fn is_read_at(&self, start: usize, end: usize) -> bool {
        if self.dialect == SqlDialect::MySql
            && let Some(next) = self.mariadb_analyze(start, end)
        {
            return self.is_read_at(next, end);
        }
        if self.is(start, "WITH") {
            return self
                .with_main(start + 1, end)
                .is_some_and(|main| self.is_read_at(main, end));
        }
        if self.is_explain(start) {
            let (analyze, next) = self.explain_options(start + 1, end);
            return !analyze || self.is_read_at(next, end);
        }
        if self.dialect == SqlDialect::DuckDb
            && let Some(reads) = duckdb::reads_at(self, start, end)
        {
            return reads;
        }
        if self.is(start, "SELECT") {
            return !self
                .same_depth(start + 1, end)
                .any(|index| self.is(index, "INTO"));
        }
        if self.dialect == SqlDialect::Sqlite && self.is(start, "PRAGMA") {
            return self.sqlite_pragma_reads(start + 1, end);
        }
        if start == 0 && self.is(0, "COPY") {
            return self.copy_reads();
        }
        self.is_any(start, &["VALUES", "TABLE", "SHOW"])
    }

    /// SQLite `PRAGMA` 뒤(`[스키마.]이름 …`)가 조회인지. 값을 넣으면 [`SQLITE_QUERY_PRAGMAS`]만 조회다. 따옴표로 쓴 이름은
    /// 쓰기로 본다.
    fn sqlite_pragma_reads(&self, from: usize, end: usize) -> bool {
        let kind = |index: usize| self.tokens.get(index).map(|token| &token.kind);
        let name = if kind(from + 1) == Some(&TokenKind::Dot) {
            from + 2
        } else {
            from
        };
        if kind(name) != Some(&TokenKind::Word) {
            return false;
        }
        if name + 1 >= end {
            return !self.is_any(name, &SQLITE_ACTION_PRAGMAS);
        }
        kind(name + 1) == Some(&TokenKind::LParen) && self.is_any(name, &SQLITE_QUERY_PRAGMAS)
    }

    fn lifts_read_only(&self) -> bool {
        if self.dialect == SqlDialect::SqlServer {
            return tsql::lifts(self);
        }
        // SQLite는 파일을 읽기 전용으로 열고 ClickHouse는 요청마다 읽기 전용을 걸어서 SQL로 풀 길이 없다.
        if matches!(
            self.dialect,
            SqlDialect::Sqlite | SqlDialect::ClickHouse | SqlDialect::DuckDb
        ) || self.is(0, "SHOW")
        {
            return false;
        }
        let read_write = (0..self.tokens.len())
            .any(|index| self.is(index, "READ") && self.is(index + 1, "WRITE"));
        if self.dialect == SqlDialect::MySql {
            return read_write || self.mysql_sets_read_only();
        }
        let mentions_setting = self.tokens.iter().any(|token| {
            let text = match &token.kind {
                TokenKind::Str { body } => &self.sql[body.clone()],
                TokenKind::Word | TokenKind::QuotedIdent => self.text(token),
                _ => return false,
            };
            contains_ignore_ascii_case(text, "transaction_read_only")
        });
        mentions_setting || read_write
    }

    /// MySQL 서버에서 시스템 변수는 `SET`으로만 바뀐다. `SET`이 있는 문장에 `transaction_read_only`나
    /// `tx_read_only`가 나오거나, 문자열(`PREPARE … FROM '…'`) 안이 그런 문장이면 참이다.
    fn mysql_sets_read_only(&self) -> bool {
        let has_set = self
            .tokens
            .iter()
            .any(|token| token.is_word(self.sql, "SET"));
        let names_setting = self.tokens.iter().any(|token| {
            matches!(token.kind, TokenKind::Word | TokenKind::QuotedIdent)
                && ["transaction_read_only", "tx_read_only"]
                    .iter()
                    .any(|name| contains_ignore_ascii_case(self.text(token), name))
        });
        let in_string = self.tokens.iter().any(|token| match &token.kind {
            TokenKind::Str { body } => lifts_read_only(&self.sql[body.clone()], self.dialect),
            _ => false,
        });
        (has_set && names_setting) || in_string
    }
}

/// `DO` 본문(PL/pgSQL)에 쓰기 단어가 있는지. 본문 안의 문자열·달러 따옴표도 들여다본다. 동적 SQL
/// (`EXECUTE 'DROP TABLE ' || …`, `EXECUTE format('TRUNCATE %I', …)`)이 흔한 모양이기 때문이다.
fn mentions_write(body: &str, dialect: SqlDialect) -> bool {
    tokenize(body, dialect)
        .iter()
        .any(|token| match &token.kind {
            TokenKind::Word => ["UPDATE", "DELETE", "DROP", "TRUNCATE"]
                .iter()
                .any(|word| token.is_word(body, word)),
            TokenKind::Str { body: inner } => mentions_write(&body[inner.clone()], dialect),
            _ => false,
        })
}

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod mysql_tests;

#[cfg(test)]
mod sqlite_tests;

#[cfg(test)]
mod sqlserver_tests;

#[cfg(test)]
mod clickhouse_tests;
#[cfg(test)]
mod duckdb_tests;

#[cfg(test)]
mod copy_tests;

#[cfg(test)]
mod server_view_tests;

#[cfg(test)]
mod secrets_tests;
