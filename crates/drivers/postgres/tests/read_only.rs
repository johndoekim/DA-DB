#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::NetConfig as _;

use common::{all_rows, command, connect, first_chunk, observer, start_postgres};
use dadb_core::{
    AccessMode, ChunkLimit, ConnectError, Connection, ConnectionConfig, Driver, Execution,
    QueryError, TlsMode, Value,
};
use dadb_driver_postgres::PostgresDriver;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

/// 표 `t`(행 하나)와 시퀀스 `s`를 만든다. 관찰용 연결(읽기·쓰기)로 만든다.
async fn prepare_objects(config: &ConnectionConfig) {
    observer(config)
        .await
        .batch_execute("CREATE TABLE t (id int); INSERT INTO t VALUES (1); CREATE SEQUENCE s;")
        .await
        .expect("표와 시퀀스를 만들 수 있어야 한다");
}

/// 서버가 돌려준 SQLSTATE. 열이 있는 문장은 첫 묶음까지 받아 본다.
async fn sqlstate_of(conn: &mut dyn Connection, sql: &str) -> String {
    let result = match conn.execute(sql).await {
        Ok(Execution::Rows(mut stream)) => stream
            .next_chunk(ChunkLimit {
                rows: 10,
                bytes: usize::MAX,
            })
            .await
            .map(|_| ()),
        Ok(Execution::Command { .. }) => Ok(()),
        Err(err) => Err(err),
    };
    match result {
        Err(QueryError::Server(err)) => err.sqlstate.to_string(),
        other => panic!("서버 에러여야 한다: {sql}: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_refuses_writes() {
    let (_pg, mut config) = start_postgres().await;
    prepare_objects(&config).await;
    config.access = AccessMode::ReadOnly;
    let mut conn = connect(&config).await;

    for sql in [
        "INSERT INTO t VALUES (2)",
        "UPDATE t SET id = 3 WHERE true",
        "DELETE FROM t WHERE true",
        "CREATE TABLE u (a int)",
        "SELECT nextval('s')",
    ] {
        assert_eq!(sqlstate_of(&mut *conn, sql).await, "25006", "{sql}");
    }
    assert_eq!(
        all_rows(&mut *conn, "SELECT count(*)::int4 FROM t").await,
        vec![vec![Value::Int(1)]]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_survives_reset_all_and_discard_all() {
    let (_pg, mut config) = start_postgres().await;
    prepare_objects(&config).await;
    config.access = AccessMode::ReadOnly;
    let mut conn = connect(&config).await;

    for reset in ["RESET ALL", "DISCARD ALL"] {
        command(&mut *conn, reset).await;
        assert_eq!(
            sqlstate_of(&mut *conn, "INSERT INTO t VALUES (2)").await,
            "25006",
            "{reset} 뒤"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn read_write_connection_is_unchanged() {
    let (_pg, config) = start_postgres().await;
    prepare_objects(&config).await;
    assert_eq!(config.access, AccessMode::ReadWrite);
    let mut conn = connect(&config).await;

    assert_eq!(
        command(&mut *conn, "INSERT INTO t VALUES (2)").await,
        Some(1)
    );
    assert_eq!(
        first_chunk(&mut *conn, "SHOW transaction_read_only")
            .await
            .expect("SHOW가 되어야 한다")
            .and_then(|chunk| chunk.row(0).map(<[Value]>::to_vec)),
        Some(vec![Value::Text("off".into())])
    );
}

/// 시작 매개변수를 무시하는 연결 풀러를 흉내 낸다. 시작 메시지에서 `options`만 빼고 나머지는 그대로
/// 서버에 넘긴다. `PgBouncer`의 `ignore_startup_parameters = options`와 같다.
async fn start_options_dropping_proxy(host: String, port: u16) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("프록시가 포트를 열 수 있어야 한다");
    let proxy_port = listener
        .local_addr()
        .expect("프록시 주소를 알아야 한다")
        .port();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            tokio::spawn(relay_without_options(client, host.clone(), port));
        }
    });
    proxy_port
}

async fn relay_without_options(mut client: TcpStream, host: String, port: u16) {
    let mut length = [0_u8; 4];
    client
        .read_exact(&mut length)
        .await
        .expect("시작 메시지 길이를 읽어야 한다");
    let total = usize::try_from(u32::from_be_bytes(length)).expect("u32는 usize에 들어간다");
    let mut body = vec![0_u8; total - 4];
    client
        .read_exact(&mut body)
        .await
        .expect("시작 메시지를 읽어야 한다");
    let startup = startup_without_options(&body);
    let mut server = TcpStream::connect((host.as_str(), port))
        .await
        .expect("프록시가 서버에 닿아야 한다");
    server
        .write_all(&startup)
        .await
        .expect("시작 메시지를 넘겨야 한다");
    let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
}

/// 시작 메시지 본문(프로토콜 번호, `이름\0값\0` 쌍들, `\0`)에서 `options` 쌍을 빼고 길이를 다시 붙인다.
fn startup_without_options(body: &[u8]) -> Vec<u8> {
    let (protocol, pairs) = body.split_at(4);
    let fields: Vec<&[u8]> = pairs.split(|&b| b == 0).collect();
    let mut kept = protocol.to_vec();
    for pair in fields.chunks(2) {
        if let [name, value] = pair
            && !name.is_empty()
            && *name != b"options"
        {
            kept.extend_from_slice(name);
            kept.push(0);
            kept.extend_from_slice(value);
            kept.push(0);
        }
    }
    kept.push(0);
    let length = u32::try_from(kept.len() + 4).expect("시작 메시지는 작다");
    let mut message = length.to_be_bytes().to_vec();
    message.extend_from_slice(&kept);
    message
}

/// 인증까지는 그대로 잇고, 클라이언트가 첫 쿼리(`Q`)를 보내면 양쪽을 끊는 프록시. 읽기 전용 확인 쿼리 직전에
/// 연결이 끊긴 것을 흉내 낸다.
async fn start_cut_at_first_query_proxy(host: String, port: u16) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("프록시가 포트를 열 수 있어야 한다");
    let proxy_port = listener
        .local_addr()
        .expect("프록시 주소를 알아야 한다")
        .port();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            tokio::spawn(relay_until_query(client, host.clone(), port));
        }
    });
    proxy_port
}

async fn relay_until_query(client: TcpStream, host: String, port: u16) {
    let server = TcpStream::connect((host.as_str(), port))
        .await
        .expect("프록시가 서버에 닿아야 한다");
    let (mut client_read, mut client_write) = client.into_split();
    let (mut server_read, mut server_write) = server.into_split();
    let to_client =
        tokio::spawn(async move { tokio::io::copy(&mut server_read, &mut client_write).await });
    // 시작 메시지에는 종류 바이트가 없다. 그 뒤 메시지는 종류 바이트, 길이(자신 포함 4바이트), 본문이다.
    let mut length = [0_u8; 4];
    if client_read.read_exact(&mut length).await.is_err() {
        return;
    }
    let mut body = vec![
        0_u8;
        usize::try_from(u32::from_be_bytes(length)).expect("u32는 usize에 들어간다")
            - 4
    ];
    client_read
        .read_exact(&mut body)
        .await
        .expect("메시지를 읽어야 한다");
    server_write
        .write_all(&length)
        .await
        .expect("메시지를 넘겨야 한다");
    server_write
        .write_all(&body)
        .await
        .expect("메시지를 넘겨야 한다");
    loop {
        let mut kind = [0_u8; 1];
        if client_read.read_exact(&mut kind).await.is_err() || kind[0] == b'Q' {
            break;
        }
        client_read
            .read_exact(&mut length)
            .await
            .expect("메시지 길이를 읽어야 한다");
        let mut body =
            vec![
                0_u8;
                usize::try_from(u32::from_be_bytes(length)).expect("u32는 usize에 들어간다") - 4
            ];
        client_read
            .read_exact(&mut body)
            .await
            .expect("메시지를 읽어야 한다");
        server_write
            .write_all(&kind)
            .await
            .expect("메시지를 넘겨야 한다");
        server_write
            .write_all(&length)
            .await
            .expect("메시지를 넘겨야 한다");
        server_write
            .write_all(&body)
            .await
            .expect("메시지를 넘겨야 한다");
    }
    to_client.abort();
}

/// 읽기 전용 확인 쿼리가 연결 끊김으로 실패하면 연결 실패다. 연결 풀러 안내(`ReadOnlyNotApplied`)는 서버가
/// 설정을 받지 않았을 때만이다(#75, 20-7).
#[tokio::test(flavor = "multi_thread")]
async fn read_only_check_lost_connection_is_not_pooler() {
    let (_pg, mut config) = start_postgres().await;
    config.net().tls = TlsMode::Disable;
    config.net().port =
        start_cut_at_first_query_proxy(config.net_ref().host.clone(), config.net_ref().port).await;
    config.net().host = "127.0.0.1".into();
    config.access = AccessMode::ReadOnly;

    let result = PostgresDriver.connect(&config).await;

    assert!(
        matches!(result, Err(ConnectError::Unreachable(_))),
        "{:?}",
        result.err()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_fails_through_pooler_that_ignores_options() {
    let (_pg, mut config) = start_postgres().await;
    config.net().tls = TlsMode::Disable;
    config.net().port =
        start_options_dropping_proxy(config.net_ref().host.clone(), config.net_ref().port).await;
    config.net().host = "127.0.0.1".into();

    // 프록시는 읽기·쓰기 연결을 그대로 잇는다.
    let mut plain = connect(&config).await;
    assert_eq!(
        all_rows(&mut *plain, "SELECT 1::int4").await,
        vec![vec![Value::Int(1)]]
    );

    config.access = AccessMode::ReadOnly;
    let result = PostgresDriver.connect(&config).await;

    assert!(
        matches!(result, Err(ConnectError::ReadOnlyNotApplied)),
        "{:?}",
        result.err()
    );
}
