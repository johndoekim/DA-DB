//! 에디터 내용 보존(#50): 시작할 때 되살리고, 입력이 멈추면 설정 폴더의 작업 공간에 저장한다.
//!
//! 되살리기가 끝날 때까지 에디터를 잠근다. 읽지 못했거나, 늦었거나, 다른 앱이 작업 공간을 잡고 있는
//! 실행은 저장하지 않는다. 보존한 내용을 빈 내용으로 덮어쓰지 않으려는 것이다(연결 목록의 "읽지 못한
//! 파일은 덮어쓰지 않는다"와 같다). 파일 일은 모두 `dadb-io` 스레드에서 한다.
//!
//! 사용자가 고른 SQL 파일 열기·저장도 여기서 한다. 탭이 연결된 파일과 그 형식(줄바꿈, BOM), 파일과 내용이
//! 다른지를 들고, 열거나 저장하면 작업 공간에 바로 쓴다.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use dadb_config::{
    LoadedTab, LockError, SavedTab, SavedWorkspace, TabId, WorkspaceLock, load_workspace,
    lock_workspace, save_workspace,
};
use gpui_kit::{App, Context, Entity, PathPromptOptions, Subscription, Task, WeakEntity, Window};

use crate::io_worker::IoWorker;
use crate::sql_editor::{Edited, SqlEditor};
use crate::sql_file::{
    FileFormat, OPEN_LIMIT_BYTES, OpenError, SqlText, read_sql_file, write_sql_file,
};

/// 마지막 변경 뒤 이만큼 입력이 없으면 저장한다.
pub const SAVE_DELAY: Duration = Duration::from_secs(1);
/// 되살리기를 기다리는 한도. 넘으면 빈 에디터로 시작하고 그 실행에서는 보존하지 않는다.
pub const RESTORE_TIMEOUT: Duration = Duration::from_secs(2);
/// 이 빌드가 쓰는 탭 하나의 번호.
const TAB: TabId = TabId(1);
/// 파일에 연결되지 않은 글의 이름(에디터 위 줄, 묻는 창).
pub const UNTITLED: &str = "저장하지 않은 SQL";
/// 바뀐 파일 표시.
const MODIFIED_MARK: &str = " ●";
/// 파일 없는 글을 처음 저장할 때 저장 창에 넣는 이름.
const DEFAULT_FILE_NAME: &str = "query.sql";
const NO_WORKER: &str = "파일 작업 스레드를 띄우지 못했다";
const WORKER_STOPPED: &str = "작업 스레드가 멈췄다";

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
    fn notice(&self) -> String {
        const OFF: &str = "이 창의 SQL은 보존하지 않는다";
        match self {
            Self::NoConfigDir => format!("OS 설정 폴더를 찾지 못했다. {OFF}"),
            Self::NoWorker => format!("{NO_WORKER}. {OFF}"),
            Self::Held => format!("다른 DA-DB 창이 SQL 보존을 쓰고 있다. {OFF}"),
            Self::Unreadable(why) => format!("이전 SQL을 불러오지 못했다({why}). {OFF}"),
            Self::TimedOut => format!("이전 SQL을 불러오는 데 너무 오래 걸렸다. {OFF}"),
        }
    }
}

/// 에디터 탭이 연결된 파일.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabFile {
    /// 연결된 SQL 파일. 파일에 저장한 적이 없으면 `None`이다.
    pub path: Option<PathBuf>,
    /// 파일을 다시 쓸 때 지킬 줄바꿈과 BOM.
    pub format: FileFormat,
    /// 내용이 파일과 다르다. 파일이 없으면 `false`다.
    pub modified: bool,
}

/// 파일 저장이 끝났는지. 묻는 창에서 [저장]을 고른 뒤 다음 일(열기, 새로, 닫기)로 넘어갈지 정한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved,
    /// 저장 창을 닫았거나 쓰지 못했다. 쓰지 못했으면 에디터 위 줄에 이유가 보인다.
    NotSaved,
}

/// 작업 공간에 아직 쓰지 않은 변경이 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    Nothing,
    Changes,
}

/// 되살리기 일의 결과.
enum Restored {
    Tab {
        lock: WorkspaceLock,
        text: String,
        cursor: usize,
        tab: TabFile,
    },
    Empty(WorkspaceLock),
    Held,
    Failed(String),
}

/// 에디터 하나의 보존과 되살리기.
pub struct SqlWorkspace {
    config_dir: Option<PathBuf>,
    io: Option<Arc<IoWorker>>,
    editor: WeakEntity<SqlEditor>,
    persistence: Persistence,
    tab: TabFile,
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
    /// 사용자가 글을 바꾼 횟수. 파일을 쓰는 사이에 바뀌었으면 쓴 뒤에도 바뀐 것으로 둔다.
    edits: u64,
    /// 에디터 글을 통째로 바꾼 횟수(열기, 새로). 파일을 쓰는 사이에 바뀌었으면 쓴 결과를 탭에 얹지 않는다.
    replaced: u64,
    /// 마지막 열기·저장 실패 문구. 다음에 열기·저장·새로가 성공하면 지운다.
    file_error: Option<String>,
    /// 이번 실행에서 마지막으로 열거나 저장한 폴더. 파일 없는 글의 저장 창이 여기서 열린다.
    last_dir: Option<PathBuf>,
    _edited: Subscription,
}

impl SqlWorkspace {
    /// 에디터를 잠그고 `config_dir`의 작업 공간 되살리기를 시작한다. 폴더나 작업 스레드가 없으면 바로
    /// 풀고 보존하지 않는다.
    pub fn new(
        config_dir: Option<PathBuf>,
        io: Option<Arc<IoWorker>>,
        editor: &Entity<SqlEditor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        editor.update(cx, SqlEditor::lock);
        let edited = cx.subscribe(editor, |workspace, _, _: &Edited, cx| workspace.edited(cx));
        let mut workspace = Self {
            config_dir: config_dir.clone(),
            io: io.clone(),
            editor: editor.downgrade(),
            persistence: Persistence::Restoring,
            tab: TabFile::default(),
            pending: Pending::Nothing,
            saving: 0,
            save_error: None,
            lock: None,
            save_timer: None,
            restore: None,
            restore_timeout: None,
            edits: 0,
            replaced: 0,
            file_error: None,
            last_dir: None,
            _edited: edited,
        };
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
            Persistence::Off(reason) => Some(reason.notice()),
            Persistence::Restoring | Persistence::Active => self
                .save_error
                .as_ref()
                .map(|err| format!("SQL을 보존하지 못했다: {err}")),
        }
    }

    /// 걸린 저장을 바로 하고, 앞서 보낸 저장까지 모두 끝나면 끝나는 작업을 돌려준다.
    pub fn flush(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let save = self.save_now(cx);
        // `dadb-io`는 받은 순서대로 하므로, 빈 일이 끝나면 앞의 저장도 끝났다.
        let barrier = match (&self.persistence, &self.io) {
            (Persistence::Active, Some(io)) => Some(io.run(|| ())),
            _ => None,
        };
        cx.spawn(async move |_, _| {
            save.await;
            if let Some(barrier) = barrier {
                barrier.await;
            }
        })
    }

    /// 에디터 탭이 연결된 파일.
    pub fn tab(&self) -> &TabFile {
        &self.tab
    }

    /// 마지막 열기·저장 실패 문구. 에디터 위 줄에 보인다.
    pub fn file_error(&self) -> Option<&str> {
        self.file_error.as_deref()
    }

    /// 묻는 창에 보일 이름: 파일 이름, 파일이 없으면 [`UNTITLED`].
    pub fn display_name(&self) -> String {
        self.tab
            .path
            .as_deref()
            .map_or_else(|| UNTITLED.to_owned(), file_name)
    }

    /// 다른 파일을 열거나 새로 만들기 전에 물어야 하는지([`discard_needs_confirm`]). 공백만 있는 글은 빈
    /// 글로 본다.
    pub fn asks_before_discard(&self, cx: &App) -> bool {
        let empty = self
            .editor
            .upgrade()
            .is_none_or(|editor| editor.read(cx).text(cx).trim().is_empty());
        discard_needs_confirm(&self.tab, empty)
    }

    /// 창을 닫기 전에 물어야 하는지([`close_needs_confirm`]).
    pub fn asks_before_close(&self) -> bool {
        close_needs_confirm(&self.tab)
    }

    /// 창을 닫으며 파일의 바뀐 내용을 버린다. 다음 실행은 파일에 저장된 글로 연다. 작업 공간에는
    /// [`Self::flush`]가 쓴다.
    pub fn forget_file_changes(&mut self, _cx: &mut Context<Self>) {
        if self.tab.path.is_some() && self.tab.modified {
            self.tab.modified = false;
            self.pending = Pending::Changes;
        }
    }

    /// 빈 글로 바꾸고 파일 연결을 끊는다. 물어야 하는지는 부르는 쪽이 먼저 본다.
    pub fn new_untitled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.replace("", TabFile::default(), window, cx);
    }

    /// 열기 창을 띄워 고른 SQL 파일을 연다([`Self::open`]). 물어야 하는지는 부르는 쪽이 먼저 본다.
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

    /// `path`를 `dadb-io`에서 읽어 에디터에 넣는다. 읽지 못하면 글을 그대로 두고 에디터 위 줄에 알린다.
    pub fn open(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(io) = self.io.clone() else {
            self.fail(open_failed(&path, NO_WORKER), cx);
            return;
        };
        let source = path.clone();
        let job = io.run(move || read_sql_file(&source, OPEN_LIMIT_BYTES));
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            this.update_in(cx, |workspace, window, cx| {
                workspace.opened(path, result, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// 연결된 파일에 쓴다. 파일이 없으면 저장 창을 띄운다([`Self::save_as`]).
    pub fn save(&mut self, cx: &mut Context<Self>) -> Task<SaveOutcome> {
        match self.tab.path.clone() {
            Some(path) => self.write_file(path, cx),
            None => self.save_as(cx),
        }
    }

    /// 저장 창을 띄워 고른 경로에 쓰고 탭을 그 파일로 바꾼다. 줄바꿈과 BOM은 지금 것을 지킨다. 창은 지금 파일의
    /// 폴더, 없으면 이번 실행에서 마지막으로 쓴 폴더, 그것도 없으면 홈 폴더에서 열린다.
    pub fn save_as(&mut self, cx: &mut Context<Self>) -> Task<SaveOutcome> {
        let current = self.tab.path.as_deref();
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
            let Ok(write) = this.update(cx, |workspace, cx| workspace.write_file(path, cx)) else {
                return SaveOutcome::NotSaved;
            };
            write.await
        })
    }

    /// 에디터 글을 `path`에 `dadb-io`에서 쓴다. 다 쓰면 탭을 그 파일로 둔다.
    fn write_file(&mut self, path: PathBuf, cx: &mut Context<Self>) -> Task<SaveOutcome> {
        let (Some(io), Some(editor)) = (self.io.clone(), self.editor.upgrade()) else {
            self.fail(save_failed(&path, NO_WORKER), cx);
            return Task::ready(SaveOutcome::NotSaved);
        };
        let text = editor.read(cx).text(cx);
        let format = self.tab.format;
        let (edits, replaced) = (self.edits, self.replaced);
        let target = path.clone();
        let job = io.run(move || write_sql_file(&target, &text, format));
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |workspace, cx| {
                workspace.written(path, format, (edits, replaced), result, cx)
            })
            .unwrap_or(SaveOutcome::NotSaved)
        })
    }

    /// 파일 쓰기가 끝났다. 쓰는 사이에 글을 통째로 바꿨으면(열기, 새로) 탭은 그대로 둔다. 글을 고쳤으면 쓴
    /// 파일에 연결하되 바뀐 것으로 둔다.
    fn written(
        &mut self,
        path: PathBuf,
        format: FileFormat,
        (edits, replaced): (u64, u64),
        result: Option<io::Result<()>>,
        cx: &mut Context<Self>,
    ) -> SaveOutcome {
        match result {
            Some(Ok(())) => {
                self.last_dir = path.parent().map(Path::to_owned);
                if self.replaced == replaced {
                    self.tab = TabFile {
                        path: Some(path),
                        format,
                        modified: self.edits != edits,
                    };
                    self.pending = Pending::Changes;
                    self.save_now(cx).detach();
                }
                self.file_error = None;
                cx.notify();
                SaveOutcome::Saved
            }
            Some(Err(err)) => {
                self.fail(save_failed(&path, &err.to_string()), cx);
                SaveOutcome::NotSaved
            }
            None => {
                self.fail(save_failed(&path, WORKER_STOPPED), cx);
                SaveOutcome::NotSaved
            }
        }
    }

    /// 파일 읽기가 끝났다. 읽었으면 에디터 글을 바꾸고 탭을 그 파일로 둔다.
    fn opened(
        &mut self,
        path: PathBuf,
        result: Option<Result<SqlText, OpenError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Some(Ok(sql)) => {
                self.last_dir = path.parent().map(Path::to_owned);
                let tab = TabFile {
                    path: Some(path),
                    format: sql.format,
                    modified: false,
                };
                self.replace(&sql.text, tab, window, cx);
            }
            Some(Err(err)) => self.fail(open_failed(&path, &err.to_string()), cx),
            None => self.fail(open_failed(&path, WORKER_STOPPED), cx),
        }
    }

    /// 에디터 글을 `text`로 바꾸고(커서는 맨 앞, 되돌리기 기록은 빈다) 탭을 `tab`으로 둔 뒤 작업 공간에 바로
    /// 쓴다.
    fn replace(&mut self, text: &str, tab: TabFile, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.upgrade() {
            editor.update(cx, |editor, cx| {
                editor.restore(text, 0, window, cx);
                editor.focus(window, cx);
            });
        }
        self.tab = tab;
        self.replaced += 1;
        self.file_error = None;
        self.pending = Pending::Changes;
        self.save_now(cx).detach();
        cx.notify();
    }

    fn fail(&mut self, text: String, cx: &mut Context<Self>) {
        self.file_error = Some(text);
        cx.notify();
    }

    fn start_restore(
        &mut self,
        dir: PathBuf,
        io: &IoWorker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let job = io.run(move || restore_job(&dir));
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
                if workspace.persistence == Persistence::Restoring {
                    workspace.settle(Persistence::Off(OffReason::TimedOut), None, window, cx);
                }
            })
            .ok();
        }));
    }

    /// 되살리기 일이 끝났다. 한도가 먼저 지났으면 결과를 버린다(잡은 잠금도 함께 놓는다).
    fn restored(&mut self, outcome: Option<Restored>, window: &mut Window, cx: &mut Context<Self>) {
        if self.persistence != Persistence::Restoring {
            return;
        }
        self.restore_timeout = None;
        let (persistence, content) = match outcome {
            Some(Restored::Tab {
                lock,
                text,
                cursor,
                tab,
            }) => {
                self.lock = Some(lock);
                self.tab = tab;
                (Persistence::Active, Some((text, cursor)))
            }
            Some(Restored::Empty(lock)) => {
                self.lock = Some(lock);
                (Persistence::Active, None)
            }
            Some(Restored::Held) => (Persistence::Off(OffReason::Held), None),
            Some(Restored::Failed(why)) => (Persistence::Off(OffReason::Unreadable(why)), None),
            None => (
                Persistence::Off(OffReason::Unreadable(WORKER_STOPPED.into())),
                None,
            ),
        };
        self.settle(persistence, content, window, cx);
    }

    /// 되살리기를 마친다. 글이 있으면 넣고 에디터를 풀어 포커스를 준다.
    fn settle(
        &mut self,
        persistence: Persistence,
        content: Option<(String, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.persistence = persistence;
        if let Some(editor) = self.editor.upgrade() {
            editor.update(cx, |editor, cx| {
                if let Some((text, cursor)) = content {
                    editor.restore(&text, clamp_cursor(&text, cursor), window, cx);
                }
                editor.unlock(cx);
                editor.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// 사용자가 글을 바꿨다. 파일에 연결되어 있으면 바뀐 것으로 두고, 저장을 [`SAVE_DELAY`] 뒤로 다시 건다.
    fn edited(&mut self, cx: &mut Context<Self>) {
        self.edits += 1;
        if self.tab.path.is_some() && !self.tab.modified {
            self.tab.modified = true;
            // 에디터 위 줄과 창 제목에 ●를 붙인다. 바뀔 때만 알려 키마다 다시 그리지 않는다.
            cx.notify();
        }
        self.pending = Pending::Changes;
        if self.persistence != Persistence::Active {
            return;
        }
        let timer = cx.background_executor().timer(SAVE_DELAY);
        self.save_timer = Some(cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |workspace, cx| workspace.save_now(cx).detach())
                .ok();
        }));
    }

    /// 걸린 변경이 있으면 지금 작업 공간에 보낸다. 보존하지 않는 실행에서는 아무것도 하지 않는다.
    fn save_now(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.save_timer = None;
        let (Persistence::Active, Pending::Changes, Some(dir), Some(io), Some(editor)) = (
            &self.persistence,
            self.pending,
            self.config_dir.clone(),
            self.io.clone(),
            self.editor.upgrade(),
        ) else {
            return Task::ready(());
        };
        let (text, cursor) = editor.read(cx).snapshot(cx);
        let workspace = SavedWorkspace {
            tabs: vec![SavedTab {
                id: TAB,
                file: self.tab.path.clone(),
                modified: self.tab.modified,
                cursor,
            }],
        };
        self.pending = Pending::Nothing;
        self.saving += 1;
        let job = io.run(move || save_workspace(&dir, &workspace, &[(TAB, &text)]));
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |workspace, cx| {
                workspace.saving -= 1;
                workspace.save_error = match result {
                    Some(Ok(())) => None,
                    Some(Err(err)) => Some(err.to_string()),
                    None => Some(WORKER_STOPPED.into()),
                };
                if workspace.save_error.is_some() {
                    // 다음 변경이나 닫기 때 다시 쓴다.
                    workspace.pending = Pending::Changes;
                }
                cx.notify();
            })
            .ok();
        })
    }
}

/// `dadb-io`에서 도는 되살리기: 작업 공간을 잡고 읽는다. 탭이 깨끗한 파일에 연결되어 있으면 그 파일을
/// 다시 읽는다.
fn restore_job(dir: &Path) -> Restored {
    let lock = match lock_workspace(dir) {
        Ok(lock) => lock,
        Err(LockError::Held) => return Restored::Held,
        Err(err @ LockError::Io(_)) => return Restored::Failed(err.to_string()),
    };
    match load_workspace(dir) {
        Ok(None) => Restored::Empty(lock),
        Ok(Some(tabs)) => match tabs.into_iter().next() {
            None => Restored::Empty(lock),
            Some(loaded) => {
                let (text, cursor, tab) = open_tab(loaded);
                Restored::Tab {
                    lock,
                    text,
                    cursor,
                    tab,
                }
            }
        },
        Err(err) => Restored::Failed(err.to_string()),
    }
}

/// 보존한 탭에서 에디터에 넣을 글, 커서, 연결된 파일을 정한다.
///
/// - 파일이 없으면 보존한 글이다.
/// - 깨끗한 파일이면 파일을 다시 읽는다(다른 프로그램이 바꿨으면 그 글이다).
/// - 바뀐 파일이면 보존한 글이고, 줄바꿈과 BOM만 파일에서 얻는다.
/// - 파일을 읽지 못하면 보존한 글을 넣고 바뀐 것으로 둔다(저장하면 파일을 다시 만든다).
fn open_tab(loaded: LoadedTab) -> (String, usize, TabFile) {
    let LoadedTab { tab, text } = loaded;
    let Some(path) = tab.file else {
        return (text, tab.cursor, TabFile::default());
    };
    match read_sql_file(&path, OPEN_LIMIT_BYTES) {
        Ok(sql) if !tab.modified => (
            sql.text,
            tab.cursor,
            TabFile {
                path: Some(path),
                format: sql.format,
                modified: false,
            },
        ),
        Ok(sql) => (
            text,
            tab.cursor,
            TabFile {
                path: Some(path),
                format: sql.format,
                modified: true,
            },
        ),
        Err(_) => (
            text,
            tab.cursor,
            TabFile {
                path: Some(path),
                format: FileFormat::default(),
                modified: true,
            },
        ),
    }
}

/// 에디터 위 줄의 파일 이름: 파일 이름(바뀌었으면 끝에 ●), 파일이 없으면 [`UNTITLED`].
pub fn file_label(tab: &TabFile) -> String {
    match &tab.path {
        Some(path) if tab.modified => format!("{}{MODIFIED_MARK}", file_name(path)),
        Some(path) => file_name(path),
        None => UNTITLED.to_owned(),
    }
}

/// 창 제목: `{파일 이름}{ ●} - {app}`. 파일이 없으면 `app`만.
pub fn window_title(tab: &TabFile, app: &str) -> String {
    match tab.path {
        Some(_) => format!("{} - {app}", file_label(tab)),
        None => app.to_owned(),
    }
}

/// 경로의 파일 이름. 이름이 없는 경로(드라이브 루트 등)면 경로 전체다.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn open_failed(path: &Path, why: &str) -> String {
    format!("열지 못했다({}): {why}", file_name(path))
}

fn save_failed(path: &Path, why: &str) -> String {
    format!("저장하지 못했다({}): {why}", file_name(path))
}

/// 다른 파일을 열거나 새 SQL을 만들어 지금 글이 사라질 때 먼저 물어야 하는지. 파일에 연결된 글은 바뀌었을
/// 때, 연결되지 않은 글은 비어 있지 않을 때 묻는다.
pub fn discard_needs_confirm(tab: &TabFile, text_is_empty: bool) -> bool {
    match tab.path {
        Some(_) => tab.modified,
        None => !text_is_empty,
    }
}

/// 창을 닫을 때 먼저 물어야 하는지. 파일에 연결된 글이 바뀌었을 때만 묻는다. 연결되지 않은 글은 묻지 않고
/// 작업 공간에 보존한다.
pub fn close_needs_confirm(tab: &TabFile) -> bool {
    tab.path.is_some() && tab.modified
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
    use std::sync::Arc;
    use std::sync::mpsc::channel;

    use dadb_config::{SavedTab, SavedWorkspace, TabId};
    use gpui_kit::{AppContext as _, TestAppContext, WindowOptions};

    use super::{
        OffReason, Persistence, RESTORE_TIMEOUT, SAVE_DELAY, SqlWorkspace, TabFile, clamp_cursor,
        close_needs_confirm, discard_needs_confirm,
    };
    use crate::io_worker::IoWorker;
    use crate::sql_editor::SqlEditor;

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
        assert!(close_needs_confirm(&file(true)));
        assert!(!close_needs_confirm(&file(false)));
        // 파일에 연결되지 않은 글은 비어 있지 않아도 묻지 않고 보존한다.
        assert!(!close_needs_confirm(&untitled()));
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
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let dir = tempfile::tempdir().unwrap();
        let kept = "SELECT 'keep';";
        let workspace = SavedWorkspace {
            tabs: vec![SavedTab {
                id: TabId(1),
                file: None,
                modified: false,
                cursor: 0,
            }],
        };
        dadb_config::save_workspace(dir.path(), &workspace, &[(TabId(1), kept)]).unwrap();
        let io = IoWorker::start().unwrap();
        // 작업 스레드를 붙잡아 되살리기가 한도 안에 끝나지 못하게 한다.
        let (release, held) = channel::<()>();
        let blocker = io.run(move || {
            held.recv().ok();
        });
        let (handle, editor) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| SqlEditor::new(window, cx))
            })
            .unwrap()
        });
        let config_dir = dir.path().to_owned();
        let workspace = cx
            .update_window(handle, |_, window, cx| {
                cx.new(|cx| {
                    SqlWorkspace::new(Some(config_dir), Some(Arc::clone(&io)), &editor, window, cx)
                })
            })
            .unwrap();

        cx.executor().advance_clock(RESTORE_TIMEOUT);
        cx.run_until_parked();

        assert!(matches!(
            cx.update(|cx| workspace.read(cx).persistence().clone()),
            Persistence::Off(OffReason::TimedOut)
        ));
        assert!(!cx.update(|cx| editor.read(cx).is_locked()));
        cx.update_window(handle, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.type_text("SELECT 'new';", window, cx);
            });
        })
        .unwrap();
        cx.executor().advance_clock(SAVE_DELAY);
        cx.run_until_parked();
        release.send(()).unwrap();
        drop(blocker);
        // 늦게 끝난 되살리기 결과가 들어와도 버려야 한다. 다른 스레드의 일이 끝날 시간을 준다.
        for _ in 0..5 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }

        let tabs = dadb_config::load_workspace(dir.path()).unwrap().unwrap();
        assert_eq!(tabs[0].text, kept);
    }
}
