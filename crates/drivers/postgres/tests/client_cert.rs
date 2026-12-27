//! 클라이언트 인증서를 요구하는 서버(#182). 연결, 취소, 거절, 백업 도구.

#[path = "../../../core/tests/common/backup.rs"]
#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod backup;
#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/cut_off.rs"]
mod cut_off;

use std::path::Path;

use backup::{Tools, backup, inside};
use common::tls::{TestCa, TlsProtocol, Validity, ssl_in_use, start_client_cert_postgres};
use common::{
    NetConfig as _, all_rows, backend_pid, cancel_during, connect, first_chunk, observer,
};
use cut_off::{Script, cut_off};
use dadb_core::{
    BackupContent, BackupFormat, BackupScope, ClientCert, ClientCertRefusal, ConnectError,
    ConnectionConfig, Driver as _, Password, QueryError, TlsFailure, TlsMode, ToolOutcome, Value,
};
use dadb_driver_postgres::PostgresDriver;
use testcontainers_modules::testcontainers::core::ExecCommand;

const SERVER_NAMES: [&str; 2] = ["localhost", "127.0.0.1"];

async fn connect_err(config: &ConnectionConfig) -> ConnectError {
    match PostgresDriver.connect(config).await {
        Err(err) => err,
        Ok(_) => panic!("연결되면 안 된다"),
    }
}

/// CN으로 인증하는 사용자는 비밀번호 없이 붙는다. 취소 연결도 같은 인증서를 내민다.
#[tokio::test(flavor = "multi_thread")]
async fn certificate_logs_in_and_cancels() {
    let ca = TestCa::new("테스트 CA");
    let server = ca.issue(&SERVER_NAMES, Validity::Current);
    let (_pg, mut config) = start_client_cert_postgres(&server, TlsProtocol::Any, &ca).await;
    let observer = observer(&config).await;
    let dir = tempfile::tempdir().unwrap();
    let net = config.net();
    net.tls = TlsMode::VerifyFull {
        ca_file: Some(ca.write_pem(dir.path())),
    };
    net.user = "carol".into();
    net.password = Password::new("");
    net.client_cert = Some(Box::new(ca.issue_client("carol").write_client(dir.path())));

    let mut conn = connect(&config).await;

    assert!(ssl_in_use(&mut *conn).await);
    let shown = "SELECT client_dn FROM pg_stat_ssl WHERE pid = pg_backend_pid()";
    assert_eq!(
        all_rows(&mut *conn, shown).await,
        [[Value::Text("/CN=carol".into())]]
    );

    // 연결한 뒤에 파일이 없어져도 취소된다.
    dir.close().unwrap();
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();
    let work = first_chunk(&mut *conn, "SELECT pg_sleep(60)");
    let (result, _) = cancel_during(work, &*cancel, &observer, pid).await;
    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
}

/// 인증서를 내민 뒤 서버가 답 없이 끊으면 인증서 문제일 수 있다고 알린다. 로그인에 답한 뒤에 끊긴 것은 인증서를 받은 것이다.
#[tokio::test(flavor = "multi_thread")]
async fn closing_without_an_answer_points_at_the_certificate() {
    let ca = TestCa::new("테스트 CA");
    let server = ca.issue(&SERVER_NAMES, Validity::Current);
    let dir = tempfile::tempdir().unwrap();
    // `AuthenticationMD5Password`. 드라이버가 비밀번호를 보낸다.
    let asks_password = b"R\0\0\0\x0C\0\0\0\x05salt".to_vec();
    for (answer, blamed) in [(Vec::new(), true), (asks_password, false)] {
        let script = Script {
            greeting: Vec::new(),
            request: 8,
            accept: b"S".to_vec(),
            answer,
        };
        let mut config = common::config_at("127.0.0.1".into(), 0);
        let net = config.net();
        net.port = cut_off(script, &server.cert_pem, &server.key_pem, &ca.pem()).await;
        net.tls = TlsMode::Require;
        net.client_cert = Some(Box::new(ca.issue_client("carol").write_client(dir.path())));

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

/// 서버가 인증서를 받지 않으면 까닭을 안다. TLS 1.3은 핸드셰이크를 마친 뒤에, 1.2는 하는 도중에 경고를 보낸다. 경고보다 끊김이
/// 먼저 닿으면 끊긴 것만 안다.
#[tokio::test(flavor = "multi_thread")]
async fn refusals_have_reasons() {
    let ca = TestCa::new("테스트 CA");
    let other = TestCa::new("다른 CA");
    let server = ca.issue(&SERVER_NAMES, Validity::Current);
    for protocol in [TlsProtocol::Any, TlsProtocol::Tls12Only] {
        let (_pg, mut config) = start_client_cert_postgres(&server, protocol, &ca).await;
        let dir = tempfile::tempdir().unwrap();
        config.net().tls = TlsMode::Require;

        // 인증서가 없으면 서버가 글로 알린다.
        let err = connect_err(&config).await;
        assert!(
            matches!(&err, ConnectError::Rejected(server) if &*server.sqlstate == "28000"),
            "{protocol:?}: {err:?}"
        );

        config.net().client_cert = Some(Box::new(
            other.issue_client("postgres").write_client(dir.path()),
        ));
        for round in 0..10 {
            let err = connect_err(&config).await;
            assert!(
                matches!(
                    err,
                    ConnectError::Tls(TlsFailure::ClientCertRefused(
                        ClientCertRefusal::UnknownIssuer | ClientCertRefusal::Closed
                    ))
                ),
                "{protocol:?} {round}: {err:?}"
            );
        }

        config.net().client_cert =
            Some(Box::new(ca.issue_client("anyone").write_client(dir.path())));
        let mut conn = connect(&config).await;
        assert!(ssl_in_use(&mut *conn).await);
    }
}

/// 백업 도구도 같은 인증서로 붙는다.
#[tokio::test(flavor = "multi_thread")]
async fn backup_tools_use_the_certificate() {
    let ca = TestCa::new("테스트 CA");
    let server = ca.issue(&SERVER_NAMES, Validity::Current);
    let (container, _) = start_client_cert_postgres(&server, TlsProtocol::Any, &ca).await;
    let client = ca.issue_client("carol");
    // 도구는 남이 읽을 수 있는 키를 받지 않는다.
    let write = format!(
        "umask 077; echo '{}' > /tmp/client.crt; echo '{}' > /tmp/client.key",
        client.cert_pem, client.key_pem
    );
    container
        .exec(ExecCommand::new(["sh", "-c", write.as_str()]))
        .await
        .unwrap();
    let address = container.get_bridge_ip_address().await.unwrap().to_string();
    let mut target = inside(&address, 5432, ("carol", ""));
    target.tls = TlsMode::Require;
    let kind = (BackupFormat::Sql, BackupContent::All);
    let job = backup(BackupScope::Database, kind, &[]);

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
            container: &container,
            commands: PostgresDriver.backup_tools().unwrap(),
            target: dadb_core::NetworkTarget {
                client_cert: client_cert.map(Box::new),
                ..target.clone()
            },
        };
        let ended = tools.run("postgres", &job, "/tmp/whole").await;
        assert_eq!(ended.outcome, outcome, "{ended:?}");
    }
}
