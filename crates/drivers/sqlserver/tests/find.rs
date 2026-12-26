//! 서버 전체에서 이름과 값 찾기(#168).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/find.rs"]
#[allow(dead_code, reason = "시간은 다른 시험이 잰다")]
mod find;

use common::{MAIN, NetConfig as _, command, connect, start};
use dadb_core::{Connection, Password, SqlDialect};
use find::{agrees_with_tree, names, odd_texts_are_accepted, value_times, values};

async fn checks(tag: &str) {
    let running = start(tag).await;
    let mut conn = connect(&running.config().await).await;
    let conn = conn.as_mut();
    // 이름의 대소문자를 가르는 DB에서도 찾을 때는 가리지 않는다.
    command(
        conn,
        "CREATE DATABASE finds COLLATE Latin1_General_100_CS_AS",
    )
    .await;
    let mut config = running.config().await;
    config.net().database = "finds".into();
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    for sql in [
        "CREATE SCHEMA sales",
        "CREATE SCHEMA [my ]] schema]",
        "CREATE TABLE dbo.users (id bigint PRIMARY KEY, email varchar(40))",
        "CREATE TABLE sales.orders (id bigint, user_id bigint, amount decimal(12,2), [100%_done] int)",
        "CREATE TABLE [my ]] schema].[User] ([사용자 이름] nvarchar(20))",
        "CREATE VIEW sales.user_totals AS SELECT user_id FROM sales.orders",
        "CREATE FUNCTION dbo.find_user(@n int) RETURNS int AS BEGIN RETURN @n END",
        "CREATE PROCEDURE sales.add_user AS SELECT 1",
        "CREATE LOGIN reader WITH PASSWORD = 'dadb-Test-pw2'",
        "CREATE USER reader FOR LOGIN reader",
        "GRANT SELECT ON dbo.users TO reader",
    ] {
        command(conn, sql).await;
    }

    assert_eq!(
        names(conn, "user", 100).await,
        [
            "my ] schema.User",
            "sales.user_totals",
            "dbo.users",
            "sales.orders/user_id bigint",
            "sales.user_totals/user_id bigint",
            "sales.add_user(?)",
            "dbo.find_user(?)",
        ]
    );
    // `%`, `_`, `[`, 따옴표는 글자 그대로다.
    assert_eq!(names(conn, "%_", 100).await, ["sales.orders/100%_done int"]);
    assert_eq!(names(conn, "0_", 100).await, [""; 0]);
    assert_eq!(names(conn, "[u]", 100).await, [""; 0]);
    assert_eq!(names(conn, "' OR 1=1 --", 100).await, [""; 0]);
    assert_eq!(
        names(conn, "사용자", 100).await,
        ["my ] schema.User/사용자 이름 nvarchar(20)"]
    );
    assert_eq!(names(conn, "USER", 1).await, ["my ] schema.User"]);
    for text in ["user", "a", "E", "_"] {
        assert!(agrees_with_tree(conn, text).await > 0);
    }

    value_checks(conn).await;

    // 권한이 있는 것만 찾는다.
    config.net().user = "reader".into();
    config.net().password = Password::new("dadb-Test-pw2");
    let mut limited = connect(&config).await;
    assert_eq!(names(limited.as_mut(), "user", 100).await, ["dbo.users"]);
}

async fn value_checks(conn: &mut dyn Connection) {
    for sql in [
        "CREATE SCHEMA [My App]",
        "CREATE TABLE [My App].[Order] (id bigint PRIMARY KEY, [사용자 이름] nvarchar(max), [select] varchar(20), \
         price decimal(12,2), rate float, born date, done bit, raw varbinary(10))",
        "INSERT INTO [My App].[Order] VALUES \
         (7, N'Kim 100%_done', 'it''s', 7.50, 7, '2026-12-27', 1, 0x6B696D), \
         (8, N'back\\slash \"quoted\" [x]', 'KIM', 8, 0.1, NULL, 0, NULL), \
         (17, NULL, NULL, NULL, NULL, NULL, NULL, NULL)",
        "CREATE TABLE dbo.many (id int, memo varchar(20))",
        "INSERT INTO dbo.many SELECT TOP (1000) n, 'memo ' + CAST(n AS varchar(10)) FROM \
         (SELECT ROW_NUMBER() OVER (ORDER BY (SELECT 1)) AS n FROM sys.all_columns) AS numbered",
        "CREATE TABLE dbo.numbers (id int, n decimal(10,2))",
        "CREATE TABLE dbo.kinds (c_char char(5), c_text text, c_ntext ntext, c_xml xml, c_uuid uniqueidentifier, \
         c_variant sql_variant, c_hierarchy hierarchyid, c_point geometry, c_money money, c_small smallmoney, \
         c_real real, c_tiny tinyint, c_time time, c_at datetime2, c_old datetime, c_zoned datetimeoffset, \
         c_version rowversion, c_image image, c_big decimal(38,0), c_latin varchar(10) COLLATE Latin1_General_BIN2)",
        "INSERT INTO dbo.kinds (c_char, c_text, c_ntext, c_xml, c_uuid, c_variant, c_hierarchy, c_point, c_money, \
         c_small, c_real, c_tiny, c_time, c_at, c_old, c_zoned, c_image, c_big, c_latin) VALUES \
         ('ab', 'ab', N'ab', '<a>ab</a>', '0b0e0f00-0000-0000-0000-0000000000ab', 'ab', '/1/', \
         geometry::STGeomFromText('POINT(7 8)', 0), 7, 7, 0.1, 7, '10:00', '2026-12-27', '2026-12-27', '2026-12-27', \
         0x6162, 7, 'AB')",
    ] {
        command(conn, sql).await;
    }
    let dialect = SqlDialect::SqlServer;
    // 이 DB는 대소문자를 가르지만 찾을 때는 가리지 않는다.
    let order = ("My App", "Order");
    for (text, expected) in [
        ("kim", "2: 사용자 이름, select"),
        ("7", "1: id, rate"),
        ("7.5", "1: price"),
        ("0.1", "1: rate"),
        ("100%_", "1: 사용자 이름"),
        ("0_d", "0: "),
        ("[x]", "1: 사용자 이름"),
        ("it's", "1: select"),
        ("k\\s", "1: 사용자 이름"),
        ("\"quoted\"", "1: 사용자 이름"),
        ("2026", "0: "),
        ("' OR 1=1 --", "0: "),
    ] {
        assert_eq!(values(conn, order, text, dialect).await, expected, "{text}");
    }
    let many = ("dbo", "many");
    assert_eq!(values(conn, many, "memo", dialect).await, "100+: memo");
    assert_eq!(values(conn, many, "999", dialect).await, "1: id, memo");
    assert_eq!(values(conn, ("dbo", "numbers"), "kim", dialect).await, "-");

    let kinds = ("dbo", "kinds");
    assert_eq!(
        values(conn, kinds, "ab", dialect).await,
        "1: c_char, c_text, c_ntext, c_xml, c_uuid, c_variant, c_latin"
    );
    odd_texts_are_accepted(conn, kinds, dialect).await;
    odd_texts_are_accepted(conn, order, dialect).await;
}

#[tokio::test]
async fn names_and_values_are_found() {
    checks(MAIN).await;
}

/// 외부 테이블이 없던 버전(2017)도 있다.
#[tokio::test]
#[ignore = "다른 버전(릴리스 전에 돌린다)"]
async fn names_and_values_are_found_on_other_versions() {
    for tag in ["2017-latest", "2019-latest", "2025-latest"] {
        checks(tag).await;
    }
}

#[tokio::test]
#[ignore = "측정용(#168): 100만 행에서 값 찾기(release로 돌린다)"]
async fn value_search_time() {
    let running = start(MAIN).await;
    let mut conn = connect(&running.config().await).await;
    let conn = conn.as_mut();
    command(
        conn,
        "SELECT TOP (1000000) CAST(ROW_NUMBER() OVER (ORDER BY (SELECT 1)) AS int) AS id, \
         N'name ' + CAST(a.column_id AS nvarchar(10)) AS name, REPLICATE(N'memo ', 20) AS memo, \
         CAST(a.column_id * 1.5 AS decimal(12,2)) AS amount INTO dbo.big \
         FROM sys.all_columns a CROSS JOIN sys.all_columns b",
    )
    .await;
    let texts = ("없는 값", "memo");
    let times = value_times(conn, ("dbo", "big"), texts, SqlDialect::SqlServer).await;
    println!("{times}");
}
