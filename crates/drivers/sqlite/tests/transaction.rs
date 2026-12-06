//! 트랜잭션 상태: 엔진의 자동 커밋 여부(`sqlite3_get_autocommit`)를 따른다(#35).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{CommandOutcome, Connection, Execution, QueryError, TransactionStatus, Value};

use common::{CHUNK, Db, all_rows, connect, numbers};

async fn command(conn: &mut dyn Connection, sql: &str) {
    outcome(conn, sql).await;
}

/// 열 없는 문장을 실행하고 어떻게 끝났는지 돌려준다.
async fn outcome(conn: &mut dyn Connection, sql: &str) -> CommandOutcome {
    match conn.execute(sql).await.expect("실행되어야 한다") {
        Execution::Command { outcome, .. } => outcome,
        Execution::Rows(_) => panic!("열 없는 결과여야 한다: {sql}"),
    }
}

/// SQLite 엔진에는 에러 없이 롤백으로 끝나는 COMMIT이 없다. 문장 에러는 그 문장만 되돌리고, 트랜잭션 전체를
/// 되돌리는 에러 뒤의 COMMIT은 에러다.
#[tokio::test]
async fn commit_after_errors_is_plain() {
    let db = Db::new("CREATE TABLE tx (id INTEGER PRIMARY KEY);");
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let watch = conn.transaction_watch();

    command(conn, "BEGIN").await;
    command(conn, "INSERT INTO tx VALUES (1)").await;
    conn.execute("INSERT INTO tx VALUES (1)")
        .await
        .expect_err("중복 키");
    assert_eq!(outcome(conn, "COMMIT").await, CommandOutcome::Done);
    assert_eq!(all_rows(conn, "SELECT id FROM tx").await, [[Value::Int(1)]]);

    command(conn, "BEGIN").await;
    command(conn, "INSERT INTO tx VALUES (2)").await;
    conn.execute("INSERT OR ROLLBACK INTO tx VALUES (1)")
        .await
        .expect_err("중복 키로 트랜잭션 전체를 되돌린다");
    assert_eq!(watch.get(), TransactionStatus::Idle, "되돌린 뒤");
    let result = conn.execute("COMMIT").await.map(|_| ());
    assert!(
        matches!(result, Err(QueryError::Server(_))),
        "트랜잭션이 없다는 에러여야 한다: {result:?}"
    );
    assert_eq!(all_rows(conn, "SELECT id FROM tx").await, [[Value::Int(1)]]);
}

#[tokio::test]
async fn status_follows_statements() {
    let db = Db::new("CREATE TABLE tx (id INTEGER PRIMARY KEY);");
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let watch = conn.transaction_watch();
    assert_eq!(watch.get(), TransactionStatus::Idle, "연결 직후");

    command(conn, "BEGIN").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction, "BEGIN 뒤");
    command(conn, "INSERT INTO tx VALUES (1)").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction, "INSERT 뒤");
    command(conn, "COMMIT").await;
    assert_eq!(watch.get(), TransactionStatus::Idle, "COMMIT 뒤");

    command(conn, "BEGIN").await;
    command(conn, "ROLLBACK").await;
    assert_eq!(watch.get(), TransactionStatus::Idle, "ROLLBACK 뒤");

    // 제약 위반은 그 문장만 되돌리고 트랜잭션은 남긴다.
    command(conn, "BEGIN").await;
    command(conn, "INSERT INTO tx VALUES (2)").await;
    conn.execute("INSERT INTO tx VALUES (2)")
        .await
        .expect_err("중복 키");
    assert_eq!(watch.get(), TransactionStatus::InTransaction, "에러 뒤");

    // 결과를 연 채로도 상태가 맞다.
    let sql = format!("{} SELECT i, printf('%0200d', i) FROM n", numbers(200_000));
    {
        let Execution::Rows(mut stream) = conn.execute(&sql).await.expect("실행되어야 한다")
        else {
            panic!("열 있는 결과여야 한다");
        };
        stream.next_chunk(CHUNK).await.expect("첫 묶음");
        assert_eq!(
            watch.get(),
            TransactionStatus::InTransaction,
            "결과를 연 채"
        );
    }
    command(conn, "COMMIT").await;
    assert_eq!(watch.get(), TransactionStatus::Idle, "버린 결과 뒤 COMMIT");
}

#[tokio::test]
async fn read_only_connection_tracks_status() {
    let db = Db::new("CREATE TABLE tx (id INTEGER PRIMARY KEY);");
    let mut conn = connect(&db.read_only()).await;
    let conn = conn.as_mut();
    let watch = conn.transaction_watch();

    command(conn, "BEGIN").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(conn, "ROLLBACK").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
}
