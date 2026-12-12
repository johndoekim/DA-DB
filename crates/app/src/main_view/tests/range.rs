//! 범위 선택(#82): Shift+클릭·Shift+방향키·Ctrl+Shift+End·Home으로 붙잡은 셀에서 지금 셀까지 사각형을 고르고,
//! 복사하면 보이는 행·열 순서로 탭 구분 글자를 만든다. 클릭이나 방향키만 누르면, 그리고 정렬·거르기·열 옮기기·새
//! 결과가 오면 범위가 풀린다.

use dadb_core::{ColumnKind, FilterOp, RowFilter};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, InputEvent as _, Modifiers,
    ModifiersChangedEvent, TestAppContext,
};

use super::{
    CopyWithHeaders, click, click_sort, clipboard, connected, press, run_sql, select_shown, shown,
    wait_notice,
};
use crate::main_view::MainView;

/// 같은 열의 마지막·첫 행까지 넓히는 키.
#[cfg(target_os = "macos")]
const EXTEND_LAST: &str = "cmd-shift-down";
#[cfg(target_os = "macos")]
const EXTEND_FIRST: &str = "cmd-shift-up";
#[cfg(not(target_os = "macos"))]
const EXTEND_LAST: &str = "ctrl-shift-end";
#[cfg(not(target_os = "macos"))]
const EXTEND_FIRST: &str = "ctrl-shift-home";

/// 가짜 결과(`fake rows`)의 열. `name_en`은 `user{id}`, `email`은 `user{id}@example.com`이다.
const ID: usize = 0;
const NAME_EN: usize = 2;
const EMAIL: usize = 3;

/// 보이는 탭 표의 범위 크기(행, 열). 범위가 없으면 `None`.
fn range_size(cx: &mut TestAppContext, view: &Entity<MainView>) -> Option<(usize, usize)> {
    cx.update(|cx| {
        view.read(cx)
            .results(cx)
            .read(cx)
            .shown_table()
            .read(cx)
            .delegate()
            .range_size()
    })
}

fn cell_id(row: usize, col: usize) -> ElementId {
    ElementId::Name(format!("table-cell-{row}:{col}").into())
}

/// Shift를 누르거나(`held`) 뗀다.
fn hold_shift(cx: &mut TestAppContext, handle: AnyWindowHandle, held: bool) {
    cx.update_window(handle, |_, window, cx| {
        let modifiers = if held {
            Modifiers::shift()
        } else {
            Modifiers::none()
        };
        let capslock = window.capslock();
        window.dispatch_event(
            ModifiersChangedEvent {
                modifiers,
                capslock,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
}

/// `(row, col)` 셀을 누르고(붙잡고), 사람처럼 Shift를 누른 채 `(to_row, to_col)` 셀을 누른 뒤 뗀다. 표는 셀을 고른
/// 이벤트를 클릭 처리가 끝난 뒤에 받으므로, 그때까지 Shift가 눌려 있어야 한다.
fn shift_select(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    (row, col): (usize, usize),
    (to_row, to_col): (usize, usize),
) {
    click(cx, handle, cell_id(row, col));
    hold_shift(cx, handle, true);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click_with_modifiers(cell_id(to_row, to_col), Modifiers::shift(), cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
    hold_shift(cx, handle, false);
}

/// `user{id}\tuser{id}@example.com` 줄들.
fn name_and_email(ids: std::ops::RangeInclusive<usize>) -> String {
    ids.map(|id| format!("user{id}\tuser{id}@example.com"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[gpui_kit::test]
fn shift_click_selects_range_and_copies_it(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");

    shift_select(cx, handle, (1, NAME_EN), (3, EMAIL));
    press(cx, handle, "ctrl-c");

    assert_eq!(wait_notice(cx, handle), "범위를 복사했다(3행 × 2열)");
    assert_eq!(clipboard(cx), Some(name_and_email(2..=4)));
}

#[gpui_kit::test]
fn shift_click_upward_copies_in_visible_order(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");

    shift_select(cx, handle, (3, EMAIL), (1, NAME_EN));
    press(cx, handle, "ctrl-c");

    assert_eq!(clipboard(cx), Some(name_and_email(2..=4)));
}

#[gpui_kit::test]
fn copy_with_headers_puts_range_column_names_first(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");

    shift_select(cx, handle, (0, NAME_EN), (1, EMAIL));
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_action(Box::new(CopyWithHeaders), cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();

    assert_eq!(wait_notice(cx, handle), "범위를 복사했다(2행 × 2열)");
    assert_eq!(
        clipboard(cx),
        Some(format!("name_en\temail\n{}", name_and_email(1..=2)))
    );
}

#[gpui_kit::test]
fn shift_arrows_grow_and_shrink_range(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(2, NAME_EN, cx);
    });

    press(cx, handle, "shift-down");
    press(cx, handle, "shift-down");
    press(cx, handle, "shift-right");
    assert_eq!(range_size(cx, &view), Some((3, 2)));

    press(cx, handle, "shift-up");
    press(cx, handle, "ctrl-c");
    assert_eq!(wait_notice(cx, handle), "범위를 복사했다(2행 × 2열)");
    assert_eq!(clipboard(cx), Some(name_and_email(3..=4)));

    press(cx, handle, "shift-left");
    press(cx, handle, "shift-up");
    assert_eq!(
        range_size(cx, &view),
        None,
        "붙잡은 셀로 돌아오면 범위가 없다"
    );
}

#[gpui_kit::test]
fn arrow_or_click_without_shift_clears_range(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");

    shift_select(cx, handle, (1, NAME_EN), (3, EMAIL));
    press(cx, handle, "down");
    assert_eq!(range_size(cx, &view), None);
    press(cx, handle, "ctrl-c");
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some("셀을 복사했다")
    );
    assert_eq!(clipboard(cx).as_deref(), Some("user5@example.com"));

    shift_select(cx, handle, (1, NAME_EN), (3, EMAIL));
    click(cx, handle, "table-cell-6:0");
    assert_eq!(range_size(cx, &view), None);

    press(cx, handle, "shift-down");
    assert_eq!(range_size(cx, &view), Some((2, 1)), "누른 셀을 붙잡는다");
}

#[gpui_kit::test]
fn ctrl_shift_end_and_home_extend_to_first_and_last_row(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(7, ID, cx);
    });

    press(cx, handle, EXTEND_LAST);
    press(cx, handle, "ctrl-c");
    assert_eq!(wait_notice(cx, handle), "범위를 복사했다(3행 × 1열)");
    assert_eq!(clipboard(cx).as_deref(), Some("8\n9\n10"));

    press(cx, handle, EXTEND_FIRST);
    assert_eq!(range_size(cx, &view), Some((8, 1)));
}

#[gpui_kit::test]
fn right_click_inside_range_keeps_it(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    shift_select(cx, handle, (1, NAME_EN), (3, EMAIL));

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.right_click("table-cell-2:2", cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("popup-menu").click(0usize, cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();

    assert_eq!(wait_notice(cx, handle), "범위를 복사했다(3행 × 2열)");
    assert_eq!(clipboard(cx), Some(name_and_email(2..=4)));
}

#[gpui_kit::test]
fn right_click_outside_range_selects_that_cell(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    shift_select(cx, handle, (1, NAME_EN), (3, EMAIL));

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.right_click("table-cell-6:0", cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("popup-menu").click(0usize, cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();

    assert_eq!(range_size(cx, &view), None);
    assert_eq!(clipboard(cx).as_deref(), Some("7"));
}

#[gpui_kit::test]
fn sort_filter_move_and_new_result_clear_range(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");

    shift_select(cx, handle, (1, NAME_EN), (3, EMAIL));
    click_sort(cx, handle, ID);
    assert_eq!(range_size(cx, &view), None, "정렬");

    shift_select(cx, handle, (1, NAME_EN), (3, EMAIL));
    let filter = RowFilter::new(ID, FilterOp::LessOrEqual, "5", ColumnKind::Int).expect("수 조건");
    cx.update_window(handle, |_, window, cx| {
        let results = view.read(cx).results(cx).clone();
        results.update(cx, |panel, cx| panel.set_filters(vec![filter], cx));
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
    assert_eq!(range_size(cx, &view), None, "거르기");

    shift_select(cx, handle, (1, NAME_EN), (3, EMAIL));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.drag_to(("col-header", 0usize), ("col-header", 3usize), cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    assert_eq!(range_size(cx, &view), None, "열 옮기기");

    shift_select(cx, handle, (1, NAME_EN), (3, EMAIL));
    run_sql(cx, handle, &view, "fake rows 10");
    assert_eq!(range_size(cx, &view), None, "새 결과");
}
