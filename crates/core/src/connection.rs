//! DB에 연결할 때 필요한 정보.

use std::fmt;
use std::path::PathBuf;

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

/// 서버와의 연결을 암호화하고 서버 인증서를 검증하는 방식. 이름과 뜻은 libpq의 `sslmode`와 같다.
///
/// 네트워크가 없는 드라이버(SQLite 등)는 이 값을 쓰지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TlsMode {
    /// 암호화하지 않는다.
    Disable,
    /// 서버가 받으면 암호화한다. 인증서는 검증하지 않는다. 서버가 TLS를 받지 않으면 평문으로 연결한다.
    Prefer,
    /// 반드시 암호화한다. 인증서는 검증하지 않아 엿듣기만 막고 가로채기는 막지 못한다.
    Require,
    /// 반드시 암호화하고, 서버 인증서가 `ca_file`의 CA에서 나왔는지와 유효 기간을 검증한다. 호스트
    /// 이름은 보지 않는다. IP로 붙는데 인증서에 IP가 없거나 터널로 붙을 때 쓴다.
    VerifyCa {
        /// 믿을 CA 인증서 파일(PEM).
        ca_file: PathBuf,
    },
    /// 반드시 암호화하고, 서버 인증서의 CA, 유효 기간, 호스트 이름을 모두 검증한다.
    VerifyFull {
        /// 믿을 CA 인증서 파일(PEM). 있으면 이 파일의 CA만 믿고, 없으면 OS 인증서 저장소로 검증한다.
        ca_file: Option<PathBuf>,
    },
}

/// 연결에서 쓰기를 허용하는지.
///
/// `ReadOnly`는 실수를 막는 장치다. 드라이버는 DB가 쓰기를 거절하게 건다. 의도적인 우회까지 막지는
/// 않으므로 권한 경계가 필요하면 DB 계정 권한을 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessMode {
    /// 읽고 쓴다.
    ReadWrite,
    /// 읽기만 한다. DB가 쓰기를 거절한다.
    ReadOnly,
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
    /// 연결 암호화와 인증서 검증 방식.
    pub tls: TlsMode,
    /// 쓰기를 허용하는지.
    pub access: AccessMode,
}

#[cfg(test)]
mod tests {
    use super::{AccessMode, ConnectionConfig, Password, TlsMode};

    fn config() -> ConnectionConfig {
        ConnectionConfig {
            host: "localhost".into(),
            port: 5432,
            user: "postgres".into(),
            password: Password::new("s3cr3t-pw"),
            database: "postgres".into(),
            tls: TlsMode::Prefer,
            access: AccessMode::ReadWrite,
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
