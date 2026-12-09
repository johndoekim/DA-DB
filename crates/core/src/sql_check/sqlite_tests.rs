//! SQLite 방언의 판정 표 테스트. 기대값은 모두 손으로 적은 값이다.

use super::{
    RiskKind, SqlDialect, client_copy, find_risks, is_commit, is_read_only_sql, lifts_read_only,
    split_statements, statements_to_run,
};

const LITE: SqlDialect = SqlDialect::Sqlite;

#[test]
fn commit_statements() {
    for sql in ["COMMIT", "END", "END TRANSACTION", "commit transaction"] {
        assert!(is_commit(sql, LITE), "{sql}");
    }
    for sql in ["ROLLBACK", "[COMMIT]", "BEGIN"] {
        assert!(!is_commit(sql, LITE), "{sql}");
    }
}

fn kinds(sql: &str) -> Vec<RiskKind> {
    find_risks(sql, LITE)
        .into_iter()
        .map(|risk| risk.kind)
        .collect()
}

fn statements(sql: &str) -> Vec<&str> {
    split_statements(sql, LITE)
        .into_iter()
        .map(|range| &sql[range])
        .collect()
}

#[test]
fn quoted_names_hide_semicolons() {
    let first = r#"SELECT "a;b", `c;d`, [e;f], "g"";h", `i``;j`"#;
    let sql = format!("{first}; SELECT 2");

    assert_eq!(statements(&sql), [first, "SELECT 2"]);
    assert_eq!(kinds(r#"SELECT "DROP TABLE t", [DELETE FROM t]"#), []);
}

#[test]
fn brackets_have_no_escape() {
    assert_eq!(statements("SELECT [a]]; SELECT 2").len(), 2);
}

#[test]
fn backslash_is_not_an_escape() {
    assert_eq!(
        statements(r"SELECT 'a\'; SELECT 'b'';c'"),
        [r"SELECT 'a\'", "SELECT 'b'';c'"]
    );
}

#[test]
fn blob_literal_is_one_token() {
    assert_eq!(kinds("DELETE FROM t WHERE a = x'00'"), []);
    assert_eq!(statements("SELECT x'3b', X'3B'; SELECT 2").len(), 2);
}

#[test]
fn line_comment_ends_only_at_line_feed() {
    assert_eq!(
        statements("SELECT 1 -- x;\n; SELECT 2"),
        ["SELECT 1", "SELECT 2"]
    );
    assert_eq!(statements("SELECT 1--1;\n; SELECT 2").len(), 2);
    let carriage_return = "SELECT 1 --x\rDROP TABLE t";
    assert_eq!(statements(carriage_return), ["SELECT 1"]);
    assert_eq!(kinds(carriage_return), []);
}

#[test]
fn block_comments_do_not_nest() {
    assert_eq!(statements("/* a /* b */ ; SELECT 2"), ["SELECT 2"]);
    assert_eq!(kinds("/* a /* b */ DROP TABLE t /* c"), [RiskKind::Drop]);
}

#[test]
fn bom_is_space() {
    assert_eq!(
        kinds("\u{feff}DELETE FROM t"),
        [RiskKind::DeleteWithoutWhere]
    );
    assert!(is_read_only_sql("\u{feff}SELECT 1", LITE));
}

#[test]
fn trigger_body_is_one_statement() {
    let trigger = "CREATE TEMP TRIGGER IF NOT EXISTS g AFTER INSERT ON t \
         WHEN new.a > (SELECT 1) BEGIN \
         UPDATE t SET a = CASE WHEN 1 THEN 2 END; DELETE FROM u; END";
    for create in [
        trigger.to_owned(),
        trigger.replace("TEMP ", ""),
        trigger.replace("TEMP ", "TEMPORARY "),
        format!("EXPLAIN {trigger}"),
        format!("EXPLAIN QUERY PLAN {trigger}"),
    ] {
        let sql = format!("{create}; SELECT 2");
        assert_eq!(statements(&sql), [create.as_str(), "SELECT 2"]);
        assert_eq!(kinds(&sql), [], "{create}");
    }
}

#[test]
fn cursor_inside_trigger_body_picks_the_whole_trigger() {
    let sql = "CREATE TRIGGER g AFTER INSERT ON t BEGIN DELETE FROM u; END; SELECT 2";
    let cursor = sql.find("DELETE").unwrap();

    let picked = statements_to_run(sql, cursor..cursor, LITE);

    assert_eq!(picked.len(), 1);
    assert!(sql[picked[0].clone()].ends_with("; END"));
}

#[test]
fn begin_transaction_is_not_a_body() {
    assert_eq!(
        statements("BEGIN; UPDATE t SET a = 1 WHERE b = 1; END"),
        ["BEGIN", "UPDATE t SET a = 1 WHERE b = 1", "END"]
    );
    assert_eq!(statements("CREATE TABLE t(a); BEGIN; COMMIT").len(), 3);
    // 본문이 없는 잘못된 트리거가 뒤 문장을 삼키지 않는다.
    assert_eq!(statements("CREATE TRIGGER g; SELECT 2").len(), 2);
}

#[test]
fn risky_statements() {
    use RiskKind::{DeleteWithoutWhere, Drop, DropColumn, UpdateWithoutWhere};
    let cases: [(&str, &[RiskKind]); 25] = [
        ("UPDATE t SET a = 1", &[UpdateWithoutWhere]),
        ("UPDATE OR REPLACE t SET a = 1", &[UpdateWithoutWhere]),
        ("UPDATE t SET a = (SELECT 1 WHERE 1)", &[UpdateWithoutWhere]),
        ("UPDATE t SET a = 1 FROM u WHERE u.id = t.id", &[]),
        ("DELETE FROM main.t", &[DeleteWithoutWhere]),
        ("DELETE FROM t RETURNING *", &[DeleteWithoutWhere]),
        ("WITH x AS (SELECT 1) DELETE FROM t", &[DeleteWithoutWhere]),
        ("DELETE FROM t WHERE a = 1", &[]),
        ("DELETE FROM t INDEXED BY i WHERE a = 1", &[]),
        ("DROP TABLE IF EXISTS t", &[Drop]),
        ("DROP INDEX i", &[Drop]),
        ("DROP TRIGGER g", &[Drop]),
        ("DROP VIEW v", &[Drop]),
        ("ALTER TABLE t DROP c", &[DropColumn]),
        ("ALTER TABLE t DROP COLUMN [a b]", &[DropColumn]),
        ("ALTER TABLE t DROP identity", &[DropColumn]),
        ("ALTER TABLE t DROP \"constraint\"", &[DropColumn]),
        ("ALTER TABLE t DROP CONSTRAINT c", &[]),
        ("ALTER TABLE t ALTER COLUMN c DROP NOT NULL", &[]),
        ("ALTER TABLE t ADD COLUMN c", &[]),
        ("EXPLAIN DELETE FROM t", &[]),
        ("EXPLAIN QUERY PLAN DELETE FROM t", &[]),
        ("EXPLAIN ANALYZE t", &[]),
        ("REPLACE INTO t VALUES (1)", &[]),
        ("SELECT replace('a', 'b', 'c')", &[]),
    ];
    for (sql, expected) in cases {
        assert_eq!(kinds(sql), expected, "{sql}");
    }
}

#[test]
fn risk_targets_skip_conflict_clause() {
    let target = |sql| find_risks(sql, LITE)[0].target.clone();

    assert_eq!(
        target("UPDATE OR IGNORE main.[my t] SET a = 1").as_deref(),
        Some("main.[my t]")
    );
    assert_eq!(target("UPDATE t SET a = 1").as_deref(), Some("t"));
    assert_eq!(target("DELETE FROM \"t\"").as_deref(), Some("\"t\""));
}

#[test]
fn read_statements() {
    for sql in [
        "SELECT 1",
        "VALUES (1)",
        "WITH x AS (SELECT 1) SELECT * FROM x",
        "EXPLAIN SELECT 1",
        "EXPLAIN QUERY PLAN DELETE FROM t",
        "PRAGMA journal_mode",
        "PRAGMA main.user_version;",
        "pragma main.table_info(t)",
        "PRAGMA foreign_key_list('t')",
        "PRAGMA integrity_check",
        "PRAGMA quick_check(10)",
    ] {
        assert!(is_read_only_sql(sql, LITE), "{sql}");
    }
    for sql in [
        "PRAGMA journal_mode = WAL",
        "PRAGMA journal_mode(WAL)",
        "PRAGMA main.user_version = 3",
        "PRAGMA optimize",
        "PRAGMA main.wal_checkpoint",
        "PRAGMA incremental_vacuum",
        "REPLACE INTO t VALUES (1)",
        "INSERT INTO t VALUES (1) RETURNING a",
        "WITH x AS (SELECT 1) DELETE FROM t",
        "VACUUM",
        "ATTACH 'x' AS y",
        "BEGIN",
        "ANALYZE",
    ] {
        assert!(!is_read_only_sql(sql, LITE), "{sql}");
    }
}

#[test]
fn nothing_lifts_read_only() {
    for sql in [
        "PRAGMA query_only = OFF",
        "PRAGMA writable_schema = ON",
        "BEGIN",
        "SELECT 'transaction_read_only'",
        "SELECT read write FROM t",
    ] {
        assert!(!lifts_read_only(sql, LITE), "{sql}");
    }
}

#[test]
fn no_client_copy() {
    assert_eq!(client_copy("COPY t FROM STDIN", LITE), None);
}

/// SQLite 문법은 이름 자리에 작은따옴표 문자열을 받는다.
#[test]
fn string_column_name_is_a_column_drop() {
    assert_eq!(kinds("ALTER TABLE t DROP 'c'"), [RiskKind::DropColumn]);
    assert_eq!(
        kinds("ALTER TABLE t DROP COLUMN 'c'"),
        [RiskKind::DropColumn]
    );
}

/// `PRAGMA` 이름은 따옴표로도 쓸 수 있다.
#[test]
fn quoted_pragma_name_is_not_read() {
    for sql in [
        "PRAGMA \"optimize\"",
        "PRAGMA [wal_checkpoint]",
        "PRAGMA 'incremental_vacuum'",
        "PRAGMA main.\"optimize\"",
    ] {
        assert!(!is_read_only_sql(sql, LITE), "{sql}");
    }
}

/// 문장을 여는 낱말과 이름이 같은 CTE가 본문 문장을 가리지 않는다.
#[test]
fn cte_named_like_a_statement_does_not_hide_the_main_one() {
    let sql = "WITH a AS (SELECT 1), merge AS (SELECT 2) DELETE FROM t";
    for dialect in [LITE, SqlDialect::Postgres, SqlDialect::MySql] {
        let found: Vec<_> = find_risks(sql, dialect)
            .into_iter()
            .map(|risk| risk.kind)
            .collect();
        assert_eq!(found, [RiskKind::DeleteWithoutWhere], "{dialect:?}");
        assert!(!is_read_only_sql(sql, dialect), "{dialect:?}");
    }
}

/// SQLite 엔진에서는 `VACUUM`만 트랜잭션 밖에서 실행한다(#63).
#[test]
fn sqlite_begins_implicitly_except_transaction_vacuum_attach_and_pragma() {
    let begins = |sql| super::begins_implicitly(sql, SqlDialect::Sqlite);
    assert!(begins("INSERT INTO t VALUES (1)"));
    assert!(begins("SELECT 1"));
    assert!(begins("CREATE TABLE t (a)"));
    for sql in [
        "BEGIN",
        "BEGIN IMMEDIATE",
        "COMMIT",
        "END",
        "ROLLBACK",
        "SAVEPOINT s",
        "RELEASE s",
        "VACUUM",
        // 트랜잭션 안에서 에러가 나거나(ATTACH, DETACH, journal_mode) 아무 일도 하지 않는다(foreign_keys).
        "ATTACH DATABASE 'other.db' AS other",
        "DETACH other",
        "PRAGMA journal_mode = WAL",
        "pragma foreign_keys = on",
        "PRAGMA table_info(t)",
        "",
    ] {
        assert!(!begins(sql), "{sql}");
    }
}
