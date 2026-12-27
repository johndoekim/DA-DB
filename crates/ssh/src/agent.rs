//! 이 PC의 SSH 에이전트에 등록된 키로 로그인한다(#183).
//!
//! Windows에서는 OpenSSH 에이전트와 Pageant를 차례로 보고, 그 밖에서는 `SSH_AUTH_SOCK`의 소켓을 쓴다. 서명은
//! 에이전트가 하고 개인 키는 이 앱에 오지 않는다. SSH 인증서는 내밀지 않는다.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use dadb_core::{AgentProblem, SshFailure};
use russh::client::AuthResult;
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::{Error, PublicKey};
use russh::{AgentAuthError, MethodKind, MethodSet};

use crate::login::{Session, auth_interrupted, rejected, rsa_hash};

/// 에이전트로 인증하는 동안의 시간 제한. 다른 방식은 [`LOGIN_TIMEOUT`](crate::LOGIN_TIMEOUT)에 든다.
pub const AGENT_TIMEOUT: Duration = Duration::from_secs(60);

type Client = AgentClient<Box<dyn AgentStream + Send + Unpin>>;

/// Windows의 OpenSSH 에이전트가 여는 파이프.
#[cfg(windows)]
const OPENSSH_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";

/// 에이전트를 찾는 곳.
#[derive(Debug, Clone)]
pub(crate) struct AgentPlaces {
    /// OpenSSH 에이전트의 파이프나 소켓. 알 수 없으면 `None`이다.
    pub openssh: Option<PathBuf>,
    /// Pageant도 본다(Windows).
    pub pageant: bool,
    /// 로그인을 기다리는 시간. 에이전트의 확인 창이나 보안 키는 사람을 기다린다.
    pub wait: Duration,
}

impl AgentPlaces {
    /// 이 PC의 에이전트.
    #[cfg(windows)]
    pub(crate) fn of_this_pc() -> Self {
        Self {
            openssh: Some(OPENSSH_PIPE.into()),
            pageant: true,
            wait: AGENT_TIMEOUT,
        }
    }

    /// 이 PC의 에이전트.
    #[cfg(not(windows))]
    pub(crate) fn of_this_pc() -> Self {
        Self {
            openssh: std::env::var_os("SSH_AUTH_SOCK").map(PathBuf::from),
            pageant: false,
            wait: AGENT_TIMEOUT,
        }
    }
}

/// 앞 로그인에서 통한 키. 다음 로그인은 이 키를 먼저 내밀어 거절을 남기지 않는다.
#[derive(Debug, Default)]
pub(crate) struct AcceptedKey(Mutex<Option<PublicKey>>);

impl AcceptedKey {
    fn is(&self, key: &PublicKey) -> bool {
        let accepted = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        accepted
            .as_ref()
            .is_some_and(|accepted| same(accepted, key))
    }

    fn remember(&self, key: PublicKey) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(key);
    }
}

/// 에이전트의 키를 하나씩 내밀어 로그인한다. 서버가 받겠다고 한 키에만 서명을 청한다.
pub(crate) async fn login(
    session: &mut Session,
    user: &str,
    places: &AgentPlaces,
    accepted: &AcceptedKey,
) -> Result<(), SshFailure> {
    let (mut agents, mut keys) = connect(places).await.map_err(SshFailure::Agent)?;
    // 통한 키가 앞에 오고 나머지는 에이전트의 순서대로다.
    keys.sort_by_key(|(_, key)| !accepted.is(key));
    let mut refused_by_agent = None;
    let mut methods = MethodSet::empty();
    for (offered, (agent, key)) in (1..).zip(keys) {
        let hash = rsa_hash(session, key.algorithm()).await?;
        let result = session
            .authenticate_publickey_with(user, key.clone(), hash, &mut agents[agent])
            .await;
        match result {
            Ok(AuthResult::Success) => {
                accepted.remember(key);
                return Ok(());
            }
            Ok(AuthResult::Failure {
                partial_success: true,
                ..
            }) => return Err(SshFailure::MoreStepsRequired),
            Ok(AuthResult::Failure { .. }) if session.is_closed() && offered > 1 => {
                return Err(SshFailure::Agent(AgentProblem::TooManyKeys { offered }));
            }
            Ok(AuthResult::Failure {
                remaining_methods, ..
            }) => {
                let go_on = remaining_methods.contains(&MethodKind::PublicKey);
                methods = remaining_methods;
                if !go_on {
                    break;
                }
            }
            Err(AgentAuthError::Send(err)) => return Err(auth_interrupted(&err)),
            // 사용자가 확인 창에서 거절했거나 키가 그사이 없어졌다. 다음 키를 내민다.
            Err(AgentAuthError::Key(err)) => refused_by_agent = Some(err.to_string()),
        }
    }
    Err(match refused_by_agent {
        // 서버가 받겠다고 한 키에 서명하지 못했다. "서버가 거절했다"보다 가까운 까닭이다.
        Some(reason) => SshFailure::Agent(AgentProblem::Failed(reason)),
        None => rejected(session, &methods),
    })
}

/// 실행 중인 에이전트들과, 에이전트의 자리를 붙인 키들. 같은 키는 앞의 에이전트 것만 남긴다.
async fn connect(
    places: &AgentPlaces,
) -> Result<(Vec<Client>, Vec<(usize, PublicKey)>), AgentProblem> {
    let mut agents = Vec::new();
    let mut keys: Vec<(usize, PublicKey)> = Vec::new();
    let mut problem = AgentProblem::NotRunning;
    for found in open_all(places).await {
        let listed = match found {
            Ok(mut agent) => match agent.request_identities().await {
                Ok(listed) => {
                    agents.push(agent);
                    listed
                }
                Err(err) => {
                    problem = AgentProblem::Failed(err.to_string());
                    continue;
                }
            },
            Err(err) if is_absent(&err) => continue,
            Err(err) => {
                problem = AgentProblem::Failed(err.to_string());
                continue;
            }
        };
        for identity in listed {
            if let AgentIdentity::PublicKey { key, .. } = identity
                && !keys.iter().any(|(_, known)| same(known, &key))
            {
                keys.push((agents.len() - 1, key));
            }
        }
    }
    if !keys.is_empty() {
        Ok((agents, keys))
    } else if agents.is_empty() {
        Err(problem)
    } else {
        Err(AgentProblem::NoKeys)
    }
}

fn same(one: &PublicKey, other: &PublicKey) -> bool {
    one.key_data() == other.key_data()
}

#[cfg(windows)]
async fn open_all(places: &AgentPlaces) -> Vec<Result<Client, Error>> {
    let mut found = Vec::new();
    if let Some(pipe) = &places.openssh {
        let agent = AgentClient::connect_named_pipe(pipe).await;
        found.push(agent.map(AgentClient::dynamic));
    }
    if places.pageant {
        let agent = AgentClient::connect_pageant().await;
        // 없는 것과 닿지 못한 것을 `pageant`의 에러로는 가릴 수 없다. 없는 것으로 본다.
        found.extend(agent.map(AgentClient::dynamic).ok().map(Ok));
    }
    found
}

#[cfg(not(windows))]
async fn open_all(places: &AgentPlaces) -> Vec<Result<Client, Error>> {
    let Some(socket) = &places.openssh else {
        return Vec::new();
    };
    let agent = AgentClient::connect_uds(socket).await;
    vec![agent.map(AgentClient::dynamic)]
}

/// 에이전트가 실행 중이 아니라는 에러인지. 소켓 파일만 남은 것도 그렇다.
fn is_absent(err: &Error) -> bool {
    use std::io::ErrorKind::{ConnectionRefused, NotFound};

    matches!(err, Error::IO(err) if matches!(err.kind(), NotFound | ConnectionRefused))
}
