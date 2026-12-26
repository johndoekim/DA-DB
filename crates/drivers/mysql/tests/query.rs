//! 실행과 결과: 열 있는 결과, 열 없는 문장, 에러, 결과 버리기, 프로시저 결과, 세션 설정, 끊김.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

#[path = "../../../core/tests/common/format_samples.rs"]
mod format_samples;

#[allow(dead_code, reason = "드라이버마다 쓰는 도우미가 다르다")]
#[path = "../../../core/tests/common/server_filter.rs"]
mod server_filter;

use std::task::Poll;
use std::time::Duration;

use dadb_core::{
    ChunkLimit, ColumnKind, Connection, Execution, FixedOffset, QueryError, ServerView,
    SortDirection, SqlDialect, Transport, Value, insert_prefix, server_view_sql, write_sql_literal,
};

use common::{
    CHUNK, MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, Server, WAIT, all_rows,
    command, connect, native_code, numbers_sql, remaining_rows, start,
};

async fn checks(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.config().await).await;
    let conn = conn.as_mut();

    assert_eq!(conn.transport(), Transport::Plain);
    select_returns_rows(conn).await;
    command_returns_affected_rows(conn).await;
    syntax_error_has_native_code(conn).await;
    unfinished_result_is_drained_before_next_query(conn).await;
    call_returns_every_result_set(conn).await;
    dropped_results_leave_connection_usable(conn).await;
    call_reports_error_after_first_result(conn).await;
    dropped_chunk_read_keeps_connection_usable(conn).await;
    user_variable_compares_with_column(conn).await;
    session_settings_are_applied(conn).await;
    server_sort_sql_runs(conn, server).await;
    server_filter_matches_app_filter(conn).await;
    formatted_sql_gives_the_same_rows(conn).await;
    insert_export_round_trips(conn).await;
    // MariaDB는 performance_schema가 기본으로 꺼져 있어 MySQL에서만 본다.
    if !server.is_mariadb() {
        program_name_follows_purpose(conn, &running).await;
    }

    // 다른 연결이 이 세션을 끝내면 다음 실행은 연결 끊김이다.
    let id = match all_rows(conn, "SELECT CONNECTION_ID()").await.as_slice() {
        [row] => match row.as_slice() {
            [Value::Int(id)] => *id,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    let mut admin = connect(&running.root_config().await).await;
    command(admin.as_mut(), &format!("KILL {id}")).await;
    let err = conn
        .execute("SELECT 1")
        .await
        .map(|_| ())
        .expect_err("실패해야 한다");
    assert!(matches!(err, QueryError::ConnectionLost(_)), "{err:?}");
}

/// 에디터 연결과 트리 연결은 연결 속성 `program_name`을 다르게 알린다.
async fn program_name_follows_purpose(conn: &mut dyn Connection, running: &common::Running) {
    async fn connection_id(conn: &mut dyn Connection) -> i64 {
        match all_rows(conn, "SELECT CONNECTION_ID()").await.as_slice() {
            [row] => match row.as_slice() {
                [Value::Int(id)] => *id,
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    }
    let catalog_config = dadb_core::ConnectionConfig {
        purpose: dadb_core::ConnectionPurpose::Catalog,
        ..running.config().await
    };
    let mut catalog = connect(&catalog_config).await;
    let ids = [
        connection_id(conn).await,
        connection_id(catalog.as_mut()).await,
    ];
    // 일반 사용자는 performance_schema를 읽지 못해 root로 본다.
    let mut admin = connect(&running.root_config().await).await;
    let names: Vec<Vec<Value>> = {
        let mut names = Vec::new();
        for id in ids {
            let sql = format!(
                "SELECT ATTR_VALUE FROM performance_schema.session_connect_attrs \
                 WHERE PROCESSLIST_ID = {id} AND ATTR_NAME = 'program_name'"
            );
            names.extend(all_rows(admin.as_mut(), &sql).await);
        }
        names
    };
    assert_eq!(
        names,
        vec![
            vec![Value::Text("DA-DB".into())],
            vec![Value::Text("DA-DB tree".into())]
        ]
    );
}

async fn select_returns_rows(conn: &mut dyn Connection) {
    let Execution::Rows(mut stream) = conn
        .execute("SELECT 1 AS a, 'x' AS b")
        .await
        .expect("성공해야 한다")
    else {
        panic!("열 있는 결과여야 한다");
    };
    let names: Vec<_> = stream.columns().iter().map(|c| &*c.name).collect();
    assert_eq!(names, ["a", "b"]);
    let kinds: Vec<_> = stream.columns().iter().map(|c| c.kind).collect();
    assert_eq!(kinds, [ColumnKind::Int, ColumnKind::Text]);
    let chunk = stream
        .next_chunk(CHUNK)
        .await
        .expect("묶음을 받아야 한다")
        .expect("묶음이 있어야 한다");
    assert_eq!(
        chunk.row(0).expect("값이 있어야 한다"),
        [Value::Int(1), Value::Text("x".into())]
    );
    assert!(stream.finished());
    assert!(
        stream
            .next_chunk(CHUNK)
            .await
            .expect("성공해야 한다")
            .is_none()
    );
}

async fn command_returns_affected_rows(conn: &mut dyn Connection) {
    assert_eq!(
        command(conn, "CREATE TABLE q (id INT PRIMARY KEY, v VARCHAR(10))").await,
        Some(0)
    );
    assert_eq!(
        command(conn, "INSERT INTO q VALUES (1, 'a'), (2, 'b'), (3, 'c')").await,
        Some(3)
    );
    assert_eq!(
        command(conn, "UPDATE q SET v = 'z' WHERE id >= 2").await,
        Some(2)
    );
}

async fn syntax_error_has_native_code(conn: &mut dyn Connection) {
    let err = conn
        .execute("SELEC 1")
        .await
        .map(|_| ())
        .expect_err("실패해야 한다");
    assert_eq!(native_code(&err), Some(1064));
    let QueryError::Server(server) = &err else {
        unreachable!()
    };
    assert_eq!(&*server.sqlstate, "42000");
    // 연결은 그대로 쓴다.
    assert_eq!(all_rows(conn, "SELECT 2").await, [[Value::Int(2)]]);
}

async fn unfinished_result_is_drained_before_next_query(conn: &mut dyn Connection) {
    let sql = numbers_sql(conn, 50_000).await;
    {
        let Execution::Rows(mut stream) = conn.execute(&sql).await.expect("성공해야 한다")
        else {
            panic!("열 있는 결과여야 한다");
        };
        let limit = dadb_core::ChunkLimit {
            rows: 10,
            bytes: usize::MAX,
        };
        let chunk = stream
            .next_chunk(limit)
            .await
            .expect("묶음을 받아야 한다")
            .expect("묶음이 있어야 한다");
        assert_eq!(chunk.row_count(), 10);
        assert!(!stream.finished());
    }
    assert_eq!(all_rows(conn, "SELECT 3").await, [[Value::Int(3)]]);
}

/// 프로시저가 첫 결과 뒤에 실패하면(중복 키) 그 에러를 알린다. mysql CLI도 1062를 보인다. 알리지 않으면
/// 앞의 쓰기가 커밋된 채 실패를 모른다.
async fn call_reports_error_after_first_result(conn: &mut dyn Connection) {
    command(conn, "CREATE TABLE dup (id INT PRIMARY KEY)").await;
    command(conn, "INSERT INTO dup VALUES (1)").await;
    command(
        conn,
        "CREATE PROCEDURE dup_after() BEGIN SELECT 1 AS a; INSERT INTO dup VALUES (1); END",
    )
    .await;
    let Execution::Rows(mut stream) = conn
        .execute("CALL dup_after()")
        .await
        .expect("첫 결과는 열 있는 결과다")
    else {
        panic!("열 있는 결과여야 한다");
    };
    assert_eq!(remaining_rows(stream.as_mut()).await, [[Value::Int(1)]]);
    let err = stream
        .next_result()
        .await
        .expect_err("뒤 문장의 에러를 알려야 한다");
    assert_eq!(native_code(&err), Some(1062), "{err:?}");
    assert!(!stream.next_result().await.expect("에러 뒤에는 결과가 없다"));
    drop(stream);
    assert_eq!(all_rows(conn, "SELECT 7").await, [[Value::Int(7)]]);
}

/// 세션은 다른 명령을 기다리며 묶음 읽기를 버린다. 행 하나가 수 MB라 한 패킷을 여러 번에 나눠 읽는 중에
/// 버려도, 다음 문장은 남은 행을 버리고 제대로 실행된다(멈추거나 엉뚱한 답을 읽지 않는다).
async fn dropped_chunk_read_keeps_connection_usable(conn: &mut dyn Connection) {
    let sql = concat!(
        "SELECT REPEAT('x', 8000000) AS a UNION ALL SELECT REPEAT('y', 8000000) ",
        "UNION ALL SELECT REPEAT('z', 8000000)",
    );
    let one = ChunkLimit {
        rows: 1,
        bytes: usize::MAX,
    };
    let mut dropped = false;
    {
        let Execution::Rows(mut stream) = conn.execute(sql).await.expect("성공해야 한다")
        else {
            panic!("열 있는 결과여야 한다");
        };
        // 서버가 보내기 시작할 시간을 준다. 그 뒤 읽기가 처음으로 데이터를 기다릴 때 버린다. 행이 소켓 버퍼보다 커서
        // 그때는 패킷 중간이다. 제한 시간으로 버리면 빠른 연결에서는 버리기 전에 행을 다 받는다(#45).
        tokio::time::sleep(Duration::from_millis(300)).await;
        while !dropped {
            let mut read = std::pin::pin!(stream.next_chunk(one));
            match std::future::poll_fn(|cx| Poll::Ready(read.as_mut().poll(cx))).await {
                Poll::Pending => dropped = true,
                Poll::Ready(Ok(Some(_))) => {}
                Poll::Ready(Ok(None)) => break,
                Poll::Ready(Err(err)) => panic!("{err:?}"),
            }
        }
    }
    assert!(dropped, "읽는 중에 버려야 시험이 된다");
    let rows = tokio::time::timeout(WAIT, all_rows(conn, "SELECT 42"))
        .await
        .expect("다음 문장이 멈추지 않아야 한다");
    assert_eq!(rows, [[Value::Int(42)]]);
}

/// 사용자 변수는 연결의 정렬 규칙을 따른다. MySQL 8+ 열의 기본 규칙(`utf8mb4_0900_ai_ci`)과 비교해도
/// mysql CLI처럼 되어야 한다("Illegal mix of collations" 1267이 아니다).
async fn user_variable_compares_with_column(conn: &mut dyn Connection) {
    command(conn, "CREATE TABLE coll (c VARCHAR(10))").await;
    command(conn, "INSERT INTO coll VALUES ('a')").await;
    command(conn, "SET @v = 'a'").await;
    assert_eq!(
        all_rows(conn, "SELECT COUNT(*) FROM coll WHERE c = @v").await,
        [[Value::Int(1)]]
    );
}

/// 프로시저의 결과 집합을 모두 차례로 받는다(#76). 사이의 열 없는 문장은 건너뛰고, 행이 없는 결과도 결과다.
async fn call_returns_every_result_set(conn: &mut dyn Connection) {
    command(
        conn,
        concat!(
            "CREATE PROCEDURE two() BEGIN SELECT 1 AS a; DO 1; SELECT 2 AS b, 3 AS c; ",
            "SELECT 4 AS d FROM DUAL WHERE FALSE; END"
        ),
    )
    .await;
    let Execution::Rows(mut stream) = conn.execute("CALL two()").await.expect("성공해야 한다")
    else {
        panic!("열 있는 결과여야 한다");
    };
    let names: Vec<_> = stream.columns().iter().map(|c| &*c.name).collect();
    assert_eq!(names, ["a"]);
    let chunk = stream
        .next_chunk(CHUNK)
        .await
        .expect("묶음을 받아야 한다")
        .expect("묶음이 있어야 한다");
    assert_eq!(chunk.row(0).expect("값이 있어야 한다"), [Value::Int(1)]);
    assert!(stream.finished());

    assert!(stream.next_result().await.expect("둘째 결과가 있다"));
    let names: Vec<_> = stream.columns().iter().map(|c| &*c.name).collect();
    assert_eq!(names, ["b", "c"]);
    assert_eq!(
        remaining_rows(stream.as_mut()).await,
        [[Value::Int(2), Value::Int(3)]]
    );
    assert!(stream.next_result().await.expect("셋째 결과가 있다"));
    assert_eq!(&*stream.columns()[0].name, "d");
    assert_eq!(
        remaining_rows(stream.as_mut()).await,
        Vec::<Vec<Value>>::new()
    );
    assert!(!stream.next_result().await.expect("결과가 더 없다"));
    assert!(!stream.next_result().await.expect("다시 물어도 없다"));
    drop(stream);
    assert_eq!(all_rows(conn, "SELECT 4").await, [[Value::Int(4)]]);
    // 열 있는 결과를 내지 않는 프로시저는 열 없는 결과다.
    command(conn, "CREATE PROCEDURE none_() BEGIN DO 1; END").await;
    assert!(matches!(
        conn.execute("CALL none_()").await.expect("성공해야 한다"),
        Execution::Command { .. }
    ));
}

/// 첫 결과를 받다 말거나 다음 결과를 기다리다 버려도 다음 문장은 제대로 실행된다.
async fn dropped_results_leave_connection_usable(conn: &mut dyn Connection) {
    command(
        conn,
        concat!(
            "CREATE PROCEDURE slow_second() BEGIN SELECT 1 AS a UNION ALL SELECT 2; ",
            "SELECT SLEEP(1) AS b; SELECT 3 AS c; END"
        ),
    )
    .await;
    let one = ChunkLimit {
        rows: 1,
        bytes: usize::MAX,
    };
    {
        let Execution::Rows(mut stream) = conn
            .execute("CALL slow_second()")
            .await
            .expect("성공해야 한다")
        else {
            panic!("열 있는 결과여야 한다");
        };
        stream.next_chunk(one).await.expect("묶음을 받아야 한다");
    }
    assert_eq!(all_rows(conn, "SELECT 5").await, [[Value::Int(5)]]);

    {
        let Execution::Rows(mut stream) = conn
            .execute("CALL slow_second()")
            .await
            .expect("성공해야 한다")
        else {
            panic!("열 있는 결과여야 한다");
        };
        remaining_rows(stream.as_mut()).await;
        // 기다리다 버리고 다시 부르면 이어진다.
        let waited = tokio::time::timeout(Duration::from_millis(100), stream.next_result()).await;
        assert!(waited.is_err(), "둘째 문장은 1초 걸린다");
        assert!(stream.next_result().await.expect("둘째 결과가 있다"));
        assert_eq!(&*stream.columns()[0].name, "b");
    }
    assert_eq!(all_rows(conn, "SELECT 6").await, [[Value::Int(6)]]);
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
    let server = server_view_sql(base, SqlDialect::MySql, columns, &view, &FixedOffset::UTC)
        .unwrap_or_else(|gap| panic!("감쌀 수 있어야 한다: {gap:?} {base}"));
    all_rows(conn, &server.sql).await
}

/// 서버 정렬이 감싸는 문장 종류를 서버가 받아 정렬한다(#82). `TABLE`과 `VALUES ROW`는 `MySQL`만, 행 값 목록
/// `VALUES (…)`는 `MariaDB`만 쓴다.
async fn server_sort_sql_runs(conn: &mut dyn Connection, server: Server) {
    command(conn, "CREATE TABLE sort_t (id INT, name VARCHAR(10))").await;
    command(
        conn,
        "INSERT INTO sort_t VALUES (1, 'b'), (3, 'a'), (2, NULL)",
    )
    .await;
    let text = |value: &str| Value::Text(value.into());

    // 가운데 줄 주석이 감싼 `)`를 삼키지 않는다.
    let rows = server_sorted(
        conn,
        "SELECT id, name -- 가운데 주석\nFROM sort_t",
        0,
        SortDirection::Descending,
    )
    .await;
    assert_eq!(rows[0], [Value::Int(3), text("a")]);
    // NULL 순서는 DB 기본값이다(MySQL 오름차순은 맨 앞).
    let rows = server_sorted(conn, "SELECT * FROM sort_t", 1, SortDirection::Ascending).await;
    assert_eq!(rows[0], [Value::Int(2), Value::Null]);
    let rows = server_sorted(
        conn,
        "WITH x AS (SELECT id FROM sort_t) SELECT id FROM x",
        0,
        SortDirection::Ascending,
    )
    .await;
    assert_eq!(rows[0], [Value::Int(1)]);

    let values = if server.is_mariadb() {
        "VALUES (1, 'b'), (3, 'a'), (2, 'c')"
    } else {
        let rows = server_sorted(conn, "TABLE sort_t", 0, SortDirection::Descending).await;
        assert_eq!(rows[0], [Value::Int(3), text("a")]);
        "VALUES ROW(1, 'b'), ROW(3, 'a'), ROW(2, 'c')"
    };
    let rows = server_sorted(conn, values, 1, SortDirection::Ascending).await;
    assert_eq!(rows[0], [Value::Int(3), text("a")]);
    command(conn, "DROP TABLE sort_t").await;
}

/// 정리한 SQL(#162)은 처음 글과 같은 결과를 낸다.
async fn formatted_sql_gives_the_same_rows(conn: &mut dyn Connection) {
    for sql in format_samples::SETUP {
        command(conn, sql).await;
    }
    let extra = [
        "select COUNT(*),`name`,\"a  from\" 'b',@n:=1,1<=>null,-1- -1 /*!50001 ,2 */ from fmt_t where @m is null group by name order by name # end",
        "select left(name,1),ifnull(amount,0)div 1,5%3,1|2 from fmt_t where not id<=>2 order by id limit 2,2",
        "select sql_no_cache id from fmt_t use index() where name regexp'^a' order by id lock in share mode",
    ];
    for (before, after) in format_samples::pairs(SqlDialect::MySql, &extra) {
        assert_eq!(
            all_rows(conn, &after).await,
            all_rows(conn, &before).await,
            "{after}"
        );
    }
}

/// 서버에 건 필터(#159)가 앱 안의 필터와 같은 행을 고른다. 열마다 받은 값의 보이는 글자로 모든 조건을 만들어 본다.
async fn server_filter_matches_app_filter(conn: &mut dyn Connection) {
    command(
        conn,
        "CREATE TABLE f (id INT, `이름` VARCHAR(40), `order` CHAR(4), r FLOAT, d DOUBLE,
            n DECIMAL(10, 2), big BIGINT UNSIGNED, flag BOOLEAN, day DATE, at DATETIME(3),
            ts TIMESTAMP NULL, tm TIME, raw VARBINARY(4), j JSON, y YEAR, kind ENUM('a', 'b'))",
    )
    .await;
    command(
        conn,
        r#"INSERT INTO f VALUES
          (1, 'apple', 'ab', 0.1, 0.1, 1.50, 18446744073709551615, TRUE, '2026-12-25',
           '2026-12-25 23:59:59', '2026-12-25 23:59:59', '09:00:00', X'00ff', '{"a": 1}', 2026,
           'a'),
          (2, 'it''s 50%_ \\ "x"', 'b', 2.5, 1e20, 2, 5, FALSE, '2026-12-26',
           '2026-12-26 00:00:00', '2026-12-26 00:00:00', '10:30:00', X'0aff', '{"b": 2}', 2027,
           'b'),
          (3, '김철수', 'c', 16777216, -2.5, -3.25, 0, NULL, '2027-01-01',
           '2027-01-01 12:34:56.789', '2027-01-01 12:34:56', '23:59:59', '', '[]', NULL, NULL),
          (4, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
           NULL, NULL)"#,
    )
    .await;

    let (differing, refused) = server_filter::differences(
        conn,
        SqlDialect::MySql,
        "SELECT * FROM f",
        &FixedOffset::UTC,
    )
    .await;

    // 서버는 실수를 `1e20`으로 써서 화면의 글자(`1e+20`)로는 찾지 못한다. 결과 안내가 DB 규칙이라고 알린다.
    assert_eq!(
        server_filter::conditions(&differing),
        ["d Contains 1e+20", "d NotContains 1e+20"],
        "{differing:?}"
    );
    assert_eq!(refused, Vec::<String>::new());
    command(conn, "DROP TABLE f").await;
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
        SqlDialect::MySql,
    );
    let zone = FixedOffset::from_seconds(9 * 3600);
    let mut statements = Vec::new();
    while let Some(chunk) = stream.next_chunk(CHUNK).await.expect("받아야 한다") {
        for row in (0..chunk.row_count()).filter_map(|row| chunk.row(row)) {
            let mut sql = prefix.clone();
            for (index, value) in row.iter().enumerate() {
                if index > 0 {
                    sql.push_str(", ");
                }
                write_sql_literal(&mut sql, value, SqlDialect::MySql, &zone);
            }
            sql.push(')');
            statements.push(sql);
        }
    }
    statements
}

/// SQL INSERT로 내보낸 글을 다시 실행하면 같은 값이 들어간다(#83). 글자의 `\`와 NUL은 백슬래시 이스케이프로 쓴다.
async fn insert_export_round_trips(conn: &mut dyn Connection) {
    let table = "(id INT PRIMARY KEY, t TEXT, b BLOB, f DOUBLE, fl FLOAT, n DECIMAL(30,10),
        flag BOOL, d DATE, dt DATETIME(6), ts TIMESTAMP(6) NULL, tm TIME(6), y YEAR, j JSON,
        e ENUM('a','b'), s SET('x','y'), bits BIT(8), `select` VARCHAR(10),
        big BIGINT UNSIGNED, vb VARBINARY(10))";
    command(conn, &format!("CREATE TABLE export_src {table}")).await;
    command(conn, &format!("CREATE TABLE export_dst {table}")).await;
    command(
        conn,
        r#"INSERT INTO export_src VALUES
          (1, 'it''s \\ back\nslash 한글 \0 nul', X'00FF', 1.5, 0.1,
           12345678901234567890.0123456789, TRUE, '2026-12-03', '2026-12-03 10:20:30.123456',
           '2026-12-03 10:20:30.5', '-01:02:03.5', 2026, '{"a": [1, "x\\"y"]}', 'b', 'x,y',
           b'1011', 'x', 18446744073709551615, X''),
          (2, '', X'', 1e308, 2.5, -0.5, FALSE, '1000-01-01', '1000-01-01 00:00:00',
           '2000-01-01 00:00:00', '838:59:59', 1901, '[]', 'a', '', b'0', '', 0, X'00'),
          (3, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
           NULL, NULL, NULL, NULL)"#,
    )
    .await;

    let statements = insert_statements(conn, "SELECT * FROM export_src", "export_dst").await;
    assert_eq!(statements.len(), 3);
    for sql in &statements {
        assert_eq!(command(conn, sql).await, Some(1), "{sql}");
    }
    assert_eq!(
        all_rows(conn, "SELECT * FROM export_dst ORDER BY id").await,
        all_rows(conn, "SELECT * FROM export_src ORDER BY id").await,
    );
    command(conn, "DROP TABLE export_src, export_dst").await;
}

async fn session_settings_are_applied(conn: &mut dyn Connection) {
    assert_eq!(
        all_rows(conn, "SELECT @@SESSION.net_write_timeout").await,
        [[Value::Int(600)]]
    );
}

#[tokio::test]
async fn mysql_latest() {
    checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mysql_previous() {
    checks(Server::MySql(MYSQL_PREVIOUS)).await;
}

#[tokio::test]
async fn mariadb_latest() {
    checks(Server::MariaDb(MARIADB_LATEST)).await;
}

#[tokio::test]
async fn mariadb_previous() {
    checks(Server::MariaDb(MARIADB_PREVIOUS)).await;
}

/// 파일 대상은 네트워크 드라이버가 받지 않는다.
#[tokio::test]
async fn file_target_is_unsupported() {
    use dadb_core::{AccessMode, ConnectError, ConnectionConfig, Driver, FileTarget, Target};

    let config = ConnectionConfig {
        target: Target::File(FileTarget {
            path: "app.db".into(),
        }),
        access: AccessMode::ReadWrite,
        purpose: dadb_core::ConnectionPurpose::Editor,
        commit: dadb_core::CommitMode::Auto,
    };

    let result = dadb_driver_mysql::MySqlDriver.connect(&config).await;

    assert!(
        matches!(result, Err(ConnectError::UnsupportedTarget)),
        "파일 대상은 받지 않아야 한다"
    );
}
