//! 확인 창의 키(#129). 확인 창은 Enter로 실행하거나 취소하지 않는다(#20). 단추에 포커스가 있어도 같다. 한국어 IME가
//! 조합을 확정하며 넘기는 Enter와 Space, 습관처럼 친 키에 창이 닫히거나 실행되면 확인하는 의미가 없다.

use std::sync::atomic::Ordering;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext};

use super::folders::open_seeded;
use super::{
    click, connected, executed, exists, press, profiles, render, request_close, run_sql, select,
    settle, start_write_sleep, type_and_run, wait_gone, wait_saved, wait_shown, window_closed,
};

/// 확인 창과 설정 창에서 Tab으로 닿을 수 있는 컨트롤보다 많은 수. 한 바퀴를 넘게 돈다.
const TAB_ROUND: usize = 12;

/// 키 처리와 뒤따르는 일을 끝낸다.
fn let_settle(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    for _ in 0..5 {
        cx.run_until_parked();
        render(cx, handle);
    }
}

/// `id` 단추에 포커스가 갈 때까지 Tab을 누른다.
pub(super) fn tab_to(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str) {
    for _ in 0..TAB_ROUND {
        press(cx, handle, "tab");
        let focused = cx
            .update_window(handle, |_, window, _| {
                window.find(id).focused() == Some(true)
            })
            .unwrap();
        if focused {
            return;
        }
    }
    panic!("Tab으로 {id}에 닿지 못했다");
}

/// 방금 연 확인 창이 바로 친 Space에 닫히지 않고, 단추마다 포커스를 두고 친 Enter에도 닫히지 않는지 본다.
pub(super) fn assert_keys_keep_dialog(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    buttons: &[&'static str],
) {
    press(cx, handle, "space");
    let_settle(cx, handle);
    for id in buttons {
        assert!(exists(cx, handle, *id), "연 직후의 Space: {id}");
    }
    for id in buttons {
        tab_to(cx, handle, id);
        press(cx, handle, "enter");
        let_settle(cx, handle);
        assert!(exists(cx, handle, *id), "{id}에서 Enter");
    }
}

#[gpui_kit::test]
fn space_right_after_opening_keeps_dialog(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    type_and_run(cx, handle, &view, "DELETE FROM orders");
    wait_shown(cx, handle, "risk-run");

    press(cx, handle, "space");
    let_settle(cx, handle);

    assert!(exists(cx, handle, "risk-run"));
    assert_eq!(executed(&state), [] as [String; 0]);
}

#[gpui_kit::test]
fn enter_on_focused_button_neither_runs_nor_cancels(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    type_and_run(cx, handle, &view, "DELETE FROM orders");
    wait_shown(cx, handle, "risk-run");

    for id in ["risk-cancel", "risk-run"] {
        tab_to(cx, handle, id);
        press(cx, handle, "enter");
        let_settle(cx, handle);
        assert!(exists(cx, handle, "risk-run"), "{id}에서 Enter");
        assert_eq!(executed(&state), [] as [String; 0], "{id}에서 Enter");
    }
}

#[gpui_kit::test]
fn space_on_run_button_runs(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    type_and_run(cx, handle, &view, "DELETE FROM orders");
    wait_shown(cx, handle, "risk-run");

    tab_to(cx, handle, "risk-run");
    press(cx, handle, "space");

    wait_gone(cx, handle, "risk-run");
    settle(cx, |_| executed(&state) == ["DELETE FROM orders"]);
}

/// 잃는 작업이 없는 연결 삭제 창에서 Enter는 삭제다. 포커스가 `취소`에 있어도 같다.
#[gpui_kit::test]
fn enter_deletes_connection_wherever_focus_is(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    select(cx, handle, 0);
    click(cx, handle, "conn-delete");
    wait_shown(cx, handle, "conn-delete-confirm");

    tab_to(cx, handle, "conn-delete-cancel");
    press(cx, handle, "enter");
    wait_saved(cx, &view);

    settle(cx, |cx| profiles(cx, &view).is_empty());
}

/// 커밋하지 않은 트랜잭션이 있는 연결은 단추에 포커스가 있어도 Enter로 지우지 않는다.
#[gpui_kit::test]
fn enter_on_focused_button_keeps_connection_in_transaction(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "begin");
    select(cx, handle, 0);
    click(cx, handle, "conn-delete");
    wait_shown(cx, handle, "conn-delete-confirm");

    for id in ["conn-delete-cancel", "conn-delete-confirm"] {
        tab_to(cx, handle, id);
        press(cx, handle, "enter");
        let_settle(cx, handle);
        assert!(exists(cx, handle, "conn-delete-confirm"), "{id}에서 Enter");
        assert_eq!(profiles(cx, &view).len(), 1, "{id}에서 Enter");
    }
}

/// 폴더 삭제 창을 열고 바로 친 Enter는 삭제다.
#[gpui_kit::test]
fn enter_deletes_folder(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_seeded(cx);
    click(cx, handle, ("folder-item", 2usize));
    click(cx, handle, "conn-delete");
    settle(cx, |cx| exists(cx, handle, "folder-delete-confirm"));
    let before = dadb_config::parse_connections(&fx.file())
        .unwrap()
        .folders()
        .len();

    press(cx, handle, "enter");
    wait_saved(cx, &view);

    let after = dadb_config::parse_connections(&fx.file())
        .unwrap()
        .folders()
        .len();
    assert_eq!(after, before - 1);
}

/// 실행 중인 쓰기를 취소하고 실행할지 묻는 창.
#[gpui_kit::test]
fn keys_keep_losing_work_dialog(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    start_write_sleep(cx, handle, &view, &state);
    type_and_run(cx, handle, &view, "select fake rows 10");
    wait_shown(cx, handle, "losing-keep");

    assert_keys_keep_dialog(cx, handle, &["losing-keep", "losing-confirm"]);

    assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
}

/// 실행 중인 쓰기를 취소하고 창을 닫을지 묻는 창.
#[gpui_kit::test]
fn keys_keep_closing_dialog(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    start_write_sleep(cx, handle, &view, &state);
    assert!(!request_close(cx, handle));
    wait_shown(cx, handle, "losing-keep");

    assert_keys_keep_dialog(cx, handle, &["losing-keep", "losing-confirm"]);

    assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    assert!(!window_closed(cx));
}
