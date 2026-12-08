//! 확인 창: 위험한 SQL, 연결을 버리면 잃는 작업(실행 중인 쓰기의 취소, 커밋하지 않은 트랜잭션의 롤백, #35),
//! 저장하지 않은 변경(#50).
//!
//! GPUI Kit 대화상자는 Enter를 확인(`on_ok`)으로 보낸다. 이 창들은 Enter로 실행하거나 취소하면 안 된다.
//! 한국어 IME가 조합을 확정하며 넘기는 Enter나, 습관처럼 다시 누르는 Ctrl+Enter로 실행되면 확인하는
//! 의미가 없다. 그래서 `on_ok`는 아무것도 하지 않고 창을 닫지 않는다. 실행·취소는 버튼을 눌러야 한다.
//! Esc는 창을 닫고 아무것도 하지 않는다.

use std::rc::Rc;

use dadb_config::ConnectionTag;
use dadb_core::TransactionStatus;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{App, ParentElement as _, SharedString, Styled as _, Window, px};

use crate::connection_dialog::OnConfirm;
use crate::run_guard::{LosingWork, RiskLine};
use crate::theme::danger_text;

/// 실행 중인 쓰기 줄의 본문.
const RUNNING_TEXT: &str =
    "실행 중인 쓰기 문장을 취소한다. 자동 커밋이면 되돌려지고, 트랜잭션 안이면 트랜잭션이 중단된다";

/// 잃는 작업을 받아들인 뒤 할 일. 확인 버튼의 문구가 달라진다.
#[derive(Debug, Clone, Copy)]
pub enum RunningAction {
    /// 새 SQL을 실행한다(같은 연결이라 트랜잭션은 남는다).
    Run,
    /// 다른 연결로 연결한다(다시 연결 포함).
    Connect,
    /// 창을 닫는다.
    Close,
    /// 에디터 탭을 닫는다(연결은 그대로라 트랜잭션은 남는다).
    CloseTab,
    /// 연결을 끊는다(#62).
    Disconnect,
}

impl RunningAction {
    /// 확인 버튼 문구. 트랜잭션이 롤백되면 "롤백하고", 실행 중인 쓰기만 취소되면 "취소하고"다.
    fn label(self, rolls_back: bool) -> &'static str {
        match (self, rolls_back) {
            (Self::Run, _) => "취소하고 실행",
            (Self::Connect, false) => "취소하고 연결",
            (Self::Connect, true) => "롤백하고 연결",
            (Self::Close, false) => "취소하고 닫기",
            (Self::Close, true) => "롤백하고 닫기",
            (Self::CloseTab, _) => "취소하고 탭 닫기",
            (Self::Disconnect, false) => "취소하고 끊기",
            (Self::Disconnect, true) => "롤백하고 끊기",
        }
    }
}

/// 롤백될 트랜잭션 줄의 문구. 실패한 트랜잭션도 저장점으로 앞의 변경을 되살릴 수 있어 잃는 것이 있다.
pub fn rollback_text(transaction: TransactionStatus) -> &'static str {
    match transaction {
        TransactionStatus::Idle | TransactionStatus::InTransaction => {
            "커밋하지 않은 트랜잭션이 롤백된다"
        }
        TransactionStatus::Failed => {
            "실패한 트랜잭션이 롤백된다. ROLLBACK TO SAVEPOINT로 되살릴 수 있던 변경도 사라진다"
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
        let (danger, on_danger, muted) = (theme.danger, danger_text(theme), theme.muted_foreground);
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
                                .text_color(on_danger),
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

/// 잃는 작업(실행 중인 쓰기, 커밋하지 않은 트랜잭션)을 받아들일지 묻는 창을 연다. 잃는 것을 한 줄씩 적는다.
/// 확인 버튼을 누르면 창을 닫고 `on_confirm`을 부른다. 실행 중인 문장의 취소는 `on_confirm`이 이어서 하는 일(다시
/// 실행, 연결, 닫기)이 보낸다. [돌아가기]·[계속 기다림]과 Esc는 아무것도 하지 않는다.
pub fn open_losing_work_confirm(
    window: &mut Window,
    cx: &mut App,
    work: &LosingWork,
    action: RunningAction,
    on_confirm: OnConfirm,
) {
    let preview = work
        .running_write
        .as_deref()
        .map(|preview| SharedString::from(preview.to_owned()));
    let rollback = work.transaction.map(rollback_text);
    let (title, keep) = if rollback.is_some() {
        ("커밋하지 않은 트랜잭션", "돌아가기")
    } else {
        ("실행 중인 쓰기", "계속 기다림")
    };
    let confirm = action.label(rollback.is_some());
    window.open_dialog(cx, move |dialog, _, cx| {
        let (muted, danger) = (cx.theme().muted_foreground, cx.theme().danger);
        let on_confirm = Rc::clone(&on_confirm);
        dialog
            .title(title)
            .w(px(480.))
            .when_some(preview.clone(), |dialog, preview| {
                dialog
                    .child(Label::new(RUNNING_TEXT))
                    .child(Label::new(preview).id("running-preview").text_color(muted))
            })
            .when_some(rollback, |dialog, text| {
                dialog.child(Label::new(text).id("losing-transaction").text_color(danger))
            })
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("losing-keep")
                            .label(keep)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("losing-confirm")
                            .danger()
                            .label(confirm)
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                on_confirm(window, cx);
                            }),
                    ),
            )
            .on_ok(|_, _, _| false)
    });
}

/// 여러 연결 확인 창에서 연결 하나의 줄들.
struct LosingSection {
    /// 연결 이름.
    name: SharedString,
    /// 취소될 실행 중인 쓰기의 미리 보기.
    preview: Option<SharedString>,
    /// 롤백될 트랜잭션의 문구.
    rollback: Option<&'static str>,
}

/// 여러 연결의 잃는 작업을 한 창에서 묻는다(창 닫기, #62). 연결 이름 아래에 그 연결에서 잃는 것을 적는다. 하나라도
/// 트랜잭션이 롤백되면 "롤백하고"다. 잃는 작업이 한 연결뿐이고 `named`가 거짓이면(연결이 하나만 열려 있다)
/// 이름 없이 [`open_losing_work_confirm`]과 같다.
pub fn open_losing_works_confirm(
    window: &mut Window,
    cx: &mut App,
    works: &[(String, LosingWork)],
    named: bool,
    action: RunningAction,
    on_confirm: OnConfirm,
) {
    if let ([(_, work)], false) = (works, named) {
        open_losing_work_confirm(window, cx, work, action, on_confirm);
        return;
    }
    let sections: Rc<[LosingSection]> = works
        .iter()
        .map(|(name, work)| LosingSection {
            name: SharedString::from(name.clone()),
            preview: work
                .running_write
                .as_deref()
                .map(|preview| SharedString::from(preview.to_owned())),
            rollback: work.transaction.map(rollback_text),
        })
        .collect();
    let rolls_back = works.iter().any(|(_, work)| work.transaction.is_some());
    let (title, keep) = if rolls_back {
        ("커밋하지 않은 트랜잭션", "돌아가기")
    } else {
        ("실행 중인 쓰기", "계속 기다림")
    };
    let confirm = action.label(rolls_back);
    window.open_dialog(cx, move |dialog, _, cx| {
        let (muted, danger) = (cx.theme().muted_foreground, cx.theme().danger);
        let on_confirm = Rc::clone(&on_confirm);
        let rows = sections.iter().enumerate().map(|(index, section)| {
            v_flex()
                .gap_1()
                .child(Label::new(section.name.clone()).id(("losing-connection", index)))
                .when_some(section.preview.clone(), |column, preview| {
                    column.child(Label::new(RUNNING_TEXT)).child(
                        Label::new(preview)
                            .id(("running-preview", index))
                            .text_color(muted),
                    )
                })
                .when_some(section.rollback, |column, text| {
                    column.child(
                        Label::new(text)
                            .id(("losing-transaction", index))
                            .text_color(danger),
                    )
                })
        });
        dialog
            .title(title)
            .w(px(480.))
            .child(v_flex().gap_3().children(rows))
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("losing-keep")
                            .label(keep)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("losing-confirm")
                            .danger()
                            .label(confirm)
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                on_confirm(window, cx);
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
