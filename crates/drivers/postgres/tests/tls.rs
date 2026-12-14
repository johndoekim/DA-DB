//! TLS 모드별 연결과 TLS 연결의 취소.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::NetConfig as _;

use std::time::Duration;

use common::tls::{ServerCert, TestCa, TlsProtocol, Validity, ssl_in_use, start_tls_postgres};
use common::{backend_pid, cancel_during, connect, first_chunk, observer, start_postgres};
use dadb_core::{
    ConnectError, ConnectionConfig, Driver, Password, QueryError, TlsFailure, TlsMode, Transport,
};
use dadb_driver_postgres::PostgresDriver;

/// 로드맵 합격 기준: 취소하면 1초 안에 서버에서 쿼리가 멈춘다.
const CANCEL_LIMIT: Duration = Duration::from_secs(1);

/// 실패 테스트에 쓰는 비밀번호. TLS 실패는 인증 전에 나므로 서버의 비밀번호와 달라도 된다.
const SECRET: &str = "s3cr3t-tls-pw";

/// 연결이 실패해야 한다. 에러의 `Debug`에 비밀번호가 나오지 않는다.
async fn connect_err(config: &mut ConnectionConfig) -> ConnectError {
    config.net().password = Password::new(SECRET);
    let Err(err) = PostgresDriver.connect(config).await else {
        panic!("연결되면 안 된다");
    };
    let shown = format!("{err:?}");
    assert!(!shown.contains(SECRET), "{shown}");
    err
}

/// `localhost`와 `127.0.0.1` 어느 쪽으로 붙어도 이름이 맞는 인증서.
fn local_cert(ca: &TestCa) -> ServerCert {
    ca.issue(&["localhost", "127.0.0.1"], Validity::Current)
}

#[tokio::test(flavor = "multi_thread")]
async fn disable_mode_connects_in_plaintext() {
    let ca = TestCa::new("테스트 CA");
    let (_pg, mut config) = start_tls_postgres(&local_cert(&ca), TlsProtocol::Any).await;
    config.net().tls = TlsMode::Disable;

    let mut conn = connect(&config).await;

    assert!(!ssl_in_use(&mut *conn).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn prefer_uses_tls_when_server_offers_it() {
    let ca = TestCa::new("테스트 CA");
    let (_pg, config) = start_tls_postgres(&local_cert(&ca), TlsProtocol::Any).await;
    assert_eq!(config.net_ref().tls, TlsMode::Prefer);

    let mut conn = connect(&config).await;

    assert!(ssl_in_use(&mut *conn).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn prefer_falls_back_to_plaintext_without_server_tls() {
    let (_pg, config) = start_postgres().await;
    assert_eq!(config.net_ref().tls, TlsMode::Prefer);

    let mut conn = connect(&config).await;

    assert!(!ssl_in_use(&mut *conn).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn require_accepts_self_signed_certificate() {
    let ca = TestCa::new("테스트 CA");
    let (_pg, mut config) = start_tls_postgres(&local_cert(&ca), TlsProtocol::Any).await;
    config.net().tls = TlsMode::Require;

    let mut conn = connect(&config).await;

    assert!(ssl_in_use(&mut *conn).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn verify_full_with_ca_file_connects() {
    let ca = TestCa::new("테스트 CA");
    let dir = tempfile::tempdir().unwrap();
    let (_pg, mut config) = start_tls_postgres(&local_cert(&ca), TlsProtocol::Any).await;
    config.net().tls = TlsMode::VerifyFull {
        ca_file: Some(ca.write_pem(dir.path())),
    };

    let mut conn = connect(&config).await;

    assert!(ssl_in_use(&mut *conn).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn verify_ca_accepts_other_name_with_ca_file() {
    let ca = TestCa::new("테스트 CA");
    let dir = tempfile::tempdir().unwrap();
    let cert = ca.issue(&["db.example.test"], Validity::Current);
    let (_pg, mut config) = start_tls_postgres(&cert, TlsProtocol::Any).await;
    config.net().tls = TlsMode::VerifyCa {
        ca_file: ca.write_pem(dir.path()),
    };

    let mut conn = connect(&config).await;

    assert!(ssl_in_use(&mut *conn).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_ca_file_is_ca_file_error() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("없는 CA.pem");
    let (_pg, mut config) = start_postgres().await;
    config.net().tls = TlsMode::VerifyFull {
        ca_file: Some(missing.clone()),
    };

    let result = PostgresDriver.connect(&config).await;

    match result {
        Err(ConnectError::Tls(TlsFailure::CaFile { path, .. })) => assert_eq!(path, missing),
        Err(other) => panic!("CA 파일 실패여야 한다: {other:?}"),
        Ok(_) => panic!("연결되면 안 된다"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_works_over_tls() {
    let ca = TestCa::new("테스트 CA");
    let (_pg, mut config) = start_tls_postgres(&local_cert(&ca), TlsProtocol::Any).await;
    config.net().tls = TlsMode::Require;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    assert!(ssl_in_use(&mut *conn).await);
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();

    let (result, took) = cancel_during(
        first_chunk(&mut *conn, "SELECT pg_sleep(60)"),
        &*cancel,
        &observer,
        pid,
    )
    .await;

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    assert!(took < CANCEL_LIMIT, "{took:?}");
    cancel.reset();
    assert_eq!(backend_pid(&mut *conn).await, pid);
}

#[tokio::test(flavor = "multi_thread")]
async fn require_fails_when_server_has_no_tls() {
    let (_pg, mut config) = start_postgres().await;
    config.net().tls = TlsMode::Require;

    let err = connect_err(&mut config).await;

    assert!(
        matches!(err, ConnectError::Tls(TlsFailure::ServerRefused)),
        "{err:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn verify_full_without_ca_file_rejects_unknown_issuer() {
    let ca = TestCa::new("테스트 CA");
    let (_pg, mut config) = start_tls_postgres(&local_cert(&ca), TlsProtocol::Any).await;
    config.net().tls = TlsMode::VerifyFull { ca_file: None };

    let err = connect_err(&mut config).await;

    assert!(
        matches!(err, ConnectError::Tls(TlsFailure::UnknownIssuer)),
        "{err:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn verify_full_rejects_other_name() {
    let ca = TestCa::new("테스트 CA");
    let dir = tempfile::tempdir().unwrap();
    let cert = ca.issue(&["db.example.test"], Validity::Current);
    let (_pg, mut config) = start_tls_postgres(&cert, TlsProtocol::Any).await;
    config.net().tls = TlsMode::VerifyFull {
        ca_file: Some(ca.write_pem(dir.path())),
    };
    let host = config.net_ref().host.clone();

    let err = connect_err(&mut config).await;

    match err {
        ConnectError::Tls(TlsFailure::NameMismatch {
            host: shown,
            presented,
        }) => {
            assert_eq!(shown, host);
            assert!(
                presented.iter().any(|name| name == "db.example.test"),
                "{presented:?}"
            );
        }
        other => panic!("이름 불일치여야 한다: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn verify_full_rejects_expired_certificate() {
    let ca = TestCa::new("테스트 CA");
    let dir = tempfile::tempdir().unwrap();
    let cert = ca.issue(&["localhost", "127.0.0.1"], Validity::Expired);
    let (_pg, mut config) = start_tls_postgres(&cert, TlsProtocol::Any).await;
    config.net().tls = TlsMode::VerifyFull {
        ca_file: Some(ca.write_pem(dir.path())),
    };

    let err = connect_err(&mut config).await;

    assert!(
        matches!(
            err,
            ConnectError::Tls(TlsFailure::Expired { not_after: Some(_) })
        ),
        "{err:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn verify_ca_rejects_certificate_from_other_ca() {
    let ca = TestCa::new("테스트 CA");
    let other = TestCa::new("다른 CA");
    let dir = tempfile::tempdir().unwrap();
    let (_pg, mut config) = start_tls_postgres(&local_cert(&ca), TlsProtocol::Any).await;
    config.net().tls = TlsMode::VerifyCa {
        ca_file: other.write_pem(dir.path()),
    };

    let err = connect_err(&mut config).await;

    assert!(
        matches!(err, ConnectError::Tls(TlsFailure::UnknownIssuer)),
        "{err:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn verify_full_accepts_ip_address_in_certificate() {
    let ca = TestCa::new("테스트 CA");
    let dir = tempfile::tempdir().unwrap();
    let cert = ca.issue(&["127.0.0.1"], Validity::Current);
    let (_pg, mut config) = start_tls_postgres(&cert, TlsProtocol::Any).await;
    config.net().host = "127.0.0.1".into();
    config.net().tls = TlsMode::VerifyFull {
        ca_file: Some(ca.write_pem(dir.path())),
    };

    let mut conn = connect(&config).await;

    assert!(ssl_in_use(&mut *conn).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn tls12_only_server_is_accepted() {
    let ca = TestCa::new("테스트 CA");
    let (_pg, mut config) = start_tls_postgres(&local_cert(&ca), TlsProtocol::Tls12Only).await;
    config.net().tls = TlsMode::Require;

    let mut conn = connect(&config).await;

    assert!(ssl_in_use(&mut *conn).await);
    assert_eq!(conn.transport(), Transport::Tls);
}

#[tokio::test(flavor = "multi_thread")]
async fn transport_reports_actual_encryption() {
    let ca = TestCa::new("테스트 CA");
    let (_tls_pg, mut tls_config) = start_tls_postgres(&local_cert(&ca), TlsProtocol::Any).await;
    let (_plain_pg, plain_config) = start_postgres().await;

    assert_eq!(connect(&tls_config).await.transport(), Transport::Tls);
    assert_eq!(connect(&plain_config).await.transport(), Transport::Plain);
    tls_config.net().tls = TlsMode::Disable;
    assert_eq!(connect(&tls_config).await.transport(), Transport::Plain);
}
