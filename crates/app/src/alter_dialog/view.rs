//! 구조를 바꾸는 창이 함께 쓰는 그리기: 창, 단추 줄, 진행, 실행하기 전의 알림.

use std::rc::Rc;

use dadb_core::{DesignFeature, SqlDialect, Text, supports, tr};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{ActiveTheme as _, Disableable as _};
use gpui_kit::{
    AnyElement, App, Entity, IntoElement, ParentElement as _, Pixels, Styled as _, Window,
};

use super::{AlterActions, AlterForm, AlterPlace, Execution, RunTone};
use crate::confirm_dialog::{FocusOnDialog, close_finished, confirm_footer};
use crate::dialog_style::{dialog_body, footer_gap, open_dialog};
use crate::transfer::Tone;

/// 실행하지 않고 SQL을 편집 탭에 여는 단추.
const OPEN_SQL: Text = Text::new("새 탭에 SQL 열기", "Open SQL in a new tab");

/// 창을 연다. Esc와 닫기는 [`AlterForm::escape`]가 정한다. Enter는 아무것도 하지 않는다.
pub fn open_alter<F: AlterForm>(
    form: &Entity<F>,
    actions: AlterActions<F>,
    width: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let content = form.clone();
    let first = form.read(cx).first_focus(cx);
    let focus = first.is_none().then(FocusOnDialog::new);
    let id = open_dialog(window, cx, move |dialog, window, cx| {
        if let Some(focus) = &focus {
            focus.keep(window, cx);
        }
        let cancel = content.clone();
        let footer = F::footer(&content, &actions, cx);
        dialog
            .title(content.read(cx).title())
            .overlay_closable(false)
            .w(width)
            .child(content.clone())
            .footer(confirm_footer(footer))
            .on_ok(|_, _, _| false)
            .on_cancel(move |_, _, cx| cancel.update(cx, F::escape))
    });
    form.update(cx, |form, _| form.execution_mut().dialog = Some(id));
    if let Some(first) = first {
        first.focus(window, cx);
    }
}

/// 실행하는 단추 줄. `back`은 고르는 화면으로 돌아가는 단추다. 실행하는 동안에는 취소만 있다.
pub fn run_footer<F: AlterForm>(
    form: &Entity<F>,
    actions: &AlterActions<F>,
    back: Option<Button>,
    cx: &App,
) -> DialogFooter {
    let state = form.read(cx);
    let footer = DialogFooter::new();
    if state.execution().is_running() {
        let form = form.clone();
        return footer.child(
            Button::new("alter-stop")
                .label(tr!("취소", "Cancel"))
                .disabled(state.execution().is_cancelling())
                .on_click(move |_, _, cx| form.update(cx, F::cancel)),
        );
    }
    let (ready, button) = (state.job().is_some(), state.run_button());
    let open = {
        let (form, open_sql) = (form.clone(), Rc::clone(&actions.open_sql));
        Button::new("alter-open-sql")
            .label(OPEN_SQL.get())
            .disabled(!ready)
            .on_click(move |_, window, cx| open_sql(&form, window, cx))
    };
    let run = {
        let (form, start) = (form.clone(), Rc::clone(&actions.start));
        let run = Button::new("alter-run")
            .label(button.label)
            .disabled(!ready)
            .on_click(move |_, window, cx| start(&form, window, cx));
        match button.tone {
            RunTone::Plain => run.primary(),
            RunTone::Danger => run.danger(),
        }
    };
    let cancel = Button::new("alter-cancel")
        .label(tr!("취소", "Cancel"))
        .on_click(|_, window, cx| {
            close_finished(window, cx);
        });
    footer
        .children(back)
        .child(open)
        .child(footer_gap())
        .child(cancel)
        .child(run)
}

/// 실행하는 동안의 본문.
pub fn render_running(execution: &Execution, cx: &App) -> AnyElement {
    let text = if execution.is_cancelling() {
        tr!("취소하는 중…", "Canceling…")
    } else {
        tr!("실행하는 중…", "Running…")
    };
    dialog_body()
        .child(
            Progress::new("alter-progress")
                .loading(true)
                .accessibility_label(tr!("진행", "Progress")),
        )
        .child(
            Label::new(text)
                .id("alter-running")
                .text_color(cx.theme().muted_foreground),
        )
        .into_any_element()
}

/// 실행하면 언제 저장되는지와, 열린 결과를 닫는지. `statements`는 실행할 문장의 수다.
pub fn run_notes(place: &AlterPlace, statements: usize) -> Vec<(Tone, String)> {
    let saved = if !supports(place.dialect, DesignFeature::Transaction) && statements > 1 {
        tr!(
            "문장마다 바로 저장되고 되돌릴 수 없습니다. 중간에 실패하면 앞의 문장은 실행된 채로 남습니다",
            "Each statement takes effect immediately and cannot be undone. If one fails, the \
             statements before it stay applied"
        )
    } else if !supports(place.dialect, DesignFeature::Transaction) {
        tr!(
            "실행하면 바로 저장되고 되돌릴 수 없습니다",
            "Takes effect immediately and cannot be undone"
        )
    } else if place.stays_open {
        tr!(
            "바꾼 구조는 커밋하거나 롤백할 때까지 트랜잭션에 남습니다",
            "The change stays in the transaction until you commit or roll back"
        )
    } else if statements > 1 {
        tr!(
            "한 트랜잭션으로 실행하고 커밋합니다. 한 문장이라도 실패하면 모두 되돌립니다",
            "Runs and commits in one transaction. If any statement fails, everything is undone"
        )
    } else {
        tr!(
            "실행하면 바로 커밋합니다",
            "Commits as soon as it finishes running"
        )
    };
    let mut notes = vec![(Tone::Plain, saved.to_owned())];
    if place.closes_open {
        let closes = tr!(
            "시작하면 열려 있는 결과를 닫습니다. 받은 행은 남습니다",
            "Starting closes the open result. Rows already fetched are kept"
        );
        notes.push((Tone::Plain, closes.to_owned()));
    }
    notes
}

/// 이름을 바꿔도 따라 바뀌지 않는 것. `PostgreSQL`의 뷰는 이름이 아니라 번호로 테이블을 가리키고, `SQLite`는 뷰와 트리거의 글을
/// 고쳐 준다.
pub fn rename_warning(dialect: SqlDialect) -> Option<&'static str> {
    match dialect {
        SqlDialect::Postgres => Some(tr!(
            "함수와 프로시저에 적힌 이름은 바뀌지 않습니다",
            "The name is not updated inside functions and procedures"
        )),
        SqlDialect::MySql | SqlDialect::SqlServer => Some(tr!(
            "뷰, 함수, 프로시저, 트리거에 적힌 이름은 바뀌지 않습니다",
            "The name is not updated inside views, functions, procedures and triggers"
        )),
        SqlDialect::ClickHouse => Some(tr!(
            "뷰와 딕셔너리에 적힌 이름은 바뀌지 않습니다",
            "The name is not updated inside views and dictionaries"
        )),
        SqlDialect::DuckDb => Some(tr!(
            "뷰와 매크로에 적힌 이름은 바뀌지 않습니다",
            "The name is not updated inside views and macros"
        )),
        SqlDialect::Sqlite => None,
    }
}
