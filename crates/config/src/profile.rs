//! 저장된 연결 하나(프로필)와 편집 입력값 검증.

use std::fmt::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use dadb_core::{
    AccessMode, ClientCert, CommitMode, ConnectionConfig, FileTarget, LoginMethod, NetworkTarget,
    Password, Route, SshConfig, Target, TargetKind, TlsMode, TunnelConfig, split_instance, tr,
    tr_format,
};
use serde::{Deserialize, Serialize};

use crate::client_cert::{ClientCertInput, ClientCertProfile, client_cert_profile};
use crate::keychain::{SecretKind, Secrets};
use crate::path::{
    PathError, PathField, PathProblem, clean_path, expand_home, is_usable_path, resolve_path,
};
use crate::proxy::{ProxyInput, ProxyProfile, proxy_profile};
use crate::ssh::{JumpSlot, SshAuthProfile, SshInput, SshProfile, SshServerProfile, ssh_profile};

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
        let taken: Vec<u64> = existing.into_iter().map(|id| id.0).collect();
        ConnectionId(unique_nanos(&taken, now))
    }
}

/// `now`의 epoch 나노초(0이면 1). `taken`에 있으면 겹치지 않을 때까지 1씩 올린다. 연결 id와 폴더 id가 쓴다.
pub(crate) fn unique_nanos(taken: &[u64], now: SystemTime) -> u64 {
    let nanos = now.duration_since(UNIX_EPOCH).map_or(0, |since| {
        u64::try_from(since.as_nanos()).unwrap_or(u64::MAX)
    });
    let mut id = nanos.max(1);
    while taken.contains(&id) {
        id = id.wrapping_add(1).max(1);
    }
    id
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
        text.parse::<u64>().map(ConnectionId).map_err(|_| {
            serde::de::Error::custom(tr_format!(
                "id는 10진 숫자 문자열이어야 합니다: {text:?}",
                "An id must be a string of decimal digits: {text:?}"
            ))
        })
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
            TlsKind::Disable => tr!("끔", "Off"),
            TlsKind::Prefer => tr!("가능하면", "Prefer"),
            TlsKind::Require => tr!("필수", "Require"),
            TlsKind::VerifyCa => tr!("인증서 검증(CA만)", "Verify certificate (CA only)"),
            TlsKind::VerifyFull => tr!("인증서 검증(전체)", "Verify certificate (full)"),
        }
    }

    /// 화면에 보일 한 줄 설명. "가능하면"과 "필수"가 가로채기를 막지 못한다는 것을 알린다.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            TlsKind::Disable => tr!("암호화하지 않습니다", "The connection is not encrypted"),
            TlsKind::Prefer => tr!(
                "서버가 받으면 암호화합니다. 인증서는 검증하지 않습니다",
                "Encrypts if the server supports it. The certificate is not verified"
            ),
            TlsKind::Require => tr!(
                "암호화합니다. 인증서를 검증하지 않아 가로채기는 막지 못합니다",
                "Encrypts the connection. The certificate is not verified, so interception is \
                 still possible"
            ),
            TlsKind::VerifyCa => tr!(
                "CA 파일로 인증서를 검증합니다. 호스트 이름은 확인하지 않습니다",
                "Verifies the certificate with the CA file. The host name is not checked"
            ),
            TlsKind::VerifyFull => tr!(
                "인증서와 호스트 이름을 검증합니다",
                "Verifies the certificate and the host name"
            ),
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
    /// 커밋 방식(#63, 형식 6). 연결할 때의 처음 값이고, 연결한 동안 화면에서 바꿀 수 있다(저장하지 않는다).
    pub commit: CommitMode,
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
    /// 포트. `host`에 인스턴스를 적었으면(`서버\\인스턴스`, #181) 쓰지 않는다.
    pub port: u16,
    /// 로그인하는 방법(#181).
    pub login: LoginMethod,
    /// 사용자 이름. Windows 계정으로 로그인하면 비어 있다.
    pub user: String,
    /// 연결할 DB 이름. 빈 값이면 기본 DB 없이 연결한다.
    pub database: String,
    /// 비밀번호를 두는 곳. Windows 계정으로 로그인하면 쓰지 않는다. [`ConnectionProfile::password_storage`]로 본다.
    pub password: PasswordStorage,
    /// 연결 암호화와 인증서 검증 방식.
    pub tls: TlsMode,
    /// 서버에 내밀 클라이언트 인증서(#182, 형식 9). TLS를 쓰지 않으면 없다.
    pub client_cert: Option<Box<ClientCertProfile>>,
    /// SSH 터널. 있으면 `host`와 `port`는 SSH 서버에서 본 주소다.
    pub ssh: Option<Box<SshProfile>>,
    /// 이 PC에서 가장 먼저 거칠 SOCKS5 프록시(#184, 형식 11). 터널이 없으면 `host`와 `port`는 프록시에서 본 주소다.
    pub proxy: Option<Box<ProxyProfile>>,
}

impl ConnectionProfile {
    /// 이 설정에서 DB 이름만 `database`로 바꾼 것(#161). 서버의 다른 DB를 열 때 쓴다. 저장하지 않는다. 읽기 전용, 태그, TLS,
    /// SSH 터널, 프록시는 그대로다. 파일 대상은 바뀌지 않는다.
    #[must_use]
    pub fn with_database(mut self, database: &str) -> Self {
        if let ProfileTarget::Network(network) = &mut self.target {
            database.clone_into(&mut network.database);
        }
        self
    }

    /// 연결 대상. 네트워크는 `사용자@호스트:포트/DB`(DB가 비면 `/DB` 없음), 파일은 경로다. 비밀번호는 넣지
    /// 않는다. Windows 계정이면 사용자가, 인스턴스를 적었으면 포트가 없다(#181).
    #[must_use]
    pub fn target(&self) -> String {
        match &self.target {
            ProfileTarget::Network(network) => target_text(
                network.login,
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

    /// SSH 터널 설정.
    #[must_use]
    pub fn ssh(&self) -> Option<&SshProfile> {
        self.network().and_then(|network| network.ssh.as_deref())
    }

    /// 클라이언트 인증서 설정.
    #[must_use]
    pub fn client_cert(&self) -> Option<&ClientCertProfile> {
        (self.network()).and_then(|network| network.client_cert.as_deref())
    }

    /// 프록시 설정.
    #[must_use]
    pub fn proxy(&self) -> Option<&ProxyProfile> {
        self.network().and_then(|network| network.proxy.as_deref())
    }

    /// 비밀번호를 두는 곳. 파일 대상과 Windows 계정으로 로그인하는 연결은 비밀번호가 없어 `None`이다.
    #[must_use]
    pub fn password_storage(&self) -> Option<PasswordStorage> {
        self.network()
            .filter(|network| network.login == LoginMethod::Password)
            .map(|network| network.password)
    }

    /// 이 연결이 쓰는 SSH 서버의 비밀값의 종류. 터널을 쓰지 않거나 에이전트로 로그인하면 `None`이다. 점프 서버의 것은
    /// [`ConnectionProfile::secret_storage`]로 본다.
    #[must_use]
    pub fn ssh_secret_kind(&self) -> Option<SecretKind> {
        self.ssh().and_then(|ssh| ssh.server.auth.server_secret())
    }

    /// `slot`의 점프 서버.
    #[must_use]
    pub fn jump(&self, slot: JumpSlot) -> Option<&SshServerProfile> {
        self.ssh().and_then(|ssh| ssh.jumps.get(slot))
    }

    /// `kind`의 비밀값을 두는 곳. 이 연결이 쓰지 않는 종류면 `None`이다.
    #[must_use]
    pub fn secret_storage(&self, kind: SecretKind) -> Option<PasswordStorage> {
        match kind {
            SecretKind::Password => self.password_storage(),
            SecretKind::SshPassword | SecretKind::SshPassphrase => self
                .ssh()
                .filter(|_| self.ssh_secret_kind() == Some(kind))
                .map(|ssh| ssh.server.secret),
            SecretKind::ClientKeyPassphrase => self.client_cert().map(|client| client.secret),
            SecretKind::ProxyPassword => (self.proxy())
                .and_then(|proxy| proxy.login.as_ref())
                .map(|login| login.secret),
            SecretKind::JumpPassword(slot) | SecretKind::JumpPassphrase(slot) => self
                .jump(slot)
                .filter(|jump| jump.auth.jump_secret(slot) == Some(kind))
                .map(|jump| jump.secret),
        }
    }

    /// 이 연결이 쓰는 비밀값의 종류. 화면에 묻는 순서대로다: DB 비밀번호, 거칠 순서대로 프록시와 점프 서버와 SSH 서버, 인증서의
    /// 키 암호.
    #[must_use]
    pub fn secret_kinds(&self) -> Vec<SecretKind> {
        let used = |kind: SecretKind| self.secret_storage(kind).map(|_| kind);
        let jumps = self.ssh().into_iter().flat_map(|ssh| {
            (ssh.jumps.iter()).filter_map(|jump| jump.server.auth.jump_secret(jump.slot))
        });
        used(SecretKind::Password)
            .into_iter()
            .chain(used(SecretKind::ProxyPassword))
            .chain(jumps)
            .chain(self.ssh_secret_kind())
            .chain(used(SecretKind::ClientKeyPassphrase))
            .collect()
    }

    /// `kind`가 점프 서버의 비밀값이면 그 서버의 주소. 어느 서버의 것인지 화면에 보인다.
    #[must_use]
    pub fn secret_place(&self, kind: SecretKind) -> Option<String> {
        let server = self.jump(kind.jump()?)?;
        Some(server.address())
    }

    /// 연결할 때 쓸 사본. CA 파일·클라이언트 인증서와 키·SSH 키 파일·파일 DB 경로의 앞 `~`를 `home`으로 바꾼다(#72). 손으로 고친
    /// 파일의 상대 CA·키 경로는 앱을 띄운 폴더에 따라 달라져 거절한다. 파일 DB의 상대 경로는 지금처럼 둔다.
    ///
    /// # Errors
    ///
    /// CA·인증서·키 파일이 상대 경로이거나, `~`로 시작하는데 `home`이 없으면 [`PathError`].
    pub fn with_home(&self, home: Option<&Path>) -> Result<ConnectionProfile, PathError> {
        let mut profile = self.clone();
        match &mut profile.target {
            ProfileTarget::File { path } => {
                resolve_field(path, PathField::DbFile, |path| expand_home(path, home))?;
            }
            ProfileTarget::Network(network) => {
                if let TlsMode::VerifyCa { ca_file }
                | TlsMode::VerifyFull {
                    ca_file: Some(ca_file),
                } = &mut network.tls
                {
                    resolve_field(ca_file, PathField::CaFile, |path| resolve_path(path, home))?;
                }
                if let Some(client) = &mut network.client_cert {
                    for (path, field) in [
                        (&mut client.cert_file, PathField::ClientCert),
                        (&mut client.key_file, PathField::ClientKey),
                    ] {
                        resolve_field(path, field, |path| resolve_path(path, home))?;
                    }
                }
                if let Some(ssh) = &mut network.ssh {
                    let servers = (ssh.jumps.servers_mut())
                        .map(|server| (server, PathField::JumpKeyFile))
                        .chain([(&mut ssh.server, PathField::KeyFile)]);
                    for (server, field) in servers {
                        if let SshAuthProfile::KeyFile { path } = &mut server.auth {
                            resolve_field(path, field, |path| resolve_path(path, home))?;
                        }
                    }
                }
            }
        }
        Ok(profile)
    }

    /// DB까지 가는 길을 열 때 쓸 설정. `secrets`에서 프록시와 서버마다 그 비밀번호나 키 암호를 쓴다(없으면 빈 값). 바로
    /// 연결하면 `None`이다.
    #[must_use]
    pub fn tunnel_config(&self, secrets: &Secrets) -> Option<TunnelConfig> {
        let proxy = self.proxy().map(|proxy| proxy.to_config(secrets));
        let Some(ssh) = self.ssh() else {
            return proxy.map(TunnelConfig::Proxy);
        };
        let secret = |kind: Option<SecretKind>| {
            kind.map_or_else(|| Password::new(""), |kind| secrets.or_empty(kind))
        };
        Some(TunnelConfig::Ssh(SshConfig {
            proxy,
            jumps: (ssh.jumps.iter())
                .map(|jump| {
                    let kind = jump.server.auth.jump_secret(jump.slot);
                    jump.server.to_server(secret(kind))
                })
                .collect(),
            server: ssh
                .server
                .to_server(secret(ssh.server.auth.server_secret())),
        }))
    }

    /// 드라이버에 넘길 연결 설정. 네트워크 대상은 `secrets`의 비밀번호와 클라이언트 인증서의 키 암호를 쓰고(없으면 빈 값),
    /// 파일 대상은 비밀값을 받지 않는다.
    ///
    /// 터널이나 프록시를 쓰는 연결의 길은 [`Route::Unopened`]다. 부르는 쪽이 길을 열어 바꾼다. 바꾸지 않으면
    /// 드라이버가 연결하지 않는다.
    #[must_use]
    pub fn config(&self, secrets: &Secrets) -> ConnectionConfig {
        let target = match &self.target {
            ProfileTarget::Network(network) => Target::Network(NetworkTarget {
                host: network.host.clone(),
                port: network.port,
                user: network.user.clone(),
                login: network.login,
                password: secrets.or_empty(SecretKind::Password),
                database: network.database.clone(),
                tls: network.tls.clone(),
                route: match (&network.ssh, &network.proxy) {
                    (None, None) => Route::Direct,
                    _ => Route::Unopened,
                },
                client_cert: network.client_cert.as_ref().map(|client| {
                    Box::new(ClientCert {
                        cert_file: client.cert_file.clone(),
                        key_file: client.key_file.clone(),
                        passphrase: secrets.or_empty(SecretKind::ClientKeyPassphrase),
                    })
                }),
            }),
            ProfileTarget::File { path } => Target::File(FileTarget { path: path.clone() }),
        };
        ConnectionConfig {
            target,
            access: self.access,
            purpose: dadb_core::ConnectionPurpose::Editor,
            commit: self.effective_commit(),
        }
    }

    /// 연결할 때 쓰는 커밋 방식(#63). 읽기 전용 연결은 늘 자동 커밋이다. 커밋할 쓰기가 없는데 수동 커밋이면 조회 한 번에
    /// 트랜잭션이 열려 누를 때까지 잠금(PostgreSQL `AccessShareLock`, MySQL 메타데이터 잠금)과 스냅숏을 쥐고, 운영 DB의
    /// `ALTER TABLE`과 그 뒤 쿼리를 막는다(최종 검토). 저장한 값은 그대로라 읽기 전용을 끄면 저장한 방식으로 연결한다.
    #[must_use]
    pub fn effective_commit(&self) -> CommitMode {
        match self.access {
            AccessMode::ReadOnly => CommitMode::Auto,
            AccessMode::ReadWrite => self.commit,
        }
    }
}

/// 편집 대화상자의 입력값 그대로.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileInput {
    /// 이름. 비우면 연결 대상을 이름으로 쓴다.
    pub name: String,
    /// 연결 대상의 모양(드라이버가 정한다). 이 모양의 칸만 쓴다.
    pub kind: TargetKind,
    /// 호스트.
    pub host: String,
    /// 포트(숫자 문자열).
    pub port: String,
    /// 로그인하는 방법. Windows 계정이면 사용자와 비밀번호 칸은 쓰지 않는다.
    pub login: LoginMethod,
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
    /// 클라이언트 인증서 칸(#182). 받지 않는 드라이버면 꺼서 넘긴다.
    pub client_cert: ClientCertInput,
    /// 파일 DB 경로.
    pub path: String,
    /// 쓰기를 허용하는지.
    pub access: AccessMode,
    /// 연결 표시.
    pub tag: ConnectionTag,
    /// 커밋 방식(#63).
    pub commit: CommitMode,
    /// SSH 터널 칸. 네트워크 모양에서만 쓴다.
    pub ssh: SshInput,
    /// 프록시 칸(#184). 네트워크 모양에서만 쓴다.
    pub proxy: ProxyInput,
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
    /// SSH 호스트가 비었다.
    EmptySshHost,
    /// SSH 호스트에 접속 주소(`…://`)나 계정(`…@`)이 들어 있다.
    BadSshHost,
    /// SSH 포트가 1~65535 숫자가 아니다.
    BadSshPort,
    /// SSH 사용자가 비었다.
    EmptySshUser,
    /// 개인 키 방식인데 키 파일이 없다.
    EmptyKeyFile,
    /// 유닉스 소켓 경로를 SSH 터널과 함께 썼다.
    SocketWithSsh,
    /// 인스턴스 이름(`서버\\인스턴스`)을 SSH 터널과 함께 썼다(#181).
    InstanceWithSsh,
    /// CA 파일이 상대 경로다(#72). 앱을 띄운 폴더에 따라 가리키는 파일이 달라진다.
    RelativeCaFile,
    /// SSH 키 파일이 상대 경로다(#72).
    RelativeKeyFile,
    /// TLS를 껐는데 클라이언트 인증서를 쓴다(#182).
    ClientCertWithoutTls,
    /// 클라이언트 인증서 파일이 없다.
    EmptyClientCert,
    /// 클라이언트 인증서의 개인 키 파일이 없다.
    EmptyClientKey,
    /// 클라이언트 인증서 파일이 상대 경로다.
    RelativeClientCert,
    /// 클라이언트 인증서의 개인 키 파일이 상대 경로다.
    RelativeClientKey,
    /// 프록시 호스트가 비었다(#184).
    EmptyProxyHost,
    /// 프록시 호스트에 접속 주소(`…://`)나 계정(`…@`)이 들어 있다.
    BadProxyHost,
    /// 프록시 포트가 1~65535 숫자가 아니다.
    BadProxyPort,
    /// 프록시 비밀번호를 쳤는데 사용자가 비었다.
    EmptyProxyUser,
    /// 유닉스 소켓 경로를 프록시와 함께 썼다.
    SocketWithProxy,
    /// 인스턴스 이름(`서버\\인스턴스`)을 프록시와 함께 썼다.
    InstanceWithProxy,
}

impl FieldError {
    /// 화면에 보일 문구.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::EmptyHost => tr!("호스트를 입력하세요", "Enter a host"),
            Self::BadHost => tr!(
                "호스트에는 주소만 입력하세요(사용자, 비밀번호, '://' 없이)",
                "Enter only the address as the host (no user, password or '://')"
            ),
            Self::BadPort => tr!(
                "포트는 1~65535 사이의 숫자로 입력하세요",
                "Enter a port number from 1 to 65535"
            ),
            Self::CaFileRequired => tr!(
                "CA만 검증하려면 CA 파일을 지정하세요",
                "To verify the CA only, choose a CA file"
            ),
            Self::EmptyPath => tr!("파일 경로를 입력하세요", "Enter a file path"),
            Self::EmptySshHost => tr!("SSH 호스트를 입력하세요", "Enter an SSH host"),
            Self::BadSshHost => tr!(
                "SSH 호스트에는 주소만 입력하세요(사용자와 '://' 없이)",
                "Enter only the address as the SSH host (no user or '://')"
            ),
            Self::BadSshPort => tr!(
                "SSH 포트는 1~65535 사이의 숫자로 입력하세요",
                "Enter an SSH port number from 1 to 65535"
            ),
            Self::EmptySshUser => tr!("SSH 사용자를 입력하세요", "Enter an SSH user"),
            Self::EmptyKeyFile => tr!("개인 키 파일을 지정하세요", "Choose a private key file"),
            Self::SocketWithSsh => {
                tr!(
                    "SSH 터널로는 소켓 경로에 연결할 수 없습니다. 호스트 이름을 입력하세요",
                    "A socket path cannot be reached through an SSH tunnel. Enter a host name"
                )
            }
            Self::InstanceWithSsh => tr!(
                "SSH 터널로는 인스턴스의 포트를 찾을 수 없습니다. 인스턴스 이름을 빼고 포트를 입력하세요",
                "The port of an instance cannot be found through an SSH tunnel. Remove the \
                 instance name and enter the port"
            ),
            Self::RelativeCaFile => tr!(
                "CA 파일은 절대 경로로 입력하세요(~로 시작해도 됩니다)",
                "Enter an absolute path for the CA file (it can start with ~)"
            ),
            Self::RelativeKeyFile => tr!(
                "키 파일은 절대 경로로 입력하세요(~로 시작해도 됩니다)",
                "Enter an absolute path for the key file (it can start with ~)"
            ),
            Self::ClientCertWithoutTls => tr!(
                "클라이언트 인증서를 쓰려면 TLS를 켜세요",
                "Turn on TLS to use a client certificate"
            ),
            Self::EmptyClientCert => tr!("인증서 파일을 지정하세요", "Choose a certificate file"),
            Self::EmptyClientKey => tr!(
                "인증서의 개인 키 파일을 지정하세요",
                "Choose the private key file of the certificate"
            ),
            Self::RelativeClientCert => tr!(
                "인증서 파일은 절대 경로로 입력하세요(~로 시작해도 됩니다)",
                "Enter an absolute path for the certificate file (it can start with ~)"
            ),
            Self::RelativeClientKey => tr!(
                "인증서의 키 파일은 절대 경로로 입력하세요(~로 시작해도 됩니다)",
                "Enter an absolute path for the certificate's key file (it can start with ~)"
            ),
            Self::EmptyProxyHost => tr!("프록시 호스트를 입력하세요", "Enter a proxy host"),
            Self::BadProxyHost => tr!(
                "프록시 호스트에는 주소만 입력하세요(사용자, 비밀번호, '://' 없이)",
                "Enter only the address as the proxy host (no user, password or '://')"
            ),
            Self::BadProxyPort => tr!(
                "프록시 포트는 1~65535 사이의 숫자로 입력하세요",
                "Enter a proxy port number from 1 to 65535"
            ),
            Self::EmptyProxyUser => tr!(
                "프록시 사용자를 입력하세요. 로그인하지 않으려면 비밀번호를 지우세요",
                "Enter a proxy user. To connect without a login, clear the password"
            ),
            Self::SocketWithProxy => tr!(
                "프록시로는 소켓 경로에 연결할 수 없습니다. 호스트 이름을 입력하세요",
                "A socket path cannot be reached through a proxy. Enter a host name"
            ),
            Self::InstanceWithProxy => tr!(
                "프록시로는 인스턴스의 포트를 찾을 수 없습니다. 인스턴스 이름을 빼고 포트를 입력하세요",
                "The port of an instance cannot be found through a proxy. Remove the instance \
                 name and enter the port"
            ),
        }
    }

    /// 이 오류를 고칠 칸이 있는 자리. 화면이 그 탭을 열어 보인다.
    #[must_use]
    pub fn section(self) -> FieldSection {
        match self {
            Self::EmptySshHost
            | Self::BadSshHost
            | Self::BadSshPort
            | Self::EmptySshUser
            | Self::EmptyKeyFile
            | Self::RelativeKeyFile => FieldSection::Ssh,
            Self::EmptyClientCert
            | Self::EmptyClientKey
            | Self::RelativeClientCert
            | Self::RelativeClientKey => FieldSection::ClientCert,
            Self::EmptyProxyHost
            | Self::BadProxyHost
            | Self::BadProxyPort
            | Self::EmptyProxyUser => FieldSection::Proxy,
            Self::EmptyHost
            | Self::BadHost
            | Self::BadPort
            | Self::CaFileRequired
            | Self::EmptyPath
            | Self::SocketWithSsh
            | Self::InstanceWithSsh
            | Self::SocketWithProxy
            | Self::InstanceWithProxy
            | Self::RelativeCaFile
            | Self::ClientCertWithoutTls => FieldSection::Server,
        }
    }
}

/// 연결 창의 칸이 모인 자리.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldSection {
    /// 서버 주소, 계정, TLS, 파일.
    Server,
    /// SSH 터널.
    Ssh,
    /// 클라이언트 인증서.
    ClientCert,
    /// 프록시.
    Proxy,
}

/// 입력값으로 프로필을 만든다. `input.kind` 모양의 칸만 쓰고 다른 모양의 칸은 버린다. 앞뒤 공백은 지운다.
///
/// 네트워크 모양: CA 파일은 검증 모드에서만 쓰고 다른 모드에서는 버린다. 파일에 쓰지 않는 칸이 남으면
/// 다음에 읽지 못한다. "인증서 검증(전체)"에서 비우면 OS 인증서 저장소로 검증한다. 호스트에 접속
/// 주소(`postgres://사용자:비밀번호@호스트`)를 붙여 넣으면 비밀번호가 파일과 목록에 평문으로 남으므로 `@`와
/// `://`를 받지 않는다. 호스트 이름과 IP 주소에는 둘 다 없다. 유닉스 소켓 경로(`/…`)는 받는다. 인스턴스를 적었으면
/// (`서버\인스턴스`, #181) 포트 칸을 보지 않는다. Windows 계정으로 로그인하면 사용자와 비밀번호 칸은 버린다.
///
/// # Errors
///
/// 네트워크 모양: 호스트가 비었거나 접속 주소·계정이 들어 있거나, 포트가 1~65535 숫자가 아니거나,
/// "인증서 검증(CA만)"인데 CA 파일이 없으면 [`FieldError`]. 터널이나 프록시를 켰으면 그 칸도 본다. 파일 모양: 경로가
/// 비었으면 [`FieldError::EmptyPath`].
pub fn build_profile(
    id: ConnectionId,
    driver: &str,
    input: &ProfileInput,
) -> Result<ConnectionProfile, FieldError> {
    let target = match input.kind {
        TargetKind::Network => ProfileTarget::Network(network_profile(input)?),
        TargetKind::File => {
            let path = clean_path(&input.path);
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
        commit: input.commit,
    };
    if profile.name.is_empty() {
        profile.name = profile.target();
    }
    Ok(profile)
}

/// 인스턴스를 적어 쓰지 않는 포트 칸이 비었을 때 저장하는 값. 연결 파일의 네트워크 항목에는 포트가 있어야 한다.
const UNUSED_PORT: u16 = 1433;

fn network_profile(input: &ProfileInput) -> Result<NetworkProfile, FieldError> {
    let host = input.host.trim();
    if host.is_empty() {
        return Err(FieldError::EmptyHost);
    }
    if host.contains('@') || host.contains("://") {
        return Err(FieldError::BadHost);
    }
    let port = parse_port(&input.port);
    let port = match split_instance(host) {
        (_, None) => port.ok_or(FieldError::BadPort)?,
        (_, Some(_)) if input.ssh.enabled => return Err(FieldError::InstanceWithSsh),
        (_, Some(_)) => port.unwrap_or(UNUSED_PORT),
    };
    let ca_file = clean_path(&input.ca_file);
    let ca_path = (!ca_file.is_empty()).then(|| PathBuf::from(ca_file));
    if input.tls.uses_ca_file() && ca_path.as_deref().is_some_and(|path| !is_usable_path(path)) {
        return Err(FieldError::RelativeCaFile);
    }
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
        login: input.login,
        user: match input.login {
            LoginMethod::Password => input.user.trim().to_owned(),
            LoginMethod::WindowsAccount => String::new(),
        },
        database: input.database.trim().to_owned(),
        password: match input.login {
            LoginMethod::Password => input.password,
            LoginMethod::WindowsAccount => PasswordStorage::Ask,
        },
        tls,
        client_cert: client_cert_profile(&input.client_cert, input.tls)?.map(Box::new),
        ssh: ssh_profile(&input.ssh, host)?,
        proxy: proxy_profile(&input.proxy, host)?.map(Box::new),
    })
}

/// `path`를 `resolve`가 돌려준 경로로 바꾼다. 실패하면 그대로 두고 칸과 경로를 담은 에러다.
fn resolve_field(
    path: &mut PathBuf,
    field: PathField,
    resolve: impl FnOnce(&Path) -> Result<PathBuf, PathProblem>,
) -> Result<(), PathError> {
    match resolve(path) {
        Ok(resolved) => {
            *path = resolved;
            Ok(())
        }
        Err(problem) => Err(PathError {
            field,
            path: path.clone(),
            problem,
        }),
    }
}

/// 포트 칸의 값. 1~65535 숫자가 아니면 `None`이다.
pub(crate) fn parse_port(text: &str) -> Option<u16> {
    text.trim().parse().ok().filter(|port| *port != 0)
}

/// 연결을 보여 주는 라벨. 네트워크는 `사용자@호스트:포트/DB`(DB가 비면 `/DB` 없음), 파일은 경로다.
/// 비밀번호는 넣지 않는다. Windows 계정이면 사용자가, 인스턴스를 적었으면 포트가 없다.
#[must_use]
pub fn connection_label(config: &ConnectionConfig) -> String {
    match &config.target {
        Target::Network(network) => target_text(
            network.login,
            &network.user,
            &network.host,
            network.port,
            &network.database,
        ),
        Target::File(file) => file.path.display().to_string(),
    }
}

fn target_text(login: LoginMethod, user: &str, host: &str, port: u16, database: &str) -> String {
    let mut text = match login {
        LoginMethod::Password => format!("{user}@{host}"),
        LoginMethod::WindowsAccount => host.to_owned(),
    };
    if split_instance(host).1.is_none() {
        let _ = write!(text, ":{port}");
    }
    if !database.is_empty() {
        let _ = write!(text, "/{database}");
    }
    text
}

/// 프로필을 저장할 때 키체인의 항목 하나에 할 일.
pub enum SecretChange {
    /// 그대로 둔다.
    Keep,
    /// 이 비밀번호를 쓴다(빈 비밀번호도 비밀번호다).
    Set(Password),
    /// 항목을 지운다.
    Delete,
}

/// 저장할 때 비밀값 하나에 할 일을 정한다. `previous`가 `None`이면 새 연결(또는 비밀번호가 없던 대상)이고,
/// `next`가 `None`이면 비밀번호가 없는 대상(파일)이다.
///
/// 편집에서 원래 키체인 방식이었는데 비밀번호 입력란을 비워 두면 바꾸지 않는다. 빈 비밀번호로 바꾸려면
/// [`TypedPassword::ClearToEmpty`]다(#72). 그 밖에 키체인 방식이면 친 값(빈 값 포함)을 쓴다. 키체인에서
/// "연결할 때 묻기"나 비밀번호 없는 대상으로 바꾸면 항목을 지운다.
#[must_use]
pub fn secret_change(
    previous: Option<PasswordStorage>,
    next: Option<PasswordStorage>,
    typed: TypedPassword<'_>,
) -> SecretChange {
    match (previous, next) {
        (Some(PasswordStorage::Keychain), Some(PasswordStorage::Keychain))
            if matches!(typed, TypedPassword::Typed("")) =>
        {
            SecretChange::Keep
        }
        (_, Some(PasswordStorage::Keychain)) => SecretChange::Set(Password::new(typed.text())),
        (Some(PasswordStorage::Keychain), Some(PasswordStorage::Ask) | None) => {
            SecretChange::Delete
        }
        (None | Some(PasswordStorage::Ask), Some(PasswordStorage::Ask) | None) => {
            SecretChange::Keep
        }
    }
}

/// 편집 대화상자의 비밀번호 칸. 비밀번호가 보이지 않게 `Debug`를 두지 않는다.
#[derive(Clone, Copy)]
pub enum TypedPassword<'a> {
    /// 친 글. 원래 키체인 방식이던 편집에서 빈 글은 "바꾸지 않는다"다.
    Typed(&'a str),
    /// 저장된 비밀번호를 빈 비밀번호로 바꾼다(#72).
    ClearToEmpty,
}

impl<'a> TypedPassword<'a> {
    /// 키체인에 쓸 글.
    #[must_use]
    pub fn text(self) -> &'a str {
        match self {
            Self::Typed(text) => text,
            Self::ClearToEmpty => "",
        }
    }
}

/// 편집 대화상자에서 친 비밀값.
#[derive(Clone, Copy)]
pub struct TypedSecrets<'a> {
    /// DB 비밀번호.
    pub password: TypedPassword<'a>,
    /// 프록시 비밀번호 칸(#184).
    pub proxy_password: &'a str,
    /// SSH 비밀번호 칸(#72 전에는 키 암호와 한 칸이었다).
    pub ssh_password: &'a str,
    /// SSH 키 암호 칸.
    pub ssh_passphrase: &'a str,
    /// 클라이언트 인증서의 키 암호 칸(#182).
    pub client_key_passphrase: &'a str,
    /// 추가하거나 편집한 점프 서버의 칸(#183). 없는 번호는 바꾸지 않은 것이다.
    pub jumps: &'a [TypedJump<'a>],
}

/// 점프 서버 하나에 친 비밀값.
#[derive(Clone, Copy)]
pub struct TypedJump<'a> {
    /// 점프 서버의 번호.
    pub slot: JumpSlot,
    /// 이 창에서 새로 더한 것인지. 지운 점프 서버의 번호를 이어받을 수 있어, 비워 둔 칸을 "바꾸지 않는다"로 보지 않는다.
    pub added: bool,
    /// 비밀번호 칸.
    pub password: &'a str,
    /// 키 암호 칸.
    pub passphrase: &'a str,
}

impl<'a> TypedSecrets<'a> {
    /// `kind`의 칸에 친 것.
    fn of(&self, kind: SecretKind) -> TypedPassword<'a> {
        let jump = |slot: JumpSlot, text: fn(&TypedJump<'a>) -> &'a str| match self
            .jumps
            .iter()
            .find(|jump| jump.slot == slot)
        {
            Some(jump) if jump.added && text(jump).is_empty() => TypedPassword::ClearToEmpty,
            Some(jump) => TypedPassword::Typed(text(jump)),
            None => TypedPassword::Typed(""),
        };
        match kind {
            SecretKind::Password => self.password,
            SecretKind::SshPassword => TypedPassword::Typed(self.ssh_password),
            SecretKind::SshPassphrase => TypedPassword::Typed(self.ssh_passphrase),
            SecretKind::ClientKeyPassphrase => TypedPassword::Typed(self.client_key_passphrase),
            SecretKind::ProxyPassword => TypedPassword::Typed(self.proxy_password),
            SecretKind::JumpPassword(slot) => jump(slot, |jump| jump.password),
            SecretKind::JumpPassphrase(slot) => jump(slot, |jump| jump.passphrase),
        }
    }
}

/// 프로필을 저장할 때 종류마다 키체인에 할 일.
pub struct SecretChanges([SecretChange; SecretKind::ALL.len()]);

impl SecretChanges {
    /// DB 비밀번호만 바꾼다.
    #[must_use]
    pub fn password(change: SecretChange) -> Self {
        let mut changes = Self([const { SecretChange::Keep }; SecretKind::ALL.len()]);
        changes.0[SecretKind::Password.index()] = change;
        changes
    }

    /// 새 연결의 종류마다 쓸 비밀값. 없는 종류는 그대로 둔다(가져오기, #74).
    #[must_use]
    pub fn set(secrets: Secrets) -> Self {
        Self(
            secrets
                .into_each()
                .map(|secret| secret.map_or(SecretChange::Keep, SecretChange::Set)),
        )
    }

    /// 모든 종류의 항목을 지운다(연결을 지울 때).
    #[must_use]
    pub fn delete_all() -> Self {
        Self([const { SecretChange::Delete }; SecretKind::ALL.len()])
    }

    /// `kind`에 할 일.
    #[must_use]
    pub fn get(&self, kind: SecretKind) -> &SecretChange {
        &self.0[kind.index()]
    }
}

/// 저장할 때 종류마다 키체인에 할 일을 정한다. `previous`가 `None`이면 새 연결이다.
///
/// 종류마다 [`secret_change`]를 따른다. SSH 인증 방식을 바꾸거나 터널이나 프록시나 인증서를 끄거나 점프 서버를 빼면 쓰지 않는 종류의
/// 항목을 지운다.
#[must_use]
pub fn secret_changes(
    previous: Option<&ConnectionProfile>,
    next: &ConnectionProfile,
    typed: &TypedSecrets<'_>,
) -> SecretChanges {
    SecretChanges(SecretKind::ALL.map(|kind| {
        secret_change(
            previous.and_then(|profile| profile.secret_storage(kind)),
            next.secret_storage(kind),
            typed.of(kind),
        )
    }))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use dadb_core::{
        AccessMode, ConnectionConfig, FileTarget, LoginMethod, NetworkTarget, Password, Route,
        SshAuth, SshConfig, Target, TargetKind, TlsMode, TunnelConfig,
    };

    use super::{
        ConnectionId, ConnectionProfile, ConnectionTag, FieldError, FieldSection, NetworkProfile,
        PasswordStorage, ProfileInput, ProfileTarget, SecretChange, TlsKind, TypedPassword,
        TypedSecrets, build_profile, connection_label, secret_change, secret_changes,
    };
    use crate::client_cert::{ClientCertInput, ClientCertProfile};
    use crate::keychain::{SecretKind, Secrets};
    use crate::path::tests::abs;
    use crate::path::{PathError, PathField, PathProblem};
    use crate::proxy::ProxyInput;
    use crate::ssh::{
        JumpServers, SshAuthKind, SshAuthProfile, SshInput, SshProfile, SshServerInput,
        SshServerProfile,
    };

    fn input(host: &str, port: &str) -> ProfileInput {
        ProfileInput {
            name: "로컬 PG".into(),
            kind: TargetKind::Network,
            host: host.into(),
            port: port.into(),
            login: LoginMethod::Password,
            user: " postgres ".into(),
            database: " postgres ".into(),
            password: PasswordStorage::Keychain,
            tls: TlsKind::Disable,
            ca_file: String::new(),
            client_cert: ClientCertInput::off(),
            path: String::new(),
            access: AccessMode::ReadWrite,
            tag: ConnectionTag::Untagged,
            commit: dadb_core::CommitMode::Auto,
            ssh: SshInput::off(),
            proxy: ProxyInput::off(),
        }
    }

    /// 터널을 켠 입력값(비밀번호 방식).
    fn ssh_input(host: &str) -> ProfileInput {
        ProfileInput {
            ssh: SshInput {
                enabled: true,
                server: SshServerInput {
                    host: " bastion.example.com ".into(),
                    port: " 2222 ".into(),
                    user: " dev ".into(),
                    auth: SshAuthKind::Password,
                    key_file: format!(" {} ", abs("id_ed25519").display()),
                    secret: PasswordStorage::Keychain,
                },
                jumps: JumpServers::default(),
            },
            ..input(host, "5432")
        }
    }

    /// 클라이언트 인증서를 켠 입력값(#182).
    fn client_cert_input() -> ProfileInput {
        ProfileInput {
            tls: TlsKind::Require,
            client_cert: ClientCertInput {
                enabled: true,
                cert_file: format!(" \"{}\" ", abs("client.crt").display()),
                key_file: " ~/keys/client.key ".into(),
                secret: PasswordStorage::Keychain,
            },
            ..input("db", "5432")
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
                assert_eq!(
                    profile
                        .config(&Secrets::password(Password::new("pw")))
                        .access,
                    access
                );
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
        let path = abs("ca.pem");
        let typed = &format!("  {}  ", path.display());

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

    /// 폼은 상대 경로의 CA·키 파일을 받지 않는다(#72 19-4). `~`와 절대 경로, 따옴표로 감싼 경로는 받는다.
    #[test]
    fn relative_paths_are_refused_in_form() {
        let ca = |text: &str| {
            let mut input = input("localhost", "5432");
            input.tls = TlsKind::VerifyFull;
            input.ca_file = text.into();
            build_profile(ConnectionId(1), "postgres", &input).map(|p| network(&p).tls.clone())
        };
        assert_eq!(ca("ca.pem").unwrap_err(), FieldError::RelativeCaFile);
        assert_ne!(FieldError::RelativeCaFile.section(), FieldSection::Ssh);
        assert_eq!(
            ca("~/ca.pem").unwrap(),
            TlsMode::VerifyFull {
                ca_file: Some(PathBuf::from("~/ca.pem"))
            }
        );
        assert_eq!(
            ca(&format!("\"{}\"", abs("ca 1.pem").display())).unwrap(),
            TlsMode::VerifyFull {
                ca_file: Some(abs("ca 1.pem"))
            }
        );
        // 검증하지 않는 모드는 CA 칸을 보지 않는다.
        let mut input = input("localhost", "5432");
        input.tls = TlsKind::Require;
        input.ca_file = "ca.pem".into();
        assert!(build_profile(ConnectionId(1), "postgres", &input).is_ok());

        let key = |text: &str| {
            let mut typed = ssh_input("db");
            typed.ssh.server.auth = SshAuthKind::Key;
            typed.ssh.server.key_file = text.into();
            build_profile(ConnectionId(1), "postgres", &typed)
                .map(|p| p.ssh().unwrap().server.auth.clone())
        };
        assert_eq!(key("id").unwrap_err(), FieldError::RelativeKeyFile);
        assert_eq!(FieldError::RelativeKeyFile.section(), FieldSection::Ssh);
        assert_eq!(
            key("'~/.ssh/id_ed25519'").unwrap(),
            SshAuthProfile::KeyFile {
                path: PathBuf::from("~/.ssh/id_ed25519")
            }
        );
        // 파일 DB는 상대 경로도 받고 따옴표는 벗긴다.
        let file = build_profile(ConnectionId(1), "sqlite", &file_input("\"app.db\"")).unwrap();
        assert_eq!(
            file.target,
            ProfileTarget::File {
                path: PathBuf::from("app.db")
            }
        );
    }

    /// 연결하기 전에 `~`를 풀고, 손으로 고친 파일의 상대 CA·키 경로를 거절한다(#72).
    #[test]
    fn with_home_resolves_and_refuses() {
        let home = abs("home");
        let mut typed = ssh_input("db");
        typed.ssh.server.auth = SshAuthKind::Key;
        typed.ssh.server.key_file = "~/.ssh/id".into();
        typed.tls = TlsKind::VerifyCa;
        typed.ca_file = abs("ca.pem").display().to_string();
        let profile = build_profile(ConnectionId(1), "postgres", &typed).unwrap();

        let resolved = profile.with_home(Some(&home)).unwrap();
        assert_eq!(
            resolved.ssh().unwrap().server.auth,
            SshAuthProfile::KeyFile {
                path: home.join(".ssh/id")
            }
        );
        assert_eq!(
            network(&resolved).tls,
            TlsMode::VerifyCa {
                ca_file: abs("ca.pem")
            }
        );
        // 저장한 프로필은 `~` 그대로다.
        assert_eq!(
            profile.ssh().unwrap().server.auth,
            SshAuthProfile::KeyFile {
                path: PathBuf::from("~/.ssh/id")
            }
        );
        assert_eq!(
            profile.with_home(None).unwrap_err(),
            PathError {
                field: PathField::KeyFile,
                path: PathBuf::from("~/.ssh/id"),
                problem: PathProblem::NoHome,
            }
        );

        // 손으로 고친 파일의 상대 CA 경로.
        let mut hand = profile.clone();
        if let ProfileTarget::Network(network) = &mut hand.target {
            network.tls = TlsMode::VerifyFull {
                ca_file: Some(PathBuf::from("certs/ca.pem")),
            };
        }
        assert_eq!(
            hand.with_home(Some(&home)).unwrap_err(),
            PathError {
                field: PathField::CaFile,
                path: PathBuf::from("certs/ca.pem"),
                problem: PathProblem::Relative,
            }
        );

        // 파일 DB는 `~`만 풀고 상대 경로는 둔다.
        for (path, expected) in [
            ("~/a.db", home.join("a.db")),
            ("a.db", PathBuf::from("a.db")),
        ] {
            let file = ConnectionProfile {
                target: ProfileTarget::File { path: path.into() },
                ..profile.clone()
            };
            assert_eq!(
                file.with_home(Some(&home)).unwrap().target,
                ProfileTarget::File { path: expected }
            );
        }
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
                "암호화하지 않습니다",
                "서버가 받으면 암호화합니다. 인증서는 검증하지 않습니다",
                "암호화합니다. 인증서를 검증하지 않아 가로채기는 막지 못합니다",
                "CA 파일로 인증서를 검증합니다. 호스트 이름은 확인하지 않습니다",
                "인증서와 호스트 이름을 검증합니다",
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
        assert_eq!(FieldError::EmptyHost.text(), "호스트를 입력하세요");
        assert_eq!(
            FieldError::BadPort.text(),
            "포트는 1~65535 사이의 숫자로 입력하세요"
        );
        assert_eq!(
            FieldError::CaFileRequired.text(),
            "CA만 검증하려면 CA 파일을 지정하세요"
        );
        assert_eq!(FieldError::EmptyPath.text(), "파일 경로를 입력하세요");
    }

    #[test]
    fn ssh_input_becomes_profile() {
        let mut typed = ssh_input("db.internal");
        let profile = build_profile(ConnectionId(1), "postgres", &typed).unwrap();
        assert_eq!(
            profile.ssh(),
            Some(&SshProfile::direct(SshServerProfile {
                host: "bastion.example.com".into(),
                port: 2222,
                user: "dev".into(),
                auth: SshAuthProfile::Password,
                secret: PasswordStorage::Keychain,
            }))
        );

        typed.ssh.server.auth = SshAuthKind::Key;
        typed.ssh.server.secret = PasswordStorage::Ask;
        let profile = build_profile(ConnectionId(1), "postgres", &typed).unwrap();
        let ssh = profile.ssh().unwrap();
        assert_eq!(
            ssh.server.auth,
            SshAuthProfile::KeyFile {
                path: abs("id_ed25519")
            }
        );
        assert_eq!(ssh.server.secret, PasswordStorage::Ask);
    }

    #[test]
    fn disabled_ssh_is_dropped() {
        let mut typed = ssh_input("db.internal");
        typed.ssh.enabled = false;
        typed.ssh.server.port = "틀린 포트".into();

        let profile = build_profile(ConnectionId(1), "postgres", &typed).unwrap();

        assert_eq!(profile.ssh(), None);
    }

    #[test]
    fn file_profile_has_no_ssh() {
        let typed = ProfileInput {
            ssh: ssh_input("x").ssh,
            ..file_input("app.db")
        };

        let profile = build_profile(ConnectionId(1), "sqlite", &typed).unwrap();

        assert_eq!(profile.ssh(), None);
    }

    #[test]
    fn bad_ssh_fields_are_refused() {
        type Change = fn(&mut ProfileInput);
        let cases: [(Change, FieldError); 9] = [
            (
                |i| i.ssh.server.host = "  ".into(),
                FieldError::EmptySshHost,
            ),
            (
                |i| i.ssh.server.host = "dev@bastion".into(),
                FieldError::BadSshHost,
            ),
            (
                |i| i.ssh.server.host = "ssh://bastion".into(),
                FieldError::BadSshHost,
            ),
            (|i| i.ssh.server.port = "0".into(), FieldError::BadSshPort),
            (|i| i.ssh.server.port = "abc".into(), FieldError::BadSshPort),
            (|i| i.ssh.server.user = " ".into(), FieldError::EmptySshUser),
            (
                |i| {
                    i.ssh.server.auth = SshAuthKind::Key;
                    i.ssh.server.key_file = " ".into();
                },
                FieldError::EmptyKeyFile,
            ),
            (
                |i| i.host = "/var/run/postgresql".into(),
                FieldError::SocketWithSsh,
            ),
            (|i| i.port = "0".into(), FieldError::BadPort),
        ];
        for (change, expected) in cases {
            let mut typed = ssh_input("db.internal");
            change(&mut typed);

            assert_eq!(
                build_profile(ConnectionId(1), "postgres", &typed).unwrap_err(),
                expected
            );
        }
        // 화면이 오류가 난 칸의 탭을 연다.
        for error in [
            FieldError::EmptySshHost,
            FieldError::BadSshHost,
            FieldError::BadSshPort,
            FieldError::EmptySshUser,
            FieldError::EmptyKeyFile,
        ] {
            assert_eq!(error.section(), FieldSection::Ssh, "{error:?}");
        }
        for error in [
            FieldError::EmptyHost,
            FieldError::BadPort,
            FieldError::SocketWithSsh,
            FieldError::InstanceWithSsh,
            FieldError::CaFileRequired,
        ] {
            assert_ne!(error.section(), FieldSection::Ssh, "{error:?}");
        }
    }

    /// Windows 계정으로 로그인하면 사용자와 비밀번호 칸을 버리고, 비밀번호를 저장하거나 묻지 않는다(#181).
    #[test]
    fn windows_account_has_no_user_or_password() {
        let mut typed = input("db01", "1433");
        let saved = build_profile(ConnectionId(1), "sqlserver", &typed).unwrap();
        typed.name = String::new();
        typed.login = LoginMethod::WindowsAccount;

        let profile = build_profile(ConnectionId(1), "sqlserver", &typed).unwrap();

        assert_eq!(profile.name, "db01:1433/postgres");
        assert_eq!(network(&profile).user, "");
        assert_eq!(profile.password_storage(), None);
        let config = profile.config(&Secrets::default());
        assert_eq!(connection_label(&config), "db01:1433/postgres");
        assert!(matches!(
            config.target,
            Target::Network(target) if target.login == LoginMethod::WindowsAccount
        ));
        // 키체인에 있던 비밀번호는 지운다.
        let typed = TypedSecrets {
            password: TypedPassword::Typed(""),
            proxy_password: "",
            ssh_password: "",
            ssh_passphrase: "",
            client_key_passphrase: "",
            jumps: &[],
        };
        let changes = secret_changes(Some(&saved), &profile, &typed);
        assert!(matches!(
            changes.get(SecretKind::Password),
            SecretChange::Delete
        ));
    }

    /// 인스턴스를 적으면 포트 칸을 보지 않고 주소에도 보이지 않는다.
    #[test]
    fn an_instance_replaces_the_port() {
        for port in ["1433", "", "포트"] {
            let typed = ProfileInput {
                name: String::new(),
                ..input(r" db01\SALES ", port)
            };
            let profile = build_profile(ConnectionId(1), "sqlserver", &typed).unwrap();
            assert_eq!(profile.name, r"postgres@db01\SALES/postgres", "{port}");
            assert_eq!(network(&profile).host, r"db01\SALES");
        }
        assert_eq!(
            build_profile(ConnectionId(1), "sqlserver", &input(r"db01\", "")),
            Err(FieldError::BadPort)
        );
        assert_eq!(
            build_profile(ConnectionId(1), "sqlserver", &ssh_input(r"db01\SALES")),
            Err(FieldError::InstanceWithSsh)
        );
    }

    /// 경로를 다듬어 저장하고, 연결할 때 `~`를 풀고 키 암호와 함께 드라이버에 넘긴다(#182).
    #[test]
    fn client_certificate_reaches_the_driver() {
        let profile = build_profile(ConnectionId(1), "postgres", &client_cert_input()).unwrap();
        let expected = ClientCertProfile {
            cert_file: abs("client.crt"),
            key_file: "~/keys/client.key".into(),
            secret: PasswordStorage::Keychain,
        };
        assert_eq!(profile.client_cert(), Some(&expected));

        let home = abs("home");
        let resolved = profile.with_home(Some(&home)).unwrap();
        let mut secrets = Secrets::password(Password::new("db-pw"));
        secrets.set(SecretKind::ClientKeyPassphrase, Password::new("key-pw"));
        let Target::Network(target) = resolved.config(&secrets).target else {
            panic!("네트워크 대상이어야 한다");
        };
        let client = target.client_cert.unwrap();
        assert_eq!(client.cert_file, abs("client.crt"));
        assert_eq!(client.key_file, home.join("keys/client.key"));
        assert_eq!(client.passphrase.expose(), "key-pw");
        assert_eq!(target.password.expose(), "db-pw");

        // 손으로 고친 상대 경로는 그 연결만 거절한다.
        let mut hand = profile;
        if let ProfileTarget::Network(network) = &mut hand.target {
            network.client_cert.as_mut().unwrap().key_file = "client.key".into();
        }
        assert_eq!(
            hand.with_home(Some(&home)).unwrap_err(),
            PathError {
                field: PathField::ClientKey,
                path: "client.key".into(),
                problem: PathProblem::Relative,
            }
        );
    }

    #[test]
    fn client_certificate_fields_are_checked() {
        type Case = (fn(&mut ProfileInput), FieldError, FieldSection);
        let build = |change: fn(&mut ProfileInput)| {
            let mut typed = client_cert_input();
            change(&mut typed);
            build_profile(ConnectionId(1), "postgres", &typed)
        };
        let cases: [Case; 5] = [
            (
                |typed| typed.client_cert.cert_file = " ".into(),
                FieldError::EmptyClientCert,
                FieldSection::ClientCert,
            ),
            (
                |typed| typed.client_cert.key_file = "\"\"".into(),
                FieldError::EmptyClientKey,
                FieldSection::ClientCert,
            ),
            (
                |typed| typed.client_cert.cert_file = "client.crt".into(),
                FieldError::RelativeClientCert,
                FieldSection::ClientCert,
            ),
            (
                |typed| typed.client_cert.key_file = "keys/client.key".into(),
                FieldError::RelativeClientKey,
                FieldSection::ClientCert,
            ),
            // TLS 칸은 서버 탭에 있다.
            (
                |typed| typed.tls = TlsKind::Disable,
                FieldError::ClientCertWithoutTls,
                FieldSection::Server,
            ),
        ];
        for (change, error, section) in cases {
            assert_eq!(build(change).unwrap_err(), error);
            assert_eq!(error.section(), section, "{error:?}");
        }
        // 끈 칸은 보지 않는다.
        let off = build(|typed| {
            typed.tls = TlsKind::Disable;
            typed.client_cert.enabled = false;
            typed.client_cert.cert_file = "client.crt".into();
        });
        assert_eq!(off.unwrap().client_cert(), None);
    }

    /// 인증서를 끄면 키체인의 키 암호도 지운다.
    #[test]
    fn turning_the_client_certificate_off_deletes_its_passphrase() {
        let kind = SecretKind::ClientKeyPassphrase;
        let on = build_profile(ConnectionId(1), "postgres", &client_cert_input()).unwrap();
        let off = build_profile(ConnectionId(1), "postgres", &input("db", "5432")).unwrap();
        assert_eq!(on.secret_storage(kind), Some(PasswordStorage::Keychain));
        assert_eq!(off.secret_storage(kind), None);
        let typed = |passphrase| TypedSecrets {
            password: TypedPassword::Typed(""),
            proxy_password: "",
            ssh_password: "",
            ssh_passphrase: "",
            client_key_passphrase: passphrase,
            jumps: &[],
        };

        let added = secret_changes(None, &on, &typed("key-pw"));
        let SecretChange::Set(secret) = added.get(kind) else {
            panic!("키 암호를 저장해야 한다");
        };
        assert_eq!(secret.expose(), "key-pw");
        let kept = secret_changes(Some(&on), &on, &typed(""));
        assert!(matches!(kept.get(kind), SecretChange::Keep));
        let removed = secret_changes(Some(&on), &off, &typed(""));
        assert!(matches!(removed.get(kind), SecretChange::Delete));
    }

    fn ssh_config(profile: &ConnectionProfile, secrets: &Secrets) -> SshConfig {
        match profile.tunnel_config(secrets) {
            Some(TunnelConfig::Ssh(config)) => config,
            _ => panic!("SSH 터널이어야 한다"),
        }
    }

    /// 터널을 쓰는 연결의 설정은 터널을 열기 전에 드라이버가 받지 않는다.
    #[test]
    fn ssh_config_is_not_direct() {
        let route = |typed: &ProfileInput| {
            let profile = build_profile(ConnectionId(1), "postgres", typed).unwrap();
            match profile.config(&Secrets::default()).target {
                Target::Network(network) => network.route,
                Target::File(_) => panic!("네트워크 대상이어야 한다"),
            }
        };

        assert!(matches!(route(&ssh_input("db")), Route::Unopened));
        assert!(matches!(route(&input("db", "5432")), Route::Direct));
    }

    #[test]
    fn ssh_config_uses_secret() {
        let mut typed = ssh_input("db.internal");
        // 쓰는 방식의 비밀값만 고른다.
        let secrets = Secrets::from_iter([
            (SecretKind::Password, Password::new("db-pw")),
            (SecretKind::SshPassword, Password::new("ssh-s3cr3t")),
            (SecretKind::SshPassphrase, Password::new("ssh-phrase")),
        ]);
        let profile = build_profile(ConnectionId(1), "postgres", &typed).unwrap();
        let config = ssh_config(&profile, &secrets);
        assert_eq!(
            (
                config.server.host.as_str(),
                config.server.port,
                config.server.user.as_str()
            ),
            ("bastion.example.com", 2222, "dev")
        );
        assert!(matches!(config.server.auth, SshAuth::Password(p) if p.expose() == "ssh-s3cr3t"));

        typed.ssh.server.auth = SshAuthKind::Key;
        let profile = build_profile(ConnectionId(1), "postgres", &typed).unwrap();
        let config = ssh_config(&profile, &secrets);
        assert!(matches!(
            config.server.auth,
            SshAuth::KeyFile { path, passphrase }
                if path == abs("id_ed25519") && passphrase.expose() == "ssh-phrase"
        ));

        let plain = build_profile(ConnectionId(1), "postgres", &input("db", "5432")).unwrap();
        assert!(plain.tunnel_config(&secrets).is_none());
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
        assert_eq!(
            connection_label(&profile.config(&Secrets::default())),
            "C:\\data\\app.db"
        );
    }

    #[test]
    fn file_config_has_no_password() {
        let profile = build_profile(ConnectionId(1), "sqlite", &file_input("app.db")).unwrap();

        let config = profile.config(&Secrets::password(Password::new("ignored")));

        match config.target {
            Target::File(FileTarget { path }) => assert_eq!(path, PathBuf::from("app.db")),
            Target::Network(_) => panic!("파일 대상이어야 한다"),
        }
    }

    /// 읽기 전용 연결은 저장한 커밋 방식과 상관없이 자동 커밋으로 연결한다. 저장한 값은 그대로다(#63 최종 검토).
    #[test]
    fn read_only_connects_with_auto_commit() {
        use dadb_core::CommitMode;

        let mut profile =
            build_profile(ConnectionId(1), "postgres", &input("localhost", "5432")).unwrap();
        profile.commit = CommitMode::Manual;

        assert_eq!(
            profile.config(&Secrets::default()).commit,
            CommitMode::Manual
        );
        profile.access = AccessMode::ReadOnly;
        assert_eq!(profile.config(&Secrets::default()).commit, CommitMode::Auto);
        assert_eq!(profile.commit, CommitMode::Manual);
    }

    #[test]
    fn config_keeps_password_as_typed() {
        let profile =
            build_profile(ConnectionId(1), "postgres", &input("localhost", "5432")).unwrap();

        let config = profile.config(&Secrets::password(Password::new(" pw ")));

        let Target::Network(target) = config.target else {
            panic!("네트워크 대상이어야 한다");
        };
        assert_eq!(target.password.expose(), " pw ");
        assert_eq!(target.tls, network(&profile).tls);
        assert_eq!(
            (&*target.host, target.port, &*target.user, &*target.database),
            ("localhost", 5432, "postgres", "postgres")
        );
        let Target::Network(empty) = profile.config(&Secrets::default()).target else {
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
                login: LoginMethod::Password,
                password: Password::new("s3cr3t"),
                database: "postgres".into(),
                tls: TlsMode::Disable,
                route: Route::Direct,
                client_cert: None,
            }),
            access: AccessMode::ReadWrite,
            purpose: dadb_core::ConnectionPurpose::Editor,
            commit: dadb_core::CommitMode::Auto,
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

    /// 저장할 때 세 항목에 하는 일. 앞은 DB 비밀번호, 뒤는 SSH 비밀번호와 키 암호다. `typed_ssh`는 SSH
    /// 비밀번호 칸과 키 암호 칸이다.
    fn planned(
        previous: Option<&ProfileInput>,
        next: &ProfileInput,
        typed_ssh: (&str, &str),
    ) -> String {
        let build = |input| build_profile(ConnectionId(1), "postgres", input).unwrap();
        let previous = previous.map(build);
        let typed = TypedSecrets {
            password: TypedPassword::Typed("db-pw"),
            proxy_password: "",
            ssh_password: typed_ssh.0,
            ssh_passphrase: typed_ssh.1,
            client_key_passphrase: "",
            jumps: &[],
        };
        let changes = secret_changes(previous.as_ref(), &build(next), &typed);
        [
            SecretKind::Password,
            SecretKind::SshPassword,
            SecretKind::SshPassphrase,
        ]
        .map(|kind| shown(changes.get(kind)))
        .join(" ")
    }

    #[test]
    fn ssh_secrets_follow_the_profile() {
        let password = ssh_input("db");
        let mut key = password.clone();
        key.ssh.server.auth = SshAuthKind::Key;
        let mut ask = key.clone();
        ask.ssh.server.secret = PasswordStorage::Ask;
        let plain = input("db", "5432");

        let cases = [
            (None, &password, ("pw", ""), "set:db-pw set:pw keep"),
            (None, &key, ("", ""), "set:db-pw keep set:"),
            (None, &ask, ("x", "x"), "set:db-pw keep keep"),
            (None, &plain, ("x", "x"), "set:db-pw keep keep"),
            // 비워 두면 바꾸지 않는다.
            (Some(&key), &key, ("", ""), "set:db-pw keep keep"),
            // 방식을 바꾸면 쓰지 않는 항목을 지운다.
            (
                Some(&password),
                &key,
                ("", "pass"),
                "set:db-pw delete set:pass",
            ),
            (Some(&key), &password, ("pw", ""), "set:db-pw set:pw delete"),
            // "묻기"로 바꾸거나 터널을 끄면 지운다.
            (Some(&key), &ask, ("x", "x"), "set:db-pw keep delete"),
            (Some(&password), &plain, ("", ""), "set:db-pw delete keep"),
            (Some(&plain), &password, ("pw", ""), "set:db-pw set:pw keep"),
        ];
        for (previous, next, typed, expected) in cases {
            assert_eq!(
                planned(previous, next, typed),
                expected,
                "{:?} -> {:?}, {typed:?}",
                previous.map(|input| &input.ssh),
                next.ssh
            );
        }
    }

    /// 두 칸 가운데 지금 인증 방식의 칸만 쓴다(#72 29-7). 다른 칸에 남은 글은 키체인에 가지 않는다.
    #[test]
    fn ssh_kinds_use_their_own_typed_secret() {
        let password = ssh_input("db");
        let mut key = password.clone();
        key.ssh.server.auth = SshAuthKind::Key;

        assert_eq!(planned(None, &key, ("pw", "pp")), "set:db-pw keep set:pp");
        assert_eq!(
            planned(None, &password, ("pw", "pp")),
            "set:db-pw set:pw keep"
        );
        assert_eq!(
            planned(Some(&password), &key, ("pw", "pp")),
            "set:db-pw delete set:pp"
        );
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
                shown(&secret_change(previous, next, TypedPassword::Typed(typed))),
                expected,
                "{previous:?} -> {next:?}, typed {typed:?}"
            );
        }
    }

    /// 빈 비밀번호로 바꾸기는 키체인 방식이면 늘 빈 비밀번호를 쓴다(#72 18-24). 비워 둔 칸은 지금처럼
    /// 바꾸지 않는다.
    #[test]
    fn clear_to_empty_sets_empty_password() {
        use PasswordStorage::{Ask, Keychain};

        let cases = [
            (
                Some(Keychain),
                Some(Keychain),
                TypedPassword::ClearToEmpty,
                "set:",
            ),
            (
                Some(Keychain),
                Some(Keychain),
                TypedPassword::Typed(""),
                "keep",
            ),
            (
                Some(Ask),
                Some(Keychain),
                TypedPassword::ClearToEmpty,
                "set:",
            ),
            (None, Some(Keychain), TypedPassword::ClearToEmpty, "set:"),
            // 키체인에 두지 않으면 빈 비밀번호도 쓰지 않는다.
            (
                Some(Keychain),
                Some(Ask),
                TypedPassword::ClearToEmpty,
                "delete",
            ),
        ];
        for (previous, next, typed, expected) in cases {
            assert_eq!(
                shown(&secret_change(previous, next, typed)),
                expected,
                "{previous:?} -> {next:?}"
            );
        }
    }
}
