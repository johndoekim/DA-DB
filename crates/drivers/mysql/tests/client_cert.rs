//! 클라이언트 인증서를 요구하는 서버(#182). 연결, 취소, 거절, 백업 도구.

#[path = "../../../core/tests/common/backup.rs"]
#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod backup;
#[path = "../../../core/tests/common/ca.rs"]
#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod ca;
#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/cut_off.rs"]
mod cut_off;

use std::path::Path;
use std::time::Duration;

use backup::{Tools, backup, inside};
use ca::{TestCa, TestCert, Validity};
use common::{
    CHUNK, DATABASE, MARIADB_LATEST, MYSQL_LATEST, NetConfig as _, PASSWORD, Running, Server, USER,
    all_rows, command, connect,
};
use cut_off::{Script, cut_off};
use dadb_core::{
    AccessMode, BackupContent, BackupFormat, BackupScope, ClientCert, ClientCertRefusal,
    CommitMode, ConnectError, ConnectionConfig, ConnectionPurpose, Driver as _, Execution,
    NetworkTarget, Password, QueryError, Target, TlsFailure, TlsMode, ToolOutcome,
};
use dadb_driver_mysql::MySqlDriver;
use mysql_common::constants::{CapabilityFlags, StatusFlags};
use mysql_common::packets::HandshakePacket;
use mysql_common::proto::MySerialize as _;
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::testcontainers::core::ExecCommand;
use testcontainers_modules::testcontainers::runners::AsyncRunner as _;
use testcontainers_modules::testcontainers::{
    ContainerAsync, ContainerRequest, Image, ImageExt as _,
};

/// 행마다 5초 자는 문장. 취소하면 두 서버 모두 1317로 멈춘다(`cancel.rs`).
const LONG_QUERY: &str = "SELECT * FROM (SELECT 1 AS x UNION ALL SELECT 2 UNION ALL SELECT 3 \
     UNION ALL SELECT 4) AS t WHERE SLEEP(5) = 0";

/// `ca`가 서명한 클라이언트 인증서를 확인하는 서버.
async fn start(server: Server, ca: &TestCa, cert: &TestCert, tls_version: &str) -> Running {
    let version = format!("--tls-version={tls_version}");
    match server {
        Server::MySql(tag) => {
            Running::MySql(run(Mysql::default().with_tag(tag), "MYSQL", ca, cert, &version).await)
        }
        Server::MariaDb(tag) => Running::MariaDb(
            run(
                Mariadb::default().with_tag(tag),
                "MARIADB",
                ca,
                cert,
                &version,
            )
            .await,
        ),
    }
}

async fn run<I: Image>(
    request: ContainerRequest<I>,
    product: &str,
    ca: &TestCa,
    cert: &TestCert,
    version: &str,
) -> ContainerAsync<I> {
    request
        .with_env_var(format!("{product}_USER"), USER)
        .with_env_var(format!("{product}_PASSWORD"), PASSWORD)
        .with_copy_to("/tmp/tls/ca.crt", ca.pem().into_bytes())
        .with_copy_to("/tmp/tls/server.crt", cert.cert_pem.clone().into_bytes())
        .with_copy_to("/tmp/tls/server.key", cert.key_pem.clone().into_bytes())
        .with_cmd([
            "--ssl-ca=/tmp/tls/ca.crt",
            "--ssl-cert=/tmp/tls/server.crt",
            "--ssl-key=/tmp/tls/server.key",
            version,
        ])
        .with_startup_timeout(Duration::from_secs(180))
        .start()
        .await
        .expect("Docker가 켜져 있어야 한다: Docker Desktop을 켜고 다시 실행한다")
}

async fn connect_err(config: &ConnectionConfig) -> ConnectError {
    match MySqlDriver.connect(config).await {
        Err(err) => err,
        Ok(_) => panic!("연결되면 안 된다"),
    }
}

/// MySQL 9의 인사. TLS와 `caching_sha2_password`를 쓸 수 있다.
fn greeting() -> Vec<u8> {
    let packet = HandshakePacket::new(
        10,
        &b"9.7.0"[..],
        7,
        *b"12345678",
        Some(&b"123456789012\0"[..]),
        CapabilityFlags::CLIENT_PROTOCOL_41
            | CapabilityFlags::CLIENT_SECURE_CONNECTION
            | CapabilityFlags::CLIENT_PLUGIN_AUTH
            | CapabilityFlags::CLIENT_SSL,
        45,
        StatusFlags::empty(),
        Some(&b"caching_sha2_password"[..]),
    );
    let mut body = Vec::new();
    packet.serialize(&mut body);
    let len = u8::try_from(body.len()).expect("인사는 짧다");
    [&[len, 0, 0, 0], body.as_slice()].concat()
}

/// 인증서를 내민 뒤 서버가 답 없이 끊으면 인증서 문제일 수 있다고 알린다. 로그인에 답한 뒤에 끊긴 것은 인증서를 받은 것이다.
#[tokio::test(flavor = "multi_thread")]
async fn closing_without_an_answer_points_at_the_certificate() {
    let ca = TestCa::new("테스트 CA");
    let server = ca.issue(&["127.0.0.1"], Validity::Current);
    let dir = tempfile::tempdir().expect("빈 폴더를 만들어야 한다");
    // 비밀번호를 보내라는 `caching_sha2_password`의 답.
    let asks_password = vec![2, 0, 0, 3, 0x01, 0x04];
    for (answer, blamed) in [(Vec::new(), true), (asks_password, false)] {
        let script = Script {
            greeting: greeting(),
            request: 36,
            accept: Vec::new(),
            answer,
        };
        let port = cut_off(script, &server.cert_pem, &server.key_pem, &ca.pem()).await;
        let config = ConnectionConfig {
            target: Target::Network(NetworkTarget {
                tls: TlsMode::Require,
                client_cert: Some(Box::new(ca.issue_client("app").write_client(dir.path()))),
                ..inside("127.0.0.1", port, (USER, PASSWORD))
            }),
            access: AccessMode::ReadWrite,
            commit: CommitMode::Auto,
            purpose: ConnectionPurpose::Editor,
        };

        let err = connect_err(&config).await;

        if blamed {
            assert!(
                matches!(
                    err,
                    ConnectError::Tls(TlsFailure::ClientCertRefused(ClientCertRefusal::Closed))
                ),
                "{err:?}"
            );
        } else {
            assert!(matches!(err, ConnectError::Unreachable(_)), "{err:?}");
        }
    }
}

/// 인증서를 요구하는 사용자로 붙고 취소한다. 인증서가 없거나 다른 CA의 것이면 까닭을 안다(경고보다 끊김이 먼저 닿으면 끊긴 것만
/// 안다).
async fn client_certificate(server: Server, tls_version: &str) {
    let ca = TestCa::new("테스트 CA");
    let cert = ca.issue(&["localhost", "127.0.0.1"], Validity::Current);
    let running = start(server, &ca, &cert, tls_version).await;
    let mut root = connect(&running.root_config().await).await;
    let require = format!("ALTER USER '{USER}'@'%' REQUIRE X509");
    command(root.as_mut(), &require).await;
    let dir = tempfile::tempdir().expect("빈 폴더를 만들어야 한다");
    let mut config = running.config().await;
    config.net().tls = TlsMode::VerifyFull {
        ca_file: Some(ca.write_pem(dir.path())),
    };

    let err = connect_err(&config).await;
    assert!(
        matches!(&err, ConnectError::Rejected(server) if server.native_code == Some(1045)),
        "{server:?}: {err:?}"
    );

    let other = TestCa::new("다른 CA").issue_client("app");
    config.net().client_cert = Some(Box::new(other.write_client(dir.path())));
    for round in 0..10 {
        let err = connect_err(&config).await;
        assert!(
            matches!(
                err,
                ConnectError::Tls(TlsFailure::ClientCertRefused(
                    ClientCertRefusal::UnknownIssuer | ClientCertRefusal::Closed
                ))
            ),
            "{server:?} {tls_version} {round}: {err:?}"
        );
    }

    config.net().client_cert = Some(Box::new(ca.issue_client("app").write_client(dir.path())));
    let mut conn = connect(&config).await;
    // 연결한 뒤에 파일이 없어져도 취소된다.
    dir.close().expect("폴더를 지워야 한다");
    let cancel = conn.cancel_handle();
    cancel.reset();
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        cancel.cancel().await
    });
    let stopped = async {
        if let Execution::Rows(mut stream) = conn.execute(LONG_QUERY).await? {
            while stream.next_chunk(CHUNK).await?.is_some() {}
        }
        Ok::<_, QueryError>(())
    }
    .await;
    canceller
        .await
        .expect("취소 작업이 끝나야 한다")
        .expect("취소 요청이 닿아야 한다");
    assert!(matches!(stopped, Err(QueryError::Cancelled)), "{stopped:?}");
    conn.cancel_handle().reset();
    assert_eq!(all_rows(conn.as_mut(), "SELECT 1").await.len(), 1);

    match &running {
        Running::MySql(container) => tool_uses_certificate(container, &ca).await,
        Running::MariaDb(container) => tool_uses_certificate(container, &ca).await,
    }
}

/// 백업 도구도 같은 인증서로 붙는다.
async fn tool_uses_certificate<I: Image>(container: &ContainerAsync<I>, ca: &TestCa) {
    let client = ca.issue_client("app");
    let write = format!(
        "echo '{}' > /tmp/client.crt; echo '{}' > /tmp/client.key",
        client.cert_pem, client.key_pem
    );
    container
        .exec(ExecCommand::new(["sh", "-c", write.as_str()]))
        .await
        .expect("인증서를 써야 한다");
    let mut target = inside("127.0.0.1", 3306, (USER, PASSWORD));
    target.tls = TlsMode::Require;
    let kind = (BackupFormat::Sql, BackupContent::All);
    let job = backup(BackupScope::Schema(DATABASE.into()), kind, &[]);
    for (client_cert, outcome) in [
        (None, ToolOutcome::Failed),
        (
            Some(ClientCert {
                cert_file: Path::new("/tmp/client.crt").into(),
                key_file: Path::new("/tmp/client.key").into(),
                passphrase: Password::new(""),
            }),
            ToolOutcome::Done,
        ),
    ] {
        let tools = Tools {
            container,
            commands: MySqlDriver
                .backup_tools()
                .expect("백업 도구가 있는 드라이버다"),
            target: NetworkTarget {
                client_cert: client_cert.map(Box::new),
                ..target.clone()
            },
        };
        let ended = tools.run(DATABASE, &job, "/tmp/whole").await;
        assert_eq!(ended.outcome, outcome, "{ended:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql_tls13() {
    client_certificate(Server::MySql(MYSQL_LATEST), "TLSv1.3").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql_tls12() {
    client_certificate(Server::MySql(MYSQL_LATEST), "TLSv1.2").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb_tls13() {
    client_certificate(Server::MariaDb(MARIADB_LATEST), "TLSv1.3").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb_tls12() {
    client_certificate(Server::MariaDb(MARIADB_LATEST), "TLSv1.2").await;
}
