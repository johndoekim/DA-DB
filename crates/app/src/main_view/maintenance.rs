//! 화면에서 유지보수(#177): 트리 메뉴의 요청으로 확인 창을 열고, 확인하면 새 탭에서 실행한다.

use dadb_core::{AccessMode, SqlDialect, Text, TransactionStatus, statements_to_run};
use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, AppContext as _, Context, Entity, Window};

use super::MainView;
use super::transfer::{OTHER_DATABASE_TEXT, in_other_database};
use crate::live::{LiveKey, RunOrigin};
use crate::maintenance_dialog::{
    MaintenanceForm, MaintenancePlace, MaintenanceRequest, open_maintenance,
};
use crate::result_panel::FetchMode;
use crate::run_text::RunText;

/// 어떤 DB는 유지보수 문장이 열린 트랜잭션을 커밋해 버리고(`MySQL`), 어떤 DB는 문장이 실패하며 트랜잭션을 못 쓰게
/// 한다(`PostgreSQL`의 `VACUUM`).
const OPEN_TRANSACTION_TEXT: Text = Text::new(
    "커밋하지 않은 트랜잭션이 있습니다. 커밋하거나 롤백한 뒤 다시 하세요",
    "There is an uncommitted transaction. Commit or roll back, then try again",
);
const READ_ONLY_TEXT: Text = Text::new(
    "읽기 전용 연결이라 실행할 수 없습니다",
    "This connection is read-only, so this cannot run",
);

impl MainView {
    /// 유지보수 작업의 확인 창을 연다. 연결되지 않았으면 아무 일도 하지 않는다.
    pub(super) fn ask_maintenance(
        &mut self,
        request: &MaintenanceRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(live) = self.live(request.live) else {
            return;
        };
        let Some(session) = live.session.as_ref() else {
            return;
        };
        let place = MaintenancePlace {
            generation: live.generation,
            connection: live.shown_name(),
            tag: live.label.tag,
            dialect: session.dialect(),
            commit: session.commit_mode(),
        };
        let form = cx.new(|_| MaintenanceForm::new(place, request.clone()));
        let view = cx.entity().downgrade();
        open_maintenance(
            &form,
            move |form, window, cx| {
                view.update(cx, |view, cx| view.run_maintenance(form, window, cx))
                    .ok();
            },
            window,
            cx,
        );
    }

    /// 지금 이 연결에서 유지보수를 시작할 수 있는지. 할 수 있으면 그 연결의 방언, 아니면 이유다.
    fn maintenance_check(&self, place: (LiveKey, u64), cx: &App) -> Result<SqlDialect, Text> {
        let (live, session) = self.transfer_session(place, cx)?;
        if session.access() == AccessMode::ReadOnly {
            return Err(READ_ONLY_TEXT);
        }
        if in_other_database(live, session) {
            return Err(OTHER_DATABASE_TEXT);
        }
        if session.transaction() != TransactionStatus::Idle {
            return Err(OPEN_TRANSACTION_TEXT);
        }
        Ok(session.dialect())
    }

    /// 확인한 문장을 새 탭에서 실행한다. 창에서 이미 확인했으므로 위험한 SQL인지 다시 묻지 않는다.
    fn run_maintenance(
        &mut self,
        form: &Entity<MaintenanceForm>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (key, generation, sql) = {
            let form = form.read(cx);
            let Some(sql) = form.sql() else {
                return;
            };
            (form.live(), form.place().generation, sql)
        };
        let dialect = match self.maintenance_check((key, generation), cx) {
            Ok(dialect) => dialect,
            Err(problem) => {
                form.update(cx, |form, cx| form.set_problem(problem.get(), cx));
                return;
            }
        };
        window.close_dialog(cx);
        self.hide_tool(window, cx);
        let Some(tab) = self.open_ddl_tab(&sql, key, window, cx) else {
            return;
        };
        let ranges = statements_to_run(&sql, 0..sql.len(), dialect);
        let text = RunText::new(sql, ranges);
        self.run_as(tab, text, FetchMode::OnScroll, RunOrigin::Editor, cx);
    }
}
