#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::NetConfig as _;

use std::net::TcpListener;
use std::time::{Duration, Instant};

use common::{all_rows, connect, start_postgres};
use dadb_core::{
    AccessMode, AuthFailure, ConnectError, ConnectionConfig, Driver, LoginMethod, NetworkTarget,
    Password, Route, Target, TlsMode, Value,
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

/// 에디터 연결과 트리 연결은 서버에 다른 앱 이름으로 알린다(`pg_stat_activity.application_name`).
#[tokio::test(flavor = "multi_thread")]
async fn application_name_follows_purpose() {
    let (_pg, config) = start_postgres().await;
    let mut editor = connect(&config).await;
    let catalog_config = dadb_core::ConnectionConfig {
        purpose: dadb_core::ConnectionPurpose::Catalog,
        ..config.clone()
    };
    let mut catalog = connect(&catalog_config).await;

    assert_eq!(
        all_rows(&mut *editor, "SHOW application_name").await,
        vec![vec![Value::Text("DA-DB".into())]]
    );
    assert_eq!(
        all_rows(&mut *catalog, "SHOW application_name").await,
        vec![vec![Value::Text("DA-DB tree".into())]]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_password_is_rejected_without_leaking_it() {
    let (_pg, mut config) = start_postgres().await;
    config.net().password = Password::new("wrong-pw-7f3a");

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
    config.net().database = "no_such_db".into();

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
    config.net().host = "127.0.0.1".into();
    config.net().port = listener.local_addr().unwrap().port();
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
        target: Target::Network(NetworkTarget {
            host: "127.0.0.1".into(),
            port,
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

/// 시작 메시지를 읽고 `replies`의 첫 응답을 보낸 뒤, 클라이언트 메시지 하나를 읽을 때마다 다음 응답을
/// 보내는 가짜 서버. 포트를 돌려준다.
async fn auth_requesting_server(replies: Vec<Vec<u8>>) -> u16 {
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
        for (ix, reply) in replies.iter().enumerate() {
            if ix > 0 {
                // 클라이언트 메시지: 종류 1바이트, 길이(자신 포함) 4바이트, 본문
                let mut head = [0_u8; 5];
                socket
                    .read_exact(&mut head)
                    .await
                    .expect("클라이언트 메시지 머리를 읽어야 한다");
                let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]);
                let mut body =
                    vec![0_u8; usize::try_from(len).expect("u32는 usize에 들어간다") - 4];
                socket
                    .read_exact(&mut body)
                    .await
                    .expect("클라이언트 메시지 본문을 읽어야 한다");
            }
            socket
                .write_all(reply)
                .await
                .expect("인증 요청을 보내야 한다");
        }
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
            target: Target::Network(NetworkTarget {
                host: "127.0.0.1".into(),
                port: auth_requesting_server(vec![reply.clone()]).await,
                user: "postgres".into(),
                login: LoginMethod::Password,
                password: Password::new("postgres"),
                database: "postgres".into(),
                tls: TlsMode::Disable,
                route: Route::Direct,
                client_cert: None,
            }),
            access: AccessMode::ReadWrite,
            purpose: dadb_core::ConnectionPurpose::Editor,
            commit: dadb_core::CommitMode::Auto,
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

/// 서버가 보낸 인증 응답이 맞지 않으면(여기서는 SCRAM 첫 응답이 형식에 맞지 않음) 인증 실패로 알리고 그
/// 이유를 담는다. `tokio-postgres` 에러의 표시 문구는 "authentication error"뿐이라 원인을 따로 담아야 한다.
#[tokio::test(flavor = "multi_thread")]
async fn auth_failure_keeps_its_reason() {
    // AuthenticationSASL: 'R', 길이 23, 코드 10, "SCRAM-SHA-256\0" 뒤에 끝 표시 "\0"
    let sasl = b"R\0\0\0\x17\0\0\0\x0aSCRAM-SHA-256\0\0".to_vec();
    // AuthenticationSASLContinue: 'R', 길이 15, 코드 11, 형식에 맞지 않는 서버 첫 메시지
    let garbage = b"R\0\0\0\x0f\0\0\0\x0bgarbage".to_vec();
    let config = ConnectionConfig {
        target: Target::Network(NetworkTarget {
            host: "127.0.0.1".into(),
            port: auth_requesting_server(vec![sasl, garbage]).await,
            user: "postgres".into(),
            login: LoginMethod::Password,
            password: Password::new("postgres"),
            database: "postgres".into(),
            tls: TlsMode::Disable,
            route: Route::Direct,
            client_cert: None,
        }),
        access: AccessMode::ReadWrite,
        purpose: dadb_core::ConnectionPurpose::Editor,
        commit: dadb_core::CommitMode::Auto,
    };

    let Err(err) = PostgresDriver.connect(&config).await else {
        panic!("연결이 실패해야 한다");
    };

    let ConnectError::Auth(AuthFailure::Other(source)) = &err else {
        panic!("인증 실패여야 한다: {err:?}");
    };
    let reason = source.to_string();
    assert!(
        !reason.is_empty() && reason != "authentication error",
        "이유가 있어야 한다: {reason:?}"
    );
    assert!(
        !reason.contains("postgres"),
        "비밀번호를 담지 않는다: {reason}"
    );
}

/// 파일 대상은 네트워크 드라이버가 받지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn file_target_is_unsupported() {
    let config = ConnectionConfig {
        target: Target::File(dadb_core::FileTarget {
            path: "app.db".into(),
        }),
        access: AccessMode::ReadWrite,
        purpose: dadb_core::ConnectionPurpose::Editor,
        commit: dadb_core::CommitMode::Auto,
    };

    let Err(err) = PostgresDriver.connect(&config).await else {
        panic!("연결이 실패해야 한다");
    };

    assert!(matches!(err, ConnectError::UnsupportedTarget), "{err:?}");
}
