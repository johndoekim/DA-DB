//! 실행과 결과: 열 있는 결과, 열 없는 문장, 에러, 결과 버리기, 프로시저 결과, 세션 설정, 끊김.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{ColumnKind, Connection, Execution, QueryError, Transport, Value};

use common::{
    CHUNK, MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, Server, all_rows,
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
    session_settings_are_applied(conn).await;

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
    };

    let result = dadb_driver_mysql::MySqlDriver.connect(&config).await;

    assert!(
        matches!(result, Err(ConnectError::UnsupportedTarget)),
        "파일 대상은 받지 않아야 한다"
    );
}
