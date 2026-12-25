//! DBeaver 연결 정보 가져오기(#74).
//!
//! DBeaver 작업 공간의 프로젝트 폴더 `.dbeaver`에서 연결 파일(`data-sources*.json`)과 비밀번호 파일
//! (`credentials-config*.json`)을 읽는다. 형식과 출처는 Task #74 수행계획서 1절과 `architecture.md` "DBeaver
//! 가져오기"에 있다. 파일 읽기만 이 파일의 가장자리 함수이고, 바꾸는 판단은 `plan`의 순수 함수다.

mod credentials;
mod plan;
mod source;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use dadb_core::{plural, tr_format};
use serde_json::Value;
use zeroize::{Zeroize as _, Zeroizing};

pub use plan::{
    ImportItem, ImportOutcome, ImportPlan, ItemState, apply_import, dbeaver_driver_ids, plan_import,
};

use credentials::{StoredSecrets, decrypt_credentials};
use source::{ConnectionType, SourceConnection, parse_source};

/// 기본 저장소의 연결 파일.
pub const DATA_SOURCES_FILE: &str = "data-sources.json";
const DATA_SOURCES_PREFIX: &str = "data-sources";
const CREDENTIALS_PREFIX: &str = "credentials-config";
const JSON_EXT: &str = ".json";

/// OS별 DBeaver 데이터 폴더(`DBeaverData`). Windows·Linux는 `data`(`%APPDATA%`, `$XDG_DATA_HOME`) 아래, macOS는
/// `home/Library` 아래다(DBeaver 문서 "Workspace Location"). 앱이 OS 폴더를 찾아 넘긴다.
#[must_use]
pub fn dbeaver_data_dir(home: Option<&Path>, data: Option<&Path>) -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        home.map(|home| home.join("Library").join("DBeaverData"))
    } else {
        data.map(|data| data.join("DBeaverData"))
    }
}

/// 이 OS의 DBeaver 데이터 폴더. 처음 부를 때 OS 셸 API가 몇 ms 걸릴 수 있어 앱은 UI 스레드에서 부르지 않는다.
#[must_use]
pub fn default_dbeaver_dir() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        dbeaver_data_dir(dirs::home_dir().as_deref(), None)
    } else {
        dbeaver_data_dir(None, dirs::data_dir().as_deref())
    }
}

/// `chosen`이나 그 아래의 `.dbeaver`, `General/.dbeaver`, `workspace6/General/.dbeaver` 가운데 연결 파일이 있는 첫
/// 폴더. 사용자가 `DBeaverData`, 작업 공간, 프로젝트, `.dbeaver` 어느 것을 골라도 찾는다.
#[must_use]
pub fn find_dbeaver_dir(chosen: &Path) -> Option<PathBuf> {
    let general = Path::new("General").join(".dbeaver");
    [
        PathBuf::new(),
        PathBuf::from(".dbeaver"),
        general.clone(),
        Path::new("workspace6").join(general),
    ]
    .iter()
    .map(|sub| chosen.join(sub))
    .find(|dir| dir.join(DATA_SOURCES_FILE).is_file())
}

/// 읽은 DBeaver 프로젝트. 비밀번호를 들어 `Debug`를 두지 않는다.
pub struct DbeaverWorkspace {
    /// 읽은 `.dbeaver` 폴더.
    pub dir: PathBuf,
    connections: Vec<WorkspaceConnection>,
    types: Vec<ConnectionType>,
    /// 읽으며 생긴 알림(비밀번호 파일을 풀지 못함, 추가 저장소를 읽지 못함).
    pub notices: Vec<String>,
}

impl DbeaverWorkspace {
    /// 읽은 연결 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.connections.len()
    }

    /// 연결이 없는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.connections.is_empty()
    }
}

/// 연결 하나와 그 저장된 계정.
struct WorkspaceConnection {
    source: SourceConnection,
    secrets: StoredSecrets,
}

/// 작업 공간을 읽지 못한 까닭. 글은 경로와 위치만 담는다.
#[derive(Debug, thiserror::Error)]
pub enum DbeaverError {
    /// 연결 파일이 없다.
    #[error("{}", tr_format!(
        "DBeaver 연결 파일({DATA_SOURCES_FILE})을 찾지 못했습니다: {}",
        "Could not find the DBeaver connection file ({DATA_SOURCES_FILE}): {}",
        .0.display()
    ))]
    NotFound(PathBuf),
    /// 파일을 읽지 못했다.
    #[error("{}", tr_format!(
        "{}을 읽지 못했습니다: {message}",
        "Could not read {}: {message}",
        .path.display()
    ))]
    Io {
        /// 파일 경로.
        path: PathBuf,
        /// OS 오류 글.
        message: String,
    },
    /// JSON 문법이 맞지 않는다.
    #[error("{}", tr_format!(
        "{}을 읽지 못했습니다: {line}행 {column}열의 JSON이 잘못됐습니다",
        "Could not read {}: invalid JSON at line {line}, column {column}",
        .path.display()
    ))]
    Json {
        /// 파일 경로.
        path: PathBuf,
        /// 행.
        line: usize,
        /// 열.
        column: usize,
    },
}

/// `dir`(`.dbeaver`)의 기본 저장소와 추가 저장소(`data-sources-<이름>.json`, 이름순)를 읽고, 저장소마다 비밀번호
/// 파일(`credentials-config-<이름>.json`)을 푼다.
///
/// 비밀번호 파일이 없거나 풀지 못하면 그 저장소는 비밀번호 없이 읽고 알림에 남긴다. 추가 저장소를 읽지 못해도 알림에
/// 남기고 나머지를 읽는다.
///
/// # Errors
///
/// 기본 연결 파일이 없거나, 읽지 못하거나, JSON이 맞지 않으면 [`DbeaverError`].
pub fn read_dbeaver(dir: &Path) -> Result<DbeaverWorkspace, DbeaverError> {
    let main = dir.join(DATA_SOURCES_FILE);
    if !main.is_file() {
        return Err(DbeaverError::NotFound(dir.to_path_buf()));
    }
    let mut workspace = DbeaverWorkspace {
        dir: dir.to_path_buf(),
        connections: Vec::new(),
        types: Vec::new(),
        notices: Vec::new(),
    };
    read_storage(&mut workspace, "")?;
    for suffix in extra_storages(dir) {
        if let Err(err) = read_storage(&mut workspace, &suffix) {
            workspace.notices.push(err.to_string());
        }
    }
    Ok(workspace)
}

/// 추가 저장소의 접미사(`-<이름>`), 이름순.
fn extra_storages(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut suffixes: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter_map(|name| {
            name.strip_prefix(DATA_SOURCES_PREFIX)?
                .strip_suffix(JSON_EXT)
                .filter(|suffix| !suffix.is_empty())
                .map(str::to_owned)
        })
        .collect();
    suffixes.sort();
    suffixes
}

/// 저장소 하나(접미사 `suffix`, 기본은 빈 글)를 읽어 `workspace`에 더한다.
fn read_storage(workspace: &mut DbeaverWorkspace, suffix: &str) -> Result<(), DbeaverError> {
    let path = workspace
        .dir
        .join(format!("{DATA_SOURCES_PREFIX}{suffix}{JSON_EXT}"));
    // 옛 판의 연결 파일은 비밀번호를 평문으로 담을 수 있어 다 읽은 글을 0으로 덮는다.
    let text = Zeroizing::new(fs::read_to_string(&path).map_err(|err| DbeaverError::Io {
        path: path.clone(),
        message: err.to_string(),
    })?);
    let file = parse_source(&text).map_err(|position| DbeaverError::Json {
        path: path.clone(),
        line: position.line,
        column: position.column,
    })?;
    let credentials_name = format!("{CREDENTIALS_PREFIX}{suffix}{JSON_EXT}");
    let secrets = read_credentials(workspace, &credentials_name, &file.connections);
    let skipped = add_file(workspace, file, secrets);
    if skipped > 0 {
        let connections_en = plural(skipped, "connection", "connections");
        workspace.notices.push(tr_format!(
            "{}: 앞에서 읽은 파일과 id가 같은 연결 {skipped}개는 건너뛰었습니다",
            "{}: skipped {skipped} {connections_en} whose id is already used in a file read \
             earlier",
            path.display()
        ));
    }
    Ok(())
}

/// 읽은 파일의 연결에 계정을 붙여 더한다. 앞에서 읽은 연결과 id가 같은 연결(백업 사본 파일 등)은 건너뛰고 그 수를
/// 돌려준다. 연결 유형은 먼저 읽은 정의를 남긴다.
fn add_file(
    workspace: &mut DbeaverWorkspace,
    file: source::SourceFile,
    mut secrets: HashMap<String, StoredSecrets>,
) -> usize {
    let mut skipped = 0;
    for source in file.connections {
        if workspace
            .connections
            .iter()
            .any(|known| known.source.id == source.id)
        {
            skipped += 1;
            continue;
        }
        workspace.connections.push(WorkspaceConnection {
            secrets: secrets.remove(&source.id).unwrap_or_default(),
            source,
        });
    }
    for kind in file.types {
        if !workspace.types.iter().any(|known| known.id == kind.id) {
            workspace.types.push(kind);
        }
    }
    skipped
}

/// 읽은 JSON의 글을 모두 0으로 덮는다. `serde_json::Value`의 `String`은 버릴 때 덮지 않아, 비밀번호나 키 글을 담을
/// 수 있는 값은 다 쓴 뒤 이것으로 지운다.
fn wipe_json(value: &mut Value) {
    match value {
        Value::String(text) => text.zeroize(),
        Value::Array(items) => items.iter_mut().for_each(wipe_json),
        Value::Object(fields) => fields.values_mut().for_each(wipe_json),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// 테스트가 DBeaver `.dbeaver` 폴더를 만든다: 연결 파일과, `credentials`가 있으면 DBeaver 앱과 같은 방식으로 암호화한 비밀번호 파일.
///
/// # Errors
///
/// 파일을 쓰지 못하면 그 오류.
#[cfg(any(test, feature = "test-support"))]
pub fn write_dbeaver_fixture(
    dir: &Path,
    data_sources: &str,
    credentials: Option<&str>,
) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    fs::write(dir.join(DATA_SOURCES_FILE), data_sources)?;
    if let Some(credentials) = credentials {
        fs::write(
            dir.join(format!("{CREDENTIALS_PREFIX}{JSON_EXT}")),
            credentials::encrypt_credentials(credentials.as_bytes(), [9; 16]),
        )?;
    }
    Ok(())
}

/// 테스트가 파일 없이 작업 공간을 만든다.
#[cfg(test)]
fn test_workspace(data_sources: &str, credentials: Option<&str>) -> DbeaverWorkspace {
    let mut workspace = DbeaverWorkspace {
        dir: PathBuf::from("test/.dbeaver"),
        connections: Vec::new(),
        types: Vec::new(),
        notices: Vec::new(),
    };
    let file = parse_source(data_sources).expect("테스트 JSON");
    let secrets = credentials.map_or_else(HashMap::new, |plain| {
        decrypt_credentials(&credentials::encrypt_credentials(plain.as_bytes(), [3; 16]))
            .expect("테스트 비밀번호 파일")
    });
    add_file(&mut workspace, file, secrets);
    workspace
}

/// 비밀번호 파일을 푼다. 없거나 풀지 못하면 빈 표와 알림.
fn read_credentials(
    workspace: &mut DbeaverWorkspace,
    name: &str,
    connections: &[SourceConnection],
) -> HashMap<String, StoredSecrets> {
    let path = workspace.dir.join(name);
    let saved = connections
        .iter()
        .any(|connection| connection.save_password);
    match fs::read(&path) {
        Ok(bytes) => decrypt_credentials(&bytes).unwrap_or_else(|err| {
            workspace.notices.push(tr_format!(
                "{name}: {}. 비밀번호를 옮기지 않습니다",
                "{name}: {}. Passwords will not be imported",
                err.text()
            ));
            HashMap::new()
        }),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if saved {
                workspace.notices.push(tr_format!(
                    "{name}이 없어 저장된 비밀번호를 옮기지 않습니다",
                    "{name} was not found, so saved passwords will not be imported"
                ));
            }
            HashMap::new()
        }
        Err(err) => {
            workspace.notices.push(tr_format!(
                "{name}을 읽지 못해 비밀번호를 옮기지 않습니다: {err}",
                "Could not read {name}, so passwords will not be imported: {err}"
            ));
            HashMap::new()
        }
    }
}

#[cfg(test)]
mod tests;
