//! 취소: `KILL QUERY`를 다른 연결로 보내 실행 중인 문장을 멈춘다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::{Duration, Instant};

use dadb_core::{Connection, Execution, QueryError};

use common::{
    MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, Server, all_rows, connect,
    start,
};

/// 서버가 KILL을 받으면 1317로 멈추는, 오래 걸리는 문장(행마다 5초, 30초).
///
/// MySQL 서버에서 `SELECT SLEEP(30)`처럼 SLEEP만 하는 문장과 `BENCHMARK`는 KILL을 받아도 에러 없이 끝난다(`1`, `0`).
/// MariaDB 서버는 SLEEP만 해도 1317이다. 두 서버 모두 1317로 멈추는 꼴은 행마다 SLEEP을 부르는 조건이다(2026-12-02
/// MySQL 9.7·MariaDB 12.3에서 확인).
const LONG_QUERY: &str = "SELECT * FROM (SELECT 1 AS x UNION ALL SELECT 2 UNION ALL SELECT 3 \
     UNION ALL SELECT 4 UNION ALL SELECT 5 UNION ALL SELECT 6) AS t WHERE SLEEP(5) = 0";

/// 문장을 끝까지 실행한다. 서버는 열 정의를 먼저 보내고 행을 만들므로 멈춤 에러는 `execute`나
/// `next_chunk` 어느 쪽에서든 온다.
async fn run_to_end(conn: &mut dyn Connection, sql: &str) -> Result<(), QueryError> {
    if let Execution::Rows(mut stream) = conn.execute(sql).await? {
        while stream.next_chunk(common::CHUNK).await?.is_some() {}
    }
    Ok(())
}

/// 실행 중인 문장을 취소하면 `Cancelled`로 끝나고, 연결은 그대로 쓴다.
async fn cancel_stops_query(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.config().await).await;
    let cancel = conn.cancel_handle();
    cancel.reset();

    let started = Instant::now();
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        cancel.cancel().await
    });
    let err = run_to_end(conn.as_mut(), LONG_QUERY)
        .await
        .expect_err("취소되어야 한다");

    canceller
        .await
        .expect("취소 작업이 끝나야 한다")
        .expect("취소 요청이 닿아야 한다");
    assert!(matches!(err, QueryError::Cancelled), "{server:?}: {err:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    conn.cancel_handle().reset();
    assert_eq!(all_rows(conn.as_mut(), "SELECT 1").await.len(), 1);
}

#[tokio::test]
async fn mysql_latest_cancel() {
    cancel_stops_query(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mysql_previous_cancel() {
    cancel_stops_query(Server::MySql(MYSQL_PREVIOUS)).await;
}

#[tokio::test]
async fn mariadb_latest_cancel() {
    cancel_stops_query(Server::MariaDb(MARIADB_LATEST)).await;
}

#[tokio::test]
async fn mariadb_previous_cancel() {
    cancel_stops_query(Server::MariaDb(MARIADB_PREVIOUS)).await;
}
