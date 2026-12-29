//! 문장 사이에 남는 것: 임시 테이블, `SET`, `USE`. 서버의 세션이 사라지면 새 세션으로 몰래 잇지 않는다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::{Duration, Instant};

use common::{
    HTTP, LATEST, PASSWORD, PREVIOUS, Running, USER, all_rows, command, connect, failed, image,
    launch, start,
};
use dadb_core::{Connection, QueryError, Value};
use testcontainers_modules::testcontainers::ImageExt as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

#[tokio::test(flavor = "multi_thread")]
async fn sessions_latest() {
    sessions(LATEST).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sessions_previous() {
    sessions(PREVIOUS).await;
}

async fn text(conn: &mut dyn Connection, sql: &str) -> String {
    match all_rows(conn, sql).await.remove(0).remove(0) {
        Value::Text(text) => text.into(),
        other => panic!("글이어야 한다: {other:?}"),
    }
}

async fn sessions(tag: &str) {
    let server = start(tag).await;
    let config = server.config().await;
    let mut conn = connect(&config).await;
    let conn = &mut *conn;

    command(conn, "CREATE TEMPORARY TABLE mine (n UInt8)").await;
    command(conn, "INSERT INTO mine VALUES (3)").await;
    command(conn, "SET max_block_size = 77").await;
    command(conn, "CREATE DATABASE shop").await;
    command(conn, "USE shop").await;
    let seen = "SELECT currentDatabase() || toString(getSetting('max_block_size')) || toString(n) \
                FROM mine";
    assert_eq!(text(conn, seen).await, "shop773");

    // 다른 연결은 다른 세션이다.
    let mut other = connect(&config).await;
    assert_eq!(
        text(&mut *other, "SELECT currentDatabase()").await,
        "default"
    );
    assert_eq!(failed(&mut *other, "SELECT * FROM mine").await, 60);

    // 연결을 닫으면 서버의 세션도 닫힌다. 돌던 문장이 있어도 그렇다.
    let id = session_id(&mut *other).await;
    assert_eq!(session_code(&server, &id).await, None);
    let long =
        other.execute("SELECT count() FROM numbers(100000000000000) WHERE sipHash64(number) = 1");
    let waited = tokio::time::timeout(Duration::from_millis(300), long).await;
    assert!(waited.is_err());
    drop(waited);
    drop(other);
    let began = Instant::now();
    while session_code(&server, &id).await != Some(372) {
        assert!(began.elapsed() < Duration::from_secs(10), "닫혀야 한다");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// 이 연결의 세션 이름. 문장의 이름이 `{세션}-{번호}`다.
async fn session_id(conn: &mut dyn Connection) -> String {
    let query = text(conn, "SELECT queryID()").await;
    query
        .rsplit_once('-')
        .expect("번호가 붙어 있다")
        .0
        .to_owned()
}

/// 서버에 그 세션이 있는지 드라이버를 거치지 않고 묻는다. 오류 번호를 돌려준다.
async fn session_code(server: &Running, id: &str) -> Option<i32> {
    let mut stream = TcpStream::connect(("127.0.0.1", server.port(HTTP).await))
        .await
        .expect("닿아야 한다");
    let request = format!(
        "GET /?session_id={id}&session_check=1&query=SELECT%201 HTTP/1.0\r\nHost: localhost\r\n\
         X-ClickHouse-User: {USER}\r\nX-ClickHouse-Key: {PASSWORD}\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .await
        .expect("보내야 한다");
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.expect("받아야 한다");
    let answer = String::from_utf8_lossy(&answer).into_owned();
    let (_, code) = answer.split_once("Code: ")?;
    let digits = code.split(|at: char| !at.is_ascii_digit()).next()?;
    digits.parse().ok()
}

/// 관리자가 세션을 짧게만 두게 한 서버. 그만큼으로 연결하고, 사라지면 끊긴 것으로 알린다.
#[tokio::test(flavor = "multi_thread")]
async fn short_sessions_are_reported_as_lost() {
    let limits = "<clickhouse><max_session_timeout>4</max_session_timeout></clickhouse>";
    let server = launch(image(LATEST).with_copy_to(
        "/etc/clickhouse-server/config.d/session.xml",
        limits.as_bytes().to_vec(),
    ))
    .await;
    let mut conn = connect(&server.config().await).await;
    let conn = &mut *conn;
    command(conn, "CREATE TEMPORARY TABLE mine (n UInt8)").await;
    for _ in 0..3 {
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(text(conn, "SELECT toString(count()) FROM mine").await, "0");
    }
    tokio::time::sleep(Duration::from_secs(9)).await;
    match conn.execute("SELECT 1").await {
        Err(QueryError::ConnectionLost(_)) => {}
        other => panic!("끊긴 것으로 알려야 한다: {other:?}"),
    }
}
