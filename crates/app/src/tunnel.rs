//! SSH 터널을 여는 쪽과 그 실패를 화면에 보일 문장.
//!
//! 여는 일은 [`TunnelOpener`] 뒤에 둔다. 앱은 [`SshOpener`](`dadb-ssh`)를 쓰고, 화면 테스트는 가짜를 쓴다.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use dadb_config::{read_known_hosts, user_known_hosts};
use dadb_core::{
    AgentProblem, ConnectionConfig, HostKey, KeyFileProblem, QueryError, Route, SshConfig,
    SshFailure, Target, Tunnel, tr, tr_format,
};
use dadb_ssh::KnownHostsFile;

/// 지금 연결이 DB까지 가는 길. 상태 줄에 보인다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectPath {
    /// 바로 연결했다.
    Direct,
    /// SSH 터널을 거친다.
    Ssh,
}

/// SSH 터널을 여는 쪽.
#[async_trait::async_trait]
pub trait TunnelOpener: Send + Sync {
    /// SSH 서버에 로그인한다. tokio 런타임 안에서 부른다.
    async fn open(&self, config: SshConfig) -> Result<OpenedTunnel, SshFailure>;
}

/// 첫 로그인을 마친 터널.
pub struct OpenedTunnel {
    /// 에디터 연결의 길.
    pub editor: Arc<dyn Tunnel>,
    /// 트리 연결의 길.
    pub tree: Arc<dyn Tunnel>,
    /// 두 번째 로그인. 끝나야 취소할 수 있다.
    pub ready: Pin<Box<dyn Future<Output = Result<(), SshFailure>> + Send>>,
}

/// 연결할 때 열 터널.
#[derive(Clone)]
pub struct TunnelRequest {
    pub opener: Arc<dyn TunnelOpener>,
    pub config: SshConfig,
}

/// 실제 SSH로 여는 쪽. 호스트 키는 설정 폴더와 `~/.ssh`의 `known_hosts`로 확인한다.
pub struct SshOpener {
    pub config_dir: Option<PathBuf>,
}

#[async_trait::async_trait]
impl TunnelOpener for SshOpener {
    async fn open(&self, config: SshConfig) -> Result<OpenedTunnel, SshFailure> {
        let dir = self.config_dir.clone();
        let files = tokio::task::spawn_blocking(move || match dir {
            Some(dir) => read_known_hosts(&dir, user_known_hosts().as_deref()),
            // 설정 폴더가 없으면 저장된 연결도 없다.
            None => Ok(Vec::new()),
        })
        .await
        .map_err(|err| SshFailure::Other(Box::new(err)))?
        .map_err(|err| SshFailure::Other(Box::new(err)))?;
        let known_hosts = files
            .into_iter()
            .map(|(path, text)| KnownHostsFile { path, text })
            .collect();
        let tunnel = dadb_ssh::open(config, known_hosts).await?;
        Ok(OpenedTunnel {
            editor: tunnel.editor(),
            tree: tunnel.tree(),
            ready: Box::pin(tunnel.ready()),
        })
    }
}

/// 연결 설정이 `tunnel`로 가게 한다. 파일 대상은 길이 없다.
pub fn route_through(config: &mut ConnectionConfig, tunnel: &Arc<dyn Tunnel>) {
    if let Target::Network(network) = &mut config.target {
        network.route = Route::Tunnel(Arc::clone(tunnel));
    }
}

/// 연결 끊김이 터널 때문이면 원인을 터널의 까닭으로 바꾼다. 드라이버는 "연결이 닫혔다"까지만 안다.
pub fn explain_lost(error: QueryError, tunnel: Option<&dyn Tunnel>) -> QueryError {
    match (error, tunnel.and_then(Tunnel::lost)) {
        (QueryError::ConnectionLost(_), Some(reason)) => {
            QueryError::ConnectionLost(Box::new(SshFailure::Lost(reason)))
        }
        (error, _) => error,
    }
}

/// 터널 실패를 사용자가 할 일과 함께 보일 문장으로 바꾼다.
pub fn ssh_failure_text(failure: &SshFailure) -> String {
    match failure {
        SshFailure::AtJump {
            host,
            port,
            failure,
        } => jump_failure_text(host, *port, failure),
        SshFailure::Agent(problem) => agent_problem_text(problem),
        SshFailure::Unreachable(source) => {
            tr_format!(
                "SSH 서버에 연결하지 못했습니다: {source}. SSH 호스트와 포트를 확인하세요",
                "Could not connect to the SSH server: {source}. Check the SSH host and port"
            )
        }
        SshFailure::UnknownHostKey(key) => tr_format!(
            "처음 보는 SSH 서버입니다({}:{}). 호스트 키를 확인한 뒤 연결하세요",
            "This SSH server is unknown ({}:{}). Verify its host key before you connect",
            key.host,
            key.port
        ),
        SshFailure::HostKeyChanged { key, file, line } => {
            let HostKey {
                host,
                port,
                key_type,
                fingerprint,
                ..
            } = &**key;
            let file = file.display();
            tr_format!(
                "SSH 서버({host}:{port})의 호스트 키가 저장된 것과 다릅니다(지금 {key_type} \
                 {fingerprint}). 가로채기일 수 있습니다. 서버를 다시 설치했는지 관리자에게 \
                 확인하고, 맞으면 {file}의 {line}번째 줄을 지우고 다시 연결하세요",
                "The host key of the SSH server ({host}:{port}) differs from the saved one (now \
                 {key_type} {fingerprint}). Someone may be intercepting the connection. Ask the \
                 administrator whether the server was reinstalled. If it was, delete line {line} \
                 of {file} and connect again"
            )
        }
        SshFailure::RevokedHostKey(key) => tr_format!(
            "SSH 서버({}:{})의 호스트 키가 known_hosts에서 철회(@revoked)되어 연결하지 \
             않았습니다(지문 {}). {}",
            "Did not connect because the host key of the SSH server ({}:{}) is marked as revoked \
             (@revoked) in known_hosts (fingerprint {}). {}",
            key.host,
            key.port,
            key.fingerprint,
            tr!(
                "가로채기일 수 있습니다. 서버 관리자에게 지금 호스트 키를 확인하세요",
                "Someone may be intercepting the connection. Ask the server administrator for the \
                 current host key"
            )
        ),
        SshFailure::AuthRejected { accepted } if accepted.is_empty() => tr!(
            "SSH 서버가 인증을 거절했습니다. SSH 사용자와 비밀번호(키)를 확인하세요",
            "The SSH server rejected the authentication. Check the SSH user and password (or \
                 key)"
        )
        .to_owned(),
        SshFailure::AuthRejected { accepted } => tr_format!(
            "SSH 서버가 인증을 거절했습니다. SSH 사용자와 비밀번호(키)를 확인하세요. 서버가 받는 \
             방식: {}",
            "The SSH server rejected the authentication. Check the SSH user and password (or \
             key). Methods the server accepts: {}",
            accepted.join(", ")
        ),
        SshFailure::MoreStepsRequired => tr!(
            "SSH 서버가 추가 인증(OTP 등)을 요구합니다. 이 앱은 아직 지원하지 않습니다",
            "The SSH server requires additional authentication (such as OTP). This app does \
                 not support it yet"
        )
        .to_owned(),
        SshFailure::KeyFile { path, problem } => key_file_text(&path.display(), problem),
        SshFailure::ForwardingRefused => tr!(
            "SSH 서버가 포트 포워딩을 막았습니다. SSH 서버의 AllowTcpForwarding과 PermitOpen \
             설정을 확인하세요",
            "The SSH server does not allow port forwarding. Check the AllowTcpForwarding and \
             PermitOpen settings on the SSH server"
        )
        .to_owned(),
        SshFailure::TargetUnreachable { host, port } => tr_format!(
            "SSH 서버에서 {host}:{port}에 연결하지 못했습니다. DB 호스트와 포트를 SSH 서버에서 본 \
             주소로 쓰세요",
            "Could not connect to {host}:{port} from the SSH server. Enter the database host and \
             port as seen from the SSH server"
        ),
        SshFailure::Lost(reason) => reason.clone(),
        SshFailure::Other(source) => tr_format!(
            "SSH 연결에 실패했습니다: {source}",
            "The SSH connection failed: {source}"
        ),
    }
}

/// 점프 서버에서 난 실패.
fn jump_failure_text(host: &str, port: u16, failure: &SshFailure) -> String {
    match failure {
        // 여기서 닿지 못한 곳은 DB가 아니라 다음 SSH 서버다.
        SshFailure::TargetUnreachable {
            host: next,
            port: next_port,
        } => tr_format!(
            "점프 서버 {host}:{port}에서 {next}:{next_port}에 연결하지 못했습니다. 다음 SSH 서버의 \
             호스트와 포트를 이 점프 서버에서 본 주소로 쓰세요",
            "Could not connect to {next}:{next_port} from the jump server {host}:{port}. Enter the \
             host and port of the next SSH server as seen from this jump server"
        ),
        failure => {
            let failure = ssh_failure_text(failure);
            tr_format!(
                "점프 서버 {host}:{port}: {failure}",
                "Jump server {host}:{port}: {failure}"
            )
        }
    }
}

fn agent_problem_text(problem: &AgentProblem) -> String {
    match problem {
        AgentProblem::NotRunning if cfg!(windows) => tr!(
            "실행 중인 SSH 에이전트가 없습니다. Windows의 OpenSSH Authentication Agent 서비스를 \
             시작하고 ssh-add로 키를 등록하거나, Pageant에 키를 추가하세요",
            "No SSH agent is running. Start the OpenSSH Authentication Agent service of Windows \
             and add your key with ssh-add, or add your key to Pageant"
        )
        .to_owned(),
        AgentProblem::NotRunning => tr!(
            "실행 중인 SSH 에이전트가 없습니다. 에이전트를 실행하고 ssh-add로 키를 등록하세요. \
             SSH_AUTH_SOCK 환경 변수로 에이전트를 찾습니다",
            "No SSH agent is running. Start an agent and add your key with ssh-add. The agent is \
             found through the SSH_AUTH_SOCK environment variable"
        )
        .to_owned(),
        AgentProblem::NoKeys => tr!(
            "SSH 에이전트에 등록된 키가 없습니다. ssh-add로 키를 등록하세요",
            "The SSH agent has no keys. Add your key with ssh-add"
        )
        .to_owned(),
        AgentProblem::TooManyKeys { offered } => tr_format!(
            "SSH 에이전트의 키 {offered}개를 확인하는 동안 서버가 연결을 끊었습니다. 쓰지 않는 키를 \
             에이전트에서 빼거나 개인 키 파일로 인증하세요",
            "The server closed the connection while {offered} keys of the SSH agent were being \
             tried. Remove unused keys from the agent, or authenticate with a private key file"
        ),
        AgentProblem::NoAnswer => tr!(
            "SSH 에이전트가 시간 안에 답하지 않았습니다. 에이전트의 확인 창이나 보안 키를 \
             확인하세요",
            "The SSH agent did not answer in time. Check for a confirmation prompt from the agent \
             or for your security key"
        )
        .to_owned(),
        AgentProblem::Failed(reason) => tr_format!(
            "SSH 에이전트를 쓰지 못했습니다: {reason}",
            "Could not use the SSH agent: {reason}"
        ),
    }
}

fn key_file_text(path: &dyn std::fmt::Display, problem: &KeyFileProblem) -> String {
    match problem {
        KeyFileProblem::Unreadable(reason) => {
            tr_format!(
                "SSH 키 파일을 읽지 못했습니다: {path}: {reason}",
                "Could not read the SSH key file: {path}: {reason}"
            )
        }
        KeyFileProblem::BadFormat => {
            tr_format!(
                "지원하는 개인 키 파일이 아닙니다: {path}. 공개 키(.pub)가 아닌 개인 키를 \
                 선택하세요",
                "This is not a supported private key file: {path}. Choose the private key, not \
                 the public key (.pub)"
            )
        }
        KeyFileProblem::PassphraseNeeded => {
            tr_format!(
                "SSH 키에 암호가 있습니다: {path}. 연결 설정에 키 암호를 입력하세요",
                "The SSH key has a passphrase: {path}. Enter the key passphrase in the connection \
                 settings"
            )
        }
        KeyFileProblem::WrongPassphrase => tr_format!(
            "SSH 키 암호가 틀렸습니다: {path}",
            "The SSH key passphrase is wrong: {path}"
        ),
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{
        AgentProblem, KeyFileProblem, Language, QueryError, SshFailure, with_language,
    };

    use super::{explain_lost, ssh_failure_text};
    use crate::fake_tunnel::fake_host_key;

    /// 바뀐 호스트 키의 안내는 영어에서도 무엇이 다르고 무엇을 할지 모두 말한다.
    #[test]
    fn changed_host_key_in_english() {
        let failure = SshFailure::HostKeyChanged {
            key: Box::new(fake_host_key()),
            file: "app/known_hosts".into(),
            line: 3,
        };
        let text = with_language(Language::English, || ssh_failure_text(&failure));
        for part in [
            "bastion.example.com:2222",
            "SHA256:8F9V",
            "Someone may be intercepting the connection",
            "delete line 3 of app/known_hosts",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert!(!text.contains(|c| ('가'..='힣').contains(&c)), "{text}");
    }

    /// 수행계획서 3.7절 표: 갈래마다 사용자가 할 일이 있다.
    #[test]
    fn ssh_failure_texts_tell_what_to_do() {
        let key_file = |problem| SshFailure::KeyFile {
            path: "id_ed25519".into(),
            problem,
        };
        let cases: [(SshFailure, &[&str]); 15] = [
            (
                SshFailure::Unreachable("refused".into()),
                &["refused", "SSH 호스트와 포트"],
            ),
            (
                SshFailure::UnknownHostKey(Box::new(fake_host_key())),
                &["처음 보는 SSH 서버", "bastion.example.com:2222"],
            ),
            (
                SshFailure::HostKeyChanged {
                    key: Box::new(fake_host_key()),
                    file: "app/known_hosts".into(),
                    line: 3,
                },
                &["관리자", "app/known_hosts의 3번째 줄", "SHA256:8F9V"],
            ),
            (
                SshFailure::RevokedHostKey(Box::new(fake_host_key())),
                &[
                    "bastion.example.com:2222",
                    "철회(@revoked)",
                    "SHA256:8F9V",
                    "관리자",
                ],
            ),
            (
                SshFailure::AuthRejected {
                    accepted: Vec::new(),
                },
                &["인증을 거절했습니다"],
            ),
            (
                SshFailure::AuthRejected {
                    accepted: vec!["publickey".into(), "password".into()],
                },
                &["받는 방식: publickey, password"],
            ),
            (SshFailure::MoreStepsRequired, &["추가 인증"]),
            (
                key_file(KeyFileProblem::Unreadable("없는 파일".into())),
                &["id_ed25519", "없는 파일"],
            ),
            (
                key_file(KeyFileProblem::BadFormat),
                &["id_ed25519", "공개 키(.pub)가 아닌"],
            ),
            (
                key_file(KeyFileProblem::PassphraseNeeded),
                &["id_ed25519", "키 암호를 입력하세요"],
            ),
            (
                key_file(KeyFileProblem::WrongPassphrase),
                &["id_ed25519", "암호가 틀렸습니다"],
            ),
            (SshFailure::ForwardingRefused, &["AllowTcpForwarding"]),
            (
                SshFailure::TargetUnreachable {
                    host: "db.internal".into(),
                    port: 5432,
                },
                &["db.internal:5432", "SSH 서버에서 본 주소"],
            ),
            (
                SshFailure::Lost("SSH 터널이 끊겼습니다: 응답이 없습니다".into()),
                &["SSH 터널이 끊겼습니다: 응답이 없습니다"],
            ),
            (
                SshFailure::Other("no common algorithm".into()),
                &["no common algorithm"],
            ),
        ];
        check_texts(cases);
    }

    /// 에이전트의 문제와 점프 서버에서 난 실패(#183).
    #[test]
    fn agent_and_jump_failures_tell_what_to_do() {
        let agent = SshFailure::Agent;
        let at_jump = |failure| SshFailure::AtJump {
            host: "jump.example.com".into(),
            port: 2200,
            failure: Box::new(failure),
        };
        check_texts([
            (agent(AgentProblem::NotRunning), &["실행 중인", "ssh-add"]),
            (agent(AgentProblem::NoKeys), &["등록된 키가 없습니다"]),
            (
                agent(AgentProblem::TooManyKeys { offered: 6 }),
                &["키 6개", "개인 키 파일로"],
            ),
            (agent(AgentProblem::NoAnswer), &["확인 창", "보안 키"]),
            (
                agent(AgentProblem::Failed("접근 거부".into())),
                &["SSH 에이전트를 쓰지", "접근 거부"],
            ),
            (
                at_jump(SshFailure::MoreStepsRequired),
                &["점프 서버 jump.example.com:2200: ", "추가 인증"],
            ),
            (
                at_jump(SshFailure::ForwardingRefused),
                &["점프 서버 jump.example.com:2200: ", "AllowTcpForwarding"],
            ),
            (
                at_jump(SshFailure::TargetUnreachable {
                    host: "inner.example.com".into(),
                    port: 22,
                }),
                &[
                    "jump.example.com:2200에서 inner.example.com:22에",
                    "다음 SSH 서버의 호스트와 포트",
                ],
            ),
        ]);
    }

    fn check_texts<const N: usize>(cases: [(SshFailure, &[&str]); N]) {
        for (failure, expected) in cases {
            let text = ssh_failure_text(&failure);

            for part in expected {
                assert!(text.contains(part), "{part}: {text}");
            }
        }
    }

    #[test]
    fn only_lost_connections_are_explained() {
        let cancelled = explain_lost(QueryError::Cancelled, None);
        assert!(matches!(cancelled, QueryError::Cancelled));

        let lost = explain_lost(QueryError::ConnectionLost("closed".into()), None);
        let QueryError::ConnectionLost(cause) = lost else {
            panic!("연결 끊김이어야 한다");
        };
        assert_eq!(cause.to_string(), "closed");
    }
}
