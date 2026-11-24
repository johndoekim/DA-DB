//! OS 키체인에 둔 연결 비밀번호.
//!
//! 항목 이름은 서비스 [`KEYCHAIN_SERVICE`], 사용자 `connection/{id}/password`다. 이름을 바꿔도
//! 비밀번호가 따라가게 연결 id를 쓴다. 다른 비밀값(SSH 등)도 `connection/{id}/...`로 같은 규칙을 따른다.
//!
//! 호출은 OS 호출이라 막힐 수 있다. 부르는 쪽이 UI 스레드 밖에서, 한 번에 하나씩 부른다. Windows 저장소는
//! 같은 항목을 여러 스레드에서 동시에 다루면 순서를 지키지 않는다.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use dadb_core::Password;
use keyring_core::{CredentialStore, Entry, Error};

use crate::profile::ConnectionId;

/// 키체인 항목의 서비스 이름.
pub const KEYCHAIN_SERVICE: &str = "DA-DB";

/// 키체인을 쓰지 못했다. 비밀값을 담지 않는다.
#[derive(Debug, Clone, thiserror::Error)]
pub enum KeychainError {
    /// 이 OS의 키체인 저장소를 아직 넣지 않았다.
    #[error("이 OS에서는 아직 키체인을 쓰지 않는다")]
    Unsupported,
    /// 키체인에 접근하지 못했다(권한, 정책, OS 오류 등).
    #[error("키체인에 접근하지 못했다: {0}")]
    Access(String),
    /// 저장된 값을 비밀번호로 읽을 수 없다. 읽은 바이트는 버린다.
    #[error("키체인에 저장된 값을 읽을 수 없다")]
    BadValue,
}

type MakeStore = fn() -> keyring_core::Result<Arc<CredentialStore>>;

/// 연결 비밀번호를 두는 OS 키체인.
pub struct Keychain {
    /// 저장소를 만드는 함수. `None`이면 이 OS에서는 키체인을 쓰지 않는다.
    make: Option<MakeStore>,
    /// 처음 쓸 때 만든 저장소. 앱을 띄울 때 만들지 않는다.
    store: OnceLock<Result<Arc<CredentialStore>, KeychainError>>,
    service: Box<str>,
    /// 항목을 만들 때 넘기는 저장소별 설정.
    modifiers: &'static [(&'static str, &'static str)],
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
        }
    }

    /// 이 OS에서 키체인을 쓸 수 있는지. 쓸 수 없으면 비밀번호는 연결할 때 묻는다.
    #[must_use]
    pub fn is_supported(&self) -> bool {
        self.make.is_some()
    }

    /// 연결의 비밀번호를 읽는다. 항목이 없으면 `None`이다.
    ///
    /// # Errors
    ///
    /// 키체인을 쓸 수 없거나 읽지 못하면 [`KeychainError`].
    pub fn get_password(&self, id: ConnectionId) -> Result<Option<Password>, KeychainError> {
        match self.entry(id)?.get_password() {
            Ok(password) => Ok(Some(Password::new(password))),
            Err(Error::NoEntry) => Ok(None),
            Err(err) => Err(keychain_error(err)),
        }
    }

    /// 연결의 비밀번호를 쓴다. 빈 비밀번호도 쓴다.
    ///
    /// # Errors
    ///
    /// 키체인을 쓸 수 없거나 쓰지 못하면 [`KeychainError`].
    pub fn set_password(&self, id: ConnectionId, password: &Password) -> Result<(), KeychainError> {
        self.entry(id)?
            .set_password(password.expose())
            .map_err(keychain_error)
    }

    /// 연결의 비밀번호 항목을 지운다. 항목이 없으면 그냥 넘어간다.
    ///
    /// # Errors
    ///
    /// 키체인을 쓸 수 없거나 지우지 못하면 [`KeychainError`].
    pub fn delete_password(&self, id: ConnectionId) -> Result<(), KeychainError> {
        match self.entry(id)?.delete_credential() {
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

    fn entry(&self, id: ConnectionId) -> Result<Entry, KeychainError> {
        let modifiers: HashMap<&str, &str> = self.modifiers.iter().copied().collect();
        self.store()?
            .build(
                &self.service,
                &password_account(id),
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
        }
    }

    /// 이 연결 항목의 다음 호출 한 번을 `failure`로 실패하게 한다.
    ///
    /// # Panics
    ///
    /// [`Keychain::in_memory`]가 아닌 키체인에 부르면 패닉한다(테스트의 잘못이다).
    pub fn fail_next(&self, id: ConnectionId, failure: InjectedFailure) {
        let entry = self.entry(id).expect("in_memory 키체인은 항목을 늘 만든다");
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

fn password_account(id: ConnectionId) -> String {
    format!("connection/{id}/password")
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
        Error::NoEntry => access("항목이 없다"),
        Error::BadStoreFormat(_) => access("키체인 저장소 형식이 맞지 않는다"),
        Error::TooLong(name, limit) => {
            KeychainError::Access(format!("{name}이(가) 너무 길다(최대 {limit})"))
        }
        Error::Invalid(name, reason) => KeychainError::Access(format!("{name}: {reason}")),
        Error::Ambiguous(_) => access("같은 이름의 항목이 여럿이다"),
        Error::NoDefaultStore => access("키체인 저장소가 없다"),
        Error::NotSupportedByStore(text) => KeychainError::Access(text),
        _ => access("알 수 없는 키체인 오류"),
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::Password;

    use super::{InjectedFailure, KEYCHAIN_SERVICE, Keychain, KeychainError};
    use crate::profile::ConnectionId;

    const ID: ConnectionId = ConnectionId(7);

    fn read(keychain: &Keychain, id: ConnectionId) -> Option<String> {
        keychain
            .get_password(id)
            .unwrap()
            .map(|password| password.expose().to_owned())
    }

    #[test]
    fn password_round_trip() {
        let keychain = Keychain::in_memory();

        keychain
            .set_password(ID, &Password::new("pw 한글 1"))
            .unwrap();

        assert_eq!(read(&keychain, ID).as_deref(), Some("pw 한글 1"));
    }

    #[test]
    fn empty_password_is_kept() {
        let keychain = Keychain::in_memory();

        keychain.set_password(ID, &Password::new("")).unwrap();

        assert_eq!(read(&keychain, ID).as_deref(), Some(""));
    }

    #[test]
    fn missing_entry_is_none() {
        assert_eq!(read(&Keychain::in_memory(), ID), None);
    }

    #[test]
    fn delete_missing_entry_is_ok() {
        Keychain::in_memory().delete_password(ID).unwrap();
    }

    #[test]
    fn delete_removes_entry() {
        let keychain = Keychain::in_memory();
        keychain.set_password(ID, &Password::new("pw")).unwrap();

        keychain.delete_password(ID).unwrap();

        assert_eq!(read(&keychain, ID), None);
    }

    #[test]
    fn entries_are_separate_per_connection() {
        let keychain = Keychain::in_memory();
        keychain
            .set_password(ConnectionId(1), &Password::new("one"))
            .unwrap();
        keychain
            .set_password(ConnectionId(2), &Password::new("two"))
            .unwrap();

        keychain.delete_password(ConnectionId(1)).unwrap();

        assert_eq!(read(&keychain, ConnectionId(1)), None);
        assert_eq!(read(&keychain, ConnectionId(2)).as_deref(), Some("two"));
    }

    #[test]
    fn entries_are_named_by_connection_id() {
        let keychain = Keychain::in_memory();
        keychain
            .set_password(ConnectionId(42), &Password::new("pw-42"))
            .unwrap();

        let entry = keychain
            .store()
            .unwrap()
            .build(KEYCHAIN_SERVICE, "connection/42/password", None)
            .unwrap();

        assert_eq!(entry.get_password().unwrap(), "pw-42");
    }

    #[test]
    fn bad_value_error_has_no_secret() {
        let keychain = Keychain::in_memory();
        keychain.fail_next(ID, InjectedFailure::BadValue);

        let err = keychain.get_password(ID).unwrap_err();

        assert!(matches!(err, KeychainError::BadValue), "{err:?}");
        let shown = format!("{err} {err:?}");
        assert!(!shown.contains("s3cr3t-injected"), "{shown}");
        assert!(!shown.contains("115, 51"), "{shown}");
    }

    #[test]
    fn access_error_is_reported() {
        let keychain = Keychain::in_memory();
        keychain.fail_next(ID, InjectedFailure::Access);

        let err = keychain.get_password(ID).unwrap_err();

        assert!(matches!(err, KeychainError::Access(_)), "{err:?}");
        assert!(
            err.to_string().starts_with("키체인에 접근하지 못했다"),
            "{err}"
        );
    }

    #[test]
    fn injected_failure_happens_once() {
        let keychain = Keychain::in_memory();
        keychain.set_password(ID, &Password::new("pw")).unwrap();
        keychain.fail_next(ID, InjectedFailure::Access);

        assert!(keychain.get_password(ID).is_err());
        assert_eq!(read(&keychain, ID).as_deref(), Some("pw"));
    }

    #[test]
    fn unsupported_keychain_refuses_everything() {
        let keychain = Keychain::unsupported();

        assert!(!keychain.is_supported());
        assert!(matches!(
            keychain.get_password(ID),
            Err(KeychainError::Unsupported)
        ));
        assert!(matches!(
            keychain.set_password(ID, &Password::new("pw")),
            Err(KeychainError::Unsupported)
        ));
        assert!(matches!(
            keychain.delete_password(ID),
            Err(KeychainError::Unsupported)
        ));
        assert_eq!(
            KeychainError::Unsupported.to_string(),
            "이 OS에서는 아직 키체인을 쓰지 않는다"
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
                let _ = self.0.delete_password(ID);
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
            .set_password(ID, &Password::new("pw 한글 1"))
            .unwrap();
        assert_eq!(read(&keychain, ID).as_deref(), Some("pw 한글 1"));
        let attributes = keychain.entry(ID).unwrap().get_attributes().unwrap();
        assert_eq!(attributes["persistence"], "Local");

        keychain.set_password(ID, &Password::new("")).unwrap();
        assert_eq!(read(&keychain, ID).as_deref(), Some(""));

        keychain.delete_password(ID).unwrap();
        assert_eq!(read(&keychain, ID), None);
    }
}
