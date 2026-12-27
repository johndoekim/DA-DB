//! 서버 에러 패킷과 I/O 에러를 core 에러로 바꾼다. 고아 규칙 때문에 `From` 대신 함수로 둔다.

use std::io;

use dadb_core::{BoxError, ConnectError, QueryError, ServerError, TlsFailure, TlsMode};
use dadb_driver_net::{CertificateOffer, certificate_failure, other_failure};
use mysql_common::constants::CapabilityFlags;
use mysql_common::io::ParseBuf;
use mysql_common::packets::ErrPacket;

/// SQLSTATE가 없는 에러(연결 전 에러 등)에 넣는 일반 값.
const GENERAL_SQLSTATE: &str = "HY000";

/// 서버가 세션을 끝내며 보내는 에러 번호: 서버 종료(1053), MariaDB 연결 끊김(1927), 쉰 시간 초과(4031).
const SESSION_ENDING_CODES: [i32; 3] = [1053, 1927, 4031];

/// 서버 에러 패킷(`0xFF`로 시작)을 core 서버 에러로 바꾼다. 해석하지 못하면 내용을 그대로 메시지로 둔다.
pub(crate) fn server_error(payload: &[u8], capabilities: CapabilityFlags) -> ServerError {
    match ParseBuf(payload).parse::<ErrPacket<'_>>(capabilities) {
        Ok(ErrPacket::Error(err)) => ServerError {
            sqlstate: err
                .sql_state_ref()
                .map_or_else(|| GENERAL_SQLSTATE.into(), |state| state.as_str().into()),
            message: err.message_str().into(),
            detail: None,
            hint: None,
            // MySQL은 에러가 난 글자 위치를 주지 않는다(메시지에 "near '…' at line N"으로 쓴다).
            position: None,
            native_code: Some(i32::from(err.error_code())),
        },
        Ok(ErrPacket::Progress(_)) | Err(_) => ServerError {
            sqlstate: GENERAL_SQLSTATE.into(),
            message: String::from_utf8_lossy(payload.get(1..).unwrap_or_default()).into(),
            detail: None,
            hint: None,
            position: None,
            native_code: None,
        },
    }
}

/// 실행 중 받은 서버 에러. 세션을 끝내는 에러는 연결 끊김이다.
pub(crate) fn query_error(err: ServerError) -> QueryError {
    if err
        .native_code
        .is_some_and(|code| SESSION_ENDING_CODES.contains(&code))
    {
        QueryError::ConnectionLost(Box::new(err))
    } else {
        QueryError::Server(err)
    }
}

/// 실행 중 소켓 에러: 연결이 끊겼다.
pub(crate) fn lost(err: io::Error) -> QueryError {
    QueryError::ConnectionLost(Box::new(err))
}

/// 드라이버가 처리하지 못한 응답.
pub(crate) fn unexpected(err: impl Into<BoxError>) -> QueryError {
    QueryError::Unexpected(err.into())
}

/// 연결 중 소켓 에러.
pub(crate) fn unreachable(err: impl Into<BoxError>) -> ConnectError {
    ConnectError::Unreachable(err.into())
}

/// TLS 핸드셰이크 실패. 인증서 때문에 실패한 것은 화면이 안내할 갈래로 바꾼다.
pub(crate) fn tls_failure(
    err: &io::Error,
    host: &str,
    mode: &TlsMode,
    offer: &CertificateOffer,
) -> TlsFailure {
    certificate_problem(err, host, offer).unwrap_or_else(|| other_failure(err.to_string(), mode))
}

/// 핸드셰이크를 마치고 로그인을 보낸 뒤, 서버의 첫 응답을 기다리다 난 소켓 에러. TLS 1.3에서는 서버가 우리 인증서를 받지
/// 않았다는 경고가 이때 온다(#182).
pub(crate) fn no_answer(err: io::Error, host: &str, offer: &CertificateOffer) -> ConnectError {
    match certificate_problem(&err, host, offer) {
        Some(failure) => ConnectError::Tls(failure),
        None => unreachable(err),
    }
}

fn certificate_problem(
    err: &io::Error,
    host: &str,
    offer: &CertificateOffer,
) -> Option<TlsFailure> {
    err.get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>())
        .and_then(|tls| certificate_failure(tls, host))
        .or_else(|| offer.closed(err.kind()))
}

#[cfg(test)]
mod tests {
    use dadb_core::QueryError;
    use mysql_common::constants::CapabilityFlags;

    use super::{query_error, server_error};

    fn err_packet(code: u16, state: &str, message: &str) -> Vec<u8> {
        let mut payload = vec![0xFF];
        payload.extend_from_slice(&code.to_le_bytes());
        payload.push(b'#');
        payload.extend_from_slice(state.as_bytes());
        payload.extend_from_slice(message.as_bytes());
        payload
    }

    #[test]
    fn err_packet_keeps_code_state_and_message() {
        let err = server_error(
            &err_packet(1064, "42000", "You have an error"),
            CapabilityFlags::CLIENT_PROTOCOL_41,
        );

        assert_eq!(&*err.sqlstate, "42000");
        assert_eq!(&*err.message, "You have an error");
        assert_eq!(err.native_code, Some(1064));
        assert_eq!(err.position, None);
    }

    #[test]
    fn err_packet_without_state_uses_general_state() {
        let mut payload = vec![0xFF];
        payload.extend_from_slice(&1040_u16.to_le_bytes());
        payload.extend_from_slice(b"Too many connections");

        let err = server_error(&payload, CapabilityFlags::empty());

        assert_eq!(&*err.sqlstate, "HY000");
        assert_eq!(&*err.message, "Too many connections");
        assert_eq!(err.native_code, Some(1040));
    }

    #[test]
    fn session_ending_errors_are_connection_lost() {
        let caps = CapabilityFlags::CLIENT_PROTOCOL_41;
        for code in [1053, 1927, 4031] {
            let err = query_error(server_error(&err_packet(code, "HY000", "bye"), caps));
            assert!(matches!(err, QueryError::ConnectionLost(_)), "{code}");
        }
        let err = query_error(server_error(&err_packet(1146, "42S02", "no table"), caps));
        assert!(matches!(err, QueryError::Server(_)));
    }
}
