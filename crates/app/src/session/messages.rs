//! 실행 중에 서버가 보낸 메시지(#155)를 화면으로 나른다.
//!
//! 드라이버는 연결의 칸([`MessageLog`])에 넣기만 한다. 여기서 두 때에 꺼내 보낸다.
//! - 세션이 다른 이벤트를 보내기 바로 앞. 그래서 메시지는 그 문장의 끝보다 늘 먼저 화면에 닿는다.
//! - 메시지가 온 뒤. 오래 걸리는 문장의 진행 상황을 도는 동안 보인다. [`GATHER`]마다 한 번만 보내므로 메시지가 쏟아져도
//!   화면이 받는 이벤트 수와 메모리에 끝이 있다.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use dadb_core::{Connection, MessageLog};
use tokio::sync::Notify;
use tokio::sync::mpsc::WeakUnboundedSender;
use tokio::task::AbortHandle;

use super::{RunId, SessionEvent};

/// 실행 중에 온 메시지를 모아 보내는 간격.
const GATHER: Duration = Duration::from_millis(100);

/// 세션 하나의 메시지를 나르는 일. 버리면 멈춘다.
pub(super) struct MessageRelay {
    outlet: Arc<Outlet>,
    carrier: AbortHandle,
}

/// 칸에서 꺼내 이벤트로 보내는 곳. 세션 작업과 나르는 작업이 함께 쓴다.
struct Outlet {
    log: Arc<MessageLog>,
    /// 약한 송신자다. 이벤트 채널이 닫히는 것이 세션이 끝났다는 알림이라 붙들지 않는다.
    events: WeakUnboundedSender<SessionEvent>,
    /// 지금 실행. 꺼내서 보낼 때까지 잠가 두 작업이 꺼낸 묶음의 순서가 바뀌지 않게 한다.
    run: Mutex<Option<RunId>>,
}

impl Outlet {
    /// 온 메시지를 지금 실행의 것으로 보낸다. `next`가 있으면 그 뒤의 메시지는 그 실행의 것이다.
    fn flush(&self, next: Option<RunId>) {
        let mut current = self.run.lock().unwrap_or_else(PoisonError::into_inner);
        let messages = self.log.take();
        // 첫 실행 전에 온 메시지는 보일 곳이 없다.
        if let (Some(run), Some(events), false) =
            (*current, self.events.upgrade(), messages.is_empty())
        {
            let _ = events.send(SessionEvent::Messages { run, messages });
        }
        *current = next.or(*current);
    }
}

impl MessageRelay {
    /// 메시지를 보내는 DB면 나르기 시작한다. tokio 런타임 안에서 부른다.
    pub(super) fn start(
        connection: &dyn Connection,
        events: WeakUnboundedSender<SessionEvent>,
    ) -> Option<Self> {
        let log = connection.message_log()?;
        let arrived = Arc::new(Notify::new());
        let wake = Arc::clone(&arrived);
        log.listen(move || wake.notify_one());
        let outlet = Arc::new(Outlet {
            log,
            events,
            run: Mutex::new(None),
        });
        let carried = Arc::clone(&outlet);
        let carrier = tokio::spawn(async move {
            loop {
                arrived.notified().await;
                carried.flush(None);
                tokio::time::sleep(GATHER).await;
            }
        })
        .abort_handle();
        Some(Self { outlet, carrier })
    }

    /// 실행을 시작한다. 남은 메시지는 앞 실행의 것으로 보낸다.
    pub(super) fn begin(&self, run: RunId) {
        self.outlet.flush(Some(run));
    }

    /// 온 메시지를 지금 실행의 것으로 보낸다.
    pub(super) fn flush(&self) {
        self.outlet.flush(None);
    }
}

impl Drop for MessageRelay {
    fn drop(&mut self) {
        self.carrier.abort();
    }
}
