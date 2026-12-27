//! 측정 모드의 연결 정보. 측정 스크립트만 환경변수로 넣고, 앱은 `main.rs`에서만 읽는다.
//!
//! 연결 정보는 저장하지 않는다. 비밀번호는 환경변수에서 읽어 [`ConnectionConfig`]로만 넘기고 어디에도
//! 기록하지 않는다. 측정에는 테스트 컨테이너만 쓴다.

use std::sync::Arc;

use dadb_core::{
    AccessMode, ConnectionConfig, Driver, LoginMethod, NetworkTarget, Password, Route, Target,
    TlsMode,
};

/// 연결 대상 `사용자@호스트:포트/DB`. `;`로 여러 대상을 주면 대상마다 연결한다(#62, 비밀번호는 같다).
pub const PROBE_CONNECT_ENV: &str = "DADB_PROBE_CONNECT";
/// 드라이버 id(`sqlserver` 등). 없으면 첫 드라이버(PostgreSQL)다. 빌드에 없는 id면 연결하지 않는다.
pub const PROBE_DRIVER_ENV: &str = "DADB_PROBE_DRIVER";
/// 연결 비밀번호.
pub const PROBE_PASSWORD_ENV: &str = "DADB_PROBE_PASSWORD";
/// TLS 모드(연결 파일의 값). 없으면 암호화하지 않는다.
pub const PROBE_TLS_ENV: &str = "DADB_PROBE_TLS";
/// 연결한 뒤 스키마 트리에서 펼칠 스키마 이름. 큰 스키마를 펼친 상태를 잴 때 쓴다(#24).
pub const PROBE_EXPAND_ENV: &str = "DADB_PROBE_EXPAND";

/// 측정 모드 연결이 쓸 드라이버. `id`가 없으면 첫 드라이버다.
pub fn probe_driver(drivers: &[Arc<dyn Driver>], id: Option<&str>) -> Option<Arc<dyn Driver>> {
    let named = |driver: &&Arc<dyn Driver>| id.is_none_or(|id| driver.id() == id);
    drivers.iter().find(named).cloned()
}

/// 펼칠 스키마 이름을 읽는다. 비었으면 `None`이다.
pub fn parse_probe_expand(text: Option<&str>) -> Option<String> {
    text.filter(|name| !name.is_empty()).map(str::to_owned)
}

/// `사용자@호스트:포트/DB`를 읽는다. 모양이 맞지 않으면 `None`.
pub fn parse_probe_target(text: &str, password: &str) -> Option<ConnectionConfig> {
    let (user, rest) = text.split_once('@')?;
    let (host_port, database) = rest.split_once('/')?;
    let (host, port) = host_port.rsplit_once(':')?;
    let port = port.parse::<u16>().ok().filter(|port| *port != 0)?;
    if [user, host, database].iter().any(|part| part.is_empty()) {
        return None;
    }
    Some(ConnectionConfig {
        target: Target::Network(NetworkTarget {
            host: host.to_owned(),
            port,
            user: user.to_owned(),
            login: LoginMethod::Password,
            password: Password::new(password),
            database: database.to_owned(),
            tls: TlsMode::Disable,
            route: Route::Direct,
            client_cert: None,
        }),
        access: AccessMode::ReadWrite,
        purpose: dadb_core::ConnectionPurpose::Editor,
        commit: dadb_core::CommitMode::Auto,
    })
}

/// `;`로 나눈 여러 대상을 읽는다. 빈 칸은 건너뛴다. 하나라도 모양이 맞지 않거나 대상이 없으면 `None`이다(측정 모드
/// 연결을 하지 않는다).
pub fn parse_probe_targets(text: &str, password: &str) -> Option<Vec<ConnectionConfig>> {
    let targets: Option<Vec<ConnectionConfig>> = text
        .split(';')
        .map(str::trim)
        .filter(|target| !target.is_empty())
        .map(|target| parse_probe_target(target, password))
        .collect();
    targets.filter(|targets| !targets.is_empty())
}

/// TLS 모드를 읽는다. 값은 연결 파일과 같다(`disable`, `prefer`, `require`, `verify-full`). 없으면
/// `Disable`이고, 모르는 값이면 `None`이다.
///
/// `verify-ca`는 CA 파일이 있어야 해서 받지 않는다. `verify-full`은 OS 인증서 저장소로 검증한다.
pub fn parse_probe_tls(text: Option<&str>) -> Option<TlsMode> {
    match text {
        None | Some("disable") => Some(TlsMode::Disable),
        Some("prefer") => Some(TlsMode::Prefer),
        Some("require") => Some(TlsMode::Require),
        Some("verify-full") => Some(TlsMode::VerifyFull { ca_file: None }),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{Target, TlsMode};

    use super::{parse_probe_expand, parse_probe_target, parse_probe_targets, parse_probe_tls};

    #[test]
    fn probe_expand_reads_schema_name() {
        assert_eq!(parse_probe_expand(Some("big")), Some("big".to_owned()));
        assert_eq!(parse_probe_expand(Some("")), None);
        assert_eq!(parse_probe_expand(None), None);
    }

    #[test]
    fn parse_probe_tls_reads_file_values() {
        assert_eq!(parse_probe_tls(None), Some(TlsMode::Disable));
        assert_eq!(parse_probe_tls(Some("disable")), Some(TlsMode::Disable));
        assert_eq!(parse_probe_tls(Some("prefer")), Some(TlsMode::Prefer));
        assert_eq!(parse_probe_tls(Some("require")), Some(TlsMode::Require));
        assert_eq!(
            parse_probe_tls(Some("verify-full")),
            Some(TlsMode::VerifyFull { ca_file: None })
        );
        // verify-ca는 CA 파일이 있어야 해서 받지 않는다. 모르는 값이면 측정 연결을 하지 않는다.
        for text in ["verify-ca", "on", "", "Require"] {
            assert_eq!(parse_probe_tls(Some(text)), None, "{text}");
        }
    }

    #[test]
    fn parse_probe_target_reads_user_host_port_db() {
        let config = parse_probe_target("postgres@localhost:55432/postgres", "pw").unwrap();

        let Target::Network(config) = config.target else {
            panic!("네트워크 대상이어야 한다");
        };
        assert_eq!(
            (&*config.user, &*config.host, config.port, &*config.database),
            ("postgres", "localhost", 55432, "postgres")
        );
        assert_eq!(config.password.expose(), "pw");
    }

    #[test]
    fn parse_probe_targets_splits_on_semicolons() {
        let configs =
            parse_probe_targets("a@h:1/d; b@h:2/e;;", "pw").expect("대상 둘을 읽어야 한다");
        let users: Vec<String> = configs
            .iter()
            .map(|config| match &config.target {
                Target::Network(network) => network.user.clone(),
                Target::File(_) => panic!("네트워크 대상이어야 한다"),
            })
            .collect();

        assert_eq!(users, ["a", "b"]);
        assert!(parse_probe_targets("a@h:1/d;bad", "pw").is_none());
        assert!(parse_probe_targets(" ; ", "pw").is_none());
    }

    #[test]
    fn parse_probe_target_rejects_malformed() {
        for text in [
            "@:/",
            "postgres@localhost/postgres",
            "postgres@localhost:abc/postgres",
            "postgres@localhost:0/postgres",
            "localhost:5432/postgres",
            "postgres@:5432/postgres",
            "postgres@localhost:5432/",
        ] {
            assert!(parse_probe_target(text, "pw").is_none(), "{text}");
        }
    }
}
