//! 인증 응답 만들기. I/O가 없는 순수 함수다.
//!
//! `mysql_native_password`(MariaDB 기본)와 `caching_sha2_password`(MySQL 8.0+ 기본)만 지원한다. 평문 비밀번호
//! 방식(`mysql_clear_password`), MariaDB `client_ed25519`·`parsec`, `sha256_password`는 지원하지 않는다.

use mysql_common::auth::plugins::caching_sha2_password::scramble_sha256;
use mysql_common::auth::plugins::mysql_native_password::scramble_native;

/// 지원하는 인증 방식 이름. 화면이 안내에 쓴다.
pub(crate) const SUPPORTED: &[&str] = &["caching_sha2_password", "mysql_native_password"];

/// 지원하는 인증 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    Native,
    CachingSha2,
}

/// 서버가 알린 방식 이름의 방식. 지원하지 않으면 `None`이다.
pub(crate) fn method(name: &[u8]) -> Option<Method> {
    match name {
        b"mysql_native_password" => Some(Method::Native),
        b"caching_sha2_password" => Some(Method::CachingSha2),
        _ => None,
    }
}

/// 방식 이름(인증 응답에 넣는다).
pub(crate) fn method_name(method: Method) -> &'static [u8] {
    match method {
        Method::Native => b"mysql_native_password",
        Method::CachingSha2 => b"caching_sha2_password",
    }
}

/// 서버의 난수(`nonce`)로 만든 인증 응답. 빈 비밀번호는 빈 응답이다.
pub(crate) fn scramble(method: Method, password: &str, nonce: &[u8]) -> Vec<u8> {
    let password = password.as_bytes();
    let response = match method {
        Method::Native => scramble_native(nonce, password).map(|hash| hash.to_vec()),
        Method::CachingSha2 => nonce
            .get(..20)
            .and_then(|head| <&[u8; 20]>::try_from(head).ok())
            .and_then(|nonce| scramble_sha256(nonce, password))
            .map(|hash| hash.to_vec()),
    };
    response.unwrap_or_default()
}

/// `caching_sha2_password` 전체 인증에서 RSA로 암호화하기 전의 비밀번호: 끝에 NUL을 붙이고 난수로 XOR한다.
pub(crate) fn xor_with_nonce(password: &str, nonce: &[u8]) -> Vec<u8> {
    password
        .bytes()
        .chain(std::iter::once(0))
        .zip(nonce.iter().cycle())
        .map(|(byte, key)| byte ^ key)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Method, method, scramble, xor_with_nonce};

    #[test]
    fn supported_methods_are_named() {
        assert_eq!(method(b"mysql_native_password"), Some(Method::Native));
        assert_eq!(method(b"caching_sha2_password"), Some(Method::CachingSha2));
        for other in [
            b"mysql_clear_password".as_slice(),
            b"client_ed25519",
            b"sha256_password",
            b"auth_gssapi_client",
        ] {
            assert_eq!(method(other), None);
        }
    }

    #[test]
    fn empty_password_sends_empty_response() {
        let nonce = [7_u8; 20];
        assert_eq!(scramble(Method::Native, "", &nonce), Vec::<u8>::new());
        assert_eq!(scramble(Method::CachingSha2, "", &nonce), Vec::<u8>::new());
    }

    #[test]
    fn responses_have_hash_lengths() {
        let nonce = [7_u8; 20];
        assert_eq!(scramble(Method::Native, "pw", &nonce).len(), 20);
        assert_eq!(scramble(Method::CachingSha2, "pw", &nonce).len(), 32);
    }

    #[test]
    fn full_auth_password_is_nul_terminated_and_xored() {
        let nonce = [1_u8, 2, 3];

        assert_eq!(xor_with_nonce("ab", &nonce), [b'a' ^ 1, b'b' ^ 2, 3]);
    }
}
