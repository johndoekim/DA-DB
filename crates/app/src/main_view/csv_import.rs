//! CSV 가져오기(#169): 트리에서 고른 테이블에 넣을 파일을 고르게 하고, 창에서 정한 대로 그 연결의 세션에 넣게 한다.
//!
//! 넣는 동안 그 연결은 셀 편집을 저장할 때처럼 바쁘다. 다른 실행, 저장, 커밋·롤백을 받지 않는다. 세션은 넣은 행을 한
//! 트랜잭션으로 묶고, 실패하거나 취소하면 되돌린다.

use std::rc::Rc;

use dadb_core::{AccessMode, CommitMode, SqlDialect, Text, TransactionStatus};
use gpui_kit::component::notification::NotificationType;
use gpui_kit::{App, AppContext as _, Context, Entity, SharedString, Window};

use super::{MainView, now_ms};
use crate::catalog_model::CatalogModel;
use crate::connection_panel::{ConnectionStatus, CsvRequest};
use crate::csv_file::{self, FileHead};
use crate::csv_import::{
    CsvImportForm, ImportPlace, OnStart, ask_file, file_unreadable, open_csv_import,
};
use crate::live::{ImportCommand, LiveKey};
use crate::note::push_note;
use crate::session::{ImportError, ImportJob, Imported, RunId, Session, SessionEvent};

/// 가져오는 중이라 다른 일을 받지 않는다.
pub(super) const IMPORT_BUSY_TEXT: Text = Text::new(
    "이 연결에서 CSV를 가져오는 중입니다. 끝난 뒤 다시 하세요",
    "A CSV import is running on this connection. Try again after it finishes",
);
const CLOSED_BY_IMPORT_TEXT: Text = Text::new(
    "CSV를 가져오느라 열려 있던 결과를 닫았습니다. 받은 행은 남습니다",
    "The open result was closed because a CSV import started. Rows already fetched are kept",
);
const CONNECTION_CHANGED_TEXT: Text = Text::new(
    "창을 연 뒤에 연결이 끊겼거나 바뀌었습니다. 창을 닫고 다시 여세요",
    "The connection was closed or changed after this dialog opened. Close it and open it again",
);
const READ_ONLY_TEXT: Text = Text::new(
    "읽기 전용 연결이라 가져올 수 없습니다",
    "This connection is read-only, so nothing can be imported",
);
const OTHER_DATABASE_TEXT: Text = Text::new(
    "에디터가 USE로 트리와 다른 데이터베이스를 쓰고 있습니다. 원래 데이터베이스로 돌아온 뒤 시작하세요",
    "The editor is using a different database than the tree because of USE. Switch back before you \
     start",
);
const CONNECTION_BUSY_TEXT: Text = Text::new(
    "이 연결에서 실행 중인 작업이 끝난 뒤 시작하세요",
    "Start after the work running on this connection finishes",
);

impl MainView {
    /// 파일을 고르게 하고, 고르면 가져오기 창을 연다.
    pub(super) fn ask_csv(request: &CsvRequest, window: &mut Window, cx: &mut Context<Self>) {
        let (request, file) = (request.clone(), ask_file(cx));
        cx.spawn_in(window, async move |view, cx| {
            let Some(head) = file.await else {
                return;
            };
            view.update_in(cx, |view, window, cx| match head {
                Ok(head) => view.open_csv(&request, head, window, cx),
                Err(reason) => push_note(
                    NotificationType::Error,
                    "csv-unreadable",
                    reason.to_string(),
                    window,
                    cx,
                ),
            })
            .ok();
        })
        .detach();
    }

    fn open_csv(
        &mut self,
        request: &CsvRequest,
        head: FileHead,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((place, catalog)) = self.import_place(request, cx) else {
            // 파일을 고르는 사이 연결이 끊겼다.
            push_note(
                NotificationType::Error,
                "csv-not-connected",
                CONNECTION_CHANGED_TEXT.get().to_owned(),
                window,
                cx,
            );
            return;
        };
        let form = cx.new(|cx| CsvImportForm::new(place, head, catalog.as_ref(), window, cx));
        let view = cx.entity().downgrade();
        let on_start: OnStart = Rc::new(move |form, _, cx| {
            view.update(cx, |view, cx| view.start_import(form, cx)).ok();
        });
        open_csv_import(&form, on_start, window, cx);
    }

    /// 넣을 곳과 그 연결의 트리 모델. 연결되지 않았으면 `None`이다.
    fn import_place(
        &self,
        request: &CsvRequest,
        cx: &App,
    ) -> Option<(ImportPlace, Option<Entity<CatalogModel>>)> {
        let live = self.live(request.live)?;
        let session = live.session.as_ref()?;
        let place = ImportPlace {
            live: live.key,
            generation: live.generation,
            connection: live.shown_name(),
            tag: live.label.tag,
            schema: request.schema.clone(),
            relation: request.relation.clone(),
            dialect: session.dialect(),
            stays_open: session.commit_mode() == CommitMode::Manual
                || session.transaction() != TransactionStatus::Idle,
            closes_open: self
                .results_on(live.key, cx)
                .iter()
                .any(|results| results.read(cx).state(cx).can_cancel()),
        };
        Some((place, live.catalog.clone()))
    }

    /// 지금 넣을 수 있는지. 할 수 없으면 까닭이다.
    fn import_check(&self, place: &ImportPlace, cx: &App) -> Result<(), Text> {
        let live = self
            .live(place.live)
            .filter(|live| live.generation == place.generation)
            .ok_or(CONNECTION_CHANGED_TEXT)?;
        let session = live.session.as_ref().ok_or(CONNECTION_CHANGED_TEXT)?;
        if session.access() == AccessMode::ReadOnly {
            return Err(READ_ONLY_TEXT);
        }
        // 열은 트리의 DB에서 읽었다. 에디터의 DB가 바뀌었으면 이름이 같은 다른 테이블에 넣게 된다. `MySQL`은 스키마가 곧 DB라
        // 늘 고른 테이블에 넣는다.
        if session.dialect() != SqlDialect::MySql && session.database() != live.catalog_database {
            return Err(OTHER_DATABASE_TEXT);
        }
        let busy = live.saving.is_some()
            || live.importing.is_some()
            || live.transaction_command.is_some()
            || self
                .results_on(live.key, cx)
                .iter()
                .any(|results| results.read(cx).state(cx).is_busy());
        if busy {
            return Err(CONNECTION_BUSY_TEXT);
        }
        Ok(())
    }

    /// `가져오기`를 눌렀다. 시작하지 못하면 까닭을 창에 보인다.
    fn start_import(&mut self, form: &Entity<CsvImportForm>, cx: &mut Context<Self>) {
        if let Err(problem) = self.send_import(form, cx) {
            form.update(cx, |form, cx| form.set_problem(problem, cx));
        }
    }

    fn send_import(
        &mut self,
        form: &Entity<CsvImportForm>,
        cx: &mut Context<Self>,
    ) -> Result<(), SharedString> {
        let Some((source, plan)) = form.read(cx).request(cx) else {
            return Ok(());
        };
        let place = form.read(cx).place();
        self.import_check(place, cx)
            .map_err(|reason| SharedString::from(reason.get()))?;
        let key = place.live;
        let Some(handle) = self
            .live(key)
            .and_then(|live| live.session.as_ref())
            .map(Session::handle)
        else {
            return Err(CONNECTION_CHANGED_TEXT.get().into());
        };
        let batches = csv_file::start(source, plan.clone())
            .map_err(|error| SharedString::from(file_unreadable(&error)))?;
        self.close_results_for_import(key, cx);
        self.runs += 1;
        let run = RunId(self.runs);
        // 기록과 확인 창에는 값과 파일 이름을 남기지 않는다.
        let sql = format!("{}(…)", plan.insert_head());
        if let Some(info) = self.history_info(key, run) {
            let ended = self.history.start_import(key, info, &sql, now_ms());
            self.record_history(ended);
        }
        if let Some(live) = self.live_mut(key) {
            live.importing = Some(ImportCommand {
                run,
                form: form.clone(),
                sql,
            });
        }
        form.update(cx, |form, cx| form.begin(run, handle.clone(), cx));
        handle.import(run, ImportJob::new(&plan, batches));
        cx.notify();
        Ok(())
    }

    /// 더 받을 행이 남은 결과를 닫는다. 받은 행은 남는다.
    fn close_results_for_import(&self, key: LiveKey, cx: &mut Context<Self>) {
        for results in self.results_on(key, cx) {
            results.update(cx, |results, cx| {
                if results.state(cx).can_cancel() {
                    results.close_open(cx);
                    results.set_notice(CLOSED_BY_IMPORT_TEXT.get(), cx);
                }
            });
        }
    }

    /// 가져오기의 알림이면 받아 처리하고 `true`.
    pub(super) fn answer_import(
        &mut self,
        key: LiveKey,
        event: &SessionEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        match event {
            SessionEvent::Importing { run, rows, read } => {
                if let Some(importing) = self.importing_on(key)
                    && importing.run == *run
                {
                    let form = importing.form.clone();
                    form.update(cx, |form, cx| form.progress(*rows, *read, cx));
                }
            }
            SessionEvent::Imported { run, result } => self.import_ended(key, *run, result, cx),
            _ => return false,
        }
        true
    }

    fn import_ended(
        &mut self,
        key: LiveKey,
        run: RunId,
        result: &Result<Imported, Box<ImportError>>,
        cx: &mut Context<Self>,
    ) {
        let importing = self
            .live_mut(key)
            .and_then(|live| live.importing.take_if(|importing| importing.run == run));
        if let Some(importing) = importing {
            importing
                .form
                .update(cx, |form, cx| form.finish(result, cx));
        }
        self.sync_session(key, cx);
        if result
            .as_ref()
            .err()
            .is_some_and(|error| error.connection_lost())
        {
            self.lose_session(key, ConnectionStatus::Disconnected, cx);
        }
        cx.notify();
    }

    /// `key` 연결에서 답을 기다리는 가져오기.
    pub(super) fn importing_on(&self, key: LiveKey) -> Option<&ImportCommand> {
        self.live(key)?.importing.as_ref()
    }
}
