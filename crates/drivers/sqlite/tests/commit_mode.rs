//! 수동 커밋(#63): 트랜잭션 밖의 문장 앞에 연결 스레드가 `BEGIN`을 실행한다. 취소로 닫은 뒤의 상태 칸(35-4).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{
    CommitMode, ConnectionConfig, ConnectionPurpose, Execution, TransactionStatus, Value,
};

use common::{CHUNK, Db, all_rows, command, connect, numbers, wait_for};

/// 다른 프로그램이 본 `t`의 행 수.
fn rows_in_t(db: &Db) -> i64 {
    db.other_program()
        .query_row("SELECT count(*) FROM t", [], |row| row.get(0))
        .expect("다른 프로그램이 읽어야 한다")
}

#[tokio::test(flavor = "multi_thread")]
async fn manual_commit_opens_transaction_until_commit_or_rollback() {
    let db = Db::new("CREATE TABLE t (a INTEGER)");
    let manual = ConnectionConfig {
        commit: CommitMode::Manual,
        ..db.config()
    };
    let mut conn = connect(&manual).await;
    let watch = conn.transaction_watch();

    command(conn.as_mut(), "INSERT INTO t VALUES (1)").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    assert_eq!(rows_in_t(&db), 0);
    command(conn.as_mut(), "COMMIT").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
    assert_eq!(rows_in_t(&db), 1);

    command(conn.as_mut(), "INSERT INTO t VALUES (2)").await;
    command(conn.as_mut(), "ROLLBACK").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
    assert_eq!(rows_in_t(&db), 1);

    // `VACUUM`은 트랜잭션 밖에서 실행한다.
    command(conn.as_mut(), "VACUUM").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
}

#[tokio::test(flavor = "multi_thread")]
async fn commit_mode_can_change_while_connected() {
    let db = Db::new("CREATE TABLE t (a INTEGER)");
    let mut conn = connect(&db.config()).await;
    let watch = conn.transaction_watch();

    conn.set_commit_mode(CommitMode::Manual).await.unwrap();
    assert_eq!(conn.commit_mode(), CommitMode::Manual);
    command(conn.as_mut(), "INSERT INTO t VALUES (1)").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(conn.as_mut(), "COMMIT").await;

    conn.set_commit_mode(CommitMode::Auto).await.unwrap();
    command(conn.as_mut(), "INSERT INTO t VALUES (2)").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
    assert_eq!(rows_in_t(&db), 2);
}

/// 트리 연결은 수동 커밋 설정이어도 자동 커밋이다.
#[tokio::test(flavor = "multi_thread")]
async fn catalog_connection_is_always_auto() {
    let db = Db::new("CREATE TABLE t (a INTEGER)");
    let catalog = ConnectionConfig {
        commit: CommitMode::Manual,
        purpose: ConnectionPurpose::Catalog,
        ..db.config()
    };
    let mut conn = connect(&catalog).await;

    command(conn.as_mut(), "INSERT INTO t VALUES (1)").await;

    assert_eq!(conn.commit_mode(), CommitMode::Auto);
    assert_eq!(conn.transaction_watch().get(), TransactionStatus::Idle);
    assert_eq!(rows_in_t(&db), 1);
    // 읽기 취소는 그 문장만 멈춘다(54-3).
    // 읽기 취소는 트랜잭션을 남기고, 쓰기 취소는 트랜잭션 전체를 되돌린다.
    for (sql, keeps) in [("SELECT 1", true), ("INSERT INTO t VALUES (1)", false)] {
        assert_eq!(
            dadb_core::Driver::cancel_keeps_transaction(&dadb_driver_sqlite::SqliteDriver, sql),
            keeps,
            "{sql}"
        );
    }
}

/// 트랜잭션 안의 읽기를 취소해도 트랜잭션과 앞의 쓰기가 남는다. 열린 결과 닫기 규칙이 SQLite 엔진에서 트랜잭션 안 읽기를
/// 취소하는 근거다(`cancel_keeps_transaction`, 54-3, #63 최종 검토).
#[tokio::test(flavor = "multi_thread")]
async fn cancelled_read_keeps_transaction_and_earlier_write() {
    let db = Db::new(&format!(
        "CREATE TABLE t (a INTEGER); {} INSERT INTO t SELECT i FROM n",
        numbers(30_000)
    ));
    let mut conn = connect(&db.config()).await;
    let watch = conn.transaction_watch();
    let cancel = conn.cancel_handle();
    command(conn.as_mut(), "BEGIN").await;
    command(conn.as_mut(), "INSERT INTO t VALUES (-1)").await;
    {
        let Execution::Rows(mut stream) = conn.execute("SELECT a FROM t").await.unwrap() else {
            panic!("열 있는 결과여야 한다");
        };
        stream.next_chunk(CHUNK).await.unwrap();
        cancel.cancel().await.unwrap();
        drop(stream);
    }
    cancel.reset();

    assert_eq!(
        all_rows(conn.as_mut(), "SELECT count(*) FROM t WHERE a = -1").await,
        vec![vec![Value::Int(1)]]
    );
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    assert_eq!(
        rows_in_t(&db),
        30_000,
        "커밋 전이라 다른 프로그램은 보지 못한다"
    );
    command(conn.as_mut(), "COMMIT").await;
    assert_eq!(rows_in_t(&db), 30_001);
}

/// 트랜잭션 안의 쓰기 결과를 취소로 닫으면 엔진이 트랜잭션을 되돌린다. 다음 문장을 기다리지 않고 상태 칸이 맞는다
/// (35-4).
#[tokio::test(flavor = "multi_thread")]
async fn cancelled_write_updates_status_without_next_statement() {
    let db = Db::new(&format!(
        "CREATE TABLE t (a INTEGER); {} INSERT INTO t SELECT i FROM n",
        numbers(30_000)
    ));
    let mut conn = connect(&db.config()).await;
    let watch = conn.transaction_watch();
    let cancel = conn.cancel_handle();
    command(conn.as_mut(), "BEGIN").await;
    {
        let Execution::Rows(mut stream) = conn.execute("DELETE FROM t RETURNING a").await.unwrap()
        else {
            panic!("열 있는 결과여야 한다");
        };
        stream.next_chunk(CHUNK).await.unwrap();
        assert_eq!(watch.get(), TransactionStatus::InTransaction);
        cancel.cancel().await.unwrap();
        drop(stream);
    }

    wait_for(|| watch.get() == TransactionStatus::Idle).await;
    cancel.reset();
    assert_eq!(rows_in_t(&db), 30_000);
    assert_eq!(
        all_rows(conn.as_mut(), "SELECT count(*) FROM t").await,
        vec![vec![Value::Int(30_000)]]
    );
}
