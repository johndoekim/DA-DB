//! 서버에서 필터(#159): 받은 행에 건 조건을 원래 문장을 감싼 `WHERE`로 옮겨 DB가 모든 행에서 찾게 한다. 서버에 건 조건은
//! 칩으로 남고, 빼면 그 조건 없이 다시 실행한다.

use std::sync::atomic::Ordering;

use dadb_core::{ColumnKind, FilterOp, RowFilter};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::{
    QueryState, click, click_sort, connected, editor_text, executed, exists, live_cell,
    query_state, row_count, run_sql, settle, settled, shown, tab_labels,
};
use crate::fake_driver::FakeState;
use crate::fake_result::fake_columns;
use crate::main_view::MainView;
use crate::result_panel::ShownTab;

const ROWS: &str = "select fake rows 2500";

/// `id` 열(0번) 조건.
pub(super) fn id(op: FilterOp, operand: &str) -> RowFilter {
    RowFilter::new(0, op, operand, ColumnKind::Int).expect("수 조건이다")
}

/// 보이는 탭의 받은 행에 조건을 건다.
pub(super) fn filter(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    filters: Vec<RowFilter>,
) {
    cx.update(|cx| {
        let results = view.read(cx).results(cx).clone();
        results.update(cx, |panel, cx| panel.set_filters(filters, cx));
    });
    cx.run_until_parked();
    render(cx, handle);
}

fn render(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("창이 열려 있다");
}

/// `button`을 누르고, 문장을 보내 첫 응답을 받을 때까지 돌린다. 보낸 글을 돌려준다.
pub(super) fn sends(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    state: &FakeState,
    button: impl Into<gpui_kit::ElementId>,
) -> String {
    let sent = executed(state).len();
    render(cx, handle);
    click(cx, handle, button);
    settle(cx, |cx| {
        render(cx, handle);
        executed(state).len() > sent && settled(&query_state(cx, view))
    });
    executed(state).last().cloned().unwrap_or_default()
}

fn server_chips(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Vec<String> {
    (0usize..)
        .map_while(|ix| shown(cx, handle, ("server-chip-text", ix)))
        .collect()
}

fn button_label(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    render(cx, handle);
    cx.update_window(handle, |_, window, _| {
        window
            .try_find("server-view")
            .and_then(|button| button.label().map(str::to_owned))
    })
    .expect("창이 열려 있다")
}

#[gpui_kit::test]
fn filter_runs_on_all_rows_and_comes_off_by_chip(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    assert!(!exists(cx, handle, "server-view"), "건 것이 없으면 없다");

    // 첫 묶음(1,000행)만 받았다. 받지 않은 행은 앱 안의 필터가 보지 못한다.
    filter(cx, handle, &view, vec![id(FilterOp::LessOrEqual, "1200")]);
    assert_eq!(button_label(cx, handle).as_deref(), Some("서버에서 필터"));
    let sql = sends(cx, handle, &view, &state, "server-view");

    assert_eq!(
        sql,
        format!("SELECT * FROM (\n{ROWS}\n) AS dadb_result WHERE dadb_result.id <= 1200")
    );
    assert_eq!(server_chips(cx, handle), ["서버 · id ≤ 1200"]);
    assert_eq!(
        shown(cx, handle, "tab-status").as_deref(),
        Some("서버에서 필터했습니다")
    );
    assert!(
        !exists(cx, handle, "server-view"),
        "서버에서 받은 결과에는 아직 건 것이 없다"
    );
    assert!(!exists(cx, handle, "filter-value"), "칩만 보인다");
    assert!(exists(cx, handle, "filter-open"));
    assert_eq!(editor_text(cx, &view), ROWS, "에디터 글은 그대로다");
    assert_eq!(tab_labels(cx, &view), ["1: select fake rows 2500"]);

    // 서버에 건 조건에 더 건다. 정렬도 함께 보낸다.
    filter(cx, handle, &view, vec![id(FilterOp::LessOrEqual, "7")]);
    click_sort(cx, handle, 0); // 내림차순
    assert_eq!(
        button_label(cx, handle).as_deref(),
        Some("서버에서 정렬·필터")
    );
    let sql = sends(cx, handle, &view, &state, "server-view");
    assert_eq!(
        sql,
        format!(
            "SELECT * FROM (\n{ROWS}\n) AS dadb_result WHERE dadb_result.id <= 1200 \
             AND dadb_result.id <= 7 ORDER BY 1 DESC"
        )
    );
    assert_eq!(row_count(cx, &view), 7);
    assert_eq!(live_cell(cx, &view, 0, 0).as_deref(), Some("7"));
    assert_eq!(
        server_chips(cx, handle),
        ["서버 · id ≤ 1200", "서버 · id ≤ 7"]
    );
    assert_eq!(
        shown(cx, handle, "tab-status").as_deref(),
        Some("서버에서 필터하고 정렬했습니다(id 내림차순)")
    );

    // 받은 행을 다시 정렬해도 서버가 거른 결과라는 안내는 남는다.
    click_sort(cx, handle, 0);
    assert_eq!(
        shown(cx, handle, "tab-status").as_deref(),
        Some("서버에서 필터했습니다")
    );

    let sql = sends(cx, handle, &view, &state, ("server-chip-remove", 1usize));
    assert_eq!(
        sql,
        format!(
            "SELECT * FROM (\n{ROWS}\n) AS dadb_result WHERE dadb_result.id <= 1200 ORDER BY 1 DESC"
        )
    );
    let sql = sends(cx, handle, &view, &state, ("server-chip-remove", 0usize));
    assert_eq!(
        sql,
        format!("SELECT * FROM (\n{ROWS}\n) AS dadb_result ORDER BY 1 DESC")
    );
    assert_eq!(server_chips(cx, handle), [""; 0]);
}

/// 마지막 조건을 빼면 원래 문장을 그대로 실행한다. 에디터에서 다시 실행하면 서버에 건 조건이 풀린다.
#[gpui_kit::test]
fn original_statement_returns_when_nothing_is_left(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    filter(cx, handle, &view, vec![id(FilterOp::LessOrEqual, "5")]);
    sends(cx, handle, &view, &state, "server-view");

    let sql = sends(cx, handle, &view, &state, ("server-chip-remove", 0usize));
    assert_eq!(sql, ROWS);
    assert_eq!(shown(cx, handle, "tab-status"), None);

    filter(cx, handle, &view, vec![id(FilterOp::LessOrEqual, "5")]);
    sends(cx, handle, &view, &state, "server-view");
    run_sql(cx, handle, &view, ROWS);
    assert_eq!(server_chips(cx, handle), [""; 0]);
}

/// 글자 조건은 DB의 규칙으로 견준다고 알린다.
#[gpui_kit::test]
fn text_condition_tells_that_the_database_decides(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    let email =
        RowFilter::new(3, FilterOp::Contains, "user1", ColumnKind::Text).expect("글자 조건이다");
    filter(cx, handle, &view, vec![email]);

    let sql = sends(cx, handle, &view, &state, "server-view");
    assert!(
        sql.ends_with(" WHERE STRPOS(LOWER(dadb_result.email), LOWER('user1')) > 0"),
        "{sql}"
    );
    assert_eq!(
        shown(cx, handle, "tab-status").as_deref(),
        Some("서버에서 필터했습니다 · 글자와 날짜는 DB 규칙으로 비교합니다")
    );
}

/// 옮길 수 없는 조건이면 실행하지 않고 까닭을 알린다. 건 조건은 그대로다.
#[gpui_kit::test]
fn condition_that_cannot_move_says_why(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    let columns = fake_columns();
    let zoned = columns
        .iter()
        .position(|column| column.kind == ColumnKind::TimestampTz)
        .expect("시간대가 있는 열");
    let name = &columns[zoned].name;
    let contains = RowFilter::new(zoned, FilterOp::Contains, "20", ColumnKind::TimestampTz)
        .expect("만들 수 있다");
    filter(cx, handle, &view, vec![contains]);
    let sent = executed(&state).len();

    click(cx, handle, "server-view");
    cx.run_until_parked();

    assert_eq!(executed(&state).len(), sent);
    assert_eq!(
        shown(cx, handle, "result-notice"),
        Some(format!(
            "시간대가 있는 {name} 열은 서버에서 날짜로만 필터할 수 있습니다(예: ≥ 2026-12-26)"
        ))
    );
    assert!(exists(cx, handle, ("filter-chip-text", 0usize)));
}

/// 서버가 거절하면 에러를 보인다. 칩은 남아 조건을 뺄 수 있다.
#[gpui_kit::test]
fn refused_filter_can_be_taken_off(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    filter(cx, handle, &view, vec![id(FilterOp::LessOrEqual, "5")]);
    state.refuse_server_view.store(true, Ordering::SeqCst);

    sends(cx, handle, &view, &state, "server-view");
    assert!(
        matches!(query_state(cx, &view), QueryState::Failed { .. }),
        "{:?}",
        query_state(cx, &view)
    );
    assert_eq!(server_chips(cx, handle), ["서버 · id ≤ 5"]);

    let sql = sends(cx, handle, &view, &state, ("server-chip-remove", 0usize));
    assert_eq!(sql, ROWS);
    assert_eq!(row_count(cx, &view), 1_000);
}

/// 감쌀 수 없는 문장에는 단추가 없다.
#[gpui_kit::test]
fn button_is_offered_only_for_wrappable_statements(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 2500");
    filter(cx, handle, &view, vec![id(FilterOp::LessOrEqual, "5")]);
    assert!(!exists(cx, handle, "server-view"));
}

/// 고정 탭에도 서버가 거른 결과라는 안내가 남는다. 칩은 다시 실행할 수 있는 마지막 결과에만 있다.
#[gpui_kit::test]
fn pinned_result_keeps_the_note(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    filter(cx, handle, &view, vec![id(FilterOp::LessOrEqual, "5")]);
    sends(cx, handle, &view, &state, "server-view");

    click(cx, handle, "pin-tab");
    cx.run_until_parked();

    let shown_tab = cx.update(|cx| view.read(cx).results(cx).read(cx).shown_tab());
    assert_eq!(shown_tab, ShownTab::Pinned(0));
    let status = shown(cx, handle, "tab-status").unwrap_or_default();
    assert!(status.ends_with(" · 서버에서 필터했습니다"), "{status}");
    assert_eq!(server_chips(cx, handle), [""; 0]);
}
