//! 클라이언트 인증서를 받은 뒤 까닭을 알리지 않고 끊는 서버(#182). 실제 서버는 경고를 보내고 끊지만, 끊김이 먼저 닿으면
//! 드라이버가 보는 것은 이것과 같다. TLS 앞의 인사는 DB마다 다르다.

use std::sync::Arc;

use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::WebPkiClientVerifier;
use rustls::{RootCertStore, ServerConfig};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

/// TLS로 바꾸기 앞뒤에 주고받을 것.
pub struct Script {
    /// 연결되자마자 보내는 인사.
    pub greeting: Vec<u8>,
    /// TLS를 쓰자는 요청의 길이.
    pub request: usize,
    /// 요청에 하는 답.
    pub accept: Vec<u8>,
    /// 로그인을 받고 하는 답. 비어 있으면 답하지 않고 끊는다. 있으면 다음 요청까지 받고 끊는다.
    pub answer: Vec<u8>,
}

/// 연결 하나를 받아 `script`대로 하고 끊는 서버를 띄우고 포트를 돌려준다. `ca`(PEM)가 서명한 클라이언트 인증서를 요구한다.
pub async fn cut_off(script: Script, certificate: &str, key: &str, ca: &str) -> u16 {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from_pem_slice(ca.as_bytes()).expect("CA 인증서를 읽어야 한다"))
        .expect("CA 인증서를 써야 한다");
    let verifier =
        WebPkiClientVerifier::builder_with_provider(Arc::new(roots), Arc::clone(&provider))
            .build()
            .expect("검증기를 만들어야 한다");
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("TLS 버전이 맞아야 한다")
        .with_client_cert_verifier(verifier)
        .with_single_cert(
            vec![
                CertificateDer::from_pem_slice(certificate.as_bytes())
                    .expect("서버 인증서를 읽어야 한다"),
            ],
            PrivateKeyDer::from_pem_slice(key.as_bytes()).expect("서버 키를 읽어야 한다"),
        )
        .expect("서버 인증서를 써야 한다");
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("포트를 열어야 한다");
    let port = listener.local_addr().expect("연 포트를 알아야 한다").port();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("연결을 받아야 한다");
        let mut request = vec![0; script.request];
        stream
            .write_all(&script.greeting)
            .await
            .expect("인사를 보내야 한다");
        stream
            .read_exact(&mut request)
            .await
            .expect("TLS 요청을 받아야 한다");
        stream
            .write_all(&script.accept)
            .await
            .expect("TLS 요청에 답해야 한다");
        let mut tls = TlsAcceptor::from(Arc::new(config))
            .accept(stream)
            .await
            .expect("핸드셰이크를 마쳐야 한다");
        let mut login = [0; 1024];
        let _login = tls.read(&mut login).await.expect("로그인을 받아야 한다");
        if !script.answer.is_empty() {
            tls.write_all(&script.answer).await.expect("답해야 한다");
            tls.flush().await.expect("답을 보내야 한다");
            let _next = tls.read(&mut login).await.expect("다음 요청을 받아야 한다");
        }
    });
    port
}
