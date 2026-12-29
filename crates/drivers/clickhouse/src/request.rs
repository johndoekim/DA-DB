//! HTTP 요청을 만든다. 비밀번호는 머리에만 넣고 주소에는 넣지 않는다(서버와 프록시가 주소를 기록에 남긴다).

use std::fmt;
use std::fmt::Write as _;

use dadb_core::{Password, tr};

/// 서버에 누구인지 알리는 머리. `Debug`에 내용이 나오지 않는다.
#[derive(Clone)]
pub(crate) struct Login(String);

impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Login(…)")
    }
}

/// 사용자나 비밀번호를 머리에 넣을 수 없다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{}", tr!(
    "사용자 이름에 \":\"가 있으면 줄바꿈 같은 제어 문자가 든 사용자나 비밀번호로 로그인할 수 없습니다",
    "If the user name contains \":\", the user and password cannot contain control characters \
     such as line breaks"
))]
pub(crate) struct UnsendableLogin;

impl Login {
    /// 사용자와 비밀번호로 로그인한다.
    ///
    /// 어떤 글자든 넣을 수 있는 Basic 인증을 쓴다. 이 방식은 첫 `:`에서 사용자와 비밀번호를 가르므로, 사용자에 `:`가 있으면
    /// `ClickHouse`의 머리에 그대로 넣는다.
    pub(crate) fn password(user: &str, password: &Password) -> Result<Self, UnsendableLogin> {
        let password = password.expose();
        if !user.contains(':') {
            let pair = base64(format!("{user}:{password}").as_bytes());
            return Ok(Self(format!("Authorization: Basic {pair}\r\n")));
        }
        if user.chars().chain(password.chars()).any(char::is_control) {
            return Err(UnsendableLogin);
        }
        Ok(Self(format!(
            "X-ClickHouse-User: {user}\r\nX-ClickHouse-Key: {password}\r\n"
        )))
    }

    /// 내민 클라이언트 인증서로 로그인한다. 서버는 인증서의 이름을 `user`의 것과 견준다.
    pub(crate) fn certificate(user: &str) -> Result<Self, UnsendableLogin> {
        if user.chars().any(char::is_control) {
            return Err(UnsendableLogin);
        }
        Ok(Self(format!(
            "X-ClickHouse-User: {user}\r\nX-ClickHouse-SSL-Certificate-Auth: on\r\n"
        )))
    }
}

/// 요청 하나. `params`는 주소의 `?` 뒤에 붙는다.
pub(crate) fn request(
    host: &str,
    agent: &str,
    login: &Login,
    params: &[(&str, &str)],
    sql: &str,
) -> Vec<u8> {
    let mut head = String::from("POST /?");
    for (index, (name, value)) in params.iter().enumerate() {
        if index > 0 {
            head.push('&');
        }
        escape(name, &mut head);
        head.push('=');
        escape(value, &mut head);
    }
    let _ = write!(
        head,
        " HTTP/1.1\r\nHost: {}\r\nUser-Agent: {agent}\r\nContent-Length: {}\r\n{}\r\n",
        host_field(host),
        sql.len(),
        login.0
    );
    let mut request = head.into_bytes();
    request.extend_from_slice(sql.as_bytes());
    request
}

/// `Host` 머리의 값. IPv6 주소는 괄호로 감싼다. 머리에 넣을 수 없는 이름이면 비운다(서버는 이 값을 보지 않는다).
fn host_field(host: &str) -> String {
    if !host.bytes().all(|byte| byte.is_ascii_graphic()) {
        return String::new();
    }
    if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    }
}

/// 주소에 그대로 쓸 수 없는 바이트를 `%XX`로 쓴다.
fn escape(text: &str, out: &mut String) {
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
}

fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let bits = part
            .iter()
            .chain(std::iter::repeat(&0))
            .take(3)
            .fold(0_usize, |bits, byte| bits << 8 | usize::from(*byte));
        for place in 0..4 {
            // 자료가 끝난 뒤의 자리는 `=`로 채운다.
            if place <= part.len() {
                out.push(char::from(LETTERS[bits >> (18 - 6 * place) & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use dadb_core::Password;

    use super::{Login, UnsendableLogin, base64, request};

    fn login(user: &str, password: &str) -> Result<String, UnsendableLogin> {
        Login::password(user, &Password::new(password)).map(|login| login.0)
    }

    #[test]
    fn base64_matches_the_standard() {
        for (data, text) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
            ("Aladdin:open sesame", "QWxhZGRpbjpvcGVuIHNlc2FtZQ=="),
            ("a:??>>", "YTo/Pz4+"),
        ] {
            assert_eq!(base64(data.as_bytes()), text);
        }
    }

    /// 비밀번호의 줄바꿈으로 머리를 끼워 넣을 수 없다.
    #[test]
    fn passwords_cannot_add_headers() {
        let basic = login("dev", "a\r\nX-Evil: 1").unwrap();
        assert_eq!(basic.matches("\r\n").count(), 1, "{basic:?}");
        assert!(basic.starts_with("Authorization: Basic ") && !basic.contains("Evil"));

        assert_eq!(
            login("a:b", "비밀").unwrap(),
            "X-ClickHouse-User: a:b\r\nX-ClickHouse-Key: 비밀\r\n"
        );
        assert_eq!(login("a:b", "x\ny"), Err(UnsendableLogin));
        assert_eq!(login("a:b\r\n", "x"), Err(UnsendableLogin));
        assert!(Login::certificate("dev\r\nX: 1").is_err());
    }

    #[test]
    fn debug_hides_the_login() {
        let login = Login::password("dev", &Password::new("s3cr3t-pw")).unwrap();
        assert_eq!(format!("{login:?}"), "Login(…)");
    }

    #[test]
    fn request_escapes_parameters_and_counts_bytes() {
        let login = Login::password("dev", &Password::new("pw")).unwrap();
        let bytes = request(
            "db.example.com",
            "DA-DB",
            &login,
            &[("database", "매출 a&b=c"), ("readonly", "1")],
            "SELECT '가'",
        );
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            "POST /?database=%EB%A7%A4%EC%B6%9C%20a%26b%3Dc&readonly=1 HTTP/1.1\r\n\
             Host: db.example.com\r\nUser-Agent: DA-DB\r\nContent-Length: 12\r\n\
             Authorization: Basic ZGV2OnB3\r\n\r\nSELECT '가'"
        );
    }

    #[test]
    fn host_header_is_always_one_line() {
        let login = Login::password("dev", &Password::new("pw")).unwrap();
        let host = |host: &str| {
            let text = String::from_utf8(request(host, "DA-DB", &login, &[], "")).unwrap();
            text.lines().nth(1).unwrap().to_owned()
        };
        assert_eq!(host("::1"), "Host: [::1]");
        assert_eq!(host("a\r\nX: 1"), "Host: ");
    }
}
