#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::net::TcpListener;
use std::time::{Duration, Instant};

use common::{all_rows, connect, start_postgres};
use dadb_core::{
    AccessMode, AuthFailure, ConnectError, ConnectionConfig, Driver, Password, TlsMode, Value,
};
use dadb_driver_postgres::{CONNECT_TIMEOUT, PostgresDriver};

#[tokio::test(flavor = "multi_thread")]
async fn connects_and_runs_a_query() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    assert_eq!(PostgresDriver.id(), "postgres");
    assert_eq!(
        all_rows(&mut *conn, "SELECT 1::int4").await,
        vec![vec![Value::Int(1)]]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_password_is_rejected_without_leaking_it() {
    let (_pg, mut config) = start_postgres().await;
    config.password = Password::new("wrong-pw-7f3a");

    let Err(err) = PostgresDriver.connect(&config).await else {
        panic!("연결이 실패해야 한다");
    };

    let ConnectError::Rejected(server) = &err else {
        panic!("서버가 거절해야 한다: {err:?}");
    };
    assert_eq!(&*server.sqlstate, "28P01");
    assert!(!err.to_string().contains("wrong-pw-7f3a"), "{err}");
    assert!(!format!("{err:?}").contains("wrong-pw-7f3a"), "{err:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_database_is_rejected() {
    let (_pg, mut config) = start_postgres().await;
    config.database = "no_such_db".into();

    let Err(err) = PostgresDriver.connect(&config).await else {
        panic!("연결이 실패해야 한다");
    };

    let ConnectError::Rejected(server) = &err else {
        panic!("서버가 거절해야 한다: {err:?}");
    };
    assert_eq!(&*server.sqlstate, "3D000");
}

#[tokio::test(flavor = "multi_thread")]
async fn closed_port_is_unreachable() {
    let (_pg, mut config) = start_postgres().await;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    config.host = "127.0.0.1".into();
    config.port = listener.local_addr().unwrap().port();
    drop(listener);

    let start = Instant::now();
    let Err(err) = PostgresDriver.connect(&config).await else {
        panic!("연결이 실패해야 한다");
    };

    assert!(matches!(err, ConnectError::Unreachable(_)), "{err:?}");
    assert!(start.elapsed() < CONNECT_TIMEOUT, "{:?}", start.elapsed());
}

/// 연결을 받기만 하고 아무 응답도 하지 않는 상대(뒤쪽이 죽은 SSH 터널, 포트 포워딩 등)에서도
/// 연결 시간 제한 안에 "서버에 닿지 못함"으로 끝나야 한다.
#[tokio::test(flavor = "multi_thread")]
async fn unresponsive_server_times_out() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            held.push(socket);
        }
    });
    let config = ConnectionConfig {
        host: "127.0.0.1".into(),
        port,
        user: "postgres".into(),
        password: Password::new("postgres"),
        database: "postgres".into(),
        tls: TlsMode::Prefer,
        access: AccessMode::ReadWrite,
    };

    let start = Instant::now();
    let finished = tokio::time::timeout(
        CONNECT_TIMEOUT + Duration::from_secs(5),
        PostgresDriver.connect(&config),
    )
    .await;

    let Ok(Err(err)) = finished else {
        panic!("연결 시간 제한 안에 실패로 끝나야 한다");
    };
    assert!(matches!(err, ConnectError::Unreachable(_)), "{err:?}");
    assert!(
        start.elapsed() < CONNECT_TIMEOUT + Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
}

/// 시작 메시지를 읽고 `reply`(인증 요청 하나)를 보내는 가짜 서버. 포트를 돌려준다.
async fn auth_requesting_server(reply: Vec<u8>) -> u16 {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("가짜 서버가 포트를 열 수 있어야 한다");
    let port = listener
        .local_addr()
        .expect("가짜 서버 주소를 알아야 한다")
        .port();
    tokio::spawn(async move {
        let Ok((mut socket, _)) = listener.accept().await else {
            return;
        };
        let mut length = [0_u8; 4];
        socket
            .read_exact(&mut length)
            .await
            .expect("시작 메시지 길이를 읽어야 한다");
        let total = usize::try_from(u32::from_be_bytes(length)).expect("u32는 usize에 들어간다");
        let mut body = vec![0_u8; total - 4];
        socket
            .read_exact(&mut body)
            .await
            .expect("시작 메시지를 읽어야 한다");
        socket
            .write_all(&reply)
            .await
            .expect("인증 요청을 보내야 한다");
        // 클라이언트가 끊을 때까지 연결을 잡아 둔다.
        let mut rest = Vec::new();
        let _ = socket.read_to_end(&mut rest).await;
    });
    port
}

/// 클라이언트가 지원하지 않는 인증 방식은 "서버에 닿지 못함"이 아니라 인증 실패로 알린다.
#[tokio::test(flavor = "multi_thread")]
async fn unsupported_auth_method_is_reported() {
    // AuthenticationGSS: 'R', 길이 8, 코드 7
    let gss = b"R\0\0\0\x08\0\0\0\x07".to_vec();
    // AuthenticationSASL: 'R', 길이 13, 코드 10, 방식 목록 "FOO\0" 뒤에 끝 표시 "\0"
    let unknown_sasl = b"R\0\0\0\x0d\0\0\0\x0aFOO\0\0".to_vec();

    for reply in [gss, unknown_sasl] {
        let config = ConnectionConfig {
            host: "127.0.0.1".into(),
            port: auth_requesting_server(reply.clone()).await,
            user: "postgres".into(),
            password: Password::new("postgres"),
            database: "postgres".into(),
            tls: TlsMode::Disable,
            access: AccessMode::ReadWrite,
        };

        let Err(err) = PostgresDriver.connect(&config).await else {
            panic!("연결이 실패해야 한다");
        };

        let ConnectError::Auth(AuthFailure::UnsupportedMethod { supported }) = &err else {
            panic!("지원하지 않는 인증 방식이어야 한다: {reply:?} → {err:?}");
        };
        assert!(supported.contains(&"scram-sha-256"), "{supported:?}");
    }
}
