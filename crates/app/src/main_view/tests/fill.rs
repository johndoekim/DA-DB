//! 행 복제와 여러 셀 붙여넣기(#157). 바꾼 것은 셀 편집과 같은 변경 목록에 쌓이고, 저장은 [`super::edit_save`]와
//! [`super::add_row_save`]의 길을 그대로 쓴다.

use dadb_core::{ColumnFill, ColumnKey};
use gpui_kit::component::table::TableSelection;
use gpui_kit::{AnyWindowHandle, ClipboardItem, Entity, TestAppContext};

use super::add_row::{add_row, click_menu, new_cell, new_rows};
use super::add_row_save::{open_save, shown_sql};
use super::edit::{
    ID, ITEMS, NAME_EN, cell_edited, click_cell, dispatch, double_click, edit, edit_count,
    editor_value, items, select_cell, selection, wait_editing,
};
use super::filter::menu_labels;
use super::range::range_size;
use super::{
    ConnectionStatus, click, connect_with, live_cell, open_main_view, press, run_sql, select_shown,
    set_catalog, settle, shown, wait_notice,
};
use crate::cell_edit::{DEFAULT_CELL_TEXT, DUPLICATE_ROW_LABEL, PASTE_LABEL};
use crate::fake_driver::FakeCatalog;
use crate::main_view::MainView;
use crate::query_state::{
    EDIT_LIMIT_TEXT, EDIT_NOT_TABLE_COLUMN_TEXT, PASTE_COLUMNS_TEXT, PASTE_PICK_TEXT,
    PASTE_ROWS_TEXT,
};
use crate::result_panel::{RevertCell, SetCellNull};
use crate::test_window::cell_id;

const EMAIL: usize = 3;
const AGE: usize = 5;
const SCORE: usize = 6;
/// `fake_items` 다섯 행 뒤 첫 새 행의 보이는 번호.
const FIRST_NEW: usize = 5;
const DUPLICATE_KEY: &str = "ctrl-alt-insert";
const PASTE_KEY: &str = "ctrl-v";

fn put_on_clipboard(cx: &mut TestAppContext, text: &str) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
}

/// `text`를 클립보드에 넣고 `row`행 `col`열에 붙여넣는다. 고칠 대상 판별과 알림을 기다려 알림을 돌려준다.
fn paste_at(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    (row, col): (usize, usize),
    text: &str,
) -> String {
    put_on_clipboard(cx, text);
    select_cell(cx, handle, view, row, col);
    paste(cx, handle)
}

fn paste(cx: &mut TestAppContext, handle: AnyWindowHandle) -> String {
    press(cx, handle, PASTE_KEY);
    let mut notice = String::new();
    settle(cx, |cx| {
        notice = wait_notice(cx, handle);
        !notice.contains("확인하는 중")
    });
    notice
}

fn cell(cx: &mut TestAppContext, view: &Entity<MainView>, row: usize, col: usize) -> String {
    live_cell(cx, view, row, col).expect("받은 행의 칸이다")
}

/// 새 행의 칸에 보이는 글. 흐린 글(기본값, NULL)은 괄호로 감싼다.
fn new_text(cx: &mut TestAppContext, view: &Entity<MainView>, row: usize, col: usize) -> String {
    match new_cell(cx, view, row, col).expect("새 행의 칸이다") {
        (text, true) => format!("({text})"),
        (text, false) => text,
    }
}

fn default_text() -> String {
    format!("({})", DEFAULT_CELL_TEXT.get())
}

/// 고친 값까지 보이는 대로 옮긴다. 한 열로 된 키는 비워 두고 그 칸을 고른다.
#[gpui_kit::test]
fn duplicate_copies_what_is_shown_but_the_key(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "고침");
    select_cell(cx, handle, &view, 0, EMAIL);

    press(cx, handle, DUPLICATE_KEY);

    assert_eq!(new_rows(cx, &view), 1);
    assert_eq!(new_text(cx, &view, FIRST_NEW, ID), default_text());
    assert_eq!(new_text(cx, &view, FIRST_NEW, NAME_EN), "고침");
    assert_eq!(new_text(cx, &view, FIRST_NEW, EMAIL), "user1@example.com");
    assert_eq!(selection(cx, &view), TableSelection::Cell(FIRST_NEW, ID));
    assert_eq!(edit_count(cx, &view), 2);

    open_save(cx, handle);
    let sql = shown_sql(cx, handle).expect("확인 창에 SQL이 보인다");
    let insert = sql
        .lines()
        .find(|line| line.starts_with("INSERT"))
        .expect("새 행을 넣는다");
    let columns = insert.split(") VALUES").next().unwrap_or_default();
    assert!(!columns.contains("\"id\""), "{columns}");
    assert!(insert.contains("'고침'"), "{insert}");
}

/// 범위가 걸친 행을 차례대로 복제한다. 새 행도 복제한다.
#[gpui_kit::test]
fn duplicate_takes_every_selected_row(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    select_cell(cx, handle, &view, 1, NAME_EN);
    press(cx, handle, "shift-down");

    click_menu(cx, handle, cell_id(1, NAME_EN), DUPLICATE_ROW_LABEL.get());
    settle(cx, |cx| new_rows(cx, &view) == 2);
    assert_eq!(new_text(cx, &view, FIRST_NEW, NAME_EN), "user2");
    assert_eq!(new_text(cx, &view, FIRST_NEW + 1, NAME_EN), "user3");

    select_cell(cx, handle, &view, FIRST_NEW + 1, NAME_EN);
    press(cx, handle, DUPLICATE_KEY);
    assert_eq!(new_rows(cx, &view), 3);
    assert_eq!(new_text(cx, &view, FIRST_NEW + 2, NAME_EN), "user3");
}

/// 여러 열로 된 키는 옮기고, 서버가 값을 정하는 열은 비운다.
#[gpui_kit::test]
fn duplicate_leaves_server_columns_to_the_server(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    let mut catalog = FakeCatalog::default();
    catalog.add_fake_items();
    let columns = catalog
        .columns
        .get_mut(&("public".to_owned(), "fake_items".to_owned()))
        .expect("방금 넣었다");
    for column in columns {
        match &*column.name {
            "name_en" => column.key = ColumnKey::Primary,
            "score" => column.fill = ColumnFill::Server,
            _ => {}
        }
    }
    set_catalog(&state, catalog);
    let status = connect_with(cx, handle, &view, &state, "pw");
    assert!(matches!(status, ConnectionStatus::Connected { .. }));
    run_sql(cx, handle, &view, ITEMS);
    select_cell(cx, handle, &view, 0, EMAIL);

    press(cx, handle, DUPLICATE_KEY);
    settle(cx, |cx| new_rows(cx, &view) == 1);

    assert_eq!(new_text(cx, &view, FIRST_NEW, ID), "1");
    assert_eq!(new_text(cx, &view, FIRST_NEW, NAME_EN), "user1");
    assert_eq!(new_text(cx, &view, FIRST_NEW, SCORE), default_text());
}

#[gpui_kit::test]
fn paste_fills_cells_from_the_selected_one(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);

    // 엑셀은 줄을 CRLF로 나누고 끝에도 붙인다.
    let notice = paste_at(
        cx,
        handle,
        &view,
        (1, NAME_EN),
        "가\ta@b.c\r\n나\t\"d\te\"\r\n",
    );

    assert_eq!(notice, "셀 4개에 붙여넣었습니다");
    assert_eq!(cell(cx, &view, 1, NAME_EN), "가");
    assert_eq!(cell(cx, &view, 1, EMAIL), "a@b.c");
    assert_eq!(cell(cx, &view, 2, NAME_EN), "나");
    assert!(cell_edited(cx, &view, 2, EMAIL));
    assert!(!cell_edited(cx, &view, 3, NAME_EN));
    // 변경 건수는 행으로 센다. 붙여넣은 칸이 모두 골라져 있다.
    assert_eq!(edit_count(cx, &view), 2);
    assert_eq!(range_size(cx, &view), Some((2, 2)));
    assert_eq!(selection(cx, &view), TableSelection::Cell(1, NAME_EN));

    // 골라져 있으므로 메뉴 하나로 모두 되돌린다.
    let labels = menu_labels(cx, handle, cell_id(1, NAME_EN));
    assert!(
        labels.contains(&"선택한 셀 되돌리기".to_owned()),
        "{labels:?}"
    );
    dispatch(cx, handle, &RevertCell);
    assert_eq!(edit_count(cx, &view), 0);
}

#[gpui_kit::test]
fn one_copied_cell_fills_the_whole_range(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    select_cell(cx, handle, &view, 0, NAME_EN);
    press(cx, handle, "shift-down");
    press(cx, handle, "shift-down");
    press(cx, handle, "shift-right");
    put_on_clipboard(cx, "같음");

    paste(cx, handle);

    for row in 0..3 {
        assert_eq!(cell(cx, &view, row, NAME_EN), "같음");
        assert_eq!(cell(cx, &view, row, EMAIL), "같음");
    }
    assert_eq!(edit_count(cx, &view), 3);
}

/// 표 전체를 복사해 제자리에 붙이면 아무것도 바뀌지 않는다. 타입마다 복사한 글이 같은 값으로 읽힌다.
#[gpui_kit::test]
fn pasting_a_copy_back_changes_nothing(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    let last = crate::fake_result::fake_columns().len() - 1;
    select_cell(cx, handle, &view, 0, 0);
    press(cx, handle, "ctrl-shift-end");
    for _ in 0..last {
        press(cx, handle, "shift-right");
    }
    assert_eq!(range_size(cx, &view), Some((5, last + 1)));
    press(cx, handle, "ctrl-c");
    settle(cx, |cx| {
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .is_some_and(|text| text.contains("user5@"))
    });

    let notice = paste(cx, handle);

    assert_eq!(notice, "셀 100개에 붙여넣었습니다");
    let changed: Vec<(usize, usize)> = (0..5)
        .flat_map(|row| (0..=last).map(move |col| (row, col)))
        .filter(|&(row, col)| cell_edited(cx, &view, row, col))
        .collect();
    assert_eq!(changed, []);
}

/// 새 행에서 시작하면 모자란 만큼 새 행을 더한다. 빈 칸은 기본값이다.
#[gpui_kit::test]
fn paste_into_a_new_row_adds_rows(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    add_row(cx, handle, &view);
    press(cx, handle, "escape");

    paste_at(cx, handle, &view, (FIRST_NEW, NAME_EN), "a\tx\nb\t\nc\tz");

    assert_eq!(new_rows(cx, &view), 3);
    assert_eq!(new_text(cx, &view, FIRST_NEW, NAME_EN), "a");
    assert_eq!(new_text(cx, &view, FIRST_NEW + 1, EMAIL), default_text());
    assert_eq!(new_text(cx, &view, FIRST_NEW + 2, EMAIL), "z");
    assert_eq!(new_text(cx, &view, FIRST_NEW + 2, ID), default_text());
}

/// 하나라도 넣을 수 없으면 아무것도 바꾸지 않고 까닭을 보인다.
#[gpui_kit::test]
fn paste_is_all_or_nothing(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    let notice = paste_at(cx, handle, &view, (0, AGE), "1\n둘");
    assert!(
        notice.starts_with("붙여넣지 않았습니다. 2번째 줄 age: "),
        "{notice}"
    );
    assert_eq!(edit_count(cx, &view), 0);

    let notice = paste_at(cx, handle, &view, (3, NAME_EN), "a\nb\nc");
    assert_eq!(notice, PASTE_ROWS_TEXT.get());
    let notice = paste_at(cx, handle, &view, (0, 19), "a\tb");
    assert_eq!(notice, PASTE_COLUMNS_TEXT.get());
    let notice = paste_at(cx, handle, &view, (0, NAME_EN), "a\tb\nc");
    assert!(notice.contains("칸 수가 달라"), "{notice}");
    let notice = paste_at(cx, handle, &view, (0, NAME_EN), &"a\n".repeat(1_001));
    assert!(notice.contains("1,000건보다"), "{notice}");
    assert_eq!(edit_count(cx, &view), 0);

    // 지울 행이 섞여도 그렇다.
    select_cell(cx, handle, &view, 1, NAME_EN);
    press(cx, handle, "delete");
    let notice = paste_at(cx, handle, &view, (0, NAME_EN), "a\nb");
    assert!(notice.contains("2번째 줄 name_en: 지울 행"), "{notice}");
    assert!(!cell_edited(cx, &view, 0, NAME_EN));
}

/// 식 열에는 붙여넣지 못한다.
#[gpui_kit::test]
fn paste_refuses_expression_columns(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    run_sql(cx, handle, &view, "select * from fake_items calc limit 5");

    let notice = paste_at(cx, handle, &view, (0, 19), "a");

    assert!(
        notice.contains(EDIT_NOT_TABLE_COLUMN_TEXT.get()),
        "{notice}"
    );
    assert_eq!(edit_count(cx, &view), 0);
}

/// 칸 안 입력란이 열려 있으면 붙여넣기는 입력란의 것이다.
#[gpui_kit::test]
fn paste_while_editing_goes_to_the_editor(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    double_click(cx, handle, 0, NAME_EN);
    wait_editing(cx, handle, &view);
    put_on_clipboard(cx, "a\tb");

    press(cx, handle, PASTE_KEY);

    assert!(
        editor_value(cx, handle).is_some_and(|text| text.starts_with('a')),
        "입력란에 들어간다"
    );
    assert_eq!(edit_count(cx, &view), 0);
}

#[gpui_kit::test]
fn paste_needs_a_cell(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    put_on_clipboard(cx, "a");
    select_shown(cx, handle, &view, |table, cx| table.set_selected_col(1, cx));
    assert_eq!(paste(cx, handle), PASTE_PICK_TEXT.get());

    // 메뉴로도 붙여넣는다.
    click_cell(cx, handle, 0, NAME_EN);
    click_menu(cx, handle, cell_id(0, NAME_EN), PASTE_LABEL.get());
    settle(cx, |cx| edit_count(cx, &view) == 1);
    assert_eq!(cell(cx, &view, 0, NAME_EN), "a");
}

/// 여러 셀을 한 번에 NULL로 바꾼다. 고칠 수 없는 열이 섞이면 하나도 바꾸지 않는다.
#[gpui_kit::test]
fn null_covers_the_range(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    select_cell(cx, handle, &view, 0, NAME_EN);
    press(cx, handle, "shift-down");
    press(cx, handle, "shift-right");

    dispatch(cx, handle, &SetCellNull);
    settle(cx, |cx| edit_count(cx, &view) == 2);
    for (row, col) in [(0, NAME_EN), (0, EMAIL), (1, NAME_EN), (1, EMAIL)] {
        assert_eq!(cell(cx, &view, row, col), "NULL");
    }
    click(cx, handle, "edit-revert");
    assert_eq!(edit_count(cx, &view), 0);

    run_sql(cx, handle, &view, "select * from fake_items calc limit 5");
    select_cell(cx, handle, &view, 0, 18);
    press(cx, handle, "shift-right");
    dispatch(cx, handle, &SetCellNull);
    settle(cx, |cx| {
        shown(cx, handle, "result-notice").as_deref() == Some(EDIT_NOT_TABLE_COLUMN_TEXT.get())
    });
    assert_eq!(edit_count(cx, &view), 0);
}

/// 새 행을 더하면 한도를 넘는 복제는 하나도 더하지 않는다.
#[gpui_kit::test]
fn duplicate_over_the_limit_is_refused(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    run_sql(cx, handle, &view, "select * from fake_items limit 600");
    select_cell(cx, handle, &view, 0, NAME_EN);
    press(cx, handle, "ctrl-shift-end");
    press(cx, handle, DUPLICATE_KEY);
    settle(cx, |cx| new_rows(cx, &view) == 600);

    select_cell(cx, handle, &view, 0, NAME_EN);
    press(cx, handle, "ctrl-shift-end");
    press(cx, handle, DUPLICATE_KEY);

    assert_eq!(new_rows(cx, &view), 600);
    assert_eq!(wait_notice(cx, handle), EDIT_LIMIT_TEXT.get());
}

/// 한도까지(1,000행 × 20열) 붙여넣고 그리는 시간.
#[gpui_kit::test]
#[ignore = "측정용(#157): cargo test -p dadb-app --release -- --ignored full_paste_timing --nocapture"]
fn full_paste_timing(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    run_sql(cx, handle, &view, "select * from fake_items limit 1000");
    for cols in [1_usize, 2, 18] {
        // 글자 열부터 붙여넣고, 나머지 열은 비워 NULL이 되게 한다.
        let line = format!("붙여넣은 값\t{}", "\t".repeat(cols.saturating_sub(2)));
        let line = if cols == 1 { "붙여넣은 값" } else { &line };
        put_on_clipboard(cx, &format!("{line}\n").repeat(1_000));
        select_cell(cx, handle, &view, 0, NAME_EN);
        let start = std::time::Instant::now();
        press(cx, handle, PASTE_KEY);
        println!("1,000행 × {cols}열: {:?}", start.elapsed());
        settle(cx, |cx| edit_count(cx, &view) == 1_000);
        dispatch(cx, handle, &crate::result_panel::RevertEdits);
    }
}
