//! 서버가 클라이언트 인증서를 받은 뒤 까닭을 알리지 않고 끊은 것을 알아본다(#182).

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dadb_core::{ClientCertRefusal, TlsFailure};
use rustls::client::ResolvesClientCert;
use rustls::sign::CertifiedKey;
use rustls::{ClientConfig, SignatureScheme};

/// 클라이언트 인증서를 서버에 내밀었는지의 기록.
///
/// 서버는 인증서를 받지 않으면 TLS 경고로 까닭을 알리고 끊는다. TLS 1.3에서는 그때 우리가 이미 로그인을 보낸 뒤라, 읽지 않은
/// 것을 두고 닫는 서버의 끊김이 경고보다 먼저 닿을 수 있다. 그러면 소켓 에러만 남아 서버에 닿지 못한 것처럼 보인다.
#[derive(Debug, Clone)]
pub struct CertificateOffer(Arc<AtomicBool>);

impl CertificateOffer {
    /// 이 설정으로 맺는 연결이 인증서를 내미는지 지켜본다. 서버가 요구하지 않거나 설정에 인증서가 없으면 내밀지 않는다.
    #[must_use]
    pub fn watch(config: &mut ClientConfig) -> Self {
        let offered = Arc::new(AtomicBool::new(false));
        config.client_auth_cert_resolver = Arc::new(Watched {
            inner: Arc::clone(&config.client_auth_cert_resolver),
            offered: Arc::clone(&offered),
        });
        Self(offered)
    }

    /// 서버의 첫 응답을 받기 전에 난 소켓 에러가, 인증서를 내민 뒤 서버가 끊은 것이면 그 실패.
    #[must_use]
    pub fn closed(&self, err: io::ErrorKind) -> Option<TlsFailure> {
        let closed = matches!(
            err,
            io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::BrokenPipe
                | io::ErrorKind::UnexpectedEof
        );
        (closed && self.0.load(Ordering::SeqCst))
            .then_some(TlsFailure::ClientCertRefused(ClientCertRefusal::Closed))
    }
}

/// 인증서를 고르는 일은 `inner`가 하고, 내밀었는지만 적는다.
#[derive(Debug)]
struct Watched {
    inner: Arc<dyn ResolvesClientCert>,
    offered: Arc<AtomicBool>,
}

impl ResolvesClientCert for Watched {
    fn resolve(
        &self,
        root_hint_subjects: &[&[u8]],
        sigschemes: &[SignatureScheme],
    ) -> Option<Arc<CertifiedKey>> {
        let identity = self.inner.resolve(root_hint_subjects, sigschemes);
        if identity.is_some() {
            self.offered.store(true, Ordering::SeqCst);
        }
        identity
    }

    fn only_raw_public_keys(&self) -> bool {
        self.inner.only_raw_public_keys()
    }

    fn has_certs(&self) -> bool {
        self.inner.has_certs()
    }
}
