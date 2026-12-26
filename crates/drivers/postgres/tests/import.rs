//! CSV 가져오기(#169): 여러 꼴로 쓴 값, 틀린 행 찾기, 가장 큰 묶음, 자동 번호 열.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/import.rs"]
mod import;

use common::{connect, observer, start_postgres};
use dadb_core::SqlDialect;

const TABLES: &str = "CREATE SCHEMA app;
     CREATE TABLE app.bring (id int PRIMARY KEY, name text, price numeric(10, 2), made date,
         at timestamp, seen time, ok boolean, bin bytea, moment timestamptz);
     CREATE TABLE app.bring_auto (id int GENERATED ALWAYS AS IDENTITY PRIMARY KEY, name text);";

#[tokio::test(flavor = "multi_thread")]
async fn file_is_brought_in() {
    let (_pg, config) = start_postgres().await;
    observer(&config).await.batch_execute(TABLES).await.unwrap();
    let mut conn = connect(&config).await;
    let rows = import::file_is_brought_in(conn.as_mut(), SqlDialect::Postgres, "app").await;
    assert_eq!(
        rows,
        [
            "1|가나 🙂|1.50|2026-01-05|2026-01-05 09:30:00|09:30:00|true|\\x00ff|2026-01-05 09:30:00+09",
            "2|it's \\ \"q\"\n2|-3.00|2026-02-03|2026-02-03 23:59:59.123456|23:59:59.5|false|\\xab|2026-01-05 09:30:00+09",
            "3|-|-|-|-|-|-|-|-",
            "4||0.10|2026-04-01|2026-04-01 00:00:00|00:00:00|true|-|2026-04-01 00:00:00+09",
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "시간을 잰다. --release로 돌린다"]
async fn import_time() {
    let (_pg, config) = start_postgres().await;
    observer(&config).await.batch_execute(TABLES).await.unwrap();
    let mut conn = connect(&config).await;
    println!(
        "{}",
        import::import_time(conn.as_mut(), SqlDialect::Postgres, "app", 1_000_000).await
    );
}
