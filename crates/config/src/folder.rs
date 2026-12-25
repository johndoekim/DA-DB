//! 연결 폴더(#73). 연결 목록에 폴더 나무와 연결의 배치를 더한다. I/O가 없는 순수 함수다.
//!
//! 폴더는 id로 가리킨다. 이름을 바꿔도 그 안의 연결과 폴더는 그대로다. 배치(연결이 든 폴더)는 프로필이 아니라
//! 목록이 든다. 편집 대화상자가 프로필을 새로 만들어 바꿔도 연결이 든 폴더는 바뀌지 않는다.
//!
//! 폴더는 중첩된다. 이름 검사(빈 이름, 같은 위 폴더 아래 같은 이름)는 사용자가 만들거나 바꿀 때만 한다. 파일에서
//! 읽은 이름은 그대로 받는다. 손으로 고친 파일이나 가져온 폴더에서 이름이 겹쳐도 연결을 잃지 않게 한다.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::time::SystemTime;

use dadb_core::{tr, tr_format};
use serde::{Deserialize, Serialize};

use crate::profile::{ConnectionId, ConnectionProfile, unique_nanos};

/// 폴더 id. 이름을 바꿔도 바뀌지 않는다. 파일에는 연결 id처럼 10진 문자열로 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FolderId(pub u64);

impl FolderId {
    /// `now`의 epoch 나노초로 만든다. `existing`에 이미 있으면 겹치지 않을 때까지 1씩 올린다.
    #[must_use]
    pub fn new_unique(existing: impl IntoIterator<Item = FolderId>, now: SystemTime) -> Self {
        let taken: Vec<u64> = existing.into_iter().map(|id| id.0).collect();
        FolderId(unique_nanos(&taken, now))
    }
}

impl fmt::Display for FolderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Serialize for FolderId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for FolderId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse::<u64>().map(FolderId).map_err(|_| {
            serde::de::Error::custom(tr_format!(
                "폴더 id는 10진 숫자 문자열이어야 합니다: {text:?}",
                "A folder id must be a string of decimal digits: {text:?}"
            ))
        })
    }
}

/// 폴더 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionFolder {
    /// 바뀌지 않는 id.
    pub id: FolderId,
    /// 패널에 보이는 이름.
    pub name: String,
    /// 위 폴더. 없으면 맨 위 폴더다.
    pub parent: Option<FolderId>,
}

/// 폴더에 넣거나 옮길 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderItem {
    /// 저장된 연결.
    Connection(ConnectionId),
    /// 폴더(그 아래 것과 함께 옮긴다).
    Folder(FolderId),
}

/// 옮기기 메뉴의 항목 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveTarget {
    /// 옮겨 갈 폴더. `None`은 맨 위다.
    pub to: Option<FolderId>,
    /// 옮길 수 있는지.
    pub state: TargetState,
}

/// 옮겨 갈 곳의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetState {
    /// 옮길 수 있다.
    Open,
    /// 지금 있는 곳이다(옮길 수 없다).
    Current,
    /// 같은 이름의 폴더가 이미 있다(폴더를 옮길 때만, 옮길 수 없다).
    NameTaken,
}

/// 폴더 바로 아래에 든 것의 수.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FolderContents {
    /// 바로 아래 폴더 수.
    pub folders: usize,
    /// 바로 아래 연결 수.
    pub connections: usize,
}

/// 폴더를 만들거나 바꾸거나 옮기지 못했다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FolderError {
    /// 이름이 비었다(공백만 있어도).
    #[error("{}", tr!("폴더 이름이 비었습니다", "The folder name is empty"))]
    EmptyName,
    /// 같은 위 폴더 아래 같은 이름의 폴더가 있다.
    #[error("{}", tr!(
        "같은 곳에 이름이 같은 폴더가 있습니다",
        "A folder with this name already exists here"
    ))]
    NameTaken,
    /// 가리킨 폴더가 없다.
    #[error("{}", tr!("폴더가 없습니다", "The folder does not exist"))]
    NoSuchFolder,
    /// 가리킨 연결이 없다.
    #[error("{}", tr!("연결이 없습니다", "The connection does not exist"))]
    NoSuchConnection,
    /// 폴더를 자기나 자기 아래 폴더로 옮기려 했다.
    #[error("{}", tr!(
        "폴더를 자기 안으로 옮길 수 없습니다",
        "A folder cannot be moved into itself"
    ))]
    IntoItself,
}

impl FolderError {
    /// 화면 글.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::EmptyName => tr!("폴더 이름을 입력하세요", "Enter a folder name"),
            Self::NameTaken => tr!(
                "같은 곳에 이름이 같은 폴더가 있습니다",
                "A folder with this name already exists here"
            ),
            Self::NoSuchFolder => tr!(
                "폴더가 없습니다(다른 곳에서 지웠습니다)",
                "The folder no longer exists (it was deleted somewhere else)"
            ),
            Self::NoSuchConnection => tr!(
                "연결이 없습니다(다른 곳에서 지웠습니다)",
                "The connection no longer exists (it was deleted somewhere else)"
            ),
            Self::IntoItself => tr!(
                "폴더를 자기 안으로 옮길 수 없습니다",
                "A folder cannot be moved into itself"
            ),
        }
    }
}

/// 저장된 연결과 폴더. 파일 하나의 내용이다.
///
/// 연결과 폴더의 순서는 파일 순서(만든 순서)다. 배치에 없는 연결은 맨 위에 있다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnectionList {
    connections: Vec<ConnectionProfile>,
    folders: Vec<ConnectionFolder>,
    /// 폴더에 든 연결.
    placement: HashMap<ConnectionId, FolderId>,
}

impl ConnectionList {
    /// 폴더 없이 모두 맨 위에 둔 목록.
    #[must_use]
    pub fn new(connections: Vec<ConnectionProfile>) -> Self {
        Self {
            connections,
            ..Self::default()
        }
    }

    /// 파일에서 읽은 것으로 만든다. 연결마다 든 폴더를 함께 받는다.
    ///
    /// # Errors
    ///
    /// 폴더 id가 겹치거나, 위 폴더가 없거나, 위 폴더를 따라가면 자기에게 돌아오거나, 연결이 없는 폴더에 들었으면
    /// 그 설명. 연결과 폴더는 몇 번째인지(1부터)와 id로 가리킨다.
    pub fn from_parts(
        entries: Vec<(ConnectionProfile, Option<FolderId>)>,
        folders: Vec<ConnectionFolder>,
    ) -> Result<Self, String> {
        let mut ids = HashSet::new();
        if let Some(folder) = folders.iter().find(|folder| !ids.insert(folder.id)) {
            return Err(tr_format!(
                "폴더 id {}가 두 번 나옵니다",
                "Folder id {} appears twice",
                folder.id
            ));
        }
        for (folder, number) in folders.iter().zip(1..) {
            if let Some(parent) = folder.parent.filter(|parent| !ids.contains(parent)) {
                return Err(tr_format!(
                    "{number}번째 폴더: 상위 폴더 {parent}가 없습니다",
                    "Folder {number}: parent folder {parent} does not exist"
                ));
            }
        }
        let parents: HashMap<FolderId, Option<FolderId>> = folders
            .iter()
            .map(|folder| (folder.id, folder.parent))
            .collect();
        for (folder, number) in folders.iter().zip(1..) {
            if !reaches_top(&parents, folder.id) {
                return Err(tr_format!(
                    "{number}번째 폴더: 상위 폴더를 따라가도 맨 위에 닿지 않습니다(순환)",
                    "Folder {number}: following its parent folders never reaches the top (cycle)"
                ));
            }
        }
        let mut connections = Vec::with_capacity(entries.len());
        let mut placement = HashMap::new();
        for ((profile, folder), number) in entries.into_iter().zip(1..) {
            if let Some(folder) = folder {
                if !ids.contains(&folder) {
                    return Err(tr_format!(
                        "{number}번째 연결: 폴더 {folder}가 없습니다",
                        "Connection {number}: folder {folder} does not exist"
                    ));
                }
                placement.insert(profile.id, folder);
            }
            connections.push(profile);
        }
        Ok(Self {
            connections,
            folders,
            placement,
        })
    }

    /// 연결(파일 순서).
    #[must_use]
    pub fn connections(&self) -> &[ConnectionProfile] {
        &self.connections
    }

    /// 연결만 꺼낸다.
    #[must_use]
    pub fn into_connections(self) -> Vec<ConnectionProfile> {
        self.connections
    }

    /// 폴더(파일 순서).
    #[must_use]
    pub fn folders(&self) -> &[ConnectionFolder] {
        &self.folders
    }

    /// `id` 폴더.
    #[must_use]
    pub fn folder(&self, id: FolderId) -> Option<&ConnectionFolder> {
        self.folders.iter().find(|folder| folder.id == id)
    }

    /// 연결이 든 폴더. 맨 위면 `None`이다.
    #[must_use]
    pub fn folder_of(&self, id: ConnectionId) -> Option<FolderId> {
        self.placement.get(&id).copied()
    }

    /// 연결을 더하거나(새 id) 바꾼다(같은 id, 같은 자리). 바꿀 때는 든 폴더가 그대로이고 `folder`를 보지 않는다.
    /// 새 연결은 `folder`에 둔다. 그 폴더가 없으면 맨 위다.
    pub fn upsert(&mut self, profile: ConnectionProfile, folder: Option<FolderId>) {
        let id = profile.id;
        if let Some(slot) = self.connections.iter_mut().find(|p| p.id == id) {
            *slot = profile;
            return;
        }
        self.connections.push(profile);
        if let Some(folder) = folder.filter(|folder| self.folder(*folder).is_some()) {
            self.placement.insert(id, folder);
        }
    }

    /// 연결과 그 배치를 지운다.
    pub fn remove_connection(&mut self, id: ConnectionId) {
        self.connections.retain(|profile| profile.id != id);
        self.placement.remove(&id);
    }

    /// `parent` 안에 폴더를 만든다. 이름은 앞뒤 공백을 뗀다.
    ///
    /// # Errors
    ///
    /// 이름이 비었거나 같은 곳에 같은 이름이 있으면, 또는 `parent`가 없으면 [`FolderError`].
    pub fn add_folder(
        &mut self,
        name: &str,
        parent: Option<FolderId>,
        now: SystemTime,
    ) -> Result<FolderId, FolderError> {
        self.check_folder(parent)?;
        let name = self.checked_name(name, parent, None)?;
        let id = FolderId::new_unique(self.folders.iter().map(|folder| folder.id), now);
        self.folders.push(ConnectionFolder { id, name, parent });
        Ok(id)
    }

    /// 폴더 이름을 바꾼다. 이름은 앞뒤 공백을 뗀다.
    ///
    /// # Errors
    ///
    /// 폴더가 없거나, 이름이 비었거나, 같은 곳에 같은 이름의 다른 폴더가 있으면 [`FolderError`].
    pub fn rename_folder(&mut self, id: FolderId, name: &str) -> Result<(), FolderError> {
        let parent = self.folder(id).ok_or(FolderError::NoSuchFolder)?.parent;
        let name = self.checked_name(name, parent, Some(id))?;
        if let Some(folder) = self.folders.iter_mut().find(|folder| folder.id == id) {
            folder.name = name;
        }
        Ok(())
    }

    /// 폴더를 지운다. 바로 아래의 폴더와 연결은 그 위 폴더(맨 위 폴더면 맨 위)로 옮긴다. 연결은 지우지 않는다.
    /// 옮긴 폴더의 이름이 옮겨 간 곳의 폴더와 겹쳐도 옮긴다.
    ///
    /// # Errors
    ///
    /// 폴더가 없으면 [`FolderError::NoSuchFolder`].
    pub fn remove_folder(&mut self, id: FolderId) -> Result<(), FolderError> {
        let parent = self.folder(id).ok_or(FolderError::NoSuchFolder)?.parent;
        self.folders.retain(|folder| folder.id != id);
        for folder in &mut self.folders {
            if folder.parent == Some(id) {
                folder.parent = parent;
            }
        }
        match parent {
            Some(parent) => {
                for folder in self.placement.values_mut() {
                    if *folder == id {
                        *folder = parent;
                    }
                }
            }
            None => self.placement.retain(|_, folder| *folder != id),
        }
        Ok(())
    }

    /// 폴더 바로 아래에 든 것의 수. 폴더가 없으면 0이다.
    #[must_use]
    pub fn contents(&self, id: FolderId) -> FolderContents {
        FolderContents {
            folders: self
                .folders
                .iter()
                .filter(|folder| folder.parent == Some(id))
                .count(),
            connections: self.placement.values().filter(|f| **f == id).count(),
        }
    }

    /// 연결이나 폴더를 `to`(없으면 맨 위)로 옮긴다. 이미 거기 있으면 아무것도 하지 않는다.
    ///
    /// # Errors
    ///
    /// 옮길 것이나 `to`가 없으면, 폴더를 자기나 자기 아래로 옮기면, 옮겨 간 곳에 같은 이름의 폴더가 있으면
    /// [`FolderError`].
    pub fn move_item(&mut self, item: FolderItem, to: Option<FolderId>) -> Result<(), FolderError> {
        self.check_folder(to)?;
        match item {
            FolderItem::Connection(id) => {
                if !self.connections.iter().any(|profile| profile.id == id) {
                    return Err(FolderError::NoSuchConnection);
                }
                match to {
                    Some(to) => self.placement.insert(id, to),
                    None => self.placement.remove(&id),
                };
                Ok(())
            }
            FolderItem::Folder(id) => {
                let folder = self.folder(id).ok_or(FolderError::NoSuchFolder)?;
                if folder.parent == to {
                    return Ok(());
                }
                if to.is_some_and(|to| self.is_within(to, id)) {
                    return Err(FolderError::IntoItself);
                }
                let name = folder.name.clone();
                if self.name_taken(&name, to, Some(id)) {
                    return Err(FolderError::NameTaken);
                }
                if let Some(folder) = self.folders.iter_mut().find(|folder| folder.id == id) {
                    folder.parent = to;
                }
                Ok(())
            }
        }
    }

    /// 맨 위 폴더부터 `id`까지의 이름. 폴더가 없으면 비었다.
    #[must_use]
    pub fn path(&self, id: FolderId) -> Vec<&str> {
        let mut names = Vec::new();
        let mut at = Some(id);
        // 읽을 때 순환을 거르지만, 폴더 수보다 많이 올라가지 않게 막아 둔다.
        for _ in 0..=self.folders.len() {
            let Some(folder) = at.and_then(|id| self.folder(id)) else {
                break;
            };
            names.push(folder.name.as_str());
            at = folder.parent;
        }
        names.reverse();
        names
    }

    /// `item`을 옮길 수 있는 곳. 맨 위가 먼저이고, 이어서 폴더를 패널 순서(위 폴더 다음에 그 아래 폴더)로
    /// 둔다. 폴더를 옮길 때는 자기와 자기 아래 폴더를 뺀다. 지금 있는 곳은 [`TargetState::Current`], 폴더를
    /// 옮길 때 같은 이름의 폴더가 있는 곳은 [`TargetState::NameTaken`]이다([`Self::move_item`]이 거절한다).
    #[must_use]
    pub fn move_targets(&self, item: FolderItem) -> Vec<MoveTarget> {
        let moving = match item {
            FolderItem::Connection(id) => Moving {
                now: self.folder_of(id),
                folder: None,
            },
            FolderItem::Folder(id) => Moving {
                now: self.folder(id).and_then(|folder| folder.parent),
                folder: self.folder(id).map(|folder| (id, folder.name.as_str())),
            },
        };
        let mut targets = vec![self.target(None, &moving)];
        self.push_targets(None, &moving, &mut targets);
        targets
    }

    fn push_targets(
        &self,
        parent: Option<FolderId>,
        moving: &Moving<'_>,
        targets: &mut Vec<MoveTarget>,
    ) {
        for folder in &self.folders {
            if folder.parent != parent || moving.folder.is_some_and(|(id, _)| id == folder.id) {
                continue;
            }
            targets.push(self.target(Some(folder.id), moving));
            self.push_targets(Some(folder.id), moving, targets);
        }
    }

    fn target(&self, to: Option<FolderId>, moving: &Moving<'_>) -> MoveTarget {
        let state = if moving.now == to {
            TargetState::Current
        } else if moving
            .folder
            .is_some_and(|(id, name)| self.name_taken(name, to, Some(id)))
        {
            TargetState::NameTaken
        } else {
            TargetState::Open
        };
        MoveTarget { to, state }
    }

    /// `folder`가 `ancestor`이거나 그 아래에 있는지.
    #[must_use]
    pub fn is_within(&self, folder: FolderId, ancestor: FolderId) -> bool {
        let mut at = Some(folder);
        for _ in 0..=self.folders.len() {
            match at {
                Some(id) if id == ancestor => return true,
                Some(id) => at = self.folder(id).and_then(|folder| folder.parent),
                None => return false,
            }
        }
        false
    }

    /// `name`이 연결 이름으로 쓰이지 않았으면 그대로, 쓰였으면 `name (2)`, `name (3)`… 가운데 빈 첫 이름.
    #[must_use]
    pub fn unique_name(&self, name: &str) -> String {
        if self.connection_name_taken(name) {
            self.numbered_name(name)
        } else {
            name.to_owned()
        }
    }

    /// `name` 연결을 복제할 때의 이름. 끝의 ` (번호)`를 떼고 `이름 (2)`부터 빈 첫 번호를 붙인다.
    ///
    /// `A`를 복제하면 `A (2)`, `A (2)`가 있으면 `A (3)`이다. `A (2)`를 복제해도 `A (3)`처럼 같은 줄기에서 번호를
    /// 잇는다.
    #[must_use]
    pub fn copy_name(&self, name: &str) -> String {
        self.numbered_name(copy_stem(name))
    }

    /// `stem (2)`, `stem (3)`… 가운데 연결 이름으로 쓰이지 않은 첫 이름.
    fn numbered_name(&self, stem: &str) -> String {
        // 연결 수보다 하나 많은 번호를 보면 그 가운데 빈 번호가 꼭 있다.
        (2..=self.connections.len() + 2)
            .map(|number| format!("{stem} ({number})"))
            .find(|candidate| !self.connection_name_taken(candidate))
            .expect("연결 수보다 많은 번호 가운데 하나는 비어 있다")
    }

    fn connection_name_taken(&self, name: &str) -> bool {
        self.connections.iter().any(|profile| profile.name == name)
    }

    /// `parent`가 `None`(맨 위)이거나 있는 폴더인지.
    fn check_folder(&self, parent: Option<FolderId>) -> Result<(), FolderError> {
        match parent {
            Some(id) if self.folder(id).is_none() => Err(FolderError::NoSuchFolder),
            _ => Ok(()),
        }
    }

    /// 앞뒤 공백을 뗀 이름. 비었거나, `parent` 아래에 `except`가 아닌 같은 이름의 폴더가 있으면 거절한다.
    fn checked_name(
        &self,
        name: &str,
        parent: Option<FolderId>,
        except: Option<FolderId>,
    ) -> Result<String, FolderError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(FolderError::EmptyName);
        }
        if self.name_taken(name, parent, except) {
            return Err(FolderError::NameTaken);
        }
        Ok(name.to_owned())
    }

    fn name_taken(&self, name: &str, parent: Option<FolderId>, except: Option<FolderId>) -> bool {
        self.folders.iter().any(|folder| {
            folder.parent == parent && Some(folder.id) != except && folder.name == name
        })
    }
}

/// 옮기는 것: 지금 든 곳과, 폴더면 그 id와 이름.
struct Moving<'a> {
    now: Option<FolderId>,
    folder: Option<(FolderId, &'a str)>,
}

/// 복제 이름의 줄기: 끝의 ` (번호)`를 뗀 이름. 떼면 비는 이름은 그대로 둔다.
fn copy_stem(name: &str) -> &str {
    let Some(inner) = name.strip_suffix(')') else {
        return name;
    };
    let Some((stem, number)) = inner.rsplit_once(" (") else {
        return name;
    };
    if stem.is_empty() || number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return name;
    }
    stem
}

/// `id`에서 위 폴더를 따라가면 맨 위에 닿는지. 순환이 없으면 폴더 수만큼 올라가기 전에 닿는다. 자기가 순환에
/// 들었거나 순환 아래에 매달렸으면 닿지 않는다.
fn reaches_top(parents: &HashMap<FolderId, Option<FolderId>>, id: FolderId) -> bool {
    let mut at = Some(id);
    for _ in 0..=parents.len() {
        match at {
            None => return true,
            Some(id) => at = parents.get(&id).copied().flatten(),
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use dadb_core::{AccessMode, CommitMode};

    use super::{
        ConnectionFolder, ConnectionList, FolderContents, FolderError, FolderId, FolderItem,
        MoveTarget, TargetState,
    };
    use crate::profile::{ConnectionId, ConnectionProfile, ConnectionTag, ProfileTarget};

    /// `micros` 마이크로초 시각. 폴더 id는 그 나노초(`micros * 1000`)다. Windows 시각은 100 ns 단위라 나노초로
    /// 주면 잘린다.
    fn at(micros: u64) -> std::time::SystemTime {
        UNIX_EPOCH + Duration::from_micros(micros)
    }

    fn profile(id: u64) -> ConnectionProfile {
        ConnectionProfile {
            id: ConnectionId(id),
            name: format!("연결 {id}"),
            driver: "sqlite".into(),
            target: ProfileTarget::File {
                path: format!("/db/{id}.db").into(),
            },
            access: AccessMode::ReadWrite,
            tag: ConnectionTag::Untagged,
            commit: CommitMode::Auto,
        }
    }

    fn folder(id: u64, name: &str, parent: Option<u64>) -> ConnectionFolder {
        ConnectionFolder {
            id: FolderId(id),
            name: name.into(),
            parent: parent.map(FolderId),
        }
    }

    /// 운영(10) ⊃ 서울(11) ⊃ 연결 2, 운영 ⊃ 연결 1, 개발(12), 맨 위 연결 3.
    fn sample() -> ConnectionList {
        ConnectionList::from_parts(
            vec![
                (profile(1), Some(FolderId(10))),
                (profile(2), Some(FolderId(11))),
                (profile(3), None),
            ],
            vec![
                folder(10, "운영", None),
                folder(11, "서울", Some(10)),
                folder(12, "개발", None),
            ],
        )
        .unwrap()
    }

    fn names(list: &ConnectionList) -> Vec<(&str, Option<u64>)> {
        list.folders()
            .iter()
            .map(|folder| (folder.name.as_str(), folder.parent.map(|p| p.0)))
            .collect()
    }

    fn named(names: &[&str]) -> ConnectionList {
        ConnectionList::new(
            names
                .iter()
                .zip(1..)
                .map(|(name, id)| ConnectionProfile {
                    name: (*name).into(),
                    ..profile(id)
                })
                .collect(),
        )
    }

    #[test]
    fn copy_name_numbers_from_two() {
        assert_eq!(named(&["A"]).copy_name("A"), "A (2)");
        assert_eq!(named(&["A", "A (2)"]).copy_name("A"), "A (3)");
        // 복제본을 복제해도 같은 줄기에서 번호를 잇는다.
        assert_eq!(named(&["A", "A (2)"]).copy_name("A (2)"), "A (3)");
        // 빈 번호를 먼저 쓴다.
        assert_eq!(named(&["A", "A (3)"]).copy_name("A"), "A (2)");
        assert_eq!(named(&["A", "A (3)"]).copy_name("A (3)"), "A (2)");
        // 번호가 아닌 괄호, 떼면 비는 이름은 줄기 그대로다.
        assert_eq!(named(&["B (운영)"]).copy_name("B (운영)"), "B (운영) (2)");
        assert_eq!(named(&["(7)"]).copy_name("(7)"), "(7) (2)");
        assert_eq!(named(&["C ()"]).copy_name("C ()"), "C () (2)");
    }

    #[test]
    fn unique_name_keeps_free_name() {
        let list = named(&["A", "A (2)"]);
        assert_eq!(list.unique_name("B"), "B");
        assert_eq!(list.unique_name("A"), "A (3)");
        assert_eq!(list.unique_name("A (2)"), "A (2) (2)");
    }

    #[test]
    fn add_rename_remove_folder() {
        let mut list = ConnectionList::new(vec![profile(1)]);

        let id = list.add_folder("  운영 ", None, at(5)).unwrap();
        assert_eq!(id, FolderId(5000));
        let child = list.add_folder("서울", Some(id), at(5)).unwrap();
        assert_eq!(
            child,
            FolderId(5001),
            "같은 시각이면 겹치지 않게 1을 올린다"
        );
        list.rename_folder(child, "부산").unwrap();
        assert_eq!(names(&list), [("운영", None), ("부산", Some(5000))]);

        list.remove_folder(child).unwrap();
        assert_eq!(names(&list), [("운영", None)]);
        assert_eq!(list.connections().len(), 1);
    }

    #[test]
    fn names_are_trimmed_and_checked() {
        let mut list = sample();

        assert_eq!(
            list.add_folder("   ", None, at(1)),
            Err(FolderError::EmptyName)
        );
        assert_eq!(
            list.add_folder(" 운영", None, at(1)),
            Err(FolderError::NameTaken)
        );
        assert_eq!(
            list.add_folder("운영", Some(FolderId(12)), at(1)),
            Ok(FolderId(1000)),
            "다른 위 폴더면 같은 이름을 받는다"
        );
        assert!(
            list.add_folder("서울 ", Some(FolderId(10)), at(2)).is_err(),
            "같은 위 폴더 아래 같은 이름"
        );
        assert!(list.add_folder("SEOUL", Some(FolderId(10)), at(2)).is_ok());
        assert!(
            list.add_folder("seoul", Some(FolderId(10)), at(3)).is_ok(),
            "대소문자가 다르면 다른 이름이다"
        );
        assert_eq!(
            list.add_folder("새", Some(FolderId(99)), at(4)),
            Err(FolderError::NoSuchFolder)
        );

        assert_eq!(list.rename_folder(FolderId(11), " 서울 "), Ok(()));
        assert_eq!(
            list.rename_folder(FolderId(11), "SEOUL"),
            Err(FolderError::NameTaken)
        );
        assert_eq!(
            list.rename_folder(FolderId(10), ""),
            Err(FolderError::EmptyName)
        );
        assert_eq!(
            list.rename_folder(FolderId(99), "x"),
            Err(FolderError::NoSuchFolder)
        );
    }

    #[test]
    fn remove_folder_moves_contents_up() {
        let mut list = sample();

        list.remove_folder(FolderId(10)).unwrap();
        assert_eq!(names(&list), [("서울", None), ("개발", None)]);
        assert_eq!(
            list.folder_of(ConnectionId(1)),
            None,
            "맨 위 폴더 안의 연결은 맨 위로"
        );
        assert_eq!(list.folder_of(ConnectionId(2)), Some(FolderId(11)));
        assert_eq!(list.connections().len(), 3, "연결은 지우지 않는다");

        let mut list = sample();
        list.remove_folder(FolderId(11)).unwrap();
        assert_eq!(
            list.folder_of(ConnectionId(2)),
            Some(FolderId(10)),
            "가운데 폴더 안의 연결은 그 위 폴더로"
        );
        assert_eq!(
            list.remove_folder(FolderId(11)),
            Err(FolderError::NoSuchFolder)
        );
    }

    #[test]
    fn contents_count_direct_children() {
        let list = sample();

        assert_eq!(
            list.contents(FolderId(10)),
            FolderContents {
                folders: 1,
                connections: 1
            }
        );
        assert_eq!(list.contents(FolderId(12)), FolderContents::default());
    }

    #[test]
    fn move_folder_refuses_itself_and_below() {
        let mut list = sample();

        assert_eq!(
            list.move_item(FolderItem::Folder(FolderId(10)), Some(FolderId(10))),
            Err(FolderError::IntoItself)
        );
        assert_eq!(
            list.move_item(FolderItem::Folder(FolderId(10)), Some(FolderId(11))),
            Err(FolderError::IntoItself)
        );
        list.add_folder("서울", Some(FolderId(12)), at(1)).unwrap();
        assert_eq!(
            list.move_item(FolderItem::Folder(FolderId(11)), Some(FolderId(12))),
            Err(FolderError::NameTaken)
        );
        assert_eq!(
            list.move_item(FolderItem::Folder(FolderId(11)), Some(FolderId(99))),
            Err(FolderError::NoSuchFolder)
        );

        list.move_item(FolderItem::Folder(FolderId(11)), None)
            .unwrap();
        assert_eq!(list.folder(FolderId(11)).unwrap().parent, None);
        assert_eq!(
            list.folder_of(ConnectionId(2)),
            Some(FolderId(11)),
            "폴더를 옮기면 안의 연결이 따라간다"
        );
        list.move_item(FolderItem::Folder(FolderId(12)), Some(FolderId(10)))
            .unwrap();
        assert_eq!(list.path(FolderId(1000)), ["운영", "개발", "서울"]);
    }

    #[test]
    fn move_connection_to_root_and_back() {
        let mut list = sample();

        list.move_item(FolderItem::Connection(ConnectionId(2)), None)
            .unwrap();
        assert_eq!(list.folder_of(ConnectionId(2)), None);
        list.move_item(FolderItem::Connection(ConnectionId(3)), Some(FolderId(12)))
            .unwrap();
        assert_eq!(list.folder_of(ConnectionId(3)), Some(FolderId(12)));
        assert_eq!(
            list.move_item(FolderItem::Connection(ConnectionId(9)), None),
            Err(FolderError::NoSuchConnection)
        );
        assert_eq!(
            list.move_item(FolderItem::Connection(ConnectionId(3)), Some(FolderId(99))),
            Err(FolderError::NoSuchFolder)
        );
    }

    #[test]
    fn upsert_keeps_folder() {
        let mut list = sample();
        let mut edited = profile(2);
        edited.name = "고친 이름".into();

        list.upsert(edited, None);

        assert_eq!(list.folder_of(ConnectionId(2)), Some(FolderId(11)));
        assert_eq!(
            list.connections()[1].name,
            "고친 이름",
            "같은 자리를 바꾼다"
        );
    }

    #[test]
    fn new_connection_goes_to_folder() {
        let mut list = sample();

        list.upsert(profile(4), Some(FolderId(12)));
        list.upsert(profile(5), Some(FolderId(99)));

        assert_eq!(list.folder_of(ConnectionId(4)), Some(FolderId(12)));
        assert_eq!(list.folder_of(ConnectionId(5)), None, "없는 폴더면 맨 위");
        assert_eq!(list.connections().len(), 5);
    }

    #[test]
    fn removing_connection_drops_placement() {
        let mut list = sample();

        list.remove_connection(ConnectionId(1));

        assert_eq!(list.folder_of(ConnectionId(1)), None);
        assert_eq!(list.contents(FolderId(10)).connections, 0);
    }

    #[test]
    fn path_and_move_targets() {
        let list = sample();

        assert_eq!(list.path(FolderId(11)), ["운영", "서울"]);
        assert_eq!(list.path(FolderId(99)), Vec::<&str>::new());

        let target = |to: Option<u64>, state: TargetState| MoveTarget {
            to: to.map(FolderId),
            state,
        };
        let (open, current) = (TargetState::Open, TargetState::Current);
        assert_eq!(
            list.move_targets(FolderItem::Connection(ConnectionId(2))),
            [
                target(None, open),
                target(Some(10), open),
                target(Some(11), current),
                target(Some(12), open),
            ]
        );
        assert_eq!(
            list.move_targets(FolderItem::Folder(FolderId(10))),
            [target(None, current), target(Some(12), open)],
            "자기와 자기 아래 폴더는 뺀다"
        );
        assert_eq!(
            list.move_targets(FolderItem::Folder(FolderId(11))),
            [
                target(None, open),
                target(Some(10), current),
                target(Some(12), open)
            ]
        );
    }

    /// 폴더를 옮길 곳에 같은 이름의 폴더가 있으면 그곳은 고를 수 없다(`move_item`이 거절하는 곳과 같다).
    /// 연결은 이름 겹침이 없다.
    #[test]
    fn move_targets_mark_taken_names() {
        let mut list = sample();
        let other = list
            .add_folder(
                "서울",
                Some(FolderId(12)),
                UNIX_EPOCH + Duration::from_micros(7),
            )
            .unwrap();

        let states: Vec<_> = list
            .move_targets(FolderItem::Folder(other))
            .into_iter()
            .map(|target| (target.to.map(|id| id.0), target.state))
            .collect();
        assert_eq!(
            states,
            [
                (None, TargetState::Open),
                (Some(10), TargetState::NameTaken),
                (Some(11), TargetState::Open),
                (Some(12), TargetState::Current),
            ]
        );
        assert_eq!(
            list.move_item(FolderItem::Folder(other), Some(FolderId(10))),
            Err(FolderError::NameTaken)
        );
        assert!(
            list.move_targets(FolderItem::Connection(ConnectionId(3)))
                .iter()
                .all(|target| target.state != TargetState::NameTaken)
        );
    }

    #[test]
    fn from_parts_rejects_bad_tree() {
        let reject = |entries: Vec<(ConnectionProfile, Option<FolderId>)>,
                      folders: Vec<ConnectionFolder>| {
            ConnectionList::from_parts(entries, folders).unwrap_err()
        };

        assert_eq!(
            reject(vec![], vec![folder(1, "a", None), folder(1, "b", None)]),
            "폴더 id 1가 두 번 나옵니다"
        );
        assert_eq!(
            reject(vec![], vec![folder(1, "a", Some(2))]),
            "1번째 폴더: 상위 폴더 2가 없습니다"
        );
        assert_eq!(
            reject(vec![], vec![folder(1, "a", Some(1))]),
            "1번째 폴더: 상위 폴더를 따라가도 맨 위에 닿지 않습니다(순환)"
        );
        assert_eq!(
            reject(
                vec![],
                vec![
                    folder(3, "c", None),
                    folder(1, "a", Some(2)),
                    folder(2, "b", Some(1))
                ]
            ),
            "2번째 폴더: 상위 폴더를 따라가도 맨 위에 닿지 않습니다(순환)"
        );
        assert_eq!(
            reject(
                vec![(profile(1), None), (profile(2), Some(FolderId(9)))],
                vec![folder(1, "a", None)]
            ),
            "2번째 연결: 폴더 9가 없습니다"
        );
    }

    #[test]
    fn folder_hanging_below_a_loop_is_rejected() {
        // 4는 순환(1 ⇄ 2) 아래에 매달려 자기에게 돌아오지는 않지만, 맨 위에 닿지 못한다.
        let result = ConnectionList::from_parts(
            vec![],
            vec![
                folder(4, "d", Some(1)),
                folder(1, "a", Some(2)),
                folder(2, "b", Some(1)),
            ],
        );

        assert_eq!(
            result.unwrap_err(),
            "1번째 폴더: 상위 폴더를 따라가도 맨 위에 닿지 않습니다(순환)"
        );
    }

    #[test]
    fn duplicate_names_are_read() {
        let list = ConnectionList::from_parts(
            vec![],
            vec![folder(1, "운영", None), folder(2, "운영", None)],
        )
        .unwrap();

        assert_eq!(list.folders().len(), 2);
    }
}
