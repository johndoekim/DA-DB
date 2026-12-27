//! 저장된 연결의 TLS 클라이언트 인증서(#182)와 입력값 검증.

use std::path::PathBuf;

use crate::path::{clean_path, is_usable_path};
use crate::profile::{FieldError, PasswordStorage, TlsKind};

/// 저장된 클라이언트 인증서. 경로만 담고 키 암호는 담지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientCertProfile {
    /// 인증서 파일.
    pub cert_file: PathBuf,
    /// 개인 키 파일.
    pub key_file: PathBuf,
    /// 키 암호를 두는 곳.
    pub secret: PasswordStorage,
}

/// 편집 대화상자의 클라이언트 인증서 칸 그대로.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientCertInput {
    /// 인증서를 쓰는지. 끄면 나머지 칸은 쓰지 않는다.
    pub enabled: bool,
    /// 인증서 파일 경로.
    pub cert_file: String,
    /// 개인 키 파일 경로.
    pub key_file: String,
    /// 키 암호를 두는 곳.
    pub secret: PasswordStorage,
}

impl ClientCertInput {
    /// 인증서를 쓰지 않는 입력값.
    #[must_use]
    pub fn off() -> Self {
        Self {
            enabled: false,
            cert_file: String::new(),
            key_file: String::new(),
            secret: PasswordStorage::Keychain,
        }
    }
}

/// 입력값으로 인증서 설정을 만든다. 껐으면 `None`이고 다른 칸은 보지 않는다. 경로는 CA 파일과 같은 규칙으로 다듬고 본다(#72).
///
/// TLS를 쓰지 않는 연결에서는 인증서를 내밀 곳이 없다. 저장하면 쓰이는 줄 알게 되므로 받지 않는다.
pub(crate) fn client_cert_profile(
    input: &ClientCertInput,
    tls: TlsKind,
) -> Result<Option<ClientCertProfile>, FieldError> {
    if !input.enabled {
        return Ok(None);
    }
    if tls == TlsKind::Disable {
        return Err(FieldError::ClientCertWithoutTls);
    }
    let path = |text: &str, empty, relative| {
        let path = clean_path(text);
        if path.is_empty() {
            return Err(empty);
        }
        let path = PathBuf::from(path);
        if is_usable_path(&path) {
            Ok(path)
        } else {
            Err(relative)
        }
    };
    Ok(Some(ClientCertProfile {
        cert_file: path(
            &input.cert_file,
            FieldError::EmptyClientCert,
            FieldError::RelativeClientCert,
        )?,
        key_file: path(
            &input.key_file,
            FieldError::EmptyClientKey,
            FieldError::RelativeClientKey,
        )?,
        secret: input.secret,
    }))
}
