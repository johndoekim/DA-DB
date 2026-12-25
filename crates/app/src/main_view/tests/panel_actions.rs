//! 연결 패널 아래의 단추와 연결됨 점(#147).

use dadb_config::PasswordStorage;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext, px, size};

use super::multi::two_connections;
use super::{button_label, click, connected, exists, render, save_profile};

fn connect_label(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    render(cx, handle);
    button_label(cx, handle, "conn-connect")
}

/// 누르면 다시 연결하는 때에만 `다시 연결`이다. 다른 탭이 쓰는 연결은 이 탭에 붙일 뿐이라 `연결`이다.
#[gpui_kit::test]
fn connect_button_says_when_it_reconnects(cx: &mut TestAppContext) {
    let (handle, _view, _state, _fx) = two_connections(cx);

    click(cx, handle, ("conn-item", 1usize));
    assert_eq!(connect_label(cx, handle).as_deref(), Some("다시 연결"));

    click(cx, handle, ("conn-item", 0usize));
    assert_eq!(connect_label(cx, handle).as_deref(), Some("연결"));

    click(cx, handle, "conn-disconnect");
    assert_eq!(connect_label(cx, handle).as_deref(), Some("연결"));
}

/// 점은 연결된 행에만 있다.
#[gpui_kit::test]
fn only_connected_rows_have_the_dot(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
    render(cx, handle);

    assert!(exists(cx, handle, ("conn-dot", 0usize)));
    assert!(!exists(cx, handle, ("conn-dot", 1usize)));

    click(cx, handle, ("conn-item", 0usize));
    click(cx, handle, "conn-disconnect");
    render(cx, handle);
    assert!(!exists(cx, handle, ("conn-dot", 0usize)));
}

/// 창이 좁아 패널이 가장 작을 때도 네 단추가 모두 패널 안에 있고, 삭제는 오른쪽 끝에 떨어져 있다.
#[gpui_kit::test]
fn buttons_fit_in_the_narrowest_panel(cx: &mut TestAppContext) {
    let (handle, _view, _state, _fx) = connected(cx);
    click(cx, handle, ("conn-item", 0usize));

    for width in [900., 1280.] {
        cx.simulate_window_resize(handle, size(px(width), px(620.)));
        let (list, buttons) = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                let list = window.find("conn-list").bounds();
                let buttons = [
                    "conn-connect",
                    "conn-disconnect",
                    "conn-edit",
                    "conn-delete",
                ]
                .map(|id| window.find(id).bounds());
                (list, buttons)
            })
            .unwrap();
        for button in &buttons {
            assert!(button.left() >= list.left(), "{width}: {button:?}");
            assert!(button.right() <= list.right(), "{width}: {button:?}");
        }
        assert_eq!(buttons[3].right(), list.right(), "{width}");
    }
}
