//! `DuckDB` 문장의 판별에서 다른 방언과 다른 것(#186).
//!
//! 2.0.1 엔진에 문장을 실행해 정했다(2026-12-29).

use super::Statement;
use super::lexer::TokenKind;

/// `DROP` 뒤에 더 오는 객체 종류 단어. `DROP PERSISTENT SECRET s`, `DROP MACRO TABLE m`.
pub(super) const DROP_KIND_WORDS: [&str; 4] = ["MACRO", "SECRET", "PERSISTENT", "TEMPORARY"];

/// `WITH` 뒤의 본문이 될 수 있는 첫 단어 가운데 이 방언에만 있는 것.
pub(super) const MAIN_STATEMENT_WORDS: [&str; 3] = ["FROM", "PIVOT", "UNPIVOT"];

/// 값을 주지 않으면 조회만 하는 `PRAGMA`. 그 밖의 `PRAGMA`는 설정을 바꾸거나(`enable_profiling`) 무언가를
/// 실행한다(`import_database`).
const READING_PRAGMAS: [&str; 13] = [
    "collations",
    "database_list",
    "database_size",
    "functions",
    "metadata_info",
    "platform",
    "show",
    "show_databases",
    "show_tables",
    "show_tables_expanded",
    "storage_info",
    "table_info",
    "version",
];

/// `start`에서 시작하는 문장이 이 방언에만 있는 꼴이면 조회인지. 다른 방언과 같은 꼴이면 `None`이다.
pub(super) fn reads_at(statement: &Statement<'_>, start: usize, end: usize) -> Option<bool> {
    // `(SELECT 1) UNION ALL (SELECT 2)`. 괄호로 시작하는 쓰기는 없고, 괄호 안의 쓰기는 부르는 쪽이 거른다.
    if start < end && statement.tokens[start].kind == TokenKind::LParen {
        return Some(statement.is_read_at(start + 1, statement.close[start]));
    }
    if statement.is(start, "PRAGMA") {
        return Some(pragma_reads(statement, start + 1, end));
    }
    // `FROM t`는 `SELECT * FROM t`다. `DESCRIBE`와 `SUMMARIZE` 뒤에는 관계나 조회만 온다.
    let words = ["FROM", "DESCRIBE", "DESC", "SUMMARIZE", "PIVOT", "UNPIVOT"];
    statement.is_any(start, &words).then_some(true)
}

/// `PRAGMA` 뒤(`이름`, `이름('t')`, `이름 = 값`)가 조회인지.
pub(super) fn pragma_reads(statement: &Statement<'_>, name: usize, end: usize) -> bool {
    let sets = (name + 1..end).any(|index| statement.text(&statement.tokens[index]) == "=");
    !sets && statement.is_any(name, &READING_PRAGMAS)
}
