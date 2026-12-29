//! DB 서버까지 가는 SSH 터널과 프록시. core는 그 구현을 모르고, 터널이 주는 바이트 스트림만 안다.

use std::fmt;
use std::path::PathBuf;

use tokio::io::{AsyncRead, AsyncWrite};

use crate::connection::Password;
use crate::error::BoxError;
use crate::proxy::{ProxyConfig, ProxyFailure};
use crate::{tr, tr_format};

/// DB에 바로 닿지 않는 연결이 거치는 길. 드라이버에는 어느 것이나 [`Tunnel`]로 넘긴다.
#[derive(Debug, Clone)]
pub enum TunnelConfig {
    /// SOCKS5 프록시만 거친다(#184).
    Proxy(ProxyConfig),
    /// SSH 서버를 거친다.
    Ssh(SshConfig),
}

/// 터널이 지나는 SSH 서버들. DB에는 마지막 서버([`SshConfig::server`])가 닿는다.
#[derive(Debug, Clone)]
pub struct SshConfig {
    /// 첫 SSH 서버에 닿을 때 거칠 프록시(#184). 없으면 바로 간다.
    pub proxy: Option<ProxyConfig>,
    /// `server`에 닿기 전에 차례로 거칠 점프 서버(#183). 없으면 바로 간다.
    pub jumps: Vec<SshServer>,
    /// DB로 포트를 이어 주는 서버.
    pub server: SshServer,
}

/// SSH 서버 하나의 주소와 계정.
#[derive(Debug, Clone)]
pub struct SshServer {
    /// 호스트 이름이나 IP 주소.
    pub host: String,
    /// 포트.
    pub port: u16,
    /// 사용자 이름.
    pub user: String,
    /// 인증 방식과 비밀값.
    pub auth: SshAuth,
}

/// SSH 인증 방식. `Debug`에 비밀값은 나오지 않는다([`Password`]가 가린다).
#[derive(Debug, Clone)]
pub enum SshAuth {
    /// 비밀번호.
    Password(Password),
    /// 개인 키 파일.
    KeyFile {
        /// 키 파일 경로.
        path: PathBuf,
        /// 키 암호. 빈 값이면 암호 없는 키다.
        passphrase: Password,
    },
    /// 이 PC의 SSH 에이전트에 등록된 키(#183).
    Agent,
}

/// SSH 서버가 내민 호스트 키. 모두 공개 정보다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostKey {
    /// 연결하려던 호스트.
    pub host: String,
    /// 연결하려던 포트.
    pub port: u16,
    /// 화면에 보일 키 종류(예: `ED25519`).
    pub key_type: String,
    /// 지문(`SHA256:…`). `ssh-keygen -l`이 보이는 것과 같다.
    pub fingerprint: String,
    /// 공개 키 한 줄(`ssh-ed25519 AAAA…`). `known_hosts`에 쓰는 모양이다.
    pub openssh: String,
}

/// SSH 터널을 열지 못했거나 터널로 DB에 닿지 못한 까닭. 화면이 다르게 안내하는 단위로 나눈다.
///
/// 비밀값은 담지 않는다. 호스트, 키 파일 경로, 지문은 공개 정보라 화면에 보여도 된다.
#[derive(Debug, thiserror::Error)]
pub enum SshFailure {
    /// SSH 서버에 닿지 못했다(주소, 포트, 시간 초과).
    #[error("{}", tr_format!(
        "SSH 서버에 연결하지 못했습니다: {0}",
        "Could not connect to the SSH server: {0}",
        .0
    ))]
    Unreachable(#[source] BoxError),
    /// 처음 보는 호스트 키다. 사용자가 믿겠다고 하면 저장하고 다시 연결한다.
    #[error("{}", tr!("처음 보는 SSH 서버입니다", "This SSH server is not known yet"))]
    UnknownHostKey(Box<HostKey>),
    /// 저장된 호스트 키와 다르다. 중간자일 수 있어 연결하지 않는다.
    #[error("{}", tr!(
        "SSH 서버의 호스트 키가 바뀌었습니다",
        "The host key of the SSH server has changed"
    ))]
    HostKeyChanged {
        /// 서버가 내민 키.
        key: Box<HostKey>,
        /// 다른 키가 저장된 파일.
        file: PathBuf,
        /// 그 파일의 줄 번호(1부터).
        line: usize,
    },
    /// 서버가 내민 키가 `known_hosts`에서 철회(`@revoked`)된 키다. 묻지 않고 연결하지 않는다.
    #[error("{}", tr!(
        "SSH 서버의 호스트 키가 철회되었습니다",
        "The host key of the SSH server has been revoked"
    ))]
    RevokedHostKey(Box<HostKey>),
    /// 서버가 인증을 거절했다.
    #[error("{}", tr!(
        "SSH 서버가 인증을 거절했습니다",
        "The SSH server rejected the authentication"
    ))]
    AuthRejected {
        /// 서버가 받는 방식 이름(`publickey`, `password` 등). 알 수 없으면 비어 있다.
        accepted: Vec<String>,
    },
    /// 서버가 이 앱이 지원하지 않는 추가 인증(OTP 등)을 요구했다.
    #[error("{}", tr!(
        "SSH 서버가 추가 인증을 요구했습니다",
        "The SSH server asked for additional authentication"
    ))]
    MoreStepsRequired,
    /// 개인 키 파일을 쓸 수 없다.
    #[error("{}", tr!("SSH 키 파일을 쓸 수 없습니다", "The SSH key file cannot be used"))]
    KeyFile {
        /// 키 파일 경로.
        path: PathBuf,
        /// 까닭.
        problem: KeyFileProblem,
    },
    /// SSH 에이전트의 키로 로그인하지 못했다. 서버가 키를 모두 거절한 것은 [`SshFailure::AuthRejected`]다.
    #[error("{}", tr!(
        "SSH 에이전트를 쓸 수 없습니다",
        "The SSH agent cannot be used"
    ))]
    Agent(AgentProblem),
    /// 점프 서버에서 난 실패다. 호스트 키의 실패는 서버의 주소를 이미 담아 감싸지 않는다.
    #[error("{}", tr_format!(
        "점프 서버 {host}:{port}: {failure}",
        "Jump server {host}:{port}: {failure}"
    ))]
    AtJump {
        /// 점프 서버의 호스트.
        host: String,
        /// 점프 서버의 포트.
        port: u16,
        /// 그 서버에서 난 실패. [`SshFailure::TargetUnreachable`]이면 그 서버에서 다음 서버에 닿지 못한 것이다.
        failure: Box<SshFailure>,
    },
    /// DB나 첫 SSH 서버로 가는 프록시에서 막혔다(#184). 닿으려던 주소는 [`ProxyFailure`]가 담는다.
    #[error("{0}")]
    Proxy(#[source] ProxyFailure),
    /// 서버가 포트 포워딩을 막았다.
    #[error("{}", tr!(
        "SSH 서버가 포트 포워딩을 막았습니다",
        "The SSH server does not allow port forwarding"
    ))]
    ForwardingRefused,
    /// SSH 서버에서 DB 서버에 닿지 못했다.
    #[error("{}", tr_format!(
        "SSH 서버에서 {host}:{port}에 연결하지 못했습니다",
        "The SSH server could not connect to {host}:{port}"
    ))]
    TargetUnreachable {
        /// DB 호스트(SSH 서버에서 본 주소).
        host: String,
        /// DB 포트.
        port: u16,
    },
    /// 열려 있던 터널이 끊겼다. 문구는 까닭까지 담고 "SSH 터널이 끊겼다"로 시작한다.
    #[error("{0}")]
    Lost(String),
    /// 그 밖의 실패(함께 쓰는 알고리즘이 없음 등).
    #[error("{}", tr_format!("SSH 연결에 실패했습니다: {0}", "The SSH connection failed: {0}", .0))]
    Other(#[source] BoxError),
}

/// 개인 키 파일을 쓸 수 없는 까닭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyFileProblem {
    /// 파일을 읽지 못했다. 까닭을 담는다.
    Unreadable(String),
    /// 지원하는 개인 키 형식이 아니다.
    BadFormat,
    /// 암호가 있는 키인데 암호를 받지 않았다.
    PassphraseNeeded,
    /// 암호가 틀렸다.
    WrongPassphrase,
}

/// SSH 에이전트의 키로 로그인하지 못한 까닭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentProblem {
    /// 실행 중인 에이전트가 없다.
    NotRunning,
    /// 에이전트에 등록된 키가 없다.
    NoKeys,
    /// 맞는 키를 찾기 전에 서버가 연결을 끊었다. 서버는 거절한 키의 수를 센다.
    TooManyKeys {
        /// 서버에 내민 키의 수.
        offered: usize,
    },
    /// 에이전트가 시간 안에 답하지 않았다(확인 창이나 보안 키를 기다리는 경우).
    NoAnswer,
    /// 그 밖의 까닭(접근 거부, 서명 거절 등). 비밀값을 담지 않는다.
    Failed(String),
}

/// 터널을 지나는 바이트 스트림. 드라이버가 TCP 연결 대신 쓴다.
pub trait TunnelStream: AsyncRead + AsyncWrite + Send + Unpin {}

impl<T: AsyncRead + AsyncWrite + Send + Unpin> TunnelStream for T {}

/// 열린 SSH 터널이나 프록시. 연결 하나(에디터나 트리)의 본 연결과 취소 연결을 연다.
///
/// 구현은 본 연결의 결과를 받다 멈춘 동안에도 취소 연결이 열리게 해야 한다. tokio 런타임 안에서 부른다.
#[async_trait::async_trait]
pub trait Tunnel: Send + Sync {
    /// 본 연결을 연다. `host`와 `port`는 SSH 서버나 프록시에서 본 주소이고, 이름도 그쪽이 찾는다.
    ///
    /// # Errors
    ///
    /// SSH 서버가 포워딩을 막았거나 DB에 닿지 못했거나 터널이 끊겼으면 [`SshFailure`]. 프록시에서 막혔으면
    /// [`SshFailure::Proxy`].
    async fn connect(&self, host: &str, port: u16) -> Result<Box<dyn TunnelStream>, SshFailure>;

    /// 취소 연결을 연다. 본 연결이 막혀 있어도 열린다.
    ///
    /// # Errors
    ///
    /// [`Tunnel::connect`]와 같다.
    async fn connect_cancel(
        &self,
        host: &str,
        port: u16,
    ) -> Result<Box<dyn TunnelStream>, SshFailure>;

    /// 터널이 끊겼으면 그 까닭. "SSH 터널이 끊겼다"로 시작한다. 드라이버의 에러에는 터널의 사정이 나오지 않아
    /// 화면이 이것으로 원인을 바꿔 보인다. 프록시는 연결마다 따로 닿아 끊길 터널이 없으므로 늘 `None`이다.
    fn lost(&self) -> Option<String>;
}

impl fmt::Debug for dyn Tunnel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Tunnel")
    }
}

#[cfg(test)]
mod tests {
    use super::{AgentProblem, SshAuth, SshConfig, SshFailure, SshServer, Tunnel};
    use crate::connection::Password;

    #[test]
    fn ssh_config_debug_hides_secrets() {
        for auth in [
            SshAuth::Password(Password::new("s3cr3t-ssh")),
            SshAuth::KeyFile {
                path: "id_ed25519".into(),
                passphrase: Password::new("s3cr3t-ssh"),
            },
        ] {
            let server = SshServer {
                host: "bastion".into(),
                port: 22,
                user: "dev".into(),
                auth,
            };
            let shown = format!(
                "{:?}",
                SshConfig {
                    proxy: None,
                    jumps: vec![server.clone()],
                    server,
                }
            );

            assert!(!shown.contains("s3cr3t-ssh"), "{shown}");
            assert!(shown.contains("bastion"), "{shown}");
        }
    }

    #[test]
    fn lost_shows_its_reason_as_is() {
        let lost = SshFailure::Lost("SSH 터널이 끊겼습니다: 응답이 없습니다".into());

        assert_eq!(lost.to_string(), "SSH 터널이 끊겼습니다: 응답이 없습니다");
    }

    #[test]
    fn failure_at_a_jump_names_the_jump() {
        let failure = SshFailure::AtJump {
            host: "bastion".into(),
            port: 2222,
            failure: Box::new(SshFailure::Agent(AgentProblem::NoKeys)),
        };

        assert_eq!(
            failure.to_string(),
            "점프 서버 bastion:2222: SSH 에이전트를 쓸 수 없습니다"
        );
    }

    /// dyn으로 쓸 수 있는지와 작업 사이에 넘길 수 있는지를 컴파일러가 확인한다.
    #[test]
    fn tunnel_objects_are_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}

        assert_send_sync::<std::sync::Arc<dyn Tunnel>>();
    }
}
