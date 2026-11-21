//! 서버에 취소 요청(CancelRequest)을 보내는 핸들.

use std::sync::atomic::{AtomicBool, Ordering};

use dadb_core::{CancelError, CancelHandle};
use tokio_postgres::{CancelToken, NoTls};

use crate::error::cancel_error;

/// 연결 하나의 취소 핸들. 연결과 결과 스트림이 함께 들고 있다.
///
/// PostgreSQL 서버는 사용자 취소와 `statement_timeout`에 같은 SQLSTATE(57014)를 준다. 그래서 취소를
/// 요청했는지를 따로 기억해 두고, 요청했을 때만 그 에러를 취소로 본다.
pub(crate) struct PgCancelHandle {
    token: CancelToken,
    requested: AtomicBool,
}

impl PgCancelHandle {
    pub(crate) fn new(token: CancelToken) -> Self {
        Self {
            token,
            requested: AtomicBool::new(false),
        }
    }

    /// 새 문장을 실행하기 전에 부른다.
    pub(crate) fn reset(&self) {
        self.requested.store(false, Ordering::SeqCst);
    }

    pub(crate) fn was_requested(&self) -> bool {
        self.requested.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl CancelHandle for PgCancelHandle {
    async fn cancel(&self) -> Result<(), CancelError> {
        // 에러가 취소 요청보다 먼저 도착해도 취소로 보이도록 요청을 보내기 전에 표시한다.
        self.requested.store(true, Ordering::SeqCst);
        self.token.cancel_query(NoTls).await.map_err(cancel_error)
    }
}
