//! DA-DB의 설정 파일과 비밀값.
//!
//! 저장된 연결 목록(`connections.toml`)을 읽고 쓰고, 연결 입력값을 검증한다. 비밀번호는 이 파일에
//! 두지 않는다. 화면(`dadb-app`)은 파일과 키체인을 이 크레이트를 통해서만 다룬다.

#![warn(missing_docs)]

mod file;
mod keychain;
mod profile;

pub use file::{
    CONNECTIONS_FILE, FORMAT_VERSION, LoadError, SaveError, default_config_dir, load_connections,
    parse_connections, render_connections, save_connections,
};
#[cfg(any(test, feature = "test-support"))]
pub use keychain::InjectedFailure;
pub use keychain::{KEYCHAIN_SERVICE, Keychain, KeychainError};
pub use profile::{
    ConnectionId, ConnectionProfile, ConnectionTag, FieldError, NetworkProfile, PasswordStorage,
    ProfileInput, ProfileTarget, SecretChange, TlsKind, build_profile, connection_label,
    secret_change,
};
