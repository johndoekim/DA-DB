//! core의 MySQL 따옴표 규칙과 자동완성 키워드가 서버와 맞는지 네 버전에서 확인한다.
//!
//! 따옴표 없이 남기는 키워드는 서버가 별칭과 열 이름으로 받아야 하고, 따옴표로 감싸는 키워드는 감싼 이름으로
//! 쓸 수 있어야 한다. 자동완성 키워드는 서버의 `information_schema.KEYWORDS`를 모두 담아야 한다. 자동완성 내장
//! 함수·타입은 서버에 있어야 한다(#84).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::borrow::Cow;

use dadb_core::{
    Connection, Execution, QueryError, SqlDialect, TypeSlot, Value, builtin_functions,
    builtin_types, completion_keywords, quote_identifier,
};

use common::{
    MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, Server, all_rows, connect,
    start,
};

async fn run(conn: &mut dyn Connection, sql: &str) -> Result<(), QueryError> {
    if let Execution::Rows(mut stream) = conn.execute(sql).await? {
        while stream.next_chunk(common::CHUNK).await?.is_some() {}
    }
    Ok(())
}

async fn checks(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.config().await).await;
    let conn: &mut dyn Connection = conn.as_mut();
    let words: Vec<String> = all_rows(conn, "SELECT WORD FROM information_schema.KEYWORDS")
        .await
        .into_iter()
        .filter_map(|row| match row.into_iter().next() {
            Some(Value::Text(word)) => Some(word.to_string()),
            _ => None,
        })
        .filter(|word| word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .collect();
    assert!(words.len() > 500, "{server:?}: {}", words.len());

    let completion = completion_keywords(SqlDialect::MySql);
    let missing: Vec<_> = words
        .iter()
        .filter(|word| {
            completion
                .binary_search(&word.to_ascii_uppercase().as_str())
                .is_err()
        })
        .collect();
    assert!(
        missing.is_empty(),
        "{server:?}: 자동완성에 없는 키워드 {missing:?}"
    );

    let mut broken = Vec::new();
    for word in &words {
        let lower = word.to_ascii_lowercase();
        let name = quote_identifier(&lower, SqlDialect::MySql);
        let bare = matches!(name, Cow::Borrowed(_));
        let alias = run(conn, &format!("SELECT 1 AS {name}")).await;
        let column = run(conn, &format!("CREATE TEMPORARY TABLE kw_t ({name} INT)")).await;
        let _ = run(conn, "DROP TEMPORARY TABLE IF EXISTS kw_t").await;
        if alias.is_err() || column.is_err() {
            broken.push(format!("{name} (따옴표 없이 남김: {bare})"));
        }
    }
    assert!(
        broken.is_empty(),
        "{server:?}: 서버가 받지 않은 이름 {broken:?}"
    );

    builtins(server, conn).await;
}

/// 없는 함수를 부르면 나는 에러(`FUNCTION … does not exist`).
const NO_SUCH_FUNCTION: i32 = 1305;

/// 내장 함수는 인자 없이 불렀을 때 "없는 함수"가 아니다(인자 수가 틀리거나 문법 에러일 수는 있다). 없는 이름은
/// 그 에러가 나는지 함께 보아 확인 방법을 시험한다. 내장 타입은 그 자리(임시 테이블 열, `CAST` 대상)에서 쓸 수 있다.
async fn builtins(server: Server, conn: &mut dyn Connection) {
    let code = |result: Result<(), QueryError>| match result {
        Err(QueryError::Server(err)) => err.native_code,
        _ => None,
    };
    assert_eq!(
        code(run(conn, "SELECT dadb_no_such_function()").await),
        Some(NO_SUCH_FUNCTION),
        "{server:?}"
    );
    let mut broken = Vec::new();
    for function in builtin_functions(SqlDialect::MySql) {
        let sql = format!("SELECT {}()", function.name.to_ascii_lowercase());
        if code(run(conn, &sql).await) == Some(NO_SUCH_FUNCTION) {
            broken.push(function.name);
        }
    }
    for name in builtin_types(SqlDialect::MySql, TypeSlot::Column) {
        let arguments = match name {
            "VARCHAR" | "VARBINARY" => "(10)",
            "ENUM" | "SET" => "('a')",
            _ => "",
        };
        let column = run(
            conn,
            &format!("CREATE TEMPORARY TABLE type_t (c {name}{arguments})"),
        )
        .await;
        let _ = run(conn, "DROP TEMPORARY TABLE IF EXISTS type_t").await;
        if column.is_err() {
            broken.push(name);
        }
    }
    for name in builtin_types(SqlDialect::MySql, TypeSlot::Conversion) {
        if run(conn, &format!("SELECT CAST(1 AS {name})"))
            .await
            .is_err()
        {
            broken.push(name);
        }
    }
    assert!(
        broken.is_empty(),
        "{server:?}: 서버에 없는 내장 이름 {broken:?}"
    );
}

#[tokio::test]
async fn mysql_latest_keywords() {
    checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mysql_previous_keywords() {
    checks(Server::MySql(MYSQL_PREVIOUS)).await;
}

#[tokio::test]
async fn mariadb_latest_keywords() {
    checks(Server::MariaDb(MARIADB_LATEST)).await;
}

#[tokio::test]
async fn mariadb_previous_keywords() {
    checks(Server::MariaDb(MARIADB_PREVIOUS)).await;
}
