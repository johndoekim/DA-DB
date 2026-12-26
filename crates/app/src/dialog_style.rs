//! 대화상자의 공통 모양(#147): 글자 크기, 본문의 간격, 단추 줄.
//!
//! 단추 줄은 오른쪽 끝에 주 단추, 그 왼쪽에 취소나 닫기를 둔다. 창을 닫지 않는 일(연결 테스트, 기록 끄기 등)은
//! [`footer_gap`]으로 왼쪽 끝에 떨어뜨린다.

use gpui_kit::component::button::Button;
use gpui_kit::component::dialog::{Dialog, DialogAction, DialogId};
use gpui_kit::component::{WindowExt as _, v_flex};
use gpui_kit::{App, Div, IntoElement, ParentElement as _, Styled as _, Window, div};

/// 대화상자를 연다. 앱의 대화상자는 모두 이 함수로 연다. 대화상자는 앱 화면 바깥(창의 뿌리)에 그려져 앱 화면에 정한
/// 글자 크기를 물려받지 않으므로, 여기서 같은 크기로 정한다. 돌려준 번호로 그 창만 닫을 수 있다.
pub fn open_dialog(
    window: &mut Window,
    cx: &mut App,
    build: impl Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static,
) -> DialogId {
    window.open_dialog(cx, move |dialog, window, cx| {
        build(dialog.text_sm(), window, cx)
    })
}

/// 대화상자의 본문. 덩어리 사이를 띄운다. 대화상자에 자식을 바로 여럿 더하면 서로 붙는다.
pub fn dialog_body() -> Div {
    v_flex().gap_3()
}

/// Enter로도 눌리는 주 단추. GPUI Kit의 `DialogAction`은 남는 너비를 모두 차지해 단추가 길게 늘어난다. 글 너비만큼만
/// 차지하게 감싼다.
pub fn main_action(button: Button) -> impl IntoElement {
    div().flex_none().child(DialogAction::new().child(button))
}

/// 단추 줄에서 왼쪽 끝의 단추와 오른쪽 끝의 단추를 떨어뜨리는 자리.
pub fn footer_gap() -> Div {
    div().flex_1()
}
