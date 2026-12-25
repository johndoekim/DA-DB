//! 세션 둘이 함께 보는 터널의 상태. 어느 세션이든 끊기면 다른 쪽도 닫는다.

use std::sync::Arc;

use dadb_core::Text;
use tokio::sync::watch;

/// 끊긴 까닭의 앞 문구. 화면이 이 문구로 시작하는 원인을 보인다.
const LOST: Text = Text::new("SSH 터널이 끊겼습니다", "The SSH tunnel was lost");

#[derive(Debug, Clone)]
enum State {
    Open,
    /// 쓰는 곳이 없어 닫는 중이다. 그 뒤에 세션이 끝나는 것은 끊긴 것이 아니다.
    Closing,
    Lost(Arc<str>),
}

#[derive(Debug)]
pub(crate) struct Link(watch::Sender<State>);

impl Link {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self(watch::Sender::new(State::Open)))
    }

    /// 세션 하나가 끊겼다. 처음 온 까닭만 남긴다.
    pub(crate) fn fail(&self, reason: &str) {
        self.0.send_if_modified(|state| {
            let open = matches!(state, State::Open);
            if open {
                *state = State::Lost(format!("{LOST}: {reason}").into());
            }
            open
        });
    }

    /// 쓰는 곳이 없어 닫는다.
    pub(crate) fn close(&self) {
        self.0.send_if_modified(|state| {
            let open = matches!(state, State::Open);
            if open {
                *state = State::Closing;
            }
            open
        });
    }

    /// 끊겼으면 그 까닭.
    pub(crate) fn reason(&self) -> Option<Arc<str>> {
        match &*self.0.borrow() {
            State::Lost(reason) => Some(Arc::clone(reason)),
            State::Open | State::Closing => None,
        }
    }

    /// 끊길 때까지 기다린다. 그냥 닫히면 돌아오지 않는다.
    pub(crate) async fn lost(&self) -> Arc<str> {
        let mut states = self.0.subscribe();
        loop {
            if let Some(reason) = self.reason() {
                return reason;
            }
            // 보내는 쪽을 `self`가 들고 있어 실패하지 않는다.
            if states.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }
}
