//! 백업 도구를 SSH 터널로 잇는 포트. 도구는 앱의 터널을 모르므로 `127.0.0.1`의 빈 포트에 붙게 하고, 붙은 연결마다 터널로
//! DB에 잇는다. `ssh -L`과 같다. 도구가 끝나면 닫는다.

use std::io;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, PoisonError};

use dadb_core::{SshFailure, Tunnel};
use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};

/// 열린 포트. 버리면 닫고, 잇던 연결도 끊는다.
pub struct TunnelPort {
    number: u16,
    tunnel: Arc<dyn Tunnel>,
    /// 터널로 잇지 못한 까닭. 도구는 연결이 닫혔다고만 알린다.
    refused: Arc<Mutex<Option<SshFailure>>>,
    serving: JoinHandle<()>,
}

impl TunnelPort {
    /// 포트를 열고 `host`의 `to` 포트로 잇는다. 주소는 SSH 서버에서 본 것이다.
    pub async fn open(tunnel: Arc<dyn Tunnel>, host: &str, to: u16) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let number = listener.local_addr()?.port();
        let refused = Arc::new(Mutex::new(None));
        let serving = tokio::spawn(serve(
            listener,
            Arc::clone(&tunnel),
            (host.to_owned(), to),
            Arc::clone(&refused),
        ));
        Ok(Self {
            number,
            tunnel,
            refused,
            serving,
        })
    }

    pub fn number(&self) -> u16 {
        self.number
    }

    /// 도구가 실패했을 때 터널이 까닭이면 그 까닭.
    pub fn failure(&self) -> Option<SshFailure> {
        self.refused
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .or_else(|| self.tunnel.lost().map(SshFailure::Lost))
    }
}

impl Drop for TunnelPort {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

async fn serve(
    listener: TcpListener,
    tunnel: Arc<dyn Tunnel>,
    to: (String, u16),
    refused: Arc<Mutex<Option<SshFailure>>>,
) {
    // 이 작업을 멈추면 함께 멈춘다.
    let mut joined = JoinSet::new();
    while let Ok((socket, _)) = listener.accept().await {
        joined.spawn(join(
            socket,
            Arc::clone(&tunnel),
            to.clone(),
            Arc::clone(&refused),
        ));
    }
}

async fn join(
    mut socket: TcpStream,
    tunnel: Arc<dyn Tunnel>,
    (host, port): (String, u16),
    refused: Arc<Mutex<Option<SshFailure>>>,
) {
    match tunnel.connect(&host, port).await {
        // 어느 쪽이 끊었는지는 도구가 안다.
        Ok(mut stream) => drop(copy_bidirectional(&mut socket, &mut stream).await),
        Err(failure) => {
            *refused.lock().unwrap_or_else(PoisonError::into_inner) = Some(failure);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use dadb_core::{SshFailure, Tunnel, TunnelStream};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpStream;

    use super::TunnelPort;

    /// 받은 글을 거꾸로 돌려주는 서버로 잇는 터널. 이름이 `closed`면 거절한다.
    #[derive(Default)]
    struct Reversing(Mutex<Vec<String>>);

    #[async_trait::async_trait]
    impl Tunnel for Reversing {
        async fn connect(
            &self,
            host: &str,
            port: u16,
        ) -> Result<Box<dyn TunnelStream>, SshFailure> {
            self.0.lock().unwrap().push(format!("{host}:{port}"));
            if host == "closed" {
                return Err(SshFailure::ForwardingRefused);
            }
            let (near, mut far) = tokio::io::duplex(64);
            tokio::spawn(async move {
                let mut text = [0; 5];
                far.read_exact(&mut text).await.unwrap();
                text.reverse();
                far.write_all(&text).await.unwrap();
            });
            Ok(Box::new(near))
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

    async fn talk(port: &TunnelPort) -> String {
        let mut socket = TcpStream::connect(("127.0.0.1", port.number()))
            .await
            .unwrap();
        socket.write_all(b"hello").await.unwrap();
        let mut answer = String::new();
        // 거절한 쪽은 받은 글을 읽지 않고 닫아 오류로 끝나기도 한다.
        drop(socket.read_to_string(&mut answer).await);
        answer
    }

    #[tokio::test]
    async fn every_connection_goes_through_the_tunnel() {
        let tunnel = Arc::new(Reversing::default());
        let port = TunnelPort::open(Arc::clone(&tunnel) as Arc<dyn Tunnel>, "db", 5432)
            .await
            .unwrap();
        assert_eq!(talk(&port).await, "olleh");
        assert_eq!(talk(&port).await, "olleh");
        assert_eq!(*tunnel.0.lock().unwrap(), ["db:5432", "db:5432"]);
        assert!(port.failure().is_none());

        let number = port.number();
        drop(port);
        // 이때 다른 시험이 자식 프로세스를 띄우고 있으면, 자식이 새 프로그램으로 바뀔 때까지 듣는 소켓의 사본을 들고 있어
        // 잠깐 더 붙는다(Linux).
        let closed = tokio::time::timeout(Duration::from_secs(5), async {
            while TcpStream::connect(("127.0.0.1", number)).await.is_ok() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        assert!(closed.await.is_ok(), "포트가 닫혀야 한다");
    }

    #[tokio::test]
    async fn refusal_of_the_tunnel_is_kept() {
        let tunnel = Arc::new(Reversing::default());
        let port = TunnelPort::open(tunnel, "closed", 1).await.unwrap();
        assert_eq!(talk(&port).await, "");
        assert!(matches!(
            port.failure(),
            Some(SshFailure::ForwardingRefused)
        ));
    }
}
