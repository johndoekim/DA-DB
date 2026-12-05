//! 서버가 보낸 바이트에서 `ReadyForQuery`의 트랜잭션 상태를 읽는다.
//!
//! 서버는 응답마다 끝에 `ReadyForQuery`(`Z`)를 보내고 그 본문 한 바이트에 트랜잭션 상태(`I` 유휴, `T` 트랜잭션 안,
//! `E` 실패한 트랜잭션)를 싣는다. `tokio-postgres`는 이 메시지를 받고 버리므로, 소켓에서 읽은 바이트를 넘기기 전에
//! 메시지 경계를 따라가며 이 바이트만 엿본다. 본문은 길이만큼 건너뛰어 메시지 머리만 본다.
//!
//! 엿보는 곳은 두 층이다. 평문 연결은 소켓 스트림, TLS 연결은 복호화된 스트림이다. 소켓 층은 TLS로 바뀌면
//! (`SSLRequest`의 답 `S`) 더 보지 않는다. `tokio-postgres`는 받은 메시지를 처리하기 전에 소켓에서 읽으므로,
//! 결과 스트림이 끝나 `execute`·`next_chunk`가 돌아올 때 그 응답의 상태는 이미 기록되어 있다. 에러는 예외다.
//! 서버는 에러 응답을 바로 내보내고 `ReadyForQuery`는 그 뒤에 보내므로 [`ReadyLog::settle`]로 기다린다.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use dadb_core::{TransactionStatus, TransactionWatch};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::Notify;
use tokio_postgres::tls::{ChannelBinding, TlsStream};

/// 에러를 돌려주기 전에 그 요청의 `ReadyForQuery`를 기다리는 최대 시간. 서버는 에러 응답 바로 뒤에 보내므로 보통
/// 왕복 한 번도 걸리지 않는다. 오지 않는 경우(중간 장비가 멈춤)에 에러를 오래 붙잡지 않을 만큼이다.
pub(crate) const SETTLE_LIMIT: Duration = Duration::from_secs(1);

/// `ReadyForQuery` 메시지의 종류 바이트.
const READY_FOR_QUERY: u8 = b'Z';
/// 메시지 머리: 종류 1바이트와 길이(자신 포함) 4바이트.
const HEADER_LEN: usize = 5;
/// 길이 칸이 세는 자기 자신의 크기. 길이가 이보다 작으면 메시지가 아니다.
const LENGTH_LEN: usize = 4;

/// 메시지 경계를 따라가는 상태.
#[derive(Debug)]
enum State {
    /// `SSLRequest`의 답 한 바이트(`S`나 `N`)를 기다린다. 메시지 틀이 없는 바이트다.
    SslReply,
    /// 메시지 머리를 모으는 중이다. `got`바이트를 모았다.
    Header { buf: [u8; HEADER_LEN], got: usize },
    /// 본문 `left`바이트가 남았다. `ready`면 `ReadyForQuery`의 상태 바이트 하나다.
    Body { left: usize, ready: bool },
    /// TLS 층이 맡았다. 더 보지 않는다.
    Handed,
    /// 경계를 잃었다(메시지가 될 수 없는 길이). 더 보지 않는다.
    Lost,
}

/// 서버가 보낸 바이트에서 메시지 경계를 따라간다. I/O가 없는 상태 기계다.
pub(crate) struct Frames {
    state: State,
}

impl Frames {
    /// `ssl_request`면 `SSLRequest`의 답 한 바이트부터 읽는다(TLS 모드가 `Disable`이 아닌 소켓 층).
    pub(crate) fn new(ssl_request: bool) -> Self {
        let state = if ssl_request {
            State::SslReply
        } else {
            State::Header {
                buf: [0; HEADER_LEN],
                got: 0,
            }
        };
        Self { state }
    }

    /// TLS 층이 맡아 더 보지 않는다.
    #[cfg(test)]
    pub(crate) fn handed(&self) -> bool {
        matches!(self.state, State::Handed)
    }

    /// 경계를 잃어 더 보지 않는다.
    pub(crate) fn lost(&self) -> bool {
        matches!(self.state, State::Lost)
    }

    /// 읽은 바이트를 먹인다. 끝난 `ReadyForQuery`마다 상태 바이트로 `on_ready`를 부른다.
    pub(crate) fn feed(&mut self, mut bytes: &[u8], mut on_ready: impl FnMut(u8)) {
        while let Some((&first, rest)) = bytes.split_first() {
            match &mut self.state {
                State::Handed | State::Lost => return,
                State::SslReply => {
                    bytes = rest;
                    self.state = match first {
                        b'S' => State::Handed,
                        b'N' => State::Header {
                            buf: [0; HEADER_LEN],
                            got: 0,
                        },
                        _ => State::Lost,
                    };
                }
                State::Header { buf, got } => {
                    let take = (HEADER_LEN - *got).min(bytes.len());
                    buf[*got..*got + take].copy_from_slice(&bytes[..take]);
                    *got += take;
                    bytes = &bytes[take..];
                    if *got == HEADER_LEN {
                        let [kind, len @ ..] = *buf;
                        self.state = match usize::try_from(u32::from_be_bytes(len)) {
                            Ok(len) if len >= LENGTH_LEN => State::Body {
                                left: len - LENGTH_LEN,
                                ready: kind == READY_FOR_QUERY && len == LENGTH_LEN + 1,
                            },
                            _ => State::Lost,
                        };
                        self.end_empty_body();
                    }
                }
                State::Body { left, ready } => {
                    if *ready {
                        on_ready(first);
                    }
                    let take = (*left).min(bytes.len());
                    *left -= take;
                    *ready = false;
                    bytes = &bytes[take..];
                    self.end_empty_body();
                }
            }
        }
    }

    /// 본문을 다 건너뛰었으면 다음 머리로 간다.
    fn end_empty_body(&mut self) {
        if matches!(self.state, State::Body { left: 0, .. }) {
            self.state = State::Header {
                buf: [0; HEADER_LEN],
                got: 0,
            };
        }
    }
}

/// 연결 하나의 상태 기록. 소켓 층과 TLS 층의 관찰기가 같이 쓴다.
pub(crate) struct ReadyLog {
    status: Arc<TransactionWatch>,
    /// 지금까지 본 `ReadyForQuery` 수.
    seen: AtomicU64,
    arrived: Notify,
    /// 경계를 잃었거나 보지 않는 연결이라 더 기록되지 않는다.
    blind: AtomicBool,
}

impl ReadyLog {
    pub(crate) fn new() -> Self {
        Self {
            status: Arc::new(TransactionWatch::new()),
            seen: AtomicU64::new(0),
            arrived: Notify::new(),
            blind: AtomicBool::new(false),
        }
    }

    /// 상태 칸. 연결이 화면에 내준다.
    pub(crate) fn watch(&self) -> Arc<TransactionWatch> {
        Arc::clone(&self.status)
    }

    /// 지금까지 본 `ReadyForQuery` 수. 요청을 보내기 전에 적어 두고 [`Self::settle`]에 넘긴다.
    pub(crate) fn mark(&self) -> u64 {
        self.seen.load(Ordering::SeqCst)
    }

    /// `ReadyForQuery` 하나를 기록한다. 모르는 상태 바이트는 상태를 바꾸지 않고 수만 센다.
    pub(crate) fn record(&self, status: u8) {
        let status = match status {
            b'I' => Some(TransactionStatus::Idle),
            b'T' => Some(TransactionStatus::InTransaction),
            b'E' => Some(TransactionStatus::Failed),
            _ => None,
        };
        if let Some(status) = status {
            self.status.set(status);
        }
        self.seen.fetch_add(1, Ordering::SeqCst);
        self.arrived.notify_waiters();
    }

    /// 더 기록되지 않는다. 기다리는 쪽을 깨우고, 앞으로 기다리지 않게 한다.
    pub(crate) fn go_blind(&self) {
        self.blind.store(true, Ordering::SeqCst);
        self.arrived.notify_waiters();
    }

    /// `mark` 뒤에 `ReadyForQuery`가 올 때까지 기다린다. 최대 [`SETTLE_LIMIT`]이다.
    pub(crate) async fn settle(&self, mark: u64) {
        let arrived = async {
            loop {
                // 확인하기 전에 만들어 두어야 그사이 온 알림을 놓치지 않는다.
                let notified = self.arrived.notified();
                if self.seen.load(Ordering::SeqCst) > mark || self.blind.load(Ordering::SeqCst) {
                    return;
                }
                notified.await;
            }
        };
        let _ = tokio::time::timeout(SETTLE_LIMIT, arrived).await;
    }
}

/// 읽은 바이트를 [`Frames`]에 먹이는 스트림. 쓰기는 그대로 넘긴다.
pub(crate) struct Watched<S> {
    inner: S,
    frames: Frames,
    log: Arc<ReadyLog>,
}

impl<S> Watched<S> {
    pub(crate) fn new(inner: S, frames: Frames, log: Arc<ReadyLog>) -> Self {
        Self { inner, frames, log }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Watched<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        ready!(Pin::new(&mut this.inner).poll_read(cx, buf))?;
        let log = &this.log;
        this.frames
            .feed(&buf.filled()[before..], |status| log.record(status));
        if this.frames.lost() {
            log.go_blind();
        }
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Watched<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// TLS 층을 감쌌을 때 채널 바인딩(`SCRAM-SHA-256-PLUS`)은 안쪽 TLS 스트림의 것이다.
impl<S: TlsStream + Unpin> TlsStream for Watched<S> {
    fn channel_binding(&self) -> ChannelBinding {
        self.inner.channel_binding()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use dadb_core::TransactionStatus;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::time::Instant;

    use super::{Frames, ReadyLog, SETTLE_LIMIT, Watched};

    /// 서버 메시지 하나: 종류 1바이트, 길이(자신 포함) 4바이트, 본문.
    fn msg(kind: u8, body: &[u8]) -> Vec<u8> {
        let len = u32::try_from(body.len() + 4).unwrap();
        let mut out = vec![kind];
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    fn ready(status: u8) -> Vec<u8> {
        msg(b'Z', &[status])
    }

    fn row() -> Vec<u8> {
        // 열 하나, 값 "Z"(본문 안의 'Z' 바이트는 메시지로 세지 않는다)
        msg(b'D', &[0, 1, 0, 0, 0, 1, b'Z'])
    }

    fn complete() -> Vec<u8> {
        msg(b'C', b"SELECT 1\0")
    }

    fn error() -> Vec<u8> {
        msg(b'E', b"SERROR\0C22012\0Mdivision by zero\0\0")
    }

    fn reported(frames: &mut Frames, reads: &[&[u8]]) -> Vec<u8> {
        let mut seen = Vec::new();
        for bytes in reads {
            frames.feed(bytes, |status| seen.push(status));
        }
        seen
    }

    #[test]
    fn header_split_byte_by_byte() {
        let stream = [row(), complete(), ready(b'T')].concat();
        let reads: Vec<&[u8]> = stream.chunks(1).collect();
        assert_eq!(reported(&mut Frames::new(false), &reads), b"T");
    }

    #[test]
    fn long_body_across_reads_is_skipped() {
        let body = vec![b'Z'; 100_000];
        let stream = [msg(b'D', &body), ready(b'I')].concat();
        let (a, rest) = stream.split_at(3);
        let (b, c) = rest.split_at(60_000);
        assert_eq!(reported(&mut Frames::new(false), &[a, b, c]), b"I");
    }

    #[test]
    fn several_messages_in_one_read() {
        let stream = [ready(b'I'), row(), ready(b'T'), error(), ready(b'E')].concat();
        assert_eq!(reported(&mut Frames::new(false), &[&stream]), b"ITE");
    }

    #[test]
    fn ssl_reply_n_then_frames() {
        let mut frames = Frames::new(true);
        let stream = [&b"N"[..], &ready(b'I')].concat();
        assert_eq!(reported(&mut frames, &[&stream]), b"I");
        assert!(!frames.handed());
    }

    #[test]
    fn ssl_reply_s_hands_over() {
        let mut frames = Frames::new(true);
        let stream = [&b"S"[..], &ready(b'I')].concat();
        assert_eq!(reported(&mut frames, &[&stream]), b"");
        assert!(frames.handed());
        assert!(!frames.lost());
    }

    #[test]
    fn bad_length_stops_watching() {
        let mut frames = Frames::new(false);
        let stream = [&[b'D', 0, 0, 0, 3][..], &ready(b'T')].concat();
        assert_eq!(reported(&mut frames, &[&stream]), b"");
        assert!(frames.lost());
    }

    #[tokio::test(start_paused = true)]
    async fn settle_returns_after_next_ready() {
        let log = Arc::new(ReadyLog::new());
        let mark = log.mark();
        let recorder = {
            let log = Arc::clone(&log);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                log.record(b'E');
            })
        };
        let start = Instant::now();
        log.settle(mark).await;
        assert_eq!(start.elapsed(), Duration::from_millis(100));
        assert_eq!(log.watch().get(), TransactionStatus::Failed);
        recorder.await.unwrap();

        // 더 오지 않으면 상한까지만 기다린다.
        let mark = log.mark();
        let start = Instant::now();
        log.settle(mark).await;
        assert_eq!(start.elapsed(), SETTLE_LIMIT);
    }

    /// 경계를 잃은 연결에서는 기다리지 않는다. 에러마다 상한을 기다리게 되기 때문이다.
    #[tokio::test(start_paused = true)]
    async fn blind_log_does_not_wait() {
        let log = ReadyLog::new();
        let mark = log.mark();
        log.go_blind();
        let start = Instant::now();
        log.settle(mark).await;
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    #[tokio::test]
    async fn watched_stream_passes_bytes_and_records() {
        let (client, mut server) = tokio::io::duplex(16);
        let log = Arc::new(ReadyLog::new());
        let mut watched = Watched::new(client, Frames::new(false), Arc::clone(&log));
        let sent = [row(), ready(b'T')].concat();
        let writer = {
            let sent = sent.clone();
            tokio::spawn(async move {
                server.write_all(&sent).await.unwrap();
                server.shutdown().await.unwrap();
            })
        };
        let mut received = Vec::new();
        watched.read_to_end(&mut received).await.unwrap();
        writer.await.unwrap();

        assert_eq!(received, sent);
        assert_eq!(log.watch().get(), TransactionStatus::InTransaction);
        assert_eq!(log.mark(), 1);
    }

    #[tokio::test]
    async fn lost_frames_make_log_blind() {
        let (client, mut server) = tokio::io::duplex(64);
        let log = Arc::new(ReadyLog::new());
        let mut watched = Watched::new(client, Frames::new(false), Arc::clone(&log));
        server.write_all(&[b'D', 0, 0, 0, 1]).await.unwrap();
        drop(server);
        let mut received = Vec::new();
        watched.read_to_end(&mut received).await.unwrap();

        let start = std::time::Instant::now();
        log.settle(log.mark()).await;
        assert!(start.elapsed() < Duration::from_millis(100));
    }
}
