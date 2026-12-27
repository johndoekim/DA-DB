//! 연결 계층을 실제 서버(컨테이너)로 확인한다. Docker가 필요하다.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use dadb_core::{
    AuthFailure, ConnectError, LoginMethod, QueryError, TlsFailure, TlsMode, Transport,
};

use crate::command::run_command;
use crate::handshake::{AuthPath, Established, establish};
use crate::test_support::{
    MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, PASSWORD, Running, Server,
    Setup, TestCa, USER, start, tls_setup,
};

async fn connect(running: &Running, tls: TlsMode) -> Established {
    let mut config = running.config(USER, PASSWORD).await;
    config.tls = tls;
    establish(&config).await.expect("연결해야 한다").0
}

async fn root(running: &Running) -> Established {
    establish(&running.config("root", "").await)
        .await
        .expect("root로 연결해야 한다")
        .0
}

async fn command(conn: &mut Established, sql: &str) -> Result<u64, QueryError> {
    run_command(&mut conn.packets, conn.capabilities, sql)
        .await
        .map(|ok| ok.affected_rows)
}

fn native_code(result: Result<u64, QueryError>) -> Option<i32> {
    match result {
        Err(QueryError::Server(err)) => err.native_code,
        other => panic!("서버 에러여야 한다: {other:?}"),
    }
}

/// 네 버전 모두에서 확인하는 기본 동작.
async fn basic_checks(server: Server) {
    let running = start(server, Setup::default()).await;

    let mut conn = connect(&running, TlsMode::Disable).await;
    assert_eq!(conn.transport, Transport::Plain);
    assert!(conn.connection_id > 0);
    let expected_auth = if server.is_mariadb() {
        AuthPath::Native
    } else {
        // 서버를 띄운 뒤 첫 인증이라 캐시가 비어 있다. 평문이므로 공개키로 암호화해 보낸다.
        AuthPath::Sha2FullRsa
    };
    assert_eq!(conn.auth, expected_auth, "{server:?}");
    assert_eq!(command(&mut conn, "DO 1").await.unwrap(), 0);

    // 다중 문장은 서버가 문법 오류로 거절한다.
    assert_eq!(
        native_code(command(&mut conn, "DO 1; DO 2").await),
        Some(1064)
    );
    // 클라이언트 파일 전송은 서버가 거절한다. 연결은 그대로 쓸 수 있다.
    assert!(
        command(
            &mut conn,
            "LOAD DATA LOCAL INFILE '/etc/hosts' INTO TABLE t"
        )
        .await
        .is_err()
    );
    assert_eq!(command(&mut conn, "DO 2").await.unwrap(), 0);

    // 두 번째 연결은 서버 캐시로 빠르게 인증한다(MySQL).
    let again = connect(&running, TlsMode::Disable).await;
    if !server.is_mariadb() {
        assert_eq!(again.auth, AuthPath::Sha2Fast);
    }

    // "가능하면"은 서버가 자동으로 만든 인증서로 TLS가 된다.
    let tls = connect(&running, TlsMode::Prefer).await;
    assert_eq!(tls.transport, Transport::Tls, "{server:?}");

    let mut wrong = running.config(USER, "wrong-password").await;
    wrong.tls = TlsMode::Prefer;
    match establish(&wrong).await {
        Err(ConnectError::Rejected(err)) => {
            assert_eq!(err.native_code, Some(1045));
            assert!(!err.message.contains("wrong-password"), "{}", err.message);
        }
        Err(other) => panic!("거절이어야 한다: {other:?}"),
        Ok(_) => panic!("거절이어야 한다"),
    }

    kill_query_from_other_connection(&running).await;
}

/// 한 연결에서 오래 걸리는 문장을 실행하는 동안 같은 사용자의 다른 연결로 `KILL QUERY`를 보내면 곧 멈춘다.
async fn kill_query_from_other_connection(running: &Running) {
    let mut sleeper = connect(running, TlsMode::Disable).await;
    let id = sleeper.connection_id;
    let started = Instant::now();
    let sleeping = tokio::spawn(async move { command(&mut sleeper, "DO SLEEP(30)").await });
    tokio::time::sleep(Duration::from_millis(500)).await;

    let mut killer = connect(running, TlsMode::Disable).await;
    command(&mut killer, &format!("KILL QUERY {id}"))
        .await
        .expect("KILL QUERY가 끝나야 한다");

    let result = sleeping.await.expect("작업이 끝나야 한다");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    // SLEEP만 하는 문장은 멈추면 1을 돌려주고 에러가 아니다. 다른 문장은 1317로 멈춘다.
    match result {
        Ok(_) => {}
        Err(QueryError::Server(err)) => assert_eq!(err.native_code, Some(1317)),
        Err(other) => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn mysql_latest_basics() {
    basic_checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mysql_previous_basics() {
    basic_checks(Server::MySql(MYSQL_PREVIOUS)).await;
}

#[tokio::test]
async fn mariadb_latest_basics() {
    basic_checks(Server::MariaDb(MARIADB_LATEST)).await;
}

#[tokio::test]
async fn mariadb_previous_basics() {
    basic_checks(Server::MariaDb(MARIADB_PREVIOUS)).await;
}

fn write_ca(dir: &tempfile::TempDir, ca: &TestCa) -> PathBuf {
    let path = dir.path().join("ca.pem");
    std::fs::write(&path, ca.pem()).expect("CA 파일을 써야 한다");
    path
}

/// 시험 CA로 TLS를 켠 서버에서 다섯 모드와 인증서 검증 실패. `MySQL`은 `caching_sha2_password`의 TLS 전체 인증도 본다.
async fn tls_modes_and_failures(server: Server) {
    let ca = TestCa::new("DA-DB 시험 CA");
    let cert = ca.issue(&["localhost"]);
    let running = start(server, tls_setup(&ca, &cert)).await;
    let dir = tempfile::tempdir().expect("임시 폴더를 만들어야 한다");
    let ca_file = write_ca(&dir, &ca);

    // 서버를 띄운 뒤 첫 인증을 TLS로 한다: 비밀번호를 TLS 안에서 그대로 보낸다.
    let first = connect(&running, TlsMode::Require).await;
    assert_eq!(first.transport, Transport::Tls);
    if matches!(server, Server::MySql(_)) {
        assert_eq!(first.auth, AuthPath::Sha2FullTls);
    }

    for (mode, expected) in [
        (TlsMode::Disable, Transport::Plain),
        (TlsMode::Prefer, Transport::Tls),
        (TlsMode::Require, Transport::Tls),
        (
            TlsMode::VerifyCa {
                ca_file: ca_file.clone(),
            },
            Transport::Tls,
        ),
        (
            TlsMode::VerifyFull {
                ca_file: Some(ca_file.clone()),
            },
            Transport::Tls,
        ),
    ] {
        let conn = connect(&running, mode.clone()).await;
        assert_eq!(conn.transport, expected, "{mode:?}");
    }

    let other_ca = TestCa::new("모르는 CA");
    let other_file = dir.path().join("other.pem");
    std::fs::write(&other_file, other_ca.pem()).expect("CA 파일을 써야 한다");
    let mut unknown = running.config(USER, PASSWORD).await;
    unknown.tls = TlsMode::VerifyFull {
        ca_file: Some(other_file),
    };
    assert!(matches!(
        establish(&unknown).await,
        Err(ConnectError::Tls(TlsFailure::UnknownIssuer))
    ));

    let mut by_ip = running.config(USER, PASSWORD).await;
    by_ip.host = "127.0.0.1".into();
    by_ip.tls = TlsMode::VerifyFull {
        ca_file: Some(ca_file.clone()),
    };
    match establish(&by_ip).await {
        Err(ConnectError::Tls(TlsFailure::NameMismatch { host, presented })) => {
            assert_eq!(host, "127.0.0.1");
            assert_eq!(presented, ["localhost"]);
        }
        Err(other) => panic!("이름 불일치여야 한다: {other:?}"),
        Ok(_) => panic!("이름 불일치여야 한다"),
    }
    // 호스트 이름을 보지 않는 모드는 IP로도 된다.
    by_ip.tls = TlsMode::VerifyCa { ca_file };
    assert_eq!(
        establish(&by_ip).await.expect("CA만 검증한다").0.transport,
        Transport::Tls
    );
}

#[tokio::test]
async fn mysql_latest_tls_modes_and_failures() {
    tls_modes_and_failures(Server::MySql(MYSQL_LATEST)).await;
}

/// `MariaDB`도 같은 모드와 인증서 에러를 낸다(#75, 27-16).
#[tokio::test]
async fn mariadb_latest_tls_modes_and_failures() {
    tls_modes_and_failures(Server::MariaDb(MARIADB_LATEST)).await;
}

/// TLS를 끈 서버: "필수"는 거절, "가능하면"은 평문.
#[tokio::test]
async fn server_without_tls() {
    let setup = Setup {
        files: Vec::new(),
        args: vec!["--skip-ssl".into()],
    };
    let running = start(Server::MariaDb(MARIADB_LATEST), setup).await;

    let mut require = running.config(USER, PASSWORD).await;
    require.tls = TlsMode::Require;
    assert!(matches!(
        establish(&require).await,
        Err(ConnectError::Tls(TlsFailure::ServerRefused))
    ));
    let prefer = connect(&running, TlsMode::Prefer).await;
    assert_eq!(prefer.transport, Transport::Plain);
}

/// 서버가 지원하지 않는 방식으로 바꾸자고 하면(MariaDB `ed25519`) 지원 방식을 알린다.
#[tokio::test]
async fn unsupported_auth_method_is_reported() {
    let running = start(Server::MariaDb(MARIADB_LATEST), Setup::default()).await;
    let mut admin = root(&running).await;
    command(&mut admin, "INSTALL SONAME 'auth_ed25519'")
        .await
        .expect("플러그인을 켜야 한다");
    command(
        &mut admin,
        "CREATE USER 'ed'@'%' IDENTIFIED VIA ed25519 USING PASSWORD('ed-pw')",
    )
    .await
    .expect("사용자를 만들어야 한다");

    let config = running.config("ed", "ed-pw").await;
    match establish(&config).await {
        Err(ConnectError::Auth(AuthFailure::UnsupportedMethod { supported })) => {
            assert!(supported.contains(&"caching_sha2_password"));
            assert!(supported.contains(&"mysql_native_password"));
        }
        Err(other) => panic!("지원하지 않는 방식이어야 한다: {other:?}"),
        Ok(_) => panic!("지원하지 않는 방식이어야 한다"),
    }
}

#[tokio::test]
async fn socket_path_is_unreachable() {
    let config = dadb_core::NetworkTarget {
        host: "/var/run/mysqld/mysqld.sock".into(),
        port: 3306,
        user: USER.into(),
        login: LoginMethod::Password,
        password: dadb_core::Password::new(PASSWORD),
        database: String::new(),
        tls: TlsMode::Disable,
        route: dadb_core::Route::Direct,
        client_cert: None,
    };

    assert!(matches!(
        establish(&config).await,
        Err(ConnectError::Unreachable(_))
    ));
}
