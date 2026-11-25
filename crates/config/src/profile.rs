//! 저장된 연결 하나(프로필)와 편집 입력값 검증.

use std::fmt;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use dadb_core::{AccessMode, ConnectionConfig, Password, TlsMode};
use serde::{Deserialize, Serialize};

/// 저장된 연결의 id. 이름을 바꿔도 바뀌지 않아서 키체인 항목 이름에 쓴다.
///
/// 파일에는 10진 문자열로 쓴다. TOML 정수는 `i64`라 `u64`를 그대로 담을 수 없다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConnectionId(pub u64);

impl ConnectionId {
    /// `now`의 epoch 나노초로 만든다. `existing`에 이미 있으면 겹치지 않을 때까지 1씩 올린다.
    ///
    /// 지운 연결의 id를 다시 쓰지 않으려고 시각을 쓴다. 남아 있던 키체인 항목이 새 연결에 붙지 않는다.
    #[must_use]
    pub fn new_unique(existing: impl IntoIterator<Item = ConnectionId>, now: SystemTime) -> Self {
        let taken: Vec<ConnectionId> = existing.into_iter().collect();
        let nanos = now.duration_since(UNIX_EPOCH).map_or(0, |since| {
            u64::try_from(since.as_nanos()).unwrap_or(u64::MAX)
        });
        let mut id = ConnectionId(nanos.max(1));
        while taken.contains(&id) {
            id = ConnectionId(id.0.wrapping_add(1).max(1));
        }
        id
    }
}

impl fmt::Display for ConnectionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Serialize for ConnectionId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ConnectionId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse::<u64>()
            .map(ConnectionId)
            .map_err(|_| serde::de::Error::custom(format!("id는 10진 숫자 문자열이다: {text:?}")))
    }
}

/// 비밀번호를 두는 곳.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PasswordStorage {
    /// OS 키체인에 둔다.
    Keychain,
    /// 저장하지 않고 연결할 때마다 묻는다.
    Ask,
}

/// TLS 모드의 종류. 화면의 선택 상자와 연결 파일의 `tls` 칸이 쓴다. CA 파일 경로는 담지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TlsKind {
    /// 끔.
    Disable,
    /// 가능하면.
    Prefer,
    /// 필수.
    Require,
    /// 인증서 검증(CA만).
    VerifyCa,
    /// 인증서 검증(전체).
    VerifyFull,
}

impl TlsKind {
    /// 화면에 보이는 순서.
    pub const ALL: [TlsKind; 5] = [
        TlsKind::Disable,
        TlsKind::Prefer,
        TlsKind::Require,
        TlsKind::VerifyCa,
        TlsKind::VerifyFull,
    ];

    /// 새 연결의 기본값. psql(libpq)의 기본값과 같다. TLS가 없는 로컬 DB에도, TLS를 받는 원격 DB에도
    /// 바로 붙는다.
    pub const NEW_CONNECTION: TlsKind = TlsKind::Prefer;

    /// 모드의 종류.
    #[must_use]
    pub fn of(mode: &TlsMode) -> TlsKind {
        match mode {
            TlsMode::Disable => TlsKind::Disable,
            TlsMode::Prefer => TlsKind::Prefer,
            TlsMode::Require => TlsKind::Require,
            TlsMode::VerifyCa { .. } => TlsKind::VerifyCa,
            TlsMode::VerifyFull { .. } => TlsKind::VerifyFull,
        }
    }

    /// CA 파일을 쓰는 종류인지(두 검증 모드).
    #[must_use]
    pub fn uses_ca_file(self) -> bool {
        matches!(self, TlsKind::VerifyCa | TlsKind::VerifyFull)
    }

    /// 화면에 보일 이름.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            TlsKind::Disable => "끔",
            TlsKind::Prefer => "가능하면",
            TlsKind::Require => "필수",
            TlsKind::VerifyCa => "인증서 검증(CA만)",
            TlsKind::VerifyFull => "인증서 검증(전체)",
        }
    }

    /// 화면에 보일 한 줄 설명. "가능하면"과 "필수"가 가로채기를 막지 못한다는 것을 알린다.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            TlsKind::Disable => "암호화하지 않는다",
            TlsKind::Prefer => "서버가 받으면 암호화한다. 인증서는 검증하지 않는다",
            TlsKind::Require => "암호화한다. 인증서를 검증하지 않아 가로채기는 막지 못한다",
            TlsKind::VerifyCa => "CA 파일로 인증서를 검증한다. 호스트 이름은 보지 않는다",
            TlsKind::VerifyFull => "인증서와 호스트 이름을 검증한다",
        }
    }
}

/// 연결 표시. 운영 DB 연결을 목록, 상태 줄, 작업 영역에 눈에 띄게 보인다.
///
/// 지금은 "없음"과 "운영"뿐이다. 개발·테스트 같은 표시는 갈래를 더해 넓힌다. 파일 값은 `none`,
/// `production`이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectionTag {
    /// 표시 없음.
    #[serde(rename = "none")]
    Untagged,
    /// 운영 DB.
    #[serde(rename = "production")]
    Production,
}

/// 저장된 연결 하나. 비밀번호는 담지 않는다([`PasswordStorage`]가 둔 곳만 안다).
///
/// 파일 형식은 `file` 모듈이 맡는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionProfile {
    /// 바뀌지 않는 id.
    pub id: ConnectionId,
    /// 목록에 보이는 이름.
    pub name: String,
    /// 드라이버 id(`Driver::id`).
    pub driver: String,
    /// 호스트 이름이나 IP 주소.
    pub host: String,
    /// 포트.
    pub port: u16,
    /// 사용자 이름.
    pub user: String,
    /// 연결할 DB 이름.
    pub database: String,
    /// 비밀번호를 두는 곳.
    pub password: PasswordStorage,
    /// 연결 암호화와 인증서 검증 방식.
    pub tls: TlsMode,
    /// 쓰기를 허용하는지.
    pub access: AccessMode,
    /// 연결 표시.
    pub tag: ConnectionTag,
}

impl ConnectionProfile {
    /// 연결 대상 `사용자@호스트:포트/DB`. 비밀번호는 넣지 않는다.
    #[must_use]
    pub fn target(&self) -> String {
        target_text(&self.user, &self.host, self.port, &self.database)
    }

    /// 이 프로필과 비밀번호로 드라이버에 넘길 연결 설정을 만든다.
    #[must_use]
    pub fn config(&self, password: Password) -> ConnectionConfig {
        ConnectionConfig {
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            password,
            database: self.database.clone(),
            tls: self.tls.clone(),
            access: self.access,
        }
    }
}

/// 편집 대화상자의 입력값 그대로.
#[derive(Debug, Clone)]
pub struct ProfileInput {
    /// 이름. 비우면 연결 대상을 이름으로 쓴다.
    pub name: String,
    /// 호스트.
    pub host: String,
    /// 포트(숫자 문자열).
    pub port: String,
    /// 사용자 이름.
    pub user: String,
    /// DB 이름.
    pub database: String,
    /// 비밀번호를 두는 곳.
    pub password: PasswordStorage,
    /// TLS 모드의 종류.
    pub tls: TlsKind,
    /// CA 파일 경로. 검증 모드가 아니면 쓰지 않는다.
    pub ca_file: String,
    /// 쓰기를 허용하는지.
    pub access: AccessMode,
    /// 연결 표시.
    pub tag: ConnectionTag,
}

/// 입력값이 연결 정보로 맞지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldError {
    /// 호스트가 비었다.
    EmptyHost,
    /// 호스트에 접속 주소(`…://`)나 계정(`…@`)이 들어 있다.
    BadHost,
    /// 포트가 1~65535 숫자가 아니다.
    BadPort,
    /// "인증서 검증(CA만)"인데 CA 파일이 없다.
    CaFileRequired,
}

impl FieldError {
    /// 화면에 보일 문구.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::EmptyHost => "호스트를 입력한다",
            Self::BadHost => "호스트에는 주소만 쓴다(사용자, 비밀번호, '://' 없이)",
            Self::BadPort => "포트는 1~65535 숫자다",
            Self::CaFileRequired => "CA만 검증하려면 CA 파일을 지정한다",
        }
    }
}

/// 입력값으로 프로필을 만든다. 이름, 호스트, 포트, 사용자, DB, CA 파일의 앞뒤 공백은 지운다.
///
/// CA 파일은 검증 모드에서만 쓰고 다른 모드에서는 버린다. 파일에 쓰지 않는 칸이 남으면 다음에 읽지
/// 못한다. "인증서 검증(전체)"에서 비우면 OS 인증서 저장소로 검증한다.
///
/// 호스트에 접속 주소(`postgres://사용자:비밀번호@호스트`)를 붙여 넣으면 비밀번호가 파일과 목록에 평문으로
/// 남으므로 `@`와 `://`를 받지 않는다. 호스트 이름과 IP 주소에는 둘 다 없다. 유닉스 소켓 경로(`/…`)는 받는다.
///
/// # Errors
///
/// 호스트가 비었거나 접속 주소·계정이 들어 있거나, 포트가 1~65535 숫자가 아니거나,
/// "인증서 검증(CA만)"인데 CA 파일이 없으면 [`FieldError`].
pub fn build_profile(
    id: ConnectionId,
    driver: &str,
    input: &ProfileInput,
) -> Result<ConnectionProfile, FieldError> {
    let host = input.host.trim();
    if host.is_empty() {
        return Err(FieldError::EmptyHost);
    }
    if host.contains('@') || host.contains("://") {
        return Err(FieldError::BadHost);
    }
    let port = input
        .port
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|port| *port != 0)
        .ok_or(FieldError::BadPort)?;
    let ca_file = input.ca_file.trim();
    let ca_path = (!ca_file.is_empty()).then(|| PathBuf::from(ca_file));
    let tls = match input.tls {
        TlsKind::Disable => TlsMode::Disable,
        TlsKind::Prefer => TlsMode::Prefer,
        TlsKind::Require => TlsMode::Require,
        TlsKind::VerifyCa => TlsMode::VerifyCa {
            ca_file: ca_path.ok_or(FieldError::CaFileRequired)?,
        },
        TlsKind::VerifyFull => TlsMode::VerifyFull { ca_file: ca_path },
    };
    let user = input.user.trim();
    let database = input.database.trim();
    let name = match input.name.trim() {
        "" => target_text(user, host, port, database),
        name => name.to_owned(),
    };
    Ok(ConnectionProfile {
        id,
        name,
        driver: driver.to_owned(),
        host: host.to_owned(),
        port,
        user: user.to_owned(),
        database: database.to_owned(),
        password: input.password,
        tls,
        access: input.access,
        tag: input.tag,
    })
}

/// 연결을 보여 주는 라벨 `사용자@호스트:포트/DB`. 비밀번호는 넣지 않는다.
#[must_use]
pub fn connection_label(config: &ConnectionConfig) -> String {
    target_text(&config.user, &config.host, config.port, &config.database)
}

fn target_text(user: &str, host: &str, port: u16, database: &str) -> String {
    format!("{user}@{host}:{port}/{database}")
}

/// 프로필을 저장할 때 키체인에 할 일.
pub enum SecretChange {
    /// 그대로 둔다.
    Keep,
    /// 이 비밀번호를 쓴다(빈 비밀번호도 비밀번호다).
    Set(Password),
    /// 항목을 지운다.
    Delete,
}

/// 저장할 때 키체인에 할 일을 정한다. `previous`가 `None`이면 새 연결이다.
///
/// 편집에서 원래 키체인 방식이었는데 비밀번호 입력란을 비워 두면 바꾸지 않는다. 그 밖에 키체인 방식이면
/// 친 값(빈 값 포함)을 쓴다. 키체인에서 "연결할 때 묻기"로 바꾸면 항목을 지운다.
#[must_use]
pub fn secret_change(
    previous: Option<PasswordStorage>,
    next: PasswordStorage,
    typed: &str,
) -> SecretChange {
    match (previous, next) {
        (Some(PasswordStorage::Keychain), PasswordStorage::Keychain) if typed.is_empty() => {
            SecretChange::Keep
        }
        (_, PasswordStorage::Keychain) => SecretChange::Set(Password::new(typed)),
        (Some(PasswordStorage::Keychain), PasswordStorage::Ask) => SecretChange::Delete,
        (None | Some(PasswordStorage::Ask), PasswordStorage::Ask) => SecretChange::Keep,
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use dadb_core::{AccessMode, ConnectionConfig, Password, TlsMode};

    use std::path::PathBuf;

    use super::{
        ConnectionId, ConnectionTag, FieldError, PasswordStorage, ProfileInput, SecretChange,
        TlsKind, build_profile, connection_label, secret_change,
    };

    fn input(host: &str, port: &str) -> ProfileInput {
        ProfileInput {
            name: "로컬 PG".into(),
            host: host.into(),
            port: port.into(),
            user: " postgres ".into(),
            database: " postgres ".into(),
            password: PasswordStorage::Keychain,
            tls: TlsKind::Disable,
            ca_file: String::new(),
            access: AccessMode::ReadWrite,
            tag: ConnectionTag::Untagged,
        }
    }

    #[test]
    fn build_profile_keeps_access_and_tag() {
        for access in [AccessMode::ReadWrite, AccessMode::ReadOnly] {
            for tag in [ConnectionTag::Untagged, ConnectionTag::Production] {
                let mut typed = input("localhost", "5432");
                typed.access = access;
                typed.tag = tag;

                let profile = build_profile(ConnectionId(1), "postgres", &typed).unwrap();

                assert_eq!((profile.access, profile.tag), (access, tag));
                assert_eq!(profile.config(Password::new("pw")).access, access);
            }
        }
    }

    #[test]
    fn build_profile_builds_tls_mode() {
        let build = |tls: TlsKind, ca_file: &str| {
            let mut input = input("localhost", "5432");
            input.tls = tls;
            input.ca_file = ca_file.into();
            build_profile(ConnectionId(1), "postgres", &input)
        };
        let typed = "  C:\\ca.pem  ";
        let path = PathBuf::from("C:\\ca.pem");

        for (kind, mode) in [
            (TlsKind::Disable, TlsMode::Disable),
            (TlsKind::Prefer, TlsMode::Prefer),
            (TlsKind::Require, TlsMode::Require),
        ] {
            assert_eq!(build(kind, "").unwrap().tls, mode, "{kind:?}");
            // 검증 모드가 아니면 친 CA 파일을 버린다. 파일에 tls_ca_file이 남지 않는다.
            assert_eq!(build(kind, typed).unwrap().tls, mode, "{kind:?}");
        }
        assert_eq!(
            build(TlsKind::VerifyFull, "").unwrap().tls,
            TlsMode::VerifyFull { ca_file: None }
        );
        assert_eq!(
            build(TlsKind::VerifyFull, typed).unwrap().tls,
            TlsMode::VerifyFull {
                ca_file: Some(path.clone())
            }
        );
        assert_eq!(
            build(TlsKind::VerifyCa, typed).unwrap().tls,
            TlsMode::VerifyCa { ca_file: path }
        );
        assert_eq!(
            build(TlsKind::VerifyCa, "  ").unwrap_err(),
            FieldError::CaFileRequired
        );
    }

    #[test]
    fn tls_kind_of_mode_round_trips() {
        let ca_file = PathBuf::from("ca.pem");
        let modes = [
            TlsMode::Disable,
            TlsMode::Prefer,
            TlsMode::Require,
            TlsMode::VerifyCa {
                ca_file: ca_file.clone(),
            },
            TlsMode::VerifyFull { ca_file: None },
        ];

        let kinds: Vec<TlsKind> = modes.iter().map(TlsKind::of).collect();

        assert_eq!(kinds, TlsKind::ALL);
        assert_eq!(
            TlsKind::of(&TlsMode::VerifyFull {
                ca_file: Some(ca_file)
            }),
            TlsKind::VerifyFull
        );
        assert_eq!(TlsKind::NEW_CONNECTION, TlsKind::Prefer);
        let uses: Vec<bool> = TlsKind::ALL
            .iter()
            .map(|kind| kind.uses_ca_file())
            .collect();
        assert_eq!(uses, [false, false, false, true, true]);
    }

    #[test]
    fn tls_kind_texts() {
        let labels: Vec<&str> = TlsKind::ALL.iter().map(|kind| kind.label()).collect();
        let descriptions: Vec<&str> = TlsKind::ALL.iter().map(|kind| kind.description()).collect();

        assert_eq!(
            labels,
            [
                "끔",
                "가능하면",
                "필수",
                "인증서 검증(CA만)",
                "인증서 검증(전체)"
            ]
        );
        assert_eq!(
            descriptions,
            [
                "암호화하지 않는다",
                "서버가 받으면 암호화한다. 인증서는 검증하지 않는다",
                "암호화한다. 인증서를 검증하지 않아 가로채기는 막지 못한다",
                "CA 파일로 인증서를 검증한다. 호스트 이름은 보지 않는다",
                "인증서와 호스트 이름을 검증한다",
            ]
        );
    }

    #[test]
    fn build_profile_requires_host_and_numeric_port() {
        let build = |host, port| build_profile(ConnectionId(1), "postgres", &input(host, port));

        assert_eq!(build(" ", "5432").unwrap_err(), FieldError::EmptyHost);
        for port in ["abc", "0", "70000"] {
            assert_eq!(
                build("localhost", port).unwrap_err(),
                FieldError::BadPort,
                "{port}"
            );
        }
        let profile = build(" localhost ", " 5432 ").unwrap();
        assert_eq!(
            (
                &*profile.host,
                profile.port,
                &*profile.user,
                &*profile.database
            ),
            ("localhost", 5432, "postgres", "postgres")
        );
        assert_eq!(profile.driver, "postgres");
        assert_eq!(profile.password, PasswordStorage::Keychain);
    }

    /// 접속 주소(`postgres://사용자:비밀번호@호스트`)를 호스트 칸에 붙여 넣으면 비밀번호가 파일과 목록에
    /// 평문으로 남는다. 호스트에는 주소만 받는다.
    #[test]
    fn host_with_credentials_or_scheme_is_refused() {
        let build = |host| build_profile(ConnectionId(1), "postgres", &input(host, "5432"));

        for host in [
            "postgres://u:s3cr3t@db.example.com",
            "u:s3cr3t@db.example.com",
            "postgresql://db.example.com",
        ] {
            assert_eq!(build(host).unwrap_err(), FieldError::BadHost, "{host}");
        }
        for host in ["db.example.com", "10.0.0.5", "::1", "/var/run/postgresql"] {
            assert!(build(host).is_ok(), "{host}");
        }
    }

    #[test]
    fn field_error_texts() {
        assert_eq!(FieldError::EmptyHost.text(), "호스트를 입력한다");
        assert_eq!(FieldError::BadPort.text(), "포트는 1~65535 숫자다");
        assert_eq!(
            FieldError::CaFileRequired.text(),
            "CA만 검증하려면 CA 파일을 지정한다"
        );
    }

    #[test]
    fn empty_name_becomes_target() {
        let mut blank = input("localhost", "5432");
        blank.name = "  ".into();

        let profile = build_profile(ConnectionId(1), "postgres", &blank).unwrap();

        assert_eq!(profile.name, "postgres@localhost:5432/postgres");
        assert_eq!(profile.target(), "postgres@localhost:5432/postgres");
    }

    #[test]
    fn config_keeps_password_as_typed() {
        let profile =
            build_profile(ConnectionId(1), "postgres", &input("localhost", "5432")).unwrap();

        let config = profile.config(Password::new(" pw "));

        assert_eq!(config.password.expose(), " pw ");
        assert_eq!(config.tls, profile.tls);
        assert_eq!(
            (&*config.host, config.port, &*config.user, &*config.database),
            ("localhost", 5432, "postgres", "postgres")
        );
    }

    #[test]
    fn connection_label_never_contains_password() {
        let config = ConnectionConfig {
            host: "localhost".into(),
            port: 5432,
            user: "postgres".into(),
            password: Password::new("s3cr3t"),
            database: "postgres".into(),
            tls: TlsMode::Disable,
            access: AccessMode::ReadWrite,
        };

        let label = connection_label(&config);

        assert_eq!(label, "postgres@localhost:5432/postgres");
        assert!(!label.contains("s3cr3t"));
    }

    #[test]
    fn new_unique_skips_existing_ids() {
        let now = UNIX_EPOCH + Duration::from_nanos(1_200);

        assert_eq!(ConnectionId::new_unique([], now), ConnectionId(1_200));
        assert_eq!(
            ConnectionId::new_unique([ConnectionId(1_200)], now),
            ConnectionId(1_201)
        );
        assert_eq!(
            ConnectionId::new_unique([ConnectionId(1_201), ConnectionId(1_200)], now),
            ConnectionId(1_202)
        );
        assert_ne!(
            ConnectionId::new_unique([], SystemTime::now()),
            ConnectionId(0)
        );
    }

    #[test]
    fn connection_id_displays_as_decimal() {
        assert_eq!(ConnectionId(1_764_000_000).to_string(), "1764000000");
    }

    fn shown(change: &SecretChange) -> String {
        match change {
            SecretChange::Keep => "keep".into(),
            SecretChange::Delete => "delete".into(),
            SecretChange::Set(password) => format!("set:{}", password.expose()),
        }
    }

    #[test]
    fn secret_change_follows_the_table() {
        use PasswordStorage::{Ask, Keychain};

        let cases = [
            (None, Keychain, "", "set:"),
            (None, Keychain, "pw", "set:pw"),
            (Some(Ask), Keychain, "", "set:"),
            (Some(Keychain), Keychain, "", "keep"),
            (Some(Keychain), Keychain, " ", "set: "),
            (Some(Keychain), Keychain, "new", "set:new"),
            (Some(Keychain), Ask, "x", "delete"),
            (None, Ask, "x", "keep"),
            (Some(Ask), Ask, "", "keep"),
        ];
        for (previous, next, typed, expected) in cases {
            assert_eq!(
                shown(&secret_change(previous, next, typed)),
                expected,
                "{previous:?} -> {next:?}, typed {typed:?}"
            );
        }
    }
}
