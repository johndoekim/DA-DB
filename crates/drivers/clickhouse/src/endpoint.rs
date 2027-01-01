//! 서버까지 가는 연결을 연다. HTTP는 요청마다 연결이 바뀔 수 있어, 처음 연결한 곳과 암호화 여부를 기억해 같은 곳으로 다시
//! 연다.
//!
//! `ClickHouse`는 평문 포트(8123)와 TLS 포트(8443)가 따로다. 한 포트에서 TLS를 쓸지 물어볼 수 없으므로 "가능하면"은
//! TLS로 먼저 말을 걸고, 서버가 알아듣지 못하면 평문으로 다시 연결한다.
//!
//! 평문 포트의 서버가 알아듣지 못했다고 답하지 않을 때가 있다. TLS의 첫 메시지에는 무작위 바이트가 있는데, 공백과 줄바꿈이
//! 우연히 HTTP 요청 줄처럼 놓이면 25.8은 이것을 덜 온 요청으로 읽고 나머지를 기다린다(쉰 번에 한 번쯤). 그래서 답이 없으면
//! 연결을 하나 더 열어 다른 무작위 바이트로 다시 말을 건다.

use std::io;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use dadb_core::{BoxError, ConnectError, NetworkTarget, Route, TlsFailure, TlsMode, Transport, tr};
use dadb_driver_net::{
    CancelRoute, CertificateOffer, NetStream, Stream, certificate_failure, client_config, dial,
    other_failure,
};
use rustls::ClientConfig;
use rustls::pki_types::ServerName;
use tokio_rustls::TlsConnector;

use crate::error::unreachable;

/// TLS로 말을 건 뒤 이만큼 답이 없으면 하나 더 건다. 멀리 있는 서버도 보통 이 안에 답하고, 두 번째의 답을 연결 제한(10초)
/// 안에 받을 수 있다.
const SILENCE: Duration = Duration::from_secs(2);

/// 연결한 곳.
#[derive(Debug, Clone)]
pub(crate) struct Endpoint {
    host: String,
    route: CancelRoute,
    /// 암호화하는 연결이면 그 설정. 평문이면 `None`이다.
    tls: Option<Arc<ClientConfig>>,
}

/// 처음 연 연결.
pub(crate) struct Opened {
    pub stream: Stream,
    pub endpoint: Endpoint,
    /// 클라이언트 인증서를 내밀었는지의 기록. 평문이면 `None`이다.
    pub offer: Option<CertificateOffer>,
}

/// TLS로 연결하지 못했다.
enum TlsProblem {
    /// 서버가 TLS로 말하지 않는다.
    NotSpoken,
    Failed(TlsFailure),
}

/// `target`에 연결한다. TLS 설정(CA 파일, 클라이언트 인증서)은 서버에 닿기 전에 한 번만 읽는다. 시간 제한은 부르는 쪽이 건다.
pub(crate) async fn open(target: &NetworkTarget) -> Result<Opened, ConnectError> {
    if matches!(target.route, Route::Direct) && target.host.starts_with('/') {
        return Err(unreachable(tr!(
            "ClickHouse 드라이버는 소켓 경로를 쓰지 않습니다(TCP 호스트를 입력하세요)",
            "The ClickHouse driver does not support socket paths (enter a TCP host)"
        )));
    }
    let tls = match &target.tls {
        TlsMode::Disable => None,
        mode => Some(
            client_config(mode, target.client_cert.as_deref())
                .await
                .map_err(ConnectError::Tls)?,
        ),
    };
    let (stream, route) = dial(target).await?;
    let plain = |stream, route| Opened {
        stream: Stream::Plain(stream),
        endpoint: Endpoint {
            host: target.host.clone(),
            route,
            tls: None,
        },
        offer: None,
    };
    let Some(mut tls) = tls else {
        return Ok(plain(stream, route));
    };
    let offer = CertificateOffer::watch(&mut tls);
    let tls = Arc::new(tls);
    let speak = |stream| handshake(stream, &target.host, &tls, &target.tls, &offer);
    match ask_twice(stream, &route, speak).await {
        Ok(stream) => Ok(Opened {
            stream,
            endpoint: Endpoint {
                host: target.host.clone(),
                route,
                tls: Some(tls),
            },
            offer: Some(offer),
        }),
        Err(TlsProblem::NotSpoken) if target.tls == TlsMode::Prefer => {
            let stream = route.reopen().await.map_err(unreachable)?;
            Ok(plain(stream, route))
        }
        Err(TlsProblem::NotSpoken) => Err(ConnectError::Tls(TlsFailure::ServerRefused)),
        Err(TlsProblem::Failed(failure)) => Err(ConnectError::Tls(failure)),
    }
}

impl Endpoint {
    pub(crate) fn host(&self) -> &str {
        &self.host
    }

    pub(crate) fn transport(&self) -> Transport {
        if self.tls.is_some() {
            Transport::Tls
        } else {
            Transport::Plain
        }
    }

    /// 같은 서버로 다시 연결한다.
    pub(crate) async fn reopen(&self) -> Result<Stream, BoxError> {
        self.secure(self.route.reopen().await?).await
    }

    /// 취소를 보낼 연결을 연다.
    pub(crate) async fn open_cancel(&self) -> Result<Stream, BoxError> {
        self.secure(self.route.open().await?).await
    }

    async fn secure(&self, stream: NetStream) -> Result<Stream, BoxError> {
        let Some(tls) = &self.tls else {
            return Ok(Stream::Plain(stream));
        };
        let name = ServerName::try_from(self.host.clone())?;
        let stream = TlsConnector::from(Arc::clone(tls))
            .connect(name, stream)
            .await?;
        Ok(Stream::Tls(Box::new(stream)))
    }
}

/// `first`에 말을 걸고, 답이 없으면 연결을 하나 더 열어 다시 건다. 느린 서버일 수도 있으므로 처음 것을 버리지 않고 먼저 온
/// 답을 쓴다.
async fn ask_twice<T, F>(
    first: NetStream,
    route: &CancelRoute,
    speak: impl Fn(NetStream) -> F,
) -> Result<T, TlsProblem>
where
    F: Future<Output = Result<T, TlsProblem>>,
{
    let mut first = pin!(speak(first));
    if let Ok(answer) = tokio::time::timeout(SILENCE, &mut first).await {
        return answer;
    }
    let second = async {
        match route.reopen().await {
            Ok(stream) => speak(stream).await,
            // 하나 더 열지 못한 것은 서버의 답이 아니다. 처음 것을 계속 기다린다.
            Err(_) => std::future::pending().await,
        }
    };
    tokio::select! {
        biased;
        answer = first => answer,
        answer = second => answer,
    }
}

async fn handshake(
    stream: NetStream,
    host: &str,
    tls: &Arc<ClientConfig>,
    mode: &TlsMode,
    offer: &CertificateOffer,
) -> Result<Stream, TlsProblem> {
    let name = ServerName::try_from(host.to_owned())
        .map_err(|err| TlsProblem::Failed(other_failure(err, mode)))?;
    match TlsConnector::from(Arc::clone(tls))
        .connect(name, stream)
        .await
    {
        Ok(stream) => Ok(Stream::Tls(Box::new(stream))),
        Err(err) => Err(problem(&err, host, mode, offer)),
    }
}

/// 핸드셰이크가 실패한 까닭. 평문 HTTP 서버는 "400 Bad Request"로 답하거나 그냥 끊는다.
fn problem(err: &io::Error, host: &str, mode: &TlsMode, offer: &CertificateOffer) -> TlsProblem {
    let tls = err
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>());
    if matches!(tls, Some(rustls::Error::InvalidMessage(_))) {
        return TlsProblem::NotSpoken;
    }
    if let Some(failure) = tls.and_then(|tls| certificate_failure(tls, host)) {
        return TlsProblem::Failed(failure);
    }
    if let Some(failure) = offer.closed(err.kind()) {
        return TlsProblem::Failed(failure);
    }
    let closed = matches!(
        err.kind(),
        io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe
    );
    if closed {
        TlsProblem::NotSpoken
    } else {
        TlsProblem::Failed(other_failure(err.to_string(), mode))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use dadb_core::{
        ConnectError, LoginMethod, NetworkTarget, Password, Route, SshFailure, TlsFailure, TlsMode,
        Transport, Tunnel, TunnelStream,
    };
    use rustls::ServerConfig;
    use rustls::pki_types::PrivatePkcs8KeyDer;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream};
    use tokio::time::Instant;
    use tokio_rustls::TlsAcceptor;

    use super::open;
    use crate::CONNECT_TIMEOUT;

    /// 서버가 연결 하나를 다루는 방식.
    #[derive(Debug, Clone, Copy)]
    enum Answer {
        /// 받기만 하고 답하지 않는다. 무작위 바이트를 덜 온 HTTP 요청으로 읽은 서버다.
        Silent,
        /// 평문 HTTP 서버. TLS를 알아듣지 못했다고 답하고 끊는다.
        BadRequest,
        /// 이만큼 있다가 TLS로 답한다.
        Tls(Duration),
        /// 연결을 받지 않는다.
        Refused,
    }

    /// 연결마다 정해 둔 대로 답하는 서버. 메모리 안에서만 돌아 시험이 시계를 넘길 수 있다.
    struct Server {
        answers: Mutex<Vec<Answer>>,
        tls: TlsAcceptor,
    }

    impl Server {
        fn new(answers: &[Answer]) -> Arc<Self> {
            let cert = rcgen::generate_simple_self_signed(["db.test".to_owned()]).unwrap();
            let key = PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![cert.cert.der().clone()], key.into())
                .unwrap();
            Arc::new(Self {
                answers: Mutex::new(answers.iter().rev().copied().collect()),
                tls: Arc::new(config).into(),
            })
        }

        /// 아직 오지 않은 연결의 수.
        fn left(&self) -> usize {
            self.answers.lock().unwrap().len()
        }
    }

    async fn serve(answer: Answer, tls: TlsAcceptor, mut client: DuplexStream) {
        match answer {
            Answer::Silent => {
                let _ = client.read_to_end(&mut Vec::new()).await;
            }
            Answer::BadRequest => {
                let _ = client.read(&mut [0; 1024]).await;
                let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
            }
            Answer::Tls(wait) => {
                tokio::time::sleep(wait).await;
                if let Ok(mut stream) = tls.accept(client).await {
                    let _ = stream.read_to_end(&mut Vec::new()).await;
                }
            }
            Answer::Refused => {}
        }
    }

    #[async_trait::async_trait]
    impl Tunnel for Server {
        async fn connect(
            &self,
            host: &str,
            port: u16,
        ) -> Result<Box<dyn TunnelStream>, SshFailure> {
            let answer = self.answers.lock().unwrap().pop();
            match answer.expect("시험이 정한 것보다 많이 연결했다") {
                Answer::Refused => Err(SshFailure::TargetUnreachable {
                    host: host.to_owned(),
                    port,
                }),
                answer => {
                    let (near, far) = tokio::io::duplex(16 * 1024);
                    tokio::spawn(serve(answer, self.tls.clone(), far));
                    Ok(Box::new(near))
                }
            }
        }

        async fn connect_cancel(
            &self,
            host: &str,
            port: u16,
        ) -> Result<Box<dyn TunnelStream>, SshFailure> {
            self.connect(host, port).await
        }

        fn lost(&self) -> Option<String> {
            None
        }
    }

    /// 드라이버가 거는 시간 제한 안에서 연결한다.
    async fn transport(server: &Arc<Server>, tls: TlsMode) -> Result<Transport, ConnectError> {
        let target = NetworkTarget {
            host: "db.test".into(),
            port: 8123,
            user: "u".into(),
            login: LoginMethod::Password,
            password: Password::new(""),
            database: String::new(),
            tls,
            route: Route::Tunnel(Arc::clone(server) as Arc<dyn Tunnel>),
            client_cert: None,
        };
        tokio::time::timeout(CONNECT_TIMEOUT, open(&target))
            .await
            .expect("시간 제한 안에 끝나야 한다")
            .map(|opened| opened.endpoint.transport())
    }

    #[tokio::test(start_paused = true)]
    async fn silence_is_asked_again() {
        // 마지막은 평문으로 다시 여는 연결이다.
        let server = Server::new(&[Answer::Silent, Answer::BadRequest, Answer::Silent]);
        let prefer = transport(&server, TlsMode::Prefer).await;
        assert!(matches!(prefer, Ok(Transport::Plain)), "{prefer:?}");
        assert_eq!(server.left(), 0);

        let server = Server::new(&[Answer::Silent, Answer::BadRequest]);
        let require = transport(&server, TlsMode::Require).await;
        assert!(
            matches!(require, Err(ConnectError::Tls(TlsFailure::ServerRefused))),
            "{require:?}"
        );
    }

    /// 느린 서버의 첫 연결을 버리지 않는다. 버리고 새로 걸면 늘 이만큼 걸리는 서버에는 연결하지 못한다.
    #[tokio::test(start_paused = true)]
    async fn slow_server_keeps_its_first_connection() {
        let wait = Duration::from_secs(8);
        for second in [Answer::Tls(wait), Answer::Silent, Answer::Refused] {
            let server = Server::new(&[Answer::Tls(wait), second]);
            let start = Instant::now();
            let require = transport(&server, TlsMode::Require).await;
            assert!(
                matches!(require, Ok(Transport::Tls)),
                "{second:?} {require:?}"
            );
            assert!(
                start.elapsed() < wait + Duration::from_secs(1),
                "{second:?}"
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn prompt_server_is_asked_once() {
        let server = Server::new(&[Answer::Tls(Duration::from_millis(500)), Answer::Silent]);
        let prefer = transport(&server, TlsMode::Prefer).await;
        assert!(matches!(prefer, Ok(Transport::Tls)), "{prefer:?}");
        assert_eq!(server.left(), 1);
    }
}
