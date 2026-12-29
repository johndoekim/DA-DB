//! 통합 테스트 도우미: 임시 폴더의 DuckDB 파일과 드라이버 호출. Docker가 필요 없다.
//!
//! 엔진 라이브러리가 있어야 한다. `pwsh scripts/fetch_duckdb.ps1`로 받는다.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use dadb_core::{
    AccessMode, ChunkLimit, ConnectError, Connection, ConnectionConfig, Driver, Execution,
    FileTarget, QueryError, ServerError, SqlDialect, Target, Value, split_statements,
};
use dadb_driver_duckdb::DuckDbDriver;
use tempfile::TempDir;

/// 앱이 쓰는 묶음 한도.
pub const CHUNK: ChunkLimit = ChunkLimit {
    rows: 1_000,
    bytes: 4 * 1024 * 1024,
};

/// 오래 걸리고 첫 행이 끝에 나오는 조회. 취소 시험에 쓴다.
pub const ENDLESS: &str =
    "SELECT count(*) FROM range(1000000) a, range(1000000) b WHERE (a.range * b.range) % 7 = 3";

/// 임시 폴더 안의 DB 파일 하나. 버리면 지운다.
pub struct Db {
    pub dir: TempDir,
    pub path: PathBuf,
}

impl Db {
    /// DB 파일을 만들고 `setup`을 실행한다. 경로에 한글과 공백이 있다.
    pub async fn new(setup: &str) -> Self {
        let dir = tempfile::tempdir().expect("임시 폴더를 만들어야 한다");
        let path = dir.path().join("시험 자료.duckdb");
        DuckDbDriver
            .create_file(&path)
            .await
            .unwrap_or_else(|err| panic!("DB 파일을 만들어야 한다: {err:?}"));
        let db = Self { dir, path };
        let mut conn = connect(&db.config()).await;
        run_all(conn.as_mut(), setup).await;
        db
    }

    pub fn config(&self) -> ConnectionConfig {
        file_config(&self.path, AccessMode::ReadWrite)
    }

    pub fn read_only(&self) -> ConnectionConfig {
        file_config(&self.path, AccessMode::ReadOnly)
    }
}

pub fn file_config(path: impl Into<PathBuf>, access: AccessMode) -> ConnectionConfig {
    ConnectionConfig {
        target: Target::File(FileTarget { path: path.into() }),
        access,
        purpose: dadb_core::ConnectionPurpose::Editor,
        commit: dadb_core::CommitMode::Auto,
    }
}

pub async fn connect(config: &ConnectionConfig) -> Box<dyn Connection> {
    DuckDbDriver
        .connect(config)
        .await
        .unwrap_or_else(|err| panic!("연결되어야 한다: {err:?}"))
}

/// 연결이 거절된 오류.
pub async fn rejection(config: &ConnectionConfig) -> ServerError {
    match DuckDbDriver.connect(config).await {
        Err(ConnectError::Rejected(err)) => err,
        Err(other) => panic!("거절이어야 한다: {other:?}"),
        Ok(_) => panic!("연결되면 안 된다"),
    }
}

/// 문장을 끝까지 실행한다.
pub async fn run(conn: &mut dyn Connection, sql: &str) -> Result<(), QueryError> {
    if let Execution::Rows(mut stream) = conn.execute(sql).await? {
        while stream.next_chunk(CHUNK).await?.is_some() {}
    }
    Ok(())
}

/// `db`를 `name`으로 붙인다. `db`를 준비한 연결은 뒤의 스레드가 닫아서, 엔진이 파일을 놓을 때까지 다시 해 본다.
pub async fn attach(conn: &mut dyn Connection, db: &Db, name: &str) {
    let sql = format!("ATTACH '{}' AS {name}", db.path.display());
    let started = Instant::now();
    while let Err(err) = run(conn, &sql).await {
        let still_open = err.to_string().contains("already attached by database");
        assert!(
            still_open && started.elapsed() < Duration::from_secs(10),
            "붙어야 한다: {err}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// 여러 문장을 차례로 실행한다.
pub async fn run_all(conn: &mut dyn Connection, script: &str) {
    for range in split_statements(script, SqlDialect::DuckDb) {
        let sql = &script[range];
        run(conn, sql)
            .await
            .unwrap_or_else(|err| panic!("실행되어야 한다: {err}: {sql}"));
    }
}

pub async fn all_rows(conn: &mut dyn Connection, sql: &str) -> Vec<Vec<Value>> {
    let Execution::Rows(mut stream) = conn
        .execute(sql)
        .await
        .unwrap_or_else(|err| panic!("실행되어야 한다: {err}: {sql}"))
    else {
        panic!("열이 있는 결과여야 한다: {sql}");
    };
    let mut rows = Vec::new();
    while let Some(chunk) = stream
        .next_chunk(CHUNK)
        .await
        .unwrap_or_else(|err| panic!("받아야 한다: {err}: {sql}"))
    {
        rows.extend((0..chunk.row_count()).filter_map(|row| chunk.row(row).map(<[Value]>::to_vec)));
    }
    rows
}

/// 첫 행 첫 칸.
pub async fn single(conn: &mut dyn Connection, sql: &str) -> Value {
    all_rows(conn, sql)
        .await
        .into_iter()
        .next()
        .and_then(|row| row.into_iter().next())
        .expect("값이 있어야 한다")
}

/// 열 없는 문장의 행 수.
pub async fn command(conn: &mut dyn Connection, sql: &str) -> Option<u64> {
    match conn.execute(sql).await {
        Ok(Execution::Command { rows_affected, .. }) => rows_affected,
        Ok(Execution::Rows(_)) => panic!("열이 없는 문장이어야 한다: {sql}"),
        Err(err) => panic!("실행되어야 한다: {err}: {sql}"),
    }
}

/// 엔진의 오류.
pub async fn server_error(conn: &mut dyn Connection, sql: &str) -> ServerError {
    match run(conn, sql).await {
        Err(QueryError::Server(err)) => err,
        other => panic!("엔진의 오류여야 한다: {other:?}: {sql}"),
    }
}

/// `done`이 참이 될 때까지 5초까지 기다린다.
pub async fn wait_for(mut done: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "5초 안에 되어야 한다"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
