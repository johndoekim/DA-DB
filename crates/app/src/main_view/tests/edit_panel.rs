//! 셀 편집 2(#71) 5단계: 값 패널에서 고치기. 고칠 수 있는 셀이면 패널 에디터에 쓸 수 있고, `적용`이 칸 안
//! 입력란과 같은 변경 목록에 넣는다. 잘린 값, 바이트 값, 정리한 글자 값, 저장 중에는 고치지 않는다.

use std::sync::atomic::Ordering;

use dadb_core::{EditValueError, Value};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ClipboardItem, Entity, Focusable as _, TestAppContext,
};

use super::edit::{
    ID, ITEMS, NAME_EN, cell_edited, dispatch, edit, edit_count, items, select_cell,
};
use super::{
    add_marked_connection, click, connect_item, disabled, exists, live_cell, open_main_view, press,
    render, run_sql, set_catalog, settle, shown, wait_notice, wait_shown,
};
use crate::fake_driver::{FakeCatalog, FakeWrite};
use crate::fake_result::fake_chunk;
use crate::main_view::MainView;
use crate::query_state::{
    EDIT_CHECKING_TEXT, EDIT_LONG_TEXT, EDIT_MULTILINE_TEXT, EDIT_PANEL_DROPPED_TEXT,
    EDIT_READ_ONLY_TEXT,
};
use crate::result_panel::{EditCell, SetCellNull};
use crate::value_panel::{EDIT_BYTES_TEXT, EDIT_PRETTY_TEXT};

/// `fake_items`의 열.
const AGE: usize = 5;
const PAYLOAD: usize = 13;
const AVATAR: usize = 14;
const MEMO: usize = 15;

/// 값 패널 에디터의 글. 패널이 없거나 에디터가 없으면(안내, 읽기 전용 NULL) `None`.
fn panel_text(cx: &mut TestAppContext, view: &Entity<MainView>) -> Option<String> {
    cx.update(|cx| view.read(cx).results(cx).read(cx).value_panel_text(cx))
}

/// 셀을 고르고 패널이 그 값을 보일 때까지 돌린다.
fn pick(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    row: usize,
    col: usize,
) {
    select_cell(cx, handle, view, row, col);
    render(cx, handle);
    cx.run_until_parked();
    render(cx, handle);
}

/// `fake_items`를 받고 값 패널을 연다.
fn items_with_panel(
    cx: &mut TestAppContext,
) -> (
    AnyWindowHandle,
    Entity<MainView>,
    std::sync::Arc<crate::fake_driver::FakeState>,
    super::Fixture,
) {
    let (handle, view, state, fixture) = items(cx);
    press(cx, handle, "f7");
    (handle, view, state, fixture)
}

/// 고칠 대상을 판별해 둔다(F2로 편집기를 열었다 닫는다). 그 뒤로는 패널이 바로 고칠 수 있다.
fn check_target(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
    select_cell(cx, handle, view, 0, ID);
    dispatch(cx, handle, &EditCell);
    settle(cx, |cx| {
        render(cx, handle);
        cx.update(|cx| view.read(cx).results(cx).read(cx).editing_cell(cx))
            .is_some()
    });
    press(cx, handle, "escape");
}

/// 패널 에디터에 포커스를 주고 글을 모두 `text`로 바꾼다. 글자마다 키를 친다.
fn type_in_panel(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    text: &str,
) {
    replace_in_panel(cx, handle, view, |window, cx| window.input(text, cx));
}

/// 패널 에디터의 글을 모두 `text`로 바꾼다. 긴 글이라 클립보드에 넣고 붙여 넣는다(키 입력은 글자마다 다시 그린다).
fn paste_in_panel(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    text: &str,
) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    replace_in_panel(cx, handle, view, |window, cx| window.press("ctrl-v", cx));
}

/// 패널 에디터에 포커스를 주고 글을 모두 골라 `enter`로 바꾼다.
fn replace_in_panel(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    enter: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App),
) {
    let editor = cx
        .update(|cx| {
            let results = view.read(cx).results(cx).read(cx);
            results
                .value_panel()
                .and_then(|panel| panel.read(cx).editor().cloned())
        })
        .expect("패널 에디터가 있다");
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        editor.update(cx, |editor, cx| editor.focus(window, cx));
        window.render_frame(cx);
        window.press("ctrl-a", cx);
        enter(window, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// 패널 에디터에 포커스가 있는지.
fn panel_focused(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
) -> bool {
    let editor = cx.update(|cx| {
        let results = view.read(cx).results(cx).read(cx);
        results
            .value_panel()
            .and_then(|panel| panel.read(cx).editor().cloned())
    });
    let Some(editor) = editor else {
        return false;
    };
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        editor.focus_handle(cx).is_focused(window)
    })
    .unwrap()
}

/// `적용`을 누르고 패널이 새 값을 보일 때까지 돌린다.
fn apply(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    render(cx, handle);
    click(cx, handle, "value-apply");
    cx.run_until_parked();
    render(cx, handle);
    cx.run_until_parked();
}

fn text_cell(row: usize, col: usize) -> String {
    match fake_chunk(row, 1)
        .row(0)
        .and_then(|values| values.get(col).cloned())
    {
        Some(Value::Text(text) | Value::Json(text)) => text.into(),
        other => panic!("글자 값이 아니다: {other:?}"),
    }
}

#[gpui_kit::test]
fn panel_edits_cell_after_check(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items_with_panel(cx);
    pick(cx, handle, &view, 0, NAME_EN);
    assert_eq!(panel_text(cx, &view).as_deref(), Some("user1"));
    // 고칠 대상을 아직 모른다: `고치기`만 있다.
    assert!(exists(cx, handle, "value-edit"));
    assert!(!exists(cx, handle, "value-apply"));

    click(cx, handle, "value-edit");
    wait_shown(cx, handle, "value-apply");
    assert!(!exists(cx, handle, "value-edit"));
    // 누른 단추가 사라지므로 포커스는 에디터로 간다. 바로 쓸 수 있다.
    assert!(panel_focused(cx, handle, &view));
    // 바꾼 글이 없으면 `적용`·`되돌리기`는 꺼져 있다.
    assert!(disabled(cx, handle, "value-apply"));
    assert!(disabled(cx, handle, "value-revert"));

    type_in_panel(cx, handle, &view, "renamed");
    assert!(!disabled(cx, handle, "value-apply"));
    assert_eq!(edit_count(cx, &view), 0);
    apply(cx, handle);

    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("renamed"));
    assert!(cell_edited(cx, &view, 0, NAME_EN));
    assert_eq!(edit_count(cx, &view), 1);
    assert_eq!(panel_text(cx, &view).as_deref(), Some("renamed"));
    assert!(disabled(cx, handle, "value-apply"));
    assert!(!exists(cx, handle, "result-notice"));
}

/// 판별하는 동안에도 `고치기`가 남는다. 누른 단추가 판별 중에 사라지면 접근성 트리에서 패널 아래가 빠졌다.
#[gpui_kit::test]
fn edit_button_stays_while_checking(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items_with_panel(cx);
    pick(cx, handle, &view, 0, NAME_EN);
    state.hold_catalog_calls.store(true, Ordering::SeqCst);

    click(cx, handle, "value-edit");
    assert_eq!(wait_notice(cx, handle), EDIT_CHECKING_TEXT.get());
    render(cx, handle);
    assert!(exists(cx, handle, "value-edit"));
    assert!(!exists(cx, handle, "value-apply"));

    state.release_catalog_calls();
    wait_shown(cx, handle, "value-apply");
    assert!(!exists(cx, handle, "value-edit"));
    assert!(panel_focused(cx, handle, &view));
}

#[gpui_kit::test]
fn multiline_value_is_edited_in_panel(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items_with_panel(cx);
    check_target(cx, handle, &view);
    let memo = text_cell(1, MEMO);
    assert!(memo.contains('\n'));

    // 칸 안 입력란은 여러 줄 값을 고치지 않고 패널로 안내한다.
    pick(cx, handle, &view, 1, MEMO);
    dispatch(cx, handle, &EditCell);
    assert_eq!(wait_notice(cx, handle), EDIT_MULTILINE_TEXT.get());
    assert_eq!(panel_text(cx, &view), Some(memo));

    type_in_panel(cx, handle, &view, "첫 줄");
    press(cx, handle, "enter");
    cx.update_window(handle, |_, window, cx| window.input("둘째 줄", cx))
        .unwrap();
    apply(cx, handle);

    assert_eq!(panel_text(cx, &view).as_deref(), Some("첫 줄\n둘째 줄"));
    assert!(cell_edited(cx, &view, 1, MEMO));
    assert_eq!(edit_count(cx, &view), 1);
}

#[gpui_kit::test]
fn bytes_and_pretty_text_are_not_edited_in_panel(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items_with_panel(cx);
    check_target(cx, handle, &view);

    pick(cx, handle, &view, 0, AVATAR);
    assert_eq!(
        shown(cx, handle, "value-edit-refusal").as_deref(),
        Some(EDIT_BYTES_TEXT.get())
    );
    assert!(!exists(cx, handle, "value-apply"));

    // JSON 값은 정리한 글로 고친다(같은 JSON이다).
    pick(cx, handle, &view, 0, PAYLOAD);
    assert!(exists(cx, handle, "value-apply"));
    assert!(!exists(cx, handle, "value-edit-refusal"));

    // JSON처럼 보이는 글자 값은 정리한 글로 고치지 않는다. 원문으로 보면 고친다.
    pick(cx, handle, &view, 0, NAME_EN);
    type_in_panel(cx, handle, &view, r#"{"a":1}"#);
    apply(cx, handle);
    assert_eq!(panel_text(cx, &view).as_deref(), Some("{\n  \"a\": 1\n}"));
    assert_eq!(
        shown(cx, handle, "value-edit-refusal").as_deref(),
        Some(EDIT_PRETTY_TEXT.get())
    );
    assert!(!exists(cx, handle, "value-apply"));

    click(cx, handle, "value-raw");
    cx.run_until_parked();
    assert_eq!(panel_text(cx, &view).as_deref(), Some(r#"{"a":1}"#));
    assert!(exists(cx, handle, "value-apply"));
}

#[gpui_kit::test]
fn long_value_is_edited_only_in_panel(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items_with_panel(cx);
    check_target(cx, handle, &view);
    pick(cx, handle, &view, 0, NAME_EN);

    // 한 줄 입력란에 넣지 않는 긴 값(4 KiB 넘음)은 패널에서 고친다.
    let long = "a".repeat(5_000);
    paste_in_panel(cx, handle, &view, &long);
    apply(cx, handle);
    assert_eq!(panel_text(cx, &view), Some(long));
    dispatch(cx, handle, &EditCell);
    assert_eq!(wait_notice(cx, handle), EDIT_LONG_TEXT.get());

    assert_eq!(edit_count(cx, &view), 1);
}

#[gpui_kit::test]
fn panel_shows_pending_value(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    edit(cx, handle, &view, (1, NAME_EN), "changed");

    press(cx, handle, "f7");
    pick(cx, handle, &view, 1, NAME_EN);
    assert_eq!(panel_text(cx, &view).as_deref(), Some("changed"));
    // 고칠 대상을 이미 안다: 바로 고칠 수 있다.
    assert!(exists(cx, handle, "value-apply"));

    // 레코드 보기도 고친 값을 보인다.
    press(cx, handle, "shift-f7");
    render(cx, handle);
    cx.run_until_parked();
    assert_eq!(
        shown(cx, handle, ("record-value", NAME_EN)).as_deref(),
        Some("changed")
    );
}

#[gpui_kit::test]
fn moving_selection_drops_unapplied_panel_text(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items_with_panel(cx);
    check_target(cx, handle, &view);
    pick(cx, handle, &view, 0, NAME_EN);
    type_in_panel(cx, handle, &view, "draft");

    pick(cx, handle, &view, 1, NAME_EN);

    assert_eq!(wait_notice(cx, handle), EDIT_PANEL_DROPPED_TEXT.get());
    assert_eq!(panel_text(cx, &view).as_deref(), Some("user2"));
    assert_eq!(edit_count(cx, &view), 0);
    assert!(disabled(cx, handle, "value-apply"));
    pick(cx, handle, &view, 0, NAME_EN);
    assert_eq!(panel_text(cx, &view).as_deref(), Some("user1"));
}

/// 고친 글은 Ctrl+Z로 되돌린다. GPUI Kit 1.0부터 에디터를 읽기 전용으로 바꾸면 되돌리기 기록이 지워진다(#129).
#[gpui_kit::test]
fn undo_restores_panel_text(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items_with_panel(cx);
    check_target(cx, handle, &view);
    pick(cx, handle, &view, 0, NAME_EN);
    paste_in_panel(cx, handle, &view, "draft");
    assert_eq!(panel_text(cx, &view).as_deref(), Some("draft"));

    press(cx, handle, "ctrl-z");

    assert_eq!(panel_text(cx, &view).as_deref(), Some("user1"));
}

#[gpui_kit::test]
fn revert_button_restores_panel_text(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items_with_panel(cx);
    check_target(cx, handle, &view);
    pick(cx, handle, &view, 0, NAME_EN);
    type_in_panel(cx, handle, &view, "draft");
    // 적용하지 않은 글이 있으면 형식 단추는 꺼진다(바꾸면 글을 다시 넣는다).
    assert!(!disabled(cx, handle, "value-revert"));

    click(cx, handle, "value-revert");
    cx.run_until_parked();

    assert_eq!(panel_text(cx, &view).as_deref(), Some("user1"));
    assert!(disabled(cx, handle, "value-apply"));
    assert_eq!(edit_count(cx, &view), 0);
    // 되돌린 뒤 다른 셀로 옮겨도 알리지 않는다.
    pick(cx, handle, &view, 1, NAME_EN);
    assert!(!exists(cx, handle, "result-notice"));
}

#[gpui_kit::test]
fn json_layout_buttons_are_off_while_text_is_unapplied(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items_with_panel(cx);
    check_target(cx, handle, &view);
    pick(cx, handle, &view, 0, PAYLOAD);
    assert!(!disabled(cx, handle, "value-raw"));

    type_in_panel(cx, handle, &view, r#"{"row":9}"#);

    assert!(disabled(cx, handle, "value-raw"));
    assert!(disabled(cx, handle, "value-pretty"));
    apply(cx, handle);
    assert!(!disabled(cx, handle, "value-raw"));
    assert_eq!(panel_text(cx, &view).as_deref(), Some("{\n  \"row\": 9\n}"));
}

#[gpui_kit::test]
fn null_cell_is_edited_in_panel(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items_with_panel(cx);
    pick(cx, handle, &view, 0, NAME_EN);
    dispatch(cx, handle, &SetCellNull);
    settle(cx, |cx| edit_count(cx, &view) == 1);
    render(cx, handle);
    cx.run_until_parked();

    assert_eq!(shown(cx, handle, "value-null").as_deref(), Some("NULL"));
    assert_eq!(panel_text(cx, &view).as_deref(), Some(""));
    type_in_panel(cx, handle, &view, "back");
    apply(cx, handle);

    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("back"));
    assert!(!exists(cx, handle, "value-null"));
    assert_eq!(edit_count(cx, &view), 1);

    // NULL에서 글을 쓰고 지운 뒤 적용하면 빈 글자다(#71 최종 검토). 칸 입력란은 빈 글을 NULL 그대로로 본다.
    // 적용한 뒤 포커스는 패널에 있어 표 칸을 다시 고른다.
    pick(cx, handle, &view, 0, NAME_EN);
    dispatch(cx, handle, &SetCellNull);
    settle(cx, |cx| {
        render(cx, handle);
        exists(cx, handle, "value-null")
    });
    type_in_panel(cx, handle, &view, "x");
    replace_in_panel(cx, handle, &view, |window, cx| {
        window.press("backspace", cx);
    });
    assert!(!disabled(cx, handle, "value-apply"));
    apply(cx, handle);

    assert!(!exists(cx, handle, "value-null"));
    assert!(exists(cx, handle, "value-empty"));
    assert_eq!(edit_count(cx, &view), 1);
}

#[gpui_kit::test]
fn bad_text_is_refused_and_kept(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items_with_panel(cx);
    check_target(cx, handle, &view);
    pick(cx, handle, &view, 0, AGE);
    type_in_panel(cx, handle, &view, "abc");
    apply(cx, handle);

    assert_eq!(wait_notice(cx, handle), EditValueError::Int.to_string());
    assert_eq!(panel_text(cx, &view).as_deref(), Some("abc"));
    assert!(!disabled(cx, handle, "value-apply"));
    assert_eq!(edit_count(cx, &view), 0);

    type_in_panel(cx, handle, &view, " 42 ");
    apply(cx, handle);
    assert_eq!(live_cell(cx, &view, 0, AGE).as_deref(), Some("42"));
    assert_eq!(panel_text(cx, &view).as_deref(), Some("42"));
}

#[gpui_kit::test]
fn ctrl_s_applies_panel_text_first(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items_with_panel(cx);
    check_target(cx, handle, &view);
    pick(cx, handle, &view, 0, NAME_EN);
    type_in_panel(cx, handle, &view, "renamed");

    // 포커스는 패널 에디터에 있다.
    press(cx, handle, "ctrl-s");

    wait_shown(cx, handle, "save-run");
    assert_eq!(edit_count(cx, &view), 1);
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("renamed"));
    assert!(!cx.did_prompt_for_new_path());
}

#[gpui_kit::test]
fn panel_is_read_only_while_saving(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items_with_panel(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    pick(cx, handle, &view, 1, NAME_EN);
    assert!(exists(cx, handle, "value-apply"));
    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Wait);

    click(cx, handle, "edit-save");
    wait_shown(cx, handle, "save-run");
    click(cx, handle, "save-run");
    wait_shown(cx, handle, "edit-save-cancel");
    render(cx, handle);
    cx.run_until_parked();

    assert!(!exists(cx, handle, "value-apply"));
    assert!(!exists(cx, handle, "value-edit"));
    assert_eq!(panel_text(cx, &view).as_deref(), Some("user2"));
}

#[gpui_kit::test]
fn pinned_tab_is_not_edited_in_panel(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items_with_panel(cx);
    click(cx, handle, "pin-tab");
    cx.run_until_parked();
    pick(cx, handle, &view, 0, NAME_EN);
    assert_eq!(panel_text(cx, &view).as_deref(), Some("user1"));
    assert!(!exists(cx, handle, "value-edit"));
    assert!(!exists(cx, handle, "value-apply"));
}

/// 읽기 전용 연결: `고치기`를 누르면 까닭을 알리고 고치지 못한다.
#[gpui_kit::test]
fn read_only_connection_is_not_edited_in_panel(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    let mut catalog = FakeCatalog::default();
    catalog.add_fake_items();
    set_catalog(&state, catalog);
    add_marked_connection(cx, handle, &view, "읽기 PG", false, true);
    connect_item(cx, handle, &view, &state, 0);
    run_sql(cx, handle, &view, ITEMS);
    press(cx, handle, "f7");
    pick(cx, handle, &view, 0, NAME_EN);

    click(cx, handle, "value-edit");

    assert_eq!(wait_notice(cx, handle), EDIT_READ_ONLY_TEXT.get());
    assert!(!exists(cx, handle, "value-apply"));
}

#[gpui_kit::test]
fn deleted_row_and_non_table_result_are_not_edited_in_panel(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items_with_panel(cx);
    check_target(cx, handle, &view);
    pick(cx, handle, &view, 2, NAME_EN);
    assert!(exists(cx, handle, "value-apply"));

    press(cx, handle, "delete");
    settle(cx, |cx| edit_count(cx, &view) == 1);
    render(cx, handle);
    cx.run_until_parked();
    assert!(!exists(cx, handle, "value-apply"));

    // 테이블 열에서 오지 않은 결과는 `고치기`도 없다(변경은 되돌려 묻지 않고 실행한다).
    click(cx, handle, "edit-revert");
    cx.run_until_parked();
    run_sql(cx, handle, &view, "fake rows 3");
    assert_eq!(edit_count(cx, &view), 0);
    pick(cx, handle, &view, 0, NAME_EN);
    assert_eq!(panel_text(cx, &view).as_deref(), Some("user1"));
    assert!(!exists(cx, handle, "value-edit"));
    assert!(!exists(cx, handle, "value-apply"));
}

#[gpui_kit::test]
fn panel_follows_revert_all_and_tells_dropped_text_on_close(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items_with_panel(cx);
    check_target(cx, handle, &view);
    pick(cx, handle, &view, 0, NAME_EN);
    type_in_panel(cx, handle, &view, "renamed");
    apply(cx, handle);
    assert_eq!(edit_count(cx, &view), 1);

    // 변경 줄의 `되돌리기`: 패널도 받은 값으로 돌아간다.
    click(cx, handle, "edit-revert");
    render(cx, handle);
    cx.run_until_parked();
    assert_eq!(edit_count(cx, &view), 0);
    assert_eq!(panel_text(cx, &view).as_deref(), Some("user1"));

    // 적용하지 않은 글을 둔 채 패널을 닫으면 알린다.
    type_in_panel(cx, handle, &view, "draft");
    press(cx, handle, "f7");
    assert_eq!(wait_notice(cx, handle), EDIT_PANEL_DROPPED_TEXT.get());
    assert_eq!(edit_count(cx, &view), 0);
}
