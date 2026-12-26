//! 창 오른쪽 위에 띄우는 알림.

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::{App, IntoElement as _, SharedString, Styled as _, Window};

/// 창 오른쪽 위에 글 한 줄의 알림을 띄운다. `id`는 테스트가 글을 찾는 이름이다.
pub fn push_note(
    kind: NotificationType,
    id: &'static str,
    text: String,
    window: &mut Window,
    cx: &mut App,
) {
    window.push_notification(note(kind, id, text.into()), cx);
}

/// 글 한 줄의 알림. `id`는 테스트가 글을 찾는 이름이다.
pub fn note(kind: NotificationType, id: &'static str, text: SharedString) -> Notification {
    Notification::new()
        .with_type(kind)
        .content(move |_, _, _| Label::new(text.clone()).id(id).text_sm().into_any_element())
}
