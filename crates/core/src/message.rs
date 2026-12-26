//! 문장을 실행하는 동안 서버가 보낸 메시지(#155). PostgreSQL `NOTICE`, SQL Server `PRINT`, MySQL 경고 등이다.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

/// 담아 두는 메시지의 최대 수.
pub const MAX_MESSAGES: usize = 1_000;
/// 담아 두는 메시지 글의 최대 바이트(모두 합쳐서).
pub const MAX_MESSAGE_BYTES: usize = 256 * 1024;
/// 메시지 글 하나의 최대 바이트. 넘으면 앞부분만 남긴다.
pub const MAX_ONE_MESSAGE_BYTES: usize = 16 * 1024;

/// 자른 글의 끝에 붙인다.
const CUT_MARK: &str = "…";

/// 서버가 보낸 메시지 하나. 에러([`crate::ServerError`])가 아니다. 문장은 이 메시지와 상관없이 이어진다.
///
/// 글에는 테이블의 값이 들어 있을 수 있어 `Debug`는 길이만 보인다. 로그에 남기지 않는다.
#[derive(Clone, PartialEq, Eq)]
pub struct ServerMessage {
    label: Option<Box<str>>,
    text: Box<str>,
    detail: Option<Box<str>>,
    hint: Option<Box<str>>,
}

impl ServerMessage {
    /// 메시지 하나. `label`은 글 앞에 붙일 서버의 등급이나 번호다(`NOTICE`, `Warning 1265`). 글만 찍는 메시지(`PRINT`)에는
    /// 없다. 너무 긴 글은 앞부분만 남긴다([`MAX_ONE_MESSAGE_BYTES`]).
    #[must_use]
    pub fn new(label: Option<&str>, text: &str) -> Self {
        Self {
            label: label.map(Into::into),
            text: cut(text),
            detail: None,
            hint: None,
        }
    }

    /// 서버가 덧붙인 설명과 해결 방법을 붙인다.
    #[must_use]
    pub fn with_notes(mut self, detail: Option<&str>, hint: Option<&str>) -> Self {
        self.detail = detail.map(cut);
        self.hint = hint.map(cut);
        self
    }

    /// 화면에 보일 글을 이어 쓴다. 서버가 준 글이라 옮기지 않는다. 끝에 줄 바꿈을 붙이지 않는다.
    pub fn write_to(&self, out: &mut String) {
        if let Some(label) = &self.label {
            out.push_str(label);
            out.push_str(": ");
        }
        out.push_str(&self.text);
        for (name, note) in [("DETAIL", &self.detail), ("HINT", &self.hint)] {
            if let Some(note) = note {
                out.push('\n');
                out.push_str(name);
                out.push_str(": ");
                out.push_str(note);
            }
        }
    }

    fn bytes(&self) -> usize {
        [&self.label, &self.detail, &self.hint]
            .into_iter()
            .flatten()
            .map(|part| part.len())
            .sum::<usize>()
            + self.text.len()
    }
}

impl fmt::Debug for ServerMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerMessage")
            .field("bytes", &self.bytes())
            .finish_non_exhaustive()
    }
}

/// 글자 경계에서 앞부분만 남긴다.
fn cut(text: &str) -> Box<str> {
    if text.len() <= MAX_ONE_MESSAGE_BYTES {
        return text.into();
    }
    let mut end = MAX_ONE_MESSAGE_BYTES - CUT_MARK.len();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{CUT_MARK}", &text[..end]).into()
}

/// 마지막 메시지들. 상한([`MAX_MESSAGES`], [`MAX_MESSAGE_BYTES`])을 넘으면 오래된 것부터 지우고 몇 개를 지웠는지 센다.
///
/// 앞보다 뒤를 남긴다. 진행 상황과 실패 직전의 메시지가 뒤에 있다.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct MessageTail {
    messages: VecDeque<ServerMessage>,
    bytes: usize,
    dropped: u64,
}

impl MessageTail {
    /// 메시지 하나를 뒤에 넣는다.
    pub fn push(&mut self, message: ServerMessage) {
        self.bytes += message.bytes();
        self.messages.push_back(message);
        while self.messages.len() > MAX_MESSAGES || self.bytes > MAX_MESSAGE_BYTES {
            let Some(oldest) = self.messages.pop_front() else {
                break;
            };
            self.bytes -= oldest.bytes();
            self.dropped += 1;
        }
    }

    /// 뒤에 온 묶음을 잇는다. 그 묶음의 앞이 지워졌으면 지금 것도 지운다. 남기면 사이가 빈 것을 이어진 것으로 보게 된다.
    pub fn append(&mut self, later: Self) {
        if later.dropped > 0 {
            let dropped = self.total() + later.dropped;
            *self = Self { dropped, ..later };
            return;
        }
        for message in later.messages {
            self.push(message);
        }
    }

    /// 남은 메시지. 온 순서다.
    pub fn iter(&self) -> impl Iterator<Item = &ServerMessage> {
        self.messages.iter()
    }

    /// 온 메시지의 수. 지운 것도 센다.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.dropped + self.messages.len() as u64
    }

    /// 상한을 넘어 지운 메시지의 수.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// 온 메시지가 없다.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.total() == 0
    }
}

impl fmt::Debug for MessageTail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageTail")
            .field("kept", &self.messages.len())
            .field("bytes", &self.bytes)
            .field("dropped", &self.dropped)
            .finish()
    }
}

/// 드라이버가 메시지를 넣고 세션이 꺼내는 칸. 연결마다 하나이고, 결과 스트림이 연결을 빌리는 동안에도 읽는다.
///
/// 받는 쪽이 늦어도 상한까지만 담는다. [`MessageLog::listen`]을 부르기 전에는 담지 않는다(트리 연결처럼 아무도 읽지 않는
/// 연결).
#[derive(Default)]
pub struct MessageLog {
    tail: Mutex<MessageTail>,
    arrived: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

impl MessageLog {
    /// 비어 있는 칸.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 담기 시작한다. 비어 있던 칸에 메시지가 들어오면 `arrived`를 부른다. 드라이버가 응답을 읽는 자리에서 불리므로 바로
    /// 돌아와야 한다. 한 번만 부른다(뒤에 부른 것은 버린다).
    pub fn listen(&self, arrived: impl Fn() + Send + Sync + 'static) {
        let _ = self.arrived.set(Box::new(arrived));
    }

    /// 메시지 하나를 넣는다. 듣는 쪽이 없으면 버린다.
    pub fn push(&self, message: ServerMessage) {
        let Some(arrived) = self.arrived.get() else {
            return;
        };
        let first = {
            let mut tail = self.lock();
            let first = tail.is_empty();
            tail.push(message);
            first
        };
        if first {
            arrived();
        }
    }

    /// 담긴 메시지를 꺼내고 비운다.
    #[must_use]
    pub fn take(&self) -> MessageTail {
        std::mem::take(&mut *self.lock())
    }

    fn lock(&self) -> MutexGuard<'_, MessageTail> {
        self.tail.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Debug for MessageLog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.lock().fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{
        MAX_MESSAGE_BYTES, MAX_MESSAGES, MAX_ONE_MESSAGE_BYTES, MessageLog, MessageTail,
        ServerMessage,
    };

    fn plain(text: &str) -> ServerMessage {
        ServerMessage::new(None, text)
    }

    fn shown(message: &ServerMessage) -> String {
        let mut out = String::new();
        message.write_to(&mut out);
        out
    }

    fn texts(tail: &MessageTail) -> Vec<String> {
        tail.iter().map(shown).collect()
    }

    fn numbered(range: std::ops::Range<usize>) -> MessageTail {
        let mut tail = MessageTail::default();
        for i in range {
            tail.push(plain(&i.to_string()));
        }
        tail
    }

    #[test]
    fn message_shows_label_and_notes() {
        assert_eq!(shown(&plain("끝")), "끝");
        let notice = ServerMessage::new(Some("NOTICE"), "건너뜁니다")
            .with_notes(Some("자세히"), Some("이렇게"));
        assert_eq!(
            shown(&notice),
            "NOTICE: 건너뜁니다\nDETAIL: 자세히\nHINT: 이렇게"
        );
    }

    #[test]
    fn long_message_keeps_its_head_on_char_boundary() {
        let long = "가".repeat(MAX_ONE_MESSAGE_BYTES);
        let text = shown(&plain(&long));
        assert!(text.len() <= MAX_ONE_MESSAGE_BYTES);
        assert!(text.ends_with("가…"));
        let fits = "a".repeat(MAX_ONE_MESSAGE_BYTES);
        assert_eq!(shown(&plain(&fits)), fits);
    }

    #[test]
    fn tail_keeps_last_messages_and_counts_the_rest() {
        let tail = numbered(0..MAX_MESSAGES + 3);
        let texts = texts(&tail);
        assert_eq!(texts.len(), MAX_MESSAGES);
        assert_eq!(texts[0], "3");
        assert_eq!(tail.dropped(), 3);
        assert_eq!(tail.total(), MAX_MESSAGES as u64 + 3);
    }

    #[test]
    fn tail_stays_within_bytes() {
        let mut tail = MessageTail::default();
        let big = "x".repeat(MAX_ONE_MESSAGE_BYTES);
        for _ in 0..100 {
            tail.push(plain(&big));
        }
        assert_eq!(
            texts(&tail).len(),
            MAX_MESSAGE_BYTES / MAX_ONE_MESSAGE_BYTES
        );
        assert_eq!(tail.total(), 100);
    }

    #[test]
    fn append_keeps_order() {
        let mut tail = numbered(0..2);
        tail.append(numbered(2..4));
        assert_eq!(texts(&tail), ["0", "1", "2", "3"]);
        assert_eq!(tail.dropped(), 0);
    }

    /// 뒤 묶음의 앞이 지워졌으면 앞에 있던 것도 지운다. 남은 것은 늘 끊기지 않고 이어진다.
    #[test]
    fn append_after_a_gap_drops_older_messages() {
        let mut tail = numbered(0..5);
        tail.append(numbered(5..MAX_MESSAGES + 8));
        assert_eq!(texts(&tail)[0], "8");
        assert_eq!(tail.dropped(), 8);
        assert_eq!(tail.total(), MAX_MESSAGES as u64 + 8);
    }

    #[test]
    fn log_wakes_once_until_taken() {
        let log = MessageLog::new();
        let woken = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&woken);
        log.listen(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        log.push(plain("1"));
        log.push(plain("2"));
        assert_eq!(woken.load(Ordering::SeqCst), 1);
        assert_eq!(texts(&log.take()), ["1", "2"]);
        assert!(log.take().is_empty());
        log.push(plain("3"));
        assert_eq!(woken.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn log_without_listener_keeps_nothing() {
        let log = MessageLog::new();
        log.push(plain("아무도 읽지 않는다"));
        assert!(log.take().is_empty());
    }

    /// 메시지에 든 값이 로그에 남지 않게 한다.
    #[test]
    fn debug_hides_text() {
        let message = ServerMessage::new(Some("NOTICE"), "비밀 값").with_notes(Some("비밀"), None);
        let mut tail = MessageTail::default();
        tail.push(message.clone());
        let debug = format!("{message:?} {tail:?}");
        assert!(!debug.contains("비밀"), "{debug}");
    }
}
