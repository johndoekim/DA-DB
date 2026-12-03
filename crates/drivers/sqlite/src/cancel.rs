//! 취소: 문장 번호에 묶은 취소 표시와 `sqlite3_interrupt`.
//!
//! `sqlite3_interrupt`는 실행 중인 문장만 멈추고 실행 중인 문장이 없으면 아무 일도 하지 않는다. 시작하기 직전이나 잠금을
//! 기다리는 문장은 취소 표시로 멈춘다. 표시는 문장 번호에 묶여 있어 다음 문장에 걸리지 않는다.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use dadb_core::{CancelError, CancelHandle};
use rusqlite::InterruptHandle;

/// 한 연결에서 보낸 문장의 번호. 1부터 늘기만 한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StatementId(u64);

/// 어느 문장까지 취소했는지. 부르는 쪽과 연결 스레드가 함께 본다.
#[derive(Debug, Default)]
pub(crate) struct CancelMarks {
    /// [`CancelMarks::reset`] 뒤에 취소를 요청했다. 아직 보내지 않은 다음 문장에 걸린다.
    requested: AtomicBool,
    /// 마지막으로 낸 번호.
    issued: AtomicU64,
    /// 이 번호 이하의 문장은 취소했다.
    cancelled: AtomicU64,
    /// 연결 스레드가 실행 중인 문장. 없으면 0이다.
    running: AtomicU64,
}

impl CancelMarks {
    /// 보낼 문장의 번호를 낸다. `reset` 뒤에 이미 취소를 요청했으면 그 문장도 취소다.
    pub(crate) fn issue(&self) -> StatementId {
        let id = self.issued.fetch_add(1, Ordering::SeqCst) + 1;
        if self.requested.load(Ordering::SeqCst) {
            self.cancelled.fetch_max(id, Ordering::SeqCst);
        }
        StatementId(id)
    }

    /// 지금까지 보낸 문장을 취소한다. 요청 표시를 먼저 세우므로, 동시에 번호를 낸 문장도 둘 중 한쪽에서 걸린다.
    pub(crate) fn request(&self) {
        self.requested.store(true, Ordering::SeqCst);
        self.cancelled
            .fetch_max(self.issued.load(Ordering::SeqCst), Ordering::SeqCst);
    }

    /// 다음 문장에 걸릴 요청을 지운다. 이미 취소한 문장은 취소한 채로 남는다.
    pub(crate) fn reset(&self) {
        self.requested.store(false, Ordering::SeqCst);
    }

    pub(crate) fn is_cancelled(&self, id: StatementId) -> bool {
        self.cancelled.load(Ordering::SeqCst) >= id.0
    }

    /// 연결 스레드가 `id` 문장을 실행하는 동안 부른다.
    pub(crate) fn start(&self, id: StatementId) {
        self.running.store(id.0, Ordering::SeqCst);
    }

    pub(crate) fn finish(&self) {
        self.running.store(0, Ordering::SeqCst);
    }

    /// 지금 실행 중인 문장을 취소했는지. SQLite 엔진이 실행하는 도중에 부른다.
    pub(crate) fn running_is_cancelled(&self) -> bool {
        let running = self.running.load(Ordering::SeqCst);
        running != 0 && self.is_cancelled(StatementId(running))
    }
}

/// 연결 하나의 취소 핸들.
pub(crate) struct SqliteCancelHandle {
    marks: Arc<CancelMarks>,
    interrupt: InterruptHandle,
}

impl SqliteCancelHandle {
    pub(crate) fn new(marks: Arc<CancelMarks>, interrupt: InterruptHandle) -> Self {
        Self { marks, interrupt }
    }

    pub(crate) fn marks(&self) -> &Arc<CancelMarks> {
        &self.marks
    }

    /// 지금까지 보낸 문장을 멈춘다. 돌아온 뒤에 보낸 문장은 멈추지 않는다(`reset`을 부르면).
    pub(crate) fn stop(&self) {
        self.marks.request();
        self.interrupt.interrupt();
    }
}

#[async_trait::async_trait]
impl CancelHandle for SqliteCancelHandle {
    fn reset(&self) {
        self.marks.reset();
    }

    /// 같은 프로세스 안이라 기다릴 것이 없다.
    async fn cancel(&self) -> Result<(), CancelError> {
        self.stop();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::CancelMarks;

    #[test]
    fn request_cancels_sent_statements_only_until_reset() {
        let marks = CancelMarks::default();
        let first = marks.issue();
        assert!(!marks.is_cancelled(first));

        marks.request();
        assert!(marks.is_cancelled(first));

        marks.reset();
        let second = marks.issue();
        assert!(marks.is_cancelled(first), "앞 문장의 취소는 남는다");
        assert!(!marks.is_cancelled(second), "다음 문장은 걸리지 않는다");
    }

    #[test]
    fn request_before_the_statement_is_sent_cancels_it() {
        let marks = CancelMarks::default();
        marks.reset();
        marks.request();

        let id = marks.issue();

        assert!(marks.is_cancelled(id));
    }

    #[test]
    fn only_the_running_statement_is_looked_at() {
        let marks = CancelMarks::default();
        let first = marks.issue();
        marks.request();
        assert!(!marks.running_is_cancelled(), "실행 중인 문장이 없다");
        marks.start(first);
        assert!(marks.running_is_cancelled());
        marks.finish();

        marks.reset();
        marks.start(marks.issue());
        assert!(!marks.running_is_cancelled());
    }
}
