//! DA-DB의 PostgreSQL 드라이버. `tokio-postgres`로 연결한다.
//!
//! 연결마다 소켓을 맡는 작업을 tokio에 띄우므로 tokio 런타임 안에서 불러야 한다.

mod cancel;
mod catalog;
mod connection;
mod decode;
mod error;
mod ready;
mod tls;

use std::time::Duration;

use std::sync::Arc;

use dadb_core::{
    AccessMode, ConnectError, Connection, ConnectionConfig, Driver, NetworkDefaults, NetworkTarget,
    Route, SqlDialect, Target, TargetForm, Transport,
};
use dadb_driver_net::NetStream;
use tokio_postgres::config::SslMode;
use tokio_postgres::tls::MakeTlsConnect;
use tokio_postgres::{Client, SimpleQueryMessage};

use crate::cancel::CancelTarget;
use crate::connection::PgConnection;
use crate::error::connect_failure;
use crate::ready::{Frames, ReadyLog, Watched};
use crate::tls::{Handshake, HandshakeProgress, TrackedConnect};

/// 연결 시간 제한. 주소 조회, TCP 연결, 인증까지 연결 전체에 건다.
///
/// 두지 않으면 닿지 않는 주소에서 OS 기본값(Windows에서 약 21초)까지 기다리고, 연결을 받기만 하고
/// 응답하지 않는 상대(뒤쪽이 죽은 SSH 터널, 포트 포워딩)에서는 끝없이 기다린다.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// 읽기 전용 연결의 시작 매개변수. 세션의 모든 트랜잭션이 읽기 전용으로 시작한다.
///
/// 연결한 뒤 `SET`으로 걸지 않는다. `SET`으로 건 값은 `RESET ALL`·`DISCARD ALL`로 풀리고, 시작 매개변수로
/// 건 값은 그 뒤에도 남는다.
const READ_ONLY_OPTIONS: &str = "-c default_transaction_read_only=on";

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

    fn name(&self) -> &'static str {
        "PostgreSQL"
    }

    fn target_form(&self) -> TargetForm {
        TargetForm::Network(NetworkDefaults {
            port: 5432,
            user: "postgres",
            database: "postgres",
        })
    }

    fn dialect(&self) -> SqlDialect {
        SqlDialect::Postgres
    }

    async fn connect(
        &self,
        config: &ConnectionConfig,
    ) -> Result<Box<dyn Connection>, ConnectError> {
        let Target::Network(target) = &config.target else {
            return Err(ConnectError::UnsupportedTarget);
        };
        // CA 파일을 읽지 못하면 서버에 닿기 전에 알린다.
        let tls = tls::connector(&target.tls).map_err(ConnectError::Tls)?;
        let mut pg_config = tokio_postgres::Config::new();
        pg_config
            .ssl_mode(tls::ssl_mode(&target.tls))
            .host(&target.host)
            .port(target.port)
            .user(&target.user)
            .password(target.password.expose())
            .dbname(&target.database)
            .connect_timeout(CONNECT_TIMEOUT)
            .application_name(APPLICATION_NAME);
        if config.access == AccessMode::ReadOnly {
            pg_config.options(READ_ONLY_OPTIONS);
        }
        let progress = Arc::new(HandshakeProgress::new());
        // 소켓 층과 TLS 층의 관찰기가 같이 쓰는 트랜잭션 상태 기록.
        let log = Arc::new(ReadyLog::new());
        let mut tracked = TrackedConnect::new(tls.clone(), Arc::clone(&progress), Arc::clone(&log));
        let failure = |err| connect_failure(err, &target.tls, progress.get(), &target.host);
        let connected = async {
            // 연결이 끊기면 클라이언트 쪽 호출이 에러를 돌려주므로 연결 작업의 결과는 버린다.
            let (client, cancel_target) = if is_unix_socket(target) {
                // Unix 소켓은 tokio-postgres가 맺고, 취소도 tokio-postgres가 기억한 곳으로 보낸다. 소켓을 감쌀 수
                // 없어 트랜잭션 상태를 보지 못한다. 에러 뒤에 기다리지 않게 한다.
                log.go_blind();
                let (client, connection) = pg_config.connect(tracked).await.map_err(failure)?;
                tokio::spawn(connection);
                (client, CancelTarget::Driver)
            } else {
                // 직접 맺어 연결한 길을 안다. 취소 요청을 같은 길로 보낸다(`dadb-driver-net`의 `dial` 설명).
                let (stream, route) = dadb_driver_net::dial(target).await?;
                // 모드가 `Disable`이 아니면 tokio-postgres가 먼저 `SSLRequest`를 보내고 한 바이트 답을 받는다.
                let ssl_request = !matches!(tls::ssl_mode(&target.tls), SslMode::Disable);
                let stream = Watched::new(stream, Frames::new(ssl_request), Arc::clone(&log));
                // TLS 연결기를 만드는 일은 실패하지 않는다(에러 타입이 `Infallible`). 바뀌면 컴파일이 알려 준다.
                let Ok(tls_connect) = MakeTlsConnect::<Watched<NetStream>>::make_tls_connect(
                    &mut tracked,
                    &target.host,
                );
                let (client, connection) = pg_config
                    .connect_raw(stream, tls_connect)
                    .await
                    .map_err(failure)?;
                tokio::spawn(connection);
                let cancel_target = CancelTarget::Route {
                    route,
                    host: target.host.clone(),
                };
                (client, cancel_target)
            };
            if config.access == AccessMode::ReadOnly {
                verify_read_only(&client).await?;
            }
            Ok::<_, ConnectError>((client, cancel_target))
        };
        // tokio-postgres의 connect_timeout은 주소마다 TCP 연결에만 걸린다. 주소 조회, 인증, 읽기 전용
        // 확인까지 묶어서 다시 제한한다.
        let (client, cancel_target) = tokio::time::timeout(CONNECT_TIMEOUT, connected)
            .await
            .map_err(|elapsed| ConnectError::Unreachable(Box::new(elapsed)))??;
        let transport = match progress.get() {
            Handshake::Done => Transport::Tls,
            Handshake::NotStarted | Handshake::Started => Transport::Plain,
        };
        Ok(Box::new(PgConnection::new(
            client,
            tls,
            transport,
            cancel_target,
            log,
        )))
    }
}

/// 이 PC의 Unix 소켓(`/`로 시작하는 호스트)으로 가는지. 터널을 쓰는 연결은 호스트가 무엇이든 터널로만 간다.
fn is_unix_socket(target: &NetworkTarget) -> bool {
    matches!(target.route, Route::Direct) && target.host.starts_with('/')
}

/// 읽기 전용이 실제로 걸렸는지 서버에 묻는다. 연결 풀러가 시작 매개변수를 버리면 `off`가 나온다.
/// 묻지 못한 경우도 쓰기가 되는 연결일 수 있으므로 실패로 본다.
async fn verify_read_only(client: &Client) -> Result<(), ConnectError> {
    let messages = client
        .simple_query("SHOW transaction_read_only")
        .await
        .map_err(|_| ConnectError::ReadOnlyNotApplied)?;
    let applied = messages
        .iter()
        .any(|message| matches!(message, SimpleQueryMessage::Row(row) if row.get(0) == Some("on")));
    if applied {
        Ok(())
    } else {
        Err(ConnectError::ReadOnlyNotApplied)
    }
}
