//! DB에 연결할 때 필요한 정보.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use crate::error::{AuthFailure, ConnectError};
use crate::tunnel::Tunnel;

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

/// 버릴 때 내용을 0으로 덮는다(#72). 덤프나 버린 메모리를 다시 쓴 곳에 비밀번호가 남는 시간을 줄인다. 만들 때
/// 넘긴 `String`의 원래 버퍼(크기를 줄이며 옮긴 경우)나 입력란의 글처럼 이 값 밖의 사본은 덮지 못한다.
impl Drop for Password {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut *self.0);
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

/// 서버에 내미는 클라이언트 인증서(#182). `Debug`에 키 암호는 나오지 않는다(`Password`가 가린다).
#[derive(Debug, Clone)]
pub struct ClientCert {
    /// 인증서 파일. 중간 인증서를 이어 붙인 묶음이면 모두 보낸다.
    pub cert_file: PathBuf,
    /// 개인 키 파일.
    pub key_file: PathBuf,
    /// 키의 암호. 암호가 없는 키면 쓰지 않는다.
    pub passphrase: Password,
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

/// 드라이버에 넘기는 연결 설정: 연결 대상과 접근 방식.
#[derive(Debug, Clone)]
pub struct ConnectionConfig {
    /// 연결 대상(네트워크 서버나 파일).
    pub target: Target,
    /// 쓰기를 허용하는지.
    pub access: AccessMode,
    /// 이 연결을 무엇에 쓰는지. 드라이버는 서버에 알리는 앱 이름을 이것으로 고른다(지원하는 DB만).
    pub purpose: ConnectionPurpose,
    /// 커밋 방식(#63). 에디터 연결에만 쓴다. 트리 연결은 드라이버가 늘 자동 커밋으로 연다.
    pub commit: crate::CommitMode,
}

/// 연결의 용도. 앱은 연결마다 에디터 연결과 스키마 트리 전용 연결을 맺는다. 서버의 연결 목록에서 둘을 가리려고
/// 앱 이름을 다르게 알린다([`ConnectionPurpose::application_name`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectionPurpose {
    /// SQL을 실행하는 연결.
    #[default]
    Editor,
    /// 스키마 트리를 읽는 연결.
    Catalog,
}

impl ConnectionPurpose {
    /// 서버에 알리는 앱 이름. PostgreSQL `application_name`, MySQL 연결 속성 `program_name`에 쓴다.
    #[must_use]
    pub fn application_name(self) -> &'static str {
        match self {
            Self::Editor => "DA-DB",
            Self::Catalog => "DA-DB tree",
        }
    }
}

/// 연결 대상의 두 모양. 드라이버는 자기 모양([`TargetForm`](crate::TargetForm))이 아닌 대상을 받으면
/// [`ConnectError::UnsupportedTarget`](crate::ConnectError::UnsupportedTarget)으로 실패한다.
#[derive(Debug, Clone)]
pub enum Target {
    /// 네트워크로 연결하는 서버(PostgreSQL, MySQL 등).
    Network(NetworkTarget),
    /// 파일로 여는 DB(SQLite 등).
    File(FileTarget),
}

impl Target {
    /// 대상의 모양.
    #[must_use]
    pub fn kind(&self) -> TargetKind {
        match self {
            Self::Network(_) => TargetKind::Network,
            Self::File(_) => TargetKind::File,
        }
    }
}

/// 연결 대상의 모양. 프로필과 드라이버의 모양이 맞는지 볼 때 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    /// 네트워크 서버.
    Network,
    /// 파일.
    File,
}

/// 네트워크 서버의 주소와 계정.
#[derive(Debug, Clone)]
pub struct NetworkTarget {
    /// 호스트 이름이나 IP 주소.
    pub host: String,
    /// 포트.
    pub port: u16,
    /// 로그인하는 방법.
    pub login: LoginMethod,
    /// 사용자 이름. 비밀번호로 로그인할 때만 쓴다.
    pub user: String,
    /// 비밀번호. 비밀번호로 로그인할 때만 쓴다.
    pub password: Password,
    /// 연결할 DB 이름. 빈 값이면 기본 DB 없이 연결한다(MySQL 등, 받는 DB만).
    pub database: String,
    /// 연결 암호화와 인증서 검증 방식.
    pub tls: TlsMode,
    /// 서버가 요구하면 내밀 인증서(#182). TLS를 쓰지 않으면 쓰지 않는다. 받는 드라이버만 쓴다
    /// ([`NetworkDefaults::client_cert`](crate::NetworkDefaults::client_cert)).
    pub client_cert: Option<Box<ClientCert>>,
    /// 서버까지 가는 길. 본 연결과 취소 연결이 모두 이 길로 간다.
    pub route: Route,
}

/// `서버\인스턴스`로 적은 이름을 나눈다(#181). 인스턴스가 없거나 비었으면 `None`이다. [`HostForm::AddressOrInstance`]인
/// 드라이버의 호스트에만 쓴다.
///
/// [`HostForm::AddressOrInstance`]: crate::HostForm::AddressOrInstance
#[must_use]
pub fn split_instance(host: &str) -> (&str, Option<&str>) {
    match host.split_once('\\') {
        Some((server, instance)) => (
            server.trim(),
            Some(instance.trim()).filter(|instance| !instance.is_empty()),
        ),
        None => (host, None),
    }
}

/// 서버에 로그인하는 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LoginMethod {
    /// DB의 사용자 이름과 비밀번호.
    #[default]
    Password,
    /// 앱을 켠 Windows 사용자의 계정(#181). 사용자 이름과 비밀번호를 쓰지 않는다.
    WindowsAccount,
}

impl LoginMethod {
    /// 비밀번호만 받는 드라이버의 목록.
    pub const PASSWORD_ONLY: &'static [Self] = &[Self::Password];

    /// 비밀번호로만 로그인하는 드라이버가 연결하기 전에 본다. 화면은 드라이버가 받는 방법만 고르게 하지만, 손으로 고친 연결
    /// 파일은 다를 수 있다.
    ///
    /// # Errors
    ///
    /// 비밀번호 로그인이 아니면 [`AuthFailure::UnsupportedMethod`].
    pub fn require_password(self) -> Result<(), ConnectError> {
        match self {
            Self::Password => Ok(()),
            Self::WindowsAccount => Err(ConnectError::Auth(AuthFailure::UnsupportedMethod {
                supported: &["password"],
            })),
        }
    }
}

/// DB 서버까지 가는 길.
#[derive(Debug, Clone)]
pub enum Route {
    /// 바로 연결한다.
    Direct,
    /// SSH 터널이나 프록시를 거친다. [`NetworkTarget`]의 호스트와 포트는 그 서버에서 본 주소다.
    Tunnel(Arc<dyn Tunnel>),
    /// SSH 터널이나 프록시를 거쳐야 하는데 아직 열지 않았다. 드라이버는 연결하지 않는다. 터널을 여는 일을 빠뜨렸을 때 바로
    /// 연결하지 않게 한다.
    Unopened,
}

/// 파일 DB의 경로. 비밀번호는 받지 않는다.
#[derive(Debug, Clone)]
pub struct FileTarget {
    /// DB 파일 경로.
    pub path: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::{
        AccessMode, ConnectionConfig, FileTarget, LoginMethod, NetworkTarget, Password, Route,
        Target, TargetKind, TlsMode, split_instance,
    };

    #[test]
    fn instance_is_split_from_the_server() {
        for (host, expected) in [
            ("db", ("db", None)),
            (r"db\SALES", ("db", Some("SALES"))),
            (r" db \ SALES ", ("db", Some("SALES"))),
            (r"db\", ("db", None)),
        ] {
            assert_eq!(split_instance(host), expected, "{host}");
        }
    }

    fn config() -> ConnectionConfig {
        ConnectionConfig {
            target: Target::Network(NetworkTarget {
                host: "localhost".into(),
                port: 5432,
                user: "postgres".into(),
                login: LoginMethod::Password,
                password: Password::new("s3cr3t-pw"),
                database: "postgres".into(),
                tls: TlsMode::Prefer,
                route: Route::Direct,
                client_cert: None,
            }),
            access: AccessMode::ReadWrite,
            purpose: crate::ConnectionPurpose::Editor,
            commit: crate::CommitMode::Auto,
        }
    }

    #[test]
    fn password_is_hidden_in_debug() {
        let shown = format!("{:?}", config());

        assert!(!shown.contains("s3cr3t-pw"), "{shown}");
        assert!(shown.contains("localhost"), "{shown}");
    }

    #[test]
    fn target_kinds() {
        assert_eq!(config().target.kind(), TargetKind::Network);
        let file = Target::File(FileTarget {
            path: "app.db".into(),
        });
        assert_eq!(file.kind(), TargetKind::File);
    }

    #[test]
    fn password_exposes_its_text() {
        assert_eq!(Password::new("s3cr3t-pw").expose(), "s3cr3t-pw");
    }
}
