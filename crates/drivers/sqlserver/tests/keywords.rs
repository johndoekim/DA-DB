//! core의 T-SQL 따옴표 규칙, 자동완성 내장 함수와 타입이 서버와 맞는지 확인한다.
//!
//! SQL Server는 예약어 목록을 카탈로그로 주지 않는다. 자동완성 키워드(예약어 전부가 들어 있다)와 내장 이름을 하나씩
//! 별칭과 열 이름으로 써 본다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::collections::BTreeSet;

use dadb_core::{
    Connection, QueryError, SqlDialect, TypeSlot, builtin_functions, builtin_types,
    completion_keywords, quote_identifier,
};

use common::{MAIN, all_results, connect, start};

const MS: SqlDialect = SqlDialect::SqlServer;

/// 없는 함수를 부르면 나는 에러(`'…' is not a recognized built-in function name`).
const NO_SUCH_FUNCTION: i32 = 195;

async fn error_code(conn: &mut dyn Connection, sql: &str) -> Option<i32> {
    match all_results(conn, sql).await {
        Ok(_) => None,
        Err(QueryError::Server(err)) => err.native_code,
        Err(err) => panic!("서버의 에러여야 한다: {err}"),
    }
}

async fn checks(tag: &str) {
    let running = start(tag).await;
    let mut conn = connect(&running.config().await).await;
    let conn = conn.as_mut();
    names_are_quoted_when_needed(conn, tag).await;
    builtins_exist(conn, tag).await;
}

async fn names_are_quoted_when_needed(conn: &mut dyn Connection, tag: &str) {
    let words: BTreeSet<&str> = completion_keywords(MS)
        .iter()
        .copied()
        .chain(builtin_functions(MS).iter().map(|function| function.name))
        .chain(builtin_types(MS, TypeSlot::Column))
        .collect();
    let mut broken = Vec::new();
    for word in words {
        let lower = word.to_ascii_lowercase();
        let name = quote_identifier(&lower, MS);
        let sql = format!(
            "SELECT 1 AS {name}; CREATE TABLE #kw ({name} int); \
             SELECT {name} FROM #kw t WHERE t.{name} = 1 ORDER BY {name}; DROP TABLE #kw"
        );
        if let Some(code) = error_code(conn, &sql).await {
            broken.push(format!("{name}({code})"));
        }
        error_code(conn, "DROP TABLE IF EXISTS #kw").await;
    }
    assert!(broken.is_empty(), "{tag}: 서버가 받지 않은 이름 {broken:?}");
}

async fn builtins_exist(conn: &mut dyn Connection, tag: &str) {
    assert_eq!(
        error_code(conn, "SELECT dadb_no_such_function()").await,
        Some(NO_SUCH_FUNCTION),
        "{tag}"
    );
    let mut broken = Vec::new();
    for function in builtin_functions(MS) {
        let sql = format!("SELECT {}()", function.name);
        if error_code(conn, &sql).await == Some(NO_SUCH_FUNCTION) {
            broken.push(function.name);
        }
    }
    for name in builtin_types(MS, TypeSlot::Column) {
        let sql = format!("CREATE TABLE #types (c {name}); DROP TABLE #types");
        if error_code(conn, &sql).await.is_some() {
            broken.push(name);
        }
    }
    for name in builtin_types(MS, TypeSlot::Conversion) {
        for sql in [
            format!("SELECT CAST(NULL AS {name})"),
            format!("SELECT TRY_CONVERT({name}, NULL)"),
            format!("DECLARE @v {name}"),
        ] {
            if error_code(conn, &sql).await.is_some() {
                broken.push(name);
            }
        }
    }
    assert!(broken.is_empty(), "{tag}: 서버에 없는 내장 이름 {broken:?}");
}

#[tokio::test]
async fn names_match_the_server() {
    checks(MAIN).await;
}

#[tokio::test]
#[ignore = "다른 버전(릴리스 전에 돌린다)"]
async fn names_match_other_versions() {
    for tag in ["2017-latest", "2019-latest", "2025-latest"] {
        checks(tag).await;
    }
}
