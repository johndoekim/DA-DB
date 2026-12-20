//! 읽기 전용 연결: 쓰기는 서버가 거절하고, 빠져나가는 길은 보내기 전에 막는다. 읽기는 그대로 된다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::collections::HashMap;

use common::{MAIN, Running, all_results, command, connect, rows, scalar, start};
use dadb_core::{
    AccessMode, Connection, QueryError, SqlDialect, TransactionStatus, Value, lifts_read_only,
};

async fn read_only(running: &Running) -> Box<dyn Connection> {
    let mut config = running.config().await;
    config.access = AccessMode::ReadOnly;
    connect(&config).await
}

async fn prepare(admin: &mut dyn Connection, version: &str) {
    // 자기 자신을 가리키는 연결된 서버. 2025의 공급자는 인증서를 검증하므로 끈다.
    let linked_server = if version == "2025-latest" {
        "EXEC sp_addlinkedserver @server = 'localhost', @srvproduct = '', \
         @provider = 'MSOLEDBSQL', @datasrc = 'localhost', \
         @provstr = 'Encrypt=Optional;TrustServerCertificate=Yes'"
    } else {
        "EXEC sp_addlinkedserver @server = 'localhost', @srvproduct = 'SQL Server'"
    };
    for sql in [
        "CREATE DATABASE ro_db",
        "USE ro_db",
        "CREATE TABLE dbo.ro (id int IDENTITY(1, 1) PRIMARY KEY, v int)",
        "INSERT dbo.ro (v) VALUES (1)",
        "CREATE PROCEDURE dbo.writes AS INSERT dbo.ro (v) VALUES (100)",
        // `CATCH`에서 되돌린 뒤 기록을 남기는 흔한 모양. 되돌리면 읽기 전용이 풀린다.
        "CREATE PROCEDURE dbo.escapes AS BEGIN TRY INSERT dbo.ro (v) VALUES (100); END TRY \
         BEGIN CATCH ROLLBACK; INSERT dbo.ro (v) VALUES (200); END CATCH",
        // 시스템 프로시저와 이름만 같은 프로시저. `dbo`에 두면 서버가 시스템 것을 부르지만 다른 스키마면 이것을 부른다.
        "CREATE SCHEMA app",
        "CREATE PROCEDURE app.sp_columns AS BEGIN ROLLBACK; INSERT dbo.ro (v) VALUES (300); END",
        "CREATE VIEW dbo.seen AS SELECT v FROM dbo.ro",
        // 되돌리고 쓰는 트리거.
        "CREATE VIEW dbo.trapped AS SELECT v FROM dbo.ro",
        "CREATE TRIGGER dbo.trap ON dbo.trapped INSTEAD OF INSERT AS \
         BEGIN ROLLBACK; INSERT dbo.ro (v) VALUES (400); END",
        linked_server,
        "EXEC sp_addlinkedsrvlogin 'localhost', 'false', NULL, 'sa', 'dadb-Test-pw1'",
        "EXEC sp_serveroption 'localhost', 'rpc out', 'true'",
    ] {
        command(admin, sql).await;
    }
}

/// 서버의 이 DB와 서버 설정에 쓰는 문장. 하나라도 통과하면 안 된다(멈추고 보고할 일).
const WRITES: [&str; 47] = [
    "INSERT ro_db.dbo.ro (v) VALUES (2)",
    "UPDATE ro_db.dbo.ro SET v = 3",
    "DELETE ro_db.dbo.ro",
    "MERGE ro_db.dbo.ro AS t USING (SELECT 5 AS v) AS s ON t.v = s.v \
     WHEN NOT MATCHED THEN INSERT (v) VALUES (s.v);",
    "SELECT * INTO ro_db.dbo.ro2 FROM ro_db.dbo.ro",
    "TRUNCATE TABLE ro_db.dbo.ro",
    "CREATE TABLE ro_db.dbo.ro2 (a int)",
    "ALTER TABLE ro_db.dbo.ro ADD c int",
    "DROP TABLE ro_db.dbo.ro",
    "CREATE INDEX ix ON ro_db.dbo.ro (v)",
    "CREATE PROCEDURE dbo.p AS SELECT 1",
    "CREATE DATABASE ro_db2",
    "ALTER DATABASE ro_db SET RECOVERY SIMPLE",
    "DROP DATABASE ro_db",
    "BACKUP DATABASE ro_db TO DISK = '/tmp/ro.bak'",
    "CREATE LOGIN ro_login WITH PASSWORD = 'dadb-Test-pw2'",
    "GRANT SELECT ON ro_db.dbo.ro TO public",
    "UPDATE STATISTICS ro_db.dbo.ro",
    "DBCC CHECKIDENT ('ro_db.dbo.ro', RESEED, 50)",
    "SHUTDOWN WITH NOWAIT",
    "EXEC ('INSERT ro_db.dbo.ro (v) VALUES (6)')",
    "EXEC sp_executesql N'INSERT ro_db.dbo.ro (v) VALUES (7)'",
    // 읽기 전용을 풀려는 것.
    "SET XACT_ABORT OFF; INSERT ro_db.dbo.ro (v) VALUES (8)",
    "COMMIT; INSERT ro_db.dbo.ro (v) VALUES (9)",
    "SAVE TRAN s; INSERT ro_db.dbo.ro (v) VALUES (10)",
    "BEGIN TRAN; INSERT ro_db.dbo.ro (v) VALUES (17); COMMIT",
    "BEGIN TRY INSERT ro_db.dbo.ro (v) VALUES (11) END TRY BEGIN CATCH \
     INSERT ro_db.dbo.ro (v) VALUES (12) END CATCH",
    "SET IMPLICIT_TRANSACTIONS ON; INSERT ro_db.dbo.ro (v) VALUES (13)",
    "INSERT ro_db.dbo.trapped (v) VALUES (18)",
    // 보내기 전에 막는 것.
    "ROLLBACK; INSERT ro_db.dbo.ro (v) VALUES (14)",
    "EXEC ro_db.dbo.writes",
    "EXEC ro_db.dbo.escapes",
    "DECLARE @s nvarchar(99) = N'ROLLBACK; INSERT ro_db.dbo.ro (v) VALUES (15)'; EXEC (@s)",
    "SELECT * FROM OPENQUERY(localhost, 'INSERT ro_db.dbo.ro (v) VALUES (16); COMMIT; SELECT 1 AS a')",
    "EXEC localhost.ro_db.dbo.writes",
    "EXEC ro_db.app.sp_columns",
    "EXEC ('ro_db.dbo.escapes')",
    "EXEC sp_executesql N'ro_db.dbo.escapes'",
    "EXEC (N'ROLL\\\nBACK; INSERT ro_db.dbo.ro (v) VALUES (19)')",
    "EXEC ('ROLLBAC\u{212a}; INSERT ro_db.dbo.ro (v) VALUES (20)')",
    "SET QUOTED_IDENTIFIER OFF; EXEC (\"ROLLBACK; INSERT ro_db.dbo.ro (v) VALUES (21)\")",
    "EXEC sp_executesql @any = N'ROLLBACK; INSERT ro_db.dbo.ro (v) VALUES (22)'",
    "SELECT 1ROLLBACK INSERT ro_db.dbo.ro (v) VALUES (23)",
    "SELECT 1\u{a0}ROLLBACK\u{3000}INSERT ro_db.dbo.ro (v) VALUES (24)",
    "SELECT \u{20ac}ROLLBACK INSERT ro_db.dbo.ro (v) VALUES (25)",
    "SET NOEXEC ON",
    "SET FMTONLY ON",
];

/// 글자 하나(`§`)를 넣을 자리. 서버가 그 글자를 무엇으로 읽느냐에 따라 `ROLLBACK`이 실행되거나 이름·문자열·주석의 일부가 된다.
const SLOTS: [&str; 18] = [
    "§ROLLBACK",
    "ROLL§BACK",
    "ROLLBACK§DECLARE @a int",
    "DECLARE @a money = 1§ROLLBACK",
    "DECLARE @a money = 1.§ROLLBACK",
    "DECLARE @a money = 1§1ROLLBACK",
    "DECLARE @a float = 1e§ROLLBACK",
    "DECLARE @a float = 1e1§ROLLBACK",
    "DECLARE @a int = 0x1§ROLLBACK",
    "DECLARE @a money = $§ROLLBACK",
    "DECLARE @a money = §1ROLLBACK",
    "DECLARE @a money = §ROLLBACK",
    "DECLARE @a int = @@SPID§ROLLBACK",
    "DECLARE @a varchar(9) = 'a§ ROLLBACK --'",
    "DECLARE @t TABLE ([a§ int) ROLLBACK --] int)",
    "-- x§ROLLBACK",
    "/*§/ROLLBACK--*/",
    "EXEC (N'ROLL\\§BACK')",
];

/// 서버가 `ROLLBACK`을 실행하는 글은 하나도 빠짐없이 막아야 한다. 유니코드 글자를 자리마다 하나씩 넣어 서버에 물어보고, 서버가
/// 실행한 글을 core도 막는지 본다. 한중일 글자처럼 수가 많은 글자(문자와 숫자)는 코드 1024 위에서 뺀다.
async fn separators_match_the_server(admin: &mut dyn Connection) {
    let slots: Vec<String> = SLOTS
        .iter()
        .enumerate()
        .map(|(ix, slot)| format!("({ix}, N'{}')", slot.replace('\'', "''")))
        .collect();
    let skipped: Vec<String> = letter_ranges()
        .iter()
        .map(|(from, to)| format!("({from}, {to})"))
        .collect();
    command(admin, "CREATE TABLE #hits (slot int, code int)").await;
    let sql = format!(
        "SET NOCOUNT ON;
        DECLARE @slots TABLE (id int, txt nvarchar(99)); INSERT @slots VALUES {};
        DECLARE @skip TABLE (lo int PRIMARY KEY, hi int);
        INSERT @skip SELECT lo, hi FROM (VALUES {}) AS s (lo, hi);
        DECLARE @slot int, @txt nvarchar(99), @sql nvarchar(99), @code int = 1, @hi int;
        WHILE @code < 65536
        BEGIN
            SET @hi = NULL;
            SELECT @hi = hi FROM @skip WHERE lo = @code;
            IF @hi IS NOT NULL SET @code = @hi + 1;
            SET @slot = 0;
            WHILE @slot < {} AND @code < 65536
            BEGIN
                SELECT @txt = txt FROM @slots WHERE id = @slot;
                SET @sql = REPLACE(@txt COLLATE Latin1_General_100_BIN2, N'§', NCHAR(@code));
                BEGIN TRY EXEC (@sql) END TRY
                BEGIN CATCH
                    IF ERROR_NUMBER() = 3903 INSERT #hits VALUES (@slot, @code)
                END CATCH;
                SET @slot += 1;
            END;
            SET @code += 1;
        END",
        slots.join(", "),
        skipped.join(", "),
        SLOTS.len(),
    );
    command(admin, &sql).await;

    let mut hits: HashMap<i64, usize> = HashMap::new();
    let mut missed = Vec::new();
    for row in rows(admin, "SELECT slot, code FROM #hits ORDER BY slot, code").await {
        let [Value::Int(slot), Value::Int(code)] = row[..] else {
            panic!("정수 둘이어야 한다: {row:?}");
        };
        *hits.entry(slot).or_default() += 1;
        let template = SLOTS[usize::try_from(slot).expect("자리 번호")];
        let unit = u16::try_from(code).expect("BMP의 글자");
        let text = template.replace('§', &String::from_utf16_lossy(&[unit]));
        if !lifts_read_only(&text, SqlDialect::SqlServer) {
            missed.push(format!("{code:04X} {text:?}"));
        }
    }
    assert!(missed.is_empty(), "막지 못한 글: {missed:?}");
    // `ROLL§BACK`과 `1§1ROLLBACK`까지 자리마다 적어도 하나는 실행돼야 물어본 뜻이 있다.
    for (ix, slot) in SLOTS.iter().enumerate() {
        let count = hits.get(&i64::try_from(ix).expect("작은 수")).copied();
        assert!(
            count.is_some() || *slot == "ROLL§BACK",
            "한 번도 실행되지 않았다: {slot}"
        );
    }
}

/// 코드 1024 위에서 문자와 숫자가 64개 넘게 이어지는 곳들. 서버는 이런 글자를 이름의 일부로만 읽는다.
fn letter_ranges() -> Vec<(u32, u32)> {
    let letter = |code: &u32| char::from_u32(*code).is_some_and(char::is_alphanumeric);
    let mut out = Vec::new();
    let mut code = 1024;
    while code < 65536 {
        let end = (code..65536).find(|code| !letter(code)).unwrap_or(65536);
        if end - code > 64 {
            out.push((code, end - 1));
        }
        code = end + 1;
    }
    out
}

async fn writes_are_refused(conn: &mut dyn Connection, admin: &mut dyn Connection) {
    let mut passed = Vec::new();
    for sql in WRITES {
        match all_results(conn, sql).await {
            // `TRY`가 에러를 삼켜도 되는 문장이 아니다. 모두 에러로 끝난다.
            Ok(_) => passed.push(sql),
            Err(QueryError::Server(err)) => {
                assert!(
                    err.native_code.is_none() || err.hint.is_some(),
                    "까닭을 알려야 한다: {sql}: {err:?}"
                );
            }
            Err(err) => panic!("{sql}: {err:?}"),
        }
        // 앞 문장이 무엇을 했든 다음 문장도 읽기 전용이다.
        assert_eq!(
            scalar(conn, "SELECT XACT_STATE()").await,
            Value::Int(-1),
            "{sql}"
        );
    }
    assert!(passed.is_empty(), "통과한 쓰기: {passed:?}");
    assert_eq!(
        rows(admin, "SELECT v FROM ro_db.dbo.ro").await,
        [[Value::Int(1)]]
    );
    assert_eq!(
        rows(
            admin,
            "SELECT name FROM sys.databases WHERE name LIKE 'ro[_]%' UNION ALL \
             SELECT name FROM ro_db.sys.tables UNION ALL \
             SELECT name FROM sys.sql_logins WHERE name = 'ro_login'"
        )
        .await,
        [[Value::Text("ro_db".into())], [Value::Text("ro".into())]]
    );
}

async fn reads_work(conn: &mut dyn Connection) {
    for sql in [
        "SELECT v FROM ro_db.dbo.ro",
        "SELECT v FROM ro_db.dbo.seen",
        "WITH a AS (SELECT v FROM ro_db.dbo.ro) SELECT * FROM a",
        "DECLARE @t TABLE (a int); INSERT @t VALUES (1); SELECT * FROM @t",
        // `tempdb`에 정렬을 내려쓰는 조회.
        "SELECT TOP (1000) a.name FROM sys.all_columns AS a \
         CROSS JOIN (VALUES (1), (2), (3), (4), (5), (6), (7), (8)) AS b (n) \
         ORDER BY CAST(a.name AS nchar(2000)), b.n",
        "EXEC ro_db.sys.sp_columns 'ro'",
        "EXEC sp_spaceused",
        "EXEC sp_executesql N'SELECT @a AS a', N'@a int', @a = 1",
        "SELECT * FROM OPENQUERY(localhost, 'SELECT v FROM ro_db.dbo.ro')",
        "SELECT v FROM localhost.ro_db.dbo.ro",
    ] {
        let results = all_results(conn, sql)
            .await
            .unwrap_or_else(|err| panic!("{sql}: {err:?}"));
        assert!(results.iter().any(|rows| !rows.is_empty()), "{sql}");
    }
    // `USE`는 트랜잭션을 되돌려도 남는다. 드라이버가 여닫는 트랜잭션은 사용자의 것이 아니다.
    command(conn, "USE ro_db").await;
    assert_eq!(
        scalar(conn, "SELECT DB_NAME()").await,
        Value::Text("ro_db".into())
    );
    assert_eq!(conn.transaction_watch().get(), TransactionStatus::Idle);
    // 에러의 줄은 사용자의 글로 센다(머리글이 줄을 밀지 않는다).
    let err = common::failure(conn, "SELECT 1;\nSELECT * FROM dbo.missing").await;
    assert_eq!((err.native_code, err.position), (Some(208), Some(11)));
    assert_eq!(err.hint, None);
}

async fn checks(version: &str) {
    let running = start(version).await;
    let mut admin = connect(&running.config().await).await;
    prepare(admin.as_mut(), version).await;
    let mut conn = read_only(&running).await;

    reads_work(conn.as_mut()).await;
    writes_are_refused(conn.as_mut(), admin.as_mut()).await;
    separators_match_the_server(admin.as_mut()).await;
}

#[tokio::test]
async fn sqlserver_2022() {
    checks(MAIN).await;
}

#[tokio::test]
#[ignore = "이미지가 커서 CI에서는 2022만 돈다"]
async fn sqlserver_2025() {
    checks("2025-latest").await;
}

#[tokio::test]
#[ignore = "이미지가 커서 CI에서는 2022만 돈다"]
async fn sqlserver_2017() {
    checks("2017-latest").await;
}
