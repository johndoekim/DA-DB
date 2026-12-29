//! 연 파일 전체에서 이름과 값 찾기(#168).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/find.rs"]
#[allow(dead_code, reason = "시간은 다른 시험이 잰다")]
mod find;
#[allow(dead_code, reason = "드라이버마다 쓰는 도우미가 다르다")]
#[path = "../../../core/tests/common/server_filter.rs"]
mod server_filter;

use dadb_core::{FixedOffset, SqlDialect};

use common::{Db, connect, run_all};
use find::{agrees_with_tree, names, odd_texts_are_accepted, value_times, values};

const DIALECT: SqlDialect = SqlDialect::DuckDb;

#[tokio::test]
async fn names_are_found_everywhere() {
    let db = Db::new(
        "CREATE TABLE users(id INTEGER PRIMARY KEY, email VARCHAR);
         CREATE SCHEMA far;
         CREATE TABLE far.orders(id INTEGER, user_id INTEGER, \"100%_done\" INTEGER);
         CREATE TABLE \"User it's\"(\"사용자 이름\" VARCHAR);
         CREATE VIEW user_totals AS SELECT user_id FROM far.orders;
         CREATE MACRO far.user_count() AS 1;
         CREATE SEQUENCE user_ids;
         CREATE INDEX by_user ON far.orders(user_id);
         CREATE TEMP TABLE user_hidden(a INTEGER)",
    )
    .await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let found = names(conn, "user", 100).await;
    for expected in [
        "main.User it's",
        "main.users",
        "main.user_totals",
        "far.orders/user_id INTEGER",
        "main.user_totals/user_id INTEGER",
    ] {
        assert!(
            found.iter().any(|name| name == expected),
            "{expected}: {found:?}"
        );
    }
    assert!(
        !found.iter().any(|name| name.contains("hidden")),
        "{found:?}"
    );
    assert_eq!(
        names(conn, "%_", 100).await,
        ["far.orders/100%_done INTEGER"]
    );
    assert_eq!(names(conn, "' OR 1=1 --", 100).await, [""; 0]);
    assert_eq!(
        names(conn, "사용자", 100).await,
        ["main.User it's/사용자 이름 VARCHAR"]
    );
    assert_eq!(names(conn, "ORDERS", 1).await, ["far.orders"]);
    for text in ["user", "a", "E", "_"] {
        assert!(agrees_with_tree(conn, text).await > 0);
    }
}

#[tokio::test]
async fn values_are_found_in_tables() {
    let db = Db::new(
        "CREATE TABLE \"My Order\"(id INTEGER PRIMARY KEY, \"사용자 이름\" VARCHAR, \"select\" VARCHAR,
             price DECIMAL(12,2), rate DOUBLE, born DATE, raw BLOB);
         INSERT INTO \"My Order\" VALUES
             (7, 'Kim 100%_done', 'it''s', 7.50, 7, '2026-12-27', '\\x6B'::BLOB),
             (8, 'back\\slash \"quoted\"', 'KIM', 8, 0.1, NULL, NULL),
             (17, NULL, NULL, NULL, NULL, NULL, NULL);
         CREATE TABLE many AS SELECT i AS id, 'memo ' || i AS memo FROM range(1, 1001) t(i);
         CREATE TABLE numbers(id INTEGER, n DOUBLE)",
    )
    .await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let order = ("main", "My Order");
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
        ("' OR 1=1 --", "0: "),
    ] {
        assert_eq!(values(conn, order, text, DIALECT).await, expected, "{text}");
    }
    let many = ("main", "many");
    assert_eq!(values(conn, many, "memo", DIALECT).await, "100+: memo");
    assert_eq!(values(conn, many, "999", DIALECT).await, "1: id, memo");
    assert_eq!(values(conn, ("main", "numbers"), "kim", DIALECT).await, "-");
    odd_texts_are_accepted(conn, order, DIALECT).await;
}

/// 엔진에 건 필터(#159)가 앱 안의 필터와 같은 행을 고른다.
#[tokio::test]
async fn server_filter_matches_app_filter() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    run_all(
        conn,
        r#"SET TimeZone = 'UTC';
        CREATE TABLE f(id INTEGER, "이름" VARCHAR, "order" VARCHAR, r FLOAT, d DOUBLE, n DECIMAL(10,2),
            big UBIGINT, huge HUGEINT, flag BOOLEAN, day DATE, "at" TIMESTAMP, tz TIMESTAMPTZ, tm TIME, u UUID,
            kind ENUM('a', 'b'), tags VARCHAR[], pair STRUCT(a INTEGER, b VARCHAR), raw BLOB, iv INTERVAL, nc VARCHAR COLLATE nocase);
        INSERT INTO f VALUES
          (1, 'apple', 'ab', 0.1, 0.1, 1.50, 18446744073709551615, -5, true, '2026-12-25',
           '2026-12-25 23:59:59', '2026-12-25 23:59:59+00', '09:30:00', '61f0c404-5cb3-11e7-907b-a6006ad3dba0',
           'a', ['x', 'it''s'], {'a': 1, 'b': 'a'}, '\x00\xff'::BLOB, INTERVAL '1 day', 'Kim'),
          (2, 'it''s 50%_ \ "x"', 'b', 2.5, 1e20, 2, 5, 170141183460469231731687303715884105727,
           false, '2026-12-26', '2026-12-26 00:00:00', '2026-12-26 00:00:00+00', '00:00:00',
           '00000000-0000-0000-0000-000000000001', 'b', [], {'a': 2, 'b': 'b'}, ''::BLOB, INTERVAL '2 months', 'kim'),
          (3, '김철수', '', 16777216, -2.5, -3.25, 0, 0, NULL, '1900-01-01',
           '2027-01-01 12:34:56.789', '1970-01-01 00:00:00+00', '23:59:59.123456',
           'ffffffff-ffff-ffff-ffff-ffffffffffff', 'a', [''], {'a': 0, 'b': ''}, NULL, NULL, ''),
          (4, NULL, 'Ab', 0, NULL, NULL, 1, 1, NULL, '9999-12-31', NULL, NULL, NULL,
           '00000000-0000-0000-0000-000000000000', NULL, NULL, NULL, 'z'::BLOB, INTERVAL '-13 months -1 day', NULL)"#,
    )
    .await;
    let (differing, refused) =
        server_filter::differences(conn, DIALECT, "SELECT * FROM f", &FixedOffset::UTC).await;
    // `COLLATE nocase`인 열은 엔진이 대소문자를 가리지 않는다. 앱은 이런 조건을 DB의 규칙으로 걸었다고 알린다.
    let (collated, others): (Vec<String>, Vec<String>) = differing
        .into_iter()
        .partition(|condition| condition.starts_with("nc "));
    assert!(
        server_filter::conditions(&collated).contains(&"nc Equal Kim"),
        "{collated:#?}"
    );
    assert_eq!(server_filter::conditions(&others), [""; 0], "{others:#?}");
    // 엔진은 세션의 시간대로 쓰고 화면은 PC의 시간대로 보인다. 글로 찾는 조건은 옮기지 않는다.
    assert_eq!(refused, ["tz"]);
}

#[tokio::test]
#[ignore = "측정용(#168): 100만 행에서 값 찾기(release로 돌린다)"]
async fn value_search_time() {
    let db = Db::new(
        "CREATE TABLE big AS SELECT i AS id, 'name ' || i AS name,
             'memo memo memo memo memo memo memo memo memo memo' AS memo, i * 1.5 AS amount
         FROM range(1000000) t(i)",
    )
    .await;
    let mut conn = connect(&db.config()).await;
    let times = value_times(conn.as_mut(), ("main", "big"), ("없는 값", "memo"), DIALECT);
    println!("{}", times.await);
}
