//! SQL Server 방언(T-SQL)의 나누기와 판정 표 테스트. 기대값은 모두 손으로 적은 값이다.

use super::{
    RiskKind, SqlDialect, client_copy, find_risks, insert_after_statement, is_commit,
    is_read_only_sql, lifts_read_only, server_sort_sql, source_relation, split_statements,
    statements_to_run,
};
use crate::{ColumnInfo, ColumnKind, SortDirection};

const MS: SqlDialect = SqlDialect::SqlServer;

fn statements(sql: &str) -> Vec<&str> {
    split_statements(sql, MS)
        .into_iter()
        .map(|range| &sql[range])
        .collect()
}

/// 커서(`|`)에서 실행하면 고르는 문장.
fn at_cursor(marked: &str) -> String {
    let cursor = marked.find('|').expect("커서 표시");
    let sql = marked.replacen('|', "", 1);
    let ranges = statements_to_run(&sql, cursor..cursor, MS);
    assert!(ranges.len() <= 1, "{marked}");
    ranges
        .first()
        .map_or_else(String::new, |range| sql[range.clone()].to_owned())
}

fn selected(sql: &str) -> Vec<&str> {
    statements_to_run(sql, 0..sql.len(), MS)
        .into_iter()
        .map(|range| &sql[range])
        .collect()
}

fn kinds(sql: &str) -> Vec<RiskKind> {
    find_risks(sql, MS)
        .into_iter()
        .map(|risk| risk.kind)
        .collect()
}

#[test]
fn semicolons_and_go_split() {
    assert_eq!(
        statements("SELECT 1; SELECT 2\nGO\nSELECT 3;\nGO 2\n\nSELECT 4"),
        ["SELECT 1", "SELECT 2", "SELECT 3", "SELECT 4"]
    );
    assert_eq!(statements("GO\nGO\n;;\nGO"), [""; 0]);
    assert_eq!(
        statements("SELECT ';', [a;b], \"c;d\" /* ; */ -- ;\n; SELECT 2").len(),
        2
    );
}

#[test]
fn go_inside_text_does_not_split() {
    for sql in [
        "SELECT '\nGO\n'",
        "SELECT 1 /*\nGO\n*/ , 2",
        "SELECT [\nGO\n] FROM t",
    ] {
        assert_eq!(statements(sql), [sql], "{sql}");
    }
}

/// `;` 없이 쓴 스크립트는 빈 줄에서 나눈다. 붙여 쓴 문장은 한 배치다.
#[test]
fn blank_line_before_a_statement_word_splits() {
    assert_eq!(
        statements(
            "SELECT * FROM a\n\nSELECT * FROM b\nSELECT * FROM c\n \t\n-- 지우기\nDELETE FROM d \
             WHERE x = 1"
        ),
        [
            "SELECT * FROM a",
            "SELECT * FROM b\nSELECT * FROM c",
            "DELETE FROM d WHERE x = 1"
        ]
    );
    assert_eq!(
        statements("SELECT 1\r\n\r\nSELECT 2"),
        ["SELECT 1", "SELECT 2"]
    );
    assert_eq!(statements("SELECT 1\nSELECT 2").len(), 1);
}

/// 절을 여는 낱말은 문장을 시작하지 않는다. `WHERE`가 떨어져 나가면 모든 행이 바뀐다.
#[test]
fn clauses_after_a_blank_line_stay() {
    for sql in [
        "DELETE FROM t\n\nWHERE id = 1",
        "UPDATE t\n\nSET a = 1\n\nFROM t JOIN u ON t.id = u.id\n\nWHERE u.x = 1",
        "SELECT a\n\nFROM t\n\nWHERE b = 1\n\nGROUP BY a\n\nORDER BY a",
        "INSERT INTO t (a)\n\nSELECT a FROM u",
        "INSERT INTO t (a)\n\nEXEC p",
        "INSERT INTO t (a)\n\nVALUES (1)",
        "SELECT 1\n\nUNION ALL\n\nSELECT 2",
        "SELECT 1 EXCEPT\n\nSELECT 2",
        "WITH x AS (SELECT 1 AS a)\n\nSELECT a FROM x",
        "WITH x AS (SELECT 1 AS a)\n\nDELETE FROM x WHERE a = 1",
        "MERGE t USING u ON t.id = u.id\n\nWHEN MATCHED THEN\n\nUPDATE SET a = 1\n\nWHEN NOT MATCHED THEN\n\nINSERT (a) VALUES (1)\n\nWHEN NOT MATCHED BY SOURCE THEN\n\nDELETE",
        "SELECT a FROM t ORDER BY a OFFSET 10 ROWS\n\nFETCH NEXT 5 ROWS ONLY",
        "ALTER TABLE t\n\nDROP COLUMN a",
        "ALTER TABLE t\n\nALTER COLUMN a int",
        "ALTER DATABASE d\n\nSET RECOVERY SIMPLE",
        "GRANT\n\nSELECT,\n\nUPDATE\n\nON t TO u",
        "ALTER TABLE t ADD CONSTRAINT f FOREIGN KEY (a) REFERENCES u (a)\n\nON\n\nDELETE CASCADE",
        "DROP TABLE\n\nIF EXISTS t",
        "DECLARE c CURSOR FOR\n\nSELECT a FROM t",
        "BULK\n\nINSERT t FROM 'f'",
    ] {
        assert_eq!(statements(sql), [sql], "{sql}");
    }
}

#[test]
fn control_flow_stays_together() {
    for sql in [
        "IF EXISTS (SELECT 1 FROM t)\n\nSELECT 1;\n\nELSE\n\nSELECT 2",
        "IF @@ROWCOUNT = 0\n\nBEGIN\n\n  SELECT 1;\n\n  SELECT 2;\n\nEND\n\nELSE\n\nBEGIN\n\n  SELECT 3;\n\nEND",
        "BEGIN TRY\n\n  SELECT 1;\n\nEND TRY\n\nBEGIN CATCH\n\n  THROW;\n\nEND CATCH",
        "WHILE 1 = 1\n\nBEGIN\n\n  SELECT CASE WHEN 1 = 1 THEN 2 END;\n\n  BREAK;\n\nEND",
    ] {
        assert_eq!(statements(sql), [sql], "{sql}");
        let two = format!("{sql}\n\nSELECT 9");
        assert_eq!(statements(&two), [sql, "SELECT 9"], "{sql}");
    }
    // 트랜잭션 시작은 블록이 아니다.
    assert_eq!(
        statements("BEGIN TRAN; UPDATE t SET a = 1 WHERE b = 2; COMMIT"),
        ["BEGIN TRAN", "UPDATE t SET a = 1 WHERE b = 2", "COMMIT"]
    );
}

#[test]
fn modules_run_to_the_end_of_the_batch() {
    for head in [
        "CREATE PROCEDURE p AS",
        "CREATE OR ALTER PROC p AS",
        "ALTER FUNCTION f() RETURNS int AS",
        "CREATE TRIGGER g ON t FOR INSERT, UPDATE AS",
        "CREATE VIEW v AS",
    ] {
        let body = format!("{head}\n\nSELECT 1;\n\nDELETE FROM t;\n\nSELECT 2");
        let sql = format!("SET NOCOUNT ON;\n\n{body}\nGO\nSELECT 3");
        assert_eq!(
            statements(&sql),
            ["SET NOCOUNT ON", body.as_str(), "SELECT 3"],
            "{head}"
        );
        // 본문은 만들 뿐 실행하지 않는다.
        assert_eq!(kinds(&body), [], "{head}");
    }
    assert_eq!(statements("CREATE TABLE t (a int);\nDROP TABLE t").len(), 2);
}

/// 서버는 모듈을 만든 배치의 글을 그대로 저장한다. 머리말과 끝 주석을 빼고 보내면 서버에서 사라진다.
#[test]
fn modules_keep_their_comments() {
    let body = "-- 만든 사람: 가\n/* 두 줄\n머리말 */\nCREATE PROC p AS\nBEGIN\n  SELECT \
        1;\nEND;\n-- 바꾼 때: 어제";
    let sql = format!("-- 준비\nSELECT 0 -- 끝\nGO\n\n{body}\n\nGO\n-- 나머지\nSELECT 2 -- 끝\n");
    assert_eq!(statements(&sql), ["SELECT 0", body, "SELECT 2"]);
    assert_eq!(selected(&sql), ["SELECT 0", body, "SELECT 2"]);
    assert_eq!(statements(&format!(" \n{body}\n ")), [body]);
    // 머리말에서 실행해도 그 객체다.
    let marked = sql.replacen("두 줄", "두| 줄", 1);
    assert_eq!(at_cursor(&marked), body);
    // 구분 줄에 단 주석과 BOM은 모듈의 것이 아니다.
    assert_eq!(
        statements(&format!(
            "SELECT 0\nGO -- 다음은 p\r\n{body}\nGO 2 -- 끝\nSELECT 2"
        )),
        ["SELECT 0", body, "SELECT 2"]
    );
    assert_eq!(statements(&format!("\u{feff}{body}")), [body]);
    // 앞 문장과 한 배치면 사이의 주석은 누구의 것인지 모른다.
    assert_eq!(
        statements("SELECT 1; -- 앞\nCREATE VIEW v AS SELECT 1 -- 뒤"),
        ["SELECT 1", "CREATE VIEW v AS SELECT 1 -- 뒤"]
    );
    // 모듈이 아니면 예전대로 주석을 뺀다.
    assert_eq!(
        statements("-- 앞\nCREATE TABLE t (a int) -- 뒤"),
        ["CREATE TABLE t (a int)"]
    );
}

/// 변수는 배치를 넘지 못하므로 선언부터 마지막으로 쓰는 문장까지 한 배치로 보낸다.
#[test]
fn variables_join_statements() {
    let group =
        "DECLARE @d date = '2026-12-19', @n int;\n\nSELECT 1;\n\nSELECT * FROM t WHERE d = @D";
    let sql = format!("SELECT 0;\n\n{group};\n\nDELETE FROM t WHERE a = 1");
    assert_eq!(
        statements(&sql),
        ["SELECT 0", group, "DELETE FROM t WHERE a = 1"]
    );

    // 다시 선언하면 거기서 새로 묶는다.
    let first = "DECLARE @a int = 1;\nSELECT @a";
    let second = "DECLARE @a int = 2;\nSELECT @a";
    assert_eq!(statements(&format!("{first};\n{second};")), [first, second]);

    // 서버 변수와 `EXEC`의 매개변수 이름은 변수가 아니다.
    assert_eq!(
        statements("DECLARE @id int = 1;\nSELECT @id;\nSELECT @@ROWCOUNT;\nEXEC p @id = 5"),
        [
            "DECLARE @id int = 1;\nSELECT @id",
            "SELECT @@ROWCOUNT",
            "EXEC p @id = 5"
        ]
    );
    assert_eq!(
        statements("DECLARE @id int = 1;\nEXEC p @id = @id").len(),
        1
    );
    assert_eq!(statements("DECLARE @r int;\nEXEC @r = p").len(), 1);
    assert_eq!(
        statements("DECLARE @t TABLE (a int, b int);\nINSERT @t VALUES (1, 2)").len(),
        1
    );
    // 뒤 문장의 쉼표까지 선언으로 읽지 않는다.
    assert_eq!(
        statements("DECLARE @id int = 5\n\nDECLARE @name nvarchar(9) = N'x' EXEC p @name, @id")
            .len(),
        1
    );
}

#[test]
fn cursor_scripts_stay_together() {
    let script = "DECLARE @a int;\n\nDECLARE c CURSOR LOCAL FOR SELECT a FROM t;\n\nOPEN c;\n\n\
                  FETCH NEXT FROM c INTO @a;\n\nWHILE @@FETCH_STATUS = 0\nBEGIN\n  PRINT @a;\n  \
                  FETCH NEXT FROM c INTO @a;\nEND;\n\nCLOSE c;\n\nDEALLOCATE c";
    let sql = format!("{script};\n\nSELECT * FROM c");
    assert_eq!(statements(&sql), [script, "SELECT * FROM c"]);
}

/// 나누면 보호 장치 뒤의 문장이 실행된다.
#[test]
fn return_guards_the_rest_of_the_batch() {
    let guarded = "IF DB_NAME() = 'prod'\nBEGIN\n  RAISERROR('운영', 16, 1);\n  \
        RETURN;\nEND;\n\nTRUNCATE TABLE t;\n\nDROP TABLE t";
    let sql = format!("SELECT 0;\n{guarded}\nGO\nSELECT 1");
    assert_eq!(statements(&sql), ["SELECT 0", guarded, "SELECT 1"]);
    assert_eq!(
        at_cursor(&sql.replace("DROP TABLE t", "DROP |TABLE t")),
        guarded
    );
    assert_eq!(kinds(guarded), [RiskKind::Truncate, RiskKind::Drop]);

    let jumps = "again:\nSELECT 1;\nIF 1 = 0 GOTO again;\nSELECT 2";
    assert_eq!(statements(jumps), [jumps]);
}

/// `MERGE`는 `;`로 끝나지 않으면 서버가 거절한다(에러 10713).
#[test]
fn merge_keeps_its_semicolon() {
    let merge = "MERGE t USING u ON t.id = u.id WHEN MATCHED THEN DELETE;";
    let sql = format!("{merge}\nSELECT 1;");
    assert_eq!(statements(&sql), [merge, "SELECT 1"]);
    let inserted = insert_after_statement(&sql, 3, "SELECT 2;", MS);
    assert_eq!(
        (inserted.at, inserted.text.as_str()),
        (merge.len(), "\nSELECT 2;")
    );
}

#[test]
fn cursor_picks_one_statement() {
    let sql = "SELECT * FROM a\n\nSELECT * FROM| b\n\nDELETE FROM c";
    assert_eq!(at_cursor(sql), "SELECT * FROM b");
    assert_eq!(at_cursor("SELECT 1\nGO\n|\nSELECT 2"), "SELECT 1");
    assert_eq!(at_cursor("SELECT 1\nGO 5|\nSELECT 2"), "SELECT 1");
    assert_eq!(at_cursor("|GO\nSELECT 2"), "SELECT 2");
}

#[test]
fn go_count_repeats_the_selected_batch() {
    assert_eq!(
        selected("SELECT 0\nGO\nINSERT t VALUES (1); SELECT 1\nGO 3\nSELECT 2\nGO 0"),
        [
            "SELECT 0",
            "INSERT t VALUES (1)",
            "SELECT 1",
            "INSERT t VALUES (1)",
            "SELECT 1",
            "INSERT t VALUES (1)",
            "SELECT 1"
        ]
    );
    // 커서로 고르면 한 번이다.
    assert_eq!(
        at_cursor("INSERT| t VALUES (1)\nGO 3"),
        "INSERT t VALUES (1)"
    );
}

#[test]
fn insertion_goes_after_the_go_line() {
    let inserted = insert_after_statement("SELECT 1\nGO\nSELECT 2", 2, "SELECT 9;", MS);
    assert_eq!((inserted.at, inserted.text.as_str()), (11, "\nSELECT 9;"));
    let open = insert_after_statement("SELECT 1\n\nSELECT 2", 2, "SELECT 9;", MS);
    assert_eq!((open.at, open.text.as_str()), (8, ";\nSELECT 9;"));
    // 모듈은 `;`로 끝나지 않는다. `GO`가 없으면 넣은 문장이 본문이 된다.
    let module = "CREATE PROC p AS SELECT 1; -- 끝";
    let inserted = insert_after_statement(module, 2, "SELECT 9;", MS);
    assert_eq!(
        (inserted.at, inserted.text.as_str()),
        (module.len(), "\nGO\nSELECT 9;")
    );
    let closed = insert_after_statement(&format!("{module}\nGO\nSELECT 2"), 2, "SELECT 9;", MS);
    assert_eq!(
        (closed.at, closed.text.as_str()),
        (module.len() + 3, "\nSELECT 9;")
    );
}

#[test]
fn writes_without_where_are_risky() {
    let risk = |sql: &str| {
        let risks = find_risks(sql, MS);
        assert_eq!(risks.len(), 1, "{sql}");
        (risks[0].kind, risks[0].target.clone().unwrap_or_default())
    };
    for (sql, kind, target) in [
        (
            "UPDATE dbo.t SET a = 1",
            RiskKind::UpdateWithoutWhere,
            "dbo.t",
        ),
        (
            "UPDATE TOP (10) t SET a = 1",
            RiskKind::UpdateWithoutWhere,
            "t",
        ),
        ("DELETE t", RiskKind::DeleteWithoutWhere, "t"),
        (
            "DELETE FROM [a b].[t]]x]",
            RiskKind::DeleteWithoutWhere,
            "[a b].[t]]x]",
        ),
        (
            "DELETE TOP (5) PERCENT FROM t",
            RiskKind::DeleteWithoutWhere,
            "t",
        ),
        (
            "WITH x AS (SELECT a FROM t WHERE a = 1) DELETE FROM x",
            RiskKind::DeleteWithoutWhere,
            "x",
        ),
        ("TRUNCATE TABLE dbo.t", RiskKind::Truncate, "dbo.t"),
        ("DROP TABLE IF EXISTS dbo.t", RiskKind::Drop, "dbo.t"),
        ("DROP PROC p", RiskKind::Drop, "p"),
        ("DROP LOGIN u", RiskKind::Drop, "u"),
        ("DROP QUEUE q", RiskKind::Drop, "q"),
        ("ALTER TABLE t DROP COLUMN a", RiskKind::DropColumn, "t"),
        (
            "ALTER TABLE t DROP CONSTRAINT c, COLUMN a",
            RiskKind::DropColumn,
            "t",
        ),
    ] {
        assert_eq!(risk(sql), (kind, target.to_owned()), "{sql}");
    }
    for sql in [
        "UPDATE t SET a = 1 WHERE b = 2",
        "DELETE FROM t WHERE CURRENT OF c",
        "UPDATE STATISTICS t",
        "ALTER TABLE t DROP CONSTRAINT c",
        "ALTER TABLE t ADD CONSTRAINT f FOREIGN KEY (a) REFERENCES u (a) ON DELETE CASCADE ON UPDATE SET NULL",
        "MERGE t USING u ON t.id = u.id WHEN MATCHED THEN UPDATE SET a = 1 WHEN NOT MATCHED BY SOURCE THEN DELETE;",
        "GRANT DELETE, UPDATE ON t TO u",
        "SELECT 'DROP TABLE t', [DELETE FROM t], \"TRUNCATE TABLE t\" -- DROP TABLE t",
        "SELECT * FROM a INNER MERGE JOIN b ON a.x = b.x",
    ] {
        assert_eq!(kinds(sql), [], "{sql}");
    }
}

/// `;` 없이 이어 쓴 문장도 하나씩 본다. 뒤 문장의 `WHERE`를 빌려 오지 않는다.
#[test]
fn risks_are_found_between_unseparated_statements() {
    let sql = "SELECT 1\nDELETE FROM t\nSELECT * FROM u WHERE a = 1\nUPDATE t SET a = 1\nSET NOCOUNT ON\nSELECT 1 WHERE 1 = 1";
    assert_eq!(
        kinds(sql),
        [RiskKind::DeleteWithoutWhere, RiskKind::UpdateWithoutWhere]
    );
    let risk = &find_risks(sql, MS)[0];
    assert_eq!(&sql[risk.at..risk.at + 13], "DELETE FROM t");
    // 예약어로 시작하지 않는 문장(`RECEIVE`)의 `WHERE`도 빌려 오지 않는다.
    assert_eq!(
        kinds("BEGIN DELETE FROM t; RECEIVE * FROM q WHERE a = 1; END"),
        [RiskKind::DeleteWithoutWhere]
    );
    assert_eq!(
        kinds("IF 1 = 1 DELETE FROM t ELSE TRUNCATE TABLE t"),
        [RiskKind::DeleteWithoutWhere, RiskKind::Truncate]
    );
    assert_eq!(
        kinds("ALTER TABLE t ADD a int\nDROP TABLE u"),
        [RiskKind::Drop]
    );
    assert_eq!(
        kinds("BEGIN TRY DELETE FROM t; SELECT 1 WHERE 1 = 1 END TRY BEGIN CATCH END CATCH"),
        [RiskKind::DeleteWithoutWhere]
    );
}

#[test]
fn risks_inside_executed_text_are_found() {
    let sql = "EXEC ('SELECT ''a''; DROP TABLE t')";
    let risks = find_risks(sql, MS);
    assert_eq!(risks.len(), 1);
    assert_eq!(risks[0].kind, RiskKind::Drop);
    assert_eq!(&sql[risks[0].at..risks[0].at + 10], "DROP TABLE");
    assert_eq!(
        kinds("EXEC sp_executesql N'DELETE FROM t'"),
        [RiskKind::DeleteWithoutWhere]
    );
    assert_eq!(kinds("EXEC p 'DROP TABLE t'"), []);
    // `EXEC`를 생략한 꼴.
    assert_eq!(
        kinds("sp_executesql N'DELETE FROM t'"),
        [RiskKind::DeleteWithoutWhere]
    );
}

/// DML의 `OUTPUT`을 받아 넣는 문장은 괄호 안의 DML도 실행한다.
#[test]
fn risks_inside_composable_dml_are_found() {
    let sql = "INSERT INTO log SELECT * FROM (DELETE FROM t OUTPUT deleted.a) AS d WHERE a = 1";
    let risks = find_risks(sql, MS);
    assert_eq!(risks.len(), 1);
    assert_eq!(risks[0].kind, RiskKind::DeleteWithoutWhere);
    assert!(sql[risks[0].at..].starts_with("DELETE FROM t"));
    for sql in [
        "INSERT INTO log SELECT * FROM (DELETE FROM t OUTPUT deleted.a WHERE a = 1) AS d",
        "INSERT t SELECT a FROM u WHERE a IN (SELECT 1)",
        "CREATE TRIGGER r ON t AFTER UPDATE AS IF (UPDATE(a) OR UPDATE(b)) PRINT 'x'",
    ] {
        assert_eq!(kinds(sql), [], "{sql}");
    }
}

/// 붙여 쓴 숫자와 유니코드 공백 뒤의 문장도 본다.
#[test]
fn risks_after_numbers_and_odd_spaces_are_found() {
    for sql in [
        "SELECT 1DELETE FROM t",
        "SELECT 1.5e3DELETE FROM t",
        "DELETE\u{a0}FROM\u{a0}t",
        "SELECT 1\u{3000}DELETE t",
    ] {
        assert_eq!(kinds(sql), [RiskKind::DeleteWithoutWhere], "{sql}");
    }
}

#[test]
fn read_statements() {
    for sql in [
        "",
        "SELECT * FROM t",
        ";WITH x AS (SELECT 1 AS a) SELECT a FROM x",
        "DECLARE @a int = 1 SET @a = 2 SELECT @a",
        "IF 1 = 1 SELECT 1 ELSE PRINT 'x'",
        "BEGIN SELECT 1 END",
        "USE master",
        "SELECT * FROM a INNER MERGE JOIN b ON a.x = b.x",
        "EXEC sp_help 't'",
        "EXEC sys.sp_columns @table_name = N't'",
        "EXECUTE sp_executesql N'SELECT 1'",
    ] {
        assert!(is_read_only_sql(sql, MS), "{sql}");
    }
    for sql in [
        "SELECT * INTO #t FROM t",
        "SELECT 1 INSERT t VALUES (1)",
        "EXEC p",
        "p",
        "BEGIN TRAN",
        "COMMIT",
        "CREATE VIEW v AS SELECT 1 AS a",
        "EXEC ('DELETE FROM t')",
        "EXEC (@sql)",
        "SELECT 1 EXEC p",
        "SELECT * FROM OPENQUERY(srv, 'DELETE FROM t')",
        "MERGE t USING u ON 1 = 1 WHEN MATCHED THEN DELETE;",
        "DBCC CHECKIDENT ('t', RESEED)",
    ] {
        assert!(!is_read_only_sql(sql, MS), "{sql}");
    }
}

/// 읽기 전용에서 빠져나가는 길만 막는다. 서버가 거절하는 쓰기는 막지 않는다.
#[test]
fn statements_that_leave_read_only() {
    for sql in [
        "ROLLBACK",
        "ROLLBACK; INSERT t VALUES (1)",
        "SELECT 1 rollback tran SELECT 2",
        "BEGIN TRY SELECT 1 END TRY BEGIN CATCH ROLLBACK END CATCH",
        "EXEC dbo.my_report",
        "EXEC @rc = my_report",
        "EXECUTE my_report 1",
        "INSERT t EXEC p",
        "EXEC ('ROLLBACK; DELETE FROM t')",
        "EXEC ('SELECT ''--''; ROLLBACK; DELETE FROM t')",
        "EXEC ('ROLL' + 'BACK')",
        "EXEC (@sql)",
        "EXEC ('SELECT 1') AT other",
        "EXEC sp_executesql N'ROLLBACK'",
        "EXEC sp_executesql @sql",
        "EXEC sp_executesql @stmt = N'EXEC p'",
        "EXEC @proc 1",
        "EXEC srv.master.sys.sp_executesql N'SELECT 1'",
        "EXEC srv.master..sp_who",
        "SELECT * FROM OPENQUERY(srv, 'INSERT t VALUES (1); COMMIT; SELECT 1 AS a')",
        "SELECT * FROM OPENQUERY(srv, 'EXEC p')",
        "SELECT * FROM OPENROWSET('MSOLEDBSQL', 'Server=h;', 'DELETE FROM t') AS x",
        // 다음 배치의 머리글이 실행되지 않는다.
        "SET NOEXEC ON",
        "set nocount, noexec on",
        "SET FMTONLY ON",
        // 서버는 숫자와 글자 사이를 띄우지 않아도 나눠 읽고, 유니코드 공백도 공백으로 읽는다.
        "SELECT 1ROLLBACK INSERT t VALUES (1)",
        "SELECT 1\u{a0}ROLLBACK\u{3000}INSERT t VALUES (1)",
        // 실행하는 글의 첫 문장은 `EXEC` 없이 프로시저를 부른다.
        "EXEC ('dbo.escapes')",
        "EXEC ('/* x */ [dbo].[escapes] 1')",
        "EXEC sp_executesql N'dbo.escapes'",
        // 이름만 시스템 프로시저와 같다.
        "EXEC app.sp_columns",
        "EXEC db.app.sp_executesql N'SELECT 1'",
        // 보이는 글과 서버가 실행하는 글이 다르다.
        "EXEC (N'SELECT 1 ROLL\\\nBACK')",
        "EXEC (N'SELECT 1 ROLL\\\r\nBACK')",
        "EXEC ('SELECT 1 ROLLBAC\u{212a}')",
        "SET QUOTED_IDENTIFIER OFF; EXEC (\"ROLLBACK\")",
        "SELECT * FROM OPENQUERY(srv, \"DELETE FROM t SELECT 1 AS a\")",
        "SELECT * FROM OPENROWSET('MSOLEDBSQL', 'Server=h;', \"DELETE FROM t\") AS x",
        "SELECT * FROM OPENQUERY(srv, 'SELECT 1 EXE\u{ff23} p')",
        "EXEC sp_executesql @params = N'', @stmt = @sql",
        "EXEC sp_executesql @any = N'ROLLBACK'",
        "EXEC ('SELECT 1') AS LOGIN = 'x' AT other",
    ] {
        assert!(lifts_read_only(sql, MS), "{sql}");
    }
    for sql in [
        "SELECT 'ROLLBACK', [ROLLBACK] -- ROLLBACK",
        "INSERT t VALUES (1)",
        "DROP TABLE t",
        "COMMIT",
        "SAVE TRAN s",
        "EXEC sp_helptext 'v'",
        "EXEC master.sys.sp_who",
        "EXEC master..sp_who",
        "SELECT * FROM OPENQUERY(srv, 'SELECT ''a'' AS a')",
        "SELECT * FROM OPENROWSET(BULK 'f.csv', SINGLE_CLOB) AS x",
        "SELECT * FROM OPENROWSET('MSOLEDBSQL', 'Server=h;', d.dbo.t) AS x",
        "EXEC sp_executesql N'SELECT @a', N'@a int', @a = 1",
        "EXEC ('SELECT 1')",
        "EXEC (N'SELECT ''가격\\'' AS a')",
        "EXEC ('EXEC sp_help ''t''')",
        "EXEC ('sp_help ''t''')",
        "EXEC dbo.sp_help 't'",
        "here: SELECT 1",
        "SELECT noexec_at FROM t",
        "GRANT EXECUTE ON p TO u",
        "EXECUTE AS USER = 'u'",
        "SET TRANSACTION ISOLATION LEVEL SNAPSHOT",
    ] {
        assert!(!lifts_read_only(sql, MS), "{sql}");
    }
}

#[test]
fn commit_statements() {
    for sql in [
        "COMMIT",
        "commit tran x",
        "COMMIT TRANSACTION",
        "COMMIT WORK",
    ] {
        assert!(is_commit(sql, MS), "{sql}");
    }
    for sql in ["ROLLBACK", "END", "BEGIN TRAN", "[COMMIT]"] {
        assert!(!is_commit(sql, MS), "{sql}");
    }
}

#[test]
fn other_dialects_rules_do_not_apply() {
    assert_eq!(client_copy("COPY t FROM STDIN", MS), None);
    let columns = [ColumnInfo::new("a", "int", ColumnKind::Int)];
    assert_eq!(
        server_sort_sql("SELECT a FROM t", MS, &columns, 0, SortDirection::Ascending),
        None
    );
    assert_eq!(
        source_relation("SELECT * FROM [dbo].[t] AS x WHERE a = 1", MS),
        Some("[dbo].[t]")
    );
    assert_eq!(
        source_relation("SELECT * FROM a\nSELECT * FROM b", MS),
        None
    );
}

/// 힌트는 읽는 테이블을 바꾸지 않는다. 테이블이 둘이면 힌트가 있어도 둘이다.
#[test]
fn hints_keep_the_source() {
    for sql in [
        "SELECT * FROM t WITH (NOLOCK)",
        "SELECT * FROM t WITH (NOLOCK, INDEX(1)) WHERE a = 1",
        "SELECT * FROM t x WITH (NOLOCK) ORDER BY a OPTION (RECOMPILE)",
        "SELECT * FROM t AS x WITH (NOLOCK)",
        "SELECT * FROM t OPTION (MAXDOP 1)",
        "SELECT * FROM t limit WHERE limit.a = 1",
    ] {
        assert_eq!(source_relation(sql, MS), Some("t"), "{sql}");
    }
    for sql in [
        "SELECT * FROM t WITH (NOLOCK), u",
        "SELECT * FROM t x WITH (NOLOCK) JOIN u ON u.a = x.a",
        "SELECT * FROM t limit, u",
        "SELECT * FROM t PIVOT (MAX(a) FOR b IN ([1], [2])) p",
    ] {
        assert_eq!(source_relation(sql, MS), None, "{sql}");
    }
}

/// SSMS가 내보내는 모양의 배포 스크립트.
#[test]
fn deployment_script() {
    let procedure = "CREATE OR ALTER PROCEDURE dbo.move_order @id int AS\nBEGIN\n  SET NOCOUNT ON;\n\n  \
                     BEGIN TRY\n    BEGIN TRAN;\n    DELETE FROM dbo.a WHERE id = @id;\n    COMMIT;\n  \
                     END TRY\n  BEGIN CATCH\n    IF @@TRANCOUNT > 0 ROLLBACK;\n    THROW;\n  END CATCH\nEND";
    let update = "DECLARE @now datetime2 = SYSUTCDATETIME();\nUPDATE dbo.a SET moved = @now WHERE moved IS NULL;\n\n\
                  IF @@ROWCOUNT = 0\n  PRINT N'없음';\nELSE\nBEGIN\n  PRINT N'옮김'; SELECT @now;\nEND";
    let sql = format!(
        "USE [shop]\nGO\n/****** Object:  StoredProcedure ******/\nSET ANSI_NULLS ON\nGO\nSET QUOTED_IDENTIFIER ON\nGO\n\
         {procedure}\nGO\n\n{update}\nGO\nGRANT EXECUTE ON dbo.move_order TO app\nGO\n"
    );
    assert_eq!(
        statements(&sql),
        [
            "USE [shop]",
            "SET ANSI_NULLS ON",
            "SET QUOTED_IDENTIFIER ON",
            procedure,
            update,
            "GRANT EXECUTE ON dbo.move_order TO app"
        ]
    );
    assert_eq!(kinds(&sql), []);
}

/// 나누기와 판별이 글 길이에 비례하는지. 빈 줄로 나눈 문장, `;` 없이 이어 쓴 문장, 변수로 묶인 문장을 본다.
#[test]
#[ignore = "시간 측정용. release에서 손으로 돌린다"]
fn one_megabyte_is_linear() {
    for (name, head, line) in [
        ("나뉜 문장", "", "UPDATE t SET a = 'x;y' WHERE id = 1\n\n"),
        ("이어 쓴 문장", "", "UPDATE t SET a = 'x;y' WHERE id = 1\n"),
        (
            "묶인 문장",
            "DECLARE @a int;\n",
            "EXEC sp_help @objname = @a;\n\n",
        ),
        (
            "MERGE",
            "",
            "MERGE t USING u ON a = b WHEN MATCHED THEN DELETE;\n",
        ),
    ] {
        let sql = format!("{head}{}", line.repeat((1 << 20) / line.len() + 1));
        let started = std::time::Instant::now();
        let ranges = split_statements(&sql, MS);
        let split = started.elapsed();
        let risks = find_risks(&sql, MS).len();
        let blocked = lifts_read_only(&sql, MS);
        let total = started.elapsed();
        eprintln!(
            "{name}: 문장 {}개, 나누기 {split:?}, 판별까지 {total:?}",
            ranges.len()
        );
        assert_eq!((risks, blocked), (0, false), "{name}");
        assert!(total < std::time::Duration::from_millis(300), "{name}");
    }
}
