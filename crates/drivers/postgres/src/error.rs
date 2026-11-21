//! `tokio-postgres` 에러를 core 에러로 바꾼다. 고아 규칙 때문에 `From` 대신 함수로 둔다.

use std::error::Error as _;

use dadb_core::{CancelError, ConnectError, QueryError, ServerError};
use tokio_postgres::error::{DbError, ErrorPosition, SqlState};

pub(crate) fn server_error(db: &DbError) -> ServerError {
    ServerError {
        sqlstate: db.code().code().into(),
        message: db.message().into(),
        detail: db.detail().map(Into::into),
        hint: db.hint().map(Into::into),
        // 서버가 내부에서 만든 쿼리 안의 위치는 사용자가 쓴 SQL과 맞지 않아 넣지 않는다.
        position: match db.position() {
            Some(ErrorPosition::Original(position)) => Some(*position),
            Some(ErrorPosition::Internal { .. }) | None => None,
        },
    }
}

pub(crate) fn connect_error(err: tokio_postgres::Error) -> ConnectError {
    match err.as_db_error() {
        Some(db) => ConnectError::Rejected(server_error(db)),
        None => ConnectError::Unreachable(Box::new(err)),
    }
}

/// `cancel_requested`는 이 문장을 실행하는 동안 취소 핸들이 불렸는지다.
pub(crate) fn query_error(err: tokio_postgres::Error, cancel_requested: bool) -> QueryError {
    if let Some(db) = err.as_db_error() {
        let code = db.code();
        if *code == SqlState::QUERY_CANCELED && cancel_requested {
            return QueryError::Cancelled;
        }
        if is_connection_failure(code) {
            return QueryError::ConnectionLost(Box::new(err));
        }
        return QueryError::Server(server_error(db));
    }
    if err.is_closed() || has_io_source(&err) {
        QueryError::ConnectionLost(Box::new(err))
    } else {
        QueryError::Unexpected(Box::new(err))
    }
}

pub(crate) fn cancel_error(err: tokio_postgres::Error) -> CancelError {
    CancelError::Unreachable(Box::new(err))
}

/// 연결 예외(08xxx)와 서버 종료(57P01~57P03)는 연결이 끊긴 것으로 본다.
fn is_connection_failure(code: &SqlState) -> bool {
    code.code().starts_with("08")
        || [
            SqlState::ADMIN_SHUTDOWN,
            SqlState::CRASH_SHUTDOWN,
            SqlState::CANNOT_CONNECT_NOW,
        ]
        .contains(code)
}

fn has_io_source(err: &tokio_postgres::Error) -> bool {
    let mut source = err.source();
    while let Some(cause) = source {
        if cause.is::<std::io::Error>() {
            return true;
        }
        source = cause.source();
    }
    false
}
