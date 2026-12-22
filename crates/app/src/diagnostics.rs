//! 로그와 크래시 기록(#115). 앱이 죽거나 이상하게 돌 때 사용자가 전달할 수 있는 파일을 남긴다.
//!
//! **값이 섞이지 않게 타입으로 막는다.** 남길 수 있는 것은 [`Event`]뿐이고, 그 칸에는 숫자, 종류, 코드에 적힌 글만
//! 들어간다(`Copy`라 `String`을 담을 수 없다). SQL, 결과 값, 비밀번호, 서버가 준 글, 연결의 이름과 주소는 넣을 길이
//! 없다. 라이브러리가 남기는 로그도 글은 버리고 자리(모듈과 줄)만 받는다.
//!
//! [`record`]는 기다리지 않는다. 줄에 넣기만 하고, 파일은 스레드 하나(`dadb-log`)가 쓴다. 줄이 차면 버리고 버린 수를
//! 남긴다. 셀 그리기, 스크롤, 결과 받기처럼 자주 도는 길에서는 부르지 않는다.

mod event;
mod library_log;
mod log_file;
mod os_version;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime};

pub use event::Event;

use log_file::LogFile;

/// 줄 하나에 쌓아 두는 사건의 한도. 파일을 쓰지 못하고 막혀 있어도(끊긴 네트워크 폴더) 메모리가 늘지 않는다.
const QUEUE_LIMIT: usize = 1_000;

/// 로그 파일을 쓰는 스레드의 이름.
const LOG_THREAD: &str = "dadb-log";

/// 로그 스레드에 보내는 것.
enum Message {
    Event(SystemTime, Event),
    /// 앞에 보낸 것을 모두 쓴 뒤 답한다.
    Flush(SyncSender<()>),
}

/// 사건을 받는 곳. 앱에는 하나([`RECORDER`])다.
struct Recorder {
    queue: SyncSender<Message>,
    /// 파일을 열기 전까지 들고 있는 받는 쪽.
    waiting: Mutex<Option<Receiver<Message>>>,
    /// 줄이 차서 버린 수. 다음에 쓸 때 남기고 0으로 돌린다.
    dropped: AtomicU64,
}

static RECORDER: OnceLock<Recorder> = OnceLock::new();

impl Recorder {
    fn new(limit: usize) -> Self {
        let (queue, waiting) = sync_channel(limit);
        Self {
            queue,
            waiting: Mutex::new(Some(waiting)),
            dropped: AtomicU64::new(0),
        }
    }

    fn record(&self, at: SystemTime, event: Event) {
        if self.queue.try_send(Message::Event(at, event)).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// 줄에 든 것을 `file`에 쓴다. 보내는 쪽이 모두 없어지면 끝난다.
    fn write_all(&self, queue: &Receiver<Message>, file: &mut LogFile) {
        for message in queue {
            match message {
                Message::Event(at, event) => {
                    file.write(at, event);
                    let dropped = self.dropped.swap(0, Ordering::Relaxed);
                    if dropped > 0 {
                        file.write(SystemTime::now(), Event::Dropped { count: dropped });
                    }
                }
                Message::Flush(done) => {
                    // 기다리다 그만둔 쪽이면 받을 곳이 없다.
                    let _ = done.try_send(());
                }
            }
        }
    }

    fn take_queue(&self) -> Option<Receiver<Message>> {
        self.waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    fn flush(&self, limit: Duration) -> Result<(), RecvTimeoutError> {
        let (done, finished) = sync_channel(1);
        if self.queue.try_send(Message::Flush(done)).is_err() {
            return Err(RecvTimeoutError::Disconnected);
        }
        finished.recv_timeout(limit)
    }
}

/// 사건을 받기 시작한다. `main`에서 가장 먼저 부른다. 파일은 [`open`]을 부를 때까지 만들지 않고, 그때까지의 사건은 줄에
/// 남는다.
pub fn install() {
    if RECORDER.set(Recorder::new(QUEUE_LIMIT)).is_ok() {
        library_log::install();
    }
}

/// 설정 폴더(`config_dir`)에 로그를 쓰기 시작한다. 창이 뜬 뒤에 부른다. 설정 폴더가 없거나 스레드를 만들지 못하면 받는
/// 쪽을 버려, 그 뒤의 사건은 쌓이지 않고 버려진다. 로그 때문에 앱을 멈추지 않는다.
pub fn open(config_dir: Option<PathBuf>) {
    let Some(recorder) = RECORDER.get() else {
        return;
    };
    let Some(queue) = recorder.take_queue() else {
        return;
    };
    let Some(config_dir) = config_dir else {
        return;
    };
    let _ = thread::Builder::new()
        .name(LOG_THREAD.into())
        .spawn(move || recorder.write_all(&queue, &mut LogFile::new(log_dir(&config_dir))));
}

/// 로그와 크래시 기록을 두는 폴더.
fn log_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("logs")
}

/// 사건을 남긴다. 기다리지 않는다. [`install`] 전이면(테스트 등) 아무 일도 하지 않는다.
pub fn record(event: Event) {
    if let Some(recorder) = RECORDER.get() {
        recorder.record(SystemTime::now(), event);
    }
}

/// 앞에 남긴 사건을 파일에 다 쓸 때까지 `limit`까지 기다린다. 앱을 끝내기 바로 전에 부른다.
pub fn flush(limit: Duration) {
    if let Some(recorder) = RECORDER.get() {
        // 다 쓰지 못했어도 앱은 끝나야 한다.
        let _ = recorder.flush(limit);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;
    use std::thread;
    use std::time::{Duration, SystemTime};

    use super::log_file::{LOG_FILE, LogFile};
    use super::{Event, Recorder};

    /// `recorder`의 줄을 `dir`에 쓰는 스레드를 띄운다.
    fn start(recorder: &Arc<Recorder>, dir: std::path::PathBuf) {
        let queue = recorder.take_queue().unwrap();
        let recorder = Arc::clone(recorder);
        thread::spawn(move || recorder.write_all(&queue, &mut LogFile::new(dir)));
    }

    /// 파일을 열기 전에 남긴 사건도 순서대로 쓴다.
    #[test]
    fn events_before_open_are_written() {
        let dir = tempfile::tempdir().unwrap();
        let recorder = Arc::new(Recorder::new(10));
        recorder.record(SystemTime::now(), Event::started());
        recorder.record(SystemTime::now(), Event::Stopped);

        start(&recorder, dir.path().to_owned());
        recorder.flush(Duration::from_secs(5)).unwrap();

        let text = fs::read_to_string(dir.path().join(LOG_FILE)).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(lines[0].contains("app started"), "{text}");
        assert!(lines[1].ends_with("app stopped"), "{text}");
    }

    /// 줄이 차면 기다리지 않고 버리고, 버린 수를 남긴다.
    #[test]
    fn full_queue_drops_and_counts() {
        let dir = tempfile::tempdir().unwrap();
        let recorder = Arc::new(Recorder::new(2));
        for _ in 0..5 {
            recorder.record(SystemTime::now(), Event::Stopped);
        }

        start(&recorder, dir.path().to_owned());
        // 줄이 비기를 기다린다. 차 있으면 `flush`도 줄에 넣지 못한다.
        while recorder.flush(Duration::from_secs(5)).is_err() {
            thread::sleep(Duration::from_millis(5));
        }

        let text = fs::read_to_string(dir.path().join(LOG_FILE)).unwrap();
        assert_eq!(text.matches("app stopped").count(), 2, "{text}");
        assert_eq!(text.matches("dropped count=3").count(), 1, "{text}");
    }

    /// 파일을 쓰지 못해도 기다리는 쪽이 멈추지 않는다.
    #[test]
    fn unwritable_folder_does_not_block() {
        let dir = tempfile::tempdir().unwrap();
        // 폴더가 있어야 할 자리에 파일이 있다.
        let blocked = dir.path().join("logs");
        fs::write(&blocked, "").unwrap();
        let recorder = Arc::new(Recorder::new(10));

        start(&recorder, blocked);
        recorder.record(SystemTime::now(), Event::Stopped);

        recorder.flush(Duration::from_secs(5)).unwrap();
    }
}
