//! 서버 전체에서 이름 찾기(#168).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/find.rs"]
#[allow(dead_code, reason = "시간은 다른 시험이 잰다")]
mod find;

use common::{MARIADB_LATEST, MYSQL_LATEST, Server, command, connect, start};
use find::{agrees_with_tree, names};

async fn checks(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.root_config().await).await;
    let conn = conn.as_mut();
    for sql in [
        "CREATE DATABASE sales",
        "CREATE DATABASE `Mixed Case`",
        "CREATE TABLE users (id bigint PRIMARY KEY, email varchar(40))",
        "CREATE TABLE sales.orders (id bigint, user_id bigint, `100%_done` int)",
        "CREATE TABLE `Mixed Case`.`User` (`사용자 이름` text, `back\\slash` int)",
        "CREATE VIEW sales.user_totals AS SELECT user_id FROM sales.orders",
        "CREATE FUNCTION find_user(n int) RETURNS int DETERMINISTIC RETURN n",
        "CREATE PROCEDURE sales.add_user() SELECT 1",
        // 없는 테이블을 가리키는 뷰.
        "CREATE TABLE gone (user_gone int)",
        "CREATE VIEW broken_user AS SELECT user_gone FROM gone",
        "DROP TABLE gone",
    ] {
        command(conn, sql).await;
    }

    let found = names(conn, "user", 100).await;
    let named: Vec<&str> = found
        .iter()
        .map(String::as_str)
        // 깨진 뷰의 열은 서버마다 다르게 준다. 트리와 같은지만 본다.
        .filter(|name| !name.contains('/') || name.starts_with("sales"))
        .collect();
    let id = if server.is_mariadb() {
        "bigint(20)"
    } else {
        "bigint"
    };
    assert_eq!(
        named,
        [
            "Mixed Case.User".to_owned(),
            "sales.user_totals".to_owned(),
            "test.users".to_owned(),
            format!("sales.orders/user_id {id}"),
            format!("sales.user_totals/user_id {id}"),
            "test.broken_user".to_owned(),
            "sales.add_user(?)".to_owned(),
            "test.find_user(?)".to_owned(),
        ]
    );
    // `%`와 `_`, 백슬래시, 따옴표는 글자 그대로다.
    assert_eq!(names(conn, "%_", 100).await.len(), 1);
    assert_eq!(names(conn, "0_", 100).await, [""; 0]);
    assert_eq!(names(conn, "k\\s", 100).await.len(), 1);
    assert_eq!(names(conn, "' OR 1=1 -- ", 100).await, [""; 0]);
    assert_eq!(
        names(conn, "사용자", 100).await,
        ["Mixed Case.User/사용자 이름 text"]
    );
    assert_eq!(names(conn, "USER", 1).await, ["Mixed Case.User"]);
    for text in ["user", "a", "E", "_"] {
        assert!(agrees_with_tree(conn, text).await > 0);
    }

    // 권한이 있는 것만 찾는다. `dadb`는 `test`만 볼 수 있다.
    let mut limited = connect(&running.config().await).await;
    assert_eq!(names(limited.as_mut(), "orders", 100).await, [""; 0]);
    assert_eq!(names(limited.as_mut(), "users", 100).await, ["test.users"]);
}

#[tokio::test]
async fn mysql_latest_finds_names() {
    checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mariadb_latest_finds_names() {
    checks(Server::MariaDb(MARIADB_LATEST)).await;
}

/// 릴리스 전에 따로 돌린다. `information_schema`를 읽는 방식이 다른 옛 서버다.
#[tokio::test]
#[ignore = "다른 버전(릴리스 전에 돌린다)"]
async fn other_versions_find_names() {
    checks(Server::MySql("5.7")).await;
    checks(Server::MariaDb("10.6")).await;
}
