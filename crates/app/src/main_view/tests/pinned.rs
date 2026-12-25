//! 고정 탭(#82): `고정`은 보이는 결과를 고정 탭으로 남긴다. 다시 실행해도, 연결을 바꿔도 남고 `고정 풀기`로 닫는다.
//! 받은 행을 나눠 가지며 결과 메모리 셈에 든다. 고정 탭은 5개, 합계 `PINNED_BUDGET_BYTES`(256 MiB)까지다.

use dadb_config::PasswordStorage;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::{
    CHUNK_ROWS, ShownTab, click, click_sort, clipboard, connect_item, connected, connected_name,
    csv_ids, exists, export_to, ids, let_settle, press, run_all_statements, run_sql, save_profile,
    select_shown, shown, shown_tab, tab_bar_shown, tab_labels, wait_notice,
};
use crate::main_view::MainView;
use crate::query_state::{PIN_LIMIT_TEXT, PIN_MEMORY_TEXT, PINNED_TABS};
use crate::result_budget::ResultBudget;

/// 보이는 결과를 고정한다.
fn pin(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    click(cx, handle, "pin-tab");
    cx.run_until_parked();
}

/// 탭 줄에서 `ix`번째 탭을 고른다.
fn select_tab(cx: &mut TestAppContext, handle: AnyWindowHandle, ix: usize) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("result-tabs").click(ix, cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
}

/// 보이는 탭의 행 수.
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

/// 보이는 탭의 `(row, 0)` 셀을 복사한 글.
fn copy_first_column(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    row: usize,
) -> Option<String> {
    select_shown(cx, handle, view, |table, cx| {
        table.set_selected_cell(row, 0, cx);
    });
    press(cx, handle, "ctrl-c");
    clipboard(cx)
}

/// 결과 메모리 셈에 든 크기.
fn budget_used(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| ResultBudget::global(cx).used())
}

#[gpui_kit::test]
fn pinned_tab_stays_through_reruns(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    let name = connected_name(cx, &view).unwrap_or_default();
    run_sql(cx, handle, &view, "fake rows 10");

    pin(cx, handle);
    assert_eq!(
        tab_labels(cx, &view),
        ["고정 1: fake rows 10", "1: fake rows 10"]
    );
    assert_eq!(shown_tab(cx, &view), ShownTab::Pinned(0));
    assert!(exists(cx, handle, "unpin-tab"));
    assert!(
        !exists(cx, handle, "pin-tab"),
        "고정 탭은 다시 고정하지 않는다"
    );

    run_sql(cx, handle, &view, "fake rows 3");
    assert_eq!(
        tab_labels(cx, &view),
        ["고정 1: fake rows 10", "1: fake rows 3"]
    );
    assert_eq!(shown_tab(cx, &view), ShownTab::Live, "새 결과를 보인다");

    select_tab(cx, handle, 0);
    assert_eq!(visible_rows(cx, &view), 10);
    assert_eq!(
        shown(cx, handle, "tab-status"),
        Some(format!("고정한 결과({name}) · 10행 × 20열"))
    );
    assert_eq!(
        copy_first_column(cx, handle, &view, 9).as_deref(),
        Some("10")
    );
}

#[gpui_kit::test]
fn earlier_tab_can_be_pinned(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_all_statements(cx, handle, &view, "fake rows 3; fake rows 5");
    select_tab(cx, handle, 0);

    pin(cx, handle);

    assert_eq!(
        tab_labels(cx, &view),
        ["고정 1: fake rows 3", "1: fake rows 3", "2: fake rows 5"]
    );
    assert_eq!(shown_tab(cx, &view), ShownTab::Pinned(0));
    assert_eq!(visible_rows(cx, &view), 3);
}

#[gpui_kit::test]
fn pin_keeps_sort_and_pinned_tab_sorts_again(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    click_sort(cx, handle, 0);

    pin(cx, handle);
    assert_eq!(
        copy_first_column(cx, handle, &view, 0).as_deref(),
        Some("10")
    );

    run_sql(cx, handle, &view, "fake rows 3");
    select_tab(cx, handle, 0);
    click_sort(cx, handle, 0);
    assert_eq!(
        copy_first_column(cx, handle, &view, 0).as_deref(),
        Some("1"),
        "내림차순 다음은 오름차순"
    );
}

#[gpui_kit::test]
fn pinned_tab_exports_its_rows(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    pin(cx, handle);
    run_sql(cx, handle, &view, "fake rows 3");
    select_tab(cx, handle, 0);
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let path = dir.path().join("pinned.csv");

    export_to(cx, handle, &path);

    assert_eq!(wait_notice(cx, handle), "CSV로 10행을 내보냈습니다");
    assert_eq!(csv_ids(&path), ids(1..=10));
}

#[gpui_kit::test]
fn pinning_open_result_keeps_received_rows(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    let name = connected_name(cx, &view).unwrap_or_default();
    run_sql(cx, handle, &view, "fake rows 2500");

    pin(cx, handle);
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(0, 0, cx);
    });
    press(cx, handle, "ctrl-end");

    assert_eq!(
        visible_rows(cx, &view),
        CHUNK_ROWS,
        "고정 탭은 더 받지 않는다"
    );
    assert_eq!(
        shown(cx, handle, "tab-status"),
        Some(format!("고정한 결과({name}) · 받은 1,000행만 · 20열"))
    );
}

#[gpui_kit::test]
fn unpin_closes_pinned_tab(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    pin(cx, handle);

    click(cx, handle, "unpin-tab");

    assert_eq!(tab_labels(cx, &view), ["1: fake rows 10"]);
    assert_eq!(shown_tab(cx, &view), ShownTab::Live);
    assert!(!tab_bar_shown(cx, handle));
    assert!(exists(cx, handle, "pin-tab"));
}

#[gpui_kit::test]
fn unpinning_renumbers_remaining_pins(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 1");
    pin(cx, handle);
    run_sql(cx, handle, &view, "fake rows 2");
    pin(cx, handle);
    assert_eq!(
        tab_labels(cx, &view),
        [
            "고정 1: fake rows 1",
            "고정 2: fake rows 2",
            "1: fake rows 2"
        ]
    );

    select_tab(cx, handle, 0);
    click(cx, handle, "unpin-tab");

    assert_eq!(
        tab_labels(cx, &view),
        ["고정 1: fake rows 2", "1: fake rows 2"]
    );
    select_tab(cx, handle, 0);
    assert_eq!(visible_rows(cx, &view), 2);
}

#[gpui_kit::test]
fn pinned_tab_survives_connection_switch(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    let name = connected_name(cx, &view).unwrap_or_default();
    save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
    run_sql(cx, handle, &view, "fake rows 10");
    pin(cx, handle);

    connect_item(cx, handle, &view, &state, 1);

    assert_eq!(connected_name(cx, &view).as_deref(), Some("원격 PG"));
    assert_eq!(tab_labels(cx, &view), ["고정 1: fake rows 10"]);
    assert!(tab_bar_shown(cx, handle), "고정 탭만 있어도 탭 줄을 그린다");
    select_tab(cx, handle, 0);
    assert_eq!(
        shown(cx, handle, "tab-status"),
        Some(format!("고정한 결과({name}) · 10행 × 20열"))
    );
}

#[gpui_kit::test]
fn sixth_pin_is_refused(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    for rows in 1..=PINNED_TABS {
        run_sql(cx, handle, &view, &format!("fake rows {rows}"));
        pin(cx, handle);
    }
    run_sql(cx, handle, &view, "fake rows 9");

    pin(cx, handle);

    assert_eq!(wait_notice(cx, handle), PIN_LIMIT_TEXT.get());
    assert_eq!(tab_labels(cx, &view).len(), PINNED_TABS + 1);
    assert_eq!(shown_tab(cx, &view), ShownTab::Live);
}

#[gpui_kit::test]
fn pinned_rows_count_in_result_budget(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    let live = budget_used(cx);
    assert!(live > 0);

    pin(cx, handle);
    assert_eq!(
        budget_used(cx),
        live * 2,
        "고정한 순간에는 같은 묶음을 두 번 센다"
    );

    run_sql(cx, handle, &view, "fake update");
    assert_eq!(budget_used(cx), live, "다시 실행하면 고정 탭만 남는다");

    select_tab(cx, handle, 0);
    click(cx, handle, "unpin-tab");
    assert_eq!(budget_used(cx), 0);
}

#[gpui_kit::test]
fn pin_over_memory_limit_is_refused(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    let live = budget_used(cx);
    cx.update(|cx| ResultBudget::global(cx).set_pinned_limit(live - 1));

    pin(cx, handle);

    assert_eq!(wait_notice(cx, handle), PIN_MEMORY_TEXT.get());
    assert_eq!(tab_labels(cx, &view), ["1: fake rows 10"]);
    assert_eq!(budget_used(cx), live);
}

#[gpui_kit::test]
fn closing_editor_tab_drops_pinned_rows(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    pin(cx, handle);
    run_sql(cx, handle, &view, "fake update");
    assert!(budget_used(cx) > 0);

    press(cx, handle, "ctrl-w");
    click(cx, handle, "unsaved-discard");
    let_settle(cx);

    assert_eq!(budget_used(cx), 0);
}
