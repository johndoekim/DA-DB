//! 처음 보는 SSH 서버의 호스트 키 확인 창.
//!
//! 실행 전 확인 창처럼 Enter로는 아무것도 하지 않는다([`crate::confirm_dialog`]). 믿는 일은 버튼을 눌러야 한다.

use std::rc::Rc;

use dadb_core::{HostKey, Text, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::{App, ParentElement as _, SharedString, Styled as _, Window, px};

use crate::confirm_dialog::{FocusOnDialog, confirm_footer};
use crate::connection_dialog::OnConfirm;
use crate::dialog_style::{dialog_body, open_dialog};

const HELP: Text = Text::new(
    "관리자에게 받은 지문과 같은지 확인하세요. 다르면 다른 서버가 가로채고 있을 수 있습니다",
    "Check that the fingerprint matches the one from your administrator. If it does not, another \
     server may be intercepting the connection",
);

/// 확인 창을 연다. "신뢰하고 연결"을 누르면 창을 닫고 `on_trust`를 부른다.
pub fn open_host_key_confirm(
    window: &mut Window,
    cx: &mut App,
    key: &HostKey,
    on_trust: OnConfirm,
) {
    let server = SharedString::from(tr_format!(
        "{}:{}의 호스트 키를 확인한 적이 없습니다.",
        "The host key of {}:{} has not been verified before.",
        key.host,
        key.port
    ));
    let fingerprint = SharedString::from(format!("{}  {}", key.key_type, key.fingerprint));
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let muted = cx.theme().muted_foreground;
        let on_trust = Rc::clone(&on_trust);
        dialog
            .title(tr!("처음 보는 SSH 서버", "Unknown SSH server"))
            .w(px(520.))
            .child(
                dialog_body()
                    .child(Label::new(server.clone()).id("host-key-server"))
                    .child(Label::new(fingerprint.clone()).id("host-key-fingerprint"))
                    .child(Label::new(HELP.get()).text_color(muted)),
            )
            .footer(confirm_footer(
                DialogFooter::new()
                    .child(
                        Button::new("host-key-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("host-key-trust")
                            .danger()
                            .label(tr!("신뢰하고 연결", "Trust and connect"))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                on_trust(window, cx);
                            }),
                    ),
            ))
            .on_ok(|_, _, _| false)
    });
}
