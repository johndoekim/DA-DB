//! 서버까지 가는 연결을 연다. HTTP는 요청마다 연결이 바뀔 수 있어, 처음 연결한 곳과 암호화 여부를 기억해 같은 곳으로 다시
//! 연다.
//!
//! `ClickHouse`는 평문 포트(8123)와 TLS 포트(8443)가 따로다. 한 포트에서 TLS를 쓸지 물어볼 수 없으므로 "가능하면"은
//! TLS로 먼저 말을 걸고, 서버가 알아듣지 못하면 평문으로 다시 연결한다.

use std::io;
use std::sync::Arc;

use dadb_core::{BoxError, ConnectError, NetworkTarget, Route, TlsFailure, TlsMode, Transport, tr};
use dadb_driver_net::{
    CancelRoute, CertificateOffer, NetStream, Stream, certificate_failure, client_config, dial,
    other_failure,
};
use rustls::ClientConfig;
use rustls::pki_types::ServerName;
use tokio_rustls::TlsConnector;

use crate::error::unreachable;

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
    match handshake(stream, &target.host, &tls, &target.tls, &offer).await {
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
