//! TLS 연결 설정: 모드별 검증기와 CA 파일.
//!
//! 암호 구현(`ring`)은 설정마다 직접 넘긴다. 프로세스 전체 기본값(`CryptoProvider::install_default`)은
//! 건드리지 않아 rustls를 쓰는 다른 크레이트와 서로 영향을 주지 않는다. 설정은 연결할 때 만든다.

use std::io;
use std::path::Path;
use std::sync::Arc;

use dadb_core::{TlsFailure, TlsMode};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{WebPkiServerVerifier, verify_server_cert_signed_by_trust_anchor};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::pem::{self, PemObject as _};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use tokio_postgres::config::SslMode;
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
        .map_err(|err| TlsFailure::Other(Box::new(err)))?,
        TlsMode::VerifyFull { ca_file: None } => Arc::new(
            rustls_platform_verifier::Verifier::new(Arc::clone(&provider))
                .map_err(|err| TlsFailure::Other(Box::new(err)))?,
        ),
    };
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| TlsFailure::Other(Box::new(err)))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    Ok(MakeRustlsConnect::new(config))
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

    use super::{load_ca_roots, ssl_mode};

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
