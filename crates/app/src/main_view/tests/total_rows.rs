//! 다 받지 않은 결과의 전체 행 수(#160): 트리 연결에서 세고, 보던 결과는 그대로 두고, 취소와 새 실행이 거두고, 다른 것을 셀
//! 수 있으면 세지 않는다.

use std::sync::atomic::Ordering;

use dadb_core::FilterOp;
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

use super::server_filter::{filter, id, sends};
use super::{
    button_label, click, connect_item, connected, executed, exists, press, query_state, render,
    row_count, run_sql, select_shown, settle, shown, type_and_run, wait_notice, wait_shown,
};
use crate::fake_driver::FakeState;
use crate::main_view::MainView;
use crate::query_state::QueryState;

const ROWS: &str = "select fake rows 2500";
const CALL: &str = "count:select fake rows 2500";
#[cfg(target_os = "macos")]
const LAST_ROW: &str = "cmd-down";
#[cfg(not(target_os = "macos"))]
const LAST_ROW: &str = "ctrl-end";

/// 센 글들.
fn counts(state: &FakeState) -> Vec<String> {
    executed(state)
        .into_iter()
        .filter(|sql| sql.contains("COUNT"))
        .collect()
}

fn calls(state: &FakeState) -> usize {
    let calls = state.catalog_calls.lock().expect("기록을 읽는다");
    calls.iter().filter(|call| *call == CALL).count()
}

/// 탭 안내가 `text`가 될 때까지 기다린다.
fn wait_status(cx: &mut TestAppContext, handle: AnyWindowHandle, text: &str) {
    settle(cx, |cx| {
        shown(cx, handle, "tab-status").as_deref() == Some(text)
    });
}

/// 붙잡힌 채로 세기 시작했다.
fn start_held(cx: &mut TestAppContext, handle: AnyWindowHandle, state: &FakeState) {
    state.hold_catalog_calls.store(true, Ordering::SeqCst);
    click(cx, handle, "total-count");
    settle(cx, |_| calls(state) == 1);
    wait_status(cx, handle, "전체 행 수를 세는 중…");
}

fn wait_cancelled(cx: &mut TestAppContext, state: &FakeState) {
    settle(cx, |_| state.catalog_cancels.load(Ordering::SeqCst) == 1);
    state.release_catalog_calls();
}

fn streaming(cx: &mut TestAppContext, view: &Entity<MainView>) -> bool {
    matches!(
        query_state(cx, view),
        QueryState::Streaming { more: true, .. }
    )
}

/// 마지막 행으로 가서 다음 묶음을 받는다.
fn fetch_more(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
    let before = row_count(cx, view);
    select_shown(cx, handle, view, |table, cx| {
        table.set_selected_cell(0, 0, cx);
    });
    press(cx, handle, LAST_ROW);
    settle(cx, |cx| {
        render(cx, handle);
        row_count(cx, view) > before
    });
}

#[gpui_kit::test]
fn counts_all_rows_and_keeps_the_open_result(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "select fake rows 10");
    assert!(!exists(cx, handle, "total-count"), "다 받았으면 없다");

    run_sql(cx, handle, &view, ROWS);
    assert_eq!(
        button_label(cx, handle, "total-count").as_deref(),
        Some("전체 행 수")
    );
    click(cx, handle, "total-count");

    wait_status(cx, handle, "전체 2,500행");
    assert_eq!(
        counts(&state),
        [format!("SELECT COUNT(*) FROM (\n{ROWS}\n) AS dadb_result")]
    );
    assert!(!exists(cx, handle, "total-count"), "센 것을 또 세지 않는다");
    assert!(streaming(cx, &view), "보던 결과는 열린 채다");
    fetch_more(cx, handle, &view);

    run_sql(cx, handle, &view, ROWS);
    assert_eq!(shown(cx, handle, "tab-status"), None, "새 결과는 모른다");
    assert!(exists(cx, handle, "total-count"));
}

#[gpui_kit::test]
fn server_filter_is_counted_too(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    filter(cx, handle, &view, vec![id(FilterOp::LessOrEqual, "1200")]);
    sends(cx, handle, &view, &state, "server-view");

    click(cx, handle, "total-count");

    wait_status(cx, handle, "서버에서 필터했습니다 · 전체 1,200행");
    assert_eq!(
        counts(&state),
        [format!(
            "SELECT COUNT(*) FROM (\n{ROWS}\n) AS dadb_result WHERE dadb_result.id <= 1200"
        )]
    );
}

#[gpui_kit::test]
fn result_grows_while_counting_and_cancel_stops_it(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    start_held(cx, handle, &state);

    fetch_more(cx, handle, &view);
    assert_eq!(
        button_label(cx, handle, "total-cancel").as_deref(),
        Some("세기 취소")
    );
    click(cx, handle, "total-cancel");

    wait_cancelled(cx, &state);
    assert!(exists(cx, handle, "total-count"), "다시 셀 수 있다");
    assert_eq!(shown(cx, handle, "tab-status"), None);
    assert_eq!(
        state.cancels.load(Ordering::SeqCst),
        0,
        "에디터 연결은 취소하지 않는다"
    );
}

#[gpui_kit::test]
fn new_run_withdraws_the_count(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    start_held(cx, handle, &state);

    type_and_run(cx, handle, &view, "select fake rows 3000");

    wait_cancelled(cx, &state);
    settle(cx, |cx| streaming(cx, &view));
    assert_eq!(shown(cx, handle, "tab-status"), None);
}

#[gpui_kit::test]
fn closing_the_tab_withdraws_the_count(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    start_held(cx, handle, &state);

    click(cx, handle, ("tab-close", 0usize));
    wait_shown(cx, handle, "unsaved-discard");
    click(cx, handle, "unsaved-discard");

    settle(cx, |cx| {
        render(cx, handle);
        state.catalog_cancels.load(Ordering::SeqCst) == 1
    });
    state.release_catalog_calls();
}

#[gpui_kit::test]
fn changed_session_is_not_counted_until_reconnected(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    // 가짜 서버는 모르는 문장이라 에러를 준다. 실제로 바뀌었는지는 앱이 알 수 없어 바뀐 것으로 본다.
    run_sql(cx, handle, &view, "set search_path to audit");
    run_sql(cx, handle, &view, ROWS);

    click(cx, handle, "total-count");

    let notice = wait_notice(cx, handle);
    assert!(notice.starts_with("이 연결에서 세션 설정이나"), "{notice}");
    assert_eq!(counts(&state), [""; 0]);

    connect_item(cx, handle, &view, &state, 0);
    run_sql(cx, handle, &view, ROWS);
    click(cx, handle, "total-count");
    wait_status(cx, handle, "전체 2,500행");
}

#[gpui_kit::test]
fn open_transaction_is_told_with_the_count(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "begin");
    run_sql(cx, handle, &view, ROWS);

    click(cx, handle, "total-count");

    wait_status(cx, handle, "전체 2,500행(커밋하지 않은 변경 제외)");
}

#[gpui_kit::test]
fn failed_count_shows_the_server_message(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    state
        .fail_catalog_calls
        .lock()
        .expect("기록을 잡는다")
        .push(CALL.to_owned());

    click(cx, handle, "total-count");

    let notice = wait_notice(cx, handle);
    assert!(
        notice.starts_with("전체 행 수를 세지 못했습니다: permission denied (fake)"),
        "{notice}"
    );
    assert!(exists(cx, handle, "total-count"), "다시 셀 수 있다");
    assert!(streaming(cx, &view));
}
