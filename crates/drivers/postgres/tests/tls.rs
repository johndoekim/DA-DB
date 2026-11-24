//! TLS 모드별 연결과 TLS 연결의 취소.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::Duration;

use common::tls::{ServerCert, TestCa, TlsProtocol, Validity, ssl_in_use, start_tls_postgres};
use common::{backend_pid, cancel_during, connect, first_chunk, observer, start_postgres};
use dadb_core::{ConnectError, Driver, QueryError, TlsFailure, TlsMode};
use dadb_driver_postgres::PostgresDriver;

/// 로드맵 합격 기준: 취소하면 1초 안에 서버에서 쿼리가 멈춘다.
const CANCEL_LIMIT: Duration = Duration::from_secs(1);

/// `localhost`와 `127.0.0.1` 어느 쪽으로 붙어도 이름이 맞는 인증서.
fn local_cert(ca: &TestCa) -> ServerCert {
    ca.issue(&["localhost", "127.0.0.1"], Validity::Current)
}

#[tokio::test(flavor = "multi_thread")]
async fn disable_mode_connects_in_plaintext() {
    let ca = TestCa::new("테스트 CA");
    let (_pg, mut config) = start_tls_postgres(&local_cert(&ca), TlsProtocol::Any).await;
    config.tls = TlsMode::Disable;

    let mut conn = connect(&config).await;

    assert!(!ssl_in_use(&mut *conn).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn prefer_uses_tls_when_server_offers_it() {
    let ca = TestCa::new("테스트 CA");
    let (_pg, config) = start_tls_postgres(&local_cert(&ca), TlsProtocol::Any).await;
    assert_eq!(config.tls, TlsMode::Prefer);

    let mut conn = connect(&config).await;

    assert!(ssl_in_use(&mut *conn).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn prefer_falls_back_to_plaintext_without_server_tls() {
    let (_pg, config) = start_postgres().await;
    assert_eq!(config.tls, TlsMode::Prefer);

    let mut conn = connect(&config).await;

    assert!(!ssl_in_use(&mut *conn).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn require_accepts_self_signed_certificate() {
    let ca = TestCa::new("테스트 CA");
    let (_pg, mut config) = start_tls_postgres(&local_cert(&ca), TlsProtocol::Any).await;
    config.tls = TlsMode::Require;

    let mut conn = connect(&config).await;

    assert!(ssl_in_use(&mut *conn).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn verify_full_with_ca_file_connects() {
    let ca = TestCa::new("테스트 CA");
    let dir = tempfile::tempdir().unwrap();
    let (_pg, mut config) = start_tls_postgres(&local_cert(&ca), TlsProtocol::Any).await;
    config.tls = TlsMode::VerifyFull {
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
    config.tls = TlsMode::VerifyCa {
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
    config.tls = TlsMode::VerifyFull {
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
    config.tls = TlsMode::Require;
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
    assert_eq!(backend_pid(&mut *conn).await, pid);
}
