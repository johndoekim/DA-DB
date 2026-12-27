//! 통합 테스트 도우미. 테스트마다 PostgreSQL 컨테이너를 하나 띄운다.
//!
//! 여기 함수는 `#[test]` 밖이라 `allow-unwrap-in-tests`가 적용되지 않는다. 그래서 `unwrap()` 대신
//! 실패 이유를 적은 `expect`를 쓴다.

use std::future::Future;
use std::time::{Duration, Instant};

use dadb_core::{
    AccessMode, CancelHandle, ChunkLimit, Connection, ConnectionConfig, Driver, Execution,
    LoginMethod, NetworkTarget, Password, QueryError, ResultChunk, Route, Target, TlsMode, Value,
};
use dadb_driver_postgres::PostgresDriver;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, ImageExt};

pub mod tls;

/// 테스트에서 한 번에 받는 행 수. 앱이 쓸 묶음 크기와 같다.
pub const CHUNK_ROWS: usize = 1_000;
/// 테스트의 묶음 한도. 바이트로는 자르지 않는다.
pub const CHUNK: ChunkLimit = ChunkLimit {
    rows: CHUNK_ROWS,
    bytes: usize::MAX,
};

/// 상태가 바뀌기를 기다리는 최대 시간. 판정 기준(1초)보다 넉넉히 둔다.
const WAIT_LIMIT: Duration = Duration::from_secs(5);

/// 테스트에 쓰는 PostgreSQL 이미지 태그.
pub const POSTGRES_TAG: &str = "18-alpine";

/// `postgres:18-alpine` 컨테이너를 띄우고 연결 설정을 돌려준다. 컨테이너를 drop하면 지운다.
///
/// 이 서버는 TLS를 받지 않는다. 설정의 모드는 앱의 새 연결 기본값과 같은 `Prefer`라서, 이 설정을 쓰는
/// 모든 테스트가 "TLS를 시도했다가 평문으로 붙는" 경로를 지난다.
pub async fn start_postgres() -> (ContainerAsync<Postgres>, ConnectionConfig) {
    let container = Postgres::default()
        .with_tag(POSTGRES_TAG)
        .start()
        .await
        .expect("Docker가 켜져 있어야 한다: Docker Desktop을 켜고 다시 실행한다");
    let config = config_for(&container).await;
    (container, config)
}

/// 컨테이너에 연결할 설정. 모드는 `Prefer`다.
pub async fn config_for(container: &ContainerAsync<Postgres>) -> ConnectionConfig {
    let host = container
        .get_host()
        .await
        .expect("컨테이너 호스트를 알아야 한다")
        .to_string();
    let port = container
        .get_host_port_ipv4(5432)
        .await
        .expect("5432 포트가 열려 있어야 한다");
    config_at(host, port)
}

/// 컨테이너의 기본 사용자로 `host`의 `port`에 붙는 설정.
pub fn config_at(host: String, port: u16) -> ConnectionConfig {
    ConnectionConfig {
        target: Target::Network(NetworkTarget {
            host,
            port,
            user: "postgres".into(),
            login: LoginMethod::Password,
            password: Password::new("postgres"),
            database: "postgres".into(),
            tls: TlsMode::Prefer,
            route: Route::Direct,
            client_cert: None,
        }),
        access: AccessMode::ReadWrite,
        purpose: dadb_core::ConnectionPurpose::Editor,
        commit: dadb_core::CommitMode::Auto,
    }
}

/// 드라이버로 연결한다.
pub async fn connect(config: &ConnectionConfig) -> Box<dyn Connection> {
    PostgresDriver
        .connect(config)
        .await
        .expect("컨테이너에 연결되어야 한다")
}

/// 서버 상태를 지켜보는 연결. 드라이버를 거치지 않고 `tokio-postgres`로 바로 연다.
pub async fn observer(config: &ConnectionConfig) -> tokio_postgres::Client {
    let (client, connection) = tokio_postgres::Config::new()
        .host(&config.net_ref().host)
        .port(config.net_ref().port)
        .user(&config.net_ref().user)
        .password(config.net_ref().password.expose())
        .dbname(&config.net_ref().database)
        .connect(tokio_postgres::NoTls)
        .await
        .expect("관찰용 연결이 되어야 한다");
    tokio::spawn(connection);
    client
}

/// 드라이버 연결의 백엔드 pid.
pub async fn backend_pid(conn: &mut dyn Connection) -> i64 {
    match all_rows(conn, "SELECT pg_backend_pid()").await.as_slice() {
        [row] => match row.as_slice() {
            [Value::Int(pid)] => *pid,
            other => panic!("pid가 정수가 아니다: {other:?}"),
        },
        other => panic!("pid 행이 하나가 아니다: {other:?}"),
    }
}

/// `pg_stat_activity`의 한 행.
#[derive(Debug)]
pub struct Activity {
    pub state: Option<String>,
    pub wait_event: Option<String>,
}

/// 그 pid의 `pg_stat_activity` 행. 연결이 없으면 `None`.
pub async fn backend_activity(observer: &tokio_postgres::Client, pid: i64) -> Option<Activity> {
    let pid = i32::try_from(pid).expect("pid는 int4 범위다");
    observer
        .query_opt(
            "SELECT state, wait_event FROM pg_stat_activity WHERE pid = $1",
            &[&pid],
        )
        .await
        .expect("pg_stat_activity를 읽을 수 있어야 한다")
        .map(|row| Activity {
            state: row.get(0),
            wait_event: row.get(1),
        })
}

/// `done`이 참이 될 때까지 10ms마다 확인한다. 걸린 시간을 돌려주고, `limit`을 넘으면 `None`.
pub async fn wait_until(
    observer: &tokio_postgres::Client,
    pid: i64,
    done: impl Fn(Option<&Activity>) -> bool,
    limit: Duration,
) -> Option<Duration> {
    let start = Instant::now();
    loop {
        if done(backend_activity(observer, pid).await.as_ref()) {
            return Some(start.elapsed());
        }
        if start.elapsed() > limit {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// 문장을 실행하고 모든 행을 모은다.
pub async fn all_rows(conn: &mut dyn Connection, sql: &str) -> Vec<Vec<Value>> {
    let Execution::Rows(mut stream) = conn.execute(sql).await.expect("실행되어야 한다")
    else {
        panic!("열이 있는 결과여야 한다: {sql}");
    };
    let mut rows = Vec::new();
    while let Some(chunk) = stream.next_chunk(CHUNK).await.expect("결과를 받아야 한다") {
        rows.extend(
            (0..chunk.row_count()).map(|ix| chunk.row(ix).expect("묶음 안의 행 번호다").to_vec()),
        );
    }
    rows
}

/// 열이 있는 문장을 실행하고 첫 묶음을 받는다.
///
/// PostgreSQL 서버는 출력 버퍼가 차거나 문장이 끝날 때 응답을 보내므로, 오래 걸리는 쿼리는
/// `execute`가 기다리기도 하고 `next_chunk`가 기다리기도 한다. 취소 테스트는 둘을 한 덩어리로
/// 취소한다.
pub async fn first_chunk(
    conn: &mut dyn Connection,
    sql: &str,
) -> Result<Option<ResultChunk>, QueryError> {
    match conn.execute(sql).await? {
        Execution::Rows(mut stream) => stream.next_chunk(CHUNK).await,
        Execution::Command { .. } => panic!("열이 있는 결과여야 한다: {sql}"),
    }
}

/// 열이 없는 문장을 실행하고 영향받은 행 수를 돌려준다.
pub async fn command(conn: &mut dyn Connection, sql: &str) -> Option<u64> {
    match conn.execute(sql).await.expect("실행되어야 한다") {
        Execution::Command { rows_affected, .. } => rows_affected,
        Execution::Rows(_) => panic!("열이 없는 결과여야 한다: {sql}"),
    }
}

/// `work`를 돌리는 동안 그 백엔드가 `pg_sleep`에 들어가면 취소한다.
///
/// 취소를 부른 뒤 `state`가 `active`가 아니게 될 때까지 걸린 시간을 함께 돌려준다. 결과 스트림이
/// 연결을 빌리므로 `tokio::spawn` 없이 같은 작업 안에서 돌린다.
pub async fn cancel_during<F: Future>(
    work: F,
    cancel: &dyn CancelHandle,
    observer: &tokio_postgres::Client,
    pid: i64,
) -> (F::Output, Duration) {
    let canceller = async {
        // state만 보면 prepare 중에 취소를 보낼 수 있다. prepare와 실행 사이에 백엔드가 잠깐 쉬므로
        // 그 취소는 무시된다. 실제로 잠든 것을 본 뒤 취소한다.
        wait_until(
            observer,
            pid,
            |a| a.and_then(|a| a.wait_event.as_deref()) == Some("PgSleep"),
            WAIT_LIMIT,
        )
        .await
        .expect("쿼리가 pg_sleep에 들어가야 한다");
        let start = Instant::now();
        cancel.cancel().await.expect("취소 요청을 보내야 한다");
        wait_until(
            observer,
            pid,
            |a| a.and_then(|a| a.state.as_deref()) != Some("active"),
            WAIT_LIMIT,
        )
        .await
        .expect("취소 뒤 쿼리가 멈춰야 한다");
        start.elapsed()
    };
    tokio::join!(work, canceller)
}

/// 시험이 연결 설정의 네트워크 칸을 바꾸고 읽는다. 시험 설정은 모두 네트워크 대상이다.
pub trait NetConfig {
    fn net(&mut self) -> &mut NetworkTarget;
    fn net_ref(&self) -> &NetworkTarget;
}

impl NetConfig for ConnectionConfig {
    fn net(&mut self) -> &mut NetworkTarget {
        match &mut self.target {
            Target::Network(network) => network,
            Target::File(_) => panic!("시험 설정은 네트워크 대상이어야 한다"),
        }
    }

    fn net_ref(&self) -> &NetworkTarget {
        match &self.target {
            Target::Network(network) => network,
            Target::File(_) => panic!("시험 설정은 네트워크 대상이어야 한다"),
        }
    }
}
