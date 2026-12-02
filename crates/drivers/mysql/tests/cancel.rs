//! 취소: `KILL QUERY`를 다른 연결로 보내 실행 중인 문장을 멈춘다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::NetConfig as _;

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

/// 문장이 끝난 뒤(쉬는 연결) 보낸 취소는 다음 문장을 멈추지 않는다. 세션은 취소가 돌아온 뒤 표시를 지우고
/// 다음 문장을 보낸다(`CancelGate`). 20회 되풀이한다.
async fn late_kill_does_not_stop_next_statement(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.config().await).await;
    let cancel = conn.cancel_handle();
    for round in 0..20 {
        cancel.reset();
        assert_eq!(all_rows(conn.as_mut(), "SELECT 1").await.len(), 1);
        cancel
            .cancel()
            .await
            .expect("쉬는 연결에도 취소가 닿아야 한다");
        cancel.reset();
        let next = run_to_end(
            conn.as_mut(),
            "SELECT * FROM (SELECT 1 AS x UNION ALL SELECT 2) AS t WHERE SLEEP(0.05) = 0",
        )
        .await;
        assert!(
            next.is_ok(),
            "{server:?} {round}회: 다음 문장이 멈추면 안 된다: {next:?}"
        );
    }
}

#[tokio::test]
async fn mysql_latest_late_kill() {
    late_kill_does_not_stop_next_statement(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mariadb_latest_late_kill() {
    late_kill_does_not_stop_next_statement(Server::MariaDb(MARIADB_LATEST)).await;
}

/// 서버가 스스로 멈춘 것(문장 시간 제한)과 다른 세션의 KILL은 사용자 취소가 아니라 서버 에러다.
async fn server_stops_are_not_cancelled(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.config().await).await;
    conn.cancel_handle().reset();

    let (limit_sql, reset_sql, timeout_code) = if server.is_mariadb() {
        (
            "SET SESSION max_statement_time = 0.2",
            "SET SESSION max_statement_time = 0",
            1969,
        )
    } else {
        (
            "SET SESSION max_execution_time = 200",
            "SET SESSION max_execution_time = 0",
            3024,
        )
    };
    run_to_end(conn.as_mut(), limit_sql)
        .await
        .expect("설정해야 한다");
    let err = run_to_end(conn.as_mut(), LONG_QUERY)
        .await
        .expect_err("시간 제한에 걸려야 한다");
    assert_eq!(common::native_code(&err), Some(timeout_code), "{err:?}");
    run_to_end(conn.as_mut(), reset_sql)
        .await
        .expect("되돌려야 한다");

    let id = match all_rows(conn.as_mut(), "SELECT CONNECTION_ID()")
        .await
        .as_slice()
    {
        [row] => match row.as_slice() {
            [dadb_core::Value::Int(id)] => *id,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    let mut admin = connect(&running.root_config().await).await;
    let killer = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        run_to_end(admin.as_mut(), &format!("KILL QUERY {id}")).await
    });
    let err = run_to_end(conn.as_mut(), LONG_QUERY)
        .await
        .expect_err("다른 세션의 KILL로 멈춰야 한다");
    killer
        .await
        .expect("작업이 끝나야 한다")
        .expect("KILL이 끝나야 한다");
    assert_eq!(common::native_code(&err), Some(1317), "{err:?}");
}

#[tokio::test]
async fn mysql_latest_server_stops() {
    server_stops_are_not_cancelled(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mariadb_latest_server_stops() {
    server_stops_are_not_cancelled(Server::MariaDb(MARIADB_LATEST)).await;
}

/// 취소 요청 왕복 시간(새 연결 + `KILL QUERY`, 쉬는 연결 대상). 평문과 TLS, 20회 중앙값.
#[tokio::test]
#[ignore = "측정용: 취소 왕복 시간(release로 돌린다)"]
async fn cancel_round_trip_time() {
    for server in [Server::MySql(MYSQL_LATEST), Server::MariaDb(MARIADB_LATEST)] {
        let running = start(server).await;
        for tls in [dadb_core::TlsMode::Disable, dadb_core::TlsMode::Require] {
            let mut config = running.config().await;
            config.net().tls = tls.clone();
            let conn = connect(&config).await;
            let cancel = conn.cancel_handle();
            let mut times = Vec::new();
            for _ in 0..20 {
                let started = Instant::now();
                cancel.cancel().await.expect("취소가 닿아야 한다");
                times.push(started.elapsed());
            }
            times.sort();
            println!(
                "{server:?} {tls:?}: 취소 왕복 중앙값 {:?}, 최대 {:?}",
                times[10], times[19]
            );
        }
    }
}
