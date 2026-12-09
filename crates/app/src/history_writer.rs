//! 실행 기록을 설정 폴더에 덧붙이는 쪽(#64). 파일 일은 `dadb-io` 스레드가 받은 순서대로 한다(UI 스레드에서 파일
//! I/O를 하지 않는다).
//!
//! 기록을 켰는지는 처음 덧붙일 때 그 스레드가 설정 파일을 읽어 정한다. 앱을 띄울 때는 기록 파일도 설정도 읽지 않는다.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use dadb_config::{HistoryEntry, HistoryLog, read_history_settings};

use crate::io_worker::IoWorker;

/// 기록을 덧붙이는 쪽. `MainView`가 하나 든다.
pub struct HistoryWriter {
    io: Arc<IoWorker>,
    config_dir: PathBuf,
    /// `dadb-io` 스레드에서만 만진다. 일이 클로저로 넘어가므로 `Arc`로 나눠 든다.
    state: Arc<Mutex<WriterState>>,
}

#[derive(Debug)]
struct WriterState {
    log: HistoryLog,
    /// 기록을 켰는지. 아직 설정을 읽지 않았으면 `None`이다.
    enabled: Option<bool>,
}

impl HistoryWriter {
    pub fn new(io: Arc<IoWorker>, config_dir: PathBuf) -> Self {
        Self {
            state: Arc::new(Mutex::new(WriterState {
                log: HistoryLog::new(config_dir.clone()),
                enabled: None,
            })),
            io,
            config_dir,
        }
    }

    /// 기록을 덧붙인다. 기록을 껐으면 버린다. 쓰지 못하면(디스크 가득 참 등) 그 기록은 잃는다. 기록은 잃어도 되는
    /// 값이라 실행을 막지 않는다.
    pub fn append(&self, entries: Vec<HistoryEntry>) {
        if entries.is_empty() {
            return;
        }
        let (state, config_dir) = (Arc::clone(&self.state), self.config_dir.clone());
        // 일은 바로 줄에 들어간다. 결과는 기다리지 않는다.
        drop(self.io.run(move || {
            let mut state = lock(&state);
            let enabled = *state
                .enabled
                .get_or_insert_with(|| read_history_settings(&config_dir).settings.enabled);
            if enabled {
                let _ = state.log.append(&entries);
            }
        }));
    }
}

fn lock(state: &Mutex<WriterState>) -> MutexGuard<'_, WriterState> {
    // 잠금 안에서는 파일 일만 한다. 독이 들어도 값은 멀쩡하다.
    state.lock().unwrap_or_else(PoisonError::into_inner)
}
