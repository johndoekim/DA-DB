//! 저장된 연결 목록(화면이 아닌 모델).
//!
//! 목록은 메모리에서 바로 바꾸고, 파일과 키체인에는 `dadb-io` 스레드가 받은 순서대로 쓴다. 그래서
//! 연달아 고쳐도 파일에는 마지막 상태가 남는다. 읽지 못한 파일은 덮어쓰지 않으려고 그 실행에서는
//! 목록을 고칠 수 없게 둔다.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use dadb_config::{
    CONNECTIONS_FILE, ConnectionId, ConnectionProfile, Keychain, KeychainError, SecretChange,
    SecretChanges, SecretKind, load_connections, save_connections, trust_host,
};
use dadb_core::{HostKey, Password};
use gpui_kit::{Context, Task};

use crate::io_worker::IoWorker;

/// 설정 폴더를 바꾸는 환경변수. 측정·확인 스크립트가 사용자 파일 대신 임시 폴더를 넘긴다.
pub const CONFIG_DIR_ENV: &str = "DADB_CONFIG_DIR";

/// 연결 목록의 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreState {
    /// 파일을 읽는 중.
    Loading,
    /// 읽었다. 고칠 수 있다.
    Ready,
    /// 읽지 못했다. 파일을 덮어쓰지 않으려고 고칠 수 없다. `message`는 화면에 보일 문구 전체다.
    Unreadable { message: String },
}

/// 키체인에서 비밀값 하나를 읽은 결과. 항목이 없으면 `Ok(None)`이다.
pub type SecretRead = Result<Option<Password>, KeychainError>;

/// 저장된 연결 목록과 그 파일·키체인.
pub struct ConnectionStore {
    dir: Option<PathBuf>,
    keychain: Arc<Keychain>,
    io: Option<Arc<IoWorker>>,
    state: StoreState,
    profiles: Vec<ConnectionProfile>,
    /// 마지막 저장이 실패했으면 그 문구. 다음 저장이 성공하면 지운다.
    save_error: Option<String>,
    /// 보냈지만 아직 끝나지 않은 저장 수.
    pending: usize,
    _load: Option<Task<()>>,
}

impl ConnectionStore {
    /// 목록을 만들고 `dir`의 파일 읽기를 뒤에서 시작한다. 파일 일은 `io`(화면이 만들어 작업 공간과 나눠
    /// 쓰는 `dadb-io` 스레드)에서 한다. `dir`이나 `io`가 없으면 읽지 못한 상태다.
    pub fn new(
        dir: Option<PathBuf>,
        keychain: Arc<Keychain>,
        io: Option<Arc<IoWorker>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (state, io, load) = match start_loading(dir.clone(), io, cx) {
            Ok((io, load)) => (StoreState::Loading, Some(io), Some(load)),
            Err(state) => (state, None, None),
        };
        Self {
            dir,
            keychain,
            io,
            state,
            profiles: Vec::new(),
            save_error: None,
            pending: 0,
            _load: load,
        }
    }

    pub fn state(&self) -> &StoreState {
        &self.state
    }

    pub fn profiles(&self) -> &[ConnectionProfile] {
        &self.profiles
    }

    pub fn profile(&self, id: ConnectionId) -> Option<&ConnectionProfile> {
        self.profiles.iter().find(|profile| profile.id == id)
    }

    pub fn keychain_supported(&self) -> bool {
        self.keychain.is_supported()
    }

    pub fn save_error(&self) -> Option<&str> {
        self.save_error.as_deref()
    }

    /// 지금 목록과 겹치지 않는 새 id.
    pub fn new_id(&self) -> ConnectionId {
        ConnectionId::new_unique(
            self.profiles.iter().map(|profile| profile.id),
            SystemTime::now(),
        )
    }

    /// 프로필을 더하거나(새 id) 바꾼다(같은 id, 같은 자리). 파일을 쓴 뒤 키체인의 비밀값들을 바꾼다.
    pub fn upsert(
        &mut self,
        profile: ConnectionProfile,
        secrets: SecretChanges,
        cx: &mut Context<Self>,
    ) {
        if self.state != StoreState::Ready {
            return;
        }
        let id = profile.id;
        match self.profiles.iter_mut().find(|p| p.id == id) {
            Some(slot) => *slot = profile,
            None => self.profiles.push(profile),
        }
        let keychain = Arc::clone(&self.keychain);
        self.persist(cx, move || {
            for_each_secret(|kind| match secrets.get(kind) {
                SecretChange::Keep => Ok(()),
                SecretChange::Set(secret) => keychain.set_secret(id, kind, secret).map_err(|err| {
                    format!(
                        "{}를 키체인에 저장하지 못했다: {err}. 연결할 때 묻는다",
                        kind.label()
                    )
                }),
                SecretChange::Delete => delete_secret(&keychain, id, kind),
            })
        });
    }

    /// 프로필을 지운다. 파일을 쓴 뒤 키체인 항목을 지운다.
    pub fn remove(&mut self, id: ConnectionId, cx: &mut Context<Self>) {
        if self.state != StoreState::Ready {
            return;
        }
        self.profiles.retain(|profile| profile.id != id);
        let keychain = Arc::clone(&self.keychain);
        self.persist(cx, move || {
            for_each_secret(|kind| delete_secret(&keychain, id, kind))
        });
    }

    /// 연결의 비밀값들을 키체인에서 읽는다. 결과는 `kinds`의 순서다. 파일·키체인 쓰기와 같은 줄에 서므로 방금
    /// 저장한 값을 읽는다.
    pub fn read_secrets(
        &self,
        id: ConnectionId,
        kinds: Vec<SecretKind>,
    ) -> impl Future<Output = Vec<(SecretKind, SecretRead)>> + use<> {
        let keychain = Arc::clone(&self.keychain);
        let stopped: Vec<(SecretKind, SecretRead)> = kinds
            .iter()
            .map(|kind| (*kind, Err(worker_stopped())))
            .collect();
        let read = self.io.as_ref().map(|io| {
            io.run(move || {
                kinds
                    .into_iter()
                    .map(|kind| (kind, keychain.get_secret(id, kind)))
                    .collect()
            })
        });
        async move {
            match read {
                Some(read) => read.await.unwrap_or(stopped),
                None => stopped,
            }
        }
    }

    /// 사용자가 믿은 SSH 호스트 키를 설정 폴더의 `known_hosts`에 더한다. 실패하면 화면에 보일 문구다.
    pub fn trust_host(&self, key: HostKey) -> impl Future<Output = Result<(), String>> + use<> {
        let saved = match (self.io.as_ref(), self.dir.clone()) {
            (Some(io), Some(dir)) => Some(io.run(move || trust_host(&dir, &key))),
            _ => None,
        };
        async move {
            let result = match saved {
                Some(saved) => saved.await,
                None => None,
            };
            match result {
                Some(Ok(())) => Ok(()),
                Some(Err(err)) => Err(format!("SSH 호스트 키를 저장하지 못했다: {err}")),
                None => Err("SSH 호스트 키를 저장하지 못했다: 작업 스레드가 멈췄다".to_owned()),
            }
        }
    }

    /// 보낸 저장이 모두 끝났는지.
    #[cfg(test)]
    pub fn is_idle(&self) -> bool {
        self.pending == 0 && self.state != StoreState::Loading
    }

    /// 지금 목록을 파일에 쓰고 이어서 `secret`(키체인 일)을 한다. 실패 문구는 `save_error`에 둔다.
    fn persist(
        &mut self,
        cx: &mut Context<Self>,
        secret: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) {
        let (Some(io), Some(dir)) = (self.io.as_ref(), self.dir.clone()) else {
            return;
        };
        // 다른 스레드에 넘길 지금 목록의 사본. 연결 몇 개라 작다.
        let snapshot = self.profiles.clone();
        let job = io.run(move || {
            save_connections(&dir, &snapshot).map_err(|err| {
                format!("연결 목록을 저장하지 못했다: {err}. 앱을 닫으면 이 변경은 사라진다")
            })?;
            secret()
        });
        self.pending += 1;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = job
                .await
                .unwrap_or_else(|| Err("연결 목록을 저장하지 못했다: 작업 스레드가 멈췄다".into()));
            this.update(cx, |store, cx| {
                store.pending -= 1;
                store.save_error = result.err();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// `io`에 `dir`의 파일 읽기를 보낸다. 다 읽으면 상태를 바꾼다.
fn start_loading(
    dir: Option<PathBuf>,
    io: Option<Arc<IoWorker>>,
    cx: &mut Context<ConnectionStore>,
) -> Result<(Arc<IoWorker>, Task<()>), StoreState> {
    let dir = dir.ok_or_else(|| unreadable("OS 설정 폴더를 찾지 못했다", None))?;
    let io = io.ok_or_else(|| unreadable("작업 스레드를 띄우지 못했다", None))?;
    let path = dir.join(CONNECTIONS_FILE);
    let load = io.run(move || load_connections(&dir));
    let task = cx.spawn(async move |this, cx| {
        let result = load.await;
        this.update(cx, |store, cx| {
            store.state = match result {
                Some(Ok(profiles)) => {
                    store.profiles = profiles;
                    StoreState::Ready
                }
                Some(Err(err)) => unreadable(&err.to_string(), Some(&path)),
                None => unreadable("작업 스레드가 멈췄다", Some(&path)),
            };
            cx.notify();
        })
        .ok();
    });
    Ok((io, task))
}

/// 비밀값 종류마다 `change`를 한다. 하나가 실패해도 나머지를 하고, 처음 실패를 돌려준다.
fn for_each_secret(change: impl Fn(SecretKind) -> Result<(), String>) -> Result<(), String> {
    // 배열의 `map`이 모두 하고, `collect`가 처음 실패를 고른다.
    SecretKind::ALL.map(change).into_iter().collect()
}

fn delete_secret(keychain: &Keychain, id: ConnectionId, kind: SecretKind) -> Result<(), String> {
    keychain
        .delete_secret(id, kind)
        .map_err(|err| format!("{}를 키체인에서 지우지 못했다: {err}", kind.label()))
}

fn worker_stopped() -> KeychainError {
    KeychainError::Access("작업 스레드가 멈췄다".into())
}

/// 읽기 실패 문구. 경로가 있으면 사용자가 고칠 파일을 알려 준다.
fn unreadable(cause: &str, path: Option<&Path>) -> StoreState {
    let message = match path {
        Some(path) => format!(
            "연결 목록을 읽지 못했다: {cause}. 파일을 고치거나 옮긴 뒤 앱을 다시 연다: {}",
            path.display()
        ),
        None => format!("연결 목록을 읽지 못했다: {cause}"),
    };
    StoreState::Unreadable { message }
}
