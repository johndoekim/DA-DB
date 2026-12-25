//! 행 추가(#104) 3단계: 표 끝의 새 행. 새 행은 보이는 받은 행 뒤에 그리고, 값을 주지 않은 칸은 `기본값`으로
//! 흐리게 보인다. 저장은 [`super::add_row_save`]에 있다.

use std::sync::atomic::Ordering;

use gpui_kit::component::table::TableSelection;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, Entity, TestAppContext};

use super::edit::{
    ID, ITEMS, NAME_EN, click_cell, connect_items, dispatch, edit_count, editing, editor_value,
    items, row_deleted, select_cell, selection, type_in_editor,
};
use super::filter::menu_labels;
use super::{
    add_marked_connection, button_label, click, click_sort, connect_item, exists, open_main_view,
    press, row_count, run_sql, scroll_live_to, set_catalog, settle, shown, wait_notice,
};
use crate::cell_edit::{ADD_ROW_LABEL, DEFAULT_CELL_TEXT, NEW_ROW_EDITOR_LABEL};
use crate::fake_driver::FakeCatalog;
use crate::main_view::MainView;
use crate::query_state::{
    CHUNK_ROWS, EDIT_FETCHING_TEXT, EDIT_LAST_RESULT_TEXT, EDIT_READ_ONLY_TEXT,
};
use crate::result_panel::{RevertCell, SetCellEmpty, SetCellNull};
use crate::test_window::cell_id;

/// `fake_items` 다섯 행 뒤 첫 새 행의 보이는 번호.
const FIRST_NEW: usize = 5;

/// 새 행에서 편집기가 열린 칸(새 행 번호, 결과 열).
pub(super) fn editing_new(
    cx: &mut TestAppContext,
    view: &Entity<MainView>,
) -> Option<(usize, usize)> {
    cx.update(|cx| view.read(cx).results(cx).read(cx).editing_new_cell(cx))
}

/// 보이는 `row`행이 새 행이면 `col`열 칸의 글과 흐리게 그리는지.
pub(super) fn new_cell(
    cx: &mut TestAppContext,
    view: &Entity<MainView>,
    row: usize,
    col: usize,
) -> Option<(String, bool)> {
    cx.update(|cx| {
        view.read(cx)
            .results(cx)
            .read(cx)
            .new_cell_shown(row, col, cx)
    })
}

pub(super) fn new_rows(cx: &mut TestAppContext, view: &Entity<MainView>) -> usize {
    cx.update(|cx| view.read(cx).results(cx).read(cx).new_row_count(cx))
}

/// 새 행 칸 입력란(접근성 이름이 받은 행의 칸과 다르다)에 든 글.
fn new_editor_value(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find_by_label(NEW_ROW_EDITOR_LABEL.get())
            .and_then(|editor| editor.value().map(str::to_owned))
    })
    .expect("창이 열려 있다")
}

/// `cell`을 오른쪽 눌러 연 메뉴에서 `label` 항목을 누른다.
pub(super) fn click_menu(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    cell: ElementId,
    label: &str,
) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.right_click(cell, cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let at = {
            let scope = window.within("popup-menu");
            (0usize..)
                .map_while(|ix| scope.try_find(ix))
                .position(|item| item.label() == Some(label))
                .expect("메뉴에 그 항목이 있다")
        };
        window.within("popup-menu").click(at, cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
}

fn default_cell() -> (String, bool) {
    (DEFAULT_CELL_TEXT.get().to_owned(), true)
}

fn given(text: &str) -> (String, bool) {
    (text.to_owned(), false)
}

/// `행 추가`를 누르고(고칠 대상 판별을 기다린다) 새 행의 편집기가 열린 칸을 돌려준다.
pub(super) fn add_row(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
) -> (usize, usize) {
    click(cx, handle, "edit-add-row");
    let mut cell = None;
    settle(cx, |cx| {
        cell = editing_new(cx, view);
        cell.is_some()
    });
    cell.expect("새 행의 편집기가 열린다")
}

#[gpui_kit::test]
fn add_row_appends_editable_row(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    assert_eq!(
        button_label(cx, handle, "edit-add-row").as_deref(),
        Some(ADD_ROW_LABEL.get())
    );

    // 첫 고칠 수 있는 열(`id`)을 고르고 편집기를 연다. 입력란은 비었고 안내 글이 `기본값`이다.
    assert_eq!(add_row(cx, handle, &view), (0, ID));
    assert_eq!(selection(cx, &view), TableSelection::Cell(FIRST_NEW, ID));
    assert_eq!(new_editor_value(cx, handle).as_deref(), Some(""));
    assert_eq!(editor_value(cx, handle), None);
    assert_eq!(
        new_cell(cx, &view, FIRST_NEW, NAME_EN),
        Some(default_cell())
    );
    assert_eq!(new_cell(cx, &view, FIRST_NEW - 1, NAME_EN), None);
    assert_eq!(edit_count(cx, &view), 1);
    assert_eq!(shown(cx, handle, "edit-count").as_deref(), Some("변경 1건"));
    // 받은 행 수는 그대로다.
    assert_eq!(row_count(cx, &view), 5);

    // 바꾸지 않고 닫으면 값을 주지 않은 칸이다.
    press(cx, handle, "escape");
    assert_eq!(editing_new(cx, &view), None);
    assert_eq!(new_cell(cx, &view, FIRST_NEW, ID), Some(default_cell()));
    assert_eq!(edit_count(cx, &view), 1);
}

#[gpui_kit::test]
fn alt_insert_adds_row_and_typed_values_show(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    select_cell(cx, handle, &view, 0, NAME_EN);

    press(cx, handle, "alt-insert");
    settle(cx, |cx| editing_new(cx, &view).is_some());
    assert_eq!(editing_new(cx, &view), Some((0, ID)));
    type_in_editor(cx, handle, "42");
    press(cx, handle, "enter");
    assert_eq!(editing_new(cx, &view), None);
    assert_eq!(new_cell(cx, &view, FIRST_NEW, ID), Some(given("42")));

    // 새 행의 다른 칸도 두 번 눌러 고친다.
    super::edit::double_click(cx, handle, FIRST_NEW, NAME_EN);
    settle(cx, |cx| editing_new(cx, &view).is_some());
    assert_eq!(editing_new(cx, &view), Some((0, NAME_EN)));
    type_in_editor(cx, handle, "neo");
    press(cx, handle, "enter");
    assert_eq!(new_cell(cx, &view, FIRST_NEW, NAME_EN), Some(given("neo")));
    // 새 행 하나는 변경 1건이다.
    assert_eq!(edit_count(cx, &view), 1);

    // 두 번째 새 행은 첫 새 행 뒤다.
    select_cell(cx, handle, &view, FIRST_NEW, NAME_EN);
    press(cx, handle, "alt-insert");
    settle(cx, |cx| editing_new(cx, &view) == Some((1, ID)));
    assert_eq!(
        selection(cx, &view),
        TableSelection::Cell(FIRST_NEW + 1, ID)
    );
    assert_eq!(edit_count(cx, &view), 2);
}

#[gpui_kit::test]
fn null_and_revert_on_new_row(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    add_row(cx, handle, &view);
    press(cx, handle, "escape");

    select_cell(cx, handle, &view, FIRST_NEW, NAME_EN);
    dispatch(cx, handle, &SetCellNull);
    assert_eq!(
        new_cell(cx, &view, FIRST_NEW, NAME_EN),
        Some(("NULL".to_owned(), true))
    );
    let labels = menu_labels(cx, handle, cell_id(5, 2));
    assert!(labels.contains(&"이 셀 되돌리기".to_owned()), "{labels:?}");
    assert!(labels.contains(&"행 지우기".to_owned()), "{labels:?}");

    select_cell(cx, handle, &view, FIRST_NEW, NAME_EN);
    dispatch(cx, handle, &RevertCell);
    assert_eq!(
        new_cell(cx, &view, FIRST_NEW, NAME_EN),
        Some(default_cell())
    );
    // 칸을 되돌려도 새 행은 남는다.
    assert_eq!(new_rows(cx, &view), 1);
    assert_eq!(edit_count(cx, &view), 1);
}

/// 새 행의 글자 열 칸은 메뉴로 빈 글을 준다. 빈 입력란은 기본값 그대로다(#124).
#[gpui_kit::test]
fn empty_text_on_new_row(cx: &mut TestAppContext) {
    const EMPTY: &str = "빈 문자열로 바꾸기";
    let (handle, view, _, _fx) = items(cx);
    add_row(cx, handle, &view);
    press(cx, handle, "escape");

    click_menu(cx, handle, cell_id(FIRST_NEW, NAME_EN), EMPTY);
    assert_eq!(new_cell(cx, &view, FIRST_NEW, NAME_EN), Some(given("")));

    // 되돌리면 다시 기본값이다.
    select_cell(cx, handle, &view, FIRST_NEW, NAME_EN);
    dispatch(cx, handle, &RevertCell);
    assert_eq!(
        new_cell(cx, &view, FIRST_NEW, NAME_EN),
        Some(default_cell())
    );

    // 글자 열이 아닌 칸과 받은 행의 칸에는 항목이 없고, 액션이 와도 바꾸지 않는다.
    let labels = menu_labels(cx, handle, cell_id(FIRST_NEW, ID));
    assert!(!labels.contains(&EMPTY.to_owned()), "{labels:?}");
    let labels = menu_labels(cx, handle, cell_id(0, NAME_EN));
    assert!(!labels.contains(&EMPTY.to_owned()), "{labels:?}");
    select_cell(cx, handle, &view, FIRST_NEW, ID);
    dispatch(cx, handle, &SetCellEmpty);
    assert_eq!(new_cell(cx, &view, FIRST_NEW, ID), Some(default_cell()));
    let count = edit_count(cx, &view);
    select_cell(cx, handle, &view, 0, NAME_EN);
    dispatch(cx, handle, &SetCellEmpty);
    assert_eq!(edit_count(cx, &view), count);
}

#[gpui_kit::test]
fn delete_removes_new_rows_and_marks_received(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    add_row(cx, handle, &view);
    add_row(cx, handle, &view);
    type_in_editor(cx, handle, "7");
    press(cx, handle, "enter");
    assert_eq!(new_rows(cx, &view), 2);

    // 고른 새 행은 지울 표시 없이 바로 빠지고, 뒤 새 행이 당겨진다.
    select_cell(cx, handle, &view, FIRST_NEW, ID);
    press(cx, handle, "delete");
    assert_eq!(new_rows(cx, &view), 1);
    assert_eq!(new_cell(cx, &view, FIRST_NEW, ID), Some(given("7")));
    assert_eq!(new_cell(cx, &view, FIRST_NEW + 1, ID), None);
    assert_eq!(selection(cx, &view), TableSelection::None);

    // 받은 행과 새 행에 걸친 범위: 받은 행은 지울 표시, 새 행은 뺀다.
    select_cell(cx, handle, &view, FIRST_NEW - 1, ID);
    press(cx, handle, "shift-down");
    press(cx, handle, "delete");
    assert_eq!(new_rows(cx, &view), 0);
    assert!(row_deleted(cx, &view, FIRST_NEW - 1));
    assert_eq!(edit_count(cx, &view), 1);
}

#[gpui_kit::test]
fn menu_deletes_new_row_while_editing_another(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    add_row(cx, handle, &view);
    press(cx, handle, "escape");
    add_row(cx, handle, &view);
    type_in_editor(cx, handle, "9");

    // 다른 새 행을 오른쪽 누르면 편집기를 적용하고 메뉴를 연다. 그 행을 빼면 뒤 새 행이 당겨진다.
    click_menu(cx, handle, cell_id(5, 0), "행 지우기");

    assert_eq!(editing_new(cx, &view), None);
    assert_eq!(new_rows(cx, &view), 1);
    assert_eq!(new_cell(cx, &view, FIRST_NEW, ID), Some(given("9")));
    assert_eq!(edit_count(cx, &view), 1);
}

#[gpui_kit::test]
fn add_row_refused_on_read_only_connection(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    let mut catalog = FakeCatalog::default();
    catalog.add_fake_items();
    set_catalog(&state, catalog);
    add_marked_connection(cx, handle, &view, "읽기 PG", false, true);
    connect_item(cx, handle, &view, &state, 0);
    run_sql(cx, handle, &view, ITEMS);

    click(cx, handle, "edit-add-row");

    assert_eq!(wait_notice(cx, handle), EDIT_READ_ONLY_TEXT.get());
    assert_eq!(new_rows(cx, &view), 0);
    assert_eq!(editing_new(cx, &view), None);
}

#[gpui_kit::test]
fn add_row_on_pinned_tab_refused(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    click(cx, handle, "pin-tab");
    cx.run_until_parked();
    assert!(!exists(cx, handle, "edit-add-row"));

    click_cell(cx, handle, 0, NAME_EN);
    press(cx, handle, "alt-insert");

    assert_eq!(wait_notice(cx, handle), EDIT_LAST_RESULT_TEXT.get());
    assert_eq!(new_rows(cx, &view), 0);
}

#[gpui_kit::test]
fn add_row_hidden_without_table_columns(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connect_items(cx);
    run_sql(cx, handle, &view, "fake rows 5");

    assert!(!exists(cx, handle, "edit-add-row"));
}

#[gpui_kit::test]
fn open_result_stops_fetching_with_new_rows(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connect_items(cx);
    run_sql(cx, handle, &view, "select * from fake_items limit 3000");
    assert_eq!(row_count(cx, &view), CHUNK_ROWS);

    // 새 행은 표 끝이라 그 칸을 고르면 끝까지 스크롤한다. 그래도 다음 묶음을 요청하지 않는다.
    assert_eq!(add_row(cx, handle, &view), (0, ID));
    press(cx, handle, "escape");
    scroll_live_to(cx, handle, &view, CHUNK_ROWS);
    assert!(!chunk_pending(cx, &view));
    std::thread::sleep(std::time::Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(row_count(cx, &view), CHUNK_ROWS);
    assert_eq!(
        new_cell(cx, &view, CHUNK_ROWS, NAME_EN),
        Some(default_cell())
    );

    // 새 행을 빼면 다시 받는다.
    select_cell(cx, handle, &view, CHUNK_ROWS, ID);
    press(cx, handle, "delete");
    scroll_live_to(cx, handle, &view, CHUNK_ROWS - 1);
    settle(cx, |cx| row_count(cx, &view) > CHUNK_ROWS);
}

/// 결과의 다음 묶음을 요청해 둔 동안인지.
fn chunk_pending(cx: &mut TestAppContext, view: &Entity<MainView>) -> bool {
    cx.update(|cx| view.read(cx).results(cx).read(cx).state(cx).chunk_pending())
}

/// 다음 묶음을 요청해 둔 동안에는 행을 더하지 않는다. 그 묶음이 새 행 앞에 붙으면 고른 칸(새 행)이 받은 행을
/// 가리키게 된다. 묶음이 온 뒤에는 더한다.
#[gpui_kit::test]
fn add_row_waits_for_requested_chunk(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connect_items(cx);
    state.hold_later_chunks.store(true, Ordering::SeqCst);
    run_sql(cx, handle, &view, "select * from fake_items limit 3000");
    assert_eq!(row_count(cx, &view), CHUNK_ROWS);
    scroll_live_to(cx, handle, &view, CHUNK_ROWS - 1);
    settle(cx, |cx| chunk_pending(cx, &view));

    // 처음 고치려 하면 고칠 수 있는지 판별한 뒤에 더하려 한다. 그때 묶음을 기다리는 중이라 더하지 않는다.
    click(cx, handle, "edit-add-row");
    settle(cx, |cx| {
        shown(cx, handle, "result-notice").as_deref() == Some(EDIT_FETCHING_TEXT.get())
    });
    assert_eq!(new_rows(cx, &view), 0);
    assert_eq!(editing_new(cx, &view), None);

    // 묶음이 오면 더한다. 새 행은 그 묶음 뒤다.
    scroll_live_to(cx, handle, &view, 0);
    state.release.notify_one();
    settle(cx, |cx| {
        row_count(cx, &view) == 2 * CHUNK_ROWS && !chunk_pending(cx, &view)
    });
    assert_eq!(add_row(cx, handle, &view), (0, ID));
    assert_eq!(
        selection(cx, &view),
        TableSelection::Cell(2 * CHUNK_ROWS, ID)
    );
}

#[gpui_kit::test]
fn add_row_on_empty_result(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connect_items(cx);
    run_sql(cx, handle, &view, "select * from fake_items limit 0");
    assert_eq!(row_count(cx, &view), 0);

    assert_eq!(add_row(cx, handle, &view), (0, ID));
    assert_eq!(new_cell(cx, &view, 0, NAME_EN), Some(default_cell()));
}

#[gpui_kit::test]
fn new_row_stays_last_when_sorted(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    add_row(cx, handle, &view);
    type_in_editor(cx, handle, "0");
    press(cx, handle, "enter");

    click_sort(cx, handle, ID);
    click_sort(cx, handle, ID);

    assert_eq!(new_cell(cx, &view, FIRST_NEW, ID), Some(given("0")));
    assert_eq!(new_cell(cx, &view, 0, ID), None);
    assert_eq!(editing(cx, &view), None);
}
