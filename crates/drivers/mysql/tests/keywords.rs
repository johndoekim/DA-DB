//! core의 MySQL 따옴표 규칙과 자동완성 키워드가 서버와 맞는지 네 버전에서 확인한다.
//!
//! 따옴표 없이 남기는 키워드는 서버가 별칭과 열 이름으로 받아야 하고, 따옴표로 감싸는 키워드는 감싼 이름으로
//! 쓸 수 있어야 한다. 자동완성 키워드는 서버의 `information_schema.KEYWORDS`를 모두 담아야 한다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::borrow::Cow;

use dadb_core::{
    Connection, Execution, QueryError, SqlDialect, Value, completion_keywords, quote_identifier,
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
