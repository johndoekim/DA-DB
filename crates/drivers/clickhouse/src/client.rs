//! 서버에 SQL을 보내고 응답의 성패를 가린다.

use std::time::{Duration, Instant};

use dadb_core::{BoxError, ServerError, Transport, tr};
use dadb_driver_net::Stream;

use crate::cancel::Killer;
use crate::endpoint::Endpoint;
use crate::error::{cut_reason, not_clickhouse, server_error, split_code};
use crate::exchange::{End, Exchange, Idle};
use crate::http::Head;
use crate::request::{Login, request};

/// 다시 연결하는 시간 제한. 처음 연결할 때와 같다.
const REOPEN_TIMEOUT: Duration = crate::CONNECT_TIMEOUT;

/// 오류 글의 최대 길이. 넘는 것은 버린다. 서버는 문법 오류에 SQL의 일부를 함께 보낸다.
const MAX_ERROR_TEXT: usize = 1024 * 1024;

/// 요청 하나에 붙이는 매개변수(설정과 형식).
pub(crate) type Param<'a> = (&'a str, &'a str);

/// 서버와의 연결 하나. HTTP라 요청마다 소켓이 바뀔 수 있다.
pub(crate) struct Client {
    endpoint: Endpoint,
    login: Login,
    /// 서버의 `system.processes`에 보이는 앱 이름.
    agent: &'static str,
    idle: Option<Idle>,
}

/// 요청이 실패한 까닭.
#[derive(Debug)]
pub(crate) enum Failure {
    /// 서버가 오류를 답했다.
    Server(ServerError),
    /// 답을 받지 못했다.
    Lost(Option<End>),
    /// 연결을 다시 열지 못했다.
    Unreachable(BoxError),
    /// `ClickHouse`가 아닌 서버의 답이다.
    Foreign(String),
}

impl Failure {
    /// 서버에 닿지 못했거나 답이 끊긴 것의 원인. 서버의 오류는 `Err`로 돌려준다.
    pub(crate) fn into_cause(self) -> Result<BoxError, ServerError> {
        match self {
            Self::Server(err) => Err(err),
            Self::Lost(end) => Ok(cut_reason(end)),
            Self::Unreachable(cause) => Ok(cause),
            Self::Foreign(text) => Ok(text.into()),
        }
    }
}

impl Client {
    /// `stream`은 막 연결한 소켓이다. 첫 요청이 쓴다.
    pub(crate) fn new(
        endpoint: Endpoint,
        stream: Stream,
        login: Login,
        agent: &'static str,
    ) -> Self {
        Self {
            endpoint,
            login,
            agent,
            idle: Some(Idle {
                stream,
                until: Instant::now() + crate::CONNECT_TIMEOUT,
            }),
        }
    }

    pub(crate) fn transport(&self) -> Transport {
        self.endpoint.transport()
    }

    /// 로그인하는 방법을 바꾼다.
    pub(crate) fn set_login(&mut self, login: Login) {
        self.login = login;
    }

    /// 같은 서버에 같은 사용자로 문장을 멈추러 가는 데 필요한 것.
    pub(crate) fn killer(&self) -> Killer {
        Killer {
            endpoint: self.endpoint.clone(),
            login: self.login.clone(),
            agent: self.agent,
        }
    }

    /// `sql`을 보내고 응답의 머리까지 받는다. 서버가 오류로 답하면 [`Failure::Server`]다.
    pub(crate) async fn send(
        &mut self,
        sql: &str,
        params: &[Param<'_>],
    ) -> Result<(Exchange, Head), Failure> {
        let stream = match self.idle.take().and_then(alive) {
            Some(stream) => stream,
            None => self.reopen().await.map_err(Failure::Unreachable)?,
        };
        let bytes = request(self.endpoint.host(), self.agent, &self.login, params, sql);
        let exchange = Exchange::start(stream, bytes);
        let Some(head) = exchange.head().await else {
            return Err(Failure::Lost(exchange.end()));
        };
        if head.status == 200 && head.is_clickhouse() {
            return Ok((exchange, head));
        }
        let body = exchange.rest(MAX_ERROR_TEXT).await;
        self.keep(&exchange);
        let text = String::from_utf8_lossy(&body);
        Err(
            if head.get("x-clickhouse-exception-code").is_some() || split_code(&text).is_some() {
                Failure::Server(server_error(&text, sql))
            } else {
                Failure::Foreign(not_clickhouse(head.status, &body))
            },
        )
    }

    /// 응답이 끝난 소켓을 다음 요청에 쓰게 둔다.
    pub(crate) fn keep(&mut self, exchange: &Exchange) {
        self.idle = exchange.idle();
    }

    async fn reopen(&mut self) -> Result<Stream, BoxError> {
        tokio::time::timeout(REOPEN_TIMEOUT, self.endpoint.reopen())
            .await
            .map_err(|_| tr!("연결 시간 초과", "The connection timed out"))?
    }
}

/// 아직 쓸 수 있는 소켓. 서버가 쉬는 연결을 끊을 때가 가까우면 쓰지 않는다. 요청을 보내는 사이에 끊기면 서버가 실행했는지 알 수
/// 없기 때문이다.
fn alive(idle: Idle) -> Option<Stream> {
    let Idle { mut stream, until } = idle;
    (Instant::now() < until && is_quiet(&mut stream)).then_some(stream)
}

/// 서버가 끊지도, 청하지 않은 것을 보내지도 않았는지.
fn is_quiet(stream: &mut Stream) -> bool {
    use std::pin::Pin;
    use std::task::{Context, Waker};

    use tokio::io::{AsyncRead as _, ReadBuf};

    let mut byte = [0; 1];
    Pin::new(stream)
        .poll_read(
            &mut Context::from_waker(Waker::noop()),
            &mut ReadBuf::new(&mut byte),
        )
        .is_pending()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use dadb_driver_net::{NetStream, Stream};
    use tokio::io::AsyncWriteExt as _;

    use super::{Idle, alive};

    #[tokio::test]
    async fn only_a_quiet_socket_is_reused() {
        let idle = |secs| {
            let (near, far) = tokio::io::duplex(64);
            let idle = Idle {
                stream: Stream::Plain(NetStream::Tunnel(Box::new(near))),
                until: Instant::now() + Duration::from_secs(secs),
            };
            (idle, far)
        };
        let (fresh, _far) = idle(5);
        assert!(alive(fresh).is_some());

        let (old, _far) = idle(0);
        assert!(alive(old).is_none());

        let (closed, far) = idle(5);
        drop(far);
        assert!(alive(closed).is_none());

        let (talking, mut far) = idle(5);
        far.write_all(b"HTTP/1.1 408").await.unwrap();
        assert!(alive(talking).is_none());
    }
}
