//! tokio-postgres의 TLS 연결: 모드, 커넥터, 핸드셰이크 진행 기록, 복호화된 스트림 관찰.
//!
//! 검증기와 인증서 에러 갈래는 `dadb-driver-net`에 있다.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use dadb_core::{NetworkTarget, TlsFailure, TlsMode};
use dadb_driver_net::CertificateOffer;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_postgres::Socket;
use tokio_postgres::config::SslMode;
use tokio_postgres::tls::{MakeTlsConnect, TlsConnect};
use tokio_postgres_rustls::MakeRustlsConnect;

use crate::ready::{Frames, ReadyLog, Watched};
use crate::unnamed::Unnamed;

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

/// 모드에 맞는 검증기와 클라이언트 인증서로 TLS 커넥터를 만든다. 취소 요청도 이 커넥터로 보낸다. 인증서를 내밀었는지의 기록을
/// 함께 준다.
///
/// `Disable`이면 `ssl_mode`가 TLS를 쓰지 않게 하므로 검증기는 쓰이지 않고, 인증서도 읽지 않는다.
pub(crate) async fn connector(
    target: &NetworkTarget,
) -> Result<(MakeRustlsConnect, CertificateOffer), TlsFailure> {
    let client = match target.tls {
        TlsMode::Disable => None,
        _ => target.client_cert.as_deref(),
    };
    let mut config = dadb_driver_net::client_config(&target.tls, client).await?;
    let offer = CertificateOffer::watch(&mut config);
    Ok((MakeRustlsConnect::new(config), offer))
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

/// 핸드셰이크 진행을 기록하고, 복호화된 스트림을 관찰기([`Watched`])와 준비 문장을 바꾸는 층([`Unnamed`])으로 감싸는
/// 커넥터. 연결마다 새로 만든다.
pub(crate) struct TrackedConnect {
    inner: MakeRustlsConnect,
    progress: Arc<HandshakeProgress>,
    log: Arc<ReadyLog>,
}

impl TrackedConnect {
    pub(crate) fn new(
        inner: MakeRustlsConnect,
        progress: Arc<HandshakeProgress>,
        log: Arc<ReadyLog>,
    ) -> Self {
        Self {
            inner,
            progress,
            log,
        }
    }
}

/// rustls 커넥터. 스트림 타입과 상관없는 하나의 타입이라 아무 스트림으로나 이름을 붙인다.
type RustlsConnect = <MakeRustlsConnect as MakeTlsConnect<Socket>>::TlsConnect;

/// 본 연결은 드라이버가 직접 맺은 스트림(TCP, SSH 터널, Unix 소켓)을 `connect_raw`에 넘겨 쓴다.
impl<S> MakeTlsConnect<S> for TrackedConnect
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    type Stream = Watched<Unnamed<<MakeRustlsConnect as MakeTlsConnect<S>>::Stream>>;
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
            log: Arc::clone(&self.log),
        })
    }
}

pub(crate) struct TrackedTlsConnect {
    inner: RustlsConnect,
    progress: Arc<HandshakeProgress>,
    log: Arc<ReadyLog>,
}

impl<S> TlsConnect<S> for TrackedTlsConnect
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    type Stream = Watched<Unnamed<<RustlsConnect as TlsConnect<S>>::Stream>>;
    type Error = <RustlsConnect as TlsConnect<S>>::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Stream, Self::Error>> + Send>>;

    fn connect(self, stream: S) -> Self::Future {
        self.progress.set(Handshake::Started);
        let (progress, log) = (self.progress, self.log);
        let handshake = self.inner.connect(stream);
        Box::pin(async move {
            let stream = handshake.await?;
            progress.set(Handshake::Done);
            // 소켓 층은 `SSLRequest`의 답 `S`에서 보기를 멈췄다. 여기서부터 복호화된 메시지를 본다.
            let stream = Unnamed::new(stream, false, Arc::clone(&log));
            Ok(Watched::new(stream, Frames::new(false), log))
        })
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::TlsMode;
    use tokio_postgres::config::SslMode;

    use super::{Handshake, HandshakeProgress, TrackedConnect, connector, ssl_mode};

    /// tokio-postgres는 호스트의 주소를 차례로 시도하며 주소마다 커넥터를 새로 만든다. 앞 주소에서
    /// 핸드셰이크를 마쳤다가 실패하고 다음 주소에 평문으로 붙으면, 앞 기록이 남아 평문 연결을 TLS로
    /// 알리면 안 된다.
    #[tokio::test]
    async fn new_address_attempt_resets_handshake_record() {
        use std::sync::Arc;

        use dadb_core::{LoginMethod, NetworkTarget, Password, Route};
        use tokio_postgres::Socket;
        use tokio_postgres::tls::MakeTlsConnect;

        let progress = Arc::new(HandshakeProgress::new());
        progress.set(Handshake::Done);
        let target = NetworkTarget {
            host: "localhost".into(),
            port: 5432,
            user: String::new(),
            login: LoginMethod::Password,
            password: Password::new(""),
            database: String::new(),
            tls: TlsMode::Prefer,
            route: Route::Direct,
            client_cert: None,
        };
        let mut tracked = TrackedConnect::new(
            connector(&target).await.unwrap().0,
            Arc::clone(&progress),
            Arc::new(crate::ready::ReadyLog::new()),
        );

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
