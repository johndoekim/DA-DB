//! 연결: 로그인, 데이터베이스, 세션, 읽기 전용, 연결하지 못하는 여러 경우.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::Duration;

use common::{
    LATEST, NATIVE, NetConfig as _, PREVIOUS, command, config, connect, connect_err, failed, start,
};
use dadb_core::{
    AccessMode, CommitMode, ConnectError, ConnectionConfig, ConnectionPurpose, Password,
    QueryError, Transport,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

/// 서버가 거절한 까닭의 번호.
fn rejected(err: &ConnectError) -> i32 {
    match err {
        ConnectError::Rejected(err) => err.native_code.expect("번호가 있어야 한다"),
        other => panic!("서버가 거절해야 한다: {other:?}"),
    }
}

/// 닿지 못한 까닭의 글.
fn unreachable(err: &ConnectError) -> String {
    match err {
        ConnectError::Unreachable(cause) => cause.to_string(),
        other => panic!("닿지 못해야 한다: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn connects_and_runs_commands_latest() {
    connects_and_runs_commands(LATEST, 26).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn connects_and_runs_commands_previous() {
    connects_and_runs_commands(PREVIOUS, 25).await;
}

async fn connects_and_runs_commands(tag: &str, major: u16) {
    let server = start(tag).await;
    let mut config = server.config().await;
    let mut conn = connect(&config).await;

    assert_eq!(conn.transport(), Transport::Plain);
    let version = conn.server_version().expect("버전을 알아야 한다");
    assert_eq!((version.product, version.major), ("ClickHouse", major));
    assert_eq!(conn.commit_mode(), CommitMode::Auto);
    conn.set_commit_mode(CommitMode::Manual)
        .await
        .expect_err("수동 커밋은 없다");

    // 문장은 `;`로 끝나도 되고, 넣은 행만 센다.
    let create = "CREATE TABLE items (id UInt32, name String) ENGINE = MergeTree ORDER BY id;";
    assert_eq!(command(&mut *conn, create).await, None);
    let insert = "INSERT INTO items VALUES (1, '가'), (2, '나;')";
    assert_eq!(command(&mut *conn, insert).await, Some(2));
    assert_eq!(
        server.client("SELECT count() FROM default.items").await,
        "2"
    );

    // 오류의 자리는 글자로 센다. 오류 뒤에도 연결을 쓴다.
    let Err(QueryError::Server(err)) = conn.execute("SELECT '가나' FORM items").await else {
        panic!("문법 오류여야 한다");
    };
    assert_eq!((err.native_code, err.position), (Some(62), Some(18)));
    assert_eq!(failed(&mut *conn, "DROP TABLE nope").await, 60);

    session_keeps_state(&mut config).await;
    server
        .client(
            "CREATE USER empty IDENTIFIED WITH no_password;
             CREATE USER 'a:b' IDENTIFIED BY 'x:y가';
             CREATE USER locked IDENTIFIED BY 'dadb-test-pw' SETTINGS readonly = 1;
             GRANT CURRENT GRANTS(ALL ON *.*) TO empty, 'a:b', locked",
        )
        .await;
    logins(&config).await;
    read_only(&config).await;
    server_goes_away(&server, conn).await;
}

/// `USE`와 임시 테이블이 다음 문장까지 남고, 연결마다 따로다.
async fn session_keeps_state(config: &mut ConnectionConfig) {
    let mut conn = connect(config).await;
    command(&mut *conn, "CREATE DATABASE `매출 1`").await;
    command(&mut *conn, "USE `매출 1`").await;
    command(&mut *conn, "CREATE TEMPORARY TABLE picked (id Int8)").await;
    assert_eq!(
        command(&mut *conn, "INSERT INTO picked VALUES (1)").await,
        Some(1)
    );
    command(&mut *conn, "CREATE TABLE sold (id Int8) ENGINE = Memory").await;

    let mut other = connect(config).await;
    assert_eq!(
        failed(&mut *other, "INSERT INTO picked VALUES (1)").await,
        60
    );
    assert_eq!(failed(&mut *other, "INSERT INTO sold VALUES (1)").await, 60);

    // 연결 설정의 데이터베이스에서 시작한다. 편집기와 트리가 같다.
    config.net().database = "매출 1".into();
    for purpose in [ConnectionPurpose::Editor, ConnectionPurpose::Catalog] {
        config.purpose = purpose;
        let mut conn = connect(config).await;
        assert_eq!(
            command(&mut *conn, "INSERT INTO sold VALUES (1)").await,
            Some(1)
        );
        assert_eq!(
            command(&mut *conn, "INSERT INTO sold VALUES (2)").await,
            Some(1)
        );
    }
    config.purpose = ConnectionPurpose::Editor;
}

async fn logins(config: &ConnectionConfig) {
    let mut config = config.clone();
    config.net().database = "nope".into();
    assert_eq!(rejected(&connect_err(&config).await), 81);

    config.net().database.clear();
    config.net().password = Password::new("wrong-pw");
    let err = connect_err(&config).await;
    assert_eq!(rejected(&err), 516);
    assert!(err.to_string().contains("Authentication failed"), "{err}");

    for (user, password) in [("empty", ""), ("a:b", "x:y가")] {
        config.net().user = user.into();
        config.net().password = Password::new(password);
        connect(&config).await;
    }
}

/// 읽기 전용이면 서버가 쓰기를 막고, 세션에서 풀 수 없다.
async fn read_only(config: &ConnectionConfig) {
    let mut config = config.clone();
    config.access = AccessMode::ReadOnly;
    for user in [common::USER, "locked"] {
        config.net().user = user.into();
        let mut conn = connect(&config).await;
        for sql in [
            "INSERT INTO sold VALUES (3)",
            "CREATE TABLE t (id Int8) ENGINE = Memory",
            "DROP TABLE sold",
            "SET readonly = 0",
        ] {
            assert_eq!(failed(&mut *conn, sql).await, 164, "{user}: {sql}");
        }
    }
    // 서버가 읽기 전용으로 묶은 사용자는 읽기·쓰기로 연결해도 읽기만 된다.
    config.access = AccessMode::ReadWrite;
    let mut conn = connect(&config).await;
    assert_eq!(failed(&mut *conn, "DROP TABLE sold").await, 164);
}

/// 서버가 없어지면 연결이 끊긴 것으로 알린다.
async fn server_goes_away(server: &common::Running, mut conn: Box<dyn dadb_core::Connection>) {
    server.stop().await;
    let result = conn.execute("DROP TABLE items").await;
    assert!(
        matches!(result, Err(QueryError::ConnectionLost(_))),
        "{result:?}"
    );
}

/// `clickhouse-client`의 포트를 적었다.
#[tokio::test(flavor = "multi_thread")]
async fn native_port_is_told() {
    let server = start(LATEST).await;
    let err = connect_err(&config(server.port(NATIVE).await)).await;

    let text = unreachable(&err);
    assert!(text.contains("HTTP 400") && text.contains("9000"), "{text}");
}

/// `greeting`을 보내거나 요청에 `answer`로 답하는 가짜 서버.
async fn fake(greeting: &'static [u8], answer: &'static [u8]) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("포트를 열어야 한다");
    let port = listener.local_addr().expect("포트를 알아야 한다").port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let _sent = stream.write_all(greeting).await;
                let _asked = stream.read(&mut [0; 4096]).await;
                let _answered = stream.write_all(answer).await;
                let _closed = stream.shutdown().await;
                let _rest = stream.read(&mut [0; 4096]).await;
            });
        }
    });
    port
}

#[tokio::test(flavor = "multi_thread")]
async fn other_servers_are_told_apart() {
    let web = fake(
        b"",
        b"HTTP/1.1 200 OK\r\nContent-Length: 14\r\n\r\n<h1>Hello</h1>",
    )
    .await;
    let text = unreachable(&connect_err(&config(web)).await);
    assert!(
        text.contains("HTTP 200") && text.contains("Hello"),
        "{text}"
    );

    let database = fake(b"J\0\0\0\x0a9.7.0\0", b"").await;
    let text = unreachable(&connect_err(&config(database)).await);
    assert!(text.contains("8123"), "{text}");

    let silent = fake(b"", b"").await;
    let text = unreachable(&connect_err(&config(silent)).await);
    assert!(text.contains("끊"), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn closed_port_is_unreachable() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("포트를 열어야 한다");
    let port = listener.local_addr().expect("포트를 알아야 한다").port();
    drop(listener);

    unreachable(&connect_err(&config(port)).await);
}

/// 연결만 받고 답하지 않는 서버는 제한 시간에 포기한다.
#[tokio::test(flavor = "multi_thread")]
async fn hanging_server_times_out() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("포트를 열어야 한다");
    let port = listener.local_addr().expect("포트를 알아야 한다").port();

    let began = std::time::Instant::now();
    let text = unreachable(&connect_err(&config(port)).await);

    assert!(text.contains("시간 초과"), "{text}");
    assert!(began.elapsed() < dadb_driver_clickhouse::CONNECT_TIMEOUT + Duration::from_secs(5));
}
