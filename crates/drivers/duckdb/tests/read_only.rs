//! 읽기 전용 연결: 엔진이 파일을 읽기 전용으로 열어 쓰기를 거절하고 SQL로 풀 수 없다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::Value;

use common::{Db, connect, run, server_error, single};

#[tokio::test]
async fn writes_are_refused_and_cannot_be_lifted() {
    let db = Db::new("CREATE TABLE t(a int); INSERT INTO t VALUES (1)").await;
    let mut conn = connect(&db.read_only()).await;
    let conn = conn.as_mut();
    server_error(conn, "SET access_mode = 'read_write'").await;

    for sql in [
        "INSERT INTO t VALUES (2)",
        "UPDATE t SET a = 2",
        "DELETE FROM t",
        "TRUNCATE t",
        "INSERT INTO t VALUES (2) RETURNING a",
        "CREATE TABLE u(a int)",
        "DROP TABLE t",
        "ALTER TABLE t ADD COLUMN b int",
        "CREATE VIEW v AS SELECT 1",
        "CREATE SEQUENCE s",
    ] {
        let err = server_error(conn, sql).await;
        assert!(err.message.contains("read-only"), "{sql}: {err}");
    }
    assert_eq!(single(conn, "SELECT a FROM t").await, Value::Int(1));
}

/// 한계를 고정한다: 임시 테이블과 붙인 파일에는 쓸 수 있다. 연 파일은 그대로 읽기 전용이다. 붙이는 문장은 앱이 실행 전에 막는다
/// (core `is_read_only`).
#[tokio::test]
async fn temporary_tables_are_allowed() {
    let db = Db::new("CREATE TABLE t(a int)").await;
    let mut conn = connect(&db.read_only()).await;
    let conn = conn.as_mut();

    run(conn, "CREATE TEMP TABLE x(a int)").await.unwrap();
    run(conn, "INSERT INTO x VALUES (1)").await.unwrap();

    let err = server_error(conn, "INSERT INTO t VALUES (1)").await;
    assert!(err.message.contains("read-only"), "{err}");
}
