//! CSV 가져오기(#169): 여러 꼴로 쓴 값, 틀린 행 찾기, 가장 큰 묶음, 자동 번호 열.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/import.rs"]
mod import;

use common::{Db, connect};
use dadb_core::SqlDialect;

const TABLES: &str = "CREATE TABLE bring (id INTEGER PRIMARY KEY, name TEXT, price REAL, made DATE,
         at DATETIME, seen TIME, ok BOOLEAN, bin BLOB, moment TIMESTAMP);
     CREATE TABLE bring_auto (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT);";

#[tokio::test]
async fn file_is_brought_in() {
    let db = Db::new(TABLES);
    let mut conn = connect(&db.config()).await;
    let rows = import::file_is_brought_in(conn.as_mut(), SqlDialect::Sqlite, "main").await;
    // SQLite 파일에는 날짜와 참·거짓이 없어 파일의 글이 그대로 들어간다.
    assert_eq!(
        rows,
        [
            "1|가나 🙂|1.5|2026/1/5|2026-01-05T09:30:00|9:30|1|\\x00ff|2026-01-05 09:30",
            "2|it's \\ \"q\"\n2|-3|2026. 2. 3.|2026-02-03 23:59:59.123456|23:59:59.5|0|\\xab|2026-01-05T00:30:00Z",
            "3|-|-|-|-|-|-|-|-",
            "4||0.1|20260401|2026-04-01|00:00:00|TRUE|-|2026-04-01T00:00:00+09:00",
        ]
    );
}

#[tokio::test]
#[ignore = "시간을 잰다. --release로 돌린다"]
async fn import_time() {
    let db = Db::new(TABLES);
    let mut conn = connect(&db.config()).await;
    println!(
        "{}",
        import::import_time(conn.as_mut(), SqlDialect::Sqlite, "main", 1_000_000).await
    );
}
