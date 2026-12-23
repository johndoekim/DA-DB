//! 취소: 실행 중, 시작 직전, 잠금을 기다리는 중, 열린 결과, 트랜잭션 안.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use dadb_core::{CancelHandle, Connection, Execution, QueryError, TransactionStatus, Value};

use common::{CHUNK, Db, ENDLESS, command, connect, numbers, run, single};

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
async fn running_query_is_cancelled() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    conn.cancel_handle().reset();
    let pressed = cancel_after(conn.as_ref(), Duration::from_millis(100));

    let result = run(conn.as_mut(), ENDLESS).await;

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    let took = pressed.await.unwrap().elapsed();
    assert!(took < Duration::from_secs(1), "{took:?}");
    conn.cancel_handle().reset();
    assert_eq!(single(conn.as_mut(), "SELECT 1").await, Value::Int(1));
}

/// 세션이 `reset`한 뒤 문장을 보내기 직전에 누른 취소. 문장을 시작하지 않는다.
#[tokio::test]
async fn cancel_before_start_stops_the_statement() {
    let db = Db::new("CREATE TABLE t(a)");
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_while_waiting_for_lock() {
    let db = Db::new("CREATE TABLE t(a)");
    let mut conn = connect(&db.config()).await;
    let other = db.other_program();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    conn.cancel_handle().reset();
    let pressed = cancel_after(conn.as_ref(), Duration::from_millis(100));

    let result = run(conn.as_mut(), "INSERT INTO t VALUES (1)").await;

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    let took = pressed.await.unwrap().elapsed();
    assert!(took < Duration::from_secs(1), "{took:?}");
}

/// 잠금이 곧 풀리면 기다렸다가 실행한다. 풀리지 않으면 번호 5로 끝난다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lock_is_waited_for() {
    let db = Db::new("CREATE TABLE t(a)");
    let mut conn = connect(&db.config()).await;
    let other = db.other_program();
    // 우리 쪽이 다시 시도하면서 잠깐 쥔 공유 잠금과 `COMMIT`이 겹칠 수 있다. 바로 실패하지 않고 기다린다.
    other.busy_timeout(Duration::from_secs(5)).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let release = tokio::task::spawn_blocking(move || {
        std::thread::sleep(Duration::from_millis(300));
        other.execute_batch("COMMIT").unwrap();
        other
    });

    command(conn.as_mut(), "INSERT INTO t VALUES (1)").await;

    let other = release.await.unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let start = Instant::now();
    let err = common::server_error(conn.as_mut(), "INSERT INTO t VALUES (1)").await;
    assert_eq!(err.native_code, Some(5), "{err}");
    let took = start.elapsed();
    assert!(
        (Duration::from_secs(4)..Duration::from_secs(7)).contains(&took),
        "{took:?}"
    );
}

/// 앞 문장에 보낸 취소는 다음 문장을 멈추지 않는다. 세션은 취소가 돌아온 뒤 `reset`하고 다음 문장을 보낸다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_does_not_stop_next_statement() {
    let db = Db::new(&format!(
        "CREATE TABLE t(a); {} INSERT INTO t SELECT i FROM n",
        numbers(2_000)
    ));
    let mut conn = connect(&db.config()).await;
    let handle = conn.cancel_handle();
    for round in 0..20 {
        handle.reset();
        let Execution::Rows(mut stream) = conn.execute("SELECT * FROM t a, t b").await.unwrap()
        else {
            panic!("열이 있는 결과여야 한다");
        };
        stream.next_chunk(CHUNK).await.unwrap();
        // 미리 읽는 중에 취소하고 바로 다음 문장을 보낸다.
        handle.cancel().await.unwrap();
        drop(stream);
        handle.reset();

        let count = single(
            conn.as_mut(),
            "SELECT count(*) FROM t a, t b WHERE b.rowid < 50",
        )
        .await;
        assert_eq!(count, Value::Int(98_000), "{round}회");
    }
}

#[tokio::test]
async fn idle_cancel_is_harmless() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    let handle = conn.cancel_handle();

    handle.cancel().await.unwrap();
    handle.reset();

    assert_eq!(single(conn.as_mut(), "SELECT 1").await, Value::Int(1));
}

/// 미리 읽어 둔 행이 있어도 취소한 결과는 다음 요청에서 취소로 끝난다.
#[tokio::test]
async fn open_result_is_cancelled() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    let handle = conn.cancel_handle();
    let sql = format!("{} SELECT i FROM n", numbers(100_000));
    for wait in [Duration::ZERO, Duration::from_millis(300)] {
        handle.reset();
        let Execution::Rows(mut stream) = conn.execute(&sql).await.unwrap() else {
            panic!("열이 있는 결과여야 한다");
        };
        stream.next_chunk(CHUNK).await.unwrap();
        tokio::time::sleep(wait).await;
        handle.cancel().await.unwrap();

        let next = stream.next_chunk(CHUNK).await;

        assert!(matches!(next, Err(QueryError::Cancelled)), "{next:?}");
        assert!(stream.finished());
        assert_eq!(stream.next_chunk(CHUNK).await.unwrap(), None);
        drop(stream);
        // 트랜잭션 밖의 읽기를 취소해도 상태는 유휴이고 연결은 그대로 쓴다(앱이 오래 열린 결과를 취소로 닫는 전제).
        assert_eq!(conn.transaction_watch().get(), TransactionStatus::Idle);
        handle.reset();
        assert_eq!(single(conn.as_mut(), "SELECT 1").await, Value::Int(1));
    }
}

/// SQLite 동작을 고정한다: 트랜잭션 안의 쓰기를 취소하면 트랜잭션 전체가 되돌려지고 끝난다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_write_rolls_back_the_transaction() {
    let db = Db::new("CREATE TABLE t(a); INSERT INTO t VALUES (0)");
    let mut conn = connect(&db.config()).await;
    command(conn.as_mut(), "BEGIN").await;
    command(conn.as_mut(), "INSERT INTO t VALUES (1)").await;
    conn.cancel_handle().reset();
    let pressed = cancel_after(conn.as_ref(), Duration::from_millis(100));
    let endless_rows = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) INSERT INTO t SELECT i FROM n";

    let result = run(conn.as_mut(), endless_rows).await;

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    // 엔진이 트랜잭션을 스스로 되돌렸으므로 트랜잭션 칸도 밖이다(#35).
    assert_eq!(conn.transaction_watch().get(), TransactionStatus::Idle);
    pressed.await.unwrap();
    conn.cancel_handle().reset();

    assert_eq!(
        single(conn.as_mut(), "SELECT count(*) FROM t").await,
        Value::Int(1)
    );
    let err = common::server_error(conn.as_mut(), "COMMIT").await;
    assert!(err.message.contains("no transaction is active"), "{err}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_read_keeps_the_transaction() {
    let db = Db::new("CREATE TABLE t(a)");
    let mut conn = connect(&db.config()).await;
    command(conn.as_mut(), "BEGIN").await;
    command(conn.as_mut(), "INSERT INTO t VALUES (1)").await;
    conn.cancel_handle().reset();
    let pressed = cancel_after(conn.as_ref(), Duration::from_millis(100));

    let result = run(conn.as_mut(), ENDLESS).await;

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    assert_eq!(
        conn.transaction_watch().get(),
        TransactionStatus::InTransaction
    );
    pressed.await.unwrap();
    conn.cancel_handle().reset();
    command(conn.as_mut(), "COMMIT").await;
    assert_eq!(
        single(conn.as_mut(), "SELECT count(*) FROM t").await,
        Value::Int(1)
    );
}

/// 한도를 넘겨 미리 읽기가 끝나지 않은 `RETURNING` 결과. 첫 행을 낼 때 이미 모든 행을 지웠고 아직 커밋하지 않았다.
const DELETE_ALL: &str = "DELETE FROM t WHERE id > 0 RETURNING id, a";

fn big_table() -> Db {
    Db::new(&format!(
        "CREATE TABLE t(id INTEGER PRIMARY KEY, a TEXT);
         {} INSERT INTO t SELECT i, printf('%.1000c', 'x') FROM n",
        numbers(30_000)
    ))
}

/// 열린 쓰기 결과를 취소하면 되돌린다. 화면이 "취소됨"인데 커밋되면 안 된다.
#[tokio::test]
async fn cancelled_returning_is_rolled_back() {
    let db = big_table();
    let mut conn = connect(&db.config()).await;
    let handle = conn.cancel_handle();
    for ask_again in [false, true] {
        handle.reset();
        let Execution::Rows(mut stream) = conn.execute(DELETE_ALL).await.unwrap() else {
            panic!("열이 있는 결과여야 한다");
        };
        stream.next_chunk(CHUNK).await.unwrap();
        // 미리 읽기가 한도에서 멈출 때까지 기다린다.
        tokio::time::sleep(Duration::from_millis(300)).await;

        handle.cancel().await.unwrap();
        if ask_again {
            let next = stream.next_chunk(CHUNK).await;
            assert!(matches!(next, Err(QueryError::Cancelled)), "{next:?}");
        }
        drop(stream);
        handle.reset();

        assert_eq!(
            single(conn.as_mut(), "SELECT count(*) FROM t").await,
            Value::Int(30_000),
            "다시 요청함: {ask_again}"
        );
    }
}

/// 트랜잭션 안에서는 다른 쓰기의 취소와 같이 트랜잭션 전체가 되돌려진다.
#[tokio::test]
async fn cancelled_returning_rolls_back_the_transaction() {
    let db = big_table();
    let mut conn = connect(&db.config()).await;
    let handle = conn.cancel_handle();
    command(conn.as_mut(), "BEGIN").await;
    command(conn.as_mut(), "INSERT INTO t VALUES (0, 'a')").await;
    let Execution::Rows(mut stream) = conn.execute(DELETE_ALL).await.unwrap() else {
        panic!("열이 있는 결과여야 한다");
    };
    stream.next_chunk(CHUNK).await.unwrap();

    handle.cancel().await.unwrap();
    drop(stream);
    handle.reset();

    assert_eq!(
        single(conn.as_mut(), "SELECT count(*) FROM t").await,
        Value::Int(30_000)
    );
    let err = common::server_error(conn.as_mut(), "COMMIT").await;
    assert!(err.message.contains("no transaction is active"), "{err}");
}
