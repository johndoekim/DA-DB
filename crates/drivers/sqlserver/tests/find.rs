//! 서버 전체에서 이름 찾기(#168).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/find.rs"]
#[allow(dead_code, reason = "시간은 다른 시험이 잰다")]
mod find;

use common::{MAIN, NetConfig as _, command, connect, start};
use dadb_core::Password;
use find::{agrees_with_tree, names};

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

    // 권한이 있는 것만 찾는다.
    config.net().user = "reader".into();
    config.net().password = Password::new("dadb-Test-pw2");
    let mut limited = connect(&config).await;
    assert_eq!(names(limited.as_mut(), "user", 100).await, ["dbo.users"]);
}

#[tokio::test]
async fn names_are_found_everywhere() {
    checks(MAIN).await;
}

/// 외부 테이블이 없던 버전(2017)도 있다.
#[tokio::test]
#[ignore = "다른 버전(릴리스 전에 돌린다)"]
async fn names_are_found_on_other_versions() {
    for tag in ["2017-latest", "2019-latest", "2025-latest"] {
        checks(tag).await;
    }
}
