//! MySQL·MariaDB 방언의 판정 표 테스트. 기대값은 모두 손으로 적은 값이다.

use super::{
    RiskKind, SqlDialect, client_copy, find_risks, is_commit, is_read_only_sql, lifts_read_only,
    split_statements, statements_to_run,
};

const MY: SqlDialect = SqlDialect::MySql;

#[test]
fn mysql_commit_statements() {
    for sql in ["COMMIT", "COMMIT WORK AND NO CHAIN", "/*!40101 COMMIT */"] {
        assert!(is_commit(sql, MY), "{sql}");
    }
    for sql in ["END", "XA COMMIT 'x'", "ROLLBACK", "`COMMIT`"] {
        assert!(!is_commit(sql, MY), "{sql}");
    }
}

fn kinds(sql: &str) -> Vec<RiskKind> {
    find_risks(sql, MY)
        .into_iter()
        .map(|risk| risk.kind)
        .collect()
}

fn statements(sql: &str) -> Vec<&str> {
    split_statements(sql, MY)
        .into_iter()
        .map(|range| &sql[range])
        .collect()
}

#[test]
fn mysql_backtick_and_hash_comment() {
    let sql = "SELECT `a;b` # x;\nFROM t; SELECT 2";

    assert_eq!(statements(sql), ["SELECT `a;b` # x;\nFROM t", "SELECT 2"]);
}

#[test]
fn mysql_backslash_escape_keeps_string() {
    let sql = r"SELECT 'a\';b'; SELECT 2";

    assert_eq!(statements(sql), [r"SELECT 'a\';b'", "SELECT 2"]);
}

#[test]
fn mysql_double_quote_is_string() {
    let sql = r#"DELETE FROM t WHERE x = "a;b""#;

    assert_eq!(statements(sql), [sql]);
    assert_eq!(kinds(sql), []);
    assert_eq!(kinds(r#"SELECT "DELETE FROM t""#), []);
}

#[test]
fn mysql_dash_dash_needs_space() {
    assert_eq!(
        statements("SELECT 1--1; SELECT 2"),
        ["SELECT 1--1", "SELECT 2"]
    );
    assert_eq!(
        statements("SELECT 1 -- ;x\n; SELECT 2"),
        ["SELECT 1", "SELECT 2"]
    );
    assert_eq!(
        statements("SELECT 1 --\t;x\n; SELECT 2"),
        ["SELECT 1", "SELECT 2"]
    );
}

#[test]
fn mysql_executable_comment_is_code() {
    assert_eq!(kinds("/*!40101 DROP TABLE t */"), [RiskKind::Drop]);
    assert_eq!(kinds("/*! DROP TABLE t */"), [RiskKind::Drop]);
    assert_eq!(kinds("/*M!100101 TRUNCATE t */"), [RiskKind::Truncate]);
    assert_eq!(kinds("/* DROP TABLE t */ SELECT 1"), []);
    assert_eq!(kinds("SELECT /*+ NO_INDEX(t) */ * FROM t"), []);
    assert_eq!(
        statements("/*!40101 SET NAMES utf8mb4 */; SELECT 1"),
        ["/*!40101 SET NAMES utf8mb4 */", "SELECT 1"]
    );
}

#[test]
fn mysql_prefixed_strings_are_one_token() {
    assert_eq!(kinds("SELECT X'44524f50'"), []);
    assert_eq!(
        statements("SELECT N'a;b', B'0101', _utf8mb4'c;d'; SELECT 2"),
        ["SELECT N'a;b', B'0101', _utf8mb4'c;d'", "SELECT 2"]
    );
}

#[test]
fn mysql_procedure_body_is_one_statement() {
    let create = "CREATE PROCEDURE p() BEGIN DECLARE x INT; IF x THEN SET x = 1; END IF; \
                  CASE x WHEN 1 THEN SET x = 2; END CASE; SELECT CASE WHEN x THEN 1 END; \
                  lbl: LOOP LEAVE lbl; END LOOP lbl; WHILE x DO SET x = 0; END WHILE; \
                  REPEAT SET x = 1; UNTIL x END REPEAT; BEGIN SELECT 1; END; END";
    let sql = format!("{create}; SELECT 2");

    assert_eq!(statements(&sql), [create, "SELECT 2"]);
}

#[test]
fn mysql_trigger_and_event_bodies() {
    let trigger = "CREATE DEFINER = CURRENT_USER TRIGGER tr BEFORE INSERT ON t FOR EACH ROW \
                   BEGIN SET NEW.a = 1; SET NEW.b = 2; END";
    let event = "CREATE EVENT e ON SCHEDULE EVERY 1 DAY DO BEGIN DELETE FROM t; END";
    let one_line = "CREATE TRIGGER tr2 BEFORE INSERT ON t FOR EACH ROW SET NEW.a = 1";
    let function = "CREATE FUNCTION f() RETURNS INT DETERMINISTIC RETURN 1";
    let sql = format!("{trigger}; {event}; {one_line}; {function}; SELECT 3");

    assert_eq!(
        statements(&sql),
        [trigger, event, one_line, function, "SELECT 3"]
    );
}

/// `ALTER TABLE … TRUNCATE PARTITION`은 그 파티션의 행을 모두 지운다(#75, 27-13).
#[test]
fn mysql_truncate_partition_asks() {
    assert_eq!(
        kinds("ALTER TABLE t TRUNCATE PARTITION p0"),
        [RiskKind::Truncate]
    );
    assert_eq!(
        kinds("ALTER TABLE t TRUNCATE PARTITION ALL"),
        [RiskKind::Truncate]
    );
    let risks = find_risks("ALTER TABLE `주문` TRUNCATE PARTITION p0, p1", MY);
    assert_eq!(risks[0].target.as_deref(), Some("`주문`"));
    for sql in [
        "ALTER TABLE t ANALYZE PARTITION p0",
        "ALTER TABLE t REBUILD PARTITION p0",
        "ALTER TABLE t ADD COLUMN `truncate` INT",
    ] {
        assert_eq!(kinds(sql), [], "{sql}");
    }
}

/// 본문 모드는 `CREATE`·`ALTER` 다음 객체 종류가 저장 프로그램일 때만 켠다. 이름이 `event`·`begin`·`end`인 테이블과
/// 열은 문장을 묶지 않는다(#75, 27-14).
#[test]
fn mysql_names_event_begin_end_split() {
    let sql = "CREATE TABLE event (begin INT, end INT); INSERT INTO event VALUES (1, 2); \
               SELECT begin, end FROM event";
    assert_eq!(
        statements(sql),
        [
            "CREATE TABLE event (begin INT, end INT)",
            "INSERT INTO event VALUES (1, 2)",
            "SELECT begin, end FROM event"
        ]
    );
    assert_eq!(
        statements("ALTER TABLE event ADD COLUMN x INT; SELECT 1"),
        ["ALTER TABLE event ADD COLUMN x INT", "SELECT 1"]
    );
    let view = "CREATE OR REPLACE ALGORITHM = MERGE DEFINER = 'root'@'%' SQL SECURITY DEFINER \
                VIEW event AS SELECT 1 AS begin";
    assert_eq!(statements(&format!("{view}; SELECT 2")), [view, "SELECT 2"]);
    // 객체 종류 앞에 붙는 말(`OR REPLACE`, 정의자, `AGGREGATE`)은 건너뛴다.
    for program in [
        "CREATE OR REPLACE DEFINER = 'root'@'localhost' PROCEDURE p(begin INT) BEGIN SELECT 1; END",
        "CREATE DEFINER=root@localhost FUNCTION f() RETURNS INT BEGIN RETURN 1; END",
        "CREATE DEFINER = `root`@`%` EVENT e ON SCHEDULE EVERY 1 DAY DO BEGIN SELECT 1; END",
        "CREATE DEFINER = CURRENT_USER() TRIGGER tr BEFORE INSERT ON t FOR EACH ROW \
         BEGIN SELECT 1; END",
        "CREATE AGGREGATE FUNCTION g(x INT) RETURNS INT BEGIN \
         DECLARE CONTINUE HANDLER FOR NOT FOUND RETURN 0; LOOP FETCH GROUP NEXT ROW; END LOOP; END",
        "ALTER DEFINER = root@'%' EVENT e DO BEGIN SELECT 1; END",
        "/*!50003 CREATE*/ /*!50017 DEFINER=`root`@`localhost`*/ /*!50003 TRIGGER tr \
         BEFORE INSERT ON t FOR EACH ROW BEGIN SET NEW.a = 1; END */",
    ] {
        assert_eq!(
            statements(&format!("{program}; SELECT 2")),
            [program, "SELECT 2"]
        );
    }
}

/// 본문 안에서 `.` 뒤 이름과 따옴표 이름의 `begin`·`end`는 블록이 아니다(#75, 27-14).
#[test]
fn mysql_trigger_body_with_dotted_end() {
    for trigger in [
        "CREATE TRIGGER t BEFORE INSERT ON x FOR EACH ROW BEGIN SET NEW.end = 1; END",
        "CREATE TRIGGER t BEFORE INSERT ON x FOR EACH ROW BEGIN SET NEW.`begin` = 1; END",
        "CREATE TRIGGER t BEFORE INSERT ON x FOR EACH ROW BEGIN UPDATE y SET y.case = 1 WHERE y.id = 1; END",
        "CREATE TRIGGER t BEFORE INSERT ON x FOR EACH ROW SET NEW.begin = 1",
    ] {
        assert_eq!(
            statements(&format!("{trigger}; SELECT 1")),
            [trigger, "SELECT 1"]
        );
    }
}

#[test]
fn mysql_begin_not_atomic_block() {
    let block = "BEGIN NOT ATOMIC DECLARE x INT DEFAULT 1; SELECT x; END";
    let sql = format!("{block}; SELECT 2");

    assert_eq!(statements(&sql), [block, "SELECT 2"]);
}

#[test]
fn mysql_begin_transaction_is_not_block() {
    assert_eq!(
        statements("BEGIN; UPDATE t SET a = 1 WHERE b = 1; COMMIT"),
        ["BEGIN", "UPDATE t SET a = 1 WHERE b = 1", "COMMIT"]
    );
    assert_eq!(
        statements("BEGIN WORK; SELECT 1"),
        ["BEGIN WORK", "SELECT 1"]
    );
}

#[test]
fn mysql_cursor_picks_procedure_as_one_statement() {
    let sql = "SELECT 1;\nCREATE PROCEDURE p() BEGIN SELECT 2; SELECT 3; END;\nSELECT 4";
    let cursor = sql.find("SELECT 3").expect("문장이 있다");

    let picked = statements_to_run(sql, cursor..cursor, MY);

    assert_eq!(picked.len(), 1);
    assert_eq!(
        &sql[picked[0].clone()],
        "CREATE PROCEDURE p() BEGIN SELECT 2; SELECT 3; END"
    );
}

#[test]
fn mysql_multi_table_update_without_where() {
    assert_eq!(
        kinds("UPDATE a, b SET a.x = b.x"),
        [RiskKind::UpdateWithoutWhere]
    );
    assert_eq!(
        kinds("UPDATE a JOIN b ON a.id = b.id SET a.x = b.x"),
        [RiskKind::UpdateWithoutWhere]
    );
    assert_eq!(kinds("UPDATE a, b SET a.x = b.x WHERE a.id = b.id"), []);
}

#[test]
fn mysql_delete_join_without_where() {
    assert_eq!(
        kinds("DELETE a FROM a JOIN b ON a.id = b.id"),
        [RiskKind::DeleteWithoutWhere]
    );
    assert_eq!(
        kinds("DELETE FROM t ORDER BY id LIMIT 10"),
        [RiskKind::DeleteWithoutWhere]
    );
    assert_eq!(
        kinds("DELETE a FROM a JOIN b ON a.id = b.id WHERE b.x = 1"),
        []
    );
}

#[test]
fn mysql_targets_skip_modifiers() {
    let cases = [
        (
            "UPDATE LOW_PRIORITY IGNORE `shop`.`order` SET a = 1",
            Some("`shop`.`order`"),
        ),
        ("DELETE LOW_PRIORITY QUICK IGNORE FROM t", Some("t")),
        ("DROP TEMPORARY TABLE IF EXISTS tmp", Some("tmp")),
        ("DROP EVENT e", Some("e")),
    ];
    for (sql, expected) in cases {
        let risks = find_risks(sql, MY);
        assert_eq!(risks.len(), 1, "{sql}");
        assert_eq!(risks[0].target.as_deref(), expected, "{sql}");
    }
}

#[test]
fn mysql_drop_column_variants() {
    assert_eq!(kinds("ALTER TABLE t DROP c"), [RiskKind::DropColumn]);
    assert_eq!(kinds("ALTER TABLE t DROP COLUMN c"), [RiskKind::DropColumn]);
    assert_eq!(
        kinds("ALTER TABLE t ADD d INT, DROP `c`"),
        [RiskKind::DropColumn]
    );
    for safe in [
        "ALTER TABLE t DROP INDEX i",
        "ALTER TABLE t DROP KEY i",
        "ALTER TABLE t DROP PRIMARY KEY",
        "ALTER TABLE t DROP FOREIGN KEY f",
        "ALTER TABLE t DROP CHECK c",
        "ALTER TABLE t DROP CONSTRAINT c",
        "ALTER TABLE t ALTER c DROP DEFAULT",
        "ALTER TABLE t DROP SYSTEM VERSIONING",
    ] {
        assert_eq!(kinds(safe), [], "{safe}");
    }
    assert_eq!(kinds("ALTER TABLE t DROP PARTITION p0"), [RiskKind::Drop]);
}

#[test]
fn mysql_prepare_from_string_is_checked() {
    assert_eq!(
        kinds("PREPARE s FROM 'DELETE FROM t'"),
        [RiskKind::DeleteWithoutWhere]
    );
    assert_eq!(kinds("PREPARE s FROM 'DELETE FROM t WHERE id = ?'"), []);
    assert_eq!(kinds("PREPARE s FROM @sql"), []);
}

#[test]
fn mariadb_analyze_statement_runs() {
    assert_eq!(
        kinds("ANALYZE DELETE FROM t"),
        [RiskKind::DeleteWithoutWhere]
    );
    assert_eq!(
        kinds("ANALYZE FORMAT=JSON UPDATE t SET a = 1"),
        [RiskKind::UpdateWithoutWhere]
    );
    assert_eq!(kinds("ANALYZE TABLE t"), []);
    assert_eq!(kinds("ANALYZE NO_WRITE_TO_BINLOG TABLE t"), []);
    assert_eq!(
        kinds("EXPLAIN ANALYZE DELETE FROM t"),
        [RiskKind::DeleteWithoutWhere]
    );
    assert_eq!(kinds("EXPLAIN DELETE FROM t"), []);
    // MySQL에서 DESCRIBE·DESC는 EXPLAIN과 같은 낱말이다. ANALYZE를 붙이면 뒤 문장을 실행한다.
    assert_eq!(
        kinds("DESC ANALYZE DELETE a FROM a JOIN b ON a.id = b.id"),
        [RiskKind::DeleteWithoutWhere]
    );
    assert_eq!(
        kinds("DESCRIBE ANALYZE UPDATE a, b SET a.x = b.x"),
        [RiskKind::UpdateWithoutWhere]
    );
    assert_eq!(
        kinds("DESC ANALYZE FORMAT=TREE DELETE FROM t"),
        [RiskKind::DeleteWithoutWhere]
    );
    assert_eq!(kinds("DESC FORMAT=TREE DELETE FROM t"), []);
    assert_eq!(kinds("DESCRIBE DELETE FROM t"), []);
}

#[test]
fn mysql_do_is_not_a_block() {
    assert_eq!(kinds("DO SLEEP(1)"), []);
    assert_eq!(kinds("DO 'DELETE FROM t'"), []);
}

#[test]
fn mysql_read_only_statements() {
    let reads = [
        "SHOW TABLES",
        "DESC t",
        "DESCRIBE t",
        "SELECT 1",
        "EXPLAIN SELECT 1",
        "EXPLAIN FORMAT=TREE SELECT 1",
        "EXPLAIN ANALYZE SELECT 1",
        "DESC ANALYZE SELECT 1",
        "DESCRIBE FORMAT=TREE SELECT 1",
        "DESC FORMAT=JSON DELETE FROM t",
        "TABLE t",
        "VALUES ROW(1)",
        "WITH x AS (SELECT 1) SELECT * FROM x",
        "SELECT * FROM t FOR UPDATE",
    ];
    for sql in reads {
        assert!(is_read_only_sql(sql, MY), "{sql}");
    }
    let writes = [
        "SELECT 1 INTO OUTFILE '/tmp/x'",
        "SELECT 1 INTO @x",
        "EXPLAIN ANALYZE DELETE FROM t WHERE id = 1",
        "DESC ANALYZE DELETE FROM t WHERE id = 1",
        "DESCRIBE ANALYZE UPDATE t SET a = 1 WHERE id = 1",
        "ANALYZE DELETE FROM t WHERE id = 1",
        "REPLACE INTO t VALUES (1)",
        "CALL p()",
        "USE db",
        "LOAD DATA INFILE '/tmp/x' INTO TABLE t",
    ];
    for sql in writes {
        assert!(!is_read_only_sql(sql, MY), "{sql}");
    }
}

#[test]
fn mysql_lifts_read_only() {
    let lifting = [
        "SET SESSION TRANSACTION READ WRITE",
        "SET TRANSACTION READ WRITE",
        "START TRANSACTION READ WRITE",
        "SET tx_read_only = 0",
        "SET @@transaction_read_only = OFF",
        "SET @@SESSION.tx_read_only = 0",
        "PREPARE s FROM 'SET SESSION transaction_read_only = 0'",
        "/*!80000 SET SESSION TRANSACTION READ WRITE */",
    ];
    for sql in lifting {
        assert!(lifts_read_only(sql, MY), "{sql}");
    }
    let harmless = [
        "SHOW VARIABLES LIKE 'tx_read_only'",
        "SELECT @@transaction_read_only",
        "SET SESSION TRANSACTION READ ONLY",
        "START TRANSACTION READ ONLY",
        "SELECT 1 # READ WRITE",
    ];
    for sql in harmless {
        assert!(!lifts_read_only(sql, MY), "{sql}");
    }
}

#[test]
fn mysql_has_no_client_copy() {
    assert_eq!(
        client_copy("LOAD DATA LOCAL INFILE 'x' INTO TABLE t", MY),
        None
    );
    assert_eq!(client_copy("COPY t FROM STDIN", MY), None);
}

#[test]
fn mysqldump_style_executable_comments() {
    let risks = find_risks("DROP TABLE /*!32312 IF EXISTS*/ `t`", MY);
    assert_eq!(risks.len(), 1);
    assert_eq!(risks[0].kind, RiskKind::Drop);
    assert_eq!(risks[0].target.as_deref(), Some("`t`"));

    let create = "/*!50003 CREATE*/ /*!50003 PROCEDURE p() BEGIN SELECT 1; SELECT 2; END */";
    let sql = format!("{create}; SELECT 3");
    assert_eq!(statements(&sql), [create, "SELECT 3"]);
}

/// MySQL 드라이버는 서버의 `autocommit`을 쓴다. 트랜잭션 명령만 거짓이다(#63).
#[test]
fn mysql_begins_implicitly_only_skips_transaction_words() {
    let begins = |sql| super::begins_implicitly(sql, SqlDialect::MySql);
    assert!(begins("INSERT INTO t VALUES (1)"));
    assert!(begins("CREATE TABLE t (a int)"));
    for sql in [
        "BEGIN",
        "START TRANSACTION",
        "COMMIT",
        "ROLLBACK",
        "SAVEPOINT s",
    ] {
        assert!(!begins(sql), "{sql}");
    }
}

/// `DELIMITER`는 mysql 클라이언트의 명령이라 서버에 보내지 않는다(#76, 27-7). mysqldump가 루틴을 이렇게 쓴다.
#[test]
fn delimiter_changes_the_statement_end() {
    let body = "CREATE PROCEDURE p()\nBEGIN\n  SELECT 1;\n  SELECT '//', 2;\nEND";
    let sql = format!(
        "DROP PROCEDURE IF EXISTS p;\nDELIMITER //\n{body} //\nSELECT 3; //\n  delimiter ;  \nSELECT 4; SELECT 5"
    );
    assert_eq!(
        statements(&sql),
        [
            "DROP PROCEDURE IF EXISTS p",
            body,
            "SELECT 3;",
            "SELECT 4",
            "SELECT 5"
        ]
    );
    // `DELIMITER ;`로 돌아오면 `;`는 다시 본문 안에서 나누지 않는다.
    let back = "DELIMITER //\nSELECT 1//\nDELIMITER ;\nCREATE PROCEDURE q() BEGIN SELECT 1; SELECT 2; END; SELECT 3";
    assert_eq!(
        statements(back),
        [
            "SELECT 1",
            "CREATE PROCEDURE q() BEGIN SELECT 1; SELECT 2; END",
            "SELECT 3"
        ]
    );
    let dump = "DELIMITER ;;\n/*!50003 CREATE*/ /*!50003 TRIGGER g BEFORE INSERT ON t FOR EACH ROW SET NEW.a = 1 */;;\nDELIMITER ;\nSELECT 1";
    assert_eq!(statements(dump).len(), 2);
    // 본문을 잘못 세어도 바꾼 구분 글자에서는 늘 나눈다.
    assert_eq!(
        statements("DELIMITER $$\nCREATE EVENT e DO BEGIN SELECT 1 $$\nSELECT 2"),
        ["CREATE EVENT e DO BEGIN SELECT 1", "SELECT 2"]
    );
    assert_eq!(kinds("DELIMITER //\nDROP TABLE t//"), [RiskKind::Drop]);
    // `$`는 단어에 드는 글자지만, 클라이언트는 단어 안에서도 구분 글자를 찾는다.
    assert_eq!(
        statements("DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$\nSELECT 2$$"),
        ["CREATE PROCEDURE p() BEGIN SELECT 1; END", "SELECT 2"]
    );
}

#[test]
fn delimiter_is_a_command_only_at_a_statement_line_start() {
    for sql in [
        "SELECT delimiter FROM t",
        "SELECT\nDELIMITER //",
        "SELECT '\nDELIMITER //\n'",
        "DELIMITER",
        "SELECT 1; DELIMITER //",
    ] {
        let words = super::lexer::tokenize(sql, MY);
        assert!(
            words
                .iter()
                .all(|token| token.kind != super::lexer::TokenKind::Separator),
            "{sql}"
        );
    }
    // 커서로 고르는 문장에도 구분 글자는 들지 않는다.
    let sql = "DELIMITER //\nCALL p(1);//\nDELIMITER ;";
    let cursor = sql.find("CALL").unwrap();
    let ranges = statements_to_run(sql, cursor..cursor, MY);
    assert_eq!(&sql[ranges[0].clone()], "CALL p(1);");
}
