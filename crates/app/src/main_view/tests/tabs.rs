//! 에디터 탭(#61): 탭 줄, 단축키, 탭 닫기와 묻기, 탭마다 글과 결과.

use std::path::Path;
use std::sync::atomic::Ordering;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::workspace::{open_fixture, prepare};
use super::{
    button_label, click, connected, editor_focused, editor_text, executed, exists, let_settle,
    press, query_state, request_close, run_sql, settle, shown, start_write_sleep, type_and_run,
    type_sql, wait_executing, wait_shown, window_closed,
};
use crate::main_view::MainView;
use crate::query_state::QueryState;

/// 탭 줄의 이름들(순서대로).
fn labels(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<String> {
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

/// 고른 탭의 이름.
fn active(cx: &mut TestAppContext, view: &Entity<MainView>) -> String {
    cx.update(|cx| view.read(cx).workspace.read(cx).active_label())
}

/// 탭 줄의 `index`번째 탭을 누른다.
fn click_tab(cx: &mut TestAppContext, handle: AnyWindowHandle, index: usize) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("editor-tabs").click(index, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// 새 탭 셋(`새 SQL 1~3`)을 만들고 탭마다 다른 글을 쓴다.
fn three_tabs(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
    type_sql(cx, handle, view, "SELECT 1;");
    press(cx, handle, "ctrl-t");
    type_sql(cx, handle, view, "SELECT 2;");
    press(cx, handle, "ctrl-t");
    type_sql(cx, handle, view, "SELECT 3;");
}

#[gpui_kit::test]
fn tab_bar_shows_and_selects_tabs(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, view) = open_fixture(cx, &fixture);
    assert!(exists(cx, handle, ("tab-close", 0usize)));
    three_tabs(cx, handle, &view);
    assert_eq!(labels(cx, &view), ["새 SQL 1", "새 SQL 2", "새 SQL 3"]);
    assert_eq!(active(cx, &view), "새 SQL 3");

    click_tab(cx, handle, 0);

    assert_eq!(active(cx, &view), "새 SQL 1");
    assert_eq!(editor_text(cx, &view), "SELECT 1;");
    assert!(editor_focused(cx, handle, &view));
    // 에디터 위 줄도 고른 탭을 따른다.
    assert_eq!(
        shown(cx, handle, "editor-file").as_deref(),
        Some("새 SQL 1")
    );
}

#[gpui_kit::test]
fn plus_button_opens_new_tab(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, view) = open_fixture(cx, &fixture);

    click(cx, handle, "tab-new");
    cx.run_until_parked();

    assert_eq!(labels(cx, &view), ["새 SQL 1", "새 SQL 2"]);
    assert_eq!(active(cx, &view), "새 SQL 2");
    assert!(editor_focused(cx, handle, &view));
}

#[gpui_kit::test]
fn shortcuts_step_and_move_tabs(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, view) = open_fixture(cx, &fixture);
    three_tabs(cx, handle, &view);

    // 끝에서 다음 탭은 처음 탭이다.
    press(cx, handle, "ctrl-tab");
    assert_eq!(active(cx, &view), "새 SQL 1");
    press(cx, handle, "ctrl-shift-tab");
    assert_eq!(active(cx, &view), "새 SQL 3");
    press(cx, handle, "ctrl-pageup");
    assert_eq!(active(cx, &view), "새 SQL 2");
    press(cx, handle, "ctrl-pagedown");
    assert_eq!(active(cx, &view), "새 SQL 3");

    press(cx, handle, "ctrl-shift-pageup");
    assert_eq!(labels(cx, &view), ["새 SQL 1", "새 SQL 3", "새 SQL 2"]);
    press(cx, handle, "ctrl-shift-pageup");
    press(cx, handle, "ctrl-shift-pageup");
    assert_eq!(labels(cx, &view), ["새 SQL 3", "새 SQL 1", "새 SQL 2"]);
    press(cx, handle, "ctrl-shift-pagedown");
    assert_eq!(labels(cx, &view), ["새 SQL 1", "새 SQL 3", "새 SQL 2"]);
    assert_eq!(active(cx, &view), "새 SQL 3");
    assert_eq!(editor_text(cx, &view), "SELECT 3;");
}

#[gpui_kit::test]
fn dragging_tab_onto_another_moves_it(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, view) = open_fixture(cx, &fixture);
    three_tabs(cx, handle, &view);

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("editor-tabs").drag_to(0usize, 2usize, cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert_eq!(labels(cx, &view), ["새 SQL 2", "새 SQL 3", "새 SQL 1"]);
    assert_eq!(active(cx, &view), "새 SQL 3");
}

#[gpui_kit::test]
fn closing_empty_tab_does_not_ask(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, view) = open_fixture(cx, &fixture);
    type_sql(cx, handle, &view, "SELECT 1;");
    press(cx, handle, "ctrl-t");

    press(cx, handle, "ctrl-w");

    assert!(!exists(cx, handle, "unsaved-save"));
    assert_eq!(labels(cx, &view), ["새 SQL 1"]);
    assert_eq!(editor_text(cx, &view), "SELECT 1;");
    assert!(editor_focused(cx, handle, &view));
}

#[gpui_kit::test]
fn closing_tab_with_text_asks(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, view) = open_fixture(cx, &fixture);
    type_sql(cx, handle, &view, "SELECT 1;");
    press(cx, handle, "ctrl-t");
    type_sql(cx, handle, &view, "SELECT 2;");

    // [취소]는 그대로 둔다.
    press(cx, handle, "ctrl-w");
    assert!(exists(cx, handle, "unsaved-save"));
    click(cx, handle, "unsaved-cancel");
    let_settle(cx);
    assert_eq!(labels(cx, &view), ["새 SQL 1", "새 SQL 2"]);

    // 닫기 단추도 같은 확인을 거친다. [저장 안 함]은 닫는다. 오른쪽 탭이 없어 왼쪽 탭을 고른다.
    click(cx, handle, ("tab-close", 1usize));
    assert!(exists(cx, handle, "unsaved-discard"));
    click(cx, handle, "unsaved-discard");
    let_settle(cx);
    assert_eq!(labels(cx, &view), ["새 SQL 1"]);
    assert_eq!(editor_text(cx, &view), "SELECT 1;");
}

#[gpui_kit::test]
fn closing_last_tab_leaves_empty_tab(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, view) = open_fixture(cx, &fixture);
    type_sql(cx, handle, &view, "SELECT 1;");

    press(cx, handle, "ctrl-w");
    click(cx, handle, "unsaved-discard");
    let_settle(cx);

    assert_eq!(labels(cx, &view), ["새 SQL 1"]);
    assert_eq!(editor_text(cx, &view), "");
}

#[gpui_kit::test]
fn closing_modified_file_tab_saves_first(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("a.sql");
    std::fs::write(&path, "SELECT 1;").unwrap();
    let (handle, view) = open_fixture(cx, &fixture);
    open_path(cx, handle, &view, &path);
    type_sql(cx, handle, &view, "SELECT 2;");
    press(cx, handle, "ctrl-t");
    press(cx, handle, "ctrl-shift-tab");
    assert_eq!(active(cx, &view), "a.sql ●");

    press(cx, handle, "ctrl-w");
    click(cx, handle, "unsaved-save");
    settle(cx, |cx| labels(cx, &view) == ["새 SQL 1"]);

    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 2;");
}

/// 탭마다 결과 패널이 따로다. 다른 탭으로 옮겨도 실행한 탭의 결과가 남는다.
#[gpui_kit::test]
fn each_tab_keeps_its_results(cx: &mut TestAppContext) {
    let (handle, view, _state, _fixture) = connected(cx);
    run_sql(cx, handle, &view, "select fake rows 10");
    let first = query_state(cx, &view);
    assert!(matches!(first, QueryState::Done { rows: 10 }), "{first:?}");

    press(cx, handle, "ctrl-t");
    assert_eq!(query_state(cx, &view), QueryState::Idle);
    press(cx, handle, "ctrl-shift-tab");

    assert_eq!(query_state(cx, &view), first);
}

/// 창을 닫을 때 바뀐 파일 탭마다 차례로 하나씩 묻는다. [저장]은 저장하고 다음 탭으로, [저장 안 함]은 그 탭의
/// 바뀐 내용을 버린다(50-14).
#[gpui_kit::test]
fn window_close_asks_each_modified_file_in_turn(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let files = tempfile::tempdir().unwrap();
    let (a, b) = (files.path().join("a.sql"), files.path().join("b.sql"));
    std::fs::write(&a, "SELECT 'a';").unwrap();
    std::fs::write(&b, "SELECT 'b';").unwrap();
    let (handle, view) = open_fixture(cx, &fixture);
    open_path(cx, handle, &view, &a);
    type_sql(cx, handle, &view, "SELECT 'a2';");
    open_path(cx, handle, &view, &b);
    type_sql(cx, handle, &view, "SELECT 'b2';");
    assert_eq!(labels(cx, &view), ["a.sql ●", "b.sql ●"]);

    assert!(!request_close(cx, handle));
    wait_shown(cx, handle, "unsaved-text");
    assert_eq!(
        shown(cx, handle, "unsaved-text").as_deref(),
        Some("\"a.sql\"의 변경을 저장하지 않았다")
    );
    click(cx, handle, "unsaved-save");
    settle(cx, |cx| {
        shown(cx, handle, "unsaved-text").as_deref() == Some("\"b.sql\"의 변경을 저장하지 않았다")
    });
    click(cx, handle, "unsaved-discard");
    settle(cx, window_closed);

    assert_eq!(std::fs::read_to_string(&a).unwrap(), "SELECT 'a2';");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "SELECT 'b';");
}

/// 열기 창 없이 `path`를 열고(작업 공간에 바로) 그 파일의 탭이 앞에 올 때까지 기다린다.
fn open_path(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    path: &Path,
) {
    cx.update_window(handle, |_, window, cx| {
        let workspace = view.read(cx).workspace.clone();
        workspace.update(cx, |workspace, cx| {
            workspace.open(path.to_owned(), window, cx);
        });
    })
    .unwrap();
    settle(cx, |cx| {
        cx.update(|cx| {
            view.read(cx)
                .workspace
                .read(cx)
                .active_file()
                .path
                .as_deref()
                == Some(path)
        })
    });
}

/// 다른 탭이 첫 응답을 기다리는 중이면 실행하지 않고 이 탭에 알린다. 그 탭의 실행은 그대로다.
#[gpui_kit::test]
fn run_is_refused_while_another_tab_is_running(cx: &mut TestAppContext) {
    let (handle, view, state, _fixture) = connected(cx);
    type_and_run(cx, handle, &view, "select fake sleep");
    wait_executing(&state, "select fake sleep");
    press(cx, handle, "ctrl-t");

    type_and_run(cx, handle, &view, "select fake rows 10");
    let_settle(cx);

    assert_eq!(query_state(cx, &view), QueryState::Idle);
    let notice = shown(cx, handle, "result-notice").unwrap_or_default();
    assert!(notice.contains("새 SQL 1 탭이 실행 중"), "{notice}");
    assert_eq!(executed(&state), ["select fake sleep"]);
    assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    press(cx, handle, "ctrl-shift-tab");
    assert!(matches!(query_state(cx, &view), QueryState::Running { .. }));
}

/// 다른 탭이 결과를 열어 두기만 했으면 그 결과를 닫고 실행한다. 닫힌 탭에는 받은 행이 남고 이유가 보인다.
/// 트랜잭션 밖의 읽기라서 세션이 닫기 규칙으로 취소를 한 번 보낸다(#63).
#[gpui_kit::test]
fn run_closes_result_left_open_in_another_tab(cx: &mut TestAppContext) {
    let (handle, view, state, _fixture) = connected(cx);
    run_sql(cx, handle, &view, "select fake rows 3000");
    assert!(matches!(
        query_state(cx, &view),
        QueryState::Streaming { more: true, .. }
    ));
    press(cx, handle, "ctrl-t");

    run_sql(cx, handle, &view, "select fake rows 10");

    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
    press(cx, handle, "ctrl-shift-tab");
    assert_eq!(
        query_state(cx, &view),
        QueryState::Closed { received: 1000 }
    );
    let notice = shown(cx, handle, "result-notice").unwrap_or_default();
    assert!(notice.contains("다른 탭에서 실행해"), "{notice}");
    assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
}

/// 실행하고 바로 다른 탭으로 옮겨도 결과는 실행한 탭에 채워진다(최종 검토 I2).
#[gpui_kit::test]
fn results_arrive_in_the_tab_that_ran(cx: &mut TestAppContext) {
    let (handle, view, _state, _fixture) = connected(cx);
    type_and_run(cx, handle, &view, "select fake slow rows 10");
    press(cx, handle, "ctrl-t");
    assert_eq!(query_state(cx, &view), QueryState::Idle);

    press(cx, handle, "ctrl-shift-tab");
    settle(cx, |cx| {
        matches!(query_state(cx, &view), QueryState::Done { .. })
    });
    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
    press(cx, handle, "ctrl-tab");
    assert_eq!(query_state(cx, &view), QueryState::Idle);
}

/// 실행 중인 탭을 닫으면 취소를 보내고, 그 실행의 늦은 이벤트는 남은 탭에 붙지 않는다.
#[gpui_kit::test]
fn closing_running_tab_cancels_and_drops_late_events(cx: &mut TestAppContext) {
    let (handle, view, state, _fixture) = connected(cx);
    press(cx, handle, "ctrl-t");
    type_and_run(cx, handle, &view, "select fake sleep");
    wait_executing(&state, "select fake sleep");

    press(cx, handle, "ctrl-w");
    click(cx, handle, "unsaved-discard");
    let_settle(cx);

    assert_eq!(labels(cx, &view), ["새 SQL 1"]);
    settle(cx, |_| state.cancels.load(Ordering::SeqCst) == 1);
    let_settle(cx);
    assert_eq!(query_state(cx, &view), QueryState::Idle);
}

/// 실행 중인 쓰기를 든 탭을 닫으면 취소할지 묻는다. [닫지 않음]은 그대로 두고 쓰기를 멈추지 않는다.
#[gpui_kit::test]
fn closing_tab_with_running_write_asks(cx: &mut TestAppContext) {
    let (handle, view, state, _fixture) = connected(cx);
    press(cx, handle, "ctrl-t");
    start_write_sleep(cx, handle, &view, &state);

    press(cx, handle, "ctrl-w");
    click(cx, handle, "unsaved-discard");
    wait_shown(cx, handle, "losing-confirm");
    assert_eq!(
        button_label(cx, handle, "losing-confirm").as_deref(),
        Some("취소하고 탭 닫기")
    );
    click(cx, handle, "losing-keep");
    let_settle(cx);
    assert_eq!(labels(cx, &view), ["새 SQL 1", "새 SQL 2"]);
    assert_eq!(state.cancels.load(Ordering::SeqCst), 0);

    press(cx, handle, "ctrl-w");
    click(cx, handle, "unsaved-discard");
    wait_shown(cx, handle, "losing-confirm");
    click(cx, handle, "losing-confirm");
    let_settle(cx);
    assert_eq!(labels(cx, &view), ["새 SQL 1"]);
    settle(cx, |_| state.cancels.load(Ordering::SeqCst) == 1);
}

/// 닫기를 두 번 눌러도 묻는 창은 하나다(22-5, 50-13).
#[gpui_kit::test]
fn second_close_request_does_not_stack_dialogs(cx: &mut TestAppContext) {
    let (handle, view, state, _fixture) = connected(cx);
    start_write_sleep(cx, handle, &view, &state);

    assert!(!request_close(cx, handle));
    wait_shown(cx, handle, "losing-confirm");
    assert!(!request_close(cx, handle));
    let_settle(cx);

    let count = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.find_all("losing-confirm").len()
        })
        .unwrap();
    assert_eq!(count, 1);
}
