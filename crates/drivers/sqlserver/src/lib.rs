//! DA-DB의 SQL Server 드라이버.
//!
//! TDS 7.4를 직접 말한다. 있는 크레이트로는 core의 약속(문장 단위가 아닌 배치 실행, 행 수, 트랜잭션 상태, 결과 집합 여럿, 취소에
//! 안전한 묶음 받기, SSH 터널, 인증서 실패의 갈래)을 지킬 수 없어서다(Task #76 수행계획서 3.1절). TLS는 다른 드라이버와 같은
//! 설정(`dadb-driver-net`)이다.
//!
//! SQL 로그인과, Windows에서는 지금 Windows 계정으로 로그인한다(#181). TDS 8.0(`Encrypt=Strict`)과 Entra ID는 지원하지
//! 않는다.

mod activity;
mod browser;
mod cancel;
mod catalog;
mod collation;
mod connection;
mod cursor;
mod ddl;
mod decode;
mod error;
mod handshake;
mod login;
mod maintenance;
mod packet;
mod prelogin;
mod read_only;
mod rows;
mod script;
#[cfg(windows)]
mod sspi;
mod stream;
mod token;
mod types;
mod windows_login;

use std::borrow::Cow;
use std::io;
use std::time::Duration;

use dadb_core::{
    AccessMode, CommitMode, ConnectError, Connection, ConnectionConfig, ConnectionPurpose, Driver,
    HostForm, LoginMethod, NetworkDefaults, NetworkTarget, QueryError, Route, SqlDialect, Target,
    TargetForm, Text, Value, split_instance, tr,
};

pub use cancel::CANCEL_TIMEOUT;

use crate::browser::{BROWSER_PORT, port_of};
use crate::connection::SqlServerConnection;
use crate::error::unreachable;
use crate::handshake::establish;

/// 연결 시간 제한. 다른 드라이버와 같다.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// SSH는 TCP만 이어 주어 SQL Server Browser(UDP)에 물을 수 없다.
const INSTANCE_THROUGH_TUNNEL: Text = Text::new(
    "SSH 터널이나 프록시로는 인스턴스의 포트를 찾을 수 없습니다. 인스턴스 이름을 빼고 포트를 입력하세요",
    "The port of an instance cannot be found through an SSH tunnel or a proxy. Remove the instance \
     name and enter the port",
);

/// Windows 계정의 토큰은 Windows가 만든다.
const LOGINS: &[LoginMethod] = if cfg!(windows) {
    &[LoginMethod::Password, LoginMethod::WindowsAccount]
} else {
    LoginMethod::PASSWORD_ONLY
};

/// SQL Server 드라이버.
pub struct SqlServerDriver;

#[async_trait::async_trait]
impl Driver for SqlServerDriver {
    fn id(&self) -> &'static str {
        "sqlserver"
    }

    fn name(&self) -> &'static str {
        "SQL Server"
    }

    /// DB 이름은 비워 둔다. 서버가 그 로그인의 기본 DB(대개 `master`)로 연결한다.
    fn target_form(&self) -> TargetForm {
        TargetForm::Network(NetworkDefaults {
            port: 1433,
            user: "sa",
            database: "",
            logins: LOGINS,
            host: HostForm::AddressOrInstance,
            client_cert: dadb_core::ClientCertSupport::Unsupported,
        })
    }

    fn dialect(&self) -> SqlDialect {
        SqlDialect::SqlServer
    }

    /// Attention은 그 문장만 멈추고 트랜잭션과 앞의 변경을 남긴다(`XACT_ABORT`가 꺼져 있을 때).
    fn cancel_keeps_transaction(&self, _sql: &str) -> bool {
        true
    }

    async fn connect(
        &self,
        config: &ConnectionConfig,
    ) -> Result<Box<dyn Connection>, ConnectError> {
        let Target::Network(target) = &config.target else {
            return Err(ConnectError::UnsupportedTarget);
        };
        if !LOGINS.contains(&target.login) {
            target.login.require_password()?;
        }
        let connected = async {
            let found = locate(target, BROWSER_PORT).await?;
            let established = establish(&found, config.purpose.application_name()).await?;
            let mut conn = SqlServerConnection::new(established, config.access);
            if config.access == AccessMode::ReadOnly {
                check_read_only(&mut conn).await?;
            }
            // 트리 연결은 늘 자동 커밋이다. 서버 설정(`user options`)이 켜 둔 것도 자동이면 끈다.
            let commit = match config.purpose {
                ConnectionPurpose::Editor => config.commit,
                ConnectionPurpose::Catalog => CommitMode::Auto,
            };
            conn.set_commit_mode(commit).await.map_err(setup_failed)?;
            if config.purpose == ConnectionPurpose::Catalog {
                conn.command(catalog::SESSION).await.map_err(setup_failed)?;
            }
            Ok::<_, ConnectError>(conn)
        };
        let conn = tokio::time::timeout(CONNECT_TIMEOUT, connected)
            .await
            .map_err(|_| {
                unreachable(io::Error::new(
                    io::ErrorKind::TimedOut,
                    tr!("연결 시간 초과", "The connection timed out"),
                ))
            })??;
        Ok(Box::new(conn))
    }
}

/// 실제로 연결할 주소. `서버\인스턴스`로 적었으면 그 인스턴스의 포트를 찾아 바꾼다.
async fn locate(
    target: &NetworkTarget,
    browser_port: u16,
) -> Result<Cow<'_, NetworkTarget>, ConnectError> {
    let (server, instance) = split_instance(&target.host);
    // SSMS와 연결 문자열은 이 PC를 이렇게도 적는다.
    let server = match server {
        "." | "(local)" => "localhost",
        other => other,
    };
    if server == target.host {
        return Ok(Cow::Borrowed(target));
    }
    let port = match (instance, &target.route) {
        (None, _) => target.port,
        (Some(instance), Route::Direct) => port_of(server, instance, browser_port).await?,
        (Some(_), Route::Tunnel(_) | Route::Unopened) => {
            return Err(unreachable(INSTANCE_THROUGH_TUNNEL.get()));
        }
    };
    Ok(Cow::Owned(NetworkTarget {
        host: server.to_owned(),
        port,
        ..target.clone()
    }))
}

/// 배치마다 붙이는 머리글이 이 서버에서 듣는지 본다. 아니면 쓰기가 되는 연결을 돌려주지 않는다.
async fn check_read_only(conn: &mut SqlServerConnection) -> Result<(), ConnectError> {
    match conn.single_value(read_only::CHECK).await {
        Ok(Some(Value::Int(read_only::APPLIED))) => Ok(()),
        Err(err @ QueryError::ConnectionLost(_)) => Err(unreachable(err)),
        _ => Err(ConnectError::ReadOnlyNotApplied),
    }
}

/// 연결 직후 설정 문장이 실패했다.
fn setup_failed(err: QueryError) -> ConnectError {
    match err {
        QueryError::Server(err) => ConnectError::Rejected(err),
        other => unreachable(other),
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use dadb_core::{ConnectError, LoginMethod, NetworkTarget, Password, Route, TlsMode};

    use super::locate;

    fn target(host: &str, route: Route) -> NetworkTarget {
        NetworkTarget {
            host: host.into(),
            port: 1433,
            login: LoginMethod::Password,
            user: "sa".into(),
            password: Password::new("pw"),
            database: String::new(),
            tls: TlsMode::Prefer,
            route,
            client_cert: None,
        }
    }

    /// 인스턴스를 적지 않으면 묻지 않고 적은 포트를 쓴다.
    #[tokio::test]
    async fn names_without_an_instance_keep_the_port() {
        for (host, server) in [
            ("db.example.test", "db.example.test"),
            ("db\\", "db"),
            (".", "localhost"),
            ("(local)", "localhost"),
        ] {
            let target = target(host, Route::Direct);
            let found = locate(&target, 1).await.unwrap();
            assert_eq!((found.host.as_str(), found.port), (server, 1433), "{host}");
            assert_eq!(matches!(found, Cow::Borrowed(_)), host == server);
        }
    }

    /// 터널로는 Browser에 물을 수 없다. 포트를 입력하라고 알린다.
    #[tokio::test]
    async fn an_instance_through_a_tunnel_asks_for_the_port() {
        let target = target(r"db\SALES", Route::Unopened);
        match locate(&target, 1).await {
            Err(ConnectError::Unreachable(source)) => {
                assert!(source.to_string().contains("포트를 입력하세요"), "{source}");
            }
            other => panic!("연결하지 않아야 한다: {other:?}"),
        }
    }
}
