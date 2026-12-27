//! 스키마 전체의 테이블과 외래 키(#173).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/schema_map.rs"]
mod schema_map;

use common::{connect, observer, start_postgres};
use dadb_core::SchemaMap;
use schema_map::{own_links_match, read_whole, shown};

const SETUP: &str = r#"
    CREATE SCHEMA "App ""1""";
    CREATE SCHEMA empty;
    CREATE SCHEMA other;
    SET search_path = "App ""1""";
    CREATE TABLE "Orders" (id int GENERATED ALWAYS AS IDENTITY PRIMARY KEY, "이름 a" text NOT NULL,
        twice int GENERATED ALWAYS AS (length("이름 a") * 2) STORED, dropped int, price numeric(10, 2));
    ALTER TABLE "Orders" DROP COLUMN dropped;
    CREATE TABLE orders (id int PRIMARY KEY);
    CREATE TABLE lines (order_id int REFERENCES "Orders", no int, parent_order int, parent_no int,
        PRIMARY KEY (order_id, no), UNIQUE (no, order_id));
    ALTER TABLE lines ADD FOREIGN KEY (parent_no, parent_order) REFERENCES lines (no, order_id);
    CREATE TABLE a (id int PRIMARY KEY, b int);
    CREATE TABLE b (id int PRIMARY KEY, a int REFERENCES a);
    ALTER TABLE a ADD CONSTRAINT to_b FOREIGN KEY (b) REFERENCES b;
    CREATE TABLE bare ();
    CREATE TABLE parts (id int PRIMARY KEY, a int REFERENCES a) PARTITION BY RANGE (id);
    CREATE TABLE part_1 PARTITION OF parts FOR VALUES FROM (0) TO (10);
    CREATE TABLE part_2 PARTITION OF parts FOR VALUES FROM (10) TO (20);
    CREATE TABLE to_parts (id int REFERENCES parts);
    CREATE VIEW seen AS SELECT 1 AS x;
    CREATE MATERIALIZED VIEW kept AS SELECT 1 AS x;
    CREATE TABLE other.outside (id int PRIMARY KEY, a int REFERENCES a);
    CREATE TABLE other.apart (id int REFERENCES other.outside);
    CREATE TABLE out (id int REFERENCES other.outside);
"#;

#[tokio::test(flavor = "multi_thread")]
async fn whole_schema_is_read() {
    let (_pg, config) = start_postgres().await;
    observer(&config).await.batch_execute(SETUP).await.unwrap();
    let mut conn = connect(&config).await;
    let schema = "App \"1\"";
    let map = read_whole(conn.as_mut(), schema).await;
    own_links_match(conn.as_mut(), schema, &map).await;
    let names: Vec<&str> = map.tables.iter().map(|table| &*table.name).collect();
    assert_eq!(
        names,
        [
            "Orders", "a", "b", "bare", "lines", "orders", "out", "parts", "to_parts"
        ]
    );
    assert_eq!(
        shown(&map.links),
        [
            "App \"1\".a(b) → App \"1\".b(id)",
            "App \"1\".b(a) → App \"1\".a(id)",
            "App \"1\".lines(order_id) → App \"1\".Orders(id)",
            "App \"1\".lines(parent_no, parent_order) → App \"1\".lines(no, order_id)",
            "App \"1\".out(id) → other.outside(id)",
            "App \"1\".parts(a) → App \"1\".a(id)",
            "App \"1\".to_parts(id) → App \"1\".parts(id)",
            "other.outside(a) → App \"1\".a(id)",
        ]
    );

    for nothing in ["empty", "없는 스키마"] {
        let map = conn.schema_map(nothing).await.unwrap();
        assert_eq!(map, SchemaMap::default(), "{nothing}");
    }
}
