//! 외래 키로 연결된 행 열기(#158). 결과 패널이 넘긴 행으로 트리 연결에 외래 키를 묻고, 답이 오면 목록 창을 띄운다. 고른 행은
//! 새 탭에서 연다(#154의 `open_data`).

use std::rc::Rc;

use dadb_core::SqlDialect;
#[cfg(test)]
use gpui_kit::WeakEntity;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{AppContext as _, Context, SharedString, Window};

use super::MainView;
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::inquiry::{Answer, Inquiry, InquiryError};
use crate::linked_rows::{OpenLinked, linked_rows, open_linked_rows};
use crate::live::LiveKey;
use crate::local_zone::pc_time_zone;
use crate::pick_list::{OnPick, PickList};
use crate::query_state::{
    LINKED_NO_CATALOG_TEXT, LINKED_NOT_CONNECTED_TEXT, NO_FOREIGN_KEY_TEXT, NOT_LINKED_COLUMN_TEXT,
    linked_failed_text,
};
use crate::result_panel::{LinkedRowsRequested, ResultPanel};
use crate::sql_tab::TabKey;

/// 연결된 행 열기의 상태.
#[derive(Default)]
pub(super) struct Linked {
    /// 답을 기다리는 외래 키 조회. 하나만 든다. 새로 찾으면 앞의 것을 거둔다.
    pub(super) lookup: Option<LinkedLookup>,
    /// 마지막으로 연 목록. 화면 테스트가 줄을 읽는다.
    #[cfg(test)]
    pub(super) view: Option<WeakEntity<PickList<OpenLinked>>>,
}

/// 외래 키 조회 하나.
pub(super) struct LinkedLookup {
    inquiry: Inquiry,
    tab: TabKey,
    live: LiveKey,
    dialect: SqlDialect,
    request: LinkedRowsRequested,
}

impl MainView {
    /// 결과 패널이 연결된 행을 찾아 달라고 했다.
    pub(super) fn find_linked(
        &mut self,
        tab: TabKey,
        request: LinkedRowsRequested,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(lookup) = self.linked.lookup.take() {
            lookup.inquiry.withdraw(cx);
        }
        let live = self
            .workspace
            .read(cx)
            .connection_of(tab)
            .and_then(|key| self.live(key))
            .filter(|live| live.is_open());
        let Some(live) = live else {
            self.linked_problem(tab, LINKED_NOT_CONNECTED_TEXT.get(), cx);
            return;
        };
        let (key, model) = (live.key, live.catalog.clone());
        let Some(model) = model else {
            self.linked_problem(tab, LINKED_NO_CATALOG_TEXT.get(), cx);
            return;
        };
        let dialect = model.read(cx).dialect();
        let load = LoadTarget::Links {
            columns: request.columns.clone(),
            col: request.col,
            dialect,
        };
        match Inquiry::send(&model, load, window, cx, Self::linked_arrived) {
            Ok(inquiry) => {
                self.linked.lookup = Some(LinkedLookup {
                    inquiry,
                    tab,
                    live: key,
                    dialect,
                    request,
                });
            }
            Err(error) => self.linked_problem(tab, failure(&error), cx),
        }
    }

    fn linked_problem(&self, tab: TabKey, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        if let Some(results) = self.results_of(tab, cx) {
            results.update(cx, |results, cx| results.set_problem(text, cx));
        }
    }

    /// 외래 키가 왔다. 그새 다른 탭으로 갔거나 다른 창이 떠 있으면 목록 창을 띄우지 않는다. 하던 일을 가로막지 않는다.
    fn linked_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lookup) = self
            .linked
            .lookup
            .take_if(|lookup| lookup.inquiry.id() == id)
        else {
            return;
        };
        let tab = lookup.tab;
        let links = match answer {
            Ok(Loaded::Links(links)) => links,
            Ok(_) => return,
            Err(error) => return self.linked_problem(tab, failure(&error), cx),
        };
        let Some(found) = links else {
            self.linked_problem(tab, NOT_LINKED_COLUMN_TEXT.get(), cx);
            return;
        };
        if found.links.is_empty() {
            let text = NO_FOREIGN_KEY_TEXT.get();
            if let Some(results) = self.results_of(tab, cx) {
                results.update(cx, |results, cx| results.set_notice(text, cx));
            }
            return;
        }
        if let Some(results) = self.results_of(tab, cx) {
            results.update(cx, ResultPanel::linked_found);
        }
        if self.workspace.read(cx).active_key() != tab || window.has_active_dialog(cx) {
            return;
        }
        let rows = linked_rows(
            &found.table,
            &found.links,
            &lookup.request.values,
            lookup.request.col,
            lookup.dialect,
            &pc_time_zone(),
        );
        let (main, live) = (cx.entity().downgrade(), lookup.live);
        let on_open: OnPick<OpenLinked> = Rc::new(move |open: &OpenLinked, window, cx| {
            main.update(cx, |main, cx| {
                main.open_data(live, &open.name, &open.sql, Some(tab), window, cx);
            })
            .ok();
        });
        let view = cx.new(|cx| PickList::new(rows, on_open, cx));
        #[cfg(test)]
        {
            self.linked.view = Some(view.downgrade());
        }
        open_linked_rows(window, cx, &found.table.relation.relation, &view);
    }
}

/// 외래 키를 읽지 못한 까닭.
fn failure(error: &InquiryError) -> String {
    error.text(linked_failed_text, LINKED_NO_CATALOG_TEXT)
}
