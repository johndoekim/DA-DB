//! 서버에서 정렬(#82): 받은 행으로 정렬한 마지막 결과를, 원래 문장을 감싸 DB가 정렬한 행으로 다시 받는다. 실행 전
//! 확인은 에디터 실행과 같고, 에디터 글과 커서는 그대로다.

use std::sync::atomic::Ordering;

use gpui_kit::component::table::ColumnSort;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::{
    QueryState, add_marked_connection, click, click_sort, connect_item, connected, editor_text,
    executed, exists, live_cell, open_main_view, query_state, run_all_statements, run_sql, settle,
    settled, shown, tab_labels,
};
use crate::fake_driver::FakeState;
use crate::main_view::MainView;

/// 감쌀 수 있는 가짜 결과(`id`는 행 번호 + 1).
const ROWS: &str = "select fake rows 2500";

pub(super) fn wrapped(base: &str, order: &str) -> String {
    format!("SELECT * FROM (\n{base}\n) AS dadb_result ORDER BY {order}")
}

/// `서버에서 정렬`을 누르고, 감싼 글을 보내 첫 응답을 받을 때까지 돌린다.
pub(super) fn server_sort(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    state: &FakeState,
) {
    let sent = executed(state).len();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("창이 열려 있다");
    click(cx, handle, "server-view");
    settle(cx, |cx| {
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .expect("창이 열려 있다");
        executed(state).len() > sent && settled(&query_state(cx, view))
    });
}

fn editor_cursor(cx: &mut TestAppContext, view: &Entity<MainView>) -> (u32, u32) {
    cx.update(|cx| view.read(cx).editor(cx).read(cx).cursor(cx))
}

#[gpui_kit::test]
fn server_sort_reruns_wrapped_statement(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    assert!(!exists(cx, handle, "server-view"), "정렬하지 않으면 없다");

    click_sort(cx, handle, 0); // 내림차순
    assert!(exists(cx, handle, "server-view"));
    server_sort(cx, handle, &view, &state);

    assert_eq!(executed(&state).last(), Some(&wrapped(ROWS, "1 DESC")));
    assert_eq!(live_cell(cx, &view, 0, 0).as_deref(), Some("2500"));
    assert_eq!(
        shown(cx, handle, "tab-status").as_deref(),
        Some("서버에서 정렬했습니다(id 내림차순)")
    );
    assert!(
        !exists(cx, handle, "server-view"),
        "서버에서 받은 결과는 아직 정렬하지 않았다"
    );
    assert_eq!(editor_text(cx, &view), ROWS, "에디터 글은 그대로다");
    assert_eq!(
        tab_labels(cx, &view),
        ["1: select fake rows 2500"],
        "탭 이름은 감싼 글이 아니라 원래 문장이다"
    );

    // 다시 정렬해 서버에 맡기면 감싼 글이 아니라 원래 문장을 감싼다.
    click_sort(cx, handle, 2); // 내림차순
    click_sort(cx, handle, 2); // 오름차순
    server_sort(cx, handle, &view, &state);
    assert_eq!(executed(&state).last(), Some(&wrapped(ROWS, "3 ASC")));
    let notice = shown(cx, handle, "tab-status").unwrap_or_default();
    assert!(
        notice.starts_with("서버에서 정렬했습니다(") && notice.ends_with(" 오름차순)"),
        "{notice}"
    );
}

/// 열을 옮긴 뒤에도 보이는 열이 아니라 결과 열 번호로 감싼다.
#[gpui_kit::test]
fn server_sort_uses_result_column_after_move(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    cx.update(|cx| {
        let table = view.read(cx).results(cx).read(cx).table().clone();
        table.update(cx, |table, cx| {
            // `id`(결과 0열)를 보이는 2열로 옮기고 그 열로 정렬한다.
            let delegate = table.delegate_mut();
            delegate.reorder_column(0, 2);
            delegate.apply_sort(2, ColumnSort::Ascending);
            table.refresh(cx);
        });
    });
    cx.run_until_parked();

    server_sort(cx, handle, &view, &state);
    assert_eq!(executed(&state).last(), Some(&wrapped(ROWS, "1 ASC")));
    assert_eq!(
        live_cell(cx, &view, 0, 2).as_deref(),
        Some("1"),
        "옮긴 자리는 서버에서 정렬한 뒤에도 남는다"
    );
}

/// 감쌀 수 없는 문장(`SELECT`로 시작하지 않음)과 앞 문장 탭에는 단추가 없다.
#[gpui_kit::test]
fn server_sort_is_offered_only_for_wrappable_last_result(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 2500");
    click_sort(cx, handle, 0);
    assert!(!exists(cx, handle, "server-view"));

    run_all_statements(cx, handle, &view, "select fake rows 5; select fake rows 7");
    click_sort(cx, handle, 0);
    assert!(exists(cx, handle, "server-view"));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("result-tabs").click(0usize, cx);
    })
    .expect("창이 열려 있다");
    click_sort(cx, handle, 0);
    assert!(!exists(cx, handle, "server-view"), "앞 문장 탭");
}

/// 읽기 전용 연결에서도 된다(감싼 글은 읽기다).
#[gpui_kit::test]
fn read_only_connection_sorts_on_server(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    add_marked_connection(cx, handle, &view, "읽기 PG", false, true);
    connect_item(cx, handle, &view, &state, 0);
    run_sql(cx, handle, &view, ROWS);
    click_sort(cx, handle, 0);

    server_sort(cx, handle, &view, &state);
    assert_eq!(executed(&state).last(), Some(&wrapped(ROWS, "1 DESC")));
    assert_eq!(live_cell(cx, &view, 0, 0).as_deref(), Some("2500"));
}

/// 감싼 글이 실패하면 상태 줄에 알리고, 에러 위치로 에디터 커서를 옮기지 않는다(위치는 감싼 글의 위치다).
#[gpui_kit::test]
fn failed_server_sort_keeps_editor_cursor(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    let cursor = editor_cursor(cx, &view);
    click_sort(cx, handle, 0);
    state.refuse_server_view.store(true, Ordering::SeqCst);

    server_sort(cx, handle, &view, &state);
    assert!(
        matches!(query_state(cx, &view), QueryState::Failed { .. }),
        "{:?}",
        query_state(cx, &view)
    );
    assert_eq!(editor_cursor(cx, &view), cursor);
}
