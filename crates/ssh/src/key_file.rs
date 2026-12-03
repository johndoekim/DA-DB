//! 개인 키 파일 읽기와 실패의 갈래. OpenSSH, PEM(PKCS#1, SEC1), PKCS#8, `.ppk`(`PuTTY`)를 읽는다.

use std::fs::File;
use std::io::{self, Read as _};
use std::path::Path;

use dadb_core::{KeyFileProblem, Password, SshFailure};
use russh::keys::{Algorithm, PrivateKey, decode_secret_key};

/// 키 파일로 읽을 최대 크기. 키가 아닌 큰 파일을 골랐을 때 통째로 읽지 않는다.
const MAX_KEY_FILE: u64 = 1 << 20;

/// 키 파일을 읽고 암호를 푼다. 파일 읽기와 암호 풀기(bcrypt, Argon2)는 오래 걸릴 수 있어 막아도 되는 스레드에서
/// 한다.
pub(crate) async fn load_key(path: &Path, passphrase: &Password) -> Result<PrivateKey, SshFailure> {
    let (file, secret) = (path.to_owned(), passphrase.clone());
    let decoded = tokio::task::spawn_blocking(move || {
        let text = read_text(&file)
            .map_err(|err| KeyFileProblem::Unreadable(err.to_string()))?
            .ok_or(KeyFileProblem::BadFormat)?;
        decode_key(&text, secret.expose())
    })
    .await
    .map_err(|err| SshFailure::Other(Box::new(err)))?;
    decoded.map_err(|problem| SshFailure::KeyFile {
        path: path.to_owned(),
        problem,
    })
}

/// 파일의 글. 글이 아니면 `None`이다.
fn read_text(path: &Path) -> io::Result<Option<String>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_KEY_FILE)
        .read_to_end(&mut bytes)?;
    Ok(String::from_utf8(bytes).ok())
}

fn decode_key(text: &str, passphrase: &str) -> Result<PrivateKey, KeyFileProblem> {
    let encrypted = match encryption(text) {
        Encryption::Unsupported => return Err(KeyFileProblem::BadFormat),
        Encryption::Yes => true,
        Encryption::No => false,
    };
    if encrypted && passphrase.is_empty() {
        return Err(KeyFileProblem::PassphraseNeeded);
    }
    // 암호 없는 키에는 암호를 넘기지 않는다. 형식에 따라 암호를 풀려다 실패한다.
    let key = decode_secret_key(text, encrypted.then_some(passphrase)).map_err(|_| {
        if encrypted {
            KeyFileProblem::WrongPassphrase
        } else {
            KeyFileProblem::BadFormat
        }
    })?;
    match key.algorithm() {
        Algorithm::Ed25519 | Algorithm::Ecdsa { .. } | Algorithm::Rsa { .. } => Ok(key),
        // 하드웨어 키(FIDO2)의 파일에는 개인 키가 없고, DSA는 최신 서버가 받지 않는다.
        _ => Err(KeyFileProblem::BadFormat),
    }
}

/// 키 파일의 내용이 암호로 잠겼는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encryption {
    No,
    Yes,
    /// 읽지 못하는 방식으로 잠겼다.
    Unsupported,
}

fn encryption(text: &str) -> Encryption {
    let text = text.trim_start();
    if text.starts_with("PuTTY-User-Key-File-") {
        let plain = text.lines().any(|line| line.trim() == "Encryption: none");
        return if plain {
            Encryption::No
        } else {
            Encryption::Yes
        };
    }
    if text.contains("-----BEGIN ENCRYPTED PRIVATE KEY-----") {
        return Encryption::Yes;
    }
    // 옛 PEM 암호화. `russh`는 AES-128-CBC만 푼다(OpenSSH가 쓰던 값).
    if let Some(cipher) = text
        .lines()
        .find_map(|line| line.strip_prefix("DEK-Info: "))
    {
        return if cipher.starts_with("AES-128-CBC,") {
            Encryption::Yes
        } else {
            Encryption::Unsupported
        };
    }
    match decode_secret_key(text, None) {
        Err(russh::keys::Error::KeyIsEncrypted) => Encryption::Yes,
        _ => Encryption::No,
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use dadb_core::{KeyFileProblem, Password, SshFailure};
    use russh::keys::PublicKey;

    use super::load_key;

    const PASSPHRASE: &str = "key-pass";

    fn key_path(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/keys")
            .join(name)
    }

    async fn load(path: &Path, passphrase: &str) -> Result<PublicKey, KeyFileProblem> {
        match load_key(path, &Password::new(passphrase)).await {
            Ok(key) => Ok(key.public_key().clone()),
            Err(SshFailure::KeyFile {
                path: reported,
                problem,
            }) => {
                assert_eq!(reported, path);
                Err(problem)
            }
            Err(other) => panic!("키 파일 문제여야 한다: {other:?}"),
        }
    }

    fn public(name: &str) -> PublicKey {
        let text = std::fs::read_to_string(key_path(name)).unwrap();
        text.parse().unwrap()
    }

    #[tokio::test]
    async fn every_supported_format_is_read() {
        let cases = [
            ("ed25519", "", "ed25519.pub"),
            ("ecdsa", "", "ecdsa.pub"),
            ("rsa", "", "rsa.pub"),
            ("rsa_pem", "", "rsa_pem.pub"),
            ("rsa_pkcs8", "", "rsa_pkcs8.pub"),
            ("ecdsa_pem", "", "ecdsa_pem.pub"),
            ("ed25519.ppk", "", "ed25519.pub"),
            ("ed25519_enc", PASSPHRASE, "ed25519_enc.pub"),
            ("rsa_pem_enc", PASSPHRASE, "rsa_pem_enc.pub"),
            ("rsa_pkcs8_enc", PASSPHRASE, "rsa_pkcs8_enc.pub"),
            ("ed25519_enc.ppk", PASSPHRASE, "ed25519.pub"),
            ("rsa_v2_enc.ppk", PASSPHRASE, "rsa.pub"),
        ];
        for (file, passphrase, expected) in cases {
            let key = load(&key_path(file), passphrase)
                .await
                .unwrap_or_else(|problem| panic!("{file}: {problem:?}"));

            assert_eq!(key.key_data(), public(expected).key_data(), "{file}");
        }
    }

    /// 암호 없는 키에 암호를 넣어도 읽는다(`ssh`와 같다). 키를 바꾼 뒤 옛 암호가 키체인에 남은 경우다.
    #[tokio::test]
    async fn passphrase_is_ignored_for_plain_keys() {
        for file in [
            "ed25519",
            "rsa_pem",
            "rsa_pkcs8",
            "ecdsa_pem",
            "ed25519.ppk",
        ] {
            assert!(load(&key_path(file), PASSPHRASE).await.is_ok(), "{file}");
        }
    }

    #[tokio::test]
    async fn encrypted_keys_need_the_right_passphrase() {
        for file in [
            "ed25519_enc",
            "rsa_pem_enc",
            "rsa_pkcs8_enc",
            "ed25519_enc.ppk",
            "rsa_v2_enc.ppk",
        ] {
            let path = key_path(file);

            assert_eq!(
                load(&path, "").await,
                Err(KeyFileProblem::PassphraseNeeded),
                "{file}"
            );
            assert_eq!(
                load(&path, "wrong-pass").await,
                Err(KeyFileProblem::WrongPassphrase),
                "{file}"
            );
        }
    }

    #[tokio::test]
    async fn missing_file_is_unreadable() {
        let problem = load(&key_path("no_such_key"), "").await.unwrap_err();

        assert!(
            matches!(problem, KeyFileProblem::Unreadable(_)),
            "{problem:?}"
        );
    }

    #[tokio::test]
    async fn other_files_have_bad_format() {
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("empty");
        std::fs::write(&empty, "").unwrap();
        let binary = dir.path().join("binary");
        std::fs::write(&binary, [0xFF_u8, 0xFE, 0x00, 0x80]).unwrap();
        // 지원하지 않는 옛 암호화. 암호가 틀린 것으로 보이면 안 된다.
        let old_cipher = dir.path().join("old");
        std::fs::write(
            &old_cipher,
            "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: DES-EDE3-CBC,0011223344556677\n\nAAAA\n-----END RSA PRIVATE KEY-----\n",
        )
        .unwrap();

        for path in [key_path("ed25519.pub"), empty, binary, old_cipher] {
            for passphrase in ["", PASSPHRASE] {
                assert_eq!(
                    load(&path, passphrase).await,
                    Err(KeyFileProblem::BadFormat),
                    "{}",
                    path.display()
                );
            }
        }
    }

    /// Windows 편집기가 저장한 줄바꿈(CRLF)과 앞의 빈 줄.
    #[tokio::test]
    async fn crlf_files_are_read() {
        let dir = tempfile::tempdir().unwrap();
        for file in ["ed25519", "rsa_pem", "ed25519.ppk"] {
            let text = std::fs::read_to_string(key_path(file)).unwrap();
            let path = dir.path().join(file);
            std::fs::write(&path, text.replace("\r\n", "\n").replace('\n', "\r\n")).unwrap();

            assert!(load(&path, "").await.is_ok(), "{file}");
        }
    }
}
