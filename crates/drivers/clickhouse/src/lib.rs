//! DA-DB의 `ClickHouse` 드라이버(#185).
//!
//! 서버의 HTTP 인터페이스(8123, TLS는 8443)를 직접 말한다. 네이티브 프로토콜(9000)은 서버 버전마다 바뀌고 클라우드나
//! 프록시 뒤에서 막힌 곳이 많다. 결과는 서버의 이진 형식(`RowBinaryWithNamesAndTypes`)으로 받아 값의 타입을 잃지 않는다.
//!
//! HTTP는 요청마다 끝나는 프로토콜이라 다른 드라이버와 다른 점이 있다.
//!
//! - 요청마다 로그인한다. 그래서 연결이 열려 있는 동안 로그인 정보를 든다.
//! - 편집기 연결은 서버의 세션(`session_id`)을 써서 `SET`, `USE`, 임시 테이블이 다음 문장까지 남는다.
//! - 트랜잭션이 없다. 문장마다 바로 반영된다.

mod activity;
mod ask;
mod cancel;
mod catalog;
mod client;
mod connection;
mod ddl;
mod decode;
mod definition;
mod endpoint;
mod error;
mod exchange;
mod http;
mod login;
mod outline;
mod request;
mod rows;
mod session;
mod stream;
mod types;

use std::io;
use std::time::Duration;

use dadb_core::{
    ClientCertSupport, ConnectError, Connection, ConnectionConfig, Driver, HostForm, LoginMethod,
    NetworkDefaults, SqlDialect, Target, TargetForm, tr,
};

use crate::connection::ClickHouseConnection;
use crate::error::unreachable;

/// 연결 시간 제한. 다른 드라이버와 같다.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// `ClickHouse` 드라이버.
pub struct ClickHouseDriver;

#[async_trait::async_trait]
impl Driver for ClickHouseDriver {
    fn id(&self) -> &'static str {
        "clickhouse"
    }

    fn name(&self) -> &'static str {
        "ClickHouse"
    }

    /// 데이터베이스는 비워 둔다. 그러면 서버가 사용자의 기본 데이터베이스(보통 `default`)를 쓴다.
    fn target_form(&self) -> TargetForm {
        TargetForm::Network(NetworkDefaults {
            port: 8123,
            user: "default",
            database: "",
            logins: LoginMethod::PASSWORD_ONLY,
            host: HostForm::Address,
            client_cert: ClientCertSupport::Supported,
        })
    }

    fn dialect(&self) -> SqlDialect {
        SqlDialect::ClickHouse
    }

    async fn connect(
        &self,
        config: &ConnectionConfig,
    ) -> Result<Box<dyn Connection>, ConnectError> {
        let Target::Network(target) = &config.target else {
            return Err(ConnectError::UnsupportedTarget);
        };
        target.login.require_password()?;
        let established = tokio::time::timeout(CONNECT_TIMEOUT, login::establish(target, config))
            .await
            .map_err(|_| {
                unreachable(io::Error::new(
                    io::ErrorKind::TimedOut,
                    tr!("연결 시간 초과", "The connection timed out"),
                ))
            })??;
        Ok(Box::new(ClickHouseConnection::new(established)))
    }
}
