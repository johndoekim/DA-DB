//! 행을 옮기는 연결(CSV 가져오기 #169, DB 간 복사 #170)의 시작 검사와 답.
//!
//! 옮기는 동안 그 연결은 셀 편집을 저장할 때처럼 바쁘다. 다른 실행, 저장, 커밋·롤백을 받지 않는다. 넣는 세션은 행을 한
//! 트랜잭션으로 묶고, 실패하거나 취소하면 되돌린다.

use dadb_core::{AccessMode, SqlDialect, Text};
use gpui_kit::{App, Context};

use super::{MainView, now_ms};
use crate::connection_panel::ConnectionStatus;
use crate::live::{LiveConnection, LiveKey, TransferCommand, TransferRole};
use crate::session::{ImportError, Imported, ReadOutError, RunId, Session, SessionEvent};

pub(super) const CONNECTION_CHANGED_TEXT: Text = Text::new(
    "창을 연 뒤에 연결이 끊겼거나 바뀌었습니다. 창을 닫고 다시 여세요",
    "The connection was closed or changed after this dialog opened. Close it and open it again",
);
const READ_ONLY_TEXT: Text = Text::new(
    "읽기 전용 연결이라 행을 넣을 수 없습니다",
    "This connection is read-only, so no rows can be added",
);
pub(super) const OTHER_DATABASE_TEXT: Text = Text::new(
    "에디터가 USE로 트리와 다른 데이터베이스를 쓰고 있습니다. 원래 데이터베이스로 돌아온 뒤 시작하세요",
    "The editor is using a different database than the tree because of USE. Switch back before you \
     start",
);
const CONNECTION_BUSY_TEXT: Text = Text::new(
    "이 연결에서 실행 중인 작업이 끝난 뒤 시작하세요",
    "Start after the work running on this connection finishes",
);

/// 에디터가 트리와 다른 DB를 쓰는지. 테이블은 트리의 DB에서 골랐으므로 그대로 시작하면 이름이 같은 다른 테이블을 쓰게 된다.
/// `MySQL`은 스키마가 곧 DB라 늘 고른 테이블을 쓴다.
pub(super) fn in_other_database(live: &LiveConnection, session: &Session) -> bool {
    session.dialect() != SqlDialect::MySql && session.database() != live.catalog_database
}

impl MainView {
    /// 창을 열 때의 연결이 그대로이고 지금 일을 시킬 수 있으면 그 연결과 세션, 아니면 까닭이다.
    pub(super) fn transfer_session(
        &self,
        (key, generation): (LiveKey, u64),
        cx: &App,
    ) -> Result<(&LiveConnection, &Session), Text> {
        let live = self
            .live(key)
            .filter(|live| live.generation == generation)
            .ok_or(CONNECTION_CHANGED_TEXT)?;
        let session = live.session.as_ref().ok_or(CONNECTION_CHANGED_TEXT)?;
        let busy = live.saving.is_some()
            || live.transfer.is_some()
            || live.transaction_command.is_some()
            || self
                .results_on(key, cx)
                .iter()
                .any(|results| results.read(cx).state(cx).is_busy());
        if busy {
            return Err(CONNECTION_BUSY_TEXT);
        }
        Ok((live, session))
    }

    /// 지금 이 연결의 테이블에 넣을 수 있는지. 할 수 없으면 까닭이다.
    pub(super) fn target_check(&self, place: (LiveKey, u64), cx: &App) -> Result<&Session, Text> {
        let (live, session) = self.transfer_session(place, cx)?;
        if session.access() == AccessMode::ReadOnly {
            return Err(READ_ONLY_TEXT);
        }
        if in_other_database(live, session) {
            return Err(OTHER_DATABASE_TEXT);
        }
        Ok(session)
    }

    /// 더 받을 행이 남은 결과가 있는지. 시작하면 닫는다.
    pub(super) fn has_open_results(&self, key: LiveKey, cx: &App) -> bool {
        self.results_on(key, cx)
            .iter()
            .any(|results| results.read(cx).state(cx).can_cancel())
    }

    /// 더 받을 행이 남은 결과를 닫고 그 탭에 `notice`를 보인다. 받은 행은 남는다.
    pub(super) fn close_results_for_transfer(
        &self,
        key: LiveKey,
        notice: Text,
        cx: &mut Context<Self>,
    ) {
        for results in self.results_on(key, cx) {
            results.update(cx, |results, cx| {
                if results.state(cx).can_cancel() {
                    results.close_open(cx);
                    results.set_notice(notice.get(), cx);
                }
            });
        }
    }

    /// `key` 연결이 행을 옮기기 시작한다. `recorded`는 실행 기록에 남길 글이다.
    pub(super) fn begin_transfer(
        &mut self,
        key: LiveKey,
        command: TransferCommand,
        recorded: &str,
    ) {
        if let Some(info) = self.history_info(key, command.run) {
            let ended = self.history.start_transfer(key, info, recorded, now_ms());
            self.record_history(ended);
        }
        if let Some(live) = self.live_mut(key) {
            live.transfer = Some(command);
        }
    }

    /// 행 옮기기의 알림이면 받아 처리하고 `true`.
    pub(super) fn answer_transfer(
        &mut self,
        key: LiveKey,
        event: &SessionEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        match event {
            SessionEvent::Importing { run, rows, read } => {
                if let Some(TransferCommand {
                    run: started,
                    role: TransferRole::Into(shown),
                    ..
                }) = self.transfer_on(key)
                    && started == run
                {
                    std::rc::Rc::clone(shown).progress(*rows, *read, cx);
                }
            }
            SessionEvent::Imported { run, result } => self.import_ended(key, *run, result, cx),
            SessionEvent::ReadOut { run, result } => {
                self.take_transfer(key, *run);
                let lost = result.as_ref().is_err_and(ReadOutError::connection_lost);
                self.transfer_ended(key, lost, cx);
            }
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
        if let Some(TransferRole::Into(shown)) =
            self.take_transfer(key, run).map(|transfer| transfer.role)
        {
            shown.finish(result, cx);
        }
        let lost = result.as_ref().is_err_and(|error| error.connection_lost());
        self.transfer_ended(key, lost, cx);
    }

    pub(super) fn take_transfer(&mut self, key: LiveKey, run: RunId) -> Option<TransferCommand> {
        self.live_mut(key)?
            .transfer
            .take_if(|transfer| transfer.run == run)
    }

    pub(super) fn transfer_ended(&mut self, key: LiveKey, lost: bool, cx: &mut Context<Self>) {
        self.sync_session(key, cx);
        if lost {
            self.lose_session(key, ConnectionStatus::Disconnected, cx);
        }
        cx.notify();
    }

    /// `key` 연결에서 답을 기다리는 행 옮기기.
    pub(super) fn transfer_on(&self, key: LiveKey) -> Option<&TransferCommand> {
        self.live(key)?.transfer.as_ref()
    }
}
