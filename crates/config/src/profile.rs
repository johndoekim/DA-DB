//! 저장된 연결 하나(프로필)와 편집 입력값 검증.

use std::fmt;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use dadb_core::{
    AccessMode, ConnectionConfig, FileTarget, NetworkTarget, Password, Route, Target, TargetKind,
    TlsMode,
};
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
    /// 연결 대상.
    pub target: ProfileTarget,
    /// 쓰기를 허용하는지.
    pub access: AccessMode,
    /// 연결 표시.
    pub tag: ConnectionTag,
}

/// 저장된 연결 대상의 두 모양. core [`Target`]과 같고, 비밀번호 대신 비밀번호를 두는 곳을 든다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileTarget {
    /// 네트워크 서버.
    Network(NetworkProfile),
    /// 파일 DB.
    File {
        /// DB 파일 경로.
        path: PathBuf,
    },
}

impl ProfileTarget {
    /// 대상의 모양.
    #[must_use]
    pub fn kind(&self) -> TargetKind {
        match self {
            Self::Network(_) => TargetKind::Network,
            Self::File { .. } => TargetKind::File,
        }
    }
}

/// 저장된 네트워크 서버 주소와 계정.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkProfile {
    /// 호스트 이름이나 IP 주소.
    pub host: String,
    /// 포트.
    pub port: u16,
    /// 사용자 이름.
    pub user: String,
    /// 연결할 DB 이름. 빈 값이면 기본 DB 없이 연결한다.
    pub database: String,
    /// 비밀번호를 두는 곳.
    pub password: PasswordStorage,
    /// 연결 암호화와 인증서 검증 방식.
    pub tls: TlsMode,
}

impl ConnectionProfile {
    /// 연결 대상. 네트워크는 `사용자@호스트:포트/DB`(DB가 비면 `/DB` 없음), 파일은 경로다. 비밀번호는 넣지
    /// 않는다.
    #[must_use]
    pub fn target(&self) -> String {
        match &self.target {
            ProfileTarget::Network(network) => target_text(
                &network.user,
                &network.host,
                network.port,
                &network.database,
            ),
            ProfileTarget::File { path } => path.display().to_string(),
        }
    }

    /// 네트워크 대상이면 그 주소와 계정.
    #[must_use]
    pub fn network(&self) -> Option<&NetworkProfile> {
        match &self.target {
            ProfileTarget::Network(network) => Some(network),
            ProfileTarget::File { .. } => None,
        }
    }

    /// 비밀번호를 두는 곳. 파일 대상은 비밀번호가 없어 `None`이다.
    #[must_use]
    pub fn password_storage(&self) -> Option<PasswordStorage> {
        self.network().map(|network| network.password)
    }

    /// 드라이버에 넘길 연결 설정. 네트워크 대상은 `password`를 쓰고(`None`이면 빈 비밀번호), 파일 대상은
    /// 비밀번호를 받지 않는다.
    #[must_use]
    pub fn config(&self, password: Option<Password>) -> ConnectionConfig {
        let target = match &self.target {
            ProfileTarget::Network(network) => Target::Network(NetworkTarget {
                host: network.host.clone(),
                port: network.port,
                user: network.user.clone(),
                password: password.unwrap_or_else(|| Password::new("")),
                database: network.database.clone(),
                tls: network.tls.clone(),
                route: Route::Direct,
            }),
            ProfileTarget::File { path } => Target::File(FileTarget { path: path.clone() }),
        };
        ConnectionConfig {
            target,
            access: self.access,
        }
    }
}

/// 편집 대화상자의 입력값 그대로.
#[derive(Debug, Clone)]
pub struct ProfileInput {
    /// 이름. 비우면 연결 대상을 이름으로 쓴다.
    pub name: String,
    /// 연결 대상의 모양(드라이버가 정한다). 이 모양의 칸만 쓴다.
    pub kind: TargetKind,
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
    /// 파일 DB 경로.
    pub path: String,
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
    /// 파일 DB 경로가 비었다.
    EmptyPath,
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
            Self::EmptyPath => "파일 경로를 입력한다",
        }
    }
}

/// 입력값으로 프로필을 만든다. `input.kind` 모양의 칸만 쓰고 다른 모양의 칸은 버린다. 앞뒤 공백은 지운다.
///
/// 네트워크 모양: CA 파일은 검증 모드에서만 쓰고 다른 모드에서는 버린다. 파일에 쓰지 않는 칸이 남으면
/// 다음에 읽지 못한다. "인증서 검증(전체)"에서 비우면 OS 인증서 저장소로 검증한다. 호스트에 접속
/// 주소(`postgres://사용자:비밀번호@호스트`)를 붙여 넣으면 비밀번호가 파일과 목록에 평문으로 남으므로 `@`와
/// `://`를 받지 않는다. 호스트 이름과 IP 주소에는 둘 다 없다. 유닉스 소켓 경로(`/…`)는 받는다.
///
/// # Errors
///
/// 네트워크 모양: 호스트가 비었거나 접속 주소·계정이 들어 있거나, 포트가 1~65535 숫자가 아니거나,
/// "인증서 검증(CA만)"인데 CA 파일이 없으면 [`FieldError`]. 파일 모양: 경로가 비었으면
/// [`FieldError::EmptyPath`].
pub fn build_profile(
    id: ConnectionId,
    driver: &str,
    input: &ProfileInput,
) -> Result<ConnectionProfile, FieldError> {
    let target = match input.kind {
        TargetKind::Network => ProfileTarget::Network(network_profile(input)?),
        TargetKind::File => {
            let path = input.path.trim();
            if path.is_empty() {
                return Err(FieldError::EmptyPath);
            }
            ProfileTarget::File {
                path: PathBuf::from(path),
            }
        }
    };
    let mut profile = ConnectionProfile {
        id,
        name: input.name.trim().to_owned(),
        driver: driver.to_owned(),
        target,
        access: input.access,
        tag: input.tag,
    };
    if profile.name.is_empty() {
        profile.name = profile.target();
    }
    Ok(profile)
}

fn network_profile(input: &ProfileInput) -> Result<NetworkProfile, FieldError> {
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
    Ok(NetworkProfile {
        host: host.to_owned(),
        port,
        user: input.user.trim().to_owned(),
        database: input.database.trim().to_owned(),
        password: input.password,
        tls,
    })
}

/// 연결을 보여 주는 라벨. 네트워크는 `사용자@호스트:포트/DB`(DB가 비면 `/DB` 없음), 파일은 경로다.
/// 비밀번호는 넣지 않는다.
#[must_use]
pub fn connection_label(config: &ConnectionConfig) -> String {
    match &config.target {
        Target::Network(network) => target_text(
            &network.user,
            &network.host,
            network.port,
            &network.database,
        ),
        Target::File(file) => file.path.display().to_string(),
    }
}

fn target_text(user: &str, host: &str, port: u16, database: &str) -> String {
    if database.is_empty() {
        format!("{user}@{host}:{port}")
    } else {
        format!("{user}@{host}:{port}/{database}")
    }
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

/// 저장할 때 키체인에 할 일을 정한다. `previous`가 `None`이면 새 연결(또는 비밀번호가 없던 대상)이고,
/// `next`가 `None`이면 비밀번호가 없는 대상(파일)이다.
///
/// 편집에서 원래 키체인 방식이었는데 비밀번호 입력란을 비워 두면 바꾸지 않는다. 그 밖에 키체인 방식이면
/// 친 값(빈 값 포함)을 쓴다. 키체인에서 "연결할 때 묻기"나 비밀번호 없는 대상으로 바꾸면 항목을 지운다.
#[must_use]
pub fn secret_change(
    previous: Option<PasswordStorage>,
    next: Option<PasswordStorage>,
    typed: &str,
) -> SecretChange {
    match (previous, next) {
        (Some(PasswordStorage::Keychain), Some(PasswordStorage::Keychain)) if typed.is_empty() => {
            SecretChange::Keep
        }
        (_, Some(PasswordStorage::Keychain)) => SecretChange::Set(Password::new(typed)),
        (Some(PasswordStorage::Keychain), Some(PasswordStorage::Ask) | None) => {
            SecretChange::Delete
        }
        (None | Some(PasswordStorage::Ask), Some(PasswordStorage::Ask) | None) => {
            SecretChange::Keep
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use dadb_core::{
        AccessMode, ConnectionConfig, FileTarget, NetworkTarget, Password, Route, Target,
        TargetKind, TlsMode,
    };

    use super::{
        ConnectionId, ConnectionProfile, ConnectionTag, FieldError, NetworkProfile,
        PasswordStorage, ProfileInput, ProfileTarget, SecretChange, TlsKind, build_profile,
        connection_label, secret_change,
    };

    fn input(host: &str, port: &str) -> ProfileInput {
        ProfileInput {
            name: "로컬 PG".into(),
            kind: TargetKind::Network,
            host: host.into(),
            port: port.into(),
            user: " postgres ".into(),
            database: " postgres ".into(),
            password: PasswordStorage::Keychain,
            tls: TlsKind::Disable,
            ca_file: String::new(),
            path: String::new(),
            access: AccessMode::ReadWrite,
            tag: ConnectionTag::Untagged,
        }
    }

    fn network(profile: &ConnectionProfile) -> &NetworkProfile {
        profile.network().expect("네트워크 대상이어야 한다")
    }

    fn file_input(path: &str) -> ProfileInput {
        ProfileInput {
            kind: TargetKind::File,
            path: path.into(),
            ..input("무시되는 호스트", "abc")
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
                assert_eq!(profile.config(Some(Password::new("pw"))).access, access);
            }
        }
    }

    #[test]
    fn build_profile_builds_tls_mode() {
        let build = |tls: TlsKind, ca_file: &str| {
            let mut input = input("localhost", "5432");
            input.tls = tls;
            input.ca_file = ca_file.into();
            build_profile(ConnectionId(1), "postgres", &input).map(|p| network(&p).tls.clone())
        };
        let typed = "  C:\\ca.pem  ";
        let path = PathBuf::from("C:\\ca.pem");

        for (kind, mode) in [
            (TlsKind::Disable, TlsMode::Disable),
            (TlsKind::Prefer, TlsMode::Prefer),
            (TlsKind::Require, TlsMode::Require),
        ] {
            assert_eq!(build(kind, "").unwrap(), mode, "{kind:?}");
            // 검증 모드가 아니면 친 CA 파일을 버린다. 파일에 tls_ca_file이 남지 않는다.
            assert_eq!(build(kind, typed).unwrap(), mode, "{kind:?}");
        }
        assert_eq!(
            build(TlsKind::VerifyFull, "").unwrap(),
            TlsMode::VerifyFull { ca_file: None }
        );
        assert_eq!(
            build(TlsKind::VerifyFull, typed).unwrap(),
            TlsMode::VerifyFull {
                ca_file: Some(path.clone())
            }
        );
        assert_eq!(
            build(TlsKind::VerifyCa, typed).unwrap(),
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
        let network = network(&profile);
        assert_eq!(
            (
                &*network.host,
                network.port,
                &*network.user,
                &*network.database
            ),
            ("localhost", 5432, "postgres", "postgres")
        );
        assert_eq!(profile.driver, "postgres");
        assert_eq!(network.password, PasswordStorage::Keychain);
        assert_eq!(profile.password_storage(), Some(PasswordStorage::Keychain));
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
        assert_eq!(FieldError::EmptyPath.text(), "파일 경로를 입력한다");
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
    fn network_label_without_database() {
        let mut typed = input("localhost", "3306");
        typed.user = "root".into();
        typed.database = "  ".into();
        typed.name = String::new();

        let profile = build_profile(ConnectionId(1), "mysql", &typed).unwrap();

        assert_eq!(profile.target(), "root@localhost:3306");
        assert_eq!(profile.name, "root@localhost:3306");
    }

    #[test]
    fn file_profile_needs_path() {
        assert_eq!(
            build_profile(ConnectionId(1), "sqlite", &file_input("   ")).unwrap_err(),
            FieldError::EmptyPath
        );
        let profile =
            build_profile(ConnectionId(1), "sqlite", &file_input(" C:\\data\\app.db ")).unwrap();
        assert_eq!(
            profile.target,
            ProfileTarget::File {
                path: PathBuf::from("C:\\data\\app.db")
            }
        );
        assert_eq!(profile.target.kind(), TargetKind::File);
        assert_eq!(profile.password_storage(), None);
    }

    #[test]
    fn file_profile_label_is_path() {
        let mut typed = file_input("C:\\data\\app.db");
        typed.name = String::new();

        let profile = build_profile(ConnectionId(1), "sqlite", &typed).unwrap();

        assert_eq!(profile.name, "C:\\data\\app.db");
        assert_eq!(profile.target(), "C:\\data\\app.db");
        assert_eq!(connection_label(&profile.config(None)), "C:\\data\\app.db");
    }

    #[test]
    fn file_config_has_no_password() {
        let profile = build_profile(ConnectionId(1), "sqlite", &file_input("app.db")).unwrap();

        let config = profile.config(Some(Password::new("ignored")));

        match config.target {
            Target::File(FileTarget { path }) => assert_eq!(path, PathBuf::from("app.db")),
            Target::Network(_) => panic!("파일 대상이어야 한다"),
        }
    }

    #[test]
    fn config_keeps_password_as_typed() {
        let profile =
            build_profile(ConnectionId(1), "postgres", &input("localhost", "5432")).unwrap();

        let config = profile.config(Some(Password::new(" pw ")));

        let Target::Network(target) = config.target else {
            panic!("네트워크 대상이어야 한다");
        };
        assert_eq!(target.password.expose(), " pw ");
        assert_eq!(target.tls, network(&profile).tls);
        assert_eq!(
            (&*target.host, target.port, &*target.user, &*target.database),
            ("localhost", 5432, "postgres", "postgres")
        );
        let Target::Network(empty) = profile.config(None).target else {
            panic!("네트워크 대상이어야 한다");
        };
        assert_eq!(empty.password.expose(), "");
    }

    #[test]
    fn connection_label_never_contains_password() {
        let config = ConnectionConfig {
            target: Target::Network(NetworkTarget {
                host: "localhost".into(),
                port: 5432,
                user: "postgres".into(),
                password: Password::new("s3cr3t"),
                database: "postgres".into(),
                tls: TlsMode::Disable,
                route: Route::Direct,
            }),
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
            (None, Some(Keychain), "", "set:"),
            (None, Some(Keychain), "pw", "set:pw"),
            (Some(Ask), Some(Keychain), "", "set:"),
            (Some(Keychain), Some(Keychain), "", "keep"),
            (Some(Keychain), Some(Keychain), " ", "set: "),
            (Some(Keychain), Some(Keychain), "new", "set:new"),
            (Some(Keychain), Some(Ask), "x", "delete"),
            (None, Some(Ask), "x", "keep"),
            (Some(Ask), Some(Ask), "", "keep"),
            // 비밀번호 없는 대상(파일)으로 바뀌면 키체인 항목을 지운다.
            (Some(Keychain), None, "", "delete"),
            (None, None, "x", "keep"),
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
