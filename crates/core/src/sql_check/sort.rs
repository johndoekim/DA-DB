//! 서버에서 정렬(#82): 결과를 낸 문장을 감싸 `ORDER BY`를 붙인 글을 만든다.
//!
//! 받은 행만 정렬하는 화면 정렬과 달리 DB가 전체 행을 정렬한다. 글자 순서는 DB의 콜레이션을 따른다.

use super::lexer::{TokenKind, tokenize};
use super::{SqlDialect, Statement, byte_span, code_tokens, statements};
use crate::result::{ColumnInfo, SortDirection};

/// 감싼 조회의 별칭.
const ALIAS: &str = "dadb_sorted";

/// 결과를 낸 `statement`를 감싸 `col`번째 결과 열(0부터)로 정렬하는 글. 감쌀 수 없으면 `None`이다.
///
/// 감싸는 문장은 문장 하나인 읽기 문장 중 `SELECT`, `VALUES`, `TABLE`과 이들을 본문으로 하는 `WITH`다. `SELECT … INTO`,
/// 행을 잠그는 `FOR UPDATE`·`FOR SHARE`(MySQL `LOCK IN SHARE MODE`), 괄호 안의 쓰기, `EXPLAIN`·`SHOW`·`PRAGMA`는
/// 감싸지 않는다. MySQL 서버는 감싼 조회의 열 이름이 겹치면 거절하므로(대소문자 무시) 그때도 `None`이다.
///
/// T-SQL은 감싸지 않는다. 감싼 조회 안에 `ORDER BY`를 쓸 수 없고 이름 없는 열과 겹친 이름도 거절한다.
///
/// 열은 이름이 아니라 번호로 고른다(`ORDER BY 2`). 이름이 겹치거나 없는 열도 정렬할 수 있다. NULL 순서는 DB 기본값이다.
#[must_use]
pub fn server_sort_sql(
    statement: &str,
    dialect: SqlDialect,
    columns: &[ColumnInfo],
    col: usize,
    direction: SortDirection,
) -> Option<String> {
    if col >= columns.len() {
        return None;
    }
    if dialect == SqlDialect::SqlServer
        || (dialect == SqlDialect::MySql && has_duplicate_names(columns))
    {
        return None;
    }
    let tokens = tokenize(statement, dialect);
    let [raw] = statements(statement, &tokens, dialect)[..] else {
        return None;
    };
    let code = code_tokens(raw);
    if !Statement::new(statement, &code, dialect).sorts_on_server() {
        return None;
    }
    // 실행 주석(`/*! … */`)의 닫는 표시까지 넣으려고 거르기 전 토큰으로 범위를 정한다. 끝 줄 주석이 `)`를 삼키지 않게
    // 줄을 바꾼다.
    let body = &statement[byte_span(raw)];
    let order = match direction {
        SortDirection::Ascending => "ASC",
        SortDirection::Descending => "DESC",
    };
    Some(format!(
        "SELECT * FROM (\n{body}\n) AS {ALIAS} ORDER BY {} {order}",
        col + 1
    ))
}

fn has_duplicate_names(columns: &[ColumnInfo]) -> bool {
    columns.iter().enumerate().any(|(index, column)| {
        columns[..index]
            .iter()
            .any(|earlier| earlier.name.eq_ignore_ascii_case(&column.name))
    })
}

impl Statement<'_> {
    /// 감싸서 서버에서 정렬할 수 있는 문장인지([`server_sort_sql`]).
    fn sorts_on_server(&self) -> bool {
        let main = if self.is(0, "WITH") {
            match self.with_main(1, self.tokens.len()) {
                Some(main) => main,
                None => return false,
            }
        } else {
            0
        };
        self.is_any(main, &["SELECT", "VALUES", "TABLE"]) && self.is_read() && !self.locks_rows()
    }

    /// 행을 잠그는 절(`FOR UPDATE`, `FOR NO KEY UPDATE`, `FOR SHARE`, `FOR KEY SHARE`, MySQL `LOCK IN SHARE MODE`)이
    /// 어디든 있는지.
    pub(super) fn locks_rows(&self) -> bool {
        (0..self.tokens.len()).any(|index| {
            (self.is(index, "FOR") && self.is_any(index + 1, &["UPDATE", "SHARE", "NO", "KEY"]))
                || (self.is(index, "LOCK")
                    && self.is(index + 1, "IN")
                    && self
                        .tokens
                        .get(index + 2)
                        .is_some_and(|token| token.kind == TokenKind::Word))
        })
    }
}
