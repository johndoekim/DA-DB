//! DuckDB 문장의 나누기와 판별(#186).

use super::RiskKind::{DeleteWithoutWhere, Drop, DropColumn, Truncate, UpdateWithoutWhere};
use super::{
    RiskKind, SqlDialect, begins_implicitly, changes_session, find_risks, is_commit,
    is_read_only_sql, lifts_read_only, mask_secrets, source_relation, source_relation_name,
    split_statements,
};

const DUCK: SqlDialect = SqlDialect::DuckDb;

fn risks(sql: &str) -> Vec<(RiskKind, Option<String>)> {
    find_risks(sql, DUCK)
        .into_iter()
        .map(|risk| (risk.kind, risk.target))
        .collect()
}

fn check(sql: &str, kind: RiskKind, target: &str) {
    assert_eq!(risks(sql), [(kind, Some(target.to_owned()))], "{sql}");
}

fn split(sql: &str) -> Vec<&str> {
    split_statements(sql, DUCK)
        .into_iter()
        .map(|range| &sql[range])
        .collect()
}

#[test]
fn statements_split_only_at_semicolons() {
    assert_eq!(
        split(
            "SELECT 'a;b' /* ; /* ; */ ; */;\n\nFROM t; -- x;\nSELECT $$ ; $$, $q$ ; $q$, e'\\';';\nCREATE TRIGGER tr AFTER INSERT ON t FOR EACH ROW INSERT INTO log VALUES (1); SELECT 2"
        ),
        [
            "SELECT 'a;b'",
            "FROM t",
            "SELECT $$ ; $$, $q$ ; $q$, e'\\';'",
            "CREATE TRIGGER tr AFTER INSERT ON t FOR EACH ROW INSERT INTO log VALUES (1)",
            "SELECT 2",
        ]
    );
    // 백슬래시는 보통 글자이고, 엔진은 백틱으로 감싼 이름도 받는다.
    assert_eq!(
        split("SELECT 'a\\'; SELECT `a;b` FROM t; SELECT \"a;b\""),
        ["SELECT 'a\\'", "SELECT `a;b` FROM t", "SELECT \"a;b\"",]
    );
    // 줄 주석은 `\r`에서도 끝난다. 유니코드 공백도 공백이다.
    assert_eq!(
        split("-- a;\rSELECT 1;\u{a0}\u{3000}SELECT\u{2003}2"),
        ["SELECT 1", "SELECT\u{2003}2"]
    );
}

#[test]
fn risky_statements_need_confirmation() {
    check("DELETE FROM shop.orders", DeleteWithoutWhere, "shop.orders");
    check("UPDATE orders SET a = 1", UpdateWithoutWhere, "orders");
    check("TRUNCATE orders", Truncate, "orders");
    check("ALTER TABLE t DROP COLUMN c", DropColumn, "t");
    check("ALTER TABLE t DROP c", DropColumn, "t");
    check(
        "WITH a AS (SELECT 1) DELETE FROM orders",
        DeleteWithoutWhere,
        "orders",
    );
    check(
        "EXPLAIN ANALYZE DELETE FROM orders",
        DeleteWithoutWhere,
        "orders",
    );
    // 엔진은 `ANALYZE false`를 읽지 않고 실행한다.
    check(
        "EXPLAIN (ANALYZE false) DELETE FROM orders",
        DeleteWithoutWhere,
        "orders",
    );
    check(
        "PREPARE p AS DELETE FROM orders",
        DeleteWithoutWhere,
        "orders",
    );
    for (sql, target) in [
        ("DROP TABLE IF EXISTS shop.orders", "shop.orders"),
        ("DROP VIEW v", "v"),
        ("DROP MACRO add_tax", "add_tax"),
        ("DROP MACRO TABLE top_rows", "top_rows"),
        ("DROP PERSISTENT SECRET s3", "s3"),
        ("DROP SEQUENCE seq", "seq"),
    ] {
        check(sql, Drop, target);
    }
    for sql in [
        "DELETE FROM orders WHERE id = 1",
        "UPDATE orders SET a = 1 WHERE id = 1",
        "EXPLAIN DELETE FROM orders",
        "SELECT 'DROP TABLE t'",
        "ALTER TABLE t DROP CONSTRAINT c",
    ] {
        assert_eq!(risks(sql), [], "{sql}");
    }
}

/// 읽기 전용 연결이 막지 않는 문장. 엔진도 파일을 읽기 전용으로 열어 한 번 더 막는다.
#[test]
fn reads_are_told_from_writes() {
    for sql in [
        "SELECT 1",
        "FROM t",
        "FROM t SELECT a WHERE a > 1",
        "(SELECT 1) UNION ALL (SELECT 2)",
        "WITH a AS (SELECT 1) FROM a",
        "WITH a AS (SELECT 1) PIVOT a ON x USING sum(y)",
        "PIVOT t ON x USING sum(y)",
        "UNPIVOT t ON a, b INTO NAME k VALUE v",
        "DESCRIBE t",
        "DESCRIBE SELECT 1",
        "SUMMARIZE t",
        "SHOW ALL TABLES",
        "VALUES (1)",
        "TABLE t",
        "PRAGMA table_info('t')",
        "PRAGMA database_list",
        "EXPLAIN SELECT 1",
        "EXPLAIN ANALYZE SELECT 1",
        "EXPLAIN DELETE FROM t",
    ] {
        assert!(is_read_only_sql(sql, DUCK), "{sql}");
    }
    for sql in [
        "INSERT INTO t VALUES (1)",
        "WITH a AS (SELECT 1) INSERT INTO t FROM a",
        "(DELETE FROM t RETURNING *)",
        "COPY t TO 'a.csv'",
        "COPY t FROM 'a.csv'",
        "CREATE TABLE t AS FROM u",
        "EXPLAIN ANALYZE DELETE FROM t WHERE id = 1",
        "EXPLAIN (ANALYZE false) INSERT INTO t VALUES (1)",
        "ATTACH 'a.db'",
        "INSTALL httpfs",
        "LOAD httpfs",
        "EXPORT DATABASE 'd'",
        "PRAGMA enable_profiling = 'json'",
        "PRAGMA import_database('d')",
        "MERGE INTO t USING u ON t.id = u.id WHEN MATCHED THEN DELETE",
        "CALL pragma_version()",
        "CHECKPOINT",
    ] {
        assert!(!is_read_only_sql(sql, DUCK), "{sql}");
    }
    // 읽기 전용은 파일을 여는 방법이라 문장으로 풀 수 없다.
    assert!(!lifts_read_only("SET access_mode = 'READ_WRITE'", DUCK));
}

#[test]
fn transactions_are_recognized() {
    for sql in ["COMMIT", "commit transaction", "END", "END TRANSACTION"] {
        assert!(is_commit(sql, DUCK), "{sql}");
    }
    assert!(!is_commit("ROLLBACK", DUCK));
    // 수동 커밋에서 첫 문장 앞에 트랜잭션을 연다. 카탈로그를 다루는 문장도 트랜잭션 안에서 된다.
    for sql in [
        "INSERT INTO t VALUES (1)",
        "CREATE TABLE t (a int)",
        "CHECKPOINT",
        "ATTACH 'a.db'",
    ] {
        assert!(begins_implicitly(sql, DUCK), "{sql}");
    }
    for sql in [
        "BEGIN",
        "BEGIN TRANSACTION",
        "START TRANSACTION",
        "ROLLBACK",
    ] {
        assert!(!begins_implicitly(sql, DUCK), "{sql}");
    }
    assert!(DUCK.has_transactions() && !DUCK.has_savepoints());
}

#[test]
fn session_changes_are_noticed() {
    for sql in [
        "USE shop",
        "SET memory_limit = '1GB'",
        "RESET threads",
        "ATTACH 'a.db' AS a",
        "DETACH a",
        "PRAGMA enable_profiling",
        "PRAGMA threads = 4",
    ] {
        assert!(changes_session(sql, DUCK), "{sql}");
    }
    for sql in ["SELECT 1", "FROM t", "PRAGMA table_info('t')", "CHECKPOINT"] {
        assert!(!changes_session(sql, DUCK), "{sql}");
    }
}

/// 클라우드 저장소의 키와 토큰은 실행 기록에 남지 않는다.
#[test]
fn secrets_are_masked() {
    for (sql, hidden, kept) in [
        (
            "CREATE SECRET s (TYPE s3, KEY_ID 'AKIAEXAMPLE', SECRET 'hunter2', REGION 'eu')",
            &["AKIAEXAMPLE", "hunter2"][..],
            "TYPE s3",
        ),
        (
            "CREATE OR REPLACE PERSISTENT SECRET s (TYPE s3, KEY_ID AKIAEXAMPLE, SECRET hunter2)",
            &["AKIAEXAMPLE", "hunter2"],
            "PERSISTENT SECRET s (TYPE s3",
        ),
        (
            "SET s3_secret_access_key = 'hunter2'",
            &["hunter2"],
            "s3_secret_access_key",
        ),
        ("SET motherduck_token TO hunter2", &["hunter2"], "SET"),
        (
            "ATTACH 'a.db' AS a (ENCRYPTION_KEY 'hunter2')",
            &["hunter2"],
            "ENCRYPTION_KEY",
        ),
        (
            "ATTACH 'md:shop?motherduck_token=hunter2' AS shop",
            &["hunter2"],
            "AS shop",
        ),
        (
            "ATTACH 'dbname=shop user=me password=hunter2' AS pg (TYPE postgres)",
            &["hunter2"],
            "TYPE postgres",
        ),
    ] {
        let masked = mask_secrets(sql, DUCK);
        for value in hidden {
            assert!(!masked.contains(value), "{masked}");
        }
        assert!(masked.contains(kept), "{masked}");
    }
    for sql in [
        "SELECT * FROM secret WHERE token = 'a'",
        "CREATE TABLE secret (a int DEFAULT 'x')",
        "ATTACH 'a.db' AS a",
        "SET threads = 4",
    ] {
        assert_eq!(mask_secrets(sql, DUCK), sql);
    }
}

/// `FROM`으로 시작하는 조회도 테이블 하나를 읽는다. 행을 바꾸거나 잇는 것은 아니다.
#[test]
fn one_relation_is_found_in_either_order() {
    for sql in [
        "SELECT * FROM s.t",
        "FROM s.t",
        "FROM s.t SELECT a, b WHERE a = 1",
        "from s.t AS x select x.a order by all",
        "FROM s.t WHERE a = 1",
        "SELECT * FROM s.t x QUALIFY row_number() OVER (PARTITION BY a) = 1",
        "SELECT * FROM s.t USING SAMPLE 10%",
    ] {
        assert_eq!(source_relation(sql, DUCK), Some("s.t"), "{sql}");
    }
    for sql in [
        "FROM t, u",
        "FROM t JOIN u USING (a)",
        "FROM t ASOF JOIN u USING (a)",
        "FROM t POSITIONAL JOIN u",
        "FROM t UNION ALL FROM u",
        "FROM range(3)",
        "FROM 'a.csv'",
        "FROM t PIVOT (count(*) FOR a IN (1))",
        "SELECT * FROM t AT (VERSION => 1)",
    ] {
        assert_eq!(source_relation(sql, DUCK), None, "{sql}");
    }
}

/// 결과 열 자리에 서브쿼리가 있으면 행 하나가 테이블의 행 하나가 아니다. 다른 자리의 서브쿼리는 괜찮다.
#[test]
fn a_subquery_among_the_columns_hides_the_relation() {
    for sql in [
        "SELECT (SELECT 1) FROM t",
        "FROM t SELECT (SELECT 1)",
        "FROM t SELECT a, (SELECT 1) WHERE a = 1",
    ] {
        assert_eq!(source_relation_name(sql, DUCK), None, "{sql}");
    }
    for sql in [
        "FROM t",
        "FROM t SELECT a WHERE a IN (SELECT a FROM u)",
        "SELECT a FROM t WHERE a IN (SELECT a FROM u)",
    ] {
        assert_eq!(
            source_relation_name(sql, DUCK),
            Some((None, "t".into())),
            "{sql}"
        );
    }
}
