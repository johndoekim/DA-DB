//! 클라이언트 인증서와 개인 키 파일 읽기(#182). 실패는 화면이 안내할 갈래로 나눈다.
//!
//! 인증서는 PEM과 DER, 키는 PKCS#8·PKCS#1·SEC1의 PEM과 DER, PBES2로 암호를 건 PKCS#8을 읽는다. 키의 내용과 암호는
//! 오류에 담지 않는다.

use std::fs::File;
use std::io::{self, Read as _};
use std::path::Path;
use std::sync::Arc;

use dadb_core::{ClientCert, ClientKeyProblem, TlsFailure, tr};
use pkcs8::EncryptedPrivateKeyInfoRef;
use rustls::InconsistentKeys;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::sign::CertifiedKey;
use zeroize::Zeroizing;

use crate::tls::{io_error_text, pem_error_text};

/// 인증서와 키로 읽을 최대 크기. 다른 큰 파일을 골랐을 때 통째로 읽지 않는다.
const MAX_FILE: u64 = 1 << 20;

/// DER의 첫 바이트(SEQUENCE).
const DER_HEAD: u8 = 0x30;

const PEM_HEAD: &[u8] = b"-----BEGIN ";
const ENCRYPTED_LABEL: &str = "ENCRYPTED PRIVATE KEY";
const PLAIN_LABEL: &str = "PRIVATE KEY";
/// OpenSSL 1.1까지의 `openssl genrsa -aes256` 등이 만드는 옛 PEM 암호화.
const OLD_ENCRYPTION: &str = "Proc-Type: 4,ENCRYPTED";

/// 서버에 내밀 인증서와 그 키를 읽는다. 키 암호를 푸는 계산이 오래 걸릴 수 있어 막혀도 되는 스레드에서 부른다.
pub(crate) fn load(
    client: &ClientCert,
    provider: &CryptoProvider,
) -> Result<Arc<CertifiedKey>, TlsFailure> {
    let certs =
        read_certificates(&client.cert_file).map_err(|reason| TlsFailure::ClientCertFile {
            path: client.cert_file.clone(),
            reason,
        })?;
    let key_failure = |problem| TlsFailure::ClientKeyFile {
        path: client.key_file.clone(),
        problem,
    };
    let key = read_key(&client.key_file, client.passphrase.expose()).map_err(key_failure)?;
    let key = provider
        .key_provider
        .load_private_key(key)
        .map_err(|_| key_failure(ClientKeyProblem::BadFormat))?;
    let identity = CertifiedKey::new(certs, key);
    match identity.keys_match() {
        Err(rustls::Error::InconsistentKeys(InconsistentKeys::KeyMismatch)) => {
            Err(key_failure(ClientKeyProblem::WrongCertificate))
        }
        // 견줄 수 없는 것은 서버에 맡긴다. 확장 없이 만든 인증서는 X.509 v1이라 `webpki`가 읽지 못한다.
        Ok(()) | Err(_) => Ok(Arc::new(identity)),
    }
}

/// 파일의 내용. `MAX_FILE`까지만 읽는다.
fn read_limited(path: &Path) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut bytes = Zeroizing::new(Vec::new());
    File::open(path)?.take(MAX_FILE).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn is_pem(bytes: &[u8]) -> bool {
    bytes
        .windows(PEM_HEAD.len())
        .any(|window| window == PEM_HEAD)
}

/// 파일의 인증서들. 첫째가 내밀 인증서이고 나머지는 중간 인증서다.
fn read_certificates(path: &Path) -> Result<Vec<CertificateDer<'static>>, String> {
    let bytes = read_limited(path).map_err(|err| io_error_text(&err))?;
    if !is_pem(&bytes) && bytes.first() == Some(&DER_HEAD) {
        return Ok(vec![CertificateDer::from(bytes.to_vec())]);
    }
    let certs = CertificateDer::pem_slice_iter(&bytes)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| pem_error_text(&err))?;
    if certs.is_empty() {
        return Err(tr!("PEM 인증서가 없습니다", "There is no PEM certificate").to_owned());
    }
    Ok(certs)
}

fn read_key(path: &Path, passphrase: &str) -> Result<PrivateKeyDer<'static>, ClientKeyProblem> {
    let bytes =
        read_limited(path).map_err(|err| ClientKeyProblem::Unreadable(io_error_text(&err)))?;
    if is_pem(&bytes) {
        return pem_key(&bytes, passphrase);
    }
    if let Ok(key) = PrivateKeyDer::try_from(bytes.as_slice()) {
        return Ok(key.clone_key());
    }
    match EncryptedPrivateKeyInfoRef::try_from(bytes.as_slice()) {
        Ok(encrypted) => decrypt(&encrypted, passphrase),
        Err(_) => Err(ClientKeyProblem::BadFormat),
    }
}

/// PEM에 든 첫 키. 인증서와 한 파일에 있어도 된다.
fn pem_key(bytes: &[u8], passphrase: &str) -> Result<PrivateKeyDer<'static>, ClientKeyProblem> {
    let text = std::str::from_utf8(bytes).map_err(|_| ClientKeyProblem::BadFormat)?;
    if text.contains(OLD_ENCRYPTION) {
        return Err(ClientKeyProblem::UnsupportedEncryption);
    }
    if !text.contains(&format!("-----BEGIN {ENCRYPTED_LABEL}-----")) {
        return PrivateKeyDer::from_pem_slice(bytes).map_err(|_| ClientKeyProblem::BadFormat);
    }
    // PEM을 읽는 코드는 암호가 걸린 키의 이름표를 모른다. 이름표만 바꿔 안의 DER을 꺼낸다.
    let relabeled = Zeroizing::new(text.replace(ENCRYPTED_LABEL, PLAIN_LABEL));
    let der = PrivatePkcs8KeyDer::from_pem_slice(relabeled.as_bytes())
        .map_err(|_| ClientKeyProblem::BadFormat)?;
    // 이름표가 암호화를 알리는데 방식을 읽지 못하면 모르는 방식이다(PKCS#12의 PBE 등).
    let encrypted = EncryptedPrivateKeyInfoRef::try_from(der.secret_pkcs8_der())
        .map_err(|_| ClientKeyProblem::UnsupportedEncryption)?;
    decrypt(&encrypted, passphrase)
}

fn decrypt(
    encrypted: &EncryptedPrivateKeyInfoRef<'_>,
    passphrase: &str,
) -> Result<PrivateKeyDer<'static>, ClientKeyProblem> {
    if encrypted.encryption_algorithm.pbes2().is_none() {
        return Err(ClientKeyProblem::UnsupportedEncryption);
    }
    if passphrase.is_empty() {
        return Err(ClientKeyProblem::PassphraseNeeded);
    }
    let key = encrypted.decrypt(passphrase).map_err(|err| match err {
        pkcs8::Error::EncryptedPrivateKey(pkcs8::pkcs5::Error::UnsupportedAlgorithm { .. }) => {
            ClientKeyProblem::UnsupportedEncryption
        }
        // 틀린 암호로 풀면 채우기가 맞지 않거나, 드물게 맞아도 안의 내용이 키가 아니다.
        _ => ClientKeyProblem::WrongPassphrase,
    })?;
    Ok(PrivatePkcs8KeyDer::from(key.as_bytes().to_vec()).into())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use dadb_core::{ClientCert, ClientKeyProblem, Password, TlsFailure};

    use super::load;

    const PASSPHRASE: &str = "key-pass";

    fn file(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/keys")
            .join(name)
    }

    /// 읽은 인증서의 수.
    fn read(cert_file: &Path, key_file: &Path, passphrase: &str) -> Result<usize, TlsFailure> {
        let client = ClientCert {
            cert_file: cert_file.to_owned(),
            key_file: key_file.to_owned(),
            passphrase: Password::new(passphrase),
        };
        load(&client, &rustls::crypto::ring::default_provider()).map(|key| key.cert.len())
    }

    fn key_problem(key_file: &Path, passphrase: &str) -> ClientKeyProblem {
        match read(&file("rsa.crt"), key_file, passphrase) {
            Err(TlsFailure::ClientKeyFile { path, problem }) => {
                assert_eq!(path, key_file);
                problem
            }
            other => panic!("키 파일 실패여야 한다: {other:?}"),
        }
    }

    #[test]
    fn plain_keys_are_read_in_every_format() {
        for (cert, key) in [
            ("rsa.crt", "rsa.pem"),
            ("rsa.crt", "rsa-pkcs1.pem"),
            ("rsa.crt", "rsa.der"),
            ("rsa-crt.der", "rsa.pem"),
            ("ec.crt", "ec-sec1.pem"),
        ] {
            // 암호가 없는 키에 암호를 쳐도 읽는다.
            for passphrase in ["", PASSPHRASE] {
                let read = read(&file(cert), &file(key), passphrase);
                assert!(matches!(read, Ok(1)), "{cert} {key}: {read:?}");
            }
        }
    }

    #[test]
    fn encrypted_keys_need_the_right_passphrase() {
        for name in [
            "encrypted-aes.pem",
            "encrypted-aes.der",
            "encrypted-3des-sha1.pem",
            "encrypted-scrypt.pem",
        ] {
            let key = file(name);
            let opened = read(&file("rsa.crt"), &key, PASSPHRASE);
            assert!(matches!(opened, Ok(1)), "{name}: {opened:?}");
            assert_eq!(
                key_problem(&key, ""),
                ClientKeyProblem::PassphraseNeeded,
                "{name}"
            );
            let wrong = key_problem(&key, "s3cr3t-wrong");
            assert_eq!(wrong, ClientKeyProblem::WrongPassphrase, "{name}");
        }
    }

    /// 읽지 못하는 암호 방식은 암호를 맞게 쳐도 그렇다고 알린다. 암호가 틀렸다고 하면 사용자는 암호만 다시 친다.
    #[test]
    fn old_encryption_is_told_apart_from_a_wrong_passphrase() {
        for name in ["old-pem.pem", "pbes1.pem", "pkcs12-pbe.pem"] {
            for passphrase in ["", PASSPHRASE] {
                assert_eq!(
                    key_problem(&file(name), passphrase),
                    ClientKeyProblem::UnsupportedEncryption,
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn unusable_key_files_name_the_problem() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("메모.txt");
        fs::write(&text, "키가 아니다").unwrap();
        let empty = dir.path().join("empty.pem");
        fs::write(&empty, "").unwrap();

        assert_eq!(
            key_problem(&dir.path().join("없음.pem"), ""),
            ClientKeyProblem::Unreadable("파일이 없습니다".to_owned())
        );
        // 인증서를 키 칸에 넣은 때도 형식이 다르다고 알린다.
        for path in [&text, &empty, &file("rsa.crt")] {
            assert_eq!(key_problem(path, ""), ClientKeyProblem::BadFormat);
        }
        assert_eq!(
            key_problem(&file("ec-sec1.pem"), ""),
            ClientKeyProblem::WrongCertificate
        );
    }

    #[test]
    fn unusable_certificate_files_name_the_problem() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("없음.crt");
        for (path, expected) in [
            (missing, "파일이 없습니다"),
            // 키를 인증서 칸에 넣은 때.
            (file("rsa.pem"), "PEM 인증서가 없습니다"),
        ] {
            match read(&path, &file("rsa.pem"), "") {
                Err(TlsFailure::ClientCertFile { path: told, reason }) => {
                    assert_eq!((told, reason.as_str()), (path, expected));
                }
                other => panic!("인증서 파일 실패여야 한다: {other:?}"),
            }
        }
    }

    /// 중간 인증서를 이어 붙인 파일은 모두 보낸다. 인증서와 키가 한 파일에 있어도 읽는다.
    #[test]
    fn bundles_are_read_whole() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("bundle.pem");
        let parts = ["rsa.crt", "ec.crt", "encrypted-aes.pem"]
            .map(|name| fs::read_to_string(file(name)).unwrap());
        fs::write(&bundle, parts.concat().replace('\n', "\r\n")).unwrap();

        let read = read(&bundle, &bundle, PASSPHRASE);

        assert!(matches!(read, Ok(2)), "{read:?}");
    }

    /// 옛 `openssl` 명령으로 만든 인증서는 확장이 없는 v1이다. 읽지 못한다고 막지 않고 서버에 맡긴다.
    #[test]
    fn version_one_certificates_are_sent() {
        let read = read(&file("rsa-v1.crt"), &file("rsa.pem"), "");

        assert!(matches!(read, Ok(1)), "{read:?}");
    }
}
