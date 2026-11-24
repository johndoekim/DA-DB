//! 저장된 연결 하나(프로필)와 편집 입력값 검증.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use dadb_core::{ConnectionConfig, Password, TlsMode};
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

/// 저장된 연결 하나. 비밀번호는 담지 않는다([`PasswordStorage`]가 둔 곳만 안다).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
            // 연결 파일에 TLS 칸이 생기기 전까지는 지금처럼 평문이다.
            tls: TlsMode::Disable,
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
}

impl FieldError {
    /// 화면에 보일 문구.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::EmptyHost => "호스트를 입력한다",
            Self::BadHost => "호스트에는 주소만 쓴다(사용자, 비밀번호, '://' 없이)",
            Self::BadPort => "포트는 1~65535 숫자다",
        }
    }
}

/// 입력값으로 프로필을 만든다. 이름, 호스트, 포트, 사용자, DB의 앞뒤 공백은 지운다.
///
/// 호스트에 접속 주소(`postgres://사용자:비밀번호@호스트`)를 붙여 넣으면 비밀번호가 파일과 목록에 평문으로
/// 남으므로 `@`와 `://`를 받지 않는다. 호스트 이름과 IP 주소에는 둘 다 없다. 유닉스 소켓 경로(`/…`)는 받는다.
///
/// # Errors
///
/// 호스트가 비었거나 접속 주소·계정이 들어 있거나, 포트가 1~65535 숫자가 아니면 [`FieldError`].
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

    use dadb_core::{ConnectionConfig, Password, TlsMode};

    use super::{
        ConnectionId, FieldError, PasswordStorage, ProfileInput, SecretChange, build_profile,
        connection_label, secret_change,
    };

    fn input(host: &str, port: &str) -> ProfileInput {
        ProfileInput {
            name: "로컬 PG".into(),
            host: host.into(),
            port: port.into(),
            user: " postgres ".into(),
            database: " postgres ".into(),
            password: PasswordStorage::Keychain,
        }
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
