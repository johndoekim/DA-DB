//! 경로 칸(CA 파일, 클라이언트 인증서와 키, SSH 키 파일, 파일 DB) 다듬기와 풀기(#72).
//!
//! 폼과 연결 파일 읽기가 같은 규칙을 쓴다. 앞의 `~`는 저장한 글 그대로 두고 연결할 때 사용자 폴더로 바꾼다.
//! 설정 폴더를 다른 PC와 맞춰 쓰는 사람의 `~`가 남는다.

use std::fmt;
use std::path::{Path, PathBuf};

use dadb_core::{tr, tr_format};

/// 앞뒤 공백을 떼고, 같은 따옴표(`"`, `'`) 한 쌍으로 감쌌으면 벗긴다. 탐색기의 "경로로 복사"는 `"C:\…"`로
/// 붙는다. 따옴표 안의 공백은 둔다.
#[must_use]
pub fn clean_path(text: &str) -> &str {
    let text = text.trim();
    ['"', '\'']
        .into_iter()
        .find_map(|quote| text.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(text)
}

/// 사용자 폴더 아래로 풀 경로(`~`, `~/…`, `~\…`)면 나머지. `~user/…`는 아니다.
fn home_relative(path: &Path) -> Option<&str> {
    let rest = path.to_str()?.strip_prefix('~')?;
    if rest.is_empty() {
        return Some(rest);
    }
    rest.starts_with(['/', '\\'])
        .then(|| rest.trim_start_matches(['/', '\\']))
}

/// 폼이 받는 경로인지: 절대 경로이거나 `~`로 시작한다.
#[must_use]
pub fn is_usable_path(path: &Path) -> bool {
    path.is_absolute() || home_relative(path).is_some()
}

/// 경로를 쓸 수 없는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathProblem {
    /// 상대 경로다. 앱을 띄운 폴더에 따라 가리키는 파일이 달라진다.
    Relative,
    /// `~`로 시작하는데 사용자 폴더를 찾지 못했다.
    NoHome,
}

/// 앞의 `~`를 `home`으로 바꾼다. `~`로 시작하지 않으면 그대로다.
///
/// # Errors
///
/// `~`로 시작하는데 `home`이 없으면 [`PathProblem::NoHome`].
pub fn expand_home(path: &Path, home: Option<&Path>) -> Result<PathBuf, PathProblem> {
    match home_relative(path) {
        None => Ok(path.to_owned()),
        Some(rest) => {
            let home = home.ok_or(PathProblem::NoHome)?;
            Ok(if rest.is_empty() {
                home.to_owned()
            } else {
                home.join(rest)
            })
        }
    }
}

/// [`expand_home`]한 뒤 절대 경로인지 본다.
///
/// # Errors
///
/// 사용자 폴더가 없으면 [`PathProblem::NoHome`], 바꾼 뒤에도 상대 경로면 [`PathProblem::Relative`].
pub fn resolve_path(path: &Path, home: Option<&Path>) -> Result<PathBuf, PathProblem> {
    let resolved = expand_home(path, home)?;
    if resolved.is_absolute() {
        Ok(resolved)
    } else {
        Err(PathProblem::Relative)
    }
}

/// 연결 설정의 경로 칸.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathField {
    /// TLS CA 파일.
    CaFile,
    /// TLS 클라이언트 인증서 파일.
    ClientCert,
    /// TLS 클라이언트 인증서의 개인 키 파일.
    ClientKey,
    /// SSH 개인 키 파일.
    KeyFile,
    /// 점프 서버의 개인 키 파일(#183).
    JumpKeyFile,
    /// 파일 DB.
    DbFile,
}

impl PathField {
    /// 화면에 보일 이름.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::CaFile => tr!("CA 파일", "CA file"),
            Self::ClientCert => tr!("클라이언트 인증서", "client certificate"),
            Self::ClientKey => tr!("클라이언트 인증서 키", "client certificate key"),
            Self::KeyFile => tr!("SSH 키 파일", "SSH key file"),
            Self::JumpKeyFile => tr!("점프 서버 키 파일", "jump server key file"),
            Self::DbFile => tr!("DB 파일", "Database file"),
        }
    }
}

/// 저장된 연결의 경로를 풀지 못해 연결하지 않는다. 글에 비밀값은 없다(경로만).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathError {
    /// 어느 칸인지.
    pub field: PathField,
    /// 저장된 경로.
    pub path: PathBuf,
    /// 까닭.
    pub problem: PathProblem,
}

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (label, path) = (self.field.label(), self.path.display());
        match self.problem {
            PathProblem::Relative => write!(
                f,
                "{}",
                tr_format!(
                    "{label} 경로가 상대 경로라 연결하지 않았습니다: {path}. 연결을 편집해 절대 \
                     경로로 바꾸세요",
                    "Did not connect because the {label} path is relative: {path}. Edit the \
                     connection and use an absolute path"
                )
            ),
            PathProblem::NoHome => {
                write!(
                    f,
                    "{}",
                    tr_format!(
                        "사용자 폴더를 찾지 못해 {label} 경로의 ~를 풀 수 없습니다: {path}",
                        "Could not expand ~ in the {label} path because the home folder was not \
                         found: {path}"
                    )
                )
            }
        }
    }
}

impl std::error::Error for PathError {}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::{Path, PathBuf};

    use super::{
        PathError, PathField, PathProblem, clean_path, expand_home, is_usable_path, resolve_path,
    };

    /// 이 OS의 절대 경로. Windows에서 `C:\dadb\{name}`, 그 밖에서 `/dadb/{name}`이다(Linux에서 `C:\…`는 상대
    /// 경로다).
    pub(crate) fn abs(name: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(r"C:\dadb").join(name)
        } else {
            PathBuf::from("/dadb").join(name)
        }
    }

    #[test]
    fn clean_path_strips_one_pair_of_quotes() {
        let cases = [
            (r#""C:\a b\k""#, r"C:\a b\k"),
            ("'~/k'", "~/k"),
            ("  \"x\"  ", "x"),
            (r#""" "#, ""),
            // 짝이 맞지 않으면 두고, 한 쌍만 벗긴다.
            (r#""a'"#, r#""a'"#),
            (r#"""a"""#, r#""a""#),
            (r#"""#, r#"""#),
            ("  C:\\a  ", "C:\\a"),
            ("\" a \"", " a "),
        ];
        for (text, expected) in cases {
            assert_eq!(clean_path(text), expected, "{text:?}");
        }
    }

    #[test]
    fn tilde_is_expanded_with_home() {
        let home = abs("home");
        let resolve = |text: &str| resolve_path(Path::new(text), Some(&home));

        assert_eq!(resolve("~/.ssh/id"), Ok(home.join(".ssh/id")));
        assert_eq!(resolve(r"~\.ssh\id"), Ok(home.join(r".ssh\id")));
        assert_eq!(resolve("~"), Ok(home.clone()));
        assert_eq!(resolve("~user/x"), Err(PathProblem::Relative));
        assert_eq!(resolve("id_ed25519"), Err(PathProblem::Relative));
        assert_eq!(resolve(abs("k").to_str().unwrap()), Ok(abs("k")));
        assert_eq!(
            resolve_path(Path::new("~/k"), None),
            Err(PathProblem::NoHome)
        );
        // 상대 경로가 되어도 되는 칸(파일 DB)은 `~`만 푼다.
        assert_eq!(
            expand_home(Path::new("app.db"), None),
            Ok(PathBuf::from("app.db"))
        );
        assert_eq!(
            expand_home(Path::new("~/a.db"), Some(&home)),
            Ok(home.join("a.db"))
        );
    }

    #[test]
    fn usable_paths_are_absolute_or_home() {
        for (text, usable) in [
            ("~/k", true),
            ("~", true),
            (r"~\k", true),
            ("~user/k", false),
            ("k", false),
            (r".\k", false),
        ] {
            assert_eq!(is_usable_path(Path::new(text)), usable, "{text}");
        }
        assert!(is_usable_path(&abs("k")));
    }

    #[test]
    fn path_error_tells_field_and_path() {
        let error = PathError {
            field: PathField::CaFile,
            path: PathBuf::from("ca.pem"),
            problem: PathProblem::Relative,
        };
        assert_eq!(
            error.to_string(),
            "CA 파일 경로가 상대 경로라 연결하지 않았습니다: ca.pem. 연결을 편집해 절대 경로로 \
             바꾸세요"
        );
        let error = PathError {
            field: PathField::KeyFile,
            path: PathBuf::from("~/.ssh/id"),
            problem: PathProblem::NoHome,
        };
        assert_eq!(
            error.to_string(),
            "사용자 폴더를 찾지 못해 SSH 키 파일 경로의 ~를 풀 수 없습니다: ~/.ssh/id"
        );
    }
}
