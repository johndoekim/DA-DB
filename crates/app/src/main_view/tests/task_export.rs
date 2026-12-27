//! 내보내기를 작업으로 저장하기(#179): 내보내기 창에서 고른 것과 만들 파일을 저장하고, 실행하면 저장 창 없이 그 파일에 쓴다.
//! 파일의 내용은 내보내기(`export.rs`)와 같은 길로 쓴다.

use std::path::Path;

use dadb_config::{ExportTask, FileNaming, SavedTask, TaskJob, read_tasks};
use dadb_core::ParameterKind;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::file::answer_open;
use super::server_sort::{server_sort, wrapped};
use super::tasks::{fill, has_dialog, open_list};
use super::{
    Fixture, QueryState, click, click_sort, connected, csv_lines, disabled, executed, exists,
    let_settle, open_export, parameters, press, query_state, run_sql, settle, settled, shown,
    status_line, type_sql, wait_gone, wait_shown,
};
use crate::main_view::MainView;

const ROWS: &str = "select fake rows 3";

/// 내보내기 창에서 `작업으로 저장…`을 누르고 저장하는 창을 기다린다.
fn save_as_task(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    open_export(cx, handle);
    click(cx, handle, "export-save-task");
    wait_shown(cx, handle, "task-form-save");
}

/// 폴더와 파일 이름을 정해 저장한다.
fn save_to(cx: &mut TestAppContext, handle: AnyWindowHandle, folder: &Path, name: &str) {
    click(cx, handle, "output-pick-folder");
    answer_open(cx, folder);
    assert_eq!(
        shown(cx, handle, "output-folder"),
        Some(folder.display().to_string())
    );
    fill(cx, handle, "output-name", name);
    click(cx, handle, "task-form-save");
    wait_gone(cx, handle, "task-form-save");
}

fn saved(fixture: &Fixture) -> (SavedTask, ExportTask) {
    let mut loaded = read_tasks(fixture.dir.path());
    assert_eq!((loaded.problem, loaded.tasks.len()), (None, 1));
    let task = loaded.tasks.remove(0);
    match task.job.clone() {
        TaskJob::Export(export) => (task, export),
        other => panic!("내보내기가 아니다: {other:?}"),
    }
}

fn run_first(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    open_list(cx, handle);
    click(cx, handle, ("task-run", 0usize));
}

/// 목록의 첫 작업을 실행하고 파일을 다 쓸 때까지 기다린다.
fn run_and_write(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
    run_first(cx, handle);
    settle(cx, |cx| {
        matches!(query_state(cx, view), QueryState::Exported { .. })
    });
}

fn files(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// 실행할 때마다 묻지 않고 새 파일을 만든다. 덮어쓰기를 고르면 늘 같은 파일이다.
#[gpui_kit::test]
fn a_saved_export_writes_a_file_each_time(cx: &mut TestAppContext) {
    let (handle, view, _state, fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    let folder = tempfile::tempdir().unwrap();
    save_as_task(cx, handle);
    let format = shown(cx, handle, "task-form-format").unwrap_or_default();
    assert!(format.starts_with("CSV · 쉼표(,)"), "{format}");
    save_to(cx, handle, folder.path(), "주문");
    let (_, export) = saved(&fx);
    assert_eq!(
        (export.sql.as_str(), export.output.name.as_str()),
        (ROWS, "주문")
    );
    assert_eq!(files(folder.path()), [""; 0], "저장만 했다");

    run_and_write(cx, handle, &view);
    assert!(!cx.did_prompt_for_new_path(), "저장 창을 띄우지 않는다");
    assert!(!has_dialog(cx, handle));
    let first = files(folder.path());
    assert_eq!(first.len(), 1, "{first:?}");
    let path = folder.path().join(&first[0]);
    assert!(first[0].starts_with("주문_20"), "{first:?}");
    assert_eq!(path.extension().unwrap_or_default(), "csv");
    let lines = csv_lines(&path);
    assert_eq!(lines.len(), 4);
    assert!(lines[0].starts_with("id,"), "{}", lines[0]);
    assert!(lines[3].starts_with("3,"), "{}", lines[3]);
    assert_eq!(
        status_line(cx, handle).as_deref(),
        Some("CSV로 3행을 내보냈습니다")
    );
    assert_eq!(
        shown(cx, handle, "result-notice"),
        Some(format!("파일: {}", path.display()))
    );

    run_and_write(cx, handle, &view);
    settle(cx, |_| files(folder.path()).len() == 2);

    // 같은 이름으로 바꾼 뒤에는 파일이 하나만 는다.
    open_list(cx, handle);
    click(cx, handle, ("task-edit", 0usize));
    wait_shown(cx, handle, "task-form-save");
    assert_eq!(
        shown(cx, handle, "output-example").as_deref(),
        Some("만들 파일: 주문_날짜_시각.csv")
    );
    choose_same_file(cx, handle);
    assert_eq!(
        shown(cx, handle, "output-example").as_deref(),
        Some("만들 파일: 주문.csv")
    );
    click(cx, handle, "task-form-save");
    wait_gone(cx, handle, "task-form-save");
    assert_eq!(saved(&fx).1.output.naming, FileNaming::Same);
    click(cx, handle, "tasks-close");
    wait_gone(cx, handle, "tasks-close");
    for _ in 0..2 {
        run_and_write(cx, handle, &view);
        settle(cx, |_| files(folder.path()).len() == 3);
    }
    assert_eq!(csv_lines(&folder.path().join("주문.csv")).len(), 4);
}

/// `실행마다`에서 `같은 파일에 덮어쓰기`를 키로 고른다.
fn choose_same_file(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    click(cx, handle, "output-naming");
    press(cx, handle, "down");
    press(cx, handle, "enter");
}

/// 폴더가 없어졌으면 문장을 실행하지 않고 알린다.
#[gpui_kit::test]
fn a_missing_folder_stops_the_export(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    let folder = tempfile::tempdir().unwrap();
    save_as_task(cx, handle);
    save_to(cx, handle, folder.path(), "주문");
    drop(folder);

    let before = executed(&state).len();
    run_first(cx, handle);
    settle(cx, |cx| exists(cx, handle, "task-refused"));
    assert_eq!(executed(&state).len(), before);
}

/// 파일 이름으로 쓸 수 없는 이름과 읽기가 아닌 SQL은 저장하지 않는다.
#[gpui_kit::test]
fn an_export_that_cannot_run_is_not_saved(cx: &mut TestAppContext) {
    let (handle, view, _state, fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    save_as_task(cx, handle);

    fill(cx, handle, "output-name", "a/b");
    assert!(!exists(cx, handle, "output-example"));
    click(cx, handle, "task-form-save");
    let problem = shown(cx, handle, "transfer-problem").unwrap_or_default();
    assert!(
        problem.starts_with("파일 이름으로 쓸 수 없습니다"),
        "{problem}"
    );

    // 고치면 옛 오류가 사라진다.
    fill(cx, handle, "output-name", "ab");
    assert!(!exists(cx, handle, "transfer-problem"));
    fill(cx, handle, "task-form-sql", "delete from t");
    click(cx, handle, "task-form-save");
    assert_eq!(
        shown(cx, handle, "transfer-problem").as_deref(),
        Some("내보내기 작업에는 결과를 읽는 문장 하나만 저장할 수 있습니다")
    );
    let_settle(cx);
    assert_eq!(read_tasks(fx.dir.path()).tasks, []);
}

/// 서버에서 정렬한 결과는 정렬한 글을, 비밀번호 이름의 매개변수가 든 결과는 값 대신 이름을 저장한다.
#[gpui_kit::test]
fn the_shown_statement_is_saved_without_passwords(cx: &mut TestAppContext) {
    let (handle, view, state, fx) = connected(cx);
    type_sql(cx, handle, &view, "select fake rows :password");
    press(cx, handle, "ctrl-enter");
    wait_shown(cx, handle, "parameter-run");
    parameters::fill(cx, handle, &view, &[(ParameterKind::Sql, "12")]);
    press(cx, handle, "enter");
    wait_gone(cx, handle, "parameter-run");
    settle(cx, |cx| settled(&query_state(cx, &view)));
    assert_eq!(executed(&state), ["select fake rows 12"]);
    click_sort(cx, handle, 0);
    server_sort(cx, handle, &view, &state);

    save_as_task(cx, handle);
    click(cx, handle, "task-form-save");
    wait_gone(cx, handle, "task-form-save");
    assert_eq!(
        saved(&fx).1.sql,
        wrapped("select fake rows :password", "1 DESC")
    );

    // 실행하면 값을 다시 묻는다.
    run_first(cx, handle);
    wait_shown(cx, handle, "parameter-run");
}

/// 다시 실행할 수 없는 결과에는 단추가 없다. SQL INSERT의 테이블 이름이 비면 누를 수 없다.
#[gpui_kit::test]
fn only_a_rerunnable_result_can_be_saved(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 3");
    open_export(cx, handle);
    assert!(exists(cx, handle, "export-save"));
    assert!(
        !exists(cx, handle, "export-save-task"),
        "읽기 문장이 아니다"
    );
    click(cx, handle, "export-cancel");
    wait_gone(cx, handle, "export-cancel");

    run_sql(cx, handle, &view, ROWS);
    open_export(cx, handle);
    assert!(!disabled(cx, handle, "export-save-task"));
    let form = cx
        .update(|cx| view.read(cx).results(cx).read(cx).export_form())
        .unwrap();
    cx.update_window(handle, |_, window, cx| {
        form.update(cx, |form, cx| {
            form.choose_format(crate::export::ExportFormat::Sql, window, cx);
            form.set_table("", window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert!(disabled(cx, handle, "export-save-task"));
}
