//! DA-DB의 SQLite 드라이버.
//!
//! `rusqlite`로 SQLite 엔진을 실행 파일에 함께 넣는다. SQLite 엔진은 동기 라이브러리이고 열린 결과가 연결을 빌리므로, 연결마다
//! OS 스레드 하나가 연결과 열린 결과를 들고 채널로 요청을 받는다([`worker`]). tokio 작업 스레드는 막지 않는다.

mod ahead;
mod cancel;
mod catalog;
mod connection;
mod create;
mod ddl;
mod error;
mod maintenance;
mod names;
mod open;
mod outline;
mod value;
mod worker;

use std::io;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use dadb_core::{
    ConnectError, Connection, ConnectionConfig, CreateFileError, Driver, SqlDialect, Target,
    TargetForm, TransactionWatch, is_read_only_sql, tr,
};
use tokio::sync::oneshot;

pub use ahead::READ_AHEAD_BYTES;
pub use open::BUSY_WAIT;

use crate::cancel::{CancelMarks, SqliteCancelHandle};
use crate::connection::SqliteConnection;

/// 연결 시간 제한. 다른 드라이버와 같다. 응답하지 않는 네트워크 드라이브의 파일에서 걸린다.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// 연결 스레드의 이름.
const THREAD_NAME: &str = "dadb-sqlite";

/// 새 파일을 만드는 스레드의 이름.
const CREATE_THREAD_NAME: &str = "dadb-sqlite-create";

/// 연결 스레드의 스택 크기. SQLite 엔진은 `LIKE`·`GLOB` 패턴의 `%`·`*`마다 재귀해, 허용하는 가장 긴 패턴(50,000바이트)에서
/// Rust 기본값(2 MiB)을 넘기고 앱 전체가 죽는다. 4 MiB 스택에서는 넘치지 않아 두 배로 둔다. 쓰지 않은 스택은 주소만 잡고 메모리를
/// 쓰지 않는다.
const THREAD_STACK_BYTES: usize = 8 * 1024 * 1024;

/// SQLite 드라이버.
pub struct SqliteDriver;

#[async_trait::async_trait]
impl Driver for SqliteDriver {
    fn id(&self) -> &'static str {
        "sqlite"
    }

    fn name(&self) -> &'static str {
        "SQLite"
    }

    fn target_form(&self) -> TargetForm {
        TargetForm::File
    }

    fn dialect(&self) -> SqlDialect {
        SqlDialect::Sqlite
    }

    /// 읽기 문장의 취소는 그 문장만 멈추고 트랜잭션을 남긴다. 쓰기 취소는 트랜잭션 전체를 되돌린다.
    fn cancel_keeps_transaction(&self, sql: &str) -> bool {
        is_read_only_sql(sql, SqlDialect::Sqlite)
    }

    async fn connect(
        &self,
        config: &ConnectionConfig,
    ) -> Result<Box<dyn Connection>, ConnectError> {
        let Target::File(file) = &config.target else {
            return Err(ConnectError::UnsupportedTarget);
        };
        let (path, access) = (file.path.clone(), config.access);
        let marks = Arc::new(CancelMarks::default());
        let (requests, queue) = mpsc::channel();
        let (opened, opening) = oneshot::channel();
        let thread_marks = Arc::clone(&marks);
        let transaction = Arc::new(TransactionWatch::new());
        let thread_transaction = Arc::clone(&transaction);
        thread::Builder::new()
            .name(THREAD_NAME.into())
            .stack_size(THREAD_STACK_BYTES)
            .spawn(move || match open::open(&path, access, &thread_marks) {
                Ok(conn) => {
                    // 기다리던 쪽이 사라졌으면(시간 초과) 여기서 연결을 닫는다.
                    if opened.send(Ok(conn.get_interrupt_handle())).is_ok() {
                        worker::serve(&conn, &queue, &thread_marks, &thread_transaction);
                    }
                }
                Err(err) => {
                    let _ = opened.send(Err(err));
                }
            })
            .map_err(unreachable)?;
        let interrupt = tokio::time::timeout(CONNECT_TIMEOUT, opening)
            .await
            .map_err(|_| {
                unreachable(io::Error::new(
                    io::ErrorKind::TimedOut,
                    tr!("연결 시간 초과", "The connection timed out"),
                ))
            })?
            .map_err(unreachable)??;
        let cancel = Arc::new(SqliteCancelHandle::new(marks, interrupt));
        // 트리 연결은 늘 자동 커밋이다(#63).
        let commit = match config.purpose {
            dadb_core::ConnectionPurpose::Editor => config.commit,
            dadb_core::ConnectionPurpose::Catalog => dadb_core::CommitMode::Auto,
        };
        Ok(Box::new(SqliteConnection::new(
            requests,
            cancel,
            transaction,
            commit,
        )))
    }

    /// 빈 DB 파일을 만든다. 파일 일은 블로킹이라 따로 스레드에서 한다. 응답하지 않는 네트워크 드라이브에서는 연결과 같은
    /// 시간에 포기한다.
    async fn create_file(&self, path: &Path) -> Result<(), CreateFileError> {
        let path = path.to_owned();
        let (done, waiting) = oneshot::channel();
        thread::Builder::new()
            .name(CREATE_THREAD_NAME.into())
            .spawn(move || {
                let _ = done.send(create::create(&path));
            })
            .map_err(|err| CreateFileError::Io(Box::new(err)))?;
        tokio::time::timeout(CONNECT_TIMEOUT, waiting)
            .await
            .map_err(|_| {
                CreateFileError::Io(Box::new(io::Error::new(
                    io::ErrorKind::TimedOut,
                    tr!("파일 만들기 시간 초과", "Creating the file timed out"),
                )))
            })?
            .map_err(|err| CreateFileError::Io(Box::new(err)))?
    }
}

/// 파일을 열어 보지 못한 연결 실패(경로를 바꾸지 못함, 스레드를 띄우지 못함, 시간 초과).
fn unreachable(err: impl std::error::Error + Send + Sync + 'static) -> ConnectError {
    ConnectError::Unreachable(Box::new(err))
}
