//! 연결: 파일 만들기와 열기, 거절, 다른 프로그램이 연 파일, 연결을 버린 뒤.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::io::{BufRead as _, BufReader};
use std::process::{Command, Stdio};

use dadb_core::{
    AccessMode, ConnectError, ConnectionConfig, CreateFileError, Driver, LoginMethod,
    NetworkTarget, Password, Route, SqlDialect, Target, TargetForm, TlsMode, Transport, Value,
};
use dadb_driver_duckdb::{DuckDbDriver, ENGINE_VERSION};

use common::{Db, ENDLESS, command, connect, file_config, rejection, run, single, wait_for};

/// 다른 프로그램 노릇을 하는 시험에 열 파일을 알려 주는 환경 변수.
const HOLD: &str = "DADB_DUCKDB_HOLD";
/// 끝나는 프로세스 노릇을 하는 시험에 열 파일을 알려 주는 환경 변수.
const LEAVE: &str = "DADB_DUCKDB_LEAVE";

#[test]
fn driver_describes_itself() {
    assert_eq!(DuckDbDriver.id(), "duckdb");
    assert_eq!(DuckDbDriver.name(), "DuckDB");
    assert_eq!(DuckDbDriver.target_form(), TargetForm::File);
    assert_eq!(DuckDbDriver.dialect(), SqlDialect::DuckDb);
}

#[tokio::test]
async fn opens_a_new_file_with_the_pinned_engine() {
    let db = Db::new("CREATE TABLE t(a int); INSERT INTO t VALUES (7)").await;

    let mut conn = connect(&db.config()).await;

    assert_eq!(conn.transport(), Transport::Local);
    assert_eq!(
        single(conn.as_mut(), "SELECT a FROM t").await,
        Value::Int(7)
    );
    assert_eq!(
        single(conn.as_mut(), "SELECT version()").await,
        Value::Text(ENGINE_VERSION.into())
    );
}

#[tokio::test]
async fn existing_files_are_not_overwritten() {
    let db = Db::new("CREATE TABLE t AS SELECT 1 AS a").await;
    assert!(matches!(
        DuckDbDriver.create_file(&db.path).await,
        Err(CreateFileError::Exists)
    ));
    let other = db.dir.path().join("없는 폴더").join("a.duckdb");
    assert!(matches!(
        DuckDbDriver.create_file(&other).await,
        Err(CreateFileError::Io(_))
    ));

    let mut conn = connect(&db.config()).await;
    assert_eq!(
        single(conn.as_mut(), "SELECT a FROM t").await,
        Value::Int(1)
    );
}

/// 엔진은 없는 파일을 만든다. 경로를 잘못 적었을 때 빈 DB가 생기면 안 된다. `:memory:`와 `md:`도 파일 이름일 뿐이다.
#[tokio::test]
async fn missing_file_is_rejected_and_not_created() {
    let db = Db::new("").await;
    let path = db.dir.path().join("없는 파일.duckdb");
    for access in [AccessMode::ReadWrite, AccessMode::ReadOnly] {
        let err = rejection(&file_config(&path, access)).await;
        assert!(err.message.contains("없는 파일.duckdb"), "{err}");
    }
    assert!(!path.exists());
    for name in [":memory:", "md:my_db"] {
        let result = DuckDbDriver
            .connect(&file_config(name, AccessMode::ReadWrite))
            .await;
        assert!(result.is_err(), "{name}");
    }
}

#[tokio::test]
async fn files_of_other_programs_are_rejected() {
    let db = Db::new("").await;
    let write = |name: &str, body: &[u8]| {
        let path = db.dir.path().join(name);
        std::fs::write(&path, body).unwrap();
        file_config(path, AccessMode::ReadWrite)
    };

    let text = write(
        "글.txt",
        "데이터베이스가 아닌 글이다. ".repeat(400).as_bytes(),
    );
    let err = rejection(&text).await;
    assert!(err.message.contains("not a valid DuckDB"), "{err}");

    // 엔진은 이 파일을 보면 없는 확장을 설치하라고 한다. SQLite 연결을 쓰라고 알린다.
    let mut sqlite = b"SQLite format 3\0".to_vec();
    sqlite.resize(4096, 0);
    let err = rejection(&write("다른.db", &sqlite)).await;
    assert!(err.message.contains("SQLite"), "{err}");
    assert!(!err.message.contains("INSTALL"), "{err}");

    rejection(&file_config(db.dir.path(), AccessMode::ReadWrite)).await;
}

#[tokio::test]
async fn network_target_is_unsupported() {
    let config = ConnectionConfig {
        target: Target::Network(NetworkTarget {
            host: "localhost".into(),
            port: 1,
            user: "u".into(),
            login: LoginMethod::Password,
            password: Password::new("p"),
            database: String::new(),
            tls: TlsMode::Disable,
            route: Route::Direct,
            client_cert: None,
        }),
        access: AccessMode::ReadWrite,
        purpose: dadb_core::ConnectionPurpose::Editor,
        commit: dadb_core::CommitMode::Auto,
    };
    assert!(matches!(
        DuckDbDriver.connect(&config).await,
        Err(ConnectError::UnsupportedTarget)
    ));
}

/// 앱은 트리와 에디터 탭마다 연결을 따로 연다. 엔진은 한 파일의 인스턴스를 하나만 받으므로 나눠 쓴다.
#[tokio::test]
async fn connections_to_one_file_see_each_other() {
    let db = Db::new("CREATE TABLE t(a int)").await;
    let mut first = connect(&db.config()).await;
    let mut second = connect(&db.config()).await;

    command(first.as_mut(), "INSERT INTO t VALUES (1)").await;

    assert_eq!(
        single(second.as_mut(), "SELECT count(*) FROM t").await,
        Value::Int(1)
    );
    // `USE`와 임시 테이블은 연결마다 따로다.
    run(first.as_mut(), "CREATE TEMP TABLE own(a int)")
        .await
        .unwrap();
    assert!(run(second.as_mut(), "SELECT * FROM own").await.is_err());
}

/// 읽기 전용은 파일을 열 때 정해진다. 조용히 다른 방식으로 열면 읽기 전용 연결에서 쓰게 된다.
#[tokio::test]
async fn one_file_is_not_opened_in_two_modes() {
    let db = Db::new("").await;
    for (first, second) in [
        (AccessMode::ReadWrite, AccessMode::ReadOnly),
        (AccessMode::ReadOnly, AccessMode::ReadWrite),
    ] {
        let open = connect(&file_config(&db.path, first)).await;
        let err = rejection(&file_config(&db.path, second)).await;
        assert!(!err.message.contains("configuration"), "{err}");
        drop(open);
        // 연결 스레드가 파일을 놓으면 다른 방식으로 열린다.
        let config = file_config(&db.path, second);
        let mut waited = 0;
        while DuckDbDriver.connect(&config).await.is_err() {
            waited += 1;
            assert!(waited < 100, "연결을 끊으면 열려야 한다");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
}

/// 새 파일을 만들어 연다. 부르는 시험은 파일을 열지 않아, 앞의 연결이 닫히기를 기다릴 것이 없다.
async fn open_new(path: std::ffi::OsString) -> Box<dyn dadb_core::Connection> {
    DuckDbDriver
        .create_file(path.as_ref())
        .await
        .expect("DB 파일을 만들어야 한다");
    connect(&file_config(path, AccessMode::ReadWrite)).await
}

/// 다른 프로그램 노릇: 파일을 만들어 열고 표준 입력이 닫힐 때까지 둔다. 아래 시험이 이 실행 파일을 다시 띄워 부른다.
#[tokio::test]
#[ignore = "다른 시험이 부른다"]
async fn hold_the_file() {
    let Some(path) = std::env::var_os(HOLD) else {
        return;
    };
    let _conn = open_new(path).await;
    println!("\n열었다");
    let _ = std::io::stdin().read_line(&mut String::new());
}

#[tokio::test]
async fn a_file_open_in_another_program_names_that_program() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("남의 파일.duckdb");
    let read_write = file_config(&path, AccessMode::ReadWrite);
    let exe = std::env::current_exe().unwrap();
    let mut other = Command::new(&exe)
        .args(["--ignored", "--exact", "hold_the_file", "--nocapture"])
        .env(HOLD, &path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(other.stdout.take().unwrap()).lines();
    let opened = said
        .by_ref()
        .map_while(Result::ok)
        .any(|line| line == "열었다");

    let errors = [
        rejection(&read_write).await,
        rejection(&file_config(&path, AccessMode::ReadOnly)).await,
    ];

    drop(other.stdin.take());
    let _ = other.wait();
    assert!(opened, "다른 프로그램이 파일을 열어야 한다");
    let name = exe.file_name().unwrap().to_str().unwrap();
    for err in errors {
        assert!(err.message.contains(name), "{err}");
        assert!(err.message.contains("PID"), "{err}");
    }
    connect(&read_write).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_a_connection_stops_its_statement_and_frees_the_file() {
    let db = Db::new("CREATE TABLE t(a int)").await;
    let mut conn = connect(&db.config()).await;
    let running = tokio::time::timeout(
        std::time::Duration::from_millis(300),
        run(conn.as_mut(), ENDLESS),
    )
    .await;
    assert!(running.is_err(), "아직 돌고 있어야 한다");

    drop(conn);

    let moved = db.dir.path().join("옮긴 파일.duckdb");
    wait_for(|| std::fs::rename(&db.path, &moved).is_ok()).await;
    // 옮긴 파일을 지금 만든 것처럼 연다.
    connect(&file_config(&moved, AccessMode::ReadWrite)).await;
}

/// 끝나는 프로세스 노릇: 연결 스레드가 엔진 안에 있을 때 돌아온다. 아래 시험이 이 실행 파일을 다시 띄워 부른다.
///
/// 앱처럼 본 스레드가 돌아와 끝나게 런타임을 버리지 않는다. 버리면 연결도 버려 문장이 남지 않는다.
#[test]
#[ignore = "다른 시험이 부른다"]
fn leave_while_running() {
    let Some(path) = std::env::var_os(LEAVE) else {
        return;
    };
    let runtime = Box::leak(Box::new(tokio::runtime::Runtime::new().unwrap()));
    runtime.block_on(async {
        let mut conns = vec![open_new(path.clone()).await];
        for _ in 0..7 {
            conns.push(connect(&file_config(&path, AccessMode::ReadWrite)).await);
        }
        for mut conn in conns {
            // 엔진은 문장을 준비할 때 정적 객체를 가장 많이 읽는다.
            tokio::spawn(async move { while run(conn.as_mut(), "SELECT 1").await.is_ok() {} });
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    });
}

/// 끝나는 프로세스는 엔진의 정적 객체를 부순다. 그때 문장이 돌고 있으면 부서진 것을 건드려 죽는다(#234).
#[tokio::test]
async fn a_process_ends_cleanly_while_a_statement_runs() {
    let dir = tempfile::tempdir().unwrap();
    let exe = std::env::current_exe().unwrap();
    for turn in 0..5 {
        let ended = Command::new(&exe)
            .args(["--ignored", "--exact", "leave_while_running"])
            .env(LEAVE, dir.path().join(format!("{turn}.duckdb")))
            .output()
            .unwrap();
        assert!(ended.status.success(), "{ended:?}");
    }
}

/// 붙은 프로그램이 확장을 저절로 내려받지 않는다. 사용자가 시키지 않은 곳에 연결하면 안 된다.
#[tokio::test]
async fn extensions_are_not_downloaded_by_themselves() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    assert_eq!(
        single(
            conn.as_mut(),
            "SELECT current_setting('autoinstall_known_extensions')"
        )
        .await,
        Value::Bool(false)
    );
}
