//! 최근 연 SQL 파일 목록(`editor/recent.toml`, #81).
//!
//! 열거나 저장한 SQL 파일을 최근 것부터 [`MAX_RECENT_FILES`]개까지 둔다. 작업 공간 목록과 따로 둔다. 쓰는 때가
//! 다르고(열기·저장), 작업 공간 형식을 올리면 옛 빌드가 작업 공간 전체를 읽지 못하기 때문이다.
//!
//! 호환 규칙은 작업 공간과 같다. 더 높은 버전이나 모르는 칸이 있는 파일, 읽지 못한 파일은 쓰지 않는다
//! ([`LoadedRecent::writable`]). 목록은 잃어도 되는 값이라 그때는 빈 목록으로 보인다.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::workspace::{WORKSPACE_DIR, replace_file};

/// 최근 파일 목록 파일 이름(작업 공간 폴더 아래).
pub const RECENT_FILE: &str = "recent.toml";
/// 이 빌드가 쓰는 최근 파일 목록 형식 버전.
pub const RECENT_VERSION: u32 = 1;
/// 최근 파일을 이만큼까지 둔다.
pub const MAX_RECENT_FILES: usize = 10;

/// 최근 연 파일들. 최근 것부터다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecentFiles {
    paths: Vec<PathBuf>,
}

impl RecentFiles {
    /// 최근 것부터의 경로들.
    #[must_use]
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    /// `path`를 맨 앞에 둔다. 이미 있으면 앞으로 옮기고, 한도를 넘으면 가장 오래된 것을 버린다. 바뀌었으면 `true`다.
    pub fn touch(&mut self, path: &Path) -> bool {
        if self
            .paths
            .first()
            .is_some_and(|first| same_path(first, path))
        {
            return false;
        }
        self.paths.retain(|known| !same_path(known, path));
        self.paths.insert(0, path.to_owned());
        self.paths.truncate(MAX_RECENT_FILES);
        true
    }

    /// `path`를 뺀다(없는 파일). 바뀌었으면 `true`다.
    pub fn remove(&mut self, path: &Path) -> bool {
        let before = self.paths.len();
        self.paths.retain(|known| !same_path(known, path));
        self.paths.len() != before
    }
}

/// 같은 파일을 가리키는 경로인지. Windows는 대소문자를 가리지 않는다(ASCII). 앱이 이미 열린 파일을 찾을 때도
/// 같은 판정을 쓴다(최근 목록과 열린 탭이 어긋나지 않게).
#[must_use]
pub fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
    } else {
        a == b
    }
}

/// 읽은 목록.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadedRecent {
    /// 읽은 목록. 쓰지 못하는 파일이면 비었다.
    pub files: RecentFiles,
    /// 이 빌드가 고쳐 써도 되는 파일인지. 더 높은 버전, 모르는 칸, 읽지 못한 파일은 덮어쓰지 않는다.
    pub writable: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecentFileIn {
    version: u32,
    #[serde(default)]
    files: Vec<PathBuf>,
}

#[derive(Serialize)]
struct RecentFileOut<'a> {
    version: u32,
    files: Vec<&'a str>,
}

/// `config_dir`의 최근 파일 목록을 읽는다. 없으면 빈 목록이다(고쳐 써도 된다).
#[must_use]
pub fn read_recent_files(config_dir: &Path) -> LoadedRecent {
    let path = config_dir.join(WORKSPACE_DIR).join(RECENT_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return LoadedRecent {
                files: RecentFiles::default(),
                writable: true,
            };
        }
        Err(_) => return LoadedRecent::default(),
    };
    match toml::from_str::<RecentFileIn>(&text) {
        Ok(file) if file.version <= RECENT_VERSION => {
            let mut files = RecentFiles::default();
            for path in file.files.iter().rev() {
                files.touch(path);
            }
            LoadedRecent {
                files,
                writable: true,
            }
        }
        _ => LoadedRecent::default(),
    }
}

/// `config_dir`에 최근 파일 목록을 쓴다(임시 파일에 쓰고 이름 바꾸기). 유니코드가 아닌 경로는 넣지 않는다.
///
/// # Errors
///
/// 폴더를 만들거나 파일을 쓰지 못하면 그 에러.
pub fn write_recent_files(config_dir: &Path, files: &RecentFiles) -> io::Result<()> {
    let dir = config_dir.join(WORKSPACE_DIR);
    fs::create_dir_all(&dir)?;
    let text = toml::to_string(&RecentFileOut {
        version: RECENT_VERSION,
        files: files
            .paths
            .iter()
            .filter_map(|path| path.to_str())
            .collect(),
    })
    .map_err(io::Error::other)?;
    replace_file(&dir.join(RECENT_FILE), text.as_bytes())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{
        LoadedRecent, MAX_RECENT_FILES, RECENT_FILE, RecentFiles, read_recent_files,
        write_recent_files,
    };
    use crate::workspace::WORKSPACE_DIR;

    fn paths(files: &RecentFiles) -> Vec<&str> {
        files
            .paths()
            .iter()
            .map(|path| path.to_str().unwrap())
            .collect()
    }

    #[test]
    fn touch_moves_to_front_and_caps() {
        let mut files = RecentFiles::default();
        assert!(files.touch(Path::new("a.sql")));
        assert!(files.touch(Path::new("b.sql")));
        assert!(!files.touch(Path::new("b.sql")), "이미 맨 앞이다");
        assert!(files.touch(Path::new("a.sql")));
        assert_eq!(paths(&files), ["a.sql", "b.sql"]);
        for n in 0..MAX_RECENT_FILES {
            files.touch(&PathBuf::from(format!("f{n}.sql")));
        }
        assert_eq!(files.paths().len(), MAX_RECENT_FILES);
        assert_eq!(paths(&files)[0], format!("f{}.sql", MAX_RECENT_FILES - 1));
        assert!(!paths(&files).contains(&"a.sql"));
        assert!(files.remove(Path::new("f0.sql")));
        assert!(!files.remove(Path::new("nope.sql")));
    }

    /// Windows는 대소문자만 다른 경로를 같은 파일로 본다.
    #[cfg(windows)]
    #[test]
    fn windows_paths_ignore_case() {
        let mut files = RecentFiles::default();
        files.touch(Path::new(r"C:\Work\A.sql"));
        files.touch(Path::new(r"D:\b.sql"));
        assert!(files.touch(Path::new(r"c:\work\a.sql")));
        assert_eq!(paths(&files), [r"c:\work\a.sql", r"D:\b.sql"]);
    }

    #[test]
    fn read_write_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            read_recent_files(dir.path()),
            LoadedRecent {
                files: RecentFiles::default(),
                writable: true
            }
        );
        let mut files = RecentFiles::default();
        files.touch(Path::new("a.sql"));
        files.touch(Path::new("b.sql"));

        write_recent_files(dir.path(), &files).unwrap();

        let loaded = read_recent_files(dir.path());
        assert!(loaded.writable);
        assert_eq!(paths(&loaded.files), ["b.sql", "a.sql"]);
    }

    /// 더 높은 버전, 모르는 칸, 깨진 파일은 빈 목록으로 보고 고쳐 쓰지 않는다.
    #[test]
    fn unknown_files_are_not_writable() {
        let dir = tempfile::tempdir().unwrap();
        let editor = dir.path().join(WORKSPACE_DIR);
        std::fs::create_dir_all(&editor).unwrap();
        for text in [
            "version = 2\nfiles = ['a.sql']\n",
            "version = 1\nfiles = ['a.sql']\npinned = []\n",
            "version = 1\nfiles = [",
        ] {
            std::fs::write(editor.join(RECENT_FILE), text).unwrap();
            assert_eq!(
                read_recent_files(dir.path()),
                LoadedRecent::default(),
                "{text}"
            );
        }
    }
}
