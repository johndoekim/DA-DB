//! CSV 가져오기(#169): 여러 꼴로 쓴 값, 틀린 행 찾기, 가장 큰 묶음, 자동 번호 열.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/import.rs"]
mod import;

use common::{DATABASE, MARIADB_LATEST, MYSQL_LATEST, Server, command, connect, start};
use dadb_core::{Connection, SqlDialect};

async fn tables(conn: &mut dyn Connection) {
    for sql in [
        "CREATE TABLE bring (id INT PRIMARY KEY, name TEXT, price DECIMAL(10, 2), made DATE,
             at DATETIME(6), seen TIME(6), ok BOOL, bin VARBINARY(20), moment TIMESTAMP NULL)",
        "CREATE TABLE bring_auto (id INT AUTO_INCREMENT PRIMARY KEY, name TEXT)",
    ] {
        command(conn, sql).await;
    }
}

async fn checks(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.config().await).await;
    tables(conn.as_mut()).await;
    let rows = import::file_is_brought_in(conn.as_mut(), SqlDialect::MySql, DATABASE).await;
    // `TIMESTAMP`은 세션의 시각으로 다룬다. 파일의 오프셋은 떼고 쓴 시각을 넣는다.
    assert_eq!(
        rows,
        [
            "1|가나 🙂|1.50|2026-01-05|2026-01-05 09:30:00|09:30:00|1|\\x00ff|2026-01-05 09:30:00",
            "2|it's \\ \"q\"\n2|-3.00|2026-02-03|2026-02-03 23:59:59.123456|23:59:59.5|0|\\xab|2026-01-05 00:30:00",
            "3|-|-|-|-|-|-|-|-",
            "4||0.10|2026-04-01|2026-04-01 00:00:00|00:00:00|1|-|2026-04-01 00:00:00",
        ],
        "{server:?}"
    );
    long_text_is_refused(conn.as_mut()).await;
}

/// 엄격하지 않은 서버는 열보다 긴 글을 잘라 넣는다. 넣는 동안은 거절하고, 끝나면 세션의 설정이 처음과 같다.
async fn long_text_is_refused(conn: &mut dyn Connection) {
    command(conn, "SET SESSION sql_mode = ''").await;
    command(conn, "CREATE TABLE bring_short (name VARCHAR(3))").await;
    let plan = import::plan(conn, SqlDialect::MySql, (DATABASE, "bring_short"), "name\n").await;
    let long = "INSERT INTO bring_short (name) VALUES ('abcdef')";

    command(conn, &plan.before().expect("엄격 모드를 켠다")).await;
    let refused = import::insert(conn, long)
        .await
        .expect_err("긴 글은 거절한다");
    assert!(refused.contains("Data too long"), "{refused}");
    command(conn, &plan.after().expect("설정을 되돌린다")).await;
    assert_eq!(import::insert(conn, long).await, Ok(Some(1)));
}

#[tokio::test]
async fn mysql_brings_file_in() {
    checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mariadb_brings_file_in() {
    checks(Server::MariaDb(MARIADB_LATEST)).await;
}

#[tokio::test]
#[ignore = "시간을 잰다. --release로 돌린다"]
async fn import_time() {
    for server in [Server::MySql(MYSQL_LATEST), Server::MariaDb(MARIADB_LATEST)] {
        let running = start(server).await;
        let mut conn = connect(&running.config().await).await;
        tables(conn.as_mut()).await;
        let time = import::import_time(conn.as_mut(), SqlDialect::MySql, DATABASE, 1_000_000).await;
        println!("{server:?}: {time}");
    }
}
