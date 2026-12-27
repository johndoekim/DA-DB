//! 트랜잭션 상태: 서버가 `ReadyForQuery`에 실어 보내는 상태 바이트를 따른다(#35).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::Duration;

use dadb_core::{
    AccessMode, CommandOutcome, Connection, ConnectionConfig, Execution, QueryError, TlsMode,
    TransactionStatus, TransactionWatch,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use common::tls::{TestCa, TlsProtocol, Validity, ssl_in_use, start_tls_postgres};
use common::{
    CHUNK, NetConfig, all_rows, backend_pid, cancel_during, command, connect, first_chunk,
    observer, start_postgres, wait_until,
};

/// 10만 행, 행마다 긴 글자 열이 있는 결과. 소켓 읽기와 TLS 레코드 경계에 메시지가 걸친다.
const WIDE_ROWS: &str = "SELECT g, repeat('가', 100 + g % 300) FROM generate_series(1, 100000) g";

async fn expect_server_error(conn: &mut dyn Connection, sql: &str) {
    let result = conn.execute(sql).await;
    assert!(
        matches!(result, Err(QueryError::Server(_))),
        "{sql}: {result:?}"
    );
}

/// 열 없는 문장을 실행하고 어떻게 끝났는지 돌려준다.
async fn outcome(conn: &mut dyn Connection, sql: &str) -> CommandOutcome {
    match conn.execute(sql).await.expect("실행되어야 한다") {
        Execution::Command { outcome, .. } => outcome,
        Execution::Rows(_) => panic!("열이 없는 결과여야 한다: {sql}"),
    }
}

/// BEGIN, 큰 결과, 트랜잭션 안의 에러, 롤백되는 COMMIT 차례로 본다. 평문·TLS 테스트가 함께 쓴다.
async fn walk_through(conn: &mut dyn Connection, watch: &TransactionWatch) {
    assert_eq!(watch.get(), TransactionStatus::Idle, "연결 직후");
    command(conn, "BEGIN").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction, "BEGIN 뒤");
    assert_eq!(all_rows(conn, WIDE_ROWS).await.len(), 100_000);
    assert_eq!(watch.get(), TransactionStatus::InTransaction, "큰 결과 뒤");
    expect_server_error(conn, "SELECT 1/0").await;
    assert_eq!(watch.get(), TransactionStatus::Failed, "에러 뒤");
    assert_eq!(
        outcome(conn, "COMMIT").await,
        CommandOutcome::CommitRolledBack
    );
    assert_eq!(watch.get(), TransactionStatus::Idle, "롤백된 COMMIT 뒤");
}

/// 트랜잭션을 열고 `kept`에 행 하나를 넣은 뒤 에러로 실패 상태를 만든다.
async fn fail_transaction(conn: &mut dyn Connection, watch: &TransactionWatch) {
    command(conn, "BEGIN").await;
    command(conn, "INSERT INTO kept VALUES (1)").await;
    expect_server_error(conn, "SELECT 1/0").await;
    assert_eq!(watch.get(), TransactionStatus::Failed);
}

async fn kept_rows(conn: &mut dyn Connection) -> usize {
    all_rows(conn, "SELECT id FROM kept").await.len()
}

/// 실패한 트랜잭션의 커밋 문장은 에러 없이 롤백으로 끝난다. 드라이버가 그렇게 알린다.
#[tokio::test(flavor = "multi_thread")]
async fn commit_of_failed_transaction_is_rolled_back() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let watch = conn.transaction_watch();
    let conn = &mut *conn;
    command(conn, "CREATE TABLE kept (id int)").await;

    for commit in ["COMMIT", "END", "/* 끝 */ commit work"] {
        fail_transaction(conn, &watch).await;
        assert_eq!(
            outcome(conn, commit).await,
            CommandOutcome::CommitRolledBack,
            "{commit}"
        );
        assert_eq!(watch.get(), TransactionStatus::Idle, "{commit}");
    }
    assert_eq!(kept_rows(conn).await, 0, "넣은 행은 모두 롤백됐다");

    // 롤백한 뒤 새 트랜잭션을 연다.
    fail_transaction(conn, &watch).await;
    assert_eq!(
        outcome(conn, "COMMIT AND CHAIN").await,
        CommandOutcome::CommitRolledBack
    );
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(conn, "ROLLBACK").await;
}

/// 커밋된 COMMIT, 태그가 `ROLLBACK`인 다른 문장, 그 뒤의 COMMIT은 알리지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn commit_outcome_is_done_otherwise() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let watch = conn.transaction_watch();
    let conn = &mut *conn;
    command(conn, "CREATE TABLE kept (id int)").await;

    command(conn, "BEGIN").await;
    command(conn, "INSERT INTO kept VALUES (1)").await;
    assert_eq!(outcome(conn, "COMMIT").await, CommandOutcome::Done);
    assert_eq!(kept_rows(conn).await, 1);
    assert_eq!(
        outcome(conn, "COMMIT").await,
        CommandOutcome::Done,
        "트랜잭션 밖(경고만)"
    );

    fail_transaction(conn, &watch).await;
    assert_eq!(
        outcome(conn, "ROLLBACK").await,
        CommandOutcome::Done,
        "실패 상태의 ROLLBACK"
    );
    assert_eq!(
        outcome(conn, "COMMIT").await,
        CommandOutcome::Done,
        "ROLLBACK 다음의 COMMIT"
    );

    command(conn, "BEGIN").await;
    command(conn, "SAVEPOINT s").await;
    expect_server_error(conn, "SELECT 1/0").await;
    assert_eq!(
        outcome(conn, "ROLLBACK TO SAVEPOINT s").await,
        CommandOutcome::Done
    );
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    assert_eq!(outcome(conn, "ABORT").await, CommandOutcome::Done);
    assert_eq!(kept_rows(conn).await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn status_follows_begin_commit_rollback() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let watch = conn.transaction_watch();
    let conn = &mut *conn;

    assert_eq!(watch.get(), TransactionStatus::Idle, "연결 직후");
    command(conn, "BEGIN").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction, "BEGIN 뒤");
    command(conn, "CREATE TEMP TABLE t (id int)").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction, "CREATE 뒤");
    command(conn, "COMMIT").await;
    assert_eq!(watch.get(), TransactionStatus::Idle, "COMMIT 뒤");
    command(conn, "BEGIN").await;
    command(conn, "ROLLBACK").await;
    assert_eq!(watch.get(), TransactionStatus::Idle, "ROLLBACK 뒤");
}

#[tokio::test(flavor = "multi_thread")]
async fn error_in_transaction_is_failed_at_once() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let watch = conn.transaction_watch();
    let conn = &mut *conn;

    expect_server_error(conn, "SELECT 1/0").await;
    assert_eq!(watch.get(), TransactionStatus::Idle, "트랜잭션 밖의 에러");

    command(conn, "BEGIN").await;
    expect_server_error(conn, "SELECT 1/0").await;
    assert_eq!(
        watch.get(),
        TransactionStatus::Failed,
        "에러를 돌려받은 그때"
    );
    // 실패한 트랜잭션에서는 prepare가 거절된다. 그 에러 뒤에도 실패 상태다.
    expect_server_error(conn, "SELECT 1").await;
    assert_eq!(watch.get(), TransactionStatus::Failed, "거절된 문장 뒤");
    command(conn, "ROLLBACK").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
}

#[tokio::test(flavor = "multi_thread")]
async fn error_while_streaming_is_failed_at_once() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let watch = conn.transaction_watch();
    let conn = &mut *conn;

    command(conn, "BEGIN").await;
    // 첫 묶음 뒤에 0으로 나누는 행이 온다. 에러는 `next_chunk`가 돌려준다.
    let Execution::Rows(mut stream) = conn
        .execute("SELECT 1 / (5000 - g) FROM generate_series(1, 6000) g")
        .await
        .expect("실행되어야 한다")
    else {
        panic!("열이 있는 결과여야 한다");
    };
    let mut failed = None;
    while failed.is_none() {
        match stream.next_chunk(CHUNK).await {
            Ok(Some(_)) => {}
            Ok(None) => panic!("에러로 끝나야 한다"),
            Err(err) => failed = Some(err),
        }
    }
    assert!(matches!(failed, Some(QueryError::Server(_))), "{failed:?}");
    assert_eq!(
        watch.get(),
        TransactionStatus::Failed,
        "에러를 돌려받은 그때"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn savepoint_recovers_failed_transaction() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let watch = conn.transaction_watch();
    let conn = &mut *conn;

    command(conn, "BEGIN").await;
    command(conn, "SAVEPOINT s").await;
    expect_server_error(conn, "SELECT 1/0").await;
    assert_eq!(watch.get(), TransactionStatus::Failed);
    command(conn, "ROLLBACK TO SAVEPOINT s").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(conn, "ROLLBACK").await;
}

/// 지연 제약에 걸린 COMMIT은 에러를 내고 트랜잭션을 끝낸다. 실패 상태가 아니라 밖이다.
#[tokio::test(flavor = "multi_thread")]
async fn failed_commit_is_idle() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let watch = conn.transaction_watch();
    let conn = &mut *conn;
    command(conn, "CREATE TABLE parent (id int PRIMARY KEY)").await;
    command(
        conn,
        "CREATE TABLE child (parent int REFERENCES parent DEFERRABLE INITIALLY DEFERRED)",
    )
    .await;

    command(conn, "BEGIN").await;
    command(conn, "INSERT INTO child VALUES (1)").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    expect_server_error(conn, "COMMIT").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
}

/// 저장점을 두지 않는 문장(따옴표로 쓴 함수 이름을 몰라서)을 취소한다.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_in_transaction_is_failed_at_once() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let watch = conn.transaction_watch();
    let cancel = conn.cancel_handle();
    let pid = backend_pid(&mut *conn).await;

    command(&mut *conn, "BEGIN").await;
    cancel.reset();
    let (result, _) = cancel_during(
        first_chunk(&mut *conn, r#"SELECT "pg_sleep"(30)"#),
        &*cancel,
        &observer,
        pid,
    )
    .await;

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    assert_eq!(
        watch.get(),
        TransactionStatus::Failed,
        "취소를 돌려받은 그때"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn large_result_keeps_status_plain() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let watch = conn.transaction_watch();
    walk_through(&mut *conn, &watch).await;
}

/// 다 받지 않은 결과를 버린 뒤 다음 문장은 남은 행을 받은 뒤에 돌아온다. 그때 상태가 맞다.
#[tokio::test(flavor = "multi_thread")]
async fn dropped_result_then_next_statement() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let watch = conn.transaction_watch();
    let conn = &mut *conn;

    command(conn, "BEGIN").await;
    first_chunk(conn, WIDE_ROWS).await.expect("첫 묶음");
    assert_eq!(all_rows(conn, "SELECT 1").await.len(), 1);
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(conn, "COMMIT").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_connection_tracks_status() {
    let (_pg, mut config) = start_postgres().await;
    config.access = AccessMode::ReadOnly;
    let mut conn = connect(&config).await;
    let watch = conn.transaction_watch();

    command(&mut *conn, "BEGIN").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(&mut *conn, "ROLLBACK").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
}

/// `SSLRequest`를 보내지 않는 길(모드 `Disable`).
#[tokio::test(flavor = "multi_thread")]
async fn disabled_tls_tracks_status() {
    let (_pg, mut config) = start_postgres().await;
    config.net().tls = TlsMode::Disable;
    let mut conn = connect(&config).await;
    let watch = conn.transaction_watch();

    command(&mut *conn, "BEGIN").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
}

#[tokio::test(flavor = "multi_thread")]
async fn tls_connection_tracks_status() {
    let ca = TestCa::new("테스트 CA");
    let cert = ca.issue(&["localhost", "127.0.0.1"], Validity::Current);
    let (_pg, mut config) = start_tls_postgres(&cert, TlsProtocol::Any).await;
    config.net().tls = TlsMode::Require;
    let mut conn = connect(&config).await;
    assert!(ssl_in_use(&mut *conn).await);
    let watch = conn.transaction_watch();

    walk_through(&mut *conn, &watch).await;
}

/// 에러 응답 뒤의 `ReadyForQuery`를 늦게 넘기는 시간. 드라이버가 기다리는 상한(1초)보다 짧다.
const LATE_READY: Duration = Duration::from_millis(200);

/// 드라이버가 기다리는 상한(1초)보다 늦게 넘기는 시간.
const TOO_LATE_READY: Duration = Duration::from_millis(1500);

/// 서버가 보내는 메시지를 하나씩 넘기되, 에러 응답 바로 뒤의 `ReadyForQuery`는 `late`만큼 늦게 넘기는 프록시.
/// 실제 네트워크에서 에러 응답과 상태가 따로 닿는 경우를 만든다. 서버가 보내는 모든 바이트가 메시지 틀을 갖도록
/// TLS 모드 `Disable`로만 쓴다(`SSLRequest`의 한 바이트 답이 없다).
async fn start_late_ready_proxy(host: String, port: u16, late: Duration) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("프록시가 포트를 열 수 있어야 한다");
    let proxy_port = listener
        .local_addr()
        .expect("프록시 주소를 알아야 한다")
        .port();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            tokio::spawn(relay_late_ready(client, host.clone(), port, late));
        }
    });
    proxy_port
}

async fn relay_late_ready(client: TcpStream, host: String, port: u16, late: Duration) {
    let server = TcpStream::connect((host.as_str(), port))
        .await
        .expect("프록시가 서버에 닿아야 한다");
    let (mut client_read, mut client_write) = client.into_split();
    let (mut server_read, mut server_write) = server.into_split();
    let upstream = tokio::spawn(async move {
        let _ = tokio::io::copy(&mut client_read, &mut server_write).await;
    });
    let mut previous = 0_u8;
    loop {
        let mut header = [0_u8; 5];
        if server_read.read_exact(&mut header).await.is_err() {
            break;
        }
        let [kind, len @ ..] = header;
        let len = usize::try_from(u32::from_be_bytes(len)).expect("u32는 usize에 들어간다");
        let mut message = header.to_vec();
        message.resize(1 + len, 0);
        if server_read.read_exact(&mut message[5..]).await.is_err() {
            break;
        }
        if kind == b'Z' && previous == b'E' {
            tokio::time::sleep(late).await;
        }
        previous = kind;
        if client_write.write_all(&message).await.is_err() {
            break;
        }
    }
    upstream.abort();
}

type PostgresContainer = testcontainers_modules::testcontainers::ContainerAsync<
    testcontainers_modules::postgres::Postgres,
>;

/// [`start_late_ready_proxy`]를 거치는 연결 설정. 컨테이너를 버리면 지우므로 함께 돌려준다.
async fn late_ready_config(late: Duration) -> (PostgresContainer, ConnectionConfig) {
    let (pg, mut config) = start_postgres().await;
    config.net().tls = TlsMode::Disable;
    config.net().port =
        start_late_ready_proxy(config.net_ref().host.clone(), config.net_ref().port, late).await;
    config.net().host = "127.0.0.1".into();
    (pg, config)
}

/// [`start_late_ready_proxy`]를 거쳐 연결한다.
async fn connect_with_late_ready() -> (PostgresContainer, Box<dyn Connection>) {
    let (pg, config) = late_ready_config(LATE_READY).await;
    let conn = connect(&config).await;
    (pg, conn)
}

/// 첫 묶음은 바로 오고 그 뒤 서버가 잠드는 결과. 되돌려도 잃을 것이 없어 저장점을 둔다(#122).
const ROWS_THEN_SLEEP: &str =
    "SELECT g FROM generate_series(1, 5000) g UNION ALL SELECT 0 FROM pg_sleep(30)";

/// 위와 같은 결과. 따옴표로 쓴 함수 이름을 몰라 저장점을 두지 않는다.
const UNKNOWN_ROWS_THEN_SLEEP: &str =
    r#"SELECT g FROM generate_series(1, 5000) g UNION ALL SELECT 0 FROM "pg_sleep"(30)"#;

/// 결과를 끝까지 받는다.
async fn all_chunks(conn: &mut dyn Connection, sql: &str) -> Result<(), QueryError> {
    let Execution::Rows(mut stream) = conn.execute(sql).await? else {
        panic!("열이 있는 결과여야 한다");
    };
    while stream.next_chunk(CHUNK).await?.is_some() {}
    Ok(())
}

/// 결과를 연 채 다시 실행하는 앱의 차례다. 열린 결과를 버리고 취소한 뒤, 취소가 서버에 닿으면 COMMIT을 보낸다.
/// 프록시가 취소 뒤의 실패 상태를 늦게 넘겨, COMMIT을 보낼 때 칸이 아직 "트랜잭션 안"인 경우를 만든다. 그 때를
/// 맞추는지는 확인하지 않는다(시간에 기대게 된다). 어느 쪽이든 COMMIT은 저장점을 두지 않은 결과면 롤백됐다고 알리고,
/// 둔 결과면 커밋된다(#122).
#[tokio::test(flavor = "multi_thread")]
async fn commit_after_cancelled_result_tells_what_happened() {
    let (_pg, config) = late_ready_config(LATE_READY).await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let watch = conn.transaction_watch();
    let cancel = conn.cancel_handle();
    let pid = backend_pid(&mut *conn).await;

    for (sql, expected) in [
        (UNKNOWN_ROWS_THEN_SLEEP, CommandOutcome::CommitRolledBack),
        (ROWS_THEN_SLEEP, CommandOutcome::Done),
    ] {
        command(&mut *conn, "BEGIN").await;
        cancel.reset();
        let (first, _) =
            cancel_during(first_chunk(&mut *conn, sql), &*cancel, &observer, pid).await;
        assert!(matches!(first, Ok(Some(_))), "{first:?}");
        cancel.reset();

        assert_eq!(outcome(&mut *conn, "COMMIT").await, expected, "{sql}");
        assert_eq!(watch.get(), TransactionStatus::Idle);
    }
}

/// 취소한 읽기를 끝맺는 도중에(실패 상태를 기다리고 되돌리는 사이) 세션이 `next_chunk`를 버린다(#122). 이어서 부르면
/// 취소를 한 번 돌려주고, 결과를 그대로 놓으면 다음 문장이 되돌린다. 어느 쪽이든 앞의 쓰기가 커밋된다.
#[tokio::test(flavor = "multi_thread")]
async fn interrupted_read_is_still_undone() {
    let (_pg, config) = late_ready_config(LATE_READY).await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    let watch = conn.transaction_watch();
    let cancel = conn.cancel_handle();
    let pid = backend_pid(conn).await;
    command(conn, "CREATE TABLE t (a int4)").await;

    for (rows, keeps_reading) in [(1, true), (2, false)] {
        command(conn, "BEGIN").await;
        command(conn, "INSERT INTO t VALUES (1)").await;
        cancel.reset();
        let Execution::Rows(mut stream) = conn.execute(ROWS_THEN_SLEEP).await.unwrap() else {
            panic!("열이 있는 결과여야 한다");
        };
        wait_until(
            &observer,
            pid,
            |a| a.and_then(|a| a.wait_event.as_deref()) == Some("PgSleep"),
            Duration::from_secs(10),
        )
        .await
        .expect("쿼리가 pg_sleep에 들어가야 한다");
        cancel.cancel().await.unwrap();

        // 상태가 늦게 오는 시간보다 짧게 기다리다 버리기를 되풀이한다.
        let mut interrupted = 0;
        let ended = loop {
            match tokio::time::timeout(LATE_READY / 10, stream.next_chunk(CHUNK)).await {
                Err(_) => {
                    interrupted += 1;
                    if !keeps_reading && interrupted == 3 {
                        break None;
                    }
                }
                Ok(Ok(Some(_))) => {}
                Ok(end) => break Some(end),
            }
            assert_eq!(watch.get(), TransactionStatus::InTransaction);
        };
        assert!(interrupted > 0, "기다리는 사이에 버려야 한다");
        if keeps_reading {
            assert!(
                matches!(ended, Some(Err(QueryError::Cancelled))),
                "{ended:?}"
            );
            assert!(matches!(stream.next_chunk(CHUNK).await, Ok(None)));
        }
        drop(stream);
        cancel.reset();

        assert_eq!(outcome(conn, "COMMIT").await, CommandOutcome::Done);
        assert_eq!(all_rows(conn, "SELECT a FROM t").await.len(), rows);
    }
}

/// 취소한 뒤의 실패 상태가 드라이버가 기다리는 상한보다 늦게 온다(#122). 취소는 상한에서 돌려주고, 되돌리기는 다음 문장이
/// 그 상태를 기다렸다가 마저 한다. 앞의 쓰기가 커밋된다.
#[tokio::test(flavor = "multi_thread")]
async fn undo_survives_very_late_ready() {
    let (_pg, config) = late_ready_config(TOO_LATE_READY).await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    let watch = conn.transaction_watch();
    let cancel = conn.cancel_handle();
    let pid = backend_pid(conn).await;
    command(conn, "CREATE TABLE t (a int4)").await;

    command(conn, "BEGIN").await;
    command(conn, "INSERT INTO t VALUES (1)").await;
    cancel.reset();
    let (read, _) =
        cancel_during(all_chunks(conn, ROWS_THEN_SLEEP), &*cancel, &observer, pid).await;
    assert!(matches!(read, Err(QueryError::Cancelled)), "{read:?}");
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    cancel.reset();

    assert_eq!(outcome(conn, "COMMIT").await, CommandOutcome::Done);
    assert_eq!(all_rows(conn, "SELECT a FROM t").await.len(), 1);
}

/// 다 받지 않은 결과를 버린 뒤 다음 문장이 prepare에서 실패한다(앱에서 흔한 흐름). 버린 결과의 `ReadyForQuery`가
/// 다음 문장의 요청을 보낸 뒤에 닿아도, 에러를 돌려받은 그때 칸은 실패 상태다.
#[tokio::test(flavor = "multi_thread")]
async fn late_ready_after_dropped_result_and_prepare_error() {
    let (_pg, mut conn) = connect_with_late_ready().await;
    let watch = conn.transaction_watch();
    let conn = &mut *conn;

    command(conn, "BEGIN").await;
    first_chunk(conn, WIDE_ROWS).await.expect("첫 묶음");
    expect_server_error(conn, "SELEC 1").await;
    assert_eq!(
        watch.get(),
        TransactionStatus::Failed,
        "에러를 돌려받은 그때"
    );
}

/// 지연 제약에 걸린 COMMIT의 에러 뒤 상태(밖)가 늦게 닿아도, 에러를 돌려받은 그때 칸은 밖이다. prepare가 읽지
/// 않고 남긴 `ReadyForQuery`에 기다림이 풀리면 앞 상태(트랜잭션 안)가 남는다.
#[tokio::test(flavor = "multi_thread")]
async fn late_ready_after_failed_commit_is_idle() {
    let (_pg, mut conn) = connect_with_late_ready().await;
    let watch = conn.transaction_watch();
    let conn = &mut *conn;
    command(conn, "CREATE TABLE parent (id int PRIMARY KEY)").await;
    command(
        conn,
        "CREATE TABLE child (parent int REFERENCES parent DEFERRABLE INITIALLY DEFERRED)",
    )
    .await;

    command(conn, "BEGIN").await;
    command(conn, "INSERT INTO child VALUES (1)").await;
    expect_server_error(conn, "COMMIT").await;
    assert_eq!(watch.get(), TransactionStatus::Idle, "에러를 돌려받은 그때");
}

/// 에러 응답이 먼저 닿고 상태가 늦게 닿아도, 에러를 돌려받은 그때 칸은 실패 상태다.
#[tokio::test(flavor = "multi_thread")]
async fn late_ready_after_error_is_awaited() {
    let (_pg, mut conn) = connect_with_late_ready().await;
    let watch = conn.transaction_watch();

    command(&mut *conn, "BEGIN").await;
    expect_server_error(&mut *conn, "SELECT 1/0").await;
    assert_eq!(
        watch.get(),
        TransactionStatus::Failed,
        "에러를 돌려받은 그때"
    );
    command(&mut *conn, "ROLLBACK").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
}

/// Unix 소켓 길도 상태를 보고, 취소는 서버가 처리한 뒤에 돌아온다. 컨테이너의 소켓 폴더를 임시 폴더에 묶어
/// 이 PC에서 그 소켓으로 붙는다. 소켓 폴더를 묶을 수 있는 Linux(CI)에서만 돈다.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn unix_socket_tracks_status_and_cancels() {
    use std::os::unix::fs::PermissionsExt as _;

    use dadb_core::{ConnectionConfig, LoginMethod, NetworkTarget, Password, Route, Target, Value};
    use testcontainers_modules::postgres::Postgres;
    use testcontainers_modules::testcontainers::ImageExt as _;
    use testcontainers_modules::testcontainers::core::Mount;
    use testcontainers_modules::testcontainers::runners::AsyncRunner as _;

    let dir = tempfile::tempdir().unwrap();
    // 컨테이너 안의 postgres 사용자가 소켓을 만들 수 있게 연다.
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
    let socket_dir = dir.path().to_str().unwrap().to_owned();
    let _pg = Postgres::default()
        .with_tag(common::POSTGRES_TAG)
        .with_mount(Mount::bind_mount(socket_dir.clone(), "/var/run/postgresql"))
        .start()
        .await
        .unwrap();
    let config = ConnectionConfig {
        target: Target::Network(NetworkTarget {
            host: socket_dir,
            port: 5432,
            user: "postgres".into(),
            login: LoginMethod::Password,
            password: Password::new("postgres"),
            database: "postgres".into(),
            tls: TlsMode::Prefer,
            route: Route::Direct,
            client_cert: None,
        }),
        access: AccessMode::ReadWrite,
        purpose: dadb_core::ConnectionPurpose::Editor,
        commit: dadb_core::CommitMode::Auto,
    };
    let mut conn = connect(&config).await;
    let watch = conn.transaction_watch();

    command(&mut *conn, "BEGIN").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(&mut *conn, "ROLLBACK").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);

    let cancel = conn.cancel_handle();
    cancel.reset();
    let canceller = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        cancel.cancel().await.unwrap();
    };
    let (result, ()) = tokio::join!(first_chunk(&mut *conn, "SELECT pg_sleep(30)"), canceller);
    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    cancel.reset();
    // 취소가 서버에 닿은 뒤에 돌아왔으므로 바로 다음 문장은 멈추지 않는다.
    assert_eq!(
        all_rows(&mut *conn, "SELECT 1::int4").await,
        vec![vec![Value::Int(1)]]
    );
}
