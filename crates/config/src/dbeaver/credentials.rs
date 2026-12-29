//! DBeaver 비밀번호 파일(`credentials-config.json`) 풀기.
//!
//! DBeaver 앱은 이 파일을 `AES/CBC/PKCS5Padding`으로 암호화한다. 키는 모든 설치가 같은 고정값이고(`BaseProjectImpl`의
//! `LOCAL_KEY_CACHE`), 파일 앞 16바이트가 IV다(`DefaultValueEncryptor`). 풀면 연결 id마다 `#connection`(DB 사용자와
//! 비밀번호), `network/ssh_tunnel`(SSH 사용자와 비밀번호·키 암호), `network/socks_proxy`(프록시 계정)가 있는 JSON이다. 점프 서버의 비밀번호
//! (`jumpServer0.password`)와 DBeaver 안에 둔 키(`keyValue`)도 같은 칸에 나란히 있다.
//!
//! 비밀번호를 지키려고: 푼 바이트는 [`Zeroizing`] 버퍼에 두고, 비밀번호는 [`Password`]로 옮긴 뒤 읽은 JSON 값의
//! 글을 0으로 덮고, 오류 글은 고정 문구다(`serde_json`의 오류 글은 값을 담을 수 있다).

use std::collections::HashMap;

use aes::Aes128;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockModeDecrypt as _, KeyIvInit as _};
use dadb_core::{Password, tr};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::ssh::MAX_JUMPS;

/// DBeaver 앱의 고정 키(`babb4a9f774ab853c96c2d653dfe544a`).
const KEY: [u8; 16] = [
    0xba, 0xbb, 0x4a, 0x9f, 0x77, 0x4a, 0xb8, 0x53, 0xc9, 0x6c, 0x2d, 0x65, 0x3d, 0xfe, 0x54, 0x4a,
];
/// IV 길이. 파일 앞에 있다.
const IV_LEN: usize = 16;
/// DB 계정 칸.
const CONNECTION_NODE: &str = "#connection";
/// SSH 터널 계정 칸.
const SSH_NODE: &str = "network/ssh_tunnel";
/// 프록시 계정 칸.
const PROXY_NODE: &str = "network/socks_proxy";

/// 연결 하나의 저장된 계정. 비밀번호가 보이지 않게 `Debug`를 두지 않는다.
#[derive(Default)]
pub(super) struct StoredSecrets {
    pub user: Option<String>,
    pub password: Option<Password>,
    pub ssh_user: Option<String>,
    /// SSH 비밀번호나 키 암호.
    pub ssh_password: Option<Password>,
    /// 키를 파일이 아니라 DBeaver 안에 두었는지. 키는 읽지 않는다.
    pub ssh_key_inside: bool,
    pub proxy_user: Option<String>,
    pub proxy_password: Option<Password>,
    /// 점프 서버의 것. 순서는 `DBeaver`와 같다.
    pub jumps: [StoredJump; MAX_JUMPS],
}

/// 점프 서버 하나의 저장된 비밀값.
#[derive(Default)]
pub(super) struct StoredJump {
    /// 비밀번호나 키 암호.
    pub password: Option<Password>,
    /// 키를 파일이 아니라 DBeaver 안에 두었는지.
    pub key_inside: bool,
}

/// 풀지 못한 까닭. 글은 고정 문구라 비밀번호를 담지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CredentialError {
    /// IV와 블록 하나보다 짧거나 블록 크기가 맞지 않는다.
    Shape,
    /// 채우기가 맞지 않는다(다른 키로 암호화했거나 파일이 깨졌다).
    Decrypt,
    /// 푼 내용이 JSON 객체가 아니다.
    Json,
}

impl CredentialError {
    /// 화면에 보일 글.
    pub fn text(self) -> &'static str {
        match self {
            Self::Shape => tr!("파일 길이가 맞지 않습니다", "The file length is not valid"),
            Self::Decrypt => tr!(
                "풀지 못했습니다(프로젝트 비밀번호로 암호화했거나 파일이 깨졌습니다)",
                "Could not decrypt it (it is encrypted with a project password, or the file is \
                 damaged)"
            ),
            Self::Json => tr!(
                "푼 내용을 읽지 못했습니다",
                "Could not read the decrypted content"
            ),
        }
    }
}

/// 비밀번호 파일을 풀어 연결 id마다 계정을 돌려준다.
pub(super) fn decrypt_credentials(
    bytes: &[u8],
) -> Result<HashMap<String, StoredSecrets>, CredentialError> {
    if bytes.len() < IV_LEN * 2 || !(bytes.len() - IV_LEN).is_multiple_of(IV_LEN) {
        return Err(CredentialError::Shape);
    }
    let (iv, body) = bytes.split_at(IV_LEN);
    let mut buffer = Zeroizing::new(body.to_vec());
    let decryptor =
        cbc::Decryptor::<Aes128>::new_from_slices(&KEY, iv).map_err(|_| CredentialError::Shape)?;
    let plain = decryptor
        .decrypt_padded::<Pkcs7>(&mut buffer)
        .map_err(|_| CredentialError::Decrypt)?;
    let mut value: Value = serde_json::from_slice(plain).map_err(|_| CredentialError::Json)?;
    let secrets = match &value {
        Value::Object(entries) => Ok(entries
            .iter()
            .map(|(id, entry)| (id.clone(), stored_secrets(entry)))
            .collect()),
        _ => Err(CredentialError::Json),
    };
    super::wipe_json(&mut value);
    secrets
}

fn stored_secrets(entry: &Value) -> StoredSecrets {
    let text = |node: &str, field: &str| {
        entry
            .get(node)
            .and_then(|node| node.get(field))
            .and_then(Value::as_str)
    };
    let has = |key: Option<&str>| key.is_some_and(|key| !key.is_empty());
    StoredSecrets {
        user: text(CONNECTION_NODE, "user").map(str::to_owned),
        password: text(CONNECTION_NODE, "password").map(Password::new),
        ssh_user: text(SSH_NODE, "user").map(str::to_owned),
        ssh_password: text(SSH_NODE, "password").map(Password::new),
        ssh_key_inside: has(text(SSH_NODE, "keyValue")),
        proxy_user: text(PROXY_NODE, "user").map(str::to_owned),
        proxy_password: text(PROXY_NODE, "password").map(Password::new),
        jumps: std::array::from_fn(|index| {
            let field = |name: &str| text(SSH_NODE, &format!("jumpServer{index}.{name}"));
            StoredJump {
                password: field("password").map(Password::new),
                key_inside: has(field("keyValue")),
            }
        }),
    }
}

/// 테스트가 DBeaver 앱과 같은 방식으로 암호화한 파일을 만든다.
#[cfg(any(test, feature = "test-support"))]
pub(super) fn encrypt_credentials(plain: &[u8], iv: [u8; IV_LEN]) -> Vec<u8> {
    use cbc::cipher::BlockModeEncrypt as _;

    let mut buffer = plain.to_vec();
    buffer.resize(plain.len() + IV_LEN, 0);
    let encrypted = cbc::Encryptor::<Aes128>::new_from_slices(&KEY, &iv)
        .expect("키와 IV 길이는 16이다")
        .encrypt_padded::<Pkcs7>(&mut buffer, plain.len())
        .expect("버퍼에 채우기 자리가 있다")
        .to_vec();
    [iv.as_slice(), &encrypted].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    const IV: [u8; 16] = [7; 16];

    fn sample() -> &'static str {
        r##"{
            "postgres-jdbc-1": {"#connection": {"user": "app", "password": "s3cret"}},
            "postgres-jdbc-2": {
                "#connection": {"user": "ops"},
                "network/ssh_tunnel": {"user": "tunnel", "password": "key-pass"}
            }
        }"##
    }

    #[test]
    fn decrypts_dbeaver_credentials() {
        let file = encrypt_credentials(sample().as_bytes(), IV);

        let secrets = decrypt_credentials(&file).unwrap();

        let first = &secrets["postgres-jdbc-1"];
        assert_eq!(first.user.as_deref(), Some("app"));
        assert_eq!(
            first.password.as_ref().map(Password::expose),
            Some("s3cret")
        );
        assert!(first.ssh_user.is_none() && first.ssh_password.is_none());
        let second = &secrets["postgres-jdbc-2"];
        assert_eq!(second.user.as_deref(), Some("ops"));
        assert!(second.password.is_none());
        assert_eq!(second.ssh_user.as_deref(), Some("tunnel"));
        assert_eq!(
            second.ssh_password.as_ref().map(Password::expose),
            Some("key-pass")
        );
    }

    #[test]
    fn wrong_key_or_broken_file_is_error() {
        let mut file = encrypt_credentials(sample().as_bytes(), IV);
        assert_eq!(
            decrypt_credentials(&file[..20]).err(),
            Some(CredentialError::Shape)
        );
        assert_eq!(
            decrypt_credentials(&file[..file.len() - 1]).err(),
            Some(CredentialError::Shape)
        );
        // 마지막 블록을 바꾸면 채우기가 깨진다.
        let last = file.len() - 1;
        file[last] ^= 0xff;
        assert!(matches!(
            decrypt_credentials(&file).err(),
            Some(CredentialError::Decrypt | CredentialError::Json)
        ));
    }

    #[test]
    fn credential_errors_hide_values() {
        // JSON이 깨졌어도, 객체가 아니어도 오류 글에 비밀번호가 없다.
        for plain in [
            r##"{"id": {"#connection": {"password": "s3cret""##,
            r#"["s3cret"]"#,
            r#""s3cret""#,
        ] {
            let file = encrypt_credentials(plain.as_bytes(), IV);
            let err = decrypt_credentials(&file).err().unwrap();
            assert!(!err.text().contains("s3cret"), "{plain}");
            assert!(!format!("{err:?}").contains("s3cret"), "{plain}");
        }
        // 값의 형이 틀리면 그 값만 없는 것으로 본다.
        let file = encrypt_credentials(
            br##"{"id": {"#connection": {"user": 1, "password": ["s3cret"]}}}"##,
            IV,
        );
        let secrets = decrypt_credentials(&file).unwrap();
        assert!(secrets["id"].user.is_none() && secrets["id"].password.is_none());
    }
}
