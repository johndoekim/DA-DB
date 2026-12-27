//! 연결: 파일 열기와 거절, 연결 설정, 연결을 버린 뒤.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::Duration;

use dadb_core::{
    AccessMode, ConnectError, ConnectionConfig, Driver, LoginMethod, NetworkTarget, Password,
    Route, SqlDialect, Target, TargetForm, TlsMode, Transport, Value,
};
use dadb_driver_sqlite::SqliteDriver;

use common::{
    Db, ENDLESS, command, connect, file_config, rejection, run, server_error, single, wait_for,
};

#[test]
fn driver_describes_itself() {
    assert_eq!(SqliteDriver.id(), "sqlite");
    assert_eq!(SqliteDriver.name(), "SQLite");
    assert_eq!(SqliteDriver.target_form(), TargetForm::File);
    assert_eq!(SqliteDriver.dialect(), SqlDialect::Sqlite);
}

#[tokio::test]
async fn opens_existing_file() {
    let db = Db::new("CREATE TABLE t(a); INSERT INTO t VALUES (7)");

    let mut conn = connect(&db.config()).await;

    assert_eq!(conn.transport(), Transport::Local);
    assert_eq!(
        single(conn.as_mut(), "SELECT a FROM t").await,
        Value::Int(7)
    );
}

#[tokio::test]
async fn missing_file_is_rejected_and_not_created() {
    let db = Db::new("");
    let path = db.dir.path().join("없는 파일.db");
    for access in [AccessMode::ReadWrite, AccessMode::ReadOnly] {
        let err = rejection(&file_config(&path, access)).await;

        assert_eq!(err.native_code, Some(14), "{err}");
        assert!(err.to_string().contains("없는 파일.db"), "{err}");
        assert!(!err.to_string().contains("SQLSTATE"), "{err}");
    }
    assert!(!path.exists());
}

#[tokio::test]
async fn directory_is_rejected() {
    let db = Db::new("");

    let err = rejection(&file_config(db.dir.path(), AccessMode::ReadWrite)).await;

    assert!(err.message.contains("unable to open"), "{err}");
}

#[tokio::test]
async fn non_database_file_is_rejected() {
    let db = Db::new("");
    let path = db.dir.path().join("글.txt");
    std::fs::write(&path, "데이터베이스가 아닌 글이다. ".repeat(100)).unwrap();

    let err = rejection(&file_config(&path, AccessMode::ReadWrite)).await;

    assert_eq!(err.native_code, Some(26), "{err}");
}

#[tokio::test]
async fn empty_file_is_an_empty_database() {
    let db = Db::new("");
    let path = db.dir.path().join("빈 파일.db");
    std::fs::write(&path, "").unwrap();

    let mut conn = connect(&file_config(&path, AccessMode::ReadWrite)).await;

    assert_eq!(
        single(conn.as_mut(), "SELECT count(*) FROM sqlite_schema").await,
        Value::Int(0)
    );
}

/// SQLite 엔진이 특별하게 읽는 이름도 파일 이름일 뿐이다. 메모리 DB로 열면 에디터와 트리가 다른 DB를 본다.
#[tokio::test]
async fn special_names_are_plain_files() {
    for name in [":memory:", "file::memory:", "file:x?mode=memory"] {
        let err = rejection(&file_config(name, AccessMode::ReadWrite)).await;
        assert!(err.message.contains("unable to open"), "{name}: {err}");
    }
    assert!(
        SqliteDriver
            .connect(&file_config("", AccessMode::ReadWrite))
            .await
            .is_err()
    );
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
        SqliteDriver.connect(&config).await,
        Err(ConnectError::UnsupportedTarget)
    ));
}

#[tokio::test]
async fn foreign_keys_are_on() {
    let db = Db::new(
        "CREATE TABLE p(id INTEGER PRIMARY KEY); INSERT INTO p VALUES (1);
         CREATE TABLE c(p REFERENCES p(id)); INSERT INTO c VALUES (1);",
    );
    let mut conn = connect(&db.config()).await;

    let err = server_error(conn.as_mut(), "DELETE FROM p").await;

    assert!(err.message.contains("FOREIGN KEY"), "{err}");
}

#[tokio::test]
async fn extension_loading_is_off() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;

    let err = server_error(conn.as_mut(), "SELECT load_extension('x')").await;

    assert_eq!(&*err.message, "not authorized");
}

#[tokio::test]
async fn two_connections_see_each_other() {
    let db = Db::new("CREATE TABLE t(a)");
    let mut editor = connect(&db.config()).await;
    let mut tree = connect(&db.config()).await;

    command(editor.as_mut(), "INSERT INTO t VALUES (1)").await;

    assert_eq!(
        single(tree.as_mut(), "SELECT count(*) FROM t").await,
        Value::Int(1)
    );
}

/// 연결을 버리면 커밋하지 않은 변경을 되돌리고 파일을 닫는다. Windows에서는 열린 파일을 지울 수 없다.
#[tokio::test]
async fn dropping_connection_closes_file() {
    let db = Db::new("CREATE TABLE t(a)");
    let mut conn = connect(&db.config()).await;
    run(conn.as_mut(), "BEGIN").await.unwrap();
    run(conn.as_mut(), "INSERT INTO t VALUES (1)")
        .await
        .unwrap();

    drop(conn);

    wait_for(|| {
        db.other_program()
            .query_row("SELECT count(*) FROM t", [], |row| row.get::<_, i64>(0))
            .is_ok_and(|count| count == 0)
            && db
                .other_program()
                .execute_batch("INSERT INTO t VALUES (2)")
                .is_ok()
    })
    .await;
    wait_for(|| std::fs::remove_file(&db.path).is_ok()).await;
}

#[tokio::test]
async fn dropping_connection_stops_running_statement() {
    let db = Db::new("CREATE TABLE t(a)");
    let mut conn = connect(&db.config()).await;
    // 쓰기가 시작된 뒤 기다리던 쪽이 사라진다.
    let endless = format!("INSERT INTO t {ENDLESS}");
    let abandoned = tokio::time::timeout(Duration::from_millis(200), conn.execute(&endless)).await;
    assert!(abandoned.is_err(), "아직 실행 중이어야 한다");
    drop(abandoned);

    drop(conn);

    wait_for(|| std::fs::remove_file(&db.path).is_ok()).await;
}
