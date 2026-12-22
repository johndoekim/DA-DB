//! 코드로 셀을 고르면 그 셀이 화면에 보인다(#129). GPUI Kit 0.11부터 표는 고르기만 하고 스크롤하지 않는다. 키보드로
//! 옮긴 셀이 화면 밖에 남거나, 끝 행이 보이지 않아 다음 묶음을 받지 않으면 안 된다.

use std::ops::Range;

use gpui_kit::component::table::TableSelection;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::add_row::editing_new;
use super::edit::{dispatch, select_cell, selection, wait_editing};
use super::{
    connect_with, connected, open_main_view, press, run_sql, select_shown, set_catalog, settle,
};
use crate::fake_driver::FakeCatalog;
use crate::main_view::MainView;
use crate::result_panel::{AddRow, EditCell};

/// 한 화면에 다 보이지 않는 행 수. 한 묶음 안이라 더 받지 않는다.
const ROWS: usize = 300;
/// 가짜 결과의 마지막 열. 1280픽셀 창에서는 처음에 보이지 않는다.
const LAST_COL: usize = 15;

/// 다시 그린 뒤 보이는 행과 열.
fn visible(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
) -> (Range<usize>, Range<usize>) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        let table = view.read(cx).results(cx).read(cx).shown_table().read(cx);
        let range = table.visible_range();
        (range.rows().clone(), range.cols().clone())
    })
    .unwrap()
}

/// 고른 셀이 화면에 보이는지.
fn assert_selection_visible(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
) {
    let (rows, cols) = visible(cx, handle, view);
    match selection(cx, view) {
        TableSelection::Cell(row, col) => {
            assert!(rows.contains(&row), "{row}행이 {rows:?} 밖이다");
            assert!(cols.contains(&col), "{col}열이 {cols:?} 밖이다");
        }
        TableSelection::Row(row) => assert!(rows.contains(&row), "{row}행이 {rows:?} 밖이다"),
        other => panic!("셀이나 행을 골라야 한다: {other:?}"),
    }
}

#[gpui_kit::test]
fn ctrl_end_and_home_show_selected_cell(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, &format!("fake rows {ROWS}"));
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(0, 0, cx);
    });

    press(cx, handle, "ctrl-end");
    assert_eq!(selection(cx, &view), TableSelection::Cell(ROWS - 1, 0));
    assert_selection_visible(cx, handle, &view);

    press(cx, handle, "ctrl-home");
    assert_eq!(selection(cx, &view), TableSelection::Cell(0, 0));
    assert_selection_visible(cx, handle, &view);
}

#[gpui_kit::test]
fn ctrl_end_shows_selected_row(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, &format!("fake rows {ROWS}"));
    select_shown(cx, handle, &view, |table, cx| table.set_selected_row(0, cx));

    press(cx, handle, "ctrl-end");

    assert_eq!(selection(cx, &view), TableSelection::Row(ROWS - 1));
    assert_selection_visible(cx, handle, &view);
}

/// 범위를 화면 아래로, 그리고 오른쪽 밖으로 넓히면 지금 셀을 따라 스크롤한다.
#[gpui_kit::test]
fn extending_past_the_edge_follows_the_cell(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, &format!("fake rows {ROWS}"));
    let (rows, _) = visible(cx, handle, &view);
    let bottom = rows.end - 1;
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(bottom, 0, cx);
    });

    for _ in 0..5 {
        press(cx, handle, "shift-down");
    }
    assert_eq!(selection(cx, &view), TableSelection::Cell(bottom + 5, 0));
    assert_selection_visible(cx, handle, &view);

    for _ in 0..LAST_COL {
        press(cx, handle, "shift-right");
    }
    assert_eq!(
        selection(cx, &view),
        TableSelection::Cell(bottom + 5, LAST_COL)
    );
    assert_selection_visible(cx, handle, &view);
}

/// 값 패널의 다음 행(Alt+↓)도 고른 셀을 따라간다.
#[gpui_kit::test]
fn next_row_in_value_panel_follows_the_cell(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, &format!("fake rows {ROWS}"));
    press(cx, handle, "f7");
    let (rows, _) = visible(cx, handle, &view);
    let bottom = rows.end - 1;
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(bottom, 0, cx);
    });

    for _ in 0..5 {
        press(cx, handle, "alt-down");
    }

    assert_eq!(selection(cx, &view), TableSelection::Cell(bottom + 5, 0));
    assert_selection_visible(cx, handle, &view);
}

/// 고칠 수 있는 결과를 `ROWS`행 받는다.
pub(super) fn editable_rows(
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<MainView>, super::Fixture) {
    let (handle, view, state, fixture) = open_main_view(cx);
    let mut catalog = FakeCatalog::default();
    catalog.add_fake_items();
    set_catalog(&state, catalog);
    connect_with(cx, handle, &view, &state, "pw");
    run_sql(
        cx,
        handle,
        &view,
        &format!("select * from fake_items limit {ROWS}"),
    );
    (handle, view, fixture)
}

/// 편집기에서 ↓로 적용하고 옮긴 칸도 보인다.
#[gpui_kit::test]
fn stepping_down_from_editor_follows_the_cell(cx: &mut TestAppContext) {
    const NAME_EN: usize = 2;
    let (handle, view, _fx) = editable_rows(cx);
    let (rows, _) = visible(cx, handle, &view);
    let bottom = rows.end - 1;
    select_cell(cx, handle, &view, bottom, NAME_EN);

    for _ in 0..3 {
        dispatch(cx, handle, &EditCell);
        wait_editing(cx, handle, &view);
        press(cx, handle, "down");
    }

    assert_eq!(
        selection(cx, &view),
        TableSelection::Cell(bottom + 3, NAME_EN)
    );
    assert_selection_visible(cx, handle, &view);
}

/// 새 행은 받은 행 아래에 생긴다. 바로 칠 수 있게 그 칸이 보인다.
#[gpui_kit::test]
fn added_row_is_shown(cx: &mut TestAppContext) {
    let (handle, view, _fx) = editable_rows(cx);
    select_cell(cx, handle, &view, 0, 0);

    dispatch(cx, handle, &AddRow);
    settle(cx, |cx| editing_new(cx, &view) == Some((0, 0)));

    assert_eq!(selection(cx, &view), TableSelection::Cell(ROWS, 0));
    assert_selection_visible(cx, handle, &view);
}
