//! 저장된 연결 목록(화면이 아닌 모델).
//!
//! 목록은 메모리에서 바로 바꾸고, 파일과 키체인에는 `dadb-io` 스레드가 받은 순서대로 쓴다. 그래서
//! 연달아 고쳐도 파일에는 마지막 상태가 남는다. 읽지 못한 파일은 덮어쓰지 않으려고 그 실행에서는
//! 목록을 고칠 수 없게 둔다.
//!
//! 저장하기 전에 읽거나 쓴 뒤 다른 곳(다른 앱)에서 파일이 바뀌었는지 보고, 바뀌었으면 쓰지 않는다(#72).
//! 파일 저장이 실패하면 그 변경의 키체인 일은 하지 않고 남겨 두었다가 다음에 저장이 성공하면 먼저 한다.
//! 연결할 때 키체인을 읽는 일도 남긴 일을 먼저 본다.
//!
//! DBeaver 가져오기(#74)도 이 모델을 거친다. DBeaver 파일은 `dadb-io` 스레드에서 읽고, 고른 연결은 한 번에 더해
//! 파일에 한 번 쓴 뒤 연결마다 키체인 일을 한다.
//!
//! 복제(#85)는 원본의 비밀값을 같은 줄에서 읽은 뒤 새 연결로 더한다. 더하기는 새 연결 저장과 같다.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use dadb_config::{
    CONNECTIONS_FILE, ConnectionId, ConnectionList, ConnectionProfile, DATA_SOURCES_FILE,
    DbeaverWorkspace, FolderId, FolderItem, ImportOutcome, ImportPlan, Keychain, KeychainError,
    PasswordStorage, SaveError, SecretChange, SecretChanges, SecretKind, StoredConnections,
    apply_import, default_dbeaver_dir, find_dbeaver_dir, read_dbeaver, trust_host,
};
use dadb_core::{HostKey, Password, Text, tr, tr_format};
use gpui_kit::{Context, Task};

use crate::diagnostics::{self, ErrorKind, Event, SavedFile};
use crate::io_worker::IoWorker;

/// 설정 폴더를 바꾸는 환경변수. 측정·확인 스크립트가 사용자 파일 대신 임시 폴더를 넘긴다.
pub const CONFIG_DIR_ENV: &str = "DADB_CONFIG_DIR";
/// 목록을 읽기 전이거나 읽지 못해 폴더를 고칠 수 없다.
const NOT_EDITABLE: Text = Text::new(
    "연결 목록을 편집할 수 없습니다(파일을 읽지 못했습니다)",
    "The connection list cannot be edited (the file could not be read)",
);
/// 복제하려는 연결이 목록에 없다(그 사이 지웠다).
const NO_SUCH_CONNECTION: Text = Text::new(
    "복제할 연결이 목록에 없습니다",
    "The connection to duplicate is not in the list",
);
const DBEAVER_WORKER_STOPPED: Text = Text::new(
    "DBeaver 파일을 읽지 못했습니다: 작업 스레드가 멈췄습니다",
    "Could not read the DBeaver file: the worker thread stopped",
);
/// 이 OS의 DBeaver 폴더를 모를 때. 가져오기 대화상자의 `다른 폴더…` 단추를 가리킨다.
const NO_DBEAVER_DIR: Text = Text::new(
    "이 OS의 DBeaver 폴더를 찾지 못했습니다. `다른 폴더…`로 DBeaver 작업 공간을 선택하세요",
    "Could not find the DBeaver folder on this OS. Choose the DBeaver workspace with `Other \
     folder…`",
);

/// DBeaver 가져오기(#74)가 읽을 폴더.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DbeaverDir {
    /// 이 OS의 DBeaver 데이터 폴더. 읽을 때 `dadb-io` 스레드에서 찾는다(앱을 시작할 때는 찾지 않는다).
    Os,
    /// 이 폴더: 환경변수 `DADB_DBEAVER_DIR`, 사용자가 고른 폴더, 테스트의 임시 폴더. DBeaver 데이터 폴더, 작업 공간,
    /// 프로젝트, `.dbeaver` 가운데 하나다.
    Given(PathBuf),
}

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

/// DBeaver 연결을 가져온 결과(#74).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    /// 더한 연결 수.
    pub count: usize,
    /// 가져온 연결이 든 폴더(찾았거나 만들었다). 화면이 펼친다.
    pub folders: Vec<FolderId>,
}

/// 연결을 복제한 결과(#85).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Duplicated {
    /// 새 연결.
    pub id: ConnectionId,
    /// 키체인에서 읽지 못해 옮기지 못한 비밀값 종류. 새 연결은 그 값 없이 만들었다(연결할 때 묻는다).
    pub missed: Vec<SecretKind>,
}

/// 키체인에서 비밀값 하나를 읽은 결과. 항목이 없으면 `Ok(None)`이다.
pub type SecretRead = Result<Option<Password>, KeychainError>;

/// 연결 하나의 키체인 일.
struct SecretJob {
    id: ConnectionId,
    changes: SecretChanges,
}

/// 작업 스레드 쪽 상태(#72). 저장은 줄을 서서 차례로 도는데 UI는 앞 작업이 끝난 뒤에야 그 결과를 안다. 다음
/// 작업이 바로 봐야 하는 것(읽은 파일 내용, 하지 못한 키체인 일)은 UI가 아니라 여기 둔다.
#[derive(Default)]
struct DiskState {
    /// 읽은 연결 파일. 읽기 작업이 채운다.
    file: Option<StoredConnections>,
    /// 파일 저장이 실패해 하지 못한 키체인 일. 다음에 저장이 성공하면 먼저 한다.
    pending: Vec<SecretJob>,
}

/// 작업들이 나눠 쓰는 [`DiskState`]. 앞 작업이 잠근 채 멈췄어도(독) 그 값을 그대로 쓴다. 상태는 파일 내용과
/// 할 일 목록이라 반쯤 바뀐 값이 없다.
type SharedDisk = Arc<Mutex<DiskState>>;

fn lock_disk(disk: &Mutex<DiskState>) -> MutexGuard<'_, DiskState> {
    disk.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 저장된 연결 목록과 그 파일·키체인.
pub struct ConnectionStore {
    dir: Option<PathBuf>,
    disk: SharedDisk,
    keychain: Arc<Keychain>,
    io: Option<Arc<IoWorker>>,
    state: StoreState,
    /// 연결과 폴더(#73).
    list: ConnectionList,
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
        let disk = SharedDisk::default();
        let (state, io, load) = match start_loading(dir.clone(), io, Arc::clone(&disk), cx) {
            Ok((io, load)) => (StoreState::Loading, Some(io), Some(load)),
            Err(state) => (state, None, None),
        };
        Self {
            dir,
            disk,
            keychain,
            io,
            state,
            list: ConnectionList::default(),
            save_error: None,
            pending: 0,
            _load: load,
        }
    }

    pub fn state(&self) -> &StoreState {
        &self.state
    }

    pub fn profiles(&self) -> &[ConnectionProfile] {
        self.list().connections()
    }

    /// 목록을 읽었고 연결도 폴더도 없다. 앱을 처음 쓸 때다. 읽지 못했거나 읽는 중이면 아니다.
    pub fn is_blank(&self) -> bool {
        self.state == StoreState::Ready
            && self.profiles().is_empty()
            && self.list().folders().is_empty()
    }

    /// 연결과 폴더.
    pub fn list(&self) -> &ConnectionList {
        &self.list
    }

    pub fn profile(&self, id: ConnectionId) -> Option<&ConnectionProfile> {
        self.profiles().iter().find(|profile| profile.id == id)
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
            self.profiles().iter().map(|profile| profile.id),
            SystemTime::now(),
        )
    }

    /// 프로필을 더하거나(새 id, 맨 위) 바꾼다(같은 id, 같은 자리, 같은 폴더). 파일을 쓴 뒤 키체인의 비밀값들을
    /// 바꾼다. 앱은 폴더를 받는 [`Self::upsert_in`]을 쓴다.
    #[cfg(test)]
    pub fn upsert(
        &mut self,
        profile: ConnectionProfile,
        secrets: SecretChanges,
        cx: &mut Context<Self>,
    ) {
        self.upsert_in(profile, None, secrets, cx);
    }

    /// [`Self::upsert`]와 같고, 새 프로필은 `folder`에 둔다(#73). 있는 프로필의 폴더는 바꾸지 않는다.
    pub fn upsert_in(
        &mut self,
        profile: ConnectionProfile,
        folder: Option<FolderId>,
        secrets: SecretChanges,
        cx: &mut Context<Self>,
    ) {
        if self.state != StoreState::Ready {
            return;
        }
        let id = profile.id;
        self.list.upsert(profile, folder);
        self.persist(
            vec![SecretJob {
                id,
                changes: secrets,
            }],
            cx,
        );
    }

    /// `id` 연결을 복제한다(#85). 새 id와 [`ConnectionList::copy_name`] 이름으로 원본 폴더의 끝에 둔다. 대상, 드라이버,
    /// 읽기 전용, 운영 표시, 커밋 방식, SSH 설정을 그대로 옮긴다.
    ///
    /// 원본이 키체인에 둔 비밀값은 `dadb-io`에서 읽어 새 id로 쓴다. 읽기가 끝난 뒤 목록에 더하므로, 그때까지 복제본은
    /// 보이지 않는다. 키체인에 둔 값이 없으면 바로 더한다. 없는 항목은 건너뛰고, 읽지 못한 종류는
    /// [`Duplicated::missed`]에 담아 그 값 없이 만든다.
    ///
    /// # Errors
    ///
    /// 목록을 고칠 수 없거나 연결이 없으면 화면 글.
    pub fn duplicate(
        &mut self,
        id: ConnectionId,
        cx: &mut Context<Self>,
    ) -> Task<Result<Duplicated, String>> {
        if self.state != StoreState::Ready {
            return Task::ready(Err(NOT_EDITABLE.get().to_owned()));
        }
        let Some(source) = self.profile(id).cloned() else {
            return Task::ready(Err(NO_SUCH_CONNECTION.get().to_owned()));
        };
        let folder = self.list.folder_of(id);
        let kept: Vec<SecretKind> = SecretKind::ALL
            .into_iter()
            .filter(|kind| source.secret_storage(*kind) == Some(PasswordStorage::Keychain))
            .collect();
        if kept.is_empty() {
            return Task::ready(self.add_copy(source, folder, Vec::new(), cx));
        }
        let read = self.read_secrets(id, kept);
        cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |store, cx| store.add_copy(source, folder, read, cx))
                .unwrap_or_else(|_| Err(NOT_EDITABLE.get().to_owned()))
        })
    }

    /// `source`의 사본을 새 id로 `folder`에 더하고, `read`(원본에서 읽은 비밀값) 가운데 읽은 값을 새 id로 쓴다.
    fn add_copy(
        &mut self,
        source: ConnectionProfile,
        folder: Option<FolderId>,
        read: Vec<(SecretKind, SecretRead)>,
        cx: &mut Context<Self>,
    ) -> Result<Duplicated, String> {
        if self.state != StoreState::Ready {
            return Err(NOT_EDITABLE.get().to_owned());
        }
        let (mut password, mut ssh_password, mut ssh_passphrase) = (None, None, None);
        let mut missed = Vec::new();
        for (kind, result) in read {
            let slot = match kind {
                SecretKind::Password => &mut password,
                SecretKind::SshPassword => &mut ssh_password,
                SecretKind::SshPassphrase => &mut ssh_passphrase,
            };
            match result {
                Ok(secret) => *slot = secret,
                Err(_) => missed.push(kind),
            }
        }
        let id = self.new_id();
        let profile = ConnectionProfile {
            id,
            name: self.list.copy_name(&source.name),
            ..source
        };
        self.upsert_in(
            profile,
            folder,
            SecretChanges::set(password, ssh_password, ssh_passphrase),
            cx,
        );
        Ok(Duplicated { id, missed })
    }

    /// `chosen`에서 DBeaver 연결 파일을 찾아 `dadb-io` 스레드에서 읽는다(#74). OS 폴더도 그 스레드에서 찾는다.
    /// 실패하면 화면 글이다.
    pub fn read_dbeaver(
        &self,
        chosen: DbeaverDir,
    ) -> impl Future<Output = Result<DbeaverWorkspace, String>> + use<> {
        let read = self
            .io
            .as_ref()
            .map(|io| io.run(move || read_dbeaver_at(chosen)));
        async move {
            match read {
                Some(read) => read
                    .await
                    .unwrap_or_else(|| Err(DBEAVER_WORKER_STOPPED.get().to_owned())),
                None => Err(DBEAVER_WORKER_STOPPED.get().to_owned()),
            }
        }
    }

    /// 가져오기 목록의 고른 행(`chosen`, 목록 번호)을 더한다(#74). 파일에 한 번 쓰고 이어서 연결마다 키체인 일을
    /// 한다. 고른 것이 없으면 아무것도 쓰지 않는다.
    ///
    /// # Errors
    ///
    /// 목록을 고칠 수 없으면 화면 글.
    pub fn import(
        &mut self,
        plan: ImportPlan,
        chosen: &[usize],
        cx: &mut Context<Self>,
    ) -> Result<Imported, String> {
        if self.state != StoreState::Ready {
            return Err(NOT_EDITABLE.get().to_owned());
        }
        let ImportOutcome {
            imported,
            folders,
            secrets,
        } = apply_import(&mut self.list, plan, chosen, SystemTime::now());
        if !imported.is_empty() {
            let jobs = secrets
                .into_iter()
                .map(|(id, changes)| SecretJob { id, changes })
                .collect();
            self.persist(jobs, cx);
        }
        Ok(Imported {
            count: imported.len(),
            folders,
        })
    }

    /// `parent` 안에 폴더를 만든다(#73).
    ///
    /// # Errors
    ///
    /// 목록을 고칠 수 없거나, 이름이 비었거나, 같은 곳에 같은 이름이 있으면 화면 글.
    pub fn add_folder(
        &mut self,
        name: &str,
        parent: Option<FolderId>,
        cx: &mut Context<Self>,
    ) -> Result<FolderId, String> {
        self.change_folders(cx, |list| list.add_folder(name, parent, SystemTime::now()))
    }

    /// 폴더 이름을 바꾼다.
    ///
    /// # Errors
    ///
    /// 목록을 고칠 수 없거나, 폴더가 없거나, 이름이 비었거나, 같은 곳에 같은 이름이 있으면 화면 글.
    pub fn rename_folder(
        &mut self,
        id: FolderId,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.change_folders(cx, |list| list.rename_folder(id, name))
    }

    /// 폴더를 지운다. 안의 것은 위 폴더나 맨 위로 옮긴다.
    ///
    /// # Errors
    ///
    /// 목록을 고칠 수 없거나 폴더가 없으면 화면 글.
    pub fn remove_folder(&mut self, id: FolderId, cx: &mut Context<Self>) -> Result<(), String> {
        self.change_folders(cx, |list| list.remove_folder(id))
    }

    /// 연결이나 폴더를 `to`(없으면 맨 위)로 옮긴다.
    ///
    /// # Errors
    ///
    /// 목록을 고칠 수 없거나 [`ConnectionList::move_item`]이 거절하면 화면 글.
    pub fn move_item(
        &mut self,
        item: FolderItem,
        to: Option<FolderId>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.change_folders(cx, |list| list.move_item(item, to))
    }

    /// 폴더 일 하나를 하고 목록이 바뀌었으면 저장한다(키체인 일은 없다).
    fn change_folders<T>(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut ConnectionList) -> Result<T, dadb_config::FolderError>,
    ) -> Result<T, String> {
        if self.state != StoreState::Ready {
            return Err(NOT_EDITABLE.get().to_owned());
        }
        let before = self.list.clone();
        let done = change(&mut self.list).map_err(|err| err.text().to_owned())?;
        // 같은 이름으로 바꾸거나 지금 자리로 옮기면 바뀐 것이 없다. 파일을 다시 쓰지 않는다(다른 곳에서 바뀐 파일이면
        // 아무것도 바꾸지 않은 조작에 저장 실패가 뜨지 않게).
        if self.list != before {
            self.persist(Vec::new(), cx);
            cx.notify();
        }
        Ok(done)
    }

    /// 프로필을 지운다. 파일을 쓴 뒤 키체인 항목을 지운다.
    pub fn remove(&mut self, id: ConnectionId, cx: &mut Context<Self>) {
        if self.state != StoreState::Ready {
            return;
        }
        self.list.remove_connection(id);
        self.persist(
            vec![SecretJob {
                id,
                changes: SecretChanges::delete_all(),
            }],
            cx,
        );
    }

    /// 연결의 비밀값들을 읽는다. 결과는 `kinds`의 순서다. 파일·키체인 쓰기와 같은 줄에 서므로 방금 저장한 값을
    /// 읽는다. 파일 저장이 실패해 남긴 키체인 일이 있으면 그 값이 먼저다(새 비밀번호, 지운 항목).
    pub fn read_secrets(
        &self,
        id: ConnectionId,
        kinds: Vec<SecretKind>,
    ) -> impl Future<Output = Vec<(SecretKind, SecretRead)>> + use<> {
        let keychain = Arc::clone(&self.keychain);
        let disk = Arc::clone(&self.disk);
        let stopped: Vec<(SecretKind, SecretRead)> = kinds
            .iter()
            .map(|kind| (*kind, Err(worker_stopped())))
            .collect();
        let read = self.io.as_ref().map(|io| {
            io.run(move || {
                let disk = lock_disk(&disk);
                kinds
                    .into_iter()
                    .map(|kind| {
                        let read = pending_secret(&disk.pending, id, kind)
                            .unwrap_or_else(|| keychain.get_secret(id, kind));
                        (kind, read)
                    })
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
                Some(Err(err)) => Err(tr_format!(
                    "SSH 호스트 키를 저장하지 못했습니다: {err}",
                    "Could not save the SSH host key: {err}"
                )),
                None => Err(tr!(
                    "SSH 호스트 키를 저장하지 못했습니다: 작업 스레드가 멈췄습니다",
                    "Could not save the SSH host key: the worker thread stopped"
                )
                .to_owned()),
            }
        }
    }

    /// 보낸 저장이 모두 끝났는지.
    #[cfg(test)]
    pub fn is_idle(&self) -> bool {
        self.pending == 0 && self.state != StoreState::Loading
    }

    /// 지금 목록을 파일에 쓰고 이어서 `secrets`(연결마다 키체인 일, 폴더 일이면 없다)를 한다([`save_and_sync`]).
    /// 실패 문구는 `save_error`에 둔다.
    fn persist(&mut self, secrets: Vec<SecretJob>, cx: &mut Context<Self>) {
        let Some(io) = self.io.as_ref() else {
            return;
        };
        // 다른 스레드에 넘길 지금 목록의 사본. 연결과 폴더 몇십 개라 작다.
        let snapshot = self.list.clone();
        let (disk, keychain) = (Arc::clone(&self.disk), Arc::clone(&self.keychain));
        let job = io.run(move || save_and_sync(&disk, &keychain, &snapshot, secrets));
        self.pending += 1;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = job.await.unwrap_or_else(|| {
                Err(tr!(
                    "연결 목록을 저장하지 못했습니다: 작업 스레드가 멈췄습니다",
                    "Could not save the connection list: the worker thread stopped"
                )
                .into())
            });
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

/// `io`에 `dir`의 파일 읽기를 보낸다. 읽은 파일은 `disk`에 두고, 다 읽으면 상태를 바꾼다.
fn start_loading(
    dir: Option<PathBuf>,
    io: Option<Arc<IoWorker>>,
    disk: SharedDisk,
    cx: &mut Context<ConnectionStore>,
) -> Result<(Arc<IoWorker>, Task<()>), StoreState> {
    let dir = dir.ok_or_else(|| {
        unreadable(
            tr!(
                "OS 설정 폴더를 찾지 못했습니다",
                "Could not find the OS settings folder"
            ),
            None,
        )
    })?;
    let io = io.ok_or_else(|| {
        unreadable(
            tr!(
                "작업 스레드를 띄우지 못했습니다",
                "Could not start the worker thread"
            ),
            None,
        )
    })?;
    let path = dir.join(CONNECTIONS_FILE);
    let load = io.run(move || {
        StoredConnections::load(dir).map(|(file, list)| {
            lock_disk(&disk).file = Some(file);
            list
        })
    });
    let task = cx.spawn(async move |this, cx| {
        let result = load.await;
        this.update(cx, |store, cx| {
            store.state = match result {
                Some(Ok(list)) => {
                    store.list = list;
                    StoreState::Ready
                }
                Some(Err(err)) => unreadable(&err.to_string(), Some(&path)),
                None => unreadable(
                    tr!("작업 스레드가 멈췄습니다", "The worker thread stopped"),
                    Some(&path),
                ),
            };
            cx.notify();
        })
        .ok();
    });
    Ok((io, task))
}

/// 목록을 파일에 쓰고, 성공하면 남긴 키체인 일과 `secrets`를 차례로 한다. 실패하면 `secrets`를 남긴다. 다시 한
/// 일이 또 실패하면 남기지 않는다(끝없이 다시 하지 않는다). 처음 실패 문구를 돌려준다.
fn save_and_sync(
    disk: &Mutex<DiskState>,
    keychain: &Keychain,
    list: &ConnectionList,
    secrets: Vec<SecretJob>,
) -> Result<(), String> {
    let mut disk = lock_disk(disk);
    let saved = match disk.file.as_mut() {
        Some(file) => file.save(list).map_err(|err| {
            diagnostics::record(Event::SaveFailed {
                file: SavedFile::Connections,
                error: ErrorKind::of_file(save_error_name(&err), &err),
            });
            save_error_text(&err)
        }),
        // 읽기가 끝나야(목록을 고칠 수 있어야) 저장한다. 오지 않는 길이다.
        None => Err(tr!(
            "연결 목록을 저장하지 못했습니다: 파일을 아직 읽지 않았습니다",
            "Could not save the connection list: the file has not been read yet"
        )
        .to_owned()),
    };
    if let Err(err) = saved {
        disk.pending.extend(secrets);
        return Err(err);
    }
    let earlier = std::mem::take(&mut disk.pending);
    earlier
        .into_iter()
        .chain(secrets)
        .map(|job| apply_secrets(keychain, &job))
        // 모두 하고 처음 실패를 고른다.
        .collect::<Vec<_>>()
        .into_iter()
        .collect()
}

/// 로그에 남길 이름.
fn save_error_name(err: &SaveError) -> &'static str {
    match err {
        SaveError::Changed => "changed-outside",
        SaveError::Io(_) => "write",
    }
}

fn save_error_text(err: &SaveError) -> String {
    match err {
        SaveError::Changed => tr!(
            "다른 곳에서 연결 파일이 바뀌어 이 변경을 저장하지 않았습니다. 앱을 다시 열면 \
                 바뀐 파일을 읽습니다(이 창의 변경은 사라집니다)",
            "This change was not saved because the connection file was changed elsewhere. \
                 Reopen the app to read the changed file (changes in this window will be lost)"
        )
        .to_owned(),
        SaveError::Io(_) => {
            tr_format!(
                "연결 목록을 저장하지 못했습니다: {err}. 앱을 닫으면 이 변경은 사라집니다",
                "Could not save the connection list: {err}. This change will be lost when you \
                 close the app"
            )
        }
    }
}

/// 연결 하나의 키체인 일을 한다.
fn apply_secrets(keychain: &Keychain, job: &SecretJob) -> Result<(), String> {
    let id = job.id;
    for_each_secret(|kind| match job.changes.get(kind) {
        SecretChange::Keep => Ok(()),
        SecretChange::Set(secret) => set_secret(keychain, id, kind, secret),
        SecretChange::Delete => delete_secret(keychain, id, kind),
    })
}

/// 새 비밀값을 쓴다. 쓰지 못하면 옛 항목을 지워 연결할 때 묻게 한다(18-11). 남겨 두면 옛 값으로 연결한다.
fn set_secret(
    keychain: &Keychain,
    id: ConnectionId,
    kind: SecretKind,
    secret: &Password,
) -> Result<(), String> {
    let Err(err) = keychain.set_secret(id, kind, secret) else {
        return Ok(());
    };
    diagnostics::record_save_failure(SavedFile::Keychain, &err);
    let label = kind.label();
    Err(match keychain.delete_secret(id, kind) {
        Ok(()) => tr_format!(
            "{label}를 키체인에 저장하지 못했습니다: {err}. 연결할 때 묻습니다",
            "Could not save the {label} to the keychain: {err}. You will be asked when you connect"
        ),
        Err(_) => tr_format!(
            "{label}를 키체인에 저장하지 못했고 이전 {label}도 지우지 못했습니다: {err}. 연결하면 \
             이전 {label}를 씁니다",
            "Could not save the {label} to the keychain or delete the previous {label}: {err}. \
             The previous {label} will be used when you connect"
        ),
    })
}

/// 파일 저장이 실패해 남긴 일 가운데 이 연결·종류의 마지막 일. 없거나 그대로 두는 일이면 `None`이다.
fn pending_secret(pending: &[SecretJob], id: ConnectionId, kind: SecretKind) -> Option<SecretRead> {
    pending
        .iter()
        .rev()
        .filter(|job| job.id == id)
        .find_map(|job| match job.changes.get(kind) {
            SecretChange::Keep => None,
            SecretChange::Set(secret) => Some(Ok(Some(secret.clone()))),
            SecretChange::Delete => Some(Ok(None)),
        })
}

/// 비밀값 종류마다 `change`를 한다. 하나가 실패해도 나머지를 하고, 처음 실패를 돌려준다.
fn for_each_secret(change: impl Fn(SecretKind) -> Result<(), String>) -> Result<(), String> {
    // 배열의 `map`이 모두 하고, `collect`가 처음 실패를 고른다.
    SecretKind::ALL.map(change).into_iter().collect()
}

fn delete_secret(keychain: &Keychain, id: ConnectionId, kind: SecretKind) -> Result<(), String> {
    keychain.delete_secret(id, kind).map_err(|err| {
        diagnostics::record_save_failure(SavedFile::Keychain, &err);
        tr_format!(
            "{}를 키체인에서 지우지 못했습니다: {err}",
            "Could not delete the {} from the keychain: {err}",
            kind.label()
        )
    })
}

/// `chosen`에서 DBeaver 연결 파일을 찾아 읽는다.
fn read_dbeaver_at(chosen: DbeaverDir) -> Result<DbeaverWorkspace, String> {
    let chosen = match chosen {
        DbeaverDir::Given(dir) => dir,
        DbeaverDir::Os => default_dbeaver_dir().ok_or_else(|| NO_DBEAVER_DIR.get().to_owned())?,
    };
    let dir = find_dbeaver_dir(&chosen).ok_or_else(|| {
        tr_format!(
            "{}에서 DBeaver 연결 파일({DATA_SOURCES_FILE})을 찾지 못했습니다",
            "Could not find the DBeaver connection file ({DATA_SOURCES_FILE}) in {}",
            chosen.display()
        )
    })?;
    read_dbeaver(&dir).map_err(|err| err.to_string())
}

fn worker_stopped() -> KeychainError {
    KeychainError::Access(tr!("작업 스레드가 멈췄습니다", "The worker thread stopped").into())
}

/// 읽기 실패 문구. 경로가 있으면 사용자가 고칠 파일을 알려 준다.
fn unreadable(cause: &str, path: Option<&Path>) -> StoreState {
    let message = match path {
        Some(path) => tr_format!(
            "연결 목록을 읽지 못했습니다: {cause}. 파일을 고치거나 옮긴 뒤 앱을 다시 여세요: {}",
            "Could not read the connection list: {cause}. Fix or move the file, then reopen the \
             app: {}",
            path.display()
        ),
        None => tr_format!(
            "연결 목록을 읽지 못했습니다: {cause}",
            "Could not read the connection list: {cause}"
        ),
    };
    StoreState::Unreadable { message }
}
