//! TLS 모드별 연결과 클라이언트 인증서. 이 서버는 평문 포트와 TLS 포트가 따로다.

#[path = "../../../core/tests/common/ca.rs"]
#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod ca;
#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use ca::{TestCa, TestCert, Validity};
use common::{
    HTTP, HTTPS, LATEST, NetConfig as _, PREVIOUS, Running, command, config, connect, connect_err,
    image, launch,
};
use dadb_core::{ClientCertRefusal, ConnectError, Password, TlsFailure, TlsMode, Transport};
use testcontainers_modules::testcontainers::ImageExt as _;

/// `localhost`로 붙을 때 이름이 맞는 인증서.
fn local_cert(ca: &TestCa) -> TestCert {
    ca.issue(&["localhost", "127.0.0.1"], Validity::Current)
}

/// `cert`를 쓰는 TLS 포트가 있는 서버. `clients`는 클라이언트 인증서를 어떻게 볼지다(`none`, `relaxed`, `strict`).
async fn start(tag: &str, ca: &TestCa, cert: &TestCert, clients: &str) -> Running {
    let settings = format!(
        "<clickhouse><https_port>{HTTPS}</https_port><openSSL><server>\
         <certificateFile>/tmp/tls/server.crt</certificateFile>\
         <privateKeyFile>/tmp/tls/server.key</privateKeyFile>\
         <caConfig>/tmp/tls/ca.crt</caConfig>\
         <loadDefaultCAFile>false</loadDefaultCAFile>\
         <verificationMode>{clients}</verificationMode>\
         </server></openSSL></clickhouse>"
    );
    let files = [
        ("/etc/clickhouse-server/config.d/tls.xml", settings),
        ("/tmp/tls/server.crt", cert.cert_pem.clone()),
        ("/tmp/tls/server.key", cert.key_pem.clone()),
        ("/tmp/tls/ca.crt", ca.pem()),
    ];
    let image = files.into_iter().fold(image(tag), |image, (path, text)| {
        image.with_copy_to(path, text.into_bytes())
    });
    launch(image).await
}

#[tokio::test(flavor = "multi_thread")]
async fn modes_choose_the_transport_latest() {
    modes_choose_the_transport(LATEST).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn modes_choose_the_transport_previous() {
    modes_choose_the_transport(PREVIOUS).await;
}

async fn modes_choose_the_transport(tag: &str) {
    let ca = TestCa::new("테스트 CA");
    let dir = tempfile::tempdir().expect("폴더를 만들어야 한다");
    let ca_file = ca.write_pem(dir.path());
    let server = start(tag, &ca, &local_cert(&ca), "none").await;
    let mut config = config(server.port(HTTPS).await);

    for mode in [
        TlsMode::Prefer,
        TlsMode::Require,
        TlsMode::VerifyCa {
            ca_file: ca_file.clone(),
        },
        TlsMode::VerifyFull {
            ca_file: Some(ca_file),
        },
    ] {
        config.net().tls = mode;
        let mut conn = connect(&config).await;
        assert_eq!(conn.transport(), Transport::Tls);
        command(&mut *conn, "CREATE TEMPORARY TABLE t (id Int8)").await;
        assert_eq!(
            command(&mut *conn, "INSERT INTO t VALUES (1)").await,
            Some(1)
        );
    }

    // TLS 포트에 평문으로 물었다.
    config.net().tls = TlsMode::Disable;
    let err = connect_err(&config).await;
    assert!(matches!(err, ConnectError::Unreachable(_)), "{err:?}");

    // 평문 포트다.
    config.net().port = server.port(HTTP).await;
    config.net().tls = TlsMode::Prefer;
    assert_eq!(connect(&config).await.transport(), Transport::Plain);
    config.net().tls = TlsMode::Require;
    let err = connect_err(&config).await;
    assert!(
        matches!(err, ConnectError::Tls(TlsFailure::ServerRefused)),
        "{err:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_certificates_have_reasons() {
    let ca = TestCa::new("테스트 CA");
    let other = TestCa::new("다른 CA");
    let dir = tempfile::tempdir().expect("폴더를 만들어야 한다");
    let cert = ca.issue(&["db.example.test"], Validity::Current);
    let server = start(LATEST, &ca, &cert, "none").await;
    let mut config = config(server.port(HTTPS).await);

    config.net().tls = TlsMode::VerifyFull {
        ca_file: Some(ca.write_pem(dir.path())),
    };
    let err = connect_err(&config).await;
    assert!(
        matches!(&err, ConnectError::Tls(TlsFailure::NameMismatch { host, .. }) if host == "localhost"),
        "{err:?}"
    );

    config.net().tls = TlsMode::VerifyCa {
        ca_file: other.write_pem(dir.path()),
    };
    let err = connect_err(&config).await;
    assert!(
        matches!(err, ConnectError::Tls(TlsFailure::UnknownIssuer)),
        "{err:?}"
    );
}

/// 인증서로 로그인하는 사용자, 인증서와 비밀번호를 함께 쓰는 사용자, 서버가 받지 않는 인증서.
#[tokio::test(flavor = "multi_thread")]
async fn client_certificates() {
    let ca = TestCa::new("테스트 CA");
    let other = TestCa::new("다른 CA");
    let dir = tempfile::tempdir().expect("폴더를 만들어야 한다");
    let server = start(LATEST, &ca, &local_cert(&ca), "strict").await;
    server
        .client(
            "CREATE USER carol IDENTIFIED WITH ssl_certificate CN 'carol';
             CREATE USER open IDENTIFIED WITH no_password;",
        )
        .await;
    let mut config = config(server.port(HTTPS).await);
    config.net().tls = TlsMode::Require;

    let refused = |err: &ConnectError| {
        matches!(
            err,
            ConnectError::Tls(TlsFailure::ClientCertRefused(
                ClientCertRefusal::Required
                    | ClientCertRefusal::UnknownIssuer
                    | ClientCertRefusal::Closed
            ))
        )
    };
    let err = connect_err(&config).await;
    assert!(refused(&err), "{err:?}");

    let carol = ca.issue_client("carol").write_client(dir.path());
    config.net().client_cert = Some(Box::new(carol));
    connect(&config).await;
    // 비밀번호를 비우면 인증서로 로그인하고, 인증서로 로그인하지 않는 사용자는 빈 비밀번호로 로그인한다.
    config.net().password = Password::new("");
    for user in ["carol", "open"] {
        config.net().user = user.into();
        let mut conn = connect(&config).await;
        command(&mut *conn, "SET max_threads = 1").await;
    }
    // 이름이 다른 인증서다.
    config.net().client_cert = Some(Box::new(ca.issue_client("dave").write_client(dir.path())));
    config.net().user = "carol".into();
    let err = connect_err(&config).await;
    assert!(
        matches!(&err, ConnectError::Rejected(err) if err.native_code == Some(516)),
        "{err:?}"
    );

    let stranger = other.issue_client("carol").write_client(dir.path());
    config.net().client_cert = Some(Box::new(stranger));
    let err = connect_err(&config).await;
    assert!(refused(&err), "{err:?}");
}
