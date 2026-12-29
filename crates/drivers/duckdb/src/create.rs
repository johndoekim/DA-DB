//! 새 DB 파일 만들기. 사용자가 새 파일을 고를 때만 부른다. 연결은 없는 파일을 만들지 않는다([`crate::open`]).

use std::path::Path;

use dadb_core::{AccessMode, CreateFileError};

use crate::open;

/// `path`에 빈 DB 파일을 만든다. 이미 있으면 건드리지 않고 거절한다.
///
/// 확인한 뒤 다른 프로그램이 같은 이름의 파일을 만들어도 덮어쓰지 않는다. 엔진은 있는 파일을 열기만 하고, DB가 아니면(빈 파일도)
/// 거절한다.
pub(crate) fn create(path: &Path) -> Result<(), CreateFileError> {
    let path = std::path::absolute(path).map_err(|err| CreateFileError::Io(Box::new(err)))?;
    match path.try_exists() {
        Ok(false) => {}
        Ok(true) => return Err(CreateFileError::Exists),
        Err(err) => return Err(CreateFileError::Io(Box::new(err))),
    }
    // 엔진은 열 때 머리를 쓰고, 버리면 파일을 놓는다.
    open::start(&path, AccessMode::ReadWrite)
        .map(drop)
        .map_err(|err| CreateFileError::Io(Box::new(err)))
}
