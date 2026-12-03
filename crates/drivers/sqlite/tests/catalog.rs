//! 스키마 트리 조회.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{
    ColumnKey, ColumnMeta, Nullability, QueryError, RelationInfo, RelationKind, SchemaInfo,
};

use common::{Db, command, connect};

fn relation(name: &str, kind: RelationKind) -> RelationInfo {
    RelationInfo {
        name: name.into(),
        kind,
    }
}

fn column(name: &str, type_name: &str, nullability: Nullability, key: ColumnKey) -> ColumnMeta {
    ColumnMeta {
        name: name.into(),
        type_name: type_name.into(),
        nullability,
        key,
    }
}

#[tokio::test]
async fn main_is_the_only_schema() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    command(conn.as_mut(), "CREATE TEMP TABLE x(a)").await;
    let main = [SchemaInfo {
        name: "main".into(),
    }];

    assert_eq!(conn.schemas().await.unwrap(), main);
    assert_eq!(conn.search_path().await.unwrap(), main);
}

#[tokio::test]
async fn relations_are_tables_views_and_virtual_tables() {
    let db = Db::new(
        "CREATE TABLE zebra(id INTEGER PRIMARY KEY AUTOINCREMENT); CREATE TABLE Apple(a);
         CREATE TABLE \"주문 내역\"(a); CREATE VIEW mango AS SELECT 1;
         CREATE VIEW broken AS SELECT * FROM nowhere;
         CREATE VIRTUAL TABLE docs USING fts5(body); ANALYZE;",
    );
    let mut conn = connect(&db.config()).await;

    assert_eq!(
        conn.relations("main").await.unwrap(),
        [
            relation("Apple", RelationKind::Table),
            relation("broken", RelationKind::View),
            relation("docs", RelationKind::Table),
            relation("mango", RelationKind::View),
            relation("zebra", RelationKind::Table),
            relation("주문 내역", RelationKind::Table),
        ]
    );
    assert_eq!(conn.relations("nowhere").await.unwrap(), []);
}

#[tokio::test]
async fn columns_have_type_nullability_and_key() {
    use ColumnKey::{Plain, Primary};
    use Nullability::{NotNull, Nullable};
    let db = Db::new(
        "CREATE TABLE t(id INTEGER PRIMARY KEY, \"고객명\" VARCHAR(20) NOT NULL, x,
                        twice INT AS (id * 2) STORED);
         CREATE TABLE loose(code TEXT PRIMARY KEY, v INT);
         CREATE TABLE pair(a TEXT, b INT, PRIMARY KEY (b, a)) WITHOUT ROWID;
         CREATE VIEW v AS SELECT id, x FROM t;
         CREATE VIRTUAL TABLE docs USING fts5(body);",
    );
    let mut conn = connect(&db.config()).await;

    assert_eq!(
        conn.columns("main", "t").await.unwrap(),
        [
            column("id", "INTEGER", NotNull, Primary),
            column("고객명", "VARCHAR(20)", NotNull, Plain),
            column("x", "", Nullable, Plain),
            column("twice", "INT", Nullable, Plain),
        ]
    );
    // rowid가 아닌 기본 키는 SQLite가 NULL을 받는다.
    assert_eq!(
        conn.columns("main", "loose").await.unwrap()[0],
        column("code", "TEXT", Nullable, Primary)
    );
    assert_eq!(
        conn.columns("main", "pair").await.unwrap(),
        [
            column("a", "TEXT", NotNull, Primary),
            column("b", "INT", NotNull, Primary),
        ]
    );
    assert_eq!(conn.columns("main", "v").await.unwrap().len(), 2);
    assert_eq!(
        conn.columns("main", "docs").await.unwrap(),
        [column("body", "", Nullable, Plain)]
    );
    assert_eq!(conn.columns("main", "nowhere").await.unwrap(), []);
    assert_eq!(conn.columns("nowhere", "t").await.unwrap(), []);
}

#[tokio::test]
async fn cancelled_lookup_is_cancelled() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    let handle = conn.cancel_handle();
    handle.reset();
    handle.cancel().await.unwrap();

    let result = conn.schemas().await;

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    handle.reset();
    assert_eq!(conn.schemas().await.unwrap().len(), 1);
}
