//! 이 PC에 설치된 백업 도구 찾기.
//!
//! 사용자가 지정한 폴더에 있으면 거기 것을 쓴다. 없으면 흔히 설치되는 폴더와 `PATH`에서 찾아 서버에 가장 맞는 버전을 고른다.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use dadb_core::{BackupTools, Driver, ProductVersion, ToolTask, best_tool};

use super::quiet_process;

/// 도구 하나가 버전을 답할 때까지 기다리는 한도. 그 이름의 다른 프로그램이 멈춰 있을 수 있다.
const ASK_LIMIT: Duration = Duration::from_secs(5);

/// 찾은 도구.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub path: PathBuf,
    pub version: ProductVersion,
}

/// 찾은 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
    /// 쓸 도구. 없으면 이 PC에서 찾지 못했다.
    pub tool: Option<Tool>,
    pub folder: ChosenFolder,
}

/// 사용자가 지정한 폴더에서 찾았는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChosenFolder {
    NotSet,
    Used,
    /// 그 폴더에는 도구가 없다.
    Empty,
}

/// `task`를 할 도구를 찾는다. tokio 런타임 안에서 부른다.
pub async fn find_tool(
    driver: Arc<dyn Driver>,
    task: ToolTask,
    chosen: Option<PathBuf>,
    server: Option<ProductVersion>,
) -> Search {
    let nothing = |folder| Search { tool: None, folder };
    let Some(tools) = driver.backup_tools() else {
        return nothing(ChosenFolder::NotSet);
    };
    let programs = tools.programs(task);
    let folder = match chosen {
        None => ChosenFolder::NotSet,
        Some(chosen) => {
            // 설치 폴더를 고르고 그 안의 `bin`은 고르지 않기 쉽다.
            let folders = [chosen.clone(), chosen.join("bin")];
            let found = usable(&driver, files_in(&folders, programs)).await;
            if let Some(tool) = pick(found, server) {
                return Search {
                    tool: Some(tool),
                    folder: ChosenFolder::Used,
                };
            }
            ChosenFolder::Empty
        }
    };
    let patterns = tools.folders();
    let known = tokio::task::spawn_blocking(move || {
        let variable = |name: &str| env::var_os(name);
        let mut folders: Vec<PathBuf> = patterns
            .iter()
            .flat_map(|pattern| expand(pattern, &variable))
            .collect();
        // 상대 경로는 앱이 뜬 폴더에 따라 달라져 쓰지 않는다.
        let path = env::var_os("PATH").unwrap_or_default();
        folders.extend(env::split_paths(&path).filter(|folder| folder.is_absolute()));
        files_in(&folders, programs)
    })
    .await
    .unwrap_or_default();
    Search {
        tool: pick(usable(&driver, known).await, server),
        folder,
    }
}

fn pick(mut tools: Vec<Tool>, server: Option<ProductVersion>) -> Option<Tool> {
    let versions: Vec<ProductVersion> = tools.iter().map(|tool| tool.version).collect();
    best_tool(&versions, server).map(|index| tools.swap_remove(index))
}

/// `folders`에 있는 `programs`의 파일. 폴더의 순서를 지키고 같은 것은 한 번만 낸다.
fn files_in(folders: &[PathBuf], programs: &[&str]) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = Vec::new();
    for folder in folders {
        for program in programs {
            let file = folder.join(format!("{program}{}", env::consts::EXE_SUFFIX));
            if !files.contains(&file) && file.is_file() {
                files.push(file);
            }
        }
    }
    files
}

/// `files` 가운데 버전을 답한 것. 순서를 지킨다.
async fn usable(driver: &Arc<dyn Driver>, files: Vec<PathBuf>) -> Vec<Tool> {
    let asking: Vec<_> = files
        .into_iter()
        .map(|path| {
            let driver = Arc::clone(driver);
            tokio::spawn(async move {
                let version = ask_version(&path, driver.backup_tools()?).await?;
                Some(Tool { path, version })
            })
        })
        .collect();
    let mut tools = Vec::new();
    for answer in asking {
        tools.extend(answer.await.ok().flatten());
    }
    tools
}

async fn ask_version(program: &Path, tools: &dyn BackupTools) -> Option<ProductVersion> {
    let asked = quiet_process(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(ASK_LIMIT, asked).await.ok()?.ok()?;
    tools.version(&String::from_utf8_lossy(&output.stdout))
}

/// `%이름%`과 `*`이 든 폴더 이름([`BackupTools::folders`])에 맞는, 있는 폴더들. 다른 OS의 것은 낸 적이 없다.
fn expand(pattern: &str, variable: &dyn Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let mut parts = pattern.split('/');
    let first = parts.next().unwrap_or_default();
    let root = match first
        .strip_prefix('%')
        .and_then(|name| name.strip_suffix('%'))
    {
        Some(name) => variable(name).map(PathBuf::from),
        None => (first.is_empty() && cfg!(unix)).then(|| PathBuf::from("/")),
    };
    let found = parts.fold(Vec::from_iter(root), |folders, part| {
        folders
            .into_iter()
            .flat_map(|folder| match part.split_once('*') {
                None => vec![folder.join(part)],
                Some((head, tail)) => children(&folder, head, tail),
            })
            .collect()
    });
    found.into_iter().filter(|folder| folder.is_dir()).collect()
}

/// `folder` 바로 아래에서 이름이 `head`로 시작하고 `tail`로 끝나는 폴더.
fn children(folder: &Path, head: &str, tail: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(|name| {
                name.len() >= head.len() + tail.len()
                    && name.starts_with(head)
                    && name.ends_with(tail)
            })
        })
        .map(|entry| entry.path())
        .collect();
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use dadb_core::{Driver, ToolTask};

    use super::{ChosenFolder, expand, files_in, find_tool};
    use crate::backup::fake_tool::{BACKUP, FAKE_VERSION, fake_folder};
    use crate::fake_driver::FakeDriver;

    fn names(root: &Path, folders: &[PathBuf]) -> Vec<String> {
        folders
            .iter()
            .map(|folder| {
                let inside = folder.strip_prefix(root).unwrap();
                inside.display().to_string().replace('\\', "/")
            })
            .collect()
    }

    #[test]
    fn patterns_find_the_folders_that_exist() {
        let root = tempfile::tempdir().unwrap();
        for folder in [
            "PostgreSQL/16/bin",
            "PostgreSQL/18/bin",
            "PostgreSQL/data",
            "MySQL/MySQL Server 8.4/bin",
            "MySQL/MySQL Workbench 8.0",
        ] {
            fs::create_dir_all(root.path().join(folder)).unwrap();
        }
        let variable =
            |name: &str| (name == "ProgramFiles").then(|| OsString::from(root.path().as_os_str()));
        let found = |pattern: &str| names(root.path(), &expand(pattern, &variable));
        assert_eq!(
            found("%ProgramFiles%/PostgreSQL/*/bin"),
            ["PostgreSQL/16/bin", "PostgreSQL/18/bin"]
        );
        assert_eq!(
            found("%ProgramFiles%/MySQL/MySQL Server */bin"),
            ["MySQL/MySQL Server 8.4/bin"]
        );
        assert_eq!(
            found("%ProgramFiles%/MySQL/MySQL Workbench *"),
            ["MySQL/MySQL Workbench 8.0"]
        );
        assert_eq!(found("%ProgramFiles%/MariaDB */bin").len(), 0);
        assert_eq!(expand("%LocalAppData%/Programs", &variable).len(), 0);
    }

    #[test]
    fn programs_are_listed_once_in_folder_order() {
        let root = tempfile::tempdir().unwrap();
        let suffix = std::env::consts::EXE_SUFFIX;
        let (first, second) = (root.path().join("a"), root.path().join("b"));
        for file in [
            first.join(format!("dump{suffix}")),
            second.join(format!("other-dump{suffix}")),
        ] {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "").unwrap();
        }
        fs::create_dir(second.join(format!("dump{suffix}"))).unwrap();
        let files = files_in(
            &[second.clone(), first.clone(), second.clone()],
            &["dump", "other-dump"],
        );
        assert_eq!(
            files,
            [
                second.join(format!("other-dump{suffix}")),
                first.join(format!("dump{suffix}"))
            ]
        );
    }

    async fn search(chosen: Option<PathBuf>) -> super::Search {
        let driver: Arc<dyn Driver> = Arc::new(FakeDriver::with_tools());
        let task: ToolTask = BACKUP;
        find_tool(driver, task, chosen, None).await
    }

    /// 지정한 폴더(그 안의 `bin`도)에 있으면 그 도구를 쓰고, 없으면 알리고 다른 곳에서 찾는다.
    #[tokio::test]
    async fn chosen_folder_comes_first() {
        let used = search(Some(fake_folder())).await;
        assert_eq!(used.folder, ChosenFolder::Used);
        assert_eq!(used.tool.map(|tool| tool.version), Some(FAKE_VERSION));

        let empty = tempfile::tempdir().unwrap();
        let missing = search(Some(empty.path().to_owned())).await;
        assert_eq!(missing.folder, ChosenFolder::Empty);
        assert_eq!(missing.tool, None);
        assert_eq!(search(None).await.folder, ChosenFolder::NotSet);
    }
}
