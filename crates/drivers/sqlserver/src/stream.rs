//! 서버와 주고받는 바이트 흐름.
//!
//! SQL Server의 TLS는 소켓 위에서 바로 시작하지 않는다. 핸드셰이크 레코드를 PRELOGIN 패킷에 싸서 주고받고, 핸드셰이크가
//! 끝나면 싸지 않은 TLS 레코드를 보낸다. [`PreloginIo`]가 그 틀을 씌우고 벗긴다.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use dadb_core::tr;
use dadb_driver_net::NetStream;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_rustls::client::TlsStream;

use crate::packet::{HEADER, LOGIN_PACKET_SIZE, Message, frame};

/// 로그인한 연결의 흐름.
pub(crate) enum Stream {
    Plain(NetStream),
    Tls(Box<TlsStream<PreloginIo<NetStream>>>),
}

/// 핸드셰이크 동안 TLS 레코드를 PRELOGIN 패킷에 싸는 흐름. [`PreloginIo::finish_handshake`] 뒤에는 그대로 지나간다.
pub(crate) struct PreloginIo<S> {
    io: S,
    wrapping: bool,
    /// 받는 패킷의 머리글과 받은 바이트 수.
    header: [u8; HEADER],
    header_filled: usize,
    body_left: usize,
    /// 아직 싸지 않은 레코드. 비우기(`flush`)를 부르면 패킷으로 싼다.
    records: Vec<u8>,
    /// 싼 바이트. `out[sent..]`가 아직 보내지 않은 것이다.
    out: Vec<u8>,
    sent: usize,
}

impl<S> PreloginIo<S> {
    pub(crate) fn new(io: S) -> Self {
        Self {
            io,
            wrapping: true,
            header: [0; HEADER],
            header_filled: 0,
            body_left: 0,
            records: Vec::new(),
            out: Vec::new(),
            sent: 0,
        }
    }

    /// 핸드셰이크가 끝났다. 뒤로는 싸지 않는다.
    pub(crate) fn finish_handshake(&mut self) {
        self.wrapping = false;
    }

    /// 안의 흐름. 로그인만 암호화한 연결이 평문으로 돌아갈 때 쓴다.
    pub(crate) fn into_inner(self) -> S {
        self.io
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for PreloginIo<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if !this.wrapping {
            return Pin::new(&mut this.io).poll_read(cx, buf);
        }
        // 내용이 빈 패킷은 건너뛴다(0바이트를 돌려주면 연결 끝으로 읽는다).
        while this.body_left == 0 {
            let mut rest = ReadBuf::new(&mut this.header[this.header_filled..]);
            ready!(Pin::new(&mut this.io).poll_read(cx, &mut rest))?;
            let read = rest.filled().len();
            if read == 0 {
                return Poll::Ready(Ok(()));
            }
            this.header_filled += read;
            if this.header_filled == HEADER {
                this.header_filled = 0;
                let len = usize::from(u16::from_be_bytes([this.header[2], this.header[3]]));
                let Some(body) = len.checked_sub(HEADER) else {
                    return Poll::Ready(Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        tr!(
                            "TLS 핸드셰이크 패킷의 길이가 맞지 않습니다",
                            "The length of a TLS handshake packet is not valid"
                        ),
                    )));
                };
                this.body_left = body;
            }
        }
        // 이 패킷의 내용만 읽는다. 더 읽으면 다음 머리글을 레코드로 넘긴다.
        let room = this.body_left.min(buf.remaining());
        let mut part = ReadBuf::new(buf.initialize_unfilled_to(room));
        ready!(Pin::new(&mut this.io).poll_read(cx, &mut part))?;
        let read = part.filled().len();
        buf.advance(read);
        this.body_left -= read;
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for PreloginIo<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if !this.wrapping {
            return Pin::new(&mut this.io).poll_write(cx, buf);
        }
        this.records.extend_from_slice(buf);
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if !this.records.is_empty() {
            frame(
                Message::PreLogin,
                &this.records,
                LOGIN_PACKET_SIZE,
                &mut this.out,
            );
            this.records.clear();
        }
        while this.sent < this.out.len() {
            let n = ready!(Pin::new(&mut this.io).poll_write(cx, &this.out[this.sent..]))?;
            if n == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            this.sent += n;
        }
        this.out.clear();
        this.sent = 0;
        Pin::new(&mut this.io).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().io).poll_shutdown(cx)
    }
}

impl AsyncRead for Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_read(cx, buf),
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_write(cx, buf),
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_flush(cx),
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_shutdown(cx),
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_shutdown(cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, duplex};

    use super::PreloginIo;

    /// 핸드셰이크 동안의 레코드는 PRELOGIN 패킷에 싸고, 비울 때 한 번에 보낸다. 끝난 뒤에는 그대로 지나간다.
    #[tokio::test]
    async fn handshake_records_are_wrapped() {
        let (near, mut far) = duplex(64);
        let mut io = PreloginIo::new(near);

        io.write_all(b"abc").await.unwrap();
        io.write_all(b"de").await.unwrap();
        io.flush().await.unwrap();
        io.finish_handshake();
        io.write_all(b"plain").await.unwrap();

        let mut sent = [0; 18];
        far.read_exact(&mut sent).await.unwrap();
        assert_eq!(sent[..8], [0x12, 1, 0, 13, 0, 0, 1, 0]);
        assert_eq!(&sent[8..], b"abcdeplain");
    }

    /// 받는 쪽: 패킷 여럿에 나뉜 레코드가 머리글 없이 이어진다. 한 바이트씩 와도 같다. 핸드셰이크가 끝나면 다음 바이트부터
    /// 싸지 않은 것이다.
    #[tokio::test]
    async fn wrapped_records_are_unwrapped() {
        let (near, mut far) = duplex(1);
        let mut io = PreloginIo::new(near);
        let writer = tokio::spawn(async move {
            far.write_all(&[0x12, 0, 0, 11, 0, 0, 1, 0]).await.unwrap();
            far.write_all(b"abc").await.unwrap();
            far.write_all(&[0x12, 0, 0, 8, 0, 0, 2, 0]).await.unwrap();
            far.write_all(&[0x12, 1, 0, 10, 0, 0, 3, 0]).await.unwrap();
            far.write_all(b"deplain").await.unwrap();
        });

        let mut records = [0; 5];
        io.read_exact(&mut records).await.unwrap();
        assert_eq!(&records, b"abcde");
        io.finish_handshake();
        let mut rest = String::new();
        io.read_to_string(&mut rest).await.unwrap();
        assert_eq!(rest, "plain");
        writer.await.unwrap();
    }
}
