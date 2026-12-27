//! CSV 가져오기(#169): 트리에서 고른 테이블에 넣을 파일을 고르게 하고, 창에서 정한 대로 그 연결의 세션에 넣게 한다.

use std::rc::Rc;

use dadb_config::{ImportTask, TaskJob};
use dadb_core::{CommitMode, Text, TransactionStatus};
use gpui_kit::component::notification::NotificationType;
use gpui_kit::{App, AppContext as _, Context, Entity, SharedString, Window};

use super::MainView;
use super::transfer::CONNECTION_CHANGED_TEXT;
use crate::catalog_model::CatalogModel;
use crate::connection_panel::TableRequest;
use crate::csv_file::{self, FileHead};
use crate::csv_import::{
    CsvImportForm, ImportPlace, ask_file, file_unreadable, load_file, open_csv_import,
};
use crate::live::{LiveKey, TransferCommand, TransferRole};
use crate::note::push_note;
use crate::session::{ImportJob, RunId};
use crate::transfer::{OnStart, TransferForm as _};

/// 가져오는 중이라 다른 일을 받지 않는다.
const BUSY_TEXT: Text = Text::new(
    "이 연결에서 CSV를 가져오는 중입니다. 끝난 뒤 다시 하세요",
    "A CSV import is running on this connection. Try again after it finishes",
);
const CLOSED_BY_IMPORT_TEXT: Text = Text::new(
    "CSV를 가져오느라 열려 있던 결과를 닫았습니다. 받은 행은 남습니다",
    "The open result was closed because a CSV import started. Rows already fetched are kept",
);

impl MainView {
    /// 파일을 고르게 하고, 고르면 가져오기 창을 연다.
    pub(super) fn ask_csv(request: &TableRequest, window: &mut Window, cx: &mut Context<Self>) {
        let (request, file) = (request.clone(), ask_file(cx));
        cx.spawn_in(window, async move |view, cx| {
            let Some(head) = file.await else {
                return;
            };
            view.update_in(cx, |view, window, cx| match head {
                Ok(head) => view.open_csv(&request, head, None, window, cx),
                Err(reason) => unreadable(reason.to_string(), window, cx),
            })
            .ok();
        })
        .detach();
    }

    /// 저장한 가져오기(#179)를 채운 창을 연다. 파일은 저장할 때의 경로에서 읽는다.
    pub(super) fn open_saved_import(
        &mut self,
        key: LiveKey,
        task: ImportTask,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = TableRequest {
            live: key,
            schema: task.schema.as_str().into(),
            relation: task.relation.as_str().into(),
        };
        let place = self.live(key).map(|live| (key, live.generation));
        if let Some(Err(reason)) = place.map(|place| self.target_check(place, cx).map(|_| ())) {
            return unreadable(reason.get().to_owned(), window, cx);
        }
        let head = load_file(task.file.clone(), cx);
        cx.spawn_in(window, async move |view, cx| {
            let head = head.await;
            view.update_in(cx, |view, window, cx| match head {
                Ok(head) => view.open_csv(&request, head, Some(task), window, cx),
                Err(reason) => {
                    let path = task.file.display();
                    unreadable(format!("{reason}\n{path}"), window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn open_csv(
        &mut self,
        request: &TableRequest,
        head: FileHead,
        saved: Option<ImportTask>,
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
        let form =
            cx.new(|cx| CsvImportForm::new(place, head, saved, catalog.as_ref(), window, cx));
        let view = cx.entity().downgrade();
        let saving = view.clone();
        let on_save_task: OnStart<CsvImportForm> = Rc::new(move |form, window, cx| {
            let Some(task) = form.read(cx).saved_task(cx) else {
                return;
            };
            let key = form.read(cx).place().live;
            let name = task.relation.clone();
            let job = TaskJob::ImportCsv(task);
            saving
                .update(cx, |view, cx| {
                    view.ask_task_name(Some(key), &name, job, window, cx);
                })
                .ok();
        });
        let on_start: OnStart<CsvImportForm> = Rc::new(move |form, _, cx| {
            view.update(cx, |view, cx| view.start_import(form, cx)).ok();
        });
        open_csv_import(&form, on_start, on_save_task, window, cx);
    }

    /// 넣을 곳과 그 연결의 트리 모델. 연결되지 않았으면 `None`이다.
    fn import_place(
        &self,
        request: &TableRequest,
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
            closes_open: self.has_open_results(live.key, cx),
        };
        Some((place, live.catalog.clone()))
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
        let (key, generation) = (place.live, place.generation);
        let handle = self
            .target_check((key, generation), cx)
            .map_err(|reason| SharedString::from(reason.get()))?
            .handle();
        let batches = csv_file::start(source, plan.clone())
            .map_err(|error| SharedString::from(file_unreadable(&error)))?;
        self.close_results_for_transfer(key, CLOSED_BY_IMPORT_TEXT, cx);
        self.runs += 1;
        let run = RunId(self.runs);
        // 기록과 확인 창에는 값과 파일 이름을 남기지 않는다.
        let sql = format!("{}(…)", plan.insert_head());
        let command = TransferCommand {
            run,
            role: TransferRole::Into(Rc::new(form.clone())),
            sql: sql.clone(),
            busy: BUSY_TEXT,
        };
        self.begin_transfer(key, command, &sql);
        form.update(cx, |form, cx| form.begin(run, vec![handle.clone()], cx));
        handle.import(run, ImportJob::new(&plan, batches));
        cx.notify();
        Ok(())
    }
}

fn unreadable(reason: String, window: &mut Window, cx: &mut App) {
    push_note(
        NotificationType::Error,
        "csv-unreadable",
        reason,
        window,
        cx,
    );
}
