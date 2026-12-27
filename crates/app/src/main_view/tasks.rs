//! 저장한 작업(#179): 저장하는 창과 목록을 열고, 고른 작업을 그 연결에서 실행한다.
//!
//! 실행은 이미 있는 길로만 한다. 스크립트는 새 탭에서 에디터의 `전체 실행`과 같은 확인을 거친다. CSV 가져오기와 백업은 저장한
//! 것을 채운 창을 열고, 창에서 시작한다. 연결되어 있지 않으면 연결 요청에 작업을 담아 보내고([`ConnectRequest::task`]), 연결되면
//! 이어서 실행한다.

use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use dadb_config::{
    ConnectionTag, ExportTask, FileNaming, OutputFile, SavedTask, ScriptTask, SettingsProblem,
    TaskChange, TaskId, TaskJob, TaskPlace, TasksError, change_tasks, read_tasks,
};
use dadb_core::{SqlDialect, Text, tr, tr_format};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::NotificationType;
use gpui_kit::{App, AppContext as _, Context, Entity, WeakEntity, Window};

use super::{MainView, OnPrepared, PROMPT_BLOCKED_TEXT, Prepared, Waiting};
use crate::confirm_dialog::close_finished;
use crate::export_dialog::{ExportChoice, ExportScope};
use crate::live::{ConnectLabel, LiveKey, RunOrigin, SaveExportRequested};
use crate::note::push_note;
use crate::output_file::{safe_file_name, target_path};
use crate::result_panel::RerunFile;
use crate::session::Session;
use crate::sql_tab::TabKey;
use crate::task_dialog::{ShownPlace, TaskForm, TaskFormKind, open_task_form, sql_problem};
use crate::task_list::{TaskList, TaskListEvent, TaskRow, open_task_list};

const NO_CONNECTION_TEXT: Text = Text::new(
    "저장된 연결을 고른 탭에서 작업으로 저장하세요",
    "Save a task from a tab that uses a saved connection",
);
const EMPTY_TEXT: Text = Text::new(
    "저장할 SQL이 없습니다. 에디터에 SQL을 입력하세요",
    "There is no SQL to save. Enter SQL in the editor",
);
const NO_FOLDER_TEXT: Text = Text::new(
    "설정 폴더를 쓸 수 없어 작업을 저장할 수 없습니다",
    "Tasks cannot be saved because the settings folder is not available",
);
const STOPPED_TEXT: Text = Text::new("파일 작업이 멈췄습니다", "The file worker stopped");
const NO_TABLE_TEXT: Text = Text::new(
    "SQL INSERT로 쓸 테이블 이름이 없어 실행하지 않았습니다",
    "Not run because the task has no table name for SQL INSERT",
);
const GONE_TEXT: Text = Text::new(
    "연결을 찾을 수 없습니다. 삭제한 연결이면 작업도 삭제하세요",
    "The connection was not found. If you deleted it, delete this task too",
);
const CONNECTING_TEXT: Text = Text::new(
    "연결하는 중입니다. 연결된 뒤 다시 실행하세요",
    "Still connecting. Run the task again after it connects",
);

/// 작업 파일을 쓰지 못하는 이유.
fn problem_text(problem: SettingsProblem) -> String {
    match problem {
        SettingsProblem::NewerVersion { found } => tr_format!(
            "작업 파일(tasks.toml)이 이 버전보다 새 형식({found})이라 쓰지 않습니다. 앱을 업데이트하세요",
            "The tasks file (tasks.toml) uses a newer format ({found}) than this version supports. \
             Update the app"
        ),
        SettingsProblem::Invalid => tr!(
            "작업 파일(tasks.toml)에 알 수 없는 항목이나 잘못된 값이 있어 쓰지 않습니다",
            "The tasks file (tasks.toml) has unknown items or invalid values, so it is not used"
        )
        .to_owned(),
        SettingsProblem::Unreadable => tr!(
            "작업 파일(tasks.toml)을 읽지 못했습니다",
            "Could not read the tasks file (tasks.toml)"
        )
        .to_owned(),
    }
}

fn error_text(error: &TasksError) -> String {
    match error {
        TasksError::Kept(problem) => problem_text(*problem),
        TasksError::Write(error) => tr_format!(
            "작업 파일에 쓰지 못했습니다: {error}",
            "Could not write the tasks file: {error}"
        ),
    }
}

/// 작업을 실행할 연결.
fn live_key(place: &TaskPlace) -> LiveKey {
    LiveKey::on_server(place.connection, place.database.as_deref())
}

impl MainView {
    /// 고른 탭의 SQL 전체를 작업으로 저장하는 창을 연다.
    pub(super) fn save_script_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (key, name, sql) = {
            let workspace = self.workspace.read(cx);
            let tab = workspace.active_key();
            let Some(editor) = workspace.editor_of(tab) else {
                return;
            };
            let sql = editor.read(cx).text(cx).to_string();
            let name = workspace.name_of(tab).unwrap_or_default();
            (workspace.connection_of(tab), name, sql)
        };
        if sql.trim().is_empty() {
            return refuse(EMPTY_TEXT.get().to_owned(), window, cx);
        }
        self.ask_task_name(key, &name, TaskJob::Script(ScriptTask { sql }), window, cx);
    }

    /// 결과의 내보내기를 작업으로 저장하는 창을 연다. 파일 이름의 처음 값은 테이블 이름이고, 없으면 탭의 이름이다.
    pub(super) fn save_export_task(
        &mut self,
        tab: TabKey,
        request: &SaveExportRequested,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (key, tab_name) = {
            let workspace = self.workspace.read(cx);
            (workspace.connection_of(tab), workspace.name_of(tab))
        };
        let choice = &request.choice;
        let name = if choice.table.is_empty() {
            tab_name.unwrap_or_default()
        } else {
            choice.table.clone()
        };
        let job = TaskJob::Export(ExportTask {
            sql: request.sql.clone(),
            format: choice.format,
            separator: choice.separator,
            encoding: choice.encoding,
            table: choice.table.clone(),
            output: OutputFile {
                folder: request.folder.clone(),
                name: safe_file_name(&name),
                naming: FileNaming::default(),
            },
        });
        self.ask_task_name(key, &name, job, window, cx);
    }

    /// `key` 연결의 새 작업을 저장하는 창을 연다. `name`은 이름 칸의 처음 값이다.
    pub(super) fn ask_task_name(
        &mut self,
        key: Option<LiveKey>,
        name: &str,
        job: TaskJob,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = key.and_then(|key| Some((key, key.saved()?, self.shown_place(key, cx)?)));
        let Some((key, connection, shown)) = place else {
            return refuse(NO_CONNECTION_TEXT.get().to_owned(), window, cx);
        };
        let task = SavedTask {
            id: TaskId::new(SystemTime::now()),
            name: name.to_owned(),
            place: TaskPlace {
                connection,
                name: shown.name.clone(),
                database: key.database().map(|database| database.name().to_string()),
            },
            job,
        };
        Self::open_form(task, shown, None, window, cx);
    }

    /// 저장된 연결 `key`의 지금 이름과 표시. 지웠거나 드라이버가 없으면 `None`이다.
    fn shown_place(&self, key: LiveKey, cx: &App) -> Option<ShownPlace> {
        let profile = self.profile_of(key, cx)?;
        let dialect = self.driver_of(&profile)?.dialect();
        let label = ConnectLabel::of(key, &profile);
        Some(ShownPlace {
            name: label.shown(None),
            tag: label.tag,
            dialect,
        })
    }

    /// 저장하는 창을 연다. `list`는 이 작업을 고른 목록이다. 저장하면 다시 그린다.
    fn open_form(
        task: SavedTask,
        place: ShownPlace,
        list: Option<WeakEntity<TaskList>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let form = cx.new(|cx| TaskForm::new(task, place, window, cx));
        let view = cx.entity().downgrade();
        let kind = if list.is_some() {
            TaskFormKind::Edit
        } else {
            TaskFormKind::New
        };
        open_task_form(
            &form,
            kind,
            move |form, window, cx| {
                view.update(cx, |view, cx| {
                    view.save_task(form, list.clone(), window, cx);
                })
                .ok();
            },
            window,
            cx,
        );
    }

    /// 창의 `저장`. 파일에 쓰면 창을 닫고 알린다. 쓰지 못하면 창에 이유를 보이고 열어 둔다.
    fn save_task(
        &mut self,
        form: &Entity<TaskForm>,
        list: Option<WeakEntity<TaskList>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = match form.read(cx).task(cx) {
            Ok(task) => task,
            Err(problem) => {
                form.update(cx, |form, cx| form.set_problem(problem.get(), cx));
                return;
            }
        };
        let name = task.name.clone();
        let saving = self.change_tasks(TaskChange::Put(Box::new(task)));
        form.update(cx, TaskForm::set_saving);
        let form = form.downgrade();
        cx.spawn_in(window, async move |view, cx| {
            let saved = saving.await;
            view.update_in(cx, |view, window, cx| match saved {
                Ok(tasks) => {
                    if form.upgrade().is_some() {
                        close_finished(window, cx);
                    }
                    let text = tr_format!("작업을 저장했습니다: {name}", "Saved the task: {name}");
                    push_note(NotificationType::Success, "task-saved", text, window, cx);
                    if let Some(list) = list {
                        view.show_tasks(&list, Ok(tasks), cx);
                    }
                }
                Err(problem) => {
                    form.update(cx, |form, cx| form.set_problem(problem, cx))
                        .ok();
                }
            })
            .ok();
        })
        .detach();
    }

    /// 작업 파일을 고친다. 고친 목록이나 고치지 못한 이유를 준다.
    fn change_tasks(
        &self,
        change: TaskChange,
    ) -> impl Future<Output = Result<Vec<SavedTask>, String>> + use<> {
        let changing = self
            .settings_store
            .as_ref()
            .map(|store| store.run(move |dir| change_tasks(dir, change)));
        async move {
            let Some(changing) = changing else {
                return Err(NO_FOLDER_TEXT.get().to_owned());
            };
            match changing.await {
                Some(Ok(tasks)) => Ok(tasks),
                Some(Err(error)) => Err(error_text(&error)),
                None => Err(STOPPED_TEXT.get().to_owned()),
            }
        }
    }

    /// 저장한 작업의 목록을 연다. 파일은 이때 읽는다.
    pub(super) fn open_tasks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let reading = self
            .settings_store
            .as_ref()
            .map(|store| store.run(read_tasks));
        self.focus_work(window, cx);
        let list = cx.new(|_| TaskList::new());
        cx.subscribe_in(&list, window, Self::on_task_list_event)
            .detach();
        open_task_list(&list, window, cx);
        let list = list.downgrade();
        cx.spawn(async move |view, cx| {
            let loaded = match reading {
                None => Err(NO_FOLDER_TEXT.get().to_owned()),
                Some(reading) => match reading.await {
                    None => Err(STOPPED_TEXT.get().to_owned()),
                    Some(loaded) => match loaded.problem {
                        None => Ok(loaded.tasks),
                        Some(problem) => Err(problem_text(problem)),
                    },
                },
            };
            view.update(cx, |view, cx| view.show_tasks(&list, loaded, cx))
                .ok();
        })
        .detach();
    }

    /// 목록 창에 작업들을 보인다. 그사이 창을 닫았으면 아무 일도 하지 않는다.
    fn show_tasks(
        &self,
        list: &WeakEntity<TaskList>,
        tasks: Result<Vec<SavedTask>, String>,
        cx: &mut Context<Self>,
    ) {
        let rows = tasks.map(|tasks| {
            tasks
                .into_iter()
                .map(|task| self.task_row(task, cx))
                .collect()
        });
        list.update(cx, |list, cx| list.set_rows(rows, cx)).ok();
    }

    fn task_row(&self, task: SavedTask, cx: &App) -> TaskRow {
        let (connection, tag, blocked) = match self.shown_place(live_key(&task.place), cx) {
            Some(place) => (place.name, place.tag, None),
            None => (
                task.place.name.clone(),
                ConnectionTag::Untagged,
                Some(GONE_TEXT.get().into()),
            ),
        };
        TaskRow {
            task: Rc::new(task),
            connection,
            tag,
            blocked,
        }
    }

    fn on_task_list_event(
        &mut self,
        list: &Entity<TaskList>,
        event: &TaskListEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TaskListEvent::Run(task) => {
                close_finished(window, cx);
                self.run_task(Rc::clone(task), window, cx);
            }
            TaskListEvent::Edit(task) => {
                // 연결을 지웠어도 이름과 SQL은 고칠 수 있다. 그때는 비밀값을 PostgreSQL의 규칙으로 찾는다.
                let place = self.shown_place(live_key(&task.place), cx);
                let place = place.unwrap_or_else(|| ShownPlace {
                    name: task.place.name.clone(),
                    tag: ConnectionTag::Untagged,
                    dialect: SqlDialect::Postgres,
                });
                Self::open_form((**task).clone(), place, Some(list.downgrade()), window, cx);
            }
            TaskListEvent::Remove(id) => {
                let removing = self.change_tasks(TaskChange::Remove(*id));
                let list = list.downgrade();
                cx.spawn(async move |view, cx| match removing.await {
                    Ok(tasks) => {
                        view.update(cx, |view, cx| view.show_tasks(&list, Ok(tasks), cx))
                            .ok();
                    }
                    Err(problem) => {
                        list.update(cx, |list, cx| list.set_problem(problem, cx))
                            .ok();
                    }
                })
                .detach();
            }
        }
    }

    /// 작업을 실행한다. 연결되어 있지 않으면 먼저 연결한다.
    fn run_task(&mut self, task: Rc<SavedTask>, window: &mut Window, cx: &mut Context<Self>) {
        let key = live_key(&task.place);
        match self.live(key) {
            Some(live) if live.session.is_some() => self.start_task(key, &task, window, cx),
            Some(live) if live.connecting.is_some() => {
                refuse(CONNECTING_TEXT.get().to_owned(), window, cx);
            }
            Some(_) | None => self.connect_for_task(key, task, window, cx),
        }
    }

    fn connect_for_task(
        &mut self,
        key: LiveKey,
        task: Rc<SavedTask>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let then: OnPrepared = Rc::new(move |view, prepared, window, cx| match prepared {
            Prepared::Ready(mut request) => {
                request.task = Some(Rc::clone(&task));
                view.start_connect(request, window, cx);
            }
            Prepared::BadPath(_, reason) => refuse(reason, window, cx),
            Prepared::DialogOpen(_) => {
                refuse(PROMPT_BLOCKED_TEXT.get().to_owned(), window, cx);
            }
        });
        self.prepare_request(Waiting::Connect(key), then, window, cx);
    }

    /// 작업을 하려고 연결한 것이 끝났다. `failure`는 연결하지 못한 이유다.
    pub(super) fn connected_for_task(
        &mut self,
        key: LiveKey,
        task: &SavedTask,
        failure: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match failure {
            None => self.start_task(key, task, window, cx),
            Some(reason) => {
                let name = &task.name;
                let text = tr_format!(
                    "연결하지 못해 작업을 실행하지 않았습니다: {name}\n{reason}",
                    "The task did not run because the connection failed: {name}\n{reason}"
                );
                refuse(text, window, cx);
            }
        }
    }

    /// 연결된 `key`에서 작업을 시작한다.
    fn start_task(
        &mut self,
        key: LiveKey,
        task: &SavedTask,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match &task.job {
            TaskJob::Script(script) => {
                self.run_in_new_tab(key, script.sql.clone(), RunOrigin::Editor, window, cx);
            }
            TaskJob::Export(export) => self.start_export(key, export.clone(), window, cx),
            TaskJob::ImportCsv(import) => {
                self.open_saved_import(key, import.clone(), window, cx);
            }
            TaskJob::Backup(backup) => self.open_saved_backup(key, backup.clone(), window, cx),
        }
    }

    /// 만들 파일을 정한 뒤 문장을 새 탭에서 실행해 그 파일에 쓴다. 쓸 수 없는 곳이면 실행하지 않는다.
    fn start_export(
        &mut self,
        key: LiveKey,
        export: ExportTask,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = self.live(key).and_then(|live| live.session.as_ref());
        let Some(dialect) = session.map(Session::dialect) else {
            return;
        };
        let ExportTask {
            sql,
            format,
            separator,
            encoding,
            table,
            output,
        } = export.clone();
        // 파일을 손으로 고쳤을 수 있다.
        if let Some(problem) = sql_problem(&TaskJob::Export(export), dialect) {
            return refuse(problem.get().to_owned(), window, cx);
        }
        let choice = ExportChoice {
            format,
            separator,
            encoding,
            table,
            scope: ExportScope::Rerun,
        };
        let Some(spec) = choice.spec(Some(dialect)) else {
            return refuse(NO_TABLE_TEXT.get().to_owned(), window, cx);
        };
        let now = chrono::Local::now().naive_local();
        let target = cx
            .background_executor()
            .spawn(async move { target_path(&output, now, format.extension()) });
        cx.spawn_in(window, async move |view, cx| {
            let target = target.await;
            view.update_in(cx, |view, window, cx| match target {
                Ok(path) => {
                    let file = Arc::new(RerunFile::whole(path, spec));
                    view.run_in_new_tab(key, sql, RunOrigin::File(file), window, cx);
                }
                Err(problem) => refuse(problem, window, cx),
            })
            .ok();
        })
        .detach();
    }

    /// `sql`을 `key` 연결의 새 탭에 넣고 모두 실행한다.
    fn run_in_new_tab(
        &mut self,
        key: LiveKey,
        sql: String,
        origin: RunOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hide_tool(window, cx);
        if let Some(tab) = self.open_ddl_tab(&sql, key, window, cx) {
            let all = 0..sql.len();
            self.request_run(tab, sql, all, origin, window, cx);
        }
    }
}

fn refuse(reason: String, window: &mut Window, cx: &mut App) {
    push_note(NotificationType::Error, "task-refused", reason, window, cx);
}
