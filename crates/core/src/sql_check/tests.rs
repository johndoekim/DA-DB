//! 판정 표 테스트. 기대값은 모두 손으로 적은 값이다.

use std::time::{Duration, Instant};

use super::{
    ClientCopy, RiskKind, SqlDialect, client_copy, find_risks, insert_after_statement, is_commit,
    is_read_only_sql, lifts_read_only, split_statements, statements_to_run,
};

const PG: SqlDialect = SqlDialect::Postgres;

#[test]
fn commit_statements_are_recognized() {
    for sql in [
        "COMMIT",
        "commit;",
        "END",
        "COMMIT WORK",
        "END TRANSACTION",
        "COMMIT AND CHAIN",
        "/* 끝 */ COMMIT",
        "-- 끝\nEND",
    ] {
        assert!(is_commit(sql, PG), "{sql}");
    }
    for sql in [
        "COMMIT PREPARED 'x'",
        "ROLLBACK",
        "ABORT",
        "ROLLBACK TO SAVEPOINT s",
        "PREPARE TRANSACTION 'x'",
        "BEGIN",
        "SELECT 'COMMIT'",
        "\"commit\"",
        "",
        "-- COMMIT",
    ] {
        assert!(!is_commit(sql, PG), "{sql}");
    }
}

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

/// `Risk::at`은 위험한 키워드의 위치다. 긴 `WITH` 뒤의 `DELETE`도 그 줄을 가리킨다(#75, 20-8).
#[test]
fn risk_points_at_keyword() {
    let cte = format!(
        "WITH a AS (\n{}  SELECT 0\n)\nDELETE FROM t",
        "  SELECT 1 UNION ALL\n".repeat(20)
    );
    let cases: &[(SqlDialect, &str, &str)] = &[
        (PG, &cte, "DELETE FROM t"),
        (PG, "SELECT 1; UPDATE t SET a = 1", "UPDATE t"),
        (PG, "EXPLAIN ANALYZE DELETE FROM t", "DELETE FROM t"),
        (PG, "WITH d AS (DELETE FROM t) SELECT 1", "DELETE FROM t)"),
        (PG, "SELECT 1;\n  DROP TABLE t", "DROP TABLE t"),
        (PG, "TRUNCATE t", "TRUNCATE t"),
        (
            PG,
            "ALTER TABLE t ADD x INT, DROP COLUMN c",
            "DROP COLUMN c",
        ),
        (PG, "PREPARE p AS DELETE FROM t", "DELETE FROM t"),
        (PG, "DO $$ BEGIN DELETE FROM t; END $$", "DO $$"),
        (SqlDialect::MySql, "DELETE LOW_PRIORITY FROM t", "DELETE"),
        (
            SqlDialect::MySql,
            "/*!40101 DROP TABLE t */",
            "DROP TABLE t */",
        ),
        (
            SqlDialect::MySql,
            "PREPARE s FROM 'DELETE FROM t'",
            "DELETE FROM t'",
        ),
        (
            SqlDialect::MySql,
            "ALTER TABLE t DROP PARTITION p0",
            "DROP PARTITION p0",
        ),
        (
            SqlDialect::MySql,
            "ALTER TABLE t TRUNCATE PARTITION p0",
            "TRUNCATE PARTITION p0",
        ),
        (
            SqlDialect::Sqlite,
            "UPDATE OR IGNORE t SET a = 1",
            "UPDATE OR",
        ),
        (SqlDialect::Sqlite, "DROP TABLE t", "DROP TABLE t"),
    ];
    for &(dialect, sql, from_keyword) in cases {
        let risks = find_risks(sql, dialect);
        assert_eq!(risks.len(), 1, "{sql}");
        let risk = &risks[0];
        assert!(
            sql[risk.at..].starts_with(from_keyword),
            "{sql}: {:?}",
            &sql[risk.at..]
        );
        assert!(risk.statement.contains(&risk.at), "{sql}");
    }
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

    assert_eq!(risks, [] as [super::Risk; 0]);
    assert!(
        elapsed < Duration::from_millis(100),
        "{} 바이트 판별에 {elapsed:?}",
        sql.len()
    );
    // `--nocapture`로 돌려 값을 단계 보고서에 옮긴다.
    eprintln!("{} 바이트 판별에 {elapsed:?}", sql.len());
}

fn split(sql: &str) -> Vec<&str> {
    split_statements(sql, PG)
        .into_iter()
        .map(|range| &sql[range])
        .collect()
}

fn to_run(sql: &str, selection: std::ops::Range<usize>) -> Vec<&str> {
    statements_to_run(sql, selection, PG)
        .into_iter()
        .map(|range| &sql[range])
        .collect()
}

fn at_cursor(sql: &str, cursor: usize) -> Vec<&str> {
    to_run(sql, cursor..cursor)
}

#[test]
fn split_keeps_quoted_semicolons() {
    assert_eq!(
        split(
            "SELECT ';'; SELECT $$a;b$$; -- x;
SELECT (1;2)"
        ),
        ["SELECT ';'", "SELECT $$a;b$$", "SELECT (1;2)"]
    );
}

#[test]
fn split_skips_empty_and_comment_only() {
    assert_eq!(
        split(
            " ; /* a */ ;
"
        ),
        [] as [&str; 0]
    );
}

#[test]
fn begin_atomic_body_is_one_statement() {
    let sql = "CREATE FUNCTION f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT 1;                SELECT CASE WHEN true THEN 1 END; END; SELECT 2";

    let statements = split(sql);

    assert_eq!(statements.len(), 2, "{statements:?}");
    assert_eq!(statements[1], "SELECT 2");
}

#[test]
fn transaction_begin_still_splits() {
    assert_eq!(
        split("BEGIN; UPDATE t SET a = 1; COMMIT"),
        ["BEGIN", "UPDATE t SET a = 1", "COMMIT"]
    );
}

#[test]
fn atomic_body_update_is_not_a_separate_risk() {
    let body = "CREATE FUNCTION f() RETURNS void LANGUAGE sql                 BEGIN ATOMIC SELECT 1; UPDATE t SET a = 1; END";
    let outside = "SELECT 1; UPDATE t SET a = 1";

    assert_eq!(kinds(body), []);
    assert_eq!(kinds(outside), [RiskKind::UpdateWithoutWhere]);
}

#[test]
fn statement_at_cursor_boundaries() {
    let sql = "SELECT 1;

SELECT 2; -- c
";

    assert_eq!(at_cursor(sql, 3), ["SELECT 1"]);
    assert_eq!(at_cursor(sql, 9), ["SELECT 1"], "`;` 바로 뒤");
    assert_eq!(at_cursor(sql, 10), ["SELECT 1"], "문장 사이 빈 줄");
    assert_eq!(at_cursor(sql, 11), ["SELECT 2"]);
    assert_eq!(
        at_cursor(sql, sql.len()),
        ["SELECT 2"],
        "마지막 문장 뒤 주석"
    );
    assert_eq!(at_cursor("  SELECT 1", 0), ["SELECT 1"], "첫 문장 앞");
    assert_eq!(
        at_cursor("SELECT 1;SELECT 2", 9),
        ["SELECT 1"],
        "앞 문장 우선"
    );
    assert_eq!(at_cursor("", 0), [] as [&str; 0]);
    assert_eq!(at_cursor("-- only", 7), [] as [&str; 0]);
}

#[test]
fn selection_runs_each_statement_inside() {
    let sql = "SELECT 1; SELECT 2; SELECT 3";

    let ranges = statements_to_run(sql, 10..28, PG);

    assert_eq!(ranges, [10..18, 20..28]);
}

#[test]
fn selection_cutting_a_string_is_one_statement() {
    let sql = "SELECT 'a;b'; SELECT 2";

    assert_eq!(to_run(sql, 9..sql.len()), ["b'; SELECT 2"]);
}

#[test]
fn selection_out_of_range_is_empty() {
    assert_eq!(to_run("SELECT 1", 3..50), [] as [&str; 0]);
    assert!(to_run("한글", 1..2).is_empty(), "글자 경계가 아니다");
}

#[test]
fn client_copy_finds_stdio() {
    let from_stdin = [
        "COPY t FROM STDIN",
        "copy t (a, b) from stdin with (format csv)",
        "COPY BINARY t FROM STDIN",
        "COPY t FROM stdin;",
    ];
    for sql in from_stdin {
        assert_eq!(client_copy(sql, PG), Some(ClientCopy::FromStdin), "{sql}");
    }
    let to_stdout = [
        "COPY (SELECT 1) TO STDOUT",
        "COPY t TO STDOUT WITH CSV HEADER",
    ];
    for sql in to_stdout {
        assert_eq!(client_copy(sql, PG), Some(ClientCopy::ToStdout), "{sql}");
    }
    let server_side = [
        "COPY t FROM '/tmp/x'",
        "COPY t TO PROGRAM 'gzip > x'",
        "SELECT 'COPY t FROM STDIN'",
        "/* COPY t FROM STDIN */ SELECT 1",
        "COPY (SELECT * FROM stdin) TO '/tmp/x'",
    ];
    for sql in server_side {
        assert_eq!(client_copy(sql, PG), None, "{sql}");
    }
}

/// 문장 뒤에 넣기 테스트에서 넣는 문장.
const INSERTED: &str = "SELECT 3;";

#[test]
fn insertion_goes_after_terminated_statement() {
    let insertion = insert_after_statement("SELECT 1;\nSELECT 2;", 2, INSERTED, PG);

    assert_eq!(insertion.at, 9);
    assert_eq!(insertion.text, "\nSELECT 3;");
}

#[test]
fn insertion_adds_semicolon_to_open_statement() {
    let insertion = insert_after_statement("SELECT 1", 8, INSERTED, PG);

    assert_eq!(insertion.at, 8);
    assert_eq!(insertion.text, ";\nSELECT 3;");
}

#[test]
fn insertion_skips_to_end_of_multiline_statement() {
    let sql = "SELECT a,\n  b\nFROM t;\nSELECT 2;";
    let cursor = sql.find('b').unwrap();

    let insertion = insert_after_statement(sql, cursor, INSERTED, PG);

    assert_eq!(insertion.at, sql.find(';').unwrap() + 1);
    assert_eq!(insertion.text, "\nSELECT 3;");
}

#[test]
fn insertion_into_empty_editor() {
    let empty = insert_after_statement("", 0, INSERTED, PG);
    assert_eq!((empty.at, empty.text.as_str()), (0, "SELECT 3;"));

    let blank = insert_after_statement("  \n", 3, INSERTED, PG);
    assert_eq!((blank.at, blank.text.as_str()), (3, "SELECT 3;"));
}

#[test]
fn insertion_after_comment_starts_new_line() {
    let insertion = insert_after_statement("-- note", 7, INSERTED, PG);

    assert_eq!(insertion.at, 7);
    assert_eq!(insertion.text, "\nSELECT 3;");
}

#[test]
fn insertion_keeps_dollar_quoted_body() {
    let sql = "DO $$ BEGIN; END $$;";

    let insertion = insert_after_statement(sql, 5, INSERTED, PG);

    assert_eq!(insertion.at, sql.len());
}

#[test]
fn inserted_statement_is_the_one_to_run() {
    let cases: [(&str, usize); 7] = [
        ("SELECT 1;\nSELECT 2;", 2),
        ("SELECT 1", 8),
        ("SELECT a,\n  b\nFROM t;\nSELECT 2;", 12),
        ("", 0),
        ("  \n", 3),
        ("-- note", 7),
        ("DO $$ BEGIN; END $$;", 5),
    ];
    for (sql, cursor) in cases {
        let insertion = insert_after_statement(sql, cursor, INSERTED, PG);
        let mut edited = sql.to_owned();
        edited.insert_str(insertion.at, &insertion.text);
        let caret = insertion.at + insertion.text.len();

        let ranges = statements_to_run(&edited, caret..caret, PG);

        let chosen: Vec<&str> = ranges.iter().map(|range| &edited[range.clone()]).collect();
        assert_eq!(chosen, ["SELECT 3"], "{sql:?} → {edited:?}");
    }
}

/// 수동 커밋에서 `BEGIN`을 붙일지(#63). psql `AUTOCOMMIT off`와 같은 규칙이다.
#[test]
fn postgres_begins_implicitly_except_transaction_and_block_outside_statements() {
    let begins = |sql| super::begins_implicitly(sql, SqlDialect::Postgres);
    for sql in [
        "SELECT 1",
        "insert into t values (1)",
        "UPDATE t SET a = 1",
        "CREATE TABLE t (a int)",
        "CREATE INDEX i ON t (a)",
        "DROP INDEX i",
        "REINDEX TABLE t",
        "CLUSTER t USING i",
        "CLUSTER (VERBOSE) t",
        "WITH x AS (SELECT 1) SELECT * FROM x",
        "SET search_path = app",
        "  -- 주석\n  select 1",
    ] {
        assert!(begins(sql), "{sql}");
    }
    for sql in [
        "",
        "-- 주석만",
        "BEGIN",
        "start transaction",
        "COMMIT",
        "end",
        "ROLLBACK",
        "ROLLBACK TO SAVEPOINT s",
        "abort",
        "SAVEPOINT s",
        "RELEASE SAVEPOINT s",
        "PREPARE TRANSACTION 'x'",
        "COMMIT PREPARED 'x'",
        "ROLLBACK PREPARED 'x'",
        "VACUUM",
        "vacuum analyze t",
        "CLUSTER",
        "CLUSTER VERBOSE",
        "CLUSTER (VERBOSE)",
        "REINDEX (VERBOSE, TABLESPACE x) TABLE CONCURRENTLY t",
        "CREATE DATABASE d",
        "DROP DATABASE d",
        "CREATE TABLESPACE s LOCATION '/x'",
        "DROP TABLESPACE s",
        "ALTER SYSTEM SET work_mem = '4MB'",
        "DISCARD ALL",
        "CREATE INDEX CONCURRENTLY i ON t (a)",
        "CREATE UNIQUE INDEX CONCURRENTLY i ON t (a)",
        "DROP INDEX CONCURRENTLY i",
        "REINDEX TABLE CONCURRENTLY t",
        "REINDEX (VERBOSE) TABLE CONCURRENTLY t",
        "REINDEX DATABASE d",
        "REINDEX SYSTEM d",
        "CREATE SUBSCRIPTION s CONNECTION 'x' PUBLICATION p",
        "ALTER SUBSCRIPTION s REFRESH PUBLICATION",
        "DROP SUBSCRIPTION s",
    ] {
        assert!(!begins(sql), "{sql}");
    }
    // 여러 문장이면 첫 문장으로 본다.
    assert!(!begins("COMMIT; SELECT 1"));
    assert!(begins("SELECT 1; COMMIT"));
}
