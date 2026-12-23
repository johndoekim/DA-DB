//! 이름 있는 준비 문장을 이름 없는 문장으로 바꿔 보낸다(#117).
//!
//! `tokio-postgres`는 실행할 문장을 이름(`s0`, `s1`, …)을 붙여 준비하고 다음 왕복에서 그 이름으로 실행한다. 준비 문장을
//! 따라가지 않는 풀러(PgBouncer 1.21 앞이거나 `max_prepared_statements = 0`, transaction 모드)는 두 왕복을 다른 서버
//! 연결로 보낼 수 있다. 그러면 준비 문장이 없다고 실패하거나, 같은 이름을 쓰는 다른 프로그램의 문장을 실행한다.
//!
//! 그래서 `tokio-postgres`와 서버 사이에서 나가는 메시지를 바꾼다. 풀러는 `Sync`까지를 한 서버 연결로 보내므로, 한
//! 묶음 안에서 준비하고 실행하면 앞 왕복이 어느 서버 연결로 갔든 상관없다.
//!
//! ```text
//! Parse s5 · Describe s5 · Sync   →   Parse "" · Describe "" · Sync                        (SQL을 기억한다)
//! Bind s5 · Execute · Sync        →   Parse "" · Describe "" · Bind "" · Execute · Sync    (기억한 SQL을 끼운다)
//! Close s5 · Sync                 →   Close "" · Sync                                      (기억을 지운다)
//! ```
//!
//! 끼운 `Parse`·`Describe`의 응답은 받는 쪽에서 뺀다. `tokio-postgres`에는 바꾸기 전과 같은 응답만 보인다. 끼운
//! `Describe`는 그사이 표가 바뀌어 결과 열이 처음 준비할 때와 달라졌는지 견주는 데 쓴다. 이름 있는 문장이면 서버가
//! `cached plan must not change result type`으로 막아 주던 것이다. 다르면 [`ReadyLog::take_columns_changed`]로 알린다.
//!
//! 풀러 뒤가 아니어도 늘 바꾼다. 풀러 뒤인지 알아볼 길이 없고, 길이 하나라야 모든 시험이 이 길을 지난다.

use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hasher as _};
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_postgres::tls::{ChannelBinding, TlsStream};

use crate::ready::ReadyLog;

/// 메시지 머리: 종류 1바이트와 길이(자신 포함) 4바이트.
const HEADER_LEN: usize = 5;
/// 길이 칸이 세는 자기 자신의 크기. 시작 메시지는 종류 바이트 없이 길이로 시작한다.
const LENGTH_LEN: usize = 4;
/// 응답을 빼는 동안 소켓에서 한 번에 읽는 크기.
const SCRATCH_LEN: usize = 8 * 1024;
/// 다 보낸 버퍼가 이보다 크면 메모리를 돌려준다(긴 SQL을 한 번 보낸 뒤).
const KEEP_CAPACITY: usize = 64 * 1024;

/// 앱이 보내는 메시지의 종류 바이트.
mod front {
    pub(super) const PARSE: u8 = b'P';
    pub(super) const BIND: u8 = b'B';
    pub(super) const DESCRIBE: u8 = b'D';
    pub(super) const CLOSE: u8 = b'C';
    pub(super) const EXECUTE: u8 = b'E';
    pub(super) const SYNC: u8 = b'S';
    pub(super) const QUERY: u8 = b'Q';
    /// `Describe`와 `Close`의 대상이 준비 문장이다(포털은 `P`).
    pub(super) const STATEMENT: u8 = b'S';
}

/// 서버가 보내는 메시지의 종류 바이트.
mod back {
    pub(super) const PARSE_COMPLETE: u8 = b'1';
    pub(super) const BIND_COMPLETE: u8 = b'2';
    pub(super) const PARAMETER_DESCRIPTION: u8 = b't';
    pub(super) const ROW_DESCRIPTION: u8 = b'T';
    pub(super) const NO_DATA: u8 = b'n';
    pub(super) const ERROR_RESPONSE: u8 = b'E';
    pub(super) const READY_FOR_QUERY: u8 = b'Z';
}

/// 연결이 지금 하는 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// `SSLRequest`의 답 한 바이트를 기다린다.
    SslReply,
    /// 종류 바이트가 없는 시작 메시지를 보낼 차례다.
    Startup,
    /// 종류 바이트가 있는 메시지를 주고받는다.
    Messages,
    /// 바꾸지 않고 그대로 넘긴다. TLS 층이 맡았거나, 메시지 경계를 잃었다.
    Raw,
}

/// 결과 열. 서버가 준 열 설명(`RowDescription`)의 본문을 견줄 만큼만 남긴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Columns {
    /// 열이 없는 문장이다.
    Nothing,
    /// 열 설명 본문의 해시.
    Described(u64),
}

/// 이름을 붙여 준비한 문장. SQL이 들어 있어 `Debug`를 두지 않는다.
struct Prepared {
    /// `Parse` 본문에서 이름을 뺀 나머지(SQL과 매개변수 타입).
    parse: Vec<u8>,
    /// 준비할 때 받은 결과 열. 답이 오기 전이면 없다.
    columns: Option<Columns>,
}

/// `Sync`나 단순 질의까지의 요청 하나. 서버는 이것마다 `ReadyForQuery`를 하나 보낸다.
enum Cycle {
    /// 바꿀 응답이 없다.
    Plain,
    /// 이 이름의 문장을 준비한다.
    Preparing(Box<[u8]>),
    /// 실행 앞에 준비를 끼웠다. `BindComplete`가 오기 전까지 온 준비의 응답을 뺀다.
    Running {
        /// 처음 준비할 때의 결과 열.
        expected: Option<Columns>,
        hiding: bool,
    },
}

/// 받는 메시지의 경계를 따라가는 상태.
enum Incoming {
    /// 머리를 모으는 중이다. `got`바이트를 모았고 그 가운데 `passed`바이트를 넘겼다.
    Header {
        buf: [u8; HEADER_LEN],
        got: usize,
        passed: usize,
    },
    /// 본문 `left`바이트가 남았다.
    Body {
        left: usize,
        keep: bool,
        /// 결과 열을 적을 때만 있다.
        columns: Option<DefaultHasher>,
    },
}

impl Incoming {
    const START: Self = Self::Header {
        buf: [0; HEADER_LEN],
        got: 0,
        passed: 0,
    };
}

/// 메시지를 바꾸는 상태 기계. I/O가 없다.
struct Renamer {
    phase: Phase,
    /// 아직 메시지 하나가 되지 않은, 보낼 바이트.
    partial: Vec<u8>,
    prepared: HashMap<Box<[u8]>, Prepared>,
    /// 답을 기다리는 요청들. 앞이 먼저 보낸 것이다.
    cycles: VecDeque<Cycle>,
    /// 마지막 요청이 아직 `Sync`로 끝나지 않았다.
    open: bool,
    /// 응답을 빼야 하는 요청 수([`Cycle::Running`]의 `hiding`).
    hiding: usize,
    incoming: Incoming,
    /// 끼운 준비가 알린 결과 열이 처음과 다르다.
    columns_changed: bool,
}

impl Renamer {
    fn new(ssl_request: bool) -> Self {
        Self {
            phase: if ssl_request {
                Phase::SslReply
            } else {
                Phase::Startup
            },
            partial: Vec::new(),
            prepared: HashMap::new(),
            cycles: VecDeque::new(),
            open: false,
            hiding: 0,
            incoming: Incoming::START,
            columns_changed: false,
        }
    }

    /// 보낼 바이트를 그대로 넘긴다.
    fn passes_writes(&self) -> bool {
        matches!(self.phase, Phase::SslReply | Phase::Raw)
    }

    /// 받은 바이트에서 뺄 것이 있거나, 넘기지 않고 붙잡아 둔 머리가 있다.
    fn holds_reads(&self) -> bool {
        self.hiding > 0
            || matches!(self.incoming, Incoming::Header { got, passed, .. } if passed < got)
    }

    /// 보낼 바이트를 바꿔 `out`에 붙인다. 메시지가 나뉘어 와도 된다.
    fn outgoing(&mut self, bytes: &[u8], out: &mut Vec<u8>) {
        if self.passes_writes() {
            out.extend_from_slice(bytes);
            return;
        }
        self.partial.extend_from_slice(bytes);
        let partial = std::mem::take(&mut self.partial);
        let mut rest = partial.as_slice();
        loop {
            let kind_len = match self.phase {
                Phase::Startup => 0,
                Phase::Messages => 1,
                Phase::SslReply | Phase::Raw => {
                    out.extend_from_slice(rest);
                    return;
                }
            };
            let Some(length) = rest.get(kind_len..kind_len + LENGTH_LEN) else {
                break;
            };
            let length = be_usize(length);
            if length < LENGTH_LEN {
                // 메시지가 될 수 없다. tokio-postgres가 보내지 않는 바이트다.
                self.phase = Phase::Raw;
                continue;
            }
            let Some((message, after)) = rest.split_at_checked(kind_len + length) else {
                break;
            };
            rest = after;
            if kind_len == 0 {
                out.extend_from_slice(message);
                self.phase = Phase::Messages;
                // 인증이 끝나면 `ReadyForQuery`가 하나 온다.
                self.cycles.push_back(Cycle::Plain);
            } else {
                self.rename(message[0], &message[HEADER_LEN..], message, out);
            }
        }
        self.partial = rest.to_vec();
    }

    /// 메시지 하나를 바꿔 `out`에 붙인다. `body`는 `message`의 머리를 뺀 나머지다.
    fn rename(&mut self, kind: u8, body: &[u8], message: &[u8], out: &mut Vec<u8>) {
        match kind {
            front::PARSE => {
                self.open_cycle();
                if let Some((name, parse)) = split_name(body)
                    && !name.is_empty()
                {
                    if let Some(cycle @ Cycle::Plain) = self.cycles.back_mut() {
                        *cycle = Cycle::Preparing(name.into());
                    }
                    push_message(out, front::PARSE, &[b"\0", parse]);
                    self.prepared.insert(
                        name.into(),
                        Prepared {
                            parse: parse.to_vec(),
                            columns: None,
                        },
                    );
                    return;
                }
            }
            front::DESCRIBE | front::CLOSE => {
                self.open_cycle();
                if let Some((&front::STATEMENT, name)) = body.split_first()
                    && name != b"\0"
                {
                    if kind == front::CLOSE
                        && let Some((name, _)) = split_name(name)
                    {
                        self.prepared.remove(name);
                    }
                    push_message(out, kind, &[&[front::STATEMENT], b"\0"]);
                    return;
                }
            }
            front::BIND => {
                self.open_cycle();
                if let Some((portal, after)) = split_name(body)
                    && let Some((name, values)) = split_name(after)
                    && let Some(prepared) = self.prepared.get(name)
                {
                    // 같은 묶음에서 이미 준비했으면 끼울 것이 없다(tokio-postgres는 그렇게 보내지 않는다).
                    if let Some(cycle @ Cycle::Plain) = self.cycles.back_mut() {
                        *cycle = Cycle::Running {
                            expected: prepared.columns,
                            hiding: true,
                        };
                        self.hiding += 1;
                        push_message(out, front::PARSE, &[b"\0", &prepared.parse]);
                        push_message(out, front::DESCRIBE, &[&[front::STATEMENT], b"\0"]);
                    }
                    push_message(out, front::BIND, &[portal, b"\0", b"\0", values]);
                    return;
                }
            }
            front::EXECUTE => self.open_cycle(),
            front::SYNC => {
                self.open_cycle();
                self.open = false;
            }
            front::QUERY => self.cycles.push_back(Cycle::Plain),
            _ => {}
        }
        out.extend_from_slice(message);
    }

    /// 확장 질의의 메시지다. 앞 요청이 `Sync`로 끝났으면 새 요청을 줄 세운다. 응답이 `Sync`를 기다리지 않고 먼저 올 수
    /// 있으므로 `Sync`가 아니라 첫 메시지에서 세운다.
    fn open_cycle(&mut self) {
        if !self.open {
            self.cycles.push_back(Cycle::Plain);
            self.open = true;
        }
    }

    /// 받은 바이트를 따라간다. `out`이 있으면 뺄 것을 빼고 거기에 붙인다. 없으면 부르는 쪽이 이미 그대로 넘긴 것이다
    /// ([`Self::holds_reads`]가 거짓일 때만).
    fn incoming(&mut self, mut bytes: &[u8], mut out: Option<&mut Vec<u8>>) {
        if self.phase == Phase::SslReply
            && let Some((&reply, rest)) = bytes.split_first()
        {
            // 평문으로 이어 가면(`N`) 시작 메시지를 보낼 차례다. 그 밖에는 TLS 층이 맡는다.
            self.phase = if reply == b'N' {
                Phase::Startup
            } else {
                Phase::Raw
            };
            pass(&mut out, &[reply]);
            bytes = rest;
        }
        while !bytes.is_empty() {
            if self.phase == Phase::Raw {
                pass(&mut out, bytes);
                return;
            }
            match &mut self.incoming {
                Incoming::Header { buf, got, passed } => {
                    let take = (HEADER_LEN - *got).min(bytes.len());
                    buf[*got..*got + take].copy_from_slice(&bytes[..take]);
                    *got += take;
                    bytes = &bytes[take..];
                    if *got < HEADER_LEN {
                        // 그대로 넘기는 중이면 덜 온 머리도 이미 넘어갔다. 빼는 중이면 다 올 때까지 붙잡는다.
                        if out.is_none() {
                            *passed = *got;
                        }
                        return;
                    }
                    let (header, passed) = (*buf, *passed);
                    let length = be_usize(&header[1..]);
                    if length < LENGTH_LEN {
                        self.phase = Phase::Raw;
                        pass(&mut out, &header[passed..]);
                        continue;
                    }
                    let (keep, columns) = self.answer(header[0]);
                    if keep {
                        pass(&mut out, &header[passed..]);
                    }
                    self.incoming = Incoming::Body {
                        left: length - LENGTH_LEN,
                        keep,
                        columns,
                    };
                }
                Incoming::Body {
                    left,
                    keep,
                    columns,
                } => {
                    let (body, rest) = bytes.split_at((*left).min(bytes.len()));
                    if *keep {
                        pass(&mut out, body);
                    }
                    if let Some(columns) = columns {
                        columns.write(body);
                    }
                    *left -= body.len();
                    bytes = rest;
                }
            }
            self.end_body();
        }
    }

    /// 본문을 다 읽었으면 결과 열을 적고 다음 머리로 간다.
    fn end_body(&mut self) {
        let Incoming::Body {
            left: 0, columns, ..
        } = &mut self.incoming
        else {
            return;
        };
        let columns = columns.take();
        self.incoming = Incoming::START;
        if let Some(columns) = columns {
            self.described(Columns::Described(columns.finish()));
        }
    }

    /// 받은 메시지를 넘길지와, 본문에서 결과 열을 적을지를 정한다.
    fn answer(&mut self, kind: u8) -> (bool, Option<DefaultHasher>) {
        let (mut keep, mut columns) = (true, None);
        match self.cycles.front_mut() {
            Some(Cycle::Running {
                hiding: hiding @ true,
                ..
            }) => match kind {
                back::PARSE_COMPLETE | back::PARAMETER_DESCRIPTION => keep = false,
                back::ROW_DESCRIPTION => {
                    keep = false;
                    columns = Some(DefaultHasher::new());
                }
                back::NO_DATA => {
                    keep = false;
                    self.described(Columns::Nothing);
                }
                // 끼운 준비가 끝났거나 실패했다. 뒤는 원래 실행의 응답이다.
                back::BIND_COMPLETE | back::ERROR_RESPONSE | back::READY_FOR_QUERY => {
                    *hiding = false;
                    self.hiding -= 1;
                }
                // 알림(`N`, `A`)과 설정 값(`S`)은 언제든 온다.
                _ => {}
            },
            Some(Cycle::Preparing(name)) => match kind {
                back::ROW_DESCRIPTION => columns = Some(DefaultHasher::new()),
                back::NO_DATA => self.described(Columns::Nothing),
                // 실패한 준비는 `Close`가 오지 않는다.
                back::ERROR_RESPONSE => {
                    self.prepared.remove(name);
                }
                _ => {}
            },
            _ => {}
        }
        if kind == back::READY_FOR_QUERY {
            self.cycles.pop_front();
        }
        (keep, columns)
    }

    /// 지금 요청의 결과 열을 알았다. 준비면 적고, 끼운 준비면 처음과 견준다.
    fn described(&mut self, columns: Columns) {
        match self.cycles.front() {
            Some(Cycle::Preparing(name)) => {
                if let Some(prepared) = self.prepared.get_mut(name) {
                    prepared.columns = Some(columns);
                }
            }
            Some(Cycle::Running {
                expected: Some(expected),
                ..
            }) => self.columns_changed |= *expected != columns,
            _ => {}
        }
    }
}

/// 받은 바이트를 넘긴다.
fn pass(out: &mut Option<&mut Vec<u8>>, bytes: &[u8]) {
    if let Some(out) = out {
        out.extend_from_slice(bytes);
    }
}

/// 큰 끝 순서 4바이트 길이.
fn be_usize(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .fold(0, |value, byte| (value << 8) | usize::from(*byte))
}

/// NUL로 끝나는 이름과 그 뒤.
fn split_name(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let end = bytes.iter().position(|byte| *byte == 0)?;
    Some((&bytes[..end], &bytes[end + 1..]))
}

/// 종류와 본문 조각들로 메시지를 만들어 붙인다. 본문은 원래 메시지보다 길지 않아 길이가 넘치지 않는다.
fn push_message(out: &mut Vec<u8>, kind: u8, body: &[&[u8]]) {
    let length = LENGTH_LEN + body.iter().map(|part| part.len()).sum::<usize>();
    out.push(kind);
    out.extend_from_slice(
        &u32::try_from(length)
            .expect("원래 메시지의 길이가 4바이트에 들어갔다")
            .to_be_bytes(),
    );
    for part in body {
        out.extend_from_slice(part);
    }
}

/// 차례로 내보내는 버퍼.
#[derive(Default)]
struct Queue {
    bytes: Vec<u8>,
    done: usize,
}

impl Queue {
    fn rest(&self) -> &[u8] {
        &self.bytes[self.done..]
    }

    fn is_empty(&self) -> bool {
        self.rest().is_empty()
    }

    /// 앞의 `count`바이트를 내보냈다. 다 내보냈으면 비운다.
    fn advance(&mut self, count: usize) {
        self.done += count;
        if self.is_empty() {
            self.done = 0;
            self.bytes.clear();
            self.bytes.shrink_to(KEEP_CAPACITY);
        }
    }
}

/// 나가는 이름 있는 준비 문장을 이름 없는 문장으로 바꾸는 스트림.
pub(crate) struct Unnamed<S> {
    inner: S,
    renamer: Renamer,
    log: Arc<ReadyLog>,
    /// 바꿨지만 아직 소켓에 쓰지 못한 바이트.
    outgoing: Queue,
    /// 뺄 것을 뺐지만 아직 넘기지 못한 바이트.
    incoming: Queue,
    /// 응답을 빼는 동안 소켓에서 읽는 자리. 처음 뺄 때 만든다.
    scratch: Vec<u8>,
}

impl<S> Unnamed<S> {
    /// `ssl_request`면 `SSLRequest`의 답부터 받는다(TLS 모드가 `Disable`이 아닌 소켓 층).
    pub(crate) fn new(inner: S, ssl_request: bool, log: Arc<ReadyLog>) -> Self {
        Self {
            inner,
            renamer: Renamer::new(ssl_request),
            log,
            outgoing: Queue::default(),
            incoming: Queue::default(),
            scratch: Vec::new(),
        }
    }
}

impl<S: AsyncWrite + Unpin> Unnamed<S> {
    /// 바꿔 둔 바이트를 소켓에 모두 쓴다.
    fn drain(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while !self.outgoing.is_empty() {
            let wrote = ready!(Pin::new(&mut self.inner).poll_write(cx, self.outgoing.rest()))?;
            if wrote == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            self.outgoing.advance(wrote);
        }
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Unnamed<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        loop {
            if !this.incoming.is_empty() {
                let count = this.incoming.rest().len().min(buf.remaining());
                buf.put_slice(&this.incoming.rest()[..count]);
                this.incoming.advance(count);
                return Poll::Ready(Ok(()));
            }
            // 뺄 것이 없으면 받는 쪽 버퍼에 바로 읽는다. 큰 결과의 행은 모두 이 길이다.
            if !this.renamer.holds_reads() {
                let before = buf.filled().len();
                ready!(Pin::new(&mut this.inner).poll_read(cx, buf))?;
                this.renamer.incoming(&buf.filled()[before..], None);
                return Poll::Ready(Ok(()));
            }
            this.scratch.resize(SCRATCH_LEN, 0);
            let mut read = ReadBuf::new(&mut this.scratch);
            ready!(Pin::new(&mut this.inner).poll_read(cx, &mut read))?;
            if read.filled().is_empty() {
                // 끝이다. 0바이트를 넘긴다.
                return Poll::Ready(Ok(()));
            }
            this.renamer
                .incoming(read.filled(), Some(&mut this.incoming.bytes));
            if std::mem::take(&mut this.renamer.columns_changed) {
                this.log.record_columns_changed();
            }
        }
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Unnamed<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        // 앞서 받아 둔 것을 다 써야 더 받는다. 소켓이 막히면 부르는 쪽도 기다린다.
        ready!(this.drain(cx))?;
        if this.renamer.passes_writes() {
            return Pin::new(&mut this.inner).poll_write(cx, buf);
        }
        this.renamer.outgoing(buf, &mut this.outgoing.bytes);
        // 다 쓰지 못한 것은 `poll_flush`나 다음 쓰기가 이어서 쓴다.
        if let Poll::Ready(Err(err)) = this.drain(cx) {
            return Poll::Ready(Err(err));
        }
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.drain(cx))?;
        Pin::new(&mut this.inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.drain(cx))?;
        Pin::new(&mut this.inner).poll_shutdown(cx)
    }
}

/// TLS 층을 감쌌을 때 채널 바인딩(`SCRAM-SHA-256-PLUS`)은 안쪽 TLS 스트림의 것이다.
impl<S: TlsStream + Unpin> TlsStream for Unnamed<S> {
    fn channel_binding(&self) -> ChannelBinding {
        self.inner.channel_binding()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::{Renamer, Unnamed, push_message};
    use crate::ready::ReadyLog;

    /// 메시지 하나.
    fn msg(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        push_message(&mut out, kind, &[body]);
        out
    }

    /// 시작 메시지. 종류 바이트가 없다.
    fn startup() -> Vec<u8> {
        let body = b"\0\x03\0\0user\0postgres\0\0";
        let length = u32::try_from(body.len() + 4).unwrap();
        [length.to_be_bytes().as_slice(), body].concat()
    }

    fn parse(name: &str, sql: &str) -> Vec<u8> {
        // 매개변수 타입 0개
        msg(
            b'P',
            &[name.as_bytes(), b"\0", sql.as_bytes(), b"\0\0\0"].concat(),
        )
    }

    fn describe(name: &str) -> Vec<u8> {
        msg(b'D', &[b"S", name.as_bytes(), b"\0"].concat())
    }

    fn bind(name: &str) -> Vec<u8> {
        msg(
            b'B',
            &[b"\0", name.as_bytes(), b"\0\0\0\0\0\0\x01\0\x01"].concat(),
        )
    }

    fn close(name: &str) -> Vec<u8> {
        msg(b'C', &[b"S", name.as_bytes(), b"\0"].concat())
    }

    fn execute() -> Vec<u8> {
        msg(b'E', b"\0\0\0\0\0")
    }

    fn sync() -> Vec<u8> {
        msg(b'S', b"")
    }

    fn row(value: &[u8]) -> Vec<u8> {
        msg(b'D', value)
    }

    fn ready() -> Vec<u8> {
        msg(b'Z', b"I")
    }

    /// 이름 하나를 준비하는 요청.
    fn prepare(name: &str, sql: &str) -> Vec<u8> {
        [parse(name, sql), describe(name), sync()].concat()
    }

    fn run(name: &str) -> Vec<u8> {
        [bind(name), execute(), sync()].concat()
    }

    /// 준비의 응답: `ParseComplete`, `ParameterDescription`, 열 설명.
    fn prepared(columns: &[u8]) -> Vec<u8> {
        [msg(b'1', b""), msg(b't', b"\0\0"), msg(b'T', columns)].concat()
    }

    /// 실행의 응답: `BindComplete`, 행 하나, 끝.
    fn ran() -> Vec<u8> {
        [
            msg(b'2', b""),
            row(b"value"),
            msg(b'C', b"SELECT 1\0"),
            ready(),
        ]
        .concat()
    }

    /// `size`바이트씩 나눠 보내며 바꾼 것을 모은다.
    fn send(renamer: &mut Renamer, bytes: &[u8], size: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for part in bytes.chunks(size) {
            renamer.outgoing(part, &mut out);
        }
        out
    }

    /// `size`바이트씩 나눠 받으며 넘긴 것을 모은다. 스트림과 같이 뺄 것이 없으면 그대로 넘긴다.
    fn receive(renamer: &mut Renamer, bytes: &[u8], size: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for part in bytes.chunks(size) {
            if renamer.holds_reads() {
                renamer.incoming(part, Some(&mut out));
            } else {
                renamer.incoming(part, None);
                out.extend_from_slice(part);
            }
        }
        out
    }

    /// 인증까지 마친 연결.
    fn connected() -> Renamer {
        let mut renamer = Renamer::new(false);
        let hello = startup();
        assert_eq!(send(&mut renamer, &hello, 1000), hello);
        let answer = [msg(b'R', b"\0\0\0\0"), msg(b'S', b"a\0b\0"), ready()].concat();
        assert_eq!(receive(&mut renamer, &answer, 1000), answer);
        renamer
    }

    /// 준비하고 실행하면 서버에는 이름이 가지 않고, 실행하는 묶음에 준비가 다시 실린다. 끼운 준비의 응답은 보이지
    /// 않는다. 바이트가 어디서 끊겨도 같다.
    #[test]
    fn statement_runs_without_a_name() {
        for size in 1..=40 {
            let mut renamer = connected();

            let sent = send(&mut renamer, &prepare("s5", "SELECT 1"), size);
            assert_eq!(sent, prepare("", "SELECT 1"), "{size}");
            let answer = [prepared(b"columns"), ready()].concat();
            assert_eq!(receive(&mut renamer, &answer, size), answer, "{size}");

            let sent = send(&mut renamer, &run("s5"), size);
            let expected = [
                parse("", "SELECT 1"),
                describe(""),
                bind(""),
                execute(),
                sync(),
            ]
            .concat();
            assert_eq!(sent, expected, "{size}");
            let answer = [prepared(b"columns"), ran()].concat();
            assert_eq!(receive(&mut renamer, &answer, size), ran(), "{size}");

            assert!(!renamer.columns_changed, "{size}");
            assert!(!renamer.holds_reads(), "{size}");
            assert_eq!(renamer.cycles.len(), 0, "{size}");
        }
    }

    /// 같은 이름을 여러 번 실행해도 매번 준비를 끼운다(타입 조회 문장이 그렇다).
    #[test]
    fn statement_can_run_again() {
        let mut renamer = connected();
        send(&mut renamer, &prepare("s1", "SELECT typname"), 1000);
        receive(
            &mut renamer,
            &[prepared(b"columns"), ready()].concat(),
            1000,
        );

        for _ in 0..3 {
            let sent = send(&mut renamer, &run("s1"), 1000);
            assert!(sent.starts_with(&parse("", "SELECT typname")));
            let answer = [prepared(b"columns"), ran()].concat();
            assert_eq!(receive(&mut renamer, &answer, 7), ran());
        }
    }

    /// 요청을 이어서 보내도 응답마다 제 요청의 것을 뺀다.
    #[test]
    fn pipelined_requests_keep_their_answers() {
        for size in 1..=40 {
            let mut renamer = connected();
            let requests = [
                prepare("s1", "SELECT 1"),
                prepare("s2", "UPDATE t"),
                run("s1"),
                msg(b'Q', b"BEGIN\0"),
                run("s2"),
                [close("s1"), sync()].concat(),
            ]
            .concat();
            send(&mut renamer, &requests, size);

            let no_columns = [msg(b'1', b""), msg(b't', b"\0\0"), msg(b'n', b"")].concat();
            let begun = [msg(b'C', b"BEGIN\0"), ready()].concat();
            let updated = [msg(b'2', b""), msg(b'C', b"UPDATE 1\0"), ready()].concat();
            let closed = [msg(b'3', b""), ready()].concat();
            let answers = [
                prepared(b"one"),
                ready(),
                no_columns.clone(),
                ready(),
                prepared(b"one"),
                ran(),
                begun.clone(),
                no_columns.clone(),
                updated.clone(),
                closed.clone(),
            ]
            .concat();
            let seen = [
                prepared(b"one"),
                ready(),
                no_columns,
                ready(),
                ran(),
                begun,
                updated,
                closed,
            ]
            .concat();
            assert_eq!(receive(&mut renamer, &answers, size), seen, "{size}");
            assert!(!renamer.columns_changed, "{size}");
        }
    }

    /// 준비한 뒤 표가 바뀌어 결과 열이 달라졌으면 알린다. 열이 있다가 없어진 것도 같다.
    #[test]
    fn changed_columns_are_noticed() {
        for again in [
            prepared(b"id, name"),
            [msg(b'1', b""), msg(b't', b"\0\0"), msg(b'n', b"")].concat(),
        ] {
            let mut renamer = connected();
            send(&mut renamer, &prepare("s1", "SELECT * FROM t"), 1000);
            receive(&mut renamer, &[prepared(b"id"), ready()].concat(), 1000);
            send(&mut renamer, &run("s1"), 1000);
            receive(&mut renamer, &[again, ran()].concat(), 1000);

            assert!(renamer.columns_changed);
        }
    }

    /// 끼운 준비가 실패하면 그 에러가 실행의 에러로 보인다. 알림과 설정 값은 빼지 않는다.
    #[test]
    fn errors_and_notices_pass() {
        let mut renamer = connected();
        send(&mut renamer, &prepare("s1", "SELECT * FROM t"), 1000);
        receive(&mut renamer, &[prepared(b"id"), ready()].concat(), 1000);

        send(&mut renamer, &run("s1"), 1000);
        let notice = msg(b'N', b"notice\0");
        let failed = [msg(b'E', b"C42P01\0\0"), ready()].concat();
        let answer = [
            notice.clone(),
            msg(b'1', b""),
            notice.clone(),
            failed.clone(),
        ]
        .concat();
        assert_eq!(
            receive(&mut renamer, &answer, 3),
            [notice.clone(), notice, failed].concat()
        );

        // 다음 실행은 처음과 같다.
        send(&mut renamer, &run("s1"), 1000);
        let answer = [prepared(b"id"), ran()].concat();
        assert_eq!(receive(&mut renamer, &answer, 1000), ran());
    }

    /// 닫은 문장과 준비에 실패한 문장의 SQL은 남기지 않는다.
    #[test]
    fn statements_are_forgotten() {
        let mut renamer = connected();
        send(&mut renamer, &prepare("s1", "SELECT 1"), 1000);
        receive(&mut renamer, &[prepared(b"id"), ready()].concat(), 1000);
        let sent = send(&mut renamer, &[close("s1"), sync()].concat(), 1000);
        assert_eq!(sent, [close(""), sync()].concat());
        receive(&mut renamer, &[msg(b'3', b""), ready()].concat(), 1000);
        assert_eq!(renamer.prepared.len(), 0);

        send(&mut renamer, &prepare("s2", "SELEC 1"), 1000);
        let failed = [msg(b'E', b"C42601\0\0"), ready()].concat();
        assert_eq!(receive(&mut renamer, &failed, 1000), failed);
        assert_eq!(renamer.prepared.len(), 0);
    }

    /// 이름 없는 문장, 단순 질의, 포털, 비밀번호 메시지는 그대로 나간다.
    #[test]
    fn other_messages_are_untouched() {
        let mut renamer = connected();
        for message in [
            [
                parse("", "SELECT 1"),
                bind(""),
                describe(""),
                execute(),
                sync(),
            ]
            .concat(),
            msg(b'Q', b"SELECT 1\0"),
            [msg(b'D', b"Pp1\0"), msg(b'C', b"Pp1\0"), sync()].concat(),
            msg(b'p', b"secret\0"),
            msg(b'X', b""),
        ] {
            assert_eq!(send(&mut renamer, &message, 5), message);
        }
        assert!(!renamer.holds_reads());
    }

    /// TLS로 바꾸면 소켓 층은 더 건드리지 않는다. 서버가 평문으로 이어 가면(`N`) 시작 메시지부터 본다.
    #[test]
    fn ssl_reply_decides_the_layer() {
        let ask = [0, 0, 0, 8, 4, 210, 22, 47];
        let mut tls = Renamer::new(true);
        assert_eq!(send(&mut tls, &ask, 3), ask);
        assert_eq!(receive(&mut tls, b"S", 1), b"S");
        let hello = [22, 3, 1, 2, 0, b'P', 0, 0, 0, 1];
        assert_eq!(send(&mut tls, &hello, 4), hello);
        assert_eq!(receive(&mut tls, &hello, 4), hello);

        let mut plain = Renamer::new(true);
        send(&mut plain, &ask, 8);
        assert_eq!(receive(&mut plain, b"N", 1), b"N");
        assert_eq!(send(&mut plain, &startup(), 5), startup());
        assert_eq!(receive(&mut plain, &ready(), 1), ready());
        assert_eq!(
            send(&mut plain, &prepare("s1", "SELECT 1"), 9),
            prepare("", "SELECT 1")
        );
    }

    /// 소켓이 조금씩만 주고받아도 바이트를 잃지 않고, 뺀 응답 뒤의 응답까지 이어서 읽는다.
    #[tokio::test]
    async fn stream_survives_a_narrow_socket() {
        let (app, mut server) = tokio::io::duplex(7);
        let log = Arc::new(ReadyLog::new());
        let mut app = Unnamed::new(app, false, Arc::clone(&log));
        let sql = "SELECT ".to_owned() + &"1, ".repeat(5_000) + "1";

        // 요청과, 서버가 받을 바이트, 서버의 응답, 앱이 받을 바이트. 앱은 응답을 다 받고 다음 요청을 보낸다.
        let steps = [
            (startup(), startup(), ready(), ready()),
            (
                prepare("s1", &sql),
                prepare("", &sql),
                [prepared(b"id"), ready()].concat(),
                [prepared(b"id"), ready()].concat(),
            ),
            (
                run("s1"),
                [parse("", &sql), describe(""), run("")].concat(),
                [prepared(b"name"), ran()].concat(),
                ran(),
            ),
        ];
        for (request, forwarded, answer, seen) in steps {
            let serve = async {
                let mut got = vec![0; forwarded.len()];
                server.read_exact(&mut got).await.unwrap();
                assert!(got == forwarded, "서버가 받은 바이트가 다르다");
                server.write_all(&answer).await.unwrap();
            };
            let ask = async {
                app.write_all(&request).await.unwrap();
                app.flush().await.unwrap();
                let mut got = vec![0; seen.len()];
                app.read_exact(&mut got).await.unwrap();
                assert_eq!(got, seen);
            };
            tokio::join!(serve, ask);
        }
        drop(server);
        assert_eq!(app.read(&mut [0; 8]).await.unwrap(), 0);
        assert!(log.take_columns_changed());
        assert!(!log.take_columns_changed());
    }
}
