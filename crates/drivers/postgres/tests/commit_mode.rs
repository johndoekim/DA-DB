//! 수동 커밋(#63): 트랜잭션 밖의 문장 앞에 드라이버가 `BEGIN`을 보낸다. 명령의 행 수(53-1).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{
    CommitMode, Connection, ConnectionConfig, ConnectionPurpose, TransactionStatus, Value,
};

use common::{all_rows, command, connect, start_postgres};

/// 다른 연결에서 본 `t`의 행 수.
async fn rows_in_t(other: &mut dyn Connection) -> Vec<Vec<Value>> {
    all_rows(other, "SELECT count(*)::int4 FROM t").await
}

#[tokio::test(flavor = "multi_thread")]
async fn manual_commit_opens_transaction_until_commit_or_rollback() {
    let (_pg, config) = start_postgres().await;
    let mut other = connect(&config).await;
    command(other.as_mut(), "CREATE TABLE t (a int4)").await;
    let manual = ConnectionConfig {
        commit: CommitMode::Manual,
        ..config.clone()
    };
    let mut conn = connect(&manual).await;
    let watch = conn.transaction_watch();
    assert_eq!(conn.commit_mode(), CommitMode::Manual);

    command(conn.as_mut(), "INSERT INTO t VALUES (1)").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    assert_eq!(rows_in_t(other.as_mut()).await, vec![vec![Value::Int(0)]]);
    command(conn.as_mut(), "COMMIT").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
    assert_eq!(rows_in_t(other.as_mut()).await, vec![vec![Value::Int(1)]]);

    // 읽기도 트랜잭션을 연다(psql `AUTOCOMMIT off`와 같다).
    all_rows(conn.as_mut(), "SELECT 1").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(conn.as_mut(), "INSERT INTO t VALUES (2)").await;
    command(conn.as_mut(), "ROLLBACK").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
    assert_eq!(rows_in_t(other.as_mut()).await, vec![vec![Value::Int(1)]]);
}

/// 트랜잭션 블록 안에서 실행할 수 없는 문장에는 `BEGIN`을 붙이지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn manual_commit_runs_block_outside_statements() {
    let (_pg, config) = start_postgres().await;
    let manual = ConnectionConfig {
        commit: CommitMode::Manual,
        ..config.clone()
    };
    let mut conn = connect(&manual).await;
    let watch = conn.transaction_watch();

    command(conn.as_mut(), "VACUUM").await;
    command(conn.as_mut(), "CREATE DATABASE made_in_manual").await;

    assert_eq!(watch.get(), TransactionStatus::Idle);
    let mut other = connect(&config).await;
    assert_eq!(
        all_rows(
            other.as_mut(),
            "SELECT count(*)::int4 FROM pg_database WHERE datname = 'made_in_manual'"
        )
        .await,
        vec![vec![Value::Int(1)]]
    );
}

/// 자동으로 바꾸면 다음 문장부터 바로 커밋된다. 수동으로 바꾸면 다음 문장부터 트랜잭션을 연다.
#[tokio::test(flavor = "multi_thread")]
async fn commit_mode_can_change_while_connected() {
    let (_pg, config) = start_postgres().await;
    let mut other = connect(&config).await;
    command(other.as_mut(), "CREATE TABLE t (a int4)").await;
    let mut conn = connect(&config).await;
    let watch = conn.transaction_watch();

    conn.set_commit_mode(CommitMode::Manual).await.unwrap();
    command(conn.as_mut(), "INSERT INTO t VALUES (1)").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(conn.as_mut(), "COMMIT").await;

    conn.set_commit_mode(CommitMode::Auto).await.unwrap();
    command(conn.as_mut(), "INSERT INTO t VALUES (2)").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
    assert_eq!(rows_in_t(other.as_mut()).await, vec![vec![Value::Int(2)]]);
}

/// 트리 연결은 수동 커밋 설정이어도 자동 커밋이다.
#[tokio::test(flavor = "multi_thread")]
async fn catalog_connection_is_always_auto() {
    let (_pg, config) = start_postgres().await;
    let catalog = ConnectionConfig {
        commit: CommitMode::Manual,
        purpose: ConnectionPurpose::Catalog,
        ..config.clone()
    };
    let mut conn = connect(&catalog).await;

    all_rows(conn.as_mut(), "SELECT 1").await;

    assert_eq!(conn.commit_mode(), CommitMode::Auto);
    assert_eq!(conn.transaction_watch().get(), TransactionStatus::Idle);
    // 트랜잭션 안의 취소는 읽기라도 트랜잭션을 실패시킨다(54-3).
    assert!(!dadb_core::Driver::read_cancel_keeps_transaction(
        &dadb_driver_postgres::PostgresDriver
    ));
}

/// 행 수가 없는 명령은 행 수 없이 알린다(53-1). `tokio-postgres`는 0행으로 바꾼다.
#[tokio::test(flavor = "multi_thread")]
async fn commands_without_row_count_have_none() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    assert_eq!(
        command(conn.as_mut(), "CREATE TABLE t (a int4)").await,
        None
    );
    assert_eq!(command(conn.as_mut(), "BEGIN").await, None);
    assert_eq!(
        command(conn.as_mut(), "INSERT INTO t VALUES (1), (2)").await,
        Some(2)
    );
    assert_eq!(
        command(conn.as_mut(), "UPDATE t SET a = 3 WHERE false").await,
        Some(0)
    );
    assert_eq!(command(conn.as_mut(), "COMMIT").await, None);
    assert_eq!(command(conn.as_mut(), "SET work_mem = '4MB'").await, None);
    assert_eq!(
        command(conn.as_mut(), "CREATE TABLE u AS SELECT * FROM t").await,
        Some(2)
    );
}
