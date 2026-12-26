//! 결과 열 숨기기(#166): 메뉴와 단축키로 숨기고 `숨긴 열 N개` 단추에서 다시 보인다. 숨긴 열은 복사, 내보내기, 레코드 보기에서
//! 빠지고, 정렬·필터·저장하지 않은 변경은 남는다.

use dadb_core::{ColumnKind, FilterOp, RowFilter};
use gpui_kit::component::table::{TableDelegate as _, TableSelection};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Pixels, TestAppContext, point, px};

use super::add_row::click_menu;
use super::edit::{
    self, ID, ITEMS, NAME_EN, connect_items, dispatch, double_click, edit_count, items,
    select_cell, selection, type_in_editor, wait_editing,
};
use super::filter::menu_labels;
use super::folders::pick_submenu;
use super::range::shift_select;
use super::server_filter::filter;
use super::{
    button_label, click, click_sort, clipboard, connected, csv_lines, executed, exists, export_to,
    live_cell, open_export, press, query_state, render, row_count, run_sql, select_shown, settle,
    settled, shown, wait_notice,
};
use crate::fake_result::fake_columns;
use crate::main_view::MainView;
use crate::result_panel::SetCellNull;
use crate::test_window::cell_id;

const EMAIL: usize = 3;
const HIDE: &str = "열 숨기기";
const HIDE_NULL: &str = "모두 NULL인 열 숨기기";
const HIDE_KEY: &str = "alt-shift-h";
const BUTTON: &str = "hidden-columns";

/// 보이는 탭의 표가 그리는 열 이름.
fn columns(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<String> {
    cx.update(|cx| {
        let table = view.read(cx).results(cx).read(cx).shown_table().read(cx);
        let delegate = table.delegate();
        (0..delegate.columns_count(cx))
            .map(|ix| delegate.column(ix, cx).name.to_string())
            .collect()
    })
}

/// 앞의 네 열 이름.
fn first_columns(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<String> {
    let mut names = columns(cx, view);
    names.truncate(4);
    names
}

fn widths(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<Pixels> {
    let count = columns(cx, view).len();
    cx.update(|cx| {
        let table = view.read(cx).results(cx).read(cx).shown_table().read(cx);
        (0..count).filter_map(|ix| table.col_width(ix)).collect()
    })
}

/// `숨긴 열 N개` 단추를 눌러 연 메뉴에서 `label`을 고른다.
fn show_again(cx: &mut TestAppContext, handle: AnyWindowHandle, label: &str) {
    render(cx, handle);
    click(cx, handle, BUTTON);
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let at = {
            let scope = window.within("popup-menu");
            (0usize..)
                .map_while(|ix| scope.try_find(ix))
                .position(|item| item.label() == Some(label))
                .expect("메뉴에 그 열이 있다")
        };
        window.within("popup-menu").click(at, cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
}

fn hide(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    (row, col): (usize, usize),
) {
    select_cell(cx, handle, view, row, col);
    press(cx, handle, HIDE_KEY);
    cx.run_until_parked();
}

#[gpui_kit::test]
fn columns_are_hidden_and_shown_again(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    let all = columns(cx, &view);
    assert!(!exists(cx, handle, BUTTON), "숨긴 열이 없으면 없다");

    // 키: 고른 범위의 열이 모두 숨고, 같은 행에서 그 자리에 온 셀을 고른다.
    shift_select(cx, handle, (2, 1), (4, NAME_EN));
    press(cx, handle, HIDE_KEY);
    cx.run_until_parked();
    assert_eq!(
        first_columns(cx, &view),
        ["id", "email", "is_active", "age"]
    );
    assert_eq!(
        button_label(cx, handle, BUTTON).as_deref(),
        Some("숨긴 열 2개")
    );
    assert_eq!(selection(cx, &view), TableSelection::Cell(4, 1));
    assert_eq!(
        live_cell(cx, &view, 4, 1).as_deref(),
        Some("user5@example.com")
    );

    // 메뉴: 머리글로 고른 열을 숨긴다.
    select_shown(cx, handle, &view, |table, cx| table.set_selected_col(1, cx));
    click_menu(cx, handle, cell_id(0, 1), HIDE);
    assert_eq!(
        first_columns(cx, &view),
        ["id", "is_active", "age", "score"]
    );
    assert_eq!(selection(cx, &view), TableSelection::Column(1));

    // 하나씩 보이면 원래 자리로 온다. 고른 열은 그 열을 따라간다.
    show_again(cx, handle, "name_en");
    assert_eq!(
        first_columns(cx, &view),
        ["id", "name_en", "is_active", "age"]
    );
    assert_eq!(selection(cx, &view), TableSelection::Column(2));
    show_again(cx, handle, "모두 표시");
    assert_eq!(columns(cx, &view), all);
    assert!(!exists(cx, handle, BUTTON));
}

#[gpui_kit::test]
fn moved_columns_come_back_to_their_place(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 3");
    hide(cx, handle, &view, (0, 1));
    // id를 name_en 뒤로 옮긴다.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.drag_to(("col-header", 0usize), ("col-header", 1usize), cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    assert_eq!(
        first_columns(cx, &view),
        ["name_en", "id", "email", "is_active"]
    );

    show_again(cx, handle, "name_ko");
    assert_eq!(
        first_columns(cx, &view),
        ["name_ko", "name_en", "id", "email"]
    );
    assert_eq!(live_cell(cx, &view, 0, 2).as_deref(), Some("1"));
}

/// 복사, 내보낸 파일, 레코드 보기는 보이는 열만 쓴다.
#[gpui_kit::test]
fn hidden_columns_are_left_out(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake tricky");
    hide(cx, handle, &view, (0, 1));
    assert_eq!(columns(cx, &view), ["id", "amount", "at"]);

    shift_select(cx, handle, (0, 0), (2, 1));
    press(cx, handle, "ctrl-c");
    assert_eq!(wait_notice(cx, handle), "범위를 복사했습니다(3행 × 2열)");
    assert_eq!(clipboard(cx).as_deref(), Some("1\t1234.50\n2\t\n3\t-0.5"));

    open_export(cx, handle);
    assert_eq!(
        shown(cx, handle, "export-hidden-columns").as_deref(),
        Some("숨긴 열 1개는 내보내지 않습니다")
    );
    click(cx, handle, "export-cancel");
    cx.run_until_parked();
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let path = dir.path().join("rows.csv");
    export_to(cx, handle, &path);
    wait_notice(cx, handle);
    settle(cx, |_| path.exists());
    let lines = csv_lines(&path);
    assert_eq!(lines[0], "id,amount,at");
    assert_eq!(lines.len(), 4);

    select_cell(cx, handle, &view, 0, 0);
    press(cx, handle, "shift-f7");
    assert_eq!(
        shown(cx, handle, ("record-name", 1usize)).as_deref(),
        Some("amount")
    );
    assert!(!exists(cx, handle, ("record-name", 3usize)));
}

/// 키를 숨겨도 만든 문장은 키로 행을 찾는다. `SET`에는 보이는 열만 있다.
#[gpui_kit::test]
fn hidden_keys_still_find_their_row(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    hide(cx, handle, &view, (0, ID));
    shift_select(cx, handle, (1, 1), (1, 2));
    pick_submenu(cx, handle, cell_id(1, 1), "다른 형식으로 복사", "UPDATE 문");
    settle(cx, |cx| clipboard(cx).is_some());
    assert_eq!(
        clipboard(cx).as_deref(),
        Some(
            "UPDATE public.fake_items SET name_en = 'user2', email = 'user2@example.com' \
             WHERE id = 2;"
        )
    );
}

#[gpui_kit::test]
fn sort_and_filter_of_a_hidden_column_stay(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    click_sort(cx, handle, ID); // 내림차순
    let below_four =
        RowFilter::new(ID, FilterOp::Less, "4", ColumnKind::Int).expect("맞는 조건이다");
    filter(cx, handle, &view, vec![below_four]);
    hide(cx, handle, &view, (0, ID));

    assert_eq!(first_columns(cx, &view)[0], "name_ko");
    let names: Vec<_> = (0..3).map(|row| live_cell(cx, &view, row, 1)).collect();
    assert_eq!(
        names,
        ["user3", "user2", "user1"].map(|name| Some(name.to_owned()))
    );
    assert_eq!(live_cell(cx, &view, 3, 1), None);
}

/// 저장하지 않은 변경은 바꾼 값으로 본다. 값이 하나라도 있는 열은 남는다.
#[gpui_kit::test]
fn columns_without_values_are_hidden_together(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    let all = columns(cx, &view);
    click_menu(cx, handle, cell_id(0, 0), HIDE_NULL);
    assert_eq!(
        wait_notice(cx, handle),
        "받은 행에 모두 NULL인 열이 없습니다"
    );
    assert_eq!(columns(cx, &view), all);

    let last_row = row_count(cx, &view) - 1;
    shift_select(cx, handle, (0, NAME_EN), (last_row, EMAIL));
    dispatch(cx, handle, &SetCellNull);
    settle(cx, |cx| edit_count(cx, &view) == 5);
    edit::edit(cx, handle, &view, (1, EMAIL), "one@example.com");
    click_menu(cx, handle, cell_id(0, 0), HIDE_NULL);
    settle(cx, |cx| columns(cx, &view).len() < all.len());
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some("모두 NULL인 열 1개를 숨겼습니다")
    );
    assert_eq!(
        first_columns(cx, &view),
        ["id", "name_ko", "email", "is_active"]
    );
    assert_eq!(edit_count(cx, &view), 5, "변경은 그대로다");
}

#[gpui_kit::test]
fn one_column_always_stays(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake tricky");
    shift_select(cx, handle, (0, 0), (0, 3));
    assert!(!menu_labels(cx, handle, cell_id(0, 1)).contains(&HIDE.to_owned()));
    press(cx, handle, HIDE_KEY);
    assert_eq!(wait_notice(cx, handle), "모든 열을 숨길 수는 없습니다");
    assert_eq!(columns(cx, &view).len(), 4);

    // 행을 고르면 숨길 열을 모른다.
    select_shown(cx, handle, &view, |table, cx| table.set_selected_row(0, cx));
    press(cx, handle, HIDE_KEY);
    assert_eq!(
        wait_notice(cx, handle),
        "숨길 열의 셀이나 머리글을 먼저 선택하세요"
    );
}

/// 칸을 고치다가 숨기면 친 값을 적용하고 숨긴다.
#[gpui_kit::test]
fn open_editor_is_applied_first(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    double_click(cx, handle, 0, NAME_EN);
    wait_editing(cx, handle, &view);
    type_in_editor(cx, handle, "바꿈");
    press(cx, handle, HIDE_KEY);
    cx.run_until_parked();

    assert_eq!(edit::editing(cx, &view), None);
    assert_eq!(
        first_columns(cx, &view),
        ["id", "name_ko", "email", "is_active"]
    );
    assert_eq!(edit_count(cx, &view), 1);
    show_again(cx, handle, "모두 표시");
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("바꿈"));
}

/// 끌어 바꾼 너비는 다른 열을 숨기고 다시 보여도, 그 열을 숨겼다 다시 보여도 남는다.
#[gpui_kit::test]
fn changed_widths_stay(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 3");
    let before = widths(cx, &view);
    drag_edge(cx, handle, ID);
    let wide = widths(cx, &view);
    assert!(wide[ID] > before[ID], "{before:?} → {wide:?}");

    hide(cx, handle, &view, (0, 1));
    assert_eq!(widths(cx, &view)[ID], wide[ID]);
    hide(cx, handle, &view, (0, ID));
    show_again(cx, handle, "모두 표시");
    assert_eq!(widths(cx, &view), wide);
}

/// 고정한 결과와 서버에서 다시 정렬한 결과는 숨긴 열을 이어받는다. 새로 실행하면 모두 보인다.
#[gpui_kit::test]
fn pinned_and_resorted_results_keep_hidden_columns(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "select fake rows 2500");
    hide(cx, handle, &view, (0, 1));
    let left = columns(cx, &view);

    click_sort(cx, handle, ID); // 내림차순
    let sent = executed(&state).len();
    render(cx, handle);
    click(cx, handle, "server-view");
    settle(cx, |cx| {
        render(cx, handle);
        executed(&state).len() > sent && settled(&query_state(cx, &view))
    });
    assert_eq!(live_cell(cx, &view, 0, 0).as_deref(), Some("2500"));
    assert_eq!(columns(cx, &view), left);
    assert_eq!(widths(cx, &view).len(), left.len());

    render(cx, handle);
    click(cx, handle, "pin-tab");
    cx.run_until_parked();
    assert_eq!(columns(cx, &view), left, "고정한 탭");
    show_again(cx, handle, "모두 표시");

    run_sql(cx, handle, &view, "select fake rows 5");
    assert_eq!(columns(cx, &view).len(), fake_columns().len());
    assert!(!exists(cx, handle, BUTTON));
}

/// 숨긴 채로 행을 더하면 보이는 칸에서 고치기 시작한다. 바꾼 너비도 그대로다.
#[gpui_kit::test]
fn new_rows_start_at_a_shown_column(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connect_items(cx);
    run_sql(cx, handle, &view, ITEMS);
    hide(cx, handle, &view, (0, ID));
    drag_edge(cx, handle, 0);
    let wide = widths(cx, &view);
    render(cx, handle);
    click(cx, handle, "edit-add-row");
    settle(cx, |cx| {
        render(cx, handle);
        edit::selection(cx, &view) == TableSelection::Cell(5, 0)
    });
    assert_eq!(first_columns(cx, &view)[0], "name_ko");
    assert_eq!(widths(cx, &view), wide);
}

/// `col`열 머리글의 오른쪽 끝을 오른쪽으로 끈다.
fn drag_edge(cx: &mut TestAppContext, handle: AnyWindowHandle, col: usize) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let header = window.find(("col-header", col)).bounds();
        let from = point(header.right() - px(1.), header.center().y);
        window.drag(from, from + point(px(120.), px(0.)), cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
}
