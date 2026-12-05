//! 트랜잭션 상태: OK·EOF 패킷의 상태 플래그를 따른다(#35).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{Execution, TransactionStatus};

use common::{
    CHUNK, MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, Server, all_rows,
    command, connect, numbers_sql, start,
};

async fn checks(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.config().await).await;
    let conn = conn.as_mut();
    let watch = conn.transaction_watch();
    command(conn, "CREATE TABLE tx (id INT PRIMARY KEY)").await;
    assert_eq!(watch.get(), TransactionStatus::Idle, "연결 직후");

    command(conn, "BEGIN").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction, "BEGIN 뒤");
    command(conn, "INSERT INTO tx VALUES (1)").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction, "INSERT 뒤");
    command(conn, "COMMIT").await;
    assert_eq!(watch.get(), TransactionStatus::Idle, "COMMIT 뒤");

    command(conn, "START TRANSACTION").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(conn, "ROLLBACK").await;
    assert_eq!(watch.get(), TransactionStatus::Idle, "ROLLBACK 뒤");

    // ERR 패킷에는 상태가 없다. 이 에러는 트랜잭션을 끝내지 않으므로 그대로 남는다.
    command(conn, "BEGIN").await;
    conn.execute("SELECT * FROM missing_table")
        .await
        .expect_err("없는 테이블");
    assert_eq!(watch.get(), TransactionStatus::InTransaction, "에러 뒤");
    command(conn, "ROLLBACK").await;

    // 자동 커밋을 끄면 테이블을 읽는 첫 문장이 트랜잭션을 연다. 테이블을 읽지 않는 `SELECT 1`은 열지 않는다.
    command(conn, "SET autocommit = 0").await;
    all_rows(conn, "SELECT 1").await;
    assert_eq!(watch.get(), TransactionStatus::Idle, "테이블을 읽지 않음");
    all_rows(conn, "SELECT id FROM tx").await;
    assert_eq!(
        watch.get(),
        TransactionStatus::InTransaction,
        "autocommit=0"
    );
    command(conn, "COMMIT").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
    command(conn, "SET autocommit = 1").await;

    // 결과를 연 채로도 상태가 맞다. 버린 뒤 다음 문장이 남은 행을 받아서 버린다.
    let sql = numbers_sql(conn, 10_000).await;
    command(conn, "BEGIN").await;
    {
        let Execution::Rows(mut stream) = conn.execute(&sql).await.expect("실행해야 한다")
        else {
            panic!("열 있는 결과여야 한다");
        };
        stream.next_chunk(CHUNK).await.expect("첫 묶음");
        assert!(!stream.finished());
    }
    assert_eq!(
        watch.get(),
        TransactionStatus::InTransaction,
        "결과를 연 채"
    );
    command(conn, "COMMIT").await;
    assert_eq!(watch.get(), TransactionStatus::Idle, "버린 결과 뒤 COMMIT");
}

#[tokio::test]
async fn mysql_latest() {
    checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mysql_previous() {
    checks(Server::MySql(MYSQL_PREVIOUS)).await;
}

#[tokio::test]
async fn mariadb_latest() {
    checks(Server::MariaDb(MARIADB_LATEST)).await;
}

#[tokio::test]
async fn mariadb_previous() {
    checks(Server::MariaDb(MARIADB_PREVIOUS)).await;
}
