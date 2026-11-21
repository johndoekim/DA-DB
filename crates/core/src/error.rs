//! 드라이버가 돌려주는 에러. 상황별로 나누고, 갈래는 화면이 다르게 반응해야 하는 단위로 둔다.

/// 드라이버 크레이트의 원인 에러를 담는 상자. core는 드라이버의 에러 타입을 모른다.
pub type BoxError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// DB 서버가 돌려준 에러.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message} (SQLSTATE {sqlstate})")]
pub struct ServerError {
    /// SQL 표준 에러 코드(예: `42601` 문법 오류).
    pub sqlstate: Box<str>,
    /// 서버가 준 메시지.
    pub message: Box<str>,
    /// 서버가 덧붙인 자세한 설명.
    pub detail: Option<Box<str>>,
    /// 서버가 제안한 해결 방법.
    pub hint: Option<Box<str>>,
    /// 에러가 난 곳. SQL 안의 글자 위치이고 1부터 센다(바이트가 아니다).
    pub position: Option<u32>,
}

/// 연결하지 못했을 때의 에러.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    /// 서버에 닿지 못했다(주소, 포트, 시간 초과).
    #[error("서버에 연결하지 못했습니다")]
    Unreachable(#[source] BoxError),
    /// 서버가 연결을 거절했다(인증 실패, DB 없음, 연결 수 초과 등).
    #[error("서버가 연결을 거절했습니다: {0}")]
    Rejected(ServerError),
}

/// 쿼리를 실행하거나 결과를 받을 때의 에러.
#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    /// 사용자가 요청한 취소로 멈췄다. 시간 초과로 멈춘 것은 [`QueryError::Server`]다.
    #[error("쿼리가 취소되었습니다")]
    Cancelled,
    /// 서버가 에러를 돌려줬다. 문법 오류도 여기에 온다.
    #[error(transparent)]
    Server(ServerError),
    /// 연결이 끊겼다. 다시 연결해야 한다.
    #[error("연결이 끊겼습니다")]
    ConnectionLost(#[source] BoxError),
    /// 드라이버가 처리하지 못한 응답을 받았다(예: `COPY`).
    #[error("드라이버가 예상하지 못한 응답입니다")]
    Unexpected(#[source] BoxError),
}

/// 취소 요청을 보내지 못했을 때의 에러.
#[derive(Debug, thiserror::Error)]
pub enum CancelError {
    /// 서버에 닿지 못했다.
    #[error("취소 요청을 보내지 못했습니다")]
    Unreachable(#[source] BoxError),
}

#[cfg(test)]
mod tests {
    use super::{ConnectError, QueryError, ServerError};

    fn server_error(sqlstate: &str, message: &str) -> ServerError {
        ServerError {
            sqlstate: sqlstate.into(),
            message: message.into(),
            detail: None,
            hint: None,
            position: None,
        }
    }

    #[test]
    fn server_error_displays_message_and_sqlstate() {
        let err = server_error("42601", "syntax error at or near \"SELEC\"");

        assert_eq!(
            err.to_string(),
            "syntax error at or near \"SELEC\" (SQLSTATE 42601)"
        );
    }

    #[test]
    fn rejected_connect_error_shows_server_message() {
        let err = ConnectError::Rejected(server_error(
            "28P01",
            "password authentication failed for user \"postgres\"",
        ));

        let shown = err.to_string();

        assert!(shown.starts_with("서버가 연결을 거절했습니다: "), "{shown}");
        assert!(shown.ends_with("(SQLSTATE 28P01)"), "{shown}");
    }

    #[test]
    fn query_server_error_is_transparent() {
        let err = server_error("42601", "syntax error");

        assert_eq!(QueryError::Server(err.clone()).to_string(), err.to_string());
    }
}
