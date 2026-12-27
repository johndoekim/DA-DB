//! 스키마 전체의 테이블과 외래 키(#173).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[allow(
    dead_code,
    reason = "제약은 적은 글 그대로 와서 실제 이름과 견줄 수 없다"
)]
#[path = "../../../core/tests/common/schema_map.rs"]
mod schema_map;

use common::{Db, command, connect};
use dadb_core::SchemaMap;
use schema_map::{read_whole, shown};

/// 외래 키에 적은 이름의 대소문자가 실제와 다르거나, 대상 열을 적지 않았거나, 없는 테이블을 가리켜도 읽는다.
#[tokio::test]
async fn whole_schema_is_read() {
    let db = Db::new(
        "CREATE TABLE \"Orders\" (\"Id\" INTEGER PRIMARY KEY, \"이름 a\" TEXT NOT NULL,
             twice INT GENERATED ALWAYS AS (length(\"이름 a\") * 2) STORED);
         CREATE TABLE lines (order_id INT REFERENCES ORDERS, no INT, parent_order INT, parent_no INT,
             PRIMARY KEY (order_id, no),
             FOREIGN KEY (parent_order, parent_no) REFERENCES lines);
         CREATE TABLE a (id INTEGER PRIMARY KEY, b INT REFERENCES b (ID));
         CREATE TABLE b (id INTEGER PRIMARY KEY, a INT REFERENCES a (id), gone INT REFERENCES nowhere);
         CREATE VIEW seen AS SELECT 1 AS x;
         CREATE VIRTUAL TABLE words USING fts5(body);",
    );
    let mut conn = connect(&db.config()).await;
    let map = read_whole(conn.as_mut(), "main").await;
    let names: Vec<&str> = map.tables.iter().map(|table| &*table.name).collect();
    assert_eq!(names, ["a", "b", "lines", "Orders", "words"]);
    assert_eq!(
        shown(&map.links),
        [
            "main.a(b) → main.b(id)",
            "main.b(a) → main.a(id)",
            "main.b(gone) → main.nowhere()",
            "main.lines(order_id) → main.Orders(Id)",
            "main.lines(parent_order, parent_no) → main.lines(order_id, no)",
        ]
    );

    command(conn.as_mut(), "ATTACH ':memory:' AS empty").await;
    for nothing in ["empty", "없는 스키마"] {
        let map = conn.schema_map(nothing).await.unwrap();
        assert_eq!(map, SchemaMap::default(), "{nothing}");
    }
}
