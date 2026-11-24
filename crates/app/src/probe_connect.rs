//! 측정 모드의 연결 정보. 측정 스크립트만 환경변수로 넣고, 앱은 `main.rs`에서만 읽는다.
//!
//! 연결 정보는 저장하지 않는다. 비밀번호는 환경변수에서 읽어 [`ConnectionConfig`]로만 넘기고 어디에도
//! 기록하지 않는다. 측정에는 테스트 컨테이너만 쓴다.

use dadb_core::{ConnectionConfig, Password, TlsMode};

/// 연결 대상 `사용자@호스트:포트/DB`.
pub const PROBE_CONNECT_ENV: &str = "DADB_PROBE_CONNECT";
/// 연결 비밀번호.
pub const PROBE_PASSWORD_ENV: &str = "DADB_PROBE_PASSWORD";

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
        host: host.to_owned(),
        port,
        user: user.to_owned(),
        password: Password::new(password),
        database: database.to_owned(),
        tls: TlsMode::Disable,
    })
}

#[cfg(test)]
mod tests {
    use super::parse_probe_target;

    #[test]
    fn parse_probe_target_reads_user_host_port_db() {
        let config = parse_probe_target("postgres@localhost:55432/postgres", "pw").unwrap();

        assert_eq!(
            (&*config.user, &*config.host, config.port, &*config.database),
            ("postgres", "localhost", 55432, "postgres")
        );
        assert_eq!(config.password.expose(), "pw");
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
