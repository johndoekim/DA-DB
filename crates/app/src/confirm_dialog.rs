//! 확인 창: 위험한 SQL, 연결을 버리면 잃는 작업(실행 중인 쓰기의 취소, 커밋하지 않은 트랜잭션의 롤백, #35,
//! 저장하지 않은 셀 편집, #71), 저장하지 않은 변경(#50), 바깥에서 바뀐 파일의 덮어쓰기(#118), 셀 편집 저장(#71). 다른
//! 곳에서 바뀐 값을 묻는 창(#121)은 [`crate::conflict_dialog`]에 있다.
//!
//! 이 창들은 Enter로 실행하거나 취소하면 안 된다. 한국어 IME가 조합을 확정하며 넘기는 Enter나, 습관처럼 다시 누르는
//! Ctrl+Enter로 실행되면 확인하는 의미가 없다. GPUI Kit 대화상자는 Enter를 포커스가 있는 단추에, 단추가 없으면
//! 확인(`on_ok`)에 보낸다. 그래서 세 가지를 한다(#129).
//! - `on_ok`는 아무것도 하지 않고 창을 닫지 않는다.
//! - 단추 줄([`confirm_footer`])에서는 단추에 포커스가 있어도 Enter를 `on_ok`에 보낸다. 단추는 누르거나 Space로 고른다.
//! - 창을 열 때 GPUI Kit이 첫 단추에 주는 포커스를 창에 돌려준다([`FocusOnDialog`]). 이어서 친 Space에 닫히지 않는다.
//!
//! Esc는 창을 닫고 아무것도 하지 않는다.

use std::cell::Cell;
use std::rc::Rc;

use dadb_config::ConnectionTag;
use dadb_core::{Text, TransactionStatus, plural, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{Confirm, DialogFooter};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClickEvent, ElementId, InteractiveElement as _, IntoElement, KeyBinding,
    ParentElement as _, SharedString, Styled as _, Window, div, px,
};

use crate::connection_dialog::OnConfirm;
use crate::dialog_style::{dialog_body, open_dialog};
use crate::query_state::with_commas;
use crate::run_guard::{Losing, LosingWork, RiskLine};
use crate::theme::danger_text;

/// 확인 창 단추 줄의 키 문맥.
const FOOTER_CONTEXT: &str = "ConfirmFooter";

/// 확인 창의 키를 묶는다. 앱 화면을 만들 때 부른다.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "enter",
        Confirm { secondary: false },
        Some(FOOTER_CONTEXT),
    )]);
}

/// 확인 창의 단추 줄. 단추에 포커스가 있어도 Enter는 단추를 누르지 않고 창의 `on_ok`로 간다.
pub fn confirm_footer(footer: DialogFooter) -> impl IntoElement {
    div().key_context(FOOTER_CONTEXT).child(footer)
}

/// 운영 연결임을 알리는 표시. 연결 이름 앞에 둔다.
pub fn production_tag<I: Into<ElementId>>(id: I, cx: &App) -> impl IntoElement + use<I> {
    let theme = cx.theme();
    Label::new(tr!("운영", "Production"))
        .id(id)
        .px_1()
        .rounded_sm()
        .text_xs()
        .bg(theme.danger)
        .text_color(danger_text(theme))
}

/// 확인 창을 처음 그릴 때 한 번, GPUI Kit이 첫 단추로 옮길 포커스를 창에 돌려준다.
pub struct FocusOnDialog(Cell<bool>);

impl FocusOnDialog {
    pub fn new() -> Self {
        Self(Cell::new(true))
    }

    /// 대화상자를 만드는 함수에서 부른다. GPUI Kit은 이 함수가 끝난 뒤 포커스 옮기기를 미뤄 두므로, 한 번 더 미뤄 그
    /// 뒤에 되돌린다.
    pub fn keep(&self, window: &mut Window, cx: &mut App) {
        if !self.0.replace(false) {
            return;
        }
        let Some(dialog) = window.focused(cx) else {
            return;
        };
        window.defer(cx, move |window, cx| {
            window.defer(cx, move |window, cx| dialog.focus(window, cx));
        });
    }
}

/// 할 일을 마친 대화상자를 닫고 포커스를 열기 전 자리로 바로 돌려준다. 늘 `false`를 돌려주며, `on_ok`는 이 값을 그대로
/// 돌려준다(이미 닫았으니 GPUI Kit이 또 닫지 않게).
///
/// `on_ok`가 `true`를 돌려줘도 닫히지만, 그때 GPUI Kit은 포커스를 250 ms 뒤에 되돌리고 그사이 다른 곳이 포커스를 잡았으면
/// 되돌리지 않는다. 앱은 포커스가 사라지면 에디터에 주므로 포커스가 에디터에 남고, 이어서 친 키가 SQL 글에
/// 들어간다(#129). 다른 창을 열 수 있는 일은 이것을 부른 뒤에 한다.
pub fn close_finished(window: &mut Window, cx: &mut App) -> bool {
    window.close_dialog(cx);
    false
}

/// 실행 중인 쓰기 줄의 본문.
const RUNNING_TEXT: Text = Text::new(
    "실행 중인 쓰기 문장을 취소합니다. 자동 커밋이면 변경을 되돌리고 트랜잭션 안이면 트랜잭션을 \
     중단합니다",
    "The running write statement will be canceled. With auto-commit its changes are undone. \
     Inside a transaction, the transaction is aborted",
);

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
    /// 확인 버튼 문구. 트랜잭션이 롤백되면 "롤백하고", 실행 중인 쓰기가 취소되면 "취소하고", 저장하지 않은 셀 편집만
    /// 버리면 "버리고"다. 실행과 탭 닫기는 연결이 그대로라 트랜잭션을 롤백하지 않는다(취소한 문장이 트랜잭션을 실패로
    /// 만들 수는 있다).
    fn label(self, losing: Losing) -> &'static str {
        match (self, losing) {
            (Self::Run, Losing::Discard) => tr!("버리고 실행", "Discard and run"),
            (Self::Run, Losing::Cancel | Losing::Rollback) => tr!("취소하고 실행", "Stop and run"),
            (Self::Connect, Losing::Discard) => tr!("버리고 연결", "Discard and connect"),
            (Self::Connect, Losing::Cancel) => tr!("취소하고 연결", "Stop and connect"),
            (Self::Connect, Losing::Rollback) => tr!("롤백하고 연결", "Roll back and connect"),
            (Self::Close, Losing::Discard) => tr!("버리고 닫기", "Discard and close"),
            (Self::Close, Losing::Cancel) => tr!("취소하고 닫기", "Stop and close"),
            (Self::Close, Losing::Rollback) => tr!("롤백하고 닫기", "Roll back and close"),
            (Self::CloseTab, Losing::Discard) => tr!("버리고 탭 닫기", "Discard and close tab"),
            (Self::CloseTab, Losing::Cancel | Losing::Rollback) => {
                tr!("취소하고 탭 닫기", "Stop and close tab")
            }
            (Self::Disconnect, Losing::Discard) => tr!("버리고 끊기", "Discard and disconnect"),
            (Self::Disconnect, Losing::Cancel) => tr!("취소하고 끊기", "Stop and disconnect"),
            (Self::Disconnect, Losing::Rollback) => {
                tr!("롤백하고 끊기", "Roll back and disconnect")
            }
        }
    }
}

/// 잃는 것에 따른 확인 창 제목과 [돌아가기] 단추 문구.
fn losing_title(losing: Losing) -> (&'static str, &'static str) {
    match losing {
        Losing::Rollback => (
            tr!("커밋하지 않은 트랜잭션", "Uncommitted transaction"),
            tr!("돌아가기", "Go back"),
        ),
        Losing::Cancel => (
            tr!("실행 중인 쓰기", "Write in progress"),
            tr!("계속 기다림", "Keep waiting"),
        ),
        Losing::Discard => (
            tr!("저장하지 않은 변경", "Unsaved changes"),
            tr!("돌아가기", "Go back"),
        ),
    }
}

/// 버려질 셀 편집 줄의 문구(#71). 없으면 `None`.
pub fn losing_edits_text(edits: usize) -> Option<String> {
    (edits > 0).then(|| {
        let changes_en = plural(edits, "change", "changes");
        tr_format!(
            "저장하지 않은 셀 변경 {}건을 버립니다",
            "{} unsaved cell {changes_en} will be discarded",
            with_commas(edits)
        )
    })
}

/// 롤백될 트랜잭션 줄의 문구. 실패한 트랜잭션도 저장점으로 앞의 변경을 되살릴 수 있어 잃는 것이 있다.
pub fn rollback_text(transaction: TransactionStatus) -> &'static str {
    match transaction {
        TransactionStatus::Idle | TransactionStatus::InTransaction => {
            tr!(
                "커밋하지 않은 트랜잭션이 롤백됩니다",
                "The uncommitted transaction will be rolled back"
            )
        }
        TransactionStatus::Failed => {
            tr!(
                "실패한 트랜잭션이 롤백됩니다. ROLLBACK TO SAVEPOINT로 되살릴 수 있던 변경도 \
                 사라집니다",
                "The failed transaction will be rolled back. Changes that ROLLBACK TO SAVEPOINT \
                 could have restored will be lost too"
            )
        }
    }
}

/// 확인 창에 보이는 문장의 앞부분. 에디터의 글처럼 고정폭 글꼴로 쓴다.
fn sql_preview(text: SharedString, id: impl Into<ElementId>, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    Label::new(text)
        .id(id)
        .font_family(theme.mono_font_family.clone())
        .text_color(theme.muted_foreground)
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
    let connection = SharedString::from(tr_format!(
        "{connection}에서 실행합니다",
        "This will run on {connection}"
    ));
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
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let danger = cx.theme().danger;
        let on_run = Rc::clone(&on_run);
        let rows = lines.iter().enumerate().map(|(index, (text, preview))| {
            v_flex()
                .gap_1()
                .child(
                    Label::new(text.clone())
                        .id(("risk-line", index))
                        .text_color(danger),
                )
                .child(sql_preview(preview.clone(), ("risk-preview", index), cx))
        });
        dialog
            .title(tr!("위험한 SQL 확인", "Confirm risky SQL"))
            .w(px(520.))
            .child(
                dialog_body()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .when(production, |row| row.child(production_tag("risk-tag", cx)))
                            .child(Label::new(connection.clone()).id("risk-connection")),
                    )
                    .children(rows),
            )
            .footer(confirm_footer(
                DialogFooter::new()
                    .child(
                        Button::new("risk-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("risk-run")
                            .danger()
                            .label(tr!("실행", "Run"))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                on_run(window, cx);
                            }),
                    ),
            ))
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
    let edits = losing_edits_text(work.unsaved_edits).map(SharedString::from);
    let (title, keep) = losing_title(work.losing());
    let confirm = action.label(work.losing());
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let danger = cx.theme().danger;
        let on_confirm = Rc::clone(&on_confirm);
        dialog
            .title(title)
            .w(px(480.))
            .child(
                dialog_body()
                    .when_some(preview.clone(), |body, preview| {
                        body.child(
                            v_flex()
                                .gap_1()
                                .child(Label::new(RUNNING_TEXT.get()))
                                .child(sql_preview(preview, "running-preview", cx)),
                        )
                    })
                    .when_some(rollback, |body, text| {
                        body.child(Label::new(text).id("losing-transaction").text_color(danger))
                    })
                    .when_some(edits.clone(), |body, text| {
                        body.child(Label::new(text).id("losing-edits").text_color(danger))
                    }),
            )
            .footer(confirm_footer(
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
            ))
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
    /// 버려질 셀 편집의 문구.
    edits: Option<SharedString>,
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
            edits: losing_edits_text(work.unsaved_edits).map(SharedString::from),
        })
        .collect();
    // 가장 무거운 것(롤백 > 취소 > 버림)으로 제목과 단추를 정한다.
    let losing = works
        .iter()
        .map(|(_, work)| work.losing())
        .min_by_key(|losing| match losing {
            Losing::Rollback => 0,
            Losing::Cancel => 1,
            Losing::Discard => 2,
        })
        .unwrap_or(Losing::Discard);
    let (title, keep) = losing_title(losing);
    let confirm = action.label(losing);
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let danger = cx.theme().danger;
        let on_confirm = Rc::clone(&on_confirm);
        let rows = sections.iter().enumerate().map(|(index, section)| {
            v_flex()
                .gap_1()
                .child(Label::new(section.name.clone()).id(("losing-connection", index)))
                .when_some(section.preview.clone(), |column, preview| {
                    column
                        .child(Label::new(RUNNING_TEXT.get()))
                        .child(sql_preview(preview, ("running-preview", index), cx))
                })
                .when_some(section.rollback, |column, text| {
                    column.child(
                        Label::new(text)
                            .id(("losing-transaction", index))
                            .text_color(danger),
                    )
                })
                .when_some(section.edits.clone(), |column, text| {
                    column.child(
                        Label::new(text)
                            .id(("losing-edits", index))
                            .text_color(danger),
                    )
                })
        });
        dialog
            .title(title)
            .w(px(480.))
            .child(v_flex().gap_3().children(rows))
            .footer(confirm_footer(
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
            ))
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
    let text = SharedString::from(tr_format!(
        "\"{name}\"의 변경을 저장하지 않았습니다",
        "Changes to \"{name}\" are not saved"
    ));
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let (on_save, on_discard) = (Rc::clone(&on_save), Rc::clone(&on_discard));
        dialog
            .title(tr!("저장하지 않은 변경", "Unsaved changes"))
            .w(px(440.))
            .child(Label::new(text.clone()).id("unsaved-text"))
            .footer(confirm_footer(
                DialogFooter::new()
                    .child(
                        Button::new("unsaved-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("unsaved-discard")
                            .label(tr!("저장 안 함", "Don't save"))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                on_discard(window, cx);
                            }),
                    )
                    .child(
                        Button::new("unsaved-save")
                            .primary()
                            .label(tr!("저장", "Save"))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                on_save(window, cx);
                            }),
                    ),
            ))
            .on_ok(|_, _, _| false)
    });
}

/// 바깥에서 바뀐 파일을 저장할 때 고를 수 있는 일(#118).
pub struct OverwriteChoices {
    /// 고친 내용을 버리고 파일을 다시 읽는다.
    pub reload: OnConfirm,
    /// 다른 파일에 저장한다.
    pub save_as: OnConfirm,
    /// 바뀐 파일을 탭의 글로 덮어쓴다.
    pub overwrite: OnConfirm,
}

/// 다른 프로그램이 바꾼 파일을 저장하려 할 때 어떻게 할지 묻는 창을 연다(#118). [취소]와 Esc는 아무것도 하지 않는다.
pub fn open_overwrite_confirm(
    window: &mut Window,
    cx: &mut App,
    name: &str,
    choices: OverwriteChoices,
) {
    let text = SharedString::from(tr_format!(
        "\"{name}\"에 덮어쓰면 그 변경이 사라집니다",
        "Overwriting \"{name}\" discards that change"
    ));
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let muted = cx.theme().muted_foreground;
        let choice = |run: &OnConfirm| {
            let run = Rc::clone(run);
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                window.close_dialog(cx);
                run(window, cx);
            }
        };
        dialog
            .title(tr!(
                "다른 프로그램이 파일을 바꿨습니다",
                "Another program changed the file"
            ))
            .w(px(480.))
            .child(
                dialog_body()
                    .child(Label::new(text.clone()).id("overwrite-text"))
                    .child(
                        Label::new(tr!(
                            "다시 읽으면 이 탭에서 편집한 내용을 버립니다",
                            "Reloading discards your edits in this tab"
                        ))
                        .id("overwrite-reload-text")
                        .text_color(muted),
                    ),
            )
            .footer(confirm_footer(
                DialogFooter::new()
                    .child(
                        Button::new("overwrite-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("overwrite-reload")
                            .label(tr!("다시 읽기", "Reload"))
                            .on_click(choice(&choices.reload)),
                    )
                    .child(
                        Button::new("overwrite-save-as")
                            .label(tr!("다른 이름으로", "Save as"))
                            .on_click(choice(&choices.save_as)),
                    )
                    .child(
                        Button::new("overwrite-run")
                            .danger()
                            .label(tr!("덮어쓰기", "Overwrite"))
                            .on_click(choice(&choices.overwrite)),
                    ),
            ))
            .on_ok(|_, _, _| false)
    });
}

/// 셀 편집 저장 확인 창에 보일 것(#71).
#[derive(Debug, Clone)]
pub struct SavePreview {
    /// 저장할 연결의 이름.
    pub connection: String,
    pub tag: ConnectionTag,
    /// 저장할 변경 건수(문장 수와 같다).
    pub count: usize,
    /// 실행할 문장들. 문장 끝에 `;`을 붙여 줄로 잇는다.
    pub sql: String,
    /// 저장하기 전에 더 받을 행이 남은 결과를 닫는다.
    pub closes_open: bool,
    /// 바꿀 행이 있어 저장하기 전에 지금 값을 견준다(#121). 새 행만 넣으면 견줄 것이 없다.
    pub compares: bool,
    /// 바뀌었는지 알 수 없는 칸 수(#121).
    pub unseen: usize,
    /// 저장한 뒤 트랜잭션에 남는다(수동 커밋이거나 이미 열린 트랜잭션). 아니면 저장하며 커밋한다.
    pub stays_open: bool,
}

/// 셀 편집 저장 확인 창의 SQL 칸 접근성 이름.
pub const SAVE_SQL_LABEL: Text = Text::new("저장할 SQL", "SQL to save");

/// 그사이 바뀌었는지 확인할 수 없는 셀이 있다는 안내. 없으면 `None`.
fn unseen_text(unseen: usize) -> Option<SharedString> {
    (unseen > 0).then(|| {
        let cells_en = plural(unseen, "cell", "cells");
        SharedString::from(tr_format!(
            "셀 {}개는 그사이 바뀌었는지 확인할 수 없습니다",
            "Cannot check whether {} {cells_en} changed in the meantime",
            with_commas(unseen)
        ))
    })
}

/// 저장한 변경이 커밋되는지, 트랜잭션에 남는지.
fn save_end_text(stays_open: bool) -> SharedString {
    if stays_open {
        tr!(
            "저장한 변경은 커밋하거나 롤백할 때까지 트랜잭션에 남습니다",
            "Saved changes stay in the transaction until you commit or roll back"
        )
        .into()
    } else {
        tr!(
            "한 트랜잭션으로 저장하고 커밋합니다. 한 문장이라도 실패하면 모두 되돌립니다",
            "Saves and commits in one transaction. If any statement fails, everything is undone"
        )
        .into()
    }
}

/// 셀 편집 저장 확인 창을 연다(#71). 실행할 SQL을 읽기 전용 에디터로 늘 보인다. 운영 연결이면 운영 표시를 붙인다.
/// [저장]을 누르면 창을 닫고 `on_save`를 부른다. Enter로는 저장하지 않는다.
pub fn open_save_confirm(
    window: &mut Window,
    cx: &mut App,
    preview: &SavePreview,
    on_save: OnConfirm,
) {
    let (connection, count) = (&preview.connection, with_commas(preview.count));
    let changes_en = plural(preview.count, "change", "changes");
    let heading = SharedString::from(tr_format!(
        "{connection}에 변경 {count}건을 저장합니다",
        "This will save {count} {changes_en} to {connection}"
    ));
    let production = preview.tag == ConnectionTag::Production;
    let (closes_open, compares) = (preview.closes_open, preview.compares);
    let (unseen, transaction) = (
        unseen_text(preview.unseen),
        save_end_text(preview.stays_open),
    );
    let sql = preview.sql.clone();
    let editor = cx.new(|cx| {
        EditorState::new(window, cx)
            .language("sql")
            .line_number(true)
    });
    editor.update(cx, |editor, cx| editor.set_value(sql, window, cx));
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let muted = cx.theme().muted_foreground;
        let on_save = Rc::clone(&on_save);
        dialog
            .title(tr!("변경 저장", "Save changes"))
            .w(px(640.))
            .child(
                dialog_body()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .when(production, |row| row.child(production_tag("save-tag", cx)))
                            .child(Label::new(heading.clone()).id("save-heading")),
                    )
                    .child(
                        div().h(px(240.)).child(
                            Editor::new(&editor)
                                .readonly(true)
                                .h_full()
                                .aria_label(SAVE_SQL_LABEL.get()),
                        ),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                Label::new(transaction.clone())
                                    .id("save-transaction")
                                    .text_color(muted),
                            )
                            .when(compares, |notes| {
                                notes.child(
                                    Label::new(tr!(
                                        "조회한 뒤 다른 곳에서 바뀐 값이 있으면 저장하지 않고 \
                                             먼저 묻습니다",
                                        "If a value was changed elsewhere after you ran the \
                                             query, nothing is saved until you decide"
                                    ))
                                    .id("save-compares")
                                    .text_color(muted),
                                )
                            })
                            .when_some(unseen.clone(), |notes, text| {
                                notes.child(Label::new(text).id("save-unseen").text_color(muted))
                            })
                            .when(closes_open, |notes| {
                                notes.child(
                                    Label::new(tr!(
                                        "아직 받을 행이 남은 결과는 먼저 닫습니다",
                                        "The result that still has rows to fetch will be closed \
                                         first"
                                    ))
                                    .id("save-closes-open")
                                    .text_color(muted),
                                )
                            }),
                    ),
            )
            .footer(confirm_footer(
                DialogFooter::new()
                    .child(
                        Button::new("save-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("save-run")
                            .primary()
                            .label(tr!("저장", "Save"))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                on_save(window, cx);
                            }),
                    ),
            ))
            .on_ok(|_, _, _| false)
    });
}
