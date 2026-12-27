//! 시험용 SSH 에이전트. 자기만의 파이프(Windows)나 소켓(Unix)에서 듣는다. 이 PC의 에이전트는 건드리지 않는다.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::keys::signature::Signer as _;
use russh::keys::ssh_encoding::{Decode as _, Encode as _};
use russh::keys::ssh_key::Signature;
use russh::keys::{PrivateKey, PublicKey};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::task::AbortHandle;

use crate::agent::AgentPlaces;

const FAILURE: u8 = 5;
const REQUEST_IDENTITIES: u8 = 11;
const IDENTITIES_ANSWER: u8 = 12;
const SIGN_REQUEST: u8 = 13;
const SIGN_RESPONSE: u8 = 14;

/// 에이전트에 등록된 키와, 서명을 청하면 할 일.
#[derive(Clone)]
pub(crate) struct Held {
    pub key: Arc<PrivateKey>,
    pub answer: Answer,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Sign,
    /// 사용자가 확인 창에서 거절했다.
    Decline,
    /// 사용자의 확인을 끝없이 기다린다.
    Wait,
}

pub(crate) struct TestAgent {
    path: PathBuf,
    /// 서명한 키의 지문.
    signed: Arc<Mutex<Vec<String>>>,
    accept: AbortHandle,
    /// 소켓 파일을 두는 폴더. Windows의 파이프에는 쓰지 않는다.
    _dir: tempfile::TempDir,
}

impl Drop for TestAgent {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

impl TestAgent {
    pub(crate) fn start(held: Vec<Held>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = unused_path(&dir);
        let signed = Arc::default();
        let accept = tokio::spawn(accept_loop(path.clone(), held, Arc::clone(&signed)));
        Self {
            path,
            signed,
            accept: accept.abort_handle(),
            _dir: dir,
        }
    }

    pub(crate) fn places(&self) -> AgentPlaces {
        AgentPlaces {
            openssh: Some(self.path.clone()),
            #[cfg(windows)]
            pageant: false,
            wait: Duration::from_secs(10),
        }
    }

    pub(crate) fn signed(&self) -> Vec<String> {
        self.signed.lock().unwrap().clone()
    }
}

/// 아무도 듣지 않는 자리.
pub(crate) fn unused_path(dir: &tempfile::TempDir) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    if cfg!(windows) {
        format!(r"\\.\pipe\dadb-test-agent-{}-{number}", std::process::id()).into()
    } else {
        dir.path().join(format!("agent-{number}"))
    }
}

#[cfg(windows)]
async fn accept_loop(path: PathBuf, held: Vec<Held>, signed: Arc<Mutex<Vec<String>>>) {
    use tokio::net::windows::named_pipe::ServerOptions;

    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(&path)
        .unwrap();
    loop {
        server.connect().await.unwrap();
        let next = ServerOptions::new().create(&path).unwrap();
        let connected = std::mem::replace(&mut server, next);
        tokio::spawn(answer(connected, held.clone(), Arc::clone(&signed)));
    }
}

#[cfg(not(windows))]
async fn accept_loop(path: PathBuf, held: Vec<Held>, signed: Arc<Mutex<Vec<String>>>) {
    let listener = tokio::net::UnixListener::bind(path).unwrap();
    loop {
        let (connected, _) = listener.accept().await.unwrap();
        tokio::spawn(answer(connected, held.clone(), Arc::clone(&signed)));
    }
}

async fn answer(
    mut client: impl AsyncRead + AsyncWrite + Unpin,
    held: Vec<Held>,
    signed: Arc<Mutex<Vec<String>>>,
) {
    while let Ok(length) = client.read_u32().await {
        let mut request = vec![0; length as usize];
        client.read_exact(&mut request).await.unwrap();
        let (kind, body) = request.split_first().unwrap();
        let reply = match *kind {
            REQUEST_IDENTITIES => identities(&held),
            SIGN_REQUEST => sign(&held, body, &signed).await,
            _ => vec![FAILURE],
        };
        client
            .write_u32(u32::try_from(reply.len()).unwrap())
            .await
            .unwrap();
        client.write_all(&reply).await.unwrap();
        client.flush().await.unwrap();
    }
}

fn blob(key: &PublicKey) -> Vec<u8> {
    key.to_bytes().unwrap()
}

fn identities(held: &[Held]) -> Vec<u8> {
    let mut reply = vec![IDENTITIES_ANSWER];
    u32::try_from(held.len())
        .unwrap()
        .encode(&mut reply)
        .unwrap();
    for held in held {
        blob(held.key.public_key()).encode(&mut reply).unwrap();
        "comment".encode(&mut reply).unwrap();
    }
    reply
}

async fn sign(held: &[Held], mut body: &[u8], signed: &Mutex<Vec<String>>) -> Vec<u8> {
    let asked = Vec::<u8>::decode(&mut body).unwrap();
    let data = Vec::<u8>::decode(&mut body).unwrap();
    let held = held
        .iter()
        .find(|held| blob(held.key.public_key()) == asked)
        .unwrap();
    match held.answer {
        Answer::Decline => return vec![FAILURE],
        Answer::Wait => std::future::pending().await,
        Answer::Sign => {}
    }
    signed.lock().unwrap().push(
        held.key
            .fingerprint(russh::keys::HashAlg::Sha256)
            .to_string(),
    );
    let signature: Signature = held.key.try_sign(&data).unwrap();
    let mut encoded = Vec::new();
    signature.encode(&mut encoded).unwrap();
    let mut reply = vec![SIGN_RESPONSE];
    encoded.encode(&mut reply).unwrap();
    reply
}
