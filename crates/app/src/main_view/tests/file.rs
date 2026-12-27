//! SQL 파일 열기·저장과 묻기(#50): 단축키, 파일 창 흉내, 에디터 위 줄, 창 제목, 저장하지 않은 변경 묻기.

use std::path::{Path, PathBuf};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, ExternalPaths, FileDropEvent, TestAppContext,
    VisualTestContext, point, px,
};
use tempfile::TempDir;

use super::confirm_keys::assert_keys_keep_dialog;
use super::workspace::{open_fixture, prepare};
use super::{
    add_connection, click, connected, drawn_tab, editor_focused, editor_text, executed, exists,
    fill, let_settle, open_form, press, press_and_settle, request_close, run_all_statements,
    run_sql, select_shown, settle, shown, type_sql, wait_shown, window_closed,
};
use crate::connection_dialog::FormField;
use crate::main_view::MainView;

/// 사용자 파일을 둘 폴더와 그 안의 `a.sql`(CRLF로 끝나는 `SELECT 1;`).
fn user_files() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.sql");
    std::fs::write(&path, "SELECT 1;\r\n").unwrap();
    (dir, path)
}

/// 탭 줄에 보이는 고른 탭의 이름. 파일 이름이고, 바뀌었으면 ●가 붙는다.
fn file_label(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        drawn_tab(window)
    })
    .unwrap()
}

fn window_title(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    VisualTestContext::from_window(handle, cx).window_title()
}

/// 탭 줄의 이름들(순서대로).
fn tab_labels(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<String> {
    cx.update(|cx| {
        view.read(cx)
            .workspace
            .read(cx)
            .tab_views()
            .into_iter()
            .map(|tab| tab.label)
            .collect()
    })
}

/// 떠 있는 열기 창에서 `path`를 고른다.
pub(super) fn answer_open(cx: &mut TestAppContext, path: &Path) {
    let path = path.to_owned();
    cx.simulate_path_prompt_response(move |_| Some(vec![path]));
    cx.run_until_parked();
}

/// 떠 있는 저장 창에서 `path`를 고른다.
fn answer_save(cx: &mut TestAppContext, path: &Path) {
    let path = path.to_owned();
    cx.simulate_new_path_selection(move |_| Some(path));
    cx.run_until_parked();
}

/// Ctrl+O로 `path`를 열고 에디터 글이 `expected`가 될 때까지 기다린다. 묻지 않고 열리는 상황에서 쓴다.
fn open_file(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    path: &Path,
    expected: &str,
) {
    press(cx, handle, "ctrl-o");
    assert!(cx.did_prompt_for_paths());
    answer_open(cx, path);
    settle(cx, |cx| editor_text(cx, view) == expected);
}

/// `a.sql`을 열고 글을 바꾼다.
fn open_and_modify(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    path: &Path,
) {
    open_file(cx, handle, view, path, "SELECT 1;\n");
    type_sql(cx, handle, view, "SELECT 'changed';");
}

#[gpui_kit::test]
fn open_reads_file_into_editor(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);

    open_file(cx, handle, &view, &path, "SELECT 1;\n");

    assert_eq!(file_label(cx, handle).as_deref(), Some("a.sql"));
    assert_eq!(window_title(cx, handle).as_deref(), Some("a.sql - DA-DB"));
}

#[gpui_kit::test]
fn save_writes_crlf_back(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_file(cx, handle, &view, &path, "SELECT 1;\n");
    type_sql(cx, handle, &view, "SELECT 2;\nSELECT 3;");
    assert_eq!(file_label(cx, handle).as_deref(), Some("a.sql ●"));
    assert_eq!(window_title(cx, handle).as_deref(), Some("a.sql ● - DA-DB"));

    press(cx, handle, "ctrl-s");

    settle(cx, |cx| file_label(cx, handle).as_deref() == Some("a.sql"));
    assert_eq!(std::fs::read(&path).unwrap(), b"SELECT 2;\r\nSELECT 3;");
    assert_eq!(window_title(cx, handle).as_deref(), Some("a.sql - DA-DB"));
}

#[gpui_kit::test]
fn save_untitled_asks_for_path(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let files = tempfile::tempdir().unwrap();
    let (handle, view) = open_fixture(cx, &fixture);
    type_sql(cx, handle, &view, "SELECT 1;");
    assert_eq!(file_label(cx, handle).as_deref(), Some("새 SQL 1"));

    press(cx, handle, "ctrl-s");

    assert!(cx.did_prompt_for_new_path());
    let path = files.path().join("b.sql");
    answer_save(cx, &path);
    settle(cx, |cx| file_label(cx, handle).as_deref() == Some("b.sql"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 1;");
}

#[gpui_kit::test]
fn save_as_keeps_line_endings_and_old_file(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_file(cx, handle, &view, &path, "SELECT 1;\n");
    type_sql(cx, handle, &view, "SELECT 2;\nSELECT 3;");

    press(cx, handle, "ctrl-shift-s");

    assert!(cx.did_prompt_for_new_path());
    let copy = files.path().join("c.sql");
    answer_save(cx, &copy);
    settle(cx, |cx| file_label(cx, handle).as_deref() == Some("c.sql"));
    assert_eq!(std::fs::read(&copy).unwrap(), b"SELECT 2;\r\nSELECT 3;");
    assert_eq!(std::fs::read(&path).unwrap(), b"SELECT 1;\r\n");
}

#[gpui_kit::test]
fn open_while_modified_opens_new_tab(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (files, path) = user_files();
    let other = files.path().join("b.sql");
    std::fs::write(&other, "SELECT 'b';").unwrap();
    let (handle, view) = open_fixture(cx, &fixture);
    open_and_modify(cx, handle, &view, &path);

    // 지금 글을 버리지 않으므로 묻지 않고 열기 창이 뜬다. 고른 파일은 새 탭에 열린다.
    press(cx, handle, "ctrl-o");
    assert!(!exists(cx, handle, "unsaved-save"));
    assert!(cx.did_prompt_for_paths());
    answer_open(cx, &other);
    settle(cx, |cx| editor_text(cx, &view) == "SELECT 'b';");

    assert_eq!(tab_labels(cx, &view), ["a.sql ●", "b.sql"]);
    assert_eq!(file_label(cx, handle).as_deref(), Some("b.sql"));
    press(cx, handle, "ctrl-shift-tab");
    assert_eq!(editor_text(cx, &view), "SELECT 'changed';");
}

#[gpui_kit::test]
fn open_already_open_file_selects_its_tab(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (files, path) = user_files();
    let other = files.path().join("b.sql");
    std::fs::write(&other, "SELECT 'b';").unwrap();
    let (handle, view) = open_fixture(cx, &fixture);
    // 빈 `새 SQL` 탭에서 열면 그 탭에 열린다.
    open_and_modify(cx, handle, &view, &path);
    open_file(cx, handle, &view, &other, "SELECT 'b';");
    assert_eq!(tab_labels(cx, &view), ["a.sql ●", "b.sql"]);

    press(cx, handle, "ctrl-o");
    answer_open(cx, &path);
    settle(cx, |cx| editor_text(cx, &view) == "SELECT 'changed';");

    assert_eq!(tab_labels(cx, &view), ["a.sql ●", "b.sql"]);
    assert_eq!(file_label(cx, handle).as_deref(), Some("a.sql ●"));
}

#[gpui_kit::test]
fn new_opens_tab_and_keeps_text(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_file(
        cx,
        handle,
        &view,
        &path,
        "SELECT 1;
",
    );
    type_sql(cx, handle, &view, "SELECT 2;");

    press(cx, handle, "ctrl-n");

    assert!(!exists(cx, handle, "unsaved-save"));
    assert_eq!(editor_text(cx, &view), "");
    assert_eq!(tab_labels(cx, &view), ["a.sql ●", "새 SQL 1"]);
    assert_eq!(file_label(cx, handle).as_deref(), Some("새 SQL 1"));
    assert_eq!(window_title(cx, handle).as_deref(), Some("DA-DB"));
    press(cx, handle, "ctrl-t");
    assert_eq!(tab_labels(cx, &view), ["a.sql ●", "새 SQL 1", "새 SQL 2"]);
    press(cx, handle, "ctrl-tab");
    assert_eq!(editor_text(cx, &view), "SELECT 2;");
}

/// UTF-8, UTF-16(BOM), CP949로 풀리지 않는 파일은 열지 않는다(#81 전에는 UTF-8만 열었다).
#[gpui_kit::test]
fn unknown_encoding_file_is_refused(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (files, path) = user_files();
    let bad = files.path().join("bad.sql");
    std::fs::write(&bad, [0x80, 0xFF, 0xFF]).unwrap();
    let (handle, view) = open_fixture(cx, &fixture);
    open_file(cx, handle, &view, &path, "SELECT 1;\n");

    press(cx, handle, "ctrl-o");
    answer_open(cx, &bad);

    settle(cx, |cx| {
        shown(cx, handle, "editor-file-error")
            .is_some_and(|text| text.contains("UTF-8, UTF-16(BOM), CP949 파일만 열 수 있습니다"))
    });
    assert_eq!(editor_text(cx, &view), "SELECT 1;\n");
    assert_eq!(file_label(cx, handle).as_deref(), Some("a.sql"));
}

/// 저장할지 묻는 창은 단추에서 친 Enter로 저장하거나 버리지 않는다.
#[gpui_kit::test]
fn keys_keep_unsaved_dialog(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_and_modify(cx, handle, &view, &path);
    assert!(!request_close(cx, handle));

    assert_keys_keep_dialog(
        cx,
        handle,
        &["unsaved-cancel", "unsaved-discard", "unsaved-save"],
    );

    assert_eq!(std::fs::read(&path).unwrap(), b"SELECT 1;\r\n");
    assert!(!window_closed(cx));
}

#[gpui_kit::test]
fn closing_modified_file_asks_and_cancel_keeps_window(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_and_modify(cx, handle, &view, &path);

    assert!(!request_close(cx, handle));

    assert!(exists(cx, handle, "unsaved-save"));
    click(cx, handle, "unsaved-cancel");
    let_settle(cx);
    assert!(!window_closed(cx));
    assert!(!exists(cx, handle, "unsaved-save"));
    assert_eq!(editor_text(cx, &view), "SELECT 'changed';");
}

/// 다른 대화상자가 떠 있으면 닫지 않는 까닭을 알린다. 여러 번 눌러도 알림은 하나이고, 떠 있던 창과 치던 내용은 남는다(#124).
#[gpui_kit::test]
fn closing_behind_dialog_tells_why(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_and_modify(cx, handle, &view, &path);
    let form = open_form(cx, handle, &view, "conn-new");
    fill(cx, handle, &form, &[(FormField::Name, "치던 이름")]);

    assert!(!request_close(cx, handle));
    assert!(!request_close(cx, handle));

    assert_eq!(
        shown(cx, handle, "close-blocked").as_deref(),
        Some("열려 있는 창을 먼저 닫아야 앱을 닫을 수 있습니다")
    );
    let notes = cx
        .update_window(handle, |_, window, _| {
            window.find_all("close-blocked").len()
        })
        .unwrap();
    assert_eq!(notes, 1);
    assert!(!exists(cx, handle, "unsaved-save"));
    assert_eq!(cx.update(|cx| form.read(cx).input(cx).name), "치던 이름");

    // 그 창을 닫으면 저장할지 묻는다.
    press(cx, handle, "escape");
    settle(cx, |cx| !exists(cx, handle, "conn-form-save"));
    assert!(!request_close(cx, handle));
    assert!(exists(cx, handle, "unsaved-save"));
}

/// 창을 닫을 때 탭마다 묻는 창은 그 탭을 고른 채 뜬다. 취소하면 그 탭에 머문다(#124).
#[gpui_kit::test]
fn closing_shows_the_tab_it_asks_about(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (files, a) = user_files();
    let b = files.path().join("b.sql");
    std::fs::write(&b, "SELECT 'b';").unwrap();
    let (handle, view) = open_fixture(cx, &fixture);
    open_and_modify(cx, handle, &view, &a);
    open_file(cx, handle, &view, &b, "SELECT 'b';");
    type_sql(cx, handle, &view, "SELECT 'b2';");
    assert_eq!(file_label(cx, handle).as_deref(), Some("b.sql ●"));

    assert!(!request_close(cx, handle));
    assert!(exists(cx, handle, "unsaved-discard"));
    assert_eq!(file_label(cx, handle).as_deref(), Some("a.sql ●"));

    click(cx, handle, "unsaved-discard");
    settle(cx, |cx| {
        file_label(cx, handle).as_deref() == Some("b.sql ●")
            && exists(cx, handle, "unsaved-discard")
    });

    click(cx, handle, "unsaved-cancel");
    let_settle(cx);
    assert!(!window_closed(cx));
    assert_eq!(file_label(cx, handle).as_deref(), Some("b.sql ●"));
    assert_eq!(tab_labels(cx, &view), ["a.sql ●", "b.sql ●"]);
}

/// 다른 탭이 연 파일로는 저장하지 않는다. 한 파일을 두 탭이 가리키면 서로의 글을 덮어쓴다(#124).
#[gpui_kit::test]
fn save_as_refuses_file_open_in_another_tab(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_file(cx, handle, &view, &path, "SELECT 1;\n");
    press(cx, handle, "ctrl-n");
    type_sql(cx, handle, &view, "SELECT 'mine';");
    // Windows는 대소문자만 다른 경로도 같은 파일이다.
    let same = if cfg!(windows) {
        files.path().join("A.SQL")
    } else {
        path.clone()
    };

    press(cx, handle, "ctrl-s");
    answer_save(cx, &same);
    let_settle(cx);

    let error = shown(cx, handle, "editor-file-error").unwrap_or_default();
    assert!(
        error.contains("다른 탭에서 연 파일입니다. 다른 이름을 선택하세요"),
        "{error}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"SELECT 1;\r\n");
    assert_eq!(tab_labels(cx, &view).len(), 2);
    assert_eq!(editor_text(cx, &view), "SELECT 'mine';");

    // 다른 이름으로는 저장하고 알림을 지운다. 자기 파일로 다시 저장하는 것은 막지 않는다.
    let other = files.path().join("other.sql");
    for _ in 0..2 {
        press(cx, handle, "ctrl-shift-s");
        answer_save(cx, &other);
        settle(cx, |cx| {
            file_label(cx, handle).as_deref() == Some("other.sql")
        });
        assert_eq!(shown(cx, handle, "editor-file-error"), None);
    }
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "SELECT 'mine';");
}

#[gpui_kit::test]
fn close_discard_reopens_saved_file_next_time(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_and_modify(cx, handle, &view, &path);

    assert!(!request_close(cx, handle));
    assert!(exists(cx, handle, "unsaved-discard"));
    click(cx, handle, "unsaved-discard");
    settle(cx, window_closed);

    // 앞 창의 화면을 놓아야 작업 공간 잠금이 풀린다(실제 앱은 프로세스가 끝난다). 놓은 엔티티는 효과를
    // 처리할 때 정리된다.
    drop(view);
    cx.update(|_| {});

    let (handle, view) = open_fixture(cx, &fixture);
    assert_eq!(editor_text(cx, &view), "SELECT 1;\n");
    assert_eq!(file_label(cx, handle).as_deref(), Some("a.sql"));
    assert_eq!(std::fs::read(&path).unwrap(), b"SELECT 1;\r\n");
}

/// 닫기 차례(#35): 바뀐 파일을 먼저 묻고, [저장 안 함] 뒤에 커밋하지 않은 트랜잭션을 묻는다. [롤백하고 닫기]로
/// 닫힌다.
#[gpui_kit::test]
fn close_asks_file_then_transaction(cx: &mut TestAppContext) {
    let (handle, view, _, _fixture) = connected(cx);
    let (_files, path) = user_files();
    open_file(
        cx,
        handle,
        &view,
        &path,
        "SELECT 1;
",
    );
    // 에디터 글이 `begin`으로 바뀌므로 파일과 달라진다.
    run_sql(cx, handle, &view, "begin");

    assert!(!request_close(cx, handle));
    assert!(exists(cx, handle, "unsaved-discard"));
    assert!(!exists(cx, handle, "losing-confirm"));
    click(cx, handle, "unsaved-discard");
    settle(cx, |cx| exists(cx, handle, "losing-confirm"));
    assert!(!window_closed(cx));

    click(cx, handle, "losing-confirm");
    settle(cx, window_closed);
}

#[gpui_kit::test]
fn ctrl_s_from_results_saves(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, view) = open_fixture(cx, &fixture);
    // 저장된 연결이 없으면 결과 자리에 첫 화면의 안내가 있다(#146).
    add_connection(cx, handle, &view, "로컬 PG", "pw");
    type_sql(cx, handle, &view, "SELECT 1;");
    select_shown(cx, handle, &view, |_, _| {});
    assert!(!editor_focused(cx, handle, &view));

    press(cx, handle, "ctrl-s");

    assert!(cx.did_prompt_for_new_path());
}

#[gpui_kit::test]
fn ctrl_n_in_connection_dialog_does_nothing(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, view) = open_fixture(cx, &fixture);
    type_sql(cx, handle, &view, "SELECT 1;");
    let _form = open_form(cx, handle, &view, "conn-new");

    press(cx, handle, "ctrl-n");

    assert_eq!(editor_text(cx, &view), "SELECT 1;");
    assert_eq!(tab_labels(cx, &view).len(), 1);
    // 대화상자를 닫으면 같은 키가 듣는다(대화상자 문맥이라 듣지 않았다는 것을 확인한다).
    press(cx, handle, "escape");
    settle(cx, |cx| !exists(cx, handle, "conn-form-save"));
    press(cx, handle, "ctrl-n");
    assert_eq!(tab_labels(cx, &view).len(), 2);
}

#[gpui_kit::test]
fn closing_unpreserved_untitled_text_asks(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    // 다른 창이 작업 공간을 잡고 있어 이 창은 보존하지 않는다.
    let _other = dadb_config::lock_workspace(fixture.dir.path()).unwrap();
    let (handle, view) = open_fixture(cx, &fixture);
    type_sql(cx, handle, &view, "SELECT 'long work';");

    assert!(!request_close(cx, handle));

    assert!(exists(cx, handle, "unsaved-save"));
    click(cx, handle, "unsaved-cancel");
    let_settle(cx);
    assert!(!window_closed(cx));
    assert_eq!(editor_text(cx, &view), "SELECT 'long work';");
}

#[gpui_kit::test]
fn ctrl_s_works_after_focus_is_lost(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, view) = open_fixture(cx, &fixture);
    type_sql(cx, handle, &view, "SELECT 1;");
    cx.update_window(handle, |_, window, cx| {
        window.blur(cx);
        window.render_frame(cx);
    })
    .unwrap();

    press(cx, handle, "ctrl-s");

    assert!(cx.did_prompt_for_new_path());
}

#[gpui_kit::test]
fn ctrl_s_works_after_focused_result_tab_is_replaced(cx: &mut TestAppContext) {
    let (handle, view, _, _fixture) = connected(cx);
    run_all_statements(cx, handle, &view, "fake rows 10; fake rows 5");
    // 앞 결과 탭의 표에 포커스를 준 채 다시 실행하면 그 표가 없어져 포커스가 사라진다.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("result-tabs").click(0usize, cx);
    })
    .unwrap();
    select_shown(cx, handle, &view, |_, _| {});
    assert!(!editor_focused(cx, handle, &view));
    press_and_settle(cx, handle, &view, &["ctrl-enter"]);

    press(cx, handle, "ctrl-s");

    assert!(cx.did_prompt_for_new_path());
}

// ---- #81 최근 파일

/// 작업 공간의 최근 파일 목록.
fn recent(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<PathBuf> {
    cx.update(|cx| view.read(cx).workspace.read(cx).recent_files().to_vec())
}

/// 연 파일은 최근 목록 맨 앞에 남고 설정 폴더에도 쓴다. 이미 열린 파일을 다시 열어도 앞으로 온다.
#[gpui_kit::test]
fn opened_files_become_recent(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (files, a) = user_files();
    let b = files.path().join("b.sql");
    std::fs::write(&b, "SELECT 2;\r\n").unwrap();
    let (handle, view) = open_fixture(cx, &fixture);

    open_file(cx, handle, &view, &a, "SELECT 1;\n");
    open_file(cx, handle, &view, &b, "SELECT 2;\n");

    assert_eq!(recent(cx, &view), [b.clone(), a.clone()]);
    settle(cx, |_| {
        dadb_config::read_recent_files(fixture.dir.path())
            .files
            .paths()
            == [b.clone(), a.clone()]
    });

    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |view, cx| view.open_path(a.clone(), window, cx));
    })
    .unwrap();
    let_settle(cx);
    assert_eq!(recent(cx, &view), [a.clone(), b.clone()]);
    assert_eq!(file_label(cx, handle).as_deref(), Some("a.sql"));
}

/// 최근 목록의 없는 파일을 고르면 열지 못한다고 알리고 목록에서 뺀다.
#[gpui_kit::test]
fn missing_recent_file_is_removed(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (files, a) = user_files();
    let gone = files.path().join("gone.sql");
    let mut listed = dadb_config::RecentFiles::default();
    listed.touch(&a);
    listed.touch(&gone);
    dadb_config::write_recent_files(fixture.dir.path(), &listed).unwrap();
    let (handle, view) = open_fixture(cx, &fixture);
    settle(cx, |cx| recent(cx, &view).len() == 2);

    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |view, cx| view.open_path(gone.clone(), window, cx));
    })
    .unwrap();

    settle(cx, |cx| {
        shown(cx, handle, "editor-file-error").is_some_and(|text| text.contains("gone.sql"))
    });
    assert_eq!(recent(cx, &view), std::slice::from_ref(&a));
    settle(cx, |_| {
        dadb_config::read_recent_files(fixture.dir.path())
            .files
            .paths()
            == [a.clone()]
    });
}

// ---- #81 끌어다 놓기와 전체 실행

/// 창 가운데에 `paths`를 끌어다 놓는다.
fn drop_paths(cx: &mut TestAppContext, handle: AnyWindowHandle, paths: Vec<PathBuf>) {
    let mut vcx = VisualTestContext::from_window(handle, cx);
    let position = point(px(800.), px(500.));
    vcx.simulate_event(FileDropEvent::Entered {
        position,
        paths: ExternalPaths(paths.into()),
    });
    vcx.simulate_event(FileDropEvent::Submit { position });
    vcx.run_until_parked();
}

/// 끌어다 놓은 파일들은 차례로 열린다. 폴더는 열지 않고 알린다.
#[gpui_kit::test]
fn dropped_files_open_in_tabs(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (files, a) = user_files();
    let b = files.path().join("b.sql");
    std::fs::write(&b, "SELECT 2;\r\n").unwrap();
    let (handle, view) = open_fixture(cx, &fixture);

    drop_paths(cx, handle, vec![a.clone(), b.clone()]);

    settle(cx, |cx| tab_labels(cx, &view) == ["a.sql", "b.sql"]);
    drop_paths(cx, handle, vec![files.path().to_owned()]);
    settle(cx, |cx| {
        shown(cx, handle, "editor-file-error")
            .is_some_and(|text| text.contains("폴더는 열 수 없습니다"))
    });
    assert_eq!(tab_labels(cx, &view), ["a.sql", "b.sql"]);
}

/// Alt+X는 커서와 상관없이 에디터 글 전체의 문장을 보낸다.
#[gpui_kit::test]
fn alt_x_runs_whole_script(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    type_sql(cx, handle, &view, "fake update;\nselect fake rows 2;");
    press(cx, handle, "ctrl-home");

    press(cx, handle, "alt-x");

    settle(cx, |_| executed(&state).len() >= 2);
    assert_eq!(executed(&state), ["fake update", "select fake rows 2"]);
}

/// Alt+X도 실행 전 확인을 거친다(WHERE 없는 DELETE).
#[gpui_kit::test]
fn alt_x_still_asks_before_risky_sql(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    type_sql(
        cx,
        handle,
        &view,
        "select fake rows 1;\nDELETE FROM orders;",
    );
    press(cx, handle, "ctrl-home");

    press(cx, handle, "alt-x");

    wait_shown(cx, handle, "risk-run");
    assert_eq!(executed(&state), [] as [String; 0]);
}

// ---- #81 다른 프로그램의 변경

/// 다른 프로그램으로 갔다가 창으로 돌아온다(창 활성화).
fn come_back(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.deactivate_window();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
}

/// 에디터 위 줄의 알림에 `part`가 보일 때까지 기다린다.
fn wait_file_notice(cx: &mut TestAppContext, handle: AnyWindowHandle, part: &str) {
    settle(cx, |cx| {
        shown(cx, handle, "editor-file-error").is_some_and(|text| text.contains(part))
    });
}

/// 고친 내용이 없는 탭은 다른 프로그램이 파일을 바꾼 뒤 창으로 돌아오면 새 글로 바뀌고 알린다.
#[gpui_kit::test]
fn clean_tab_reloads_when_window_comes_back(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_file(cx, handle, &view, &path, "SELECT 1;\n");

    std::fs::write(&path, "SELECT 'other';\r\n").unwrap();
    come_back(cx, handle);

    settle(cx, |cx| editor_text(cx, &view) == "SELECT 'other';\n");
    wait_file_notice(cx, handle, "다시 읽었습니다");
    assert_eq!(file_label(cx, handle).as_deref(), Some("a.sql"));
    assert!(!exists(cx, handle, "file-reload"));
}

/// 탭을 고를 때도 그 탭의 파일을 본다.
#[gpui_kit::test]
fn selecting_tab_reloads_changed_file(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (files, a) = user_files();
    let b = files.path().join("b.sql");
    std::fs::write(&b, "SELECT 'b';").unwrap();
    let (handle, view) = open_fixture(cx, &fixture);
    open_file(cx, handle, &view, &a, "SELECT 1;\n");
    open_file(cx, handle, &view, &b, "SELECT 'b';");

    std::fs::write(&a, "SELECT 'other';\r\n").unwrap();
    press(cx, handle, "ctrl-shift-tab");

    settle(cx, |cx| editor_text(cx, &view) == "SELECT 'other';\n");
    assert_eq!(tab_labels(cx, &view), ["a.sql", "b.sql"]);
}

/// 고친 내용이 있는 탭은 글을 그대로 두고 알린다. `다시 읽기`를 누르면 고친 내용을 버리고 파일을 읽는다.
#[gpui_kit::test]
fn modified_tab_waits_for_reload_button(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_and_modify(cx, handle, &view, &path);

    std::fs::write(&path, "SELECT 'other';\r\n").unwrap();
    come_back(cx, handle);

    wait_file_notice(cx, handle, "다른 프로그램이 파일을 바꿨습니다");
    assert_eq!(editor_text(cx, &view), "SELECT 'changed';");
    assert_eq!(file_label(cx, handle).as_deref(), Some("a.sql ●"));

    click(cx, handle, "file-reload");

    settle(cx, |cx| editor_text(cx, &view) == "SELECT 'other';\n");
    assert_eq!(file_label(cx, handle).as_deref(), Some("a.sql"));
    assert!(!exists(cx, handle, "file-reload"));
    assert_eq!(shown(cx, handle, "editor-file-error"), None);
}

/// 우리가 저장한 파일은 다른 프로그램의 변경으로 보지 않는다. 저장 뒤 더 고친 탭도 알리지 않는다.
#[gpui_kit::test]
fn own_save_is_not_reported(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_and_modify(cx, handle, &view, &path);
    press(cx, handle, "ctrl-s");
    settle(cx, |cx| file_label(cx, handle).as_deref() == Some("a.sql"));
    type_sql(cx, handle, &view, "SELECT 'more';");

    come_back(cx, handle);
    let_settle(cx);

    assert_eq!(shown(cx, handle, "editor-file-error"), None);
    assert!(!exists(cx, handle, "file-reload"));
    assert_eq!(editor_text(cx, &view), "SELECT 'more';");
    assert_eq!(file_label(cx, handle).as_deref(), Some("a.sql ●"));
}

/// 파일이 없어지면 알리고 바뀐 것으로 둔다(닫을 때 묻는다).
#[gpui_kit::test]
fn missing_file_is_reported(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_file(cx, handle, &view, &path, "SELECT 1;\n");

    std::fs::remove_file(&path).unwrap();
    come_back(cx, handle);

    wait_file_notice(cx, handle, "파일이 없어졌습니다");
    assert_eq!(file_label(cx, handle).as_deref(), Some("a.sql ●"));
    assert_eq!(editor_text(cx, &view), "SELECT 1;\n");

    // 파일이 다른 글로 돌아오면 고친 탭처럼 알린다(꺼졌던 드라이브, 다시 받은 파일).
    std::fs::write(&path, "SELECT 'back';\r\n").unwrap();
    come_back(cx, handle);
    wait_file_notice(cx, handle, "다른 프로그램이 파일을 바꿨습니다");
    assert!(exists(cx, handle, "file-reload"));
    assert_eq!(editor_text(cx, &view), "SELECT 1;\n");
}

/// 사용자 파일 스레드를 `release`를 보낼 때까지 붙잡는다.
fn hold_files(cx: &mut TestAppContext, view: &Entity<MainView>) -> std::sync::mpsc::Sender<()> {
    let files = cx
        .update(|cx| view.read(cx).workspace.read(cx).files_worker())
        .unwrap();
    let (release, held) = std::sync::mpsc::channel::<()>();
    drop(files.run(move || {
        held.recv().ok();
    }));
    release
}

fn checks_in_flight(cx: &mut TestAppContext, view: &Entity<MainView>) -> usize {
    cx.update(|cx| view.read(cx).workspace.read(cx).checks_in_flight())
}

fn check_jobs(cx: &mut TestAppContext, view: &Entity<MainView>) -> usize {
    cx.update(|cx| view.read(cx).workspace.read(cx).check_jobs())
}

/// 파일을 보는 동안 친 글은 다시 읽기로 사라지지 않는다. 볼 때는 고친 내용이 없었어도 고친 탭으로 알린다.
#[gpui_kit::test]
fn typing_while_checking_keeps_typed_text(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_file(cx, handle, &view, &path, "SELECT 1;\n");
    let release = hold_files(cx, &view);
    std::fs::write(&path, "SELECT 'other';\r\n").unwrap();
    come_back(cx, handle);

    type_sql(cx, handle, &view, "SELECT 'typed';");
    release.send(()).unwrap();

    wait_file_notice(cx, handle, "다른 프로그램이 파일을 바꿨습니다");
    assert_eq!(editor_text(cx, &view), "SELECT 'typed';");
    assert!(exists(cx, handle, "file-reload"));
}

/// 파일 스레드가 막혀 있으면 창을 오가거나 탭을 골라도 같은 탭을 또 보내지 않는다(#81 최종 검토).
#[gpui_kit::test]
fn checks_do_not_pile_up_behind_slow_files(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (files, a) = user_files();
    let b = files.path().join("b.sql");
    std::fs::write(&b, "SELECT 'b';").unwrap();
    let (handle, view) = open_fixture(cx, &fixture);
    open_file(cx, handle, &view, &a, "SELECT 1;\n");
    open_file(cx, handle, &view, &b, "SELECT 'b';");
    settle(cx, |cx| checks_in_flight(cx, &view) == 0);
    let release = hold_files(cx, &view);
    let before = check_jobs(cx, &view);

    for _ in 0..3 {
        come_back(cx, handle);
    }
    press(cx, handle, "ctrl-shift-tab");

    // 처음 돌아올 때 두 탭을 한 일로 보냈고, 그 뒤로는 보내지 않았다.
    assert_eq!(check_jobs(cx, &view) - before, 1);
    assert_eq!(checks_in_flight(cx, &view), 2);
    release.send(()).unwrap();
    settle(cx, |cx| checks_in_flight(cx, &view) == 0);
    // 끝나면 다시 볼 수 있다.
    come_back(cx, handle);
    assert_eq!(check_jobs(cx, &view) - before, 2);
}

/// 다른 이름으로 저장해도 연 인코딩(CP949)으로 쓴다.
#[gpui_kit::test]
fn save_as_keeps_cp949(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("k.sql");
    let (bytes, _, _) = encoding_rs::EUC_KR.encode("SELECT '한글';");
    std::fs::write(&path, &bytes).unwrap();
    let (handle, view) = open_fixture(cx, &fixture);
    open_file(cx, handle, &view, &path, "SELECT '한글';");
    type_sql(cx, handle, &view, "SELECT '두번째';");

    press(cx, handle, "ctrl-shift-s");
    let copy = files.path().join("copy.sql");
    answer_save(cx, &copy);

    settle(cx, |cx| {
        file_label(cx, handle).as_deref() == Some("copy.sql")
    });
    let (expected, _, _) = encoding_rs::EUC_KR.encode("SELECT '두번째';");
    assert_eq!(std::fs::read(&copy).unwrap(), expected.as_ref());
    assert_eq!(std::fs::read(&path).unwrap(), bytes.as_ref());
}

// ---- #118 바깥에서 바뀐 파일 덮어쓰기 막기

/// 다른 프로그램이 쓴 글.
const THEIRS: &str = "SELECT 'other program';";
/// 덮어쓸지 묻는 창의 단추들.
const OVERWRITE_BUTTONS: [&str; 4] = [
    "overwrite-cancel",
    "overwrite-reload",
    "overwrite-save-as",
    "overwrite-run",
];

/// `path`를 열어 고친 뒤, 창이 앞에 있는 동안 다른 프로그램이 그 파일을 바꾸고, Ctrl+S로 저장해 묻는 창을 띄운다.
fn save_over_change(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    path: &Path,
) {
    open_and_modify(cx, handle, view, path);
    std::fs::write(path, THEIRS).unwrap();
    press(cx, handle, "ctrl-s");
    settle(cx, |cx| exists(cx, handle, "overwrite-run"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), THEIRS);
}

/// 저장하기 전에 다른 프로그램이 바꾼 파일은 쓰지 않고 묻는다. 취소하면 두 글이 모두 남고, 다시 저장하면 또 묻는다.
#[gpui_kit::test]
fn save_asks_before_overwriting_outside_change(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    save_over_change(cx, handle, &view, &path);
    assert!(
        shown(cx, handle, "overwrite-text").is_some_and(|text| text.contains("a.sql")),
        "어느 파일인지 보인다"
    );

    click(cx, handle, "overwrite-cancel");
    let_settle(cx);

    assert_eq!(std::fs::read_to_string(&path).unwrap(), THEIRS);
    assert_eq!(editor_text(cx, &view), "SELECT 'changed';");
    assert_eq!(file_label(cx, handle).as_deref(), Some("a.sql ●"));
    wait_file_notice(cx, handle, "저장하지 않았습니다");
    assert!(exists(cx, handle, "file-reload"));

    press(cx, handle, "ctrl-s");
    settle(cx, |cx| exists(cx, handle, "overwrite-run"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), THEIRS);
}

#[gpui_kit::test]
fn overwrite_writes_tab_text(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    save_over_change(cx, handle, &view, &path);

    click(cx, handle, "overwrite-run");

    settle(cx, |cx| file_label(cx, handle).as_deref() == Some("a.sql"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 'changed';");
    assert_eq!(shown(cx, handle, "editor-file-error"), None);
    assert!(!exists(cx, handle, "file-reload"));
    // 우리가 쓴 뒤에는 묻지 않고 저장한다.
    type_sql(cx, handle, &view, "SELECT 'again';");
    press(cx, handle, "ctrl-s");
    settle(cx, |cx| file_label(cx, handle).as_deref() == Some("a.sql"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 'again';");
}

#[gpui_kit::test]
fn overwrite_reload_takes_their_text(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    save_over_change(cx, handle, &view, &path);

    click(cx, handle, "overwrite-reload");

    settle(cx, |cx| editor_text(cx, &view) == THEIRS);
    assert_eq!(file_label(cx, handle).as_deref(), Some("a.sql"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), THEIRS);
    assert!(editor_focused(cx, handle, &view));
}

#[gpui_kit::test]
fn overwrite_save_as_keeps_both(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    save_over_change(cx, handle, &view, &path);

    click(cx, handle, "overwrite-save-as");
    assert!(cx.did_prompt_for_new_path());
    let copy = files.path().join("mine.sql");
    answer_save(cx, &copy);

    settle(cx, |cx| {
        file_label(cx, handle).as_deref() == Some("mine.sql")
    });
    assert_eq!(
        std::fs::read_to_string(&copy).unwrap().trim_end(),
        "SELECT 'changed';"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), THEIRS);
}

/// 바뀌었다고 알린 뒤에 저장해도 묻는다. 알림을 보지 못했을 수 있다.
#[gpui_kit::test]
fn save_after_notice_still_asks(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_and_modify(cx, handle, &view, &path);
    std::fs::write(&path, THEIRS).unwrap();
    come_back(cx, handle);
    wait_file_notice(cx, handle, "다른 프로그램이 파일을 바꿨습니다");

    press(cx, handle, "ctrl-s");

    settle(cx, |cx| exists(cx, handle, "overwrite-run"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), THEIRS);
}

/// 묻는 사이 파일이 또 바뀌면 [덮어쓰기]를 눌러도 쓰지 않고 다시 묻는다.
#[gpui_kit::test]
fn overwrite_asks_again_when_file_changes_meanwhile(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    save_over_change(cx, handle, &view, &path);
    std::fs::write(&path, "SELECT 'third text here';").unwrap();

    click(cx, handle, "overwrite-run");

    settle(cx, |cx| exists(cx, handle, "overwrite-run"));
    let_settle(cx);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "SELECT 'third text here';"
    );
    click(cx, handle, "overwrite-run");
    settle(cx, |cx| file_label(cx, handle).as_deref() == Some("a.sql"));
}

/// 저장을 두 번 눌러도 묻는 창은 하나다.
#[gpui_kit::test]
fn two_saves_ask_once(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_and_modify(cx, handle, &view, &path);
    std::fs::write(&path, THEIRS).unwrap();
    let release = hold_files(cx, &view);
    press(cx, handle, "ctrl-s");
    press(cx, handle, "ctrl-s");
    release.send(()).unwrap();
    settle(cx, |cx| exists(cx, handle, "overwrite-cancel"));
    let_settle(cx);

    click(cx, handle, "overwrite-cancel");
    let_settle(cx);

    assert!(!exists(cx, handle, "overwrite-cancel"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), THEIRS);
}

/// 없어진 파일은 묻지 않고 다시 만든다.
#[gpui_kit::test]
fn save_recreates_missing_file_without_asking(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_and_modify(cx, handle, &view, &path);
    std::fs::remove_file(&path).unwrap();

    press(cx, handle, "ctrl-s");

    settle(cx, |cx| file_label(cx, handle).as_deref() == Some("a.sql"));
    assert!(!exists(cx, handle, "overwrite-run"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 'changed';");
}

/// 묻는 창은 단추에서 친 Enter로 아무 일도 하지 않는다.
#[gpui_kit::test]
fn keys_keep_overwrite_dialog(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    save_over_change(cx, handle, &view, &path);

    assert_keys_keep_dialog(cx, handle, &OVERWRITE_BUTTONS);

    assert_eq!(std::fs::read_to_string(&path).unwrap(), THEIRS);
    assert_eq!(editor_text(cx, &view), "SELECT 'changed';");
}

/// 탭 닫기의 [저장]도 묻는다. 취소하면 탭이 남고, 덮어쓰면 탭이 닫힌다.
#[gpui_kit::test]
fn closing_tab_asks_before_overwriting(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (_files, path) = user_files();
    let (handle, view) = open_fixture(cx, &fixture);
    open_and_modify(cx, handle, &view, &path);
    std::fs::write(&path, THEIRS).unwrap();

    press(cx, handle, "ctrl-w");
    click(cx, handle, "unsaved-save");
    settle(cx, |cx| exists(cx, handle, "overwrite-cancel"));
    click(cx, handle, "overwrite-cancel");
    let_settle(cx);
    assert_eq!(tab_labels(cx, &view), ["a.sql ●"]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), THEIRS);

    press(cx, handle, "ctrl-w");
    click(cx, handle, "unsaved-save");
    settle(cx, |cx| exists(cx, handle, "overwrite-run"));
    click(cx, handle, "overwrite-run");
    settle(cx, |cx| tab_labels(cx, &view) == ["새 SQL 1"]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 'changed';");
}

/// 창 닫기에서 탭 둘이 모두 바깥에서 바뀌었으면 하나씩 묻는다. 도중에 다시 읽으면 창이 남고, 둘 다 덮어쓰면 닫힌다.
#[gpui_kit::test]
fn closing_window_asks_for_each_changed_file(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (files, a) = user_files();
    let b = files.path().join("b.sql");
    std::fs::write(&b, "SELECT 'b';").unwrap();
    let (handle, view) = open_fixture(cx, &fixture);
    open_and_modify(cx, handle, &view, &a);
    open_file(cx, handle, &view, &b, "SELECT 'b';");
    type_sql(cx, handle, &view, "SELECT 'b changed';");
    for path in [&a, &b] {
        std::fs::write(path, THEIRS).unwrap();
    }

    assert!(!request_close(cx, handle));
    click(cx, handle, "unsaved-save");
    settle(cx, |cx| exists(cx, handle, "overwrite-reload"));
    click(cx, handle, "overwrite-reload");
    // 다시 읽은 탭을 고르고 닫기를 멈춘다.
    settle(cx, |cx| editor_text(cx, &view) == THEIRS);
    assert!(!window_closed(cx));
    assert_eq!(tab_labels(cx, &view), ["a.sql", "b.sql ●"]);

    type_sql(cx, handle, &view, "SELECT 'changed';");
    std::fs::write(&a, "SELECT 'once more';").unwrap();
    assert!(!request_close(cx, handle));
    for expected in ["a.sql", "b.sql"] {
        settle(cx, |cx| {
            shown(cx, handle, "unsaved-text").is_some_and(|text| text.contains(expected))
        });
        click(cx, handle, "unsaved-save");
        settle(cx, |cx| {
            shown(cx, handle, "overwrite-text").is_some_and(|text| text.contains(expected))
        });
        assert!(!window_closed(cx));
        click(cx, handle, "overwrite-run");
    }
    settle(cx, window_closed);
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "SELECT 'changed';");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "SELECT 'b changed';");
}
