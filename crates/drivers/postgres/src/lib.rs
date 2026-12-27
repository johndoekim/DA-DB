//! DA-DB의 PostgreSQL 드라이버. `tokio-postgres`로 연결한다.
//!
//! 연결마다 소켓을 맡는 작업을 tokio에 띄우므로 tokio 런타임 안에서 불러야 한다.

mod activity;
mod backup;
mod cancel;
mod catalog;
mod connection;
mod copy_out;
mod ddl;
mod decode;
mod error;
mod maintenance;
mod outline;
mod read_point;
mod ready;
mod status;
mod tls;
mod unnamed;

use std::future::poll_fn;
use std::sync::Arc;
use std::time::Duration;

use dadb_core::{
    AccessMode, BackupTools, ConnectError, Connection, ConnectionConfig, Driver, HostForm,
    LoginMethod, NetworkDefaults, NetworkTarget, ProductVersion, SqlDialect, Target, TargetForm,
    Transport, is_undoable_read,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_postgres::config::SslMode;
use tokio_postgres::tls::MakeTlsConnect;
use tokio_postgres::{AsyncMessage, Client, SimpleQueryMessage};

use crate::backup::{PgTools, server_version};
use crate::cancel::CancelTarget;
use crate::connection::PgConnection;
use crate::error::{Heard, connect_failure, read_only_check_error, server_message};
use crate::ready::{Frames, ReadyLog, Watched};
use crate::tls::{Handshake, HandshakeProgress, TrackedConnect};
use crate::unnamed::Unnamed;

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
            logins: LoginMethod::PASSWORD_ONLY,
            host: HostForm::Address,
            client_cert: dadb_core::ClientCertSupport::Supported,
        })
    }

    fn dialect(&self) -> SqlDialect {
        SqlDialect::Postgres
    }

    /// 서버는 트랜잭션 안의 문장이 취소되면 트랜잭션 전체를 실패시킨다(`57014` 뒤 `E` 상태). 되돌려도 잃을 것이 없는
    /// 읽기는 연결이 저장점을 두고 되돌린다(`read_point.rs`, #122).
    fn cancel_keeps_transaction(&self, sql: &str) -> bool {
        is_undoable_read(sql)
    }

    fn backup_tools(&self) -> Option<&dyn BackupTools> {
        Some(&PgTools)
    }

    async fn connect(
        &self,
        config: &ConnectionConfig,
    ) -> Result<Box<dyn Connection>, ConnectError> {
        let Target::Network(target) = &config.target else {
            return Err(ConnectError::UnsupportedTarget);
        };
        target.login.require_password()?;
        // CA 파일이나 클라이언트 인증서를 읽지 못하면 서버에 닿기 전에 알린다.
        let (tls, offer) = tls::connector(target).await.map_err(ConnectError::Tls)?;
        let pg_config = base_config(target, config.access, config.purpose.application_name());
        let progress = Arc::new(HandshakeProgress::new());
        // 소켓 층과 TLS 층의 관찰기가 같이 쓰는 트랜잭션 상태 기록.
        let log = Arc::new(ReadyLog::new());
        let heard = Arc::new(Heard::default());
        let mut tracked = TrackedConnect::new(tls.clone(), Arc::clone(&progress), Arc::clone(&log));
        let failure = |err| {
            let offer = (!log.login_answered()).then_some(&offer);
            connect_failure(err, &target.tls, progress.get(), &target.host, offer)
        };
        // 모드가 `Disable`이 아니면 tokio-postgres가 먼저 `SSLRequest`를 보내고 한 바이트 답을 받는다.
        let ssl_request = !matches!(pg_config.get_ssl_mode(), SslMode::Disable);
        let connected = async {
            // 소켓은 길마다 드라이버가 직접 맺는다. 그래야 관찰기(`ready.rs`)로 감싸고 취소 요청을 같은 곳으로
            // 보낼 수 있다.
            let opened = async {
                #[cfg(unix)]
                if is_unix_socket(target) {
                    let path = std::path::Path::new(&target.host)
                        .join(format!(".s.PGSQL.{}", target.port));
                    let stream = tokio::net::UnixStream::connect(&path)
                        .await
                        .map_err(|err| ConnectError::Unreachable(Box::new(err)))?;
                    let connected = handshake(
                        &pg_config,
                        stream,
                        ssl_request,
                        &log,
                        &heard,
                        &mut tracked,
                        target,
                    )
                    .await
                    .map_err(failure)?;
                    return Ok((connected, CancelTarget::Unix { path }));
                }
                // 연결한 길을 안다. 취소 요청을 같은 길로 보낸다(`dadb-driver-net`의 `dial` 설명).
                let (stream, route) = dadb_driver_net::dial(target).await?;
                let connected = handshake(
                    &pg_config,
                    stream,
                    ssl_request,
                    &log,
                    &heard,
                    &mut tracked,
                    target,
                )
                .await
                .map_err(failure)?;
                let cancel_target = CancelTarget::Route {
                    route,
                    host: target.host.clone(),
                };
                Ok::<_, ConnectError>((connected, cancel_target))
            };
            let ((client, server), cancel_target) = opened.await?;
            if config.access == AccessMode::ReadOnly {
                verify_read_only(&client).await?;
            }
            Ok::<_, ConnectError>((client, server, cancel_target))
        };
        // 소켓 맺기(주소 조회, TCP·Unix 소켓·터널), 인증, 읽기 전용 확인까지 묶어서 제한한다. 소켓은 드라이버가
        // 맺으므로 tokio-postgres의 `connect_timeout`은 쓰이지 않는다.
        let (client, server, cancel_target) = tokio::time::timeout(CONNECT_TIMEOUT, connected)
            .await
            .map_err(|elapsed| ConnectError::Unreachable(Box::new(elapsed)))??;
        let transport = match progress.get() {
            Handshake::Done => Transport::Tls,
            Handshake::NotStarted | Handshake::Started => Transport::Plain,
        };
        // 트리 연결은 늘 자동 커밋이다(#63).
        let commit = match config.purpose {
            dadb_core::ConnectionPurpose::Editor => config.commit,
            dadb_core::ConnectionPurpose::Catalog => dadb_core::CommitMode::Auto,
        };
        Ok(Box::new(PgConnection::new(
            client,
            tls,
            transport,
            cancel_target,
            log,
            (commit, &target.database, server),
            heard,
        )))
    }
}

/// 연결 설정. 호스트와 포트는 넣지만 소켓은 드라이버가 맺어 `connect_raw`에 넘긴다.
fn base_config(
    target: &NetworkTarget,
    access: AccessMode,
    application_name: &str,
) -> tokio_postgres::Config {
    let mut pg_config = tokio_postgres::Config::new();
    pg_config
        .ssl_mode(tls::ssl_mode(&target.tls))
        .host(&target.host)
        .port(target.port)
        .user(&target.user)
        .password(target.password.expose())
        .dbname(&target.database)
        .application_name(application_name);
    if access == AccessMode::ReadOnly {
        pg_config.options(READ_ONLY_OPTIONS);
    }
    pg_config
}

/// 맺은 소켓을 관찰기와 준비 문장을 바꾸는 층(`unnamed.rs`)으로 감싸고 서버와 인사(TLS, 인증)한다. 연결 작업은 tokio에 띄운다. 연결이 끊기면 클라이언트
/// 쪽 호출이 에러를 돌려준다. 연결 작업이 서버 에러로 끝나면(쉬는 연결을 서버가 FATAL로 끊음) 그 메시지를, 실행 중에
/// 서버가 메시지를 보내면(`NOTICE` 등, #155) 그것을 `heard`에 남긴다. 서버가 인사하며 알린 버전을 함께 준다.
async fn handshake<S>(
    pg_config: &tokio_postgres::Config,
    stream: S,
    ssl_request: bool,
    log: &Arc<ReadyLog>,
    heard: &Arc<Heard>,
    tracked: &mut TrackedConnect,
    target: &NetworkTarget,
) -> Result<(Client, Option<ProductVersion>), tokio_postgres::Error>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let stream = Unnamed::new(stream, ssl_request, Arc::clone(log));
    let stream = Watched::new(stream, Frames::new(ssl_request), Arc::clone(log));
    // TLS 연결기를 만드는 일은 실패하지 않는다(에러 타입이 `Infallible`). 바뀌면 컴파일이 알려 준다.
    let Ok(tls_connect) =
        MakeTlsConnect::<Watched<Unnamed<S>>>::make_tls_connect(tracked, &target.host);
    let (client, mut connection) = pg_config.connect_raw(stream, tls_connect).await?;
    let server = connection
        .parameter("server_version")
        .and_then(server_version);
    let heard = Arc::clone(heard);
    // 연결을 그냥 기다리면 `tokio-postgres`가 서버 메시지를 버린다. 같은 일을 하는 `poll_message`로 받는다.
    tokio::spawn(async move {
        while let Some(message) = poll_fn(|cx| connection.poll_message(cx)).await {
            match message {
                Ok(AsyncMessage::Notice(notice)) => heard.messages().push(server_message(&notice)),
                Ok(_) => {}
                // 에러 뒤에는 다시 부르지 않는다.
                Err(err) => {
                    heard.keep_farewell(&err);
                    return;
                }
            }
        }
    });
    Ok((client, server))
}

/// 이 PC의 Unix 소켓(`/`로 시작하는 호스트)으로 가는지. 터널을 쓰는 연결은 호스트가 무엇이든 터널로만 간다.
/// Windows에서는 Unix 소켓 길이 없어, 그런 호스트도 TCP 호스트 이름으로 찾다가 닿지 못한다.
#[cfg(unix)]
fn is_unix_socket(target: &NetworkTarget) -> bool {
    matches!(target.route, dadb_core::Route::Direct) && target.host.starts_with('/')
}

/// 읽기 전용이 실제로 걸렸는지 서버에 묻는다. 연결 풀러가 시작 매개변수를 버리면 `off`가 나온다.
/// 묻지 못한 경우도 쓰기가 되는 연결일 수 있으므로 실패로 본다. 묻는 사이 연결이 끊겼으면 연결 실패다(#75).
async fn verify_read_only(client: &Client) -> Result<(), ConnectError> {
    let messages = client
        .simple_query("SHOW transaction_read_only")
        .await
        .map_err(read_only_check_error)?;
    let applied = messages
        .iter()
        .any(|message| matches!(message, SimpleQueryMessage::Row(row) if row.get(0) == Some("on")));
    if applied {
        Ok(())
    } else {
        Err(ConnectError::ReadOnlyNotApplied)
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{AccessMode, LoginMethod, NetworkTarget, Password, Route, TlsMode};
    use tokio_postgres::config::SslNegotiation;

    use super::base_config;

    /// 관찰기는 tokio-postgres가 `SSLRequest`로 TLS를 협상한다고 본다(`ready.rs`). 바로 TLS로 시작하면 서버가
    /// 보내는 첫 바이트가 달라 상태를 읽지 못한다.
    #[test]
    fn config_uses_postgres_ssl_negotiation() {
        for tls in [TlsMode::Disable, TlsMode::Prefer, TlsMode::Require] {
            let target = NetworkTarget {
                host: "localhost".into(),
                port: 5432,
                user: "postgres".into(),
                login: LoginMethod::Password,
                password: Password::new("pw"),
                database: "postgres".into(),
                tls: tls.clone(),
                route: Route::Direct,
                client_cert: None,
            };
            let config = base_config(&target, AccessMode::ReadWrite, "DA-DB");
            assert_eq!(
                config.get_ssl_negotiation(),
                SslNegotiation::Postgres,
                "{tls:?}"
            );
        }
    }
}
