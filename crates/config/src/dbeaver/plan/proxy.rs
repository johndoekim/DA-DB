//! `DBeaver`의 SOCKS 처리기를 프록시로 바꾸는 판단.
//!
//! 속성 이름은 `DBeaver` 25.3.2의 `SocksConstants`에서 확인했다. `DBeaver`는 SOCKS4와 SOCKS5를 가려 적지 않는다. 자바는 5를 먼저
//! 해 보므로 5로 옮긴다. 4만 되는 프록시면 연결할 때 SOCKS5가 아니라고 알린다.

use dadb_core::{Password, Text};

use super::super::source::Handler;
use crate::keychain::{SecretKind, Secrets};
use crate::profile::PasswordStorage;
use crate::proxy::{PROXY_DEFAULT_PORT, ProxyInput};

/// SOCKS 처리기의 id.
pub(super) const PROXY_HANDLER: &str = "socks_proxy";

const NO_PROXY_PASSWORD_NOTE: Text = Text::new(
    "DBeaver에 저장된 프록시 비밀번호가 없어 연결할 때 묻습니다",
    "DBeaver has no saved proxy password, so you will be asked when you connect",
);

/// 비밀번호 파일에 있던 프록시 계정.
pub(super) struct StoredLogin {
    pub user: Option<String>,
    pub password: Option<Password>,
}

/// 프록시 칸. 키체인에 넣을 비밀번호는 `secrets`에 넣는다. 주소가 없으면 칸 검증이 막는다.
pub(super) fn proxy_input(
    handler: &Handler,
    stored: StoredLogin,
    keychain: bool,
    secrets: &mut Secrets,
    notes: &mut Vec<String>,
) -> ProxyInput {
    let user = (stored.user)
        .filter(|user| !user.is_empty())
        .or_else(|| handler.text("user"))
        .unwrap_or_default();
    let mut secret = PasswordStorage::Ask;
    if !user.is_empty() && keychain && handler.save_password {
        match stored.password {
            Some(password) => {
                secrets.set(SecretKind::ProxyPassword, password);
                secret = PasswordStorage::Keychain;
            }
            None => notes.push(NO_PROXY_PASSWORD_NOTE.get().to_owned()),
        }
    }
    ProxyInput {
        enabled: true,
        host: handler.text("socks-host").unwrap_or_default(),
        port: (handler.text("socks-port")).unwrap_or_else(|| PROXY_DEFAULT_PORT.to_string()),
        user,
        password_typed: false,
        secret,
    }
}
