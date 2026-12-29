//! 문장 실행: 결과의 모양, 오류와 난 자리, 거절하는 문장.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{Execution, PlanMode, QueryError, Value};

use common::{Db, all_rows, command, connect, run, server_error, single};

#[tokio::test]
async fn statements_answer_rows_or_counts() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();

    assert_eq!(command(conn, "CREATE TABLE t(a int)").await, None);
    assert_eq!(
        command(conn, "INSERT INTO t SELECT * FROM range(3000)").await,
        Some(3_000)
    );
    assert_eq!(
        command(conn, "UPDATE t SET a = 0 WHERE a < 10").await,
        Some(10)
    );
    assert_eq!(command(conn, "DELETE FROM t WHERE a = 0").await, Some(10));
    assert_eq!(command(conn, "SET threads = 2").await, None);
    let returned = all_rows(conn, "INSERT INTO t VALUES (1), (2) RETURNING a, a * 2").await;
    assert_eq!(
        returned,
        [
            [Value::Int(1), Value::Int(2)],
            [Value::Int(2), Value::Int(4)]
        ]
    );
    for reading in [
        "FROM t LIMIT 1",
        "DESCRIBE t",
        "SHOW TABLES",
        "PRAGMA table_info('t')",
    ] {
        assert_eq!(all_rows(conn, reading).await.len(), 1, "{reading}");
    }
}

#[tokio::test]
async fn an_empty_result_has_columns() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let sql = "SELECT 1 AS a, 'x' AS a, 2 WHERE false";
    let Execution::Rows(mut stream) = conn.execute(sql).await.unwrap() else {
        panic!("열이 있어야 한다");
    };
    let names: Vec<_> = stream
        .columns()
        .iter()
        .map(|column| &*column.name)
        .collect();
    assert_eq!(names, ["a", "a", "2"]);
    assert!(stream.next_chunk(common::CHUNK).await.unwrap().is_none());
    assert!(stream.finished());
}

#[tokio::test]
async fn errors_point_at_the_character() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    for (sql, position, part) in [
        ("SELECT '한글', nope", Some(14), "nope"),
        ("SELECT 1 FROM 없는_표", Some(15), "없는_표"),
        ("SELEC 1", Some(1), "SELEC"),
        ("SELECT 'x'::INTEGER", Some(11), "Conversion Error"),
    ] {
        let err = server_error(conn, sql).await;
        assert_eq!(err.position, position, "{sql}: {err}");
        assert!(err.message.contains(part), "{sql}: {err}");
        assert!(!err.message.contains("exception_type"), "{sql}: {err}");
    }
    // 앞의 오류가 다음 문장에 남지 않는다.
    assert_eq!(single(conn, "SELECT 1").await, Value::Int(1));
}

/// 행을 만들다가 나는 오류. 앞서 만든 행이 있어도 오류로 끝난다.
#[tokio::test]
async fn errors_after_the_first_rows_are_reported() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let sql =
        "SELECT (CASE WHEN range = 900000 THEN 'x' ELSE '1' END)::INTEGER FROM range(1000000)";
    let err = server_error(conn.as_mut(), sql).await;
    assert!(err.message.contains("Could not convert"), "{err}");
}

#[tokio::test]
async fn statements_that_cannot_run_are_refused() {
    let db = Db::new("CREATE TABLE t(a int)").await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    for (sql, count) in [
        ("SELECT * FROM t WHERE a = ?", 1),
        ("SELECT $1, $2", 2),
        ("SELECT $name", 1),
    ] {
        let result = run(conn, sql).await;
        assert!(
            matches!(result, Err(QueryError::ParametersUnsupported { count: found }) if found == count),
            "{sql}: {result:?}"
        );
    }
    server_error(conn, "DELETE FROM t\0 WHERE a = 1").await;
    // 앱은 문장을 하나씩 보낸다. 여럿이 오면 일부만 실행하지 않는다.
    assert!(
        run(conn, "INSERT INTO t VALUES (1); INSERT INTO t VALUES (2)")
            .await
            .is_err()
    );
    assert_eq!(single(conn, "SELECT count(*) FROM t").await, Value::Int(0));
}

#[tokio::test]
async fn plans_are_json() {
    let db = Db::new("CREATE TABLE t AS SELECT * FROM range(1000) r(a)").await;
    let mut conn = connect(&db.config()).await;
    for mode in [PlanMode::Estimate, PlanMode::Measure] {
        let Execution::Rows(mut stream) = conn.explain("SELECT * FROM t", mode).await.unwrap()
        else {
            panic!("열이 있어야 한다");
        };
        let columns = stream.columns().to_vec();
        let chunk = stream.next_chunk(common::CHUNK).await.unwrap().unwrap();
        let rows: Vec<Vec<Value>> = (0..chunk.row_count())
            .filter_map(|row| chunk.row(row).map(<[Value]>::to_vec))
            .collect();
        assert!(!rows.is_empty(), "{columns:?}");
    }
    let err = conn
        .explain("SELECT nope", PlanMode::Estimate)
        .await
        .expect_err("오류여야 한다");
    let QueryError::Server(err) = err else {
        panic!("{err:?}");
    };
    assert_eq!(err.position, Some(8), "앞에 붙인 글을 뺀 자리: {err}");
}
