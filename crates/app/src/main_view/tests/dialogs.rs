//! 대화상자의 모양(#147): 주 단추의 너비와 자리, 본문의 간격.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, ElementId, Pixels, TestAppContext, px};

use super::folders::{open_seeded, pick_more};
use super::{click, connected, double_click, exists, press, settle, type_and_run, wait_shown};

fn bounds(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    id: impl Into<ElementId>,
) -> Bounds<Pixels> {
    let id = id.into();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.find(id).bounds()
    })
    .unwrap()
}

/// 주 단추가 글 너비만큼만 차지하고, 바로 왼쪽에 닫는 단추가 있다.
fn assert_buttons(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    close: &'static str,
    main: &'static str,
) {
    settle(cx, |cx| exists(cx, handle, main));
    let (close_at, main_at) = (bounds(cx, handle, close), bounds(cx, handle, main));
    assert!(main_at.size.width < px(140.), "{main}: {main_at:?}");
    let gap = main_at.left() - close_at.right();
    assert!(gap > px(0.) && gap < px(20.), "{main}: {gap:?}");
    assert_eq!(close_at.top(), main_at.top(), "{main}");
}

/// Enter로도 눌리는 주 단추가 있는 다섯 창.
#[gpui_kit::test]
fn main_buttons_are_as_wide_as_their_label(cx: &mut TestAppContext) {
    let (handle, _view, _fx) = open_seeded(cx);

    click(cx, handle, "conn-new");
    assert_buttons(cx, handle, "conn-form-cancel", "conn-form-save");
    press(cx, handle, "escape");

    pick_more(cx, handle, 0);
    assert_buttons(cx, handle, "folder-form-cancel", "folder-form-save");
    press(cx, handle, "escape");

    pick_more(cx, handle, 1);
    assert_buttons(cx, handle, "import-cancel", "import-ok");
    press(cx, handle, "escape");

    press(cx, handle, "ctrl-shift-h");
    assert_buttons(cx, handle, "history-close", "history-insert");
    press(cx, handle, "escape");

    double_click(cx, handle, 2);
    assert_buttons(cx, handle, "conn-prompt-cancel", "conn-prompt-connect");
}

/// 창을 닫지 않는 단추는 왼쪽 끝에 떨어져 있다.
#[gpui_kit::test]
fn buttons_that_keep_the_dialog_open_stay_apart(cx: &mut TestAppContext) {
    let (handle, _view, _fx) = open_seeded(cx);

    click(cx, handle, "conn-new");
    let gap = bounds(cx, handle, "conn-form-cancel").left()
        - bounds(cx, handle, "conn-form-test").right();
    assert!(gap > px(100.), "{gap:?}");
    press(cx, handle, "escape");

    press(cx, handle, "ctrl-shift-h");
    let gap =
        bounds(cx, handle, "history-close").left() - bounds(cx, handle, "history-clear").right();
    assert!(gap > px(100.), "{gap:?}");
}

/// 위험한 SQL 확인 창의 줄들이 서로 붙지 않는다.
#[gpui_kit::test]
fn risk_dialog_separates_connection_reason_and_sql(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);

    type_and_run(cx, handle, &view, "DELETE FROM orders");
    wait_shown(cx, handle, "risk-run");

    let connection = bounds(cx, handle, "risk-connection");
    let reason = bounds(cx, handle, ("risk-line", 0usize));
    let sql = bounds(cx, handle, ("risk-preview", 0usize));
    assert!(
        reason.top() - connection.bottom() >= px(12.),
        "{connection:?} {reason:?}"
    );
    assert!(sql.top() - reason.bottom() >= px(4.), "{reason:?} {sql:?}");
}
