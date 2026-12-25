//! 서버에 취소 요청(CancelRequest)을 보내는 핸들.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, ready};

use dadb_core::{CancelError, CancelHandle, QueryError, tr};
use dadb_driver_net::{CancelRoute, NetStream};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_postgres::CancelToken;
use tokio_postgres::tls::MakeTlsConnect;
use tokio_postgres_rustls::MakeRustlsConnect;

use crate::CONNECT_TIMEOUT;
use crate::error::{Farewell, cancel_error};

/// 취소 요청을 보낼 곳. 본 연결이 붙은 곳과 같아야 한다.
pub(crate) enum CancelTarget {
    /// 본 연결과 같은 길. `host`는 TLS로 보낼 때 서버 이름을 확인하는 데 쓴다.
    Route { route: CancelRoute, host: String },
    /// 본 연결과 같은 Unix 소켓 파일.
    #[cfg(unix)]
    Unix { path: std::path::PathBuf },
}

/// 연결 하나의 취소 핸들. 연결과 결과 스트림이 함께 들고 있다.
///
/// PostgreSQL 서버는 사용자 취소와 `statement_timeout`에 같은 SQLSTATE(57014)를 준다. 그래서 취소를
/// 요청했는지를 따로 기억해 두고, 요청했을 때만 그 에러를 취소로 본다.
///
/// 취소 요청은 연결과 같은 TLS 설정으로 보낸다. 요청에 든 취소 키는 세션을 멈출 수 있는 값이라, TLS로
/// 연결했으면 평문으로 보내지 않는다. 서버가 TLS를 받지 않는 "가능하면" 연결은 평문으로 보낸다.
///
/// [`CancelHandle::cancel`]은 서버가 요청을 처리한 뒤에 돌아온다. 서버는 취소 요청을 받은 프로세스가 대상
/// 백엔드에 신호를 보내고 끝나면서 그 연결을 닫는다. 그래서 요청을 보낸 뒤 서버가 연결을 닫을 때까지
/// 기다린다. 보내기만 하고 돌아오면(tokio-postgres의 `cancel_query`), 요청이 서버에 닿기 전에 다음 문장이
/// 시작되어 늦게 닿은 취소에 멈출 수 있다.
pub(crate) struct PgCancelHandle {
    token: CancelToken,
    tls: MakeRustlsConnect,
    target: CancelTarget,
    requested: AtomicBool,
    /// 서버가 연결을 끊으며 보낸 메시지. 에러를 바꿀 때 취소 표시와 함께 본다(`error::query_error`, #75).
    farewell: Arc<Farewell>,
}

impl PgCancelHandle {
    pub(crate) fn new(
        token: CancelToken,
        tls: MakeRustlsConnect,
        target: CancelTarget,
        farewell: Arc<Farewell>,
    ) -> Self {
        Self {
            token,
            tls,
            target,
            requested: AtomicBool::new(false),
            farewell,
        }
    }

    /// 서버가 연결을 끊으며 보낸 메시지. 아직 끊기지 않았거나 말 없이 끊겼으면 `None`.
    pub(crate) fn farewell(&self) -> Option<&str> {
        self.farewell.message()
    }

    pub(crate) fn was_requested(&self) -> bool {
        self.requested.load(Ordering::SeqCst)
    }

    /// 문장을 서버에 보내기 직전에 부른다. 세션이 문장을 시작한 뒤 취소를 눌렀으면 `Cancelled`다(27-12).
    ///
    /// `execute`는 문장 앞에 왕복(`BEGIN`, prepare, money 소수 자리)을 한다. 그 사이 백엔드는 쉬고, 서버는 쉬는
    /// 백엔드에 닿은 취소를 무시한다. 그래서 보내기 직전에 다시 본다.
    pub(crate) fn refuse_if_requested(&self) -> Result<(), QueryError> {
        if self.was_requested() {
            return Err(QueryError::Cancelled);
        }
        Ok(())
    }

    /// 요청을 보내고 서버가 연결을 닫을 때까지 기다린다.
    async fn send(&self) -> Result<(), CancelError> {
        let (route, host) = match &self.target {
            CancelTarget::Route { route, host } => (route, host),
            #[cfg(unix)]
            CancelTarget::Unix { path } => {
                let stream = tokio::net::UnixStream::connect(path)
                    .await
                    .map_err(|err| CancelError::Unreachable(Box::new(err)))?;
                // Unix 소켓에서는 서버가 TLS를 받지 않는다(`SSLRequest`에 `N`). 서버 이름은 쓰이지 않는다.
                let Ok(tls) =
                    MakeTlsConnect::<UntilClosed<tokio::net::UnixStream>>::make_tls_connect(
                        &mut self.tls.clone(),
                        "localhost",
                    );
                return self
                    .token
                    .cancel_query_raw(UntilClosed::new(stream), tls)
                    .await
                    .map_err(cancel_error);
            }
        };
        let stream = route.open().await.map_err(CancelError::Unreachable)?;
        // TLS 연결기를 만드는 일은 실패하지 않는다(에러 타입이 `Infallible`). 바뀌면 컴파일이 알려 준다.
        let Ok(tls) =
            MakeTlsConnect::<UntilClosed<NetStream>>::make_tls_connect(&mut self.tls.clone(), host);
        self.token
            .cancel_query_raw(UntilClosed::new(stream), tls)
            .await
            .map_err(cancel_error)
    }
}

#[async_trait::async_trait]
impl CancelHandle for PgCancelHandle {
    fn reset(&self) {
        self.requested.store(false, Ordering::SeqCst);
    }

    async fn cancel(&self) -> Result<(), CancelError> {
        // 에러가 취소 요청보다 먼저 도착해도 취소로 보이도록 요청을 보내기 전에 표시한다.
        self.requested.store(true, Ordering::SeqCst);
        // 닿지 않거나 닫지 않는 상대(죽은 포트 포워딩)에서 끝없이 기다리지 않는다.
        tokio::time::timeout(CONNECT_TIMEOUT, self.send())
            .await
            .map_err(|_| {
                CancelError::Unreachable(
                    tr!(
                        "취소 요청이 시간 안에 끝나지 않았습니다",
                        "The cancel request timed out"
                    )
                    .into(),
                )
            })?
    }
}

/// 상대가 연결을 닫을 때까지 읽어서 버린 뒤에야 닫기가 끝나는 스트림.
///
/// tokio-postgres는 취소 요청을 쓰고 `shutdown`을 부른 뒤 돌아온다. 이 스트림의 `shutdown`이 서버가 연결을
/// 닫을 때까지 기다리게 해서, 요청이 처리된 뒤에 돌아오게 한다. TLS 연결이면 TLS 스트림이 끝 알림을 보낸
/// 뒤 이 스트림의 `shutdown`을 부른다.
struct UntilClosed<S> {
    inner: S,
    server_closed: bool,
}

impl<S> UntilClosed<S> {
    fn new(inner: S) -> Self {
        Self {
            inner,
            server_closed: false,
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for UntilClosed<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncWrite for UntilClosed<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        // 쓰기를 먼저 닫지 않는다. 중간의 포트 포워딩이 클라이언트의 닫기를 보고 서버를 기다리지 않은 채
        // 연결을 닫을 수 있다. 서버는 요청을 처리하면 스스로 닫는다.
        if !this.server_closed {
            // 취소 요청에는 응답이 없다. 서버가 닫을 때까지 오는 것(TLS 끝 알림 등)은 버린다.
            let mut scratch = [0_u8; 64];
            loop {
                let mut read = ReadBuf::new(&mut scratch);
                match ready!(Pin::new(&mut this.inner).poll_read(cx, &mut read)) {
                    Ok(()) if read.filled().is_empty() => break,
                    Ok(()) => {}
                    // 서버가 연결을 끊은 것도 요청을 처리한 뒤 닫은 것이다(Windows는 RST를 에러로 알린다).
                    Err(_) => break,
                }
            }
            this.server_closed = true;
        }
        // 이미 닫힌 연결이라 닫기 에러는 상관없다.
        let _ = ready!(Pin::new(&mut this.inner).poll_shutdown(cx));
        Poll::Ready(Ok(()))
    }
}
