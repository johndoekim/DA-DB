//! TLS 설정: 모드별 검증기, CA 파일, rustls 에러를 화면이 안내할 갈래로 바꾸기.
//!
//! 암호 구현(`ring`)은 설정마다 직접 넘긴다. 프로세스 전체 기본값(`CryptoProvider::install_default`)은
//! 건드리지 않아 rustls를 쓰는 다른 크레이트와 서로 영향을 주지 않는다. 설정은 연결할 때 만든다.

use std::io;
use std::path::Path;
use std::sync::Arc;

use dadb_core::{Date, TlsFailure, TlsMode, tr, tr_format};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{WebPkiServerVerifier, verify_server_cert_signed_by_trust_anchor};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::pem::{self, PemObject as _};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
};

/// 모드에 맞는 검증기로 rustls 설정을 만든다. 드라이버는 본 연결과 취소 연결에 같은 설정을 쓴다.
///
/// `Disable`에도 만들 수 있다(검증하지 않는 설정이다). TLS를 쓰지 않는 것은 드라이버가 정한다.
///
/// # Errors
///
/// CA 파일을 읽지 못하거나 검증기를 만들지 못하면 [`TlsFailure`].
pub fn client_config(mode: &TlsMode) -> Result<ClientConfig, TlsFailure> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier: Arc<dyn ServerCertVerifier> = match mode {
        TlsMode::Disable | TlsMode::Prefer | TlsMode::Require => {
            Arc::new(NoVerification(Arc::clone(&provider)))
        }
        TlsMode::VerifyCa { ca_file } => Arc::new(CaChainOnly {
            roots: Arc::new(load_ca_roots(ca_file)?),
            provider: Arc::clone(&provider),
        }),
        TlsMode::VerifyFull {
            ca_file: Some(ca_file),
        } => WebPkiServerVerifier::builder_with_provider(
            Arc::new(load_ca_roots(ca_file)?),
            Arc::clone(&provider),
        )
        .build()
        .map_err(|err| other_failure(err, mode))?,
        TlsMode::VerifyFull { ca_file: None } => Arc::new(
            rustls_platform_verifier::Verifier::new(Arc::clone(&provider))
                .map_err(|err| other_failure(err, mode))?,
        ),
    };
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| other_failure(err, mode))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    Ok(config)
}

/// 인증서 검증 실패를 화면이 안내할 갈래로 바꾼다. 안내할 갈래가 없는 rustls 에러는 `None`이다.
#[must_use]
pub fn certificate_failure(err: &rustls::Error, host: &str) -> Option<TlsFailure> {
    let rustls::Error::InvalidCertificate(cert) = err else {
        return None;
    };
    let name_mismatch = |presented: &[String]| TlsFailure::NameMismatch {
        host: host.to_owned(),
        presented: presented
            .iter()
            .filter_map(|name| presented_name(name))
            .collect(),
    };
    Some(match cert {
        CertificateError::UnknownIssuer => TlsFailure::UnknownIssuer,
        CertificateError::NotValidForName => name_mismatch(&[]),
        CertificateError::NotValidForNameContext { presented, .. } => name_mismatch(presented),
        CertificateError::Expired => TlsFailure::Expired { not_after: None },
        CertificateError::ExpiredContext { not_after, .. } => TlsFailure::Expired {
            not_after: Some(utc_date(*not_after)),
        },
        CertificateError::NotValidYet => TlsFailure::NotYetValid { not_before: None },
        CertificateError::NotValidYetContext { not_before, .. } => TlsFailure::NotYetValid {
            not_before: Some(utc_date(*not_before)),
        },
        CertificateError::Revoked => TlsFailure::Revoked,
        _ => return None,
    })
}

/// 인증서의 이름 하나를 화면에 보일 모양으로 바꾼다. rustls는 `DnsName("db.example.com")`,
/// `IpAddress(10.0.0.5)`처럼 `Debug` 모양으로 준다. 호스트와 견줄 수 없는 이름(디렉터리 이름 등)은 뺀다.
fn presented_name(text: &str) -> Option<String> {
    let name = text
        .strip_prefix("DnsName(\"")
        .and_then(|rest| rest.strip_suffix("\")"))
        .or_else(|| {
            text.strip_prefix("IpAddress(")
                .and_then(|rest| rest.strip_suffix(')'))
        })?;
    Some(name.to_owned())
}

/// 그 시각의 날짜(UTC).
fn utc_date(time: UnixTime) -> Date {
    const SECONDS_PER_DAY: u64 = 86_400;
    Date::from_days(i32::try_from(time.as_secs() / SECONDS_PER_DAY).unwrap_or(i32::MAX))
}

/// 그 밖의 TLS 실패. 화면이 안내를 고를 수 있게 연결에 쓴 모드를 함께 담는다.
#[must_use]
pub fn other_failure(
    err: impl Into<Box<dyn std::error::Error + Send + Sync>>,
    mode: &TlsMode,
) -> TlsFailure {
    TlsFailure::Other {
        source: err.into(),
        mode: mode.clone(),
    }
}

/// CA 인증서 파일(PEM)을 읽는다. 여러 인증서(중간과 루트를 이어 붙인 묶음)도 모두 읽는다.
///
/// 묶음에 rustls가 받지 못하는 인증서가 있으면 libpq처럼 건너뛰고 나머지로 검증한다. 건너뛴 것이 바로 서버의
/// CA였다면 핸드셰이크에서 "발급 기관을 모른다"로 실패한다.
///
/// # Errors
///
/// 파일이 없거나, PEM이 깨졌거나, 받을 수 있는 인증서가 하나도 없으면 [`TlsFailure::CaFile`].
pub fn load_ca_roots(path: &Path) -> Result<RootCertStore, TlsFailure> {
    let failure = |reason: String| TlsFailure::CaFile {
        path: path.to_owned(),
        reason,
    };
    let certs = CertificateDer::pem_file_iter(path)
        .map_err(|err| failure(pem_error_text(&err)))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| failure(pem_error_text(&err)))?;
    if certs.is_empty() {
        return Err(failure(
            tr!("PEM 인증서가 없습니다", "There is no PEM certificate").to_owned(),
        ));
    }
    let mut roots = RootCertStore::empty();
    let (_, skipped) = roots.add_parsable_certificates(certs);
    if roots.is_empty() {
        return Err(failure(tr_format!(
            "읽을 수 있는 인증서가 없습니다(읽지 못한 인증서 {skipped}개)",
            "There is no readable certificate (could not read {skipped})"
        )));
    }
    Ok(roots)
}

fn pem_error_text(err: &pem::Error) -> String {
    match err {
        pem::Error::Io(io) if io.kind() == io::ErrorKind::NotFound => {
            tr!("파일이 없습니다", "The file does not exist").to_owned()
        }
        other => other.to_string(),
    }
}

/// 인증서를 검증하지 않는 검증기("가능하면", "필수").
///
/// 핸드셰이크 서명은 확인한다. 그래야 남의 인증서를 내미는 서버를 거른다(PostgreSQL의 채널 바인딩이 인증서에 기댄다). 다만
/// 인증서를 해석하지 못하면 확인하지 않는다. SQL Server가 스스로 만드는 인증서는 X.509 v1이라 `webpki`가 읽지 못한다(#76).
#[derive(Debug)]
struct NoVerification(Arc<CryptoProvider>);

/// 서명을 확인할 수 있는 인증서인지.
fn is_readable(cert: &CertificateDer<'_>) -> bool {
    ParsedCertificate::try_from(cert).is_ok()
}

impl ServerCertVerifier for NoVerification {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        if !is_readable(cert) {
            return Ok(HandshakeSignatureValid::assertion());
        }
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        if !is_readable(cert) {
            return Ok(HandshakeSignatureValid::assertion());
        }
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// CA 체인과 유효 기간만 검증하고 호스트 이름은 보지 않는 검증기("인증서 검증(CA만)").
#[derive(Debug)]
struct CaChainOnly {
    roots: Arc<RootCertStore>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for CaChainOnly {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let cert = ParsedCertificate::try_from(end_entity)?;
        verify_server_cert_signed_by_trust_anchor(
            &cert,
            &self.roots,
            intermediates,
            now,
            self.provider.signature_verification_algorithms.all,
        )?;
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;

    use dadb_core::{TlsFailure, TlsMode};
    use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, KeyPair};
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
    use rustls::server::{ClientHello, ResolvesServerCert};
    use rustls::sign::CertifiedKey;
    use rustls::version::{TLS12, TLS13};
    use rustls::{
        CertificateError, ClientConnection, ServerConfig, ServerConnection,
        SupportedProtocolVersion,
    };

    use super::{certificate_failure, client_config, load_ca_roots};

    fn ca_certificate(name: &str) -> rcgen::Certificate {
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.distinguished_name.push(DnType::CommonName, name);
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.self_signed(&KeyPair::generate().unwrap()).unwrap()
    }

    fn ca_file_reason(result: Result<rustls::RootCertStore, TlsFailure>) -> (String, String) {
        match result {
            Err(TlsFailure::CaFile { path, reason }) => (path.display().to_string(), reason),
            other => panic!("CA 파일 실패여야 한다: {other:?}"),
        }
    }

    #[test]
    fn ca_file_errors_name_the_problem() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("없는 파일.pem");
        let empty = dir.path().join("empty.pem");
        let der = dir.path().join("ca.der");
        fs::write(&empty, "").unwrap();
        fs::write(&der, ca_certificate("DER CA").der().as_ref()).unwrap();

        assert_eq!(
            ca_file_reason(load_ca_roots(&missing)),
            (missing.display().to_string(), "파일이 없습니다".to_owned())
        );
        for path in [&empty, &der] {
            assert_eq!(
                ca_file_reason(load_ca_roots(path)),
                (
                    path.display().to_string(),
                    "PEM 인증서가 없습니다".to_owned()
                )
            );
        }
    }

    #[test]
    fn ca_file_with_several_certificates_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("bundle.pem");
        let text = format!(
            "{}{}",
            ca_certificate("중간 CA").pem(),
            ca_certificate("루트 CA").pem()
        );
        fs::write(&bundle, text).unwrap();

        assert_eq!(load_ca_roots(&bundle).unwrap().len(), 2);
    }

    /// base64는 맞지만 인증서가 아닌 블록. PEM으로는 읽히고 rustls가 받지 못한다.
    const NOT_A_CERTIFICATE: &str =
        "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";

    /// libpq처럼 읽지 못하는 인증서는 건너뛰고 나머지로 검증한다.
    #[test]
    fn bundle_skips_unparsable_certificates() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("bundle.pem");
        let text = format!("{NOT_A_CERTIFICATE}{}", ca_certificate("루트 CA").pem());
        fs::write(&bundle, text).unwrap();

        assert_eq!(load_ca_roots(&bundle).unwrap().len(), 1);
    }

    #[test]
    fn bundle_without_usable_certificate_fails() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("bundle.pem");
        fs::write(&bundle, NOT_A_CERTIFICATE).unwrap();

        let (_, reason) = ca_file_reason(load_ca_roots(&bundle));

        assert!(
            reason.contains("읽을 수 있는 인증서가 없습니다"),
            "{reason}"
        );
        assert!(reason.contains("1개"), "{reason}");
    }

    #[test]
    fn certificate_errors_map_to_failures() {
        use std::time::Duration;

        use dadb_core::Date;
        use rustls::CertificateError as E;
        use rustls::pki_types::{ServerName, UnixTime};

        let failure =
            |err: E| certificate_failure(&rustls::Error::InvalidCertificate(err), "10.0.0.5");
        let day = |y, m, d| Date::from_ymd(y, m, d).unwrap();
        // 그날 01:00(UTC). 날짜로 바꿀 때 시각을 버리는지 본다.
        let at = |date: Date| {
            UnixTime::since_unix_epoch(Duration::from_secs(
                u64::try_from(date.days()).unwrap() * 86_400 + 3_600,
            ))
        };

        assert!(matches!(
            failure(E::UnknownIssuer),
            Some(TlsFailure::UnknownIssuer)
        ));
        match failure(E::NotValidForNameContext {
            expected: ServerName::try_from("10.0.0.5").unwrap(),
            // rustls(webpki)가 주는 모양 그대로다. 화면에는 이름만 보인다.
            presented: vec![
                r#"DnsName("db.example.test")"#.into(),
                "IpAddress(10.0.0.6)".into(),
                "DirectoryName".into(),
            ],
        }) {
            Some(TlsFailure::NameMismatch { host, presented }) => {
                assert_eq!(host, "10.0.0.5");
                assert_eq!(presented, ["db.example.test", "10.0.0.6"]);
            }
            other => panic!("{other:?}"),
        }
        match failure(E::NotValidForName) {
            Some(TlsFailure::NameMismatch { host, presented }) => {
                assert_eq!(host, "10.0.0.5");
                assert_eq!(presented, [] as [String; 0]);
            }
            other => panic!("{other:?}"),
        }
        match failure(E::ExpiredContext {
            time: at(day(2025, 4, 1)),
            not_after: at(day(2025, 3, 1)),
        }) {
            Some(TlsFailure::Expired { not_after }) => {
                assert_eq!(not_after, Some(day(2025, 3, 1)));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            failure(E::Expired),
            Some(TlsFailure::Expired { not_after: None })
        ));
        match failure(E::NotValidYetContext {
            time: at(day(2025, 3, 1)),
            not_before: at(day(2025, 4, 1)),
        }) {
            Some(TlsFailure::NotYetValid { not_before }) => {
                assert_eq!(not_before, Some(day(2025, 4, 1)));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            failure(E::NotValidYet),
            Some(TlsFailure::NotYetValid { not_before: None })
        ));
        assert!(matches!(failure(E::Revoked), Some(TlsFailure::Revoked)));
        assert!(failure(E::BadSignature).is_none());
        assert!(certificate_failure(&rustls::Error::General("x".into()), "h").is_none());
    }

    /// 서버가 인증서 하나만 내민다. 열쇠가 인증서의 것인지 보지 않는다.
    #[derive(Debug)]
    struct Presents(Arc<CertifiedKey>);

    impl ResolvesServerCert for Presents {
        fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
            Some(Arc::clone(&self.0))
        }
    }

    /// `certificate`를 내밀고 `key`로 서명하는 서버와 핸드셰이크한다.
    fn handshake(
        version: &'static SupportedProtocolVersion,
        certificate: CertificateDer<'static>,
        key: &KeyPair,
    ) -> Result<(), rustls::Error> {
        let provider = rustls::crypto::ring::default_provider();
        let key = provider
            .key_provider
            .load_private_key(PrivateKeyDer::try_from(key.serialize_der()).unwrap())
            .unwrap();
        let presented = Arc::new(CertifiedKey::new(vec![certificate], key));
        let server_config = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[version])
            .unwrap()
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(Presents(presented)));
        let client_config = client_config(&TlsMode::Require).unwrap();
        let name = ServerName::try_from("db.example.test").unwrap();
        let mut client = ClientConnection::new(Arc::new(client_config), name).unwrap();
        let mut server = ServerConnection::new(Arc::new(server_config)).unwrap();
        while client.is_handshaking() {
            let mut bytes = Vec::new();
            client.write_tls(&mut bytes).unwrap();
            server.read_tls(&mut bytes.as_slice()).unwrap();
            server.process_new_packets()?;
            let mut bytes = Vec::new();
            server.write_tls(&mut bytes).unwrap();
            client.read_tls(&mut bytes.as_slice()).unwrap();
            client.process_new_packets()?;
        }
        Ok(())
    }

    /// 인증서를 검증하지 않는 모드도 남의 인증서를 내미는 서버는 거른다. 해석하지 못하는 인증서(SQL Server의 X.509 v1)는
    /// 서명을 확인할 수 없어 그대로 받는다.
    #[test]
    fn unverified_mode_still_checks_key_ownership() {
        let own = KeyPair::generate().unwrap();
        let other = KeyPair::generate().unwrap();
        let params = CertificateParams::new(vec!["db.example.test".to_owned()]).unwrap();
        let certificate = params.self_signed(&own).unwrap().der().clone();
        let unreadable = CertificateDer::from(vec![0x30, 0x00]);

        for version in [&TLS12, &TLS13] {
            handshake(version, certificate.clone(), &own).unwrap();
            let stolen = handshake(version, certificate.clone(), &other);
            assert!(
                matches!(
                    stolen,
                    Err(rustls::Error::InvalidCertificate(
                        CertificateError::BadSignature
                    ))
                ),
                "{stolen:?}"
            );
            handshake(version, unreadable.clone(), &other).unwrap();
        }
    }

    #[test]
    fn config_is_built_for_modes_without_files() {
        for mode in [
            TlsMode::Disable,
            TlsMode::Prefer,
            TlsMode::Require,
            TlsMode::VerifyFull { ca_file: None },
        ] {
            assert!(client_config(&mode).is_ok(), "{mode:?}");
        }
        let missing = TlsMode::VerifyCa {
            ca_file: "없는 파일.pem".into(),
        };
        assert!(matches!(
            client_config(&missing),
            Err(TlsFailure::CaFile { .. })
        ));
    }
}
