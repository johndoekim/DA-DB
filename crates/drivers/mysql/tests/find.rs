//! 서버 전체에서 이름과 값 찾기(#168).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/find.rs"]
#[allow(dead_code, reason = "시간은 다른 시험이 잰다")]
mod find;

use common::{MARIADB_LATEST, MYSQL_LATEST, Server, command, connect, start};
use dadb_core::{Connection, SqlDialect};
use find::{agrees_with_tree, names, odd_texts_are_accepted, value_times, values};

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
    let id = if server.is_mariadb() || matches!(server, Server::MySql("5.7")) {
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
    value_checks(conn).await;
}

async fn value_checks(conn: &mut dyn Connection) {
    for sql in [
        "CREATE DATABASE `My App`",
        "CREATE TABLE `My App`.`Order` (id bigint PRIMARY KEY, `사용자 이름` text, `select` varchar(20), \
         price decimal(12,2), rate double, born date, raw blob) CHARACTER SET utf8mb4",
        "INSERT INTO `My App`.`Order` VALUES \
         (7, 'Kim 100%_done', 'it''s', 7.50, 7, '2026-12-27', 'kim'), \
         (8, 'back\\\\slash \"quoted\"', 'KIM', 8, 0.1, NULL, NULL), \
         (17, NULL, NULL, NULL, NULL, NULL, NULL)",
        "CREATE TABLE many (id int, memo varchar(20))",
        "INSERT INTO many VALUES (1, 'memo 1'), (2, 'memo 2'), (3, 'memo 3'), (4, 'memo 4'), (5, 'memo 5')",
        "INSERT INTO many SELECT a.id * 1000 + b.id * 100 + c.id * 10, 'memo' FROM many a, many b, many c",
        "CREATE TABLE numbers (id int, n decimal(10,2))",
        "CREATE TABLE kinds (c_char char(5), c_enum enum('sad','happy'), c_set set('a','b'), c_json json, \
         c_binary varbinary(10), c_bit bit(8), c_year year, c_float float, c_tiny tinyint(1), c_time time, \
         c_at datetime, c_stamp timestamp NULL, c_point point, c_big bigint unsigned, \
         c_latin varchar(10) CHARACTER SET latin1, c_bin varchar(10) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin)",
        "INSERT INTO kinds VALUES ('ab', 'happy', 'a,b', '{\"k\": \"ab\"}', 'ab', b'111', 2026, 0.1, 1, '10:00', \
         '2026-12-27 10:00', '2026-12-27 10:00', ST_GeomFromText('POINT(7 8)'), 18446744073709551615, 'ab', 'AB')",
    ] {
        command(conn, sql).await;
    }
    let dialect = SqlDialect::MySql;
    let order = ("My App", "Order");
    for (text, expected) in [
        ("kim", "2: 사용자 이름, select"),
        ("7", "1: id, rate"),
        ("7.5", "1: price"),
        ("0.1", "1: rate"),
        ("100%_", "1: 사용자 이름"),
        ("0_d", "0: "),
        ("it's", "1: select"),
        ("k\\s", "1: 사용자 이름"),
        ("\"quoted\"", "1: 사용자 이름"),
        ("2026", "0: "),
        ("' OR 1=1 --", "0: "),
    ] {
        assert_eq!(values(conn, order, text, dialect).await, expected, "{text}");
    }
    let many = ("test", "many");
    assert_eq!(values(conn, many, "memo", dialect).await, "100+: memo");
    assert_eq!(values(conn, many, "3", dialect).await, "1: id, memo");
    assert_eq!(values(conn, ("test", "numbers"), "kim", dialect).await, "-");

    let kinds = ("test", "kinds");
    assert_eq!(
        values(conn, kinds, "ab", dialect).await,
        "1: c_char, c_json, c_latin, c_bin"
    );
    assert_eq!(values(conn, kinds, "happy", dialect).await, "1: c_enum");
    odd_texts_are_accepted(conn, kinds, dialect).await;
    odd_texts_are_accepted(conn, order, dialect).await;
}

#[tokio::test]
async fn mysql_latest_finds_names_and_values() {
    checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mariadb_latest_finds_names_and_values() {
    checks(Server::MariaDb(MARIADB_LATEST)).await;
}

/// 릴리스 전에 따로 돌린다. `information_schema`를 읽는 방식이 다른 옛 서버다.
#[tokio::test]
#[ignore = "다른 버전(릴리스 전에 돌린다)"]
async fn other_versions_find_names_and_values() {
    for server in [
        Server::MySql("5.7"),
        Server::MySql("8.0"),
        Server::MariaDb("10.6"),
    ] {
        checks(server).await;
    }
}

#[tokio::test]
#[ignore = "측정용(#168): 100만 행에서 값 찾기(release로 돌린다)"]
async fn value_search_time() {
    for server in [Server::MySql(MYSQL_LATEST), Server::MariaDb(MARIADB_LATEST)] {
        let running = start(server).await;
        let mut conn = connect(&running.root_config().await).await;
        let conn = conn.as_mut();
        for sql in [
            "CREATE TABLE digits (d int)",
            "INSERT INTO digits VALUES (0), (1), (2), (3), (4), (5), (6), (7), (8), (9)",
            "CREATE TABLE big (id int PRIMARY KEY, name varchar(50), memo varchar(200), amount decimal(12,2))",
            "INSERT INTO big SELECT n, CONCAT('name ', n), REPEAT('memo ', 20), n * 1.5 FROM (SELECT a.d + b.d * 10 + \
             c.d * 100 + d.d * 1000 + e.d * 10000 + f.d * 100000 AS n FROM digits a, digits b, digits c, digits d, \
             digits e, digits f) AS numbers",
        ] {
            command(conn, sql).await;
        }
        let texts = ("없는 값", "memo");
        let times = value_times(conn, ("test", "big"), texts, SqlDialect::MySql).await;
        println!("{server:?}\n{times}");
    }
}
