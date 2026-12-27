//! 저장된 연결의 SSH 터널 설정과 입력값 검증.

use std::path::PathBuf;

use dadb_core::{Password, SshAuth, SshServer, tr};
use serde::{Deserialize, Serialize};

use crate::keychain::SecretKind;
use crate::path::{clean_path, is_usable_path};
use crate::profile::{FieldError, PasswordStorage, parse_port};

/// SSH의 기본 포트. 새 연결 폼의 처음 값이다.
pub const SSH_DEFAULT_PORT: u16 = 22;

/// 거칠 수 있는 점프 서버의 수.
pub const MAX_JUMPS: usize = 5;

/// 저장된 SSH 터널 설정. 비밀값은 담지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshProfile {
    /// DB에 닿는 SSH 서버.
    pub server: SshServerProfile,
    /// 그 앞에 차례로 거칠 점프 서버(#183).
    pub jumps: JumpServers,
}

impl SshProfile {
    /// 점프 서버 없이 `server`에 바로 닿는 터널.
    #[must_use]
    pub fn direct(server: SshServerProfile) -> Self {
        Self {
            server,
            jumps: JumpServers::default(),
        }
    }
}

/// 저장된 SSH 서버 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshServerProfile {
    /// 호스트 이름이나 IP 주소.
    pub host: String,
    /// 포트.
    pub port: u16,
    /// 사용자 이름.
    pub user: String,
    /// 인증 방식.
    pub auth: SshAuthProfile,
    /// 비밀번호나 키 암호를 두는 곳. 에이전트 방식은 비밀값이 없어 쓰지 않는다.
    pub secret: PasswordStorage,
}

impl SshServerProfile {
    /// 화면에 보일 주소(`호스트:포트`).
    #[must_use]
    pub fn address(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    /// 터널을 열 때 쓸 서버 설정. 에이전트 방식은 `secret`을 쓰지 않는다.
    pub(crate) fn to_server(&self, secret: Password) -> SshServer {
        SshServer {
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            auth: match &self.auth {
                SshAuthProfile::Password => SshAuth::Password(secret),
                SshAuthProfile::KeyFile { path } => SshAuth::KeyFile {
                    path: path.clone(),
                    passphrase: secret,
                },
                SshAuthProfile::Agent => SshAuth::Agent,
            },
        }
    }
}

/// 점프 서버의 번호. 키체인 항목의 이름에 쓰므로 순서를 바꾸거나 다른 점프 서버를 지워도 바뀌지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct JumpSlot(u8);

impl JumpSlot {
    /// 모든 번호.
    pub const ALL: [JumpSlot; MAX_JUMPS] = [
        JumpSlot(1),
        JumpSlot(2),
        JumpSlot(3),
        JumpSlot(4),
        JumpSlot(5),
    ];

    /// 연결 파일에 쓰는 번호(1부터).
    #[must_use]
    pub fn number(self) -> u8 {
        self.0
    }

    /// [`JumpSlot::ALL`]에서의 자리.
    pub(crate) fn index(self) -> usize {
        usize::from(self.0) - 1
    }

    /// `number`가 1~[`MAX_JUMPS`]가 아니면 `None`이다.
    pub(crate) fn new(number: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|slot| slot.0 == number)
    }
}

/// 점프 서버 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JumpProfile {
    /// 바뀌지 않는 번호.
    pub slot: JumpSlot,
    /// 서버.
    pub server: SshServerProfile,
}

/// 거칠 순서대로 놓은 점프 서버. 번호가 겹치지 않고 [`MAX_JUMPS`]개를 넘지 않는다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JumpServers(Vec<JumpProfile>);

/// 목록에서 옮길 쪽.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shift {
    /// 앞으로. 먼저 거친다.
    Earlier,
    /// 뒤로.
    Later,
}

impl JumpServers {
    /// 거칠 순서대로.
    pub fn iter(&self) -> std::slice::Iter<'_, JumpProfile> {
        self.0.iter()
    }

    /// 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// 점프 서버가 없는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `slot`의 서버.
    #[must_use]
    pub fn get(&self, slot: JumpSlot) -> Option<&SshServerProfile> {
        self.0
            .iter()
            .find(|jump| jump.slot == slot)
            .map(|jump| &jump.server)
    }

    /// `server`를 맨 뒤에 더하고 그 번호를 준다. [`MAX_JUMPS`]개가 있으면 더하지 않고 `None`이다.
    ///
    /// 지운 점프 서버의 번호를 받을 수 있다. 저장할 때 새로 더한 것으로 알려야([`TypedJump::added`](crate::TypedJump)) 옛
    /// 비밀값이 새 서버로 가지 않는다.
    pub fn add(&mut self, server: SshServerProfile) -> Option<JumpSlot> {
        let slot = JumpSlot::ALL
            .into_iter()
            .find(|slot| self.get(*slot).is_none())?;
        self.0.push(JumpProfile { slot, server });
        Some(slot)
    }

    /// `slot`의 서버를 바꾼다. 없는 번호면 그대로다.
    pub fn replace(&mut self, slot: JumpSlot, server: SshServerProfile) {
        if let Some(jump) = self.0.iter_mut().find(|jump| jump.slot == slot) {
            jump.server = server;
        }
    }

    /// `slot`의 서버를 뺀다.
    pub fn remove(&mut self, slot: JumpSlot) {
        self.0.retain(|jump| jump.slot != slot);
    }

    /// `slot`의 서버를 한 자리 옮긴다. 이미 끝이면 그대로다.
    pub fn shift(&mut self, slot: JumpSlot, shift: Shift) {
        let Some(from) = self.0.iter().position(|jump| jump.slot == slot) else {
            return;
        };
        let to = match shift {
            Shift::Earlier => from.checked_sub(1),
            Shift::Later => Some(from + 1).filter(|to| *to < self.0.len()),
        };
        if let Some(to) = to {
            self.0.swap(from, to);
        }
    }

    /// 연결 파일에서 읽은 것을 맨 뒤에 놓는다. 번호가 이미 있으면 놓지 않고 `false`다.
    pub(crate) fn push(&mut self, jump: JumpProfile) -> bool {
        let free = self.get(jump.slot).is_none();
        if free {
            self.0.push(jump);
        }
        free
    }

    /// 서버의 값을 제자리에서 고친다. 번호와 순서는 그대로다.
    pub(crate) fn servers_mut(&mut self) -> impl Iterator<Item = &mut SshServerProfile> {
        self.0.iter_mut().map(|jump| &mut jump.server)
    }
}

impl<'a> IntoIterator for &'a JumpServers {
    type Item = &'a JumpProfile;
    type IntoIter = std::slice::Iter<'a, JumpProfile>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// 저장된 SSH 인증 방식.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshAuthProfile {
    /// 비밀번호.
    Password,
    /// 개인 키 파일.
    KeyFile {
        /// 키 파일 경로.
        path: PathBuf,
    },
    /// SSH 에이전트에 있는 키(#183).
    Agent,
}

impl SshAuthProfile {
    /// SSH 서버의 비밀값의 종류. 에이전트 방식은 비밀값이 없다.
    pub(crate) fn server_secret(&self) -> Option<SecretKind> {
        match self {
            Self::Password => Some(SecretKind::SshPassword),
            Self::KeyFile { .. } => Some(SecretKind::SshPassphrase),
            Self::Agent => None,
        }
    }

    /// `slot`에 둔 점프 서버의 비밀값의 종류. 에이전트 방식은 비밀값이 없다.
    #[must_use]
    pub fn jump_secret(&self, slot: JumpSlot) -> Option<SecretKind> {
        match self {
            Self::Password => Some(SecretKind::JumpPassword(slot)),
            Self::KeyFile { .. } => Some(SecretKind::JumpPassphrase(slot)),
            Self::Agent => None,
        }
    }
}

/// SSH 인증 방식의 종류. 화면의 선택 상자와 연결 파일의 `auth` 칸이 쓴다. 키 파일 경로는 담지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SshAuthKind {
    /// 비밀번호.
    Password,
    /// 개인 키 파일.
    Key,
    /// SSH 에이전트(#183).
    Agent,
}

impl SshAuthKind {
    /// 화면에 보이는 순서.
    pub const ALL: [SshAuthKind; 3] = [SshAuthKind::Password, SshAuthKind::Key, SshAuthKind::Agent];

    /// 방식의 종류.
    #[must_use]
    pub fn of(auth: &SshAuthProfile) -> Self {
        match auth {
            SshAuthProfile::Password => Self::Password,
            SshAuthProfile::KeyFile { .. } => Self::Key,
            SshAuthProfile::Agent => Self::Agent,
        }
    }

    /// 화면에 보일 이름.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Password => tr!("비밀번호", "Password"),
            Self::Key => tr!("개인 키 파일", "Private key file"),
            Self::Agent => tr!("SSH 에이전트", "SSH agent"),
        }
    }
}

/// 편집 대화상자의 SSH 칸.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshInput {
    /// 터널로 연결하는지. 끄면 나머지 칸은 쓰지 않는다.
    pub enabled: bool,
    /// SSH 서버의 칸.
    pub server: SshServerInput,
    /// 점프 서버. 하나씩 따로 고치고 검증하므로([`check_ssh_server`]) 이미 맞는 값이다.
    pub jumps: JumpServers,
}

impl SshInput {
    /// 터널을 쓰지 않는 입력값.
    #[must_use]
    pub fn off() -> Self {
        Self {
            enabled: false,
            server: SshServerInput::empty(),
            jumps: JumpServers::default(),
        }
    }
}

/// SSH 서버 하나의 칸 그대로.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshServerInput {
    /// 호스트.
    pub host: String,
    /// 포트(숫자 문자열).
    pub port: String,
    /// 사용자 이름.
    pub user: String,
    /// 인증 방식.
    pub auth: SshAuthKind,
    /// 키 파일 경로. 키 방식이 아니면 쓰지 않는다.
    pub key_file: String,
    /// 비밀번호나 키 암호를 두는 곳. 에이전트 방식이면 쓰지 않는다.
    pub secret: PasswordStorage,
}

impl SshServerInput {
    /// 새 서버의 처음 값.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            host: String::new(),
            port: SSH_DEFAULT_PORT.to_string(),
            user: String::new(),
            auth: SshAuthKind::Password,
            key_file: String::new(),
            secret: PasswordStorage::Keychain,
        }
    }
}

/// 입력값으로 SSH 설정을 만든다. 터널을 껐으면 `None`이고 다른 칸은 보지 않는다.
///
/// `db_host`가 이 PC의 유닉스 소켓(`/…`)이면 터널과 함께 쓸 수 없다.
pub(crate) fn ssh_profile(
    input: &SshInput,
    db_host: &str,
) -> Result<Option<Box<SshProfile>>, FieldError> {
    if !input.enabled {
        return Ok(None);
    }
    if db_host.starts_with('/') {
        return Err(FieldError::SocketWithSsh);
    }
    Ok(Some(Box::new(SshProfile {
        server: check_ssh_server(&input.server)?,
        jumps: input.jumps.clone(),
    })))
}

/// SSH 서버 하나의 칸을 검증해 저장할 값으로 바꾼다. 앞뒤 공백은 지운다. 키 파일은 따옴표 한 쌍도 벗기고, 절대
/// 경로이거나 `~`로 시작해야 한다(#72).
///
/// # Errors
///
/// 호스트나 사용자가 비었거나, 호스트에 계정이나 `://`가 있거나, 포트가 1~65535 숫자가 아니거나, 키 방식인데 키
/// 파일이 없거나 상대 경로면 [`FieldError`].
pub fn check_ssh_server(input: &SshServerInput) -> Result<SshServerProfile, FieldError> {
    let host = input.host.trim();
    if host.is_empty() {
        return Err(FieldError::EmptySshHost);
    }
    if host.contains('@') || host.contains("://") {
        return Err(FieldError::BadSshHost);
    }
    let port = parse_port(&input.port).ok_or(FieldError::BadSshPort)?;
    let user = input.user.trim();
    if user.is_empty() {
        return Err(FieldError::EmptySshUser);
    }
    let auth = match input.auth {
        SshAuthKind::Password => SshAuthProfile::Password,
        SshAuthKind::Key => {
            let path = clean_path(&input.key_file);
            if path.is_empty() {
                return Err(FieldError::EmptyKeyFile);
            }
            let path = PathBuf::from(path);
            if !is_usable_path(&path) {
                return Err(FieldError::RelativeKeyFile);
            }
            SshAuthProfile::KeyFile { path }
        }
        SshAuthKind::Agent => SshAuthProfile::Agent,
    };
    Ok(SshServerProfile {
        host: host.to_owned(),
        port,
        user: user.to_owned(),
        secret: match auth {
            SshAuthProfile::Agent => PasswordStorage::Ask,
            SshAuthProfile::Password | SshAuthProfile::KeyFile { .. } => input.secret,
        },
        auth,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use dadb_core::{
        AccessMode, CommitMode, ConnectionConfig, LoginMethod, Target, TargetKind, TunnelConfig,
    };

    use super::*;
    use crate::client_cert::ClientCertInput;
    use crate::keychain::Secrets;
    use crate::path::{PathError, PathField, PathProblem};
    use crate::profile::{
        ConnectionId, ConnectionProfile, ConnectionTag, ProfileInput, SecretChange, TlsKind,
        TypedJump, TypedPassword, TypedSecrets, build_profile, secret_changes,
    };
    use crate::proxy::ProxyInput;

    fn server(host: &str, auth: SshAuthKind, secret: PasswordStorage) -> SshServerProfile {
        check_ssh_server(&SshServerInput {
            host: host.into(),
            port: "22".into(),
            user: "dev".into(),
            auth,
            key_file: "~/.ssh/id".into(),
            secret,
        })
        .unwrap()
    }

    fn password(host: &str) -> SshServerProfile {
        server(host, SshAuthKind::Password, PasswordStorage::Keychain)
    }

    fn jumps(servers: impl IntoIterator<Item = SshServerProfile>) -> JumpServers {
        let mut jumps = JumpServers::default();
        for server in servers {
            jumps.add(server).unwrap();
        }
        jumps
    }

    fn hosts(jumps: &JumpServers) -> Vec<&str> {
        jumps.iter().map(|jump| jump.server.host.as_str()).collect()
    }

    /// 점프 서버를 거쳐 에이전트로 로그인하는 연결.
    fn profile(jumps: JumpServers) -> ConnectionProfile {
        let input = ProfileInput {
            name: "점프".into(),
            kind: TargetKind::Network,
            host: "db".into(),
            port: "5432".into(),
            login: LoginMethod::Password,
            user: "app".into(),
            database: "app".into(),
            password: PasswordStorage::Ask,
            tls: TlsKind::Disable,
            ca_file: String::new(),
            client_cert: ClientCertInput::off(),
            path: String::new(),
            access: AccessMode::ReadWrite,
            tag: ConnectionTag::Untagged,
            commit: CommitMode::Auto,
            ssh: SshInput {
                enabled: true,
                server: SshServerInput {
                    host: "bastion".into(),
                    user: "me".into(),
                    auth: SshAuthKind::Agent,
                    ..SshServerInput::empty()
                },
                jumps,
            },
            proxy: ProxyInput::off(),
        };
        build_profile(ConnectionId(1), "postgres", &input).unwrap()
    }

    /// 점프 서버의 키체인 항목에 할 일. 그대로 두는 것은 뺀다.
    fn planned(
        previous: Option<&ConnectionProfile>,
        next: &ConnectionProfile,
        typed: &[TypedJump<'_>],
    ) -> Vec<String> {
        let typed = TypedSecrets {
            password: TypedPassword::Typed(""),
            proxy_password: "",
            ssh_password: "",
            ssh_passphrase: "",
            client_key_passphrase: "",
            jumps: typed,
        };
        let changes = secret_changes(previous, next, &typed);
        SecretKind::ALL
            .into_iter()
            .filter_map(|kind| {
                let (name, slot) = match kind {
                    SecretKind::JumpPassword(slot) => ("password", slot),
                    SecretKind::JumpPassphrase(slot) => ("passphrase", slot),
                    _ => return None,
                };
                let change = match changes.get(kind) {
                    SecretChange::Keep => return None,
                    SecretChange::Delete => "delete".to_owned(),
                    SecretChange::Set(secret) => format!("set:{}", secret.expose()),
                };
                Some(format!("{name} {} {change}", slot.number()))
            })
            .collect()
    }

    #[test]
    fn jump_servers_keep_their_slot() {
        let mut list = jumps(["a", "b", "c"].map(password));
        let slots: Vec<JumpSlot> = list.iter().map(|jump| jump.slot).collect();

        list.shift(slots[2], Shift::Earlier);
        list.shift(slots[0], Shift::Earlier);
        assert_eq!(hosts(&list), ["a", "c", "b"]);
        list.shift(slots[0], Shift::Later);
        assert_eq!(hosts(&list), ["c", "a", "b"]);
        list.shift(slots[1], Shift::Later);
        list.replace(slots[0], password("a2"));
        list.remove(slots[2]);

        assert_eq!(hosts(&list), ["a2", "b"]);
        assert_eq!(list.get(slots[0]), Some(&password("a2")));
        assert_eq!(list.get(slots[1]), Some(&password("b")));
        assert_eq!(list.get(slots[2]), None);
    }

    #[test]
    fn no_more_than_the_limit() {
        let mut list = jumps(["a", "b", "c", "d", "e"].map(password));

        assert_eq!(list.add(password("f")), None);
        assert_eq!(list.len(), MAX_JUMPS);
        list.remove(JumpSlot::ALL[1]);
        assert_eq!(list.add(password("f")), Some(JumpSlot::ALL[1]));
        assert_eq!(hosts(&list), ["a", "c", "d", "e", "f"]);
    }

    /// 순서를 바꾸거나 주소를 고치면 비밀값은 그대로고, 빼면 그 번호의 것만 지운다.
    #[test]
    fn jump_secrets_follow_the_slot() {
        let saved = jumps(["a", "b", "c"].map(password));
        let before = profile(saved.clone());
        assert_eq!(
            planned(None, &before, &[]),
            ["password 1 set:", "password 2 set:", "password 3 set:"]
        );

        let mut moved = saved.clone();
        moved.shift(JumpSlot::ALL[0], Shift::Later);
        moved.replace(JumpSlot::ALL[2], password("c2"));
        assert_eq!(planned(Some(&before), &profile(moved), &[]), [""; 0]);

        let mut fewer = saved.clone();
        fewer.remove(JumpSlot::ALL[1]);
        assert_eq!(
            planned(Some(&before), &profile(fewer), &[]),
            ["password 2 delete"]
        );

        let edited = |auth, secret| {
            let mut edited = saved.clone();
            edited.replace(JumpSlot::ALL[0], server("a", auth, secret));
            let typed = TypedJump {
                slot: JumpSlot::ALL[0],
                added: false,
                password: "pw",
                passphrase: "phrase",
            };
            planned(Some(&before), &profile(edited), &[typed])
        };
        let (keychain, ask) = (PasswordStorage::Keychain, PasswordStorage::Ask);
        assert_eq!(
            edited(SshAuthKind::Password, keychain),
            ["password 1 set:pw"]
        );
        assert_eq!(edited(SshAuthKind::Password, ask), ["password 1 delete"]);
        assert_eq!(edited(SshAuthKind::Agent, keychain), ["password 1 delete"]);
        assert_eq!(
            edited(SshAuthKind::Key, keychain),
            ["password 1 delete", "passphrase 1 set:phrase"]
        );
    }

    /// 지운 점프 서버의 번호를 받은 새 서버는 비밀값 칸이 비어 있어도 옛 비밀값을 이어받지 않는다.
    #[test]
    fn a_new_jump_server_never_inherits_a_secret() {
        let before = profile(jumps([password("old")]));
        let added = |auth, secret, text| {
            let next = profile(jumps([server("new", auth, secret)]));
            let typed = TypedJump {
                slot: JumpSlot::ALL[0],
                added: true,
                password: text,
                passphrase: text,
            };
            planned(Some(&before), &next, &[typed])
        };

        let (keychain, ask) = (PasswordStorage::Keychain, PasswordStorage::Ask);
        assert_eq!(
            added(SshAuthKind::Password, keychain, ""),
            ["password 1 set:"]
        );
        assert_eq!(
            added(SshAuthKind::Password, keychain, "pw"),
            ["password 1 set:pw"]
        );
        assert_eq!(added(SshAuthKind::Password, ask, ""), ["password 1 delete"]);
        assert_eq!(
            added(SshAuthKind::Key, keychain, ""),
            ["password 1 delete", "passphrase 1 set:"]
        );
        assert_eq!(added(SshAuthKind::Agent, ask, ""), ["password 1 delete"]);
    }

    /// 서버마다 제 비밀값만 받는다. 순서는 목록의 순서다.
    #[test]
    fn each_server_gets_its_own_secret() {
        let mut list = jumps([
            password("a"),
            server("b", SshAuthKind::Key, PasswordStorage::Ask),
            server("c", SshAuthKind::Agent, PasswordStorage::Ask),
        ]);
        list.shift(JumpSlot::ALL[1], Shift::Earlier);
        let saved = profile(list);
        let secrets: Secrets = SecretKind::ALL
            .into_iter()
            .map(|kind| (kind, Password::new(format!("{kind:?}"))))
            .collect();

        let Some(TunnelConfig::Ssh(config)) = saved.tunnel_config(&secrets) else {
            panic!("SSH 터널이어야 한다");
        };

        let secret = |server: &SshServer| match &server.auth {
            SshAuth::Password(secret) => format!("{} {}", server.host, secret.expose()),
            SshAuth::KeyFile { passphrase, .. } => {
                format!("{} {}", server.host, passphrase.expose())
            }
            SshAuth::Agent => format!("{} agent", server.host),
        };
        let sent: Vec<String> = config.jumps.iter().map(secret).collect();
        assert_eq!(
            sent,
            [
                "b JumpPassphrase(JumpSlot(2))",
                "a JumpPassword(JumpSlot(1))",
                "c agent"
            ]
        );
        assert_eq!(secret(&config.server), "bastion agent");
        // 묻거나 저장하는 비밀값도 쓰는 종류뿐이다.
        let used = saved.secret_kinds();
        assert_eq!(
            used,
            [
                SecretKind::Password,
                SecretKind::JumpPassphrase(JumpSlot::ALL[1]),
                SecretKind::JumpPassword(JumpSlot::ALL[0]),
            ]
        );
        for kind in SecretKind::ALL {
            assert_eq!(saved.secret_storage(kind).is_some(), used.contains(&kind));
        }
        let places: Vec<_> = used.iter().map(|kind| saved.secret_place(*kind)).collect();
        assert_eq!(places, [None, Some("b:22".into()), Some("a:22".into())]);
        assert_eq!(saved.ssh_secret_kind(), None);
        let ConnectionConfig { target, .. } = saved.config(&secrets);
        assert!(matches!(target, Target::Network(_)));
    }

    /// 점프 서버의 키 경로도 연결하기 전에 `~`를 푼다. 손으로 고친 파일의 상대 경로는 거절한다.
    #[test]
    fn jump_key_paths_are_resolved() {
        let keyed = server("a", SshAuthKind::Key, PasswordStorage::Ask);
        let home = Path::new(if cfg!(windows) {
            r"C:\home"
        } else {
            "/home/me"
        });

        let resolved = profile(jumps([keyed.clone()]))
            .with_home(Some(home))
            .unwrap();
        assert_eq!(
            resolved.jump(JumpSlot::ALL[0]).unwrap().auth,
            SshAuthProfile::KeyFile {
                path: home.join(".ssh/id")
            }
        );

        let relative = SshServerProfile {
            auth: SshAuthProfile::KeyFile { path: "id".into() },
            ..keyed
        };
        assert_eq!(
            profile(jumps([relative]))
                .with_home(Some(home))
                .unwrap_err(),
            PathError {
                field: PathField::JumpKeyFile,
                path: "id".into(),
                problem: PathProblem::Relative,
            }
        );
    }
}
