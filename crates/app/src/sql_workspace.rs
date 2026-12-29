//! 에디터 탭과 그 보존(#50, #61): 시작할 때 탭들을 되살리고, 입력이 멈추면 설정 폴더의 작업 공간에 저장한다.
//!
//! 되살리기가 끝날 때까지 고른 탭의 에디터를 잠근다. 읽지 못했거나, 늦었거나, 다른 앱이 작업 공간을 잡고
//! 있는 실행은 저장하지 않는다. 보존한 내용을 빈 내용으로 덮어쓰지 않으려는 것이다(연결 목록의 "읽지 못한
//! 파일은 덮어쓰지 않는다"와 같다). 작업 공간 파일 일은 모두 `dadb-io` 스레드에서 한다.
//!
//! 탭마다 에디터, 결과 패널, 연결된 파일을 든다([`SqlTab`]). 되살린 탭 가운데 고르지 않은 탭은 글만 들고
//! 있다가 처음 고를 때 에디터와 결과 패널을 만든다. 사용자가 고른 SQL 파일 열기·저장도 여기서 한다. 사용자
//! 파일은 네트워크 드라이브처럼 막힐 수 있어 작업 공간·연결 목록·키체인과 다른 스레드에서 읽고 쓴다.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use dadb_config::{
    ExportSettings, LoadedRecent, LoadedTab, LoadedWorkspace, LockError, RecentFiles,
    SavedWorkspace, TabId, WORKSPACE_DIR, WORKSPACE_FILE, WorkspaceLock, clean_workspace_dir,
    load_workspace, lock_workspace, read_recent_files, same_path, save_workspace,
    write_recent_files,
};
use dadb_core::{Text, tr_format};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, PathPromptOptions, SharedString, Task,
    Window,
};

use crate::catalog_model::CatalogModel;
use crate::diagnostics::{self, SavedFile};
use crate::io_worker::IoWorker;
use crate::live::{LiveKey, RerunExportRequested, SaveExportRequested, ServerRunRequested};
use crate::result_panel::{
    CopyKeyNeeded, CopyResultRequested, EditSaveRequested, EditTargetNeeded, ExportChosen,
    LinkedRowsRequested, ResultPanel, TotalNeeded,
};
use crate::sql_editor::{DefinitionRequested, Edited, RunRequested, SqlEditor};
use crate::sql_file::{
    FileFormat, FileStamp, LineEnding, OPEN_LIMIT_BYTES, OpenError, SqlText, file_stamp,
    read_sql_file, write_sql_file,
};
use crate::sql_tab::{
    ExternalChange, FileNote, SqlTab, TabBody, TabFile, TabKey, file_name, next_number,
    next_tab_id, tab_label,
};

mod external;

use external::changed_outside;

/// 마지막 변경 뒤 이만큼 입력이 없으면 저장한다.
pub const SAVE_DELAY: Duration = Duration::from_secs(1);
/// 되살리기를 기다리는 한도. 넘으면 빈 에디터로 시작하고 그 실행에서는 보존하지 않는다.
pub const RESTORE_TIMEOUT: Duration = Duration::from_secs(2);
/// 작업 공간 저장이 실패하면 이만큼 뒤에 다시 쓴다.
pub const SAVE_RETRY: Duration = Duration::from_secs(5);
/// 창을 닫을 때 저장이 끝나기를 기다리는 한도.
pub const FLUSH_WAIT: Duration = Duration::from_secs(3);
/// 파일 없는 글을 처음 저장할 때 저장 창에 넣는 이름.
const DEFAULT_FILE_NAME: &str = "query.sql";
const NO_WORKER: Text = Text::new(
    "파일 작업 스레드를 띄우지 못했습니다",
    "Could not start the file worker thread",
);
const WORKER_STOPPED: Text = Text::new("작업 스레드가 멈췄습니다", "The worker thread stopped");
const OPEN_ELSEWHERE: Text = Text::new(
    "다른 탭에서 연 파일입니다. 다른 이름을 선택하세요",
    "This file is open in another tab. Choose another name",
);
const REOPEN_TIMED_OUT: Text =
    Text::new("시간 안에 읽지 못했습니다", "It could not be read in time");

/// 보존 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Persistence {
    /// 이전 내용을 읽는 중. 에디터가 잠겨 있다.
    Restoring,
    /// 입력이 멈추면 저장한다.
    Active,
    /// 이 실행에서는 보존하지 않는다.
    Off(OffReason),
}

/// 보존하지 않는 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OffReason {
    /// OS 설정 폴더를 찾지 못했다.
    NoConfigDir,
    /// 파일 작업 스레드를 띄우지 못했다.
    NoWorker,
    /// 다른 앱이 작업 공간을 잡고 있다.
    Held,
    /// 작업 공간을 읽지 못했다. 그 파일은 덮어쓰지 않는다.
    Unreadable(String),
    /// 읽기가 [`RESTORE_TIMEOUT`] 안에 끝나지 않았다.
    TimedOut,
}

impl OffReason {
    /// 에디터 위 알림. `list`는 작업 공간 목록 파일 경로다(읽지 못했을 때 어느 파일인지 보인다).
    fn notice(&self, list: Option<&Path>) -> String {
        const OFF: Text = Text::new(
            "이 창의 SQL은 보존하지 않습니다",
            "SQL in this window is not kept",
        );
        match self {
            Self::NoConfigDir => tr_format!(
                "OS 설정 폴더를 찾지 못했습니다. {OFF}",
                "Could not find the OS settings folder. {OFF}"
            ),
            Self::NoWorker => format!("{NO_WORKER}. {OFF}"),
            Self::Held => tr_format!(
                "다른 DA-DB 창이 SQL 보존을 쓰고 있습니다. {OFF}",
                "Another DA-DB window is already keeping SQL. {OFF}"
            ),
            Self::Unreadable(why) => {
                let file = list.map_or_else(String::new, |list| format!(": {}", list.display()));
                tr_format!(
                    "이전 SQL 목록을 읽지 못했습니다({why}){file}. {OFF}. 그 파일을 고치거나 다른 \
                     곳으로 옮기면 다음 실행부터 보존합니다",
                    "Could not read the list of earlier SQL ({why}){file}. {OFF}. Fix the file or \
                     move it away, and SQL is kept again from the next start"
                )
            }
            Self::TimedOut => tr_format!(
                "이전 SQL을 불러오는 데 너무 오래 걸렸습니다. {OFF}",
                "Loading the earlier SQL took too long. {OFF}"
            ),
        }
    }
}

/// 파일을 열었을 때 그 탭 위 줄의 알림. UTF-8이 아닌 인코딩(#81)과 섞인 줄바꿈을 알린다. 알릴 것이 없으면 없다.
fn open_notice(path: &Path, sql: &SqlText) -> Option<String> {
    let encoding = sql.format.encoding.shown().map(|encoding| {
        tr_format!(
            "{}을 {encoding}로 열었습니다. 저장도 {encoding}로 합니다",
            "Opened {} as {encoding}. It is also saved as {encoding}",
            file_name(path)
        )
    });
    let mixed = sql.mixed.then(|| mixed_notice(path, sql.format));
    match (encoding, mixed) {
        (Some(encoding), Some(mixed)) => Some(format!("{encoding}. {mixed}")),
        (encoding, mixed) => encoding.or(mixed),
    }
}

/// 줄바꿈이 섞인 파일을 열었을 때 그 탭 위 줄의 알림.
fn mixed_notice(path: &Path, format: FileFormat) -> String {
    let unified = match format.line_ending {
        LineEnding::Crlf => "CRLF",
        LineEnding::Lf => "LF",
    };
    tr_format!(
        "줄바꿈이 섞여 있습니다({}). 저장하면 모두 {unified}로 맞춥니다",
        "Line breaks are mixed ({}). Saving changes them all to {unified}",
        file_name(path)
    )
}

/// 파일 저장이 끝났는지. 묻는 창에서 [저장]을 고른 뒤 다음 일(탭 닫기, 창 닫기)로 넘어갈지 정한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved,
    /// 마지막으로 읽거나 쓴 뒤 다른 프로그램이 파일을 이 값으로 바꿔 쓰지 않았다(#118). 어떻게 할지 물어야 한다.
    ChangedOnDisk(FileStamp),
    /// 저장 창을 닫았거나 쓰지 못했다. 쓰지 못했으면 에디터 위 줄에 이유가 보인다.
    NotSaved,
}

/// 작업 공간에 아직 쓰지 않은 변경(글, 탭 목록, 고른 탭, 파일 연결)이 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    Nothing,
    Changes,
}

/// 저장을 언제 보낼지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SaveWhen {
    /// 입력이 [`SAVE_DELAY`] 동안 멈추면.
    Later,
    /// 지금(탭을 만들거나 닫거나 파일을 열거나 저장했을 때).
    Now,
}

/// 탭에서 실행을 요청했다(에디터나 결과 표의 Ctrl+Enter, 결과의 `서버에서 정렬`).
pub enum WorkspaceEvent {
    Run(TabKey),
    /// 결과 패널이 서버에서 정렬해 달라고 했다(#82).
    ServerRun(TabKey, ServerRunRequested),
    /// 결과 패널이 다시 실행해 내보내 달라고 했다(#83).
    RerunExport(TabKey, RerunExportRequested),
    /// 결과 패널이 내보내기를 작업으로 저장해 달라고 했다(#179).
    SaveExport(TabKey, SaveExportRequested),
    /// 결과 패널이 고칠 대상을 물어 달라고 했다(#71).
    EditTarget(TabKey),
    /// 결과 패널이 복사할 행의 키를 물어 달라고 했다(#164).
    CopyKey(TabKey),
    /// 결과 패널이 보이는 결과를 다른 연결로 복사해 달라고 했다(#170).
    CopyResult(TabKey, CopyResultRequested),
    /// 결과 패널이 고른 셀의 연결된 행을 찾아 달라고 했다(#158).
    LinkedRows(TabKey, LinkedRowsRequested),
    /// 에디터의 이 자리(바이트)에 있는 이름의 정의를 열어 달라고 했다(#167).
    Definition(TabKey, usize),
    /// 결과 패널이 전체 행 수를 세어 달라고 했다(#160).
    Total(TabKey),
    /// 결과 패널이 변경을 저장해 달라고 했다(#71).
    SaveEdits(TabKey),
    /// 내보내기 창에서 고른 것을 앱 설정에 남긴다(#123).
    ExportChosen(ExportSettings),
}

impl EventEmitter<WorkspaceEvent> for SqlWorkspace {}

/// 되살리기 일의 결과.
enum Restored {
    Loaded {
        lock: WorkspaceLock,
        workspace: LoadedWorkspace,
    },
    Empty(WorkspaceLock),
    Held,
    Failed(String),
}

/// 되살리기 일의 결과. 최근 파일 목록(#81)도 같은 일에서 읽는다.
struct RestoreResult {
    restored: Restored,
    recent: LoadedRecent,
}

/// 최근 파일 목록을 파일에 써도 되는지(#81). 작업 공간을 잡은 앱만, 그리고 이 빌드가 읽은 파일일 때만 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecentWrites {
    Allowed,
    Refused,
}

/// 되살린 탭들의 연결된 파일을 다시 읽는 중.
/// 되살린 탭 가운데 고른 탭의 연결된 파일을 다시 읽는 중. 고르지 않은 탭의 파일은 처음 고를 때 읽는다.
struct Reopening {
    loaded: Vec<LoadedTab>,
    active: usize,
    /// 읽기를 기다리는 작업. 들고만 있다(버리면 멈춘다).
    job: Option<Task<()>>,
}

/// 탭 줄에 보일 탭 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabView {
    pub key: TabKey,
    pub label: String,
    pub active: bool,
}

/// 에디터 탭들과 그 보존.
pub struct SqlWorkspace {
    config_dir: Option<PathBuf>,
    io: Option<Arc<IoWorker>>,
    /// 사용자가 고른 SQL 파일을 읽고 쓰는 스레드.
    files: Option<Arc<IoWorker>>,
    persistence: Persistence,
    /// 탭들. 화면 순서다. 비지 않는다.
    tabs: Vec<SqlTab>,
    /// 고른 탭의 자리. 고른 탭은 늘 에디터가 있다.
    active: usize,
    next_key: u64,
    /// 다음 새 내용의 파일 번호.
    next_id: TabId,
    /// 닫거나 새 내용으로 바꾼 탭의 옛 내용 파일. 다음 저장이 목록을 쓴 뒤 지운다.
    removed: Vec<TabId>,
    pending: Pending,
    /// 보냈지만 아직 끝나지 않은 저장 수.
    saving: usize,
    /// 마지막 저장이 실패했으면 그 문구. 다음 저장이 성공하면 지운다.
    save_error: Option<String>,
    /// 작업 공간을 이 앱이 잡고 있다. 앱이 끝날 때까지 든다(버리면 잠금을 놓는다).
    lock: Option<WorkspaceLock>,
    save_timer: Option<Task<()>>,
    /// 되살리기를 기다리는 작업. 들고만 있다(버리면 멈춘다).
    restore: Option<Task<()>>,
    restore_timeout: Option<Task<()>>,
    reopening: Option<Reopening>,
    /// 이번 실행에서 마지막으로 열거나 저장한 폴더. 파일 없는 글의 저장 창이 여기서 열린다.
    last_dir: Option<PathBuf>,
    /// 열린 연결의 스키마 트리. 그 연결을 쓰는 탭의 에디터에 넣는다(자동완성). 새로 만드는 에디터에도 넣는다.
    catalogs: HashMap<LiveKey, Entity<CatalogModel>>,
    /// 최근 연 파일(#81). 되살리기 일에서 읽고 열기·저장 때 고친다.
    recent: RecentFiles,
    recent_writes: RecentWrites,
    /// 파일 스레드에서 다른 프로그램의 변경을 보는 중인 탭(#81). 한 탭에 하나만 보낸다. 막힌 네트워크 경로가
    /// 창을 오갈 때마다 쌓여 사용자의 열기·저장을 더 늦추지 않게 하려는 것이다.
    checking: HashSet<TabKey>,
    /// 보낸 확인 일 수(테스트가 쌓이지 않는 것을 본다).
    #[cfg(test)]
    check_jobs: usize,
}

impl SqlWorkspace {
    /// 빈 탭 하나를 만들어 잠그고 `config_dir`의 작업 공간 되살리기를 시작한다. 폴더나 작업 스레드가 없으면
    /// 바로 풀고 보존하지 않는다.
    pub fn new(
        config_dir: Option<PathBuf>,
        io: Option<Arc<IoWorker>>,
        files: Option<Arc<IoWorker>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut workspace = Self {
            config_dir: config_dir.clone(),
            io: io.clone(),
            files,
            persistence: Persistence::Restoring,
            tabs: Vec::new(),
            active: 0,
            next_key: 0,
            next_id: TabId(1),
            removed: Vec::new(),
            pending: Pending::Nothing,
            saving: 0,
            save_error: None,
            lock: None,
            save_timer: None,
            restore: None,
            restore_timeout: None,
            reopening: None,
            last_dir: None,
            catalogs: HashMap::new(),
            recent: RecentFiles::default(),
            recent_writes: RecentWrites::Refused,
            checking: HashSet::new(),
            #[cfg(test)]
            check_jobs: 0,
        };
        let key = workspace.new_key();
        let body = workspace.open_body(key, "", 0, None, window, cx);
        if let TabBody::Open { editor, .. } = &body {
            editor.update(cx, SqlEditor::lock);
        }
        let id = workspace.take_id();
        workspace
            .tabs
            .push(new_tab(key, id, Some(1), body, TabFile::default()));
        match (config_dir, io) {
            (Some(dir), Some(io)) => workspace.start_restore(dir, &io, window, cx),
            (None, _) => {
                workspace.settle(Persistence::Off(OffReason::NoConfigDir), None, window, cx);
            }
            (Some(_), None) => {
                workspace.settle(Persistence::Off(OffReason::NoWorker), None, window, cx);
            }
        }
        workspace
    }

    #[cfg(test)]
    pub fn persistence(&self) -> &Persistence {
        &self.persistence
    }

    /// 작업 공간 일을 하는 스레드. 테스트가 붙잡아 막힌 저장을 흉내 낸다.
    #[cfg(test)]
    pub fn worker(&self) -> Option<Arc<IoWorker>> {
        self.io.clone()
    }

    /// 되살리기가 끝났다(되살렸든 포기했든). 에디터가 풀려 있다.
    pub fn is_settled(&self) -> bool {
        self.persistence != Persistence::Restoring
    }

    /// 작업 공간에 아직 쓰지 않았거나 쓰는 중인 변경이 있다. 창을 닫기 전에 [`Self::flush`]를 기다린다.
    pub fn has_unsaved(&self) -> bool {
        self.persistence == Persistence::Active
            && (self.pending == Pending::Changes || self.saving > 0)
    }

    /// 에디터 위에 보일 알림. 보존하지 않거나 마지막 저장이 실패했을 때만 있다.
    pub fn notice(&self) -> Option<String> {
        match &self.persistence {
            Persistence::Off(reason) => {
                let list = self
                    .config_dir
                    .as_ref()
                    .map(|dir| dir.join(WORKSPACE_DIR).join(WORKSPACE_FILE));
                Some(reason.notice(list.as_deref()))
            }
            Persistence::Restoring | Persistence::Active => self.save_error.as_ref().map(|err| {
                tr_format!(
                    "SQL을 보존하지 못했습니다: {err}",
                    "Could not keep the SQL: {err}"
                )
            }),
        }
    }

    /// 걸린 저장을 바로 보내고, 앞서 보낸 작업 공간 저장과 파일 쓰기가 모두 끝나면 끝나는 future를 돌려준다.
    ///
    /// GPUI 실행기 없이 끝난다. 앱 종료 훅(`on_app_quit`)은 메인 스레드 작업을 돌리지 않고 돌려준 future만
    /// poll하므로, `cx.spawn` 작업을 기다리면 끝나지 않는다. 한도는 부르는 쪽이 둔다.
    pub fn flush(&mut self, cx: &mut Context<Self>) -> impl Future<Output = ()> + 'static + use<> {
        // 저장 일은 여기서 줄 선다. 끝난 뒤 상태를 고치는 작업은 실행기가 돌 때 돈다.
        self.save_now(cx).detach();
        // 작업 스레드는 받은 순서대로 하므로, 빈 일이 끝나면 앞의 일도 끝났다. 보존하지 않는 실행이어도 기다린다.
        // 같은 스레드가 연결 목록과 키체인 일도 한다(18-12).
        let workspace = self.io.as_ref().map(|io| io.run(|| ()));
        let files = self.files.as_ref().map(|files| files.run(|| ()));
        async move {
            if let Some(barrier) = workspace {
                barrier.await;
            }
            if let Some(barrier) = files {
                barrier.await;
            }
        }
    }

    // ---- 탭 읽기

    /// 탭 줄에 보일 탭들(순서대로).
    pub fn tab_views(&self) -> Vec<TabView> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| TabView {
                key: tab.key,
                label: tab.label(),
                active: index == self.active,
            })
            .collect()
    }

    pub fn active_key(&self) -> TabKey {
        self.active_tab().key
    }

    /// 고른 탭의 에디터. 고른 탭은 늘 에디터가 있다.
    pub fn active_editor(&self) -> &Entity<SqlEditor> {
        self.active_tab()
            .editor()
            .expect("고른 탭은 늘 에디터가 있다")
    }

    /// 고른 탭의 결과 패널.
    pub fn active_results(&self) -> &Entity<ResultPanel> {
        self.active_tab()
            .results()
            .expect("고른 탭은 늘 결과 패널이 있다")
    }

    /// 고른 탭이 연결된 파일.
    pub fn active_file(&self) -> &TabFile {
        &self.active_tab().file
    }

    /// 고른 탭의 마지막 열기·저장 실패나 되살릴 때의 알림. 에디터 위 줄에 보인다.
    pub fn active_file_note(&self) -> Option<&FileNote> {
        self.active_tab().file_note.as_ref()
    }

    #[cfg(test)]
    pub fn active_file_text(&self) -> Option<&str> {
        self.active_file_note().map(|note| note.text.as_str())
    }

    /// 고른 탭의 이름.
    #[cfg(test)]
    pub fn active_label(&self) -> String {
        self.active_tab().label()
    }

    /// 고른 탭 파일의 인코딩 이름. UTF-8이면 없다(#81).
    pub fn active_encoding(&self) -> Option<&'static str> {
        let format = self.active_tab().file.format?;
        format.encoding.shown()
    }

    /// 고른 탭이 다른 프로그램이 바꾼 파일의 다시 읽기를 기다리는지(#81).
    pub fn active_external(&self) -> ExternalChange {
        self.active_tab().external
    }

    pub fn editor_of(&self, key: TabKey) -> Option<&Entity<SqlEditor>> {
        self.tab(key).and_then(SqlTab::editor)
    }

    pub fn results_of(&self, key: TabKey) -> Option<&Entity<ResultPanel>> {
        self.tab(key).and_then(SqlTab::results)
    }

    /// 에디터가 있는 탭들의 결과 패널.
    pub fn open_results(&self) -> impl Iterator<Item = (TabKey, &Entity<ResultPanel>)> {
        self.tabs
            .iter()
            .filter_map(|tab| tab.results().map(|results| (tab.key, results)))
    }

    /// 묻는 창과 알림에 보일 이름(●를 붙이지 않는다).
    pub fn name_of(&self, key: TabKey) -> Option<String> {
        self.tab(key).map(SqlTab::name)
    }

    /// `key` 탭이 쓰는 연결.
    pub fn connection_of(&self, key: TabKey) -> Option<LiveKey> {
        self.tab(key).and_then(|tab| tab.connection)
    }

    /// 고른 탭이 쓰는 연결.
    pub fn active_connection(&self) -> Option<LiveKey> {
        self.active_tab().connection
    }

    /// 탭마다 쓰는 연결(탭 순서).
    pub fn connections(&self) -> impl Iterator<Item = Option<LiveKey>> + '_ {
        self.tabs.iter().map(|tab| tab.connection)
    }

    /// `connection`을 쓰는 탭들(탭 순서).
    pub fn tabs_on(&self, connection: LiveKey) -> Vec<TabKey> {
        self.tabs
            .iter()
            .filter(|tab| tab.connection == Some(connection))
            .map(|tab| tab.key)
            .collect()
    }

    #[cfg(test)]
    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    /// 사용자 파일 스레드(테스트에서 붙잡을 때 쓴다).
    #[cfg(test)]
    pub fn files_worker(&self) -> Option<Arc<IoWorker>> {
        self.files.clone()
    }

    /// 다른 프로그램의 변경을 보는 중인 탭 수(#81).
    #[cfg(test)]
    pub fn checks_in_flight(&self) -> usize {
        self.checking.len()
    }

    /// 지금까지 파일 스레드에 보낸 확인 일 수(#81).
    #[cfg(test)]
    pub fn check_jobs(&self) -> usize {
        self.check_jobs
    }

    /// 탭을 닫으면 글이 사라지므로 먼저 물어야 하는지([`discard_needs_confirm`]).
    pub fn asks_before_discard(&self, key: TabKey, cx: &App) -> bool {
        self.tab(key)
            .is_some_and(|tab| discard_needs_confirm(&tab.file, tab.text_is_empty(cx)))
    }

    /// 창을 닫기 전에 물어야 하는 탭들([`close_needs_confirm`]). 보존하지 않는 실행이거나 마지막 저장이
    /// 실패했으면 글이 작업 공간에 남지 않는다.
    pub fn asks_before_close(&self, cx: &App) -> Vec<TabKey> {
        let on_close = match (&self.persistence, &self.save_error) {
            (Persistence::Active, None) => OnClose::Preserved,
            _ => OnClose::Lost,
        };
        self.tabs
            .iter()
            .filter(|tab| close_needs_confirm(&tab.file, tab.text_is_empty(cx), on_close))
            .map(|tab| tab.key)
            .collect()
    }

    fn active_tab(&self) -> &SqlTab {
        &self.tabs[self.active]
    }

    fn tab(&self, key: TabKey) -> Option<&SqlTab> {
        self.tabs.iter().find(|tab| tab.key == key)
    }

    fn tab_mut(&mut self, key: TabKey) -> Option<&mut SqlTab> {
        self.tabs.iter_mut().find(|tab| tab.key == key)
    }

    fn index_of(&self, key: TabKey) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.key == key)
    }

    // ---- 탭 바꾸기

    /// 빈 `새 SQL` 탭을 끝에 만들고 고른다.
    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> TabKey {
        if !self.is_settled() {
            return self.active_key();
        }
        let key = self.new_key();
        let number = next_number(self.tabs.iter().filter_map(|tab| tab.number));
        // 새 탭은 고른 탭의 연결을 이어받는다(#62).
        let connection = self.active_connection();
        let body = self.open_body(key, "", 0, connection, window, cx);
        let id = self.take_id();
        let mut tab = new_tab(key, id, Some(number), body, TabFile::default());
        tab.connection = connection;
        self.tabs.push(tab);
        self.show(self.tabs.len() - 1, window, cx);
        self.changed(SaveWhen::Now, cx);
        key
    }

    /// `text`를 넣은 새 편집 탭을 열고 고른다(#69 객체 패널의 `새 탭에 열기`). 탭은 `connection`을 쓰고, 커서는
    /// 맨 앞이며, 실행하지 않는다. 빈 탭이 있어도 새로 연다(쓰던 탭을 건드리지 않는다).
    pub fn new_tab_with_text(
        &mut self,
        text: &str,
        connection: Option<LiveKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabKey {
        if !self.is_settled() {
            return self.active_key();
        }
        let number = next_number(self.tabs.iter().filter_map(|tab| tab.number));
        let name = (Some(number), TabFile::default());
        self.push_text_tab(name, (text, 0), connection, window, cx)
    }

    /// 트리에서 고른 테이블의 데이터를 보일 새 편집 탭을 열고 고른다(#154). 탭 이름은 `table`이고 글은 `sql`이다.
    /// 커서는 끝의 `;` 앞이라 바로 조건을 이어 쓸 수 있다. 실행은 부르는 쪽이 한다. 빈 탭이 있어도 새로 연다.
    pub fn new_table_tab(
        &mut self,
        table: &str,
        sql: &str,
        connection: Option<LiveKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabKey {
        if !self.is_settled() {
            return self.active_key();
        }
        let file = TabFile {
            table: Some(table.to_owned()),
            ..TabFile::default()
        };
        let cursor = sql.strip_suffix(';').unwrap_or(sql).len();
        self.push_text_tab((None, file), (sql, cursor), connection, window, cx)
    }

    /// `connection`에서 `sql`로 연 뒤 글을 고치지 않은 테이블 탭(#154). 같은 테이블을 다시 열 때 이 탭을 고른다.
    pub fn untouched_table_tab(&self, connection: LiveKey, sql: &str, cx: &App) -> Option<TabKey> {
        self.tabs
            .iter()
            .find(|tab| {
                tab.connection == Some(connection)
                    && tab.file.table.is_some()
                    && !tab.file.modified
                    && tab.text_is(sql, cx)
            })
            .map(|tab| tab.key)
    }

    /// `key` 탭을 `from` 탭에서 열었다(#158). 고른 채로 닫으면 `from`으로 돌아간다. 자기 자신에서 연 것은 적지 않는다.
    pub fn set_opened_from(&mut self, key: TabKey, from: TabKey) {
        if key != from
            && let Some(tab) = self.tab_mut(key)
        {
            tab.opened_from = Some(from);
        }
    }

    /// 글과 커서를 넣은 새 탭을 끝에 만들고 고른다. `number`와 `file`이 탭 이름을 정한다.
    fn push_text_tab(
        &mut self,
        (number, file): (Option<u32>, TabFile),
        (text, cursor): (&str, usize),
        connection: Option<LiveKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabKey {
        let key = self.new_key();
        let body = self.open_body(key, text, cursor, connection, window, cx);
        let id = self.take_id();
        let mut tab = new_tab(key, id, number, body, file);
        tab.connection = connection;
        tab.dirty = true;
        self.tabs.push(tab);
        self.show(self.tabs.len() - 1, window, cx);
        self.changed(SaveWhen::Now, cx);
        key
    }

    /// `key` 탭을 고른다. 아직 에디터가 없으면 만든다. 그 에디터에 포커스를 준다.
    pub fn activate(&mut self, key: TabKey, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_settled() {
            return;
        }
        if let Some(index) = self.index_of(key) {
            self.show(index, window, cx);
            self.changed(SaveWhen::Later, cx);
        }
    }

    /// 고른 탭에서 `step`만큼 옆 탭을 고른다. 끝을 넘으면 반대쪽 끝으로 돈다.
    pub fn activate_next(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_settled() {
            return;
        }
        let count = self.tabs.len();
        let index = wrap_index(self.active, step, count);
        if index != self.active {
            self.show(index, window, cx);
            self.changed(SaveWhen::Later, cx);
        }
    }

    /// `key` 탭을 `to` 자리로 옮긴다(옮긴 뒤의 자리). 고른 탭은 그대로다.
    pub fn move_tab(&mut self, key: TabKey, to: usize, cx: &mut Context<Self>) {
        if !self.is_settled() {
            return;
        }
        let Some(from) = self.index_of(key) else {
            return;
        };
        let to = to.min(self.tabs.len() - 1);
        if from == to {
            return;
        }
        let active = self.active_key();
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self.index_of(active).unwrap_or(0);
        self.changed(SaveWhen::Later, cx);
    }

    /// 고른 탭을 `step`만큼 옆으로 옮긴다. 끝에서는 그대로다.
    pub fn move_active(&mut self, step: isize, cx: &mut Context<Self>) {
        let to = self
            .active
            .saturating_add_signed(step)
            .min(self.tabs.len() - 1);
        let key = self.active_key();
        self.move_tab(key, to, cx);
    }

    /// `key` 탭을 닫는다. 물어야 하는지와 실행 중인 일은 부르는 쪽이 먼저 본다. 마지막 탭이면 빈 탭 하나를
    /// 남긴다. 고른 탭을 닫으면 그 탭을 연 탭(#158)을, 없으면 오른쪽(없으면 왼쪽) 탭을 고른다.
    pub fn close_tab(&mut self, key: TabKey, window: &mut Window, cx: &mut Context<Self>) {
        // 되살리는 동안에는 탭 목록이 아직 되살린 목록이 아니다. 여기서 닫으면 되살린 목록의 내용 파일을 지울
        // 수 있다.
        if !self.is_settled() {
            return;
        }
        let Some(index) = self.index_of(key) else {
            return;
        };
        let active = self.active_key();
        let closed = self.tabs.remove(index);
        self.removed.push(closed.id);
        if self.tabs.is_empty() {
            // 마지막 탭 대신 남기는 빈 탭은 닫은 탭의 연결을 이어받는다.
            let key = self.new_key();
            let body = self.open_body(key, "", 0, closed.connection, window, cx);
            let id = self.take_id();
            let mut tab = new_tab(key, id, Some(1), body, TabFile::default());
            tab.connection = closed.connection;
            self.tabs.push(tab);
            self.show(0, window, cx);
        } else if active == key {
            let next = closed
                .opened_from
                .and_then(|from| self.index_of(from))
                .unwrap_or(index.min(self.tabs.len() - 1));
            self.show(next, window, cx);
        } else {
            self.active = self.index_of(active).unwrap_or(0);
        }
        self.changed(SaveWhen::Now, cx);
    }

    /// 창을 닫으며 `key` 탭 파일의 바뀐 내용을 버린다. 다음 실행은 파일에 저장된 글로 연다. 작업 공간에는
    /// [`Self::flush`]가 쓴다.
    pub fn forget_file_changes(&mut self, key: TabKey, _cx: &mut Context<Self>) {
        if let Some(tab) = self.tab_mut(key)
            && tab.file.path.is_some()
            && tab.file.modified
        {
            tab.file.modified = false;
            self.pending = Pending::Changes;
        }
    }

    /// `connection`의 스키마 트리(자동완성)를 그 연결을 쓰는 탭의 에디터에 넣는다. 나중에 만드는 에디터에도
    /// 넣는다. 세션을 버리면 [`Self::clear_catalog`]로 뺀다.
    pub fn set_catalog(
        &mut self,
        connection: LiveKey,
        catalog: &Entity<CatalogModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.catalogs.insert(connection, catalog.clone());
        for tab in &self.tabs {
            if tab.connection != Some(connection) {
                continue;
            }
            if let Some(editor) = tab.editor() {
                editor.update(cx, |editor, cx| {
                    editor.set_catalog(catalog.clone(), window, cx);
                });
            }
        }
    }

    /// `connection`의 세션을 버렸다. 그 연결을 쓰는 탭의 자동완성이 키워드만 낸다. 탭은 그 연결을 계속 쓴다.
    pub fn clear_catalog(&mut self, connection: LiveKey, cx: &mut Context<Self>) {
        self.catalogs.remove(&connection);
        for tab in &self.tabs {
            if tab.connection != Some(connection) {
                continue;
            }
            if let Some(editor) = tab.editor() {
                editor.update(cx, SqlEditor::clear_catalog);
            }
        }
    }

    /// `tab`이 `connection`을 쓰게 한다. 에디터의 자동완성도 그 연결의 트리로 바꾼다. 결과 패널은 부르는 쪽이
    /// 먼저 비운다. 다시 열 때 되살리게 작업 공간에 남긴다(#123).
    pub fn set_connection(
        &mut self,
        tab: TabKey,
        connection: Option<LiveKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let catalog = connection.and_then(|key| self.catalogs.get(&key).cloned());
        let Some(tab) = self.tab_mut(tab) else {
            return;
        };
        if tab.connection == connection {
            return;
        }
        tab.connection = connection;
        if let Some(editor) = tab.editor() {
            editor.update(cx, |editor, cx| match catalog {
                Some(catalog) => editor.set_catalog(catalog, window, cx),
                None => editor.clear_catalog(cx),
            });
        }
        self.changed(SaveWhen::Now, cx);
    }

    /// `connection`을 버렸다(끊기, 삭제). 그 연결을 쓰던 탭은 연결이 없고 자동완성이 키워드만 낸다.
    pub fn forget_connection(&mut self, connection: LiveKey, cx: &mut Context<Self>) {
        self.catalogs.remove(&connection);
        let mut used = false;
        for tab in &mut self.tabs {
            if tab.connection != Some(connection) {
                continue;
            }
            used = true;
            tab.connection = None;
            if let Some(editor) = tab.editor() {
                editor.update(cx, SqlEditor::clear_catalog);
            }
        }
        if used {
            self.changed(SaveWhen::Now, cx);
        }
        cx.notify();
    }

    /// `index` 탭을 고르고(에디터가 없으면 만든다) 그 에디터에 포커스를 준다. 연결된 파일을 다른 프로그램이
    /// 바꿨는지 본다(#81).
    fn show(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_open(index, window, cx);
        if index != self.active {
            // 가려지는 탭의 값 패널이 든 값을 놓는다(#66). 큰 값의 글자와 에디터가 그 탭에 남지 않게 한다. 돌아오면
            // 고른 셀을 다시 보인다.
            if let Some(results) = self.tabs.get(self.active).and_then(SqlTab::results) {
                results.update(cx, ResultPanel::release_value_panel);
            }
        }
        self.active = index;
        if let Some(editor) = self.tabs[index].editor() {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
        self.check_files(Some(self.tabs[index].key), window, cx);
        cx.notify();
    }

    /// `index` 탭이 글만 들고 있으면 에디터와 결과 패널을 만든다. 연결된 파일을 아직 다시 읽지 않았으면 읽는다.
    fn ensure_open(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.tabs[index].body, TabBody::Waiting { .. }) {
            return;
        }
        let (key, connection) = (self.tabs[index].key, self.tabs[index].connection);
        let placeholder = TabBody::Waiting {
            text: String::new(),
            cursor: 0,
            reread: false,
        };
        let TabBody::Waiting {
            text,
            cursor,
            reread,
        } = std::mem::replace(&mut self.tabs[index].body, placeholder)
        else {
            return;
        };
        let body = self.open_body(key, &text, cursor, connection, window, cx);
        self.tabs[index].body = body;
        if reread {
            self.reread_file(index, text, window, cx);
        }
    }

    /// 처음 고른 되살린 탭의 연결된 파일을 다시 읽는다. 다 읽거나 한도가 지날 때까지 에디터를 잠근다. 끝나면
    /// 되살릴 때와 같은 규칙([`reopen_tab`])으로 글과 형식을 정한다.
    fn reread_file(
        &mut self,
        index: usize,
        saved: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = &mut self.tabs[index];
        let (Some(path), Some(editor)) = (tab.file.path.clone(), tab.editor().cloned()) else {
            return;
        };
        let key = tab.key;
        tab.rereading = Some(saved);
        editor.update(cx, SqlEditor::lock);
        let Some(files) = self.files.clone() else {
            self.reread_done(key, Err(NO_WORKER.get().into()), window, cx);
            return;
        };
        let job = files.run(move || read_sql_file(&path, OPEN_LIMIT_BYTES));
        let read = cx.spawn_in(window, async move |this, cx| {
            let read = match job.await {
                Some(read) => read.map_err(|err| err.to_string()),
                None => Err(WORKER_STOPPED.get().into()),
            };
            this.update_in(cx, |workspace, window, cx| {
                workspace.reread_done(key, read, window, cx);
            })
            .ok();
        });
        let timer = cx.background_executor().timer(RESTORE_TIMEOUT);
        let timeout = cx.spawn_in(window, async move |this, cx| {
            timer.await;
            this.update_in(cx, |workspace, window, cx| {
                workspace.reread_done(key, Err(REOPEN_TIMED_OUT.get().into()), window, cx);
            })
            .ok();
        });
        if let Some(tab) = self.tab_mut(key) {
            tab.jobs = vec![read, timeout];
        }
    }

    /// 처음 고른 탭의 파일 다시 읽기가 끝났다(또는 한도가 지났다). 먼저 온 쪽만 반영한다.
    fn reread_done(
        &mut self,
        key: TabKey,
        read: Result<SqlText, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_mut(key) else {
            return;
        };
        let Some(saved) = tab.rereading.take() else {
            return;
        };
        let Some(editor) = tab.editor().cloned() else {
            return;
        };
        let loaded = LoadedTab {
            tab: tab.saved(cx),
            text: saved.clone(),
        };
        let reopened = reopen_tab(loaded, read);
        let changed = reopened.text != saved;
        tab.file = reopened.tab;
        tab.external = reopened.external;
        tab.file_note = reopened.note;
        tab.dirty |= changed;
        editor.update(cx, |editor, cx| {
            if changed {
                editor.restore(
                    &reopened.text,
                    clamp_cursor(&reopened.text, reopened.cursor),
                    window,
                    cx,
                );
            }
            editor.unlock(cx);
        });
        // 남은 쪽(읽기 또는 한도) 작업은 늦게 와도 `rereading`이 비어 아무것도 하지 않는다.
        self.changed(SaveWhen::Later, cx);
    }

    /// 탭 `key`의 에디터와 결과 패널을 만든다. 글은 되돌리기로 사라지지 않게 넣는다. 자동완성은 탭이 쓰는
    /// `connection`의 트리를 쓴다.
    fn open_body(
        &mut self,
        key: TabKey,
        text: &str,
        cursor: usize,
        connection: Option<LiveKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabBody {
        let editor = cx.new(|cx| SqlEditor::new(window, cx));
        let results = cx.new(|cx| ResultPanel::new(window, cx));
        let catalog = connection.and_then(|key| self.catalogs.get(&key).cloned());
        editor.update(cx, |editor, cx| {
            if !text.is_empty() {
                editor.restore(text, clamp_cursor(text, cursor), window, cx);
            }
            if let Some(catalog) = catalog {
                editor.set_catalog(catalog, window, cx);
            }
        });
        let subscriptions = vec![
            cx.subscribe(&editor, move |workspace, _, _: &Edited, cx| {
                workspace.edited(key, cx);
            }),
            cx.subscribe(&editor, move |_, _, _: &RunRequested, cx| {
                cx.emit(WorkspaceEvent::Run(key));
            }),
            cx.subscribe(&editor, move |_, _, request: &DefinitionRequested, cx| {
                cx.emit(WorkspaceEvent::Definition(key, request.offset));
            }),
            cx.subscribe(&results, move |_, _, _: &RunRequested, cx| {
                cx.emit(WorkspaceEvent::Run(key));
            }),
            cx.subscribe(&results, move |_, _, request: &ServerRunRequested, cx| {
                cx.emit(WorkspaceEvent::ServerRun(key, request.clone()));
            }),
            cx.subscribe(&results, move |_, _, request: &RerunExportRequested, cx| {
                cx.emit(WorkspaceEvent::RerunExport(key, request.clone()));
            }),
            cx.subscribe(&results, move |_, _, request: &SaveExportRequested, cx| {
                cx.emit(WorkspaceEvent::SaveExport(key, request.clone()));
            }),
            cx.subscribe(&results, move |_, _, _: &EditTargetNeeded, cx| {
                cx.emit(WorkspaceEvent::EditTarget(key));
            }),
            cx.subscribe(&results, move |_, _, _: &CopyKeyNeeded, cx| {
                cx.emit(WorkspaceEvent::CopyKey(key));
            }),
            cx.subscribe(&results, move |_, _, request: &CopyResultRequested, cx| {
                cx.emit(WorkspaceEvent::CopyResult(key, request.clone()));
            }),
            cx.subscribe(&results, move |_, _, request: &LinkedRowsRequested, cx| {
                cx.emit(WorkspaceEvent::LinkedRows(key, request.clone()));
            }),
            cx.subscribe(&results, move |_, _, _: &TotalNeeded, cx| {
                cx.emit(WorkspaceEvent::Total(key));
            }),
            cx.subscribe(&results, move |_, _, _: &EditSaveRequested, cx| {
                cx.emit(WorkspaceEvent::SaveEdits(key));
            }),
            cx.subscribe(&results, |_, _, chosen: &ExportChosen, cx| {
                cx.emit(WorkspaceEvent::ExportChosen(chosen.0));
            }),
        ];
        TabBody::Open {
            editor,
            results,
            _subscriptions: subscriptions,
        }
    }

    fn new_key(&mut self) -> TabKey {
        self.next_key += 1;
        TabKey(self.next_key)
    }

    /// 새 내용 파일 번호를 받는다. 늘기만 한다.
    fn take_id(&mut self) -> TabId {
        let id = self.next_id;
        self.next_id = TabId(id.0.saturating_add(1));
        id
    }

    // ---- 파일 열기·저장

    /// 열기 창을 띄워 고른 SQL 파일을 연다([`Self::open`]).
    pub fn prompt_open(window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            // 고르지 않았거나 창이 없어졌으면 할 일이 없다.
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update_in(cx, |workspace, window, cx| workspace.open(path, window, cx))
                .ok();
        })
        .detach();
    }

    /// `path`를 연다. 이미 열린 파일이면 그 탭을 고른다. 아니면 파일 스레드에서 읽어 고른 탭이 빈 `새 SQL`이면
    /// 그 탭에, 아니면 새 탭에 넣는다. 지금 글은 버리지 않는다. 읽지 못하면 고른 탭의 에디터 위 줄에 알린다.
    pub fn open(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_settled() {
            return;
        }
        if let Some(index) = self.tabs.iter().position(|tab| {
            tab.file
                .path
                .as_deref()
                .is_some_and(|open| same_path(open, &path))
        }) {
            self.note_recent(&path);
            self.show(index, window, cx);
            self.changed(SaveWhen::Later, cx);
            return;
        }
        let Some(files) = self.files.clone() else {
            self.fail(self.active_key(), open_failed(&path, NO_WORKER.get()), cx);
            return;
        };
        let source = path.clone();
        let job = files.run(move || read_sql_file(&source, OPEN_LIMIT_BYTES));
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            this.update_in(cx, |workspace, window, cx| {
                workspace.opened(path, result, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// 파일 읽기가 끝났다.
    fn opened(
        &mut self,
        path: PathBuf,
        result: Option<Result<SqlText, OpenError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sql = match result {
            Some(Ok(sql)) => sql,
            Some(Err(err)) => {
                // 최근 목록의 없는 파일은 목록에서 뺀다(#81).
                if matches!(&err, OpenError::Io(io) if io.kind() == io::ErrorKind::NotFound) {
                    self.forget_recent(&path);
                }
                self.fail(self.active_key(), open_failed(&path, &err.to_string()), cx);
                cx.notify();
                return;
            }
            None => {
                self.fail(
                    self.active_key(),
                    open_failed(&path, WORKER_STOPPED.get()),
                    cx,
                );
                return;
            }
        };
        self.last_dir = path.parent().map(Path::to_owned);
        self.note_recent(&path);
        let notice = open_notice(&path, &sql);
        let file = TabFile {
            path: Some(path),
            format: Some(sql.format),
            table: None,
            modified: false,
            stamp: sql.stamp,
        };
        let reuse = {
            let tab = self.active_tab();
            tab.file.path.is_none() && tab.text_is_empty(cx)
        };
        if reuse {
            // 빈 탭에 새 내용을 넣는다. 새 번호를 받아, 옛 목록이 새 내용을 가리키지 않게 한다.
            let id = self.take_id();
            let old = {
                let tab = &mut self.tabs[self.active];
                let old = std::mem::replace(&mut tab.id, id);
                tab.number = None;
                tab.file = file;
                tab.replaced += 1;
                tab.file_note = notice.map(FileNote::plain);
                tab.dirty = true;
                old
            };
            self.removed.push(old);
            let editor = self.active_editor().clone();
            editor.update(cx, |editor, cx| {
                editor.restore(&sql.text, 0, window, cx);
                editor.focus(window, cx);
            });
        } else {
            let key = self.new_key();
            let connection = self.active_connection();
            let body = self.open_body(key, &sql.text, 0, connection, window, cx);
            let id = self.take_id();
            let mut tab = new_tab(key, id, None, body, file);
            tab.connection = connection;
            tab.dirty = true;
            tab.file_note = notice.map(FileNote::plain);
            self.tabs.push(tab);
            self.show(self.tabs.len() - 1, window, cx);
        }
        self.changed(SaveWhen::Now, cx);
    }

    /// `key` 탭을 연결된 파일에 쓴다. 파일이 없으면 저장 창을 띄운다([`Self::save_as`]). 마지막으로 읽거나 쓴 뒤 다른
    /// 프로그램이 파일을 바꿨으면 쓰지 않는다([`SaveOutcome::ChangedOnDisk`]).
    pub fn save(&mut self, key: TabKey, cx: &mut Context<Self>) -> Task<SaveOutcome> {
        let Some(file) = self.tab(key).map(|tab| &tab.file) else {
            return Task::ready(SaveOutcome::NotSaved);
        };
        let known = file.stamp;
        match file.path.clone() {
            Some(path) => self.write_file(key, path, known, cx),
            None => self.save_as(key, cx),
        }
    }

    /// 다른 프로그램이 바꾼 `key` 탭의 파일을 탭의 글로 덮어쓴다. `seen`은 사용자에게 물을 때 본 값이다. 묻는 사이 또
    /// 바뀌었으면 쓰지 않는다.
    pub fn overwrite(
        &mut self,
        key: TabKey,
        seen: FileStamp,
        cx: &mut Context<Self>,
    ) -> Task<SaveOutcome> {
        match self.tab(key).and_then(|tab| tab.file.path.clone()) {
            Some(path) => self.write_file(key, path, Some(seen), cx),
            None => Task::ready(SaveOutcome::NotSaved),
        }
    }

    /// 저장 창을 띄워 고른 경로에 쓰고 탭을 그 파일로 바꾼다. 줄바꿈과 BOM은 지금 것을 지킨다. 창은 지금 파일의
    /// 폴더, 없으면 이번 실행에서 마지막으로 쓴 폴더, 그것도 없으면 홈 폴더에서 열린다. 다른 탭이 연 파일을 고르면 쓰지
    /// 않고 알린다(#124). 쓰면 한 파일을 두 탭이 가리켜 서로의 글을 덮어쓴다.
    pub fn save_as(&mut self, key: TabKey, cx: &mut Context<Self>) -> Task<SaveOutcome> {
        let Some(tab) = self.tab(key) else {
            return Task::ready(SaveOutcome::NotSaved);
        };
        let current = tab.file.path.as_deref();
        let folder = current
            .and_then(Path::parent)
            .map(Path::to_owned)
            .or_else(|| self.last_dir.clone())
            .or_else(std::env::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let name = current.map_or_else(|| DEFAULT_FILE_NAME.to_owned(), file_name);
        let chosen = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return SaveOutcome::NotSaved;
            };
            // 이미 있는 파일을 바꿀지는 저장 창이 물었다.
            let Ok(write) = this.update(cx, |workspace, cx| {
                if workspace.open_elsewhere(key, &path) {
                    workspace.fail(key, save_failed(&path, OPEN_ELSEWHERE.get()), cx);
                    return Task::ready(SaveOutcome::NotSaved);
                }
                workspace.write_file(key, path, None, cx)
            }) else {
                return SaveOutcome::NotSaved;
            };
            write.await
        })
    }

    /// `path`를 `key`가 아닌 탭이 열고 있는지.
    fn open_elsewhere(&self, key: TabKey, path: &Path) -> bool {
        self.tabs
            .iter()
            .filter(|tab| tab.key != key)
            .filter_map(|tab| tab.file.path.as_deref())
            .any(|open| same_path(open, path))
    }

    /// `key` 탭의 글을 `path`에 파일 스레드에서 쓴다. 다 쓰면 탭을 그 파일로 둔다. `known`이 있으면 쓰기 바로 전에 파일을
    /// 보고, 그 값에서 바뀌었으면 쓰지 않는다(#118).
    fn write_file(
        &mut self,
        key: TabKey,
        path: PathBuf,
        known: Option<FileStamp>,
        cx: &mut Context<Self>,
    ) -> Task<SaveOutcome> {
        let Some(files) = self.files.clone() else {
            self.fail(key, save_failed(&path, NO_WORKER.get()), cx);
            return Task::ready(SaveOutcome::NotSaved);
        };
        let Some(tab) = self.tab(key) else {
            return Task::ready(SaveOutcome::NotSaved);
        };
        let text = tab.text(cx);
        let format = tab.file.format;
        // 이번 실행에서 아직 읽지도 쓰지도 못한 파일 탭은 줄바꿈, BOM, 인코딩을 모른다. 쓰기 전에 그 파일에서 얻는다.
        // 처음 고르지 않아 다시 읽지 않은 탭(창을 닫을 때 [저장])과 다시 읽기에 실패한 탭이 그렇다. 모르는 채로 쓰면
        // CP949 파일이 UTF-8로 바뀐다(#81 최종 검토).
        let format_from = tab.file.path.clone();
        let last_write = Arc::clone(&tab.last_write);
        let (edits, replaced) = (tab.edits, tab.replaced);
        let target = path.clone();
        let job = files.run(move || {
            let mut last_write = last_write.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(now) = known.and_then(|known| changed_since(&target, known, *last_write)) {
                return Ok(Wrote::Refused(now));
            }
            let format = format
                .or_else(|| {
                    let read = read_sql_file(&format_from?, OPEN_LIMIT_BYTES).ok()?;
                    Some(read.format)
                })
                .unwrap_or_default();
            let stamp = write_sql_file(&target, &text, format)?;
            *last_write = stamp;
            Ok(Wrote::Done(format, stamp))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |workspace, cx| {
                workspace.written(key, path, (edits, replaced), result, cx)
            })
            .unwrap_or(SaveOutcome::NotSaved)
        })
    }

    /// 파일 쓰기가 끝났다. 쓰는 사이에 글을 통째로 바꿨으면(열기) 탭은 그대로 둔다. 글을 고쳤으면 쓴 파일에
    /// 연결하되 바뀐 것으로 둔다. 그사이 탭을 닫았으면 파일만 써졌다. 다른 프로그램이 바꾼 파일을 기다리던
    /// 탭이면(#81) 우리 글로 덮어썼으니 더 기다리지 않는다. 다른 프로그램이 파일을 바꿔 쓰지 않았으면 알리고
    /// `다시 읽기`를 기다린다(#118).
    fn written(
        &mut self,
        key: TabKey,
        path: PathBuf,
        (edits, replaced): (u64, u64),
        result: Option<io::Result<Wrote>>,
        cx: &mut Context<Self>,
    ) -> SaveOutcome {
        match result {
            Some(Ok(Wrote::Refused(seen))) => {
                // 그사이 탭을 닫았거나 다시 읽었으면 덮어쓸지 물을 글이 없다.
                let Some(tab) = self.tab_mut(key).filter(|tab| tab.replaced == replaced) else {
                    return SaveOutcome::NotSaved;
                };
                tab.external = ExternalChange::Waiting(seen);
                let text = tr_format!(
                    "{}. 저장하지 않았습니다",
                    "{}. Not saved",
                    changed_outside(&path)
                );
                self.fail(key, text, cx);
                SaveOutcome::ChangedOnDisk(seen)
            }
            Some(Ok(Wrote::Done(format, stamp))) => {
                self.last_dir = path.parent().map(Path::to_owned);
                self.note_recent(&path);
                if let Some(tab) = self.tab_mut(key) {
                    if tab.replaced == replaced {
                        tab.file = TabFile {
                            path: Some(path),
                            format: Some(format),
                            table: None,
                            modified: tab.edits != edits,
                            stamp,
                        };
                        tab.external = ExternalChange::None;
                        tab.number = None;
                        // 형식을 알았으니 처음 고를 때 다시 읽지 않아도 된다(쓴 글이 파일의 글이다).
                        if let TabBody::Waiting { reread, .. } = &mut tab.body {
                            *reread = false;
                        }
                    }
                    tab.file_note = None;
                    self.changed(SaveWhen::Now, cx);
                }
                SaveOutcome::Saved
            }
            Some(Err(err)) => {
                diagnostics::record_save_failure(SavedFile::SqlFile, &err);
                self.fail(key, save_failed(&path, &err.to_string()), cx);
                SaveOutcome::NotSaved
            }
            None => {
                self.fail(key, save_failed(&path, WORKER_STOPPED.get()), cx);
                SaveOutcome::NotSaved
            }
        }
    }

    // ---- 최근 파일(#81)

    /// 최근 연 파일. 최근 것부터다.
    pub fn recent_files(&self) -> &[PathBuf] {
        self.recent.paths()
    }

    /// 열거나 저장한 파일을 최근 목록 맨 앞에 둔다.
    fn note_recent(&mut self, path: &Path) {
        if self.recent.touch(path) {
            self.write_recent();
        }
    }

    /// 없는 파일을 최근 목록에서 뺀다.
    fn forget_recent(&mut self, path: &Path) {
        if self.recent.remove(path) {
            self.write_recent();
        }
    }

    /// 최근 목록을 설정 폴더에 쓴다(`dadb-io`). 쓰지 못해도 목록은 이번 실행 동안 그대로다(잃어도 되는 값이다).
    fn write_recent(&self) {
        if self.recent_writes == RecentWrites::Refused {
            return;
        }
        let (Some(dir), Some(io)) = (self.config_dir.clone(), self.io.as_ref()) else {
            return;
        };
        let files = self.recent.clone();
        drop(io.run(move || {
            let _ = write_recent_files(&dir, &files);
        }));
    }

    fn fail(&mut self, key: TabKey, text: String, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab_mut(key) {
            tab.file_note = Some(FileNote::problem(text));
        }
        cx.notify();
    }

    // ---- 되살리기

    fn start_restore(
        &mut self,
        dir: PathBuf,
        io: &IoWorker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let job = io.run(move || {
            let restored = restore_job(&dir);
            let mut recent = read_recent_files(&dir);
            // 작업 공간을 잡지 못한 앱(다른 창이 쓰는 중)은 목록을 보이기만 하고 쓰지 않는다.
            if !matches!(restored, Restored::Loaded { .. } | Restored::Empty(_)) {
                recent.writable = false;
            }
            RestoreResult { restored, recent }
        });
        self.restore = Some(cx.spawn_in(window, async move |this, cx| {
            let outcome = job.await;
            this.update_in(cx, |workspace, window, cx| {
                workspace.restored(outcome, window, cx);
            })
            .ok();
        }));
        let timer = cx.background_executor().timer(RESTORE_TIMEOUT);
        self.restore_timeout = Some(cx.spawn_in(window, async move |this, cx| {
            timer.await;
            this.update_in(cx, |workspace, window, cx| {
                if workspace.persistence != Persistence::Restoring {
                    return;
                }
                // 작업 공간은 읽었고 연결된 파일만 늦으면 읽은 것까지로 연다. 아니면 이 실행은 보존하지 않는다.
                match workspace.reopening.take() {
                    Some(reopening) => workspace.finish_restore(reopening, None, window, cx),
                    None => {
                        workspace.settle(Persistence::Off(OffReason::TimedOut), None, window, cx);
                    }
                }
            })
            .ok();
        }));
    }

    /// 되살리기 일이 끝났다. 한도가 먼저 지났으면 결과를 버린다(잡은 잠금도 함께 놓는다).
    fn restored(
        &mut self,
        outcome: Option<RestoreResult>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.persistence != Persistence::Restoring {
            return;
        }
        let outcome = outcome.map(|RestoreResult { restored, recent }| {
            self.recent = recent.files;
            self.recent_writes = if recent.writable {
                RecentWrites::Allowed
            } else {
                RecentWrites::Refused
            };
            restored
        });
        let persistence = match outcome {
            Some(Restored::Loaded { lock, workspace }) => {
                self.lock = Some(lock);
                if !workspace.tabs.is_empty() {
                    self.reopen_files(workspace, window, cx);
                    return;
                }
                Persistence::Active
            }
            Some(Restored::Empty(lock)) => {
                self.lock = Some(lock);
                Persistence::Active
            }
            Some(Restored::Held) => Persistence::Off(OffReason::Held),
            Some(Restored::Failed(why)) => Persistence::Off(OffReason::Unreadable(why)),
            None => Persistence::Off(OffReason::Unreadable(WORKER_STOPPED.get().into())),
        };
        self.restore_timeout = None;
        self.settle(persistence, None, window, cx);
    }

    /// 되살린 탭 가운데 고른 탭이 연결된 파일만 파일 스레드에서 다시 읽는다. 한도([`RESTORE_TIMEOUT`])는 그대로
    /// 돈다. 고르지 않은 탭의 파일은 처음 고를 때 읽는다. 보이지 않는 탭의 느린 파일(꺼진 네트워크 공유 등)이
    /// 시작을 늦추거나, 한도에 걸려 손대지 않은 탭을 바뀐 것으로 굳히지 않게 하려는 것이다.
    fn reopen_files(
        &mut self,
        workspace: LoadedWorkspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let LoadedWorkspace { tabs, active } = workspace;
        let active = active
            .and_then(|id| tabs.iter().position(|loaded| loaded.tab.id == id))
            .unwrap_or(0);
        let path = tabs.get(active).and_then(|loaded| loaded.tab.file.clone());
        let mut reopening = Reopening {
            loaded: tabs,
            active,
            job: None,
        };
        let (Some(path), Some(files)) = (path, self.files.clone()) else {
            // 파일이 없는 탭이거나 파일 스레드가 없다(없으면 마칠 때 그 이유를 알린다).
            self.restore_timeout = None;
            let read = self.files.is_none().then(|| Err(NO_WORKER.get().into()));
            self.finish_restore(reopening, read, window, cx);
            return;
        };
        let job = files.run(move || read_sql_file(&path, OPEN_LIMIT_BYTES));
        reopening.job = Some(cx.spawn_in(window, async move |this, cx| {
            let read = match job.await {
                Some(read) => read.map_err(|err| err.to_string()),
                None => Err(WORKER_STOPPED.get().into()),
            };
            this.update_in(cx, |workspace, window, cx| {
                workspace.reopened(read, window, cx);
            })
            .ok();
        }));
        self.reopening = Some(reopening);
    }

    /// 고른 탭의 파일을 다시 읽었다. 되살리기를 마친다.
    fn reopened(
        &mut self,
        read: Result<SqlText, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 한도가 먼저 지났으면 이미 보존한 글로 열었다.
        if let Some(reopening) = self.reopening.take() {
            self.restore_timeout = None;
            self.finish_restore(reopening, Some(read), window, cx);
        }
    }

    /// 되살리기를 마친다. 처음 만든 빈 탭(에디터가 잠긴 탭)이 고른 탭이 되고 `read`(고른 탭 파일을 다시 읽은
    /// 결과, 없으면 시간 안에 읽지 못함)로 글을 정한다([`reopen_tab`]). 나머지 탭은 글만 든다. 보존은 켠다.
    fn finish_restore(
        &mut self,
        reopening: Reopening,
        mut read: Option<Result<SqlText, String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Reopening { loaded, active, .. } = reopening;
        // 되살리기 전에는 작업 공간에 쓴 것이 없다. 그사이 쌓인 지울 번호(처음 빈 탭 등)는 되살린 목록의 번호와
        // 겹칠 수 있어 버린다. 새 번호는 되살린 번호보다 크고 이미 준 번호보다 작지 않게 한다.
        self.removed.clear();
        let restored = next_tab_id(loaded.iter().map(|loaded| loaded.tab.id));
        self.next_id = TabId(self.next_id.0.max(restored.0));
        let mut initial = self.tabs.pop();
        let mut tabs = Vec::with_capacity(loaded.len());
        let mut active_content = None;
        for (index, loaded) in loaded.into_iter().enumerate() {
            let (id, number) = (loaded.tab.id, loaded.tab.number);
            // 가리키기만 한다. 앱을 여는 것만으로 서버에 연결하지 않는다(#123).
            let kept = (loaded.tab.connection)
                .map(|id| LiveKey::on_server(id, loaded.tab.database.as_deref()));
            let tab = if index == active {
                let read = match (&loaded.tab.file, read.take()) {
                    (Some(_), Some(read)) => read,
                    (Some(_), None) => Err(REOPEN_TIMED_OUT.get().into()),
                    // 파일 없는 탭은 읽은 결과를 보지 않는다.
                    (None, _) => Err(String::new()),
                };
                let saved = loaded.tab.file.is_some().then(|| loaded.text.clone());
                let reopened = reopen_tab(loaded, read);
                // 처음 빈 탭이 되살리는 동안 연결을 얻었으면(측정 모드 연결) 고른 탭이 이어받는다.
                let (key, body, connection) = if let Some(initial) = initial.take() {
                    (initial.key, initial.body, initial.connection)
                } else {
                    let key = self.new_key();
                    (key, self.open_body(key, "", 0, None, window, cx), None)
                };
                let mut tab = new_tab(key, id, number, body, reopened.tab);
                tab.connection = connection.or(kept);
                tab.external = reopened.external;
                // 깨끗한 파일을 다시 읽어 글이 바뀌었으면(다른 프로그램이 고침) 보존한 글도 새로 쓴다.
                tab.dirty = saved.is_some_and(|saved| saved != reopened.text);
                tab.file_note = reopened.note;
                active_content = Some((reopened.text, reopened.cursor));
                tab
            } else {
                let LoadedTab { tab: saved, text } = loaded;
                let reread = saved.file.is_some();
                let table = saved.table.filter(|_| !reread);
                let file = TabFile {
                    modified: (reread || table.is_some()) && saved.modified,
                    path: saved.file,
                    table,
                    format: None,
                    stamp: FileStamp::from_saved(saved.file_time, saved.file_len),
                };
                let key = self.new_key();
                let body = TabBody::Waiting {
                    text,
                    cursor: saved.cursor,
                    reread,
                };
                let mut tab = new_tab(key, id, number, body, file);
                tab.connection = kept;
                tab
            };
            tabs.push(tab);
        }
        for tab in &mut tabs {
            if tab.file.path.is_some() {
                tab.number = None;
            }
        }
        // 형식 1이나 손으로 고친 목록에는 번호가 없는 파일 없는 탭이 있을 수 있다. 다른 탭이 쓰지 않는 번호를 준다.
        for index in 0..tabs.len() {
            let file = &tabs[index].file;
            if file.path.is_none() && file.table.is_none() && tabs[index].number.is_none() {
                let number = next_number(tabs.iter().filter_map(|tab| tab.number));
                tabs[index].number = Some(number);
                self.pending = Pending::Changes;
            }
        }
        if tabs.iter().any(|tab| tab.dirty) {
            self.pending = Pending::Changes;
        }
        self.tabs = tabs;
        self.active = active;
        self.settle(Persistence::Active, active_content, window, cx);
    }

    /// 되살리기를 마친다. 글이 있으면 고른 탭에 넣고 에디터를 풀어 포커스를 준다.
    fn settle(
        &mut self,
        persistence: Persistence,
        content: Option<(String, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.persistence = persistence;
        let editor = self.active_editor().clone();
        editor.update(cx, |editor, cx| {
            if let Some((text, cursor)) = content {
                editor.restore(&text, clamp_cursor(&text, cursor), window, cx);
            }
            editor.unlock(cx);
            editor.focus(window, cx);
        });
        cx.notify();
    }

    // ---- 보존

    /// 사용자가 `key` 탭의 글을 바꿨다. 파일에 연결되어 있거나 테이블 탭이면 바뀐 것으로 두고, 저장을 [`SAVE_DELAY`]
    /// 뒤로 다시 건다.
    fn edited(&mut self, key: TabKey, cx: &mut Context<Self>) {
        let Some(tab) = self.tab_mut(key) else {
            return;
        };
        tab.edits += 1;
        tab.dirty = true;
        let tracked = tab.file.path.is_some() || tab.file.table.is_some();
        if tracked && !tab.file.modified {
            tab.file.modified = true;
            // 탭 이름, 에디터 위 줄, 창 제목에 ●를 붙인다. 바뀔 때만 알려 키마다 다시 그리지 않는다.
            cx.notify();
        }
        self.changed(SaveWhen::Later, cx);
    }

    /// 작업 공간에 쓸 변경이 생겼다. `when`에 맞춰 저장을 건다.
    fn changed(&mut self, when: SaveWhen, cx: &mut Context<Self>) {
        self.pending = Pending::Changes;
        cx.notify();
        if self.persistence != Persistence::Active {
            return;
        }
        match when {
            SaveWhen::Now => self.save_now(cx).detach(),
            SaveWhen::Later => {
                let timer = cx.background_executor().timer(SAVE_DELAY);
                self.save_timer = Some(cx.spawn(async move |this, cx| {
                    timer.await;
                    this.update(cx, |workspace, cx| workspace.save_now(cx).detach())
                        .ok();
                }));
            }
        }
    }

    /// 작업 공간 저장이 실패했다. [`SAVE_RETRY`] 뒤에 다시 쓴다. 그사이 변경이 생기면 그 저장 시점으로 바뀐다.
    fn retry_later(&mut self, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(SAVE_RETRY);
        self.save_timer = Some(cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |workspace, cx| workspace.save_now(cx).detach())
                .ok();
        }));
    }

    /// 걸린 변경이 있으면 지금 작업 공간에 보낸다: 목록, 바뀐 탭의 내용, 지울 옛 내용. 보존하지 않는 실행에서는
    /// 아무것도 하지 않는다.
    fn save_now(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.save_timer = None;
        let (Persistence::Active, Pending::Changes, Some(dir), Some(io)) = (
            &self.persistence,
            self.pending,
            self.config_dir.clone(),
            self.io.clone(),
        ) else {
            return Task::ready(());
        };
        let workspace = SavedWorkspace {
            tabs: self.tabs.iter().map(|tab| tab.saved(cx)).collect(),
            active: Some(self.active_tab().id),
        };
        let texts: Vec<(TabId, SharedString)> = self
            .tabs
            .iter()
            .filter(|tab| tab.dirty)
            .map(|tab| (tab.id, tab.text(cx)))
            .collect();
        for tab in &mut self.tabs {
            tab.dirty = false;
        }
        let removed = std::mem::take(&mut self.removed);
        let (written, retry): (Vec<TabId>, Vec<TabId>) =
            (texts.iter().map(|(id, _)| *id).collect(), removed.clone());
        self.pending = Pending::Nothing;
        self.saving += 1;
        let job = io.run(move || {
            let texts: Vec<(TabId, &str)> = texts
                .iter()
                .map(|(id, text)| (*id, text.as_ref()))
                .collect();
            save_workspace(&dir, &workspace, &texts, &removed)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |workspace, cx| {
                workspace.saving -= 1;
                if let Some(Err(err)) = &result
                    && workspace.save_error.is_none()
                {
                    // 실패하면 잠시 뒤 다시 쓴다. 되풀이되는 실패는 처음만 남긴다.
                    diagnostics::record_save_failure(SavedFile::Workspace, err);
                }
                workspace.save_error = match result {
                    Some(Ok(())) => None,
                    Some(Err(err)) => Some(err.to_string()),
                    None => Some(WORKER_STOPPED.get().into()),
                };
                if workspace.save_error.is_some() {
                    // 잠시 뒤 다시 쓴다(다음 변경이나 닫기 때도 쓴다). 입력 없이 앱이 죽어도 글을 잃지 않게 한다.
                    workspace.pending = Pending::Changes;
                    workspace.retry_later(cx);
                    for tab in &mut workspace.tabs {
                        if written.contains(&tab.id) {
                            tab.dirty = true;
                        }
                    }
                    workspace.removed.extend(retry);
                }
                cx.notify();
            })
            .ok();
        })
    }
}

fn new_tab(key: TabKey, id: TabId, number: Option<u32>, body: TabBody, file: TabFile) -> SqlTab {
    SqlTab {
        key,
        id,
        number,
        body,
        file,
        edits: 0,
        replaced: 0,
        file_note: None,
        dirty: false,
        rereading: None,
        jobs: Vec::new(),
        connection: None,
        external: ExternalChange::None,
        last_write: Arc::default(),
        opened_from: None,
    }
}

/// 파일 스레드가 탭의 글을 쓴 결과.
enum Wrote {
    /// 썼다. 쓴 형식과 쓴 뒤의 값이다.
    Done(FileFormat, Option<FileStamp>),
    /// 다른 프로그램이 파일을 이 값으로 바꿔 쓰지 않았다.
    Refused(FileStamp),
}

/// `known` 뒤에 다른 프로그램이 `path`를 바꿨으면 지금 값. 이 탭이 마지막으로 쓴 값(`last_write`)이면 우리가 쓴
/// 것이다. 파일이 없거나 보지 못했으면 바뀌지 않은 것으로 본다(없으면 다시 만들고, 볼 수 없으면 쓰기가 이유를 알린다).
fn changed_since(
    path: &Path,
    known: FileStamp,
    last_write: Option<FileStamp>,
) -> Option<FileStamp> {
    let now = file_stamp(path).ok()?;
    let ours = known.unchanged(now) || last_write == Some(now);
    (!ours).then_some(now)
}

/// `active`에서 `step`만큼 간 자리. `count`를 넘으면 반대쪽으로 돈다.
fn wrap_index(active: usize, step: isize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let count = isize::try_from(count).unwrap_or(isize::MAX);
    let active = isize::try_from(active).unwrap_or(0);
    usize::try_from((active + step).rem_euclid(count)).unwrap_or(0)
}

/// `dadb-io`에서 도는 되살리기: 작업 공간을 잡고 읽고, 앞 실행이 남긴 임시 파일과 목록에 없는 내용 파일을
/// 치운다. 탭이 연결된 사용자 파일은 읽지 않는다(파일 스레드에서 따로 읽는다).
fn restore_job(dir: &Path) -> Restored {
    let lock = match lock_workspace(dir) {
        Ok(lock) => lock,
        Err(LockError::Held) => return Restored::Held,
        Err(err @ LockError::Io(_)) => return Restored::Failed(err.to_string()),
    };
    match load_workspace(dir) {
        Ok(None) => Restored::Empty(lock),
        Ok(Some(workspace)) => {
            // 못 치워도 되살린다.
            let keep: Vec<TabId> = workspace.tabs.iter().map(|loaded| loaded.tab.id).collect();
            let _ = clean_workspace_dir(dir, &keep);
            Restored::Loaded { lock, workspace }
        }
        Err(err) => Restored::Failed(err.to_string()),
    }
}

/// 되살린 탭에서 에디터에 넣을 글, 커서, 연결된 파일, 알릴 문구.
struct ReopenedTab {
    text: String,
    cursor: usize,
    tab: TabFile,
    external: ExternalChange,
    note: Option<FileNote>,
}

/// 보존한 탭과, 그 탭이 연결된 파일을 다시 읽은 결과(`read`)로 에디터에 넣을 것을 정한다.
///
/// - 깨끗한 파일을 읽었으면 파일의 글이다(다른 프로그램이 바꿨으면 그 글이다).
/// - 바뀐 파일을 읽었으면 보존한 글이고, 줄바꿈과 BOM만 파일에서 얻는다. 앱이 꺼진 사이 다른 프로그램이 파일을
///   바꿨으면 알린다(#118). 파일의 글이 보존한 글과 같으면 알리지 않는다(파일을 쓴 뒤 목록을 쓰기 전에 앱이 죽었다).
/// - 읽지 못했거나 늦었으면 보존한 글을 바뀐 것으로 넣고 이유를 알린다(저장하면 파일을 다시 쓴다).
/// - 파일에 연결되지 않은 탭이면 `read`를 보지 않고 보존한 글이다.
fn reopen_tab(loaded: LoadedTab, read: Result<SqlText, String>) -> ReopenedTab {
    let LoadedTab { tab, text } = loaded;
    let cursor = tab.cursor;
    let Some(path) = tab.file else {
        return ReopenedTab {
            text,
            cursor,
            tab: TabFile {
                modified: tab.table.is_some() && tab.modified,
                table: tab.table,
                ..TabFile::default()
            },
            external: ExternalChange::None,
            note: None,
        };
    };
    let known = FileStamp::from_saved(tab.file_time, tab.file_len);
    match read {
        Ok(sql) if !tab.modified => ReopenedTab {
            note: open_notice(&path, &sql).map(FileNote::plain),
            text: sql.text,
            cursor,
            tab: TabFile {
                path: Some(path),
                format: Some(sql.format),
                table: None,
                modified: false,
                stamp: sql.stamp,
            },
            external: ExternalChange::None,
        },
        Ok(sql) => {
            let changed = sql.stamp.filter(|now| {
                known.is_some_and(|known| !known.unchanged(*now)) && sql.text != text
            });
            let opened = open_notice(&path, &sql);
            let note = match (changed.map(|_| changed_outside(&path)), opened) {
                (Some(changed), Some(opened)) => {
                    Some(FileNote::problem(format!("{changed}. {opened}")))
                }
                (Some(changed), None) => Some(FileNote::problem(changed)),
                (None, opened) => opened.map(FileNote::plain),
            };
            ReopenedTab {
                text,
                cursor,
                note,
                tab: TabFile {
                    path: Some(path),
                    format: Some(sql.format),
                    table: None,
                    modified: true,
                    stamp: if changed.is_some() { known } else { sql.stamp },
                },
                external: changed.map_or(ExternalChange::None, ExternalChange::Waiting),
            }
        }
        Err(why) => ReopenedTab {
            text,
            cursor,
            note: Some(FileNote::problem(tr_format!(
                "파일을 다시 읽지 못해 보존한 내용을 열었습니다({}): {why}",
                "Opened the kept text because the file could not be read again ({}): {why}",
                file_name(&path)
            ))),
            tab: TabFile {
                path: Some(path),
                format: None,
                table: None,
                modified: true,
                stamp: known,
            },
            external: ExternalChange::None,
        },
    }
}

/// 창 제목: `{파일 이름}{ ●} - {app}`. 파일이 없으면 `app`만.
pub fn window_title(file: &TabFile, app: &str) -> String {
    match file.path {
        Some(_) => format!("{} - {app}", tab_label(file, None)),
        None => app.to_owned(),
    }
}

fn open_failed(path: &Path, why: &str) -> String {
    tr_format!(
        "열지 못했습니다({}): {why}",
        "Could not open the file ({}): {why}",
        file_name(path)
    )
}

fn save_failed(path: &Path, why: &str) -> String {
    tr_format!(
        "저장하지 못했습니다({}): {why}",
        "Could not save the file ({}): {why}",
        file_name(path)
    )
}

/// 탭을 닫아 지금 글이 사라질 때 먼저 물어야 하는지. 파일에 연결된 글은 바뀌었을 때, 연결되지 않은 글은 비어
/// 있지 않을 때 묻는다. 테이블 탭(#154)은 앱이 넣은 문장을 고쳤을 때만 묻는다. 고치지 않은 문장은 다시 열면 된다.
pub fn discard_needs_confirm(tab: &TabFile, text_is_empty: bool) -> bool {
    match (&tab.path, &tab.table) {
        (Some(_), _) => tab.modified,
        (None, Some(_)) => tab.modified && !text_is_empty,
        (None, None) => !text_is_empty,
    }
}

/// 창을 닫으면 지금 글이 작업 공간에 남는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnClose {
    Preserved,
    Lost,
}

/// 창을 닫을 때 먼저 물어야 하는지.
///
/// - 글이 작업 공간에 남으면 파일에 연결된 글이 바뀌었을 때만 묻는다. 연결되지 않은 글은 묻지 않고 보존한다.
/// - 남지 않으면(보존하지 않는 실행, 마지막 저장 실패) 탭 닫기와 같이 사라질 글이 있으면 묻는다.
pub fn close_needs_confirm(tab: &TabFile, text_is_empty: bool, on_close: OnClose) -> bool {
    match on_close {
        OnClose::Preserved => tab.path.is_some() && tab.modified,
        OnClose::Lost => discard_needs_confirm(tab, text_is_empty),
    }
}

/// 커서를 글 안의 글자 경계로 맞춘다. 손으로 고친 작업 공간 파일이 글 밖이나 글자 가운데를 가리킬 수 있다.
fn clamp_cursor(text: &str, cursor: usize) -> usize {
    (0..=cursor.min(text.len()))
        .rev()
        .find(|&at| text.is_char_boundary(at))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::mpsc::{Sender, channel};
    use std::time::{Duration, Instant};

    use dadb_config::{LoadedTab, SavedTab, SavedWorkspace, TabId, WORKSPACE_DIR};
    use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Task, TestAppContext};

    use super::{
        ExternalChange, OffReason, OnClose, Persistence, RESTORE_TIMEOUT, SAVE_DELAY, SAVE_RETRY,
        SaveOutcome, SqlWorkspace, TabFile, clamp_cursor, close_needs_confirm,
        discard_needs_confirm, reopen_tab, wrap_index,
    };
    use crate::io_worker::IoWorker;
    use crate::sql_editor::SqlEditor;
    use crate::sql_file::{FileFormat, FileStamp, SqlText};
    use crate::sql_tab::FileNote;
    use crate::test_window::open_window;

    fn untitled() -> TabFile {
        TabFile::default()
    }

    fn file(modified: bool) -> TabFile {
        TabFile {
            path: Some("a.sql".into()),
            modified,
            ..TabFile::default()
        }
    }

    #[test]
    fn untitled_empty_discards_without_asking() {
        assert!(!discard_needs_confirm(&untitled(), true));
    }

    #[test]
    fn untitled_text_asks_before_discard() {
        assert!(discard_needs_confirm(&untitled(), false));
    }

    /// 테이블 탭은 앱이 넣은 문장을 고쳤을 때만 묻는다(#154).
    #[test]
    fn table_tab_asks_only_after_editing() {
        let table = |modified| TabFile {
            table: Some("orders".into()),
            modified,
            ..TabFile::default()
        };

        assert!(!discard_needs_confirm(&table(false), false));
        assert!(discard_needs_confirm(&table(true), false));
        assert!(!discard_needs_confirm(&table(true), true));
        assert!(!close_needs_confirm(
            &table(true),
            false,
            OnClose::Preserved
        ));
        assert!(close_needs_confirm(&table(true), false, OnClose::Lost));
        assert!(!close_needs_confirm(&table(false), false, OnClose::Lost));
    }

    #[test]
    fn clean_file_discards_without_asking() {
        assert!(!discard_needs_confirm(&file(false), false));
    }

    #[test]
    fn modified_file_asks_before_discard() {
        assert!(discard_needs_confirm(&file(true), false));
        assert!(discard_needs_confirm(&file(true), true));
    }

    #[test]
    fn close_asks_only_for_modified_file() {
        assert!(close_needs_confirm(&file(true), false, OnClose::Preserved));
        assert!(!close_needs_confirm(
            &file(false),
            false,
            OnClose::Preserved
        ));
        // 파일에 연결되지 않은 글은 비어 있지 않아도 묻지 않고 보존한다.
        assert!(!close_needs_confirm(&untitled(), false, OnClose::Preserved));
    }

    #[test]
    fn close_asks_for_untitled_text_when_not_preserved() {
        // 보존하지 않는 실행에서는 탭 닫기와 같다: 사라질 글이 있으면 묻는다.
        assert!(close_needs_confirm(&untitled(), false, OnClose::Lost));
        assert!(!close_needs_confirm(&untitled(), true, OnClose::Lost));
        assert!(close_needs_confirm(&file(true), false, OnClose::Lost));
        assert!(!close_needs_confirm(&file(false), false, OnClose::Lost));
    }

    #[test]
    fn wrap_index_goes_around() {
        assert_eq!(wrap_index(0, 1, 3), 1);
        assert_eq!(wrap_index(2, 1, 3), 0);
        assert_eq!(wrap_index(0, -1, 3), 2);
        assert_eq!(wrap_index(0, 1, 1), 0);
        assert_eq!(wrap_index(0, 1, 0), 0);
    }

    fn saved(id: u32, file: Option<&Path>, cursor: usize, number: Option<u32>) -> SavedTab {
        SavedTab {
            id: TabId(id),
            file: file.map(Path::to_owned),
            modified: false,
            cursor,
            number,
            file_time: None,
            file_len: None,
            connection: None,
            database: None,
            table: None,
        }
    }

    /// 작업 공간에 탭들을 써 둔다.
    fn write_tabs(dir: &Path, tabs: &[(SavedTab, &str)], active: Option<u32>) {
        let workspace = SavedWorkspace {
            tabs: tabs.iter().map(|(tab, _)| tab.clone()).collect(),
            active: active.map(TabId),
        };
        let texts: Vec<(TabId, &str)> = tabs.iter().map(|(tab, text)| (tab.id, *text)).collect();
        dadb_config::save_workspace(dir, &workspace, &texts, &[]).unwrap();
    }

    /// 작업 공간에 탭 하나를 써 둔다.
    fn write_tab(dir: &Path, file: Option<&Path>, text: &str) {
        write_tabs(dir, &[(saved(1, file, 0, None), text)], None);
    }

    /// 창을 열고 `dir`의 작업 공간 되살리기를 시작한다. 창의 뿌리 뷰는 쓰지 않는 에디터다.
    fn open_workspace(
        cx: &mut TestAppContext,
        dir: &Path,
        io: &Arc<IoWorker>,
        files: &Arc<IoWorker>,
    ) -> (AnyWindowHandle, Entity<SqlWorkspace>) {
        let (handle, _) = open_window(cx, |window, cx| cx.new(|cx| SqlEditor::new(window, cx)));
        let (config_dir, io, files) = (dir.to_owned(), Arc::clone(io), Arc::clone(files));
        let workspace = cx
            .update_window(handle, |_, window, cx| {
                cx.new(|cx| SqlWorkspace::new(Some(config_dir), Some(io), Some(files), window, cx))
            })
            .unwrap();
        (handle, workspace)
    }

    /// 되살리기가 끝날 때까지 기다린다.
    fn settle(cx: &mut TestAppContext, workspace: &Entity<SqlWorkspace>) {
        let start = Instant::now();
        while !cx.update(|cx| workspace.read(cx).is_settled()) {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }
    }

    fn editor(cx: &mut TestAppContext, workspace: &Entity<SqlWorkspace>) -> Entity<SqlEditor> {
        cx.update(|cx| workspace.read(cx).active_editor().clone())
    }

    fn text(cx: &mut TestAppContext, workspace: &Entity<SqlWorkspace>) -> String {
        let editor = editor(cx, workspace);
        cx.update(|cx| editor.read(cx).text(cx).to_string())
    }

    fn labels(cx: &mut TestAppContext, workspace: &Entity<SqlWorkspace>) -> Vec<String> {
        cx.update(|cx| {
            workspace
                .read(cx)
                .tab_views()
                .into_iter()
                .map(|tab| tab.label)
                .collect()
        })
    }

    fn type_text(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        workspace: &Entity<SqlWorkspace>,
        text: &str,
    ) {
        let editor = editor(cx, workspace);
        cx.update_window(handle, |_, window, cx| {
            editor.update(cx, |editor, cx| editor.type_text(text, window, cx));
        })
        .unwrap();
    }

    /// 걸린 저장을 보내고 끝날 때까지 기다린다.
    fn flush(cx: &mut TestAppContext, workspace: &Entity<SqlWorkspace>) {
        let mut flush = std::pin::pin!(cx.update(|cx| workspace.update(cx, SqlWorkspace::flush)));
        let mut poll = std::task::Context::from_waker(std::task::Waker::noop());
        let start = Instant::now();
        while flush.as_mut().poll(&mut poll).is_pending() {
            assert!(start.elapsed() < Duration::from_secs(2));
            std::thread::sleep(Duration::from_millis(5));
        }
        cx.run_until_parked();
    }

    /// 작업 스레드를 `release`를 보낼 때까지 붙잡는다.
    fn hold(worker: &IoWorker) -> Sender<()> {
        let (release, held) = channel::<()>();
        drop(worker.run(move || {
            held.recv().ok();
        }));
        release
    }

    fn prepare(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
    }

    fn workers() -> (Arc<IoWorker>, Arc<IoWorker>) {
        (IoWorker::start().unwrap(), IoWorker::start().unwrap())
    }

    /// 앱 종료 훅(`on_app_quit`)은 메인 스레드 작업을 돌리지 않고 돌려준 future만 poll한다. 그래서 `flush`는
    /// GPUI 실행기를 돌리지 않아도 끝나야 한다.
    #[gpui_kit::test]
    fn flush_finishes_without_running_gpui_tasks(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let (io, files) = workers();
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);
        type_text(cx, handle, &workspace, "SELECT 'quit';");

        let mut flush = std::pin::pin!(cx.update(|cx| workspace.update(cx, SqlWorkspace::flush)));
        let mut poll = std::task::Context::from_waker(std::task::Waker::noop());
        let start = Instant::now();
        while flush.as_mut().poll(&mut poll).is_pending() {
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "flush가 GPUI 실행기 없이 끝나지 않는다"
            );
            std::thread::sleep(Duration::from_millis(5));
        }

        let loaded = dadb_config::load_workspace(dir.path()).unwrap().unwrap();
        assert_eq!(loaded.tabs[0].text, "SELECT 'quit';");
    }

    /// 연결된 파일이 네트워크 드라이브처럼 닿지 않아도 보존한 글로 열고 보존을 켠다.
    #[gpui_kit::test]
    fn restore_with_slow_file_opens_saved_text(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.sql");
        std::fs::write(&file, "SELECT 'disk';\n").unwrap();
        write_tab(dir.path(), Some(&file), "SELECT 'kept';");
        let (io, files) = workers();
        let release = hold(&files);
        let (_handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        // 작업 공간은 막히지 않은 스레드에서 읽힌다. 그 일이 끝날 시간을 준다.
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(20));
            cx.run_until_parked();
        }

        cx.executor().advance_clock(RESTORE_TIMEOUT);
        cx.run_until_parked();

        let (persistence, tab, error) = cx.update(|cx| {
            let workspace = workspace.read(cx);
            (
                workspace.persistence().clone(),
                workspace.active_file().clone(),
                workspace.active_file_text().map(str::to_owned),
            )
        });
        assert_eq!(persistence, Persistence::Active);
        assert_eq!(text(cx, &workspace), "SELECT 'kept';");
        assert_eq!(tab.path.as_deref(), Some(file.as_path()));
        assert!(tab.modified);
        let error = error.unwrap_or_default();
        assert!(error.contains("a.sql"), "{error}");
        release.send(()).unwrap();
    }

    /// 다시 읽지 못한 탭(형식을 모름)은 저장할 때 그 파일에서 인코딩을 얻는다. CP949 파일이 UTF-8로 바뀌지
    /// 않는다(#81 최종 검토).
    #[gpui_kit::test]
    fn unread_cp949_file_saves_in_cp949(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.sql");
        let (bytes, _, _) = encoding_rs::EUC_KR.encode("SELECT '디스크';\n");
        std::fs::write(&file, &bytes).unwrap();
        write_tab(dir.path(), Some(&file), "SELECT '보존';");
        let (io, files) = workers();
        let release = hold(&files);
        let (_handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(20));
            cx.run_until_parked();
        }
        cx.executor().advance_clock(RESTORE_TIMEOUT);
        cx.run_until_parked();
        assert_eq!(text(cx, &workspace), "SELECT '보존';");
        release.send(()).unwrap();

        let key = cx.update(|cx| workspace.read(cx).active_key());
        let written = cx.update(|cx| workspace.update(cx, |workspace, cx| workspace.save(key, cx)));
        let start = Instant::now();
        while !written.is_ready() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }

        let (expected, _, _) = encoding_rs::EUC_KR.encode("SELECT '보존';");
        assert_eq!(std::fs::read(&file).unwrap(), expected.as_ref());
    }

    #[test]
    fn unreadable_file_reopens_saved_text_with_reason() {
        let loaded = LoadedTab {
            tab: SavedTab {
                file_time: Some(1_000),
                file_len: Some(7),
                ..saved(1, Some(Path::new("gone.sql")), 3, None)
            },
            text: "SELECT 'kept';".into(),
        };

        let reopened = reopen_tab(loaded, Err("파일이 없습니다".into()));

        // 앞 실행이 기억한 값을 지켜, 파일이 돌아왔을 때 바뀌었는지 안다(#118).
        assert_eq!(
            reopened.tab.stamp,
            FileStamp::from_saved(Some(1_000), Some(7))
        );

        assert_eq!(reopened.text, "SELECT 'kept';");
        assert_eq!(reopened.cursor, 3);
        assert!(reopened.tab.modified);
        let warning = reopened.note.map_or_default(|note| note.text);
        assert!(
            warning.contains("gone.sql") && warning.contains("파일이 없습니다"),
            "{warning}"
        );
    }

    #[test]
    fn cursor_is_clamped_to_char_boundary() {
        // "가"는 3바이트다. 4는 "나"의 가운데다.
        assert_eq!(clamp_cursor("가나", 4), 3);
        assert_eq!(clamp_cursor("ab", 99), 2);
        assert_eq!(clamp_cursor("ab", 1), 1);
    }

    #[gpui_kit::test]
    fn slow_restore_gives_up_and_keeps_files(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let kept = "SELECT 'keep';";
        write_tab(dir.path(), None, kept);
        let (io, files) = workers();
        // 작업 스레드를 붙잡아 되살리기가 한도 안에 끝나지 못하게 한다.
        let release = hold(&io);
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);

        cx.executor().advance_clock(RESTORE_TIMEOUT);
        cx.run_until_parked();

        assert!(matches!(
            cx.update(|cx| workspace.read(cx).persistence().clone()),
            Persistence::Off(OffReason::TimedOut)
        ));
        let editor = editor(cx, &workspace);
        assert!(!cx.update(|cx| editor.read(cx).is_locked()));
        type_text(cx, handle, &workspace, "SELECT 'new';");
        cx.executor().advance_clock(SAVE_DELAY);
        cx.run_until_parked();
        release.send(()).unwrap();
        // 늦게 끝난 되살리기 결과가 들어와도 버려야 한다. 다른 스레드의 일이 끝날 시간을 준다.
        for _ in 0..5 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }

        let loaded = dadb_config::load_workspace(dir.path()).unwrap().unwrap();
        assert_eq!(loaded.tabs[0].text, kept);
    }

    /// 되살리면 고른 탭만 에디터가 있고 나머지는 글만 든다. 처음 고를 때 에디터가 생기고 글·커서가 같다.
    #[gpui_kit::test]
    fn restore_opens_only_the_active_tab(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("b.sql");
        std::fs::write(&file, "SELECT 'disk';\r\n").unwrap();
        write_tabs(
            dir.path(),
            &[
                (saved(4, None, 3, Some(2)), "SELECT 'one';"),
                (saved(7, Some(&file), 0, None), "SELECT 'old';"),
                (saved(9, None, 0, Some(1)), "SELECT 'three';"),
            ],
            Some(7),
        );
        let (io, files) = workers();
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);

        assert_eq!(labels(cx, &workspace), ["새 SQL 2", "b.sql", "새 SQL 1"]);
        // 깨끗한 파일 탭은 파일을 다시 읽은 글이다.
        assert_eq!(text(cx, &workspace), "SELECT 'disk';\n");
        let opened: Vec<bool> = cx.update(|cx| {
            let workspace = workspace.read(cx);
            workspace
                .tab_views()
                .iter()
                .map(|tab| workspace.editor_of(tab.key).is_some())
                .collect()
        });
        assert_eq!(opened, [false, true, false]);

        let first = cx.update(|cx| workspace.read(cx).tab_views()[0].key);
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| workspace.activate(first, window, cx));
        })
        .unwrap();

        assert_eq!(text(cx, &workspace), "SELECT 'one';");
        let editor = editor(cx, &workspace);
        assert_eq!(cx.update(|cx| editor.read(cx).cursor_offset(cx)), 3);
    }

    /// 형식 1 작업 공간(번호 없음)을 읽으면 파일 없는 탭에 번호를 주고 형식 2로 다시 쓴다.
    #[gpui_kit::test]
    fn version_1_workspace_gets_numbers_and_is_rewritten(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let editor_dir = dir.path().join(WORKSPACE_DIR);
        std::fs::create_dir_all(&editor_dir).unwrap();
        std::fs::write(
            editor_dir.join("workspace.toml"),
            "version = 1\n[[tabs]]\nid = 1\nmodified = false\ncursor = 0\n",
        )
        .unwrap();
        std::fs::write(editor_dir.join("tab-1.sql"), "SELECT 'v1';").unwrap();
        let (io, files) = workers();
        let (_handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);

        assert_eq!(labels(cx, &workspace), ["새 SQL 1"]);
        assert_eq!(text(cx, &workspace), "SELECT 'v1';");
        flush(cx, &workspace);
        let list = std::fs::read_to_string(editor_dir.join("workspace.toml")).unwrap();
        assert!(
            list.contains("version = 6") && list.contains("number = 1"),
            "{list}"
        );
    }

    /// 새 탭은 새 내용 번호와 비어 있는 가장 작은 이름 번호를 받는다. 닫으면 목록에서 빠지고 내용 파일이 지워진다.
    /// 마지막 탭을 닫으면 빈 탭이 남는다.
    #[gpui_kit::test]
    fn new_and_close_tabs_update_the_workspace(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let (io, files) = workers();
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);
        type_text(cx, handle, &workspace, "SELECT 1;");
        let second = cx
            .update_window(handle, |_, window, cx| {
                workspace.update(cx, |workspace, cx| workspace.new_tab(window, cx))
            })
            .unwrap();
        type_text(cx, handle, &workspace, "SELECT 2;");
        flush(cx, &workspace);
        assert_eq!(labels(cx, &workspace), ["새 SQL 1", "새 SQL 2"]);
        let names = |dir: &Path| {
            let mut names: Vec<String> = std::fs::read_dir(dir.join(WORKSPACE_DIR))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with("tab-"))
                .collect();
            names.sort();
            names
        };
        assert_eq!(names(dir.path()), ["tab-1.sql", "tab-2.sql"]);

        let first = cx.update(|cx| workspace.read(cx).tab_views()[0].key);
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| workspace.close_tab(first, window, cx));
        })
        .unwrap();
        flush(cx, &workspace);
        assert_eq!(labels(cx, &workspace), ["새 SQL 2"]);
        assert_eq!(text(cx, &workspace), "SELECT 2;");
        assert_eq!(names(dir.path()), ["tab-2.sql"]);
        // 빈 자리 1을 다시 쓴다. 내용 번호는 늘기만 한다.
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| workspace.new_tab(window, cx));
        })
        .unwrap();
        assert_eq!(labels(cx, &workspace), ["새 SQL 2", "새 SQL 1"]);

        for key in [
            second,
            cx.update(|cx| workspace.read(cx).tab_views()[1].key),
        ] {
            cx.update_window(handle, |_, window, cx| {
                workspace.update(cx, |workspace, cx| workspace.close_tab(key, window, cx));
            })
            .unwrap();
        }
        flush(cx, &workspace);
        assert_eq!(labels(cx, &workspace), ["새 SQL 1"]);
        assert_eq!(text(cx, &workspace), "");
        let loaded = dadb_config::load_workspace(dir.path()).unwrap().unwrap();
        assert_eq!(loaded.tabs.len(), 1);
        assert!(loaded.tabs[0].tab.id.0 > 3, "{:?}", loaded.tabs[0].tab.id);
    }

    /// 입력이 멈추면 바뀐 탭의 내용과 목록만 쓴다.
    #[gpui_kit::test]
    fn save_writes_only_changed_tabs(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        write_tabs(
            dir.path(),
            &[
                (saved(1, None, 0, Some(1)), "SELECT 'a';"),
                (saved(2, None, 0, Some(2)), "SELECT 'b';"),
            ],
            Some(2),
        );
        let (io, files) = workers();
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);
        // 고르지 않은 탭의 내용 파일을 바꿔 두면, 다시 쓰지 않는 한 그대로 남는다.
        let other = dir.path().join(WORKSPACE_DIR).join("tab-1.sql");
        std::fs::write(&other, "SELECT 'outside';").unwrap();

        type_text(cx, handle, &workspace, " -- b");
        cx.executor().advance_clock(SAVE_DELAY);
        flush(cx, &workspace);

        let loaded = dadb_config::load_workspace(dir.path()).unwrap().unwrap();
        assert_eq!(loaded.tabs[1].text, " -- bSELECT 'b';");
        assert_eq!(
            std::fs::read_to_string(&other).unwrap(),
            "SELECT 'outside';"
        );
    }

    /// 탭을 옮기면 목록 순서가 바뀌고 고른 탭은 그대로다. 옆 탭 고르기는 끝에서 돈다.
    #[gpui_kit::test]
    fn move_and_step_tabs(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let (io, files) = workers();
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);
        for _ in 0..2 {
            cx.update_window(handle, |_, window, cx| {
                workspace.update(cx, |workspace, cx| workspace.new_tab(window, cx));
            })
            .unwrap();
        }
        assert_eq!(labels(cx, &workspace), ["새 SQL 1", "새 SQL 2", "새 SQL 3"]);

        cx.update(|cx| workspace.update(cx, |workspace, cx| workspace.move_active(-2, cx)));
        assert_eq!(labels(cx, &workspace), ["새 SQL 3", "새 SQL 1", "새 SQL 2"]);
        assert_eq!(
            cx.update(|cx| workspace.read(cx).active_label()),
            "새 SQL 3"
        );
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| workspace.activate_next(-1, window, cx));
        })
        .unwrap();
        assert_eq!(
            cx.update(|cx| workspace.read(cx).active_label()),
            "새 SQL 2"
        );
        flush(cx, &workspace);
        let loaded = dadb_config::load_workspace(dir.path()).unwrap().unwrap();
        let order: Vec<Option<u32>> = loaded.tabs.iter().map(|tab| tab.tab.number).collect();
        assert_eq!(order, [Some(3), Some(1), Some(2)]);
        assert_eq!(loaded.active, Some(loaded.tabs[2].tab.id));
        assert_eq!(cx.update(|cx| workspace.read(cx).tab_count()), 3);
    }

    /// 되살릴 때는 고른 탭의 파일만 읽는다. 고르지 않은 파일 탭은 처음 고를 때 읽고, 파일 글이 보존한 글과 다르면
    /// (다른 프로그램이 고침) 보존한 글도 새로 쓴다.
    #[gpui_kit::test]
    fn background_file_tab_is_read_when_first_opened(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("b.sql");
        std::fs::write(&file, b"SELECT 'disk';\r\n").unwrap();
        write_tabs(
            dir.path(),
            &[
                (saved(1, None, 0, Some(1)), "SELECT 'one';"),
                (saved(2, Some(&file), 0, None), "SELECT 'old';"),
            ],
            Some(1),
        );
        let (io, files) = workers();
        // 파일 스레드를 붙잡아도 되살리기는 한도 전에 끝난다(고른 탭에 파일이 없다).
        let release = hold(&files);
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);
        assert_eq!(text(cx, &workspace), "SELECT 'one';");
        release.send(()).unwrap();

        let second = cx.update(|cx| workspace.read(cx).tab_views()[1].key);
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| workspace.activate(second, window, cx));
        })
        .unwrap();
        let start = Instant::now();
        while text(cx, &workspace) != "SELECT 'disk';\n" {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }

        let editor = editor(cx, &workspace);
        assert!(!cx.update(|cx| editor.read(cx).is_locked()));
        assert_eq!(labels(cx, &workspace), ["새 SQL 1", "b.sql"]);
        flush(cx, &workspace);
        let loaded = dadb_config::load_workspace(dir.path()).unwrap().unwrap();
        assert_eq!(loaded.tabs[1].text, "SELECT 'disk';\n");
    }

    /// 되살리는 동안에는 탭을 닫지 못한다. 닫으면 되살린 목록이 가리키는 내용 파일을 지울 수 있다(최종 검토 C1).
    #[gpui_kit::test]
    fn tabs_cannot_change_while_restoring(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        write_tab(dir.path(), None, "SELECT 'keep';");
        let (io, files) = workers();
        let release = hold(&io);
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        let first = cx.update(|cx| workspace.read(cx).active_key());

        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.close_tab(first, window, cx);
                workspace.new_tab(window, cx);
            });
        })
        .unwrap();
        assert_eq!(cx.update(|cx| workspace.read(cx).tab_count()), 1);
        release.send(()).unwrap();
        settle(cx, &workspace);
        flush(cx, &workspace);

        assert_eq!(text(cx, &workspace), "SELECT 'keep';");
        let loaded = dadb_config::load_workspace(dir.path()).unwrap().unwrap();
        assert_eq!(loaded.tabs[0].text, "SELECT 'keep';");
    }

    /// 고르지 않은(다시 읽지 않은) 바뀐 파일 탭을 저장하면 파일의 줄바꿈과 BOM을 지킨다(창 닫기의 [저장]).
    #[gpui_kit::test]
    fn saving_unopened_file_tab_keeps_file_format(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("b.sql");
        std::fs::write(&file, b"\xEF\xBB\xBFSELECT 1;\nSELECT 2;\n").unwrap();
        write_tabs(
            dir.path(),
            &[
                (saved(1, None, 0, Some(1)), ""),
                (
                    SavedTab {
                        modified: true,
                        ..saved(2, Some(&file), 0, None)
                    },
                    "SELECT 'kept';\nSELECT 3;",
                ),
            ],
            Some(1),
        );
        let (io, files) = workers();
        let (_handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);
        let second = cx.update(|cx| workspace.read(cx).tab_views()[1].key);
        assert_eq!(
            cx.update(|cx| workspace.read(cx).asks_before_close(cx)),
            [second]
        );

        let saved_task =
            cx.update(|cx| workspace.update(cx, |workspace, cx| workspace.save(second, cx)));
        let start = Instant::now();
        while !saved_task.is_ready() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }

        assert_eq!(
            std::fs::read(&file).unwrap(),
            b"\xEF\xBB\xBFSELECT 'kept';\nSELECT 3;"
        );
        assert_eq!(labels(cx, &workspace), ["새 SQL 1", "b.sql"]);
    }

    /// 작업 공간 저장이 실패하면 알림을 보이고, 잠시 뒤 다시 써서 바뀐 글과 지울 파일을 마저 처리한다(I2, M4).
    #[gpui_kit::test]
    fn failed_workspace_save_is_retried(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let (io, files) = workers();
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);
        // 목록 파일 자리에 폴더를 두어 쓰기가 실패하게 한다.
        let list = dir.path().join(WORKSPACE_DIR).join("workspace.toml");
        std::fs::create_dir_all(&list).unwrap();
        type_text(cx, handle, &workspace, "SELECT 1;");
        cx.executor().advance_clock(SAVE_DELAY);
        let start = Instant::now();
        while cx.update(|cx| workspace.read(cx).notice()).is_none() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }
        let notice = cx
            .update(|cx| workspace.read(cx).notice())
            .unwrap_or_default();
        assert!(notice.starts_with("SQL을 보존하지 못했습니다"), "{notice}");

        std::fs::remove_dir(&list).unwrap();
        cx.executor().advance_clock(SAVE_RETRY);
        let start = Instant::now();
        while cx.update(|cx| workspace.read(cx).notice()).is_some() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }

        let loaded = dadb_config::load_workspace(dir.path()).unwrap().unwrap();
        assert_eq!(loaded.tabs[0].text, "SELECT 1;");
    }

    /// 바뀐 파일 탭을 되살리면 보존한 글이고, 줄바꿈과 BOM은 다시 읽은 파일에서 얻는다(50-14).
    #[test]
    fn modified_file_tab_keeps_saved_text_with_file_format() {
        let loaded = LoadedTab {
            tab: SavedTab {
                modified: true,
                cursor: 2,
                ..saved(1, Some(Path::new("a.sql")), 0, None)
            },
            text: "SELECT 'kept';".into(),
        };
        let format = FileFormat {
            line_ending: crate::sql_file::LineEnding::Crlf,
            bom: true,
            encoding: crate::sql_file::Encoding::Utf8,
        };
        let read = Ok(SqlText {
            text: "SELECT 'disk';".into(),
            format,
            stamp: None,
            mixed: false,
        });

        let reopened = reopen_tab(loaded, read);

        assert_eq!(reopened.text, "SELECT 'kept';");
        assert_eq!(reopened.cursor, 2);
        assert!(reopened.tab.modified);
        assert_eq!(reopened.tab.format, Some(format));
        assert_eq!(reopened.note, None);
    }

    /// 앱이 꺼진 사이 다른 프로그램이 고친 탭의 파일을 바꿨으면 알리고, 앞 실행이 기억한 값을 지킨다(#118).
    #[test]
    fn file_changed_while_closed_is_reported() {
        let (known, now) = (stamp(1, 9), stamp(2, 14));

        let reopened = reopen_tab(
            modified_tab(known, "SELECT 'kept';"),
            Ok(on_disk(now, "SELECT 'disk';")),
        );

        assert_eq!(reopened.text, "SELECT 'kept';");
        assert_eq!(reopened.external, ExternalChange::Waiting(now));
        assert_eq!(reopened.tab.stamp, Some(known));
        assert_eq!(
            reopened.note,
            Some(FileNote::problem(
                "다른 프로그램이 파일을 바꿨습니다(a.sql)".to_owned()
            ))
        );
    }

    /// 파일이 그대로이거나, 값은 달라도 글이 보존한 글과 같으면(파일을 쓴 뒤 앱이 죽음) 알리지 않는다.
    #[test]
    fn same_file_or_same_text_is_not_reported() {
        let (known, now) = (stamp(1, 14), stamp(2, 14));
        for (seen, text) in [(known, "SELECT 'disk';"), (now, "SELECT 'kept';")] {
            let reopened = reopen_tab(
                modified_tab(known, "SELECT 'kept';"),
                Ok(on_disk(seen, text)),
            );

            assert_eq!(reopened.external, ExternalChange::None);
            assert_eq!(reopened.tab.stamp, Some(seen));
            assert_eq!(reopened.note, None);
        }
    }

    fn stamp(seconds: u64, len: u64) -> FileStamp {
        FileStamp {
            modified: Some(std::time::UNIX_EPOCH + Duration::from_secs(seconds)),
            len,
        }
    }

    /// 앞 실행이 `known`까지 보고 남긴, 고친 `a.sql` 탭.
    fn modified_tab(known: FileStamp, text: &str) -> LoadedTab {
        let (file_time, len) = known.to_saved();
        LoadedTab {
            tab: SavedTab {
                modified: true,
                file_time,
                file_len: Some(len),
                ..saved(1, Some(Path::new("a.sql")), 0, None)
            },
            text: text.into(),
        }
    }

    fn on_disk(stamp: FileStamp, text: &str) -> SqlText {
        SqlText {
            text: text.into(),
            format: FileFormat::default(),
            stamp: Some(stamp),
            mixed: false,
        }
    }

    /// `task`가 끝날 때까지 기다린 결과.
    fn finish(cx: &mut TestAppContext, task: Task<SaveOutcome>) -> SaveOutcome {
        let start = Instant::now();
        while !task.is_ready() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }
        cx.foreground_executor().block_test(task)
    }

    /// 되살린 뒤 고르지 않은 탭(파일을 다시 읽지 않음)을 저장해도 앱이 꺼진 사이 바뀐 파일을 덮지 않는다(창 닫기의
    /// [저장], #118).
    #[gpui_kit::test]
    fn saving_unopened_tab_keeps_file_changed_while_closed(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("b.sql");
        std::fs::write(&file, "SELECT 1;").unwrap();
        let (file_time, len) = crate::sql_file::file_stamp(&file).unwrap().to_saved();
        std::fs::write(&file, "SELECT 'other';").unwrap();
        write_tabs(
            dir.path(),
            &[
                (saved(1, None, 0, Some(1)), ""),
                (
                    SavedTab {
                        modified: true,
                        file_time,
                        file_len: Some(len),
                        ..saved(2, Some(&file), 0, None)
                    },
                    "SELECT 'kept';",
                ),
            ],
            Some(1),
        );
        let (io, files) = workers();
        let (_handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);
        let second = cx.update(|cx| workspace.read(cx).tab_views()[1].key);

        let task = cx.update(|cx| workspace.update(cx, |workspace, cx| workspace.save(second, cx)));
        let outcome = finish(cx, task);

        let now = crate::sql_file::file_stamp(&file).unwrap();
        assert_eq!(outcome, SaveOutcome::ChangedOnDisk(now));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "SELECT 'other';");
        assert_eq!(labels(cx, &workspace), ["새 SQL 1", "b.sql ●"]);
    }

    /// 고친 채로 앱이 끝난 뒤(정전, 로그오프) 파일이 바뀌었으면, 다시 열 때 알리고 저장할 때 묻는다(#118).
    #[gpui_kit::test]
    fn change_after_crash_is_reported_and_asked(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.sql");
        std::fs::write(&file, "SELECT 1;").unwrap();
        write_tab(dir.path(), Some(&file), "SELECT 1;");
        let (io, files) = workers();
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);
        type_text(cx, handle, &workspace, "-- mine\n");
        flush(cx, &workspace);
        // 앞 실행이 끝나며 작업 공간 잠금을 놓는다.
        drop(workspace);
        cx.update(|_| {});
        std::fs::write(&file, "SELECT 'other';").unwrap();

        let (_handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);

        assert!(text(cx, &workspace).contains("-- mine"));
        let seen = crate::sql_file::file_stamp(&file).unwrap();
        cx.update(|cx| {
            let workspace = workspace.read(cx);
            assert_eq!(workspace.active_external(), ExternalChange::Waiting(seen));
            assert_eq!(
                workspace.active_file_text(),
                Some("다른 프로그램이 파일을 바꿨습니다(a.sql)")
            );
        });
        let key = cx.update(|cx| workspace.read(cx).active_key());
        let task = cx.update(|cx| workspace.update(cx, |workspace, cx| workspace.save(key, cx)));
        assert_eq!(finish(cx, task), SaveOutcome::ChangedOnDisk(seen));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "SELECT 'other';");
    }

    /// 저장을 잇달아 해도 앞 저장이 쓴 파일을 다른 프로그램의 변경으로 보지 않는다(#118).
    #[gpui_kit::test]
    fn queued_saves_do_not_see_each_other_as_foreign(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.sql");
        std::fs::write(&file, "SELECT 1;").unwrap();
        write_tab(dir.path(), Some(&file), "SELECT 1;");
        let (io, files) = workers();
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);
        let key = cx.update(|cx| workspace.read(cx).active_key());
        let release = hold(&files);
        type_text(cx, handle, &workspace, "-- first\n");
        let first = cx.update(|cx| workspace.update(cx, |workspace, cx| workspace.save(key, cx)));
        type_text(cx, handle, &workspace, "-- second\n");
        let second = cx.update(|cx| workspace.update(cx, |workspace, cx| workspace.save(key, cx)));
        release.send(()).unwrap();

        assert_eq!(finish(cx, first), SaveOutcome::Saved);
        assert_eq!(finish(cx, second), SaveOutcome::Saved);
        let written = std::fs::read_to_string(&file).unwrap();
        assert!(written.contains("-- second"), "{written}");
    }

    /// 파일을 볼 수 없으면 묻지 않고 쓰기를 시도해 그 이유를 알린다(#118).
    #[gpui_kit::test]
    fn unseen_file_reports_the_write_error(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("share");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("a.sql");
        std::fs::write(&file, "SELECT 1;").unwrap();
        write_tab(dir.path(), Some(&file), "SELECT 1;");
        let (io, files) = workers();
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);
        type_text(cx, handle, &workspace, "-- more\n");
        std::fs::remove_dir_all(&folder).unwrap();

        let key = cx.update(|cx| workspace.read(cx).active_key());
        let task = cx.update(|cx| workspace.update(cx, |workspace, cx| workspace.save(key, cx)));

        assert_eq!(finish(cx, task), SaveOutcome::NotSaved);
        let error = cx
            .update(|cx| workspace.read(cx).active_file_text().map(str::to_owned))
            .unwrap_or_default();
        assert!(error.starts_with("저장하지 못했습니다(a.sql): "), "{error}");
        // 로그에는 파일의 이름과 경로 없이 OS의 에러만 남는다(#115). 번호는 OS마다 다르다.
        let events: Vec<String> = crate::diagnostics::capture::take()
            .iter()
            .map(ToString::to_string)
            .collect();
        let [event] = events.as_slice() else {
            panic!("사건 하나여야 한다: {events:?}");
        };
        assert!(
            event.starts_with("save failed file=sql-file error=write io=NotFound os="),
            "{event}"
        );
    }

    /// 줄바꿈이 섞인 파일을 열면 그 탭 위 줄에 저장하면 맞춘다는 알림이 있다(50-9).
    #[gpui_kit::test]
    fn mixed_line_endings_file_opens_with_notice(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mixed.sql");
        std::fs::write(&file, b"SELECT 1;\r\nSELECT 2;\n").unwrap();
        let (io, files) = workers();
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);

        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| workspace.open(file.clone(), window, cx));
        })
        .unwrap();
        let start = Instant::now();
        while cx.update(|cx| workspace.read(cx).active_file().path.is_none()) {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }

        let notice = cx.update(|cx| workspace.read(cx).active_file_note().cloned());
        assert_eq!(
            notice,
            Some(FileNote::plain(
                "줄바꿈이 섞여 있습니다(mixed.sql). 저장하면 모두 CRLF로 맞춥니다".to_owned()
            ))
        );
    }

    /// 되살릴 때 최근 파일 목록도 읽는다(#81).
    #[gpui_kit::test]
    fn restore_reads_recent_files(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let mut listed = dadb_config::RecentFiles::default();
        listed.touch(Path::new("a.sql"));
        listed.touch(Path::new("b.sql"));
        dadb_config::write_recent_files(dir.path(), &listed).unwrap();
        let (io, files) = workers();
        let (_handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);

        let recent = cx.update(|cx| workspace.read(cx).recent_files().to_vec());
        assert_eq!(
            recent,
            [
                std::path::PathBuf::from("b.sql"),
                std::path::PathBuf::from("a.sql")
            ]
        );
    }

    /// CP949 파일을 열면 인코딩을 알리고 보이며, 고쳐 저장해도 CP949로 쓴다(#81).
    #[gpui_kit::test]
    fn cp949_file_opens_and_saves_in_cp949(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("korean.sql");
        let (bytes, _, _) = encoding_rs::EUC_KR.encode("SELECT '주문';\r\n");
        std::fs::write(&file, &bytes).unwrap();
        let (io, files) = workers();
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);

        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| workspace.open(file.clone(), window, cx));
        })
        .unwrap();
        let start = Instant::now();
        while cx.update(|cx| workspace.read(cx).active_file().path.is_none()) {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }

        let notice = cx.update(|cx| workspace.read(cx).active_file_note().cloned());
        assert_eq!(
            notice,
            Some(FileNote::plain(
                "korean.sql을 CP949로 열었습니다. 저장도 CP949로 합니다".to_owned()
            ))
        );
        assert_eq!(
            cx.update(|cx| workspace.read(cx).active_encoding()),
            Some("CP949")
        );
        assert_eq!(text(cx, &workspace), "SELECT '주문';\n");

        type_text(cx, handle, &workspace, "SELECT '고객';\n");
        let key = cx.update(|cx| workspace.read(cx).active_key());
        let written = cx.update(|cx| workspace.update(cx, |workspace, cx| workspace.save(key, cx)));
        let start = Instant::now();
        while !written.is_ready() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }

        let saved = std::fs::read(&file).unwrap();
        let written_text = text(cx, &workspace).replace('\n', "\r\n");
        let (expected, _, _) = encoding_rs::EUC_KR.encode(&written_text);
        assert_eq!(saved, expected.into_owned());
        assert!(written_text.contains("고객"), "{written_text}");
    }

    /// 작업 공간 목록을 읽지 못하면 알림에 그 파일 경로와 할 일이 있다(50-12).
    #[gpui_kit::test]
    fn unreadable_workspace_notice_names_file_and_what_to_do(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let editor_dir = dir.path().join(WORKSPACE_DIR);
        std::fs::create_dir_all(&editor_dir).unwrap();
        std::fs::write(editor_dir.join("workspace.toml"), "version = 2\n[[tabs]\n").unwrap();
        let (io, files) = workers();
        let (_handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);

        let notice = cx
            .update(|cx| workspace.read(cx).notice())
            .unwrap_or_default();
        assert!(notice.contains("TOML 문법 오류(2번째 줄)"), "{notice}");
        assert!(
            notice.contains(&editor_dir.join("workspace.toml").display().to_string()),
            "{notice}"
        );
        assert!(notice.contains("다음 실행부터 보존합니다"), "{notice}");
    }

    /// 보존하지 않는 실행(다른 앱이 작업 공간을 잡음)에서도 닫을 때 같은 작업 스레드의 일(연결 목록 저장 등)이
    /// 끝나기를 기다린다(18-12).
    #[gpui_kit::test]
    fn flush_waits_for_io_even_when_not_preserved(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let _other = dadb_config::lock_workspace(dir.path()).unwrap();
        let (io, files) = workers();
        let (_handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);
        assert!(matches!(
            cx.update(|cx| workspace.read(cx).persistence().clone()),
            Persistence::Off(OffReason::Held)
        ));
        let release = hold(&io);

        let mut flush = std::pin::pin!(cx.update(|cx| workspace.update(cx, SqlWorkspace::flush)));
        let mut poll = std::task::Context::from_waker(std::task::Waker::noop());
        std::thread::sleep(Duration::from_millis(50));
        assert!(flush.as_mut().poll(&mut poll).is_pending());
        release.send(()).unwrap();
        let start = Instant::now();
        while flush.as_mut().poll(&mut poll).is_pending() {
            assert!(start.elapsed() < Duration::from_secs(2));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 파일을 쓰는 사이에 글을 고치면 쓴 파일에 연결하되 바뀐 것(●)으로 둔다(50-14).
    #[gpui_kit::test]
    fn typing_while_saving_keeps_the_mark(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let (io, files) = workers();
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);
        type_text(cx, handle, &workspace, "SELECT 1;");
        let path = dir.path().join("a.sql");
        let release = hold(&files);
        let key = cx.update(|cx| workspace.read(cx).active_key());
        let written = cx.update(|cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.write_file(key, path.clone(), None, cx)
            })
        });
        type_text(cx, handle, &workspace, " -- more");
        release.send(()).unwrap();
        let start = Instant::now();
        while !written.is_ready() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 1;");
        assert_eq!(labels(cx, &workspace), ["a.sql ●"]);
    }

    /// 파일을 쓰지 못하면 그 탭 위 줄에 파일 이름과 이유가 보인다(50-14).
    #[gpui_kit::test]
    fn save_failure_shows_file_and_reason(cx: &mut TestAppContext) {
        prepare(cx);
        let dir = tempfile::tempdir().unwrap();
        let (io, files) = workers();
        let (handle, workspace) = open_workspace(cx, dir.path(), &io, &files);
        settle(cx, &workspace);
        type_text(cx, handle, &workspace, "SELECT 1;");
        let path = dir.path().join("missing").join("a.sql");
        let key = cx.update(|cx| workspace.read(cx).active_key());

        let written = cx.update(|cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.write_file(key, path.clone(), None, cx)
            })
        });
        let start = Instant::now();
        while !written.is_ready() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }

        let error = cx
            .update(|cx| workspace.read(cx).active_file_text().map(str::to_owned))
            .unwrap_or_default();
        assert!(error.starts_with("저장하지 못했습니다(a.sql): "), "{error}");
        assert_eq!(labels(cx, &workspace), ["새 SQL 1"]);
    }
}
