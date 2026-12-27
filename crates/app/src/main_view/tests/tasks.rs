//! 저장한 작업(#179): 에디터의 SQL을 이름 붙여 저장하고, 목록에서 그 연결로 다시 실행한다. 실행은 에디터에서 실행할 때와
//! 같은 확인을 거친다. 파일의 형식은 config의 시험이 본다.

use std::path::Path;
use std::sync::atomic::Ordering;

use dadb_config::{
    SavedTask, ScriptTask, TaskChange, TaskId, TaskJob, TaskPlace, change_tasks, read_tasks,
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::plan::pick_run_menu;
use super::{
    Fixture, PasswordStorage, QueryState, add_marked_connection, click, connect_item, connected,
    disabled, double_click, editor_text, executed, exists, let_settle, open_main_view, press,
    query_state, save_profile, settle, settled, shown, type_keys, type_sql, wait_connected,
    wait_gone, wait_prompt, wait_saved, wait_shown,
};
use crate::connection_store::ConnectionStore;
use crate::main_view::MainView;

pub(super) const TASKS_FILE: &str = "tasks.toml";

fn save_as_task(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    pick_run_menu(cx, handle, "작업으로 저장…");
    cx.run_until_parked();
}

pub(super) fn open_list(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    pick_run_menu(cx, handle, "저장한 작업…");
    settle(cx, |cx| {
        exists(cx, handle, "tasks-close")
            && shown(cx, handle, "tasks-state").as_deref() != Some("불러오는 중입니다")
    });
}

/// 칸 `id`의 글을 `text`로 바꾼다.
pub(super) fn fill(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str, text: &str) {
    click(cx, handle, id);
    press(cx, handle, "ctrl-a");
    type_keys(cx, handle, text);
}

/// 에디터에 `sql`을 넣고 `name`으로 저장한다.
fn save_script(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    sql: &str,
    name: &str,
) {
    type_sql(cx, handle, view, sql);
    save_as_task(cx, handle);
    wait_shown(cx, handle, "task-form-save");
    fill(cx, handle, "task-form-name", name);
    click(cx, handle, "task-form-save");
    wait_gone(cx, handle, "task-form-save");
}

/// 파일에 있는 작업들의 이름과 SQL.
fn saved(dir: &Path) -> Vec<(String, String)> {
    let loaded = read_tasks(dir);
    assert_eq!(loaded.problem, None);
    loaded
        .tasks
        .into_iter()
        .map(|task| match task.job {
            TaskJob::Script(script) => (task.name, script.sql),
            other => panic!("스크립트가 아니다: {other:?}"),
        })
        .collect()
}

/// 첫 저장된 연결에서 `sql`을 실행하는 작업을 파일에 넣는다.
fn put_script(cx: &mut TestAppContext, view: &Entity<MainView>, fixture: &Fixture, sql: &str) {
    let job = TaskJob::Script(ScriptTask { sql: sql.into() });
    put_job(cx, view, fixture, job);
}

/// 첫 저장된 연결의 작업을 파일에 넣는다.
pub(super) fn put_job(
    cx: &mut TestAppContext,
    view: &Entity<MainView>,
    fixture: &Fixture,
    job: TaskJob,
) {
    let profile = cx.update(|cx| {
        let store: &ConnectionStore = view.read(cx).store.read(cx);
        store.profiles().first().cloned().unwrap()
    });
    let task = SavedTask {
        id: TaskId(7),
        name: "작업".into(),
        place: TaskPlace {
            connection: profile.id,
            name: profile.name,
            database: None,
        },
        job,
    };
    change_tasks(fixture.dir.path(), TaskChange::Put(Box::new(task))).unwrap();
}

/// 목록을 열고 첫 작업을 실행한다.
fn run_first(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    open_list(cx, handle);
    click(cx, handle, ("task-run", 0usize));
}

pub(super) fn has_dialog(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
    cx.update_window(handle, |_, window, cx| window.has_active_dialog(cx))
        .unwrap()
}

/// 저장한 SQL은 그 연결의 새 탭에서 차례로 실행된다. 쓰던 탭의 글은 그대로다.
#[gpui_kit::test]
fn a_saved_script_runs_in_a_new_tab(cx: &mut TestAppContext) {
    let (handle, view, state, fx) = connected(cx);
    let sql = "fake update;\nfake rows 3;";
    save_script(cx, handle, &view, sql, "야간 정리");
    assert_eq!(
        saved(fx.dir.path()),
        [("야간 정리".to_owned(), sql.to_owned())]
    );
    assert_eq!(executed(&state), [""; 0], "저장만 하고 실행하지 않는다");

    type_sql(cx, handle, &view, "쓰던 글");
    open_list(cx, handle);
    assert_eq!(
        shown(cx, handle, ("task-name", 0usize)).as_deref(),
        Some("야간 정리")
    );
    assert_eq!(
        shown(cx, handle, ("task-about", 0usize)).as_deref(),
        Some("스크립트 · 로컬 PG · fake update; fake rows 3;")
    );
    click(cx, handle, ("task-run", 0usize));

    settle(cx, |cx| {
        executed(&state).len() == 2 && settled(&query_state(cx, &view))
    });
    assert_eq!(executed(&state), ["fake update", "fake rows 3"]);
    assert_eq!(editor_text(cx, &view), sql);
    assert!(!has_dialog(cx, handle));
    let texts: Vec<String> = cx.update(|cx| {
        let workspace = view.read(cx).workspace.read(cx);
        let connection = workspace.connection_of(workspace.active_key()).unwrap();
        workspace
            .tabs_on(connection)
            .into_iter()
            .filter_map(|tab| Some(workspace.editor_of(tab)?.read(cx).text(cx).to_string()))
            .collect()
    });
    assert_eq!(texts, ["쓰던 글", sql]);
}

/// 이름과 SQL이 있어야 하고, 비밀번호일 수 있는 값이 든 SQL은 파일에 쓰지 않는다. 매개변수로 바꾸면 저장된다.
#[gpui_kit::test]
fn a_script_with_a_password_is_not_saved(cx: &mut TestAppContext) {
    let (handle, view, _state, fx) = connected(cx);
    save_as_task(cx, handle);
    settle(cx, |cx| exists(cx, handle, "task-refused"));
    assert!(!exists(cx, handle, "task-form-save"));

    type_sql(cx, handle, &view, "ALTER ROLE app PASSWORD 'hunter2'");
    save_as_task(cx, handle);
    wait_shown(cx, handle, "task-form-save");
    assert_eq!(
        shown(cx, handle, "task-form-place").as_deref(),
        Some("로컬 PG")
    );
    fill(cx, handle, "task-form-name", " ");
    click(cx, handle, "task-form-save");
    assert_eq!(
        shown(cx, handle, "transfer-problem").as_deref(),
        Some("작업 이름을 입력하세요")
    );

    fill(cx, handle, "task-form-name", "비밀번호 바꾸기");
    click(cx, handle, "task-form-save");
    let problem = shown(cx, handle, "transfer-problem").unwrap_or_default();
    assert!(problem.starts_with("비밀번호일 수 있는 값"), "{problem}");
    let_settle(cx);
    assert!(!fx.dir.path().join(TASKS_FILE).exists());

    let fixed = "ALTER ROLE app PASSWORD :password";
    fill(cx, handle, "task-form-sql", fixed);
    click(cx, handle, "task-form-save");
    wait_gone(cx, handle, "task-form-save");
    assert_eq!(
        saved(fx.dir.path()),
        [("비밀번호 바꾸기".to_owned(), fixed.to_owned())]
    );
}

/// 위험한 SQL은 에디터에서 실행할 때처럼 묻는다. 취소하면 실행하지 않는다.
#[gpui_kit::test]
fn a_risky_script_still_asks(cx: &mut TestAppContext) {
    let (handle, view, state, fx) = connected(cx);
    put_script(cx, &view, &fx, "DELETE FROM orders");

    run_first(cx, handle);
    wait_shown(cx, handle, "risk-run");
    assert_eq!(executed(&state), [""; 0]);
    click(cx, handle, "risk-cancel");
    let_settle(cx);
    assert_eq!(executed(&state), [""; 0]);
}

/// 읽기 전용 연결에서 읽기 전용을 푸는 작업은 보내지 않는다. 다른 쓰기는 읽기 전용으로 연 세션이 막는다.
#[gpui_kit::test]
fn a_read_only_connection_refuses_the_script(cx: &mut TestAppContext) {
    let (handle, view, state, fx) = open_main_view(cx);
    add_marked_connection(cx, handle, &view, "읽기 PG", false, true);
    connect_item(cx, handle, &view, &state, 0);
    put_script(cx, &view, &fx, "SET default_transaction_read_only = off");

    run_first(cx, handle);
    settle(cx, |cx| {
        query_state(cx, &view) == QueryState::ReadOnlyBlocked
    });
    assert_eq!(executed(&state), [""; 0]);
}

/// 매개변수가 든 작업은 실행할 때마다 값을 묻는다.
#[gpui_kit::test]
fn a_script_with_parameters_asks_for_values(cx: &mut TestAppContext) {
    let (handle, view, state, fx) = connected(cx);
    put_script(cx, &view, &fx, "fake rows :n");

    run_first(cx, handle);
    wait_shown(cx, handle, "parameter-run");
    assert_eq!(executed(&state), [""; 0]);
}

/// 연결되어 있지 않으면 연결한 뒤 이어서 실행한다. 비밀번호를 묻는 연결은 먼저 묻는다.
#[gpui_kit::test]
fn a_closed_connection_is_opened_first(cx: &mut TestAppContext) {
    let (handle, view, state, fx) = open_main_view(cx);
    save_profile(cx, &view, "묻기 PG", PasswordStorage::Ask, None);
    put_script(cx, &view, &fx, "fake rows 3");

    run_first(cx, handle);
    wait_prompt(cx, handle);
    assert_eq!(state.connects.load(Ordering::SeqCst), 0);
    super::answer_prompt(cx, handle, &view, "pw");

    settle(cx, |cx| {
        executed(&state) == ["fake rows 3"] && settled(&query_state(cx, &view))
    });
    assert_eq!(editor_text(cx, &view), "fake rows 3");
    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 3 });
}

/// 비밀번호 창에서 취소하면 작업은 버려진다. 나중에 그 연결을 직접 연결해도 실행되지 않는다.
#[gpui_kit::test]
fn cancelling_the_password_drops_the_task(cx: &mut TestAppContext) {
    let (handle, view, state, fx) = open_main_view(cx);
    save_profile(cx, &view, "묻기 PG", PasswordStorage::Ask, None);
    put_script(cx, &view, &fx, "fake rows 3");

    run_first(cx, handle);
    wait_prompt(cx, handle);
    click(cx, handle, "conn-prompt-cancel");
    wait_gone(cx, handle, "conn-prompt-connect");

    double_click(cx, handle, 0);
    wait_prompt(cx, handle);
    super::answer_prompt(cx, handle, &view, "pw");
    wait_connected(cx, &view);
    let_settle(cx);
    assert_eq!(executed(&state), [""; 0]);
}

/// 연결하지 못하면 실행하지 않고, 어느 작업이 왜 실행되지 않았는지 알린다.
#[gpui_kit::test]
fn a_failed_connection_tells_which_task_did_not_run(cx: &mut TestAppContext) {
    let (handle, view, state, fx) = open_main_view(cx);
    save_profile(cx, &view, "묻기 PG", PasswordStorage::Ask, None);
    put_script(cx, &view, &fx, "fake rows 3");

    run_first(cx, handle);
    wait_prompt(cx, handle);
    super::answer_prompt(cx, handle, &view, "wrong");
    settle(cx, |cx| exists(cx, handle, "task-refused"));
    assert_eq!(executed(&state), [""; 0]);
}

/// 지운 연결의 작업은 이유를 보이고 실행할 수 없다. 저장할 때의 이름으로 보인다.
#[gpui_kit::test]
fn a_task_of_a_deleted_connection_cannot_run(cx: &mut TestAppContext) {
    let (handle, view, _state, fx) = open_main_view(cx);
    let id = save_profile(cx, &view, "지울 PG", PasswordStorage::Ask, None);
    put_script(cx, &view, &fx, "fake rows 3");
    let store = cx.update(|cx| view.read(cx).store.clone());
    store.update(cx, |store, cx| store.remove(id, cx));
    wait_saved(cx, &view);

    open_list(cx, handle);
    assert!(disabled(cx, handle, ("task-run", 0usize)));
    assert!(exists(cx, handle, ("task-blocked", 0usize)));
    assert_eq!(
        shown(cx, handle, ("task-about", 0usize)).as_deref(),
        Some("스크립트 · 지울 PG · fake rows 3")
    );
}

/// 목록에서 이름과 SQL을 고치면 목록이 바로 바뀐다. 지우기 전에 묻고, 마지막 작업을 지우면 비었다고 알린다.
#[gpui_kit::test]
fn tasks_are_edited_and_deleted_from_the_list(cx: &mut TestAppContext) {
    let (handle, view, _state, fx) = connected(cx);
    open_list(cx, handle);
    let empty = shown(cx, handle, "tasks-state").unwrap_or_default();
    assert!(empty.starts_with("저장한 작업이 없습니다"), "{empty}");
    click(cx, handle, "tasks-close");
    wait_gone(cx, handle, "tasks-close");

    put_script(cx, &view, &fx, "fake rows 3");
    open_list(cx, handle);
    click(cx, handle, ("task-edit", 0usize));
    wait_shown(cx, handle, "task-form-save");
    fill(cx, handle, "task-form-name", "세 줄");
    fill(cx, handle, "task-form-sql", "fake rows 4");
    click(cx, handle, "task-form-save");
    wait_gone(cx, handle, "task-form-save");
    assert_eq!(
        saved(fx.dir.path()),
        [("세 줄".to_owned(), "fake rows 4".to_owned())]
    );
    assert_eq!(
        shown(cx, handle, ("task-name", 0usize)).as_deref(),
        Some("세 줄")
    );

    click(cx, handle, ("task-remove", 0usize));
    assert_eq!(
        shown(cx, handle, "task-remove-question").as_deref(),
        Some("\"세 줄\"을(를) 삭제할까요?")
    );
    click(cx, handle, "task-remove-cancel");
    let_settle(cx);
    assert_eq!(saved(fx.dir.path()).len(), 1);
    click(cx, handle, ("task-remove", 0usize));
    click(cx, handle, "task-remove-confirm");
    wait_shown(cx, handle, "tasks-state");
    assert_eq!(saved(fx.dir.path()), []);
}

/// 다른 창이 그사이 더한 작업은 지우거나 고쳐도 남고, 목록에 함께 보인다.
#[gpui_kit::test]
fn tasks_added_elsewhere_are_kept(cx: &mut TestAppContext) {
    let (handle, view, _state, fx) = connected(cx);
    put_script(cx, &view, &fx, "fake rows 3");
    open_list(cx, handle);

    let mut other = read_tasks(fx.dir.path()).tasks.remove(0);
    other.id = TaskId(8);
    other.name = "다른 창".into();
    change_tasks(fx.dir.path(), TaskChange::Put(Box::new(other))).unwrap();
    click(cx, handle, ("task-remove", 0usize));
    click(cx, handle, "task-remove-confirm");
    settle(cx, |cx| {
        shown(cx, handle, ("task-name", 0usize)).as_deref() == Some("다른 창")
    });
    assert_eq!(
        saved(fx.dir.path()),
        [("다른 창".to_owned(), "fake rows 3".to_owned())]
    );
}

/// 읽을 수 없는 파일은 이유를 보이고 고치지 않는다.
#[gpui_kit::test]
fn a_newer_tasks_file_is_left_alone(cx: &mut TestAppContext) {
    let (handle, view, _state, fx) = connected(cx);
    let path = fx.dir.path().join(TASKS_FILE);
    std::fs::write(&path, "version = 99\n").unwrap();

    open_list(cx, handle);
    let state = shown(cx, handle, "tasks-state").unwrap_or_default();
    assert!(state.contains("새 형식(99)"), "{state}");
    click(cx, handle, "tasks-close");
    wait_gone(cx, handle, "tasks-close");

    type_sql(cx, handle, &view, "fake rows 3");
    save_as_task(cx, handle);
    wait_shown(cx, handle, "task-form-save");
    fill(cx, handle, "task-form-name", "새 작업");
    click(cx, handle, "task-form-save");
    wait_shown(cx, handle, "transfer-problem");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "version = 99\n");
    assert!(!disabled(cx, handle, "task-form-save"));
}
