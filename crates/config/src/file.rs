//! 연결 목록 파일(`connections.toml`) 읽기와 쓰기. 연결과 폴더(형식 7, #73)를 담는다. 형식 8에서 로그인 방법(#181),
//! 형식 9에서 클라이언트 인증서(#182)를, 형식 10에서 SSH 에이전트와 점프 서버(#183)를, 형식 11에서 프록시(#184)를 더했다.
//!
//! 호환 규칙: 칸을 더할 때마다 [`FORMAT_VERSION`]을 올린다. 이 앱보다 높은 버전이나 모르는 칸이 있는
//! 파일은 읽지 않는다. 옛 빌드가 모르는 칸(예: 읽기 전용 표시)을 무시하고 연결하거나, 다시 저장하며
//! 그 칸을 지우는 일을 막으려는 것이다.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use dadb_core::{AccessMode, CommitMode, LoginMethod, Text, TlsMode, tr, tr_format};
use serde::{Deserialize, Serialize};

use crate::client_cert::ClientCertProfile;
use crate::folder::{ConnectionFolder, ConnectionList, FolderId};
use crate::path::clean_path;
use crate::profile::{
    ConnectionId, ConnectionProfile, ConnectionTag, NetworkProfile, PasswordStorage, ProfileTarget,
    TlsKind,
};
use crate::proxy::{ProxyLoginProfile, ProxyProfile};
use crate::ssh::{
    JumpProfile, JumpServers, JumpSlot, MAX_JUMPS, SshAuthKind, SshAuthProfile, SshProfile,
    SshServerProfile,
};

/// 연결 목록 파일 이름.
pub const CONNECTIONS_FILE: &str = "connections.toml";
/// 이 빌드가 쓰는 파일 형식 버전.
pub const FORMAT_VERSION: u32 = 11;

/// OS 설정 폴더 아래 이 앱의 폴더 이름.
const APP_DIR: &str = "DA-DB";
/// 파일 첫 줄. 손으로 여는 사람에게 비밀번호가 여기 없다는 것을 알린다.
const NOTICE: Text = Text::new(
    "# DA-DB 연결 목록. 비밀번호는 이 파일에 없고 OS 키체인에 있습니다.",
    "# DA-DB connection list. Passwords are not in this file. They are in the OS keychain.",
);

/// 연결 목록을 읽지 못했다. 이 에러가 난 파일은 덮어쓰지 않는다.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// 파일을 읽지 못했다.
    #[error("{}", tr_format!("파일을 읽지 못했습니다: {0}", "Could not read the file: {0}", .0))]
    Io(#[source] io::Error),
    /// TOML 문법이 틀렸다.
    #[error("{}", tr_format!("TOML 문법 오류: {0}", "TOML syntax error: {0}", .0))]
    Syntax(String),
    /// 이 앱보다 새 버전의 앱이 쓴 파일이다.
    #[error("{}", tr_format!(
        "상위 버전의 앱이 쓴 파일입니다(version {found})",
        "The file was written by a newer version of the app (version {found})"
    ))]
    NewerVersion {
        /// 파일의 `version`.
        found: i64,
    },
    /// 문법은 맞지만 형식이 다르다(버전 없음, 모르는 칸, 겹치는 id 등).
    #[error("{}", tr_format!("형식이 맞지 않습니다: {0}", "The format is not valid: {0}", .0))]
    Format(String),
}

/// 연결 목록을 저장하지 못했다. 이전 파일은 그대로 남는다.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    /// 파일을 쓰지 못했다.
    #[error("{}", tr_format!("파일을 쓰지 못했습니다: {0}", "Could not write the file: {0}", .0))]
    Io(#[source] io::Error),
    /// 이 앱이 읽거나 쓴 뒤 다른 곳(다른 앱, 편집기)에서 파일이 바뀌었다. 덮어쓰지 않는다.
    #[error("{}", tr!("다른 곳에서 파일이 바뀌었습니다", "The file was changed somewhere else"))]
    Changed,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectionsFile {
    #[expect(
        dead_code,
        reason = "버전은 구조체로 읽기 전에 따로 확인한다. 모르는 칸 검사를 위해 칸만 둔다"
    )]
    version: u32,
    /// 폴더(형식 7).
    #[serde(default)]
    folders: Vec<FolderRecord>,
    #[serde(default)]
    connections: Vec<ProfileRecord>,
}

#[derive(Serialize)]
struct ConnectionsFileOut {
    version: u32,
    /// 폴더가 없으면 쓰지 않는다. TOML은 표 배열을 칸 순서대로 쓰므로 폴더가 연결 앞에 온다.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    folders: Vec<FolderRecord>,
    connections: Vec<ProfileRecord>,
}

/// 파일의 폴더 하나(형식 7). 맨 위 폴더는 `parent`가 없다.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FolderRecord {
    id: FolderId,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent: Option<FolderId>,
}

impl FolderRecord {
    fn from_folder(folder: &ConnectionFolder) -> Self {
        Self {
            id: folder.id,
            name: folder.name.clone(),
            parent: folder.parent,
        }
    }

    fn into_folder(self) -> ConnectionFolder {
        ConnectionFolder {
            id: self.id,
            name: self.name,
            parent: self.parent,
        }
    }
}

/// 파일의 `access` 칸. core는 serde를 쓰지 않으므로 파일 값은 여기서 정한다.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum AccessValue {
    ReadWrite,
    ReadOnly,
}

impl From<AccessMode> for AccessValue {
    fn from(access: AccessMode) -> Self {
        match access {
            AccessMode::ReadWrite => Self::ReadWrite,
            AccessMode::ReadOnly => Self::ReadOnly,
        }
    }
}

impl From<AccessValue> for AccessMode {
    fn from(access: AccessValue) -> Self {
        match access {
            AccessValue::ReadWrite => Self::ReadWrite,
            AccessValue::ReadOnly => Self::ReadOnly,
        }
    }
}

/// 파일의 `commit` 칸(형식 6). core는 serde를 쓰지 않으므로 파일 값은 여기서 정한다.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum CommitValue {
    Auto,
    Manual,
}

impl From<CommitMode> for CommitValue {
    fn from(commit: CommitMode) -> Self {
        match commit {
            CommitMode::Auto => Self::Auto,
            CommitMode::Manual => Self::Manual,
        }
    }
}

impl From<CommitValue> for CommitMode {
    fn from(commit: CommitValue) -> Self {
        match commit {
            CommitValue::Auto => Self::Auto,
            CommitValue::Manual => Self::Manual,
        }
    }
}

/// 파일의 `login` 칸(형식 8). 비밀번호로 로그인하면 쓰지 않는다. core는 serde를 쓰지 않으므로 파일 값은 여기서 정한다.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum LoginValue {
    Windows,
}

/// 파일의 연결 하나. 프로필과 칸이 같고, TLS 모드는 종류(`tls`)와 CA 파일 경로(`tls_ca_file`) 두 칸으로
/// 쓴다.
///
/// 네트워크 항목은 `host`, `port`, `user`, `database`, `password`, `tls`(`tls_ca_file`)를, 파일 항목은 `path`만
/// 둔다(형식 4). 둘을 섞은 항목은 읽지 않는다. Windows 계정으로 로그인하는 항목은 `login = "windows"`를 두고 `user`와
/// `password`가 없다(형식 8).
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileRecord {
    id: ConnectionId,
    name: String,
    driver: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    login: Option<LoginValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    database: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    password: Option<PasswordStorage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tls: Option<TlsKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tls_ca_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    access: AccessValue,
    tag: ConnectionTag,
    /// 커밋 방식(형식 6).
    commit: CommitValue,
    /// 든 폴더(형식 7). 맨 위 연결은 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<FolderId>,
    /// SSH 터널(형식 5). TOML은 표를 다른 칸 뒤에 쓰므로 마지막에 둔다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ssh: Option<SshRecord>,
    /// 클라이언트 인증서(형식 9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client_cert: Option<ClientCertRecord>,
    /// SOCKS5 프록시(형식 11).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proxy: Option<ProxyRecord>,
}

/// 네트워크 항목의 클라이언트 인증서 표. `tls = "disable"`에는 쓰지 않는다.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientCertRecord {
    cert_file: String,
    key_file: String,
    secret: PasswordStorage,
}

impl ClientCertRecord {
    fn from_profile(client: &ClientCertProfile) -> Self {
        Self {
            cert_file: client.cert_file.to_string_lossy().into_owned(),
            key_file: client.key_file.to_string_lossy().into_owned(),
            secret: client.secret,
        }
    }

    /// 손으로 고친 파일의 따옴표 한 쌍은 벗긴다. 빈 경로와 상대 경로는 그대로 읽어 연결할 때 그 연결만 거절한다(#72).
    fn into_profile(self) -> ClientCertProfile {
        ClientCertProfile {
            cert_file: PathBuf::from(clean_path(&self.cert_file)),
            key_file: PathBuf::from(clean_path(&self.key_file)),
            secret: self.secret,
        }
    }
}

/// 네트워크 항목의 프록시 표. 로그인하지 않으면 `user`와 `secret`이 모두 없다.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProxyRecord {
    host: String,
    port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secret: Option<PasswordStorage>,
}

impl ProxyRecord {
    fn from_profile(proxy: &ProxyProfile) -> Self {
        Self {
            host: proxy.host.clone(),
            port: proxy.port,
            user: proxy.login.as_ref().map(|login| login.user.clone()),
            secret: proxy.login.as_ref().map(|login| login.secret),
        }
    }

    fn into_profile(self, number: usize) -> Result<ProxyProfile, LoadError> {
        let login = match (self.user, self.secret) {
            (None, None) => None,
            (Some(user), Some(secret)) => Some(ProxyLoginProfile { user, secret }),
            (Some(_), None) | (None, Some(_)) => {
                return Err(LoadError::Format(tr_format!(
                    "{number}번째 연결: proxy의 user와 secret은 함께 있거나 함께 없어야 합니다",
                    "Connection {number}: proxy must have both user and secret, or neither"
                )));
            }
        };
        Ok(ProxyProfile {
            host: self.host,
            port: self.port,
            login,
        })
    }
}

/// 네트워크 항목의 SSH 터널 표. `key_file`은 `auth = "key"`에서만, 그때는 반드시 둔다. `secret`은 비밀값이 없는
/// `auth = "agent"`(형식 10)에는 두지 않는다.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SshRecord {
    host: String,
    port: u16,
    user: String,
    auth: SshAuthKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secret: Option<PasswordStorage>,
    /// 점프 서버(형식 10). 거칠 순서대로다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    jumps: Vec<JumpRecord>,
}

/// SSH 터널 표의 점프 서버 하나(형식 10). `slot`은 키체인 항목의 이름에 쓰는 번호라 순서와 상관없다. 나머지 칸은
/// [`SshRecord`]와 같다. `flatten`은 모르는 칸을 거르지 못해 쓰지 않는다.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct JumpRecord {
    slot: u8,
    host: String,
    port: u16,
    user: String,
    auth: SshAuthKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secret: Option<PasswordStorage>,
}

/// 인증 방식의 세 칸(`auth`, `key_file`, `secret`).
struct AuthFields {
    auth: SshAuthKind,
    key_file: Option<String>,
    secret: Option<PasswordStorage>,
}

impl AuthFields {
    fn of(server: &SshServerProfile) -> Self {
        Self {
            auth: SshAuthKind::of(&server.auth),
            key_file: match &server.auth {
                SshAuthProfile::KeyFile { path } => Some(path.to_string_lossy().into_owned()),
                SshAuthProfile::Password | SshAuthProfile::Agent => None,
            },
            secret: match server.auth {
                SshAuthProfile::Password | SshAuthProfile::KeyFile { .. } => Some(server.secret),
                SshAuthProfile::Agent => None,
            },
        }
    }

    /// `table`은 오류에 쓸 표의 이름이다.
    fn into_auth(
        self,
        number: usize,
        table: &str,
    ) -> Result<(SshAuthProfile, PasswordStorage), LoadError> {
        // 손으로 고친 파일의 따옴표 한 쌍은 벗긴다(#72). 빈 경로는 그대로 읽어 연결할 때 그 연결만 거절한다. 없는 것으로
        // 보면 키 방식에서 파일 전체를 읽지 못한다.
        let key_file = self.key_file.map(|path| clean_path(&path).to_owned());
        let auth = match (self.auth, key_file) {
            (SshAuthKind::Password, None) => SshAuthProfile::Password,
            (SshAuthKind::Agent, None) => SshAuthProfile::Agent,
            (SshAuthKind::Key, Some(path)) => SshAuthProfile::KeyFile {
                path: PathBuf::from(path),
            },
            (SshAuthKind::Password | SshAuthKind::Agent, Some(_)) | (SshAuthKind::Key, None) => {
                return Err(LoadError::Format(tr_format!(
                    "{number}번째 연결: {table}의 key_file은 auth = \"key\"일 때만 쓰며 그때는 반드시 \
                     있어야 합니다",
                    "Connection {number}: {table} key_file is used only with auth = \"key\", and is \
                     required in that case"
                )));
            }
        };
        match (&auth, self.secret) {
            (SshAuthProfile::Agent, None) => Ok((auth, PasswordStorage::Ask)),
            (SshAuthProfile::Password | SshAuthProfile::KeyFile { .. }, Some(secret)) => {
                Ok((auth, secret))
            }
            (SshAuthProfile::Agent, Some(_)) => Err(LoadError::Format(tr_format!(
                "{number}번째 연결: {table}의 secret은 auth = \"agent\"에 쓸 수 없습니다",
                "Connection {number}: {table} secret cannot be used with auth = \"agent\""
            ))),
            (_, None) => Err(LoadError::Format(tr_format!(
                "{number}번째 연결: {table}의 secret이 없습니다",
                "Connection {number}: {table} secret is missing"
            ))),
        }
    }
}

impl SshRecord {
    fn from_profile(ssh: &SshProfile) -> Self {
        let AuthFields {
            auth,
            key_file,
            secret,
        } = AuthFields::of(&ssh.server);
        Self {
            host: ssh.server.host.clone(),
            port: ssh.server.port,
            user: ssh.server.user.clone(),
            auth,
            key_file,
            secret,
            jumps: ssh.jumps.iter().map(JumpRecord::from_profile).collect(),
        }
    }

    fn into_profile(self, number: usize) -> Result<SshProfile, LoadError> {
        let fields = AuthFields {
            auth: self.auth,
            key_file: self.key_file,
            secret: self.secret,
        };
        let (auth, secret) = fields.into_auth(number, "ssh")?;
        let mut jumps = JumpServers::default();
        for jump in self.jumps {
            let slot = jump.slot;
            if !jumps.push(jump.into_profile(number)?) {
                return Err(LoadError::Format(tr_format!(
                    "{number}번째 연결: ssh.jumps에 slot {slot}이(가) 두 번 나옵니다",
                    "Connection {number}: slot {slot} appears twice in ssh.jumps"
                )));
            }
        }
        Ok(SshProfile {
            server: SshServerProfile {
                host: self.host,
                port: self.port,
                user: self.user,
                auth,
                secret,
            },
            jumps,
        })
    }
}

impl JumpRecord {
    fn from_profile(jump: &JumpProfile) -> Self {
        let AuthFields {
            auth,
            key_file,
            secret,
        } = AuthFields::of(&jump.server);
        Self {
            slot: jump.slot.number(),
            host: jump.server.host.clone(),
            port: jump.server.port,
            user: jump.server.user.clone(),
            auth,
            key_file,
            secret,
        }
    }

    fn into_profile(self, number: usize) -> Result<JumpProfile, LoadError> {
        let slot = JumpSlot::new(self.slot).ok_or_else(|| {
            LoadError::Format(tr_format!(
                "{number}번째 연결: ssh.jumps의 slot은 1~{MAX_JUMPS}입니다",
                "Connection {number}: ssh.jumps slot must be from 1 to {MAX_JUMPS}"
            ))
        })?;
        let fields = AuthFields {
            auth: self.auth,
            key_file: self.key_file,
            secret: self.secret,
        };
        let (auth, secret) = fields.into_auth(number, "ssh.jumps")?;
        Ok(JumpProfile {
            slot,
            server: SshServerProfile {
                host: self.host,
                port: self.port,
                user: self.user,
                auth,
                secret,
            },
        })
    }
}

impl ProfileRecord {
    fn from_profile(profile: &ConnectionProfile, folder: Option<FolderId>) -> Self {
        let mut record = Self {
            id: profile.id,
            name: profile.name.clone(),
            driver: profile.driver.clone(),
            host: None,
            port: None,
            login: None,
            user: None,
            database: None,
            password: None,
            tls: None,
            tls_ca_file: None,
            path: None,
            access: profile.access.into(),
            tag: profile.tag,
            commit: profile.commit.into(),
            folder,
            ssh: profile.ssh().map(SshRecord::from_profile),
            client_cert: profile.client_cert().map(ClientCertRecord::from_profile),
            proxy: profile.proxy().map(ProxyRecord::from_profile),
        };
        match &profile.target {
            ProfileTarget::Network(network) => {
                record.tls_ca_file = match &network.tls {
                    TlsMode::VerifyCa { ca_file }
                    | TlsMode::VerifyFull {
                        ca_file: Some(ca_file),
                    } => Some(ca_file.to_string_lossy().into_owned()),
                    TlsMode::Disable
                    | TlsMode::Prefer
                    | TlsMode::Require
                    | TlsMode::VerifyFull { ca_file: None } => None,
                };
                record.host = Some(network.host.clone());
                record.port = Some(network.port);
                match network.login {
                    LoginMethod::Password => {
                        record.user = Some(network.user.clone());
                        record.password = Some(network.password);
                    }
                    LoginMethod::WindowsAccount => record.login = Some(LoginValue::Windows),
                }
                record.database = Some(network.database.clone());
                record.tls = Some(TlsKind::of(&network.tls));
            }
            ProfileTarget::File { path } => {
                record.path = Some(path.to_string_lossy().into_owned());
            }
        }
        record
    }

    /// `number`는 파일 안에서 몇 번째 연결인지(1부터)다. 오류 문구에 쓴다.
    fn into_profile(self, number: usize) -> Result<ConnectionProfile, LoadError> {
        let format = |text: &str| {
            LoadError::Format(tr_format!(
                "{number}번째 연결: {text}",
                "Connection {number}: {text}"
            ))
        };
        let target = if let Some(path) = self.path {
            let network_fields = self.host.is_some()
                || self.port.is_some()
                || self.login.is_some()
                || self.user.is_some()
                || self.database.is_some()
                || self.password.is_some()
                || self.tls.is_some()
                || self.tls_ca_file.is_some()
                || self.ssh.is_some()
                || self.client_cert.is_some()
                || self.proxy.is_some();
            if network_fields {
                return Err(format(tr!(
                    "path와 host를 함께 쓸 수 없습니다(파일 항목에는 host, port, login, user, \
                     database, password, tls, ssh, client_cert, proxy가 없습니다)",
                    "path and host cannot be used together (file entries have no host, port, \
                     login, user, database, password, tls, ssh, client_cert or proxy)"
                )));
            }
            ProfileTarget::File {
                path: PathBuf::from(clean_path(&path)),
            }
        } else {
            let missing =
                |field: &str| format(&tr_format!("{field} 항목이 없습니다", "{field} is missing"));
            let ssh = (self.ssh.map(|ssh| ssh.into_profile(number).map(Box::new))).transpose()?;
            let proxy = (self
                .proxy
                .map(|proxy| proxy.into_profile(number).map(Box::new)))
            .transpose()?;
            let host = self.host.ok_or_else(|| missing("host"))?;
            if proxy.is_some() && host.starts_with('/') {
                return Err(format(tr!(
                    "소켓 경로(host)와 proxy를 함께 쓸 수 없습니다",
                    "A socket path (host) and proxy cannot be used together"
                )));
            }
            if ssh.is_some() && host.starts_with('/') {
                return Err(format(tr!(
                    "소켓 경로(host)와 ssh를 함께 쓸 수 없습니다",
                    "A socket path (host) and ssh cannot be used together"
                )));
            }
            if self.client_cert.is_some() && self.tls == Some(TlsKind::Disable) {
                return Err(format(tr!(
                    "tls = \"disable\"에는 client_cert를 쓸 수 없습니다",
                    "client_cert cannot be used with tls = \"disable\""
                )));
            }
            let (login, user, password) = match self.login {
                None => (
                    LoginMethod::Password,
                    self.user.ok_or_else(|| missing("user"))?,
                    self.password.ok_or_else(|| missing("password"))?,
                ),
                Some(LoginValue::Windows) if self.user.is_some() || self.password.is_some() => {
                    return Err(format(tr!(
                        "login = \"windows\"에는 user와 password를 쓸 수 없습니다",
                        "user and password cannot be used with login = \"windows\""
                    )));
                }
                Some(LoginValue::Windows) => (
                    LoginMethod::WindowsAccount,
                    String::new(),
                    PasswordStorage::Ask,
                ),
            };
            ProfileTarget::Network(NetworkProfile {
                login,
                user,
                password,
                tls: network_tls(
                    self.tls.ok_or_else(|| missing("tls"))?,
                    self.tls_ca_file.as_deref(),
                    number,
                )?,
                client_cert: (self.client_cert).map(|client| Box::new(client.into_profile())),
                host,
                ssh,
                proxy,
                port: self.port.ok_or_else(|| missing("port"))?,
                database: self.database.ok_or_else(|| missing("database"))?,
            })
        };
        Ok(ConnectionProfile {
            id: self.id,
            name: self.name,
            driver: self.driver,
            target,
            access: self.access.into(),
            tag: self.tag,
            commit: self.commit.into(),
        })
    }
}

/// 네트워크 항목의 TLS 모드. CA 파일은 검증 모드에서만 받는다. libpq는 `require`에 루트 인증서가 있으면 CA를
/// 검증하는데, 이 앱에서 그 조합을 받으면 사용자는 검증된다고 믿지만 실제로는 검증하지 않는다.
fn network_tls(kind: TlsKind, ca_file: Option<&str>, number: usize) -> Result<TlsMode, LoadError> {
    // 손으로 고친 파일의 따옴표 한 쌍은 벗기고, 빈 경로(`tls_ca_file = ""`)는 없는 것으로 본다(#72).
    let ca_file = ca_file
        .map(clean_path)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    match (kind, ca_file) {
        (TlsKind::Disable, None) => Ok(TlsMode::Disable),
        (TlsKind::Prefer, None) => Ok(TlsMode::Prefer),
        (TlsKind::Require, None) => Ok(TlsMode::Require),
        (TlsKind::VerifyCa, Some(ca_file)) => Ok(TlsMode::VerifyCa { ca_file }),
        (TlsKind::VerifyCa, None) => Err(LoadError::Format(tr_format!(
            "{number}번째 연결: tls = \"verify-ca\"에는 tls_ca_file이 있어야 합니다",
            "Connection {number}: tls = \"verify-ca\" requires tls_ca_file"
        ))),
        (TlsKind::VerifyFull, ca_file) => Ok(TlsMode::VerifyFull { ca_file }),
        (TlsKind::Disable | TlsKind::Prefer | TlsKind::Require, Some(_)) => {
            Err(LoadError::Format(tr_format!(
                "{number}번째 연결: tls_ca_file은 tls가 verify-ca, verify-full일 때만 씁니다",
                "Connection {number}: tls_ca_file is used only when tls is verify-ca or verify-full"
            )))
        }
    }
}

/// OS 설정 폴더 아래 이 앱의 폴더. Windows에서는 `%APPDATA%\DA-DB`다.
#[must_use]
pub fn default_config_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join(APP_DIR))
}

/// 연결 목록 파일 내용을 읽는다.
///
/// # Errors
///
/// 문법 오류, 버전이 없거나 이 앱보다 높음, 모르는 칸, 겹치는 id, 폴더 나무 오류(없는 폴더, 순환)이면
/// [`LoadError`].
pub fn parse_connections(text: &str) -> Result<ConnectionList, LoadError> {
    // 오류 문구는 화면에 그대로 보인다. `Display`는 틀린 줄의 원문을 함께 보여 주므로, 사용자가 칸에
    // 직접 쓴 비밀번호가 나올 수 있다. 원문 없이 설명과 줄 번호만 쓴다.
    let mut table: toml::Table = toml::from_str(text).map_err(|err: toml::de::Error| {
        let line = err
            .span()
            .map(|span| text[..span.start.min(text.len())].matches('\n').count() + 1);
        LoadError::Syntax(match line {
            Some(line) => tr_format!("{}번째 줄: {}", "Line {}: {}", line, err.message().trim()),
            None => err.message().trim().to_owned(),
        })
    })?;
    let version = match table.get("version") {
        None => {
            return Err(LoadError::Format(
                tr!("version이 없습니다", "version is missing").into(),
            ));
        }
        Some(toml::Value::Integer(found)) if *found > i64::from(FORMAT_VERSION) => {
            return Err(LoadError::NewerVersion { found: *found });
        }
        Some(toml::Value::Integer(found)) if *found < 1 => {
            return Err(LoadError::Format(tr_format!(
                "version은 1 이상이어야 합니다: {found}",
                "version must be 1 or higher: {found}"
            )));
        }
        Some(toml::Value::Integer(found)) => *found,
        Some(_) => {
            return Err(LoadError::Format(
                tr!("version은 정수여야 합니다", "version must be an integer").into(),
            ));
        }
    };
    check_secret_fields(&table)?;
    if version < 5 {
        refuse_field(&table, version, "ssh")?;
    }
    if version < 7 {
        refuse_folders(&table, version)?;
    }
    if version < 8 {
        refuse_field(&table, version, "login")?;
    }
    if version < 9 {
        refuse_field(&table, version, "client_cert")?;
    }
    if version < 10 {
        refuse_ssh_additions(&table, version)?;
    }
    if version < 11 {
        refuse_field(&table, version, "proxy")?;
    }
    if version == 1 {
        upgrade_v1(&mut table)?;
    }
    if version <= 2 {
        upgrade_v2(&mut table)?;
    }
    if version <= 5 {
        upgrade_v5(&mut table, version)?;
    }
    let file: ConnectionsFile = toml::Value::Table(table)
        .try_into()
        .map_err(|err: toml::de::Error| LoadError::Format(err.to_string()))?;
    let entries = file
        .connections
        .into_iter()
        .zip(1..)
        .map(|(record, number)| {
            let folder = record.folder;
            record.into_profile(number).map(|profile| (profile, folder))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut seen = HashSet::new();
    if let Some((profile, _)) = entries.iter().find(|(p, _)| !seen.insert(p.id)) {
        return Err(LoadError::Format(tr_format!(
            "id {}가 두 번 나옵니다",
            "id {} appears twice",
            profile.id
        )));
    }
    let folders = file
        .folders
        .into_iter()
        .map(FolderRecord::into_folder)
        .collect();
    ConnectionList::from_parts(entries, folders).map_err(LoadError::Format)
}

/// 형식 1을 형식 2로 바꾼다. 형식 1의 연결은 TLS 없이 만들어졌으므로 `tls = "disable"`을 넣는다. 형식을
/// 올리면서 연결 동작이 바뀌지 않게 한다.
///
/// 형식 1에 TLS 칸이 이미 있으면 손으로 잘못 고친 파일이라 읽지 않는다.
fn upgrade_v1(table: &mut toml::Table) -> Result<(), LoadError> {
    let Some(toml::Value::Array(connections)) = table.get_mut("connections") else {
        return Ok(());
    };
    for (connection, number) in connections.iter_mut().zip(1..) {
        // 표가 아닌 값은 구조체로 읽을 때 형식 오류가 된다.
        let Some(connection) = connection.as_table_mut() else {
            continue;
        };
        if connection.contains_key("tls") || connection.contains_key("tls_ca_file") {
            return Err(LoadError::Format(tr_format!(
                "{number}번째 연결: version 1 파일에는 tls 항목이 없습니다",
                "Connection {number}: a version 1 file has no tls entry"
            )));
        }
        connection.insert("tls".into(), toml::Value::String("disable".into()));
    }
    Ok(())
}

/// 형식 2를 형식 3으로 바꾼다. 형식 2의 연결은 읽기 전용과 표시 없이 만들어졌으므로
/// `access = "read-write"`, `tag = "none"`을 넣는다. 형식을 올리면서 연결 동작이 바뀌지 않게 한다.
///
/// 형식 2에 이 칸이 이미 있으면 손으로 잘못 고친 파일이라 읽지 않는다.
fn upgrade_v2(table: &mut toml::Table) -> Result<(), LoadError> {
    let Some(toml::Value::Array(connections)) = table.get_mut("connections") else {
        return Ok(());
    };
    for (connection, number) in connections.iter_mut().zip(1..) {
        // 표가 아닌 값은 구조체로 읽을 때 형식 오류가 된다.
        let Some(connection) = connection.as_table_mut() else {
            continue;
        };
        if connection.contains_key("access") || connection.contains_key("tag") {
            return Err(LoadError::Format(tr_format!(
                "{number}번째 연결: version 2 파일에는 access, tag 항목이 없습니다",
                "Connection {number}: a version 2 file has no access or tag entry"
            )));
        }
        connection.insert("access".into(), toml::Value::String("read-write".into()));
        connection.insert("tag".into(), toml::Value::String("none".into()));
    }
    Ok(())
}

/// 형식 5 이하를 형식 6으로 바꾼다. 그 연결은 자동 커밋으로 만들어졌으므로 `commit = "auto"`를 넣는다. 형식을 올리면서
/// 연결 동작이 바뀌지 않게 한다.
///
/// 형식 5 이하에 이 칸이 이미 있으면 손으로 잘못 고친 파일이라 읽지 않는다.
fn upgrade_v5(table: &mut toml::Table, version: i64) -> Result<(), LoadError> {
    let Some(toml::Value::Array(connections)) = table.get_mut("connections") else {
        return Ok(());
    };
    for (connection, number) in connections.iter_mut().zip(1..) {
        // 표가 아닌 값은 구조체로 읽을 때 형식 오류가 된다.
        let Some(connection) = connection.as_table_mut() else {
            continue;
        };
        if connection.contains_key("commit") {
            return Err(LoadError::Format(tr_format!(
                "{number}번째 연결: version {version} 파일에는 commit 항목이 없습니다",
                "Connection {number}: a version {version} file has no commit entry"
            )));
        }
        connection.insert("commit".into(), toml::Value::String("auto".into()));
    }
    Ok(())
}

/// 비밀값을 두는 곳을 적는 칸(`password`, `ssh`와 그 점프 서버와 `client_cert`와 `proxy`의 `secret`)은 저장 방식(`"keychain"`, `"ask"`)만 받는다. 다른
/// 값이면 그 값을 담지 않은 문구로 거른다. 사용자가 비밀번호를 직접 써 넣은 경우 serde 오류("unknown variant
/// `…`")가 그 값을 화면에 보이기 때문이다.
fn check_secret_fields(table: &toml::Table) -> Result<(), LoadError> {
    let Some(toml::Value::Array(connections)) = table.get("connections") else {
        return Ok(());
    };
    for (index, connection) in connections.iter().enumerate() {
        let connection = connection.as_table();
        let secret_of = |table: &str| connection?.get(table)?.as_table()?.get("secret");
        let jumps = ssh_jumps(connection).iter().map(|jump| {
            let label = tr!("ssh.jumps의 secret", "ssh.jumps secret");
            (label, jump.get("secret"))
        });
        let fields = [
            ("password", connection.and_then(|c| c.get("password"))),
            (tr!("ssh의 secret", "ssh secret"), secret_of("ssh")),
            (
                tr!("client_cert의 secret", "client_cert secret"),
                secret_of("client_cert"),
            ),
            (tr!("proxy의 secret", "proxy secret"), secret_of("proxy")),
        ];
        for (field, value) in fields.into_iter().chain(jumps) {
            let valid = match value {
                None => true,
                Some(toml::Value::String(value)) => value == "keychain" || value == "ask",
                Some(_) => false,
            };
            if !valid {
                return Err(LoadError::Format(tr_format!(
                    "{}번째 연결의 {field}은(는) \"keychain\" 또는 \"ask\"만 씁니다. 비밀번호 \
                     자체는 이 파일에 두지 않습니다",
                    "Connection {}: {field} accepts only \"keychain\" or \"ask\". Passwords \
                     themselves are not kept in this file",
                    index + 1
                )));
            }
        }
    }
    Ok(())
}

/// 형식 `version`에 없던 칸(`field`)이 연결에 있으면 손으로 잘못 고친 파일이라 읽지 않는다. 그 칸(터널, 폴더, 로그인
/// 방법, 클라이언트 인증서, 프록시)을 무시하고 연결하거나, 다시 저장하며 지우는 일을 막는다.
fn refuse_field(table: &toml::Table, version: i64, field: &str) -> Result<(), LoadError> {
    let Some(toml::Value::Array(connections)) = table.get("connections") else {
        return Ok(());
    };
    match connections
        .iter()
        .position(|connection| connection.get(field).is_some())
    {
        Some(index) => Err(LoadError::Format(tr_format!(
            "{}번째 연결: version {version} 파일에는 {field} 항목이 없습니다",
            "Connection {}: a version {version} file has no {field} entry",
            index + 1
        ))),
        None => Ok(()),
    }
}

/// 연결 표의 점프 서버들. 없거나 배열이 아니면 비었다.
fn ssh_jumps(connection: Option<&toml::Table>) -> &[toml::Value] {
    connection
        .and_then(|connection| connection.get("ssh")?.get("jumps")?.as_array())
        .map_or(&[], Vec::as_slice)
}

/// 형식 10보다 앞의 파일에 점프 서버나 에이전트 인증이 있으면 읽지 않는다([`refuse_field`]).
fn refuse_ssh_additions(table: &toml::Table, version: i64) -> Result<(), LoadError> {
    let Some(toml::Value::Array(connections)) = table.get("connections") else {
        return Ok(());
    };
    for (connection, number) in connections.iter().zip(1..) {
        let Some(ssh) = connection.get("ssh") else {
            continue;
        };
        let agent = ssh.get("auth").and_then(toml::Value::as_str) == Some("agent");
        let found = if ssh.get("jumps").is_some() {
            "jumps"
        } else if agent {
            "auth = \"agent\""
        } else {
            continue;
        };
        return Err(LoadError::Format(tr_format!(
            "{number}번째 연결: version {version} 파일의 ssh에는 {found}을(를) 쓸 수 없습니다",
            "Connection {number}: {found} cannot be used in ssh in a version {version} file"
        )));
    }
    Ok(())
}

/// 형식 7보다 앞의 파일에 폴더가 있으면 읽지 않는다([`refuse_field`]).
fn refuse_folders(table: &toml::Table, version: i64) -> Result<(), LoadError> {
    if table.contains_key("folders") {
        return Err(LoadError::Format(tr_format!(
            "version {version} 파일에는 folders 표가 없습니다",
            "A version {version} file has no folders table"
        )));
    }
    refuse_field(table, version, "folder")
}

/// 연결 목록을 파일 내용으로 만든다.
///
/// # Panics
///
/// 패닉하지 않는다. 파일 한 줄은 문자열, 정수, 열거형만 담아 TOML로 바꾸는 일이 실패하지 않는다.
#[must_use]
pub fn render_connections(list: &ConnectionList) -> String {
    let body = toml::to_string(&ConnectionsFileOut {
        version: FORMAT_VERSION,
        folders: list
            .folders()
            .iter()
            .map(FolderRecord::from_folder)
            .collect(),
        connections: list
            .connections()
            .iter()
            .map(|profile| ProfileRecord::from_profile(profile, list.folder_of(profile.id)))
            .collect(),
    })
    .expect("연결 목록은 문자열, 정수, 열거형만 담아 늘 TOML로 바꿀 수 있다");
    format!("{NOTICE}\n{body}")
}

/// `dir`의 연결 목록을 읽는다. 파일이 없으면 빈 목록이다.
///
/// # Errors
///
/// 파일을 읽지 못하거나 [`parse_connections`]가 실패하면 [`LoadError`].
pub fn load_connections(dir: &Path) -> Result<ConnectionList, LoadError> {
    StoredConnections::load(dir.to_owned()).map(|(_, list)| list)
}

/// `dir`에 연결 목록을 저장한다. 폴더가 없으면 만든다.
///
/// 같은 폴더의 임시 파일에 다 쓴 뒤 이름을 바꾼다. 쓰다가 실패하거나 앱이 죽어도 이전 파일이 남는다.
///
/// # Errors
///
/// 폴더를 만들거나 파일을 쓰거나 이름을 바꾸지 못하면 [`SaveError`].
pub fn save_connections(dir: &Path, list: &ConnectionList) -> Result<(), SaveError> {
    write_connections(dir, render_connections(list).as_bytes())
}

/// `bytes`를 `dir`의 연결 목록 파일로 쓴다. 폴더가 없으면 만든다.
fn write_connections(dir: &Path, bytes: &[u8]) -> Result<(), SaveError> {
    fs::create_dir_all(dir).map_err(SaveError::Io)?;
    let temp = temp_path(dir);
    let result =
        write_synced(&temp, bytes).and_then(|()| fs::rename(&temp, dir.join(CONNECTIONS_FILE)));
    if result.is_err() {
        // 남은 임시 파일만 치운다. 실패해도 원래 에러를 알린다.
        let _ = fs::remove_file(&temp);
    }
    result.map_err(SaveError::Io)
}

/// 연결 목록 파일과, 이 앱이 마지막으로 읽거나 쓴 그 내용(#72).
///
/// 저장하기 전에 지금 파일과 견주어, 다른 곳(같은 파일을 쓰는 다른 앱, 편집기)에서 고친 파일을 덮어쓰지
/// 않는다. 견주는 것은 내용 전체다(수정 시각은 같은 초에 두 번 쓰면 같다). 견준 뒤 이름을 바꾸기 전의 짧은
/// 틈에 다른 앱이 쓴 것은 막지 못한다.
pub struct StoredConnections {
    dir: PathBuf,
    /// 마지막으로 읽거나 쓴 내용. 파일이 없었으면 `None`이다.
    known: Option<Vec<u8>>,
}

/// 내용은 보이지 않는다. 사용자가 `password` 칸에 비밀번호를 직접 쓴 파일일 수 있다.
impl std::fmt::Debug for StoredConnections {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredConnections")
            .field("dir", &self.dir)
            .field("known_bytes", &self.known.as_ref().map(Vec::len))
            .finish()
    }
}

impl StoredConnections {
    /// `dir`의 연결 목록을 읽는다. 파일이 없으면 빈 목록이다.
    ///
    /// # Errors
    ///
    /// 파일을 읽지 못하거나 [`parse_connections`]가 실패하면 [`LoadError`].
    pub fn load(dir: PathBuf) -> Result<(Self, ConnectionList), LoadError> {
        let known = read_if_exists(&dir.join(CONNECTIONS_FILE)).map_err(LoadError::Io)?;
        let list = match &known {
            Some(bytes) => {
                let text = std::str::from_utf8(bytes).map_err(|err| {
                    LoadError::Io(io::Error::new(io::ErrorKind::InvalidData, err))
                })?;
                parse_connections(text)?
            }
            None => ConnectionList::default(),
        };
        Ok((Self { dir, known }, list))
    }

    /// 목록을 저장한다. 읽거나 쓴 뒤 파일이 바뀌었으면 쓰지 않는다.
    ///
    /// # Errors
    ///
    /// 파일이 바뀌었으면 [`SaveError::Changed`], 읽거나 쓰지 못하면 [`SaveError::Io`]. 어느 쪽이든 기억한 내용은
    /// 그대로다.
    pub fn save(&mut self, list: &ConnectionList) -> Result<(), SaveError> {
        let now = read_if_exists(&self.dir.join(CONNECTIONS_FILE)).map_err(SaveError::Io)?;
        if now != self.known {
            return Err(SaveError::Changed);
        }
        let text = render_connections(list);
        write_connections(&self.dir, text.as_bytes())?;
        self.known = Some(text.into_bytes());
        Ok(())
    }
}

/// 파일 내용. 파일이 없으면 `None`이다.
fn read_if_exists(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

pub(crate) fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// 저장할 때 먼저 쓰는 임시 파일. 앱을 둘 띄워도 겹치지 않게 프로세스 id를 붙인다.
pub(crate) fn temp_path(dir: &Path) -> PathBuf {
    dir.join(format!("{CONNECTIONS_FILE}.{}.tmp", std::process::id()))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{
        CONNECTIONS_FILE, FORMAT_VERSION, LoadError, SaveError, StoredConnections,
        load_connections, parse_connections, render_connections, save_connections, temp_path,
    };
    use crate::client_cert::ClientCertProfile;
    use crate::folder::{ConnectionFolder, ConnectionList, FolderId};
    use crate::proxy::{ProxyLoginProfile, ProxyProfile};
    use std::path::PathBuf;

    use dadb_core::{AccessMode, CommitMode, LoginMethod, TlsMode};

    use crate::profile::{
        ConnectionId, ConnectionProfile, ConnectionTag, NetworkProfile, PasswordStorage,
        ProfileTarget,
    };
    use crate::ssh::{JumpServers, SshAuthProfile, SshProfile, SshServerProfile};

    // 폴더를 보지 않는 테스트는 연결만 다룬다(폴더 없는 목록).
    fn parse_profiles(text: &str) -> Result<Vec<ConnectionProfile>, LoadError> {
        parse_connections(text).map(ConnectionList::into_connections)
    }

    fn render_profiles(profiles: &[ConnectionProfile]) -> String {
        render_connections(&list_of(profiles))
    }

    fn load_profiles(dir: &std::path::Path) -> Result<Vec<ConnectionProfile>, LoadError> {
        load_connections(dir).map(ConnectionList::into_connections)
    }

    fn save_profiles(
        dir: &std::path::Path,
        profiles: &[ConnectionProfile],
    ) -> Result<(), SaveError> {
        save_connections(dir, &list_of(profiles))
    }

    fn list_of(profiles: &[ConnectionProfile]) -> ConnectionList {
        ConnectionList::new(profiles.to_vec())
    }

    fn profile(id: u64, name: &str, password: PasswordStorage) -> ConnectionProfile {
        ConnectionProfile {
            id: ConnectionId(id),
            name: name.into(),
            driver: "postgres".into(),
            target: ProfileTarget::Network(NetworkProfile {
                host: "localhost".into(),
                port: 5432,
                login: LoginMethod::Password,
                user: "postgres".into(),
                database: "postgres".into(),
                password,
                tls: TlsMode::Disable,
                client_cert: None,
                proxy: None,
                ssh: None,
            }),
            access: AccessMode::ReadWrite,
            tag: ConnectionTag::Untagged,
            commit: dadb_core::CommitMode::Auto,
        }
    }

    fn with_tls(mut profile: ConnectionProfile, tls: TlsMode) -> ConnectionProfile {
        if let ProfileTarget::Network(network) = &mut profile.target {
            network.tls = tls;
        }
        profile
    }

    fn tls_of(profile: &ConnectionProfile) -> TlsMode {
        profile
            .network()
            .expect("네트워크 항목이어야 한다")
            .tls
            .clone()
    }

    fn file_profile(id: u64, path: &str) -> ConnectionProfile {
        ConnectionProfile {
            id: ConnectionId(id),
            name: "로컬 파일".into(),
            driver: "sqlite".into(),
            target: ProfileTarget::File { path: path.into() },
            access: AccessMode::ReadOnly,
            tag: ConnectionTag::Untagged,
            commit: dadb_core::CommitMode::Auto,
        }
    }

    fn two_profiles() -> Vec<ConnectionProfile> {
        vec![
            profile(
                1_764_000_000_000_000_001,
                r#"운영 "PG" \ 1"#,
                PasswordStorage::Keychain,
            ),
            profile(2, "스테이징", PasswordStorage::Ask),
        ]
    }

    const ONE_PROFILE: &str = r#"version = 1

[[connections]]
id = "7"
name = "로컬 PG"
driver = "postgres"
host = "localhost"
port = 5432
user = "postgres"
database = "postgres"
password = "keychain"
"#;

    /// 형식 2의 연결 하나. `{tls}` 자리에 TLS 칸 줄을 넣는다.
    const ONE_PROFILE_V2: &str = r#"version = 2

[[connections]]
id = "7"
name = "로컬 PG"
driver = "postgres"
host = "localhost"
port = 5432
user = "postgres"
database = "postgres"
password = "keychain"
{tls}
"#;

    fn v2_with(tls_lines: &str) -> String {
        ONE_PROFILE_V2.replace("{tls}", tls_lines)
    }

    /// 형식 3의 연결 하나. `{safety}` 자리에 `access`, `tag` 줄을 넣는다.
    const ONE_PROFILE_V3: &str = r#"version = 3

[[connections]]
id = "7"
name = "로컬 PG"
driver = "postgres"
host = "localhost"
port = 5432
user = "postgres"
database = "postgres"
password = "keychain"
tls = "disable"
{safety}
"#;

    fn v3_with(safety_lines: &str) -> String {
        ONE_PROFILE_V3.replace("{safety}", safety_lines)
    }

    #[test]
    fn round_trip_keeps_access_and_tag() {
        let combinations = [
            (AccessMode::ReadWrite, ConnectionTag::Untagged),
            (AccessMode::ReadWrite, ConnectionTag::Production),
            (AccessMode::ReadOnly, ConnectionTag::Untagged),
            (AccessMode::ReadOnly, ConnectionTag::Production),
        ];
        let profiles: Vec<ConnectionProfile> = combinations
            .into_iter()
            .zip(1..)
            .map(|((access, tag), id)| ConnectionProfile {
                access,
                tag,
                ..profile(id, "연결", PasswordStorage::Ask)
            })
            .collect();

        let text = render_profiles(&profiles);
        let parsed = parse_profiles(&text).unwrap();

        assert_eq!(parsed, profiles);
        assert!(text.contains(r#"access = "read-only""#), "{text}");
        assert!(text.contains(r#"tag = "production""#), "{text}");
    }

    #[test]
    fn version_2_file_becomes_read_write_untagged() {
        let parsed = parse_profiles(&v2_with("tls = \"disable\"")).unwrap();

        assert_eq!(
            (parsed[0].access, parsed[0].tag),
            (AccessMode::ReadWrite, ConnectionTag::Untagged)
        );
        let text = render_profiles(&parsed);
        assert!(text.contains("version = 11"), "{text}");
        assert!(text.contains(r#"access = "read-write""#), "{text}");
        assert!(text.contains(r#"tag = "none""#), "{text}");
    }

    #[test]
    fn version_1_file_becomes_current_version() {
        let parsed = parse_profiles(ONE_PROFILE).unwrap();

        assert_eq!(
            (tls_of(&parsed[0]), parsed[0].access, parsed[0].tag),
            (
                TlsMode::Disable,
                AccessMode::ReadWrite,
                ConnectionTag::Untagged
            )
        );
    }

    #[test]
    fn version_3_file_is_read() {
        let parsed =
            parse_profiles(&v3_with("access = \"read-only\"\ntag = \"production\"")).unwrap();

        assert_eq!(
            (parsed[0].access, parsed[0].tag),
            (AccessMode::ReadOnly, ConnectionTag::Production)
        );
    }

    #[test]
    fn missing_or_unknown_access_or_tag_is_refused() {
        for lines in [
            // 빠진 칸을 기본값으로 채우면 손으로 고친 파일이 조용히 쓰기 가능이 된다.
            "tag = \"none\"",
            "access = \"read-only\"",
            "access = \"rw\"\ntag = \"none\"",
            "access = \"read-only\"\ntag = \"staging\"",
        ] {
            let err = parse_profiles(&v3_with(lines)).unwrap_err();

            assert!(matches!(err, LoadError::Format(_)), "{lines:?}: {err:?}");
        }
    }

    /// 커밋 방식(형식 6, #63)은 읽고 쓴 뒤에도 같다.
    #[test]
    fn round_trip_keeps_commit_mode() {
        let profiles = vec![
            ConnectionProfile {
                commit: CommitMode::Manual,
                ..profile(1, "수동", PasswordStorage::Ask)
            },
            profile(2, "자동", PasswordStorage::Ask),
        ];

        let text = render_profiles(&profiles);

        assert_eq!(parse_profiles(&text).unwrap(), profiles);
        assert!(text.contains(r#"commit = "manual""#), "{text}");
        assert!(text.contains(r#"commit = "auto""#), "{text}");
    }

    /// 형식 5 이하의 연결은 자동 커밋이다. 형식 5에 `commit` 칸이 있으면 손으로 고친 파일이라 읽지 않는다.
    #[test]
    fn version_5_file_is_auto_commit() {
        let current = render_profiles(&[profile(1, "연결", PasswordStorage::Ask)]);
        let v5 = current
            .replace("version = 11", "version = 5")
            .replace("commit = \"auto\"\n", "");

        let parsed = parse_profiles(&v5).unwrap();

        assert_eq!(parsed[0].commit, CommitMode::Auto);
        let with_field = current.replace("version = 11", "version = 5");
        let err = parse_profiles(&with_field).unwrap_err();
        assert!(matches!(err, LoadError::Format(_)), "{err:?}");
    }
    #[test]
    fn version_2_with_access_field_is_refused() {
        for lines in [
            "tls = \"disable\"\naccess = \"read-only\"",
            "tls = \"disable\"\ntag = \"production\"",
        ] {
            let err = parse_profiles(&v2_with(lines)).unwrap_err();

            assert!(matches!(err, LoadError::Format(_)), "{lines:?}: {err:?}");
        }
    }

    #[test]
    fn round_trip_keeps_tls_fields() {
        let ca_file = PathBuf::from(r#"C:\인증서 폴더\ca "1".pem"#);
        let modes = [
            TlsMode::Disable,
            TlsMode::Prefer,
            TlsMode::Require,
            TlsMode::VerifyCa {
                ca_file: ca_file.clone(),
            },
            TlsMode::VerifyFull { ca_file: None },
            TlsMode::VerifyFull {
                ca_file: Some(ca_file),
            },
        ];
        let profiles: Vec<ConnectionProfile> = modes
            .into_iter()
            .zip(1..)
            .map(|(tls, id)| with_tls(profile(id, "연결", PasswordStorage::Ask), tls))
            .collect();

        let parsed = parse_profiles(&render_profiles(&profiles)).unwrap();

        assert_eq!(parsed, profiles);
    }

    #[test]
    fn version_1_file_becomes_disable() {
        let parsed = parse_profiles(ONE_PROFILE).unwrap();

        assert_eq!(tls_of(&parsed[0]), TlsMode::Disable);
        let text = render_profiles(&parsed);
        assert!(text.contains("version = 11"), "{text}");
        assert!(text.contains(r#"tls = "disable""#), "{text}");
        assert!(!text.contains("tls_ca_file"), "{text}");
    }

    #[test]
    fn version_2_file_is_read() {
        let parsed = parse_profiles(&v2_with(
            "tls = \"verify-full\"\ntls_ca_file = 'C:\\certs\\rds-ca.pem'",
        ))
        .unwrap();

        assert_eq!(
            tls_of(&parsed[0]),
            TlsMode::VerifyFull {
                ca_file: Some(PathBuf::from(r"C:\certs\rds-ca.pem"))
            }
        );
    }

    /// 손으로 고친 빈 CA 경로는 없는 것으로 읽는다(#72 19-2). "CA만 검증"이면 지금처럼 CA 파일이 있어야 한다.
    #[test]
    fn empty_ca_file_is_none() {
        let parsed = parse_profiles(&v2_with("tls = \"verify-full\"\ntls_ca_file = \"\"")).unwrap();
        assert_eq!(tls_of(&parsed[0]), TlsMode::VerifyFull { ca_file: None });

        let err =
            parse_profiles(&v2_with("tls = \"verify-ca\"\ntls_ca_file = \"  \"")).unwrap_err();
        assert!(err.to_string().contains("verify-ca"), "{err}");
    }

    /// 손으로 고친 경로의 따옴표 한 쌍을 벗겨 읽는다(#72 29-6). 앞의 `~`는 그대로 둔다.
    #[test]
    fn quoted_paths_in_file_are_cleaned() {
        let parsed = parse_profiles(&v2_with(
            "tls = \"verify-full\"\ntls_ca_file = '\"C:\\certs\\ca 1.pem\"'",
        ))
        .unwrap();
        assert_eq!(
            tls_of(&parsed[0]),
            TlsMode::VerifyFull {
                ca_file: Some(PathBuf::from(r"C:\certs\ca 1.pem"))
            }
        );

        let parsed = parse_profiles(&v5_with(
            "auth = \"key\"\nkey_file = \" '~/.ssh/id_ed25519' \"\nsecret = \"keychain\"",
        ))
        .unwrap();
        assert_eq!(
            parsed[0].ssh().unwrap().server.auth,
            SshAuthProfile::KeyFile {
                path: PathBuf::from("~/.ssh/id_ed25519")
            }
        );

        let parsed = parse_profiles(
            &ONE_FILE_V4
                .replace(r"path = 'C:\data\app.db'", r#"path = '"C:\data\app.db"'"#)
                .replace("{extra}", ""),
        )
        .unwrap();
        assert_eq!(parsed, vec![file_profile(9, r"C:\data\app.db")]);
    }

    /// 손으로 비운 키 파일 칸은 그 연결만 연결할 때 거절한다. 파일 전체를 읽지 못하게 하지 않는다.
    #[test]
    fn empty_key_file_keeps_file_readable() {
        for key_file in ["key_file = \"\"", "key_file = '\"\"'"] {
            let parsed = parse_profiles(&v5_with(&format!(
                "auth = \"key\"\n{key_file}\nsecret = \"keychain\""
            )))
            .unwrap();

            assert_eq!(
                parsed[0].ssh().unwrap().server.auth,
                SshAuthProfile::KeyFile {
                    path: PathBuf::new()
                },
                "{key_file}"
            );
            let err = parsed[0].with_home(None).unwrap_err();
            assert_eq!(err.field, crate::PathField::KeyFile, "{key_file}");
        }
    }

    #[test]
    fn bad_tls_fields_are_refused() {
        for lines in [
            // 빠진 칸을 기본값으로 채우면 손으로 고친 파일이 조용히 평문이 된다.
            "",
            "tls = \"on\"",
            // libpq는 이 조합에서 CA를 검증하지만 이 앱은 검증하지 않는다. 받지 않는다.
            "tls = \"require\"\ntls_ca_file = 'C:\\ca.pem'",
            "tls = \"prefer\"\ntls_ca_file = 'C:\\ca.pem'",
            "tls = \"verify-ca\"",
        ] {
            let err = parse_profiles(&v2_with(lines)).unwrap_err();

            assert!(matches!(err, LoadError::Format(_)), "{lines:?}: {err:?}");
        }
    }

    #[test]
    fn version_1_with_tls_field_is_refused() {
        let text = ONE_PROFILE.replace(
            "password = \"keychain\"\n",
            "password = \"keychain\"\ntls = \"require\"\n",
        );

        let err = parse_profiles(&text).unwrap_err();

        assert!(matches!(err, LoadError::Format(_)), "{err:?}");
    }

    #[test]
    fn round_trip_keeps_every_field() {
        let profiles = two_profiles();

        let parsed = parse_profiles(&render_profiles(&profiles)).unwrap();

        assert_eq!(parsed, profiles);
    }

    #[test]
    fn rendered_file_starts_with_notice_and_version() {
        let text = render_profiles(&two_profiles());

        assert_eq!(
            text.lines().next(),
            Some("# DA-DB 연결 목록. 비밀번호는 이 파일에 없고 OS 키체인에 있습니다.")
        );
        assert!(text.contains("version = 11"), "{text}");
        assert!(text.contains(r#"password = "keychain""#), "{text}");
        assert!(text.contains(r#"password = "ask""#), "{text}");
        assert!(text.contains(r#"id = "1764000000000000001""#), "{text}");
    }

    #[test]
    fn hand_written_file_is_read() {
        let parsed = parse_profiles(ONE_PROFILE).unwrap();

        assert_eq!(
            parsed,
            vec![profile(7, "로컬 PG", PasswordStorage::Keychain)]
        );
    }

    #[test]
    fn missing_file_is_empty_list() {
        let dir = tempfile::tempdir().unwrap();

        assert_eq!(load_profiles(dir.path()).unwrap(), vec![]);
    }

    #[test]
    fn newer_version_is_refused() {
        let err = parse_profiles("version = 99\n").unwrap_err();

        assert!(
            matches!(err, LoadError::NewerVersion { found: 99 }),
            "{err:?}"
        );
    }

    /// 운영(10) ⊃ 서울(11) ⊃ 연결 2, 운영 ⊃ 연결 1, 맨 위 연결 3.
    fn foldered() -> ConnectionList {
        let folder = |id: u64, name: &str, parent: Option<u64>| ConnectionFolder {
            id: FolderId(id),
            name: name.into(),
            parent: parent.map(FolderId),
        };
        ConnectionList::from_parts(
            vec![
                (
                    profile(1, "운영 PG", PasswordStorage::Ask),
                    Some(FolderId(10)),
                ),
                (
                    profile(2, "서울 PG", PasswordStorage::Ask),
                    Some(FolderId(11)),
                ),
                (profile(3, "로컬", PasswordStorage::Ask), None),
            ],
            vec![folder(10, "운영", None), folder(11, "서울", Some(10))],
        )
        .unwrap()
    }

    #[test]
    fn folders_round_trip() {
        let list = foldered();

        let text = render_connections(&list);

        assert_eq!(parse_connections(&text).unwrap(), list);
        assert!(text.contains("version = 11"), "{text}");
        let folders = text.find("[[folders]]").expect("폴더 표");
        assert!(folders < text.find("[[connections]]").unwrap(), "{text}");
        assert_eq!(
            text.matches("parent = ").count(),
            1,
            "맨 위 폴더는 parent가 없다: {text}"
        );
        assert_eq!(
            text.matches("folder = ").count(),
            2,
            "맨 위 연결은 folder가 없다: {text}"
        );
        assert!(text.contains("parent = \"10\""), "{text}");
    }

    /// 처음 하는 일이 폴더 만들기일 수 있다. 연결 없이 폴더만 있는 목록도 쓰고 다시 읽는다.
    #[test]
    fn folders_without_connections_round_trip() {
        let list = ConnectionList::from_parts(
            Vec::new(),
            vec![ConnectionFolder {
                id: FolderId(10),
                name: "운영".into(),
                parent: None,
            }],
        )
        .unwrap();

        let text = render_connections(&list);

        assert_eq!(parse_connections(&text).unwrap(), list, "{text}");
    }

    #[test]
    fn folder_field_comes_before_ssh_table() {
        let mut ssh = profile(1, "터널", PasswordStorage::Ask);
        if let ProfileTarget::Network(network) = &mut ssh.target {
            network.ssh = Some(Box::new(SshProfile::direct(SshServerProfile {
                host: "bastion".into(),
                port: 22,
                user: "me".into(),
                auth: SshAuthProfile::Password,
                secret: PasswordStorage::Ask,
            })));
        }
        let mut list = ConnectionList::new(Vec::new());
        let folder = list
            .add_folder("운영", None, std::time::SystemTime::UNIX_EPOCH)
            .unwrap();
        list.upsert(ssh, Some(folder));

        let text = render_connections(&list);

        assert_eq!(parse_connections(&text).unwrap(), list);
        assert!(
            text.find("folder = ").unwrap() < text.find("[connections.ssh]").unwrap(),
            "{text}"
        );
    }

    #[test]
    fn file_without_folders_has_no_folder_table() {
        let text = render_profiles(&two_profiles());

        assert!(!text.contains("folders"), "{text}");
        assert!(!text.contains("folder ="), "{text}");
    }

    /// 클라이언트 인증서를 쓰는 연결(#182). 저장된 값은 늘 이 모양이다.
    fn client_cert_profile() -> ConnectionProfile {
        let mut profile = with_tls(profile(8, "인증서", PasswordStorage::Ask), TlsMode::Require);
        if let ProfileTarget::Network(network) = &mut profile.target {
            network.client_cert = Some(Box::new(ClientCertProfile {
                cert_file: r"C:\인증서\client.crt".into(),
                key_file: "~/keys/client.key".into(),
                secret: PasswordStorage::Keychain,
            }));
            network.ssh = Some(Box::new(SshProfile::direct(SshServerProfile {
                host: "bastion".into(),
                port: 22,
                user: "me".into(),
                auth: SshAuthProfile::Password,
                secret: PasswordStorage::Ask,
            })));
        }
        profile
    }

    #[test]
    fn client_certificate_round_trips() {
        let text = render_profiles(&[client_cert_profile()]);

        assert!(text.contains("[connections.client_cert]"), "{text}");
        assert_eq!(parse_profiles(&text).unwrap(), [client_cert_profile()]);
        assert!(!render_profiles(&two_profiles()).contains("client_cert"));
    }

    /// 앞 형식의 파일에 있거나 TLS를 끈 연결에 있으면 읽지 않는다. 무시하고 연결하면 인증서를 쓰는 줄 안다.
    #[test]
    fn misplaced_client_certificate_is_refused() {
        let text = render_profiles(&[client_cert_profile()]);
        let refused = |text: &str| match parse_profiles(text) {
            Err(LoadError::Format(reason)) => reason,
            other => panic!("형식 오류여야 한다: {other:?}"),
        };

        let v8 = refused(&text.replace("version = 11", "version = 8"));
        assert!(v8.contains("client_cert"), "{v8}");
        let off = refused(&text.replace("tls = \"require\"", "tls = \"disable\""));
        assert!(off.contains("client_cert"), "{off}");
        // 키 암호를 직접 적은 파일은 그 값을 보이지 않고 거른다.
        let written = refused(&text.replacen("secret = \"keychain\"", "secret = \"s3cr3t\"", 1));
        assert!(written.contains("client_cert"), "{written}");
        assert!(!written.contains("s3cr3t"), "{written}");
        // 앞 형식의 파일은 그대로 읽는다.
        let v8 = render_profiles(&two_profiles()).replace("version = 11", "version = 8");
        assert_eq!(parse_profiles(&v8).unwrap(), two_profiles());
    }

    /// Windows 계정으로 로그인하는 연결(#181).
    fn windows_profile() -> ConnectionProfile {
        let mut profile = profile(7, "사내 SQL Server", PasswordStorage::Ask);
        profile.driver = "sqlserver".into();
        if let ProfileTarget::Network(network) = &mut profile.target {
            network.host = r"db01\SALES".into();
            network.login = LoginMethod::WindowsAccount;
            network.user = String::new();
        }
        profile
    }

    #[test]
    fn windows_login_is_written_without_user_and_password() {
        let text = render_profiles(&[windows_profile()]);

        assert!(text.contains("login = \"windows\""), "{text}");
        assert!(!text.contains("user ="), "{text}");
        assert!(!text.contains("password ="), "{text}");
        assert_eq!(parse_profiles(&text).unwrap(), [windows_profile()]);
        assert!(!render_profiles(&two_profiles()).contains("login"));
    }

    #[test]
    fn version_7_file_has_no_login() {
        let v7 = render_profiles(&two_profiles()).replace("version = 11", "version = 7");
        assert_eq!(parse_profiles(&v7).unwrap(), two_profiles());

        let v7 = render_profiles(&[windows_profile()]).replace("version = 11", "version = 7");
        let err = parse_profiles(&v7).unwrap_err();
        assert!(
            matches!(&err, LoadError::Format(text) if text == "1번째 연결: version 7 파일에는 \
                login 항목이 없습니다"),
            "{err:?}"
        );
    }

    /// 사용자를 적었으면 어느 계정으로 연결하려는지 알 수 없다.
    #[test]
    fn windows_login_with_a_user_is_refused() {
        let text = render_profiles(&[windows_profile()]);
        for extra in ["user = \"sa\"", "password = \"ask\""] {
            let text = text.replace(
                "login = \"windows\"",
                &format!("login = \"windows\"\n{extra}"),
            );
            let err = parse_profiles(&text).unwrap_err();
            assert!(
                matches!(&err, LoadError::Format(text) if text.contains("user와 password를 쓸 수 없습니다")),
                "{err:?}"
            );
        }
    }

    #[test]
    fn version_6_file_is_read_without_folders() {
        let v6 = render_profiles(&two_profiles()).replace("version = 11", "version = 6");

        let list = parse_connections(&v6).unwrap();

        assert_eq!(list.connections(), two_profiles());
        assert_eq!(list.folders(), []);
    }

    #[test]
    fn version_6_with_folder_fields_is_refused() {
        let v6 = render_connections(&foldered()).replace("version = 11", "version = 6");
        let err = parse_profiles(&v6).unwrap_err();
        assert!(
            matches!(&err, LoadError::Format(text) if text == "version 6 파일에는 folders 표가 \
                없습니다"),
            "{err:?}"
        );

        let without_table = render_profiles(&two_profiles())
            .replace("version = 11", "version = 6")
            .replace(
                "commit = \"auto\"\n\n[[connections]]",
                "commit = \"auto\"\nfolder = \"10\"\n\n[[connections]]",
            );
        assert!(without_table.contains("folder = "), "{without_table}");
        let err = parse_profiles(&without_table).unwrap_err();
        assert!(
            matches!(&err, LoadError::Format(text) if text == "1번째 연결: version 6 파일에는 \
                folder 항목이 없습니다"),
            "{err:?}"
        );
    }

    #[test]
    fn folder_errors_are_format_errors() {
        let text = render_connections(&foldered());
        let cases = [
            (
                text.replace("parent = \"10\"", "parent = \"99\""),
                "2번째 폴더: 상위 폴더 99가 없습니다",
            ),
            (
                text.replace("parent = \"10\"", "parent = \"11\""),
                "2번째 폴더: 상위 폴더를 따라가도 맨 위에 닿지 않습니다(순환)",
            ),
            (
                text.replacen("folder = \"10\"", "folder = \"77\"", 1),
                "1번째 연결: 폴더 77가 없습니다",
            ),
            (
                text.replace("id = \"11\"", "id = \"10\""),
                "폴더 id 10가 두 번 나옵니다",
            ),
            (
                text.replacen("name = \"운영\"", "name = \"운영\"\ncolor = \"red\"", 1),
                "unknown field",
            ),
        ];
        for (broken, expected) in cases {
            assert_ne!(broken, text, "바꿀 글이 있어야 한다: {expected}");
            let err = parse_profiles(&broken).unwrap_err();
            assert!(
                matches!(&err, LoadError::Format(found) if found.contains(expected)),
                "{expected}: {err:?}"
            );
        }
    }

    #[test]
    fn duplicate_folder_names_are_read() {
        let text = render_connections(&foldered()).replace("name = \"서울\"", "name = \"운영\"");

        let list = parse_connections(&text).unwrap();

        assert_eq!(list.folders().len(), 2);
    }

    /// 형식 3 파일의 연결은 모두 네트워크 항목이다. 다음 저장 때 지금 형식으로 쓴다.
    #[test]
    fn version_3_file_becomes_current_version() {
        let parsed = parse_profiles(&v3_with("access = \"read-write\"\ntag = \"none\"")).unwrap();

        assert_eq!(
            parsed,
            vec![profile(7, "로컬 PG", PasswordStorage::Keychain)]
        );
        let text = render_profiles(&parsed);
        assert!(text.contains("version = 11"), "{text}");
        assert!(!text.contains("path"), "{text}");
    }

    const ONE_FILE_V4: &str = r#"version = 4

[[connections]]
id = "9"
name = "로컬 파일"
driver = "sqlite"
path = 'C:\data\app.db'
access = "read-only"
tag = "none"
{extra}
"#;

    #[test]
    fn version_4_file_with_file_entry_is_read() {
        let parsed = parse_profiles(&ONE_FILE_V4.replace("{extra}", "")).unwrap();

        assert_eq!(parsed, vec![file_profile(9, r"C:\data\app.db")]);
        let text = render_profiles(&parsed);
        for absent in ["host", "port", "user", "database", "password", "tls"] {
            assert!(!text.contains(&format!("{absent} =")), "{absent}: {text}");
        }
        assert_eq!(parse_profiles(&text).unwrap(), parsed);
    }

    /// 형식 5의 연결 하나와 SSH 표. `{ssh}` 자리에 표의 줄을 넣는다.
    const ONE_PROFILE_V5: &str = r#"version = 5

[[connections]]
id = "7"
name = "운영 DB"
driver = "postgres"
host = "db.internal"
port = 5432
user = "dev"
database = "app"
password = "keychain"
tls = "verify-full"
access = "read-only"
tag = "production"

[connections.ssh]
host = "bastion.example.com"
port = 22
user = "dev"
{ssh}
"#;

    fn v5_with(ssh_lines: &str) -> String {
        ONE_PROFILE_V5.replace("{ssh}", ssh_lines)
    }

    const KEY_LINES: &str =
        "auth = \"key\"\nkey_file = 'C:\\keys\\id_ed25519'\nsecret = \"keychain\"";

    #[test]
    fn round_trip_keeps_ssh() {
        for auth in [
            SshAuthProfile::Password,
            SshAuthProfile::KeyFile {
                path: PathBuf::from("C:\\keys\\id 키"),
            },
        ] {
            for secret in [PasswordStorage::Keychain, PasswordStorage::Ask] {
                let mut with_ssh = profile(7, "운영", PasswordStorage::Ask);
                let ProfileTarget::Network(network) = &mut with_ssh.target else {
                    panic!("네트워크 대상이어야 한다");
                };
                network.ssh = Some(Box::new(SshProfile::direct(SshServerProfile {
                    host: "bastion.example.com".into(),
                    port: 2222,
                    user: "dev".into(),
                    auth: auth.clone(),
                    secret,
                })));
                let profiles = vec![with_ssh, profile(8, "바로", PasswordStorage::Ask)];

                let text = render_profiles(&profiles);

                assert_eq!(parse_profiles(&text).unwrap(), profiles, "{text}");
                assert_eq!(text.matches("[connections.ssh]").count(), 1, "{text}");
            }
        }
    }

    #[test]
    fn hand_written_ssh_entry_is_read() {
        let profiles = parse_profiles(&v5_with(KEY_LINES)).unwrap();

        assert_eq!(
            profiles[0].ssh(),
            Some(&SshProfile::direct(SshServerProfile {
                host: "bastion.example.com".into(),
                port: 22,
                user: "dev".into(),
                auth: SshAuthProfile::KeyFile {
                    path: PathBuf::from("C:\\keys\\id_ed25519"),
                },
                secret: PasswordStorage::Keychain,
            }))
        );
    }

    /// 점프 서버 셋(비밀번호, 키, 에이전트)을 거쳐 에이전트로 로그인하는 연결(#183). 순서를 바꾸고 하나를 지워 번호가 순서와
    /// 다르다.
    fn jumping_profile() -> ConnectionProfile {
        let server = |host: &str, auth: SshAuthProfile| SshServerProfile {
            host: host.into(),
            port: 22,
            user: "dev".into(),
            secret: match auth {
                SshAuthProfile::Agent => PasswordStorage::Ask,
                _ => PasswordStorage::Keychain,
            },
            auth,
        };
        let key = SshAuthProfile::KeyFile {
            path: "~/.ssh/id".into(),
        };
        let mut jumps = JumpServers::default();
        let removed = jumps
            .add(server("옛 서버", SshAuthProfile::Password))
            .unwrap();
        for (host, auth) in [
            ("gate", SshAuthProfile::Password),
            ("middle", key),
            ("last", SshAuthProfile::Agent),
        ] {
            jumps.add(server(host, auth)).unwrap();
        }
        jumps.remove(removed);
        let last = jumps.iter().last().unwrap().slot;
        jumps.shift(last, crate::ssh::Shift::Earlier);

        let mut profile = profile(7, "점프", PasswordStorage::Ask);
        if let ProfileTarget::Network(network) = &mut profile.target {
            network.ssh = Some(Box::new(SshProfile {
                server: server("bastion", SshAuthProfile::Agent),
                jumps,
            }));
        }
        profile
    }

    #[test]
    fn jump_servers_round_trip() {
        let profiles = [jumping_profile(), client_cert_profile()];

        let text = render_profiles(&profiles);

        assert_eq!(parse_profiles(&text).unwrap(), profiles, "{text}");
        let slots: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("slot = "))
            .collect();
        assert_eq!(slots, ["slot = 2", "slot = 4", "slot = 3"], "{text}");
        assert!(!render_profiles(&two_profiles()).contains("jumps"));
    }

    /// 앞 형식의 파일에 있으면 읽지 않는다. 무시하고 연결하면 점프 서버를 거치지 않고 SSH 서버에 바로 붙는다.
    #[test]
    fn version_9_with_jump_servers_or_agent_is_refused() {
        let refused = |text: &str| match parse_profiles(text) {
            Err(LoadError::Format(reason)) => reason,
            other => panic!("형식 오류여야 한다: {other:?}"),
        };
        let text = render_profiles(&[jumping_profile()]).replace("version = 11", "version = 9");
        assert!(refused(&text).contains("jumps"), "{}", refused(&text));
        let agent = v5_with("auth = \"agent\"").replace("version = 5", "version = 9");
        let agent = agent.replace("tag = ", "commit = \"auto\"\ntag = ");
        assert!(refused(&agent).contains("agent"), "{}", refused(&agent));
        assert!(parse_profiles(&agent.replace("version = 9", "version = 11")).is_ok());
    }

    /// 프록시를 쓰는 연결(#184). SSH 터널과 함께 쓴 것과 계정이 없는 것.
    fn proxied_profiles() -> [ConnectionProfile; 2] {
        let with_proxy = |mut profile: ConnectionProfile, login| {
            if let ProfileTarget::Network(network) = &mut profile.target {
                network.proxy = Some(Box::new(ProxyProfile {
                    host: "proxy.example.com".into(),
                    port: 1080,
                    login,
                }));
            }
            profile
        };
        [
            with_proxy(
                jumping_profile(),
                Some(ProxyLoginProfile {
                    user: "socks".into(),
                    secret: PasswordStorage::Keychain,
                }),
            ),
            with_proxy(profile(9, "계정 없음", PasswordStorage::Ask), None),
        ]
    }

    #[test]
    fn proxies_round_trip() {
        let text = render_profiles(&proxied_profiles());

        assert_eq!(parse_profiles(&text).unwrap(), proxied_profiles(), "{text}");
        assert!(!render_profiles(&two_profiles()).contains("proxy"));
    }

    /// 앞 형식의 파일에 있으면 읽지 않는다. 무시하고 연결하면 프록시를 거치지 않고 바로 나간다.
    #[test]
    fn misplaced_or_broken_proxies_are_refused() {
        let text = render_profiles(&proxied_profiles());
        let refused = |text: &str| match parse_profiles(text) {
            Err(LoadError::Format(reason)) => reason,
            other => panic!("형식 오류여야 한다: {other:?}"),
        };

        for (case, from, to) in [
            ("앞 형식", "version = 11", "version = 10"),
            ("사용자가 없다", "user = \"socks\"\n", ""),
            (
                "비밀번호를 두는 곳이 없다",
                "user = \"socks\"\nsecret = \"keychain\"\n",
                "user = \"socks\"\n",
            ),
            (
                "모르는 칸",
                "user = \"socks\"\n",
                "user = \"socks\"\ntype = \"http\"\n",
            ),
        ] {
            let changed = text.replacen(from, to, 1);
            assert_ne!(changed, text, "{case}");
            let reason = refused(&changed);
            assert!(
                reason.contains("proxy") || reason.contains("type"),
                "{case}: {reason}"
            );
        }
        // 비밀번호를 직접 적은 파일은 그 값을 보이지 않고 거른다.
        let written = refused(&text.replace(
            "user = \"socks\"\nsecret = \"keychain\"",
            "user = \"socks\"\nsecret = \"s3cr3t\"",
        ));
        assert!(written.contains("proxy"), "{written}");
        assert!(!written.contains("s3cr3t"), "{written}");
        // 형식 10의 파일은 그대로 읽는다.
        let v10 = render_profiles(&[jumping_profile()]).replace("version = 11", "version = 10");
        assert_eq!(parse_profiles(&v10).unwrap(), [jumping_profile()]);
    }

    #[test]
    fn bad_jump_tables_are_refused() {
        let text = render_profiles(&[jumping_profile()]);
        let cases = [
            ("번호가 겹친다", "slot = 4", "slot = 2"),
            ("번호가 0이다", "slot = 4", "slot = 0"),
            ("번호가 5를 넘는다", "slot = 4", "slot = 6"),
            ("번호가 없다", "slot = 4\n", ""),
            ("모르는 칸이 있다", "slot = 4", "slot = 4\nname = \"x\""),
            (
                "에이전트에 비밀값이 있다",
                "auth = \"agent\"",
                "auth = \"agent\"\nsecret = \"ask\"",
            ),
            ("비밀값 칸이 없다", "secret = \"keychain\"\n", ""),
        ];
        for (name, from, to) in cases {
            assert!(text.contains(from), "{name}: {text}");

            let err = parse_profiles(&text.replacen(from, to, 1)).unwrap_err();

            assert!(matches!(err, LoadError::Format(_)), "{name}: {err:?}");
        }
        // 비밀번호를 직접 적은 파일은 그 값을 보이지 않고 거른다.
        let jumps = text.find("[[connections.ssh.jumps]]").unwrap();
        let (head, tail) = text.split_at(jumps);
        let tail = tail.replacen("secret = \"keychain\"", "secret = \"s3cr3t-jump\"", 1);
        let err = parse_profiles(&format!("{head}{tail}")).unwrap_err();
        let shown = format!("{err} {err:?}");
        assert!(shown.contains("ssh.jumps"), "{shown}");
        assert!(!shown.contains("s3cr3t-jump"), "{shown}");
    }

    #[test]
    fn version_4_file_becomes_version_5() {
        let old = v5_with("").replace("version = 5", "version = 4");
        let old = old.split("[connections.ssh]").next().unwrap();

        let profiles = parse_profiles(old).unwrap();
        let text = render_profiles(&profiles);

        assert_eq!(profiles[0].ssh(), None);
        assert!(text.contains("version = 11"), "{text}");
        assert_eq!(parse_profiles(&text).unwrap(), profiles);
    }

    /// 옛 형식의 파일에 터널이 있으면 손으로 잘못 고친 파일이다. 터널을 무시하고 연결하지 않게 읽지 않는다.
    #[test]
    fn version_4_with_ssh_is_refused() {
        let text = v5_with(KEY_LINES).replace("version = 5", "version = 4");

        let err = parse_profiles(&text).unwrap_err();

        assert!(matches!(err, LoadError::Format(_)), "{err:?}");
        assert!(err.to_string().contains("ssh"), "{err}");
    }

    #[test]
    fn bad_ssh_tables_are_refused() {
        let cases = [
            (
                "키 방식인데 키 파일이 없습니다",
                "auth = \"key\"\nsecret = \"ask\"",
            ),
            (
                "비밀번호 방식인데 키 파일이 있다",
                "auth = \"password\"\nkey_file = \"id\"\nsecret = \"ask\"",
            ),
            ("secret이 없다", "auth = \"password\""),
            ("모르는 방식", "auth = \"gssapi\"\nsecret = \"ask\""),
            (
                "모르는 칸",
                "auth = \"password\"\nsecret = \"ask\"\njump = \"x\"",
            ),
        ];
        for (name, lines) in cases {
            let err = parse_profiles(&v5_with(lines)).unwrap_err();

            assert!(matches!(err, LoadError::Format(_)), "{name}: {err:?}");
        }
        let socket = v5_with(KEY_LINES).replace("db.internal", "/var/run/postgresql");
        let err = parse_profiles(&socket).unwrap_err();
        assert!(matches!(err, LoadError::Format(_)), "{err:?}");
    }

    #[test]
    fn file_entry_with_ssh_is_refused() {
        let text = ONE_FILE_V4
            .replace("version = 4", "version = 5")
            .replace("{extra}", "")
            + "\n[connections.ssh]\nhost = \"b\"\nport = 22\nuser = \"u\"\nauth = \"password\"\nsecret = \"ask\"\n";

        let err = parse_profiles(&text).unwrap_err();

        assert!(matches!(err, LoadError::Format(_)), "{err:?}");
    }

    #[test]
    fn ssh_secret_written_in_file_is_not_echoed() {
        for line in [
            "secret = \"s3cr3t-ssh\"",
            "secret = { value = \"s3cr3t-ssh\" }",
            "secret = \"ask\"\npassword = \"s3cr3t-ssh\"",
        ] {
            let err =
                parse_profiles(&v5_with(&format!("auth = \"password\"\n{line}"))).unwrap_err();

            let shown = format!("{err} {err:?}");
            assert!(!shown.contains("s3cr3t-ssh"), "{line}: {shown}");
        }
    }

    #[test]
    fn mixed_entry_is_refused() {
        for extra in [
            "host = \"localhost\"",
            "port = 5432",
            "password = \"ask\"",
            "tls = \"disable\"",
        ] {
            let err = parse_profiles(&ONE_FILE_V4.replace("{extra}", extra)).unwrap_err();

            assert!(matches!(err, LoadError::Format(_)), "{extra}: {err:?}");
        }
    }

    #[test]
    fn network_entry_missing_field_is_refused() {
        let text = v3_with("access = \"read-write\"\ntag = \"none\"")
            .replace("version = 3", "version = 4")
            .replace("port = 5432\n", "");

        let err = parse_profiles(&text).unwrap_err();

        assert!(matches!(err, LoadError::Format(_)), "{err:?}");
        assert!(err.to_string().contains("port"), "{err}");
    }

    #[test]
    fn unknown_field_is_refused() {
        let text = format!("{ONE_PROFILE}read_only = true\n");

        let err = parse_profiles(&text).unwrap_err();

        assert!(matches!(err, LoadError::Format(_)), "{err:?}");
    }

    #[test]
    fn unknown_top_level_field_is_refused() {
        let text = format!("theme = \"dark\"\n{ONE_PROFILE}");

        let err = parse_profiles(&text).unwrap_err();

        assert!(matches!(err, LoadError::Format(_)), "{err:?}");
    }

    #[test]
    fn missing_or_bad_version_is_refused() {
        for text in [
            "",
            "[[connections]]\n",
            "version = \"1\"\n",
            "version = 0\n",
        ] {
            let err = parse_profiles(text).unwrap_err();
            assert!(matches!(err, LoadError::Format(_)), "{text:?}: {err:?}");
        }
    }

    #[test]
    fn syntax_error_is_refused() {
        let err = parse_profiles("version = 1\n[[connections]\n").unwrap_err();

        assert!(matches!(err, LoadError::Syntax(_)), "{err:?}");
    }

    #[test]
    fn duplicate_ids_are_refused() {
        let text = format!(
            "{ONE_PROFILE}{}",
            ONE_PROFILE.trim_start_matches("version = 1\n")
        );

        let err = parse_profiles(&text).unwrap_err();

        assert!(matches!(err, LoadError::Format(_)), "{err:?}");
        assert!(err.to_string().contains('7'), "{err}");
    }

    #[test]
    fn save_then_load_returns_same() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("DA-DB");
        let profiles = two_profiles();

        save_profiles(&dir, &profiles).unwrap();

        assert_eq!(load_profiles(&dir).unwrap(), profiles);
        assert!(dir.join(CONNECTIONS_FILE).is_file());
        assert!(!temp_path(&dir).exists());
    }

    #[test]
    fn save_failure_keeps_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        let first = vec![profile(1, "처음", PasswordStorage::Keychain)];
        save_profiles(dir.path(), &first).unwrap();
        // 임시 파일 자리에 폴더가 있으면 임시 파일을 쓸 수 없다.
        fs::create_dir(temp_path(dir.path())).unwrap();

        let result = save_profiles(dir.path(), &two_profiles());

        assert!(result.is_err());
        assert_eq!(load_profiles(dir.path()).unwrap(), first);
    }

    /// 읽은 뒤 다른 곳(다른 앱)이 파일을 바꿨으면 덮어쓰지 않는다(#72, 18-23).
    #[test]
    fn stale_save_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        save_profiles(dir.path(), &[profile(1, "처음", PasswordStorage::Ask)]).unwrap();
        let (mut stored, loaded) = StoredConnections::load(dir.path().to_owned()).unwrap();
        assert_eq!(loaded.connections().len(), 1);
        let elsewhere = two_profiles();
        save_profiles(dir.path(), &elsewhere).unwrap();

        let result = stored.save(&list_of(&[profile(3, "이 창", PasswordStorage::Ask)]));

        assert!(matches!(result, Err(SaveError::Changed)), "{result:?}");
        assert_eq!(load_profiles(dir.path()).unwrap(), elsewhere);
    }

    /// 이 앱이 쓴 파일은 다음 저장이 바뀐 것으로 보지 않는다(연달아 줄 선 저장).
    #[test]
    fn saves_in_a_row_are_not_stale() {
        let dir = tempfile::tempdir().unwrap();
        let (mut stored, loaded) = StoredConnections::load(dir.path().to_owned()).unwrap();
        assert_eq!(loaded, ConnectionList::default());

        stored
            .save(&list_of(&[profile(1, "하나", PasswordStorage::Ask)]))
            .unwrap();
        stored.save(&list_of(&two_profiles())).unwrap();

        assert_eq!(load_profiles(dir.path()).unwrap(), two_profiles());
    }

    /// 읽을 때 없던 파일이 그사이 생겼으면 덮어쓰지 않는다.
    #[test]
    fn missing_file_then_created_elsewhere_is_stale() {
        let dir = tempfile::tempdir().unwrap();
        let (mut stored, _) = StoredConnections::load(dir.path().to_owned()).unwrap();
        save_profiles(dir.path(), &two_profiles()).unwrap();

        let result = stored.save(&list_of(&[profile(3, "이 창", PasswordStorage::Ask)]));

        assert!(matches!(result, Err(SaveError::Changed)), "{result:?}");
        assert_eq!(load_profiles(dir.path()).unwrap(), two_profiles());
    }

    /// 쓰지 못한 저장은 기억한 내용을 바꾸지 않는다. 막힌 것이 풀리면 다음 저장이 된다.
    #[test]
    fn failed_save_keeps_what_was_read() {
        let dir = tempfile::tempdir().unwrap();
        save_profiles(dir.path(), &[profile(1, "처음", PasswordStorage::Ask)]).unwrap();
        let (mut stored, _) = StoredConnections::load(dir.path().to_owned()).unwrap();
        fs::create_dir(temp_path(dir.path())).unwrap();

        assert!(matches!(
            stored.save(&list_of(&two_profiles())),
            Err(SaveError::Io(_))
        ));
        fs::remove_dir(temp_path(dir.path())).unwrap();
        stored.save(&list_of(&two_profiles())).unwrap();

        assert_eq!(load_profiles(dir.path()).unwrap(), two_profiles());
    }

    /// 사용자가 `password` 칸에 비밀번호를 직접 쓰면 그 값이 오류 문구에 나오지 않는다. 오류 문구는
    /// 패널에 그대로 보인다.
    #[test]
    fn password_written_in_file_is_not_echoed_in_errors() {
        let cases = [
            ("s3cr3t-in-file", r#"password = "s3cr3t-in-file""#),
            ("98765432", "password = 98765432"),
            ("s3cr3t-bare", "password = s3cr3t-bare"),
            (
                "s3cr3t-in-table",
                r#"password = { value = "s3cr3t-in-table" }"#,
            ),
        ];
        for (secret, line) in cases {
            let text = ONE_PROFILE.replace(r#"password = "keychain""#, line);

            let err = parse_profiles(&text).unwrap_err();

            let shown = format!("{err} {err:?}");
            assert!(!shown.contains(secret), "{line}: {shown}");
        }
    }

    /// 측정 스크립트의 예시 연결 파일이 지금 형식으로 읽힌다. 형식 버전을 올리면 이 파일도 고친다.
    #[test]
    fn measurement_fixture_is_readable() {
        let text = include_str!("../../../scripts/fixtures/measure_connections.toml");

        let list = parse_connections(text).unwrap();
        // 패널이 폴더 행과 들여쓴 연결 행을 그리는 모양으로 잰다(#73).
        assert_eq!(list.folders().len(), 3);
        assert_eq!(
            list.folder(FolderId(2002)).unwrap().parent,
            Some(FolderId(2001))
        );
        let profiles = list.into_connections();

        // 옛 형식도 읽히지만, 측정이 이전 코드를 거치지 않게 지금 형식으로 둔다.
        assert!(
            text.contains(&format!(
                "version = {FORMAT_VERSION}
"
            )),
            "예시 파일을 지금 형식으로 고친다"
        );
        assert!(
            profiles
                .iter()
                .all(|profile| tls_of(profile) == TlsMode::Disable)
        );
        // 측정 연결은 읽기·쓰기이고 운영 표시가 없다(10만 행 스크롤을 다시 재지 않은 근거).
        assert!(profiles.iter().all(|profile| {
            (profile.access, profile.tag) == (AccessMode::ReadWrite, ConnectionTag::Untagged)
        }));
        assert_eq!(profiles.len(), 10);
        assert!(
            profiles
                .iter()
                .all(|profile| profile.password_storage() == Some(PasswordStorage::Ask))
        );
    }

    #[test]
    fn load_error_names_the_problem() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(CONNECTIONS_FILE), "version = 99\n").unwrap();

        let err = load_profiles(dir.path()).unwrap_err();

        assert!(err.to_string().contains("99"), "{err}");
    }
}
