//! SSH 터널. SSH 서버에 로그인하고 포트 포워딩 채널(`direct-tcpip`)을 바이트 스트림으로 내준다. SSH 없이 SOCKS5 프록시만
//! 거치는 길([`through_proxy`], #184)도 여기에 있다. SSH 서버에 닿을 때도 같은 프록시 코드를 쓴다.
//!
//! **SSH 세션을 둘 연다.** `russh`는 받은 데이터를 앱이 가져가기 전에 SSH 창을 다시 채운다. 큰 결과를 받다 멈추면
//! 채널 버퍼가 차고 세션 전체가 멈춰, 같은 세션의 다른 채널(트리, 취소)도 막힌다. 그래서 에디터 연결만 데이터
//! 세션을 쓰고 트리 연결과 취소는 제어 세션을 쓴다. 멈춘 데이터 세션이 서버에서 끊기지 않게 하는 일은 `receive`
//! 모듈에 있다.
//!
//! 점프 서버를 거치면(#183) 두 세션이 저마다 점프 서버에도 따로 로그인한다. 나눠 쓰면 멈춘 데이터가 점프 서버의 세션을
//! 막아 취소가 나가지 못할 수 있다.
//!
//! tokio 런타임 안에서 쓴다. `russh` 타입은 밖으로 드러내지 않는다.

mod agent;
#[cfg(test)]
mod agent_tests;
#[cfg(test)]
mod jump_tests;
mod key_file;
mod known_hosts;
mod link;
mod login;
mod proxy;
mod receive;
mod socks;
#[cfg(test)]
mod socks_tests;
mod stream;
#[cfg(test)]
mod test_agent;
#[cfg(test)]
mod test_proxy;
#[cfg(test)]
mod test_server;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Weak};
use std::time::Duration;

use dadb_core::{SshConfig, SshFailure, Tunnel, TunnelStream, tr};
use russh::Disconnect;
use tokio::sync::{oneshot, watch};
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::timeout;

pub use agent::AGENT_TIMEOUT;
pub use known_hosts::KnownHostsFile;
pub use login::LOGIN_TIMEOUT;
pub use proxy::through_proxy;

use crate::agent::AgentPlaces;
use crate::link::Link;
use crate::login::{Login, Role, Server, Session, forward_failure};

/// 세션이 닫힌 것을 먼저 보고 끊긴 까닭을 기다리는 시간. 까닭은 세션이 끝나며 곧 온다.
const REASON_WAIT: Duration = Duration::from_secs(1);

/// SSH 서버에 로그인해 터널을 연다. 첫 로그인을 마치면 돌아오고, 두 번째 로그인은 뒤에서 한다
/// ([`SshTunnel::ready`]). 첫 로그인이 실패하면 두 번째는 하지 않아 서버에 실패가 한 번만 남는다.
///
/// # Errors
///
/// 키 파일을 읽지 못하거나, 에이전트를 쓸 수 없거나, 서버에 닿지 못하거나, 호스트 키를 믿을 수 없거나, 인증이 거절되면
/// [`SshFailure`]. 점프 서버에서 난 것은 [`SshFailure::AtJump`]로 감싼다. 첫 서버로 가는 프록시에서 막혔으면
/// [`SshFailure::Proxy`]다.
pub async fn open(
    config: SshConfig,
    known_hosts: Vec<KnownHostsFile>,
) -> Result<SshTunnel, SshFailure> {
    open_with(config, known_hosts, AgentPlaces::of_this_pc()).await
}

/// 에이전트를 `agents`에서 찾는 [`open`]. 시험은 이 PC의 에이전트를 쓰지 않는다.
async fn open_with(
    config: SshConfig,
    known_hosts: Vec<KnownHostsFile>,
    agents: AgentPlaces,
) -> Result<SshTunnel, SshFailure> {
    // 키 파일의 문제는 어느 서버에도 닿기 전에 알린다.
    let mut jumps = Vec::with_capacity(config.jumps.len());
    for jump in config.jumps {
        jumps.push(Server::prepare(jump, Role::Jump).await?);
    }
    let link = Link::new();
    let login = Login {
        proxy: config.proxy,
        jumps,
        server: Server::prepare(config.server, Role::Target).await?,
        known_hosts: known_hosts.into(),
        link: Arc::clone(&link),
        agents,
    };
    let data = Arc::new(login.run().await?);
    let (control_ready, control) = watch::channel(None);
    // 비밀값은 이 작업이 끝나면 버려진다.
    let second = tokio::spawn(async move {
        let session = login.run().await?;
        control_ready.send_replace(Some(Arc::new(session)));
        Ok(())
    });
    let closer = tokio::spawn(close_both(
        Arc::clone(&link),
        Arc::clone(&data),
        control.clone(),
    ))
    .abort_handle();
    Ok(SshTunnel {
        core: Arc::new(TunnelCore {
            link,
            data,
            control,
            closer,
        }),
        second: SecondLogin(second),
    })
}

/// 어느 세션이든 끊기면 둘 다 닫는다. 취소할 수 없는 연결이나 반쪽만 남은 연결을 남기지 않는다.
async fn close_both(
    link: Arc<Link>,
    data: Arc<Session>,
    control: watch::Receiver<Option<Arc<Session>>>,
) {
    link.lost().await;
    let control = control.borrow().clone();
    for session in std::iter::once(data).chain(control) {
        // 이미 끝난 세션이면 실패한다.
        let _ = session.disconnect(Disconnect::ByApplication, "", "").await;
    }
}

/// 세션 둘과 그 상태. 터널을 쓰는 곳(길, 스트림)이 모두 없어지면 버려지고 세션이 닫힌다.
pub(crate) struct TunnelCore {
    pub(crate) link: Arc<Link>,
    data: Arc<Session>,
    control: watch::Receiver<Option<Arc<Session>>>,
    closer: AbortHandle,
}

impl Drop for TunnelCore {
    fn drop(&mut self) {
        self.link.close();
        self.closer.abort();
    }
}

/// 두 번째 로그인 작업. 버리면 멈춘다.
struct SecondLogin(JoinHandle<Result<(), SshFailure>>);

impl Drop for SecondLogin {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// 연 터널. 길([`SshTunnel::editor`], [`SshTunnel::tree`])을 꺼내고 [`SshTunnel::ready`]를 기다린다.
pub struct SshTunnel {
    core: Arc<TunnelCore>,
    second: SecondLogin,
}

impl SshTunnel {
    /// 에디터 연결의 길. 본 연결은 데이터 세션, 취소는 제어 세션으로 간다.
    #[must_use]
    pub fn editor(&self) -> Arc<dyn Tunnel> {
        self.path(Lane::Data)
    }

    /// 트리 연결의 길. 모두 제어 세션으로 간다.
    #[must_use]
    pub fn tree(&self) -> Arc<dyn Tunnel> {
        self.path(Lane::Control)
    }

    fn path(&self, main: Lane) -> Arc<dyn Tunnel> {
        Arc::new(Path {
            core: Arc::clone(&self.core),
            main,
        })
    }

    /// 두 번째 로그인을 기다린다. 실패하면 취소할 수 없으므로 이 터널을 쓰지 않는다.
    ///
    /// # Errors
    ///
    /// 두 번째 로그인이 실패했거나 그사이 터널이 끊겼으면 [`SshFailure`].
    pub async fn ready(mut self) -> Result<(), SshFailure> {
        (&mut self.second.0)
            .await
            .map_err(|err| SshFailure::Other(Box::new(err)))??;
        match self.core.link.reason() {
            Some(reason) => Err(SshFailure::Lost(reason.to_string())),
            None => Ok(()),
        }
    }
}

/// 본 연결이 쓰는 세션.
#[derive(Debug, Clone, Copy)]
enum Lane {
    Data,
    Control,
}

/// 연결 하나(에디터나 트리)가 쓰는 길.
struct Path {
    core: Arc<TunnelCore>,
    main: Lane,
}

#[async_trait::async_trait]
impl Tunnel for Path {
    async fn connect(&self, host: &str, port: u16) -> Result<Box<dyn TunnelStream>, SshFailure> {
        open_stream(&self.core, self.main, host, port).await
    }

    async fn connect_cancel(
        &self,
        host: &str,
        port: u16,
    ) -> Result<Box<dyn TunnelStream>, SshFailure> {
        open_stream(&self.core, Lane::Control, host, port).await
    }

    fn lost(&self) -> Option<String> {
        self.core.link.reason().map(|reason| reason.to_string())
    }
}

async fn open_stream(
    core: &Arc<TunnelCore>,
    lane: Lane,
    host: &str,
    port: u16,
) -> Result<Box<dyn TunnelStream>, SshFailure> {
    let session = match lane {
        Lane::Data => Arc::clone(&core.data),
        Lane::Control => control_session(core).await?,
    };
    let (mut reply, opened) = oneshot::channel();
    let (task_core, target) = (Arc::downgrade(core), host.to_owned());
    // 기다리던 쪽이 도중에 버려도(연결 시간 초과) 여는 일은 끝까지 한다. 늦게 열린 채널을 스트림으로 만들어 버려야
    // 서버 쪽 DB 연결이 닫힌다. 작업은 터널을 약하게 든다. 강하게 들면 버린 작업 둘이 서로를 터널을 쓰는 곳으로 세어
    // 세션이 남는다.
    tokio::spawn(async move {
        tokio::select! {
            channel = session.channel_open_direct_tcpip(target, u32::from(port), "127.0.0.1", 0) => {
                let Some(task_core) = task_core.upgrade() else {
                    // 터널을 쓰는 곳이 모두 없어졌다. 세션과 함께 닫히지만 채널부터 닫는다.
                    if let Ok(channel) = channel {
                        let _ = channel.close().await;
                    }
                    return;
                };
                let stream = channel.map(|channel| stream::start(channel, Arc::clone(&session), task_core));
                // 받을 쪽이 없으면 스트림이 여기서 버려진다.
                let _ = reply.send(stream);
            }
            () = unused(&mut reply, &task_core) => {}
        }
    });
    match opened.await {
        Ok(Ok(stream)) => Ok(Box::new(stream)),
        Ok(Err(err)) => Err(open_failure(err, &core.link, host, port).await),
        Err(_) => Err(SshFailure::Other(
            tr!(
                "채널을 여는 작업이 중단되었습니다",
                "Opening the channel was interrupted"
            )
            .into(),
        )),
    }
}

/// 채널을 기다리는 쪽도 터널을 쓰는 곳도 없으면 돌아온다. SSH 서버가 DB에 닿으려고 오래 기다리는 동안 세션을 열어
/// 두지 않는다.
async fn unused<T>(reply: &mut oneshot::Sender<T>, core: &Weak<TunnelCore>) {
    reply.closed().await;
    while core.strong_count() > 0 {
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// 제어 세션. 두 번째 로그인이 끝나기 전이면 기다린다.
async fn control_session(core: &TunnelCore) -> Result<Arc<Session>, SshFailure> {
    let mut control = core.control.clone();
    let session = control.wait_for(Option::is_some).await;
    session
        .ok()
        .and_then(|session| session.clone())
        .ok_or_else(|| {
            SshFailure::Other(
                tr!(
                    "두 번째 SSH 로그인에 실패했습니다",
                    "The second SSH login failed"
                )
                .into(),
            )
        })
}

async fn open_failure(err: russh::Error, link: &Link, host: &str, port: u16) -> SshFailure {
    match err {
        // 세션이 끝났다. 보낼 곳이 먼저 닫히고 까닭이 곧 온다.
        russh::Error::SendError | russh::Error::Disconnect | russh::Error::RecvError => {
            match timeout(REASON_WAIT, link.lost()).await {
                Ok(reason) => SshFailure::Lost(reason.to_string()),
                Err(_) => SshFailure::Other(Box::new(err)),
            }
        }
        err => forward_failure(err, host, port),
    }
}
