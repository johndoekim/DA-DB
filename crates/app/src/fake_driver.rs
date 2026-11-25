//! 테스트용 가짜 드라이버. core trait을 구현하므로 화면 테스트가 Docker 없이 돈다.
//!
//! SQL 문자열에 따라 정해진 동작을 한다.
//!
//! | SQL | 동작 |
//! |---|---|
//! | `fake rows N` | 가짜 결과 열(20개)로 N행 |
//! | `fake sleep` | 취소될 때까지 `execute`에서 기다린 뒤 `Cancelled` |
//! | `fake update` | 열 없는 결과, 영향받은 행 3 |
//! | `fake error` | 서버 에러(SQLSTATE 42601, 6번째 글자) |
//! | `fake lost` | 연결 끊김 |
//!
//! 연결: 비밀번호가 `wrong`으로 시작하면 거절(28P01), 호스트가 `unreachable`이면 닿지 못함, 호스트가
//! `tls-untrusted`이면 TLS 실패(발급 기관을 믿을 수 없음). 모드가 `Disable`이면 평문, 아니면 TLS로
//! 연결한 것으로 본다.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use dadb_core::{
    AccessMode, CancelError, CancelHandle, ColumnInfo, ConnectError, Connection, ConnectionConfig,
    Driver, Execution, QueryError, ResultChunk, ResultStream, ServerError, SqlDialect, TlsFailure,
    TlsMode, Transport,
};
use tokio::sync::Notify;

use crate::fake_result::{fake_chunk, fake_columns};

/// 테스트가 들여다보는 가짜 드라이버의 기록.
#[derive(Default)]
pub struct FakeState {
    /// 연결을 시도한 횟수.
    pub connects: AtomicUsize,
    /// 취소를 요청받은 횟수.
    pub cancels: AtomicUsize,
    /// 마지막 연결 시도의 TLS 모드.
    pub last_tls: Mutex<Option<TlsMode>>,
    /// 마지막 연결 시도의 접근 방식.
    pub last_access: Mutex<Option<AccessMode>>,
    /// `fake sleep`을 깨운다. 취소가 `execute`보다 먼저 와도 잃지 않게 `notify_one`으로 남긴다.
    wake: Notify,
}

#[derive(Default)]
pub struct FakeDriver {
    pub state: Arc<FakeState>,
}

#[async_trait::async_trait]
impl Driver for FakeDriver {
    fn id(&self) -> &'static str {
        "fake"
    }

    fn dialect(&self) -> SqlDialect {
        SqlDialect::Postgres
    }

    async fn connect(
        &self,
        config: &ConnectionConfig,
    ) -> Result<Box<dyn Connection>, ConnectError> {
        self.state.connects.fetch_add(1, Ordering::SeqCst);
        *self
            .state
            .last_tls
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다") = Some(config.tls.clone());
        *self
            .state
            .last_access
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다") = Some(config.access);
        if config.host == "unreachable" {
            return Err(ConnectError::Unreachable("fake unreachable".into()));
        }
        if config.host == "tls-untrusted" {
            return Err(ConnectError::Tls(TlsFailure::UnknownIssuer));
        }
        if config.password.expose().starts_with("wrong") {
            return Err(ConnectError::Rejected(server_error(
                "28P01",
                &format!(
                    "password authentication failed for user \"{}\"",
                    config.user
                ),
                None,
            )));
        }
        Ok(Box::new(FakeConnection {
            state: Arc::clone(&self.state),
            transport: match config.tls {
                TlsMode::Disable => Transport::Plain,
                _ => Transport::Tls,
            },
        }))
    }
}

struct FakeConnection {
    state: Arc<FakeState>,
    /// 모드가 `Disable`이면 평문, 아니면 TLS로 연결한 것으로 본다.
    transport: Transport,
}

#[async_trait::async_trait]
impl Connection for FakeConnection {
    fn transport(&self) -> Transport {
        self.transport
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        Arc::new(FakeCancel {
            state: Arc::clone(&self.state),
        })
    }

    async fn execute(&mut self, sql: &str) -> Result<Execution<'_>, QueryError> {
        if let Some(rows) = sql.strip_prefix("fake rows ") {
            let total = rows
                .trim()
                .parse()
                .map_err(|_| QueryError::Unexpected("fake rows 뒤에는 행 수".into()))?;
            return Ok(Execution::Rows(Box::new(FakeStream {
                columns: fake_columns(),
                next: 0,
                total,
            })));
        }
        match sql.trim() {
            "fake sleep" => {
                self.state.wake.notified().await;
                Err(QueryError::Cancelled)
            }
            "fake update" => Ok(Execution::Command {
                rows_affected: Some(3),
            }),
            "fake error" => Err(QueryError::Server(server_error(
                "42601",
                "syntax error at or near \"fake\"",
                Some(6),
            ))),
            "fake lost" => Err(QueryError::ConnectionLost("fake lost".into())),
            other => Err(QueryError::Unexpected(
                format!("가짜 드라이버가 모르는 SQL: {other}").into(),
            )),
        }
    }
}

struct FakeCancel {
    state: Arc<FakeState>,
}

#[async_trait::async_trait]
impl CancelHandle for FakeCancel {
    async fn cancel(&self) -> Result<(), CancelError> {
        self.state.cancels.fetch_add(1, Ordering::SeqCst);
        self.state.wake.notify_one();
        Ok(())
    }
}

struct FakeStream {
    columns: Arc<[ColumnInfo]>,
    next: usize,
    total: usize,
}

#[async_trait::async_trait]
impl ResultStream for FakeStream {
    fn columns(&self) -> &Arc<[ColumnInfo]> {
        &self.columns
    }

    async fn next_chunk(&mut self, max_rows: usize) -> Result<Option<ResultChunk>, QueryError> {
        let rows = max_rows.max(1).min(self.total - self.next);
        if rows == 0 {
            return Ok(None);
        }
        let chunk = fake_chunk(self.next, rows);
        self.next += rows;
        Ok(Some(chunk))
    }
}

fn server_error(sqlstate: &str, message: &str, position: Option<u32>) -> ServerError {
    ServerError {
        sqlstate: sqlstate.into(),
        message: message.into(),
        detail: None,
        hint: None,
        position,
    }
}
