//! 취소: 실행 중, 시작 직전, 열린 결과, 트랜잭션 안, 다음 문장.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use dadb_core::{
    CancelHandle, Connection, Driver, Execution, QueryError, TransactionStatus, Value,
};
use dadb_driver_duckdb::DuckDbDriver;

use common::{CHUNK, Db, ENDLESS, all_rows, command, connect, run, single};

/// `after` 뒤에 취소를 보낸다.
fn cancel_after(conn: &dyn Connection, after: Duration) -> tokio::task::JoinHandle<Instant> {
    let handle: Arc<dyn CancelHandle> = conn.cancel_handle();
    tokio::spawn(async move {
        tokio::time::sleep(after).await;
        let pressed = Instant::now();
        handle.cancel().await.expect("취소를 보내야 한다");
        pressed
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn running_statements_are_cancelled() {
    let db = Db::new("CREATE TABLE t(a bigint)").await;
    let mut conn = connect(&db.config()).await;
    for sql in [
        ENDLESS.to_owned(),
        format!("INSERT INTO t {ENDLESS}"),
        format!("CREATE TABLE u AS {ENDLESS}"),
    ] {
        conn.cancel_handle().reset();
        let pressed = cancel_after(conn.as_ref(), Duration::from_millis(100));

        let result = run(conn.as_mut(), &sql).await;

        assert!(
            matches!(result, Err(QueryError::Cancelled)),
            "{sql}: {result:?}"
        );
        let took = pressed.await.unwrap().elapsed();
        assert!(took < Duration::from_secs(2), "{sql}: {took:?}");
        conn.cancel_handle().reset();
        assert_eq!(
            single(conn.as_mut(), "SELECT count(*) FROM t").await,
            Value::Int(0)
        );
    }
}

/// 세션이 `reset`한 뒤 문장을 보내기 직전에 누른 취소. 문장을 시작하지 않는다.
#[tokio::test]
async fn cancel_before_start_stops_the_statement() {
    let db = Db::new("CREATE TABLE t(a int)").await;
    let mut conn = connect(&db.config()).await;
    let handle = conn.cancel_handle();
    handle.reset();
    handle.cancel().await.unwrap();

    let result = run(conn.as_mut(), "INSERT INTO t VALUES (1)").await;

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    handle.reset();
    assert_eq!(
        single(conn.as_mut(), "SELECT count(*) FROM t").await,
        Value::Int(0)
    );
}

/// 문장을 보내자마자 누른 취소. 준비하는 중이든 막 시작했든 빠지지 않아야 한다. 빠지면 끝나지 않는 문장에서 시간이 다 간다.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_at_any_moment_of_the_start_is_not_lost() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    for step in 0..60_u64 {
        conn.cancel_handle().reset();
        let pressed = cancel_after(conn.as_ref(), Duration::from_micros(step * 100));
        let result = tokio::time::timeout(Duration::from_secs(10), run(conn.as_mut(), ENDLESS))
            .await
            .unwrap_or_else(|_| panic!("{step}: 취소가 빠졌다"));
        assert!(
            matches!(result, Err(QueryError::Cancelled)),
            "{step}: {result:?}"
        );
        pressed.await.unwrap();
    }
}

/// 앞 문장에 보낸 취소는 다음 문장을 멈추지 않는다. 세션은 취소가 돌아온 뒤 `reset`하고 다음 문장을 보낸다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_does_not_stop_the_next_statement() {
    let db = Db::new("CREATE TABLE t AS SELECT * FROM range(100000) r(a)").await;
    let mut conn = connect(&db.config()).await;
    let handle = conn.cancel_handle();
    for round in 0..50 {
        handle.reset();
        let Execution::Rows(mut stream) =
            conn.execute("SELECT a.a, b.a FROM t a, t b").await.unwrap()
        else {
            panic!("열이 있어야 한다");
        };
        stream.next_chunk(CHUNK).await.unwrap();
        handle.cancel().await.unwrap();
        if round % 2 == 0 {
            let result = stream.next_chunk(CHUNK).await;
            assert!(matches!(result, Err(QueryError::Cancelled)), "{round}회");
        }
        drop(stream);
        handle.reset();

        let count = single(conn.as_mut(), "SELECT count(*) FROM t WHERE a % 2 = 0").await;
        assert_eq!(count, Value::Int(50_000), "{round}회");
    }
}

#[tokio::test]
async fn idle_cancel_is_harmless() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let handle = conn.cancel_handle();
    handle.cancel().await.unwrap();
    handle.reset();
    assert_eq!(single(conn.as_mut(), "SELECT 1").await, Value::Int(1));
}

/// 도는 문장을 멈추면 트랜잭션 전체가 못 쓰게 된다. 앱은 이것을 미리 알고 취소하기 전에 묻는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_inside_a_transaction_ends_it() {
    let db = Db::new("CREATE TABLE t(a bigint)").await;
    let mut conn = connect(&db.config()).await;
    let watch = conn.transaction_watch();
    assert!(!DuckDbDriver.cancel_keeps_transaction("SELECT 1"));
    command(conn.as_mut(), "BEGIN").await;
    command(conn.as_mut(), "INSERT INTO t VALUES (1)").await;
    conn.cancel_handle().reset();
    let pressed = cancel_after(conn.as_ref(), Duration::from_millis(100));

    let result = run(conn.as_mut(), ENDLESS).await;

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    pressed.await.unwrap();
    conn.cancel_handle().reset();
    assert_eq!(watch.get(), TransactionStatus::Failed);
    command(conn.as_mut(), "ROLLBACK").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
    assert_eq!(
        single(conn.as_mut(), "SELECT count(*) FROM t").await,
        Value::Int(0)
    );
}

/// `RETURNING`이 있는 쓰기는 행을 주기 전에 끝나고 커밋된다. 취소해도 되돌려지지 않으므로 취소됐다고 알리지 않는다.
#[tokio::test]
async fn a_finished_write_is_not_reported_as_cancelled() {
    let db = Db::new("CREATE TABLE t(a int)").await;
    let mut conn = connect(&db.config()).await;
    let handle = conn.cancel_handle();
    handle.reset();
    let mut rows = 0;
    {
        let Execution::Rows(mut stream) = conn
            .execute("INSERT INTO t SELECT * FROM range(3000) RETURNING a")
            .await
            .unwrap()
        else {
            panic!("열이 있어야 한다");
        };
        handle.cancel().await.unwrap();
        while let Some(chunk) = stream.next_chunk(CHUNK).await.unwrap() {
            rows += chunk.row_count();
        }
    }
    handle.reset();
    assert_eq!(rows, 3_000);
    assert_eq!(
        all_rows(conn.as_mut(), "SELECT count(*) FROM t").await,
        [[Value::Int(3_000)]]
    );
}

/// 취소가 화면에 돌아오기까지의 시간(#186 보고서).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "시간을 잴 때만 돌린다"]
async fn measure_cancel_time() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let mut taken = Vec::new();
    for _ in 0..20 {
        conn.cancel_handle().reset();
        let pressed = cancel_after(conn.as_ref(), Duration::from_millis(200));
        assert!(run(conn.as_mut(), ENDLESS).await.is_err());
        taken.push(pressed.await.unwrap().elapsed().as_micros() / 100);
    }
    taken.sort_unstable();
    println!("취소 20회(0.1 ms 단위): {taken:?}");
}
