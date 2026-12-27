//! 다른 연결로 복사(#170): 트리의 테이블이나 결과를 낸 문장을 한 연결에서 읽어 다른 연결의 테이블에 넣는다.
//!
//! 두 연결의 에디터 세션이 함께 일한다. 보내는 세션은 행을 읽어 `INSERT` 묶음으로 바꿔 넘기고, 받는 세션은 CSV 가져오기와
//! 같은 길로 한 트랜잭션에 넣는다. 결과는 받는 세션이 알린다.

use std::rc::Rc;

use dadb_core::{AccessMode, CommitMode, Text, TransactionStatus};
use gpui_kit::component::notification::NotificationType;
use gpui_kit::{App, AppContext as _, Context, Entity, SharedString, Window};

use super::MainView;
use super::transfer::{OTHER_DATABASE_TEXT, in_other_database};
use crate::catalog_model::CatalogModel;
use crate::connection_panel::TableRequest;
use crate::copy_dialog::{CopyForm, CopyPlace, CopySource, CopyWhat};
use crate::import_feed::feed_channel;
use crate::live::{LiveConnection, LiveKey, TransferCommand, TransferRole};
use crate::note::push_note;
use crate::result_panel::CopyResultRequested;
use crate::session::{ImportJob, ReadOutJob, RunId, SessionHandle};
use crate::sql_tab::TabKey;
use crate::transfer::{OnStart, TransferForm as _, open_transfer};

/// 복사하는 중이라 다른 일을 받지 않는다.
const BUSY_TEXT: Text = Text::new(
    "이 연결에서 다른 연결로 복사하거나 복사받는 중입니다. 끝난 뒤 다시 하세요",
    "A copy between connections is running on this connection. Try again after it finishes",
);
const CLOSED_BY_COPY_TEXT: Text = Text::new(
    "다른 연결과 복사하느라 열려 있던 결과를 닫았습니다. 받은 행은 남습니다",
    "The open result was closed because a copy between connections started. Rows already fetched \
     are kept",
);
const OPEN_TRANSACTION_TEXT: Text = Text::new(
    "커밋하지 않은 트랜잭션이 있습니다. 커밋하거나 롤백한 뒤 시작하세요",
    "It has an open transaction. Commit or roll back before you start",
);
const NOT_CONNECTED_TEXT: Text = Text::new(
    "연결되어 있지 않아 복사할 수 없습니다. 먼저 연결하세요",
    "The result cannot be copied because there is no connection. Connect first",
);

impl MainView {
    /// 트리에서 고른 테이블이나 뷰를 복사할 창을 연다.
    pub(super) fn copy_table(
        &self,
        request: &TableRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let what = CopyWhat::Table {
            schema: request.schema.clone(),
            relation: request.relation.clone(),
        };
        if !self.open_copy(request.live, what, window, cx) {
            push_note(
                NotificationType::Error,
                "copy-not-connected",
                NOT_CONNECTED_TEXT.get().to_owned(),
                window,
                cx,
            );
        }
    }

    /// `tab`의 결과를 낸 문장을 다시 실행해 복사할 창을 연다.
    pub(super) fn copy_result(
        &self,
        tab: TabKey,
        request: &CopyResultRequested,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = self.workspace.read(cx).connection_of(tab).filter(|key| {
            // 결과를 받은 뒤 탭의 연결을 다른 DB로 바꿨으면 그 문장이 아니다.
            self.live(*key)
                .and_then(|live| live.session.as_ref())
                .is_some_and(|session| session.dialect() == request.dialect)
        });
        let opened = key.is_some_and(|key| {
            self.open_copy(key, CopyWhat::Query(request.query.clone()), window, cx)
        });
        if !opened && let Some(results) = self.results_of(tab, cx) {
            results.update(cx, |results, cx| {
                results.set_problem(NOT_CONNECTED_TEXT.get(), cx);
            });
        }
    }

    /// 창을 연다. 보내는 연결이 연결되어 있지 않으면 열지 않고 `false`.
    fn open_copy(
        &self,
        key: LiveKey,
        what: CopyWhat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((source, catalog)) = self.copy_source(key, what, cx) else {
            return false;
        };
        let (places, read_only) = self.copy_places(key, cx);
        let form =
            cx.new(|cx| CopyForm::new(source, catalog.as_ref(), places, read_only, window, cx));
        let view = cx.entity().downgrade();
        let on_start: OnStart<CopyForm> = Rc::new(move |form, _, cx| {
            view.update(cx, |view, cx| view.start_copy(form, cx)).ok();
        });
        open_transfer(&form, on_start, None, window, cx);
        true
    }

    fn copy_source(
        &self,
        key: LiveKey,
        what: CopyWhat,
        cx: &App,
    ) -> Option<(CopySource, Option<Entity<CatalogModel>>)> {
        let live = self.live(key)?;
        let source = CopySource {
            live: key,
            generation: live.generation,
            connection: live.shown_name(),
            dialect: live.session.as_ref()?.dialect(),
            closes_open: self.has_open_results(key, cx),
            what,
        };
        Some((source, live.catalog.clone()))
    }

    /// `source`가 아닌, 연결되어 있는 연결들과 그 가운데 읽기 전용이라 받을 수 없는 연결의 이름.
    fn copy_places(&self, source: LiveKey, cx: &App) -> (Vec<CopyPlace>, Vec<String>) {
        let (mut places, mut read_only) = (Vec::new(), Vec::new());
        for live in self.lives.iter().filter(|live| live.key != source) {
            let Some(session) = live.session.as_ref() else {
                continue;
            };
            if session.access() == AccessMode::ReadOnly {
                read_only.push(live.shown_name());
                continue;
            }
            places.push(CopyPlace {
                live: live.key,
                generation: live.generation,
                connection: live.shown_name(),
                tag: live.label.tag,
                dialect: session.dialect(),
                stays_open: session.commit_mode() == CommitMode::Manual
                    || session.transaction() != TransactionStatus::Idle,
                closes_open: self.has_open_results(live.key, cx),
                catalog: live.catalog.clone(),
            });
        }
        (places, read_only)
    }

    /// `복사`를 눌렀다. 시작하지 못하면 까닭을 창에 보인다.
    fn start_copy(&mut self, form: &Entity<CopyForm>, cx: &mut Context<Self>) {
        if let Err(problem) = self.send_copy(form, cx) {
            form.update(cx, |form, cx| form.set_problem(problem, cx));
        }
    }

    fn send_copy(
        &mut self,
        form: &Entity<CopyForm>,
        cx: &mut Context<Self>,
    ) -> Result<(), SharedString> {
        let state = form.read(cx);
        let (Some(request), Some(place)) = (state.request(), state.place()) else {
            return Ok(());
        };
        let source = state.source();
        let (from, into) = (source.live, place.live);
        // 두 연결 가운데 어느 쪽의 까닭인지 알린다.
        let about = |connection: &str, reason: Text| {
            SharedString::from(format!("{connection}: {}", reason.get()))
        };
        let sender = self
            .source_check(source, cx)
            .map_err(|reason| about(&source.connection, reason))?;
        let receiver = self
            .target_check((into, place.generation), cx)
            .map_err(|reason| about(&place.connection, reason))?
            .handle();
        for key in [from, into] {
            self.close_results_for_transfer(key, CLOSED_BY_COPY_TEXT, cx);
        }
        self.runs += 1;
        let run = RunId(self.runs);
        // 기록과 확인 창에는 값을 남기지 않는다.
        let insert = format!("{}(…)", request.plan.insert_head());
        let command = |role, sql| TransferCommand {
            run,
            role,
            sql,
            busy: BUSY_TEXT,
        };
        let shown = TransferRole::Into(Rc::new(form.clone()));
        self.begin_transfer(into, command(shown, insert.clone()), &insert);
        let reading = command(TransferRole::From, request.select.clone());
        self.begin_transfer(from, reading, &request.recorded);
        form.update(cx, |form, cx| {
            form.begin(run, vec![receiver.clone(), sender.clone()], cx);
        });
        let (feed, batches) = feed_channel();
        receiver.import(run, ImportJob::new(&request.plan, batches));
        sender.read_out(
            run,
            ReadOutJob {
                sql: request.select,
                columns: request.columns,
                plan: request.plan,
                feed,
            },
        );
        cx.notify();
        Ok(())
    }

    /// 지금 이 연결에서 읽을 수 있는지. 할 수 없으면 까닭이다.
    fn source_check(&self, source: &CopySource, cx: &App) -> Result<SessionHandle, Text> {
        let (live, session): (&LiveConnection, _) =
            self.transfer_session((source.live, source.generation), cx)?;
        if matches!(source.what, CopyWhat::Table { .. }) && in_other_database(live, session) {
            return Err(OTHER_DATABASE_TEXT);
        }
        match session.transaction() {
            TransactionStatus::Idle => Ok(session.handle()),
            // 취소하거나 실패하면 서버가 트랜잭션을 실패 상태로 두어 커밋하지 않은 변경을 잃을 수 있다.
            _ => Err(OPEN_TRANSACTION_TEXT),
        }
    }
}
