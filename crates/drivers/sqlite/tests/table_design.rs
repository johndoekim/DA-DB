//! 화면에서 만들고 고친 테이블(#172).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[allow(dead_code, reason = "SQLite에는 다시 적을 정의가 없다")]
#[path = "../../../core/tests/common/table_design.rs"]
mod table_design;

use common::{Db, connect};
use dadb_core::SqlDialect;
use table_design::{Place, Types};

const TYPES: Types = Types {
    number: "INTEGER",
    text: "varchar(20)",
    longer_text: "TEXT",
    amount: "NUMERIC",
    wider_amount: "REAL",
};

#[tokio::test]
async fn tables_are_made_and_changed() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    let place = &mut Place {
        conn: conn.as_mut(),
        dialect: SqlDialect::Sqlite,
        schema: "main",
    };
    let [made, changed] = table_design::tables_are_made_and_changed(place, &TYPES).await;
    assert_eq!(
        made,
        [
            "id INTEGER not null key auto",
            "group INTEGER not null",
            "이름 \"a\" INTEGER = 3",
            "state varchar(20) = 'new'",
            "Amount NUMERIC not null = 0",
            "note varchar(20) = 'it''s; -- x'",
            "index by amount (Amount, state)",
            "primary (id)",
            "to Parent(Id) (group)",
            "unique (group, 이름 \"a\")",
        ]
    );
    // 이미 있는 열의 타입과 제약은 바꿀 수 없다.
    assert_eq!(
        changed,
        [
            "id INTEGER not null key auto",
            "Group 2 INTEGER not null",
            "이름 \"a\" INTEGER = 3",
            "state varchar(20) = 'new'",
            "Amount NUMERIC not null = 0",
            "added INTEGER not null = 5",
            "primary (id)",
            "to Parent(Id) (Group 2)",
            "unique (Group 2, 이름 \"a\")",
            "unique index idx_renamed_id_added (id, added)",
        ]
    );
}

#[tokio::test]
async fn objects_are_renamed_and_dropped() {
    let db = Db::new(
        "CREATE TABLE gone (id INTEGER PRIMARY KEY, a TEXT UNIQUE, b TEXT CHECK (b <> ''));
         CREATE INDEX \"by B\" ON gone (b);
         CREATE TRIGGER \"on gone\" AFTER INSERT ON gone BEGIN SELECT 1; END;
         CREATE VIEW seen AS SELECT 1 AS x;",
    );
    let mut conn = connect(&db.config()).await;
    let place = &mut Place {
        conn: conn.as_mut(),
        dialect: SqlDialect::Sqlite,
        schema: "main",
    };
    let dropped = table_design::objects_are_renamed_and_dropped(place, "gone", "seen").await;
    assert_eq!(dropped, ["Indexes by B", "Triggers on gone"]);
}
