//! 확인 창: 위험한 SQL, 실행 중인 쓰기의 취소, 저장하지 않은 변경(#50).
//!
//! GPUI Kit 대화상자는 Enter를 확인(`on_ok`)으로 보낸다. 이 창들은 Enter로 실행하거나 취소하면 안 된다.
//! 한국어 IME가 조합을 확정하며 넘기는 Enter나, 습관처럼 다시 누르는 Ctrl+Enter로 실행되면 확인하는
//! 의미가 없다. 그래서 `on_ok`는 아무것도 하지 않고 창을 닫지 않는다. 실행·취소는 버튼을 눌러야 한다.
//! Esc는 창을 닫고 아무것도 하지 않는다.

use std::rc::Rc;

use dadb_config::ConnectionTag;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{App, ParentElement as _, SharedString, Styled as _, Window, px};

use crate::connection_dialog::OnConfirm;
use crate::run_guard::RiskLine;

/// 실행 중인 쓰기 확인 창의 본문.
const RUNNING_TEXT: &str =
    "실행 중인 쓰기 문장을 취소한다. 자동 커밋이면 되돌려지고, 트랜잭션 안이면 트랜잭션이 중단된다";

/// 실행 중인 쓰기를 취소한 뒤 할 일. 확인 버튼의 문구가 달라진다.
#[derive(Debug, Clone, Copy)]
pub enum RunningAction {
    /// 새 SQL을 실행한다.
    Run,
    /// 다른 연결로 연결한다(다시 연결 포함).
    Connect,
    /// 창을 닫는다.
    Close,
}

impl RunningAction {
    fn label(self) -> &'static str {
        match self {
            Self::Run => "취소하고 실행",
            Self::Connect => "취소하고 연결",
            Self::Close => "취소하고 닫기",
        }
    }
}

/// 위험한 SQL 확인 창을 연다. [실행]을 누르면 창을 닫고 `on_run`을 부른다.
///
/// `connection`은 실행할 연결의 이름이다. 운영 연결이면 이름 앞에 운영 표시를 붙인다.
pub fn open_risk_confirm(
    window: &mut Window,
    cx: &mut App,
    connection: &str,
    tag: ConnectionTag,
    lines: &[RiskLine],
    on_run: OnConfirm,
) {
    let connection = SharedString::from(format!("{connection}에서 실행한다"));
    let lines: Rc<[(SharedString, SharedString)]> = lines
        .iter()
        .map(|line| {
            (
                SharedString::from(line.text.clone()),
                SharedString::from(line.preview.clone()),
            )
        })
        .collect();
    let production = tag == ConnectionTag::Production;
    window.open_dialog(cx, move |dialog, _, cx| {
        let theme = cx.theme();
        let (danger, danger_foreground, muted) = (
            theme.danger,
            theme.danger_foreground,
            theme.muted_foreground,
        );
        let on_run = Rc::clone(&on_run);
        let rows = lines.iter().enumerate().map(|(index, (text, preview))| {
            v_flex()
                .gap_1()
                .child(
                    Label::new(text.clone())
                        .id(("risk-line", index))
                        .text_color(danger),
                )
                .child(
                    Label::new(preview.clone())
                        .id(("risk-preview", index))
                        .text_color(muted),
                )
        });
        dialog
            .title("위험한 SQL 확인")
            .w(px(520.))
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .when(production, |row| {
                        row.child(
                            Label::new("운영")
                                .id("risk-tag")
                                .px_1()
                                .rounded_sm()
                                .text_xs()
                                .bg(danger)
                                .text_color(danger_foreground),
                        )
                    })
                    .child(Label::new(connection.clone()).id("risk-connection")),
            )
            .child(v_flex().gap_2().children(rows))
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("risk-cancel")
                            .label("취소")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(Button::new("risk-run").danger().label("실행").on_click(
                        move |_, window, cx| {
                            window.close_dialog(cx);
                            on_run(window, cx);
                        },
                    )),
            )
            .on_ok(|_, _, _| false)
    });
}

/// 실행 중인 쓰기를 취소할지 묻는 창을 연다. 확인 버튼을 누르면 창을 닫고 `on_cancel_running`을 부른다.
/// 실행 중인 문장의 취소는 `on_cancel_running`이 이어서 하는 일(다시 실행, 연결)이 보낸다.
pub fn open_running_write_confirm(
    window: &mut Window,
    cx: &mut App,
    preview: &str,
    action: RunningAction,
    on_cancel_running: OnConfirm,
) {
    let preview = SharedString::from(preview.to_owned());
    window.open_dialog(cx, move |dialog, _, cx| {
        let muted = cx.theme().muted_foreground;
        let on_cancel_running = Rc::clone(&on_cancel_running);
        dialog
            .title("실행 중인 쓰기")
            .w(px(480.))
            .child(Label::new(RUNNING_TEXT))
            .child(
                Label::new(preview.clone())
                    .id("running-preview")
                    .text_color(muted),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("running-keep")
                            .label("계속 기다림")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("running-cancel")
                            .danger()
                            .label(action.label())
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                on_cancel_running(window, cx);
                            }),
                    ),
            )
            .on_ok(|_, _, _| false)
    });
}

/// 저장하지 않은 변경을 어떻게 할지 묻는 창을 연다(#50). 다른 파일을 열거나, 새로 만들거나, 창을 닫기 전에
/// 띄운다. [저장]은 `on_save`, [저장 안 함]은 `on_discard`를 부르고, [취소]와 Esc는 아무것도 하지 않는다.
pub fn open_unsaved_confirm(
    window: &mut Window,
    cx: &mut App,
    name: &str,
    on_save: OnConfirm,
    on_discard: OnConfirm,
) {
    let text = SharedString::from(format!("\"{name}\"의 변경을 저장하지 않았다"));
    window.open_dialog(cx, move |dialog, _, _| {
        let (on_save, on_discard) = (Rc::clone(&on_save), Rc::clone(&on_discard));
        dialog
            .title("저장하지 않은 변경")
            .w(px(440.))
            .child(Label::new(text.clone()).id("unsaved-text"))
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("unsaved-cancel")
                            .label("취소")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(Button::new("unsaved-discard").label("저장 안 함").on_click(
                        move |_, window, cx| {
                            window.close_dialog(cx);
                            on_discard(window, cx);
                        },
                    ))
                    .child(
                        Button::new("unsaved-save")
                            .primary()
                            .label("저장")
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                on_save(window, cx);
                            }),
                    ),
            )
            .on_ok(|_, _, _| false)
    });
}
