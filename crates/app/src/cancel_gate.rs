//! 취소 요청과 실행 순서를 맞추는 문.
//!
//! PostgreSQL 취소 요청은 쿼리가 아니라 백엔드(연결)를 가리킨다. 그래서 취소 요청이 서버에 닿기 전에 다음
//! 문장을 보내면, 늦게 닿은 취소가 새 문장을 멈춘다. 쉬고 있는 백엔드에 닿은 취소는 서버가 버리므로,
//! 나가 있는 취소 요청이 모두 끝난 뒤에 다음 문장을 보내면 이 경합이 없다. 드라이버의
//! [`CancelHandle::cancel`]은 서버가 요청을 처리한 뒤에 돌아온다(core 약속).
//!
//! 화면은 실행 번호를 붙여 [`CancelGate::cancel`]을 부르고, 세션은 문장마다 [`CancelGate::begin`]으로
//! 시작해 [`CancelGate::end`]로 끝낸다. 취소는 그 실행이 지금 문장을 실행 중일 때만 서버에 보낸다.
//!
//! 느리거나 실패한 취소 요청은 [`CancelGate::reporting`]으로 받은 함수로 알린다(#75).

use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use dadb_core::{CancelError, CancelHandle};
use tokio::sync::Notify;

use crate::runtime;
use crate::session::RunId;

/// 이보다 오래 걸린 취소 요청은 화면에 알린다(#75, 22-14). 서버에 바로 닿는 취소는 수십 ms 안에 끝난다.
pub(crate) const SLOW_CANCEL: Duration = Duration::from_secs(3);

/// 느리거나 실패한 취소 요청(#75, 22-14).
#[derive(Debug, Clone, PartialEq)]
pub enum CancelReport {
    /// 한도보다 오래 걸렸다. 서버가 요청을 처리할 때까지 걸린 시간이다.
    Slow(Duration),
    /// 서버에 닿지 못했다. 드라이버가 준 까닭 글이다(`CancelError`의 원인. 비밀번호는 들지 않는다). 화면이
    /// "취소 요청이 실패했다"를 앞에 붙이므로 `CancelError` 자체의 글은 넣지 않는다.
    Failed(String),
}

/// 느리거나 실패한 취소 요청을 알리는 함수. 그 취소를 부른 실행의 번호와 함께 부른다.
pub(crate) type CancelReporter = Box<dyn Fn(RunId, CancelReport) + Send + Sync>;

/// 문장을 시작해도 되는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Begin {
    /// 시작한다. 끝나면 [`CancelGate::end`]를 부른다.
    Go,
    /// 그 실행은 이미 취소됐다. 보내지 않는다.
    Cancelled,
    /// 세션을 버렸다.
    Closed,
}

/// 문장을 시작할 때 취소를 어떻게 다루는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    /// 취소된 실행이면 시작하지 않는다. 실행 중에 온 취소는 서버에 보낸다.
    Statement,
    /// 취소된 실행이어도 시작한다. 실행 중에 온 취소는 서버에 보낸다.
    Command,
    /// 취소된 실행이어도 시작하고, 실행 중에 온 취소를 서버에 보내지 않는다.
    Shielded,
}

#[derive(Default)]
struct GateState {
    /// 지금 문장을 실행 중인(결과를 열고 있는 경우 포함) 실행.
    executing: Option<RunId>,
    /// 이 번호 이하의 실행은 취소됐다. 실행 번호는 늘기만 한다.
    cancelled_upto: Option<RunId>,
    /// 지금 문장에 취소 요청을 보낸 실행. 문장을 시작하면 지운다. 뒤 실행을 취소해 `cancelled_upto`가 올라도 이
    /// 실행에는 보내지 않았을 수 있어 따로 든다(#63 최종 검토).
    cancel_sent: Option<RunId>,
    /// 보냈지만 아직 끝나지 않은 취소 요청 수.
    in_flight: usize,
    closed: bool,
}

/// 연결 하나의 취소 순서. 세션 작업, 세션 핸들, 세션 주인이 함께 든다.
pub(crate) struct CancelGate {
    handle: Arc<dyn CancelHandle>,
    state: Mutex<GateState>,
    /// 나가 있는 취소 요청이 하나 끝날 때마다 깨운다.
    settled: Notify,
    /// 실행을 취소할 때마다 깨운다([`CancelGate::wait_cancelled`]).
    cancelled: Notify,
    /// 이보다 오래 걸렸거나 실패한 취소 요청을 알리는 한도와 함수. 없으면 알리지 않는다.
    report: Option<(Duration, CancelReporter)>,
}

impl CancelGate {
    /// 취소 요청을 알리지 않는 문. 트리 연결처럼 알릴 곳이 없을 때 쓴다.
    pub(crate) fn new(handle: Arc<dyn CancelHandle>) -> Arc<Self> {
        Self::with_report(handle, None)
    }

    /// `slow`보다 오래 걸렸거나 실패한 취소 요청을 `report`로 알리는 문.
    pub(crate) fn reporting(
        handle: Arc<dyn CancelHandle>,
        slow: Duration,
        report: CancelReporter,
    ) -> Arc<Self> {
        Self::with_report(handle, Some((slow, report)))
    }

    fn with_report(
        handle: Arc<dyn CancelHandle>,
        report: Option<(Duration, CancelReporter)>,
    ) -> Arc<Self> {
        Arc::new(Self {
            handle,
            state: Mutex::new(GateState::default()),
            settled: Notify::new(),
            cancelled: Notify::new(),
            report,
        })
    }

    /// `run` 이하의 실행을 취소한다. 그 실행이 지금 문장을 실행 중이면 서버에 취소를 보낸다. 다시 부르면
    /// 다시 보낸다(문장이 시작되기 직전에 닿은 취소는 서버가 버린다).
    pub(crate) fn cancel(self: &Arc<Self>, run: RunId) {
        let mut state = self.lock();
        self.cancel_locked(&mut state, run);
    }

    /// 지금 문장에 `run`의 취소를 아직 보내지 않았으면 [`Self::cancel`]처럼 취소한다. 화면이 이미 취소한 실행의 결과를
    /// 세션이 닫기 규칙으로 닫을 때 취소 요청을 두 번 보내지 않는다(#63).
    pub(crate) fn cancel_once(self: &Arc<Self>, run: RunId) {
        let mut state = self.lock();
        if state.cancel_sent == Some(run) {
            return;
        }
        self.cancel_locked(&mut state, run);
    }

    fn cancel_locked(self: &Arc<Self>, state: &mut GateState, run: RunId) {
        state.cancelled_upto = Some(state.cancelled_upto.map_or(run, |upto| upto.max(run)));
        if state.executing == Some(run) {
            state.cancel_sent = Some(run);
            self.send(state, run);
        }
        self.cancelled.notify_waiters();
        // 나가 있는 취소를 기다리는 `begin`이 이 실행의 것이면 기다릴 까닭이 없다(#75, 22-2).
        self.settled.notify_waiters();
    }

    /// `run`이 취소될 때까지 기다린다. 이미 취소됐으면 바로 돌아온다.
    pub(crate) async fn wait_cancelled(&self, run: RunId) {
        loop {
            let mut cancelled = pin!(self.cancelled.notified());
            // 상태를 보기 전에 알림을 받을 준비를 해서, 그사이 온 취소를 놓치지 않는다.
            cancelled.as_mut().enable();
            if self.lock().cancelled_upto.is_some_and(|upto| run <= upto) {
                return;
            }
            cancelled.await;
        }
    }

    /// 문장을 시작하기 전에 부른다. 나가 있는 취소 요청이 끝날 때까지 최대 `wait` 기다린다. 한도를
    /// 넘으면(서버에 닿지 못하는 취소) 그대로 시작한다.
    ///
    /// 시작하면 같은 잠금 안에서 드라이버의 취소 표시를 지우고 "실행 중"을 기록한다. 그래서 이 뒤에 온
    /// 취소만 이 문장의 표시를 남긴다.
    pub(crate) async fn begin(&self, run: RunId, wait: Duration) -> Begin {
        self.begin_with(run, wait, Start::Statement).await
    }

    /// 커밋·롤백과 커밋 방식 바꾸기를 시작하기 전에 부른다. [`Self::begin`]과 같지만 뒤 실행의 취소(`cancelled_upto`)를
    /// 보지 않는다. 화면은 이 명령을 취소하지 않으므로, 줄 서 있는 동안 뒤 실행을 취소했다고 커밋을 건너뛰지 않는다(#63
    /// 최종 검토).
    pub(crate) async fn begin_command(&self, run: RunId, wait: Duration) -> Begin {
        self.begin_with(run, wait, Start::Command).await
    }

    /// 셀 편집 저장을 되돌리는 문장을 시작하기 전에 부른다(#71 최종 검토). [`Self::begin_command`]처럼 취소된 실행이어도
    /// 시작하되 "실행 중"을 기록하지 않는다. 되돌리는 동안 그 저장을 다시 취소해도(취소 단추를 또 누름, 탭 닫기, 세션
    /// 버리기) 서버에 취소를 보내지 않는다. `ROLLBACK TO SAVEPOINT`가 서버에서 취소되면 저장점까지가 아니라 앞서 열린
    /// 트랜잭션 전체를 롤백하게 된다. 나가 있는 취소 요청은 다른 문장처럼 기다린다.
    pub(crate) async fn begin_shielded(&self, run: RunId, wait: Duration) -> Begin {
        self.begin_with(run, wait, Start::Shielded).await
    }

    async fn begin_with(&self, run: RunId, wait: Duration, start: Start) -> Begin {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let mut settled = pin!(self.settled.notified());
            // 상태를 보기 전에 알림을 받을 준비를 해서, 그사이 끝난 취소를 놓치지 않는다.
            settled.as_mut().enable();
            {
                let mut state = self.lock();
                if state.closed {
                    return Begin::Closed;
                }
                if start == Start::Statement && state.cancelled_upto.is_some_and(|upto| run <= upto)
                {
                    return Begin::Cancelled;
                }
                if state.in_flight == 0 || tokio::time::Instant::now() >= deadline {
                    self.handle.reset();
                    state.executing = (start != Start::Shielded).then_some(run);
                    state.cancel_sent = None;
                    return Begin::Go;
                }
            }
            // 한도가 지나면 다음 반복에서 시작한다.
            let _ = tokio::time::timeout_at(deadline, settled).await;
        }
    }

    /// 나가 있는 취소 요청이 모두 끝나거나 `limit`이 지날 때까지 기다린다. 창을 닫기 전에 취소가 서버에
    /// 닿게 하려고 쓴다.
    pub(crate) async fn wait_idle(&self, limit: Duration) {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            let mut settled = pin!(self.settled.notified());
            settled.as_mut().enable();
            if self.lock().in_flight == 0 {
                return;
            }
            if tokio::time::timeout_at(deadline, settled).await.is_err() {
                return;
            }
        }
    }

    /// 문장이 끝났다(결과를 열었으면 닫은 뒤). 이 뒤의 취소는 서버에 보내지 않는다.
    pub(crate) fn end(&self) {
        self.lock().executing = None;
    }

    /// 세션을 버렸다. 실행 중인 문장이 있으면 취소를 보내고, 이 뒤로는 문장을 시작하지 않는다.
    pub(crate) fn close(self: &Arc<Self>) {
        let mut state = self.lock();
        state.closed = true;
        if let Some(run) = state.executing {
            state.cancelled_upto = Some(state.cancelled_upto.map_or(run, |upto| upto.max(run)));
            state.cancel_sent = Some(run);
            self.send(&mut state, run);
        }
        self.cancelled.notify_waiters();
        // 나가 있는 취소를 기다리는 `begin`은 `Closed`로 바로 끝난다(#75, 22-2).
        self.settled.notify_waiters();
    }

    fn send(self: &Arc<Self>, state: &mut GateState, run: RunId) {
        state.in_flight += 1;
        let gate = Arc::clone(self);
        let sent = runtime::spawn_detached(async move {
            let started = Instant::now();
            let result = gate.handle.cancel().await;
            // 화면은 취소 중 상태에서 다시 누를 수 있다. 느리거나 실패한 요청은 알려 까닭을 보인다.
            if let Some((slow, report)) = &gate.report
                && let Some(outcome) = cancel_report(&result, started.elapsed(), *slow)
            {
                report(run, outcome);
            }
            gate.lock().in_flight -= 1;
            gate.settled.notify_waiters();
        });
        if sent.is_err() {
            // 런타임은 연결할 때 이미 만들었으므로 여기 오지 않는다. 와도 기다릴 취소가 없다.
            state.in_flight -= 1;
        }
    }

    fn lock(&self) -> MutexGuard<'_, GateState> {
        // 잠금 안에서는 패닉할 일을 하지 않는다. 그래도 독이 들면 값은 멀쩡하므로 그대로 쓴다.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 취소 요청의 결과와 걸린 시간에서 알릴 것. 실패했거나 `slow`보다 오래 걸렸을 때만 있다.
fn cancel_report(
    result: &Result<(), CancelError>,
    took: Duration,
    slow: Duration,
) -> Option<CancelReport> {
    match result {
        Err(err) => Some(CancelReport::Failed(
            std::error::Error::source(err).map_or_else(|| err.to_string(), ToString::to_string),
        )),
        Ok(()) => (took > slow).then_some(CancelReport::Slow(took)),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use dadb_core::{CancelError, CancelHandle};

    use super::{Begin, CancelGate, CancelReport};
    use crate::session::RunId;

    const R1: RunId = RunId(1);
    const R2: RunId = RunId(2);
    const WAIT: Duration = Duration::from_secs(5);

    /// 부른 순서를 남기는 취소 핸들. 취소마다 걸릴 시간을 앞에서부터 꺼낸다(`None`이면 끝나지 않는다).
    #[derive(Default)]
    struct Recorder {
        log: Mutex<Vec<&'static str>>,
        delays: Mutex<VecDeque<Option<Duration>>>,
        cancels: AtomicUsize,
        /// 켜면 취소 요청이 서버에 닿지 못한다.
        fail: AtomicBool,
    }

    impl Recorder {
        fn with_delays(delays: &[Option<Duration>]) -> Arc<Self> {
            let recorder = Self::default();
            recorder
                .delays
                .lock()
                .unwrap()
                .extend(delays.iter().copied());
            Arc::new(recorder)
        }

        fn log(&self) -> Vec<&'static str> {
            self.log.lock().unwrap().clone()
        }

        fn cancels(&self) -> usize {
            self.cancels.load(Ordering::SeqCst)
        }

        /// `entry`가 마지막으로 나온 위치.
        fn last(&self, entry: &str) -> usize {
            self.log()
                .iter()
                .rposition(|e| *e == entry)
                .unwrap_or_else(|| panic!("{entry}가 기록에 없다: {:?}", self.log()))
        }
    }

    #[async_trait::async_trait]
    impl CancelHandle for Recorder {
        fn reset(&self) {
            self.log.lock().unwrap().push("reset");
        }

        async fn cancel(&self) -> Result<(), CancelError> {
            self.log.lock().unwrap().push("cancel-start");
            self.cancels.fetch_add(1, Ordering::SeqCst);
            let delay = self
                .delays
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Some(Duration::ZERO));
            match delay {
                Some(delay) => tokio::time::sleep(delay).await,
                None => std::future::pending().await,
            }
            self.log.lock().unwrap().push("cancel-end");
            if self.fail.load(Ordering::SeqCst) {
                return Err(CancelError::Unreachable("서버에 닿지 않는다".into()));
            }
            Ok(())
        }
    }

    fn gate(recorder: &Arc<Recorder>) -> Arc<CancelGate> {
        CancelGate::new(Arc::clone(recorder) as Arc<dyn CancelHandle>)
    }

    async fn settle_cancels(recorder: &Recorder, count: usize) {
        let start = Instant::now();
        while recorder
            .log()
            .iter()
            .filter(|e| **e == "cancel-end")
            .count()
            < count
        {
            assert!(
                start.elapsed() < WAIT,
                "취소가 끝나야 한다: {:?}",
                recorder.log()
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[tokio::test]
    async fn cancel_before_begin_skips_run() {
        let recorder = Recorder::with_delays(&[]);
        let gate = gate(&recorder);

        gate.cancel(R1);

        assert_eq!(gate.begin(R1, WAIT).await, Begin::Cancelled);
        assert_eq!(recorder.cancels(), 0);
    }

    #[tokio::test]
    async fn cancel_while_executing_sends_once() {
        let recorder = Recorder::with_delays(&[]);
        let gate = gate(&recorder);
        assert_eq!(gate.begin(R1, WAIT).await, Begin::Go);

        gate.cancel(R1);

        settle_cancels(&recorder, 1).await;
        assert_eq!(recorder.cancels(), 1);
    }

    /// 뒤 실행을 먼저 취소했어도(지금 문장에는 보내지 않음) `cancel_once`는 지금 실행에 보낸다(#63 최종 검토).
    #[tokio::test]
    async fn cancel_once_sends_after_later_run_was_cancelled() {
        let recorder = Recorder::with_delays(&[]);
        let gate = gate(&recorder);
        assert_eq!(gate.begin(R1, WAIT).await, Begin::Go);

        gate.cancel(R2);
        gate.cancel_once(R1);
        settle_cancels(&recorder, 1).await;

        assert_eq!(recorder.cancels(), 1);
    }

    /// 커밋·롤백은 뒤 실행의 취소에 걸리지 않는다. 닫힌 세션이면 시작하지 않는다.
    #[tokio::test]
    async fn begin_command_ignores_later_cancel() {
        let recorder = Recorder::with_delays(&[]);
        let gate = gate(&recorder);
        gate.cancel(R2);

        assert_eq!(gate.begin(R1, WAIT).await, Begin::Cancelled);
        assert_eq!(gate.begin_command(R1, WAIT).await, Begin::Go);
        gate.end();
        gate.close();
        assert_eq!(gate.begin_command(R2, WAIT).await, Begin::Closed);
    }

    /// 저장 되돌리기(#71 최종 검토)는 취소된 저장이어도 시작하고, 도는 동안 그 저장을 다시 취소하거나 세션을 버려도
    /// 서버에 취소를 보내지 않는다. 끝난 뒤의 문장은 다시 보통대로 취소를 받는다.
    #[tokio::test]
    async fn shielded_undo_is_not_cancelled_on_server() {
        let recorder = Recorder::with_delays(&[]);
        let gate = gate(&recorder);
        gate.cancel(R1);

        assert_eq!(gate.begin_shielded(R1, WAIT).await, Begin::Go);
        gate.cancel(R1);
        gate.cancel_once(R1);
        gate.close();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(recorder.cancels(), 0);
        assert_eq!(recorder.log(), ["reset"]);
        gate.end();
        assert_eq!(gate.begin_shielded(R2, WAIT).await, Begin::Closed);
    }

    /// 취소를 기다리는 쪽은 그 실행(이나 뒤 실행)이 취소되면 깨어난다.
    #[tokio::test]
    async fn wait_cancelled_wakes_on_cancel() {
        let recorder = Recorder::with_delays(&[]);
        let gate = gate(&recorder);
        let waiting = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move { gate.wait_cancelled(R1).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiting.is_finished());

        gate.cancel(R2);

        tokio::time::timeout(WAIT, waiting).await.unwrap().unwrap();
        // 이미 취소된 실행은 바로 돌아온다.
        tokio::time::timeout(WAIT, gate.wait_cancelled(R1))
            .await
            .unwrap();
    }

    /// 이미 취소한 실행은 `cancel_once`가 다시 보내지 않는다. 취소하지 않은 실행이면 보낸다(#63).
    #[tokio::test]
    async fn cancel_once_skips_cancelled_run() {
        let recorder = Recorder::with_delays(&[]);
        let gate = gate(&recorder);
        assert_eq!(gate.begin(R1, WAIT).await, Begin::Go);

        gate.cancel_once(R1);
        gate.cancel_once(R1);
        settle_cancels(&recorder, 1).await;
        gate.end();
        assert_eq!(gate.begin(R2, WAIT).await, Begin::Go);
        gate.cancel(R2);
        gate.cancel_once(R2);
        settle_cancels(&recorder, 2).await;
        tokio::time::sleep(Duration::from_millis(50)).await;

        assert_eq!(recorder.cancels(), 2);
    }

    #[tokio::test]
    async fn cancel_after_end_sends_nothing() {
        let recorder = Recorder::with_delays(&[]);
        let gate = gate(&recorder);
        assert_eq!(gate.begin(R1, WAIT).await, Begin::Go);
        gate.end();

        gate.cancel(R1);
        tokio::time::sleep(Duration::from_millis(50)).await;

        assert_eq!(recorder.cancels(), 0);
    }

    #[tokio::test]
    async fn next_begin_waits_for_cancel() {
        let recorder = Recorder::with_delays(&[Some(Duration::from_millis(200))]);
        let gate = gate(&recorder);
        assert_eq!(gate.begin(R1, WAIT).await, Begin::Go);
        gate.cancel(R1);
        gate.end();

        assert_eq!(gate.begin(R2, WAIT).await, Begin::Go);

        assert!(
            recorder.last("cancel-end") < recorder.last("reset"),
            "{:?}",
            recorder.log()
        );
    }

    #[tokio::test]
    async fn rapid_reruns_wait_for_every_cancel() {
        let recorder = Recorder::with_delays(&[
            Some(Duration::from_millis(100)),
            Some(Duration::from_millis(300)),
        ]);
        let gate = gate(&recorder);
        assert_eq!(gate.begin(R1, WAIT).await, Begin::Go);
        gate.cancel(R1);
        gate.cancel(R1);
        gate.end();

        assert_eq!(gate.begin(R2, WAIT).await, Begin::Go);

        let log = recorder.log();
        let ends = log.iter().filter(|e| **e == "cancel-end").count();
        assert_eq!(ends, 2, "{log:?}");
        assert!(
            recorder.last("cancel-end") < recorder.last("reset"),
            "{log:?}"
        );
    }

    #[tokio::test]
    async fn begin_waits_at_most_cancel_wait() {
        let recorder = Recorder::with_delays(&[None]);
        let gate = gate(&recorder);
        assert_eq!(gate.begin(R1, WAIT).await, Begin::Go);
        gate.cancel(R1);
        gate.end();

        let start = Instant::now();
        let begun = gate.begin(R2, Duration::from_millis(100)).await;
        let took = start.elapsed();

        assert_eq!(begun, Begin::Go);
        assert!(took >= Duration::from_millis(100), "{took:?}");
        assert!(took < Duration::from_millis(300), "{took:?}");
    }

    #[tokio::test]
    async fn reset_comes_before_cancel_of_same_run() {
        let recorder = Recorder::with_delays(&[]);
        let gate = gate(&recorder);

        assert_eq!(gate.begin(R1, WAIT).await, Begin::Go);
        gate.cancel(R1);
        settle_cancels(&recorder, 1).await;

        assert_eq!(recorder.log()[..2], ["reset", "cancel-start"]);
    }

    #[tokio::test]
    async fn close_cancels_executing_and_refuses_begin() {
        let recorder = Recorder::with_delays(&[]);
        let gate = gate(&recorder);
        assert_eq!(gate.begin(R1, WAIT).await, Begin::Go);

        gate.close();
        settle_cancels(&recorder, 1).await;

        assert_eq!(recorder.cancels(), 1);
        assert_eq!(gate.begin(R2, WAIT).await, Begin::Closed);
    }

    /// 끝나지 않는 취소가 나가 있어 `begin`이 기다리는 동안 그 실행을 취소하면 바로 `Cancelled`다. 취소 완료를
    /// 기다리는 한도(5초)까지 기다리지 않는다(#75, 22-2).
    #[tokio::test]
    async fn cancel_wakes_waiting_begin() {
        let recorder = Recorder::with_delays(&[None]);
        let gate = gate(&recorder);
        assert_eq!(gate.begin(R1, WAIT).await, Begin::Go);
        gate.cancel(R1);
        gate.end();
        let waiting = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move { gate.begin(R2, WAIT).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;

        let start = Instant::now();
        gate.cancel(R2);
        let begun = waiting.await.unwrap();

        assert_eq!(begun, Begin::Cancelled);
        assert!(
            start.elapsed() < Duration::from_millis(100),
            "{:?}",
            start.elapsed()
        );
    }

    /// 세션을 버려도 기다리던 `begin`이 바로 `Closed`다(#75, 22-2).
    #[tokio::test]
    async fn close_wakes_waiting_begin() {
        let recorder = Recorder::with_delays(&[None]);
        let gate = gate(&recorder);
        assert_eq!(gate.begin(R1, WAIT).await, Begin::Go);
        gate.cancel(R1);
        gate.end();
        let waiting = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move { gate.begin(R2, WAIT).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;

        let start = Instant::now();
        gate.close();
        let begun = waiting.await.unwrap();

        assert_eq!(begun, Begin::Closed);
        assert!(
            start.elapsed() < Duration::from_millis(100),
            "{:?}",
            start.elapsed()
        );
    }

    /// 한도보다 오래 걸렸거나 실패한 취소 요청은 그 실행 번호와 함께 알린다. 빨리 끝난 요청은 알리지 않는다(#75,
    /// 22-14).
    #[tokio::test]
    async fn slow_or_failed_cancel_is_reported() {
        let recorder = Recorder::with_delays(&[
            Some(Duration::ZERO),
            Some(Duration::from_millis(250)),
            Some(Duration::ZERO),
        ]);
        let reports = Arc::new(Mutex::new(Vec::new()));
        let gate = CancelGate::reporting(
            Arc::clone(&recorder) as Arc<dyn CancelHandle>,
            Duration::from_millis(200),
            Box::new({
                let reports = Arc::clone(&reports);
                move |run, report| reports.lock().unwrap().push((run, report))
            }),
        );

        assert_eq!(gate.begin(R1, WAIT).await, Begin::Go);
        gate.cancel(R1);
        settle_cancels(&recorder, 1).await;
        gate.end();
        assert_eq!(gate.begin(R2, WAIT).await, Begin::Go);
        gate.cancel(R2);
        settle_cancels(&recorder, 2).await;
        gate.end();
        recorder.fail.store(true, Ordering::SeqCst);
        let r3 = crate::session::RunId(3);
        assert_eq!(gate.begin(r3, WAIT).await, Begin::Go);
        gate.cancel(r3);
        settle_cancels(&recorder, 3).await;
        gate.wait_idle(WAIT).await;

        let reports = reports.lock().unwrap();
        assert_eq!(reports.len(), 2, "{reports:?}");
        assert!(
            matches!(reports[0], (R2, CancelReport::Slow(took)) if took >= Duration::from_millis(250)),
            "{reports:?}"
        );
        assert!(
            matches!(&reports[1], (run, CancelReport::Failed(reason)) if *run == r3 && reason == "서버에 \
                닿지 않는다"),
            "{reports:?}"
        );
    }
}
