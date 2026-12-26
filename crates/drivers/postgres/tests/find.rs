//! 서버 전체에서 이름과 값 찾기(#168).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/find.rs"]
#[allow(dead_code, reason = "시간은 다른 시험이 잰다")]
mod find;

use std::time::{Duration, Instant};

use common::{backend_pid, connect, observer, start_postgres, wait_until};
use dadb_core::{NameQuery, QueryError, SqlDialect};
use find::{agrees_with_tree, names, odd_texts_are_accepted, value_times, values};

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

const VALUES: &str = r#"
CREATE SCHEMA "My App";
CREATE TABLE "My App"."Order" (
    id bigint PRIMARY KEY, "사용자 이름" text, "select" varchar(20), price numeric(12,2), rate float8,
    born date, done bool, raw bytea
);
INSERT INTO "My App"."Order" VALUES
    (7, 'Kim 100%_done', 'it''s', 7.50, 7, '2026-12-27', true, 'kim'),
    (8, 'back\slash "quoted"', 'KIM', 8, 0.1, NULL, false, NULL),
    (17, NULL, NULL, NULL, NULL, NULL, NULL, NULL);
CREATE TABLE many (id int, memo text);
INSERT INTO many SELECT n, 'memo ' || n FROM generate_series(1, 1000) n;
CREATE TABLE numbers (id int, n numeric);
CREATE TYPE mood AS ENUM ('sad', 'happy');
CREATE DOMAIN email AS text;
CREATE TYPE pair AS (a int, b text);
CREATE TABLE kinds (
    c_char char(5), c_name name, c_quoted "char", c_enum mood, c_domain email, c_json json, c_jsonb jsonb,
    c_uuid uuid, c_inet inet, c_cidr cidr, c_mac macaddr, c_text_array text[], c_int_array int[], c_range int4range,
    c_pair pair, c_xml xml, c_point point, c_tsvector tsvector, c_bit bit(4), c_money money, c_oid oid,
    c_real real, c_small smallint, c_time time, c_timestamp timestamp, c_zoned timestamptz, c_zones timestamptz[],
    c_interval interval
);
INSERT INTO kinds VALUES (
    'ab', 'ab', 'a', 'happy', 'ab@example.com', '{"k": "ab"}', '{"k": "ab"}',
    '0b0e0f00-0000-0000-0000-0000000000ab', '10.0.0.1', '10.0.0.0/8', '08:00:2b:01:02:ab', '{ab,cd}', '{7,8}', '[7,9)',
    '(7,ab)', '<a>ab</a>', '(7,8)', 'ab', B'1010', 7, 7,
    0.1, 7, '10:00', '2026-12-27 10:00', '2026-12-27 10:00+00', '{2026-12-27 10:00+00}', '7 days'
);
CREATE VIEW order_names AS SELECT "사용자 이름" AS name FROM "My App"."Order";
"#;

#[tokio::test(flavor = "multi_thread")]
async fn values_are_found_in_tables() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    observer.batch_execute(VALUES).await.unwrap();
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    let dialect = SqlDialect::Postgres;
    let order = ("My App", "Order");

    // 글자 열에는 든 것, 숫자 열에는 같은 것. `7`은 `17`과 같지 않다. 날짜와 바이너리는 보지 않는다.
    for (text, expected) in [
        ("kim", "2: 사용자 이름, select"),
        ("7", "1: id, rate"),
        ("7.5", "1: price"),
        ("0.1", "1: rate"),
        ("100%_", "1: 사용자 이름"),
        ("0_d", "0: "),
        ("it's", "1: select"),
        ("k\\s", "1: 사용자 이름"),
        ("\"quoted\"", "1: 사용자 이름"),
        ("2026", "0: "),
        ("' OR 1=1 --", "0: "),
    ] {
        assert_eq!(values(conn, order, text, dialect).await, expected, "{text}");
    }
    assert_eq!(
        values(conn, ("public", "order_names"), "kim", dialect).await,
        "1: name"
    );
    // 100행에서 멈춘다.
    let many = ("public", "many");
    assert_eq!(values(conn, many, "memo", dialect).await, "100+: memo");
    assert_eq!(values(conn, many, "999", dialect).await, "1: id, memo");
    let numbers = ("public", "numbers");
    assert_eq!(values(conn, numbers, "kim", dialect).await, "-");

    let kinds = ("public", "kinds");
    assert_eq!(
        values(conn, kinds, "ab", dialect).await,
        "1: c_char, c_name, c_domain, c_json, c_jsonb, c_uuid, c_mac, c_text_array, c_pair, c_xml, c_tsvector"
    );
    assert_eq!(values(conn, kinds, "happy", dialect).await, "1: c_enum");
    odd_texts_are_accepted(conn, kinds, dialect).await;
    odd_texts_are_accepted(conn, order, dialect).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "측정용(#168): 100만 행에서 값 찾기(release로 돌린다)"]
async fn value_search_time() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    for sql in [
        "CREATE TABLE big AS SELECT n AS id, 'name ' || n AS name, repeat('memo ', 20) AS memo, n * 1.5 AS amount \
         FROM generate_series(1, 1000000) n",
        "VACUUM ANALYZE big",
    ] {
        observer.batch_execute(sql).await.unwrap();
    }
    let mut conn = connect(&config).await;
    let times = value_times(
        conn.as_mut(),
        ("public", "big"),
        ("없는 값", "memo"),
        SqlDialect::Postgres,
    );
    println!("{}", times.await);
}
