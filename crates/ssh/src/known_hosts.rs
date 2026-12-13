//! `known_hosts` 내용으로 호스트 키를 판단한다. 파일은 부르는 쪽이 읽는다.
//!
//! 이름이 그대로 적힌 줄(`호스트`, `[호스트]:포트`)과 감춘 줄(`|1|소금|해시`)을 본다. `@revoked` 줄의 키는 호스트
//! 패턴과 상관없이 철회된 키로 보고 거절한다. `OpenSSH`는 패턴이 맞는 줄만 보지만, 철회된 키는 어느 호스트에서든 믿을 수
//! 없다. 철회된 키의 보통 줄은 저장된 키로 세어, 서버가 다른 키를 내밀면 바뀐 키다(`OpenSSH`와 같다). `@cert-authority`와
//! 와일드카드 줄은 보지 않는다. 그런 줄만 있는 호스트는 처음 보는 호스트다. 읽지 못하는 줄은 건너뛴다.

use std::path::{Path, PathBuf};

use ring::hmac;
use russh::keys::ssh_key::known_hosts::{Entry, HostPatterns, Marker};
use russh::keys::{Algorithm, EcdsaCurve, HashAlg, PublicKey};

/// `known_hosts` 파일 하나의 경로와 내용. 경로는 바뀐 키를 알릴 때 쓴다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownHostsFile {
    /// 파일 경로.
    pub path: PathBuf,
    /// 파일 내용.
    pub text: String,
}

/// 호스트 하나에 저장된 키.
pub(crate) struct KnownKey<'a> {
    file: &'a Path,
    line: usize,
    key: PublicKey,
}

/// 호스트 하나를 판단하는 데 쓰는 키.
pub(crate) struct HostKeys<'a> {
    /// 이 호스트에 저장된 키. 철회된 키의 줄도 들어 있다.
    known: Vec<KnownKey<'a>>,
    /// `@revoked` 줄의 키. 호스트 패턴은 보지 않는다.
    revoked: Vec<PublicKey>,
}

/// 서버가 내민 키의 판단.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// 철회된 키다. 같은 키가 저장되어 있어도 믿지 않는다.
    Revoked,
    /// 저장된 키와 같다.
    Trusted,
    /// 이 호스트에 저장된 키가 없다.
    New,
    /// 저장된 키가 있는데 같은 것이 없다.
    Changed { file: PathBuf, line: usize },
}

/// `files`에서 `host`의 `port`에 저장된 키와 철회된 키를 모두 찾는다.
pub(crate) fn host_keys<'a>(files: &'a [KnownHostsFile], host: &str, port: u16) -> HostKeys<'a> {
    let name = known_name(host, port);
    let mut known = Vec::new();
    let mut revoked = Vec::new();
    for (file, text, line) in lines(files) {
        let Ok(entry) = single_spaced(text).parse::<Entry>() else {
            continue;
        };
        match entry.marker() {
            Some(Marker::Revoked) => revoked.push(entry.public_key().clone()),
            None if matches_name(entry.host_patterns(), &name) => known.push(KnownKey {
                file: &file.path,
                line,
                key: entry.public_key().clone(),
            }),
            _ => {}
        }
    }
    HostKeys { known, revoked }
}

/// 파일마다의 줄과 줄 번호(1부터).
fn lines(files: &[KnownHostsFile]) -> impl Iterator<Item = (&KnownHostsFile, &str, usize)> {
    files.iter().flat_map(|file| {
        // Windows의 편집기가 파일 앞에 넣는 표시(BOM)는 첫 줄의 이름이 아니다.
        file.text
            .trim_start_matches('\u{feff}')
            .lines()
            .zip(1..)
            .map(move |(text, line)| (file, text, line))
    })
}

fn is_revoked(revoked: &[PublicKey], key: &PublicKey) -> bool {
    revoked
        .iter()
        .any(|revoked| revoked.key_data() == key.key_data())
}

/// 칸 사이를 공백 하나로 맞춘 줄. `ssh`는 탭과 여러 칸도 받지만 `Entry`는 공백 하나만 받는다.
fn single_spaced(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `known_hosts`에 적는 이름. 기본 포트가 아니면 `[호스트]:포트`다. `ssh`처럼 소문자로 본다.
fn known_name(host: &str, port: u16) -> String {
    let host = host.to_lowercase();
    if port == 22 {
        host
    } else {
        format!("[{host}]:{port}")
    }
}

fn matches_name(patterns: &HostPatterns, name: &str) -> bool {
    match patterns {
        HostPatterns::Patterns(names) => names.iter().any(|known| known.to_lowercase() == name),
        HostPatterns::HashedName { salt, hash } => {
            // known_hosts의 형식이 HMAC-SHA1이다. 이름을 감추는 데만 쓰고 키를 믿는 근거는 키 자체다.
            let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, salt);
            hmac::verify(&key, name.as_bytes(), hash).is_ok()
        }
    }
}

/// 서버가 내민 키를 저장된 키와 견준다. 저장된 키가 있으면 종류가 달라도 같은 것이 없으면 바뀐 것이다.
/// 종류만 다르다고 처음 보는 키로 묻으면, 중간자가 저장되지 않은 종류의 키를 내밀어 확인 창을 띄울 수 있다.
pub(crate) fn verdict(keys: &HostKeys<'_>, offered: &PublicKey) -> Verdict {
    if is_revoked(&keys.revoked, offered) {
        return Verdict::Revoked;
    }
    let known = &keys.known;
    if known
        .iter()
        .any(|known| known.key.key_data() == offered.key_data())
    {
        return Verdict::Trusted;
    }
    // 같은 종류의 키가 있으면 그 줄이 사용자가 지울 줄이다.
    known
        .iter()
        .find(|known| known.key.algorithm() == offered.algorithm())
        .or(known.first())
        .map_or(Verdict::New, |known| Verdict::Changed {
            file: known.file.to_owned(),
            line: known.line,
        })
}

/// 서버에 요구할 호스트 키 종류. 저장된 종류를 앞에 둔다(철회된 키는 치지 않는다). SHA-1로 서명하는 `ssh-rsa`는
/// 넣지 않는다.
pub(crate) fn host_key_algorithms(keys: &HostKeys<'_>) -> Vec<Algorithm> {
    let known: Vec<_> = keys
        .known
        .iter()
        .filter(|known| !is_revoked(&keys.revoked, &known.key))
        .collect();
    let mut algorithms = vec![
        Algorithm::Ed25519,
        Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP256,
        },
        Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP384,
        },
        Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP521,
        },
        Algorithm::Rsa {
            hash: Some(HashAlg::Sha512),
        },
        Algorithm::Rsa {
            hash: Some(HashAlg::Sha256),
        },
    ];
    let is_known = |algorithm: &Algorithm| {
        known.iter().any(|known| {
            // RSA 키는 서명 해시와 상관없이 같은 키다.
            match (known.key.algorithm(), algorithm) {
                (Algorithm::Rsa { .. }, Algorithm::Rsa { .. }) => true,
                (stored, algorithm) => stored == *algorithm,
            }
        })
    };
    // 안정 정렬이라 저장된 종류끼리, 나머지끼리의 순서는 그대로다.
    algorithms.sort_by_key(|algorithm| !is_known(algorithm));
    algorithms
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use russh::keys::{Algorithm, EcdsaCurve, HashAlg, PublicKey};

    use super::{KnownHostsFile, Verdict, host_key_algorithms, host_keys, verdict};

    const ED25519: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIP6UG1Wpq02F8lMC+rri1kUIDh1weBR3IStdSwSRUxQH";
    const OTHER: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKNKnnE9A4/xsn2wRB5PyTyVJDOlBaPO/TZ3T0hRSnds";
    const ECDSA: &str = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBKhNMVjhMC9F1MH14p4kkDZC2yovmKjMAy3nNezKNDi8tc1vuhYI4OJ8YXsDMR5J4Vr/0C75arGZSJffdggRpqQ=";
    const RSA: &str = "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABgQDfIR9wMmPWZqN8UwgfD7FdWPuKqii0vAHVvd8WoUpShOQn6A1v7FTO7bi1KiGrGumCid9TSWZcTR84adHHt5kmbpSv7/HZuOa9sHTi6wC2VCuEl+SRMiFfJYXpCk9TuAWnvWCJ6pBSEc1x9jYr4wsvZFJHyMuB8idxQdyffH+Gm0prUN1IoDaOMLRrV9+avetyiVEFcYw6Kh3p3MPjUiPEYsjsZC368+jDBkbrlbFDeVgLZHJtyMjyCCnYC312vONK5JsefOHsch4tqTfXUDBDkDxqTGqW47gRhTAiyqzpiKmSmY9GfOOV9ue1fbNkpfFhee15V9FmVDsBeGbuxwJVX6Xk1ABrzOGAZ7hYv2vd7pZFq1hTZY8vVjsKTpoZfsYaB9yuLiYYIhq9e5sGRfj0M1j4Pn818ZAUITNQWGUQi411OJ3+o24HpASpe6DhnNGJcHohVlEyMpXbXIQEZR3BA0Zlc5i2/b+w8xVPOwXlTJ+2M2ujN3Q9MAAPKuguCh8=";
    /// `ssh-keygen -H`가 `bastion.example.com`과 `[bastion.example.com]:2222`를 감춘 줄.
    const HASHED: &str = "|1|0wDP7fT9rL2T71C1JrApDD7uXFo=|9R6CqTUwpy2PbdG3+T5U4zRLAlE= ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIP6UG1Wpq02F8lMC+rri1kUIDh1weBR3IStdSwSRUxQH
|1|cH//wZcjY6GLjflWYISohRLO3Xw=|f1K7MueL72CfD+wfw9U8Var2zRk= ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIP6UG1Wpq02F8lMC+rri1kUIDh1weBR3IStdSwSRUxQH
";

    fn key(text: &str) -> PublicKey {
        text.parse().unwrap()
    }

    fn file(path: &str, text: &str) -> KnownHostsFile {
        KnownHostsFile {
            path: path.into(),
            text: text.into(),
        }
    }

    fn judge(text: &str, host: &str, port: u16, offered: &str) -> Verdict {
        judge_all(&[file("known_hosts", text)], host, port, offered)
    }

    fn judge_all(files: &[KnownHostsFile], host: &str, port: u16, offered: &str) -> Verdict {
        verdict(&host_keys(files, host, port), &key(offered))
    }

    fn changed(path: &str, line: usize) -> Verdict {
        Verdict::Changed {
            file: PathBuf::from(path),
            line,
        }
    }

    #[test]
    fn same_key_is_trusted() {
        let cases = [
            (format!("bastion.example.com {ED25519}\n"), 22),
            (
                format!("10.0.0.5,bastion.example.com {ED25519} 설명\r\n"),
                22,
            ),
            (format!("[bastion.example.com]:2222 {ED25519}"), 2222),
            (format!("BASTION.Example.com {ED25519}"), 22),
            (HASHED.to_owned(), 22),
            (HASHED.to_owned(), 2222),
        ];
        for (text, port) in cases {
            for host in ["bastion.example.com", "Bastion.EXAMPLE.com"] {
                assert_eq!(
                    judge(&text, host, port, ED25519),
                    Verdict::Trusted,
                    "{host}:{port}, {text}"
                );
            }
        }
    }

    #[test]
    fn unknown_host_is_new() {
        assert_eq!(judge("", "bastion.example.com", 22, ED25519), Verdict::New);
        let text = format!("other.example.com {ED25519}\n[bastion.example.com]:2222 {ED25519}\n");
        assert_eq!(
            judge(&text, "bastion.example.com", 22, ED25519),
            Verdict::New
        );
        assert_eq!(
            judge(HASHED, "bastion.example.com", 2223, ED25519),
            Verdict::New
        );
        assert_eq!(judge(HASHED, "example.com", 22, ED25519), Verdict::New);
    }

    #[test]
    fn changed_key_names_file_and_line() {
        let text = format!("# 설명\n\nother {OTHER}\nbastion {OTHER}\n");

        assert_eq!(
            judge(&text, "bastion", 22, ED25519),
            changed("known_hosts", 4)
        );
        assert_eq!(
            judge(HASHED, "bastion.example.com", 2222, OTHER),
            changed("known_hosts", 2)
        );
    }

    #[test]
    fn different_key_type_counts_as_changed() {
        let text = format!("bastion {RSA}\n");

        assert_eq!(
            judge(&text, "bastion", 22, ED25519),
            changed("known_hosts", 1)
        );
    }

    /// 여러 줄 가운데 같은 종류의 키가 있으면 그 줄을 알린다. 사용자가 지울 줄이다.
    #[test]
    fn changed_prefers_line_of_same_type() {
        let text = format!("bastion {RSA}\nbastion {OTHER}\n");

        assert_eq!(
            judge(&text, "bastion", 22, ED25519),
            changed("known_hosts", 2)
        );
    }

    #[test]
    fn any_matching_key_wins() {
        let files = [
            file("app", &format!("bastion {OTHER}\n")),
            file("user", &format!("bastion {RSA}\nbastion {ED25519}\n")),
        ];

        assert_eq!(judge_all(&files, "bastion", 22, ED25519), Verdict::Trusted);
        assert_eq!(judge_all(&files, "bastion", 22, ECDSA), changed("app", 1));
    }

    #[test]
    fn markers_and_wildcards_are_ignored() {
        let text = format!(
            "@cert-authority bastion {ED25519}\n*.example.com {ED25519}\nbast?on {ED25519}\n"
        );

        for host in ["bastion", "a.example.com"] {
            assert_eq!(judge(&text, host, 22, ED25519), Verdict::New, "{host}");
        }
    }

    /// 철회된 키는 같은 키의 보통 줄이 있어도, 호스트 패턴이 달라도, 다른 파일에 있어도 믿지 않는다.
    #[test]
    fn revoked_key_is_refused_even_with_plain_line() {
        let cases = [
            format!("bastion {ED25519}\n@revoked bastion {ED25519}\n"),
            format!("@revoked bastion {ED25519}\nbastion {ED25519}\n"),
            format!("bastion {ED25519}\n@revoked other.example.com {ED25519}\n"),
            format!("bastion {ED25519}\n@revoked  *\t{ED25519} 설명\n"),
            format!("{HASHED}@revoked * {ED25519}\n"),
        ];
        for text in cases {
            for host in ["bastion", "bastion.example.com"] {
                assert_eq!(
                    judge(&text, host, 22, ED25519),
                    Verdict::Revoked,
                    "{host}, {text}"
                );
            }
        }
        let files = [
            file("app", &format!("bastion {ED25519}\n")),
            file("user", &format!("@revoked * {ED25519}\n")),
        ];
        assert_eq!(judge_all(&files, "bastion", 22, ED25519), Verdict::Revoked);
    }

    /// `@revoked` 줄만 있는 호스트가 그 키를 내밀면 처음 보는 키로 묻지 않는다. 다른 키는 다른 줄로 판단한다.
    #[test]
    fn revoked_only_is_not_new() {
        let revoked = format!("@revoked * {ED25519}\n");

        assert_eq!(judge(&revoked, "bastion", 22, ED25519), Verdict::Revoked);
        assert_eq!(judge(&revoked, "bastion", 22, OTHER), Verdict::New);

        let with_other = format!("{revoked}bastion {OTHER}\n");
        assert_eq!(judge(&with_other, "bastion", 22, ED25519), Verdict::Revoked);
        assert_eq!(judge(&with_other, "bastion", 22, OTHER), Verdict::Trusted);
        assert_eq!(
            judge(&with_other, "bastion", 22, ECDSA),
            changed("known_hosts", 2)
        );
    }

    /// 철회된 키의 종류는 앞에 두지 않는다. 그래도 그 줄은 저장된 키라 다른 키를 내밀면 바뀐 키다. 처음 보는 키로 물으면
    /// 키가 털린 호스트에서 중간자가 확인 창을 띄울 수 있다.
    #[test]
    fn revoked_algorithm_is_not_preferred() {
        let text = format!("bastion {RSA}\n@revoked * {RSA}\n");
        let files = [file("known_hosts", &text)];

        assert_eq!(
            host_key_algorithms(&host_keys(&files, "bastion", 22))[0],
            Algorithm::Ed25519
        );
        assert_eq!(
            judge(&text, "bastion", 22, ED25519),
            changed("known_hosts", 1)
        );
    }

    /// `ssh`처럼 탭과 여러 칸으로 나눈 줄도 읽는다. 건너뛰면 바뀐 키를 처음 보는 키로 묻는다.
    #[test]
    fn any_whitespace_separates_fields() {
        let tabbed = ED25519.replace(' ', "\t");
        let cases = [
            format!("bastion\t{tabbed}\n"),
            format!("bastion  {ED25519}\n"),
            format!("bastion {ED25519}\t내 서버 설명\n"),
            format!("  bastion {ED25519}  \r\n"),
            format!("\u{feff}bastion {ED25519}\n"),
        ];
        for text in cases {
            assert_eq!(
                judge(&text, "bastion", 22, ED25519),
                Verdict::Trusted,
                "{text:?}"
            );
            assert_eq!(
                judge(&text, "bastion", 22, OTHER),
                changed("known_hosts", 1),
                "{text:?}"
            );
        }
    }

    #[test]
    fn broken_lines_are_skipped() {
        let text = format!(
            "bastion\nbastion ssh-ed25519\nbastion ssh-ed25519 !!!!\n|1|x|y {ED25519}\nbastion ssh-new AAAA\nbastion {ED25519}\n"
        );

        assert_eq!(judge(&text, "bastion", 22, ED25519), Verdict::Trusted);
        assert_eq!(
            judge(&text, "bastion", 22, OTHER),
            changed("known_hosts", 6)
        );
    }

    #[test]
    fn known_types_come_first() {
        let order = |text: &str| {
            let files = [file("known_hosts", text)];
            host_key_algorithms(&host_keys(&files, "bastion", 22))
        };
        let ecdsa = |curve| Algorithm::Ecdsa { curve };
        let rsa = |hash| Algorithm::Rsa { hash: Some(hash) };
        let default = vec![
            Algorithm::Ed25519,
            ecdsa(EcdsaCurve::NistP256),
            ecdsa(EcdsaCurve::NistP384),
            ecdsa(EcdsaCurve::NistP521),
            rsa(HashAlg::Sha512),
            rsa(HashAlg::Sha256),
        ];

        assert_eq!(order(""), default);
        assert_eq!(
            order(&format!("bastion {RSA}\n"))[..3],
            [
                rsa(HashAlg::Sha512),
                rsa(HashAlg::Sha256),
                Algorithm::Ed25519
            ]
        );
        assert_eq!(
            order(&format!("bastion {ECDSA}\n"))[..2],
            [ecdsa(EcdsaCurve::NistP256), Algorithm::Ed25519]
        );
        for text in ["", RSA, ECDSA] {
            assert_eq!(order(&format!("bastion {text}\n")).len(), default.len());
        }
    }
}
