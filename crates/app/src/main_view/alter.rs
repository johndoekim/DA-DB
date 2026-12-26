//! 화면에서 구조 바꾸기(#172): 트리 메뉴의 요청으로 창을 열고, 확인하면 그 연결의 세션에 시키고, 끝나면 트리를 새로 읽는다.

use std::rc::Rc;

use dadb_core::{AccessMode, CommitMode, DesignFeature, Text, TransactionStatus, supports};
use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, AppContext as _, Context, Entity, Window};

use super::MainView;
use super::transfer::{OTHER_DATABASE_TEXT, in_other_database};
use crate::alter_dialog::{
    AlterActions, AlterForm, AlterPlace, OPEN_TRANSACTION_TEXT, OnForm, script,
};
use crate::live::{LiveKey, TransferCommand, TransferRole, TreeState};
use crate::object_dialog::{ObjectForm, ObjectRequest, open_object};
use crate::session::{AlterError, RunId, SaveOutcome, Session};
use crate::table_dialog::{DesignRequest, TableForm, open_table};

const READ_ONLY_TEXT: Text = Text::new(
    "읽기 전용 연결이라 구조를 바꿀 수 없습니다",
    "This connection is read-only, so the structure cannot be changed",
);
/// 바꾸는 중이라 다른 일을 받지 않는다.
const BUSY_TEXT: Text = Text::new(
    "이 연결에서 구조를 바꾸는 중입니다. 끝난 뒤 다시 하세요",
    "The structure is being changed on this connection. Try again after it finishes",
);
const CLOSED_BY_ALTER_TEXT: Text = Text::new(
    "구조를 바꾸느라 열려 있던 결과를 닫았습니다. 받은 행은 남습니다",
    "The open result was closed because a structure change started. Rows already fetched are kept",
);

impl MainView {
    /// 객체의 이름을 바꾸거나 지우는 창을 연다.
    pub(super) fn ask_object(
        &mut self,
        request: &ObjectRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.alter_place(request.live, cx) else {
            return;
        };
        let form = cx.new(|cx| ObjectForm::new(place, request.clone(), window, cx));
        open_object(&form, Self::alter_actions(cx), window, cx);
    }

    /// 테이블을 만들거나 구조를 바꾸는 창을 연다. 구조는 트리 연결로 읽는다.
    pub(super) fn ask_table(
        &mut self,
        request: &DesignRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.alter_place(request.live, cx) else {
            return;
        };
        let catalog = self
            .live(request.live)
            .and_then(|live| live.catalog.clone());
        let form = cx.new(|cx| TableForm::new(place, request.clone(), catalog, window, cx));
        open_table(&form, Self::alter_actions(cx), window, cx);
    }

    /// 구조를 바꿀 연결. 연결되지 않았으면 `None`이다.
    pub(super) fn alter_place(&self, key: LiveKey, cx: &App) -> Option<AlterPlace> {
        let live = self.live(key)?;
        let session = live.session.as_ref()?;
        Some(AlterPlace {
            live: live.key,
            generation: live.generation,
            connection: live.shown_name(),
            tag: live.label.tag,
            dialect: session.dialect(),
            stays_open: session.commit_mode() == CommitMode::Manual
                || session.transaction() != TransactionStatus::Idle,
            closes_open: self.has_open_results(live.key, cx),
        })
    }

    /// 창의 단추가 화면에 시키는 일.
    pub(super) fn alter_actions<F: AlterForm>(cx: &mut Context<Self>) -> AlterActions<F> {
        let view = cx.entity().downgrade();
        let start: OnForm<F> = {
            let view = view.clone();
            Rc::new(move |form, _, cx| {
                view.update(cx, |view, cx| {
                    if let Err(problem) = view.send_alter(form, cx) {
                        form.update(cx, |form, cx| form.set_problem(problem.get(), cx));
                    }
                })
                .ok();
            })
        };
        let open_sql: OnForm<F> = Rc::new(move |form, window, cx| {
            let (key, job) = {
                let form = form.read(cx);
                (form.place().live, form.job())
            };
            let Some(job) = job else {
                return;
            };
            window.close_dialog(cx);
            view.update(cx, |view, cx| {
                view.open_ddl_tab(&script(&job.statements), key, window, cx);
            })
            .ok();
        });
        AlterActions { start, open_sql }
    }

    /// 지금 이 연결의 구조를 바꿀 수 있는지. 할 수 없으면 까닭이다.
    fn alter_check(&self, place: (LiveKey, u64), cx: &App) -> Result<&Session, Text> {
        let (live, session) = self.transfer_session(place, cx)?;
        if session.access() == AccessMode::ReadOnly {
            return Err(READ_ONLY_TEXT);
        }
        if in_other_database(live, session) {
            return Err(OTHER_DATABASE_TEXT);
        }
        if !supports(session.dialect(), DesignFeature::Transaction)
            && session.transaction() != TransactionStatus::Idle
        {
            return Err(OPEN_TRANSACTION_TEXT);
        }
        Ok(session)
    }

    /// 창에서 정한 문장을 세션에 시킨다.
    fn send_alter<F: AlterForm>(
        &mut self,
        form: &Entity<F>,
        cx: &mut Context<Self>,
    ) -> Result<(), Text> {
        let (key, generation, job) = {
            let form = form.read(cx);
            let Some(job) = form.job() else {
                return Ok(());
            };
            (form.place().live, form.place().generation, job)
        };
        let handle = self.alter_check((key, generation), cx)?.handle();
        self.close_results_for_transfer(key, CLOSED_BY_ALTER_TEXT, cx);
        self.runs += 1;
        let run = RunId(self.runs);
        let sql = script(&job.statements);
        let command = TransferCommand {
            run,
            role: TransferRole::Alter(Rc::new(form.clone())),
            sql: sql.clone(),
            busy: BUSY_TEXT,
        };
        self.begin_transfer(key, command, &sql);
        form.update(cx, |form, cx| form.begin(run, handle.clone(), cx));
        handle.alter(run, job);
        cx.notify();
        Ok(())
    }

    /// 구조 바꾸기가 끝났다. 창에 알리고, 바뀌었으면 트리를 새로 읽는다. 트리는 다른 연결로 읽으므로 트랜잭션에 남은 변경은
    /// 그 트랜잭션이 끝난 뒤에 읽는다.
    pub(super) fn alter_ended(
        &mut self,
        key: LiveKey,
        run: RunId,
        result: &Result<SaveOutcome, Box<AlterError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(TransferRole::Alter(shown)) =
            self.take_transfer(key, run).map(|transfer| transfer.role)
        {
            shown.finish(result, window, cx);
        }
        let changed = match result {
            Ok(_) => true,
            Err(error) => error.changed_something(),
        };
        if let Some(live) = self.live_mut(key)
            && changed
        {
            live.tree = TreeState::Behind;
        }
        let lost = result.as_ref().is_err_and(|error| error.connection_lost());
        self.transfer_ended(key, lost, cx);
    }

    /// 트리가 뒤처졌고 바꾼 트랜잭션이 끝났으면 트리를 새로 읽는다.
    pub(super) fn catch_up_tree(&mut self, key: LiveKey, cx: &mut Context<Self>) {
        let Some(live) = self.live_mut(key) else {
            return;
        };
        let settled = live
            .session
            .as_ref()
            .is_some_and(|session| session.transaction() == TransactionStatus::Idle);
        if live.tree == TreeState::Behind && settled {
            live.tree = TreeState::Current;
            self.panel
                .update(cx, |panel, cx| panel.refresh_all(key, cx));
        }
    }
}
