//! 포커스가 하던 자리에 남는지(#129). 대화상자를 마치면 열기 전 자리로 돌아가고, 탭을 마우스로 눌러도 옮겨 가지
//! 않는다. 옮겨 가면 이어서 친 키가 SQL 글에 들어가거나 사라진다.

use std::time::Duration;

use dadb_config::PasswordStorage;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, FocusHandle, Focusable as _, TestAppContext,
};

use super::folders::open_seeded;
use super::several_results::select_tab;
use super::ssh_form::click_tab as click_form_tab;
use super::{
    FormField, answer_prompt, click, connected, editor_focused, editor_text, exists, fill,
    open_form, open_main_view, press, profiles, render, run_all_statements, run_sql, save_profile,
    select, select_shown, settle, type_sql, wait_connected, wait_gone, wait_prompt, wait_saved,
};
use crate::main_view::MainView;

/// 닫히는 대화상자가 사라지고 포커스를 되돌리는 때(250 ms)보다 길다.
const AFTER_CLOSE: Duration = Duration::from_millis(400);

fn focused(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<FocusHandle> {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.focused(cx)
    })
    .unwrap()
}

/// 대화상자가 닫힌 뒤의 그리기와 시간을 다 보낸다. 닫은 바로 다음 프레임도 그린다.
fn finish_closing(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    for _ in 0..3 {
        cx.run_until_parked();
        render(cx, handle);
    }
    cx.executor().advance_clock(AFTER_CLOSE);
    for _ in 0..3 {
        cx.run_until_parked();
        render(cx, handle);
    }
}

/// 연결 목록에서 `index`번 연결을 고르고 목록의 포커스를 돌려준다.
fn focus_list(cx: &mut TestAppContext, handle: AnyWindowHandle, index: usize) -> FocusHandle {
    select(cx, handle, index);
    focused(cx, handle).expect("행을 누르면 목록에 포커스가 간다")
}

/// 목록에서 Enter로 연결하고 비밀번호를 친 뒤 Enter. 이어서 누르는 ↓는 목록이 받아야 한다.
#[gpui_kit::test]
fn password_prompt_returns_focus_to_list(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = open_main_view(cx);
    save_profile(cx, &view, "묻는 PG", PasswordStorage::Ask, None);
    let list = focus_list(cx, handle, 0);
    press(cx, handle, "enter");
    wait_prompt(cx, handle);

    answer_prompt(cx, handle, &view, "pw");
    wait_connected(cx, &view);
    finish_closing(cx, handle);

    assert_eq!(focused(cx, handle), Some(list));
}

/// 연결을 고친 뒤에도 에디터가 포커스를 가져가지 않는다.
#[gpui_kit::test]
fn connection_form_returns_focus(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = open_main_view(cx);
    save_profile(cx, &view, "PG", PasswordStorage::Ask, None);
    focus_list(cx, handle, 0);
    let form = open_form(cx, handle, &view, "conn-edit");
    fill(cx, handle, &form, &[(FormField::Name, "이름 바꿈")]);

    press(cx, handle, "enter");
    wait_gone(cx, handle, "conn-form-save");
    wait_saved(cx, &view);
    finish_closing(cx, handle);

    assert_eq!(profiles(cx, &view)[0].name, "이름 바꿈");
    assert!(!editor_focused(cx, handle, &view));
    assert!(focused(cx, handle).is_some());
}

/// 폴더 이름을 바꾸거나 폴더를 Enter로 지운 뒤에도 같다.
#[gpui_kit::test]
fn folder_dialogs_return_focus(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_seeded(cx);
    for (open, done) in [
        ("conn-edit", "folder-form-save"),
        ("conn-delete", "folder-delete-confirm"),
    ] {
        click(cx, handle, ("folder-item", 2usize));
        click(cx, handle, open);
        settle(cx, |cx| exists(cx, handle, done));

        press(cx, handle, "enter");
        wait_gone(cx, handle, done);
        wait_saved(cx, &view);
        finish_closing(cx, handle);

        assert!(!editor_focused(cx, handle, &view), "{done}");
        assert!(focused(cx, handle).is_some(), "{done}");
    }
}

/// 연결을 Enter로 지운 뒤에도 같다.
#[gpui_kit::test]
fn deleting_connection_returns_focus(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = open_main_view(cx);
    save_profile(cx, &view, "하나", PasswordStorage::Ask, None);
    save_profile(cx, &view, "둘", PasswordStorage::Ask, None);
    focus_list(cx, handle, 0);
    click(cx, handle, "conn-delete");
    settle(cx, |cx| exists(cx, handle, "conn-delete-confirm"));

    press(cx, handle, "enter");
    wait_gone(cx, handle, "conn-delete-confirm");
    wait_saved(cx, &view);
    finish_closing(cx, handle);

    assert_eq!(profiles(cx, &view).len(), 1);
    assert!(!editor_focused(cx, handle, &view));
    assert!(focused(cx, handle).is_some());
}

// ---- 탭을 마우스로 누르기

/// 결과 탭을 눌러 보면서 계속 친 글자는 에디터에 들어간다.
#[gpui_kit::test]
fn clicking_result_tab_keeps_typing_in_editor(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    run_all_statements(cx, handle, &view, "fake rows 3; fake rows 5");
    assert!(editor_focused(cx, handle, &view));

    select_tab(cx, handle, 0);

    assert!(editor_focused(cx, handle, &view));
}

/// 값 패널의 탭을 눌러도 화살표는 결과 표를 움직인다.
#[gpui_kit::test]
fn clicking_value_panel_tab_keeps_focus_on_table(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 3");
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(0, 0, cx);
    });
    press(cx, handle, "f7");
    let table = shown_table_focus(cx, &view);
    cx.update_window(handle, |_, window, cx| table.focus(window, cx))
        .unwrap();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("value-panel-tabs").click(1usize, cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert_eq!(focused(cx, handle), Some(table));
}

fn shown_table_focus(cx: &mut TestAppContext, view: &Entity<MainView>) -> FocusHandle {
    cx.update(|cx| {
        let table = view.read(cx).results(cx).read(cx).shown_table().clone();
        table.focus_handle(cx)
    })
}

/// SQL 탭을 끌어 옮겨도 에디터에 계속 친다.
#[gpui_kit::test]
fn dragging_editor_tab_keeps_focus_in_editor(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = open_main_view(cx);
    type_sql(cx, handle, &view, "SELECT 1");
    press(cx, handle, "ctrl-n");
    cx.run_until_parked();
    assert_eq!(editor_text(cx, &view), "");
    assert!(editor_focused(cx, handle, &view));

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("editor-tabs").drag_to(1usize, 0usize, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert!(editor_focused(cx, handle, &view));
}

/// 연결 창에서 탭을 눌러 본 뒤의 Enter는 저장이다.
#[gpui_kit::test]
fn enter_saves_after_clicking_form_tab(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = open_main_view(cx);
    super::wait_ready(cx, &view);
    let form = open_form(cx, handle, &view, "conn-new");
    fill(cx, handle, &form, &[(FormField::Name, "새 PG")]);
    click_form_tab(cx, handle, 1);
    click_form_tab(cx, handle, 0);

    press(cx, handle, "enter");
    wait_gone(cx, handle, "conn-form-save");
    wait_saved(cx, &view);

    assert_eq!(profiles(cx, &view).len(), 1);
}
