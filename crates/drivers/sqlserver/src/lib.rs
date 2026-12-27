//! DA-DB의 SQL Server 드라이버.
//!
//! TDS 7.4를 직접 말한다. 있는 크레이트로는 core의 약속(문장 단위가 아닌 배치 실행, 행 수, 트랜잭션 상태, 결과 집합 여럿, 취소에
//! 안전한 묶음 받기, SSH 터널, 인증서 실패의 갈래)을 지킬 수 없어서다(Task #76 수행계획서 3.1절). TLS는 다른 드라이버와 같은
//! 설정(`dadb-driver-net`)이다.
//!
//! SQL 로그인과, Windows에서는 지금 Windows 계정으로 로그인한다(#181). 명명된 인스턴스(SQL Browser), TDS
//! 8.0(`Encrypt=Strict`), Entra ID는 지원하지 않는다.

mod activity;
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

use std::io;
use std::time::Duration;

use dadb_core::{
    AccessMode, CommitMode, ConnectError, Connection, ConnectionConfig, ConnectionPurpose, Driver,
    LoginMethod, NetworkDefaults, QueryError, SqlDialect, Target, TargetForm, Text, Value, tr,
};

pub use cancel::CANCEL_TIMEOUT;

use crate::connection::SqlServerConnection;
use crate::error::unreachable;
use crate::handshake::establish;

/// 연결 시간 제한. 다른 드라이버와 같다.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

const NAMED_INSTANCE: Text = Text::new(
    "명명된 인스턴스(호스트\\이름)는 지원하지 않습니다. 호스트와 인스턴스 포트를 입력하세요",
    "Named instances (host\\name) are not supported. Enter the host and the port of the instance",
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
        // SSMS처럼 적은 이름이다. 그대로 두면 "호스트를 찾지 못한다"만 보여 까닭을 알 수 없다.
        if target.host.contains('\\') {
            return Err(unreachable(NAMED_INSTANCE.get()));
        }
        let connected = async {
            let established = establish(target, config.purpose.application_name()).await?;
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
