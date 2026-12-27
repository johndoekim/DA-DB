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
//!
//! 기다리는 것은 "마지막 에러 응답 뒤의 `ReadyForQuery`"다. 요청을 보낸 뒤 처음 온 `ReadyForQuery`를 기다리면 안
//! 된다. 버린 결과의 남은 응답이나 `prepare`가 읽지 않고 남긴 응답의 `ReadyForQuery`가 그 사이에 닿을 수 있다.
//! 서버는 에러 뒤 `Sync`까지 받은 것을 버리고 `ReadyForQuery`를 보내므로, 에러 응답 다음의 `ReadyForQuery`가 그
//! 요청의 답이다.
//!
//! 명령이 끝났다는 응답(`CommandComplete`)의 태그도 `tokio-postgres`가 영향받은 행 수만 꺼내고 버린다. 실패한
//! 트랜잭션의 `COMMIT`은 에러 없이 태그 `ROLLBACK`으로 끝나므로, 응답 주기(`ReadyForQuery`까지)마다 이 태그가
//! 있었는지 적는다. 행 수가 없는 태그(`COMMIT`, `CREATE TABLE` 등)도 `tokio-postgres`는 0행으로 바꾸므로 같은 주기에
//! 적는다(#63, 53-1). 본문을 읽는 것은 [`TAG_MAX`]바이트 이하의 `CommandComplete`뿐이고, 다른 메시지는 길이만큼
//! 건너뛴다.
//!
//! 읽기가 끝(0바이트)이나 에러로 끝나면 더 올 응답이 없으므로 기다리는 쪽을 깨운다(#63, 35-3).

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
/// `Authentication…` 메시지의 종류 바이트. 서버가 로그인에 처음 답하는 메시지다.
const AUTHENTICATION: u8 = b'R';
/// `ErrorResponse` 메시지의 종류 바이트.
const ERROR_RESPONSE: u8 = b'E';
/// `CommandComplete` 메시지의 종류 바이트.
const COMMAND_COMPLETE: u8 = b'C';
/// 트랜잭션을 롤백했다는 `CommandComplete`의 본문(태그와 끝의 NUL).
const ROLLBACK_TAG: &[u8] = b"ROLLBACK\0";
/// 본문을 읽는 `CommandComplete`의 최대 길이(태그와 끝의 NUL). 서버 태그는 이보다 짧다(`INSERT 0 123456789` 등).
const TAG_MAX: usize = 64;
/// 영향받은 행 수를 싣는 태그의 첫 단어. 그 밖의 태그는 행 수가 없다.
const COUNTED_TAGS: [&[u8]; 8] = [
    b"INSERT", b"UPDATE", b"DELETE", b"SELECT", b"MERGE", b"COPY", b"FETCH", b"MOVE",
];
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
    /// [`TAG_MAX`] 이하인 `CommandComplete`의 본문을 모은다. `len`바이트 가운데 `got`바이트를 모았다.
    Tag {
        buf: [u8; TAG_MAX],
        got: usize,
        len: usize,
    },
    /// TLS 층이 맡았다. 더 보지 않는다.
    Handed,
    /// 경계를 잃었다(메시지가 될 수 없는 길이). 더 보지 않는다.
    Lost,
}

/// [`Frames`]가 알리는 메시지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    /// 로그인에 답하는 메시지(`Authentication…`)의 머리를 읽었다.
    Login,
    /// `ErrorResponse`의 머리를 읽었다.
    Error,
    /// `ReadyForQuery`를 다 읽었다. 본문의 상태 바이트다.
    Ready(u8),
    /// 태그가 `ROLLBACK`인 `CommandComplete`를 다 읽었다.
    Rollback,
    /// 행 수가 없는 태그(`COMMIT`, `CREATE TABLE` 등)의 `CommandComplete`를 다 읽었다.
    Uncounted,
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

    /// 읽은 바이트를 먹인다. 에러 응답의 머리, 끝난 `ReadyForQuery`, 끝난 `ROLLBACK` 태그마다 `on_event`를 부른다.
    pub(crate) fn feed(&mut self, mut bytes: &[u8], mut on_event: impl FnMut(Event)) {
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
                        match kind {
                            AUTHENTICATION => on_event(Event::Login),
                            ERROR_RESPONSE => on_event(Event::Error),
                            _ => {}
                        }
                        self.state = match usize::try_from(u32::from_be_bytes(len)) {
                            Ok(len)
                                if kind == COMMAND_COMPLETE
                                    && len > LENGTH_LEN
                                    && len - LENGTH_LEN <= TAG_MAX =>
                            {
                                State::Tag {
                                    buf: [0; TAG_MAX],
                                    got: 0,
                                    len: len - LENGTH_LEN,
                                }
                            }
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
                        on_event(Event::Ready(first));
                    }
                    let take = (*left).min(bytes.len());
                    *left -= take;
                    *ready = false;
                    bytes = &bytes[take..];
                    self.end_empty_body();
                }
                State::Tag { buf, got, len } => {
                    let take = (*len - *got).min(bytes.len());
                    buf[*got..*got + take].copy_from_slice(&bytes[..take]);
                    *got += take;
                    bytes = &bytes[take..];
                    if *got == *len {
                        let body = &buf[..*len];
                        if body == ROLLBACK_TAG {
                            on_event(Event::Rollback);
                        }
                        if !tag_has_count(body) {
                            on_event(Event::Uncounted);
                        }
                        self.state = State::Header {
                            buf: [0; HEADER_LEN],
                            got: 0,
                        };
                    }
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

/// `CommandComplete` 본문(태그와 끝의 NUL)이 영향받은 행 수를 싣는지. 첫 단어로 본다.
fn tag_has_count(body: &[u8]) -> bool {
    let first = body
        .split(|byte| *byte == b' ' || *byte == 0)
        .next()
        .unwrap_or_default();
    COUNTED_TAGS.contains(&first)
}

/// 연결 하나의 상태 기록. 소켓 층과 TLS 층의 관찰기가 같이 쓴다. 한 번에 한 층만 기록한다.
pub(crate) struct ReadyLog {
    /// 화면이 보는 상태 칸.
    status: Arc<TransactionWatch>,
    /// 서버가 마지막으로 알린 상태. 실패를 붙잡는 동안에는 [`Self::status`]와 다를 수 있다.
    server: TransactionWatch,
    /// 되돌릴 수 있는 읽기가 돈다. 실패를 상태 칸에 바로 보이지 않는다(#122).
    holds_failure: AtomicBool,
    /// 지금까지 본 에러 응답 수.
    errors: AtomicU64,
    /// 마지막 `ReadyForQuery`를 받을 때의 에러 응답 수. 이것이 `errors`보다 작으면 답을 받지 못한 에러가 있다.
    answered: AtomicU64,
    arrived: Notify,
    /// 경계를 잃었거나 보지 않는 연결이라 더 기록되지 않는다.
    blind: AtomicBool,
    /// 지금 응답 주기(마지막 `ReadyForQuery` 뒤)에 `ROLLBACK` 태그를 봤다.
    rollback_seen: AtomicBool,
    /// 마지막으로 끝난 응답 주기에 `ROLLBACK` 태그가 있었다.
    last_rolled_back: AtomicBool,
    /// 지금 응답 주기에 행 수가 없는 태그를 봤다.
    uncounted_seen: AtomicBool,
    /// 마지막으로 끝난 응답 주기에 행 수가 없는 태그가 있었다.
    last_uncounted: AtomicBool,
    /// 읽기가 끝나거나(0바이트) 에러가 났다. 더 올 응답이 없다.
    closed: AtomicBool,
    /// 끝까지 읽지 않고 놓은 결과가 있다. 소켓을 보고 적는 것이 아니라 결과 스트림이 버려질 때 적는다(27-12).
    abandoned: AtomicBool,
    /// 실행 앞에 끼운 준비가 알린 결과 열이 처음 준비할 때와 다르다(`unnamed.rs`, #117).
    columns_changed: AtomicBool,
    /// 서버가 로그인에 답하기 시작했다(#182).
    login_answered: AtomicBool,
}

impl ReadyLog {
    pub(crate) fn new() -> Self {
        Self {
            status: Arc::new(TransactionWatch::new()),
            server: TransactionWatch::new(),
            holds_failure: AtomicBool::new(false),
            errors: AtomicU64::new(0),
            answered: AtomicU64::new(0),
            arrived: Notify::new(),
            blind: AtomicBool::new(false),
            rollback_seen: AtomicBool::new(false),
            last_rolled_back: AtomicBool::new(false),
            uncounted_seen: AtomicBool::new(false),
            last_uncounted: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            abandoned: AtomicBool::new(false),
            columns_changed: AtomicBool::new(false),
            login_answered: AtomicBool::new(false),
        }
    }

    /// 서버가 로그인에 답하기 시작했는지. 그 뒤에 끊긴 것은 클라이언트 인증서를 받지 않은 것이 아니다(#182).
    pub(crate) fn login_answered(&self) -> bool {
        self.login_answered.load(Ordering::SeqCst)
    }

    /// 준비한 뒤 실행하기 전에 결과 열이 바뀌었다.
    pub(crate) fn record_columns_changed(&self) {
        self.columns_changed.store(true, Ordering::SeqCst);
    }

    /// 결과 열이 바뀌었는지 보고 지운다.
    pub(crate) fn take_columns_changed(&self) -> bool {
        self.columns_changed.swap(false, Ordering::SeqCst)
    }

    /// 결과를 끝까지 읽지 않고 놓았다. 연결 작업이 그 남은 응답을 받아서 버린다.
    pub(crate) fn abandon(&self) {
        self.abandoned.store(true, Ordering::SeqCst);
    }

    /// 놓은 결과가 있는지.
    pub(crate) fn is_abandoned(&self) -> bool {
        self.abandoned.load(Ordering::SeqCst)
    }

    /// 놓은 결과가 있었는지 보고 지운다.
    pub(crate) fn take_abandoned(&self) -> bool {
        self.abandoned.swap(false, Ordering::SeqCst)
    }

    /// 서버가 마지막으로 알린 트랜잭션 상태.
    pub(crate) fn server_status(&self) -> TransactionStatus {
        self.server.get()
    }

    /// 트랜잭션이 실패해도 [`Self::release_failure`]까지 상태 칸에 보이지 않는다. 취소된 읽기는 드라이버가 곧 되돌리므로,
    /// 그사이(왕복 한 번) 화면이 실패로 깜박이지 않게 한다(#122).
    pub(crate) fn hold_failure(&self) {
        self.holds_failure.store(true, Ordering::SeqCst);
    }

    /// 실패를 붙잡고 있는지. 되돌릴 수 있는 읽기를 아직 끝맺지 않았다.
    pub(crate) fn holds_failure(&self) -> bool {
        self.holds_failure.load(Ordering::SeqCst)
    }

    /// 붙잡기를 끝내고 서버가 마지막으로 알린 상태를 보인다. 기다리는 응답이 없을 때 부른다.
    pub(crate) fn release_failure(&self) {
        if self.holds_failure.swap(false, Ordering::SeqCst) {
            self.status.set(self.server.get());
        }
    }

    /// 상태 칸. 연결이 화면에 내준다.
    pub(crate) fn watch(&self) -> Arc<TransactionWatch> {
        Arc::clone(&self.status)
    }

    /// 에러 응답 하나를 센다.
    pub(crate) fn record_error(&self) {
        self.errors.fetch_add(1, Ordering::SeqCst);
    }

    /// 지금 응답 주기에 `ROLLBACK` 태그를 봤다.
    pub(crate) fn record_rollback(&self) {
        self.rollback_seen.store(true, Ordering::SeqCst);
    }

    /// 지금 응답 주기에 행 수가 없는 태그를 봤다.
    pub(crate) fn record_uncounted(&self) {
        self.uncounted_seen.store(true, Ordering::SeqCst);
    }

    /// 마지막으로 끝난 응답 주기에 행 수가 없는 태그가 있었는지(#63, 53-1). 경계를 잃은 연결은 `false`다(행 수를
    /// `tokio-postgres`의 값대로 둔다).
    pub(crate) fn last_cycle_uncounted(&self) -> bool {
        !self.blind.load(Ordering::SeqCst) && self.last_uncounted.load(Ordering::SeqCst)
    }

    /// 경계를 잃어 상태를 알 수 없다(그때 상태 칸은 "트랜잭션 안"이다, [`Self::go_blind`]).
    pub(crate) fn is_blind(&self) -> bool {
        self.blind.load(Ordering::SeqCst)
    }

    /// 읽기가 끝나거나 에러가 났다. 더 올 응답이 없으므로 기다리는 쪽을 깨우고 앞으로 기다리지 않게 한다.
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.arrived.notify_waiters();
    }

    /// 마지막으로 끝난 응답 주기(`ReadyForQuery`까지)에 `ROLLBACK` 태그가 있었는지.
    ///
    /// 열 없는 결과를 `ReadyForQuery`까지 받은 `execute`가 읽으면 그 문장의 실행 주기다. 서버는 응답을 요청 순서대로
    /// 보내므로 앞 주기(버린 결과의 남은 응답, prepare)는 모두 먼저 끝났다. 경계를 잃은 연결은 더 기록되지 않아
    /// 앞 주기의 값이 남으므로 `false`다.
    pub(crate) fn last_cycle_rolled_back(&self) -> bool {
        !self.blind.load(Ordering::SeqCst) && self.last_rolled_back.load(Ordering::SeqCst)
    }

    /// `ReadyForQuery` 하나를 기록한다. 그때까지 센 에러는 답을 받았다. 모르는 상태 바이트는 상태를 바꾸지 않는다.
    /// 응답 주기가 끝났으므로 그 주기에 `ROLLBACK` 태그가 있었는지 옮겨 적고 다음 주기를 비운다.
    pub(crate) fn record(&self, status: u8) {
        self.last_rolled_back.store(
            self.rollback_seen.swap(false, Ordering::SeqCst),
            Ordering::SeqCst,
        );
        self.last_uncounted.store(
            self.uncounted_seen.swap(false, Ordering::SeqCst),
            Ordering::SeqCst,
        );
        let status = match status {
            b'I' => Some(TransactionStatus::Idle),
            b'T' => Some(TransactionStatus::InTransaction),
            b'E' => Some(TransactionStatus::Failed),
            _ => None,
        };
        if let Some(status) = status {
            self.server.set(status);
            if status != TransactionStatus::Failed || !self.holds_failure() {
                self.status.set(status);
            }
        }
        // 상태를 쓴 뒤에 답을 받았다고 적는다. 기다리던 쪽이 깨어날 때 상태가 이미 써져 있다.
        self.answered
            .store(self.errors.load(Ordering::SeqCst), Ordering::SeqCst);
        self.arrived.notify_waiters();
    }

    /// 더 기록되지 않는다. 기다리는 쪽을 깨우고, 앞으로 기다리지 않게 한다.
    ///
    /// 상태 칸은 "트랜잭션 안"으로 둔다. 앞으로의 상태를 알 수 없으니 잃을 작업이 있다고 보는 쪽이 안전하다. 화면은
    /// 연결을 버리기 전에 묻는다. 이 연결에서는 저장점으로 되돌리지 못하므로(#122) 트랜잭션 안의 읽기를 취소하면
    /// 트랜잭션이 실패한다. 서버가 규약을 지키면 여기 오지 않는다.
    pub(crate) fn go_blind(&self) {
        self.server.set(TransactionStatus::InTransaction);
        self.status.set(TransactionStatus::InTransaction);
        self.blind.store(true, Ordering::SeqCst);
        self.arrived.notify_waiters();
    }

    /// 지금까지 센 에러 응답이 모두 `ReadyForQuery`로 답을 받았는지. 더 올 답이 없는 연결(경계를 잃음, 끊김)도 참이다.
    pub(crate) fn is_settled(&self) -> bool {
        self.has_answered(self.errors.load(Ordering::SeqCst))
    }

    fn has_answered(&self, errors: u64) -> bool {
        self.answered.load(Ordering::SeqCst) >= errors
            || self.blind.load(Ordering::SeqCst)
            || self.closed.load(Ordering::SeqCst)
    }

    /// 지금까지 센 에러 응답이 모두 `ReadyForQuery`로 답을 받을 때까지 기다린다. 최대 [`SETTLE_LIMIT`]이다.
    ///
    /// 드라이버가 서버 에러를 받았다면 관찰기는 그 에러 응답을 이미 셌다(바이트를 해독하기 전에 본다). 그래서
    /// 부를 때의 에러 수를 기준으로 삼으면 그 에러의 답을 기다리게 된다. 답을 받지 못한 에러가 없으면 바로 돌아온다.
    pub(crate) async fn settle(&self) {
        let target = self.errors.load(Ordering::SeqCst);
        let arrived = async {
            loop {
                // 확인하기 전에 만들어 두어야 그사이 온 알림을 놓치지 않는다.
                let notified = self.arrived.notified();
                if self.has_answered(target) {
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
        let room = buf.remaining() > 0;
        let read = ready!(Pin::new(&mut this.inner).poll_read(cx, buf));
        // 자리가 있는데 0바이트면 끝이다. 끝이나 에러 뒤로는 응답이 오지 않는다(35-3).
        if read.is_err() || (room && buf.filled().len() == before) {
            this.log.close();
        }
        read?;
        let log = &this.log;
        this.frames
            .feed(&buf.filled()[before..], |event| match event {
                Event::Login => log.login_answered.store(true, Ordering::SeqCst),
                Event::Error => log.record_error(),
                Event::Ready(status) => log.record(status),
                Event::Rollback => log.record_rollback(),
                Event::Uncounted => log.record_uncounted(),
            });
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

    use super::{Event, Frames, ReadyLog, SETTLE_LIMIT, Watched};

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

    fn tag(tag: &str) -> Vec<u8> {
        msg(b'C', &[tag.as_bytes(), b"\0"].concat())
    }

    /// 먹인 바이트에서 알린 것. `ReadyForQuery`는 상태 바이트, 에러 응답은 `!`, `ROLLBACK` 태그는 `R`, 로그인에 답한 것은 `L`.
    fn reported(frames: &mut Frames, reads: &[&[u8]]) -> Vec<u8> {
        let mut seen = Vec::new();
        for bytes in reads {
            frames.feed(bytes, |event| {
                seen.extend(match event {
                    Event::Ready(status) => Some(status),
                    Event::Error => Some(b'!'),
                    Event::Rollback => Some(b'R'),
                    Event::Login => Some(b'L'),
                    Event::Uncounted => None,
                });
            });
        }
        seen
    }

    /// 먹인 바이트에서 행 수가 없는 태그를 몇 번 알렸는지.
    fn uncounted(reads: &[&[u8]]) -> usize {
        let mut frames = Frames::new(false);
        let mut count = 0;
        for bytes in reads {
            frames.feed(bytes, |event| {
                if event == Event::Uncounted {
                    count += 1;
                }
            });
        }
        count
    }

    /// 행 수가 없는 태그만 알린다. 나뉘어 와도 같다(53-1).
    #[test]
    fn uncounted_tags_are_reported() {
        for counted in [
            "INSERT 0 3",
            "UPDATE 2",
            "DELETE 0",
            "SELECT 10",
            "MERGE 1",
            "COPY 5",
            "FETCH 1",
            "MOVE 0",
        ] {
            assert_eq!(
                uncounted(&[&[tag(counted), ready(b'I')].concat()]),
                0,
                "{counted}"
            );
        }
        for plain in [
            "COMMIT",
            "BEGIN",
            "CREATE TABLE",
            "ROLLBACK",
            "SET",
            "VACUUM",
            "CALL",
        ] {
            let stream = [tag(plain), ready(b'I')].concat();
            assert_eq!(uncounted(&[&stream]), 1, "{plain}");
            let reads: Vec<&[u8]> = stream.chunks(2).collect();
            assert_eq!(uncounted(&reads), 1, "{plain}");
        }
        // 너무 긴 본문은 읽지 않는다(행 수는 `tokio-postgres`의 값대로).
        let long = "X".repeat(super::TAG_MAX);
        assert_eq!(uncounted(&[&[tag(&long), ready(b'I')].concat()]), 0);
    }

    /// 응답 주기마다 행 수 없는 태그가 있었는지 적는다.
    #[test]
    fn uncounted_is_recorded_per_cycle() {
        let log = ReadyLog::new();
        log.record_uncounted();
        log.record(b'I');
        assert!(log.last_cycle_uncounted());
        log.record(b'I');
        assert!(!log.last_cycle_uncounted());
    }

    /// 읽기가 끝(0바이트)나면 답을 받지 못한 에러를 기다리지 않는다(35-3).
    #[tokio::test]
    async fn end_of_stream_stops_waiting() {
        use tokio::io::AsyncReadExt as _;

        let log = std::sync::Arc::new(ReadyLog::new());
        log.record_error();
        let mut watched = Watched::new(&b""[..], Frames::new(false), std::sync::Arc::clone(&log));
        let mut buf = [0_u8; 16];
        assert_eq!(watched.read(&mut buf).await.unwrap(), 0);

        let start = std::time::Instant::now();
        log.settle().await;
        assert!(start.elapsed() < SETTLE_LIMIT / 2, "{:?}", start.elapsed());
    }

    #[test]
    fn rollback_tag_is_reported() {
        let stream = [msg(b'2', b""), tag("ROLLBACK"), ready(b'I')].concat();
        assert_eq!(reported(&mut Frames::new(false), &[&stream]), b"RI");
        let reads: Vec<&[u8]> = stream.chunks(1).collect();
        assert_eq!(reported(&mut Frames::new(false), &reads), b"RI");
        let (a, b) = stream.split_at(5 + 5 + 4);
        assert_eq!(reported(&mut Frames::new(false), &[a, b]), b"RI");
    }

    /// 태그 길이가 같아도 본문이 다르면 아니다. 견준 뒤에도 메시지 경계를 따라간다.
    #[test]
    fn same_length_tags_are_not_rollback() {
        for other in ["SELECT 1", "UPDATE 1", "DELETE 1", "ROLLBACX", "rollback"] {
            assert_eq!(tag(other).len(), tag("ROLLBACK").len(), "{other}");
            let stream = [tag(other), ready(b'T'), tag("ROLLBACK"), ready(b'I')].concat();
            assert_eq!(
                reported(&mut Frames::new(false), &[&stream]),
                b"TRI",
                "{other}"
            );
            let reads: Vec<&[u8]> = stream.chunks(3).collect();
            assert_eq!(reported(&mut Frames::new(false), &reads), b"TRI", "{other}");
        }
    }

    /// 다른 메시지 본문의 `ROLLBACK` 글자, 길이가 다른 태그는 아니다.
    #[test]
    fn other_messages_with_rollback_text_are_not_tags() {
        let stream = [
            msg(b'D', b"ROLLBACK\0"),
            row(),
            tag("ROLLBACK PREPARED"),
            tag("COMMIT"),
            tag("ROLLBACK\0"),
            error(),
            ready(b'E'),
        ]
        .concat();
        assert_eq!(reported(&mut Frames::new(false), &[&stream]), b"!E");
    }

    /// 응답 주기마다 태그가 있었는지 적는다. 태그 없는 주기는 앞 주기의 값을 지운다.
    #[test]
    fn rollback_is_recorded_per_cycle() {
        let log = ReadyLog::new();
        assert!(!log.last_cycle_rolled_back(), "처음");
        log.record(b'E');
        log.record_rollback();
        assert!(!log.last_cycle_rolled_back(), "주기가 끝나기 전");
        log.record(b'I');
        assert!(log.last_cycle_rolled_back(), "태그가 있던 주기");
        log.record(b'I');
        assert!(!log.last_cycle_rolled_back(), "태그 없는 다음 주기");
        log.record_rollback();
        log.record(b'I');
        log.go_blind();
        assert!(!log.last_cycle_rolled_back(), "경계를 잃은 연결");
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
        assert_eq!(reported(&mut Frames::new(false), &[&stream]), b"IT!E");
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

    #[test]
    fn error_header_is_reported_split_byte_by_byte() {
        let stream = [row(), error(), ready(b'E')].concat();
        let reads: Vec<&[u8]> = stream.chunks(1).collect();
        assert_eq!(reported(&mut Frames::new(false), &reads), b"!E");
    }

    /// 에러 응답을 셌는데 그 뒤 `ReadyForQuery`가 아직이면 그것이 올 때까지 기다린다.
    #[tokio::test(start_paused = true)]
    async fn settle_waits_for_ready_after_error() {
        let log = Arc::new(ReadyLog::new());
        log.record(b'T');
        log.record_error();
        let recorder = {
            let log = Arc::clone(&log);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                log.record(b'E');
            })
        };
        let start = Instant::now();
        log.settle().await;
        assert_eq!(start.elapsed(), Duration::from_millis(100));
        assert_eq!(log.watch().get(), TransactionStatus::Failed);
        recorder.await.unwrap();
    }

    /// 에러 응답보다 먼저 온 `ReadyForQuery`(버린 결과, prepare가 읽지 않은 응답)는 그 에러의 답이 아니다.
    #[tokio::test(start_paused = true)]
    async fn ready_before_error_does_not_answer_it() {
        let log = ReadyLog::new();
        log.record_error();
        log.record(b'T');
        log.record_error();
        let start = Instant::now();
        log.settle().await;
        assert_eq!(start.elapsed(), SETTLE_LIMIT, "답이 오지 않으면 상한까지");
        assert_eq!(log.watch().get(), TransactionStatus::InTransaction);
    }

    /// 답을 받지 못한 에러가 없으면 기다리지 않는다(서버 에러가 아닌 경로에서 불려도 멈추지 않는다).
    #[tokio::test(start_paused = true)]
    async fn settle_without_unanswered_error_returns_at_once() {
        let log = ReadyLog::new();
        let start = Instant::now();
        log.settle().await;
        log.record_error();
        log.record(b'E');
        log.settle().await;
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    /// 경계를 잃으면 상태를 더 알 수 없다. 칸은 마지막 값(유휴)에 머물지 않고 "트랜잭션 안"이 된다.
    #[test]
    fn blind_log_is_in_transaction() {
        let log = ReadyLog::new();
        log.record(b'I');

        log.go_blind();

        assert_eq!(log.watch().get(), TransactionStatus::InTransaction);
    }

    /// 경계를 잃은 연결에서는 기다리지 않는다. 에러마다 상한을 기다리게 되기 때문이다.
    #[tokio::test(start_paused = true)]
    async fn blind_log_does_not_wait() {
        let log = ReadyLog::new();
        log.record_error();
        log.go_blind();
        let start = Instant::now();
        log.settle().await;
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
        assert_eq!(log.watch().get(), TransactionStatus::InTransaction);

        log.record_error();
        let start = std::time::Instant::now();
        log.settle().await;
        assert!(start.elapsed() < Duration::from_millis(100));
    }

    /// 되돌릴 수 있는 읽기가 도는 동안의 실패는 놓아 줄 때까지 화면의 칸에 보이지 않는다(#122).
    #[test]
    fn held_failure_shows_only_when_released() {
        let log = ReadyLog::new();
        log.record(b'T');
        log.hold_failure();
        log.record(b'E');
        assert_eq!(log.server_status(), TransactionStatus::Failed);
        assert_eq!(log.watch().get(), TransactionStatus::InTransaction);
        // 되돌렸다.
        log.record(b'T');
        log.release_failure();
        assert_eq!(log.watch().get(), TransactionStatus::InTransaction);

        // 되돌리지 않은 실패는 놓아 줄 때 보인다.
        log.hold_failure();
        log.record(b'E');
        log.release_failure();
        assert_eq!(log.watch().get(), TransactionStatus::Failed);

        // 붙잡지 않으면 바로 보인다. 트랜잭션이 끝난 것은 붙잡아도 바로 보인다.
        log.record(b'T');
        log.record(b'E');
        assert_eq!(log.watch().get(), TransactionStatus::Failed);
        log.hold_failure();
        log.record(b'I');
        assert_eq!(log.watch().get(), TransactionStatus::Idle);
    }
}
