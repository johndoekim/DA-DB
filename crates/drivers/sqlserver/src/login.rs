//! LOGIN7 메시지: 사용자, 비밀번호, DB, 앱 이름을 서버에 알린다.

use dadb_core::{AuthFailure, ConnectError, NetworkTarget, tr};
use zeroize::Zeroizing;

use crate::cursor::push_utf16;
use crate::packet::PACKET_SIZE;

/// 고정부 길이. 그 뒤에 글자들이 온다.
const FIXED: usize = 94;
/// TDS 7.4(SQL Server 2012부터).
const TDS_VERSION: u32 = 0x7400_0004;
/// 사용자 이름, 비밀번호, DB 이름의 최대 글자 수(UTF-16).
const MAX_CHARS: usize = 128;

/// 쓰는 DB가 바뀌면 알림을 받는다(`fUseDB`). DB를 바꾸지 못하면 로그인을 실패로 본다(`fDatabase`). 언어 변경 알림을 받는다
/// (`fSetLang`).
const OPTION_FLAGS_1: u8 = 0x20 | 0x40 | 0x80;
/// ODBC 클라이언트처럼 ANSI 설정(`QUOTED_IDENTIFIER`, `ANSI_NULLS` 등)을 켠다. 인덱싱된 뷰와 계산 열의 인덱스는 이 설정이
/// 아니면 쓰기를 거절한다. 언어 설정 실패도 로그인 실패로 본다.
const OPTION_FLAGS_2: u8 = 0x01 | 0x02;

/// Windows 계정으로 로그인한다(`fIntSecurity`).
const INTEGRATED: u8 = 0x80;
/// 토큰의 길이가 두 바이트에 들어가지 않는다는 표시. 길이는 따로 있는 네 바이트에 적는다.
const LONG_TOKEN: u16 = u16::MAX;

/// 로그인 메시지의 내용. 비밀번호나 토큰이 들어 있어 버릴 때 0으로 덮는다. `token`은 Windows 계정으로 로그인할 때의 첫 토큰이고,
/// 있으면 사용자 이름과 비밀번호를 보내지 않는다.
///
/// # Errors
///
/// 이름이나 비밀번호가 프로토콜의 한도(128자)보다 길면 [`ConnectError::Auth`]. 에러에 값을 넣지 않는다.
pub(crate) fn login(
    target: &NetworkTarget,
    app_name: &str,
    token: Option<&[u8]>,
) -> Result<Zeroizing<Vec<u8>>, ConnectError> {
    let (user, password) = match token {
        Some(_) => ("", ""),
        None => (target.user.as_str(), target.password.expose()),
    };
    let token = token.unwrap_or_default();
    // 다시 잡으면 앞 버퍼에 비밀번호가 남으므로 처음부터 넉넉히 잡는다.
    let texts = [user, password, app_name, &target.host, &target.database];
    let room = FIXED + texts.iter().map(|text| text.len() * 2).sum::<usize>() + token.len();
    let mut out = Zeroizing::new(Vec::with_capacity(room));
    out.resize(FIXED, 0);
    put(&mut out, 4, &TDS_VERSION.to_le_bytes());
    put(&mut out, 8, &u32::from(PACKET_SIZE).to_le_bytes());
    out[24] = OPTION_FLAGS_1;
    out[25] = OPTION_FLAGS_2 | if token.is_empty() { 0 } else { INTEGRATED };

    // 호스트 이름(PC 이름), 라이브러리 이름, 언어, 첨부 파일, 새 비밀번호는 비워 둔다.
    let mut password_at = 0..0;
    let fields: [(usize, &str); 5] = [
        (40, user),
        (44, password),
        (48, app_name),
        (52, &target.host),
        (68, &target.database),
    ];
    for (at, text) in fields {
        let start = out.len();
        push_utf16(&mut out, text);
        let chars = (out.len() - start) / 2;
        if chars > MAX_CHARS {
            return Err(too_long());
        }
        if at == 44 {
            password_at = start..out.len();
        }
        put(&mut out, at, &offset(start));
        put(&mut out, at + 2, &offset(chars));
    }
    // 빈 글자도 자리는 내용의 끝을 가리켜야 한다.
    let end = offset(out.len());
    for at in [36, 56, 60, 64, 78, 82, 86] {
        put(&mut out, at, &end);
    }
    for byte in &mut out[password_at] {
        *byte = byte.rotate_left(4) ^ 0xA5;
    }
    let token_len = u32::try_from(token.len()).map_err(|_| token_too_long())?;
    let short_len = u16::try_from(token_len).unwrap_or(LONG_TOKEN);
    put(&mut out, 80, &short_len.to_le_bytes());
    if short_len == LONG_TOKEN {
        put(&mut out, 90, &token_len.to_le_bytes());
    }
    out.extend_from_slice(token);
    let len = u32::try_from(out.len()).map_err(|_| token_too_long())?;
    put(&mut out, 0, &len.to_le_bytes());
    Ok(out)
}

fn put(out: &mut [u8], at: usize, bytes: &[u8]) {
    out[at..at + bytes.len()].copy_from_slice(bytes);
}

fn offset(value: usize) -> [u8; 2] {
    u16::try_from(value)
        .expect("글자마다 128자를 넘지 않는다")
        .to_le_bytes()
}

fn token_too_long() -> ConnectError {
    ConnectError::Auth(AuthFailure::Other(
        tr!(
            "Windows가 만든 로그인 토큰이 너무 깁니다",
            "The login token made by Windows is too long"
        )
        .into(),
    ))
}

fn too_long() -> ConnectError {
    ConnectError::Auth(AuthFailure::Other(
        tr!(
            "SQL Server의 호스트, 사용자, 비밀번호, DB 이름은 128자까지 쓸 수 있습니다",
            "The SQL Server host, user, password and database name can each have up to 128 \
             characters"
        )
        .into(),
    ))
}

#[cfg(test)]
mod tests {
    use dadb_core::{ConnectError, LoginMethod, NetworkTarget, Password, Route, TlsMode};

    use super::login;
    use crate::cursor::utf16;

    fn target(password: &str) -> NetworkTarget {
        NetworkTarget {
            host: "db.example.test".into(),
            port: 1433,
            user: "앱 사용자".into(),
            login: LoginMethod::Password,
            password: Password::new(password),
            database: "shop".into(),
            tls: TlsMode::Prefer,
            route: Route::Direct,
            client_cert: None,
        }
    }

    /// `at`의 자리와 글자 수가 가리키는 바이트.
    fn field(message: &[u8], at: usize) -> &[u8] {
        let number = |at: usize| usize::from(u16::from_le_bytes([message[at], message[at + 1]]));
        &message[number(at)..number(at) + number(at + 2) * 2]
    }

    #[test]
    fn login_message_carries_names_and_options() {
        let message = login(&target("p@ss 워드"), "DA-DB tree", None).unwrap();

        let len = u32::from_le_bytes(message[..4].try_into().unwrap());
        assert_eq!(usize::try_from(len).unwrap(), message.len());
        assert_eq!(&*utf16(field(&message, 40)), "앱 사용자");
        assert_eq!(&*utf16(field(&message, 48)), "DA-DB tree");
        assert_eq!(&*utf16(field(&message, 52)), "db.example.test");
        assert_eq!(&*utf16(field(&message, 68)), "shop");
        // PC 이름은 알리지 않는다.
        assert_eq!(field(&message, 36), b"");
        // DB가 없으면 로그인이 실패하고, ANSI 설정이 켜진다.
        assert_eq!(message[24] & 0x40, 0x40);
        assert_eq!(message[25] & 0x02, 0x02);
    }

    /// [MS-TDS]의 규칙: 니블을 바꾼 뒤 `0xA5`와 XOR한다. `a`(61 00)는 `B3 A5`다.
    #[test]
    fn password_is_scrambled() {
        let message = login(&target("a"), "DA-DB", None).unwrap();

        assert_eq!(field(&message, 44), [0xB3, 0xA5]);
    }

    /// Windows 계정으로 로그인하면 사용자와 비밀번호를 보내지 않는다. 긴 토큰은 길이를 네 바이트에 적는다.
    #[test]
    fn windows_login_carries_the_token_only() {
        for (len, short) in [
            (3_usize, 3_u16),
            (0xFFFE, 0xFFFE),
            (0xFFFF, 0xFFFF),
            (70_000, 0xFFFF),
        ] {
            let token: Vec<u8> = (0..len).map(|at| u8::try_from(at % 251).unwrap()).collect();
            let message = login(&target("p@ss"), "DA-DB", Some(&token)).unwrap();

            assert_eq!(message[25] & 0x80, 0x80);
            assert_eq!(field(&message, 40), b"");
            assert_eq!(field(&message, 44), b"");
            assert_eq!(&*utf16(field(&message, 68)), "shop");
            let start = usize::from(u16::from_le_bytes([message[78], message[79]]));
            assert_eq!(&message[start..], &token[..], "{len}");
            assert_eq!(u16::from_le_bytes([message[80], message[81]]), short);
            let long = u32::from_le_bytes(message[90..94].try_into().unwrap());
            let expected = if short == 0xFFFF { len } else { 0 };
            assert_eq!(usize::try_from(long).unwrap(), expected);
            let whole = u32::from_le_bytes(message[..4].try_into().unwrap());
            assert_eq!(usize::try_from(whole).unwrap(), message.len());
        }
        let message = login(&target("p@ss"), "DA-DB", None).unwrap();
        assert_eq!(message[25] & 0x80, 0);
    }

    #[test]
    fn names_over_limit_are_refused_without_the_value() {
        let secret = "긴비번".repeat(50);

        let err = login(&target(&secret), "DA-DB", None).unwrap_err();

        assert!(matches!(err, ConnectError::Auth(_)));
        assert!(!format!("{err:?}").contains("긴비번"));
        assert!(login(&target(&"가".repeat(128)), "DA-DB", None).is_ok());
    }
}
