//! DB나 첫 SSH 서버에 닿을 때 거치는 SOCKS5 프록시(#184).

use std::io;

use crate::connection::Password;
use crate::{tr, tr_format};

/// SOCKS5 프록시의 주소와 계정.
#[derive(Debug, Clone)]
pub struct ProxyConfig {
    /// 호스트 이름이나 IP 주소.
    pub host: String,
    /// 포트.
    pub port: u16,
    /// 계정. 없으면 로그인하지 않는다.
    pub login: Option<ProxyLogin>,
}

/// 프록시 계정. SOCKS5는 이것을 암호화하지 않고 보낸다. `Debug`에 비밀번호는 나오지 않는다([`Password`]가 가린다).
#[derive(Debug, Clone)]
pub struct ProxyLogin {
    /// 사용자 이름.
    pub user: String,
    /// 비밀번호.
    pub password: Password,
}

/// 프록시로 연결하지 못한 까닭. 화면이 다르게 안내하는 단위로 나눈다. 비밀값은 담지 않는다.
#[derive(Debug, thiserror::Error)]
pub enum ProxyFailure {
    /// 프록시에 닿지 못했다(주소, 포트, 시간 초과).
    #[error("{}", tr_format!(
        "프록시에 연결하지 못했습니다: {0}",
        "Could not connect to the proxy: {0}",
        .0
    ))]
    Unreachable(#[source] io::Error),
    /// SOCKS5로 답하지 않았다.
    #[error("{}", tr!("SOCKS5 프록시가 아닙니다", "This is not a SOCKS5 proxy"))]
    NotSocks5,
    /// 프록시가 로그인을 요구하는데 계정이 없다.
    #[error("{}", tr!(
        "프록시가 로그인을 요구합니다",
        "The proxy requires a login"
    ))]
    LoginRequired,
    /// 프록시가 사용자와 비밀번호로 로그인하기를 받지 않는다.
    #[error("{}", tr!(
        "프록시가 비밀번호 로그인을 받지 않습니다",
        "The proxy does not accept a password login"
    ))]
    LoginUnsupported,
    /// 프록시가 계정을 거절했다.
    #[error("{}", tr!(
        "프록시가 로그인을 거절했습니다",
        "The proxy rejected the login"
    ))]
    LoginRejected,
    /// 이름, 사용자, 비밀번호 가운데 하나가 SOCKS5로 보낼 수 있는 길이(1~255바이트)를 벗어난다.
    #[error("{}", tr!(
        "SOCKS5로 보낼 수 없는 길이입니다",
        "The value has a length that SOCKS5 cannot send"
    ))]
    BadLength(ProxyField),
    /// 연결을 마치기 전에 프록시가 끊었다.
    #[error("{}", tr!(
        "프록시가 연결을 끊었습니다",
        "The proxy closed the connection"
    ))]
    Closed,
    /// 프록시가 시간 안에 답하지 않았다. 대개 프록시에서 `host`에 닿기를 기다린 것이다.
    #[error("{}", tr_format!(
        "프록시가 {host}:{port}에 연결했는지 답하지 않았습니다",
        "The proxy did not report whether it connected to {host}:{port}"
    ))]
    NoAnswer {
        /// 닿으려던 호스트.
        host: String,
        /// 닿으려던 포트.
        port: u16,
    },
    /// 프록시가 `host`로 이어 주지 않았다.
    #[error("{}", tr_format!(
        "프록시가 {host}:{port}에 연결하지 못했습니다",
        "The proxy could not connect to {host}:{port}"
    ))]
    Refused {
        /// 닿으려던 호스트.
        host: String,
        /// 닿으려던 포트.
        port: u16,
        /// 프록시가 알린 까닭.
        reason: ProxyRefusal,
    },
}

/// SOCKS5로 보내는 값.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyField {
    /// 닿으려는 호스트 이름.
    Host,
    /// 사용자 이름.
    User,
    /// 비밀번호.
    Password,
}

/// 프록시가 이어 주지 않은 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyRefusal {
    /// 프록시의 규칙이 막았다.
    NotAllowed,
    /// 프록시에서 그 주소에 닿지 못했다.
    Unreachable,
    /// 그 주소의 포트가 연결을 받지 않았다.
    ConnectionRefused,
    /// 이름이나 `IPv6`처럼 프록시가 받지 않는 주소 형식이다.
    AddressType,
    /// 그 밖의 까닭. 답하지 않고 끊은 것도 여기다.
    Other,
}

#[cfg(test)]
mod tests {
    use super::{ProxyConfig, ProxyLogin};
    use crate::Password;

    #[test]
    fn proxy_debug_hides_the_password() {
        let proxy = ProxyConfig {
            host: "proxy".into(),
            port: 1080,
            login: Some(ProxyLogin {
                user: "dev".into(),
                password: Password::new("s3cr3t-proxy"),
            }),
        };

        let shown = format!("{proxy:?}");

        assert!(!shown.contains("s3cr3t-proxy"), "{shown}");
        assert!(shown.contains("dev"), "{shown}");
    }
}
