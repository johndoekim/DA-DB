//! 한 줄 입력란에 붙여 넣기(#129). 끝의 줄바꿈은 버린다. 남으면 GPUI Kit이 공백으로 바꿔, 가려진 비밀번호 칸에서는
//! 까닭을 알 수 없이 연결이 실패한다.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, ClipboardItem, Entity, TestAppContext};

use super::edit::{NAME_EN, dispatch, items, select_cell, wait_editing};
use super::{live_cell, open_form, open_main_view, press, wait_ready};
use crate::connection_dialog::{ConnectionForm, FormField};
use crate::result_panel::EditCell;

/// `field` 칸에 포커스를 주고 글을 모두 골라 `text`를 붙여 넣는다.
fn paste_into(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    form: &Entity<ConnectionForm>,
    field: FormField,
    text: &str,
) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        form.update(cx, |form, cx| form.focus_field(field, window, cx));
        window.render_frame(cx);
        window.press("ctrl-a", cx);
        window.press("ctrl-v", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn text(cx: &mut TestAppContext, form: &Entity<ConnectionForm>, field: FormField) -> String {
    cx.update(|cx| form.read(cx).field_text(field, cx))
}

#[gpui_kit::test]
fn pasted_password_drops_trailing_line_break_only(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = open_main_view(cx);
    wait_ready(cx, &view);
    let form = open_form(cx, handle, &view, "conn-new");

    paste_into(cx, handle, &form, FormField::Password, "p w \r\n");
    assert_eq!(text(cx, &form, FormField::Password), "p w ");

    // 줄바꿈이 없으면 그대로다.
    paste_into(cx, handle, &form, FormField::Password, " pw ");
    assert_eq!(text(cx, &form, FormField::Password), " pw ");
}

#[gpui_kit::test]
fn pasted_host_and_port_drop_trailing_line_break(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = open_main_view(cx);
    wait_ready(cx, &view);
    let form = open_form(cx, handle, &view, "conn-new");

    paste_into(cx, handle, &form, FormField::Host, "db.internal\n");
    paste_into(cx, handle, &form, FormField::Port, "5433\n");

    assert_eq!(text(cx, &form, FormField::Host), "db.internal");
    assert_eq!(text(cx, &form, FormField::Port), "5433");
}

/// 붙여 넣기는 한 번에 되돌아간다.
#[gpui_kit::test]
fn one_undo_restores_text_before_paste(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = open_main_view(cx);
    wait_ready(cx, &view);
    let form = open_form(cx, handle, &view, "conn-new");
    paste_into(cx, handle, &form, FormField::Name, "처음");

    paste_into(cx, handle, &form, FormField::Name, "a\r\nb\n");
    assert_eq!(text(cx, &form, FormField::Name), "a b");
    press(cx, handle, "ctrl-z");

    assert_eq!(text(cx, &form, FormField::Name), "처음");
}

/// 셀에 붙여 넣은 값에도 공백이 남지 않는다.
#[gpui_kit::test]
fn pasted_cell_value_has_no_trailing_space(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    select_cell(cx, handle, &view, 0, NAME_EN);
    dispatch(cx, handle, &EditCell);
    wait_editing(cx, handle, &view);

    cx.write_to_clipboard(ClipboardItem::new_string("kim\r\n".to_owned()));
    press(cx, handle, "ctrl-a");
    press(cx, handle, "ctrl-v");
    press(cx, handle, "enter");

    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("kim"));
}
