//! 연결, 로그인, TLS를 실제 서버로 확인한다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::{Files, MAIN, NetConfig as _, connect, rows, scalar, start, start_with};
use dadb_core::{
    AccessMode, CommitMode, ConnectError, ConnectionConfig, ConnectionPurpose, Driver as _,
    FileTarget, LoginMethod, NetworkTarget, Password, Route, Target, TlsFailure, TlsMode,
    Transport, Value,
};
use dadb_driver_sqlserver::{CONNECT_TIMEOUT, SqlServerDriver};
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair,
};
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpListener;

async fn refused(config: &ConnectionConfig) -> ConnectError {
    match SqlServerDriver.connect(config).await {
        Ok(_) => panic!("연결되면 안 된다"),
        Err(err) => err,
    }
}

fn text(value: &str) -> Value {
    Value::Text(value.into())
}

fn config_at(port: u16) -> ConnectionConfig {
    ConnectionConfig {
        target: Target::Network(NetworkTarget {
            host: "127.0.0.1".into(),
            port,
            user: "sa".into(),
            login: LoginMethod::Password,
            password: Password::new("s3cr3t-pw"),
            database: String::new(),
            tls: TlsMode::Prefer,
            route: Route::Direct,
        }),
        access: AccessMode::ReadWrite,
        purpose: ConnectionPurpose::Editor,
        commit: CommitMode::Auto,
    }
}

async fn listener() -> (TcpListener, u16) {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("포트를 열어야 한다");
    let port = listener.local_addr().expect("주소를 알아야 한다").port();
    (listener, port)
}

#[tokio::test]
async fn file_target_is_unsupported() {
    let mut config = config_at(1);
    config.target = Target::File(FileTarget {
        path: "a.db".into(),
    });
    assert!(matches!(
        refused(&config).await,
        ConnectError::UnsupportedTarget
    ));
}

/// SSMS처럼 `호스트\인스턴스`로 적으면 어떻게 적어야 하는지 알린다.
#[tokio::test]
async fn named_instance_tells_to_use_port() {
    let mut config = config_at(1433);
    let Target::Network(target) = &mut config.target else {
        unreachable!()
    };
    target.host = r"localhost\SQLEXPRESS".into();

    let err = refused(&config).await;

    let ConnectError::Unreachable(source) = err else {
        panic!("{err:?}");
    };
    assert!(
        source.to_string().contains("인스턴스 포트를 입력하세요"),
        "{source}"
    );
}

/// 다른 서버(MySQL의 인사)나 바로 끊는 서버에 붙으면 닿지 못한 것이다. 비밀번호를 보내기 전에 안다.
#[tokio::test]
async fn other_servers_are_unreachable() {
    for greeting in [&b"J\x00\x00\x00\x0a9.7.0\x00"[..], b""] {
        let (listener, port) = listener().await;
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            socket.write_all(greeting).await.unwrap();
            // 요청을 읽은 뒤 닫는다. 읽지 않고 닫으면 클라이언트의 쓰기가 먼저 실패한다.
            socket.readable().await.unwrap();
        });

        let err = refused(&config_at(port)).await;

        assert!(matches!(err, ConnectError::Unreachable(_)), "{err:?}");
        assert!(!format!("{err:?}").contains("s3cr3t-pw"));
        server.await.unwrap();
    }
}

/// 답하지 않는 서버는 시간 제한에서 그만둔다.
#[tokio::test]
async fn silent_server_times_out() {
    let (listener, port) = listener().await;
    let started = std::time::Instant::now();

    let err = refused(&config_at(port)).await;

    assert!(matches!(err, ConnectError::Unreachable(_)), "{err:?}");
    let took = started.elapsed();
    assert!(
        took >= CONNECT_TIMEOUT && took < CONNECT_TIMEOUT + Duration::from_secs(5),
        "{took:?}"
    );
    drop(listener);
}

/// 버전마다 보는 기본 동작.
async fn basic_checks(tag: &str) {
    let running = start(tag).await;
    let mut config = running.config().await;

    // `Disable`은 로그인만 암호화한 평문이고, "가능하면"은 서버가 스스로 만든 인증서로 TLS가 된다.
    for (mode, transport, encrypted) in [
        (TlsMode::Disable, Transport::Plain, "FALSE"),
        (TlsMode::Prefer, Transport::Tls, "TRUE"),
        (TlsMode::Require, Transport::Tls, "TRUE"),
    ] {
        config.net().tls = mode.clone();
        let mut conn = connect(&config).await;
        assert_eq!(conn.transport(), transport, "{mode:?}");
        assert_eq!(
            rows(
                conn.as_mut(),
                "SELECT encrypt_option, IIF(net_packet_size >= 8000, 1, 0) \
                 FROM sys.dm_exec_connections WHERE session_id = @@SPID"
            )
            .await,
            [[text(encrypted), Value::Int(1)]],
            "{mode:?}"
        );
        // 패킷이 여럿인 긴 SQL도 암호화한 채로 간다.
        let long = "가나다 😀 ".repeat(10_000);
        assert_eq!(
            scalar(conn.as_mut(), &format!("SELECT N'{long}'")).await,
            text(&long),
            "{mode:?}"
        );
    }

    who_we_are(&config).await;
    session_settings(&config).await;
    rejections(&config).await;
    #[cfg(windows)]
    windows_account_is_refused(&config).await;
    read_only_is_applied(&config).await;
}

/// 서버에 알리는 이름. PC 이름은 알리지 않는다.
async fn who_we_are(config: &ConnectionConfig) {
    for (purpose, name) in [
        (ConnectionPurpose::Editor, "DA-DB"),
        (ConnectionPurpose::Catalog, "DA-DB tree"),
    ] {
        let mut config = config.clone();
        config.purpose = purpose;
        config.net().database = "tempdb".into();
        let mut conn = connect(&config).await;
        assert_eq!(
            rows(conn.as_mut(), "SELECT APP_NAME(), HOST_NAME(), DB_NAME()").await,
            [[text(name), text(""), text("tempdb")]]
        );
    }
}

/// 인덱싱된 뷰와 계산 열이 요구하는 ANSI 설정이 켜지고, 큰 글자를 자르지 않는다.
async fn session_settings(config: &ConnectionConfig) {
    let mut conn = connect(config).await;
    assert_eq!(
        rows(
            conn.as_mut(),
            "SELECT CAST(SESSIONPROPERTY('QUOTED_IDENTIFIER') AS int), \
             CAST(SESSIONPROPERTY('ANSI_NULLS') AS int), \
             CAST(SESSIONPROPERTY('ANSI_PADDING') AS int), \
             CAST(SESSIONPROPERTY('ANSI_WARNINGS') AS int), \
             CAST(SESSIONPROPERTY('CONCAT_NULL_YIELDS_NULL') AS int), \
             @@TEXTSIZE, @@OPTIONS & 2"
        )
        .await,
        [[1, 1, 1, 1, 1, -1, 0].map(Value::Int)]
    );
}

async fn rejections(config: &ConnectionConfig) {
    let mut wrong = config.clone();
    wrong.net().password = Password::new("wrong-password");
    let err = refused(&wrong).await;
    let ConnectError::Rejected(server) = &err else {
        panic!("거절이어야 한다: {err:?}");
    };
    assert_eq!(server.native_code, Some(18_456));
    assert!(!format!("{err:?}{err}").contains("wrong-password"));

    let mut no_db = config.clone();
    no_db.net().database = "없는 DB".into();
    match refused(&no_db).await {
        ConnectError::Rejected(err) => assert_eq!(err.native_code, Some(4_060)),
        other => panic!("거절이어야 한다: {other:?}"),
    }
}

/// Linux의 SQL Server는 이 PC의 Windows 계정을 받지 않는다. 토큰을 주고받은 뒤 서버가 보낸 글이 보여야 한다. TLS를 끄면
/// 첫 패킷만 암호화해 보내므로 두 방식을 모두 본다.
#[cfg(windows)]
async fn windows_account_is_refused(config: &ConnectionConfig) {
    for tls in [TlsMode::Disable, TlsMode::Require] {
        let mut config = config.clone();
        config.net().login = LoginMethod::WindowsAccount;
        config.net().tls = tls.clone();

        match refused(&config).await {
            ConnectError::Rejected(err) => assert_ne!(&*err.message, "", "{tls:?}"),
            other => panic!("{tls:?}: 거절이어야 한다: {other:?}"),
        }
    }
}

async fn read_only_is_applied(config: &ConnectionConfig) {
    let mut config = config.clone();
    config.access = AccessMode::ReadOnly;
    let mut conn = connect(&config).await;

    assert_eq!(
        scalar(conn.as_mut(), "SELECT XACT_STATE()").await,
        Value::Int(-1)
    );
    let err = common::failure(conn.as_mut(), "CREATE TABLE tempdb.dbo.t (a int)").await;
    assert_eq!(err.native_code, Some(3_930));
    assert!(err.hint.is_some());
}

#[tokio::test]
async fn sqlserver_2022_basics() {
    basic_checks(MAIN).await;
}

#[tokio::test]
#[ignore = "이미지가 커서 CI에서는 2022만 돈다"]
async fn sqlserver_2025_basics() {
    basic_checks("2025-latest").await;
}

#[tokio::test]
#[ignore = "이미지가 커서 CI에서는 2022만 돈다"]
async fn sqlserver_2019_basics() {
    basic_checks("2019-latest").await;
}

#[tokio::test]
#[ignore = "이미지가 커서 CI에서는 2022만 돈다"]
async fn sqlserver_2017_basics() {
    basic_checks("2017-latest").await;
}

/// 시험용 CA. 서버 인증서를 발급한다.
struct TestCa(CertifiedIssuer<'static, KeyPair>);

impl TestCa {
    fn new(name: &str) -> Self {
        let mut params = CertificateParams::new(Vec::<String>::new()).expect("이름이 맞아야 한다");
        params.distinguished_name.push(DnType::CommonName, name);
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        Self(
            CertifiedIssuer::self_signed(params, KeyPair::generate().expect("키를 만들어야 한다"))
                .expect("인증서를 만들어야 한다"),
        )
    }

    fn write(&self, dir: &tempfile::TempDir, name: &str) -> PathBuf {
        let path = dir.path().join(name);
        std::fs::write(&path, self.0.pem()).expect("파일을 써야 한다");
        path
    }
}

/// `localhost` 인증서로 TLS를 켜는 서버 설정. `force`면 서버가 암호화를 강제한다.
fn tls_files(ca: &TestCa, force: bool) -> Files {
    let mut params =
        CertificateParams::new(vec!["localhost".to_owned()]).expect("이름이 맞아야 한다");
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let key = KeyPair::generate().expect("키를 만들어야 한다");
    let cert = params
        .signed_by(&key, &ca.0)
        .expect("인증서를 만들어야 한다");
    let conf = format!(
        "[network]\ntlscert = /var/opt/mssql/dadb.pem\ntlskey = /var/opt/mssql/dadb.key\n\
         tlsprotocols = 1.2\nforceencryption = {}\n",
        u8::from(force)
    );
    vec![
        ("/var/opt/mssql/dadb.pem", cert.pem().into_bytes()),
        ("/var/opt/mssql/dadb.key", key.serialize_pem().into_bytes()),
        ("/var/opt/mssql/mssql.conf", conf.into_bytes()),
    ]
}

/// 검증하는 모드와 인증서 실패의 갈래. 서버가 암호화를 강제하면 `Disable`도 암호화한다.
#[tokio::test]
async fn certificates_are_verified() {
    let ca = TestCa::new("DA-DB 시험 CA");
    let running = start_with(MAIN, tls_files(&ca, true)).await;
    let dir = tempfile::tempdir().unwrap();
    let ca_file = ca.write(&dir, "ca.pem");
    let mut config = running.config().await;

    for mode in [
        TlsMode::Disable,
        TlsMode::Prefer,
        TlsMode::VerifyCa {
            ca_file: ca_file.clone(),
        },
        TlsMode::VerifyFull {
            ca_file: Some(ca_file.clone()),
        },
    ] {
        config.net().tls = mode.clone();
        assert_eq!(
            connect(&config).await.transport(),
            Transport::Tls,
            "{mode:?}"
        );
    }

    config.net().tls = TlsMode::VerifyFull {
        ca_file: Some(TestCa::new("모르는 CA").write(&dir, "other.pem")),
    };
    assert!(matches!(
        refused(&config).await,
        ConnectError::Tls(TlsFailure::UnknownIssuer)
    ));

    config.net().host = "127.0.0.1".into();
    config.net().tls = TlsMode::VerifyFull {
        ca_file: Some(ca_file.clone()),
    };
    match refused(&config).await {
        ConnectError::Tls(TlsFailure::NameMismatch { host, presented }) => {
            assert_eq!(host, "127.0.0.1");
            assert_eq!(presented, ["localhost"]);
        }
        other => panic!("이름 불일치여야 한다: {other:?}"),
    }
    // 호스트 이름을 보지 않는 모드는 IP로도 된다.
    config.net().tls = TlsMode::VerifyCa { ca_file };
    assert_eq!(connect(&config).await.transport(), Transport::Tls);
}
