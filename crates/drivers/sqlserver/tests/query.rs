//! 실행: 결과 집합 여럿, 행 수, 서버 에러, 묶음 받기. 컨테이너 하나에서 차례로 본다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

#[path = "../../../core/tests/common/format_samples.rs"]
mod format_samples;

#[allow(dead_code, reason = "드라이버마다 쓰는 도우미가 다르다")]
#[path = "../../../core/tests/common/server_filter.rs"]
mod server_filter;

use std::time::Duration;

use common::{
    CHUNK, MAIN, all_results, command, connect, failure, remaining_rows, rows, scalar, start,
};
use dadb_core::{
    ChunkLimit, Connection, Execution, FilterOp, FixedOffset, QueryError, ResultStream, RowFilter,
    ServerView, SortDirection, SqlDialect, Value, statements_to_run,
};

fn text(value: &str) -> Value {
    Value::Text(value.into())
}

fn int(value: i64) -> Value {
    Value::Int(value)
}

async fn open<'c>(conn: &'c mut dyn Connection, sql: &str) -> Box<dyn ResultStream + 'c> {
    match conn.execute(sql).await.expect("실행해야 한다") {
        Execution::Rows(stream) => stream,
        Execution::Command { .. } => panic!("열이 있는 결과여야 한다: {sql}"),
    }
}

/// 배치 하나의 결과를 차례로 받는다. 사이의 열 없는 문장은 건너뛰고 행이 없는 결과도 준다.
async fn batch_returns_every_result(conn: &mut dyn Connection) {
    let sql = "DECLARE @n int = 3; CREATE TABLE #r (a int); INSERT #r VALUES (1), (2); \
               SELECT a FROM #r ORDER BY a; PRINT 'x'; SELECT @n AS n, NULL AS z; \
               SELECT a FROM #r WHERE 1 = 0; DROP TABLE #r";
    assert_eq!(
        all_results(conn, sql).await.expect("실행해야 한다"),
        [
            vec![vec![int(1)], vec![int(2)]],
            vec![vec![int(3), Value::Null]],
            Vec::new(),
        ]
    );

    let mut stream = open(conn, "SELECT 1 AS a; SELECT 2 AS [b c], 3 AS b, 4").await;
    let names = |stream: &dyn ResultStream| -> Vec<String> {
        stream
            .columns()
            .iter()
            .map(|c| c.name.to_string())
            .collect()
    };
    assert_eq!(names(stream.as_ref()), ["a"]);
    remaining_rows(stream.as_mut())
        .await
        .expect("행을 받아야 한다");
    assert!(
        stream
            .next_result()
            .await
            .expect("다음 결과로 넘어가야 한다")
    );
    assert_eq!(names(stream.as_ref()), ["b c", "b", ""]);
    remaining_rows(stream.as_mut())
        .await
        .expect("행을 받아야 한다");
    assert!(
        !stream
            .next_result()
            .await
            .expect("다음 결과로 넘어가야 한다")
    );
    assert!(
        !stream
            .next_result()
            .await
            .expect("다음 결과로 넘어가야 한다"),
        "다시 물어도 없다"
    );
}

/// 커서의 행 하나도 결과 하나다. 서버가 함께 보내는 숨긴 열(`ROWSTAT`)은 보이지 않는다.
async fn cursor_rows_are_results(conn: &mut dyn Connection) {
    command(
        conn,
        "DECLARE c CURSOR GLOBAL FOR SELECT * FROM (VALUES (1), (2)) AS t (a); OPEN c",
    )
    .await;
    assert_eq!(
        all_results(conn, "FETCH c; FETCH c; FETCH c")
            .await
            .expect("실행해야 한다"),
        [vec![vec![int(1)]], vec![vec![int(2)]], Vec::new()]
    );
    command(conn, "CLOSE c; DEALLOCATE c").await;
}

async fn procedure_returns_every_result(conn: &mut dyn Connection) {
    command(
        conn,
        "CREATE PROCEDURE dbo.two @x int AS BEGIN PRINT 'start'; SELECT @x AS x; \
         UPDATE dbo.counted SET a = a; SELECT name FROM sys.schemas WHERE name = 'dbo'; RETURN 5; END",
    )
    .await;
    assert_eq!(
        all_results(conn, "DECLARE @r int; EXEC @r = dbo.two 7; SELECT @r")
            .await
            .expect("실행해야 한다"),
        [[[int(7)]], [[text("dbo")]], [[int(5)]]]
    );
}

/// 영향받은 행 수는 배치의 문장들을 더한 것이다. 배치가 알려 주지 않으면 프로시저 안의 문장을 더한다.
async fn affected_rows_are_added(conn: &mut dyn Connection) {
    for (sql, expected) in [
        ("CREATE TABLE dbo.counted (a int)", None),
        ("INSERT dbo.counted VALUES (1), (2), (3)", Some(3)),
        (
            "UPDATE dbo.counted SET a = 5 WHERE a = 1; DELETE dbo.counted WHERE a = 2",
            Some(2),
        ),
        ("UPDATE dbo.counted SET a = 0 WHERE a = 99", Some(0)),
        (
            "SET NOCOUNT ON; UPDATE dbo.counted SET a = a; SET NOCOUNT OFF",
            None,
        ),
        ("DECLARE @a int = 1", None),
        (
            "CREATE PROCEDURE dbo.touch AS BEGIN UPDATE dbo.counted SET a = a; \
             UPDATE TOP (1) dbo.counted SET a = a; END",
            None,
        ),
        ("EXEC dbo.touch", Some(3)),
        ("EXEC dbo.touch; DELETE dbo.counted WHERE a = 5", Some(1)),
    ] {
        assert_eq!(command(conn, sql).await, expected, "{sql}");
    }
}

async fn errors_tell_where_and_why(conn: &mut dyn Connection) {
    // 위치는 에러가 난 줄의 첫 글자다(1부터 세는 글자 수).
    let err = failure(conn, "SELECT '한글';\n\n  SELECT * FROM dbo.missing;").await;
    assert_eq!(err.native_code, Some(208));
    assert!(err.message.contains("dbo.missing"), "{}", err.message);
    assert_eq!(err.position, Some(17));

    let err = failure(conn, "SELECT 1 +").await;
    assert_eq!((err.native_code, err.position), (Some(102), None));

    let err = failure(conn, "THROW 50001, N'한글 에러', 1").await;
    assert_eq!(
        (err.native_code, &*err.message),
        (Some(50_001), "한글 에러")
    );

    // 프로시저 안의 줄은 사용자의 글에 없다. 위치 대신 이름과 줄을 알린다.
    command(
        conn,
        "CREATE PROCEDURE dbo.fails AS\nSELECT 1;\nSELECT 1/0;",
    )
    .await;
    let err = failure(conn, "SELECT 1;\nEXEC dbo.fails").await;
    assert_eq!((err.native_code, err.position), (Some(8_134), None));
    let detail = err.detail.expect("까닭이 있다");
    assert!(
        detail.contains("dbo.fails") && detail.contains('3'),
        "{detail}"
    );

    // 만들려는 프로시저의 문법 에러에는 그 이름이 붙지만 줄은 사용자의 글에 있다.
    let err = failure(
        conn,
        "-- 앞\nCREATE PROCEDURE dbo.broken AS\nSELECT 1 FROM WHERE",
    )
    .await;
    assert_eq!((err.native_code, err.position), (Some(156), Some(37)));

    // 함께 온 에러와 알림도 보인다.
    let err = failure(
        conn,
        "PRINT N'앞의 알림'; ALTER TABLE dbo.missing ADD CONSTRAINT c CHECK (a > 0)",
    )
    .await;
    assert!(
        err.detail
            .expect("자세한 설명이 있어야 한다")
            .contains("앞의 알림")
    );
    let err = failure(
        conn,
        "CREATE TABLE dbo.bad (a int REFERENCES dbo.missing (b))",
    )
    .await;
    assert_eq!(err.native_code, Some(1_767));
    assert!(
        err.detail
            .expect("자세한 설명이 있어야 한다")
            .contains("1750"),
        "뒤따른 에러의 번호"
    );

    // 서버가 에러가 아니라 알림으로 거절하는 문장도 실패다.
    let err = failure(conn, "BEGIN TRAN; SHUTDOWN WITH NOWAIT").await;
    assert_eq!(err.native_code, Some(6_007));
    // `CATCH`가 삼킨 에러는 실패가 아니다.
    let caught = "BEGIN TRY SELECT 1 / 0 END TRY BEGIN CATCH IF @@TRANCOUNT > 0 ROLLBACK END CATCH";
    assert_eq!(
        all_results(conn, caught).await.expect("실행해야 한다"),
        [Vec::<Vec<Value>>::new()]
    );

    // 연결은 그대로 쓴다.
    assert_eq!(scalar(conn, "SELECT 1").await, int(1));
}

/// `XACT_ABORT`가 꺼져 있으면 서버는 에러 뒤의 문장도 실행한다. 받은 결과를 다 보이고 그 사실과 에러를 알린다.
async fn results_around_an_error_are_kept(conn: &mut dyn Connection) {
    let mut stream = open(conn, "SELECT 1; SELECT 1/0; SELECT 3").await;
    let mut seen = Vec::new();
    let err = loop {
        seen.push(remaining_rows(stream.as_mut()).await);
        match stream.next_result().await {
            Ok(true) => {}
            Ok(false) => break None,
            Err(err) => break Some(err),
        }
    };
    drop(stream);
    let (last, before) = seen.split_last().expect("결과가 있어야 한다");
    assert_eq!(*before[0].as_ref().expect("행을 받아야 한다"), [[int(1)]]);
    let none = Vec::<Vec<Value>>::new();
    assert_eq!(*before[1].as_ref().expect("행을 받아야 한다"), none);
    // 마지막 결과의 행은 주고, 에러는 그다음에 알린다.
    let err = match (last, err) {
        (Err(QueryError::Server(err)), None) => err.clone(),
        other => panic!("마지막 결과에서 에러를 알려야 한다: {other:?}"),
    };
    assert_eq!(err.native_code, Some(8_134));
    assert!(
        err.detail
            .expect("자세한 설명이 있어야 한다")
            .contains("XACT_ABORT")
    );

    let mut stream = open(conn, "SELECT 1/0; SELECT 3").await;
    assert_eq!(
        remaining_rows(stream.as_mut())
            .await
            .expect("행을 받아야 한다"),
        none
    );
    assert!(
        stream
            .next_result()
            .await
            .expect("다음 결과로 넘어가야 한다")
    );
    let chunk = stream
        .next_chunk(CHUNK)
        .await
        .expect("묶음을 받아야 한다")
        .expect("행이 있어야 한다");
    assert_eq!(chunk.row(0).expect("행이 있어야 한다"), [int(3)]);
    assert!(!stream.finished(), "알릴 에러가 남았다");
    assert!(stream.next_chunk(CHUNK).await.is_err());
    assert!(
        stream
            .next_chunk(CHUNK)
            .await
            .expect("묶음을 받아야 한다")
            .is_none()
    );
}

/// 배치를 나눠 보내도 세션에 남는 것은 남는다.
async fn session_state_stays(conn: &mut dyn Connection) {
    command(conn, "CREATE TABLE #kept (a int)").await;
    command(conn, "INSERT #kept VALUES (1), (2)").await;
    assert_eq!(scalar(conn, "SELECT @@ROWCOUNT").await, int(2));
    assert_eq!(scalar(conn, "SELECT COUNT(*) FROM #kept").await, int(2));
    command(conn, "USE tempdb").await;
    assert_eq!(scalar(conn, "SELECT DB_NAME()").await, text("tempdb"));
    command(conn, "USE master").await;
}

/// core가 나눈 문장을 서버가 받아들이고, 나누기 전과 같은 일을 한다.
async fn split_script_runs(conn: &mut dyn Connection) {
    let script = "\
IF DB_ID('split_db') IS NULL
  CREATE DATABASE split_db
GO
USE split_db
GO
CREATE TABLE dbo.orders (id int IDENTITY PRIMARY KEY, name nvarchar(20), moved datetime2 NULL)

INSERT INTO dbo.orders (name) VALUES (N'가'), (N'나')

/* 나누기 /* 겹친 */ 주석 */
CREATE INDEX ix ON dbo.orders (name)
GO
CREATE OR ALTER PROCEDURE dbo.move_order @id int AS
BEGIN
  SET NOCOUNT ON;

  BEGIN TRY
    BEGIN TRAN;
    UPDATE dbo.orders SET moved = SYSUTCDATETIME() WHERE id = @id;

    COMMIT;
  END TRY
  BEGIN CATCH
    IF @@TRANCOUNT > 0 ROLLBACK;
    THROW;
  END CATCH
END
GO
DECLARE @id int = (SELECT MIN(id) FROM dbo.orders);

EXEC dbo.move_order @id;

IF EXISTS (SELECT 1 FROM dbo.orders WHERE moved IS NULL)
BEGIN
  PRINT 'left';

  UPDATE dbo.orders SET name = name + N'!' WHERE moved IS NULL
END

DECLARE c CURSOR LOCAL FOR SELECT id FROM dbo.orders
OPEN c
FETCH NEXT FROM c INTO @id
WHILE @@FETCH_STATUS = 0
BEGIN
  UPDATE dbo.orders SET name = name + N'?' WHERE id = @id

  FETCH NEXT FROM c INTO @id
END
CLOSE c
DEALLOCATE c
GO
MERGE dbo.orders AS t USING (VALUES (N'다')) AS s (name) ON t.name = s.name
WHEN NOT MATCHED THEN INSERT (name) VALUES (s.name);

WITH last AS (SELECT MAX(id) AS id FROM dbo.orders)
SELECT id FROM last
GO 2
";
    let statements = statements_to_run(script, 0..script.len(), SqlDialect::SqlServer);
    assert!(statements.len() > 8, "{}", statements.len());
    for range in statements {
        let sql = &script[range];
        all_results(conn, sql)
            .await
            .unwrap_or_else(|err| panic!("{sql}\n{err:?}"));
    }
    assert_eq!(
        rows(
            conn,
            "SELECT name, IIF(moved IS NULL, 0, 1) FROM split_db.dbo.orders ORDER BY id"
        )
        .await,
        [
            [text("가?"), int(1)],
            [text("나!?"), int(0)],
            [text("다"), int(0)],
        ]
    );
    command(conn, "USE master").await;
}

/// 여러 패킷에 걸친 긴 SQL과 열이 아주 많은 결과.
async fn large_requests_and_wide_rows(conn: &mut dyn Connection) {
    let long = "가나다 😀 ".repeat(150_000);
    assert_eq!(
        scalar(conn, &format!("SELECT N'{long}' /* {long} */")).await,
        text(&long)
    );

    let columns: Vec<_> = (0..4_096)
        .map(|ix| {
            if ix % 3 == 0 {
                format!("CAST(NULL AS int) AS c{ix}")
            } else {
                format!("{ix} AS c{ix}")
            }
        })
        .collect();
    let wide = rows(conn, &format!("SELECT {}", columns.join(", "))).await;
    let expected: Vec<_> = (0..4_096)
        .map(|ix| if ix % 3 == 0 { Value::Null } else { int(ix) })
        .collect();
    assert_eq!(wide, [expected]);
}

const NUMBERS: &str = "SELECT TOP (100000) ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) AS n, \
     REPLICATE('x', 100) AS pad FROM sys.all_columns AS a CROSS JOIN sys.all_columns AS b";

/// 큰 결과를 묶음 한도대로 순서대로 받는다.
async fn large_result_comes_in_chunks(conn: &mut dyn Connection) {
    let mut stream = open(conn, NUMBERS).await;
    let mut next = 1;
    while let Some(chunk) = stream.next_chunk(CHUNK).await.expect("묶음을 받아야 한다") {
        assert_eq!(chunk.row_count(), CHUNK.rows);
        for row in 0..chunk.row_count() {
            assert_eq!(chunk.row(row).expect("행이 있어야 한다")[0], int(next));
            next += 1;
        }
    }
    assert_eq!(next, 100_001);
}

/// 받다 만 결과, 어디서든 버린 읽기, 열어 보지 않은 뒤 결과가 다음 문장을 어긋나게 하지 않는다.
async fn dropped_results_leave_connection_usable(conn: &mut dyn Connection) {
    let one = ChunkLimit {
        rows: 1,
        bytes: usize::MAX,
    };
    let mut stream = open(conn, NUMBERS).await;
    stream.next_chunk(one).await.expect("묶음을 받아야 한다");
    drop(stream);
    assert_eq!(scalar(conn, "SELECT 5").await, int(5));

    let two = format!("{NUMBERS}; SELECT 1 AS last");
    let mut stream = open(conn, &two).await;
    while !stream.finished() {
        let _ = tokio::time::timeout(Duration::from_micros(200), stream.next_chunk(CHUNK)).await;
    }
    assert!(
        stream
            .next_result()
            .await
            .expect("다음 결과로 넘어가야 한다")
    );
    assert_eq!(&*stream.columns()[0].name, "last");
    drop(stream);
    assert_eq!(scalar(conn, "SELECT 6").await, int(6));
}

/// 값을 읽지 못하는 일은 없어야 하지만, 실행 계획과 시스템 프로시저처럼 모양이 다른 결과도 받는다.
async fn system_results_are_read(conn: &mut dyn Connection) {
    command(conn, "SET SHOWPLAN_ALL ON").await;
    let plan = all_results(conn, "SELECT * FROM sys.objects WHERE object_id = 1")
        .await
        .expect("실행해야 한다");
    assert_ne!(plan[0], Vec::<Vec<Value>>::new());
    command(conn, "SET SHOWPLAN_ALL OFF").await;

    for sql in [
        "EXEC sp_help",
        "EXEC sp_helptext 'sys.sp_help'",
        "EXEC sp_who2",
        "EXEC sp_spaceused",
        "SELECT * FROM sys.dm_exec_sessions",
        "SELECT * FROM sys.databases",
        "SELECT * FROM sys.configurations",
        "SELECT * FROM sys.types",
        "SELECT name FROM sys.schemas FOR JSON AUTO",
        "SELECT name FROM sys.schemas FOR XML AUTO",
        "DBCC USEROPTIONS",
    ] {
        let results = all_results(conn, sql)
            .await
            .unwrap_or_else(|err| panic!("{sql}: {err:?}"));
        assert!(results.iter().any(|rows| !rows.is_empty()), "{sql}");
    }
}

/// 감쌀 수 있는 문장을 서버가 받아 정렬하고 필터한다(#159).
async fn server_sorts_and_filters(conn: &mut dyn Connection) {
    command(conn, "CREATE TABLE dbo.sv (id int, name varchar(10))").await;
    command(
        conn,
        "INSERT dbo.sv VALUES (1, 'b'), (3, 'a'), (2, NULL), (4, 'A')",
    )
    .await;
    for (base, expected) in [
        ("SELECT * FROM dbo.sv;", [4, 3]),
        (
            "SELECT TOP (3) id, name FROM dbo.sv ORDER BY id DESC -- 셋",
            [4, 3],
        ),
        (
            "SELECT id, name FROM dbo.sv ORDER BY id OFFSET 1 ROWS",
            [4, 3],
        ),
    ] {
        let rows = server_filter::read(conn, base).await;
        let columns = rows.columns();
        // 기본 콜레이션은 대소문자를 가리지 않는다.
        let view = ServerView {
            filters: vec![
                RowFilter::new(1, FilterOp::Equal, "a", columns[1].kind).expect("만들 수 있다"),
            ],
            sort: Some((0, SortDirection::Descending)),
        };
        let rows = server_filter::on_server(
            conn,
            SqlDialect::SqlServer,
            base,
            columns,
            &view,
            &FixedOffset::UTC,
        )
        .await;
        assert_eq!(
            server_filter::column(&rows, 0).cloned().collect::<Vec<_>>(),
            expected.map(int),
            "{base}"
        );
    }
    command(conn, "DROP TABLE dbo.sv").await;
}

/// 정리한 SQL(#162)은 처음 글과 같은 결과를 낸다.
async fn formatted_sql_gives_the_same_rows(conn: &mut dyn Connection) {
    for sql in format_samples::SETUP {
        command(conn, sql).await;
    }
    let extra = [
        "select top(2)with ties [id],N'가  나',amount%2 from [fmt_t] with(nolock) where id>-5 order by id option(maxdop 1)",
        "declare @a int=-1,@b nvarchar(9)=N'a  b'\nset @a+=2\nselect @a as a,@b as b,case when @a>=1 then id else -id end from fmt_t where id=@a",
        "select id,name from fmt_t order by id offset 1 rows fetch next 2 rows only for json path,root('r')",
        "if 1=1 begin select id from fmt_t where id!=1 order by id end else select 2 as x",
    ];
    for (before, after) in format_samples::pairs(SqlDialect::SqlServer, &extra) {
        assert_eq!(
            rows(conn, &after).await,
            rows(conn, &before).await,
            "{after}"
        );
    }
}

/// 서버에 건 필터(#159)가 앱 안의 필터와 같은 행을 고른다. 열마다 받은 값의 보이는 글자로 모든 조건을 만들어 본다.
async fn server_filter_matches_app_filter(conn: &mut dyn Connection) {
    command(
        conn,
        "CREATE TABLE dbo.f (id int, [이름] nvarchar(40), [order] char(4), code varchar(20),
            old ntext, x xml, r real, d float, n decimal(10, 2), m money, flag bit, day date,
            at datetime, at2 datetime2(3), zoned datetimeoffset(0), tm time(0),
            u uniqueidentifier, raw varbinary(4))",
    )
    .await;
    command(
        conn,
        "INSERT dbo.f VALUES
          (1, N'apple', 'ab', 'a-1', N'one', '<a/>', 0.1, 0.1, 1.50, 1.25, 1, '2026-12-25',
           '2026-12-25T23:59:59', '2026-12-25T23:59:59', '2026-12-25T23:30:00+00:00', '09:00',
           'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', 0x00ff),
          (2, N'it''s 50%_ \\ \"x\"', 'b', 'b_2', N'two', '<b/>', 2.5, 1e20, 2, -5, 0, '2026-12-26',
           '2026-12-26T00:00:00', '2026-12-26T00:00:00', '2026-12-26T00:00:00+09:00', '10:30',
           'b0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', 0x0aff),
          (3, N'김철수', 'c', 'c%3', N'셋', '<c>1</c>', -7.75, -2.5, -3.25, 0.5, NULL, '2027-01-01',
           '2027-01-01T12:34:56', '2027-01-01T12:34:56.789', '2027-01-01T12:34:56+09:00',
           '23:59:59', NULL, 0x),
          (4, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
           NULL, NULL, NULL, NULL)",
    )
    .await;

    let (differing, refused) = server_filter::differences(
        conn,
        SqlDialect::SqlServer,
        "SELECT * FROM dbo.f",
        &FixedOffset::from_seconds(9 * 3600),
    )
    .await;

    // 결과 안내가 DB 규칙이라고 알리는 것들이다. 서버는 실수를 다르게 쓰고, 값마다 오프셋이 다른 시각은 시점으로 견준다.
    let mut conditions = server_filter::conditions(&differing);
    conditions.retain(|condition| !condition.starts_with("zoned "));
    assert_eq!(
        conditions,
        ["d Contains 1e+20", "d NotContains 1e+20"],
        "{differing:?}"
    );
    assert_eq!(refused, Vec::<String>::new());
    command(conn, "DROP TABLE dbo.f").await;
}

async fn checks(version: &str) {
    let running = start(version).await;
    let mut conn = connect(&running.config().await).await;
    let conn = conn.as_mut();

    affected_rows_are_added(conn).await;
    batch_returns_every_result(conn).await;
    cursor_rows_are_results(conn).await;
    procedure_returns_every_result(conn).await;
    errors_tell_where_and_why(conn).await;
    results_around_an_error_are_kept(conn).await;
    session_state_stays(conn).await;
    split_script_runs(conn).await;
    large_requests_and_wide_rows(conn).await;
    large_result_comes_in_chunks(conn).await;
    dropped_results_leave_connection_usable(conn).await;
    system_results_are_read(conn).await;
    server_sorts_and_filters(conn).await;
    server_filter_matches_app_filter(conn).await;
    formatted_sql_gives_the_same_rows(conn).await;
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
