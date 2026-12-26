//! 서버 전체에서 이름 찾기(#168).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/find.rs"]
#[allow(dead_code, reason = "시간은 다른 시험이 잰다")]
mod find;

use std::time::{Duration, Instant};

use common::{backend_pid, connect, observer, start_postgres, wait_until};
use dadb_core::{NameQuery, QueryError};
use find::{agrees_with_tree, names};

/// 취소한 조회가 멈추기를 기다리는 시간. 로드맵 합격 기준(1초)과 같다.
const CANCEL_LIMIT: Duration = Duration::from_secs(1);

const SETUP: &str = r#"
CREATE SCHEMA sales;
CREATE SCHEMA "Mixed Case";
CREATE TABLE users (id bigint PRIMARY KEY, email varchar(40), dropped_user int);
ALTER TABLE users DROP COLUMN dropped_user;
CREATE TABLE sales.orders (id bigint, user_id bigint, amount numeric(12,2), "100%_done" int);
CREATE TABLE "Mixed Case"."User" ("사용자 이름" text);
CREATE VIEW sales.user_totals AS SELECT user_id, sum(amount) AS total FROM sales.orders GROUP BY user_id;
CREATE MATERIALIZED VIEW sales.user_cache AS SELECT 1 AS n;
CREATE TABLE logs (d date, user_note text) PARTITION BY RANGE (d);
CREATE TABLE user_logs_2026 PARTITION OF logs FOR VALUES FROM ('2026-01-01') TO ('2027-01-01');
CREATE FUNCTION find_user(int) RETURNS int LANGUAGE sql AS 'SELECT 1';
CREATE FUNCTION find_user(name text, n int DEFAULT 1) RETURNS int LANGUAGE sql AS 'SELECT 1';
CREATE PROCEDURE sales.add_user() LANGUAGE sql AS 'SELECT 1';
CREATE TEMP TABLE user_temp (x int);
"#;

#[tokio::test(flavor = "multi_thread")]
async fn names_are_found_everywhere() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    observer.batch_execute(SETUP).await.unwrap();
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();

    // 정확히 같은 이름, 앞이 같은 이름, 가운데 든 이름. 파티션, 임시 테이블, 지운 열, 시스템 카탈로그는 없다.
    assert_eq!(
        names(conn, "user", 100).await,
        [
            "Mixed Case.User",
            "sales.user_cache",
            "sales.user_totals",
            "public.users",
            "sales.orders/user_id bigint",
            "sales.user_totals/user_id bigint",
            "public.logs/user_note text",
            "sales.add_user()",
            "public.find_user(integer)",
            "public.find_user(name text, n integer)",
        ]
    );
    // `%`와 `_`는 글자 그대로다.
    assert_eq!(
        names(conn, "%_", 100).await,
        ["sales.orders/100%_done integer"]
    );
    assert_eq!(names(conn, "0_", 100).await, [""; 0]);
    assert_eq!(names(conn, "' OR 1=1 --", 100).await, [""; 0]);
    assert_eq!(
        names(conn, "사용자", 100).await,
        ["Mixed Case.User/사용자 이름 text"]
    );
    // 많으면 더 맞는 것부터 준다.
    assert_eq!(names(conn, "USER", 1).await, ["Mixed Case.User"]);
    for text in ["user", "a", "E", "_"] {
        assert!(agrees_with_tree(conn, text).await > 0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn finding_names_can_be_cancelled() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();
    // 조회가 pg_proc을 읽으려다 잠금을 기다리게 한다.
    observer
        .batch_execute("BEGIN; LOCK TABLE pg_catalog.pg_proc IN ACCESS EXCLUSIVE MODE;")
        .await
        .expect("pg_proc을 잠글 수 있어야 한다");

    let canceller = async {
        wait_until(
            &observer,
            pid,
            |a| a.and_then(|a| a.wait_event.as_deref()) == Some("relation"),
            Duration::from_secs(5),
        )
        .await
        .expect("조회가 잠금을 기다려야 한다");
        let start = Instant::now();
        cancel.cancel().await.expect("취소 요청을 보내야 한다");
        start
    };
    let query = NameQuery {
        text: "x",
        limit: 10,
    };
    let (result, start) = tokio::join!(conn.find_names(query), canceller);

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    assert!(start.elapsed() < CANCEL_LIMIT, "{:?}", start.elapsed());
    observer.batch_execute("ROLLBACK").await.unwrap();
    cancel.reset();
    assert_eq!(names(&mut *conn, "zzz", 10).await, [""; 0]);
}
