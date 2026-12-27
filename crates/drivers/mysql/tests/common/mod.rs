//! 통합 테스트 도우미: MySQL·MariaDB 컨테이너와 드라이버 호출. Docker가 필요하다.

use std::net::IpAddr;
use std::time::Duration;

use dadb_core::{
    AccessMode, ChunkLimit, Connection, ConnectionConfig, Driver, Execution, LoginMethod,
    NetworkTarget, Password, QueryError, ResultStream, Route, Target, TlsMode, Value,
};
use dadb_driver_mysql::MySqlDriver;
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::testcontainers::core::WaitFor;
use testcontainers_modules::testcontainers::core::wait::LogWaitStrategy;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, ImageExt};

pub const MYSQL_LATEST: &str = "9.7";
pub const MARIADB_LATEST: &str = "12.3";
pub const MYSQL_PREVIOUS: &str = "8.4";
pub const MARIADB_PREVIOUS: &str = "11.8";

pub const USER: &str = "dadb";
pub const PASSWORD: &str = "dadb-test-pw";
pub const DATABASE: &str = "test";

pub const CHUNK: ChunkLimit = ChunkLimit {
    rows: 1_000,
    bytes: 4 * 1024 * 1024,
};

const DOCKER_HINT: &str = "Docker가 켜져 있어야 한다: Docker Desktop을 켜고 다시 실행한다";

/// 컨테이너가 준비될 때까지 기다리는 한도. 한 테스트 파일이 컨테이너 여러 개를 함께 띄우면 MySQL 서버 시작이
/// 기본 한도(60초)를 넘을 때가 있다(#75).
const STARTUP: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Copy)]
pub enum Server {
    MySql(&'static str),
    MariaDb(&'static str),
}

impl Server {
    pub fn is_mariadb(self) -> bool {
        matches!(self, Self::MariaDb(_))
    }
}

pub enum Running {
    MySql(ContainerAsync<Mysql>),
    MariaDb(ContainerAsync<Mariadb>),
}

impl Running {
    async fn port(&self) -> u16 {
        match self {
            Self::MySql(container) => container.get_host_port_ipv4(3306).await,
            Self::MariaDb(container) => container.get_host_port_ipv4(3306).await,
        }
        .expect("3306 포트가 열려 있어야 한다")
    }

    /// 같은 Docker 네트워크의 다른 컨테이너가 보는 주소.
    pub async fn bridge_ip(&self) -> IpAddr {
        match self {
            Self::MySql(container) => container.get_bridge_ip_address().await,
            Self::MariaDb(container) => container.get_bridge_ip_address().await,
        }
        .expect("컨테이너의 주소를 알아야 한다")
    }

    /// 시험 사용자(`dadb`)로 DB `test`에 붙는 설정.
    pub async fn config(&self) -> ConnectionConfig {
        self.config_as(USER, PASSWORD).await
    }

    /// 관리자(`root`, 비밀번호 없음) 설정.
    pub async fn root_config(&self) -> ConnectionConfig {
        self.config_as("root", "").await
    }

    async fn config_as(&self, user: &str, password: &str) -> ConnectionConfig {
        ConnectionConfig {
            target: Target::Network(NetworkTarget {
                host: "localhost".into(),
                port: self.port().await,
                user: user.into(),
                login: LoginMethod::Password,
                password: Password::new(password),
                database: DATABASE.into(),
                tls: TlsMode::Disable,
                route: Route::Direct,
                client_cert: None,
            }),
            access: AccessMode::ReadWrite,
            purpose: dadb_core::ConnectionPurpose::Editor,
            commit: dadb_core::CommitMode::Auto,
        }
    }
}

pub async fn start(server: Server) -> Running {
    match server {
        // 5.7은 준비됐다는 글이 다르다. 초기화하는 서버와 진짜 서버가 한 번씩 쓴다.
        Server::MySql(tag) if tag.starts_with("5.") => Running::MySql(
            Mysql::default()
                .with_tag(tag)
                .with_env_var("MYSQL_USER", USER)
                .with_env_var("MYSQL_PASSWORD", PASSWORD)
                .with_ready_conditions(vec![WaitFor::log(
                    LogWaitStrategy::stderr("mysqld: ready for connections.").with_times(2),
                )])
                .with_startup_timeout(STARTUP)
                .start()
                .await
                .expect(DOCKER_HINT),
        ),
        Server::MySql(tag) => Running::MySql(
            Mysql::default()
                .with_tag(tag)
                .with_env_var("MYSQL_USER", USER)
                .with_env_var("MYSQL_PASSWORD", PASSWORD)
                .with_startup_timeout(STARTUP)
                .start()
                .await
                .expect(DOCKER_HINT),
        ),
        Server::MariaDb(tag) => Running::MariaDb(
            Mariadb::default()
                .with_tag(tag)
                .with_env_var("MARIADB_USER", USER)
                .with_env_var("MARIADB_PASSWORD", PASSWORD)
                .with_startup_timeout(STARTUP)
                .start()
                .await
                .expect(DOCKER_HINT),
        ),
    }
}

pub async fn connect(config: &ConnectionConfig) -> Box<dyn Connection> {
    MySqlDriver
        .connect(config)
        .await
        .expect("드라이버로 연결해야 한다")
}

/// 열 있는 결과의 모든 행.
pub async fn all_rows(conn: &mut dyn Connection, sql: &str) -> Vec<Vec<Value>> {
    let Execution::Rows(mut stream) = conn.execute(sql).await.expect("실행해야 한다") else {
        panic!("열 있는 결과여야 한다: {sql}");
    };
    remaining_rows(stream.as_mut()).await
}

/// 지금 결과의 남은 행.
pub async fn remaining_rows(stream: &mut dyn ResultStream) -> Vec<Vec<Value>> {
    let mut rows = Vec::new();
    while let Some(chunk) = stream.next_chunk(CHUNK).await.expect("행을 받아야 한다") {
        rows.extend((0..chunk.row_count()).map(|ix| chunk.row(ix).expect("행이 있다").to_vec()));
    }
    rows
}

/// 열 없는 문장. 영향받은 행 수.
pub async fn command(conn: &mut dyn Connection, sql: &str) -> Option<u64> {
    match conn.execute(sql).await.expect("실행해야 한다") {
        Execution::Command { rows_affected, .. } => rows_affected,
        Execution::Rows(_) => panic!("열 없는 결과여야 한다: {sql}"),
    }
}

/// 서버 에러의 고유 번호.
pub fn native_code(err: &QueryError) -> Option<i32> {
    match err {
        QueryError::Server(err) => err.native_code,
        other => panic!("서버 에러여야 한다: {other:?}"),
    }
}

/// `n`행(최대 10만, 값은 1~10만이고 순서는 정하지 않는다)을 내는 SELECT. `digits` 테이블(0~9)을 만든다. 재귀
/// CTE는 MySQL 서버의 깊이 한도가 1,000이라 쓰지 않는다.
pub async fn numbers_sql(conn: &mut dyn Connection, n: u32) -> String {
    command(
        conn,
        "CREATE TABLE IF NOT EXISTS digits (d INT PRIMARY KEY)",
    )
    .await;
    command(
        conn,
        "INSERT IGNORE INTO digits VALUES (0),(1),(2),(3),(4),(5),(6),(7),(8),(9)",
    )
    .await;
    format!(
        "SELECT 1 + a.d + 10 * b.d + 100 * c.d + 1000 * e.d + 10000 * f.d AS n \
         FROM digits a, digits b, digits c, digits e, digits f LIMIT {n}"
    )
}

/// 결과가 끝나지 않은 동안 기다리는 시간 한도.
pub const WAIT: Duration = Duration::from_secs(10);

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
