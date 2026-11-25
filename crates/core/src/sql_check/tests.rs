//! 판정 표 테스트. 기대값은 모두 손으로 적은 값이다.

use std::time::{Duration, Instant};

use super::{RiskKind, SqlDialect, find_risks, is_read_only_sql, lifts_read_only};

const PG: SqlDialect = SqlDialect::Postgres;

fn kinds(sql: &str) -> Vec<RiskKind> {
    find_risks(sql, PG)
        .into_iter()
        .map(|risk| risk.kind)
        .collect()
}

#[test]
fn risky_statements_are_found() {
    use RiskKind::{DeleteWithoutWhere, DoBlock, Drop, DropColumn, Truncate, UpdateWithoutWhere};

    let cases: &[(&str, &[RiskKind])] = &[
        ("UPDATE t SET a = 1", &[UpdateWithoutWhere]),
        (
            "update t set a = (select b from s where s.id = 1)",
            &[UpdateWithoutWhere],
        ),
        ("DELETE FROM t", &[DeleteWithoutWhere]),
        ("DELETE FROM t USING s", &[DeleteWithoutWhere]),
        (
            "WITH x AS (UPDATE t SET a = 1 RETURNING *) SELECT * FROM x",
            &[UpdateWithoutWhere],
        ),
        ("WITH x AS (SELECT 1) DELETE FROM t", &[DeleteWithoutWhere]),
        (
            "COPY (DELETE FROM t RETURNING *) TO STDOUT",
            &[DeleteWithoutWhere],
        ),
        ("PREPARE p AS DELETE FROM t", &[DeleteWithoutWhere]),
        ("EXPLAIN ANALYZE DELETE FROM t", &[DeleteWithoutWhere]),
        (
            "EXPLAIN (ANALYZE, BUFFERS) DELETE FROM t",
            &[DeleteWithoutWhere],
        ),
        ("DROP TABLE t", &[Drop]),
        ("drop schema s cascade", &[Drop]),
        ("DROP DATABASE d", &[Drop]),
        ("DROP INDEX i", &[Drop]),
        ("TRUNCATE t", &[Truncate]),
        ("TRUNCATE TABLE ONLY t1, t2", &[Truncate]),
        ("ALTER TABLE t DROP COLUMN c", &[DropColumn]),
        ("ALTER TABLE t DROP c", &[DropColumn]),
        (
            "ALTER TABLE IF EXISTS t DROP COLUMN IF EXISTS c",
            &[DropColumn],
        ),
        ("DO $$ BEGIN DELETE FROM t; END $$", &[DoBlock]),
        // 동적 SQL: 쓰기 단어가 본문 안의 문자열·달러 따옴표에 있다.
        (
            "DO $$ DECLARE r RECORD; BEGIN FOR r IN (SELECT tablename FROM pg_tables) LOOP EXECUTE 'DROP TABLE IF EXISTS ' || quote_ident(r.tablename) || ' CASCADE'; END LOOP; END $$",
            &[DoBlock],
        ),
        (
            "DO $$ BEGIN EXECUTE format('TRUNCATE %I', 'orders'); END $$",
            &[DoBlock],
        ),
        (
            "DO $body$ BEGIN EXECUTE $q$DELETE FROM orders$q$; END $body$",
            &[DoBlock],
        ),
        // 영국식 철자도 실행한다.
        ("EXPLAIN ANALYSE DELETE FROM orders", &[DeleteWithoutWhere]),
        (
            "EXPLAIN (ANALYSE) DELETE FROM orders",
            &[DeleteWithoutWhere],
        ),
        // 줄 주석은 CR 하나로도 끝난다.
        ("-- note\rDELETE FROM orders", &[DeleteWithoutWhere]),
        (
            "SELECT 1; DELETE FROM t; DROP TABLE u",
            &[DeleteWithoutWhere, Drop],
        ),
    ];
    for (sql, expected) in cases {
        assert_eq!(kinds(sql), *expected, "{sql}");
    }
}

#[test]
fn safe_statements_are_not_flagged() {
    let cases = [
        "UPDATE t SET a = 1 WHERE id = 1",
        "DELETE FROM t WHERE CURRENT OF c",
        "INSERT INTO t VALUES (1) ON CONFLICT (id) DO UPDATE SET a = 2",
        "SELECT * FROM t FOR UPDATE",
        "GRANT UPDATE ON t TO u",
        "CREATE TRIGGER g BEFORE DELETE ON t FOR EACH ROW EXECUTE FUNCTION f()",
        "CREATE FUNCTION f() RETURNS void AS $$ DELETE FROM t $$ LANGUAGE sql",
        "EXPLAIN DELETE FROM t",
        "EXPLAIN (ANALYZE false) DELETE FROM t",
        "ALTER TABLE t DROP CONSTRAINT c",
        "ALTER TABLE t ALTER COLUMN c DROP DEFAULT",
        "ALTER TABLE t ALTER COLUMN c DROP NOT NULL",
        "ALTER TABLE t ADD COLUMN c int",
        "SELECT 'DROP TABLE x'",
        "-- DELETE FROM t",
        "SELECT \"delete\" FROM t",
        "SELECT $$TRUNCATE$$",
        "MERGE INTO t USING s ON t.id = s.id WHEN MATCHED THEN DELETE",
        "DO $$ BEGIN RAISE NOTICE 'x'; END $$",
        "",
    ];
    for sql in cases {
        assert_eq!(kinds(sql), [], "{sql}");
    }
}

#[test]
fn unclosed_literal_runs_to_end() {
    assert_eq!(
        kinds(r"DELETE FROM t RETURNING 'a\'b"),
        [RiskKind::DeleteWithoutWhere]
    );
    assert_eq!(kinds("SELECT 1 /* x"), []);
}

#[test]
fn targets_are_named() {
    let cases = [
        ("DELETE FROM public.\"Orders\"", Some("public.\"Orders\"")),
        ("UPDATE ONLY t SET a = 1", Some("t")),
        ("TRUNCATE TABLE ONLY t1, t2", Some("t1")),
        ("DROP TABLE IF EXISTS 주문", Some("주문")),
        ("ALTER TABLE IF EXISTS t DROP COLUMN c", Some("t")),
        ("DO $$ BEGIN DELETE FROM t; END $$", None),
    ];
    for (sql, expected) in cases {
        let risks = find_risks(sql, PG);
        assert_eq!(risks.len(), 1, "{sql}");
        assert_eq!(risks[0].target.as_deref(), expected, "{sql}");
    }
}

#[test]
fn statement_ranges_point_at_the_statement() {
    let sql = "SELECT ';'; DELETE FROM t ; SELECT $$;$$";

    let risks = find_risks(sql, PG);

    assert_eq!(risks.len(), 1);
    assert_eq!(&sql[risks[0].statement.clone()], "DELETE FROM t");
}

#[test]
fn read_statements_are_recognized() {
    let reads = [
        "SELECT 1",
        "select * from t for update",
        "WITH x AS (SELECT 1) SELECT * FROM x",
        "VALUES (1)",
        "TABLE t",
        "SHOW search_path",
        "EXPLAIN DELETE FROM t",
        "",
        "-- 주석만",
        "SELECT f()",
        "EXPLAIN ANALYZE SELECT 1",
    ];
    for sql in reads {
        assert!(is_read_only_sql(sql, PG), "{sql}");
    }
    let writes = [
        "SELECT * INTO t2 FROM t",
        "EXPLAIN ANALYZE DELETE FROM t WHERE id = 1",
        "EXPLAIN ANALYSE DELETE FROM t WHERE id = 1",
        "-- note\rDELETE FROM t WHERE id = 1",
        "WITH d AS (DELETE FROM t WHERE id = 1 RETURNING *) SELECT * FROM d",
        "UPDATE t SET a = 1 WHERE id = 1",
        "INSERT INTO t VALUES (1)",
        "CALL p()",
        "fake sleep",
        "SELECT 1; DELETE FROM t WHERE id = 1",
    ];
    for sql in writes {
        assert!(!is_read_only_sql(sql, PG), "{sql}");
    }
}

#[test]
fn read_only_lifting_is_recognized() {
    let lifting = [
        "SET default_transaction_read_only = off",
        "set DEFAULT_TRANSACTION_READ_ONLY to false",
        "SET transaction_read_only = off",
        "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
        "BEGIN READ WRITE",
        "START TRANSACTION ISOLATION LEVEL SERIALIZABLE, READ WRITE",
        "SELECT set_config('default_transaction_read_only', 'off', false)",
    ];
    for sql in lifting {
        assert!(lifts_read_only(sql, PG), "{sql}");
    }
    let harmless = [
        "SHOW transaction_read_only",
        "SELECT 1",
        "BEGIN",
        "BEGIN READ ONLY",
        "SELECT 1 -- READ WRITE",
    ];
    for sql in harmless {
        assert!(!lifts_read_only(sql, PG), "{sql}");
    }
}

#[test]
#[ignore = "시간 측정용. release에서 손으로 돌린다"]
fn one_megabyte_is_linear() {
    let line = "UPDATE t SET a = 'x;y' WHERE id = 1;\n";
    let sql = line.repeat((1 << 20) / line.len() + 1);

    let started = Instant::now();
    let risks = find_risks(&sql, PG);
    let elapsed = started.elapsed();

    assert!(risks.is_empty());
    assert!(
        elapsed < Duration::from_millis(100),
        "{} 바이트 판별에 {elapsed:?}",
        sql.len()
    );
    // `--nocapture`로 돌려 값을 단계 보고서에 옮긴다.
    eprintln!("{} 바이트 판별에 {elapsed:?}", sql.len());
}
