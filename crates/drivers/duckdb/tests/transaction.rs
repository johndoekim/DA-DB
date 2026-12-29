//! 트랜잭션 상태와 수동 커밋. 엔진은 상태를 알려 주지 않아 연결 스레드가 문장의 종류로 안다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{
    CommandOutcome, CommitMode, Connection, ConnectionConfig, ConnectionPurpose, Execution,
    TransactionStatus, Value,
};

use common::{Db, command, connect, run, server_error, single};

/// 열 없는 문장을 실행하고 어떻게 끝났는지 돌려준다.
async fn outcome(conn: &mut dyn Connection, sql: &str) -> CommandOutcome {
    match conn.execute(sql).await.expect("실행되어야 한다") {
        Execution::Command { outcome, .. } => outcome,
        Execution::Rows(_) => panic!("열 없는 결과여야 한다: {sql}"),
    }
}

#[tokio::test]
async fn status_follows_statements() {
    let db = Db::new("CREATE TABLE t(a int PRIMARY KEY)").await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let watch = conn.transaction_watch();
    assert_eq!(watch.get(), TransactionStatus::Idle, "연결 직후");
    for (begin, end) in [
        ("BEGIN", "COMMIT"),
        ("BEGIN TRANSACTION", "END"),
        ("START TRANSACTION", "ROLLBACK"),
        ("/* 주석 */ begin", "abort"),
        ("BEGIN TRANSACTION READ ONLY", "COMMIT"),
    ] {
        command(conn, begin).await;
        assert_eq!(watch.get(), TransactionStatus::InTransaction, "{begin}");
        run(conn, "SELECT count(*) FROM t").await.unwrap();
        assert_eq!(watch.get(), TransactionStatus::InTransaction, "조회 뒤");
        command(conn, end).await;
        assert_eq!(watch.get(), TransactionStatus::Idle, "{end}");
    }
    // 트랜잭션 밖의 오류와 짝이 없는 끝내기는 상태를 바꾸지 않는다.
    server_error(conn, "SELECT nope").await;
    server_error(conn, "COMMIT").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
}

/// 오류 하나로 트랜잭션 전체가 못 쓰게 된다. 그 뒤의 `COMMIT`은 성공이라고 답하지만 되돌린다. 사용자에게 알려야 한다.
#[tokio::test]
async fn commit_after_an_error_is_reported_as_rolled_back() {
    let db = Db::new("CREATE TABLE t(a int PRIMARY KEY)").await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let watch = conn.transaction_watch();
    for broken in [
        "INSERT INTO t VALUES (1)",
        "SELECT nope",
        "SELEC",
        "SELECT 'x'::INTEGER",
        "BEGIN",
    ] {
        command(conn, "BEGIN").await;
        command(conn, "INSERT INTO t VALUES (1)").await;
        server_error(conn, broken).await;
        assert_eq!(watch.get(), TransactionStatus::Failed, "{broken}");
        let err = server_error(conn, "SELECT 1").await;
        assert!(err.message.contains("aborted"), "{broken}: {err}");
        assert_eq!(
            outcome(conn, "COMMIT").await,
            CommandOutcome::CommitRolledBack,
            "{broken}"
        );
        assert_eq!(watch.get(), TransactionStatus::Idle, "{broken}");
        assert_eq!(single(conn, "SELECT count(*) FROM t").await, Value::Int(0));
    }
    command(conn, "BEGIN").await;
    server_error(conn, "SELECT nope").await;
    assert_eq!(outcome(conn, "ROLLBACK").await, CommandOutcome::Done);
}

/// 두 연결이 같은 행을 고치면 늦은 쪽이 거절된다. 커밋할 때 겹치면 커밋이 실패하고 트랜잭션은 끝나 있다.
#[tokio::test]
async fn conflicts_between_connections_fail() {
    let db = Db::new("CREATE TABLE t(a int PRIMARY KEY, b int); INSERT INTO t VALUES (1, 0)").await;
    let mut first = connect(&db.config()).await;
    let mut second = connect(&db.config()).await;
    command(first.as_mut(), "BEGIN").await;
    command(second.as_mut(), "BEGIN").await;
    command(first.as_mut(), "UPDATE t SET b = 1").await;
    server_error(second.as_mut(), "UPDATE t SET b = 2").await;
    assert_eq!(second.transaction_watch().get(), TransactionStatus::Failed);
    command(second.as_mut(), "ROLLBACK").await;
    command(first.as_mut(), "COMMIT").await;

    for conn in [&mut first, &mut second] {
        command(conn.as_mut(), "BEGIN").await;
        command(conn.as_mut(), "INSERT INTO t VALUES (2, 0)").await;
    }
    command(first.as_mut(), "COMMIT").await;
    server_error(second.as_mut(), "COMMIT").await;
    assert_eq!(second.transaction_watch().get(), TransactionStatus::Idle);
    assert_eq!(
        single(second.as_mut(), "SELECT count(*) FROM t").await,
        Value::Int(2)
    );
}

#[tokio::test]
async fn manual_commit_opens_a_transaction_until_it_ends() {
    let db = Db::new("CREATE TABLE t(a int)").await;
    let manual = ConnectionConfig {
        commit: CommitMode::Manual,
        ..db.config()
    };
    let mut conn = connect(&manual).await;
    let mut other = connect(&db.config()).await;
    let watch = conn.transaction_watch();
    let count = "SELECT count(*) FROM t";

    command(conn.as_mut(), "INSERT INTO t VALUES (1)").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    assert_eq!(single(other.as_mut(), count).await, Value::Int(0));
    command(conn.as_mut(), "COMMIT").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
    assert_eq!(single(other.as_mut(), count).await, Value::Int(1));

    command(conn.as_mut(), "INSERT INTO t VALUES (2)").await;
    command(conn.as_mut(), "ROLLBACK").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
    assert_eq!(single(other.as_mut(), count).await, Value::Int(1));

    // 이 문장들도 트랜잭션 안에서 된다.
    for sql in ["CHECKPOINT", "VACUUM"] {
        run(conn.as_mut(), sql).await.unwrap();
        assert_eq!(watch.get(), TransactionStatus::InTransaction, "{sql}");
        command(conn.as_mut(), "COMMIT").await;
        assert_eq!(watch.get(), TransactionStatus::Idle, "{sql}");
    }

    conn.set_commit_mode(CommitMode::Auto).await.unwrap();
    assert_eq!(conn.commit_mode(), CommitMode::Auto);
    command(conn.as_mut(), "INSERT INTO t VALUES (3)").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
}

/// 트리 연결은 수동 커밋 설정이어도 자동 커밋이다. 열린 트랜잭션은 다른 연결의 변경을 보지 못한다.
#[tokio::test]
async fn the_catalog_connection_is_always_auto() {
    let db = Db::new("CREATE TABLE t(a int)").await;
    let catalog = ConnectionConfig {
        commit: CommitMode::Manual,
        purpose: ConnectionPurpose::Catalog,
        ..db.config()
    };
    let mut conn = connect(&catalog).await;
    assert_eq!(conn.commit_mode(), CommitMode::Auto);
    run(conn.as_mut(), "SELECT count(*) FROM t").await.unwrap();
    assert_eq!(conn.transaction_watch().get(), TransactionStatus::Idle);
}

#[tokio::test]
async fn read_only_connections_track_status() {
    let db = Db::new("").await;
    let mut conn = connect(&db.read_only()).await;
    let watch = conn.transaction_watch();
    command(conn.as_mut(), "BEGIN").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(conn.as_mut(), "ROLLBACK").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
}
