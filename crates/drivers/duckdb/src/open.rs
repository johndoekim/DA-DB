//! 파일 열기. 연결 스레드에서 부른다.

use std::ffi::CString;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use dadb_core::{AccessMode, ConnectError, Value, tr, tr_format};

use crate::engine::{Engine, Session};
use crate::error::{is_open_otherwise, load_error, open_error, rejected};
use crate::{library, unreachable};

/// SQLite 파일의 첫 글자들. 엔진은 이 파일을 보면 없는 확장을 설치하라고 한다.
const SQLITE_MAGIC: &[u8] = b"SQLite format 3\0";

/// 방금 끊은 연결이 파일을 놓기를 기다리는 시간. 연결은 저마다의 스레드가 닫아서, 읽기 전용으로 바꿔 바로 다시 연결하면 앞의 연결이
/// 아직 남아 있을 수 있다.
const RELEASE_WAIT: Duration = Duration::from_secs(1);
const RELEASE_CHECK: Duration = Duration::from_millis(20);

/// 이미 있는 DB 파일을 연다. 없으면 만들지 않는다.
///
/// 절대 경로로 바꿔 연다. 엔진은 `:memory:`와 `md:`로 시작하는 이름을 파일 이름으로 읽지 않는다.
pub(crate) fn open(path: &Path, access: AccessMode) -> Result<Session, ConnectError> {
    let path = std::path::absolute(path).map_err(unreachable)?;
    if matches!(path.try_exists(), Ok(false)) {
        let path = path.display();
        return Err(rejected(tr_format!(
            "파일이 없습니다: {path}",
            "The file does not exist: {path}"
        )));
    }
    if is_sqlite(&path) {
        return Err(rejected(tr!(
            "SQLite 파일입니다. SQLite 연결로 여세요",
            "This is a SQLite file. Open it with a SQLite connection"
        )));
    }
    let session = start(&path, access)?;
    if access == AccessMode::ReadOnly && !is_read_only(&session) {
        return Err(ConnectError::ReadOnlyNotApplied);
    }
    Ok(session)
}

/// 엔진을 부른다. 이미 불렀으면 그것을 돌려준다.
pub(crate) fn engine() -> Result<&'static Engine, ConnectError> {
    let library = library::path().map_err(unreachable)?;
    Engine::load(&library).map_err(|err| load_error(&err, &library))
}

/// 엔진을 부르고 `path`를 연다. 파일이 없으면 엔진이 만든다.
pub(crate) fn start(path: &Path, access: AccessMode) -> Result<Session, ConnectError> {
    let engine = engine()?;
    let name = path.to_str().ok_or_else(|| {
        rejected(tr!(
            "파일 경로에 읽을 수 없는 글자가 있습니다",
            "The file path has characters that cannot be read"
        ))
    })?;
    let name = CString::new(name).map_err(unreachable)?;
    let started = Instant::now();
    loop {
        match engine.open(&name, access) {
            Err(fault) if is_open_otherwise(&fault) && started.elapsed() < RELEASE_WAIT => {
                thread::sleep(RELEASE_CHECK);
            }
            opened => return opened.map_err(|fault| open_error(&fault)),
        }
    }
}

/// 읽지 못하면(다른 프로그램이 잠갔으면) 아니라고 본다. 이유는 엔진이 알린다.
fn is_sqlite(path: &Path) -> bool {
    let mut head = [0; SQLITE_MAGIC.len()];
    File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok_and(|()| head == SQLITE_MAGIC)
}

fn is_read_only(session: &Session) -> bool {
    session
        .rows("SELECT current_setting('access_mode')", &[])
        .is_ok_and(|rows| matches!(&rows[..], [row] if matches!(&row[..], [Value::Text(mode)] if &**mode == "read_only")))
}
