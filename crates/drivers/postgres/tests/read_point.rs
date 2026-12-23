//! 트랜잭션 안의 읽기를 취소해도 트랜잭션과 그 앞의 쓰기가 남는다(#122).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dadb_core::{
    CommandOutcome, CommitMode, Connection, ConnectionConfig, Driver as _, Execution, QueryError,
    TransactionStatus, Value, is_undoable_read,
};
use dadb_driver_postgres::PostgresDriver;

use common::{
    CHUNK, all_rows, backend_pid, cancel_during, command, connect, first_chunk, observer,
    start_postgres,
};

/// 잠드는 읽기.
const SLEEP: &str = "SELECT pg_sleep(60)";
/// 묶음 여러 개로 오는 큰 읽기. 다 받기 전에는 서버가 남은 행을 보내려고 기다린다.
const BIG: &str = "SELECT g, repeat('x', 200) FROM generate_series(1, 300000) g";

/// 다른 연결에서 본(커밋된) `table`의 값.
async fn committed(other: &mut dyn Connection, table: &str) -> Vec<i64> {
    ints(other, &format!("SELECT a FROM {table} ORDER BY a")).await
}

async fn ints(conn: &mut dyn Connection, sql: &str) -> Vec<i64> {
    all_rows(conn, sql)
        .await
        .into_iter()
        .map(|row| match row.as_slice() {
            [Value::Int(value)] => *value,
            other => panic!("정수 하나여야 한다: {other:?}"),
        })
        .collect()
}

async fn commit(conn: &mut dyn Connection) -> CommandOutcome {
    match conn.execute("COMMIT").await.expect("커밋되어야 한다") {
        Execution::Command { outcome, .. } => outcome,
        Execution::Rows(_) => panic!("COMMIT은 열이 없다"),
    }
}

/// `sql`이 잠든 사이에 취소한다. 취소하는 동안 상태 칸이 실패를 보였는지도 돌려준다.
async fn cancel_asleep(
    conn: &mut dyn Connection,
    config: &ConnectionConfig,
    sql: &str,
) -> (QueryError, bool) {
    let watcher = observer(config).await;
    let pid = backend_pid(conn).await;
    let cancel = conn.cancel_handle();
    let watch = conn.transaction_watch();
    let done = Arc::new(AtomicBool::new(false));
    let sampler = std::thread::spawn({
        let done = Arc::clone(&done);
        move || {
            let mut failed = false;
            while !done.load(Ordering::SeqCst) {
                failed |= watch.get() == TransactionStatus::Failed;
                std::thread::yield_now();
            }
            failed
        }
    });
    let (result, _) = cancel_during(first_chunk(conn, sql), &*cancel, &watcher, pid).await;
    done.store(true, Ordering::SeqCst);
    let showed_failure = sampler.join().expect("상태를 보던 스레드가 끝나야 한다");
    cancel.reset();
    (result.expect_err("취소는 에러로 돌아온다"), showed_failure)
}

/// 큰 읽기의 첫 묶음을 받고 취소한다. `drain`이면 끝날 때까지 받고, 아니면 결과를 바로 놓는다.
async fn cancel_after_first_chunk(conn: &mut dyn Connection, drain: bool) {
    let cancel = conn.cancel_handle();
    let Execution::Rows(mut stream) = conn.execute(BIG).await.expect("실행되어야 한다")
    else {
        panic!("열이 있는 결과여야 한다");
    };
    assert!(stream.next_chunk(CHUNK).await.expect("첫 묶음").is_some());
    cancel.cancel().await.expect("취소 요청을 보내야 한다");
    if drain {
        let error = loop {
            match stream.next_chunk(CHUNK).await {
                Ok(Some(_)) => {}
                Ok(None) => panic!("다 받기 전에 취소되어야 한다"),
                Err(err) => break err,
            }
        };
        assert!(matches!(error, QueryError::Cancelled), "{error:?}");
    }
    drop(stream);
    cancel.reset();
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelled_reads_keep_transaction_and_earlier_writes() {
    let (_pg, config) = start_postgres().await;
    let mut other = connect(&config).await;
    let other = other.as_mut();
    command(other, "CREATE TABLE t (a int4)").await;
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    let watch = conn.transaction_watch();

    // 실행 중에 취소한다. 화면이 보는 상태는 한 번도 실패가 되지 않는다.
    command(conn, "BEGIN").await;
    command(conn, "INSERT INTO t VALUES (1)").await;
    let (error, showed_failure) = cancel_asleep(conn, &config, SLEEP).await;
    assert!(matches!(error, QueryError::Cancelled), "{error:?}");
    assert!(!showed_failure);
    assert_eq!(watch.get(), TransactionStatus::InTransaction);

    // 되돌린 뒤에 쓴 것도, 묶음 사이에 취소한 읽기 앞에 쓴 것도 남는다.
    command(conn, "INSERT INTO t VALUES (2)").await;
    cancel_after_first_chunk(conn, true).await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    assert_eq!(ints(conn, "SELECT count(*)::int4 FROM t").await, [2]);

    // 취소한 `COPY`.
    let (error, _) =
        cancel_asleep(conn, &config, "COPY (SELECT 1 FROM pg_sleep(60)) TO STDOUT").await;
    assert!(matches!(error, QueryError::Cancelled), "{error:?}");
    assert_eq!(watch.get(), TransactionStatus::InTransaction);

    // 취소한 결과를 놓고 바로 커밋한다. 앱이 큰 결과를 연 채 커밋할 때의 차례다.
    command(conn, "INSERT INTO t VALUES (3)").await;
    cancel_after_first_chunk(conn, false).await;
    assert_eq!(commit(conn).await, CommandOutcome::Done);
    assert_eq!(watch.get(), TransactionStatus::Idle);
    assert_eq!(committed(other, "t").await, [1, 2, 3]);

    // 트랜잭션 밖의 취소는 그대로다.
    let (error, _) = cancel_asleep(conn, &config, SLEEP).await;
    assert!(matches!(error, QueryError::Cancelled), "{error:?}");
    assert_eq!(watch.get(), TransactionStatus::Idle);

    // 수동 커밋에서 트랜잭션을 여는 첫 문장이 취소된 읽기다.
    conn.set_commit_mode(CommitMode::Manual)
        .await
        .expect("바꿀 수 있어야 한다");
    let (error, showed_failure) = cancel_asleep(conn, &config, SLEEP).await;
    assert!(matches!(error, QueryError::Cancelled), "{error:?}");
    assert!(!showed_failure);
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(conn, "INSERT INTO t VALUES (4)").await;
    assert_eq!(commit(conn).await, CommandOutcome::Done);
    assert_eq!(committed(other, "t").await, [1, 2, 3, 4]);
}

#[tokio::test(flavor = "multi_thread")]
async fn our_savepoint_does_not_change_what_statements_mean() {
    let (_pg, config) = start_postgres().await;
    let mut other = connect(&config).await;
    let other = other.as_mut();
    command(other, "CREATE TABLE t (a int4)").await;
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    let watch = conn.transaction_watch();

    // 사용자의 저장점. 읽기를 사이에 두어도 되돌리고 푸는 것이 뜻대로다.
    command(conn, "BEGIN").await;
    command(conn, "INSERT INTO t VALUES (1)").await;
    assert_eq!(ints(conn, "SELECT a FROM t").await, [1]);
    command(conn, "SAVEPOINT mine").await;
    assert_eq!(ints(conn, "SELECT a FROM t").await, [1]);
    command(conn, "INSERT INTO t VALUES (2)").await;
    assert_eq!(ints(conn, "SELECT a FROM t ORDER BY a").await, [1, 2]);
    let (error, _) = cancel_asleep(conn, &config, SLEEP).await;
    assert!(matches!(error, QueryError::Cancelled), "{error:?}");
    command(conn, "ROLLBACK TO SAVEPOINT mine").await;
    assert_eq!(ints(conn, "SELECT a FROM t").await, [1]);
    command(conn, "RELEASE SAVEPOINT mine").await;

    // 이어지는 트랜잭션에는 앞의 저장점이 없다.
    assert_eq!(ints(conn, "SELECT a FROM t").await, [1]);
    command(conn, "COMMIT AND CHAIN").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    assert_eq!(committed(other, "t").await, [1]);
    command(conn, "INSERT INTO t VALUES (3)").await;
    let (error, _) = cancel_asleep(conn, &config, SLEEP).await;
    assert!(matches!(error, QueryError::Cancelled), "{error:?}");
    assert_eq!(commit(conn).await, CommandOutcome::Done);
    assert_eq!(committed(other, "t").await, [1, 3]);

    // 읽기 뒤에 건 읽기 전용은 취소한 읽기를 되돌려도 남는다.
    command(conn, "BEGIN").await;
    assert_eq!(ints(conn, "SELECT a FROM t ORDER BY a").await, [1, 3]);
    command(conn, "SET TRANSACTION READ ONLY").await;
    let (error, _) = cancel_asleep(conn, &config, SLEEP).await;
    assert!(matches!(error, QueryError::Cancelled), "{error:?}");
    match conn.execute("INSERT INTO t VALUES (4)").await {
        Err(QueryError::Server(err)) => assert_eq!(&*err.sqlstate, "25006"),
        other => panic!("읽기 전용 트랜잭션은 쓰기를 거절한다: {other:?}"),
    }
    command(conn, "ROLLBACK").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
}

/// 뷰 뒤에서 쓰는 함수는 SQL만 보고 알 수 없어 저장점을 두는 읽기가 된다. 그래도 다 받은 읽기가 남긴 것은 그 뒤에 취소한
/// 읽기와 함께 되돌아가지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn cancelled_read_does_not_undo_finished_reads() {
    let (_pg, config) = start_postgres().await;
    let mut other = connect(&config).await;
    let other = other.as_mut();
    command(other, "CREATE TABLE t (a int4)").await;
    command(
        other,
        "CREATE FUNCTION note() RETURNS int4 LANGUAGE sql AS 'INSERT INTO t VALUES (7) RETURNING a'",
    )
    .await;
    command(other, "CREATE VIEW noted AS SELECT note() AS a").await;
    let writes = "SELECT a FROM noted";
    assert!(is_undoable_read(writes));
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();

    command(conn, "BEGIN").await;
    assert_eq!(ints(conn, writes).await, [7]);
    cancel_after_first_chunk(conn, false).await;
    assert_eq!(commit(conn).await, CommandOutcome::Done);

    assert_eq!(committed(other, "t").await, [7]);
}

/// 취소가 아닌 에러와, 되돌리면 잃는 것이 있을 수 있는 읽기의 취소는 PostgreSQL 그대로 트랜잭션을 실패시킨다.
#[tokio::test(flavor = "multi_thread")]
async fn other_failures_still_fail_transaction() {
    let (_pg, config) = start_postgres().await;
    let mut other = connect(&config).await;
    let other = other.as_mut();
    command(other, "CREATE TABLE t (a int4)").await;
    command(
        other,
        "CREATE FUNCTION slow() RETURNS int4 LANGUAGE sql AS 'SELECT 1 FROM pg_sleep(60)'",
    )
    .await;
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    let watch = conn.transaction_watch();

    // 사용자가 본 에러. 돌려받은 그때 상태도 실패다.
    for failing in ["SELECT 1 / 0", "SELECT nope"] {
        command(conn, "BEGIN").await;
        assert_eq!(ints(conn, "SELECT 1").await, [1]);
        let result = first_chunk(conn, failing).await;
        assert!(matches!(result, Err(QueryError::Server(_))), "{result:?}");
        assert_eq!(watch.get(), TransactionStatus::Failed, "{failing}");
        assert_eq!(commit(conn).await, CommandOutcome::CommitRolledBack);
    }

    // 모르는 함수를 부르는 읽기.
    assert!(!PostgresDriver.cancel_keeps_transaction("SELECT slow()"));
    command(conn, "BEGIN").await;
    let (error, _) = cancel_asleep(conn, &config, "SELECT slow()").await;
    assert!(matches!(error, QueryError::Cancelled), "{error:?}");
    assert_eq!(watch.get(), TransactionStatus::Failed);
    command(conn, "ROLLBACK").await;

    // 첫 묶음만 받고 놓은 읽기가 그 뒤에 실패했다. 사용자가 보지 못한 에러라 커밋을 막지 않는다.
    let fails_late = "SELECT 1 / (200000 - g), repeat('x', 200) FROM generate_series(1, 300000) g";
    assert!(is_undoable_read(fails_late));
    command(conn, "BEGIN").await;
    command(conn, "INSERT INTO t VALUES (1)").await;
    assert!(matches!(first_chunk(conn, fails_late).await, Ok(Some(_))));
    assert_eq!(commit(conn).await, CommandOutcome::Done);
    assert_eq!(committed(other, "t").await, [1]);
}
