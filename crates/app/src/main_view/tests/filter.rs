//! 결과 거르기(#67): 받은 행 중 조건에 맞는 행만 보인다. 거른 동안은 이어 받지 않고, 풀면 이어 받는다. 복사·값
//! 패널·첫·마지막 행 이동은 보이는 행을 따른다. 표 다듬기(Ctrl+End·Ctrl+Home, 새 실행 뒤 정렬 아이콘과 선택)도
//! 함께 본다.

use std::time::Duration;

use dadb_core::{ColumnKind, FilterOp, RowFilter, Value};
use gpui_kit::component::table::TableSelection;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, Entity, TestAppContext};

use super::{
    CHUNK_ROWS, FAKE_ROWS, QueryState, click, click_sort, clipboard, connected, csv_ids, exists,
    export_to, has_part, ids, live_cell, press, query_state, row_count, run_sql, scroll_live_to,
    select_shown, settle, shown, status_line, wait_notice, wait_state,
};
use crate::fake_result::fake_chunk;
use crate::main_view::MainView;
use crate::result_filter::{COLUMN_LABEL, ColumnChoice, ColumnItem, FilterBar, VALUE_LABEL};
use crate::result_panel::{ClearFilters, ExcludeValue, FilterByValue};
use crate::test_window::cell_id;

/// 가짜 결과(`fake rows`)의 `id` 열. 값은 행 번호 + 1이다.
const ID: usize = 0;
const EMAIL: usize = 3;

const NAME_KO: usize = 1;

/// `id` 열 조건.
fn id_filter(op: FilterOp, operand: &str) -> RowFilter {
    RowFilter::new(ID, op, operand, ColumnKind::Int).expect("수 조건이다")
}

/// 보이는 탭에 거르기 조건을 건다. 기다리지 않는다.
fn filter_without_waiting(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    filters: Vec<RowFilter>,
) {
    cx.update_window(handle, |_, window, cx| {
        let results = view.read(cx).results(cx).clone();
        results.update(cx, |panel, cx| panel.set_filters(filters, cx));
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
}

/// 보이는 탭에 거르기 조건을 걸고, 거르는 작업이 끝날 때까지 돌린다.
fn filter(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    filters: Vec<RowFilter>,
) {
    filter_without_waiting(cx, handle, view, filters);
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("창이 열려 있다");
}

/// 보이는 탭의 보이는 행 수.
fn visible_rows(cx: &mut TestAppContext, view: &Entity<MainView>) -> usize {
    cx.update(|cx| {
        view.read(cx)
            .results(cx)
            .read(cx)
            .shown_table()
            .read(cx)
            .delegate()
            .visible_rows()
    })
}

/// 보이는 탭 표의 선택.
fn selection(cx: &mut TestAppContext, view: &Entity<MainView>) -> TableSelection {
    cx.update(|cx| {
        view.read(cx)
            .results(cx)
            .read(cx)
            .shown_table()
            .read(cx)
            .selection()
    })
}

/// 받은 행이 더 늘지 않는지 잠시 본다.
fn no_more_rows(cx: &mut TestAppContext, view: &Entity<MainView>, rows: usize) {
    std::thread::sleep(Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(row_count(cx, view), rows);
}

#[gpui_kit::test]
fn filtering_shows_notice_until_done(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");

    filter_without_waiting(cx, handle, &view, vec![id_filter(FilterOp::Greater, "7")]);

    assert_eq!(
        shown(cx, handle, "tab-status").as_deref(),
        Some("필터 적용 중…")
    );
    assert_eq!(visible_rows(cx, &view), 10);
    cx.run_until_parked();
    assert_eq!(
        shown(cx, handle, "tab-status").as_deref(),
        Some("10행 중 3행이 맞습니다")
    );
    assert_eq!(visible_rows(cx, &view), 3);
    assert_eq!(live_cell(cx, &view, 0, ID).as_deref(), Some("8"));

    filter(cx, handle, &view, Vec::new());
    assert!(!exists(cx, handle, "tab-status"));
    assert_eq!(visible_rows(cx, &view), 10);
}

#[gpui_kit::test]
fn filtering_open_result_stops_fetching_until_cleared(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, &format!("fake rows {FAKE_ROWS}"));

    filter(cx, handle, &view, vec![id_filter(FilterOp::Greater, "100")]);
    assert_eq!(visible_rows(cx, &view), CHUNK_ROWS - 100);
    scroll_live_to(cx, handle, &view, CHUNK_ROWS - 150);
    no_more_rows(cx, &view, CHUNK_ROWS);
    assert_eq!(
        shown(cx, handle, "tab-status").as_deref(),
        Some("받은 1,000행 중 900행이 맞습니다. 필터를 해제하면 이어 받습니다")
    );

    // 정렬도 했으면 정렬 안내 없이 거르기 안내 하나로 둘 다 풀어야 한다고 알린다.
    click_sort(cx, handle, ID);
    assert_eq!(
        shown(cx, handle, "tab-status").as_deref(),
        Some("받은 1,000행 중 900행이 맞습니다. 정렬과 필터를 해제하면 이어 받습니다")
    );
    assert_eq!(live_cell(cx, &view, 0, ID).as_deref(), Some("1000"));

    filter(cx, handle, &view, Vec::new());
    click_sort(cx, handle, ID); // 오름차순
    click_sort(cx, handle, ID); // 원래 순서
    assert!(!exists(cx, handle, "tab-status"));
    scroll_live_to(cx, handle, &view, 900);
    settle(cx, |cx| row_count(cx, &view) == 2 * CHUNK_ROWS);
}

#[gpui_kit::test]
fn chunk_requested_before_filter_is_filtered(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake held rows 5000");
    scroll_live_to(cx, handle, &view, 600);
    assert!(matches!(
        query_state(cx, &view),
        QueryState::Streaming { fetching: true, .. }
    ));

    filter(
        cx,
        handle,
        &view,
        vec![id_filter(FilterOp::Greater, "1990")],
    );
    assert_eq!(visible_rows(cx, &view), 0);
    state.release.notify_one();

    settle(cx, |cx| row_count(cx, &view) == 2 * CHUNK_ROWS);
    cx.run_until_parked();
    assert_eq!(visible_rows(cx, &view), 10);
    assert_eq!(live_cell(cx, &view, 0, ID).as_deref(), Some("1991"));
    assert_eq!(live_cell(cx, &view, 9, ID).as_deref(), Some("2000"));
}

#[gpui_kit::test]
fn new_run_clears_filter(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    filter(cx, handle, &view, vec![id_filter(FilterOp::Equal, "3")]);
    assert_eq!(visible_rows(cx, &view), 1);

    run_sql(cx, handle, &view, "fake rows 10");

    assert_eq!(visible_rows(cx, &view), 10);
    assert!(!exists(cx, handle, "tab-status"));
}

#[gpui_kit::test]
fn copy_follows_visible_rows(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    filter(
        cx,
        handle,
        &view,
        vec![id_filter(FilterOp::GreaterOrEqual, "8")],
    );

    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(1, ID, cx);
    });
    press(cx, handle, "ctrl-c");
    assert_eq!(clipboard(cx).as_deref(), Some("9"));

    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_col(ID, cx);
    });
    press(cx, handle, "ctrl-c");
    assert_eq!(clipboard(cx).as_deref(), Some("8\n9\n10"));
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some("열을 복사했습니다(3행)")
    );
}

#[gpui_kit::test]
fn column_copy_shows_progress_until_done(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("그대로".to_owned()));
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_col(ID, cx);
    });

    cx.update_window(handle, |_, window, cx| {
        window.press("ctrl-c", cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");

    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some("복사하는 중…")
    );
    assert_eq!(clipboard(cx).as_deref(), Some("그대로"));
    cx.run_until_parked();
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("1\n2\n3\n4\n5\n6\n7\n8\n9\n10")
    );
}

/// 열 복사가 끝나기 전에 셀을 복사하면 늦게 끝난 열 복사가 셀 복사를 덮지 않는다(최종 검토 3번).
#[gpui_kit::test]
fn cell_copy_drops_pending_column_copy(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_col(ID, cx);
    });
    cx.update_window(handle, |_, window, cx| {
        window.press("ctrl-c", cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");

    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(1, ID, cx);
    });
    press(cx, handle, "ctrl-c");
    cx.run_until_parked();

    assert_eq!(clipboard(cx).as_deref(), Some("2"));
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some("셀을 복사했습니다")
    );
}

#[gpui_kit::test]
fn value_panel_moves_within_visible_rows(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    filter(cx, handle, &view, vec![id_filter(FilterOp::Greater, "8")]);
    press(cx, handle, "f7");
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(0, EMAIL, cx);
    });
    press(cx, handle, "shift-f7");
    assert_eq!(
        shown(cx, handle, ("record-value", ID)).as_deref(),
        Some("9")
    );

    click(cx, handle, "record-next");
    cx.run_until_parked();
    assert_eq!(selection(cx, &view), TableSelection::Cell(1, EMAIL));
    assert_eq!(
        shown(cx, handle, ("record-value", ID)).as_deref(),
        Some("10")
    );
    // 맞는 행의 끝에서는 그대로다.
    press(cx, handle, "alt-down");
    assert_eq!(selection(cx, &view), TableSelection::Cell(1, EMAIL));
}

#[gpui_kit::test]
fn ctrl_end_goes_to_last_row_and_loads_more(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, &format!("fake rows {FAKE_ROWS}"));
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(0, EMAIL, cx);
    });

    press(cx, handle, "ctrl-end");

    assert_eq!(
        selection(cx, &view),
        TableSelection::Cell(CHUNK_ROWS - 1, EMAIL)
    );
    // 마지막 행이 보이면 표 끝이 가까워 다음 묶음을 받는다.
    settle(cx, |cx| {
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .expect("창이 열려 있다");
        row_count(cx, &view) == 2 * CHUNK_ROWS
    });

    press(cx, handle, "ctrl-home");
    assert_eq!(selection(cx, &view), TableSelection::Cell(0, EMAIL));
}

#[gpui_kit::test]
fn ctrl_end_follows_filtered_rows(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    filter(cx, handle, &view, vec![id_filter(FilterOp::Less, "4")]);
    select_shown(cx, handle, &view, |table, cx| table.set_selected_row(0, cx));

    press(cx, handle, "ctrl-end");

    assert_eq!(selection(cx, &view), TableSelection::Row(2));
}

/// 23-5: 정렬한 뒤 다시 실행하면 정렬 아이콘도 처음으로 돌아간다. 아이콘을 한 번 누르면 내림차순이다.
#[gpui_kit::test]
fn new_run_resets_sort_icon(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    click_sort(cx, handle, ID);
    assert_eq!(live_cell(cx, &view, 0, ID).as_deref(), Some("10"));

    run_sql(cx, handle, &view, "fake rows 10");
    assert_eq!(live_cell(cx, &view, 0, ID).as_deref(), Some("1"));
    click_sort(cx, handle, ID);

    assert_eq!(live_cell(cx, &view, 0, ID).as_deref(), Some("10"));
}

/// 23-3: 다시 실행하면 앞 결과에서 고른 것이 풀린다.
#[gpui_kit::test]
fn new_run_clears_selection(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(5, 2, cx);
    });

    run_sql(cx, handle, &view, "fake rows 3");

    assert_eq!(selection(cx, &view), TableSelection::None);
}

#[gpui_kit::test]
fn export_closed_filtered_result_writes_visible_rows(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    click_sort(cx, handle, ID);
    filter(cx, handle, &view, vec![id_filter(FilterOp::Less, "4")]);
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let path = dir.path().join("out.csv");

    export_to(cx, handle, &path);

    assert_eq!(
        wait_notice(cx, handle),
        "CSV로 3행을 내보냈습니다 · 필터에 맞는 행만 썼습니다",
        "보이는 행만 쓴다"
    );
    assert_eq!(csv_ids(&path), ids((1..=3).rev()));
}

/// 거른 열린 결과를 내보내면 받아 둔 행과 이어 받는 묶음 모두 조건에 맞는 행만 받은 순서로 쓴다.
#[gpui_kit::test]
fn export_open_filtered_result_writes_matching_rows(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 2500");
    click_sort(cx, handle, ID);
    // 받아 둔 1,000행 중 끝의 5행과 이어 받을 1,500행이 맞는다.
    filter(cx, handle, &view, vec![id_filter(FilterOp::Greater, "995")]);
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let path = dir.path().join("out.csv");

    export_to(cx, handle, &path);
    wait_state(cx, &view, |state| {
        matches!(state, QueryState::Exported { .. })
    });

    assert_eq!(csv_ids(&path), ids(996..=2_500));
    assert_eq!(
        status_line(cx, handle).as_deref(),
        Some(
            "CSV로 1,505행을 내보냈습니다(표에는 1,000행) · 필터에 맞는 행만 썼습니다 · 정렬은 \
             반영하지 않았습니다"
        )
    );
    assert!(!has_part(&path));
}

/// 보이는 결과 패널의 거르기 줄.
fn filter_bar(cx: &mut TestAppContext, view: &Entity<MainView>) -> Entity<FilterBar> {
    cx.update(|cx| view.read(cx).results(cx).read(cx).filter_bar().cloned())
        .expect("거르기 줄을 열었다")
}

/// 거르기 줄에서 열(결과 열 번호, `None`이면 그대로)과 조건을 고르고, 값 칸에 `value`를 넣어 Enter를 누른다.
/// 값이 없는 조건(`NULL`)은 값 칸을 쓸 수 없어 `더하기`를 누른다.
fn add_with_bar(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    col: Option<usize>,
    op: FilterOp,
    value: &str,
) {
    let bar = filter_bar(cx, view);
    cx.update_window(handle, |_, window, cx| {
        bar.update(cx, |bar, cx| {
            if let Some(col) = col {
                bar.pick_column(col, window, cx);
            }
            bar.choose_op(op, window, cx);
            bar.focus_value(window, cx);
        });
        window.render_frame(cx);
        if op.needs_operand() {
            window.input(value, cx);
            window.press("enter", cx);
        } else {
            window.render_frame(cx);
            window.click("filter-add", cx);
        }
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
}

/// 칩 글자(앞에서부터).
fn chips(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Vec<String> {
    (0usize..)
        .map_while(|ix| shown(cx, handle, ("filter-chip-text", ix)))
        .collect()
}

/// 값 칸에 포커스가 있는지.
fn value_focused(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.find_by_label(VALUE_LABEL.get()).focused() == Some(true)
    })
    .expect("창이 열려 있다")
}

/// 보이는 표에 포커스를 주고 `action`을 보낸다(우클릭 메뉴 항목과 같은 동작).
fn dispatch_on_cell(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    row: usize,
    col: usize,
    action: Box<dyn gpui_kit::Action>,
) {
    select_shown(cx, handle, view, |table, cx| {
        table.set_selected_cell(row, col, cx);
    });
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_action(action, cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
}

/// 셀을 우클릭해 연 메뉴의 항목 이름(구분선 빼고).
pub(super) fn menu_labels(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    cell: ElementId,
) -> Vec<String> {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.right_click(cell, cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let labels = window
            .within("popup-menu")
            .find_all_by_role(gpui_kit::Role::MenuItem)
            .iter()
            .filter_map(|item| item.label().map(str::to_owned))
            .collect();
        window.press("escape", cx);
        labels
    })
    .expect("창이 열려 있다")
}

#[gpui_kit::test]
fn ctrl_f_opens_bar_on_selected_column(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    assert!(exists(cx, handle, "filter-open"));
    assert!(!exists(cx, handle, "filter-close"));
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(0, EMAIL, cx);
    });

    press(cx, handle, "ctrl-f");

    assert!(exists(cx, handle, "filter-add"));
    assert!(!exists(cx, handle, "filter-open"));
    let bar = filter_bar(cx, &view);
    assert_eq!(
        cx.update(|cx| bar.read(cx).picked(cx)),
        (Some(EMAIL), FilterOp::Equal)
    );
    assert!(value_focused(cx, handle));

    add_with_bar(cx, handle, &view, None, FilterOp::Contains, "USER1");

    assert_eq!(chips(cx, handle), ["email 포함 \"USER1\""]);
    assert_eq!(visible_rows(cx, &view), 2);
    assert_eq!(live_cell(cx, &view, 1, ID).as_deref(), Some("10"));
    assert_eq!(cx.update(|cx| bar.read(cx).value_text(cx)), "");
}

#[gpui_kit::test]
fn filter_button_opens_bar_and_chips_come_off(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");

    click(cx, handle, "filter-open");
    cx.run_until_parked();
    // 고른 셀이 없으면 첫 열이다.
    let bar = filter_bar(cx, &view);
    assert_eq!(cx.update(|cx| bar.read(cx).picked(cx)).0, Some(ID));
    add_with_bar(cx, handle, &view, Some(ID), FilterOp::Greater, "3");
    add_with_bar(cx, handle, &view, Some(ID), FilterOp::LessOrEqual, "8");
    assert_eq!(chips(cx, handle), ["id > 3", "id ≤ 8"]);
    assert_eq!(visible_rows(cx, &view), 5);

    click(cx, handle, ("filter-chip-remove", 0usize));
    cx.run_until_parked();
    assert_eq!(chips(cx, handle), ["id ≤ 8"]);
    assert_eq!(visible_rows(cx, &view), 8);

    click(cx, handle, "filter-close");
    cx.run_until_parked();
    assert!(!exists(cx, handle, "filter-close"));
    assert!(exists(cx, handle, "filter-open"));
    assert_eq!(visible_rows(cx, &view), 10);
}

#[gpui_kit::test]
fn null_condition_needs_no_value(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake tricky");
    select_shown(cx, handle, &view, |_, _| {});
    press(cx, handle, "ctrl-f");
    let bar = filter_bar(cx, &view);

    cx.update_window(handle, |_, window, cx| {
        bar.update(cx, |bar, cx| bar.choose_op(FilterOp::IsNull, window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        bar.update(cx, |bar, cx| bar.focus_value(window, cx));
        window.render_frame(cx);
        window.input("abc", cx);
    })
    .expect("창이 열려 있다");
    assert_eq!(
        cx.update(|cx| bar.read(cx).value_text(cx)),
        "",
        "NULL 조건은 값 칸을 쓸 수 없다"
    );

    // memo(1열)가 NULL인 행은 셋째 행이다.
    add_with_bar(cx, handle, &view, Some(1), FilterOp::IsNull, "");
    assert_eq!(chips(cx, handle), ["memo NULL"]);
    assert_eq!(visible_rows(cx, &view), 1);
    assert_eq!(live_cell(cx, &view, 0, ID).as_deref(), Some("3"));
}

#[gpui_kit::test]
fn number_column_rejects_text(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    select_shown(cx, handle, &view, |_, _| {});
    press(cx, handle, "ctrl-f");

    add_with_bar(cx, handle, &view, Some(ID), FilterOp::Greater, "열");

    assert_eq!(
        shown(cx, handle, "filter-error").as_deref(),
        Some("숫자 열은 숫자로 비교하세요(예: 10, -2.5)")
    );
    assert_eq!(chips(cx, handle), Vec::<String>::new());
    assert_eq!(visible_rows(cx, &view), 10);
    // 값을 고치면 알림이 사라진다.
    let bar = filter_bar(cx, &view);
    cx.update_window(handle, |_, window, cx| {
        bar.update(cx, |bar, cx| bar.focus_value(window, cx));
        window.render_frame(cx);
        window.input("1", cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    assert!(!exists(cx, handle, "filter-error"));
}

/// 열 번호와 종류가 같아도 이름이 바뀌면(다른 쿼리) 열 고르기를 다시 채운다(최종 검토 2번).
#[gpui_kit::test]
fn filter_bar_follows_renamed_columns(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    select_shown(cx, handle, &view, |_, _| {});
    press(cx, handle, "ctrl-f");
    let bar = filter_bar(cx, &view);
    let choice = ColumnChoice {
        col: ID,
        kind: ColumnKind::Int,
    };

    let picked = ["a", "b"].map(|name| {
        cx.update_window(handle, |_, window, cx| {
            let items = vec![ColumnItem {
                name: name.into(),
                choice,
            }];
            bar.update(cx, |bar, cx| bar.set_columns(items, window, cx));
            window.render_frame(cx);
            window
                .find_by_label(COLUMN_LABEL.get())
                .value()
                .map(str::to_owned)
        })
        .expect("창이 열려 있다")
    });

    assert_eq!(picked, [Some("a".to_owned()), Some("b".to_owned())]);
}

#[gpui_kit::test]
fn menu_filters_by_cell_value(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    assert_eq!(
        menu_labels(cx, handle, cell_id(2, 0)),
        [
            "복사",
            "머리글과 함께 복사",
            "다른 형식으로 복사",
            "내보내기…",
            "이 값으로 필터",
            "이 값 빼고",
            "열 숨기기",
            "모두 NULL인 열 숨기기"
        ]
    );

    dispatch_on_cell(cx, handle, &view, 2, ID, Box::new(FilterByValue));
    assert_eq!(chips(cx, handle), ["id = 3"]);
    assert_eq!(visible_rows(cx, &view), 1);
    assert!(
        menu_labels(cx, handle, cell_id(0, 0)).contains(&"필터 해제".to_owned()),
        "걸렀으면 풀 수 있다"
    );

    dispatch_on_cell(cx, handle, &view, 0, ID, Box::new(ClearFilters));
    assert_eq!(chips(cx, handle), Vec::<String>::new());
    assert_eq!(visible_rows(cx, &view), 10);

    dispatch_on_cell(cx, handle, &view, 2, ID, Box::new(ExcludeValue));
    assert_eq!(chips(cx, handle), ["id ≠ 3"]);
    assert_eq!(visible_rows(cx, &view), 9);
}

#[gpui_kit::test]
fn menu_on_null_cell_filters_null(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake tricky");
    // amount(2열)는 둘째 행이 NULL이다.
    let labels = menu_labels(cx, handle, cell_id(1, 2));
    assert!(
        labels
            .windows(2)
            .any(|pair| pair == ["NULL만", "NULL 빼고"]),
        "{labels:?}"
    );

    dispatch_on_cell(cx, handle, &view, 1, 2, Box::new(ExcludeValue));

    assert_eq!(chips(cx, handle), ["amount NULL 아님"]);
    assert_eq!(visible_rows(cx, &view), 2);
}

#[gpui_kit::test]
fn chips_keep_column_names_and_follow_tabs(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    super::run_all_statements(cx, handle, &view, "fake rows 3; fake rows 5");
    filter(cx, handle, &view, vec![id_filter(FilterOp::Greater, "2")]);
    assert_eq!(chips(cx, handle), ["id > 2"]);

    // 열을 옮겨도 칩은 같은 열 이름이다.
    cx.update_window(handle, |_, window, cx| {
        window.drag_to(("col-header", 0usize), ("col-header", 2usize), cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    assert_eq!(chips(cx, handle), ["id > 2"]);
    assert_eq!(visible_rows(cx, &view), 3);

    // 앞 탭에는 조건이 없다. 돌아오면 다시 보인다.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("result-tabs").click(0usize, cx);
    })
    .expect("창이 열려 있다");
    assert_eq!(chips(cx, handle), Vec::<String>::new());
    assert!(!exists(cx, handle, "filter-close"));
    assert_eq!(visible_rows(cx, &view), 3);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("result-tabs").click(1usize, cx);
    })
    .expect("창이 열려 있다");
    assert_eq!(chips(cx, handle), ["id > 2"]);
}

#[gpui_kit::test]
fn korean_value_filters(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 100");
    let expected = (0..100)
        .filter(|&row| {
            matches!(
                fake_chunk(row, 1).row(0).and_then(|values| values.get(NAME_KO)),
                Some(Value::Text(name)) if name.contains("민준")
            )
        })
        .count();
    assert!(expected > 0);
    select_shown(cx, handle, &view, |_, _| {});
    press(cx, handle, "ctrl-f");

    add_with_bar(cx, handle, &view, Some(NAME_KO), FilterOp::Contains, "민준");

    assert_eq!(chips(cx, handle), ["name_ko 포함 \"민준\""]);
    assert_eq!(visible_rows(cx, &view), expected);
}
