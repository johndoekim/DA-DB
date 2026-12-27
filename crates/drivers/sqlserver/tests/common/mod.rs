//! 통합 테스트 도우미: SQL Server 컨테이너와 드라이버 호출. Docker가 필요하다.
//!
//! 서버 하나가 메모리를 1~2 GB 쓰므로 테스트 파일마다 컨테이너를 하나만 띄우고 그 안에서 차례로 본다.

use std::net::IpAddr;
use std::time::Duration;

use dadb_core::{
    AccessMode, ChunkLimit, CommitMode, Connection, ConnectionConfig, ConnectionPurpose, Driver,
    Execution, LoginMethod, NetworkTarget, Password, QueryError, ResultStream, Route, ServerError,
    Target, TlsMode, Value,
};
use dadb_driver_sqlserver::SqlServerDriver;
use testcontainers_modules::testcontainers::core::{IntoContainerPort as _, WaitFor};
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, GenericImage, ImageExt};

/// 전체 시험을 도는 버전. 아직 가장 많이 쓴다. CI는 이것만 돈다.
pub const MAIN: &str = "2022-latest";

pub const PASSWORD: &str = "dadb-Test-pw1";

pub const CHUNK: ChunkLimit = ChunkLimit {
    rows: 1_000,
    bytes: 4 * 1024 * 1024,
};

const DOCKER_HINT: &str = "Docker가 켜져 있어야 한다: Docker Desktop을 켜고 다시 실행한다";
/// 서버가 로그인을 받을 때까지 기다리는 한도.
const STARTUP: Duration = Duration::from_secs(180);

/// 띄운 서버. 버리면 컨테이너를 지운다.
pub struct Running(ContainerAsync<GenericImage>);

/// 넣을 파일: 컨테이너 안의 경로와 내용.
pub type Files = Vec<(&'static str, Vec<u8>)>;

pub async fn start(tag: &str) -> Running {
    start_with(tag, Vec::new()).await
}

pub async fn start_with(tag: &str, files: Files) -> Running {
    let mut image = GenericImage::new("mcr.microsoft.com/mssql/server", tag)
        .with_exposed_port(1433.tcp())
        .with_wait_for(WaitFor::message_on_stdout(
            "SQL Server is now ready for client connections",
        ))
        .with_env_var("ACCEPT_EULA", "Y")
        .with_env_var("MSSQL_SA_PASSWORD", PASSWORD)
        .with_env_var("MSSQL_PID", "Developer")
        .with_startup_timeout(STARTUP);
    for (path, bytes) in files {
        image = image.with_copy_to(path, bytes);
    }
    let running = Running(image.start().await.expect(DOCKER_HINT));
    // "준비됐다"고 한 뒤에도 시스템 DB를 올리는 동안에는 로그인을 거절한다.
    let config = running.config().await;
    tokio::time::timeout(STARTUP, async {
        while SqlServerDriver.connect(&config).await.is_err() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    })
    .await
    .expect("서버가 로그인을 받아야 한다");
    running
}

impl Running {
    /// `sa`로 붙는 설정. 호스트는 `localhost`, TLS는 새 연결의 처음 값과 같다. 서버가 스스로 만든 인증서로 암호화된다.
    pub async fn config(&self) -> ConnectionConfig {
        let port = self
            .0
            .get_host_port_ipv4(1433)
            .await
            .expect("1433 포트가 열려 있어야 한다");
        ConnectionConfig {
            target: Target::Network(NetworkTarget {
                host: "localhost".into(),
                port,
                user: "sa".into(),
                login: LoginMethod::Password,
                password: Password::new(PASSWORD),
                database: String::new(),
                tls: TlsMode::Prefer,
                route: Route::Direct,
                client_cert: None,
            }),
            access: AccessMode::ReadWrite,
            purpose: ConnectionPurpose::Editor,
            commit: CommitMode::Auto,
        }
    }

    /// 같은 Docker 네트워크의 다른 컨테이너가 보는 주소.
    pub async fn bridge_ip(&self) -> IpAddr {
        self.0
            .get_bridge_ip_address()
            .await
            .expect("컨테이너의 주소를 알아야 한다")
    }
}

pub async fn connect(config: &ConnectionConfig) -> Box<dyn Connection> {
    SqlServerDriver
        .connect(config)
        .await
        .expect("드라이버로 연결해야 한다")
}

/// 문장 하나가 낸 결과 전부. 결과마다 행의 목록이다.
pub async fn all_results(
    conn: &mut dyn Connection,
    sql: &str,
) -> Result<Vec<Vec<Vec<Value>>>, QueryError> {
    let Execution::Rows(mut stream) = conn.execute(sql).await? else {
        return Ok(Vec::new());
    };
    let mut results = Vec::new();
    loop {
        results.push(remaining_rows(stream.as_mut()).await?);
        if !stream.next_result().await? {
            return Ok(results);
        }
    }
}

/// 결과 하나짜리 문장의 모든 행.
pub async fn rows(conn: &mut dyn Connection, sql: &str) -> Vec<Vec<Value>> {
    let mut results = all_results(conn, sql).await.expect("실행해야 한다");
    assert_eq!(results.len(), 1, "결과가 하나여야 한다: {sql}");
    results.remove(0)
}

/// 첫 행 첫 칸.
pub async fn scalar(conn: &mut dyn Connection, sql: &str) -> Value {
    rows(conn, sql).await[0][0].clone()
}

/// 지금 결과의 남은 행.
pub async fn remaining_rows(stream: &mut dyn ResultStream) -> Result<Vec<Vec<Value>>, QueryError> {
    let mut rows = Vec::new();
    while let Some(chunk) = stream.next_chunk(CHUNK).await? {
        rows.extend((0..chunk.row_count()).map(|ix| chunk.row(ix).expect("행이 있다").to_vec()));
    }
    Ok(rows)
}

/// 열 없는 문장. 영향받은 행 수.
pub async fn command(conn: &mut dyn Connection, sql: &str) -> Option<u64> {
    match conn.execute(sql).await.expect("실행해야 한다") {
        Execution::Command { rows_affected, .. } => rows_affected,
        Execution::Rows(_) => panic!("열 없는 결과여야 한다: {sql}"),
    }
}

/// 실패해야 하는 문장의 서버 에러.
pub async fn failure(conn: &mut dyn Connection, sql: &str) -> ServerError {
    match all_results(conn, sql).await {
        Err(QueryError::Server(err)) => err,
        other => panic!("서버 에러여야 한다: {sql}: {other:?}"),
    }
}

/// 시험이 연결 설정의 네트워크 칸을 바꾼다. 시험 설정은 모두 네트워크 대상이다.
pub trait NetConfig {
    fn net(&mut self) -> &mut NetworkTarget;
}

impl NetConfig for ConnectionConfig {
    fn net(&mut self) -> &mut NetworkTarget {
        match &mut self.target {
            Target::Network(network) => network,
            Target::File(_) => panic!("시험 설정은 네트워크 대상이어야 한다"),
        }
    }
}
