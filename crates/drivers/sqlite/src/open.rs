//! 파일 열기와 연결 설정. 연결 스레드에서 부른다.

use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use dadb_core::{AccessMode, ConnectError};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags};

use crate::cancel::CancelMarks;
use crate::error::connect_error;
use crate::unreachable;

/// 다른 연결이 쥔 잠금을 기다리는 최대 시간. `rusqlite`와 같은 값이다.
pub const BUSY_WAIT: Duration = Duration::from_secs(5);

/// 잠금이 풀렸는지 다시 보는 간격. 그때마다 취소도 본다.
const BUSY_STEP: Duration = Duration::from_millis(10);

/// 취소를 보는 간격(SQLite 가상 기계 명령 수). 1 ms보다 짧고, 결과를 받는 시간에 드러나지 않는다.
const PROGRESS_OPS: i32 = 10_000;

/// 이미 있는 DB 파일을 연다. 없으면 만들지 않는다.
///
/// - 절대 경로로 바꿔 연다. SQLite 엔진은 `:memory:`와 `file:`로 시작하는 이름을 파일 이름으로 읽지 않는다. 메모리 DB는
///   연결마다 따로라 에디터와 트리가 다른 DB를 보게 된다.
/// - 파일을 실제로 읽어 본다. SQLite 엔진은 열기만 해서는 파일을 읽지 않아 DB가 아닌 파일도 열린다.
/// - 외래 키를 켠다. SQLite 기본값은 꺼짐이라 부모 행을 지우면 고아 행이 조용히 생긴다.
pub(crate) fn open(
    path: &Path,
    access: AccessMode,
    marks: &Arc<CancelMarks>,
) -> Result<Connection, ConnectError> {
    let path = std::path::absolute(path).map_err(unreachable)?;
    let mode = match access {
        AccessMode::ReadWrite => OpenFlags::SQLITE_OPEN_READ_WRITE,
        AccessMode::ReadOnly => OpenFlags::SQLITE_OPEN_READ_ONLY,
    };
    // 연결은 이 스레드에서만 쓰므로 SQLite 안의 연결 잠금이 필요 없다.
    let mut conn = Connection::open_with_flags(&path, mode | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|err| connect_error(&err))?;
    configure(&mut conn, marks).map_err(|err| connect_error(&err))?;
    if access == AccessMode::ReadOnly && !conn.is_readonly("main").unwrap_or(false) {
        return Err(ConnectError::ReadOnlyNotApplied);
    }
    Ok(conn)
}

fn configure(conn: &mut Connection, marks: &Arc<CancelMarks>) -> rusqlite::Result<()> {
    // SQLite의 기본 잠금 대기는 취소를 보지 않고 끝까지 잔다.
    let waiting = Arc::clone(marks);
    let mut since = Instant::now();
    conn.busy_handler(Some(move |tries: i32| {
        if tries == 0 {
            since = Instant::now();
        }
        if waiting.running_is_cancelled() || since.elapsed() >= BUSY_WAIT {
            return false;
        }
        thread::sleep(BUSY_STEP);
        true
    }))?;
    let running = Arc::clone(marks);
    conn.progress_handler(PROGRESS_OPS, Some(move || running.running_is_cancelled()))?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY, true)?;
    conn.query_row("PRAGMA schema_version", [], |row| row.get::<_, i64>(0))?;
    Ok(())
}
