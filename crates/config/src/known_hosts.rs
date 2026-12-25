//! SSH 호스트 키를 저장한 `known_hosts` 파일. 내용의 판단은 `dadb-ssh`가 한다.
//!
//! 앱은 설정 폴더의 파일에만 쓰고, 사용자의 `~/.ssh/known_hosts`는 읽기만 한다.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use dadb_core::{HostKey, tr, tr_format};

/// 설정 폴더 안의 파일 이름.
pub const KNOWN_HOSTS_FILE: &str = "known_hosts";

/// 앱의 `known_hosts`를 읽지 못했다.
#[derive(Debug, thiserror::Error)]
#[error("{}", tr_format!(
    "{}을(를) 읽지 못했습니다: {source}",
    "Could not read {}: {source}",
    path.display()
))]
pub struct KnownHostsError {
    path: PathBuf,
    source: io::Error,
}

/// 사용자의 `~/.ssh/known_hosts` 경로. 홈 폴더를 찾지 못하면 `None`이다.
#[must_use]
pub fn user_known_hosts() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join(".ssh").join(KNOWN_HOSTS_FILE))
}

/// 앱의 파일(`dir` 아래)과 사용자의 파일 내용을 경로와 함께 읽는다. 없는 파일은 건너뛴다. 사용자의 파일은 읽지
/// 못해도 건너뛴다. 있으면 다시 묻지 않으려고 보는 것이다.
///
/// # Errors
///
/// 앱의 파일이 있는데 읽지 못하면 [`KnownHostsError`]. 저장된 키를 모르는 채로 처음 보는 서버라고 묻지 않는다.
pub fn read_known_hosts(
    dir: &Path,
    user_file: Option<&Path>,
) -> Result<Vec<(PathBuf, String)>, KnownHostsError> {
    let mut files = Vec::with_capacity(2);
    let app_file = dir.join(KNOWN_HOSTS_FILE);
    match read_lossy(&app_file) {
        Ok(text) => files.push((app_file, text)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(source) => {
            return Err(KnownHostsError {
                path: app_file,
                source,
            });
        }
    }
    if let Some(path) = user_file
        && let Ok(text) = read_lossy(path)
    {
        files.push((path.to_owned(), text));
    }
    Ok(files)
}

/// 글이 아닌 바이트는 바꿔 읽는다. 그런 줄만 쓸 수 없게 된다.
fn read_lossy(path: &Path) -> io::Result<String> {
    fs::read(path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// 사용자가 믿은 호스트 키를 앱의 파일 끝에 한 줄로 더한다. 폴더와 파일이 없으면 만든다.
///
/// # Errors
///
/// 호스트 이름으로 쓸 수 없는 글자가 있거나 파일을 쓰지 못하면 I/O 에러.
pub fn trust_host(dir: &Path, key: &HostKey) -> io::Result<()> {
    // 줄을 나누거나 여러 호스트로 읽히는 글자. 연결 파일을 손으로 고친 경우에만 나온다.
    let unusable = |c: char| c.is_whitespace() || c.is_control() || ",*?!|#@".contains(c);
    if key.host.is_empty() || key.host.contains(unusable) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            tr!(
                "호스트 이름에 쓸 수 없는 글자가 있습니다",
                "The host name contains characters that are not allowed"
            ),
        ));
    }
    let host = key.host.to_lowercase();
    let name = if key.port == 22 {
        host
    } else {
        format!("[{host}]:{}", key.port)
    };
    fs::create_dir_all(dir)?;
    let path = dir.join(KNOWN_HOSTS_FILE);
    let ends_without_newline = match fs::read(&path) {
        Ok(bytes) => bytes.last().is_some_and(|last| *last != b'\n'),
        Err(err) if err.kind() == io::ErrorKind::NotFound => false,
        Err(err) => return Err(err),
    };
    let separator = if ends_without_newline { "\n" } else { "" };
    // 한 번의 쓰기로 더해 앱을 둘 띄워도 줄이 섞이지 않는다.
    let line = format!("{separator}{name} {}\n", key.openssh);
    let mut file = OpenOptions::new().append(true).create(true).open(&path)?;
    file.write_all(line.as_bytes())?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use dadb_core::HostKey;

    use super::{KNOWN_HOSTS_FILE, read_known_hosts, trust_host};

    const KEY: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIP6UG1Wpq02F8lMC+rri1kUIDh1weBR3IStdSwSRUxQH";

    fn key(host: &str, port: u16) -> HostKey {
        HostKey {
            host: host.into(),
            port,
            key_type: "ED25519".into(),
            fingerprint: "SHA256:x".into(),
            openssh: KEY.into(),
        }
    }

    #[test]
    fn missing_files_are_skipped() {
        let dir = tempfile::tempdir().unwrap();

        let files = read_known_hosts(dir.path(), Some(&dir.path().join("no/known_hosts"))).unwrap();

        assert_eq!(files, []);
    }

    #[test]
    fn both_files_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join(KNOWN_HOSTS_FILE);
        let user = dir.path().join("user_hosts");
        fs::write(&app, "app\n").unwrap();
        // 글이 아닌 바이트가 섞인 줄은 다른 줄을 막지 않는다.
        fs::write(&user, b"user\n\xFF\n").unwrap();

        let files = read_known_hosts(dir.path(), Some(&user)).unwrap();

        assert_eq!(files.len(), 2);
        assert_eq!(files[0], (app, "app\n".to_owned()));
        assert_eq!(files[1].0, user);
        assert!(files[1].1.starts_with("user\n"));
    }

    /// 앱의 파일을 읽지 못하면 실패다. 저장된 키를 모르는 채로 처음 보는 서버라고 묻지 않는다. 사용자의 파일은
    /// 있으면 좋은 것이라 건너뛴다.
    #[test]
    fn unreadable_app_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        // 폴더는 파일로 읽을 수 없다.
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        assert_eq!(read_known_hosts(dir.path(), Some(&folder)).unwrap(), []);

        fs::create_dir(dir.path().join(KNOWN_HOSTS_FILE)).unwrap();
        let err = read_known_hosts(dir.path(), None).unwrap_err();

        assert!(err.to_string().contains(KNOWN_HOSTS_FILE), "{err}");
    }

    #[test]
    fn trust_host_appends_one_line() {
        let dir = tempfile::tempdir().unwrap();
        // 설정 폴더가 아직 없어도 만든다.
        let dir = dir.path().join("DA-DB");
        let read = || fs::read_to_string(dir.join(KNOWN_HOSTS_FILE)).unwrap();

        trust_host(&dir, &key("Bastion.example.com", 22)).unwrap();
        assert_eq!(read(), format!("bastion.example.com {KEY}\n"));

        // 손으로 고치다 마지막 줄바꿈이 없어졌다.
        fs::write(dir.join(KNOWN_HOSTS_FILE), "first line").unwrap();
        trust_host(&dir, &key("::1", 2222)).unwrap();
        assert_eq!(read(), format!("first line\n[::1]:2222 {KEY}\n"));
    }

    /// 연결 파일을 손으로 고쳐 호스트에 줄바꿈을 넣어도 다른 줄을 끼워 넣지 못한다.
    #[test]
    fn host_with_spaces_is_refused() {
        let dir = tempfile::tempdir().unwrap();

        for host in ["a b", "a\nb ssh-ed25519 AAAA", "", "a,b", "*"] {
            assert!(trust_host(dir.path(), &key(host, 22)).is_err(), "{host:?}");
        }
        assert!(!dir.path().join(KNOWN_HOSTS_FILE).exists());
    }
}
