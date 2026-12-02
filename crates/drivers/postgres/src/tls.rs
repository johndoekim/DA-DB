//! TLS 연결 설정: 모드별 검증기와 CA 파일.
//!
//! 암호 구현(`ring`)은 설정마다 직접 넘긴다. 프로세스 전체 기본값(`CryptoProvider::install_default`)은
//! 건드리지 않아 rustls를 쓰는 다른 크레이트와 서로 영향을 주지 않는다. 설정은 연결할 때 만든다.

use std::future::Future;
use std::io;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use dadb_core::{Date, TlsFailure, TlsMode};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{WebPkiServerVerifier, verify_server_cert_signed_by_trust_anchor};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::pem::{self, PemObject as _};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_postgres::Socket;
use tokio_postgres::config::SslMode;
use tokio_postgres::tls::{MakeTlsConnect, TlsConnect};
use tokio_postgres_rustls::MakeRustlsConnect;

/// `tokio-postgres`의 모드. 이 크레이트에는 검증 모드가 없어서 검증 여부는 [`connector`]가 가른다.
pub(crate) fn ssl_mode(mode: &TlsMode) -> SslMode {
    match mode {
        TlsMode::Disable => SslMode::Disable,
        TlsMode::Prefer => SslMode::Prefer,
        TlsMode::Require | TlsMode::VerifyCa { .. } | TlsMode::VerifyFull { .. } => {
            SslMode::Require
        }
    }
}

/// 모드에 맞는 검증기로 TLS 커넥터를 만든다. 취소 요청도 이 커넥터로 보낸다.
///
/// `Disable`이면 `ssl_mode`가 TLS를 쓰지 않게 하므로 검증기는 쓰이지 않는다.
pub(crate) fn connector(mode: &TlsMode) -> Result<MakeRustlsConnect, TlsFailure> {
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
    Ok(MakeRustlsConnect::new(config))
}

/// TLS 핸드셰이크가 어디까지 갔는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Handshake {
    /// 시작하지 않았다. 서버가 TLS를 받지 않았거나 그 전에 실패했다.
    NotStarted,
    /// 시작했지만 마치지 못했다.
    Started,
    /// 마쳤다. 연결이 암호화됐다.
    Done,
}

/// 연결 하나의 핸드셰이크 진행을 기록한다. `tokio-postgres`가 알려 주지 않는 두 가지를 이것으로 안다:
/// 서버가 TLS를 거절했는지(문자열 에러만 준다)와 "가능하면" 연결이 실제로 암호화됐는지.
#[derive(Debug)]
pub(crate) struct HandshakeProgress(AtomicU8);

impl HandshakeProgress {
    pub(crate) fn new() -> Self {
        Self(AtomicU8::new(Handshake::NotStarted as u8))
    }

    pub(crate) fn get(&self) -> Handshake {
        match self.0.load(Ordering::SeqCst) {
            x if x == Handshake::Done as u8 => Handshake::Done,
            x if x == Handshake::Started as u8 => Handshake::Started,
            _ => Handshake::NotStarted,
        }
    }

    fn set(&self, state: Handshake) {
        self.0.store(state as u8, Ordering::SeqCst);
    }
}

/// 핸드셰이크 진행을 기록하는 커넥터. 연결마다 새로 만든다.
pub(crate) struct TrackedConnect {
    inner: MakeRustlsConnect,
    progress: Arc<HandshakeProgress>,
}

impl TrackedConnect {
    pub(crate) fn new(inner: MakeRustlsConnect, progress: Arc<HandshakeProgress>) -> Self {
        Self { inner, progress }
    }
}

/// rustls 커넥터. 스트림 타입과 상관없는 하나의 타입이라 아무 스트림으로나 이름을 붙인다.
type RustlsConnect = <MakeRustlsConnect as MakeTlsConnect<Socket>>::TlsConnect;

/// 본 연결은 직접 맺은 TCP 스트림(`connect_raw`)으로, Unix 소켓은 tokio-postgres의 소켓으로 쓴다.
impl<S> MakeTlsConnect<S> for TrackedConnect
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    type Stream = <MakeRustlsConnect as MakeTlsConnect<S>>::Stream;
    type TlsConnect = TrackedTlsConnect;
    type Error = <MakeRustlsConnect as MakeTlsConnect<S>>::Error;

    /// tokio-postgres는 주소마다 TCP 연결이 되면 이것을 부른다. 앞 주소의 기록(예: 핸드셰이크를 마친
    /// 뒤 인증에 실패)이 다음 주소의 평문 연결에 남지 않게 새로 시작한다.
    fn make_tls_connect(&mut self, domain: &str) -> Result<Self::TlsConnect, Self::Error> {
        self.progress.set(Handshake::NotStarted);
        Ok(TrackedTlsConnect {
            inner: <MakeRustlsConnect as MakeTlsConnect<S>>::make_tls_connect(
                &mut self.inner,
                domain,
            )?,
            progress: Arc::clone(&self.progress),
        })
    }
}

pub(crate) struct TrackedTlsConnect {
    inner: RustlsConnect,
    progress: Arc<HandshakeProgress>,
}

impl<S> TlsConnect<S> for TrackedTlsConnect
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    type Stream = <RustlsConnect as TlsConnect<S>>::Stream;
    type Error = <RustlsConnect as TlsConnect<S>>::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Stream, Self::Error>> + Send>>;

    fn connect(self, stream: S) -> Self::Future {
        self.progress.set(Handshake::Started);
        let progress = self.progress;
        let handshake = self.inner.connect(stream);
        Box::pin(async move {
            let result = handshake.await;
            if result.is_ok() {
                progress.set(Handshake::Done);
            }
            result
        })
    }
}

/// 인증서 검증 실패를 화면이 안내할 갈래로 바꾼다. 안내할 갈래가 없는 rustls 에러는 `None`이다.
pub(crate) fn certificate_failure(err: &rustls::Error, host: &str) -> Option<TlsFailure> {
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
pub(crate) fn other_failure(
    err: impl Into<Box<dyn std::error::Error + Send + Sync>>,
    mode: &TlsMode,
) -> TlsFailure {
    TlsFailure::Other {
        source: err.into(),
        mode: mode.clone(),
    }
}

/// CA 인증서 파일(PEM)을 읽는다. 여러 인증서(중간과 루트를 이어 붙인 묶음)도 모두 읽는다.
pub(crate) fn load_ca_roots(path: &Path) -> Result<RootCertStore, TlsFailure> {
    let failure = |reason: String| TlsFailure::CaFile {
        path: path.to_owned(),
        reason,
    };
    let mut roots = RootCertStore::empty();
    for cert in CertificateDer::pem_file_iter(path).map_err(|err| failure(pem_error_text(&err)))? {
        let cert = cert.map_err(|err| failure(pem_error_text(&err)))?;
        roots.add(cert).map_err(|err| failure(err.to_string()))?;
    }
    if roots.is_empty() {
        return Err(failure("PEM 인증서가 없다".to_owned()));
    }
    Ok(roots)
}

fn pem_error_text(err: &pem::Error) -> String {
    match err {
        pem::Error::Io(io) if io.kind() == io::ErrorKind::NotFound => "파일이 없다".to_owned(),
        other => other.to_string(),
    }
}

/// 인증서를 검증하지 않는 검증기("가능하면", "필수"). 핸드셰이크 서명은 확인한다.
#[derive(Debug)]
struct NoVerification(Arc<CryptoProvider>);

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

    use dadb_core::{TlsFailure, TlsMode};
    use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, KeyPair};
    use tokio_postgres::config::SslMode;

    use super::{
        Handshake, HandshakeProgress, TrackedConnect, certificate_failure, connector,
        load_ca_roots, ssl_mode,
    };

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
            (missing.display().to_string(), "파일이 없다".to_owned())
        );
        for path in [&empty, &der] {
            assert_eq!(
                ca_file_reason(load_ca_roots(path)),
                (path.display().to_string(), "PEM 인증서가 없다".to_owned())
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

    /// tokio-postgres는 호스트의 주소를 차례로 시도하며 주소마다 커넥터를 새로 만든다. 앞 주소에서
    /// 핸드셰이크를 마쳤다가 실패하고 다음 주소에 평문으로 붙으면, 앞 기록이 남아 평문 연결을 TLS로
    /// 알리면 안 된다.
    #[test]
    fn new_address_attempt_resets_handshake_record() {
        use std::sync::Arc;

        use tokio_postgres::Socket;
        use tokio_postgres::tls::MakeTlsConnect;

        let progress = Arc::new(HandshakeProgress::new());
        progress.set(Handshake::Done);
        let mut tracked =
            TrackedConnect::new(connector(&TlsMode::Prefer).unwrap(), Arc::clone(&progress));

        let _attempt =
            MakeTlsConnect::<Socket>::make_tls_connect(&mut tracked, "localhost").unwrap();

        assert_eq!(progress.get(), Handshake::NotStarted);
    }

    #[test]
    fn ssl_mode_follows_tls_mode() {
        let ca_file = std::path::PathBuf::from("ca.pem");

        assert_eq!(ssl_mode(&TlsMode::Disable), SslMode::Disable);
        assert_eq!(ssl_mode(&TlsMode::Prefer), SslMode::Prefer);
        for mode in [
            TlsMode::Require,
            TlsMode::VerifyCa {
                ca_file: ca_file.clone(),
            },
            TlsMode::VerifyFull { ca_file: None },
            TlsMode::VerifyFull {
                ca_file: Some(ca_file.clone()),
            },
        ] {
            assert_eq!(ssl_mode(&mode), SslMode::Require, "{mode:?}");
        }
    }
}
