//! `rusqlite` 에러를 core 에러로 바꾼다. 고아 규칙 때문에 `From` 대신 함수로 둔다.

use dadb_core::{ConnectError, QueryError, ServerError, tr};
use rusqlite::{Error, ErrorCode, ffi};

/// 번호가 없는 에러(드라이버가 거절한 SQL).
fn refused(message: &str) -> ServerError {
    ServerError {
        sqlstate: "".into(),
        message: message.into(),
        detail: None,
        hint: None,
        position: None,
        native_code: None,
    }
}

/// SQLite 에러. SQLSTATE가 없고, 번호는 확장 번호(예: 2067 UNIQUE 위반)다.
fn sqlite_error(err: ffi::Error, message: &str, position: Option<u32>) -> ServerError {
    ServerError {
        position,
        native_code: Some(err.extended_code),
        ..refused(message)
    }
}

/// SQLite 엔진이 돌려준 에러나 드라이버가 거절한 SQL이면 화면에 보일 에러. 그 밖은 `None`이다.
fn server_error(err: &Error, sql: &str) -> Option<ServerError> {
    match err {
        Error::SqliteFailure(code, message) => Some(match message {
            Some(message) => sqlite_error(*code, message, None),
            None => sqlite_error(*code, &code.to_string(), None),
        }),
        Error::SqlInputError {
            error,
            msg,
            sql: part,
            offset,
        } => Some(sqlite_error(*error, msg, position(sql, part, *offset))),
        Error::MultipleStatement => Some(refused(tr!(
            "문장이 둘 이상이라 실행하지 않았습니다. 문장을 나눠 실행하세요",
            "The SQL was not run because it has more than one statement. Run the statements \
             separately"
        ))),
        _ => None,
    }
}

/// 에러가 난 글자 위치(1부터). `part`는 SQLite 엔진에 넘긴 나머지 글(`sql`의 뒷부분)이고 `offset`은 그 안의 바이트 위치다.
fn position(sql: &str, part: &str, offset: i32) -> Option<u32> {
    let start = sql.len().checked_sub(part.len())?;
    let before = sql.get(..start + usize::try_from(offset).ok()?)?;
    u32::try_from(before.chars().count() + 1).ok()
}

/// 드라이버가 실행하지 않고 거절한 SQL.
pub(crate) fn refused_sql(message: &str) -> QueryError {
    QueryError::Server(refused(message))
}

/// 실행 중 에러. 취소한 문장이 중단되거나 잠금을 기다리다 끝났으면 취소다.
pub(crate) fn query_error(err: Error, sql: &str, cancelled: bool) -> QueryError {
    let stopped = matches!(
        err.sqlite_error_code(),
        Some(ErrorCode::OperationInterrupted | ErrorCode::DatabaseBusy)
    );
    if cancelled && stopped {
        return QueryError::Cancelled;
    }
    match server_error(&err, sql) {
        Some(server) => QueryError::Server(server),
        None => QueryError::Unexpected(Box::new(err)),
    }
}

/// 파일을 열거나 연결을 설정할 때의 에러. 화면은 `Rejected`의 문구만 보인다(`Unreachable`은 "서버에 연결하지
/// 못했습니다"를 붙여 파일에 맞지 않는다).
pub(crate) fn connect_error(err: &Error) -> ConnectError {
    ConnectError::Rejected(server_error(err, "").unwrap_or_else(|| refused(&err.to_string())))
}

/// 연결 스레드가 끝났다.
pub(crate) fn worker_gone() -> QueryError {
    QueryError::ConnectionLost(
        tr!(
            "연결을 맡은 스레드가 끝났습니다",
            "The thread that handles this connection has ended"
        )
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::position;

    #[test]
    fn position_counts_characters_of_the_whole_sql() {
        assert_eq!(
            position("SELECT '한글', x", "SELECT '한글', x", 17),
            Some(14)
        );
        assert_eq!(position("가; NOPE", " NOPE", 1), Some(4));
        assert_eq!(position("가", "가", 1), None, "글자 중간");
        assert_eq!(position("a", "abc", 0), None);
        assert_eq!(position("a", "a", -1), None);
    }
}
