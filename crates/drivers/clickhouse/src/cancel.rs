//! 취소: 문장마다 붙인 이름(`query_id`)으로 다른 연결에서 멈춘다.
//!
//! `KILL QUERY`는 25.8에서 `system.processes`를 읽는 권한이 있어야 한다. 자기 문장을 멈출 때도 그렇고, 보통 사용자에게는 없다. 그때는
//! 같은 이름의 새 문장이 앞 문장을 밀어내게 한다(`replace_running_query`). 이 길은 같은 사용자의 문장이면 권한이 필요 없다.
//!
//! 이름이 문장 하나만 가리키므로 늦게 닿은 취소가 다음 문장을 멈추지 않는다. 연결을 끊는 것은 취소가 아니다. 서버는 결과를 보낼
//! 때에야 끊긴 것을 알아서, 계산만 하는 문장은 끝까지 돌고 그동안 세션도 잠겨 있다. 그래서 끝나지 않은 결과를 버릴 때도
//! 서버에 멈추라고 한다.

use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use dadb_core::{BoxError, CancelError, CancelHandle, tr};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::client::{Client, Failure, Param};
use crate::endpoint::Endpoint;
use crate::exchange::HangUp;
use crate::request::Login;

/// 취소 전체 시간 제한. 세션은 나가 있는 취소를 최대 5초 기다린 뒤 다음 문장을 보내므로 그보다 짧게 둔다.
const CANCEL_TIMEOUT: Duration = Duration::from_secs(4);

/// 서버의 목록에 문장이 없을 때 다시 물어보는 시간. 보낸 문장이 아직 목록에 오르지 않았을 수 있다.
const LOOKING: Duration = Duration::from_secs(1);
const LOOK_AGAIN: Duration = Duration::from_millis(50);

/// 멈추라는 요청에 이만큼 답이 없으면 문장이 결과를 보내다 막힌 것으로 본다. 앱이 다 받지 않고 둔 결과가 그렇다.
const PROMPT: Duration = Duration::from_millis(100);

/// 멈출 문장이 목록에 없다. 옛 서버는 빈 답을 준다.
pub(crate) const NOTHING_TO_KILL: i32 = 785;
/// 그 문장을 할 권한이 없다.
const ACCESS_DENIED: i32 = 497;
/// 같은 이름의 문장이 아직 돈다. 밀어냈지만 서버가 기다리는 동안에 끝나지 않았다.
const STILL_RUNNING: i32 = 216;

/// 서버가 취소를 받은 뒤 문장의 답을 기다리는 시간. 넘으면 소켓을 닫고 취소된 것으로 본다. 서버는 외부 테이블을 읽는 동안처럼
/// 바로 멈추지 못할 때가 있다. 소켓을 먼저 닫았으면 서버가 취소를 받았다는 답을 이만큼 기다린다.
const GRACE: Duration = Duration::from_secs(1);

/// 문장을 멈추는 연결을 여는 데 필요한 것. 비밀번호는 로그인 머리에 있고 `Debug`에 나오지 않는다.
#[derive(Debug, Clone)]
pub(crate) struct Killer {
    pub endpoint: Endpoint,
    pub login: Login,
    pub agent: &'static str,
}

impl Killer {
    /// 같은 서버로 새 연결을 연다.
    pub(crate) async fn client(&self) -> Result<Client, BoxError> {
        let stream = self.endpoint.open_cancel().await?;
        Ok(Client::new(
            self.endpoint.clone(),
            stream,
            self.login.clone(),
            self.agent,
        ))
    }

    /// `query`를 멈춘다. 서버의 목록에 없으면 `still_running`인 동안 잠시 더 찾는다. 시간 제한은 부르는 쪽이 건다.
    async fn stop(&self, query: &str, still_running: impl Fn() -> bool) -> Result<(), BoxError> {
        let mut client = self.client().await?;
        // 이름은 우리가 지은 것이라 따옴표가 없다. 멈춘 문장마다 한 줄이 온다.
        let kill = format!("KILL QUERY WHERE query_id = '{query}' ASYNC");
        let mut may_kill = true;
        let began = Instant::now();
        loop {
            let stopped = if may_kill {
                match ask(&mut client, &kill, &[]).await {
                    Err(Failure::Server(err)) if err.native_code == Some(ACCESS_DENIED) => {
                        may_kill = false;
                        continue;
                    }
                    Err(Failure::Server(err)) if err.native_code == Some(NOTHING_TO_KILL) => false,
                    other => other.map_err(cause)?,
                }
            } else {
                match ask(&mut client, "SELECT 1", &replacing(query)).await {
                    // 밀어냈는지, 아직 목록에 없었는지는 답으로 알 수 없다. 우리 문장의 답이 올 때까지 다시 한다.
                    Ok(_) => false,
                    Err(Failure::Server(err)) if err.native_code == Some(STILL_RUNNING) => true,
                    Err(failure) => return Err(cause(failure)),
                }
            };
            if stopped || began.elapsed() > LOOKING || !still_running() {
                return Ok(());
            }
            tokio::time::sleep(LOOK_AGAIN).await;
        }
    }
}

/// `query`의 자리를 빼앗는 요청에 붙이는 것. 서버는 앞 문장이 끝나기를 1초까지 기다린다.
fn replacing(query: &str) -> [Param<'_>; 3] {
    [
        ("query_id", query),
        ("replace_running_query", "1"),
        ("replace_running_query_max_wait_ms", "1000"),
    ]
}

/// 짧은 문장을 실행한다. 행이 있으면 `true`다.
pub(crate) async fn ask(
    client: &mut Client,
    sql: &str,
    params: &[Param<'_>],
) -> Result<bool, Failure> {
    let params = [&[("default_format", "TSV")], params].concat();
    let (exchange, _) = client.send(sql, &params).await?;
    let any = !exchange.rest(1).await.is_empty();
    client.keep(&exchange);
    Ok(any)
}

fn cause(failure: Failure) -> BoxError {
    failure.into_cause().unwrap_or_else(Into::into)
}

/// 지금 서버에서 도는 문장.
#[derive(Debug, Default)]
struct Now {
    query: Option<Arc<str>>,
    /// 서버가 취소를 처리한 때.
    killed: Option<Instant>,
    /// 결과를 받는 중이면 그 소켓을 닫는 길.
    result: Option<HangUp>,
}

/// 연결 하나의 취소 핸들.
#[derive(Debug)]
pub(crate) struct ClickHouseCancelHandle {
    killer: Killer,
    /// 사용자가 취소를 요청했다. 서버의 "멈춤" 오류를 사용자 취소로 볼지 가른다.
    requested: AtomicBool,
    now: watch::Sender<Now>,
}

impl ClickHouseCancelHandle {
    pub(crate) fn new(killer: Killer) -> Self {
        Self {
            killer,
            requested: AtomicBool::new(false),
            now: watch::Sender::default(),
        }
    }

    pub(crate) fn was_requested(&self) -> bool {
        self.requested.load(Ordering::SeqCst)
    }

    /// `query`를 보내기 전에 부른다. 이미 취소를 요청했으면 `None`이고, 보내면 안 된다.
    ///
    /// 취소는 표시를 세운 뒤 문장을 찾고 여기서는 문장을 알린 뒤 표시를 보므로, 언제 눌러도 어느 한쪽은 상대를 본다.
    pub(crate) fn begin(self: &Arc<Self>, query: String) -> Option<Running> {
        self.now.send_replace(Now {
            query: Some(query.into()),
            killed: None,
            result: None,
        });
        let running = Running {
            handle: Arc::clone(self),
            on_server: true,
        };
        if self.was_requested() {
            running.over();
            return None;
        }
        Some(running)
    }

    fn query(&self) -> Option<Arc<str>> {
        self.now.borrow().query.clone()
    }

    async fn kill(&self) -> Result<(), BoxError> {
        let Some(query) = self.query() else {
            return Ok(());
        };
        let is_running = |now: &Now| now.query.as_ref() == Some(&query);
        let mut stop = pin!(self.killer.stop(&query, || is_running(&self.now.borrow())));
        if let Ok(stopped) = tokio::time::timeout(PROMPT, &mut stop).await {
            stopped?;
        } else {
            if let Some(result) = &self.now.borrow().result {
                result.now();
            }
            stop.await?;
        }
        self.now.send_if_modified(|now| {
            let running = is_running(now);
            if running {
                now.killed = Some(Instant::now());
            }
            running
        });
        Ok(())
    }
}

#[async_trait::async_trait]
impl CancelHandle for ClickHouseCancelHandle {
    fn reset(&self) {
        self.requested.store(false, Ordering::SeqCst);
    }

    async fn cancel(&self) -> Result<(), CancelError> {
        self.requested.store(true, Ordering::SeqCst);
        tokio::time::timeout(CANCEL_TIMEOUT, self.kill())
            .await
            .unwrap_or_else(|_| {
                Err(tr!(
                    "취소 요청이 시간 안에 끝나지 않았습니다",
                    "The cancel request timed out"
                )
                .into())
            })
            .map_err(CancelError::Unreachable)
    }
}

/// 서버에서 도는 문장 하나. 끝을 보지 않고 버리면 뒤에서 서버에 멈추라고 한다.
pub(crate) struct Running {
    handle: Arc<ClickHouseCancelHandle>,
    on_server: bool,
}

impl Running {
    /// 서버가 문장을 끝냈다.
    pub(crate) fn over(mut self) {
        self.on_server = false;
    }

    /// 결과가 오기 시작했다. 취소가 소켓을 닫을 수 있게 한다.
    pub(crate) fn receives(&self, result: HangUp) {
        self.handle.now.send_modify(|now| now.result = Some(result));
        if self.handle.was_requested()
            && let Some(result) = &self.handle.now.borrow().result
        {
            result.now();
        }
    }

    /// 서버가 취소를 받고도 [`GRACE`] 동안 답이 없을 때 돌아온다. 취소가 없으면 돌아오지 않는다.
    pub(crate) async fn unanswered(&self) {
        let at = self.killed().await;
        tokio::time::sleep_until(at + GRACE).await;
    }

    /// 취소가 소켓을 닫은 뒤, 서버가 취소를 받았다고 [`GRACE`] 안에 답했는지.
    pub(crate) async fn stopped(&self) -> bool {
        tokio::time::timeout(GRACE, self.killed()).await.is_ok()
    }

    /// 서버가 취소를 처리한 때. 그때까지 기다린다.
    async fn killed(&self) -> Instant {
        let mut now = self.handle.now.subscribe();
        let killed = match now.wait_for(|now| now.killed.is_some()).await {
            Ok(now) => now.killed,
            Err(_) => None,
        };
        match killed {
            Some(at) => at,
            None => std::future::pending().await,
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let now = self.handle.now.send_replace(Now::default());
        let (true, Some(query), None) = (self.on_server, now.query, now.killed) else {
            return;
        };
        // 앱이 끝나는 중이면 런타임이 없다. 서버는 소켓이 닫힌 것만 안다.
        let Ok(runtime) = Handle::try_current() else {
            return;
        };
        let killer = self.handle.killer.clone();
        runtime.spawn(async move {
            // 알릴 곳이 없다. 멈추지 못했으면 다음 문장이 세션이 잠긴 것을 보고 알린다.
            let _ = tokio::time::timeout(CANCEL_TIMEOUT, killer.stop(&query, || true)).await;
        });
    }
}
