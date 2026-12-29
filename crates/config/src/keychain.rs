//! OS 키체인에 둔 연결의 비밀값: DB 비밀번호, SSH 비밀번호, SSH 키 암호, 클라이언트 인증서의 키 암호, 프록시 비밀번호,
//! 점프 서버의 비밀번호와 키 암호.
//!
//! 항목 이름은 서비스 [`KEYCHAIN_SERVICE`], 사용자 `connection/{id}/{종류}`다([`SecretKind`]). 이름을 바꿔도
//! 비밀값이 따라가게 연결 id를 쓴다.
//!
//! 호출은 OS 호출이라 막힐 수 있다. 부르는 쪽이 UI 스레드 밖에서, 한 번에 하나씩 부른다. Windows 저장소는
//! 같은 항목을 여러 스레드에서 동시에 다루면 순서를 지키지 않는다.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use dadb_core::{Password, tr, tr_format};
use keyring_core::{CredentialStore, Entry, Error};

use crate::profile::ConnectionId;
use crate::ssh::{JumpSlot, MAX_JUMPS};

/// 키체인 항목의 서비스 이름.
pub const KEYCHAIN_SERVICE: &str = "DA-DB";

/// 연결 하나가 키체인에 두는 비밀값의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecretKind {
    /// DB 비밀번호.
    Password,
    /// SSH 비밀번호.
    SshPassword,
    /// SSH 개인 키의 암호.
    SshPassphrase,
    /// 클라이언트 인증서 개인 키의 암호(#182).
    ClientKeyPassphrase,
    /// 프록시 비밀번호(#184).
    ProxyPassword,
    /// 이 번호의 점프 서버의 비밀번호(#183).
    JumpPassword(JumpSlot),
    /// 이 번호의 점프 서버에 쓰는 개인 키의 암호.
    JumpPassphrase(JumpSlot),
}

/// 점프 서버의 것이 아닌 종류의 수.
const FIXED_KINDS: usize = 5;

impl SecretKind {
    /// 모든 종류. 연결을 지울 때 모두 지운다.
    pub const ALL: [SecretKind; FIXED_KINDS + 2 * MAX_JUMPS] = {
        let mut all = [SecretKind::Password; FIXED_KINDS + 2 * MAX_JUMPS];
        all[1] = SecretKind::SshPassword;
        all[2] = SecretKind::SshPassphrase;
        all[3] = SecretKind::ClientKeyPassphrase;
        all[4] = SecretKind::ProxyPassword;
        let mut at = 0;
        while at < MAX_JUMPS {
            all[FIXED_KINDS + at] = SecretKind::JumpPassword(JumpSlot::ALL[at]);
            all[FIXED_KINDS + MAX_JUMPS + at] = SecretKind::JumpPassphrase(JumpSlot::ALL[at]);
            at += 1;
        }
        all
    };

    /// 점프 서버의 비밀값이면 그 번호.
    #[must_use]
    pub fn jump(self) -> Option<JumpSlot> {
        match self {
            Self::JumpPassword(slot) | Self::JumpPassphrase(slot) => Some(slot),
            Self::Password
            | Self::SshPassword
            | Self::SshPassphrase
            | Self::ClientKeyPassphrase
            | Self::ProxyPassword => None,
        }
    }

    /// [`SecretKind::ALL`]에서의 자리.
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Password => 0,
            Self::SshPassword => 1,
            Self::SshPassphrase => 2,
            Self::ClientKeyPassphrase => 3,
            Self::ProxyPassword => 4,
            Self::JumpPassword(slot) => FIXED_KINDS + slot.index(),
            Self::JumpPassphrase(slot) => FIXED_KINDS + MAX_JUMPS + slot.index(),
        }
    }

    /// 화면에 보일 이름.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Password => tr!("비밀번호", "password"),
            Self::SshPassword => tr!("SSH 비밀번호", "SSH password"),
            Self::SshPassphrase => tr!("SSH 키 암호", "SSH key passphrase"),
            Self::ClientKeyPassphrase => {
                tr!(
                    "클라이언트 인증서 키 암호",
                    "client certificate key passphrase"
                )
            }
            Self::ProxyPassword => tr!("프록시 비밀번호", "proxy password"),
            Self::JumpPassword(_) => tr!("점프 서버 비밀번호", "jump server password"),
            Self::JumpPassphrase(_) => tr!("점프 서버 키 암호", "jump server key passphrase"),
        }
    }

    /// 키체인 항목의 사용자 이름. 저장된 항목과의 약속이라 바꾸지 않는다.
    fn account(self, id: ConnectionId) -> String {
        let name = match self {
            Self::Password => "password",
            Self::SshPassword => "ssh-password",
            Self::SshPassphrase => "ssh-passphrase",
            Self::ClientKeyPassphrase => "client-key-passphrase",
            Self::ProxyPassword => "proxy-password",
            Self::JumpPassword(slot) => {
                return format!("connection/{id}/jump-{}-password", slot.number());
            }
            Self::JumpPassphrase(slot) => {
                return format!("connection/{id}/jump-{}-passphrase", slot.number());
            }
        };
        format!("connection/{id}/{name}")
    }
}

/// 연결 하나의 비밀값. 종류마다 많아야 하나다. 비밀값을 모으는 곳과 쓰는 곳이 종류로만 주고받는다.
#[derive(Debug, Clone, Default)]
pub struct Secrets([Option<Password>; SecretKind::ALL.len()]);

impl Secrets {
    /// DB 비밀번호 하나만 있는 것.
    #[must_use]
    pub fn password(password: Password) -> Self {
        Self::from_iter([(SecretKind::Password, password)])
    }

    /// `kind`의 비밀값을 넣는다. 있던 것은 바꾼다.
    pub fn set(&mut self, kind: SecretKind, secret: Password) {
        self.0[kind.index()] = Some(secret);
    }

    /// `kind`의 비밀값. 모으지 못했거나 그 연결이 쓰지 않으면 `None`이다.
    #[must_use]
    pub fn get(&self, kind: SecretKind) -> Option<&Password> {
        self.0[kind.index()].as_ref()
    }

    /// `other`를 더한다. 같은 종류가 둘 다 있으면 `other`의 것이다.
    #[must_use]
    pub fn merged(mut self, other: Self) -> Self {
        for (ours, theirs) in self.0.iter_mut().zip(other.0) {
            if theirs.is_some() {
                *ours = theirs;
            }
        }
        self
    }

    /// `kind`의 비밀값의 사본. 없으면 빈 값이다. 서버나 키가 빈 값을 거절하면 그 까닭이 화면에 나온다.
    pub(crate) fn or_empty(&self, kind: SecretKind) -> Password {
        self.get(kind).cloned().unwrap_or_else(|| Password::new(""))
    }

    /// 종류마다 하나씩. 순서는 [`SecretKind::ALL`]과 같다.
    pub(crate) fn into_each(self) -> [Option<Password>; SecretKind::ALL.len()] {
        self.0
    }
}

impl FromIterator<(SecretKind, Password)> for Secrets {
    fn from_iter<I: IntoIterator<Item = (SecretKind, Password)>>(secrets: I) -> Self {
        let mut all = Self::default();
        for (kind, secret) in secrets {
            all.set(kind, secret);
        }
        all
    }
}

/// 키체인을 쓰지 못했다. 비밀값을 담지 않는다.
#[derive(Debug, Clone, thiserror::Error)]
pub enum KeychainError {
    /// 이 OS의 키체인 저장소를 아직 넣지 않았다.
    #[error("{}", tr!(
        "이 OS에서는 아직 키체인을 쓰지 않습니다",
        "The keychain is not supported on this OS yet"
    ))]
    Unsupported,
    /// 키체인에 접근하지 못했다(권한, 정책, OS 오류 등).
    #[error("{}", tr_format!(
        "키체인에 접근하지 못했습니다: {0}",
        "Could not access the keychain: {0}",
        .0
    ))]
    Access(String),
    /// 저장된 값을 비밀번호로 읽을 수 없다. 읽은 바이트는 버린다.
    #[error("{}", tr!(
        "키체인에 저장된 값을 읽을 수 없습니다",
        "Could not read the value stored in the keychain"
    ))]
    BadValue,
}

type MakeStore = fn() -> keyring_core::Result<Arc<CredentialStore>>;

/// 연결의 비밀값을 두는 OS 키체인.
pub struct Keychain {
    /// 저장소를 만드는 함수. `None`이면 이 OS에서는 키체인을 쓰지 않는다.
    make: Option<MakeStore>,
    /// 처음 쓸 때 만든 저장소. 앱을 띄울 때 만들지 않는다.
    store: OnceLock<Result<Arc<CredentialStore>, KeychainError>>,
    service: Box<str>,
    /// 항목을 만들 때 넘기는 저장소별 설정.
    modifiers: &'static [(&'static str, &'static str)],
    /// 테스트가 계속 실패하게 한 항목(#72).
    #[cfg(any(test, feature = "test-support"))]
    failing: std::sync::Mutex<Vec<(ConnectionId, SecretKind)>>,
}

/// Windows 자격 증명은 이 PC에만 둔다. 기본값(Enterprise)은 로밍 프로필로 다른 PC에 퍼진다.
#[cfg(windows)]
const WINDOWS_MODIFIERS: &[(&str, &str)] = &[("persistence", "Local")];

impl Keychain {
    /// 이 OS의 키체인. Windows는 자격 증명 관리자이고, 그 밖의 OS는 아직 쓰지 않는다.
    #[must_use]
    pub fn platform() -> Self {
        #[cfg(windows)]
        {
            Self::windows_with_service(KEYCHAIN_SERVICE)
        }
        #[cfg(not(windows))]
        {
            Self::unsupported()
        }
    }

    /// 키체인을 쓰지 않는다. 모든 호출이 [`KeychainError::Unsupported`]다.
    #[must_use]
    pub fn unsupported() -> Self {
        Self {
            make: None,
            store: OnceLock::new(),
            service: KEYCHAIN_SERVICE.into(),
            modifiers: &[],
            #[cfg(any(test, feature = "test-support"))]
            failing: std::sync::Mutex::default(),
        }
    }

    #[cfg(windows)]
    fn windows_with_service(service: &str) -> Self {
        fn make() -> keyring_core::Result<Arc<CredentialStore>> {
            let store: Arc<CredentialStore> = windows_native_keyring_store::Store::new()?;
            Ok(store)
        }
        Self {
            make: Some(make),
            store: OnceLock::new(),
            service: service.into(),
            modifiers: WINDOWS_MODIFIERS,
            #[cfg(any(test, feature = "test-support"))]
            failing: std::sync::Mutex::default(),
        }
    }

    /// 이 OS에서 키체인을 쓸 수 있는지. 쓸 수 없으면 비밀번호는 연결할 때 묻는다.
    #[must_use]
    pub fn is_supported(&self) -> bool {
        self.make.is_some()
    }

    /// 연결의 비밀값을 읽는다. 항목이 없으면 `None`이다.
    ///
    /// # Errors
    ///
    /// 키체인을 쓸 수 없거나 읽지 못하면 [`KeychainError`].
    pub fn get_secret(
        &self,
        id: ConnectionId,
        kind: SecretKind,
    ) -> Result<Option<Password>, KeychainError> {
        match self.entry(id, kind)?.get_password() {
            Ok(password) => Ok(Some(Password::new(password))),
            Err(Error::NoEntry) => Ok(None),
            Err(err) => Err(keychain_error(err)),
        }
    }

    /// 연결의 비밀값을 쓴다. 빈 값도 쓴다.
    ///
    /// # Errors
    ///
    /// 키체인을 쓸 수 없거나 쓰지 못하면 [`KeychainError`].
    pub fn set_secret(
        &self,
        id: ConnectionId,
        kind: SecretKind,
        secret: &Password,
    ) -> Result<(), KeychainError> {
        self.entry(id, kind)?
            .set_password(secret.expose())
            .map_err(keychain_error)
    }

    /// 연결의 비밀값 항목을 지운다. 항목이 없으면 그냥 넘어간다.
    ///
    /// # Errors
    ///
    /// 키체인을 쓸 수 없거나 지우지 못하면 [`KeychainError`].
    pub fn delete_secret(&self, id: ConnectionId, kind: SecretKind) -> Result<(), KeychainError> {
        match self.entry(id, kind)?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(err) => Err(keychain_error(err)),
        }
    }

    fn store(&self) -> Result<&Arc<CredentialStore>, KeychainError> {
        let make = self.make.ok_or(KeychainError::Unsupported)?;
        self.store
            .get_or_init(|| make().map_err(keychain_error))
            .as_ref()
            .map_err(Clone::clone)
    }

    fn entry(&self, id: ConnectionId, kind: SecretKind) -> Result<Entry, KeychainError> {
        #[cfg(any(test, feature = "test-support"))]
        self.injected(id, kind)?;
        let modifiers: HashMap<&str, &str> = self.modifiers.iter().copied().collect();
        self.store()?
            .build(
                &self.service,
                &kind.account(id),
                (!modifiers.is_empty()).then_some(&modifiers),
            )
            .map_err(keychain_error)
    }
}

/// 테스트가 일부러 일으키는 키체인 실패.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, Copy)]
pub enum InjectedFailure {
    /// OS 오류(`PlatformFailure`).
    Access,
    /// 비밀번호로 읽을 수 없는 값(`BadEncoding`). 비밀값처럼 보이는 바이트를 담는다.
    BadValue,
}

#[cfg(any(test, feature = "test-support"))]
impl Keychain {
    /// 프로세스 메모리에만 두는 키체인. 테스트가 실제 키체인을 건드리지 않게 쓴다.
    #[must_use]
    pub fn in_memory() -> Self {
        fn make() -> keyring_core::Result<Arc<CredentialStore>> {
            let store: Arc<CredentialStore> = keyring_core::mock::Store::new()?;
            Ok(store)
        }
        Self {
            make: Some(make),
            store: OnceLock::new(),
            service: KEYCHAIN_SERVICE.into(),
            modifiers: &[],
            #[cfg(any(test, feature = "test-support"))]
            failing: std::sync::Mutex::default(),
        }
    }

    /// 이 연결 항목의 호출(읽기, 쓰기, 지우기)이 [`Keychain::stop_failing`]까지 모두 접근 실패다(#72).
    /// [`Keychain::fail_next`]와 달리 한 작업 안의 쓰기와 지우기를 함께 실패하게 할 수 있다.
    pub fn fail_always(&self, id: ConnectionId, kind: SecretKind) {
        self.failing().push((id, kind));
    }

    /// [`Keychain::fail_always`]를 멈춘다.
    pub fn stop_failing(&self, id: ConnectionId, kind: SecretKind) {
        self.failing().retain(|item| *item != (id, kind));
    }

    fn failing(&self) -> std::sync::MutexGuard<'_, Vec<(ConnectionId, SecretKind)>> {
        self.failing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn injected(&self, id: ConnectionId, kind: SecretKind) -> Result<(), KeychainError> {
        if self.failing().contains(&(id, kind)) {
            return Err(KeychainError::Access("injected failure".into()));
        }
        Ok(())
    }

    /// 이 연결 항목의 다음 호출 한 번을 `failure`로 실패하게 한다.
    ///
    /// # Panics
    ///
    /// [`Keychain::in_memory`]가 아닌 키체인에 부르면 패닉한다(테스트의 잘못이다).
    pub fn fail_next(&self, id: ConnectionId, kind: SecretKind, failure: InjectedFailure) {
        let entry = self
            .entry(id, kind)
            .expect("in_memory 키체인은 항목을 늘 만든다");
        let credential = entry
            .as_any()
            .downcast_ref::<keyring_core::mock::Cred>()
            .expect("fail_next는 in_memory 키체인에만 쓴다");
        credential.set_error(match failure {
            InjectedFailure::Access => Error::PlatformFailure("injected failure".into()),
            InjectedFailure::BadValue => Error::BadEncoding(b"s3cr3t-injected".to_vec()),
        });
    }
}

/// `keyring_core` 에러를 비밀값 없는 에러로 바꾼다. 값을 담은 갈래(`BadEncoding`, `BadDataFormat`)는
/// 그 바이트를 버린다.
fn keychain_error(err: Error) -> KeychainError {
    let access = |text: &str| KeychainError::Access(text.to_owned());
    match err {
        Error::PlatformFailure(source) | Error::NoStorageAccess(source) => {
            KeychainError::Access(source.to_string())
        }
        Error::BadEncoding(_) | Error::BadDataFormat(_, _) => KeychainError::BadValue,
        Error::NoEntry => access(tr!("항목이 없습니다", "The entry does not exist")),
        Error::BadStoreFormat(_) => access(tr!(
            "키체인 저장소 형식이 맞지 않습니다",
            "The keychain store format is not valid"
        )),
        Error::TooLong(name, limit) => KeychainError::Access(tr_format!(
            "{name}이(가) 너무 깁니다(최대 {limit})",
            "{name} is too long (maximum {limit})"
        )),
        Error::Invalid(name, reason) => KeychainError::Access(format!("{name}: {reason}")),
        Error::Ambiguous(_) => access(tr!(
            "이름이 같은 항목이 여럿입니다",
            "More than one entry has this name"
        )),
        Error::NoDefaultStore => access(tr!(
            "키체인 저장소가 없습니다",
            "There is no keychain store"
        )),
        Error::NotSupportedByStore(text) => KeychainError::Access(text),
        _ => access(tr!("알 수 없는 키체인 오류", "Unknown keychain error")),
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::Password;

    use super::{InjectedFailure, KEYCHAIN_SERVICE, Keychain, KeychainError, SecretKind, Secrets};
    use crate::profile::ConnectionId;
    use crate::ssh::{JumpSlot, MAX_JUMPS};

    const ID: ConnectionId = ConnectionId(7);

    fn read(keychain: &Keychain, id: ConnectionId) -> Option<String> {
        keychain
            .get_secret(id, SecretKind::Password)
            .unwrap()
            .map(|password| password.expose().to_owned())
    }

    /// 종류마다 자리가 하나씩이다. 겹치면 한 서버의 비밀번호를 다른 서버에 보낸다.
    #[test]
    fn every_kind_has_its_own_place() {
        let all: Secrets = SecretKind::ALL
            .into_iter()
            .map(|kind| (kind, Password::new(format!("{kind:?}"))))
            .collect();

        for kind in SecretKind::ALL {
            let secret = all.get(kind).map(Password::expose);
            assert_eq!(secret, Some(format!("{kind:?}").as_str()));
        }
    }

    /// 키체인에서 얻은 것과 물어서 얻은 것을 합친다. 한쪽에만 있는 종류는 그대로다.
    #[test]
    fn merged_secrets_keep_their_kind() {
        let secrets = |all: &[(SecretKind, &str)]| -> Secrets {
            all.iter()
                .map(|(kind, text)| (*kind, Password::new(*text)))
                .collect()
        };
        let stored = secrets(&[
            (SecretKind::Password, "db"),
            (SecretKind::SshPassphrase, "ssh"),
        ]);
        let typed = secrets(&[
            (SecretKind::SshPassphrase, "ssh 2"),
            (SecretKind::ClientKeyPassphrase, "cert"),
        ]);

        let all = stored.merged(typed);

        let shown = SecretKind::ALL.map(|kind| all.get(kind).map(Password::expose));
        assert_eq!(shown[..4], [Some("db"), None, Some("ssh 2"), Some("cert")]);
        assert_eq!(shown[4..], [None; 1 + 2 * MAX_JUMPS]);
    }

    #[test]
    fn password_round_trip() {
        let keychain = Keychain::in_memory();

        keychain
            .set_secret(ID, SecretKind::Password, &Password::new("pw 한글 1"))
            .unwrap();

        assert_eq!(read(&keychain, ID).as_deref(), Some("pw 한글 1"));
    }

    #[test]
    fn empty_password_is_kept() {
        let keychain = Keychain::in_memory();

        keychain
            .set_secret(ID, SecretKind::Password, &Password::new(""))
            .unwrap();

        assert_eq!(read(&keychain, ID).as_deref(), Some(""));
    }

    #[test]
    fn missing_entry_is_none() {
        assert_eq!(read(&Keychain::in_memory(), ID), None);
    }

    #[test]
    fn delete_missing_entry_is_ok() {
        Keychain::in_memory()
            .delete_secret(ID, SecretKind::Password)
            .unwrap();
    }

    #[test]
    fn delete_removes_entry() {
        let keychain = Keychain::in_memory();
        keychain
            .set_secret(ID, SecretKind::Password, &Password::new("pw"))
            .unwrap();

        keychain.delete_secret(ID, SecretKind::Password).unwrap();

        assert_eq!(read(&keychain, ID), None);
    }

    #[test]
    fn entries_are_separate_per_connection() {
        let keychain = Keychain::in_memory();
        keychain
            .set_secret(ConnectionId(1), SecretKind::Password, &Password::new("one"))
            .unwrap();
        keychain
            .set_secret(ConnectionId(2), SecretKind::Password, &Password::new("two"))
            .unwrap();

        keychain
            .delete_secret(ConnectionId(1), SecretKind::Password)
            .unwrap();

        assert_eq!(read(&keychain, ConnectionId(1)), None);
        assert_eq!(read(&keychain, ConnectionId(2)).as_deref(), Some("two"));
    }

    #[test]
    fn entries_are_named_by_connection_id() {
        let keychain = Keychain::in_memory();
        keychain
            .set_secret(
                ConnectionId(42),
                SecretKind::Password,
                &Password::new("pw-42"),
            )
            .unwrap();

        let entry = keychain
            .store()
            .unwrap()
            .build(KEYCHAIN_SERVICE, "connection/42/password", None)
            .unwrap();

        assert_eq!(entry.get_password().unwrap(), "pw-42");
    }

    /// 항목 이름은 저장된 키체인과의 약속이라 바꾸지 않는다.
    #[test]
    fn ssh_entries_have_their_own_names() {
        let keychain = Keychain::in_memory();
        for (kind, account) in [
            (SecretKind::Password, "connection/42/password"),
            (SecretKind::SshPassword, "connection/42/ssh-password"),
            (SecretKind::SshPassphrase, "connection/42/ssh-passphrase"),
            (
                SecretKind::ClientKeyPassphrase,
                "connection/42/client-key-passphrase",
            ),
            (SecretKind::ProxyPassword, "connection/42/proxy-password"),
            (
                SecretKind::JumpPassword(JumpSlot::ALL[0]),
                "connection/42/jump-1-password",
            ),
            (
                SecretKind::JumpPassphrase(JumpSlot::ALL[4]),
                "connection/42/jump-5-passphrase",
            ),
        ] {
            keychain
                .set_secret(ConnectionId(42), kind, &Password::new(account))
                .unwrap();

            let entry = keychain
                .store()
                .unwrap()
                .build(KEYCHAIN_SERVICE, account, None)
                .unwrap();
            assert_eq!(entry.get_password().unwrap(), account);
        }
        keychain
            .delete_secret(ConnectionId(42), SecretKind::SshPassword)
            .unwrap();
        for (kind, left) in [
            (SecretKind::Password, true),
            (SecretKind::SshPassword, false),
            (SecretKind::SshPassphrase, true),
        ] {
            let secret = keychain.get_secret(ConnectionId(42), kind).unwrap();
            assert_eq!(secret.is_some(), left, "{kind:?}");
        }
    }

    #[test]
    fn bad_value_error_has_no_secret() {
        let keychain = Keychain::in_memory();
        keychain.fail_next(ID, SecretKind::Password, InjectedFailure::BadValue);

        let err = keychain.get_secret(ID, SecretKind::Password).unwrap_err();

        assert!(matches!(err, KeychainError::BadValue), "{err:?}");
        let shown = format!("{err} {err:?}");
        assert!(!shown.contains("s3cr3t-injected"), "{shown}");
        assert!(!shown.contains("115, 51"), "{shown}");
    }

    #[test]
    fn access_error_is_reported() {
        let keychain = Keychain::in_memory();
        keychain.fail_next(ID, SecretKind::Password, InjectedFailure::Access);

        let err = keychain.get_secret(ID, SecretKind::Password).unwrap_err();

        assert!(matches!(err, KeychainError::Access(_)), "{err:?}");
        assert!(
            err.to_string().starts_with("키체인에 접근하지 못했습니다"),
            "{err}"
        );
    }

    #[test]
    fn injected_failure_happens_once() {
        let keychain = Keychain::in_memory();
        keychain
            .set_secret(ID, SecretKind::Password, &Password::new("pw"))
            .unwrap();
        keychain.fail_next(ID, SecretKind::Password, InjectedFailure::Access);

        assert!(keychain.get_secret(ID, SecretKind::Password).is_err());
        assert_eq!(read(&keychain, ID).as_deref(), Some("pw"));
    }

    /// 계속 실패하게 하면 읽기·쓰기·지우기가 모두 실패하고, 멈추면 다시 된다(#72). 다른 항목은 그대로다.
    #[test]
    fn fail_always_fails_every_call_until_stopped() {
        let keychain = Keychain::in_memory();
        let other = ConnectionId(43);
        keychain
            .set_secret(ID, SecretKind::Password, &Password::new("pw"))
            .unwrap();
        keychain.fail_always(ID, SecretKind::Password);

        assert!(keychain.get_secret(ID, SecretKind::Password).is_err());
        assert!(
            keychain
                .set_secret(ID, SecretKind::Password, &Password::new("new"))
                .is_err()
        );
        assert!(keychain.delete_secret(ID, SecretKind::Password).is_err());
        assert!(keychain.get_secret(ID, SecretKind::Password).is_err());
        keychain
            .set_secret(other, SecretKind::Password, &Password::new("x"))
            .unwrap();

        keychain.stop_failing(ID, SecretKind::Password);

        assert_eq!(read(&keychain, ID).as_deref(), Some("pw"));
    }

    #[test]
    fn unsupported_keychain_refuses_everything() {
        let keychain = Keychain::unsupported();

        assert!(!keychain.is_supported());
        assert!(matches!(
            keychain.get_secret(ID, SecretKind::Password),
            Err(KeychainError::Unsupported)
        ));
        assert!(matches!(
            keychain.set_secret(ID, SecretKind::Password, &Password::new("pw")),
            Err(KeychainError::Unsupported)
        ));
        assert!(matches!(
            keychain.delete_secret(ID, SecretKind::Password),
            Err(KeychainError::Unsupported)
        ));
        assert_eq!(
            KeychainError::Unsupported.to_string(),
            "이 OS에서는 아직 키체인을 쓰지 않습니다"
        );
    }

    #[test]
    fn in_memory_keychain_is_supported() {
        assert!(Keychain::in_memory().is_supported());
    }

    /// 실제 Windows 자격 증명 관리자. 테스트 전용 서비스 이름을 쓰고, 끝나면(실패해도) 항목을 지운다.
    #[cfg(windows)]
    #[test]
    fn windows_keychain_round_trip() {
        struct Cleanup<'a>(&'a Keychain);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let _ = self.0.delete_secret(ID, SecretKind::Password);
            }
        }

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let keychain = Keychain::windows_with_service(&format!("DA-DB-test-{nanos}"));
        let _cleanup = Cleanup(&keychain);
        assert!(keychain.is_supported());

        keychain
            .set_secret(ID, SecretKind::Password, &Password::new("pw 한글 1"))
            .unwrap();
        assert_eq!(read(&keychain, ID).as_deref(), Some("pw 한글 1"));
        let attributes = keychain
            .entry(ID, SecretKind::Password)
            .unwrap()
            .get_attributes()
            .unwrap();
        assert_eq!(attributes["persistence"], "Local");

        keychain
            .set_secret(ID, SecretKind::Password, &Password::new(""))
            .unwrap();
        assert_eq!(read(&keychain, ID).as_deref(), Some(""));

        keychain.delete_secret(ID, SecretKind::Password).unwrap();
        assert_eq!(read(&keychain, ID), None);
    }
}
