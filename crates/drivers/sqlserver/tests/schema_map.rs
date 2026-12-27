//! 스키마 전체의 테이블과 외래 키(#173).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/schema_map.rs"]
mod schema_map;

use common::{MAIN, command, connect, start};
use dadb_core::SchemaMap;
use schema_map::{own_links_match, read_whole, shown};

#[tokio::test]
async fn whole_schema_is_read() {
    let server = start(MAIN).await;
    let mut conn = connect(&server.config().await).await;
    for sql in [
        "CREATE SCHEMA [App ]]'1]",
        "CREATE SCHEMA empty",
        "CREATE SCHEMA other",
        "CREATE TABLE [App ]]'1].[Orders] (id int IDENTITY PRIMARY KEY, [이름 a] nvarchar(20) NOT NULL,
             twice AS (id * 2), price decimal(10, 2))",
        "CREATE TABLE [App ]]'1].lines (order_id int REFERENCES [App ]]'1].[Orders] (id), no int,
             parent_order int, parent_no int, PRIMARY KEY (order_id, no),
             FOREIGN KEY (parent_order, parent_no) REFERENCES [App ]]'1].lines (order_id, no))",
        "CREATE TABLE [App ]]'1].a (id int PRIMARY KEY, b int)",
        "CREATE TABLE [App ]]'1].b (id int PRIMARY KEY, a int REFERENCES [App ]]'1].a (id))",
        "ALTER TABLE [App ]]'1].a ADD CONSTRAINT to_b FOREIGN KEY (b) REFERENCES [App ]]'1].b (id)",
        "CREATE VIEW [App ]]'1].seen AS SELECT 1 AS x",
        "CREATE TABLE other.outside (id int PRIMARY KEY, a int REFERENCES [App ]]'1].a (id))",
        "CREATE TABLE other.apart (id int REFERENCES other.outside (id))",
        "CREATE TABLE [App ]]'1].[out] (id int REFERENCES other.outside (id))",
    ] {
        command(conn.as_mut(), sql).await;
    }
    let schema = "App ]'1";
    let map = read_whole(conn.as_mut(), schema).await;
    own_links_match(conn.as_mut(), schema, &map).await;
    let mut names: Vec<&str> = map.tables.iter().map(|table| &*table.name).collect();
    names.sort_unstable();
    assert_eq!(names, ["Orders", "a", "b", "lines", "out"]);
    assert_eq!(
        shown(&map.links),
        [
            "App ]'1.a(b) → App ]'1.b(id)",
            "App ]'1.b(a) → App ]'1.a(id)",
            "App ]'1.lines(order_id) → App ]'1.Orders(id)",
            "App ]'1.lines(parent_order, parent_no) → App ]'1.lines(order_id, no)",
            "App ]'1.out(id) → other.outside(id)",
            "other.outside(a) → App ]'1.a(id)",
        ]
    );
    for nothing in ["empty", "없는 스키마"] {
        let map = conn.schema_map(nothing).await.unwrap();
        assert_eq!(map, SchemaMap::default(), "{nothing}");
    }
}
