//! 실행: 값과 열, 행 수, 에러, 문장 하나씩.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{
    ColumnInfo, ColumnKind, Execution, QueryError, SqlDialect, Value, split_statements,
};

use common::{CHUNK, Db, all_rows, command, connect, run, server_error, single};

fn text(value: &str) -> Value {
    Value::Text(value.into())
}

#[tokio::test]
async fn values_and_columns() {
    let db = Db::new(
        "CREATE TABLE t(id INTEGER PRIMARY KEY, name VARCHAR(20), r REAL, b BLOB,
                        price DECIMAL(10,2), day DATE, untyped, flag BOOLEAN);
         INSERT INTO t VALUES (1, '이름', 1.5, x'00ff', 10.5, '2026-12-03', NULL, 1);",
    );
    let mut conn = connect(&db.config()).await;
    let sql = "SELECT *, id + 1, typeof(r), NULL AS n FROM t";
    let Execution::Rows(mut stream) = conn.execute(sql).await.unwrap() else {
        panic!("열이 있는 결과여야 한다");
    };

    assert_eq!(
        **stream.columns(),
        [
            ColumnInfo::new("id", "INTEGER", ColumnKind::Int),
            ColumnInfo::new("name", "VARCHAR(20)", ColumnKind::Text),
            ColumnInfo::new("r", "REAL", ColumnKind::Float),
            ColumnInfo::new("b", "BLOB", ColumnKind::Bytes),
            ColumnInfo::new("price", "DECIMAL(10,2)", ColumnKind::Float),
            ColumnInfo::new("day", "DATE", ColumnKind::Text),
            ColumnInfo::new("untyped", "", ColumnKind::Text),
            ColumnInfo::new("flag", "BOOLEAN", ColumnKind::Int),
            ColumnInfo::new("id + 1", "integer", ColumnKind::Int),
            ColumnInfo::new("typeof(r)", "text", ColumnKind::Text),
            ColumnInfo::new("n", "", ColumnKind::Text),
        ]
    );
    let chunk = stream.next_chunk(CHUNK).await.unwrap().unwrap();
    assert_eq!(
        chunk.row(0).unwrap(),
        [
            Value::Int(1),
            text("이름"),
            Value::Float(1.5),
            Value::Bytes([0, 0xff].into()),
            Value::Float(10.5),
            text("2026-12-03"),
            Value::Null,
            Value::Int(1),
            Value::Int(2),
            text("real"),
            Value::Null,
        ]
    );
}

#[tokio::test]
async fn result_without_rows_has_columns() {
    let db = Db::new("CREATE TABLE t(id INTEGER, x)");
    let mut conn = connect(&db.config()).await;
    let Execution::Rows(mut stream) = conn.execute("SELECT * FROM t").await.unwrap() else {
        panic!("열이 있는 결과여야 한다");
    };

    assert_eq!(
        **stream.columns(),
        [
            ColumnInfo::new("id", "INTEGER", ColumnKind::Int),
            ColumnInfo::new("x", "", ColumnKind::Text),
        ]
    );
    assert_eq!(stream.next_chunk(CHUNK).await.unwrap(), None);
    assert!(stream.finished());
}

/// SQLite 엔진은 열 타입과 다른 값, UTF-8이 아닌 글자를 막지 않는다. 한 값 때문에 결과 전체가 실패하면 안 된다.
#[tokio::test]
async fn mixed_and_invalid_values_are_shown() {
    let db = Db::new(
        "CREATE TABLE t(a INTEGER);
         INSERT INTO t VALUES (1), ('글자'), (2.5), (x'01'), (CAST(x'ff41' AS TEXT)), (NULL),
                              (9223372036854775807), (-9223372036854775808);",
    );
    let mut conn = connect(&db.config()).await;

    let values: Vec<Value> = all_rows(conn.as_mut(), "SELECT a FROM t")
        .await
        .into_iter()
        .flatten()
        .collect();

    assert_eq!(
        values,
        [
            Value::Int(1),
            text("글자"),
            Value::Float(2.5),
            Value::Bytes([1].into()),
            Value::Bytes([0xff, 0x41].into()),
            Value::Null,
            Value::Int(i64::MAX),
            Value::Int(i64::MIN),
        ]
    );
}

#[tokio::test]
async fn korean_path_names_and_values() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();

    command(conn, "CREATE TABLE \"주문 내역\"(\"고객명\" TEXT)").await;
    command(conn, "INSERT INTO [주문 내역] VALUES ('홍길동 🎉'), ('뷁')").await;

    assert_eq!(
        all_rows(conn, "SELECT 고객명 FROM `주문 내역` ORDER BY rowid").await,
        [[text("홍길동 🎉")], [text("뷁")]]
    );
}

#[tokio::test]
async fn rows_affected() {
    let db = Db::new("CREATE TABLE t(a)");
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();

    for (sql, expected) in [
        ("INSERT INTO t VALUES (1), (2)", 2),
        ("CREATE TABLE u(a)", 0),
        ("ALTER TABLE t ADD COLUMN b", 0),
        ("ALTER TABLE t DROP COLUMN b", 0),
        ("BEGIN", 0),
        ("UPDATE t SET a = 9 WHERE a = 1", 1),
        ("COMMIT", 0),
        ("UPDATE t SET a = 9 WHERE a = 100", 0),
        (
            "CREATE TRIGGER g AFTER DELETE ON t BEGIN INSERT INTO u VALUES (1); INSERT INTO u VALUES (2); END",
            0,
        ),
        // 트리거가 바꾼 행은 세지 않는다.
        ("DELETE FROM t", 2),
    ] {
        assert_eq!(command(conn, sql).await, Some(expected), "{sql}");
    }
}

/// core가 문장을 잘못 나눠도 확인을 거치지 않은 둘째 문장이 실행되지 않는다.
#[tokio::test]
async fn second_statement_is_refused_and_first_not_run() {
    let db = Db::new("CREATE TABLE t(a); INSERT INTO t VALUES (1)");
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();

    let err = server_error(conn, "INSERT INTO t VALUES (2); DELETE FROM t").await;

    assert!(err.message.contains("둘 이상"), "{err}");
    assert_eq!(single(conn, "SELECT count(*) FROM t").await, Value::Int(1));
    assert_eq!(single(conn, "SELECT 3; -- 끝 주석\n").await, Value::Int(3));
}

#[tokio::test]
async fn parameters_are_unsupported() {
    let db = Db::new("CREATE TABLE t(a)");
    let mut conn = connect(&db.config()).await;
    for sql in [
        "SELECT ?",
        "SELECT :a",
        "SELECT @a",
        "INSERT INTO t VALUES ($a)",
    ] {
        assert!(
            matches!(
                run(conn.as_mut(), sql).await,
                Err(QueryError::ParametersUnsupported { count: 1 })
            ),
            "{sql}"
        );
    }
}

#[tokio::test]
async fn syntax_error_position() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;

    let err = server_error(conn.as_mut(), "SELECT '한글', FROM t").await;

    assert_eq!(
        err.to_string(),
        "near \"FROM\": syntax error (에러 1)",
        "{err}"
    );
    // 1부터 센 글자 위치(바이트가 아니다).
    assert_eq!(err.position, Some(14));
    let missing = server_error(conn.as_mut(), "SELECT * FROM nope").await;
    assert_eq!(&*missing.message, "no such table: nope");
}

#[tokio::test]
async fn constraint_error_has_extended_code() {
    let db = Db::new("CREATE TABLE t(a UNIQUE); INSERT INTO t VALUES (1)");
    let mut conn = connect(&db.config()).await;

    let err = server_error(conn.as_mut(), "INSERT INTO t VALUES (1)").await;

    assert_eq!(err.native_code, Some(2067), "{err}");
    assert!(err.message.contains("t.a"), "{err}");
}

/// `RETURNING`은 첫 행을 내기 전에 모든 변경을 마친다. 다 받지 않아도 커밋된다.
#[tokio::test]
async fn returning_dropped_early_is_committed() {
    let db = Db::new("CREATE TABLE t(a)");
    let mut conn = connect(&db.config()).await;
    let execution = conn
        .execute("INSERT INTO t VALUES (1), (2), (3) RETURNING a")
        .await
        .unwrap();
    drop(execution);

    assert_eq!(
        single(conn.as_mut(), "SELECT count(*) FROM t").await,
        Value::Int(3)
    );
    let seen: i64 = db
        .other_program()
        .query_row("SELECT count(*) FROM t", [], |row| row.get(0))
        .unwrap();
    assert_eq!(seen, 3);
}

/// core가 나눈 트리거 문장을 SQLite 엔진이 그대로 받는다.
#[tokio::test]
async fn trigger_body_runs_as_one_statement() {
    let db = Db::new("CREATE TABLE t(a); CREATE TABLE log(n)");
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let sql = "CREATE TRIGGER g AFTER INSERT ON t WHEN new.a > (SELECT 0) BEGIN
                 INSERT INTO log VALUES (CASE new.a WHEN 1 THEN '하나' ELSE '그 밖' END);
                 UPDATE t SET a = a;
               END;
               INSERT INTO t VALUES (1);
               SELECT n FROM log";
    let statements: Vec<&str> = split_statements(sql, SqlDialect::Sqlite)
        .into_iter()
        .map(|range| &sql[range])
        .collect();
    assert_eq!(statements.len(), 3);

    command(conn, statements[0]).await;
    command(conn, statements[1]).await;

    assert_eq!(single(conn, statements[2]).await, text("하나"));
}

/// SQLite 엔진은 `LIKE`·`GLOB` 패턴의 `%`·`*`마다 재귀한다. 허용하는 가장 긴 패턴에서도 스택이 넘치면 안 된다(넘치면 앱
/// 전체가 죽는다).
#[tokio::test]
async fn longest_patterns_do_not_overflow_the_stack() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    let text = "a".repeat(60_000);
    for (operator, wildcard) in [("LIKE", "%a"), ("GLOB", "*a")] {
        let pattern = wildcard.repeat(24_999);
        let sql = format!("SELECT '{text}' {operator} '{pattern}b'");
        assert_eq!(single(conn.as_mut(), &sql).await, Value::Int(0));
    }
}
