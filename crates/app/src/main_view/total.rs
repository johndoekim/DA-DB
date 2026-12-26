//! 전체 행 수(#160)를 어디서 셀지 정한다. 결과 패널이 트리 연결에 직접 묻는다.

use dadb_core::{CountScope, TransactionStatus};
use gpui_kit::Context;

use super::MainView;
use crate::live::{LiveConnection, SessionSettings};
use crate::result_panel::{
    COUNT_NO_CATALOG_TEXT, COUNT_NOT_CONNECTED_TEXT, COUNT_SESSION_CHANGED_TEXT, TotalAccess,
};
use crate::sql_tab::TabKey;

impl MainView {
    /// 결과 패널이 전체 행 수를 세어 달라고 했다.
    pub(super) fn count_total(&mut self, tab: TabKey, cx: &mut Context<Self>) {
        let Some(results) = self.results_of(tab, cx) else {
            return;
        };
        let live = self
            .workspace
            .read(cx)
            .connection_of(tab)
            .and_then(|key| self.live(key));
        let access = match live {
            // 트리 연결에는 이 세션에서 바꾼 설정과 임시 테이블이 없다. 다른 테이블이나 다른 행을 세느니 세지 않는다.
            Some(LiveConnection {
                settings: SessionSettings::Changed,
                session: Some(_),
                ..
            }) => TotalAccess::Refused(COUNT_SESSION_CHANGED_TEXT.get()),
            Some(LiveConnection {
                key,
                session: Some(session),
                catalog: Some(model),
                ..
            }) => TotalAccess::Catalog {
                model: model.clone(),
                scope: CountScope::of(
                    session.dialect(),
                    self.shown_transaction(*key, cx)
                        .unwrap_or(TransactionStatus::Idle),
                ),
            },
            Some(LiveConnection {
                session: Some(_), ..
            }) => TotalAccess::Refused(COUNT_NO_CATALOG_TEXT.get()),
            Some(_) | None => TotalAccess::Refused(COUNT_NOT_CONNECTED_TEXT.get()),
        };
        results.update(cx, |results, cx| results.total_access(access, cx));
    }
}
