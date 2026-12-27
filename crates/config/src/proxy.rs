//! 저장된 연결의 SOCKS5 프록시(#184)와 입력값 검증.

use dadb_core::{ProxyConfig, ProxyLogin, split_instance};

use crate::keychain::{SecretKind, Secrets};
use crate::profile::{FieldError, PasswordStorage, parse_port};

/// SOCKS 프록시의 기본 포트. 새 연결 폼의 처음 값이다.
pub const PROXY_DEFAULT_PORT: u16 = 1080;

/// 저장된 프록시. 비밀번호는 담지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyProfile {
    /// 호스트 이름이나 IP 주소.
    pub host: String,
    /// 포트.
    pub port: u16,
    /// 계정. 없으면 로그인하지 않는다.
    pub login: Option<ProxyLoginProfile>,
}

/// 저장된 프록시 계정.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyLoginProfile {
    /// 사용자 이름.
    pub user: String,
    /// 비밀번호를 두는 곳.
    pub secret: PasswordStorage,
}

impl ProxyProfile {
    /// 연결할 때 쓸 프록시. 비밀번호를 모으지 못했으면 빈 값이다.
    pub(crate) fn to_config(&self, secrets: &Secrets) -> ProxyConfig {
        ProxyConfig {
            host: self.host.clone(),
            port: self.port,
            login: self.login.as_ref().map(|login| ProxyLogin {
                user: login.user.clone(),
                password: secrets.or_empty(SecretKind::ProxyPassword),
            }),
        }
    }
}

/// 편집 대화상자의 프록시 칸 그대로.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyInput {
    /// 프록시를 쓰는지. 끄면 나머지 칸은 쓰지 않는다.
    pub enabled: bool,
    /// 호스트.
    pub host: String,
    /// 포트(숫자 문자열).
    pub port: String,
    /// 사용자 이름. 비우면 로그인하지 않는다.
    pub user: String,
    /// 비밀번호 칸에 친 것이 있는지. 사용자를 빠뜨린 것을 알아보는 데만 쓴다.
    pub password_typed: bool,
    /// 비밀번호를 두는 곳. 사용자가 없으면 쓰지 않는다.
    pub secret: PasswordStorage,
}

impl ProxyInput {
    /// 프록시를 쓰지 않는 입력값.
    #[must_use]
    pub fn off() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            port: PROXY_DEFAULT_PORT.to_string(),
            user: String::new(),
            password_typed: false,
            secret: PasswordStorage::Keychain,
        }
    }
}

/// 입력값으로 프록시 설정을 만든다. 껐으면 `None`이고 다른 칸은 보지 않는다. 앞뒤 공백은 지운다.
///
/// `db_host`가 이 PC의 유닉스 소켓(`/…`)이거나 인스턴스(`서버\인스턴스`)를 담으면 프록시와 함께 쓸 수 없다. 앞의 것은 이 PC에
/// 있고, 뒤의 것은 포트를 UDP로 찾는데 프록시가 이어 주지 않는다.
pub(crate) fn proxy_profile(
    input: &ProxyInput,
    db_host: &str,
) -> Result<Option<ProxyProfile>, FieldError> {
    if !input.enabled {
        return Ok(None);
    }
    if db_host.starts_with('/') {
        return Err(FieldError::SocketWithProxy);
    }
    if split_instance(db_host).1.is_some() {
        return Err(FieldError::InstanceWithProxy);
    }
    let host = input.host.trim();
    if host.is_empty() {
        return Err(FieldError::EmptyProxyHost);
    }
    if host.contains('@') || host.contains("://") {
        return Err(FieldError::BadProxyHost);
    }
    let port = parse_port(&input.port).ok_or(FieldError::BadProxyPort)?;
    let user = input.user.trim();
    if user.is_empty() && input.password_typed {
        return Err(FieldError::EmptyProxyUser);
    }
    Ok(Some(ProxyProfile {
        host: host.to_owned(),
        port,
        login: (!user.is_empty()).then(|| ProxyLoginProfile {
            user: user.to_owned(),
            secret: input.secret,
        }),
    }))
}

#[cfg(test)]
mod tests {
    use dadb_core::{
        AccessMode, CommitMode, LoginMethod, Password, Route, Target, TargetKind, TunnelConfig,
    };

    use super::*;
    use crate::client_cert::ClientCertInput;
    use crate::profile::{
        ConnectionId, ConnectionProfile, ConnectionTag, FieldSection, ProfileInput, SecretChange,
        TlsKind, TypedPassword, TypedSecrets, build_profile, secret_changes,
    };
    use crate::ssh::{JumpServers, SshAuthKind, SshInput, SshServerInput};

    fn proxy_input() -> ProxyInput {
        ProxyInput {
            enabled: true,
            host: " proxy.example.com ".into(),
            port: " 1081 ".into(),
            user: " socks ".into(),
            password_typed: true,
            secret: PasswordStorage::Keychain,
        }
    }

    fn input(host: &str, proxy: ProxyInput) -> ProfileInput {
        ProfileInput {
            name: "프록시".into(),
            kind: TargetKind::Network,
            host: host.into(),
            port: "5432".into(),
            login: LoginMethod::Password,
            user: "u".into(),
            database: String::new(),
            password: PasswordStorage::Ask,
            tls: TlsKind::Prefer,
            ca_file: String::new(),
            client_cert: ClientCertInput::off(),
            path: String::new(),
            access: AccessMode::ReadWrite,
            tag: ConnectionTag::Untagged,
            commit: CommitMode::Auto,
            ssh: SshInput::off(),
            proxy,
        }
    }

    fn profile(typed: &ProfileInput) -> ConnectionProfile {
        build_profile(ConnectionId(1), "postgres", typed).expect("맞는 입력값이어야 한다")
    }

    fn secrets() -> Secrets {
        Secrets::from_iter([
            (SecretKind::Password, Password::new("db-pw")),
            (SecretKind::ProxyPassword, Password::new("proxy-pw")),
        ])
    }

    #[test]
    fn proxy_settings_reach_the_tunnel() {
        let saved = profile(&input("db.internal", proxy_input()));

        let Some(TunnelConfig::Proxy(proxy)) = saved.tunnel_config(&secrets()) else {
            panic!("프록시만 거치는 길이어야 한다");
        };

        assert_eq!(
            (proxy.host.as_str(), proxy.port),
            ("proxy.example.com", 1081)
        );
        let login = proxy.login.expect("계정이 있어야 한다");
        assert_eq!(
            (login.user.as_str(), login.password.expose()),
            ("socks", "proxy-pw")
        );
    }

    /// 사용자를 비우면 로그인하지 않고, 물을 비밀번호도 없다.
    #[test]
    fn proxy_without_a_user_has_no_login() {
        let mut typed = proxy_input();
        typed.user = " ".into();
        typed.password_typed = false;
        let saved = profile(&input("db", typed));

        let Some(TunnelConfig::Proxy(proxy)) = saved.tunnel_config(&secrets()) else {
            panic!("프록시만 거치는 길이어야 한다");
        };

        assert!(proxy.login.is_none());
        assert_eq!(saved.secret_kinds(), [SecretKind::Password]);
    }

    /// 프록시를 켠 설정은 길을 열기 전에 드라이버가 받지 않는다. 빠뜨려도 바로 연결하지 않는다.
    #[test]
    fn proxied_connection_is_not_direct() {
        let route = |typed: &ProfileInput| match profile(typed).config(&secrets()).target {
            Target::Network(network) => network.route,
            Target::File(_) => panic!("네트워크 대상이어야 한다"),
        };

        assert!(matches!(
            route(&input("db", proxy_input())),
            Route::Unopened
        ));
        assert!(matches!(
            route(&input("db", ProxyInput::off())),
            Route::Direct
        ));
    }

    /// SSH 터널과 함께 쓰면 첫 SSH 서버에 프록시로 닿는다. 묻는 순서도 거치는 순서다.
    #[test]
    fn proxy_comes_before_the_ssh_server() {
        let mut typed = input("db.internal", proxy_input());
        typed.ssh = SshInput {
            enabled: true,
            server: SshServerInput {
                host: "bastion".into(),
                port: "22".into(),
                user: "me".into(),
                auth: SshAuthKind::Password,
                key_file: String::new(),
                secret: PasswordStorage::Ask,
            },
            jumps: JumpServers::default(),
        };
        let saved = profile(&typed);

        let Some(TunnelConfig::Ssh(ssh)) = saved.tunnel_config(&secrets()) else {
            panic!("SSH 터널이어야 한다");
        };

        assert_eq!(ssh.server.host, "bastion");
        let proxy = ssh.proxy.expect("프록시가 있어야 한다");
        assert_eq!(proxy.host, "proxy.example.com");
        assert_eq!(
            saved.secret_kinds(),
            [
                SecretKind::Password,
                SecretKind::ProxyPassword,
                SecretKind::SshPassword
            ]
        );
    }

    #[test]
    fn proxy_fields_are_checked() {
        type Case = (fn(&mut ProfileInput), FieldError, FieldSection);
        let build = |change: fn(&mut ProfileInput)| {
            let mut typed = input("db", proxy_input());
            change(&mut typed);
            build_profile(ConnectionId(1), "postgres", &typed)
        };
        let cases: [Case; 8] = [
            (
                |typed| typed.proxy.host = " ".into(),
                FieldError::EmptyProxyHost,
                FieldSection::Proxy,
            ),
            (
                |typed| typed.proxy.host = "socks5://proxy".into(),
                FieldError::BadProxyHost,
                FieldSection::Proxy,
            ),
            (
                |typed| typed.proxy.host = "me:pw@proxy".into(),
                FieldError::BadProxyHost,
                FieldSection::Proxy,
            ),
            (
                |typed| typed.proxy.port = "0".into(),
                FieldError::BadProxyPort,
                FieldSection::Proxy,
            ),
            (
                |typed| typed.proxy.user = " ".into(),
                FieldError::EmptyProxyUser,
                FieldSection::Proxy,
            ),
            // 고칠 칸은 서버 탭의 호스트다.
            (
                |typed| typed.host = "/var/run/postgresql".into(),
                FieldError::SocketWithProxy,
                FieldSection::Server,
            ),
            (
                |typed| typed.host = r"db\SQLEXPRESS".into(),
                FieldError::InstanceWithProxy,
                FieldSection::Server,
            ),
            (
                |typed| typed.host = r".\SQLEXPRESS".into(),
                FieldError::InstanceWithProxy,
                FieldSection::Server,
            ),
        ];
        for (change, error, section) in cases {
            assert_eq!(build(change).unwrap_err(), error);
            assert_eq!(error.section(), section, "{error:?}");
        }
        // 끈 칸은 보지 않는다.
        let off = build(|typed| {
            typed.proxy.enabled = false;
            typed.proxy.host = String::new();
            typed.host = "/var/run/postgresql".into();
        });
        assert_eq!(off.expect("프록시를 껐다").proxy(), None);
    }

    /// 프록시를 끄거나 사용자를 지우면 키체인의 비밀번호도 지운다.
    #[test]
    fn dropping_the_account_deletes_its_password() {
        let kind = SecretKind::ProxyPassword;
        let on = profile(&input("db", proxy_input()));
        let off = profile(&input("db", ProxyInput::off()));
        let mut anonymous = proxy_input();
        anonymous.user = String::new();
        anonymous.password_typed = false;
        let anonymous = profile(&input("db", anonymous));
        let typed = |proxy_password| TypedSecrets {
            password: TypedPassword::Typed(""),
            proxy_password,
            ssh_password: "",
            ssh_passphrase: "",
            client_key_passphrase: "",
            jumps: &[],
        };

        let added = secret_changes(None, &on, &typed("proxy-pw"));
        let SecretChange::Set(secret) = added.get(kind) else {
            panic!("비밀번호를 저장해야 한다");
        };
        assert_eq!(secret.expose(), "proxy-pw");
        let kept = secret_changes(Some(&on), &on, &typed(""));
        assert!(matches!(kept.get(kind), SecretChange::Keep));
        for next in [off, anonymous] {
            let removed = secret_changes(Some(&on), &next, &typed(""));
            assert!(matches!(removed.get(kind), SecretChange::Delete));
        }
    }
}
