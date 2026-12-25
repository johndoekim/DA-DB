//! 문장 하나가 결과를 여럿 낼 때(#76, SQL Server의 묶음과 프로시저, `CALL`): 결과마다 탭이 생기고 이름은
//! `문장-결과`다. 마지막 결과만 세션과 이어져 있고, 앞 결과는 받은 행을 모두 든다.

use std::sync::atomic::Ordering;

use dadb_config::HistoryResult;
use gpui_kit::component::table::TableSelection;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::{
    CHUNK_ROWS, QueryState, ShownTab, click, click_sort, clipboard, connected, csv_ids, executed,
    exists, export_to, ids, press, press_and_settle, query_state, render, row_count, run_all,
    run_all_statements, run_sql, scroll_live_to, select_shown, settle, shown, shown_tab,
    status_line, status_line_raw, tab_labels, type_and_run, type_sql, wait_notice,
};
use crate::main_view::MainView;
use crate::query_state::EXPORT_REST_CLOSED_TEXT;
use crate::result_budget::ResultBudget;

pub(super) fn select_tab(cx: &mut TestAppContext, handle: AnyWindowHandle, ix: usize) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("result-tabs").click(ix, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// 탭 이름의 번호(`:` 앞).
fn tab_numbers(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<String> {
    tab_labels(cx, view)
        .iter()
        .map(|label| label.split(": ").next().unwrap_or_default().to_owned())
        .collect()
}

/// 보이는 탭의 행 수.
fn visible_rows(cx: &mut TestAppContext, view: &Entity<MainView>) -> usize {
    cx.update(|cx| {
        let table = view.read(cx).results(cx).read(cx).shown_table().clone();
        table.read(cx).delegate().visible_rows()
    })
}

/// 첫 결과를 받고 다음 결과를 기다리는 데까지 돌린다.
fn run_until_waiting(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    sql: &str,
) {
    type_and_run(cx, handle, view, sql);
    settle(cx, |cx| {
        matches!(query_state(cx, view), QueryState::AwaitingNext { .. })
    });
}

#[gpui_kit::test]
fn every_result_of_a_statement_gets_a_tab(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);

    run_sql(
        cx,
        handle,
        &view,
        "fake results rows 3 | done | rows 0 | rows 5",
    );

    assert_eq!(tab_numbers(cx, &view), ["1-1", "1-2", "1-3"]);
    assert_eq!(shown_tab(cx, &view), ShownTab::Live);
    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 5 });
    assert_eq!(status_line(cx, handle).as_deref(), Some("5행 × 20열"));
    for (tab, rows) in [(0, 3), (1, 0), (2, 5)] {
        select_tab(cx, handle, tab);
        assert_eq!(visible_rows(cx, &view), rows, "{tab}번째 탭");
    }
    select_tab(cx, handle, 0);
    assert_eq!(
        shown(cx, handle, "tab-status").as_deref(),
        Some("3행 × 20열")
    );
}

/// 앞 문장이 결과를 여럿 내도 탭이 실행한 순서로 놓이고, 결과가 하나인 문장은 이름이 그대로다.
#[gpui_kit::test]
fn tabs_keep_execution_order_across_statements(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);

    run_all_statements(
        cx,
        handle,
        &view,
        "fake results rows 1 | rows 1500; fake rows 3; fake results rows 4 | rows 5",
    );

    assert_eq!(tab_numbers(cx, &view), ["1-1", "1-2", "2", "3-1", "3-2"]);
    assert_eq!(visible_rows(cx, &view), 5);
    for (tab, rows) in [(0, 1), (1, CHUNK_ROWS), (2, 3), (3, 4)] {
        select_tab(cx, handle, tab);
        assert_eq!(visible_rows(cx, &view), rows, "{tab}번째 탭");
    }

    run_sql(cx, handle, &view, "fake rows 7");
    assert_eq!(tab_labels(cx, &view), ["1: fake rows 7"]);
}

/// 다음 결과를 기다리는 동안 상태 줄이 알리고, 취소하면 받은 결과는 남는다.
#[gpui_kit::test]
fn waiting_for_next_result_shows_and_cancels(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    let sql = "fake results rows 3 | wait | rows 5";

    run_until_waiting(cx, handle, &view, sql);
    assert_eq!(
        status_line(cx, handle).as_deref(),
        Some("3행 받음. 문장의 나머지를 실행 중…")
    );
    assert_eq!(row_count(cx, &view), 3);
    state.release.notify_one();
    settle(cx, |cx| {
        query_state(cx, &view) == QueryState::Done { rows: 5 }
    });
    assert_eq!(tab_labels(cx, &view).len(), 2);

    run_until_waiting(cx, handle, &view, sql);
    click(cx, handle, "cancel-query");
    settle(cx, |cx| {
        query_state(cx, &view) == QueryState::Cancelled { received: 3 }
    });
    assert_eq!(row_count(cx, &view), 3);
}

/// 뒤 결과에서 실패해도 앞 결과는 탭에 남는다.
#[gpui_kit::test]
fn failure_after_first_result_keeps_rows(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);

    run_sql(cx, handle, &view, "fake results rows 3 | rows 4 | error");

    assert!(matches!(query_state(cx, &view), QueryState::Failed { .. }));
    assert_eq!(tab_labels(cx, &view).len(), 2);
    assert_eq!(row_count(cx, &view), 4);
    select_tab(cx, handle, 0);
    assert_eq!(visible_rows(cx, &view), 3);
}

/// 스크롤해서 첫 결과의 끝에 닿으면 다음 결과가 열려도 보던 결과에 머문다. 정렬과 스크롤 자리도 그대로다.
#[gpui_kit::test]
fn scrolling_into_next_result_stays_on_current(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake results rows 1500 | rows 2");
    assert_eq!(tab_labels(cx, &view).len(), 1);

    scroll_live_to(cx, handle, &view, CHUNK_ROWS - 1);
    settle(cx, |cx| {
        query_state(cx, &view) == QueryState::Done { rows: 2 }
    });

    assert_eq!(shown_tab(cx, &view), ShownTab::Earlier(0));
    assert_eq!(visible_rows(cx, &view), 1_500);
    assert_eq!(
        shown(cx, handle, "tab-status").as_deref(),
        Some("1,500행 × 20열")
    );
    select_tab(cx, handle, 1);
    assert_eq!(visible_rows(cx, &view), 2);
}

/// 앞 결과 탭에서 복사, 정렬, 내보내기, 고정이 된다.
#[gpui_kit::test]
fn earlier_result_is_still_usable(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake results rows 3 | rows 5");
    select_tab(cx, handle, 0);

    click_sort(cx, handle, 0); // 내림차순
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(0, 0, cx);
    });
    press(cx, handle, "ctrl-c");
    assert_eq!(clipboard(cx).as_deref(), Some("3"));

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.csv");
    export_to(cx, handle, &path);
    settle(cx, |_| path.exists());
    assert_eq!(csv_ids(&path), ids([3, 2, 1].into_iter()));

    click(cx, handle, "pin-tab");
    cx.run_until_parked();
    assert_eq!(
        tab_labels(cx, &view)[0],
        "고정 1: fake results rows 3 | rows 5"
    );
    assert_eq!(visible_rows(cx, &view), 3);
}

/// 뒤 결과를 보고 있으면 다시 실행하는 길(서버에서 정렬, 다시 실행해 내보내기)을 주지 않는다. 다시 실행하면 첫 결과가
/// 온다.
#[gpui_kit::test]
fn later_result_is_not_run_again(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);

    run_sql(cx, handle, &view, "select fake results rows 3 | rows 5");
    click_sort(cx, handle, 0);
    assert!(!exists(cx, handle, "server-sort"));

    click(cx, handle, "export-open");
    cx.run_until_parked();
    assert!(exists(cx, handle, "export-format"));
    assert!(!exists(cx, handle, "export-scope"));
}

/// 뒤 결과도 스크롤하면 이어 받고, 받은 만큼 결과 메모리에 센다. 앞 실행에서 스크롤했어도 새 결과를 보인다.
#[gpui_kit::test]
fn later_result_loads_more_and_is_counted(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    let budget = cx.update(ResultBudget::global);
    run_sql(cx, handle, &view, "fake rows 3");
    let three = budget.used();
    run_sql(cx, handle, &view, "fake rows 5");
    let five = budget.used();

    run_sql(cx, handle, &view, "fake results rows 3 | rows 1500");
    assert_eq!(row_count(cx, &view), CHUNK_ROWS);
    scroll_live_to(cx, handle, &view, CHUNK_ROWS - 1);
    settle(cx, |cx| {
        query_state(cx, &view) == QueryState::Done { rows: 1_500 }
    });
    assert_eq!(row_count(cx, &view), 1_500);

    run_sql(cx, handle, &view, "fake results rows 3 | rows 5");
    assert_eq!(budget.used(), three + five);
    assert_eq!(shown_tab(cx, &view), ShownTab::Live);
}

/// 끝까지 받는 실행(측정 모드)은 뒤 결과도 끝까지 받는다.
#[gpui_kit::test]
fn fetching_all_covers_every_result(cx: &mut TestAppContext) {
    let (_, view, _, _fx) = connected(cx);

    run_all(cx, &view, "fake results rows 1500 | rows 2500");

    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 2_500 });
}

/// 열린 첫 결과를 내보내면 파일에는 그 결과만 남기고 문장을 닫는다. 다음 실행은 그대로 된다.
#[gpui_kit::test]
fn exporting_open_result_closes_the_rest(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake results rows 1500 | rows 2");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.csv");

    export_to(cx, handle, &path);
    settle(cx, |cx| {
        render(cx, handle);
        path.exists() && !query_state(cx, &view).is_busy()
    });

    assert_eq!(csv_ids(&path), ids(1..=1_500));
    assert_eq!(tab_labels(cx, &view).len(), 1);
    assert_eq!(wait_notice(cx, handle), EXPORT_REST_CLOSED_TEXT.get());
    run_sql(cx, handle, &view, "fake rows 4");
    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 4 });
    assert_eq!(executed(&state).len(), 2);
}

/// 열린 결과를 다 내보내면 뒤에 열린 결과나 아직 도는 문장을 서버에 남겨 두지 않고 닫는다. 읽기 문장이라 취소한다. 연결은
/// 바로 다음 실행을 받는다.
#[gpui_kit::test]
fn exported_statement_does_not_stay_open(cx: &mut TestAppContext) {
    export_closes_the_rest(cx, "rows 1500");
}

/// 아직 도는 문장도 마찬가지다.
#[gpui_kit::test]
fn exported_statement_stops_when_still_running(cx: &mut TestAppContext) {
    export_closes_the_rest(cx, "wait | rows 3");
}

fn export_closes_the_rest(cx: &mut TestAppContext, rest: &str) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(
        cx,
        handle,
        &view,
        &format!("select fake results rows 1500 | {rest}"),
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.csv");

    export_to(cx, handle, &path);

    settle(cx, |cx| {
        render(cx, handle);
        path.exists() && state.cancels.load(Ordering::SeqCst) == 1
    });
    assert_eq!(csv_ids(&path), ids(1..=1_500));
    run_sql(cx, handle, &view, "fake rows 2");
    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 2 });
}

/// 다 받은 결과는 문장의 나머지를 기다리는 동안 내보내도 다 내보낸 것이다.
#[gpui_kit::test]
fn received_result_exports_as_complete_while_waiting(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_until_waiting(cx, handle, &view, "fake results rows 3 | wait | rows 2");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.csv");

    export_to(cx, handle, &path);

    assert_eq!(wait_notice(cx, handle), "CSV로 3행을 내보냈습니다");
    assert_eq!(csv_ids(&path), ids(1..=3));
    state.release.notify_one();
    settle(cx, |cx| {
        query_state(cx, &view) == QueryState::Done { rows: 2 }
    });
}

/// 탭 상한을 넘은 결과는 버리고 몇 개인지 알린다. 마지막 결과는 남는다.
#[gpui_kit::test]
fn results_over_tab_limit_are_counted(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    let parts = (1..=23)
        .map(|rows| format!("rows {rows}"))
        .collect::<Vec<_>>()
        .join(" | ");

    run_sql(cx, handle, &view, &format!("fake results {parts}"));

    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 23 });
    let labels = tab_labels(cx, &view);
    assert!(labels.last().unwrap().starts_with("1-23: "), "{labels:?}");
    let status = status_line_raw(cx, handle).unwrap();
    assert!(
        status.ends_with(&format!(
            " · 결과 {}개는 탭 상한(20개)을 넘어 표시하지 않았습니다",
            23 - labels.len()
        )),
        "{status}"
    );
}

/// 탭 상한을 넘어 앞 결과를 버리고 새 결과를 보일 때, 앞 결과에서 고른 셀이 새 결과에 남지 않는다.
#[gpui_kit::test]
fn selection_does_not_move_to_replacing_result(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    let filled = vec!["rows 5"; 20].join(" | ");
    run_until_waiting(
        cx,
        handle,
        &view,
        &format!("fake results {filled} | wait | rows 9"),
    );
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(3, 1, cx);
    });

    state.release.notify_one();
    settle(cx, |cx| {
        query_state(cx, &view) == QueryState::Done { rows: 9 }
    });

    let selection = cx.update(|cx| {
        let table = view.read(cx).results(cx).read(cx).shown_table().clone();
        table.read(cx).selection()
    });
    assert_eq!(selection, TableSelection::None);
}

/// 기록에는 문장 하나로 남고 행 수는 결과를 모두 더한 것이다.
#[gpui_kit::test]
fn history_adds_up_results(cx: &mut TestAppContext) {
    let (handle, view, _, fixture) = connected(cx);
    type_sql(cx, handle, &view, "fake results rows 3 | rows 4");
    press_and_settle(cx, handle, &view, &["ctrl-enter"]);

    let mut entries = Vec::new();
    settle(cx, |_| {
        entries = dadb_config::read_history(fixture.dir.path()).unwrap_or_default();
        !entries.is_empty()
    });
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].result,
        HistoryResult::Rows {
            rows: 7,
            more: false
        }
    );
}
