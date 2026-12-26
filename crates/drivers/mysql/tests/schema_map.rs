//! 스키마 전체의 테이블과 외래 키(#173).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/schema_map.rs"]
mod schema_map;

use common::{MARIADB_LATEST, MYSQL_LATEST, Server, command, connect, start};
use dadb_core::SchemaMap;
use schema_map::{own_links_match, read_whole, shown};

async fn whole_schema_is_read(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.root_config().await).await;
    for sql in [
        "CREATE DATABASE `App 1`",
        "CREATE DATABASE `app 1`",
        "CREATE DATABASE `empty`",
        "USE `App 1`",
        "CREATE TABLE `Orders` (id int AUTO_INCREMENT PRIMARY KEY, `이름 a` varchar(20) NOT NULL,
             twice int GENERATED ALWAYS AS (char_length(`이름 a`) * 2) VIRTUAL)",
        "CREATE TABLE orders (other int PRIMARY KEY)",
        "CREATE TABLE lines_of (order_id int, no int, parent_order int, parent_no int,
             PRIMARY KEY (order_id, no), KEY by_no (no, order_id),
             CONSTRAINT to_order FOREIGN KEY (order_id) REFERENCES `Orders` (id),
             CONSTRAINT to_self FOREIGN KEY (parent_order, parent_no) REFERENCES lines_of (order_id, no))",
        "CREATE TABLE a (id int PRIMARY KEY, b int)",
        "CREATE TABLE b (id int PRIMARY KEY, a int, FOREIGN KEY (a) REFERENCES a (id))",
        "ALTER TABLE a ADD CONSTRAINT to_b FOREIGN KEY (b) REFERENCES b (id)",
        "CREATE VIEW seen AS SELECT 1 AS x",
        "CREATE TABLE `app 1`.outside (id int PRIMARY KEY, a int,
             CONSTRAINT to_a FOREIGN KEY (a) REFERENCES `App 1`.a (id))",
        "CREATE TABLE `app 1`.apart (id int, FOREIGN KEY (id) REFERENCES `app 1`.outside (id))",
        "CREATE TABLE `out` (id int, FOREIGN KEY (id) REFERENCES `app 1`.outside (id))",
    ] {
        command(conn.as_mut(), sql).await;
    }
    let map = read_whole(conn.as_mut(), "App 1").await;
    own_links_match(conn.as_mut(), "App 1", &map).await;
    let mut names: Vec<&str> = map.tables.iter().map(|table| &*table.name).collect();
    names.sort_unstable();
    assert_eq!(names, ["Orders", "a", "b", "lines_of", "orders", "out"]);
    assert_eq!(
        shown(&map.links),
        [
            "App 1.a(b) → App 1.b(id)",
            "App 1.b(a) → App 1.a(id)",
            "App 1.lines_of(order_id) → App 1.Orders(id)",
            "App 1.lines_of(parent_order, parent_no) → App 1.lines_of(order_id, no)",
            "App 1.out(id) → app 1.outside(id)",
            "app 1.outside(a) → App 1.a(id)",
        ]
    );
    for nothing in ["empty", "없는 스키마"] {
        let map = conn
            .schema_map(nothing)
            .await
            .expect("빈 스키마도 읽어야 한다");
        assert_eq!(map, SchemaMap::default(), "{nothing}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql() {
    whole_schema_is_read(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb() {
    whole_schema_is_read(Server::MariaDb(MARIADB_LATEST)).await;
}
