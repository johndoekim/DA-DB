//! CSV 가져오기(#169): 여러 꼴로 쓴 값, 틀린 행 찾기, 가장 큰 묶음, 자동 번호 열.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/import.rs"]
mod import;

use common::{MAIN, command, connect, start};
use dadb_core::{Connection, SqlDialect};

async fn tables(conn: &mut dyn Connection) {
    for sql in [
        "CREATE TABLE dbo.bring (id int PRIMARY KEY, name nvarchar(max), price decimal(10, 2),
             made date, at datetime2(6), seen time(6), ok bit, bin varbinary(20),
             moment datetimeoffset(0))",
        "CREATE TABLE dbo.bring_auto (id int IDENTITY PRIMARY KEY, name nvarchar(50))",
    ] {
        command(conn, sql).await;
    }
}

#[tokio::test]
async fn file_is_brought_in() {
    let server = start(MAIN).await;
    let mut conn = connect(&server.config().await).await;
    tables(conn.as_mut()).await;
    let rows = import::file_is_brought_in(conn.as_mut(), SqlDialect::SqlServer, "dbo").await;
    assert_eq!(
        rows,
        [
            "1|가나 🙂|1.50|2026-01-05|2026-01-05 09:30:00|09:30:00|true|\\x00ff|2026-01-05 09:30:00+09",
            "2|it's \\ \"q\"\n2|-3.00|2026-02-03|2026-02-03 23:59:59.123456|23:59:59.5|false|\\xab|2026-01-05 00:30:00+00",
            "3|-|-|-|-|-|-|-|-",
            "4||0.10|2026-04-01|2026-04-01 00:00:00|00:00:00|true|-|2026-04-01 00:00:00+09",
        ]
    );
}

#[tokio::test]
#[ignore = "시간을 잰다. --release로 돌린다"]
async fn import_time() {
    let server = start(MAIN).await;
    let mut conn = connect(&server.config().await).await;
    tables(conn.as_mut()).await;
    println!(
        "{}",
        import::import_time(conn.as_mut(), SqlDialect::SqlServer, "dbo", 1_000_000).await
    );
}
