//! `tokio-postgres` 에러를 core 에러로 바꾼다. 고아 규칙 때문에 `From` 대신 함수로 둔다.

use std::error::Error as _;
use std::io;
use std::sync::{Arc, OnceLock};

use dadb_core::{
    AuthFailure, BoxError, CancelError, ConnectError, MessageLog, QueryError, ServerClosed,
    ServerError, ServerMessage, TlsFailure, TlsMode,
};
use dadb_driver_net::{CertificateOffer, certificate_failure, other_failure};
use tokio_postgres::error::{DbError, ErrorPosition, Severity, SqlState};

use crate::cancel::PgCancelHandle;
use crate::tls::Handshake;

/// 연결 작업이 서버에게서 들은 것. 문장의 답이 아니어서 `tokio-postgres`가 연결 작업에만 준다.
#[derive(Debug, Default)]
pub(crate) struct Heard {
    /// 서버가 연결을 끊으며 보낸 마지막 메시지(FATAL 등). 쉬는 연결을 서버가 끊으면 다음 호출은 까닭 없는 `closed`
    /// 에러를 받는다. 그래서 남겨 둔다(#75).
    farewell: OnceLock<String>,
    /// 실행 중에 온 메시지(`NOTICE`, `WARNING` 등, #155).
    messages: Arc<MessageLog>,
}

impl Heard {
    /// 연결 작업이 서버 에러로 끝났으면 그 메시지를 남긴다.
    pub(crate) fn keep_farewell(&self, err: &tokio_postgres::Error) {
        if let Some(db) = err.as_db_error() {
            let _ = self.farewell.set(db.message().to_owned());
        }
    }

    pub(crate) fn farewell(&self) -> Option<&str> {
        self.farewell.get().map(String::as_str)
    }

    pub(crate) fn messages(&self) -> &Arc<MessageLog> {
        &self.messages
    }
}

/// 서버 메시지(`NOTICE` 등)를 core 타입으로. 등급은 서버가 쓴 말 그대로다(서버의 `lc_messages`를 따른다).
pub(crate) fn server_message(notice: &DbError) -> ServerMessage {
    ServerMessage::new(Some(notice.severity()), notice.message())
        .with_notes(notice.detail(), notice.hint())
}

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
        // PostgreSQL은 SQLSTATE가 에러를 가리는 번호다.
        native_code: None,
    }
}

/// 연결 실패를 나눈다. TLS 실패는 화면이 할 일을 안내할 수 있게 [`ConnectError::Tls`]로 보낸다.
///
/// `handshake`는 이 연결의 TLS 핸드셰이크가 어디까지 갔는지, `host`는 연결한 호스트다. `offer`는 클라이언트 인증서를
/// 내밀었는지의 기록이고, 서버가 로그인에 답하기 시작했으면 `None`이다(#182).
pub(crate) fn connect_failure(
    err: tokio_postgres::Error,
    mode: &TlsMode,
    handshake: Handshake,
    host: &str,
    offer: Option<&CertificateOffer>,
) -> ConnectError {
    let certificate = rustls_error(&err)
        .and_then(|tls| certificate_failure(tls, host))
        .or_else(|| offer?.closed(socket_error(&err)?));
    if let Some(failure) = certificate {
        return ConnectError::Tls(failure);
    }
    let cause = err.source().map(ToString::to_string);
    match auth_failure_kind(&err.to_string(), cause.as_deref()) {
        Some(AuthKind::Unsupported) => {
            return ConnectError::Auth(AuthFailure::UnsupportedMethod {
                supported: SUPPORTED_AUTH_METHODS,
            });
        }
        // `tokio-postgres` 에러의 표시 문구는 "authentication error"뿐이라 원인 문구를 담는다.
        Some(AuthKind::Other) => {
            let reason: BoxError = match cause {
                Some(cause) => cause.into(),
                None => Box::new(err),
            };
            return ConnectError::Auth(AuthFailure::Other(reason));
        }
        None => {}
    }
    let tls_required = !matches!(mode, TlsMode::Disable | TlsMode::Prefer);
    // 서버가 TLS를 거절하면 `tokio-postgres`는 문자열 에러만 준다. 핸드셰이크를 시작하지 않았고 서버
    // 에러도 네트워크 에러도 아니면 그 경우다.
    if tls_required
        && handshake == Handshake::NotStarted
        && err.as_db_error().is_none()
        && !err.is_closed()
        && !has_io_source(&err)
    {
        return ConnectError::Tls(TlsFailure::ServerRefused);
    }
    if handshake == Handshake::Started {
        return ConnectError::Tls(other_failure(err, mode));
    }
    connect_error(err)
}

/// 이 드라이버(`tokio-postgres`)가 지원하는 인증 방식. 화면이 안내에 쓴다.
const SUPPORTED_AUTH_METHODS: &[&str] = &["password", "md5", "scram-sha-256"];

/// 클라이언트 쪽 인증 실패의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuthKind {
    /// 서버가 요구한 방식을 지원하지 않는다.
    Unsupported,
    /// 그 밖의 인증 실패.
    Other,
}

/// `tokio-postgres` 에러의 표시 문구(`kind_text`)와 원인 문구(`cause_text`)로 인증 실패를 알아본다.
///
/// `tokio-postgres`는 에러 종류(`Kind::Authentication`)를 공개하지 않아 문구로 본다. 문구가 바뀌면
/// `None`이 되어 "서버에 연결하지 못했다"로 돌아갈 뿐이고, 통합 테스트(`tests/connect.rs`)가 잡는다.
pub(crate) fn auth_failure_kind(kind_text: &str, cause_text: Option<&str>) -> Option<AuthKind> {
    if kind_text != "authentication error" {
        return None;
    }
    match cause_text {
        Some("unsupported authentication method" | "unsupported SASL mechanism") => {
            Some(AuthKind::Unsupported)
        }
        _ => Some(AuthKind::Other),
    }
}

/// 원인 체인에서 rustls 에러를 찾는다. `tokio-rustls`는 rustls 에러를 `io::Error` 안에 담는데,
/// `io::Error::source`는 담긴 에러를 건너뛰므로 `get_ref`로 꺼낸다.
fn rustls_error(err: &tokio_postgres::Error) -> Option<&rustls::Error> {
    let mut source = err.source();
    while let Some(cause) = source {
        if let Some(tls) = cause.downcast_ref::<rustls::Error>() {
            return Some(tls);
        }
        if let Some(tls) = cause
            .downcast_ref::<io::Error>()
            .and_then(io::Error::get_ref)
            .and_then(|inner| inner.downcast_ref::<rustls::Error>())
        {
            return Some(tls);
        }
        source = cause.source();
    }
    None
}

pub(crate) fn connect_error(err: tokio_postgres::Error) -> ConnectError {
    match err.as_db_error() {
        Some(db) => ConnectError::Rejected(server_error(db)),
        None => ConnectError::Unreachable(Box::new(err)),
    }
}

/// `cancel`은 이 문장을 실행한 연결의 취소 핸들이다. 실행하는 동안 취소를 요청했는지와 서버가 끊으며 보낸 메시지를
/// 본다.
pub(crate) fn query_error(err: tokio_postgres::Error, cancel: &PgCancelHandle) -> QueryError {
    if let Some(db) = err.as_db_error() {
        let code = db.code();
        if *code == SqlState::QUERY_CANCELED && cancel.was_requested() {
            return QueryError::Cancelled;
        }
        if is_connection_failure(db.parsed_severity(), code) {
            let message = db.message().to_owned();
            return lost(Some(message), err);
        }
        return QueryError::Server(server_error(db));
    }
    if err.is_closed() || has_io_source(&err) {
        lost(cancel.farewell().map(str::to_owned), err)
    } else {
        QueryError::Unexpected(Box::new(err))
    }
}

/// 연결 끊김. 서버가 끊으며 보낸 메시지가 있으면 core [`ServerClosed`]로 함께 담아 화면이 보이게 한다(#75).
fn lost(message: Option<String>, err: tokio_postgres::Error) -> QueryError {
    QueryError::ConnectionLost(match message {
        Some(message) => Box::new(ServerClosed {
            message,
            source: Box::new(err),
        }),
        None => Box::new(err),
    })
}

/// 읽기 전용 확인 쿼리의 실패. 연결이 끊긴 것(입출력, FATAL)은 연결 실패로 알리고, 서버가 답하지 못한 것만 읽기
/// 전용을 걸지 못한 것(연결 풀러 안내)으로 본다(#75).
pub(crate) fn read_only_check_error(err: tokio_postgres::Error) -> ConnectError {
    let lost = err.is_closed()
        || has_io_source(&err)
        || err
            .as_db_error()
            .is_some_and(|db| is_connection_failure(db.parsed_severity(), db.code()));
    if lost {
        connect_error(err)
    } else {
        ConnectError::ReadOnlyNotApplied
    }
}

pub(crate) fn cancel_error(err: tokio_postgres::Error) -> CancelError {
    CancelError::Unreachable(Box::new(err))
}

/// 서버 에러가 연결이 끊긴 것인지 본다. 서버는 FATAL·PANIC을 보낸 뒤 세션을 끝낸다.
///
/// `severity`는 번역되지 않은 severity(`V` 필드)다. 번역된 값(`S` 필드)은 서버의 `lc_messages`에
/// 따라 바뀌어 쓰지 않는다. PostgreSQL 9.6 미만 서버는 `V`를 보내지 않으므로, 그때만 연결 예외(08xxx)와
/// 서버 종료(57P01~57P03) SQLSTATE로 판정한다.
pub(crate) fn is_connection_failure(severity: Option<Severity>, code: &SqlState) -> bool {
    match severity {
        Some(Severity::Fatal | Severity::Panic) => true,
        Some(_) => false,
        None => {
            code.code().starts_with("08")
                || [
                    SqlState::ADMIN_SHUTDOWN,
                    SqlState::CRASH_SHUTDOWN,
                    SqlState::CANNOT_CONNECT_NOW,
                ]
                .contains(code)
        }
    }
}

fn has_io_source(err: &tokio_postgres::Error) -> bool {
    io_kind(err).is_some()
}

/// 원인 체인에 있는 소켓 에러의 종류.
fn io_kind(err: &tokio_postgres::Error) -> Option<io::ErrorKind> {
    let mut source = err.source();
    while let Some(cause) = source {
        if let Some(err) = cause.downcast_ref::<io::Error>() {
            return Some(err.kind());
        }
        source = cause.source();
    }
    None
}

/// 소켓이 끊기거나 실패한 까닭. 서버가 조용히 닫은 것은 `tokio-postgres`가 소켓 에러 없이 알린다.
fn socket_error(err: &tokio_postgres::Error) -> Option<io::ErrorKind> {
    if err.is_closed() {
        Some(io::ErrorKind::UnexpectedEof)
    } else {
        io_kind(err)
    }
}

#[cfg(test)]
mod tests {
    use tokio_postgres::error::{Severity, SqlState};

    use super::{AuthKind, auth_failure_kind, is_connection_failure};

    #[test]
    fn connection_failure_follows_severity() {
        let lost = [
            (Some(Severity::Fatal), "57P05"),
            (Some(Severity::Panic), "XX000"),
            (None, "08006"),
            (None, "57P01"),
        ];
        let kept = [
            (Some(Severity::Error), "08001"),
            (Some(Severity::Error), "57014"),
            (None, "42601"),
        ];
        for (severity, code) in lost {
            assert!(
                is_connection_failure(severity, &SqlState::from_code(code)),
                "{severity:?} {code}"
            );
        }
        for (severity, code) in kept {
            assert!(
                !is_connection_failure(severity, &SqlState::from_code(code)),
                "{severity:?} {code}"
            );
        }
    }

    #[test]
    fn auth_failure_is_recognized() {
        let kind = "authentication error";

        assert_eq!(
            auth_failure_kind(kind, Some("unsupported authentication method")),
            Some(AuthKind::Unsupported)
        );
        assert_eq!(
            auth_failure_kind(kind, Some("unsupported SASL mechanism")),
            Some(AuthKind::Unsupported)
        );
        assert_eq!(
            auth_failure_kind(kind, Some("invalid nonce")),
            Some(AuthKind::Other)
        );
        assert_eq!(auth_failure_kind(kind, None), Some(AuthKind::Other));
        assert_eq!(
            auth_failure_kind("error connecting to server", Some("x")),
            None
        );
        assert_eq!(auth_failure_kind("db error", None), None);
    }
}
