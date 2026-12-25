//! 실행 기록을 설정 폴더에 덧붙이는 쪽(#64). 파일 일은 `dadb-io` 스레드가 받은 순서대로 한다(UI 스레드에서 파일
//! I/O를 하지 않는다).
//!
//! 기록을 켰는지는 처음 덧붙일 때 그 스레드가 설정 파일을 읽어 정한다. 앱을 띄울 때는 기록 파일도 설정도 읽지 않는다.
//! 기록 창의 읽기, 켜고 끄기, 지우기도 같은 스레드에서 해서 덧붙이기와 순서가 섞이지 않는다.
//!
//! 덧붙일 기록은 모아 두고 일 하나로 쓴다. 문장이 많은 스크립트가 `dadb-io` 줄을 기록 일로 채워 연결 목록, 키체인,
//! 작업 공간 저장을 밀어내지 않게 한다(최종 검토). 모으는 동안 읽기, 켜고 끄기, 지우기를 줄에 넣으면 그때까지 모은
//! 기록은 그 일이 먼저 다룬다(누른 순서대로).

use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use dadb_config::{
    HistoryEntry, HistoryLog, HistorySettings, read_history, read_history_settings,
    write_history_settings,
};
use dadb_core::tr;

use crate::diagnostics::{self, SavedFile};
use crate::io_worker::IoWorker;

/// 기록을 덧붙이는 쪽. `MainView`가 하나 든다.
pub struct HistoryWriter {
    io: Arc<IoWorker>,
    config_dir: PathBuf,
    /// `dadb-io` 스레드에서만 만진다. 일이 클로저로 넘어가므로 `Arc`로 나눠 든다.
    state: Arc<Mutex<WriterState>>,
    /// 아직 쓰지 않은 기록. UI 스레드가 넣고 `dadb-io` 스레드가 꺼낸다.
    waiting: Arc<Mutex<Waiting>>,
}

#[derive(Debug)]
struct WriterState {
    log: HistoryLog,
    /// 기록을 켰는지. 아직 설정을 읽지 않았으면 `None`이다.
    enabled: Option<bool>,
}

#[derive(Debug, Default)]
struct Waiting {
    entries: Vec<HistoryEntry>,
    /// 모은 기록을 쓸 일을 줄에 넣었다.
    scheduled: bool,
    /// 다른 일이 모은 기록을 가져갈 때마다 늘린다. 그 앞에 넣은 쓰기 일은 뒤에 모인 기록을 꺼내지 않는다.
    generation: u64,
}

impl HistoryWriter {
    pub fn new(io: Arc<IoWorker>, config_dir: PathBuf) -> Self {
        Self {
            state: Arc::new(Mutex::new(WriterState {
                log: HistoryLog::new(config_dir.clone()),
                enabled: None,
            })),
            waiting: Arc::default(),
            io,
            config_dir,
        }
    }

    /// 기록을 덧붙인다. 기록을 껐으면 버린다. 쓰지 못하면(디스크 가득 참 등) 그 기록은 잃는다. 기록은 잃어도 되는
    /// 값이라 실행을 막지 않는다.
    pub fn append(&self, entries: impl IntoIterator<Item = HistoryEntry>) {
        let mut waiting = lock(&self.waiting);
        let before = waiting.entries.len();
        waiting.entries.extend(entries);
        if waiting.entries.len() == before || waiting.scheduled {
            return;
        }
        waiting.scheduled = true;
        let generation = waiting.generation;
        drop(waiting);
        let (pending, state, config_dir) = (
            Arc::clone(&self.waiting),
            Arc::clone(&self.state),
            self.config_dir.clone(),
        );
        // 일은 바로 줄에 들어간다. 결과는 기다리지 않는다.
        drop(self.io.run(move || {
            let entries = {
                let mut waiting = lock(&pending);
                if waiting.generation != generation {
                    // 뒤에 넣은 다른 일이 이미 가져갔다.
                    return;
                }
                waiting.scheduled = false;
                std::mem::take(&mut waiting.entries)
            };
            write(&mut lock(&state), &config_dir, &entries);
        }));
    }

    /// 모은 기록을 가져간다. 지금 줄에 넣는 일이 먼저 다룬다. 앞에 넣은 쓰기 일은 이제 아무것도 꺼내지 않는다.
    fn take_waiting(&self) -> Vec<HistoryEntry> {
        let mut waiting = lock(&self.waiting);
        waiting.generation += 1;
        waiting.scheduled = false;
        std::mem::take(&mut waiting.entries)
    }
}

/// 기록을 켰으면 덧붙인다. 켰는지를 아직 모르면 설정 파일을 읽는다.
fn write(state: &mut WriterState, config_dir: &Path, entries: &[HistoryEntry]) {
    if entries.is_empty() {
        return;
    }
    let enabled = *state
        .enabled
        .get_or_insert_with(|| read_history_settings(config_dir).settings.enabled);
    if enabled && let Err(err) = state.log.append(entries) {
        diagnostics::record_save_failure(SavedFile::History, &err);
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
    /// 기록과 설정을 읽는다(기록 창을 열 때). 모아 둔 기록을 먼저 쓰고, 덧붙이기가 기억한 켜짐도 파일 값으로 맞춘다.
    /// 스레드가 없어졌으면 `None`이다.
    pub fn load(&self) -> impl Future<Output = Option<io::Result<LoadedHistory>>> + 'static {
        let earlier = self.take_waiting();
        let (state, config_dir) = (Arc::clone(&self.state), self.config_dir.clone());
        self.io.run(move || {
            let mut state = lock(&state);
            write(&mut state, &config_dir, &earlier);
            let enabled = read_history_settings(&config_dir).settings.enabled;
            state.enabled = Some(enabled);
            read_history(&config_dir).map(|entries| LoadedHistory { entries, enabled })
        })
    }

    /// 기록을 켜거나 끈다. 앞서 모아 둔 기록은 바꾸기 전 설정대로 쓴다. 설정 파일을 이 빌드가 고칠 수 없으면(더 높은
    /// 버전, 읽지 못함) 고치지 않고 에러다.
    pub fn set_enabled(
        &self,
        enabled: bool,
    ) -> impl Future<Output = Option<io::Result<()>>> + 'static {
        let earlier = self.take_waiting();
        let (state, config_dir) = (Arc::clone(&self.state), self.config_dir.clone());
        self.io.run(move || {
            let mut state = lock(&state);
            write(&mut state, &config_dir, &earlier);
            if !read_history_settings(&config_dir).writable {
                return Err(io::Error::other(tr!(
                    "기록 설정 파일을 이 앱에서 바꿀 수 없습니다(상위 버전 앱이 썼거나 읽지 \
                         못했습니다)",
                    "This app cannot change the history settings file (a newer version of the \
                         app wrote it, or it could not be read)"
                )));
            }
            write_history_settings(&config_dir, HistorySettings { enabled })?;
            state.enabled = Some(enabled);
            Ok(())
        })
    }

    /// 기록을 모두 지운다. 앞서 모아 둔 기록도 버린다.
    pub fn clear(&self) -> impl Future<Output = Option<io::Result<()>>> + 'static {
        drop(self.take_waiting());
        let state = Arc::clone(&self.state);
        self.io.run(move || lock(&state).log.clear())
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    // 잠금 안에서는 값을 옮기거나 파일 일만 한다. 독이 들어도 값은 멀쩡하다.
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use dadb_config::{HistoryEntry, HistoryResult};

    use super::HistoryWriter;
    use crate::io_worker::IoWorker;

    fn entry(sql: &str) -> HistoryEntry {
        HistoryEntry {
            at_ms: 1,
            connection: "로컬".into(),
            connection_id: None,
            sql: sql.into(),
            truncated: false,
            result: HistoryResult::Command { rows: None },
            elapsed_ms: None,
        }
    }

    async fn shown(writer: &HistoryWriter) -> Vec<String> {
        let loaded = writer.load().await.unwrap().unwrap();
        loaded.entries.into_iter().map(|entry| entry.sql).collect()
    }

    /// 많이 덧붙여도 순서대로 모두 쓴다.
    #[tokio::test]
    async fn appends_are_written_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let writer = HistoryWriter::new(IoWorker::start().unwrap(), dir.path().to_owned());

        for n in 0..300 {
            writer.append([entry(&format!("SELECT {n}"))]);
        }

        let expected: Vec<String> = (0..300).map(|n| format!("SELECT {n}")).collect();
        assert_eq!(shown(&writer).await, expected);
    }

    /// 지우기는 누르기 전의 기록만 지운다. 모아 두던 기록도 함께다. 뒤에 덧붙인 것은 남는다.
    #[tokio::test]
    async fn clear_removes_only_entries_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let writer = HistoryWriter::new(IoWorker::start().unwrap(), dir.path().to_owned());

        writer.append([entry("SELECT 1")]);
        let cleared = writer.clear();
        writer.append([entry("SELECT 2")]);
        cleared.await.unwrap().unwrap();

        assert_eq!(shown(&writer).await, ["SELECT 2"]);
    }

    /// 끄기 전의 기록은 남고, 끈 뒤의 기록은 남지 않는다.
    #[tokio::test]
    async fn turning_off_keeps_entries_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let writer = HistoryWriter::new(IoWorker::start().unwrap(), dir.path().to_owned());

        writer.append([entry("SELECT 1")]);
        let off = writer.set_enabled(false);
        writer.append([entry("SELECT 2")]);
        off.await.unwrap().unwrap();

        let loaded = writer.load().await.unwrap().unwrap();
        assert!(!loaded.enabled);
        assert_eq!(
            loaded
                .entries
                .into_iter()
                .map(|entry| entry.sql)
                .collect::<Vec<_>>(),
            ["SELECT 1"]
        );
    }
}
