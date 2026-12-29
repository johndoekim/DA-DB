//! SSH 세션 하나: 연결(TCP, 프록시, 앞 점프 서버의 채널), 키 교환, 호스트 키 확인, 인증.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use dadb_core::{
    AgentProblem, HostKey, Password, ProxyConfig, SshAuth, SshFailure, SshServer, tr, tr_format,
};
use russh::client::{
    self, AuthResult, ChannelOpenHandle, DisconnectReason, KeyboardInteractiveAuthResponse, Msg,
};
use russh::keys::{
    Algorithm, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate,
};
use russh::{Channel, ChannelOpenFailure, Limits, MethodKind, MethodSet, Preferred};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::time::{Instant, timeout_at};

use crate::agent::{self, AcceptedKey, AgentPlaces};
use crate::key_file::load_key;
use crate::known_hosts::{KnownHostsFile, Verdict, host_key_algorithms, host_keys, verdict};
use crate::link::Link;
use crate::socks;

/// SSH 로그인 하나의 시간 제한. 주소 조회부터 인증까지다. 점프 서버마다 따로 센다.
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(10);

/// 이만큼 받은 것이 없으면 살아 있는지 묻는다.
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);
/// 이만큼 물어도 답이 없으면 끊긴 것으로 본다.
const KEEPALIVE_MAX: usize = 3;

/// 보낼 것을 담는 버퍼의 상한. 흔한 SSH 서버의 채널 창(2 MiB)보다 넉넉하다.
const OUTGOING_BYTES: usize = 16 << 20;
/// 받아 둔 것을 담는 버퍼의 상한. 우리가 알린 채널 창(2 MiB)과 그 밖의 패킷을 담는다. 서버는 창보다 많이 보내지
/// 못하므로 멈춘 동안에도 다 차지 않는다.
const INCOMING_BYTES: usize = 4 << 20;
/// 세션이 끝난 뒤 서버가 닫기를 기다리는 시간. 그 뒤에는 우리가 소켓을 놓는다.
const CLOSE_WAIT: Duration = Duration::from_secs(1);

pub(crate) type Session = client::Handle<SshClient>;

/// 로그인 하나에 필요한 것. 같은 값으로 두 세션을 연다. 버리면 비밀값도 버려진다.
pub(crate) struct Login {
    /// 첫 서버에 닿을 때 거칠 프록시.
    pub proxy: Option<ProxyConfig>,
    /// DB로 이어 줄 서버에 닿기 전에 차례로 거칠 점프 서버.
    pub jumps: Vec<Server>,
    pub server: Server,
    pub known_hosts: Arc<[KnownHostsFile]>,
    pub link: Arc<Link>,
    /// 에이전트를 찾는 곳.
    pub agents: AgentPlaces,
}

/// 로그인할 서버 하나.
pub(crate) struct Server {
    config: SshServer,
    /// 키 방식이면 암호를 푼 키.
    key: Option<Arc<PrivateKey>>,
    /// 에이전트 방식이면 앞 로그인에서 통한 키.
    accepted: AcceptedKey,
}

/// 이 서버가 터널에서 맡은 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// 다음 SSH 서버로 이어 준다.
    Jump,
    /// DB로 이어 준다.
    Target,
}

impl Server {
    /// 키 방식이면 키 파일을 읽어 둔다.
    pub(crate) async fn prepare(config: SshServer, role: Role) -> Result<Self, SshFailure> {
        let key = match &config.auth {
            SshAuth::KeyFile { path, passphrase } => {
                let loaded = load_key(path, passphrase).await;
                Some(Arc::new(loaded.map_err(|failure| match role {
                    Role::Jump => at_jump(&config, failure),
                    Role::Target => failure,
                })?))
            }
            SshAuth::Password(_) | SshAuth::Agent => None,
        };
        Ok(Self {
            config,
            key,
            accepted: AcceptedKey::default(),
        })
    }
}

/// 점프 서버에서 난 실패에 그 주소를 붙인다. 호스트 키의 실패에는 서버의 주소가 이미 있고, 프록시의 실패는 점프 서버에
/// 닿기 전의 일이다.
pub(crate) fn at_jump(jump: &SshServer, failure: SshFailure) -> SshFailure {
    match failure {
        SshFailure::UnknownHostKey(_)
        | SshFailure::HostKeyChanged { .. }
        | SshFailure::RevokedHostKey(_)
        | SshFailure::Proxy(_) => failure,
        failure => SshFailure::AtJump {
            host: jump.host.clone(),
            port: jump.port,
            failure: Box::new(failure),
        },
    }
}

impl Login {
    /// 점프 서버를 차례로 거쳐 세션 하나를 연다. 거친 세션은 돌려준 세션이 끝나면 함께 닫힌다.
    pub(crate) async fn run(&self) -> Result<Session, SshFailure> {
        let mut jumped: Option<(Session, &SshServer)> = None;
        for jump in &self.jumps {
            let session = self.log_in(jump, Role::Jump, jumped.take()).await.map_err(
                |failure| match failure {
                    // 앞의 점프 서버가 이어 주지 않은 것이다.
                    SshFailure::AtJump { .. } => failure,
                    failure => at_jump(&jump.config, failure),
                },
            )?;
            jumped = Some((session, &jump.config));
        }
        self.log_in(&self.server, Role::Target, jumped).await
    }

    /// `server`에 로그인한다. `jumped`가 있으면 그 점프 서버의 채널로 닿는다.
    async fn log_in(
        &self,
        server: &Server,
        role: Role,
        jumped: Option<(Session, &SshServer)>,
    ) -> Result<Session, SshFailure> {
        let deadline = Instant::now() + LOGIN_TIMEOUT;
        let too_slow = |_| {
            SshFailure::Unreachable(
                tr_format!(
                    "{}초 안에 로그인을 마치지 못했습니다",
                    "The login did not finish within {} seconds",
                    LOGIN_TIMEOUT.as_secs()
                )
                .into(),
            )
        };
        let (mut session, state) = timeout_at(deadline, self.connect(server, role, jumped))
            .await
            .map_err(too_slow)??;
        let authentication = self.authenticate(server, &mut session);
        match server.config.auth {
            SshAuth::Agent => tokio::time::timeout(self.agents.wait, authentication)
                .await
                .map_err(|_| SshFailure::Agent(AgentProblem::NoAnswer))??,
            SshAuth::Password(_) | SshAuth::KeyFile { .. } => timeout_at(deadline, authentication)
                .await
                .map_err(too_slow)??,
        }
        if !state.log_in() {
            // 서버에는 닿았다. `Unreachable`의 "호스트와 포트를 확인한다"는 맞지 않는다.
            return Err(SshFailure::Other(
                tr!(
                    "인증 직후 SSH 서버가 연결을 끊었습니다",
                    "The SSH server closed the connection right after authentication"
                )
                .into(),
            ));
        }
        Ok(session)
    }

    /// 닿아서 키를 교환하고 호스트 키를 확인한다.
    async fn connect(
        &self,
        server: &Server,
        role: Role,
        jumped: Option<(Session, &SshServer)>,
    ) -> Result<(Session, Arc<LoginState>), SshFailure> {
        let SshServer { host, port, .. } = &server.config;
        let algorithms = host_key_algorithms(&host_keys(&self.known_hosts, host, *port));
        let config = client_config(algorithms);
        let state = Arc::new(LoginState::default());
        let client = SshClient {
            host: host.clone(),
            port: *port,
            role,
            known_hosts: Arc::clone(&self.known_hosts),
            link: Arc::clone(&self.link),
            state: Arc::clone(&state),
        };
        let connected = match jumped {
            None => {
                let socket = match &self.proxy {
                    Some(proxy) => socks::connect(proxy, host, *port)
                        .await
                        .map_err(SshFailure::Proxy)?,
                    None => TcpStream::connect((host.as_str(), *port))
                        .await
                        .map_err(|err| SshFailure::Unreachable(Box::new(err)))?,
                };
                // 실패해도 느려질 뿐이다.
                let _ = socket.set_nodelay(true);
                client::connect_stream(config, buffered(socket, None), client).await
            }
            Some((jump, address)) => {
                let channel = jump
                    .channel_open_direct_tcpip(host.clone(), u32::from(*port), "127.0.0.1", 0)
                    .await
                    .map_err(|err| at_jump(address, forward_failure(err, host, *port)))?;
                let stream = buffered(channel.into_stream(), Some(jump));
                client::connect_stream(config, stream, client).await
            }
        };
        Ok((connected.map_err(handshake_failure)?, state))
    }

    async fn authenticate(&self, server: &Server, session: &mut Session) -> Result<(), SshFailure> {
        let user = server.config.user.as_str();
        match (&server.config.auth, &server.key) {
            (SshAuth::Agent, _) => {
                agent::login(session, user, &self.agents, &server.accepted).await
            }
            (SshAuth::KeyFile { .. }, Some(key)) => {
                let hash = rsa_hash(session, key.algorithm()).await?;
                let key = PrivateKeyWithHashAlg::new(Arc::clone(key), hash);
                let result = session
                    .authenticate_publickey(user, key)
                    .await
                    .map_err(|err| auth_interrupted(&err))?;
                finish(session, result)
            }
            (SshAuth::Password(password), _) => password_login(session, user, password).await,
            (SshAuth::KeyFile { .. }, None) => Err(SshFailure::Other(
                tr!("키를 읽지 않았습니다", "The key was not read").into(),
            )),
        }
    }
}

/// RSA 키의 서명에 쓸 해시. 다른 키면 `None`이다.
pub(crate) async fn rsa_hash(
    session: &Session,
    algorithm: Algorithm,
) -> Result<Option<HashAlg>, SshFailure> {
    if !algorithm.is_rsa() {
        return Ok(None);
    }
    // 서버가 알리지 않으면 SHA-512로 해 본다. SHA-1로는 서명하지 않는다.
    let supported = session
        .best_supported_rsa_hash()
        .await
        .map_err(|err| auth_interrupted(&err))?;
    Ok(Some(supported.flatten().unwrap_or(HashAlg::Sha512)))
}

/// SSH 서버가 `host`로 이어 주지 않은 까닭.
pub(crate) fn forward_failure(err: russh::Error, host: &str, port: u16) -> SshFailure {
    match err {
        russh::Error::ChannelOpenFailure(ChannelOpenFailure::AdministrativelyProhibited) => {
            SshFailure::ForwardingRefused
        }
        russh::Error::ChannelOpenFailure(ChannelOpenFailure::ConnectFailed) => {
            SshFailure::TargetUnreachable {
                host: host.to_owned(),
                port,
            }
        }
        russh::Error::SendError | russh::Error::Disconnect | russh::Error::RecvError => {
            SshFailure::Unreachable(
                tr!(
                    "SSH 서버가 연결을 끊었습니다",
                    "The SSH server closed the connection"
                )
                .into(),
            )
        }
        err => SshFailure::Other(Box::new(err)),
    }
}

/// `algorithms`는 서버에 요구할 호스트 키 종류다.
fn client_config(algorithms: Vec<Algorithm>) -> Arc<client::Config> {
    Arc::new(client::Config {
        preferred: Preferred {
            key: Cow::Owned(algorithms),
            ..Preferred::DEFAULT
        },
        keepalive_interval: Some(KEEPALIVE_INTERVAL),
        keepalive_max: KEEPALIVE_MAX,
        // 시간만으로는 키를 다시 교환하지 않는다(OpenSSH의 기본값과 같다). 교환하는 동안 생존 신호가 나가지 않아, 다
        // 받지 않은 결과를 열어 둔 때와 겹치면 서버가 끊는다. 양으로 하는 교환과 서버가 시작하는 교환은 그대로다.
        limits: Limits {
            rekey_time_limit: Duration::MAX,
            ..Limits::default()
        },
        ..client::Config::default()
    })
}

/// 어느 방향도 막히지 않는 소켓. 방향마다 작업 하나가 버퍼와 소켓 사이를 옮긴다. 양은 SSH 창이 막으므로 버퍼가
/// 끝없이 커지지 않는다.
///
/// - 보내는 쪽: `russh`의 세션은 소켓에 쓰는 동안 읽지 않는다. 상대도 그러면 큰 데이터를 보내며 받을 때 서로
///   기다리다 멈춘다.
/// - 받는 쪽: 다 받지 않은 결과를 열어 두면 세션이 멈춰 소켓을 읽지 않는다. 그 방향이 막히면 중간의 포트 포워딩이
///   반대 방향(생존 신호)까지 붙잡는 일이 있다(Docker Desktop에서 확인). 소켓을 늘 비워 막지 않는다.
///
/// 로그인하다 버려도 소켓이 남지 않아야 한다. 남으면 SSH 서버가 로그인 시간 초과로 세어 이 PC의 주소를 막을 수
/// 있다(OpenSSH `PerSourcePenalties`). 그래서 방향마다 `duplex`를 쓴다. `simplex`는 한쪽을 버려도 다른 쪽이 모른다.
///
/// 소켓이 점프 서버의 채널이면 `jump`가 그 세션이다. 소켓을 쓰는 동안 들고 있다가 함께 놓는다. 손잡이와 채널이 모두
/// 없어지면 그 세션이 끝나고, 그 세션의 소켓(더 앞의 점프 서버)도 차례로 닫힌다.
fn buffered(
    socket: impl AsyncRead + AsyncWrite + Send + 'static,
    jump: Option<Session>,
) -> impl AsyncRead + AsyncWrite + Unpin + Send + 'static {
    let (mut from_server, mut to_server) = tokio::io::split(socket);
    let (session_write, mut outgoing) = tokio::io::duplex(OUTGOING_BYTES);
    let (session_read, mut incoming) = tokio::io::duplex(INCOMING_BYTES);
    let receiving = tokio::spawn(async move {
        // 소켓이 끊기면 여기서 `incoming`이 버려져 세션이 끝을 읽는다.
        let _ = tokio::io::copy(&mut from_server, &mut incoming).await;
    })
    .abort_handle();
    tokio::spawn(async move {
        // 세션이 끝나거나 버려지면 `outgoing`이 끝난다. 소켓에 쓰지 못하면 여기서 버려져 세션의 쓰기도 실패한다.
        let _ = tokio::io::copy(&mut outgoing, &mut to_server).await;
        let _ = to_server.shutdown().await;
        drop(outgoing);
        // 서버가 닫지 않아도 소켓을 놓는다. 서버가 남긴 말(끊은 까닭)은 그동안 읽힌다.
        tokio::time::sleep(CLOSE_WAIT).await;
        receiving.abort();
        drop((to_server, jump));
    });
    tokio::io::join(session_read, session_write)
}

/// 비밀번호로 로그인한다. `none`으로 서버가 받는 방식을 먼저 묻는다. 묻지 않고 `password`를 보내면
/// `keyboard-interactive`만 받는 서버에 실패가 하나 남는다.
async fn password_login(
    session: &mut Session,
    user: &str,
    password: &Password,
) -> Result<(), SshFailure> {
    let interrupted = |err: russh::Error| auth_interrupted(&err);
    let methods = match session.authenticate_none(user).await.map_err(interrupted)? {
        AuthResult::Success => return Ok(()),
        AuthResult::Failure {
            remaining_methods, ..
        } => remaining_methods,
    };
    if methods.contains(&MethodKind::Password) {
        let result = session
            .authenticate_password(user, password.expose())
            .await
            .map_err(interrupted)?;
        return finish(session, result);
    }
    if !methods.contains(&MethodKind::KeyboardInteractive) {
        return Err(rejected(session, &methods));
    }
    let mut answered = false;
    let mut reply = session
        .authenticate_keyboard_interactive_start(user, None)
        .await
        .map_err(interrupted)?;
    loop {
        let answers = match reply {
            KeyboardInteractiveAuthResponse::Success => return Ok(()),
            KeyboardInteractiveAuthResponse::Failure {
                partial_success: true,
                ..
            } => return Err(SshFailure::MoreStepsRequired),
            KeyboardInteractiveAuthResponse::Failure {
                remaining_methods, ..
            } => return Err(rejected(session, &remaining_methods)),
            KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                match prompts.as_slice() {
                    // 알리기만 하는 요청이다.
                    [] => Vec::new(),
                    // 글자를 숨기는 첫 질문 하나가 비밀번호다(PAM을 쓰는 서버).
                    [prompt] if !prompt.echo && !answered => {
                        answered = true;
                        vec![password.expose().to_owned()]
                    }
                    _ => return Err(SshFailure::MoreStepsRequired),
                }
            }
        };
        reply = session
            .authenticate_keyboard_interactive_respond(answers)
            .await
            .map_err(interrupted)?;
    }
}

fn finish(session: &Session, result: AuthResult) -> Result<(), SshFailure> {
    match result {
        AuthResult::Success => Ok(()),
        AuthResult::Failure {
            partial_success: true,
            ..
        } => Err(SshFailure::MoreStepsRequired),
        AuthResult::Failure {
            remaining_methods, ..
        } => Err(rejected(session, &remaining_methods)),
    }
}

/// 인증이 거절됐다. 세션이 끊겨도 `russh`는 받는 방식이 없는 거절로 알리므로 가려낸다.
pub(crate) fn rejected(session: &Session, methods: &MethodSet) -> SshFailure {
    if session.is_closed() {
        return auth_interrupted(&tr!(
            "SSH 서버가 인증 중에 연결을 끊었습니다",
            "The SSH server closed the connection during authentication"
        ));
    }
    SshFailure::AuthRejected {
        accepted: methods
            .iter()
            .map(|method| <&'static str>::from(method).to_owned())
            .collect(),
    }
}

pub(crate) fn auth_interrupted(err: &impl ToString) -> SshFailure {
    SshFailure::Unreachable(err.to_string().into())
}

/// 키 교환까지의 실패.
fn handshake_failure(err: ClientError) -> SshFailure {
    match err {
        ClientError::HostKey(failure) => failure,
        ClientError::Ssh(russh::Error::IO(err)) => SshFailure::Unreachable(Box::new(err)),
        ClientError::Ssh(
            err @ (russh::Error::HUP | russh::Error::Disconnect | russh::Error::Version),
        ) => SshFailure::Unreachable(
            tr_format!(
                "SSH 서버의 응답이 아니거나 연결이 바로 끊겼습니다({err})",
                "This is not an SSH server response, or the connection was closed right away \
                 ({err})"
            )
            .into(),
        ),
        ClientError::Ssh(err) => SshFailure::Other(Box::new(err)),
    }
}

/// 세션 안에서 난 에러. 호스트 키 판단을 그대로 밖으로 내보내려고 따로 둔다.
#[derive(Debug)]
pub(crate) enum ClientError {
    Ssh(russh::Error),
    HostKey(SshFailure),
}

impl From<russh::Error> for ClientError {
    fn from(err: russh::Error) -> Self {
        Self::Ssh(err)
    }
}

/// 세션 하나의 로그인 상태. 로그인 작업과 끊김 알림(`disconnected`, `Drop`) 가운데 먼저 바꾼 쪽이 결과를 정한다.
/// `russh`는 인증 성공을 알린 뒤 같은 차례에 끊김도 처리할 수 있어, 둘의 차례에 기대지 않는다.
#[derive(Debug, Default)]
struct LoginState(AtomicU8);

impl LoginState {
    const PENDING: u8 = 0;
    const LOGGED_IN: u8 = 1;
    const ENDED: u8 = 2;

    /// 로그인을 마쳤다고 적는다. 그 전에 세션이 끝났으면 `false`다.
    fn log_in(&self) -> bool {
        self.0
            .compare_exchange(
                Self::PENDING,
                Self::LOGGED_IN,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .is_ok()
    }

    /// 세션이 끝났다고 적는다. 로그인을 마친 뒤였으면 `true`다(터널이 끊긴 것이다). 그 전이면 로그인 실패다.
    fn end(&self) -> bool {
        match self.0.compare_exchange(
            Self::PENDING,
            Self::ENDED,
            Ordering::SeqCst,
            Ordering::SeqCst,
        ) {
            Ok(_) => false,
            Err(current) => current == Self::LOGGED_IN,
        }
    }
}

/// 세션 하나가 서버에서 받은 것을 다룬다.
pub(crate) struct SshClient {
    host: String,
    port: u16,
    role: Role,
    known_hosts: Arc<[KnownHostsFile]>,
    link: Arc<Link>,
    /// 로그인 상태. 로그인 전의 끊김은 로그인 실패이지 터널이 끊긴 것이 아니다.
    state: Arc<LoginState>,
}

impl SshClient {
    fn lost(&self, reason: &str) {
        if !self.state.end() {
            return;
        }
        match self.role {
            Role::Target => self.link.fail(reason),
            Role::Jump => self.link.fail(&tr_format!(
                "점프 서버 {}:{}: {reason}",
                "Jump server {}:{}: {reason}",
                self.host,
                self.port
            )),
        }
    }

    fn check(&self, offered: &PublicKey) -> Result<(), SshFailure> {
        match verdict(
            &host_keys(&self.known_hosts, &self.host, self.port),
            offered,
        ) {
            Verdict::Revoked => Err(SshFailure::RevokedHostKey(self.host_key(offered)?)),
            Verdict::Trusted => Ok(()),
            Verdict::New => Err(SshFailure::UnknownHostKey(self.host_key(offered)?)),
            Verdict::Changed { file, line } => Err(SshFailure::HostKeyChanged {
                key: self.host_key(offered)?,
                file,
                line,
            }),
        }
    }

    fn host_key(&self, offered: &PublicKey) -> Result<Box<HostKey>, SshFailure> {
        // 설명이 없는 키로 바꿔 `종류 키` 두 칸만 남긴다.
        let openssh = PublicKey::new(offered.key_data().clone(), "")
            .to_openssh()
            .map_err(|err| SshFailure::Other(Box::new(err)))?;
        let key_type = match offered.algorithm() {
            Algorithm::Ed25519 => "ED25519".to_owned(),
            Algorithm::Ecdsa { .. } => "ECDSA".to_owned(),
            Algorithm::Rsa { .. } => "RSA".to_owned(),
            other => other.to_string(),
        };
        Ok(Box::new(HostKey {
            host: self.host.clone(),
            port: self.port,
            key_type,
            fingerprint: offered.fingerprint(HashAlg::Sha256).to_string(),
            openssh: openssh.trim_end().to_owned(),
        }))
    }
}

impl Drop for SshClient {
    /// `russh`는 소켓을 닫다 실패하면 `disconnected`를 부르지 않는다. 세션이 끝나면 늘 버려지므로 여기서도 알린다.
    /// 채널보다 먼저 버려져, 채널이 끝난 것을 본 쪽은 까닭을 볼 수 있다.
    fn drop(&mut self) {
        self.lost(tr!(
            "네트워크나 SSH 서버가 연결을 끊었습니다",
            "The network or the SSH server closed the connection"
        ));
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "russh의 처리기 trait이 async다. 대부분 기다릴 것이 없다"
)]
impl client::Handler for SshClient {
    type Error = ClientError;

    async fn check_server_key(
        &mut self,
        offered: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        match offered {
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                self.check(key).map_err(ClientError::HostKey)?;
                Ok(true)
            }
            // 인증서는 요구하지 않는다.
            PublicKeyOrCertificate::Certificate(_) => Ok(false),
        }
    }

    async fn disconnected(
        &mut self,
        reason: DisconnectReason<Self::Error>,
    ) -> Result<(), Self::Error> {
        let text = match reason {
            DisconnectReason::ReceivedDisconnect(info) => {
                tr_format!(
                    "SSH 서버가 연결을 끊었습니다({})",
                    "The SSH server closed the connection ({})",
                    info.message
                )
            }
            DisconnectReason::Error(ClientError::Ssh(russh::Error::KeepaliveTimeout)) => tr!(
                "SSH 서버가 응답하지 않습니다",
                "The SSH server is not responding"
            )
            .to_owned(),
            // 소켓의 에러는 받는 버퍼를 거치며 끝(EOF)이 된다.
            DisconnectReason::Error(ClientError::Ssh(
                russh::Error::IO(_) | russh::Error::Disconnect | russh::Error::HUP,
            )) => tr!(
                "네트워크나 SSH 서버가 연결을 끊었습니다",
                "The network or the SSH server closed the connection"
            )
            .to_owned(),
            DisconnectReason::Error(ClientError::Ssh(err)) => err.to_string(),
            DisconnectReason::Error(ClientError::HostKey(failure)) => failure.to_string(),
        };
        self.lost(&text);
        Ok(())
    }

    // 서버가 여는 채널은 받지 않는다. 기본 구현은 받아들인다. 답을 버리면 거절이다.

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        _: Channel<Msg>,
        _: &str,
        _: u32,
        _: &str,
        _: u32,
        _: ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn server_channel_open_forwarded_streamlocal(
        &mut self,
        _: Channel<Msg>,
        _: &str,
        _: ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn server_channel_open_agent_forward(
        &mut self,
        _: Channel<Msg>,
        _: ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn server_channel_open_session(
        &mut self,
        _: Channel<Msg>,
        _: ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn server_channel_open_direct_tcpip(
        &mut self,
        _: Channel<Msg>,
        _: &str,
        _: u32,
        _: &str,
        _: u32,
        _: ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn server_channel_open_direct_streamlocal(
        &mut self,
        _: Channel<Msg>,
        _: &str,
        _: ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn server_channel_open_x11(
        &mut self,
        _: Channel<Msg>,
        _: &str,
        _: u32,
        _: ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::client_config;

    /// 키를 다시 교환하는 동안에는 생존 신호가 나가지 않는다. 다 받지 않은 결과를 열어 둔 때와 겹치면 서버가 끊는다.
    /// 보내고 받은 양으로 하는 교환은 암호의 안전에 필요하므로 그대로 둔다.
    #[test]
    fn time_alone_does_not_start_key_exchange() {
        let limits = &client_config(Vec::new()).limits;

        assert!(
            limits.rekey_time_limit > Duration::from_hours(365 * 24),
            "{limits:?}"
        );
        assert!(limits.rekey_write_limit <= 1 << 30, "{limits:?}");
        assert!(limits.rekey_read_limit <= 1 << 30, "{limits:?}");
    }
}
