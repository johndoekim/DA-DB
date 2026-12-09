//! 실행 기록을 설정 폴더에 덧붙이는 쪽(#64). 파일 일은 `dadb-io` 스레드가 받은 순서대로 한다(UI 스레드에서 파일
//! I/O를 하지 않는다).
//!
//! 기록을 켰는지는 처음 덧붙일 때 그 스레드가 설정 파일을 읽어 정한다. 앱을 띄울 때는 기록 파일도 설정도 읽지 않는다.
//! 기록 창의 읽기, 켜고 끄기, 지우기도 같은 스레드에서 해서 덧붙이기와 순서가 섞이지 않는다.

use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use dadb_config::{
    HistoryEntry, HistoryLog, HistorySettings, read_history, read_history_settings,
    write_history_settings,
};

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

/// 기록 창이 열 때 읽은 것.
#[derive(Debug)]
pub struct LoadedHistory {
    /// 기록. 파일 순서(오래된 것부터)다.
    pub entries: Vec<HistoryEntry>,
    /// 기록을 켰는지.
    pub enabled: bool,
}

impl HistoryWriter {
    /// 기록과 설정을 읽는다(기록 창을 열 때). 덧붙이기가 기억한 켜짐도 파일 값으로 맞춘다. 스레드가 없어졌으면
    /// `None`이다.
    pub fn load(&self) -> impl Future<Output = Option<io::Result<LoadedHistory>>> + 'static {
        let (state, config_dir) = (Arc::clone(&self.state), self.config_dir.clone());
        self.io.run(move || {
            let enabled = read_history_settings(&config_dir).settings.enabled;
            lock(&state).enabled = Some(enabled);
            read_history(&config_dir).map(|entries| LoadedHistory { entries, enabled })
        })
    }

    /// 기록을 켜거나 끈다. 설정 파일을 이 빌드가 고칠 수 없으면(더 높은 버전, 읽지 못함) 고치지 않고 에러다.
    pub fn set_enabled(
        &self,
        enabled: bool,
    ) -> impl Future<Output = Option<io::Result<()>>> + 'static {
        let (state, config_dir) = (Arc::clone(&self.state), self.config_dir.clone());
        self.io.run(move || {
            if !read_history_settings(&config_dir).writable {
                return Err(io::Error::other(
                    "기록 설정 파일을 이 앱이 고칠 수 없다(더 새 앱이 썼거나 읽지 못했다)",
                ));
            }
            write_history_settings(&config_dir, HistorySettings { enabled })?;
            lock(&state).enabled = Some(enabled);
            Ok(())
        })
    }

    /// 기록을 모두 지운다.
    pub fn clear(&self) -> impl Future<Output = Option<io::Result<()>>> + 'static {
        let state = Arc::clone(&self.state);
        self.io.run(move || lock(&state).log.clear())
    }
}

fn lock(state: &Mutex<WriterState>) -> MutexGuard<'_, WriterState> {
    // 잠금 안에서는 파일 일만 한다. 독이 들어도 값은 멀쩡하다.
    state.lock().unwrap_or_else(PoisonError::into_inner)
}
