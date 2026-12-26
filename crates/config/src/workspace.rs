//! 에디터 작업 공간 파일(`editor/workspace.toml`과 탭마다 `tab-{id}.sql`).
//!
//! 앱을 다시 열면 에디터 탭들을 되살리려고 둔다. 목록 파일에는 탭 순서대로 탭마다 연결된 SQL 파일, 그
//! 파일과 내용이 다른지, 그 파일의 수정 시각과 크기, 커서, 이름 번호, 쓰던 연결과 그 연결에서 연 다른 DB, 트리에서 연 테이블
//! 이름을 적고 고른 탭을 적는다. 내용은 탭마다 따로 둔다.
//!
//! 호환 규칙은 연결 목록 파일과 같다. 칸을 더할 때마다 [`WORKSPACE_VERSION`]을 올리고, 더 높은 버전이나
//! 모르는 칸이 있는 파일은 읽지 않는다. 형식 1(탭 하나, 고른 탭과 이름 번호 없음), 형식 2(파일의 수정 시각과
//! 크기 없음), 형식 3(연결 없음), 형식 4(테이블 이름 없음), 형식 5(다른 DB 없음)는 읽는다.

use std::fs::{self, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use dadb_core::{Text, tr, tr_format};
use serde::{Deserialize, Serialize};

use crate::file::write_synced;
use crate::profile::ConnectionId;

/// 설정 폴더 아래 작업 공간 폴더 이름.
pub const WORKSPACE_DIR: &str = "editor";
/// 작업 공간 목록 파일 이름.
pub const WORKSPACE_FILE: &str = "workspace.toml";
/// 이 빌드가 쓰는 작업 공간 형식 버전.
pub const WORKSPACE_VERSION: u32 = 6;
/// 작업 공간을 한 앱만 쓰게 잡는 잠금 파일 이름.
pub const LOCK_FILE: &str = "workspace.lock";

/// 탭 번호. 내용 파일 이름(`tab-{id}.sql`)에 쓴다. 앱은 새 내용에 늘 새 번호를 준다. 내용 파일과 목록을
/// 쓰는 사이에 앱이 죽어도 옛 목록이 새 내용을 가리키지 않게 하려는 것이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TabId(pub u32);

/// 목록 파일의 탭 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedTab {
    /// 탭 번호.
    pub id: TabId,
    /// 탭이 연결된 SQL 파일. 파일에 저장한 적이 없으면 `None`이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    /// 내용이 연결된 파일과 다르다. 트리에서 연 테이블의 탭이면 앱이 넣은 문장과 다르다(#154). 둘 다 아니면
    /// `false`다.
    pub modified: bool,
    /// 커서의 바이트 위치.
    pub cursor: usize,
    /// 파일에 연결되지 않은 탭의 이름 번호(`새 SQL {n}`). 파일 탭, 테이블 탭, 형식 1에는 없다(형식 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    /// 마지막으로 읽거나 쓴 때의 파일 수정 시각. UNIX 시각부터 센 나노초다. 시각을 주지 않는 파일 시스템이나 이
    /// 정수로 나타낼 수 없는 시각이면 없다(형식 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_time: Option<i64>,
    /// 마지막으로 읽거나 쓴 때의 파일 크기(바이트). 파일을 읽지도 쓰지도 못했으면 없다(형식 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_len: Option<u64>,
    /// 탭이 쓰던 저장된 연결. 고르지 않았으면 없다(형식 4). 그 연결이 아직 있는지는 앱이 연결 목록에서 본다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<ConnectionId>,
    /// 탭이 그 연결에서 연 서버의 다른 DB를 쓰면 그 DB의 이름(#161). 연결 설정의 DB를 쓰면 없다(형식 6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    /// 트리에서 데이터를 연 테이블의 이름(따옴표와 스키마 없이). 탭 이름으로 쓴다. 다른 탭에는 없다(형식 5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
}

/// 작업 공간 목록.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedWorkspace {
    /// 탭들. 화면의 탭 순서다.
    pub tabs: Vec<SavedTab>,
    /// 고른 탭. 형식 1에는 없다(형식 2).
    pub active: Option<TabId>,
}

/// 읽은 작업 공간.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedWorkspace {
    /// 탭과 내용. 목록 순서다.
    pub tabs: Vec<LoadedTab>,
    /// 고른 탭. 형식 1이면 없다.
    pub active: Option<TabId>,
}

/// 읽은 탭 하나와 그 내용.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedTab {
    /// 목록의 탭.
    pub tab: SavedTab,
    /// 내용 파일의 글. 파일이 없으면 빈 글이다.
    pub text: String,
}

/// 작업 공간을 읽거나 쓰지 못했다. 읽지 못한 파일은 덮어쓰지 않는다.
#[derive(Debug, thiserror::Error)]
pub enum WorkspaceError {
    /// 파일을 읽거나 쓰지 못했다.
    #[error("{}", tr_format!(
        "파일을 읽거나 쓰지 못했습니다: {0}",
        "Could not read or write the file: {0}",
        .0
    ))]
    Io(#[source] io::Error),
    /// TOML 문법이 틀렸다. 몇째 줄인지 안다면 그 줄이다.
    #[error("{}", syntax_text(*.line))]
    Syntax {
        /// 틀린 곳의 줄(1부터).
        line: Option<usize>,
    },
    /// 이 앱보다 새 버전의 앱이 쓴 파일이다.
    #[error("{}", tr_format!(
        "상위 버전의 앱이 쓴 파일입니다(version {found})",
        "The file was written by a newer version of the app (version {found})"
    ))]
    NewerVersion {
        /// 파일의 `version`.
        found: i64,
    },
    /// 문법은 맞지만 형식이 다르다(버전 없음, 모르는 칸, 파일에 쓸 수 없는 경로 등).
    #[error("{}", tr_format!("형식이 맞지 않습니다: {0}", "The format is not valid: {0}", .0))]
    Format(String),
}

/// 문법 오류 문구. TOML 라이브러리의 영어 설명은 넣지 않는다(화면에 보인다).
fn syntax_text(line: Option<usize>) -> String {
    match line {
        Some(line) => tr_format!(
            "TOML 문법 오류({line}번째 줄)",
            "TOML syntax error (line {line})"
        ),
        None => tr!("TOML 문법 오류", "TOML syntax error").to_owned(),
    }
}

/// 구조체로 읽지 못했을 때의 문구. 라이브러리의 영어 설명 대신 쓴다.
const UNKNOWN_FIELD: Text = Text::new(
    "모르는 항목이나 맞지 않는 값이 있습니다",
    "There are unknown items or invalid values",
);

/// 작업 공간을 잡지 못했다.
#[derive(Debug, thiserror::Error)]
pub enum LockError {
    /// 다른 앱이 이미 잡고 있다.
    #[error("{}", tr!(
        "다른 DA-DB 창이 SQL 보존을 쓰고 있습니다",
        "Another DA-DB window is already saving SQL"
    ))]
    Held,
    /// 잠금 파일을 만들거나 열지 못했다.
    #[error("{}", tr_format!(
        "잠금 파일을 열지 못했습니다: {0}",
        "Could not open the lock file: {0}",
        .0
    ))]
    Io(#[source] io::Error),
}

/// 작업 공간을 잡고 있다. 버리면 놓는다.
#[derive(Debug)]
pub struct WorkspaceLock {
    _file: fs::File,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkspaceFileIn {
    #[expect(
        dead_code,
        reason = "버전은 구조체로 읽기 전에 따로 확인한다. 모르는 칸 검사를 위해 칸만 둔다"
    )]
    version: u32,
    #[serde(default)]
    active: Option<TabId>,
    #[serde(default)]
    tabs: Vec<SavedTab>,
}

/// 쓰는 칸 순서: TOML은 표 배열(`[[tabs]]`)을 다른 칸 뒤에 써야 한다.
#[derive(Serialize)]
struct WorkspaceFileOut<'a> {
    version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    active: Option<TabId>,
    tabs: &'a [SavedTab],
}

/// 목록 파일 내용을 읽는다.
///
/// # Errors
///
/// 문법 오류, 버전이 없거나 이 앱보다 높음, 모르는 칸이면 [`WorkspaceError`].
pub fn parse_workspace(text: &str) -> Result<SavedWorkspace, WorkspaceError> {
    let table: toml::Table = toml::from_str(text).map_err(|err: toml::de::Error| {
        let line = err
            .span()
            .map(|span| text[..span.start.min(text.len())].matches('\n').count() + 1);
        WorkspaceError::Syntax { line }
    })?;
    let version = match table.get("version") {
        None => {
            return Err(WorkspaceError::Format(
                tr!("version이 없습니다", "version is missing").into(),
            ));
        }
        Some(toml::Value::Integer(found)) if *found > i64::from(WORKSPACE_VERSION) => {
            return Err(WorkspaceError::NewerVersion { found: *found });
        }
        Some(toml::Value::Integer(found)) if *found < 1 => {
            return Err(WorkspaceError::Format(tr_format!(
                "version은 1 이상이어야 합니다: {found}",
                "version must be 1 or higher: {found}"
            )));
        }
        Some(toml::Value::Integer(found)) => *found,
        Some(_) => {
            return Err(WorkspaceError::Format(
                tr!("version은 정수여야 합니다", "version must be an integer").into(),
            ));
        }
    };
    let file: WorkspaceFileIn = toml::Value::Table(table)
        .try_into()
        .map_err(|_: toml::de::Error| WorkspaceError::Format(UNKNOWN_FIELD.get().into()))?;
    if version == 1 && (file.active.is_some() || file.tabs.iter().any(|tab| tab.number.is_some())) {
        return Err(WorkspaceError::Format(
            tr!(
                "version 1 파일에는 active, number 항목이 없습니다",
                "A version 1 file has no active or number entry"
            )
            .into(),
        ));
    }
    if version < 3
        && file
            .tabs
            .iter()
            .any(|tab| tab.file_time.is_some() || tab.file_len.is_some())
    {
        return Err(WorkspaceError::Format(tr_format!(
            "version {version} 파일에는 file_time, file_len 항목이 없습니다",
            "A version {version} file has no file_time or file_len entry"
        )));
    }
    if version < 4 && file.tabs.iter().any(|tab| tab.connection.is_some()) {
        return Err(WorkspaceError::Format(tr_format!(
            "version {version} 파일에는 connection 항목이 없습니다",
            "A version {version} file has no connection entry"
        )));
    }
    if version < 5 && file.tabs.iter().any(|tab| tab.table.is_some()) {
        return Err(WorkspaceError::Format(tr_format!(
            "version {version} 파일에는 table 항목이 없습니다",
            "A version {version} file has no table entry"
        )));
    }
    if version < 6 && file.tabs.iter().any(|tab| tab.database.is_some()) {
        return Err(WorkspaceError::Format(tr_format!(
            "version {version} 파일에는 database 항목이 없습니다",
            "A version {version} file has no database entry"
        )));
    }
    Ok(SavedWorkspace {
        tabs: file.tabs,
        active: file.active,
    })
}

/// 작업 공간 목록을 파일 내용으로 만든다.
///
/// # Errors
///
/// 유니코드가 아닌 경로처럼 TOML에 쓸 수 없는 값이 있으면 [`WorkspaceError::Format`].
pub fn render_workspace(workspace: &SavedWorkspace) -> Result<String, WorkspaceError> {
    toml::to_string(&WorkspaceFileOut {
        version: WORKSPACE_VERSION,
        active: workspace.active,
        tabs: &workspace.tabs,
    })
    .map_err(|err| WorkspaceError::Format(err.to_string()))
}

/// `config_dir`의 작업 공간을 읽는다. 목록 파일이 없으면 `None`이다.
///
/// # Errors
///
/// 파일을 읽지 못하거나 [`parse_workspace`]가 실패하면 [`WorkspaceError`].
pub fn load_workspace(config_dir: &Path) -> Result<Option<LoadedWorkspace>, WorkspaceError> {
    let dir = config_dir.join(WORKSPACE_DIR);
    let text = match fs::read_to_string(dir.join(WORKSPACE_FILE)) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(WorkspaceError::Io(err)),
    };
    let workspace = parse_workspace(&text)?;
    let active = workspace.active;
    workspace
        .tabs
        .into_iter()
        .map(|tab| {
            let text = match fs::read_to_string(dir.join(tab_file_name(tab.id))) {
                Ok(text) => text,
                Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
                Err(err) => return Err(WorkspaceError::Io(err)),
            };
            Ok(LoadedTab { tab, text })
        })
        .collect::<Result<_, _>>()
        .map(|tabs| Some(LoadedWorkspace { tabs, active }))
}

/// `config_dir`에 작업 공간을 저장한다. 폴더가 없으면 만든다.
///
/// `texts`의 내용 파일을 먼저 쓰고 목록 파일을 쓴 뒤 `remove`의 내용 파일을 지운다(없으면 넘어간다). 파일마다
/// 같은 폴더의 임시 파일에 다 쓴 뒤 이름을 바꾸므로, 쓰다가 실패하거나 앱이 죽어도 이전 파일이 남는다. 지우는
/// 것은 목록을 쓴 뒤라 옛 목록이 가리키는 내용은 목록이 바뀔 때까지 남는다.
///
/// # Errors
///
/// 폴더를 만들거나 파일을 쓰지 못하면 [`WorkspaceError::Io`], 목록을 그리지 못하면
/// [`WorkspaceError::Format`].
pub fn save_workspace(
    config_dir: &Path,
    workspace: &SavedWorkspace,
    texts: &[(TabId, &str)],
    remove: &[TabId],
) -> Result<(), WorkspaceError> {
    let list = render_workspace(workspace)?;
    let dir = config_dir.join(WORKSPACE_DIR);
    fs::create_dir_all(&dir).map_err(WorkspaceError::Io)?;
    for (id, text) in texts {
        replace_file(&dir.join(tab_file_name(*id)), text.as_bytes()).map_err(WorkspaceError::Io)?;
    }
    replace_file(&dir.join(WORKSPACE_FILE), list.as_bytes()).map_err(WorkspaceError::Io)?;
    for id in remove {
        remove_if_exists(&dir.join(tab_file_name(*id))).map_err(WorkspaceError::Io)?;
    }
    Ok(())
}

/// 작업 공간 폴더를 치운다: 쓰다가 앱이 죽어 남은 임시 파일(`*.tmp`)과 `keep`에 없는 내용 파일(`tab-{번호}.sql`)을
/// 지운다. 잠금 파일, 목록 파일, 그 밖의 파일은 둔다. 작업 공간을 잡고([`lock_workspace`]) 목록을 읽은 뒤에만
/// 부른다. 다른 앱이 쓰는 중인 임시 파일을 지우지 않고, 읽지 못한 목록이 가리키는 내용을 지우지 않으려는 것이다.
/// 폴더가 없으면 할 일이 없다.
///
/// # Errors
///
/// 폴더를 읽거나 파일을 지우지 못하면 그 에러.
pub fn clean_workspace_dir(config_dir: &Path, keep: &[TabId]) -> io::Result<()> {
    let dir = config_dir.join(WORKSPACE_DIR);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let stale = Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"))
            || tab_file_id(name).is_some_and(|id| !keep.contains(&id));
        if stale && entry.file_type()?.is_file() {
            remove_if_exists(&entry.path())?;
        }
    }
    Ok(())
}

/// 이 앱이 쓰는 이름(`tab-{번호}.sql`, 앞에 0 없음)의 번호. 그 모양이 아니면 `None`이다.
fn tab_file_id(name: &str) -> Option<TabId> {
    let number = name.strip_prefix("tab-")?.strip_suffix(".sql")?;
    let id = TabId(number.parse().ok()?);
    (tab_file_name(id) == name).then_some(id)
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// `config_dir`의 작업 공간을 이 앱이 쓰도록 잡는다. 폴더가 없으면 만든다.
///
/// # Errors
///
/// 다른 앱이 잡고 있으면 [`LockError::Held`], 잠금 파일을 열지 못하면 [`LockError::Io`].
pub fn lock_workspace(config_dir: &Path) -> Result<WorkspaceLock, LockError> {
    let dir = config_dir.join(WORKSPACE_DIR);
    fs::create_dir_all(&dir).map_err(LockError::Io)?;
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(dir.join(LOCK_FILE))
        .map_err(LockError::Io)?;
    match file.try_lock() {
        Ok(()) => Ok(WorkspaceLock { _file: file }),
        Err(TryLockError::WouldBlock) => Err(LockError::Held),
        Err(TryLockError::Error(err)) => Err(LockError::Io(err)),
    }
}

fn tab_file_name(id: TabId) -> String {
    format!("tab-{}.sql", id.0)
}

/// `path`를 `bytes`로 바꾼다. 같은 폴더의 임시 파일(`{이름}.{pid}.tmp`)에 다 쓴 뒤 이름을 바꾼다.
pub(crate) fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let temp = path.with_file_name(format!("{name}.{}.tmp", std::process::id()));
    let result = write_synced(&temp, bytes).and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        // 남은 임시 파일만 치운다. 실패해도 원래 에러를 알린다.
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::{
        ConnectionId, LockError, SavedTab, SavedWorkspace, TabId, WORKSPACE_DIR, WORKSPACE_FILE,
        WorkspaceError, clean_workspace_dir, load_workspace, lock_workspace, parse_workspace,
        render_workspace, save_workspace,
    };

    fn tab(id: u32, file: Option<&str>, number: Option<u32>) -> SavedTab {
        SavedTab {
            id: TabId(id),
            file: file.map(PathBuf::from),
            modified: false,
            cursor: 0,
            number,
            file_time: None,
            file_len: None,
            connection: None,
            database: None,
            table: None,
        }
    }

    fn one_tab(file: Option<&str>, modified: bool, cursor: usize) -> SavedWorkspace {
        SavedWorkspace {
            tabs: vec![SavedTab {
                id: TabId(1),
                file: file.map(PathBuf::from),
                modified,
                cursor,
                number: file.is_none().then_some(1),
                file_time: file.map(|_| 1_766_448_000_123_456_700),
                file_len: file.map(|_| 42),
                connection: Some(ConnectionId(u64::MAX)),
                database: Some("매출 \"2026\"".to_owned()),
                table: file.is_none().then(|| "주문 \"내역\"".to_owned()),
            }],
            active: Some(TabId(1)),
        }
    }

    fn names(dir: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn workspace_round_trips_tab_fields() {
        let workspace = one_tab(Some(r"C:\Users\me\쿼리 모음\report.sql"), true, 120);

        let parsed = parse_workspace(&render_workspace(&workspace).unwrap()).unwrap();

        assert_eq!(parsed, workspace);
    }

    #[test]
    fn workspace_round_trips_many_tabs_and_active() {
        let workspace = SavedWorkspace {
            tabs: vec![
                tab(3, None, Some(2)),
                tab(7, Some(r"C:\q\a.sql"), None),
                tab(9, None, Some(1)),
            ],
            active: Some(TabId(7)),
        };

        let text = render_workspace(&workspace).unwrap();

        assert!(text.contains("version = 6"), "{text}");
        assert_eq!(parse_workspace(&text).unwrap(), workspace);
    }

    #[test]
    fn untitled_tab_has_no_file_field() {
        let workspace = one_tab(None, false, 0);

        let text = render_workspace(&workspace).unwrap();

        assert!(!text.contains("file"), "{text}");
        assert_eq!(parse_workspace(&text).unwrap(), workspace);
    }

    #[test]
    fn version_1_file_has_no_active_or_number() {
        let text = "version = 1\n[[tabs]]\nid = 1\nmodified = false\ncursor = 4\n";

        let parsed = parse_workspace(text).unwrap();

        assert_eq!(parsed.active, None);
        assert_eq!(parsed.tabs.len(), 1);
        assert_eq!(parsed.tabs[0].number, None);
        assert_eq!(parsed.tabs[0].cursor, 4);
    }

    #[test]
    fn version_1_file_with_version_2_fields_is_refused() {
        for text in [
            "version = 1\nactive = 1\n[[tabs]]\nid = 1\nmodified = false\ncursor = 0\n",
            "version = 1\n[[tabs]]\nid = 1\nmodified = false\ncursor = 0\nnumber = 1\n",
        ] {
            assert!(
                matches!(parse_workspace(text), Err(WorkspaceError::Format(_))),
                "{text}"
            );
        }
    }

    #[test]
    fn version_2_file_has_no_file_time_or_len() {
        let text = "version = 2\n[[tabs]]\nid = 1\nfile = \"a.sql\"\nmodified = true\ncursor = 0\n";

        let parsed = parse_workspace(text).unwrap();

        assert_eq!(parsed.tabs[0].file.as_deref(), Some("a.sql".as_ref()));
        assert_eq!(parsed.tabs[0].file_time, None);
        assert_eq!(parsed.tabs[0].file_len, None);
    }

    #[test]
    fn version_3_file_has_no_connection() {
        let text = "version = 3\n[[tabs]]\nid = 1\nfile = \"a.sql\"\nmodified = false\ncursor = 0\nfile_time = 1\nfile_len = 3\n";

        let parsed = parse_workspace(text).unwrap();

        assert_eq!(parsed.tabs[0].file_len, Some(3));
        assert_eq!(parsed.tabs[0].connection, None);
    }

    #[test]
    fn version_4_file_has_no_table() {
        let text = "version = 4\n[[tabs]]\nid = 1\nmodified = false\ncursor = 0\nnumber = 2\nconnection = \"7\"\n";

        let parsed = parse_workspace(text).unwrap();

        assert_eq!(parsed.tabs[0].connection, Some(ConnectionId(7)));
        assert_eq!(parsed.tabs[0].table, None);
    }

    #[test]
    fn version_5_file_has_no_database() {
        let text = "version = 5\n[[tabs]]\nid = 1\nmodified = false\ncursor = 0\nconnection = \"7\"\ntable = \"orders\"\n";

        let parsed = parse_workspace(text).unwrap();

        assert_eq!(parsed.tabs[0].table.as_deref(), Some("orders"));
        assert_eq!(parsed.tabs[0].database, None);
    }

    #[test]
    fn older_file_with_later_fields_is_refused() {
        for (version, field) in [
            (1, "file_len = 3"),
            (2, "file_len = 3"),
            (2, "file_time = 1"),
            (3, "connection = \"7\""),
            (4, "table = \"orders\""),
            (5, "database = \"sales\""),
        ] {
            let text = format!(
                "version = {version}\n[[tabs]]\nid = 1\nfile = \"a.sql\"\nmodified = true\ncursor = 0\n{field}\n"
            );
            assert!(
                matches!(parse_workspace(&text), Err(WorkspaceError::Format(_))),
                "{text}"
            );
        }
    }

    #[test]
    fn newer_version_is_refused() {
        let text = "version = 7\n[[tabs]]\nid = 1\nmodified = false\ncursor = 0\n";

        assert!(matches!(
            parse_workspace(text),
            Err(WorkspaceError::NewerVersion { found: 7 })
        ));
    }

    #[test]
    fn unknown_field_is_refused() {
        let text = "version = 2\n[[tabs]]\nid = 1\nmodified = false\ncursor = 0\ncolor = 1\n";

        assert!(matches!(
            parse_workspace(text),
            Err(WorkspaceError::Format(_))
        ));
    }

    /// 화면에 보이는 문구에 TOML 라이브러리의 영어 설명이 섞이지 않는다(50-12).
    #[test]
    fn error_texts_are_korean_only() {
        let syntax = parse_workspace("version = 2\n[[tabs]\n")
            .unwrap_err()
            .to_string();
        let unknown = parse_workspace(
            "version = 2\n[[tabs]]\nid = 1\nmodified = false\ncursor = 0\ncolor = 1\n",
        )
        .unwrap_err()
        .to_string();

        assert_eq!(syntax, "TOML 문법 오류(2번째 줄)");
        assert_eq!(
            unknown,
            "형식이 맞지 않습니다: 모르는 항목이나 맞지 않는 값이 있습니다"
        );
        for text in [syntax, unknown] {
            assert!(!text.chars().any(|ch| ch.is_ascii_lowercase()), "{text}");
        }
    }

    #[test]
    fn missing_workspace_is_none() {
        let dir = tempfile::tempdir().unwrap();

        assert!(load_workspace(dir.path()).unwrap().is_none());
    }

    #[test]
    fn save_then_load_returns_text() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = one_tab(None, false, 3);
        let text = "SELECT '가';\r\n";

        save_workspace(dir.path(), &workspace, &[(TabId(1), text)], &[]).unwrap();
        let loaded = load_workspace(dir.path()).unwrap().unwrap();

        assert_eq!(loaded.active, Some(TabId(1)));
        assert_eq!(loaded.tabs.len(), 1);
        assert_eq!(loaded.tabs[0].tab, workspace.tabs[0]);
        assert_eq!(loaded.tabs[0].text.as_bytes(), text.as_bytes());
        let leftovers: Vec<_> = fs::read_dir(dir.path().join(WORKSPACE_DIR))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn save_writes_only_given_texts_and_removes_after_list() {
        let dir = tempfile::tempdir().unwrap();
        let both = SavedWorkspace {
            tabs: vec![tab(1, None, Some(1)), tab(2, None, Some(2))],
            active: Some(TabId(2)),
        };
        save_workspace(dir.path(), &both, &[(TabId(1), "a"), (TabId(2), "b")], &[]).unwrap();

        // 탭 2를 닫고 탭 1의 글은 바뀌지 않았다. 없는 번호를 지우라고 해도 실패하지 않는다.
        let one = SavedWorkspace {
            tabs: vec![tab(1, None, Some(1))],
            active: Some(TabId(1)),
        };
        save_workspace(dir.path(), &one, &[], &[TabId(2), TabId(5)]).unwrap();
        let loaded = load_workspace(dir.path()).unwrap().unwrap();

        assert_eq!(loaded.tabs.len(), 1);
        assert_eq!(loaded.tabs[0].text, "a");
        assert_eq!(
            names(&dir.path().join(WORKSPACE_DIR)),
            ["tab-1.sql", WORKSPACE_FILE]
        );
    }

    #[test]
    fn clean_removes_temp_and_unlisted_tab_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let editor = dir.path().join(WORKSPACE_DIR);
        let _lock = lock_workspace(dir.path()).unwrap();
        for name in [
            "tab-1.sql",
            "tab-2.sql",
            "tab-x.sql",
            "tab-1.sql.4242.tmp",
            "workspace.toml.4242.tmp",
            "notes.txt",
            WORKSPACE_FILE,
        ] {
            fs::write(editor.join(name), "x").unwrap();
        }

        clean_workspace_dir(dir.path(), &[TabId(1)]).unwrap();

        assert_eq!(
            names(&editor),
            [
                "notes.txt",
                "tab-1.sql",
                "tab-x.sql",
                "workspace.lock",
                WORKSPACE_FILE
            ]
        );
    }

    #[test]
    fn clean_without_folder_is_ok() {
        let dir = tempfile::tempdir().unwrap();

        clean_workspace_dir(dir.path(), &[]).unwrap();
    }

    #[test]
    fn second_lock_is_held() {
        let dir = tempfile::tempdir().unwrap();
        let _first = lock_workspace(dir.path()).unwrap();

        assert!(matches!(lock_workspace(dir.path()), Err(LockError::Held)));
    }

    #[test]
    fn lock_is_released_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        drop(lock_workspace(dir.path()).unwrap());

        assert!(lock_workspace(dir.path()).is_ok());
    }
}
