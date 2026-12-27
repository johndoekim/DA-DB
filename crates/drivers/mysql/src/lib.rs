//! DA-DB의 MySQL·MariaDB 드라이버.
//!
//! 연결과 주고받기는 직접 짜고, 패킷 해석과 인증 암호는 `mysql_common`에 맡긴다. `mysql_async`와 `sqlx-mysql`은
//! 다중 문장(`CLIENT_MULTI_STATEMENTS`)과 클라이언트 파일 전송(`CLIENT_LOCAL_FILES`)을 늘 켜고 끌 수 없어 쓰지
//! 않는다. 이 드라이버는 둘 다 켜지 않아, 서버가 한 번에 문장 하나만 실행하고 클라이언트 파일을 읽지 않는다.
//! TLS는 PostgreSQL 드라이버와 같은 설정(`dadb-driver-net`)이다.

mod activity;
mod auth;
mod backup;
mod cancel;
mod capabilities;
mod catalog;
mod columns;
mod command;
mod connection;
mod ddl;
mod decode;
mod error;
mod handshake;
mod maintenance;
mod outline;
mod packet;
mod status;
mod stream;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

use std::io;
use std::sync::Arc;
use std::time::Duration;

use dadb_core::{
    AccessMode, BackupTools, ConnectError, Connection, ConnectionConfig, Driver, HostForm,
    LoginMethod, NetworkDefaults, QueryError, SqlDialect, Target, TargetForm, Value, tr,
};

pub use cancel::CANCEL_TIMEOUT;

use crate::backup::MySqlTools;
use crate::cancel::MySqlCancelHandle;
use crate::connection::MySqlConnection;
use crate::error::unreachable;
use crate::handshake::{establish_as, tls_config};

/// 연결 시간 제한. PostgreSQL 드라이버와 같다.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// 취소 연결(`KILL QUERY`)이 서버에 알리는 앱 이름(연결 속성 `program_name`). 일반 연결은 연결 용도의 이름을
/// 쓴다(`ConnectionPurpose::application_name`). `performance_schema.session_connect_attrs`에서 이 앱의 연결을
/// 알아볼 수 있다.
const PROGRAM_NAME: &str = "DA-DB";

/// 서버가 클라이언트에 결과를 쓰다가 포기하는 시간(초). 앱은 다 받지 않은 결과를 최대 5분 열어 두고, 정렬하거나
/// 보기만 하는 동안에는 다음 묶음을 당기지 않는다. 서버 기본값(60초)이면 큰 결과를 1분 넘게 보다가 스크롤할 때
/// 연결이 끊긴다. 600초는 MySQL JDBC 드라이버가 스트리밍할 때 쓰는 값(`netTimeoutForStreamingResults`)이다.
const NET_WRITE_TIMEOUT_SECS: u32 = 600;

/// 서버에 없는 시스템 변수(`ER_UNKNOWN_SYSTEM_VARIABLE`).
const UNKNOWN_SYSTEM_VARIABLE: i32 = 1193;

/// MySQL·MariaDB 드라이버.
pub struct MySqlDriver;

#[async_trait::async_trait]
impl Driver for MySqlDriver {
    fn id(&self) -> &'static str {
        "mysql"
    }

    fn name(&self) -> &'static str {
        "MySQL/MariaDB"
    }

    /// DB 이름은 비워 둔다. MySQL 서버는 기본 DB 없이 연결해 서버의 모든 DB를 트리에 보인다.
    fn target_form(&self) -> TargetForm {
        TargetForm::Network(NetworkDefaults {
            port: 3306,
            user: "root",
            database: "",
            logins: LoginMethod::PASSWORD_ONLY,
            host: HostForm::Address,
            client_cert: dadb_core::ClientCertSupport::Supported,
        })
    }

    fn dialect(&self) -> SqlDialect {
        SqlDialect::MySql
    }

    /// `KILL QUERY`는 그 문장만 멈추고 트랜잭션과 앞의 변경을 남긴다.
    fn cancel_keeps_transaction(&self, _sql: &str) -> bool {
        true
    }

    fn backup_tools(&self) -> Option<&dyn BackupTools> {
        Some(&MySqlTools)
    }

    async fn connect(
        &self,
        config: &ConnectionConfig,
    ) -> Result<Box<dyn Connection>, ConnectError> {
        let Target::Network(target) = &config.target else {
            return Err(ConnectError::UnsupportedTarget);
        };
        target.login.require_password()?;
        let tls = tls_config(target).await?;
        let connected = async {
            let (established, route) =
                establish_as(target, tls.as_ref(), config.purpose.application_name()).await?;
            let cancel = Arc::new(MySqlCancelHandle::new(
                target.clone(),
                tls,
                route,
                established.connection_id,
            ));
            let mut conn = MySqlConnection::new(established, cancel);
            // 인사 응답의 문자셋 번호는 `utf8mb4_general_ci`다(`mysql_common`이 정한다). MySQL 8+ 열의 기본
            // 정렬 규칙(`utf8mb4_0900_ai_ci`)과 사용자 변수·문자열 상수를 비교하면 1267로 실패하므로, 서버의
            // utf8mb4 기본 규칙으로 바꾼다(mysql CLI와 같다).
            conn.command("SET NAMES utf8mb4")
                .await
                .map_err(setup_failed)?;
            // 커밋 방식은 서버의 `autocommit`으로 건다(#63). 서버 쪽 기본값(전역값, `init_connect`)이 0일 수 있어 자동
            // 커밋도 늘 보낸다. 트리 연결은 늘 자동 커밋이다. 같은 `SET`에 넣어 연결 왕복을 늘리지 않는다.
            let commit = match config.purpose {
                dadb_core::ConnectionPurpose::Editor => config.commit,
                dadb_core::ConnectionPurpose::Catalog => dadb_core::CommitMode::Auto,
            };
            conn.command(&format!(
                "SET SESSION net_write_timeout = {NET_WRITE_TIMEOUT_SECS}, autocommit = {}",
                connection::autocommit_value(commit)
            ))
            .await
            .map_err(setup_failed)?;
            conn.commit_applied(commit);
            if config.access == AccessMode::ReadOnly {
                apply_read_only(&mut conn).await?;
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

/// 읽기 전용을 걸고, 걸렸는지 확인한다. 걸지 못했거나 확인하지 못하면 쓰기가 되는 연결을 돌려주지 않는다.
///
/// MySQL 서버에는 PostgreSQL 시작 매개변수처럼 연결과 함께 거는 길이 없어 세션 설정으로 건다. 그래서 같은 연결에서
/// `SET … READ WRITE`로 풀 수 있고, 화면이 보내기 전에 막는다(core `lifts_read_only`).
async fn apply_read_only(conn: &mut MySqlConnection) -> Result<(), ConnectError> {
    conn.command("SET SESSION TRANSACTION READ ONLY")
        .await
        .map_err(read_only_failed)?;
    let applied = match conn
        .single_value("SELECT @@SESSION.transaction_read_only")
        .await
    {
        // MariaDB 11.1 앞에는 `tx_read_only`만 있다. MySQL은 8.0.3부터 반대로 그 이름이 없다.
        Err(QueryError::Server(err)) if err.native_code == Some(UNKNOWN_SYSTEM_VARIABLE) => {
            conn.single_value("SELECT @@SESSION.tx_read_only").await
        }
        other => other,
    }
    .map_err(read_only_failed)?;
    if applied == Some(Value::Int(1)) {
        Ok(())
    } else {
        Err(ConnectError::ReadOnlyNotApplied)
    }
}

/// 읽기 전용을 걸거나 확인하지 못했다. 연결이 끊긴 것은 연결 실패로 알리고, 서버가 받지 않은 것만 읽기 전용을 걸지
/// 못한 것(연결 풀러 안내)으로 본다(#75).
fn read_only_failed(err: QueryError) -> ConnectError {
    match err {
        QueryError::ConnectionLost(_) => unreachable(err),
        _ => ConnectError::ReadOnlyNotApplied,
    }
}

/// 연결 직후 설정 문장이 실패했다.
fn setup_failed(err: QueryError) -> ConnectError {
    match err {
        QueryError::Server(err) => ConnectError::Rejected(err),
        other => unreachable(other),
    }
}
