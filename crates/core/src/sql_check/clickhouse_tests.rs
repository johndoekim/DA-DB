//! ClickHouse 문장의 나누기와 판별(#185).

use super::RiskKind::{DeleteWithoutWhere, Drop, DropColumn, Truncate, UpdateWithoutWhere};
use super::{
    RiskKind, SqlDialect, begins_implicitly, changes_session, find_risks, is_commit,
    is_read_only_sql, lifts_read_only, mask_secrets, split_statements,
};

const CH: SqlDialect = SqlDialect::ClickHouse;

fn risks(sql: &str) -> Vec<(RiskKind, Option<String>)> {
    find_risks(sql, CH)
        .into_iter()
        .map(|risk| (risk.kind, risk.target))
        .collect()
}

fn check(sql: &str, kind: RiskKind, target: &str) {
    assert_eq!(risks(sql), [(kind, Some(target.to_owned()))], "{sql}");
}

#[test]
fn statements_split_only_at_semicolons() {
    let sql = "SELECT 'a;b' /* ; /* ; */ ; */;\n\nINSERT INTO t VALUES (1), (2); // x;\nFROM t";
    let texts: Vec<&str> = split_statements(sql, CH)
        .into_iter()
        .map(|range| &sql[range])
        .collect();
    assert_eq!(
        texts,
        ["SELECT 'a;b'", "INSERT INTO t VALUES (1), (2)", "FROM t"]
    );
}

/// 지우고 고치는 문장에는 `WHERE`가 꼭 있어야 해서, 모든 행을 바꾸는 문장은 늘 참인 조건을 쓴다.
#[test]
fn conditions_that_always_hold_need_confirmation() {
    for condition in [
        "1", "true", "TRUE", "1 = 1", "1=1", "1 == 1", "(1)", "((true))",
    ] {
        check(
            &format!("DELETE FROM shop.orders WHERE {condition}"),
            DeleteWithoutWhere,
            "shop.orders",
        );
        check(
            &format!("ALTER TABLE orders DELETE WHERE {condition} SETTINGS mutations_sync = 1"),
            DeleteWithoutWhere,
            "orders",
        );
        check(
            &format!("ALTER TABLE orders UPDATE a = 1, comment = 'x' WHERE {condition}"),
            UpdateWithoutWhere,
            "orders",
        );
        check(
            &format!("UPDATE orders SET a = 1 WHERE {condition}"),
            UpdateWithoutWhere,
            "orders",
        );
    }
    for sql in [
        "DELETE FROM orders WHERE id = 1",
        "DELETE FROM orders WHERE 0",
        "DELETE FROM orders WHERE (1) AND (id = 2)",
        "ALTER TABLE orders DELETE WHERE id IN [1, 2]",
        "ALTER TABLE orders UPDATE a = 1, drop = 2 WHERE id = 1",
        "ALTER TABLE orders DELETE IN PARTITION '2026' WHERE id = 1",
    ] {
        assert_eq!(risks(sql), [], "{sql}");
    }
}

#[test]
fn drops_and_truncates_need_confirmation() {
    for (sql, kind, target) in [
        ("DROP TABLE IF EXISTS shop.orders SYNC", Drop, "shop.orders"),
        ("DROP TABLE IF EMPTY orders", Drop, "orders"),
        ("DROP TEMPORARY TABLE t", Drop, "t"),
        ("DROP DICTIONARY `d 1`", Drop, "`d 1`"),
        ("DROP DATABASE shop ON CLUSTER c", Drop, "shop"),
        ("DROP ROW POLICY p ON t", Drop, "p"),
        ("DROP NAMED COLLECTION nc", Drop, "nc"),
        ("TRUNCATE TABLE orders", Truncate, "orders"),
        ("TRUNCATE orders", Truncate, "orders"),
        ("TRUNCATE DATABASE shop", Truncate, "shop"),
        ("TRUNCATE ALL TABLES FROM shop", Truncate, "shop"),
        ("ALTER TABLE t DROP COLUMN IF EXISTS a", DropColumn, "t"),
        (
            "ALTER TABLE t ADD COLUMN b Int8, DROP COLUMN a",
            DropColumn,
            "t",
        ),
        (
            "ALTER TABLE t (ADD COLUMN b Int8), (DROP COLUMN a)",
            DropColumn,
            "t",
        ),
        (
            "ALTER TABLE t CLEAR COLUMN a IN PARTITION 1",
            DropColumn,
            "t",
        ),
        (
            "ALTER TABLE t ON CLUSTER c DROP PARTITION '2026'",
            Drop,
            "t",
        ),
        ("ALTER TABLE t DROP DETACHED PARTITION ALL", Drop, "t"),
        ("ALTER TABLE t DROP PART 'all_1_1_0'", Drop, "t"),
        (
            "CREATE TABLE a (x Int8) ENGINE = Memory PARALLEL WITH DROP TABLE b",
            Drop,
            "b",
        ),
    ] {
        check(sql, kind, target);
    }
    for sql in [
        "ALTER TABLE t DROP INDEX i, DROP CONSTRAINT c, DROP PROJECTION p",
        "ALTER TABLE t MODIFY COLUMN a String",
        "DETACH TABLE t",
        "INSERT INTO t SELECT 'DROP TABLE t'",
        "OPTIMIZE TABLE t FINAL",
        "EXPLAIN SELECT 1",
    ] {
        assert_eq!(risks(sql), [], "{sql}");
    }
}

#[test]
fn risks_point_at_the_command() {
    let sql = "ALTER TABLE t ADD COLUMN b Int8, DELETE WHERE 1";
    let risk = &find_risks(sql, CH)[0];
    assert_eq!(&sql[risk.at..risk.at + 6], "DELETE");
}

#[test]
fn reads_are_known_in_their_own_forms() {
    for sql in [
        "",
        "SELECT 1",
        "FROM t",
        "FROM t SELECT a WHERE a > 1",
        "WITH 1 AS x SELECT x",
        "WITH 1 AS x FROM t SELECT x",
        "WITH (SELECT max(id) FROM t) AS last, 2 AS insert SELECT last",
        "WITH insert AS (SELECT 1) SELECT * FROM insert",
        "(SELECT 1) UNION ALL (SELECT 2)",
        "SELECT 1 FORMAT JSON",
        "SHOW TABLES",
        "DESCRIBE TABLE t",
        "DESC t",
        "EXISTS TABLE t",
        "CHECK TABLE t",
        "EXPLAIN SELECT 1",
        "EXPLAIN PLAN indexes = 1, actions = 1 SELECT 1",
        "EXPLAIN PIPELINE graph = 1 INSERT INTO t SELECT 1",
        "EXPLAIN QUERY TREE SELECT 1",
        "EXPLAIN ANALYZE SELECT 1",
    ] {
        assert!(is_read_only_sql(sql, CH), "{sql}");
    }
    for sql in [
        "INSERT INTO t SELECT 1",
        "WITH 1 AS x INSERT INTO t SELECT x",
        "EXPLAIN ANALYZE INSERT INTO t SELECT 1",
        "SELECT 1 INTO OUTFILE 'a.csv'",
        "SYSTEM RELOAD CONFIG",
        "KILL QUERY WHERE 1",
        "OPTIMIZE TABLE t",
        "SET max_threads = 1",
        "VALUES (1)",
    ] {
        assert!(!is_read_only_sql(sql, CH), "{sql}");
    }
}

/// 서버가 요청마다 읽기 전용을 걸어 SQL로 풀 수 없고, 묶어 되돌리는 트랜잭션이 없다.
#[test]
fn there_is_no_transaction_and_no_way_around_read_only() {
    for sql in [
        "SET readonly = 0",
        "SELECT 1 SETTINGS readonly = 0",
        "SET transaction_read_only = 0",
        "BEGIN READ WRITE",
    ] {
        assert!(!lifts_read_only(sql, CH), "{sql}");
        assert!(!begins_implicitly(sql, CH), "{sql}");
    }
    assert!(!CH.has_transactions());
    assert!(!is_commit("END", CH));
}

#[test]
fn settings_and_temporary_tables_stay_in_the_session() {
    for sql in [
        "SET max_threads = 1",
        "USE shop",
        "CREATE TEMPORARY TABLE t (a Int8)",
    ] {
        assert!(changes_session(sql, CH), "{sql}");
    }
    for sql in [
        "SELECT 1 SETTINGS max_threads = 1",
        "INSERT INTO t VALUES (1)",
    ] {
        assert!(!changes_session(sql, CH), "{sql}");
    }
}

#[test]
fn passwords_are_masked() {
    for sql in [
        "CREATE USER u IDENTIFIED WITH sha256_password BY 'hunter2'",
        "CREATE USER u IDENTIFIED BY 'hunter2'",
        "SELECT * FROM remote('h:9000', 'db', 't', 'u', 'hunter2')",
        "CREATE TABLE t (a Int8) ENGINE = MySQL('h:3306', 'db', 't', 'u', 'hunter2')",
        "INSERT INTO FUNCTION s3('https://b/f.csv', 'key', 'hunter2') SELECT 1",
        "CREATE DICTIONARY d (id UInt64) PRIMARY KEY id SOURCE(MYSQL(USER 'u' PASSWORD 'hunter2'))",
        "CREATE NAMED COLLECTION c AS user = 'u', password = 'hunter2'",
    ] {
        let masked = mask_secrets(sql, CH);
        assert!(!masked.contains("hunter2"), "{masked}");
    }
    for sql in [
        "SELECT * FROM mysql.users WHERE name = 'kim'",
        "SELECT s3 FROM t WHERE name = 'kim'",
    ] {
        assert_eq!(mask_secrets(sql, CH), sql);
    }
}
