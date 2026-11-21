#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::Duration;

use common::{
    all_rows, backend_pid, cancel_during, command, connect, first_chunk, observer, start_postgres,
};
use dadb_core::{QueryError, Value};

/// 로드맵 합격 기준: 취소하면 1초 안에 서버에서 쿼리가 멈춘다.
const CANCEL_LIMIT: Duration = Duration::from_secs(1);
const CANCEL_REPEATS: usize = 10;

#[tokio::test(flavor = "multi_thread")]
async fn cancel_stops_running_query_and_keeps_connection() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();

    let mut elapsed = Vec::with_capacity(CANCEL_REPEATS);
    for _ in 0..CANCEL_REPEATS {
        let (result, took) = cancel_during(
            first_chunk(&mut *conn, "SELECT pg_sleep(60)"),
            &*cancel,
            &observer,
            pid,
        )
        .await;

        assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
        assert!(took < CANCEL_LIMIT, "{took:?}");
        elapsed.push(took);
    }

    assert_eq!(backend_pid(&mut *conn).await, pid);
    elapsed.sort();
    println!(
        "cancel→idle: max {:?}, median {:?}",
        elapsed[elapsed.len() - 1],
        elapsed[elapsed.len() / 2]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_stops_running_command() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();

    let (result, took) = cancel_during(
        conn.execute("DO $$ BEGIN PERFORM pg_sleep(60); END $$"),
        &*cancel,
        &observer,
        pid,
    )
    .await;

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    assert!(took < CANCEL_LIMIT, "{took:?}");
    // 실행 결과는 연결을 빌리므로 놓아준 뒤에 같은 연결을 쓴다.
    drop(result);
    assert_eq!(backend_pid(&mut *conn).await, pid);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_on_idle_connection_is_harmless() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let cancel = conn.cancel_handle();

    cancel.cancel().await.unwrap();
    // 늦게 도착한 취소가 다음 쿼리를 멈추는 경합은 이 테스트가 보는 것이 아니다.
    tokio::time::sleep(Duration::from_millis(200)).await;

    assert_eq!(
        all_rows(&mut *conn, "SELECT 1::int4").await,
        vec![vec![Value::Int(1)]]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn statement_timeout_is_not_reported_as_cancel() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    command(&mut *conn, "SET statement_timeout = '100ms'").await;

    let result = first_chunk(&mut *conn, "SELECT pg_sleep(5)").await;

    let Err(QueryError::Server(err)) = result else {
        panic!("시간 초과는 서버 에러여야 한다: {result:?}");
    };
    assert_eq!(&*err.sqlstate, "57014");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_inside_transaction_aborts_it() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();
    command(&mut *conn, "BEGIN").await;

    let (result, _) = cancel_during(
        first_chunk(&mut *conn, "SELECT pg_sleep(60)"),
        &*cancel,
        &observer,
        pid,
    )
    .await;
    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");

    let err = match conn.execute("SELECT 1::int4").await {
        Err(QueryError::Server(err)) => err,
        other => panic!("깨진 트랜잭션은 서버 에러여야 한다: {other:?}"),
    };
    assert_eq!(&*err.sqlstate, "25P02");
    command(&mut *conn, "ROLLBACK").await;
    assert_eq!(
        all_rows(&mut *conn, "SELECT 1::int4").await,
        vec![vec![Value::Int(1)]]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_after_connection_dropped_returns() {
    let (_pg, config) = start_postgres().await;
    let conn = connect(&config).await;
    let cancel = conn.cancel_handle();
    drop(conn);

    let finished = tokio::time::timeout(Duration::from_secs(5), cancel.cancel()).await;

    assert!(finished.is_ok(), "취소 요청이 멈추지 않고 끝나야 한다");
}
