//! DB에 연결할 때 필요한 정보.

use std::fmt;

/// 비밀번호. `Debug`로 찍어도 내용이 나오지 않는다.
///
/// 연결 설정을 로그나 에러에 찍더라도 비밀번호가 남지 않게 하기 위해 따로 감싼다.
#[derive(Clone)]
pub struct Password(Box<str>);

impl Password {
    /// 비밀번호 문자열로 만든다.
    pub fn new(password: impl Into<Box<str>>) -> Self {
        Self(password.into())
    }

    /// 드라이버가 서버에 보낼 때만 꺼내 쓴다.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(****)")
    }
}

/// 서버 주소와 계정. 지금은 네트워크로 연결하는 DB만 다룬다.
#[derive(Debug, Clone)]
pub struct ConnectionConfig {
    /// 호스트 이름이나 IP 주소.
    pub host: String,
    /// 포트.
    pub port: u16,
    /// 사용자 이름.
    pub user: String,
    /// 비밀번호.
    pub password: Password,
    /// 연결할 DB 이름.
    pub database: String,
}

#[cfg(test)]
mod tests {
    use super::{ConnectionConfig, Password};

    fn config() -> ConnectionConfig {
        ConnectionConfig {
            host: "localhost".into(),
            port: 5432,
            user: "postgres".into(),
            password: Password::new("s3cr3t-pw"),
            database: "postgres".into(),
        }
    }

    #[test]
    fn password_is_hidden_in_debug() {
        let shown = format!("{:?}", config());

        assert!(!shown.contains("s3cr3t-pw"), "{shown}");
        assert!(shown.contains("localhost"), "{shown}");
    }

    #[test]
    fn password_exposes_its_text() {
        assert_eq!(Password::new("s3cr3t-pw").expose(), "s3cr3t-pw");
    }
}
