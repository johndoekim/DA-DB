//! DA-DB의 PostgreSQL 드라이버. `tokio-postgres`로 연결한다.
//!
//! 연결마다 소켓을 맡는 작업을 tokio에 띄우므로 tokio 런타임 안에서 불러야 한다.

mod cancel;
mod connection;
mod decode;
mod error;
mod tls;

use std::time::Duration;

use dadb_core::{ConnectError, Connection, ConnectionConfig, Driver};

use crate::connection::PgConnection;
use crate::error::connect_error;

/// 연결 시간 제한. 주소 조회, TCP 연결, 인증까지 연결 전체에 건다.
///
/// 두지 않으면 닿지 않는 주소에서 OS 기본값(Windows에서 약 21초)까지 기다리고, 연결을 받기만 하고
/// 응답하지 않는 상대(뒤쪽이 죽은 SSH 터널, 포트 포워딩)에서는 끝없이 기다린다.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// 서버에 알리는 앱 이름. `pg_stat_activity.application_name`에서 이 앱의 연결을 알아볼 수 있다.
const APPLICATION_NAME: &str = "DA-DB";

/// PostgreSQL 드라이버.
#[derive(Debug, Default, Clone, Copy)]
pub struct PostgresDriver;

#[async_trait::async_trait]
impl Driver for PostgresDriver {
    fn id(&self) -> &'static str {
        "postgres"
    }

    async fn connect(
        &self,
        config: &ConnectionConfig,
    ) -> Result<Box<dyn Connection>, ConnectError> {
        // CA 파일을 읽지 못하면 서버에 닿기 전에 알린다.
        let tls = tls::connector(&config.tls).map_err(ConnectError::Tls)?;
        let mut pg_config = tokio_postgres::Config::new();
        pg_config
            .ssl_mode(tls::ssl_mode(&config.tls))
            .host(&config.host)
            .port(config.port)
            .user(&config.user)
            .password(config.password.expose())
            .dbname(&config.database)
            .connect_timeout(CONNECT_TIMEOUT)
            .application_name(APPLICATION_NAME);
        // tokio-postgres의 connect_timeout은 주소마다 TCP 연결에만 걸린다. 주소 조회와 인증까지
        // 묶어서 다시 제한한다.
        let (client, connection) =
            tokio::time::timeout(CONNECT_TIMEOUT, pg_config.connect(tls.clone()))
                .await
                .map_err(|elapsed| ConnectError::Unreachable(Box::new(elapsed)))?
                .map_err(connect_error)?;
        // 연결이 끊기면 클라이언트 쪽 호출이 에러를 돌려주므로 연결 작업의 결과는 버린다.
        tokio::spawn(connection);
        Ok(Box::new(PgConnection::new(client, tls)))
    }
}
