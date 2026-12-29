//! 셀 편집 2(#71) 3단계: 결과 표에서 고치기. 고칠 대상은 처음 고칠 때 트리 연결로 한 번 판별한다. 고친 값은
//! 표에 덮어 보이고 받은 행은 그대로다. 저장은 [`super::edit_save`]에 있다.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use dadb_core::{ColumnKind, FilterOp, NotEditable, RowFilter, SqlDialect, edit_value};
use gpui_kit::component::table::{ColumnSort, TableSelection};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{Action, AnyWindowHandle, AppContext as _, Entity, Focusable as _, TestAppContext};

use super::filter::menu_labels;
use super::{
    ConnectionStatus, Fixture, add_marked_connection, calls, click, connect_item, connect_with,
    exists, live_cell, open_main_view, press, query_state, render, row_count, run_sql,
    select_shown, set_catalog, settle, shown, type_and_run, wait_notice, wait_saved, wait_shown,
};
use crate::cell_edit::EDITOR_LABEL;
use crate::fake_driver::{FakeCatalog, FakeState};
use crate::main_view::MainView;
use crate::query_state::{
    EDIT_CATALOG_CLOSED_TEXT, EDIT_CHECKING_TEXT, EDIT_LAST_RESULT_TEXT, EDIT_LIMIT_TEXT,
    EDIT_MULTILINE_TEXT, EDIT_READ_ONLY_TEXT, QueryState,
};
use crate::result_panel::{RevertCell, SetCellNull};
use crate::test_window::cell_id;

pub(super) const ITEMS: &str = "select * from fake_items limit 5";
/// `fake_items`의 열. 값은 [`crate::fake_result`]가 행 번호로 정한다.
pub(super) const ID: usize = 0;
pub(super) const NAME_EN: usize = 2;
const MEMO: usize = 15;
/// 고칠 대상을 판별할 때 부르는 카탈로그 조회.
const COLUMNS_CALL: &str = "columns:public.fake_items";

/// 가짜 카탈로그에 `fake_items`를 넣고 연결한다.
pub(super) fn connect_items(
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>, Fixture) {
    let (handle, view, state, fixture) = open_main_view(cx);
    let mut catalog = FakeCatalog::default();
    catalog.add_fake_items();
    set_catalog(&state, catalog);
    let status = connect_with(cx, handle, &view, &state, "pw");
    assert!(
        matches!(status, ConnectionStatus::Connected { .. }),
        "{status:?}"
    );
    (handle, view, state, fixture)
}

/// [`connect_items`]하고 `fake_items` 다섯 행을 받는다.
pub(super) fn items(
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>, Fixture) {
    let (handle, view, state, fixture) = connect_items(cx);
    run_sql(cx, handle, &view, ITEMS);
    (handle, view, state, fixture)
}

pub(super) fn double_click(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    row: usize,
    col: usize,
) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.double_click(cell_id(row, col), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

pub(super) fn click_cell(cx: &mut TestAppContext, handle: AnyWindowHandle, row: usize, col: usize) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(cell_id(row, col), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// 보이는 탭에서 `row`행 `col`열 셀을 고르고 표에 포커스를 준다.
pub(super) fn select_cell(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    row: usize,
    col: usize,
) {
    select_shown(cx, handle, view, |table, cx| {
        table.set_selected_cell(row, col, cx);
    });
}

/// 포커스가 있는 곳에 동작을 보낸다.
pub(super) fn dispatch(cx: &mut TestAppContext, handle: AnyWindowHandle, action: &dyn Action) {
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_action(action.boxed_clone(), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// 편집기가 열린 칸(받은 행, 결과 열).
pub(super) fn editing(cx: &mut TestAppContext, view: &Entity<MainView>) -> Option<(usize, usize)> {
    cx.update(|cx| view.read(cx).results(cx).read(cx).editing_cell(cx))
}

/// 편집기가 열릴 때까지(고칠 대상 판별을 기다린다) 돌리고 그 칸을 돌려준다.
pub(super) fn wait_editing(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
) -> (usize, usize) {
    let mut cell = None;
    settle(cx, |cx| {
        render(cx, handle);
        cell = editing(cx, view);
        cell.is_some()
    });
    cell.unwrap()
}

/// 고칠 수 있는지 확인한다는 알림이 다른 알림으로 바뀔 때까지 기다려 그 글을 돌려준다.
fn wait_answer(cx: &mut TestAppContext, handle: AnyWindowHandle) -> String {
    let mut notice = String::new();
    settle(cx, |cx| {
        notice = wait_notice(cx, handle);
        notice != EDIT_CHECKING_TEXT.get()
    });
    notice
}

/// 편집기에 든 글.
pub(super) fn editor_value(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find_by_label(EDITOR_LABEL.get())
            .and_then(|editor| editor.value().map(str::to_owned))
    })
    .unwrap()
}

/// 편집기에 포커스가 있는지.
fn editor_focused(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find_by_label(EDITOR_LABEL.get())
            .and_then(|editor| editor.focused())
            == Some(true)
    })
    .unwrap()
}

/// 편집기의 글을 모두 `text`로 바꾼다.
pub(super) fn type_in_editor(cx: &mut TestAppContext, handle: AnyWindowHandle, text: &str) {
    cx.update_window(handle, |_, window, cx| {
        window.press("ctrl-a", cx);
        window.input(text, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// 저장하지 않은 변경 건수.
pub(super) fn edit_count(cx: &mut TestAppContext, view: &Entity<MainView>) -> usize {
    cx.update(|cx| view.read(cx).results(cx).read(cx).edit_count(cx))
}

/// 보이는 `row`행 `col`열이 바뀐 칸으로 보이는지.
pub(super) fn cell_edited(
    cx: &mut TestAppContext,
    view: &Entity<MainView>,
    row: usize,
    col: usize,
) -> bool {
    cx.update(|cx| view.read(cx).results(cx).read(cx).cell_edited(row, col, cx))
}

/// 보이는 `row`행이 지울 행으로 보이는지.
pub(super) fn row_deleted(cx: &mut TestAppContext, view: &Entity<MainView>, row: usize) -> bool {
    cx.update(|cx| view.read(cx).results(cx).read(cx).row_deleted(row, cx))
}

pub(super) fn selection(cx: &mut TestAppContext, view: &Entity<MainView>) -> TableSelection {
    cx.update(|cx| {
        view.read(cx)
            .results(cx)
            .read(cx)
            .shown_table()
            .read(cx)
            .selection()
    })
}

/// 결과 표에 포커스가 있는지.
fn table_focused(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
) -> bool {
    let table = cx.update(|cx| view.read(cx).results(cx).read(cx).shown_table().clone());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        table.focus_handle(cx).contains_focused(window, cx)
    })
    .unwrap()
}

/// `row`행 `col`열을 두 번 눌러 편집기를 열고 `text`로 바꾼 뒤 Enter.
pub(super) fn edit(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    (row, col): (usize, usize),
    text: &str,
) {
    double_click(cx, handle, row, col);
    wait_editing(cx, handle, view);
    type_in_editor(cx, handle, text);
    press(cx, handle, "enter");
    assert_eq!(editing(cx, view), None);
}

#[gpui_kit::test]
fn double_click_opens_cell_editor_after_target_loads(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);

    double_click(cx, handle, 1, NAME_EN);

    assert_eq!(wait_editing(cx, handle, &view), (1, NAME_EN));
    assert_eq!(editor_value(cx, handle).as_deref(), Some("user2"));
    assert!(editor_focused(cx, handle));
    assert_eq!(calls(&state, COLUMNS_CALL), 1);

    // 판별은 결과마다 한 번이다.
    press(cx, handle, "escape");
    double_click(cx, handle, 2, NAME_EN);
    assert_eq!(wait_editing(cx, handle, &view), (2, NAME_EN));
    assert_eq!(editor_value(cx, handle).as_deref(), Some("user3"));
    assert_eq!(calls(&state, COLUMNS_CALL), 1);
}

#[gpui_kit::test]
fn f2_opens_editor_and_enter_applies(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    select_cell(cx, handle, &view, 0, NAME_EN);

    press(cx, handle, "f2");
    assert_eq!(wait_editing(cx, handle, &view), (0, NAME_EN));
    type_in_editor(cx, handle, "renamed");
    press(cx, handle, "enter");

    assert_eq!(editing(cx, &view), None);
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("renamed"));
    assert!(cell_edited(cx, &view, 0, NAME_EN));
    assert!(!cell_edited(cx, &view, 1, NAME_EN));
    assert_eq!(edit_count(cx, &view), 1);
    assert_eq!(shown(cx, handle, "edit-count").as_deref(), Some("변경 1건"));
}

#[gpui_kit::test]
fn escape_cancels_cell_edit_without_clearing_selection(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    select_cell(cx, handle, &view, 0, NAME_EN);
    press(cx, handle, "f2");
    wait_editing(cx, handle, &view);
    type_in_editor(cx, handle, "typed");

    press(cx, handle, "escape");

    assert_eq!(editing(cx, &view), None);
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("user1"));
    assert_eq!(edit_count(cx, &view), 0);
    assert_eq!(selection(cx, &view), TableSelection::Cell(0, NAME_EN));
    assert!(!exists(cx, handle, "edit-count"));
}

#[gpui_kit::test]
fn clicking_another_cell_applies_edit(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    double_click(cx, handle, 0, NAME_EN);
    wait_editing(cx, handle, &view);
    type_in_editor(cx, handle, "moved");

    click_cell(cx, handle, 1, NAME_EN);

    assert_eq!(editing(cx, &view), None);
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("moved"));
    assert_eq!(edit_count(cx, &view), 1);
    assert_eq!(selection(cx, &view), TableSelection::Cell(1, NAME_EN));
}

#[gpui_kit::test]
fn bad_value_keeps_editor_open_with_reason(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    double_click(cx, handle, 0, ID);
    wait_editing(cx, handle, &view);
    type_in_editor(cx, handle, "abc");

    press(cx, handle, "enter");

    let reason = edit_value("abc", ColumnKind::Int, SqlDialect::Postgres)
        .unwrap_err()
        .to_string();
    assert_eq!(wait_notice(cx, handle), reason);
    assert_eq!(editing(cx, &view), Some((0, ID)));
    assert_eq!(editor_value(cx, handle).as_deref(), Some("abc"));
    assert_eq!(edit_count(cx, &view), 0);

    // 아래 키도 적용하지 못하면 다른 칸으로 가지 않는다.
    press(cx, handle, "down");
    assert_eq!(editing(cx, &view), Some((0, ID)));
    assert_eq!(selection(cx, &view), TableSelection::Cell(0, ID));

    // 고쳐 적용하면 까닭이 사라진다.
    type_in_editor(cx, handle, "42");
    press(cx, handle, "enter");
    assert_eq!(editing(cx, &view), None);
    assert_eq!(live_cell(cx, &view, 0, ID).as_deref(), Some("42"));
    assert!(!exists(cx, handle, "result-notice"));
}

#[gpui_kit::test]
fn not_editable_result_shows_reason(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connect_items(cx);
    // 테이블 하나를 읽는 SQL이 아니다(조인 결과와 같은 까닭).
    run_sql(cx, handle, &view, "fake rows 5");

    double_click(cx, handle, 0, NAME_EN);

    assert_eq!(
        wait_notice(cx, handle),
        NotEditable::NotOneRelation.to_string()
    );
    assert_eq!(editing(cx, &view), None);
    // 다시 고치려 해도 묻지 않고 같은 까닭이다.
    select_cell(cx, handle, &view, 1, NAME_EN);
    press(cx, handle, "f2");
    assert_eq!(
        shown(cx, handle, "result-notice"),
        Some(NotEditable::NotOneRelation.to_string())
    );
    assert_eq!(editing(cx, &view), None);
    assert_eq!(calls(&state, COLUMNS_CALL), 0);
}

#[gpui_kit::test]
fn read_only_connection_does_not_edit(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    let mut catalog = FakeCatalog::default();
    catalog.add_fake_items();
    set_catalog(&state, catalog);
    add_marked_connection(cx, handle, &view, "읽기 PG", false, true);
    connect_item(cx, handle, &view, &state, 0);
    run_sql(cx, handle, &view, ITEMS);

    double_click(cx, handle, 0, NAME_EN);

    assert_eq!(wait_notice(cx, handle), EDIT_READ_ONLY_TEXT.get());
    assert_eq!(editing(cx, &view), None);
    assert_eq!(calls(&state, COLUMNS_CALL), 0);
}

#[gpui_kit::test]
fn pinned_tab_does_not_edit(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    click(cx, handle, "pin-tab");
    cx.run_until_parked();

    click_cell(cx, handle, 0, NAME_EN);
    press(cx, handle, "f2");
    assert_eq!(wait_notice(cx, handle), EDIT_LAST_RESULT_TEXT.get());
    double_click(cx, handle, 0, NAME_EN);

    assert_eq!(wait_notice(cx, handle), EDIT_LAST_RESULT_TEXT.get());
    assert_eq!(editing(cx, &view), None);
    assert_eq!(calls(&state, COLUMNS_CALL), 0);
}

#[gpui_kit::test]
fn null_menu_and_delete_mark_and_revert(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    let labels = menu_labels(cx, handle, cell_id(0, 2));
    assert!(
        labels.ends_with(&["편집", "NULL로 바꾸기", "행 지우기"].map(String::from)),
        "{labels:?}"
    );
    select_cell(cx, handle, &view, 0, NAME_EN);

    dispatch(cx, handle, &SetCellNull);
    settle(cx, |cx| edit_count(cx, &view) == 1);
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("NULL"));
    assert!(menu_labels(cx, handle, cell_id(0, 2)).contains(&"이 셀 되돌리기".to_owned()));

    // 범위가 걸친 행(1·2행)에 지울 표시를 한다.
    select_cell(cx, handle, &view, 1, ID);
    press(cx, handle, "shift-down");
    press(cx, handle, "delete");
    assert!(row_deleted(cx, &view, 1));
    assert!(row_deleted(cx, &view, 2));
    assert!(!row_deleted(cx, &view, 3));
    assert_eq!(edit_count(cx, &view), 3);
    assert!(menu_labels(cx, handle, cell_id(1, 0)).contains(&"지우기 취소".to_owned()));

    // 다시 누르면 표시를 푼다.
    select_cell(cx, handle, &view, 2, ID);
    press(cx, handle, "delete");
    assert!(!row_deleted(cx, &view, 2));
    assert_eq!(edit_count(cx, &view), 2);

    select_cell(cx, handle, &view, 0, NAME_EN);
    dispatch(cx, handle, &RevertCell);
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("user1"));
    assert_eq!(edit_count(cx, &view), 1);

    click(cx, handle, "edit-revert");
    assert_eq!(edit_count(cx, &view), 0);
    assert!(!row_deleted(cx, &view, 1));
    assert!(!exists(cx, handle, "edit-count"));
}

#[gpui_kit::test]
fn multiline_value_points_to_value_panel(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    // 오른쪽 끝 열이라 골라서 화면에 들인다.
    select_cell(cx, handle, &view, 0, MEMO);

    press(cx, handle, "f2");

    assert_eq!(wait_answer(cx, handle), EDIT_MULTILINE_TEXT.get());
    assert_eq!(editing(cx, &view), None);
}

#[gpui_kit::test]
fn editing_survives_sort_and_filter(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "first");

    // 내림차순: 받은 첫 행(id 1)이 맨 아래로 간다.
    cx.update(|cx| {
        let table = view.read(cx).results(cx).read(cx).shown_table().clone();
        table.update(cx, |table, _| {
            table.delegate_mut().apply_sort(ID, ColumnSort::Descending);
        });
    });
    assert_eq!(live_cell(cx, &view, 4, NAME_EN).as_deref(), Some("first"));
    assert!(cell_edited(cx, &view, 4, NAME_EN));

    let id_is_one = RowFilter::new(ID, FilterOp::Equal, "1", ColumnKind::Int).unwrap();
    cx.update(|cx| {
        let table = view.read(cx).results(cx).read(cx).shown_table().clone();
        table.update(cx, |table, _| {
            table.delegate_mut().apply_filters(vec![id_is_one]);
        });
    });
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("first"));
    assert!(cell_edited(cx, &view, 0, NAME_EN));
}

#[gpui_kit::test]
fn new_run_drops_edit_target_and_buffer(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "gone");

    // 저장하지 않은 변경을 버릴지 묻는다(4단계).
    type_and_run(cx, handle, &view, ITEMS);
    wait_shown(cx, handle, "losing-confirm");
    click(cx, handle, "losing-confirm");
    settle(cx, |cx| {
        edit_count(cx, &view) == 0 && matches!(query_state(cx, &view), QueryState::Done { .. })
    });

    assert_eq!(edit_count(cx, &view), 0);
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("user1"));
    double_click(cx, handle, 0, NAME_EN);
    wait_editing(cx, handle, &view);
    assert_eq!(calls(&state, COLUMNS_CALL), 2);
}

#[gpui_kit::test]
fn clicking_inside_editor_keeps_it_open(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    double_click(cx, handle, 0, NAME_EN);
    wait_editing(cx, handle, &view);
    type_in_editor(cx, handle, "keep");

    click_cell(cx, handle, 0, NAME_EN);
    double_click(cx, handle, 0, NAME_EN);
    // 오른쪽 누름은 표 메뉴를 열지 않는다(메뉴가 포커스를 가져가 편집기가 닫히지 않게). 입력란 자체의 메뉴는
    // Windows·macOS에서 OS 메뉴라 그려지지 않고, 그 밖의 OS에서는 띄우지 않는다(Linux CI가 본다).
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.right_click(cell_id(0, NAME_EN), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert!(!exists(cx, handle, "popup-menu"));
    assert_eq!(editing(cx, &view), Some((0, NAME_EN)));
    assert_eq!(editor_value(cx, handle).as_deref(), Some("keep"));
    assert_eq!(selection(cx, &view), TableSelection::Cell(0, NAME_EN));
    assert_eq!(edit_count(cx, &view), 0);
}

#[gpui_kit::test]
fn closing_editor_keeps_focus_on_table(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);

    edit(cx, handle, &view, (0, NAME_EN), "enter");
    assert!(table_focused(cx, handle, &view));

    double_click(cx, handle, 1, NAME_EN);
    wait_editing(cx, handle, &view);
    press(cx, handle, "escape");
    assert_eq!(editing(cx, &view), None);
    assert!(table_focused(cx, handle, &view));
}

#[gpui_kit::test]
fn arrow_keys_while_editing_apply(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    double_click(cx, handle, 1, NAME_EN);
    wait_editing(cx, handle, &view);
    type_in_editor(cx, handle, "down");

    press(cx, handle, "down");

    assert_eq!(editing(cx, &view), None);
    assert_eq!(live_cell(cx, &view, 1, NAME_EN).as_deref(), Some("down"));
    assert_eq!(selection(cx, &view), TableSelection::Cell(2, NAME_EN));
    assert!(table_focused(cx, handle, &view));

    press(cx, handle, "f2");
    wait_editing(cx, handle, &view);
    type_in_editor(cx, handle, "up");
    press(cx, handle, "up");
    assert_eq!(live_cell(cx, &view, 2, NAME_EN).as_deref(), Some("up"));
    assert_eq!(selection(cx, &view), TableSelection::Cell(1, NAME_EN));
    assert_eq!(edit_count(cx, &view), 2);
}

#[gpui_kit::test]
fn unchanged_text_is_not_an_edit(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    double_click(cx, handle, 0, NAME_EN);
    wait_editing(cx, handle, &view);

    press(cx, handle, "enter");

    assert_eq!(editing(cx, &view), None);
    assert_eq!(edit_count(cx, &view), 0);
    assert!(!cell_edited(cx, &view, 0, NAME_EN));

    // NULL로 바꾼 칸은 빈 글로 열린다. 그대로 Enter면 빈 문자열이 되지 않고 NULL이 남는다.
    select_cell(cx, handle, &view, 1, NAME_EN);
    dispatch(cx, handle, &SetCellNull);
    settle(cx, |cx| edit_count(cx, &view) == 1);
    press(cx, handle, "f2");
    wait_editing(cx, handle, &view);
    assert_eq!(editor_value(cx, handle).as_deref(), Some(""));
    press(cx, handle, "enter");
    assert_eq!(editing(cx, &view), None);
    assert_eq!(live_cell(cx, &view, 1, NAME_EN).as_deref(), Some("NULL"));
    assert_eq!(edit_count(cx, &view), 1);
}

#[gpui_kit::test]
fn marking_over_limit_is_refused(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connect_items(cx);
    run_sql(cx, handle, &view, "select * from fake_items limit 1100");
    select_cell(cx, handle, &view, 0, ID);
    // 범위를 마지막 행까지 넓힌다. 처음에는 받은 행 끝까지 넓히고 남은 행을 받는다. 다 받은 뒤 다시 넓힌다.
    press(cx, handle, "ctrl-shift-end");
    settle(cx, |cx| row_count(cx, &view) == 1100);
    press(cx, handle, "ctrl-shift-end");
    settle(cx, |cx| {
        render(cx, handle);
        cx.update(|cx| {
            view.read(cx)
                .results(cx)
                .read(cx)
                .shown_table()
                .read(cx)
                .delegate()
                .range_size()
        }) == Some((1100, 1))
    });

    press(cx, handle, "delete");

    assert_eq!(wait_answer(cx, handle), EDIT_LIMIT_TEXT.get());
    assert_eq!(edit_count(cx, &view), 0);
}

#[gpui_kit::test]
fn edit_target_released_catalog_clears_loading(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    state.hold_catalog_calls.store(true, Ordering::SeqCst);

    double_click(cx, handle, 0, NAME_EN);
    assert_eq!(wait_notice(cx, handle), EDIT_CHECKING_TEXT.get());

    // 연결을 지우면 트리 연결(모델)이 사라진다. 기다리던 판별은 오지 않는다.
    click(cx, handle, "conn-delete");
    settle(cx, |cx| exists(cx, handle, "conn-delete-confirm"));
    click(cx, handle, "conn-delete-confirm");
    wait_saved(cx, &view);
    settle(cx, |cx| {
        shown(cx, handle, "result-notice").as_deref() == Some(EDIT_CATALOG_CLOSED_TEXT.get())
    });
    assert_eq!(editing(cx, &view), None);
    state.release_catalog_calls();
}

#[gpui_kit::test]
fn unavailable_catalog_explains_edit(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    let mut catalog = FakeCatalog::default();
    catalog.add_fake_items();
    set_catalog(&state, catalog);
    state.refuse_catalog.store(true, Ordering::SeqCst);
    connect_with(cx, handle, &view, &state, "pw");
    run_sql(cx, handle, &view, ITEMS);

    double_click(cx, handle, 0, NAME_EN);

    let notice = wait_notice(cx, handle);
    assert!(
        notice.starts_with("편집할 수 있는지 알 수 없습니다: "),
        "{notice}"
    );
    assert_eq!(editing(cx, &view), None);
}
