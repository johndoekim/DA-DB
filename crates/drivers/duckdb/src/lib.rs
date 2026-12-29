//! DA-DB의 `DuckDB` 드라이버.
//!
//! 엔진은 실행 파일에 넣지 않는다(#186). 공식 라이브러리 파일을 실행 파일 옆에 두고, `DuckDB`에 처음 연결할 때 부른다([`engine`]).
//! 쓰지 않는 사람의 시작 시간과 메모리는 그대로다.
//!
//! 엔진은 동기 라이브러리이고 열린 결과가 연결을 빌리므로, 연결마다 OS 스레드 하나가 연결과 열린 결과를 들고 채널로 요청을 받는다
//! ([`worker`]). tokio 작업 스레드는 막지 않는다.

mod cancel;
mod catalog;
mod connection;
mod create;
mod ddl;
mod engine;
mod error;
mod exit;
mod ffi;
mod kind;
mod library;
mod maintenance;
mod names;
mod open;
mod outline;
mod text;
mod vector;
mod worker;

use std::io;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use dadb_core::{
    ConnectError, Connection, ConnectionConfig, CreateFileError, Driver, SqlDialect, Target,
    TargetForm, TransactionWatch, tr,
};
use tokio::sync::oneshot;

pub use engine::ENGINE_VERSION;

use crate::cancel::{CancelMarks, DuckDbCancelHandle};
use crate::connection::DuckDbConnection;
use crate::engine::Engine;
use crate::exit::Inside;
use crate::worker::Requests;

/// 연결 시간 제한. 다른 드라이버와 같다. 응답하지 않는 네트워크 드라이브의 파일에서 걸린다.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// 엔진 라이브러리를 부르는 데 줄 시간. 60 MB 파일을 디스크에서 읽고 백신이 검사하는 첫 번에만 걸린다. 느린 PC에서 이 시간이
/// [`CONNECT_TIMEOUT`]에 들어가면 멀쩡한 파일을 "연결 시간 초과"로 알리게 되어 따로 잰다.
const LOAD_TIMEOUT: Duration = Duration::from_secs(60);

/// 연결 스레드의 이름.
const THREAD_NAME: &str = "dadb-duckdb";

/// 새 파일을 만드는 스레드의 이름.
const CREATE_THREAD_NAME: &str = "dadb-duckdb-create";

/// 엔진 라이브러리를 부르는 스레드의 이름.
const LOAD_THREAD_NAME: &str = "dadb-duckdb-load";

/// 연결 스레드의 스택 크기. 엔진은 깊게 겹친 식을 재귀로 읽는다. Rust 기본값(2 MiB)은 엔진이 스스로 두는 깊이 한도(1,000)에 닿기
/// 전에 넘칠 수 있다. 쓰지 않은 스택은 주소만 잡고 메모리를 쓰지 않는다.
const THREAD_STACK_BYTES: usize = 8 * 1024 * 1024;

/// DuckDB 드라이버.
pub struct DuckDbDriver;

#[async_trait::async_trait]
impl Driver for DuckDbDriver {
    fn id(&self) -> &'static str {
        "duckdb"
    }

    fn name(&self) -> &'static str {
        "DuckDB"
    }

    fn target_form(&self) -> TargetForm {
        TargetForm::File
    }

    fn dialect(&self) -> SqlDialect {
        SqlDialect::DuckDb
    }

    /// 도는 문장을 멈추면 트랜잭션 전체가 못 쓰게 된다.
    fn cancel_keeps_transaction(&self, _: &str) -> bool {
        false
    }

    async fn connect(
        &self,
        config: &ConnectionConfig,
    ) -> Result<Box<dyn Connection>, ConnectError> {
        let Target::File(file) = &config.target else {
            return Err(ConnectError::UnsupportedTarget);
        };
        load_engine().await?;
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
            .spawn(move || {
                // 연결보다 늦게 버린다. 연결을 닫는 일도 엔진 안에서 한다.
                let queue = Requests::new(queue, Inside::enter());
                match open::open(&path, access) {
                    Ok(session) => {
                        // 기다리던 쪽이 사라졌으면(시간 초과) 여기서 연결을 닫는다.
                        if opened.send(Ok(session.interrupter())).is_ok() {
                            worker::serve(&session, &queue, &thread_marks, &thread_transaction);
                        }
                    }
                    Err(err) => {
                        let _ = opened.send(Err(err));
                    }
                }
            })
            .map_err(unreachable)?;
        let interrupter = tokio::time::timeout(CONNECT_TIMEOUT, opening)
            .await
            .map_err(|_| {
                unreachable(io::Error::new(
                    io::ErrorKind::TimedOut,
                    tr!("연결 시간 초과", "The connection timed out"),
                ))
            })?
            .map_err(unreachable)??;
        let cancel = Arc::new(DuckDbCancelHandle::new(marks, interrupter));
        // 트리 연결은 늘 자동 커밋이다(#63).
        let commit = match config.purpose {
            dadb_core::ConnectionPurpose::Editor => config.commit,
            dadb_core::ConnectionPurpose::Catalog => dadb_core::CommitMode::Auto,
        };
        Ok(Box::new(DuckDbConnection::new(
            requests,
            cancel,
            transaction,
            commit,
        )))
    }

    /// 빈 DB 파일을 만든다. 파일 일은 블로킹이라 따로 스레드에서 한다. 응답하지 않는 네트워크 드라이브에서는 연결과 같은
    /// 시간에 포기한다.
    async fn create_file(&self, path: &Path) -> Result<(), CreateFileError> {
        load_engine()
            .await
            .map_err(|err| CreateFileError::Io(Box::new(err)))?;
        let path = path.to_owned();
        let (done, waiting) = oneshot::channel();
        thread::Builder::new()
            .name(CREATE_THREAD_NAME.into())
            .spawn(move || {
                let _inside = Inside::enter();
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

/// 엔진 라이브러리를 부른다. 이미 불렀으면 바로 끝난다. 디스크를 읽는 일이라 따로 스레드에서 한다.
async fn load_engine() -> Result<(), ConnectError> {
    if Engine::is_loaded() {
        return Ok(());
    }
    let (done, waiting) = oneshot::channel();
    thread::Builder::new()
        .name(LOAD_THREAD_NAME.into())
        .spawn(move || {
            let _ = done.send(open::engine().map(drop));
        })
        .map_err(unreachable)?;
    tokio::time::timeout(LOAD_TIMEOUT, waiting)
        .await
        .map_err(|_| {
            unreachable(io::Error::new(
                io::ErrorKind::TimedOut,
                tr!(
                    "DuckDB 라이브러리를 불러오는 시간 초과",
                    "Loading the DuckDB library timed out"
                ),
            ))
        })?
        .map_err(unreachable)?
}

/// 파일을 열어 보지 못한 연결 실패(경로를 바꾸지 못함, 스레드를 띄우지 못함, 시간 초과).
fn unreachable(err: impl std::error::Error + Send + Sync + 'static) -> ConnectError {
    ConnectError::Unreachable(Box::new(err))
}
