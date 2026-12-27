//! 시험용 SOCKS5 프록시. 받은 것을 적고, 정한 대로 답한다.

use std::sync::{Arc, Mutex};

use dadb_core::{Password, ProxyConfig, ProxyLogin};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::AbortHandle;

/// 프록시가 하는 일.
#[derive(Debug, Clone)]
pub(crate) enum Manner {
    /// 이름을 이 PC로 보고 이어 준다. 답은 한 바이트씩 보낸다.
    Forward,
    /// 이 번호로 거절하고 끊는다. 답의 나머지는 보내지 않는다.
    Refuse(u8),
    /// 이어 달라는 요청에 답하지 않는다.
    Silent,
    /// 첫 메시지에 이렇게 답하고 끊는다.
    Say(&'static [u8]),
}

pub(crate) struct TestProxy {
    port: u16,
    account: Option<(&'static str, &'static str)>,
    /// 이어 달라고 받은 주소(`종류:주소:포트`).
    asked: Arc<Mutex<Vec<String>>>,
    accepting: AbortHandle,
}

impl Drop for TestProxy {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

impl TestProxy {
    pub(crate) async fn start(
        manner: Manner,
        account: Option<(&'static str, &'static str)>,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&asked);
        let accepting = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, manner.clone(), account, Arc::clone(&log)));
            }
        })
        .abort_handle();
        Self {
            port,
            account,
            asked,
            accepting,
        }
    }

    /// 이 프록시의 계정까지 맞는 설정.
    pub(crate) fn config(&self) -> ProxyConfig {
        self.config_as(self.account)
    }

    pub(crate) fn config_as(&self, account: Option<(&str, &str)>) -> ProxyConfig {
        ProxyConfig {
            host: "127.0.0.1".into(),
            port: self.port,
            login: account.map(|(user, password)| ProxyLogin {
                user: user.into(),
                password: Password::new(password),
            }),
        }
    }

    pub(crate) fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

/// 연결 하나. 상대가 끊으면 그만둔다.
async fn serve(
    mut stream: TcpStream,
    manner: Manner,
    account: Option<(&'static str, &'static str)>,
    asked: Arc<Mutex<Vec<String>>>,
) -> Option<()> {
    let [5, count] = read(&mut stream).await? else {
        return None;
    };
    let mut methods = vec![0; usize::from(count)];
    stream.read_exact(&mut methods).await.ok()?;
    if let Manner::Say(answer) = manner {
        stream.write_all(answer).await.ok()?;
        return Some(());
    }
    let wanted = if account.is_some() { 2 } else { 0 };
    if !methods.contains(&wanted) {
        stream.write_all(&[5, 0xFF]).await.ok()?;
        return Some(());
    }
    stream.write_all(&[5, wanted]).await.ok()?;
    if let Some((user, password)) = account {
        let [1] = read(&mut stream).await? else {
            return None;
        };
        let typed = (text(&mut stream).await?, text(&mut stream).await?);
        let accepted = typed == (user.to_owned(), password.to_owned());
        stream.write_all(&[1, u8::from(!accepted)]).await.ok()?;
        if !accepted {
            return Some(());
        }
    }
    let [5, 1, 0, kind] = read(&mut stream).await? else {
        return None;
    };
    let (shown, host) = match kind {
        1 => {
            let host = std::net::Ipv4Addr::from(read::<4>(&mut stream).await?).to_string();
            (format!("ipv4:{host}"), host)
        }
        4 => {
            let host = std::net::Ipv6Addr::from(read::<16>(&mut stream).await?).to_string();
            (format!("ipv6:{host}"), host)
        }
        _ => (
            format!("name:{}", text(&mut stream).await?),
            "127.0.0.1".to_owned(),
        ),
    };
    let port = u16::from_be_bytes(read(&mut stream).await?);
    asked.lock().unwrap().push(format!("{shown}:{port}"));
    match manner {
        Manner::Refuse(reason) => stream.write_all(&[5, reason]).await.ok()?,
        Manner::Silent => std::future::pending().await,
        Manner::Forward | Manner::Say(_) => {
            let mut target = TcpStream::connect((host, port)).await.ok()?;
            // 이름으로 답하는 프록시도 있다. 답의 길이를 넘겨 읽으면 뒤의 바이트가 없어진다.
            for byte in *b"\x05\x00\x00\x03\x05proxy\x04\x38" {
                stream.write_all(&[byte]).await.ok()?;
                tokio::task::yield_now().await;
            }
            tokio::io::copy_bidirectional(&mut stream, &mut target)
                .await
                .ok()?;
        }
    }
    Some(())
}

async fn read<const N: usize>(stream: &mut TcpStream) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    stream.read_exact(&mut bytes).await.ok()?;
    Some(bytes)
}

async fn text(stream: &mut TcpStream) -> Option<String> {
    let [len] = read(stream).await?;
    let mut bytes = vec![0; usize::from(len)];
    stream.read_exact(&mut bytes).await.ok()?;
    String::from_utf8(bytes).ok()
}
