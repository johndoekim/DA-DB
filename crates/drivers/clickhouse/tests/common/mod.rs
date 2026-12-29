//! 통합 테스트 도우미: `ClickHouse` 컨테이너와 드라이버 호출. Docker가 필요하다.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use dadb_core::{
    AccessMode, ChunkLimit, CommitMode, ConnectError, Connection, ConnectionConfig,
    ConnectionPurpose, Driver as _, Execution, LoginMethod, NetworkTarget, Password, QueryError,
    ResultStream, Route, Target, TlsMode, Value,
};
use dadb_driver_clickhouse::ClickHouseDriver;
use testcontainers_modules::testcontainers::core::{ContainerPort, ExecCommand};
use testcontainers_modules::testcontainers::runners::AsyncRunner as _;
use testcontainers_modules::testcontainers::{
    ContainerAsync, ContainerRequest, GenericImage, ImageExt as _,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

pub const LATEST: &str = "26.12";
/// 지원 기간이 긴 판(LTS).
pub const PREVIOUS: &str = "25.8";

pub const USER: &str = "dadb";
pub const PASSWORD: &str = "dadb-test-pw";

pub const HTTP: u16 = 8123;
pub const HTTPS: u16 = 8443;
/// `clickhouse-client`가 쓰는 포트. 이 드라이버는 쓰지 않는다.
pub const NATIVE: u16 = 9000;

pub const CHUNK: ChunkLimit = ChunkLimit {
    rows: 1_000,
    bytes: 4 * 1024 * 1024,
};

const DOCKER_HINT: &str = "Docker가 켜져 있어야 한다: Docker Desktop을 켜고 다시 실행한다";

/// 서버가 답할 때까지 기다리는 한도.
const STARTUP: Duration = Duration::from_secs(180);

pub struct Running(ContainerAsync<GenericImage>);

impl Running {
    pub async fn port(&self, inside: u16) -> u16 {
        self.0
            .get_host_port_ipv4(inside)
            .await
            .expect("포트가 열려 있어야 한다")
    }

    /// 같은 Docker 네트워크의 다른 컨테이너가 보는 주소.
    pub async fn bridge_ip(&self) -> IpAddr {
        let address = self.0.get_bridge_ip_address().await;
        address.expect("컨테이너의 주소를 알아야 한다")
    }

    /// 시험 사용자로 평문 포트에 붙는 설정. 데이터베이스는 비운다.
    pub async fn config(&self) -> ConnectionConfig {
        config(self.port(HTTP).await)
    }

    /// 컨테이너 안에서 관리자로 SQL을 실행하고 출력을 돌려준다. 드라이버와 상관없이 서버의 상태를 볼 때 쓴다.
    pub async fn client(&self, sql: &str) -> String {
        let password = format!("--password={PASSWORD}");
        let user = format!("--user={USER}");
        let mut ran = self
            .0
            .exec(ExecCommand::new([
                "clickhouse-client",
                &user,
                &password,
                "--multiquery",
                "--query",
                sql,
            ]))
            .await
            .expect("clickhouse-client를 실행해야 한다");
        let out = ran.stdout_to_vec().await.expect("출력을 읽어야 한다");
        let err = ran.stderr_to_vec().await.expect("출력을 읽어야 한다");
        assert_eq!(String::from_utf8_lossy(&err), "", "{sql}");
        String::from_utf8_lossy(&out).trim_end().to_owned()
    }

    pub async fn stop(&self) {
        self.0.stop().await.expect("서버를 멈춰야 한다");
    }
}

pub fn config(port: u16) -> ConnectionConfig {
    ConnectionConfig {
        target: Target::Network(NetworkTarget {
            host: "localhost".into(),
            port,
            user: USER.into(),
            login: LoginMethod::Password,
            password: Password::new(PASSWORD),
            database: String::new(),
            tls: TlsMode::Disable,
            route: Route::Direct,
            client_cert: None,
        }),
        access: AccessMode::ReadWrite,
        purpose: ConnectionPurpose::Editor,
        commit: CommitMode::Auto,
    }
}

/// 사용자를 만들 수 있는 시험 사용자가 있는 서버.
pub fn image(tag: &str) -> ContainerRequest<GenericImage> {
    GenericImage::new("clickhouse/clickhouse-server", tag)
        .with_exposed_port(ContainerPort::Tcp(HTTP))
        .with_exposed_port(ContainerPort::Tcp(HTTPS))
        .with_exposed_port(ContainerPort::Tcp(NATIVE))
        .with_env_var("CLICKHOUSE_USER", USER)
        .with_env_var("CLICKHOUSE_PASSWORD", PASSWORD)
        .with_env_var("CLICKHOUSE_DEFAULT_ACCESS_MANAGEMENT", "1")
        .with_startup_timeout(STARTUP)
}

pub async fn start(tag: &str) -> Running {
    launch(image(tag)).await
}

/// 서버를 띄우고 HTTP로 답할 때까지 기다린다. 서버는 준비됐다는 글을 화면에 쓰지 않는다.
pub async fn launch(image: ContainerRequest<GenericImage>) -> Running {
    let running = Running(image.start().await.expect(DOCKER_HINT));
    let port = running.port(HTTP).await;
    let began = Instant::now();
    while !answers(port).await {
        assert!(began.elapsed() < STARTUP, "서버가 답하지 않는다");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    running
}

/// 서버가 `/ping`에 답하는지. Docker는 서버가 듣기 전에도 연결을 받으므로 답까지 본다.
async fn answers(port: u16) -> bool {
    let asked = async {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
        stream
            .write_all(b"GET /ping HTTP/1.0\r\nHost: localhost\r\n\r\n")
            .await?;
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).await?;
        Ok::<_, std::io::Error>(answer.ends_with(b"Ok.\n"))
    };
    matches!(
        tokio::time::timeout(Duration::from_secs(5), asked).await,
        Ok(Ok(true))
    )
}

pub async fn connect(config: &ConnectionConfig) -> Box<dyn Connection> {
    ClickHouseDriver
        .connect(config)
        .await
        .expect("드라이버로 연결해야 한다")
}

/// 연결이 실패해야 한다. 에러의 어디에도 비밀번호가 나오지 않는다.
pub async fn connect_err(config: &ConnectionConfig) -> ConnectError {
    let Err(err) = ClickHouseDriver.connect(config).await else {
        panic!("연결되면 안 된다");
    };
    let shown = format!("{err} {err:?}");
    let password = config.net_ref().password.expose();
    assert!(password.is_empty() || !shown.contains(password), "{shown}");
    err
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
    match conn.execute(sql).await {
        Ok(Execution::Command { rows_affected, .. }) => rows_affected,
        Ok(Execution::Rows(_)) => panic!("열 없는 결과여야 한다: {sql}"),
        Err(err) => panic!("{sql}: {err:?}"),
    }
}

/// 실패해야 하는 문장의 서버 오류 번호.
pub async fn failed(conn: &mut dyn Connection, sql: &str) -> i32 {
    match conn.execute(sql).await {
        Err(err) => native_code(&err).expect("번호가 있어야 한다"),
        Ok(done) => panic!("실패해야 한다: {sql} {done:?}"),
    }
}

/// 서버 에러의 고유 번호.
pub fn native_code(err: &QueryError) -> Option<i32> {
    match err {
        QueryError::Server(err) => err.native_code,
        other => panic!("서버 에러여야 한다: {other:?}"),
    }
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
