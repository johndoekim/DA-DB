//! 에디터 내용 보존(#50): 시작할 때 되살리고, 입력이 멈추면 설정 폴더의 작업 공간에 저장한다.
//!
//! 되살리기가 끝날 때까지 에디터를 잠근다. 읽지 못했거나, 늦었거나, 다른 앱이 작업 공간을 잡고 있는
//! 실행은 저장하지 않는다. 보존한 내용을 빈 내용으로 덮어쓰지 않으려는 것이다(연결 목록의 "읽지 못한
//! 파일은 덮어쓰지 않는다"와 같다). 파일 일은 모두 `dadb-io` 스레드에서 한다.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use dadb_config::{
    LoadedTab, LockError, SavedTab, SavedWorkspace, TabId, WorkspaceLock, load_workspace,
    lock_workspace, save_workspace,
};
use gpui_kit::{Context, Entity, Subscription, Task, WeakEntity, Window};

use crate::io_worker::IoWorker;
use crate::sql_editor::{Edited, SqlEditor};
use crate::sql_file::{FileFormat, OPEN_LIMIT_BYTES, read_sql_file};

/// 마지막 변경 뒤 이만큼 입력이 없으면 저장한다.
pub const SAVE_DELAY: Duration = Duration::from_secs(1);
/// 되살리기를 기다리는 한도. 넘으면 빈 에디터로 시작하고 그 실행에서는 보존하지 않는다.
pub const RESTORE_TIMEOUT: Duration = Duration::from_secs(2);
/// 이 빌드가 쓰는 탭 하나의 번호.
const TAB: TabId = TabId(1);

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
            Self::NoWorker => format!("파일 작업 스레드를 띄우지 못했다. {OFF}"),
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
                Persistence::Off(OffReason::Unreadable("작업 스레드가 멈췄다".into())),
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

    /// 사용자가 글을 바꿨다. 저장을 [`SAVE_DELAY`] 뒤로 다시 건다.
    fn edited(&mut self, cx: &mut Context<Self>) {
        if self.tab.path.is_some() {
            self.tab.modified = true;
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
        cx.notify();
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
                    None => Some("작업 스레드가 멈췄다".into()),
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

    use super::{OffReason, Persistence, RESTORE_TIMEOUT, SAVE_DELAY, SqlWorkspace, clamp_cursor};
    use crate::io_worker::IoWorker;
    use crate::sql_editor::SqlEditor;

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
