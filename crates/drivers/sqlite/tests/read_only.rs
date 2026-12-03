//! 읽기 전용 연결: 데이터와 스키마 쓰기를 SQLite 엔진이 거절하고 SQL로 풀 수 없다(수행계획서 3.7절).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::Value;

use common::{Db, command, connect, run, server_error, single};

/// 쓰기를 거절하는 SQLite 에러 번호(`SQLITE_READONLY`).
const READ_ONLY: i32 = 8;

#[tokio::test]
async fn writes_are_refused_and_cannot_be_lifted() {
    let db = Db::new("CREATE TABLE t(a); CREATE INDEX i ON t(a); INSERT INTO t VALUES (1)");
    let mut conn = connect(&db.read_only()).await;
    let conn = conn.as_mut();
    for lift in ["PRAGMA query_only = OFF", "PRAGMA writable_schema = ON"] {
        run(conn, lift).await.unwrap();
    }

    for sql in [
        "INSERT INTO t VALUES (2)",
        "UPDATE t SET a = 2",
        "DELETE FROM t",
        "REPLACE INTO t VALUES (2)",
        "INSERT INTO t VALUES (2) RETURNING a",
        "CREATE TABLE u(a)",
        "DROP TABLE t",
        "ALTER TABLE t ADD COLUMN b",
        "CREATE VIEW v AS SELECT 1",
        "DELETE FROM sqlite_schema",
        "PRAGMA user_version = 7",
        "PRAGMA journal_mode = WAL",
        "VACUUM",
        "REINDEX",
        "ANALYZE",
    ] {
        let err = server_error(conn, sql).await;
        assert_eq!(
            err.native_code.map(|code| code & 0xff),
            Some(READ_ONLY),
            "{sql}: {err}"
        );
    }
    assert_eq!(single(conn, "SELECT a FROM t").await, Value::Int(1));
}

#[tokio::test]
async fn attached_databases_are_read_only_too() {
    let db = Db::new("");
    let other = Db::new("CREATE TABLE t(a)");
    let mut conn = connect(&db.read_only()).await;
    let conn = conn.as_mut();
    let path = other.path.display().to_string();

    command(conn, &format!("ATTACH '{path}' AS o")).await;

    let err = server_error(conn, "INSERT INTO o.t VALUES (1)").await;
    assert_eq!(err.native_code, Some(READ_ONLY), "{err}");
    let uri = path.replace('\\', "/");
    server_error(conn, &format!("ATTACH 'file:{uri}?mode=rwc' AS u")).await;
    let missing = db.dir.path().join("new.db");
    server_error(conn, &format!("ATTACH '{}' AS n", missing.display())).await;
    assert!(!missing.exists());
}

/// 한계를 고정한다: 임시 테이블 쓰기와 새 파일을 만드는 `VACUUM INTO`는 된다. 그 뒤에도 DB는 읽기 전용이다.
#[tokio::test]
async fn temporary_tables_and_vacuum_into_are_allowed() {
    let db = Db::new("CREATE TABLE t(a)");
    let mut conn = connect(&db.read_only()).await;
    let conn = conn.as_mut();
    let copy = db.dir.path().join("copy.db");

    command(conn, "CREATE TEMP TABLE x(a)").await;
    command(conn, "INSERT INTO x VALUES (1)").await;
    command(conn, &format!("VACUUM INTO '{}'", copy.display())).await;

    assert!(copy.exists());
    let err = server_error(conn, "INSERT INTO t VALUES (1)").await;
    assert_eq!(err.native_code, Some(READ_ONLY), "{err}");
}

#[tokio::test]
async fn wal_database_opens_read_only() {
    let db = Db::new("PRAGMA journal_mode = WAL; CREATE TABLE t(a); INSERT INTO t VALUES (1)");
    let mut conn = connect(&db.read_only()).await;

    assert_eq!(
        single(conn.as_mut(), "SELECT a FROM t").await,
        Value::Int(1)
    );
    let err = server_error(conn.as_mut(), "DELETE FROM t").await;
    assert_eq!(err.native_code, Some(READ_ONLY), "{err}");
}
