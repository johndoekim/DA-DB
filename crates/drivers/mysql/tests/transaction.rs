//! 트랜잭션 상태: OK·EOF 패킷의 상태 플래그를 따른다(#35).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::{Duration, Instant};

use dadb_core::{
    CommandOutcome, CommitMode, Connection, ConnectionConfig, ConnectionPurpose, Execution,
    TransactionStatus, Value,
};

use common::{
    CHUNK, MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, Running, Server, WAIT,
    all_rows, command, connect, native_code, numbers_sql, start,
};

/// 열 없는 문장을 실행하고 어떻게 끝났는지 돌려준다.
async fn outcome(conn: &mut dyn Connection, sql: &str) -> CommandOutcome {
    match conn.execute(sql).await.expect("실행해야 한다") {
        Execution::Command { outcome, .. } => outcome,
        Execution::Rows(_) => panic!("열 없는 결과여야 한다: {sql}"),
    }
}

/// 열 없는 문장을 실행해 본다. 에러면 그 고유 번호.
async fn try_command(conn: &mut dyn Connection, sql: &str) -> Result<(), Option<i32>> {
    match conn.execute(sql).await {
        Ok(Execution::Command { .. }) => Ok(()),
        Ok(Execution::Rows(_)) => panic!("열 없는 결과여야 한다: {sql}"),
        Err(err) => Err(native_code(&err)),
    }
}

/// 잠금을 기다리는 트랜잭션.
const LOCK_WAIT: &str =
    "SELECT trx_id FROM information_schema.INNODB_TRX WHERE trx_state = 'LOCK WAIT'";

/// `INNODB_TRX`를 다시 읽기까지 쉬는 시간. `InnoDB` 엔진은 이 표를 캐시에서 보여 주고, 마지막으로 읽은 지 0.1초가 지나지
/// 않았으면 캐시를 새로 채우지 않는다. 그보다 자주 읽으면 잠금 대기가 생기기 전에 채운 캐시를 계속 보게 된다
/// (MySQL 8.4·9.7, MariaDB 11.8·12.3에서 확인).
const LOCK_WAIT_POLL: Duration = Duration::from_millis(200);

/// 잠금을 기다리는 트랜잭션이 생길 때까지 관리자 연결로 본다.
async fn wait_for_lock_wait(root: &mut dyn Connection) {
    let start = Instant::now();
    while all_rows(root, LOCK_WAIT).await.is_empty() {
        assert!(
            start.elapsed() < WAIT,
            "잠금을 기다리는 트랜잭션이 생겨야 한다"
        );
        tokio::time::sleep(LOCK_WAIT_POLL).await;
    }
}

/// 문장 에러는 그 문장만 되돌린다. 뒤의 COMMIT은 앞의 변경을 커밋한다. PostgreSQL 서버처럼 롤백으로 바뀌지 않는다.
async fn commit_after_statement_error(conn: &mut dyn Connection) {
    command(conn, "BEGIN").await;
    command(conn, "INSERT INTO tx VALUES (2)").await;
    let err = conn
        .execute("INSERT INTO tx VALUES (2)")
        .await
        .expect_err("중복 키");
    assert_eq!(native_code(&err), Some(1062));
    assert_eq!(outcome(conn, "COMMIT").await, CommandOutcome::Done);
    assert_eq!(
        all_rows(conn, "SELECT id FROM tx WHERE id = 2").await,
        [[Value::Int(2)]]
    );
}

/// 교착은 그 에러가 나는 때에 희생된 트랜잭션 전체를 되돌린다. 사용자는 그 에러로 알고, 뒤의 COMMIT은 에러 없이
/// 끝난다(되돌릴 것이 없다).
async fn commit_after_deadlock(running: &Running) {
    let config = running.config().await;
    let mut first = connect(&config).await;
    let mut second = connect(&config).await;
    let mut root = connect(&running.root_config().await).await;
    let (a, b, root) = (first.as_mut(), second.as_mut(), root.as_mut());
    command(a, "CREATE TABLE dl (id INT PRIMARY KEY, v INT)").await;
    command(a, "INSERT INTO dl VALUES (1, 0), (2, 0)").await;

    command(a, "BEGIN").await;
    command(a, "UPDATE dl SET v = 10 WHERE id = 1").await;
    command(b, "BEGIN").await;
    command(b, "UPDATE dl SET v = 20 WHERE id = 2").await;
    // 관리자 연결이 a보다 먼저 서버에 닿는 경우(CI에서 생긴다)를 늘 만든다. 잠금 대기가 생기기 전에 읽어 둔다.
    assert_eq!(all_rows(root, LOCK_WAIT).await, Vec::<Vec<Value>>::new());
    // a가 b의 행을 기다리는 것을 본 뒤 b가 a의 행을 잠근다. 서버가 한쪽을 골라 되돌린다.
    let (a_result, b_result) =
        tokio::join!(try_command(a, "UPDATE dl SET v = 11 WHERE id = 2"), async {
            wait_for_lock_wait(root).await;
            try_command(b, "UPDATE dl SET v = 21 WHERE id = 1").await
        });
    let expected = match (a_result, b_result) {
        (Ok(()), Err(Some(1213))) => [[1, 10], [2, 11]],
        (Err(Some(1213)), Ok(())) => [[1, 21], [2, 20]],
        other => panic!("한쪽만 교착 에러여야 한다: {other:?}"),
    };
    assert_eq!(outcome(a, "COMMIT").await, CommandOutcome::Done);
    assert_eq!(outcome(b, "COMMIT").await, CommandOutcome::Done);
    let expected: Vec<Vec<Value>> = expected
        .iter()
        .map(|row| row.iter().map(|&v| Value::Int(v)).collect())
        .collect();
    assert_eq!(
        all_rows(a, "SELECT id, v FROM dl ORDER BY id").await,
        expected
    );
}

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

    commit_after_statement_error(conn).await;
    commit_after_deadlock(&running).await;
    manual_commit_mode(&running).await;
    cancelled_read_keeps_transaction(&running).await;
}

/// 서버가 KILL을 받으면 1317로 멈추는, 오래 걸리는 읽기(행마다 5초). `tests/cancel.rs`의 문장과 같은 꼴이다.
const LONG_READ: &str = "SELECT * FROM (SELECT 1 AS x UNION ALL SELECT 2 UNION ALL SELECT 3 \
     UNION ALL SELECT 4 UNION ALL SELECT 5 UNION ALL SELECT 6) AS t WHERE SLEEP(5) = 0";

/// 트랜잭션 안의 읽기를 취소해도(KILL QUERY) 트랜잭션과 앞의 쓰기가 남는다. 열린 결과 닫기 규칙이 MySQL·MariaDB 서버에서
/// 트랜잭션 안 읽기를 취소하는 근거다(`cancel_keeps_transaction`, 54-3, #63 최종 검토).
async fn cancelled_read_keeps_transaction(running: &Running) {
    let config = running.config().await;
    let mut conn = connect(&config).await;
    let mut other = connect(&config).await;
    let watch = conn.transaction_watch();
    let cancel = conn.cancel_handle();
    command(conn.as_mut(), "CREATE TABLE rc (id INT PRIMARY KEY)").await;
    command(conn.as_mut(), "BEGIN").await;
    command(conn.as_mut(), "INSERT INTO rc VALUES (1)").await;
    cancel.reset();

    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        cancel.cancel().await
    });
    let read = async {
        if let Execution::Rows(mut stream) = conn.execute(LONG_READ).await? {
            while stream.next_chunk(CHUNK).await?.is_some() {}
        }
        Ok::<_, dadb_core::QueryError>(())
    }
    .await;
    canceller
        .await
        .expect("취소 작업이 끝나야 한다")
        .expect("취소 요청이 닿아야 한다");

    assert!(
        matches!(read, Err(dadb_core::QueryError::Cancelled)),
        "{read:?}"
    );
    assert_eq!(
        watch.get(),
        TransactionStatus::InTransaction,
        "읽기 취소 뒤"
    );
    conn.cancel_handle().reset();
    // 같은 트랜잭션에서 앞의 쓰기가 보이고, 다른 연결에서는 커밋 전이라 보이지 않는다.
    assert_eq!(
        all_rows(conn.as_mut(), "SELECT id FROM rc").await,
        [[Value::Int(1)]]
    );
    assert_eq!(
        all_rows(other.as_mut(), "SELECT id FROM rc").await,
        Vec::<Vec<Value>>::new()
    );
    command(conn.as_mut(), "COMMIT").await;
    assert_eq!(
        all_rows(other.as_mut(), "SELECT id FROM rc").await,
        [[Value::Int(1)]]
    );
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

/// 수동 커밋(#63): 연결 설정의 커밋 방식으로 서버의 `autocommit`을 끄고, 연결 중에 바꾼다. 트리 연결은 자동이다.
async fn manual_commit_mode(running: &Running) {
    let config = running.config().await;
    let manual = ConnectionConfig {
        commit: CommitMode::Manual,
        ..config.clone()
    };
    let mut other = connect(&config).await;
    command(other.as_mut(), "CREATE TABLE mc (id INT PRIMARY KEY)").await;
    let mut conn = connect(&manual).await;
    let watch = conn.transaction_watch();
    assert_eq!(conn.commit_mode(), CommitMode::Manual);
    let rows = |rows: Vec<Vec<Value>>| rows.len();

    command(conn.as_mut(), "INSERT INTO mc VALUES (1)").await;
    assert_eq!(
        watch.get(),
        TransactionStatus::InTransaction,
        "수동 INSERT 뒤"
    );
    assert_eq!(rows(all_rows(other.as_mut(), "SELECT id FROM mc").await), 0);
    command(conn.as_mut(), "COMMIT").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
    assert_eq!(rows(all_rows(other.as_mut(), "SELECT id FROM mc").await), 1);

    command(conn.as_mut(), "INSERT INTO mc VALUES (2)").await;
    command(conn.as_mut(), "ROLLBACK").await;
    assert_eq!(rows(all_rows(other.as_mut(), "SELECT id FROM mc").await), 1);

    conn.set_commit_mode(CommitMode::Auto)
        .await
        .expect("자동으로 바꿔야 한다");
    command(conn.as_mut(), "INSERT INTO mc VALUES (3)").await;
    assert_eq!(watch.get(), TransactionStatus::Idle, "자동 INSERT 뒤");
    assert_eq!(rows(all_rows(other.as_mut(), "SELECT id FROM mc").await), 2);

    let catalog = ConnectionConfig {
        purpose: ConnectionPurpose::Catalog,
        ..manual
    };
    let mut tree = connect(&catalog).await;
    assert_eq!(tree.commit_mode(), CommitMode::Auto);
    command(tree.as_mut(), "INSERT INTO mc VALUES (4)").await;
    assert_eq!(tree.transaction_watch().get(), TransactionStatus::Idle);
    // KILL QUERY는 그 문장만 멈춘다(54-3).
    assert!(dadb_core::Driver::cancel_keeps_transaction(
        &dadb_driver_mysql::MySqlDriver,
        "SELECT 1"
    ));
}
