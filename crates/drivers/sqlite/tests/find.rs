//! 서버 전체에서 이름 찾기(#168).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/find.rs"]
#[allow(dead_code, reason = "시간은 다른 시험이 잰다")]
mod find;

use common::{Db, command, connect};
use find::{agrees_with_tree, names};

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
