//! PRELOGIN: 로그인 전에 버전과 암호화를 맞춘다.

use dadb_core::{TlsFailure, TlsMode, tr};

use crate::cursor::{Cursor, ReadError};

/// 옵션 번호.
const VERSION: u8 = 0;
const ENCRYPTION: u8 = 1;
const INSTANCE: u8 = 2;
const THREAD_ID: u8 = 3;
const MARS: u8 = 4;
const END: u8 = 0xFF;

/// 암호화 값.
const ENCRYPT_OFF: u8 = 0;
const ENCRYPT_ON: u8 = 1;
const ENCRYPT_NOT_SUPPORTED: u8 = 2;
const ENCRYPT_REQUIRED: u8 = 3;

/// 서버와 맞춘 암호화 범위.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Encryption {
    /// 연결 전체를 암호화한다.
    Full,
    /// 로그인 패킷만 암호화하고 그 뒤는 평문이다.
    LoginOnly,
    /// 암호화하지 않는다(서버가 TLS를 모른다).
    Nothing,
}

/// 보낼 PRELOGIN 내용. `Disable`은 로그인 패킷만 암호화하자고 한다. TDS의 비밀번호는 되돌릴 수 있는 뒤섞기일 뿐이라 평문이나
/// 다름없어서다. Microsoft 클라이언트도 그렇게 한다.
pub(crate) fn request(mode: &TlsMode) -> Vec<u8> {
    let encryption = match mode {
        TlsMode::Disable => ENCRYPT_OFF,
        TlsMode::Prefer
        | TlsMode::Require
        | TlsMode::VerifyCa { .. }
        | TlsMode::VerifyFull { .. } => ENCRYPT_ON,
    };
    // 버전은 클라이언트 라이브러리의 것이다. 서버는 기록만 한다.
    let options: [(u8, &[u8]); 5] = [
        (VERSION, &[0, 1, 0, 0, 0, 0]),
        (ENCRYPTION, &[encryption]),
        (INSTANCE, &[0]),
        (THREAD_ID, &[0, 0, 0, 0]),
        (MARS, &[0]),
    ];
    let mut head = Vec::new();
    let mut body = Vec::new();
    let table = options.len() * 5 + 1;
    for (option, data) in options {
        let offset = u16::try_from(table + body.len()).expect("PRELOGIN은 수십 바이트다");
        let len = u16::try_from(data.len()).expect("PRELOGIN은 수십 바이트다");
        head.push(option);
        head.extend_from_slice(&offset.to_be_bytes());
        head.extend_from_slice(&len.to_be_bytes());
        body.extend_from_slice(data);
    }
    head.push(END);
    head.extend_from_slice(&body);
    head
}

/// 서버의 PRELOGIN 응답에서 암호화 값을 찾는다.
pub(crate) fn server_encryption(response: &[u8]) -> Result<u8, ReadError> {
    let mut cursor = Cursor::new(response);
    loop {
        let option = cursor.u8()?;
        if option == END {
            return Err(ReadError::Invalid(tr!(
                "PRELOGIN 응답에 암호화 값이 없습니다",
                "The PRELOGIN response has no encryption value"
            )));
        }
        let offset = usize::from(cursor.array().map(u16::from_be_bytes)?);
        let len = usize::from(cursor.array().map(u16::from_be_bytes)?);
        if option == ENCRYPTION {
            return match response.get(offset) {
                Some(&value) if len == 1 => Ok(value),
                _ => Err(ReadError::Invalid(tr!(
                    "PRELOGIN 응답의 암호화 값이 맞지 않습니다",
                    "The encryption value in the PRELOGIN response is not valid"
                ))),
            };
        }
    }
}

/// 서버의 답으로 암호화 범위를 정한다.
///
/// 서버가 암호화를 강제하면(`REQUIRED`) `Disable`이어도 전부 암호화한다. `LoginOnly`로 보내면 서버가 연결을 끊는다.
pub(crate) fn negotiate(mode: &TlsMode, server: u8) -> Result<Encryption, TlsFailure> {
    match (mode, server) {
        (_, ENCRYPT_REQUIRED | ENCRYPT_ON) => Ok(Encryption::Full),
        (TlsMode::Disable, ENCRYPT_OFF) => Ok(Encryption::LoginOnly),
        (TlsMode::Disable | TlsMode::Prefer, ENCRYPT_NOT_SUPPORTED) => Ok(Encryption::Nothing),
        // 전부 암호화하자고 했는데 로그인만 하자고 답하는 서버는 규격에 없다. 낮춰 받아들이지 않는다.
        _ => Err(TlsFailure::ServerRefused),
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{TlsFailure, TlsMode};

    use super::{Encryption, negotiate, request, server_encryption};

    const VERIFY: TlsMode = TlsMode::VerifyFull { ca_file: None };

    /// 요청의 자리 표를 서버가 읽는 방법으로 읽는다.
    #[test]
    fn request_asks_for_encryption_by_mode() {
        for (mode, expected) in [
            (TlsMode::Disable, 0),
            (TlsMode::Prefer, 1),
            (TlsMode::Require, 1),
            (VERIFY, 1),
        ] {
            assert_eq!(server_encryption(&request(&mode)), Ok(expected), "{mode:?}");
        }
    }

    /// 안전 쪽: 암호화가 필요한 모드는 서버가 낮추자고 하면 실패하고, 서버가 강제하면 `Disable`도 암호화한다.
    #[test]
    fn negotiation_never_weakens_required_modes() {
        let (off, on, unsupported, required) = (0, 1, 2, 3);
        for (mode, server, expected) in [
            (TlsMode::Disable, off, Some(Encryption::LoginOnly)),
            (TlsMode::Disable, unsupported, Some(Encryption::Nothing)),
            (TlsMode::Disable, required, Some(Encryption::Full)),
            (TlsMode::Prefer, on, Some(Encryption::Full)),
            (TlsMode::Prefer, unsupported, Some(Encryption::Nothing)),
            (TlsMode::Require, on, Some(Encryption::Full)),
            (TlsMode::Require, required, Some(Encryption::Full)),
            (TlsMode::Require, off, None),
            (TlsMode::Require, unsupported, None),
            (VERIFY, unsupported, None),
            (VERIFY, off, None),
        ] {
            match (negotiate(&mode, server), expected) {
                (Ok(got), Some(expected)) => assert_eq!(got, expected, "{mode:?} {server}"),
                (Err(TlsFailure::ServerRefused), None) => {}
                (got, _) => panic!("{mode:?} {server}: {got:?}"),
            }
        }
    }

    #[test]
    fn broken_responses_are_errors() {
        for response in [
            &[][..],
            &[0xFF],
            &[1, 0, 6, 0, 1],
            &[1, 0, 99, 0, 1, 0xFF, 1],
            &[1, 0, 6, 0, 2, 0xFF, 1, 1],
        ] {
            assert!(server_encryption(response).is_err(), "{response:?}");
        }
    }
}
