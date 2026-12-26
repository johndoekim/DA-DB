//! 실행 계획 보기(#163). 커서가 있는 문장이나 고른 문장 하나의 계획을 탭의 연결에서 묻는다. 보낼 수 없는 문장은 보내지 않고
//! 이유를 알린다.

use dadb_core::{PlanGap, PlanMode, plan_gap, statements_to_run, tr};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::NotificationType;
use gpui_kit::{Context, Window};

use super::MainView;
use crate::live::RunOrigin;
use crate::note::note;
use crate::session::Session;
use crate::sql_editor::{MeasurePlan, ShowPlan, SqlEditor};

/// 실행 계획 단축키. DBeaver와 같은 키다.
#[cfg(target_os = "macos")]
pub(super) const PLAN_KEY: &str = "cmd-shift-e";
#[cfg(not(target_os = "macos"))]
pub(super) const PLAN_KEY: &str = "ctrl-shift-e";

/// 계획을 묻지 못했다는 알림을 하나만 띄우는 이름표.
struct PlanNote;

fn plan_gap_text(gap: PlanGap) -> &'static str {
    match gap {
        PlanGap::Empty => tr!(
            "실행 계획을 볼 문장이 없습니다",
            "There is no statement to show a query plan for"
        ),
        PlanGap::Several => tr!(
            "실행 계획은 한 문장씩 봅니다. 문장 하나만 선택하세요",
            "Query plans are shown one statement at a time. Select a single statement"
        ),
        PlanGap::AlreadyPlan => tr!(
            "이미 실행 계획을 묻는 문장입니다. 그대로 실행하세요",
            "This statement already asks for a query plan. Run it as it is"
        ),
        PlanGap::NoPlan => tr!(
            "실행 계획이 없는 종류의 문장입니다. SELECT, INSERT, UPDATE, DELETE, MERGE의 계획을 볼 수 \
             있습니다",
            "This kind of statement has no query plan. SELECT, INSERT, UPDATE, DELETE, and MERGE do"
        ),
        PlanGap::Writes => tr!(
            "데이터를 바꿀 수 있는 문장이라 실제로 실행하지 않았습니다. 실행 계획 보기로 예상 계획을 \
             보세요",
            "Not run because this statement can change data. Use Show query plan to see the \
             estimated plan"
        ),
        PlanGap::CannotMeasure => tr!(
            "이 DB는 실제로 실행한 계획을 주지 않습니다. 실행 계획 보기로 예상 계획을 보세요",
            "This database does not measure query plans. Use Show query plan to see the estimated \
             plan"
        ),
    }
}

impl MainView {
    pub(super) fn show_plan(&mut self, _: &ShowPlan, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_plan(PlanMode::Estimate, window, cx);
    }

    pub(super) fn measure_plan(
        &mut self,
        _: &MeasurePlan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_plan(PlanMode::Measure, window, cx);
    }

    /// 고른 탭 에디터의 커서가 있는 문장이나 고른 문장의 계획을 묻는다. 나머지 확인은 Ctrl+Enter와 같다(`request_run`).
    fn ask_plan(&mut self, mode: PlanMode, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.workspace.read(cx).active_key();
        let editor = self.editor(cx);
        editor.update(cx, SqlEditor::close_completion);
        let (source, mut selection) = {
            let editor = editor.read(cx);
            (editor.text(cx).to_string(), editor.selection(cx))
        };
        // 연결이 없으면 먼저 연결하라고 결과 자리가 알린다.
        if let Some(dialect) = self.tab_session(tab, cx).map(Session::dialect) {
            let mut statements = statements_to_run(&source, selection.clone(), dialect);
            let gap = match statements.as_slice() {
                [] => Some(PlanGap::Empty),
                [statement] => plan_gap(&source[statement.clone()], dialect, mode),
                _ => Some(PlanGap::Several),
            };
            if let Some(gap) = gap {
                let text = plan_gap_text(gap).into();
                let skipped = note(NotificationType::Warning, "plan-skipped", text);
                window.push_notification(skipped.id::<PlanNote>(), cx);
                return;
            }
            if let Some(statement) = statements.pop() {
                selection = statement;
            }
        }
        self.request_run(tab, source, selection, RunOrigin::Plan(mode), window, cx);
    }
}
