//! 저장된 연결의 SSH 터널 설정과 입력값 검증.

use std::path::PathBuf;

use dadb_core::tr;
use serde::{Deserialize, Serialize};

use crate::path::{clean_path, is_usable_path};
use crate::profile::{FieldError, PasswordStorage, parse_port};

/// SSH의 기본 포트. 새 연결 폼의 처음 값이다.
pub const SSH_DEFAULT_PORT: u16 = 22;

/// 저장된 SSH 터널 설정. 비밀값은 담지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshProfile {
    /// SSH 서버의 호스트 이름이나 IP 주소.
    pub host: String,
    /// SSH 서버의 포트.
    pub port: u16,
    /// SSH 사용자 이름.
    pub user: String,
    /// 인증 방식.
    pub auth: SshAuthProfile,
    /// 비밀번호나 키 암호를 두는 곳.
    pub secret: PasswordStorage,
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
}

/// SSH 인증 방식의 종류. 화면의 선택 상자와 연결 파일의 `auth` 칸이 쓴다. 키 파일 경로는 담지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SshAuthKind {
    /// 비밀번호.
    Password,
    /// 개인 키 파일.
    Key,
}

impl SshAuthKind {
    /// 화면에 보이는 순서.
    pub const ALL: [SshAuthKind; 2] = [SshAuthKind::Password, SshAuthKind::Key];

    /// 방식의 종류.
    #[must_use]
    pub fn of(auth: &SshAuthProfile) -> Self {
        match auth {
            SshAuthProfile::Password => Self::Password,
            SshAuthProfile::KeyFile { .. } => Self::Key,
        }
    }

    /// 화면에 보일 이름.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Password => tr!("비밀번호", "Password"),
            Self::Key => tr!("개인 키 파일", "Private key file"),
        }
    }
}

/// 편집 대화상자의 SSH 칸 그대로.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshInput {
    /// 터널로 연결하는지. 끄면 나머지 칸은 쓰지 않는다.
    pub enabled: bool,
    /// SSH 호스트.
    pub host: String,
    /// SSH 포트(숫자 문자열).
    pub port: String,
    /// SSH 사용자 이름.
    pub user: String,
    /// 인증 방식.
    pub auth: SshAuthKind,
    /// 키 파일 경로. 비밀번호 방식이면 쓰지 않는다.
    pub key_file: String,
    /// 비밀번호나 키 암호를 두는 곳.
    pub secret: PasswordStorage,
}

impl SshInput {
    /// 터널을 쓰지 않는 입력값.
    #[must_use]
    pub fn off() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            port: SSH_DEFAULT_PORT.to_string(),
            user: String::new(),
            auth: SshAuthKind::Password,
            key_file: String::new(),
            secret: PasswordStorage::Keychain,
        }
    }
}

/// 입력값으로 SSH 설정을 만든다. 터널을 껐으면 `None`이고 다른 칸은 보지 않는다. 앞뒤 공백은 지운다. 키 파일은
/// 따옴표 한 쌍도 벗기고, 절대 경로이거나 `~`로 시작해야 한다(#72).
///
/// `db_host`가 이 PC의 유닉스 소켓(`/…`)이면 터널과 함께 쓸 수 없다.
pub(crate) fn ssh_profile(
    input: &SshInput,
    db_host: &str,
) -> Result<Option<SshProfile>, FieldError> {
    if !input.enabled {
        return Ok(None);
    }
    if db_host.starts_with('/') {
        return Err(FieldError::SocketWithSsh);
    }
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
    };
    Ok(Some(SshProfile {
        host: host.to_owned(),
        port,
        user: user.to_owned(),
        auth,
        secret: input.secret,
    }))
}
