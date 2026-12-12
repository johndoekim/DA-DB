//! 실행과 결과: 열 있는 결과, 열 없는 문장, 에러, 결과 버리기, 프로시저 결과, 세션 설정, 끊김.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::Duration;

use dadb_core::{
    ChunkLimit, ColumnKind, Connection, Execution, QueryError, SortDirection, SqlDialect,
    Transport, Value, server_sort_sql,
};

use common::{
    CHUNK, MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, Server, WAIT, all_rows,
    command, connect, native_code, numbers_sql, start,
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
    call_returns_first_result_set(conn).await;
    call_reports_error_after_first_result(conn).await;
    dropped_chunk_read_keeps_connection_usable(conn).await;
    user_variable_compares_with_column(conn).await;
    session_settings_are_applied(conn).await;
    server_sort_sql_runs(conn, server).await;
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
    let mut failed = None;
    loop {
        match stream.next_chunk(CHUNK).await {
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(err) => {
                failed = Some(err);
                break;
            }
        }
    }
    drop(stream);
    let err = failed.expect("뒤 결과의 에러를 알려야 한다");
    assert_eq!(native_code(&err), Some(1062), "{err:?}");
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
        // 서버가 보내기 시작할 시간을 준다. 그 뒤 짧은 제한으로 읽기를 패킷 중간에서 버린다.
        tokio::time::sleep(Duration::from_millis(300)).await;
        for _ in 0..200 {
            match tokio::time::timeout(Duration::from_micros(200), stream.next_chunk(one)).await {
                Err(_) => {
                    dropped = true;
                    break;
                }
                Ok(Ok(Some(_))) => {}
                Ok(Ok(None)) => break,
                Ok(Err(err)) => panic!("{err:?}"),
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

async fn call_returns_first_result_set(conn: &mut dyn Connection) {
    command(
        conn,
        "CREATE PROCEDURE two() BEGIN SELECT 1 AS a; SELECT 2 AS b, 3 AS c; END",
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
    drop(stream);
    assert_eq!(all_rows(conn, "SELECT 4").await, [[Value::Int(4)]]);
    // 열 있는 결과를 내지 않는 프로시저는 열 없는 결과다.
    command(conn, "CREATE PROCEDURE none_() BEGIN DO 1; END").await;
    assert!(matches!(
        conn.execute("CALL none_()").await.expect("성공해야 한다"),
        Execution::Command { .. }
    ));
}

/// `base`의 결과 열로 서버 정렬 글(#82)을 만들어 실행한 행.
async fn server_sorted(
    conn: &mut dyn Connection,
    base: &str,
    col: usize,
    direction: SortDirection,
) -> Vec<Vec<Value>> {
    let columns = match conn
        .execute(base)
        .await
        .expect("원래 문장이 실행되어야 한다")
    {
        Execution::Rows(stream) => std::sync::Arc::clone(stream.columns()),
        Execution::Command { .. } => panic!("열이 있는 결과여야 한다: {base}"),
    };
    let sql = server_sort_sql(base, SqlDialect::MySql, &columns, col, direction)
        .unwrap_or_else(|| panic!("감쌀 수 있어야 한다: {base}"));
    all_rows(conn, &sql).await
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
