//! 구조를 바꾸는 창(#172)이 함께 쓰는 것: 실행, 취소, 실패와 결과 알림. 객체의 이름 바꾸기와 삭제([`crate::object_dialog`]),
//! 테이블 만들기와 구조 바꾸기([`crate::table_dialog`])가 쓴다.
//!
//! 창은 실행할 SQL을 보이고 단추로만 실행한다. Enter로는 실행되지 않는다. 실행은 화면([`crate::main_view`])이 세션에 시킨다.
//! 실패하면 창에 남아 까닭을 보이고, 끝나면 닫고 알림을 띄운다.

mod text;
mod view;

use std::rc::Rc;

use dadb_config::ConnectionTag;
use dadb_core::SqlDialect;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::{DialogFooter, DialogId};
use gpui_kit::component::notification::NotificationType;
use gpui_kit::{App, Context, Entity, FocusHandle, Render, SharedString, Window};

use self::text::{LOST_TEXT, end_text};
pub use self::text::{OPEN_TRANSACTION_TEXT, failed_text, script};
pub use self::view::{open_alter, rename_warning, render_running, run_footer, run_notes};
use crate::live::LiveKey;
use crate::note::push_note;
use crate::session::{AlterError, AlterJob, RunId, SaveOutcome, SessionHandle};

/// 구조를 바꿀 연결.
#[derive(Debug, Clone)]
pub struct AlterPlace {
    pub live: LiveKey,
    /// 창을 열 때의 연결 번호. 그사이 다시 연결했으면 실행하지 않는다.
    pub generation: u64,
    pub connection: String,
    pub tag: ConnectionTag,
    pub dialect: SqlDialect,
    /// 실행한 뒤 트랜잭션에 남는다(수동 커밋이거나 이미 열린 트랜잭션).
    pub stays_open: bool,
    /// 실행하면 열려 있는 결과를 닫는다.
    pub closes_open: bool,
}

/// 창의 단추가 화면에 시키는 일.
pub type OnForm<F> = Rc<dyn Fn(&Entity<F>, &mut Window, &mut App)>;

/// 화면에 시키는 일들.
pub struct AlterActions<F> {
    /// 실행한다.
    pub start: OnForm<F>,
    /// 실행하지 않고 SQL을 새 탭에 연다.
    pub open_sql: OnForm<F>,
}

/// 실행의 진행.
#[derive(Default)]
pub struct Execution {
    running: Option<Running>,
    /// 실행하지 못했거나 실패한 까닭.
    problem: Option<SharedString>,
    /// 끝나면 닫을 창.
    dialog: Option<DialogId>,
}

struct Running {
    run: RunId,
    session: SessionHandle,
    cancel: Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cancel {
    None,
    Sent,
}

impl Execution {
    pub fn problem(&self) -> Option<&SharedString> {
        self.problem.as_ref()
    }

    pub fn clear_problem(&mut self) {
        self.problem = None;
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    fn is_cancelling(&self) -> bool {
        matches!(&self.running, Some(running) if running.cancel == Cancel::Sent)
    }
}

/// 실행하는 단추.
#[derive(Debug, Clone, Copy)]
pub struct RunButton {
    pub label: &'static str,
    pub tone: RunTone,
}

/// 실행하면 잃는 것이 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunTone {
    Plain,
    /// 지우는 변경이다. 단추를 위험 색으로 보인다.
    Danger,
}

/// 구조를 바꾸는 창의 내용.
pub trait AlterForm: Render + Sized + 'static {
    fn place(&self) -> &AlterPlace;
    fn title(&self) -> SharedString;
    fn execution(&self) -> &Execution;
    fn execution_mut(&mut self) -> &mut Execution;
    /// 지금 고른 대로 실행할 것. 더 정할 것이 있으면 `None`이다.
    fn job(&self) -> Option<AlterJob>;
    fn run_button(&self) -> RunButton;
    /// 끝났을 때의 글.
    fn done_text(&self) -> String;
    /// 창을 열 때 포커스를 받을 칸. 없으면 창이 받는다.
    fn first_focus(&self, cx: &App) -> Option<FocusHandle>;

    /// 단추 줄.
    fn footer(form: &Entity<Self>, actions: &AlterActions<Self>, cx: &App) -> DialogFooter {
        run_footer(form, actions, None, cx)
    }

    /// Esc나 닫기를 눌렀다. 창을 닫아도 되면 참이다. 실행하는 동안에는 취소만 한다.
    fn escape(&mut self, cx: &mut Context<Self>) -> bool {
        self.cancel(cx);
        !self.execution().is_running()
    }

    fn set_problem(&mut self, problem: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.execution_mut().problem = Some(problem.into());
        cx.notify();
    }

    /// 실행을 시작했다.
    fn begin(&mut self, run: RunId, session: SessionHandle, cx: &mut Context<Self>) {
        let execution = self.execution_mut();
        execution.problem = None;
        execution.running = Some(Running {
            run,
            session,
            cancel: Cancel::None,
        });
        cx.notify();
    }

    /// 실행 중이면 취소한다. 창은 되돌린 뒤의 답을 기다린다.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(running) = &mut self.execution_mut().running
            && running.cancel == Cancel::None
        {
            running.cancel = Cancel::Sent;
            running.session.cancel(running.run);
            cx.notify();
        }
    }
}

/// 화면이 결과를 알릴 창. 어느 창인지는 몰라도 된다.
pub trait ShownAlter {
    /// 끝났다. 바꿨으면 창을 닫고 알림을 띄운다.
    fn finish(
        &self,
        result: &Result<SaveOutcome, Box<AlterError>>,
        window: &mut Window,
        cx: &mut App,
    );
    /// 실행하는 중에 세션이 사라졌다. 답은 오지 않는다.
    fn lose(&self, cx: &mut App);
}

impl<F: AlterForm> ShownAlter for Entity<F> {
    fn finish(
        &self,
        result: &Result<SaveOutcome, Box<AlterError>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let outcome = match result {
            Ok(outcome) => *outcome,
            Err(error) => {
                self.update(cx, |form, cx| {
                    form.execution_mut().running = None;
                    form.set_problem(failed_text(error), cx);
                });
                return;
            }
        };
        let (dialog, text) = self.update(cx, |form, _| {
            form.execution_mut().running = None;
            (
                form.execution().dialog,
                end_text(&form.done_text(), outcome),
            )
        });
        // 위에 다른 창(앱을 닫을지 묻는 창)이 떠 있을 수 있어 이 창만 닫는다.
        if let Some(dialog) = dialog {
            window.close_dialog_by_id(dialog, cx);
        }
        push_note(NotificationType::Success, "alter-done", text, window, cx);
    }

    fn lose(&self, cx: &mut App) {
        self.update(cx, |form, cx| {
            if form.execution_mut().running.take().is_some() {
                form.set_problem(LOST_TEXT.get(), cx);
            }
        });
    }
}
