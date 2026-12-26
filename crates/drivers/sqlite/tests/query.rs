//! 실행: 값과 열, 행 수, 에러, 문장 하나씩.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

#[path = "../../../core/tests/common/format_samples.rs"]
mod format_samples;

#[allow(dead_code, reason = "드라이버마다 쓰는 도우미가 다르다")]
#[path = "../../../core/tests/common/server_filter.rs"]
mod server_filter;

use dadb_core::{
    ColumnInfo, ColumnKind, ColumnOrigin, Connection, Execution, FixedOffset, OriginName,
    QueryError, ServerView, SortDirection, SqlDialect, Value, insert_prefix, server_view_sql,
    split_statements, write_sql_literal,
};

use common::{CHUNK, Db, all_rows, command, connect, run, server_error, single};

fn text(value: &str) -> Value {
    Value::Text(value.into())
}

/// `main.t`의 같은 이름 열에서 온 결과 열.
fn from_t(name: &str, db_type: &str, kind: ColumnKind) -> ColumnInfo {
    ColumnInfo::new(name, db_type, kind).with_origin(Some(ColumnOrigin::Named(OriginName::new(
        "main", "t", name,
    ))))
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
            from_t("id", "INTEGER", ColumnKind::Int),
            from_t("name", "VARCHAR(20)", ColumnKind::Text),
            from_t("r", "REAL", ColumnKind::Float),
            from_t("b", "BLOB", ColumnKind::Bytes),
            from_t("price", "DECIMAL(10,2)", ColumnKind::Float),
            from_t("day", "DATE", ColumnKind::Text),
            from_t("untyped", "", ColumnKind::Text),
            from_t("flag", "BOOLEAN", ColumnKind::Int),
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
            from_t("id", "INTEGER", ColumnKind::Int),
            from_t("x", "", ColumnKind::Text),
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
        "near \"FROM\": syntax error (오류 1)",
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

/// SQLite 엔진은 NUL에서 읽기를 멈춘다. 뒤의 글(`WHERE`)이 조용히 버려지면 확인을 거치지 않고 모든 행을 지운다.
#[tokio::test]
async fn nul_in_sql_is_refused() {
    let db = Db::new("CREATE TABLE t(id); INSERT INTO t VALUES (1), (2)");
    let mut conn = connect(&db.config()).await;

    let err = server_error(conn.as_mut(), "DELETE FROM t\0 WHERE id = 1").await;

    assert!(err.message.contains("NUL"), "{err}");
    assert_eq!(
        single(conn.as_mut(), "SELECT count(*) FROM t").await,
        Value::Int(2)
    );
}

/// 옛 프로그램이 CP949로 쓴 이름이 든 DB. 연결이 끊기지 않고 이름은 읽을 수 있는 만큼 보인다.
#[tokio::test]
async fn names_that_are_not_utf8_are_shown() {
    let db = Db::new(CP949_NAMES);
    let mut conn = connect(&db.config()).await;
    command(conn.as_mut(), "BEGIN").await;
    command(conn.as_mut(), "INSERT INTO other VALUES (1)").await;
    let Execution::Rows(mut stream) = conn.execute("SELECT * FROM legacy").await.unwrap() else {
        panic!("열이 있는 결과여야 한다");
    };

    let shown: Vec<(&str, &str)> = stream
        .columns()
        .iter()
        .map(|column| (&*column.name, &*column.db_type))
        .collect();
    assert_eq!(
        shown,
        [("\u{fffd}\u{fffd}", "\u{fffd}\u{fffd}"), ("b", "TEXT")]
    );
    // 깨진 이름의 열은 출처를 버린다(#70). 그 이름으로 SQL을 만들면 다른 열을 가리킬 수 있다.
    let origins: Vec<_> = stream
        .columns()
        .iter()
        .map(|column| column.origin.clone())
        .collect();
    assert_eq!(
        origins,
        [
            None,
            Some(ColumnOrigin::Named(OriginName::new("main", "legacy", "b")))
        ]
    );
    let chunk = stream.next_chunk(CHUNK).await.unwrap().unwrap();
    assert_eq!(chunk.row(0).unwrap(), [Value::Int(1), text("값")]);
    drop(stream);
    // 열려 있던 트랜잭션도 그대로다.
    command(conn.as_mut(), "COMMIT").await;
    assert_eq!(
        single(conn.as_mut(), "SELECT count(*) FROM other").await,
        Value::Int(1)
    );
}

/// 스키마 하나에 그런 이름이 있어도 트리의 나머지가 보인다.
#[tokio::test]
async fn catalog_shows_names_that_are_not_utf8() {
    let db = Db::new(CP949_NAMES);
    let mut conn = connect(&db.config()).await;

    let relations: Vec<String> = conn
        .relations("main")
        .await
        .unwrap()
        .into_iter()
        .map(|relation| relation.name.into())
        .collect();
    let columns: Vec<String> = conn
        .columns("main", "legacy")
        .await
        .unwrap()
        .into_iter()
        .map(|column| column.name.into())
        .collect();

    assert_eq!(relations, ["legacy", "other", "\u{fffd}\u{fffd}"]);
    assert_eq!(columns, ["\u{fffd}\u{fffd}", "b"]);
}

/// `legacy`의 첫 열 이름과 선언 타입, `other2`의 이름을 CP949 "가"(`B0 A1`)로 바꾼다.
const CP949_NAMES: &str = "CREATE TABLE legacy(a x, b TEXT); INSERT INTO legacy VALUES (1, '값');
     CREATE TABLE other(a); CREATE TABLE other2(a);
     PRAGMA writable_schema = ON;
     UPDATE sqlite_schema SET sql = CAST(
         CAST('CREATE TABLE legacy(' AS BLOB) || x'b0a1' || ' ' || x'b0a1' || ', b TEXT)' AS TEXT)
       WHERE name = 'legacy';
     UPDATE sqlite_schema SET sql = CAST('CREATE TABLE ' || x'b0a1' || '(a)' AS TEXT),
         name = CAST(x'b0a1' AS TEXT), tbl_name = CAST(x'b0a1' AS TEXT)
       WHERE name = 'other2';";

/// 열 이름은 연결의 문장 목록에서 찾은 문장에서 읽는다. 엔진이 안에서 따로 준비하는 문장이 있어도 맞는 것을 찾아야 한다.
#[tokio::test]
async fn columns_are_found_for_every_kind_of_statement() {
    let db = Db::new(
        "CREATE VIRTUAL TABLE docs USING fts5(title, body); INSERT INTO docs VALUES ('제목', '본문');
         CREATE TABLE t(a); CREATE VIEW v AS SELECT a AS va FROM t; INSERT INTO t VALUES (1);",
    );
    let mut conn = connect(&db.config()).await;
    for (sql, expected) in [
        (
            "SELECT * FROM docs WHERE docs MATCH '본문'",
            &["title", "body"][..],
        ),
        (
            "SELECT title, rank FROM docs('본문') ORDER BY rank",
            &["title", "rank"],
        ),
        (
            "  -- 앞 주석\n/* 또 */ SELECT a FROM t ; -- 뒤 주석",
            &["a"],
        ),
        ("\u{feff}SELECT a FROM t", &["a"]),
        ("SELECT * FROM v", &["va"]),
        ("SELECT name FROM pragma_table_info('t')", &["name"]),
        (
            "PRAGMA table_info(t)",
            &["cid", "name", "type", "notnull", "dflt_value", "pk"],
        ),
        (
            "EXPLAIN QUERY PLAN SELECT * FROM docs, t",
            &["id", "parent", "notused", "detail"],
        ),
        (
            "INSERT INTO docs VALUES ('둘', '둘') RETURNING title",
            &["title"],
        ),
        ("VALUES (1, 2)", &["column1", "column2"]),
    ] {
        let Execution::Rows(stream) = conn.execute(sql).await.unwrap() else {
            panic!("열이 있는 결과여야 한다: {sql}");
        };
        let names: Vec<&str> = stream
            .columns()
            .iter()
            .map(|column| &*column.name)
            .collect();
        assert_eq!(names, expected, "{sql}");
    }
}

/// `base`의 결과 열로 서버 정렬 글(#82)을 만들어 실행한 행.
async fn server_sorted(
    conn: &mut dyn Connection,
    base: &str,
    col: usize,
    direction: SortDirection,
) -> Vec<Vec<Value>> {
    let rows = server_filter::read(conn, base).await;
    let columns = rows.columns();
    let view = ServerView {
        sort: Some((col, direction)),
        ..ServerView::default()
    };
    let server = server_view_sql(base, SqlDialect::Sqlite, columns, &view, &FixedOffset::UTC)
        .unwrap_or_else(|gap| panic!("감쌀 수 있어야 한다: {gap:?} {base}"));
    all_rows(conn, &server.sql).await
}

/// 서버 정렬이 감싸는 문장 종류(`SELECT`, `VALUES`, `WITH`)를 서버(파일 DB)가 받아 정렬한다(#82).
#[tokio::test]
async fn server_sort_sql_runs_on_sqlite() {
    let db = Db::new(
        "CREATE TABLE t(id INTEGER, name TEXT);
         INSERT INTO t VALUES (1, 'b'), (3, 'a'), (2, NULL);",
    );
    let mut conn = connect(&db.config()).await;

    // 가운데 줄 주석이 감싼 `)`를 삼키지 않는다. NULL 순서는 DB 기본값이다(SQLite 오름차순은 맨 앞).
    let rows = server_sorted(
        &mut *conn,
        "SELECT id, name -- 가운데 주석\nFROM t",
        1,
        SortDirection::Ascending,
    )
    .await;
    assert_eq!(rows[0], [Value::Int(2), Value::Null]);
    assert_eq!(rows[1], [Value::Int(3), text("a")]);

    let rows = server_sorted(
        &mut *conn,
        "VALUES (1, 'b'), (3, 'a'), (2, 'c')",
        0,
        SortDirection::Descending,
    )
    .await;
    assert_eq!(rows[0], [Value::Int(3), text("a")]);

    let rows = server_sorted(
        &mut *conn,
        "WITH x AS (SELECT id FROM t) SELECT id FROM x",
        0,
        SortDirection::Descending,
    )
    .await;
    assert_eq!(rows[0], [Value::Int(3)]);
}

/// 정리한 SQL(#162)은 처음 글과 같은 결과를 낸다.
#[tokio::test]
async fn formatted_sql_gives_the_same_rows() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    for sql in format_samples::SETUP {
        command(conn, sql).await;
    }
    let extra = [
        "select [id],\"name\",`amount`,x'0a',1.5e-3,'a'||-1||id from fmt_t where name glob'a*'and id is not 2 order by id limit 5 offset 0",
        "select id,name->>'$',iif(id>0,'p','n') from (select id,'{\"a\":1}'as name from fmt_t) order by id",
    ];
    for (before, after) in format_samples::pairs(SqlDialect::Sqlite, &extra) {
        assert_eq!(
            all_rows(conn, &after).await,
            all_rows(conn, &before).await,
            "{after}"
        );
    }
}

/// 서버에 건 필터(#159)가 앱 안의 필터와 같은 행을 고른다. 열마다 받은 값의 보이는 글자로 모든 조건을 만들어 본다.
#[tokio::test]
async fn server_filter_matches_app_filter() {
    let db = Db::new(
        r#"CREATE TABLE f(id INTEGER, "이름" TEXT, "a+b" TEXT, r REAL, n NUMERIC, day DATE,
                          raw BLOB);
           INSERT INTO f VALUES
             (1, 'apple', 'ab', 0.1, 1.5, '2026-12-25', x'00ff'),
             (2, 'it''s 50%_ \ "x"', 'b', 2.5, 2.25, '2026-12-26', x'0aff'),
             (3, '김철수', 'c', -1e20, -3.75, '2027-01-01', x''),
             (4, NULL, NULL, NULL, NULL, NULL, NULL);"#,
    );
    let mut conn = connect(&db.config()).await;

    let (differing, refused) = server_filter::differences(
        &mut *conn,
        SqlDialect::Sqlite,
        "SELECT *, id * 2, id + 1 AS \"더한 값\" FROM f",
        &FixedOffset::UTC,
    )
    .await;

    // SQLite는 실수를 `-1.0e+20`으로 써서 화면의 글자(`-1e+20`)로는 찾지 못한다. 결과 안내가 DB 규칙이라고 알린다.
    assert_eq!(
        server_filter::conditions(&differing),
        ["r Contains -1e+20", "r NotContains -1e+20"],
        "{differing:?}"
    );
    assert_eq!(refused, Vec::<String>::new());
}

/// `select`의 결과를 SQL INSERT 내보내기(#83)와 같은 글로 바꾼다: 행마다 `INSERT INTO table (열…) VALUES (…)`.
async fn insert_statements(conn: &mut dyn Connection, select: &str, table: &str) -> Vec<String> {
    let Execution::Rows(mut stream) = conn.execute(select).await.expect("실행되어야 한다")
    else {
        panic!("열이 있는 결과여야 한다: {select}");
    };
    let prefix = insert_prefix(
        table,
        stream.columns().iter().map(|column| &*column.name),
        SqlDialect::Sqlite,
    );
    let mut statements = Vec::new();
    while let Some(chunk) = stream.next_chunk(CHUNK).await.expect("받아야 한다") {
        for row in (0..chunk.row_count()).filter_map(|row| chunk.row(row)) {
            let mut sql = prefix.clone();
            for (index, value) in row.iter().enumerate() {
                if index > 0 {
                    sql.push_str(", ");
                }
                write_sql_literal(&mut sql, value, SqlDialect::Sqlite, &FixedOffset::UTC);
            }
            sql.push(')');
            statements.push(sql);
        }
    }
    statements
}

/// SQL INSERT로 내보낸 글을 다시 실행하면 같은 값이 들어간다(#83). 무한대는 `9e999`로 쓴다.
#[tokio::test]
async fn insert_export_round_trips() {
    let table = "(id INTEGER PRIMARY KEY, t TEXT, b BLOB, r REAL, n DECIMAL(10,2), \"select\" TEXT, untyped)";
    let db = Db::new(&format!(
        "CREATE TABLE src{table};
         CREATE TABLE dst{table};
         INSERT INTO src VALUES
           (1, 'it''s \\ back\nslash 한글', x'00ff', 1.5, 10.25, 'x', 7),
           (2, '', x'', 9e999, -0.5, NULL, 'text'),
           (3, NULL, NULL, -9e999, NULL, NULL, x'01'),
           (4, 'a' || char(0) || 'b', NULL, 2.0, NULL, NULL, 2.0);"
    ));
    let mut conn = connect(&db.config()).await;

    let statements = insert_statements(&mut *conn, "SELECT * FROM src", "dst").await;
    // 4행: 글자 안의 NUL과, 타입 없는 열의 소수점 없는 실수(정수가 되면 안 된다)(#83 최종 검토).
    assert_eq!(statements.len(), 4);
    for sql in &statements {
        assert_eq!(command(&mut *conn, sql).await, Some(1), "{sql}");
    }

    assert_eq!(
        all_rows(&mut *conn, "SELECT * FROM dst ORDER BY id").await,
        all_rows(&mut *conn, "SELECT * FROM src ORDER BY id").await,
    );
}
