//! 서버 전체에서 이름과 값 찾기(#168).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/find.rs"]
#[allow(dead_code, reason = "시간은 다른 시험이 잰다")]
mod find;

use common::{Db, command, connect};
use dadb_core::SqlDialect;
use find::{agrees_with_tree, names, odd_texts_are_accepted, value_times, values};

#[tokio::test]
async fn names_are_found_everywhere() {
    let db = Db::new(
        "CREATE TABLE users(id INTEGER PRIMARY KEY, email VARCHAR(40));
         CREATE TABLE orders(id INT, user_id INT, \"100%_done\" INT,
             half INT GENERATED ALWAYS AS (user_id / 2));
         CREATE TABLE \"User it's\"(\"사용자 이름\" TEXT);
         CREATE VIEW user_totals AS SELECT user_id FROM orders;
         CREATE TABLE gone(user_gone INT);
         CREATE VIEW broken_user AS SELECT user_gone FROM gone;
         DROP TABLE gone;",
    );
    let other = Db::new("CREATE TABLE user_other(user_x REAL);");
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let path = other.path.to_string_lossy().replace('\'', "''");
    command(conn, &format!("ATTACH '{path}' AS other")).await;

    // 붙인 파일의 것도 찾는다. 깨진 뷰는 열을 읽지 못해 이름만 찾는다.
    assert_eq!(
        names(conn, "user", 100).await,
        [
            "main.User it's",
            "other.user_other",
            "main.user_totals",
            "main.users",
            "main.orders/user_id INT",
            "main.user_totals/user_id INT",
            "other.user_other/user_x REAL",
            "main.broken_user",
        ]
    );
    assert_eq!(names(conn, "%_", 100).await, ["main.orders/100%_done INT"]);
    assert_eq!(names(conn, "0_", 100).await, [""; 0]);
    assert_eq!(names(conn, "half", 100).await, ["main.orders/half INT"]);
    assert_eq!(names(conn, "' OR 1=1 --", 100).await, [""; 0]);
    assert_eq!(
        names(conn, "사용자", 100).await,
        ["main.User it's/사용자 이름 TEXT"]
    );
    assert_eq!(names(conn, "ORDERS", 1).await, ["main.orders"]);
    for text in ["user", "a", "E", "_"] {
        assert!(agrees_with_tree(conn, text).await > 0);
    }
}

#[tokio::test]
async fn values_are_found_in_tables() {
    let db = Db::new(
        "CREATE TABLE \"My Order\"(id INTEGER PRIMARY KEY, \"사용자 이름\" TEXT, \"select\" VARCHAR(20),
             price DECIMAL(12,2), rate REAL, born DATE, raw BLOB, loose);
         INSERT INTO \"My Order\" VALUES
             (7, 'Kim 100%_done', 'it''s', 7.50, 7, '2026-12-27', x'6B696D', 'kim'),
             (8, 'back\\slash \"quoted\"', 'KIM', 8, 0.1, NULL, NULL, 42),
             (17, NULL, NULL, NULL, NULL, NULL, NULL, NULL);
         CREATE TABLE many(id INT, memo TEXT);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000)
             INSERT INTO many SELECT i, 'memo ' || i FROM n;
         CREATE TABLE numbers(id INT, n REAL);",
    );
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let dialect = SqlDialect::Sqlite;
    let order = ("main", "My Order");

    // 날짜와 `DECIMAL`, 타입을 적지 않은 열(`loose`)은 글자로 본다.
    for (text, expected) in [
        ("kim", "2: 사용자 이름, select, loose"),
        ("7", "1: id, price, rate, born"),
        ("7.5", "1: price"),
        ("0.1", "1: rate"),
        ("42", "1: loose"),
        ("2026", "1: born"),
        ("100%_", "1: 사용자 이름"),
        ("0_d", "0: "),
        ("it's", "1: select"),
        ("k\\s", "1: 사용자 이름"),
        ("\"quoted\"", "1: 사용자 이름"),
        ("' OR 1=1 --", "0: "),
    ] {
        assert_eq!(values(conn, order, text, dialect).await, expected, "{text}");
    }
    let many = ("main", "many");
    assert_eq!(values(conn, many, "memo", dialect).await, "100+: memo");
    assert_eq!(values(conn, many, "999", dialect).await, "1: id, memo");
    assert_eq!(values(conn, ("main", "numbers"), "kim", dialect).await, "-");
    odd_texts_are_accepted(conn, order, dialect).await;
}

#[tokio::test]
#[ignore = "측정용(#168): 100만 행에서 값 찾기(release로 돌린다)"]
async fn value_search_time() {
    let db = Db::new(
        "CREATE TABLE big(id INTEGER PRIMARY KEY, name TEXT, memo TEXT, amount REAL);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000000)
             INSERT INTO big SELECT i, 'name ' || i, 'memo memo memo memo memo memo memo memo memo memo', i * 1.5 FROM n;",
    );
    let mut conn = connect(&db.config()).await;
    let times = value_times(
        conn.as_mut(),
        ("main", "big"),
        ("없는 값", "memo"),
        SqlDialect::Sqlite,
    );
    println!("{}", times.await);
}
