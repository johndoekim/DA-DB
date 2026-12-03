//! 채널 하나의 바이트 스트림.
//!
//! 드라이버가 쓰는 쪽([`ChannelStream`])은 메모리 파이프이고, 파이프와 SSH 채널 사이는 작업 하나가 옮긴다. 드라이버가
//! 읽기와 쓰기를 도중에 버려도 채널을 다루는 일은 버려지지 않는다. `russh`는 채널 쓰기를 버리면 보낼 수 있는 창
//! 크기를 잃는다.

use std::future::pending;
use std::io;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use russh::client::Msg;
use russh::{Channel, ChannelMsg, ChannelReadHalf, ChannelWriteHalf};
use tokio::io::{
    AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, DuplexStream, ReadBuf, ReadHalf,
    WriteHalf,
};
use tokio::sync::oneshot;
use tokio::time::{Instant, timeout};

use crate::TunnelCore;
use crate::link::Link;
use crate::login::Session;
use crate::receive::{DRIP_EVERY, ReceiveBuffer};

/// 드라이버와 작업 사이 파이프의 크기(방향마다).
const PIPE_BYTES: usize = 64 << 10;
/// 서버로 보내는 조각의 크기. SSH 패킷의 흔한 최대 크기다.
const SEND_BYTES: usize = 32 << 10;
/// 스트림을 버린 뒤 이미 쓴 것을 보내고 채널을 닫는 데 기다리는 시간.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

/// 드라이버가 쓰는 스트림. 버리면 쓴 것을 보낸 뒤 채널을 닫는다. 터널을 쓰는 동안 열어 둔다.
pub(crate) struct ChannelStream {
    io: DuplexStream,
    link: Arc<Link>,
    /// 버려지면 작업이 안다.
    _dropped: oneshot::Sender<()>,
    _core: Arc<TunnelCore>,
}

/// 열린 채널로 스트림을 만들고 옮기는 작업을 띄운다.
pub(crate) fn start(
    channel: Channel<Msg>,
    session: Arc<Session>,
    core: Arc<TunnelCore>,
) -> ChannelStream {
    let (io, far) = tokio::io::duplex(PIPE_BYTES);
    let (dropped, on_drop) = oneshot::channel();
    let link = Arc::clone(&core.link);
    tokio::spawn(carry(channel, session, far, on_drop, Arc::clone(&link)));
    ChannelStream {
        io,
        link,
        _dropped: dropped,
        _core: core,
    }
}

impl ChannelStream {
    /// 터널이 끊겼으면 그 까닭을 담은 에러.
    fn lost(&self) -> Option<io::Error> {
        self.link
            .reason()
            .map(|reason| io::Error::new(io::ErrorKind::ConnectionReset, reason.as_ref()))
    }
}

impl AsyncRead for ChannelStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        ready!(Pin::new(&mut self.io).poll_read(cx, buf))?;
        // 파이프의 끝은 서버가 닫은 것이거나 터널이 끊긴 것이다.
        let ended = buf.filled().len() == before && buf.remaining() > 0;
        Poll::Ready(match self.lost() {
            Some(err) if ended => Err(err),
            _ => Ok(()),
        })
    }
}

impl AsyncWrite for ChannelStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let written = ready!(Pin::new(&mut self.io).poll_write(cx, buf));
        Poll::Ready(written.map_err(|err| self.lost().unwrap_or(err)))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

/// 파이프와 채널 사이를 옮긴다. 서버가 닫거나, 드라이버가 버리거나, 터널이 끊기면 끝난다.
async fn carry(
    channel: Channel<Msg>,
    session: Arc<Session>,
    far: DuplexStream,
    mut dropped: oneshot::Receiver<()>,
    link: Arc<Link>,
) {
    let (from_server, to_server) = channel.split();
    let (from_driver, to_driver) = tokio::io::split(far);
    let mut receiving = Box::pin(receive(from_server, to_driver, session));
    let mut sending = pin!(send(from_driver, &to_server));
    let mut sent_all = false;
    loop {
        tokio::select! {
            () = &mut sending, if !sent_all => sent_all = true,
            () = &mut receiving => return,
            _ = &mut dropped => break,
            _ = link.lost() => return,
        }
    }
    // 받기를 먼저 그만둔다. 받지 않고 쌓인 것이 세션을 막고 있으면 보내는 것도 나가지 않는다.
    drop(receiving);
    let finish = async {
        if !sent_all {
            sending.await;
        }
        // 세션이 끝났으면 닫을 채널도 없다.
        let _ = to_server.close().await;
    };
    // 상대가 받지 않으면 남은 것을 버리고 닫는다. 채널 손잡이가 모두 없어지면 세션이 닫힌다.
    if timeout(DRAIN_TIMEOUT, finish).await.is_err() {
        let _ = timeout(DRAIN_TIMEOUT, to_server.close()).await;
    }
}

/// 드라이버가 쓴 것을 채널로 보낸다. 쓰기를 닫거나 버리면 끝을 알리고 돌아온다.
async fn send(mut from_driver: ReadHalf<DuplexStream>, to_server: &ChannelWriteHalf<Msg>) {
    let mut buf = vec![0; SEND_BYTES];
    loop {
        let count = from_driver.read(&mut buf).await.unwrap_or(0);
        let result = if count == 0 {
            to_server.eof().await
        } else {
            to_server.data_bytes(buf[..count].to_vec()).await
        };
        // 세션이 끝났으면 받는 쪽이 알고 알린다.
        if count == 0 || result.is_err() {
            return;
        }
    }
}

/// 채널에서 받아 드라이버에 넘긴다. 채널이 닫히고 받은 것을 다 넘기면 돌아온다.
async fn receive(
    mut from_server: ChannelReadHalf,
    mut to_driver: WriteHalf<DuplexStream>,
    session: Arc<Session>,
) {
    let mut buffer = ReceiveBuffer::default();
    // 서버가 끝을 알렸다(그 뒤 닫힘이 온다).
    let mut ended = false;
    let mut closed = false;
    loop {
        if buffer.front().is_empty() && closed {
            return;
        }
        if buffer.front().is_empty() && ended {
            // 드라이버에 끝을 알린다. 드라이버가 먼저 버렸으면 알릴 곳이 없다.
            let _ = to_driver.shutdown().await;
        }
        let drip_at = buffer.drip_at();
        tokio::select! {
            message = from_server.wait(), if !closed && buffer.wants_more() => match message {
                Some(ChannelMsg::Data { data }) => buffer.push(data, Instant::now()),
                Some(ChannelMsg::Eof) => ended = true,
                Some(ChannelMsg::Close) | None => closed = true,
                Some(_) => {}
            },
            written = to_driver.write(buffer.front()), if !buffer.front().is_empty() => match written {
                Ok(count) => buffer.advance(count),
                // 드라이버가 버렸다. 부르는 쪽이 정리하며 이 작업을 버린다.
                Err(_) => return pending().await,
            },
            () = sleep_until(drip_at), if drip_at.is_some() && !closed => {
                // 받은 데이터가 오는 동안에는 `russh`가 생존 신호를 보내지 않는다. 서버는 우리가 보낸 것이 없으면
                // 죽은 것으로 보므로 직접 보낸다. 세션이 막혀 있으면 조금 받은 뒤에 나간다.
                let session = Arc::clone(&session);
                tokio::spawn(timeout(DRIP_EVERY, async move {
                    let _ = session.send_keepalive(true).await;
                }));
                buffer.drip(Instant::now());
            }
        }
    }
}

async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => pending().await,
    }
}
