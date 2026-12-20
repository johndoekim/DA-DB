//! 스크롤 막대를 끄는 동안 자리만 그리기(#30): 표를 연달아 크게 넘기면 셀 값을 글자로 바꾸지 않고, 멈추면 글자가
//! 돌아온다. 한 번만 크게 뛰면 처음부터 글자를 그린다.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::table::TableState;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, ScrollStrategy, TestAppContext};

use super::{FAKE_ROWS, Fixture, connected, run_all, run_sql};
use crate::main_view::MainView;
use crate::result_panel::ResultTableDelegate;
use crate::skim::SKIM_SETTLE;

type Table = Entity<TableState<ResultTableDelegate>>;

/// 10만 행을 다 받은 결과 표.
fn big_table(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<MainView>, Table, Fixture) {
    let (handle, view, _, fixture) = connected(cx);
    run_all(cx, &view, &format!("fake rows {FAKE_ROWS}"));
    let table = cx.update(|cx| view.read(cx).results(cx).read(cx).table().clone());
    render(cx, handle);
    (handle, view, table, fixture)
}

fn render(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("창이 열려 있다");
}

/// `row`를 맨 위에 두고 한 프레임 그린다. 그 프레임에서 글자로 바꾼 셀 수와 보이는 행을 돌려준다.
fn scroll(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    table: &Table,
    row: usize,
) -> (u64, Range<usize>) {
    cx.update_window(handle, |_, window, cx| {
        table.update(cx, |table, cx| {
            table.delegate_mut().reset_converted_cells();
            // `scroll_to_row`는 이미 보이는 행이면 움직이지 않는다.
            table
                .vertical_scroll_handle
                .scroll_to_item_strict(row, ScrollStrategy::Top);
            cx.notify();
        });
        window.render_frame(cx);
        let table = table.read(cx);
        (
            table.delegate().converted_cells(),
            table.visible_range().rows().clone(),
        )
    })
    .expect("창이 열려 있다")
}

/// 표를 건드리지 않은 채 멈췄다고 볼 만큼 시계를 돌린다. 그동안 표가 다시 그리라고 알린 수를 돌려준다.
fn wait_settled(cx: &mut TestAppContext, table: &Table) -> usize {
    let redraws = Rc::new(Cell::new(0));
    let counted = Rc::clone(&redraws);
    let _watch = cx.update(|cx| cx.observe(table, move |_, _| counted.set(counted.get() + 1)));
    cx.executor().advance_clock(SKIM_SETTLE);
    cx.run_until_parked();
    redraws.get()
}

#[gpui_kit::test]
fn skimming_draws_no_cell_text(cx: &mut TestAppContext) {
    let (handle, _, table, _fx) = big_table(cx);
    scroll(cx, handle, &table, 10_000);
    scroll(cx, handle, &table, 20_000);

    let (converted, rows) = scroll(cx, handle, &table, 30_000);

    assert!(rows.contains(&30_000), "{rows:?}");
    assert_eq!(converted, 0);
}

#[gpui_kit::test]
fn text_returns_when_the_drag_stops(cx: &mut TestAppContext) {
    let (handle, _, table, _fx) = big_table(cx);
    for row in [10_000, 20_000, 30_000] {
        scroll(cx, handle, &table, row);
    }

    // 스크롤 막대를 잡은 채 멈추면 표를 움직이는 이벤트가 더 오지 않는다. 표가 스스로 다시 그려야 한다.
    assert_eq!(wait_settled(cx, &table), 1);

    let (converted, rows) = scroll(cx, handle, &table, 30_000);
    assert!(rows.contains(&30_000), "{rows:?}");
    assert!(converted > 0);
}

#[gpui_kit::test]
fn one_big_jump_draws_text_at_once(cx: &mut TestAppContext) {
    let (handle, _, table, _fx) = big_table(cx);

    let (converted, rows) = scroll(cx, handle, &table, 50_000);

    assert!(rows.contains(&50_000), "{rows:?}");
    assert!(converted > 0);
    assert_eq!(
        wait_settled(cx, &table),
        0,
        "이미 글자가 보여 다시 그리지 않는다"
    );
}

#[gpui_kit::test]
fn slowing_down_draws_text_at_once(cx: &mut TestAppContext) {
    let (handle, _, table, _fx) = big_table(cx);
    for row in [10_000, 20_000, 30_000] {
        scroll(cx, handle, &table, row);
    }

    let (converted, rows) = scroll(cx, handle, &table, 30_003);

    assert_eq!(rows.start, 30_003);
    assert!(converted > 0);
}

#[gpui_kit::test]
fn a_new_result_starts_with_text(cx: &mut TestAppContext) {
    let (handle, view, table, _fx) = big_table(cx);
    for row in [10_000, 20_000, 30_000] {
        scroll(cx, handle, &table, row);
    }

    run_sql(cx, handle, &view, "fake rows 10");

    let (converted, rows) = scroll(cx, handle, &table, 0);
    assert_eq!(rows, 0..10);
    assert!(converted > 0);
}

/// 측정의 휠 시나리오는 이미 보이는 행을 맨 위로 올려야 한다.
#[cfg(feature = "frame-probe")]
#[gpui_kit::test]
fn probe_wheel_moves_three_rows_a_frame(cx: &mut TestAppContext) {
    let (handle, _, table, _fx) = big_table(cx);

    for row in [3, 6, 9] {
        let first = cx
            .update_window(handle, |_, window, cx| {
                crate::scroll_probe::scroll_table_to(&table, row, cx);
                window.render_frame(cx);
                table.read(cx).visible_range().rows().start
            })
            .expect("창이 열려 있다");
        assert_eq!(first, row);
    }
}

#[cfg(feature = "frame-probe")]
#[gpui_kit::test]
fn probe_can_keep_drawing_text_while_skimming(cx: &mut TestAppContext) {
    let (handle, _, table, _fx) = big_table(cx);
    cx.update(|cx| table.update(cx, |table, _| table.delegate_mut().never_skim()));
    scroll(cx, handle, &table, 10_000);
    scroll(cx, handle, &table, 20_000);

    let (converted, _) = scroll(cx, handle, &table, 30_000);

    assert!(converted > 0);
}
