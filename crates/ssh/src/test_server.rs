//! 프로세스 안 시험용 SSH 서버. DB 대신 호스트 이름으로 정한 상대에 이어 준다.
//!
//! - `echo`: 받은 것을 그대로 돌려준다
//! - `flood`: 채널이 닫힐 때까지 계속 보낸다(끝없는 결과)
//! - `bye`: `bye`를 보내고 닫는다
//! - `sink`: 받은 것을 기록만 한다
//! - `slow`: 0.3초 뒤에 열린다
//! - `stuck`: 답하지 않는다
//! - `closed`: 닿지 않는다
//! - `forbidden`: 포워딩을 막는다
//! - `127.0.0.1`: 이 PC의 그 포트에 실제로 잇는다(점프 서버)

use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use russh::keys::{Algorithm, HashAlg, PrivateKey, PublicKey};
use russh::server::{
    self, Auth, ChannelOpenHandle, Msg, PublicKeyOffer, Response, Session, VerifiedPublicKey,
};
use russh::{Channel, ChannelMsg, ChannelOpenFailure, Disconnect, MethodKind, MethodSet};
use tokio::io::{AsyncWrite, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use crate::known_hosts::KnownHostsFile;

/// 서버가 받는 인증.
#[derive(Clone)]
pub(crate) enum Rule {
    /// 비밀번호(`password`와 `keyboard-interactive` 모두 낸다).
    Password(&'static str),
    /// `keyboard-interactive`만. 비밀번호를 물은 뒤 `then`이 있으면 하나 더 묻는다.
    Interactive {
        password: &'static str,
        then: Option<&'static str>,
    },
    /// 아무 키나.
    AnyKey,
    /// 이 키만.
    Key(PublicKey),
    /// 키 방식만 내고 모두 거절한다.
    NoKey,
    /// 키를 받은 뒤 비밀번호도 요구한다.
    KeyThenPassword,
}

pub(crate) struct Options {
    pub rule: Rule,
    pub host_keys: Vec<Algorithm>,
    /// 이 수를 넘는 로그인은 거절한다.
    pub max_logins: usize,
    /// 이 순번(1부터)의 로그인은 인증 성공을 보낸 직후 끊는다.
    pub drop_after_auth: Option<usize>,
    /// 거절이 이만큼 쌓이면 연결을 끊는다.
    pub max_auth_attempts: usize,
}

impl Options {
    pub(crate) fn new(rule: Rule) -> Self {
        Self {
            rule,
            host_keys: vec![Algorithm::Ed25519],
            max_logins: usize::MAX,
            drop_after_auth: None,
            max_auth_attempts: 10,
        }
    }
}

#[derive(Default)]
struct State {
    log: Mutex<Vec<String>>,
    /// 클라이언트가 받을지 물은 키의 지문. 물은 순서다.
    offered: Mutex<Vec<String>>,
    logins: AtomicUsize,
    /// 세션마다 소켓을 옮기는 작업. 멈추면 그 세션의 소켓이 닫힌다.
    sockets: Mutex<Vec<AbortHandle>>,
    open_sessions: AtomicUsize,
    flooded: AtomicU64,
}

impl State {
    fn record(&self, event: impl Into<String>) {
        self.log.lock().unwrap().push(event.into());
    }
}

pub(crate) struct TestServer {
    pub port: u16,
    pub host_keys: Vec<PublicKey>,
    state: Arc<State>,
    accept: AbortHandle,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

impl TestServer {
    pub(crate) async fn start(options: Options) -> Self {
        let keys: Vec<PrivateKey> = options.host_keys.iter().map(host_key).collect();
        let host_keys = keys.iter().map(|key| key.public_key().clone()).collect();
        let offered: &[MethodKind] = match options.rule {
            Rule::Password(_) => &[MethodKind::Password, MethodKind::KeyboardInteractive],
            Rule::Interactive { .. } => &[MethodKind::KeyboardInteractive],
            Rule::AnyKey | Rule::Key(_) | Rule::NoKey | Rule::KeyThenPassword => {
                &[MethodKind::PublicKey]
            }
        };
        let config = Arc::new(server::Config {
            methods: MethodSet::from(offered),
            keys,
            auth_rejection_time: Duration::ZERO,
            max_auth_attempts: options.max_auth_attempts,
            nodelay: true,
            ..Default::default()
        });
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(State::default());
        let accept = tokio::spawn(accept_loop(
            listener,
            config,
            Arc::clone(&state),
            options.rule,
            options.max_logins,
            options.drop_after_auth,
        ))
        .abort_handle();
        Self {
            port,
            host_keys,
            state,
            accept,
        }
    }

    /// 이 서버의 호스트 키가 적힌 `known_hosts`.
    pub(crate) fn known_hosts(&self) -> Vec<KnownHostsFile> {
        let lines: Vec<String> = self
            .host_keys
            .iter()
            .map(|key| format!("[127.0.0.1]:{} {}", self.port, key.to_openssh().unwrap()))
            .collect();
        vec![KnownHostsFile {
            path: "known_hosts".into(),
            text: lines.join("\n"),
        }]
    }

    pub(crate) fn log(&self) -> Vec<String> {
        self.state.log.lock().unwrap().clone()
    }

    /// 클라이언트가 받을지 물은 키의 지문. 키 파일 방식은 묻지 않는다.
    pub(crate) fn offered(&self) -> Vec<String> {
        self.state.offered.lock().unwrap().clone()
    }

    pub(crate) fn count(&self, event: &str) -> usize {
        self.log().iter().filter(|logged| *logged == event).count()
    }

    /// `event`가 기록될 때까지 기다린다.
    pub(crate) async fn wait_for(&self, event: &str) {
        wait_until(event, || self.count(event) > 0).await;
    }

    /// `index`번째(0부터) 연결의 소켓을 끊는다.
    pub(crate) fn kill(&self, index: usize) {
        self.state.sockets.lock().unwrap()[index].abort();
    }

    pub(crate) fn open_sessions(&self) -> usize {
        self.state.open_sessions.load(Ordering::SeqCst)
    }

    /// `flood`가 지금까지 보낸 바이트.
    pub(crate) fn flooded(&self) -> u64 {
        self.state.flooded.load(Ordering::SeqCst)
    }
}

pub(crate) async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "5초 안에 되어야 한다: {what}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn host_key(algorithm: &Algorithm) -> PrivateKey {
    // RSA 키 만들기는 느려서 시험용 키를 쓴다.
    let text = match algorithm {
        Algorithm::Ed25519 => include_str!("../tests/keys/ed25519"),
        Algorithm::Rsa { .. } => include_str!("../tests/keys/rsa"),
        Algorithm::Ecdsa { .. } => include_str!("../tests/keys/ecdsa"),
        other => panic!("시험용 키가 없다: {other}"),
    };
    russh::keys::decode_secret_key(text, None).unwrap()
}

async fn accept_loop(
    listener: TcpListener,
    config: Arc<server::Config>,
    state: Arc<State>,
    rule: Rule,
    max_logins: usize,
    drop_after_auth: Option<usize>,
) {
    loop {
        let (mut socket, _) = listener.accept().await.unwrap();
        socket.set_nodelay(true).unwrap();
        let (mut near, far) = tokio::io::duplex(64 << 10);
        let pipe = tokio::spawn(async move {
            let _ = tokio::io::copy_bidirectional(&mut socket, &mut near).await;
        });
        state.sockets.lock().unwrap().push(pipe.abort_handle());
        let handler = Peer {
            state: Arc::clone(&state),
            rule: rule.clone(),
            max_logins,
            drop_after_auth,
            login: None,
            answered: false,
        };
        let (config, state) = (Arc::clone(&config), Arc::clone(&state));
        tokio::spawn(async move {
            state.open_sessions.fetch_add(1, Ordering::SeqCst);
            if let Ok(session) = server::run_stream(config, far, handler).await {
                let _ = session.await;
            }
            state.open_sessions.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

struct Peer {
    state: Arc<State>,
    rule: Rule,
    max_logins: usize,
    drop_after_auth: Option<usize>,
    /// 받아들인 로그인의 순번(1부터).
    login: Option<usize>,
    /// `keyboard-interactive`의 첫 질문에 맞게 답했다.
    answered: bool,
}

impl Peer {
    /// 인증을 받아들인다. 로그인 수를 넘으면 거절한다.
    fn accept(&mut self) -> Auth {
        let before = self.state.logins.fetch_add(1, Ordering::SeqCst);
        if before < self.max_logins {
            self.state.record("login");
            self.login = Some(before + 1);
            Auth::Accept
        } else {
            Auth::reject()
        }
    }

    fn check(&mut self, expected: &str, given: &str) -> Auth {
        if expected == given {
            self.accept()
        } else {
            self.state.record("auth failed");
            Auth::reject()
        }
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "russh의 처리기 trait이 async다. 대부분 기다릴 것이 없다"
)]
impl server::Handler for Peer {
    type Error = russh::Error;

    /// 인증 성공을 보낸 뒤 불린다. 여기서 끊으면 클라이언트는 성공과 끊김을 잇달아 받는다.
    async fn auth_succeeded(&mut self, session: &mut Session) -> Result<(), Self::Error> {
        if self.login.is_some() && self.login == self.drop_after_auth {
            self.state.record("dropped after auth");
            session.disconnect(Disconnect::ByApplication, "인증 직후 끊기", "")?;
        }
        Ok(())
    }

    async fn auth_none(&mut self, _: &str) -> Result<Auth, Self::Error> {
        self.state.record("none");
        Ok(Auth::reject())
    }

    async fn auth_password(&mut self, _: &str, password: &str) -> Result<Auth, Self::Error> {
        self.state.record("password");
        Ok(match self.rule {
            Rule::Password(expected) => self.check(expected, password),
            _ => Auth::reject(),
        })
    }

    async fn auth_publickey_offered(
        &mut self,
        _: &str,
        key: PublicKeyOffer<'_>,
    ) -> Result<Auth, Self::Error> {
        let fingerprint = key.public_key.fingerprint(HashAlg::Sha256).to_string();
        self.state.offered.lock().unwrap().push(fingerprint);
        Ok(match &self.rule {
            Rule::Key(accepted) if accepted.key_data() != key.public_key.key_data() => {
                Auth::reject()
            }
            Rule::NoKey => Auth::reject(),
            _ => Auth::Accept,
        })
    }

    async fn auth_publickey(
        &mut self,
        _: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        self.state.record(format!("publickey {}", key.algorithm));
        Ok(match self.rule {
            Rule::AnyKey | Rule::Key(_) => self.accept(),
            Rule::KeyThenPassword => Auth::Reject {
                proceed_with_methods: Some((&[MethodKind::Password][..]).into()),
                partial_success: true,
            },
            _ => Auth::reject(),
        })
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _: &str,
        _: &str,
        response: Option<Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        let Rule::Interactive { password, then } = self.rule else {
            self.state.record("keyboard-interactive");
            return Ok(Auth::reject());
        };
        let ask = |text: &'static str| Auth::Partial {
            name: Cow::Borrowed(""),
            instructions: Cow::Borrowed(""),
            prompts: Cow::Owned(vec![(Cow::Borrowed(text), false)]),
        };
        let Some(mut response) = response else {
            self.state.record("keyboard-interactive");
            return Ok(ask("Password: "));
        };
        let answer = response.next().map(|answer| answer.to_vec());
        if self.answered {
            return Ok(Auth::reject());
        }
        if answer.as_deref() != Some(password.as_bytes()) {
            self.state.record("auth failed");
            return Ok(Auth::reject());
        }
        self.answered = true;
        Ok(match then {
            Some(question) => ask(question),
            None => self.accept(),
        })
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.state.record(format!("open {host}:{port}"));
        let state = Arc::clone(&self.state);
        match host {
            "closed" => reply.reject(ChannelOpenFailure::ConnectFailed).await,
            "forbidden" => {
                reply
                    .reject(ChannelOpenFailure::AdministrativelyProhibited)
                    .await;
            }
            "slow" => {
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    reply.accept().await;
                    serve(channel, "sink".into(), state).await;
                });
            }
            "stuck" => {
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    drop((channel, reply));
                });
            }
            "127.0.0.1" => {
                let port = u16::try_from(port).unwrap();
                let Ok(mut next) = TcpStream::connect((host, port)).await else {
                    reply.reject(ChannelOpenFailure::ConnectFailed).await;
                    return Ok(());
                };
                reply.accept().await;
                tokio::spawn(async move {
                    let mut channel = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut channel, &mut next).await;
                });
            }
            _ => {
                reply.accept().await;
                tokio::spawn(serve(channel, host.to_owned(), state));
            }
        }
        Ok(())
    }
}

/// 채널 하나의 상대. 끝과 닫힘을 기록한다.
async fn serve(channel: Channel<Msg>, host: String, state: Arc<State>) {
    let (mut read, write) = channel.split();
    if host == "bye" {
        let _ = write.data_bytes(&b"bye"[..]).await;
        let _ = write.eof().await;
        let _ = write.close().await;
        return;
    }
    let flood =
        (host == "flood").then(|| tokio::spawn(flood(write.make_writer(), Arc::clone(&state))));
    // 돌려주는 쓰기가 창을 기다리는 동안에도 받는다. 받기를 멈추면 `russh` 서버 세션이 멈춰 창을 늘리라는 알림도
    // 받지 못한다.
    let (echo, mut to_echo) = mpsc::unbounded_channel::<Option<Bytes>>();
    tokio::spawn(async move {
        while let Some(data) = to_echo.recv().await {
            let _ = match data {
                Some(data) => write.data_bytes(data).await,
                None => write.eof().await,
            };
        }
    });
    let mut received = 0;
    while let Some(message) = read.wait().await {
        match message {
            ChannelMsg::Data { data } => {
                received += data.len();
                if host == "echo" {
                    let _ = echo.send(Some(data));
                }
            }
            ChannelMsg::Eof => {
                state.record(format!("{host} eof"));
                if host == "echo" {
                    let _ = echo.send(None);
                }
            }
            ChannelMsg::Close => break,
            _ => {}
        }
    }
    if let Some(flood) = flood {
        flood.abort();
    }
    if host == "sink" {
        state.record(format!("sink received {received}"));
    }
    state.record(format!("{host} closed"));
}

/// 순서를 확인할 수 있는 바이트(8바이트 리틀 엔디언 번호)를 계속 보낸다.
async fn flood(mut writer: impl AsyncWrite + Unpin, state: Arc<State>) {
    let mut next = 0_u64;
    loop {
        let block: Vec<u8> = (next..next + 1024).flat_map(u64::to_le_bytes).collect();
        next += 1024;
        if writer.write_all(&block).await.is_err() {
            return;
        }
        state
            .flooded
            .fetch_add(block.len() as u64, Ordering::SeqCst);
    }
}
