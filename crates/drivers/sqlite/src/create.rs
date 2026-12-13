//! 새 DB 파일 만들기. 사용자가 새 파일을 고를 때만 부른다. 연결은 없는 파일을 만들지 않는다([`crate::open`]).

use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;

use dadb_core::CreateFileError;
use rusqlite::{Connection, OpenFlags};

/// `path`에 빈 DB 파일을 만든다. 이미 있으면 건드리지 않고 거절한다.
///
/// - 먼저 `create_new`로 빈 파일을 만든다. 같은 이름의 파일이 있으면 OS가 거절해, 확인과 만들기 사이에 다른 프로그램이
///   만든 파일도 덮어쓰지 않는다.
/// - 그다음 엔진으로 열어 `user_version`을 쓴다. 엔진이 첫 페이지(DB 머리)를 쓴다. 0바이트 파일은 이 엔진은 빈 DB로 열지만
///   다른 도구는 DB로 알아보지 못한다.
/// - 머리를 쓰지 못하면 방금 만든 빈 파일을 지운다.
pub(crate) fn create(path: &Path) -> Result<(), CreateFileError> {
    // 연결처럼 절대 경로로 쓴다. 엔진은 `:memory:`와 `file:`로 시작하는 이름을 파일 이름으로 읽지 않는다.
    let path = std::path::absolute(path).map_err(io_error)?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|err| match err.kind() {
            io::ErrorKind::AlreadyExists => CreateFileError::Exists,
            _ => io_error(err),
        })?;
    write_header(&path).map_err(|err| {
        let _ = fs::remove_file(&path);
        io_error(err)
    })
}

fn write_header(path: &Path) -> rusqlite::Result<()> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.pragma_update(None, "user_version", 0)?;
    conn.close().map_err(|(_, err)| err)
}

fn io_error(err: impl std::error::Error + Send + Sync + 'static) -> CreateFileError {
    CreateFileError::Io(Box::new(err))
}
