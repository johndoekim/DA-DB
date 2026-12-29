//! 네트워크 DB까지 가는 연결을 맺는다. 길([`Route`])에 따라 TCP로 바로 가거나 SSH 터널, 프록시를 거친다.
//!
//! 본 연결을 맺으면 같은 길로 취소 연결을 여는 손잡이([`CancelRoute`])를 함께 준다.

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use dadb_core::{
    BoxError, ConnectError, NetworkTarget, Route, SshFailure, Tunnel, TunnelStream, tr,
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

use crate::tcp::{connect_tcp, open_tcp};

/// SSH 서버나 프록시가 DB에 닿기를 기다리는 시간. 드라이버의 연결 제한(10초)보다 짧아야 어디서 막혔는지 알릴
/// 수 있다. 프록시는 스스로 더 짧게 제한하고 프록시 쪽 이유를 알린다.
const TUNNEL_TIMEOUT: Duration = Duration::from_secs(9);

/// DB 서버와의 바이트 스트림.
pub enum NetStream {
    /// 바로 맺은 TCP 연결.
    Tcp(TcpStream),
    /// SSH 터널이나 프록시를 지나는 연결.
    Tunnel(Box<dyn TunnelStream>),
}

/// 본 연결과 같은 길로 취소 연결을 여는 손잡이.
#[derive(Debug, Clone)]
pub struct CancelRoute(CancelTo);

#[derive(Debug, Clone)]
enum CancelTo {
    /// 본 연결이 붙은 주소. 이름을 다시 찾지 않는다(`tcp` 모듈 설명).
    Address(SocketAddr),
    Tunnel {
        tunnel: Arc<dyn Tunnel>,
        host: String,
        port: u16,
    },
}

/// `target`의 길로 본 연결을 맺는다. 시간 제한은 부르는 쪽이 건다. 터널은 여기서도 조금 짧게 제한한다. 방화벽이
/// 패킷을 버리면 SSH 서버가 오래 답하지 않는데, 부르는 쪽은 그것이 어디서 막힌 것인지 모른다.
///
/// # Errors
///
/// 바로 연결하다 닿지 못하면 [`ConnectError::Unreachable`], 터널로 닿지 못하면 [`ConnectError::Ssh`].
pub async fn dial(target: &NetworkTarget) -> Result<(NetStream, CancelRoute), ConnectError> {
    let NetworkTarget { host, port, .. } = target;
    match &target.route {
        Route::Direct => {
            let (stream, addr) = connect_tcp(host, *port)
                .await
                .map_err(|err| ConnectError::Unreachable(Box::new(err)))?;
            Ok((NetStream::Tcp(stream), CancelRoute(CancelTo::Address(addr))))
        }
        Route::Tunnel(tunnel) => {
            let stream = tokio::time::timeout(TUNNEL_TIMEOUT, tunnel.connect(host, *port))
                .await
                .unwrap_or_else(|_| {
                    Err(SshFailure::TargetUnreachable {
                        host: host.clone(),
                        port: *port,
                    })
                })
                .map_err(ConnectError::Ssh)?;
            let cancel = CancelTo::Tunnel {
                tunnel: Arc::clone(tunnel),
                host: host.clone(),
                port: *port,
            };
            Ok((NetStream::Tunnel(stream), CancelRoute(cancel)))
        }
        Route::Unopened => Err(ConnectError::Ssh(SshFailure::Other(
            tr!(
                "SSH 터널이나 프록시를 준비하지 않은 연결 설정입니다",
                "The SSH tunnel or proxy for this connection was not set up"
            )
            .into(),
        ))),
    }
}

impl CancelRoute {
    /// 본 연결을 같은 곳으로 다시 연다. 요청마다 연결이 바뀔 수 있는 DB(HTTP)가 쓴다. 이름을 다시 찾지 않아 세션이 있는 서버로
    /// 간다.
    ///
    /// # Errors
    ///
    /// 서버에 닿지 못하면 그 원인.
    pub async fn reopen(&self) -> Result<NetStream, BoxError> {
        match &self.0 {
            CancelTo::Address(addr) => Ok(NetStream::Tcp(open_tcp(*addr).await?)),
            CancelTo::Tunnel { tunnel, host, port } => {
                Ok(NetStream::Tunnel(tunnel.connect(host, *port).await?))
            }
        }
    }

    /// 취소 연결을 연다.
    ///
    /// # Errors
    ///
    /// 서버에 닿지 못하면 그 원인.
    pub async fn open(&self) -> Result<NetStream, BoxError> {
        match &self.0 {
            CancelTo::Address(addr) => Ok(NetStream::Tcp(open_tcp(*addr).await?)),
            CancelTo::Tunnel { tunnel, host, port } => {
                Ok(NetStream::Tunnel(tunnel.connect_cancel(host, *port).await?))
            }
        }
    }
}

impl AsyncRead for NetStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(stream) => Pin::new(stream).poll_read(cx, buf),
            Self::Tunnel(stream) => Pin::new(stream).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for NetStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Tcp(stream) => Pin::new(stream).poll_write(cx, buf),
            Self::Tunnel(stream) => Pin::new(stream).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(stream) => Pin::new(stream).poll_flush(cx),
            Self::Tunnel(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(stream) => Pin::new(stream).poll_shutdown(cx),
            Self::Tunnel(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use dadb_core::{
        ConnectError, LoginMethod, NetworkTarget, Password, Route, SshFailure, TlsMode, Tunnel,
        TunnelStream,
    };
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    use super::{NetStream, dial};

    /// 연 일을 기록하고 메모리 파이프를 준다. 파이프의 반대쪽은 이름을 보내고 닫는다.
    #[derive(Default)]
    struct FakeTunnel {
        opened: Mutex<Vec<String>>,
        refuse: bool,
        silent: bool,
    }

    impl FakeTunnel {
        fn open(
            &self,
            kind: &str,
            host: &str,
            port: u16,
        ) -> Result<Box<dyn TunnelStream>, SshFailure> {
            self.opened
                .lock()
                .unwrap()
                .push(format!("{kind} {host}:{port}"));
            if self.refuse {
                return Err(SshFailure::TargetUnreachable {
                    host: host.to_owned(),
                    port,
                });
            }
            let (near, mut far) = tokio::io::duplex(64);
            let greeting = kind.to_owned();
            tokio::spawn(async move { far.write_all(greeting.as_bytes()).await });
            Ok(Box::new(near))
        }
    }

    #[async_trait::async_trait]
    impl Tunnel for FakeTunnel {
        async fn connect(
            &self,
            host: &str,
            port: u16,
        ) -> Result<Box<dyn TunnelStream>, SshFailure> {
            if self.silent {
                std::future::pending::<()>().await;
            }
            self.open("main", host, port)
        }

        async fn connect_cancel(
            &self,
            host: &str,
            port: u16,
        ) -> Result<Box<dyn TunnelStream>, SshFailure> {
            self.open("cancel", host, port)
        }

        fn lost(&self) -> Option<String> {
            None
        }
    }

    fn target(host: &str, port: u16, route: Route) -> NetworkTarget {
        NetworkTarget {
            host: host.into(),
            port,
            user: "u".into(),
            login: LoginMethod::Password,
            password: Password::new("s3cr3t-pw"),
            database: String::new(),
            tls: TlsMode::Disable,
            route,
            client_cert: None,
        }
    }

    async fn read_all(mut stream: NetStream) -> String {
        let mut text = String::new();
        stream.read_to_string(&mut text).await.unwrap();
        text
    }

    /// 취소는 이름을 다시 찾지 않고 본 연결이 붙은 주소로 간다.
    #[tokio::test]
    async fn direct_cancel_goes_to_connected_address() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let (_main, cancel) = dial(&target("localhost", port, Route::Direct))
            .await
            .unwrap();
        let _first = listener.accept().await.unwrap();
        let _cancel = cancel.open().await.unwrap();
        let (_, from) = listener.accept().await.unwrap();

        assert!(from.is_ipv4());
        assert!(format!("{cancel:?}").contains(&format!("127.0.0.1:{port}")));
    }

    #[tokio::test]
    async fn tunnel_uses_connect_and_connect_cancel() {
        let tunnel = Arc::new(FakeTunnel::default());
        let route = Route::Tunnel(Arc::clone(&tunnel) as Arc<dyn Tunnel>);

        let (main, cancel) = dial(&target("db.internal", 5432, route)).await.unwrap();
        let cancelled = cancel.open().await.unwrap();
        let again = cancel.reopen().await.unwrap();

        assert_eq!(read_all(main).await, "main");
        assert_eq!(read_all(cancelled).await, "cancel");
        assert_eq!(read_all(again).await, "main");
        assert_eq!(
            *tunnel.opened.lock().unwrap(),
            [
                "main db.internal:5432",
                "cancel db.internal:5432",
                "main db.internal:5432"
            ]
        );
    }

    #[tokio::test]
    async fn tunnel_failure_is_an_ssh_error() {
        let tunnel = Arc::new(FakeTunnel {
            refuse: true,
            ..FakeTunnel::default()
        });
        let route = Route::Tunnel(tunnel);

        let err = dial(&target("db.internal", 5432, route))
            .await
            .err()
            .unwrap();

        assert!(
            matches!(
                err,
                ConnectError::Ssh(SshFailure::TargetUnreachable { port: 5432, .. })
            ),
            "{err:?}"
        );
    }

    /// SSH 서버가 DB에 닿으려고 기다리기만 하면 시간 제한 뒤에 그 까닭으로 실패한다.
    #[tokio::test(start_paused = true)]
    async fn silent_tunnel_target_is_unreachable() {
        let tunnel = Arc::new(FakeTunnel {
            silent: true,
            ..FakeTunnel::default()
        });

        let target = target("db.internal", 5432, Route::Tunnel(tunnel));
        let err = tokio::time::timeout(Duration::from_secs(60), dial(&target))
            .await
            .expect("시간 제한이 있어야 한다")
            .err()
            .unwrap();

        assert!(
            matches!(
                err,
                ConnectError::Ssh(SshFailure::TargetUnreachable { port: 5432, .. })
            ),
            "{err:?}"
        );
    }

    /// 터널을 열지 않은 설정으로는 서버가 바로 닿는 곳에 있어도 연결하지 않는다.
    #[tokio::test]
    async fn unopened_tunnel_never_connects() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let err = dial(&target("127.0.0.1", port, Route::Unopened))
            .await
            .err()
            .unwrap();

        assert!(matches!(err, ConnectError::Ssh(_)), "{err:?}");
        let waited = tokio::time::timeout(Duration::from_millis(100), listener.accept());
        assert!(waited.await.is_err(), "연결이 오면 안 된다");
    }

    #[tokio::test]
    async fn unreachable_address_is_unreachable() {
        let port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();

        let err = dial(&target("127.0.0.1", port, Route::Direct))
            .await
            .err()
            .unwrap();

        assert!(matches!(err, ConnectError::Unreachable(_)), "{err:?}");
    }
}
