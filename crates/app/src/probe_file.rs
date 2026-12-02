//! 측정 결과 파일 쓰기. 측정 스크립트가 환경변수로 넘긴 경로에 앱이 결과를 쓴다.
//!
//! 스크립트는 회마다 새 이름을 만들어 넘긴다. 환경변수가 이미 있는 파일(사용자 파일 등)을 가리키면 덮어쓰지
//! 않고 실패한다(#6 최종 검토 M-5). 스크립트는 결과 파일이 없는 것으로 실패를 알아챈다.

use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::Path;

/// `path`에 새 파일을 만든다. 이미 있으면 `ErrorKind::AlreadyExists`로 실패하고 그 파일은 건드리지 않는다.
/// 나중에 덧붙일 측정(스크롤)은 돌려받은 파일에 이어 쓴다.
pub fn create_new(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// `path`에 새 파일을 만들어 `contents`를 쓴다. 이미 있으면 `ErrorKind::AlreadyExists`로 실패하고 내용은
/// 그대로 둔다.
pub fn write_new(path: &Path, contents: &str) -> std::io::Result<()> {
    create_new(path)?.write_all(contents.as_bytes())
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;

    use super::write_new;

    #[test]
    fn write_new_creates_file_with_contents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");

        write_new(&path, "123").unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "123");
    }

    #[test]
    fn write_new_keeps_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "옛 내용").unwrap();

        let err = write_new(&path, "123").unwrap_err();

        assert_eq!(err.kind(), ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "옛 내용");
    }
}
