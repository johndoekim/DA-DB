//! 요청 하나와 그 응답. 소켓은 뒤에서 도는 작업이 읽는다.
//!
//! 작업으로 나눈 까닭은 둘이다.
//!
//! - 서버는 보낼 것이 막힌 채 30초(`http_send_timeout`)가 지나면 연결을 끊는다. 앱은 다 받지 않은 결과를 몇 분 동안 열어
//!   두므로, 앱이 당기지 않는 동안에도 조금씩 받아 메모리에 둔다.
//! - 기다리던 호출을 어디서 버려도 읽던 자리를 잃지 않는다.
//!
//! 끝까지 받지 않고 버리면 소켓을 닫는다. 서버는 보내던 결과를 멈춘다.

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use dadb_driver_net::Stream;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::Notify;

use crate::http::{BadResponse, Head, parse_head};

/// 소켓에서 한 번에 읽는 크기.
const PIECE: usize = 64 * 1024;

/// 받아 두고 앱이 가져가지 않은 것이 이만큼이면 읽기를 쉰다.
const ENOUGH: usize = 1024 * 1024;

/// 쉬는 동안 이만큼 지날 때마다 [`SIP`]만큼 더 받는다.
const PATIENCE: Duration = Duration::from_secs(5);

/// 쉬는 동안 한 번에 더 받는 크기. 서버는 소켓의 보내기 버퍼(Linux에서 최대 4 MB)가 3분의 1쯤 비어야 다시 보낸다. SSH 터널에서는
/// 창이 1 `MiB`씩 열려 더 걸린다. 서버가 다시 보낼 때까지 받아야 한 것은 재 보니 많아야 2.15 `MiB`였다(#246). 25초 안에
/// 3.75 `MiB`를 받는다. 10초마다 1 `MiB`는 터널에서 가끔 끊겼다.
const SIP: usize = 768 * 1024;

/// 쉬는 동안 받아 두는 상한. 앱이 결과를 열어 두는 5분 동안은 50 `MiB`쯤이다.
const HOARD: usize = 64 * 1024 * 1024;

/// 응답이 끝난 모양.
#[derive(Debug)]
pub(crate) enum End {
    /// 온전히 끝났다.
    Whole,
    /// 끝나기 전에 끊겼다. 소켓 에러가 있으면 담는다.
    Cut(Option<io::Error>),
    /// HTTP로 읽을 수 없다.
    Bad(BadResponse),
    /// 취소가 소켓을 닫았다([`HangUp`]).
    HungUp,
}

/// 다음 요청에 다시 쓸 수 있는 연결.
pub(crate) struct Idle {
    pub stream: Stream,
    /// 이때까지는 서버가 끊지 않는다. 서버가 알린 시간의 절반이다.
    pub until: Instant,
}

/// 보낸 요청 하나.
pub(crate) struct Exchange(Arc<Shared>);

struct Shared {
    state: Mutex<State>,
    /// 받는 쪽을 깨운다. 머리, 자료, 끝이 생겼다.
    arrived: Notify,
    /// 읽는 작업을 깨운다. 자료를 가져갔다.
    taken: Notify,
    /// 읽는 작업을 멈춘다. 받는 쪽이 버렸거나 취소가 소켓을 닫는다.
    dropped: Notify,
}

#[derive(Default)]
struct State {
    head: Option<Head>,
    pieces: VecDeque<Vec<u8>>,
    /// `pieces`의 바이트 수.
    held: usize,
    end: Option<End>,
    idle: Option<Idle>,
}

/// 결과를 받던 소켓을 닫는 길. 보내다 막힌 문장은 멈추라는 요청을 받아도 막힌 것이 풀려야 멈춘다. 남은 것을 받아서 풀면 서버가 묶음
/// 하나(수십 MB일 수 있다)를 다 보낸 뒤에야 멈춰, 느린 회선에서는 취소가 몇 초씩 걸린다.
pub(crate) struct HangUp(Arc<Shared>);

impl std::fmt::Debug for HangUp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HangUp")
    }
}

impl HangUp {
    /// 소켓을 닫는다. 받아 둔 자료는 남고, 이미 끝난 응답은 그대로다.
    pub(crate) fn now(&self) {
        self.0.put(|state| {
            state.end.get_or_insert(End::HungUp);
        });
        self.0.dropped.notify_one();
    }
}

impl Exchange {
    /// `stream`에 `request`를 보내기 시작한다. tokio 런타임 안에서 부른다.
    pub(crate) fn start(stream: Stream, request: Vec<u8>) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            arrived: Notify::new(),
            taken: Notify::new(),
            dropped: Notify::new(),
        });
        tokio::spawn(run(Arc::clone(&shared), stream, request));
        Self(shared)
    }

    /// 응답의 머리를 기다린다. 머리가 오기 전에 끝났으면 `None`이고 까닭은 [`Exchange::end`]에 있다.
    ///
    /// 어디서 버려도 된다. 다시 부르면 같은 것을 준다.
    pub(crate) async fn head(&self) -> Option<Head> {
        self.0
            .wait(|state| match (&state.head, &state.end) {
                (Some(head), _) => Some(Some(head.clone())),
                (None, Some(_)) => Some(None),
                (None, None) => None,
            })
            .await
    }

    /// 다음 자료를 기다린다. 끝났으면 `None`이다. 어디서 버려도 자료를 잃지 않는다.
    pub(crate) async fn next(&self) -> Option<Vec<u8>> {
        let piece = self
            .0
            .wait(|state| match state.pieces.pop_front() {
                Some(piece) => {
                    state.held -= piece.len();
                    Some(Some(piece))
                }
                None => state.end.is_some().then_some(None),
            })
            .await;
        self.0.taken.notify_one();
        piece
    }

    /// 남은 자료를 모두 받는다. `limit`을 넘는 것은 버린다.
    pub(crate) async fn rest(&self, limit: usize) -> Vec<u8> {
        let mut all = Vec::new();
        while let Some(piece) = self.next().await {
            let room = limit.saturating_sub(all.len()).min(piece.len());
            all.extend_from_slice(&piece[..room]);
        }
        all
    }

    /// 서버가 보낼 것을 모두 보냈는지(끊긴 것도 끝이다).
    pub(crate) fn ended(&self) -> bool {
        self.0.lock().end.is_some()
    }

    /// 끝난 모양. 자료를 모두 가져간 뒤에 부른다. 한 번만 준다.
    pub(crate) fn end(&self) -> Option<End> {
        self.0.lock().end.take()
    }

    pub(crate) fn hang_up(&self) -> HangUp {
        HangUp(Arc::clone(&self.0))
    }

    /// 취소가 소켓을 닫았는지.
    pub(crate) fn hung_up(&self) -> bool {
        matches!(self.0.lock().end, Some(End::HungUp))
    }

    /// 응답이 끝난 연결. 다시 쓸 수 없으면 `None`이다.
    pub(crate) fn idle(&self) -> Option<Idle> {
        self.0.lock().idle.take()
    }
}

impl Drop for Exchange {
    fn drop(&mut self) {
        self.0.dropped.notify_one();
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn wait<T>(&self, mut look: impl FnMut(&mut State) -> Option<T>) -> T {
        loop {
            if let Some(found) = look(&mut self.lock()) {
                return found;
            }
            self.arrived.notified().await;
        }
    }

    fn put(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.lock());
        self.arrived.notify_one();
    }

    /// 더 읽어도 될 때까지 기다린다. 앱이 당기지 않아 [`PATIENCE`]가 지났으면 그래도 받을 크기를 준다.
    async fn room(&self) -> usize {
        loop {
            let held = self.lock().held;
            if held < ENOUGH {
                return 0;
            }
            let taken = tokio::time::timeout(PATIENCE, self.taken.notified()).await;
            if taken.is_err() && held < HOARD {
                return SIP;
            }
        }
    }
}

/// 작업이 어떻게 끝나든 받는 쪽이 끝을 알게 한다.
struct Finish(Arc<Shared>);

impl Drop for Finish {
    fn drop(&mut self) {
        self.0.put(|state| {
            state.end.get_or_insert(End::Cut(None));
        });
    }
}

async fn run(shared: Arc<Shared>, mut stream: Stream, request: Vec<u8>) {
    let finish = Finish(Arc::clone(&shared));
    let end = tokio::select! {
        end = converse(&shared, &mut stream, request) => end,
        () = shared.dropped.notified() => return,
    };
    shared.put(|state| {
        if let (End::Whole, Some(alive)) = (&end, state.head.as_ref().and_then(Head::keep_alive)) {
            state.idle = Some(Idle {
                stream,
                until: Instant::now() + alive / 2,
            });
        }
        state.end = Some(end);
    });
    drop(finish);
}

/// 요청을 보내고 응답을 끝까지 읽는다.
async fn converse(shared: &Shared, stream: &mut Stream, request: Vec<u8>) -> End {
    let sent = async {
        stream.write_all(&request).await?;
        stream.flush().await
    }
    .await;
    drop(request);
    let mut buffer = vec![0; PIECE];
    let mut received = Vec::new();
    let head = loop {
        match parse_head(&received) {
            // 본문 앞의 안내(1xx)다.
            Ok(Some((head, end))) if head.status < 200 => {
                received.drain(..end);
                continue;
            }
            Ok(Some((head, end))) => {
                received.drain(..end);
                break head;
            }
            Ok(None) => {}
            Err(bad) => return End::Bad(bad),
        }
        match stream.read(&mut buffer).await {
            // 다 보내지 못했어도 서버가 까닭을 답했을 수 있어 읽어 본 것이다.
            Ok(0) => return End::Cut(sent.err()),
            Err(err) => return End::Cut(Some(sent.err().unwrap_or(err))),
            Ok(read) => received.extend_from_slice(&buffer[..read]),
        }
    };
    let mut body = match head.body() {
        Ok(body) => body,
        Err(bad) => return End::Bad(bad),
    };
    shared.put(|state| state.head = Some(head));
    let mut sip = 0;
    loop {
        let mut data = Vec::with_capacity(received.len());
        if let Err(bad) = body.push(&received, &mut data) {
            return End::Bad(bad);
        }
        if !data.is_empty() {
            shared.put(|state| {
                state.held += data.len();
                state.pieces.push_back(data);
            });
        }
        if body.is_done() {
            return End::Whole;
        }
        if sip == 0 {
            sip = shared.room().await;
        }
        match stream.read(&mut buffer).await {
            Ok(0) if body.may_close() => return End::Whole,
            Ok(0) => return End::Cut(None),
            Err(err) => return End::Cut(Some(err)),
            Ok(read) => {
                sip = sip.saturating_sub(read);
                received.clear();
                received.extend_from_slice(&buffer[..read]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use dadb_driver_net::{NetStream, Stream};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream};

    use super::{ENOUGH, End, Exchange, PATIENCE, SIP};
    use crate::http::BadResponse;

    /// 보낸 요청과 서버 쪽 끝.
    fn exchange(request: &[u8]) -> (Exchange, DuplexStream) {
        let (near, far) = tokio::io::duplex(1024);
        let stream = Stream::Plain(NetStream::Tunnel(Box::new(near)));
        (Exchange::start(stream, request.to_vec()), far)
    }

    async fn asked(far: &mut DuplexStream, request: &[u8]) {
        let mut read = vec![0; request.len()];
        far.read_exact(&mut read).await.unwrap();
        assert_eq!(read, request);
    }

    async fn answer(far: &mut DuplexStream, text: &str) {
        far.write_all(text.as_bytes()).await.unwrap();
    }

    #[tokio::test]
    async fn response_is_read_and_the_socket_comes_back() {
        let (first, mut far) = exchange(b"ASK");
        asked(&mut far, b"ASK").await;
        answer(&mut far, "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\n").await;
        answer(&mut far, "Transfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n").await;

        assert_eq!(first.head().await.unwrap().status, 200);
        assert_eq!(first.next().await.unwrap(), b"abc");
        assert!(!first.ended());

        answer(&mut far, "2\r\nde\r\n0\r\n\r\n").await;
        assert_eq!(first.rest(100).await, b"de");
        assert!(matches!(first.end(), Some(End::Whole)));

        let idle = first.idle().unwrap();
        let second = Exchange::start(idle.stream, b"MORE".to_vec());
        asked(&mut far, b"MORE").await;
        answer(&mut far, "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").await;
        assert_eq!(second.next().await, None);
    }

    /// 끊기기 전까지 받은 것은 남는다. 끊긴 연결은 다시 쓰지 않는다.
    #[tokio::test]
    async fn cut_response_keeps_what_arrived() {
        let (exchange, mut far) = exchange(b"");
        answer(
            &mut far,
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nabc",
        )
        .await;
        drop(far);

        assert_eq!(exchange.rest(2).await, b"ab");
        assert!(matches!(exchange.end(), Some(End::Cut(None))));
        assert!(exchange.idle().is_none());
    }

    #[tokio::test]
    async fn silent_and_foreign_servers_give_no_head() {
        let (silent, far) = exchange(b"");
        drop(far);
        assert!(silent.head().await.is_none());
        assert!(matches!(silent.end(), Some(End::Cut(_))));

        let (foreign, mut far) = exchange(b"");
        answer(&mut far, "SSH-2.0-OpenSSH").await;
        assert!(foreign.head().await.is_none());
        assert!(matches!(
            foreign.end(),
            Some(End::Bad(BadResponse::NotHttp))
        ));
    }

    /// 서버가 요청을 다 읽지 않고 거절해도 그 답을 읽는다.
    #[tokio::test]
    async fn early_answer_to_a_large_request_is_read() {
        let (exchange, mut far) = exchange(&vec![b'x'; 100_000]);
        answer(&mut far, "HTTP/1.1 403 Forbidden\r\n\r\nno").await;
        drop(far);

        assert_eq!(exchange.head().await.unwrap().status, 403);
        assert_eq!(exchange.rest(10).await, b"no");
    }

    /// 버리면 소켓을 닫아 서버가 보내기를 멈춘다.
    #[tokio::test]
    async fn dropping_closes_the_socket() {
        let (exchange, mut far) = exchange(b"");
        drop(exchange);

        assert_eq!(far.read(&mut [0; 8]).await.unwrap(), 0);
    }

    /// 취소가 소켓을 닫으면 서버의 막힌 보내기가 바로 끝난다. 받아 둔 것은 남는다.
    #[tokio::test]
    async fn hanging_up_ends_a_blocked_sender() {
        let (exchange, mut far) = exchange(b"");
        answer(&mut far, "HTTP/1.1 200 OK\r\n\r\nabc").await;
        assert_eq!(exchange.next().await.unwrap(), b"abc");
        let sending = tokio::spawn(async move { while far.write_all(&[7; 1000]).await.is_ok() {} });

        exchange.hang_up().now();
        sending.await.unwrap();

        while let Some(piece) = exchange.next().await {
            assert!(piece.iter().all(|byte| *byte == 7));
        }
        assert!(exchange.hung_up());
        assert!(exchange.idle().is_none());
    }

    /// 다 받은 응답은 취소가 늦게 닿아도 온전하다.
    #[tokio::test]
    async fn hanging_up_late_changes_nothing() {
        let (exchange, mut far) = exchange(b"");
        answer(&mut far, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nab").await;
        assert_eq!(exchange.next().await.unwrap(), b"ab");
        assert_eq!(exchange.next().await, None);

        exchange.hang_up().now();
        assert!(matches!(exchange.end(), Some(End::Whole)));
    }

    /// 앱이 당기지 않으면 다 받지 않고, 쉬는 동안 정해진 만큼씩만 더 받는다.
    #[tokio::test(start_paused = true)]
    async fn paused_result_is_sipped() {
        let (exchange, mut far) = exchange(b"");
        answer(&mut far, "HTTP/1.1 200 OK\r\n\r\n").await;
        let sent = Arc::new(AtomicUsize::new(0));
        let sending = Arc::clone(&sent);
        tokio::spawn(async move {
            while far.write_all(&[7; 1000]).await.is_ok() {
                sending.fetch_add(1000, Ordering::SeqCst);
            }
        });
        exchange.head().await.unwrap();
        // 한 번에 읽는 크기와 파이프만큼은 더 받을 수 있다.
        let about = |bytes: usize| bytes..bytes + 3 * 64 * 1024;

        tokio::time::sleep(PATIENCE / 2).await;
        let first = sent.load(Ordering::SeqCst);
        assert!(about(ENOUGH).contains(&first), "{first}");
        tokio::time::sleep(3 * PATIENCE).await;
        let later = sent.load(Ordering::SeqCst);
        assert!(about(ENOUGH + 3 * SIP).contains(&later), "{later}");

        // 다시 당기면 쌓아 둔 것부터 이어서 준다.
        let mut read = 0;
        while read < 2 * ENOUGH {
            let piece = exchange.next().await.unwrap();
            assert!(piece.iter().all(|byte| *byte == 7));
            read += piece.len();
        }
    }

    /// 서버는 보내기 버퍼가 꽤 비어야 다시 보내고, 30초 동안 보내지 못하면 끊는다. 앱이 결과를 열어 두는 5분 동안 끊기지 않는다.
    #[tokio::test(start_paused = true)]
    async fn paused_result_outlives_the_send_timeout() {
        // 진짜 서버에서 잰 최대는 SSH 터널의 2.15 MiB다.
        const ROOM: usize = 7 * 1024 * 1024 / 2;
        let (exchange, mut far) = exchange(b"");
        answer(&mut far, "HTTP/1.1 200 OK\r\n\r\n").await;
        tokio::spawn(async move {
            let block = vec![7; ROOM];
            let limit = Duration::from_secs(30);
            while matches!(
                tokio::time::timeout(limit, far.write_all(&block)).await,
                Ok(Ok(()))
            ) {}
        });
        exchange.head().await.unwrap();

        tokio::time::sleep(Duration::from_mins(5)).await;
        assert!(!exchange.ended());
    }
}
