//! 서버에 남는 세션. 요청마다 같은 이름을 붙이면 `SET`, `USE`, 임시 테이블이 이어진다.
//!
//! 쉬는 동안 세션을 지키려고 요청을 보내지는 않는다. 쓰지 않으면 서버를 재우고 요청이 오면 깨워 요금을 매기는 곳이 있다.

use std::time::Duration;

use tokio::runtime::Handle;

use crate::cancel::{Killer, ask};
use crate::client::{Failure, Param};

/// 같은 세션의 다른 문장이 아직 돈다. 세션의 이름은 이 연결만 알므로 우리가 버린 문장이다.
pub(crate) const SESSION_LOCKED: i32 = 373;

/// 세션을 두어 달라고 한 시간이 서버의 상한보다 길다.
pub(crate) const SESSION_TOO_LONG: i32 = 374;

/// 서버가 쓰지 않는 세션을 두는 시간(초). 서버가 받는 가장 긴 값(기본 설정)이다. 청하지 않으면 60초라, 잠시 쉰 사이에
/// 사라진다.
const TIMEOUT: &str = "3600";

/// 닫는 데 쓰는 최대 시간. 버린 문장이 멈추기를 기다리는 시간이 든다.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(10);
const CLOSE_AGAIN: Duration = Duration::from_millis(100);

pub(crate) struct Session {
    id: String,
    timeout: String,
}

impl Session {
    pub(crate) fn new(id: String) -> Self {
        Self {
            id,
            timeout: TIMEOUT.into(),
        }
    }

    /// 요청에 붙이는 것.
    pub(crate) fn params(&self) -> [Param<'_>; 2] {
        [("session_id", &self.id), ("session_timeout", &self.timeout)]
    }

    /// 서버가 오류([`SESSION_TOO_LONG`])의 글로 알린 상한으로 줄인다. 상한을 읽지 못했으면 `false`다.
    pub(crate) fn shorten(&mut self, message: &str) -> bool {
        let Some((_, rest)) = message.split_once("max_session_timeout: ") else {
            return false;
        };
        let limit: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let found = !limit.is_empty();
        if found {
            self.timeout = limit;
        }
        found
    }

    /// 뒤에서 세션을 닫는다. 닫지 못해도 알리지 않는다. 서버가 시간이 지나면 지운다.
    pub(crate) fn close(&self, killer: Killer) {
        // 앱이 끝나는 중이면 런타임이 없다.
        let Ok(runtime) = Handle::try_current() else {
            return;
        };
        let id = self.id.clone();
        runtime.spawn(async move {
            let _ = tokio::time::timeout(CLOSE_TIMEOUT, close(&killer, &id)).await;
        });
    }
}

async fn close(killer: &Killer, id: &str) {
    let Ok(mut client) = killer.client().await else {
        return;
    };
    let params = [
        ("session_id", id),
        ("session_check", "1"),
        ("close_session", "1"),
    ];
    while let Err(Failure::Server(err)) = ask(&mut client, "SELECT 1", &params).await {
        if err.native_code != Some(SESSION_LOCKED) {
            return;
        }
        tokio::time::sleep(CLOSE_AGAIN).await;
    }
}

#[cfg(test)]
mod tests {
    use super::Session;

    #[test]
    fn timeout_follows_the_server() {
        let mut session = Session::new("s".into());
        assert!(!session.shorten("Session timeout is too long"));
        assert_eq!(session.params()[1].1, "3600");
        assert!(session.shorten(
            "Session timeout '3600' is larger than max_session_timeout: 90. Maximum session \
             timeout could be modified in configuration file."
        ));
        assert_eq!(session.params()[1].1, "90");
    }
}
