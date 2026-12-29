//! 실행: 묶음, 중간에 난 오류, 버린 결과, 형식을 정한 문장, 앱이 만든 SQL.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::{Duration, Instant};

use common::{
    CHUNK, LATEST, PREVIOUS, Running, all_rows, command, connect, failed, native_code,
    remaining_rows, start,
};
use dadb_core::{
    ChunkLimit, ColumnKind, Connection, Execution, PlanMode, QueryError, ResultRows, ResultStream,
    Value,
};

#[tokio::test(flavor = "multi_thread")]
async fn queries_latest() {
    checks(&start(LATEST).await).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn queries_previous() {
    checks(&start(PREVIOUS).await).await;
}

/// 컨테이너 하나에서 차례로 본다. 앞 검사가 연결을 어긋나게 하면 뒤 검사가 실패한다.
async fn checks(server: &Running) {
    let mut conn = connect(&server.config().await).await;
    let conn = &mut *conn;
    chunks_follow_the_limit(conn).await;
    long_rows_arrive_whole(conn).await;
    errors_after_rows_keep_the_rows(conn).await;
    dropped_results_leave_the_connection_usable(conn).await;
    dropped_reads_do_not_shift_the_rows(conn).await;
    statements_can_choose_a_format(conn).await;
    unreadable_columns_are_named(conn).await;
    plans_are_text(conn).await;
    error_positions_point_into_the_statement(conn).await;
}

async fn rows<'c>(conn: &'c mut dyn Connection, sql: &str) -> Box<dyn ResultStream + 'c> {
    match conn.execute(sql).await {
        Ok(Execution::Rows(stream)) => stream,
        other => panic!("열 있는 결과여야 한다: {sql}: {other:?}"),
    }
}

fn numbers(rows: &[Vec<Value>]) -> Vec<i64> {
    rows.iter()
        .map(|row| match row[0] {
            Value::Int(number) => number,
            ref other => panic!("수여야 한다: {other:?}"),
        })
        .collect()
}

/// 연결이 다음 문장을 제대로 받는지.
async fn still_works(conn: &mut dyn Connection) {
    assert_eq!(
        all_rows(conn, "SELECT 'ok'").await,
        [[Value::Text("ok".into())]]
    );
}

async fn chunks_follow_the_limit(conn: &mut dyn Connection) {
    let mut stream = rows(
        conn,
        "SELECT toUInt32(number) AS n, 'x' FROM numbers(2500) ORDER BY n",
    )
    .await;
    let columns = stream.columns().clone();
    assert_eq!(
        (&*columns[0].name, &*columns[0].db_type, columns[0].kind),
        ("n", "UInt32", ColumnKind::Int)
    );
    let mut sizes = Vec::new();
    let mut next = 0;
    while let Some(chunk) = stream.next_chunk(CHUNK).await.expect("행을 받아야 한다") {
        sizes.push(chunk.row_count());
        for ix in 0..chunk.row_count() {
            assert_eq!(chunk.row(ix).expect("행이 있다")[0], Value::Int(next));
            next += 1;
        }
    }
    assert_eq!(sizes, [1_000, 1_000, 500]);
    assert!(stream.finished() && stream.fully_read());
    assert!(matches!(stream.next_chunk(CHUNK).await, Ok(None)));
    drop(stream);

    // 0행도 열이 있는 결과다.
    let mut stream = rows(conn, "SELECT 1 AS a WHERE 0").await;
    assert_eq!(stream.columns().len(), 1);
    assert!(matches!(stream.next_chunk(CHUNK).await, Ok(None)));
    drop(stream);

    // 큰 값은 바이트 한도에서 자른다. 행 하나가 한도보다 커도 한 행은 온다.
    let mut stream = rows(conn, "SELECT repeat('가', 100000) FROM numbers(10)").await;
    let limit = ChunkLimit {
        rows: 1_000,
        bytes: 500_000,
    };
    let chunk = stream.next_chunk(limit).await.expect("행을 받아야 한다");
    assert_eq!(chunk.expect("행이 있다").row_count(), 2);
    let limit = ChunkLimit { rows: 0, bytes: 0 };
    let chunk = stream.next_chunk(limit).await.expect("행을 받아야 한다");
    assert_eq!(chunk.expect("행이 있다").row_count(), 1);
    assert_eq!(remaining_rows(stream.as_mut()).await.len(), 7);
}

/// 한 행이 소켓에서 받는 조각보다 훨씬 크다.
async fn long_rows_arrive_whole(conn: &mut dyn Connection) {
    let sql =
        "SELECT number, repeat(repeat('0123456789', 100000), 20), range(300000) FROM numbers(3)";
    let found = all_rows(conn, sql).await;
    assert_eq!(numbers(&found), [0, 1, 2]);
    for row in &found {
        let (Value::Text(text), Value::Other(list)) = (&row[1], &row[2]) else {
            panic!("글과 배열이어야 한다");
        };
        assert_eq!(text.len(), 20_000_000);
        assert!(list.starts_with("[0,1,2,") && list.ends_with(",299999]"));
    }
}

/// 서버는 이미 성공으로 답을 시작한 뒤라 오류를 본문 끝에 붙인다.
async fn errors_after_rows_keep_the_rows(conn: &mut dyn Connection) {
    let sql = "SELECT number, throwIf(number = 200000, 'boom') FROM numbers(1000000) \
               SETTINGS max_block_size = 1000, max_threads = 1";
    let mut stream = rows(conn, sql).await;
    let mut found = Vec::new();
    let err = loop {
        match stream.next_chunk(CHUNK).await {
            Ok(Some(chunk)) => {
                found
                    .extend((0..chunk.row_count()).map(|ix| chunk.row(ix).expect("행")[0].clone()));
            }
            Ok(None) => panic!("오류로 끝나야 한다"),
            Err(err) => break err,
        }
    };
    assert_eq!(native_code(&err), Some(395));
    assert!(err.to_string().contains("boom"), "{err}");
    let count = i64::try_from(found.len()).expect("셀 수 있다");
    assert!((1_000..=200_000).contains(&count), "{count}");
    assert!((0..count).map(Value::Int).eq(found));
    assert!(stream.finished());
    assert!(matches!(stream.next_chunk(CHUNK).await, Ok(None)));
    drop(stream);
    still_works(conn).await;

    // 자료에 오류의 표식과 같은 글자가 있어도 자료다.
    let marker = r"'\r\n__exception__\r\nCode: 1. DB::Exception: x'";
    let found = all_rows(
        conn,
        &format!("SELECT number, {marker} FROM numbers(100000)"),
    )
    .await;
    assert_eq!(found.len(), 100_000);
}

/// 끝까지 받지 않은 결과를 버려도 세션과 다음 문장은 그대로다.
async fn dropped_results_leave_the_connection_usable(conn: &mut dyn Connection) {
    command(conn, "CREATE TEMPORARY TABLE kept (n UInt8)").await;
    command(conn, "INSERT INTO kept VALUES (7)").await;
    for _ in 0..3 {
        let mut stream = rows(conn, "SELECT number FROM numbers(100000000)").await;
        let chunk = stream.next_chunk(CHUNK).await.expect("행을 받아야 한다");
        assert_eq!(chunk.expect("행이 있다").row_count(), 1_000);
        drop(stream);
        assert_eq!(numbers(&all_rows(conn, "SELECT n FROM kept").await), [7]);
    }
    command(conn, "DROP TABLE kept").await;
}

/// 기다리던 호출을 버려도 다음 호출은 행의 가운데서 시작하지 않는다.
async fn dropped_reads_do_not_shift_the_rows(conn: &mut dyn Connection) {
    let sql = "SELECT number, sleepEachRow(0.002) FROM numbers(1000) \
               SETTINGS max_block_size = 10, max_threads = 1";
    let mut stream = rows(conn, sql).await;
    let mut last = -1;
    let mut dropped = 0;
    loop {
        let limit = ChunkLimit {
            rows: 50,
            bytes: usize::MAX,
        };
        let read = stream.next_chunk(limit);
        match tokio::time::timeout(Duration::from_millis(30), read).await {
            Err(_) => dropped += 1,
            Ok(Ok(Some(chunk))) => {
                for ix in 0..chunk.row_count() {
                    let Value::Int(number) = chunk.row(ix).expect("행이 있다")[0] else {
                        panic!("수여야 한다");
                    };
                    assert!(number > last && number < 1_000, "{number} {last}");
                    last = number;
                }
            }
            Ok(Ok(None)) => break,
            Ok(Err(err)) => panic!("{err:?}"),
        }
    }
    assert!(dropped > 0, "버린 호출이 있어야 한다");
    drop(stream);
    still_works(conn).await;
}

async fn statements_can_choose_a_format(conn: &mut dyn Connection) {
    let text = |text: &str| vec![Value::Text(text.into())];
    let sql = "SELECT 1 AS a, 'x' AS b FORMAT CSVWithNames";
    assert_eq!(
        all_rows(conn, sql).await,
        [text(r#""a","b""#), text(r#"1,"x""#)]
    );
    let stream = rows(conn, "SELECT 1 AS a FORMAT JSONEachRow").await;
    assert_eq!(&*stream.columns()[0].name, "JSONEachRow");
    drop(stream);

    // 이진 형식은 줄이 아니다.
    match conn.execute("SELECT 1 FORMAT Native").await {
        Err(QueryError::Unexpected(err)) => assert!(err.to_string().contains("Native"), "{err}"),
        other => panic!("알려야 한다: {other:?}"),
    }
    assert_eq!(command(conn, "SELECT 1 FORMAT Null").await, None);
    still_works(conn).await;
}

async fn unreadable_columns_are_named(conn: &mut dyn Connection) {
    match conn.execute("SELECT 1 AS a, sumState(1) AS s").await {
        Err(QueryError::Decode { column, source }) => {
            assert_eq!(&*column, "s");
            let text = source.to_string();
            assert!(text.contains("AggregateFunction(sum, UInt8)"), "{text}");
        }
        other => panic!("열을 알려야 한다: {other:?}"),
    }
    // 알린 대로 바꾸면 보인다.
    let sql = "SELECT finalizeAggregation(sumState(1))";
    assert_eq!(all_rows(conn, sql).await, [[Value::Int(1)]]);
}

/// 재는 문장은 새 서버에만 있다. 옛 서버에서는 어림한 계획이 온다.
async fn plans_are_text(conn: &mut dyn Connection) {
    for mode in [PlanMode::Estimate, PlanMode::Measure] {
        let sql = "SELECT count() FROM numbers(1000) WHERE number > 3";
        let Execution::Rows(mut stream) = conn.explain(sql, mode).await.expect("계획이 있다")
        else {
            panic!("열 있는 결과여야 한다");
        };
        let found = remaining_rows(stream.as_mut()).await;
        let text: Vec<_> = found.iter().map(|row| format!("{:?}", row[0])).collect();
        let text = text.join("\n");
        assert!(text.contains("ReadFromSystemNumbers"), "{text}");
    }
    for mode in [PlanMode::Estimate, PlanMode::Measure] {
        match conn.explain("SELECT 가 FORM t", mode).await {
            Err(QueryError::Server(err)) => assert_eq!(err.native_code, Some(62)),
            other => panic!("문법 오류여야 한다: {other:?}"),
        }
    }
}

async fn error_positions_point_into_the_statement(conn: &mut dyn Connection) {
    let sql = "SELECT '가나' FORM t";
    let position = |err: QueryError| match err {
        QueryError::Server(err) => err.position,
        other => panic!("서버 에러여야 한다: {other:?}"),
    };
    let expected = Some(18);
    let err = conn.execute(sql).await.expect_err("문법이 틀렸다");
    assert_eq!(position(err), expected);
    for mode in [PlanMode::Estimate, PlanMode::Measure] {
        let err = conn.explain(sql, mode).await.expect_err("문법이 틀렸다");
        assert_eq!(position(err), expected);
    }
    // 문장이 둘이면 서버가 거절한다.
    assert_eq!(failed(conn, "SELECT 1; SELECT 2").await, 62);
}

/// 드라이버 `PostgreSQL`의 `measure_receive_time`과 같은 20열이다. 없는 타입은 가까운 것으로 바꿨다.
const HUNDRED_K_SQL: &str = "\
SELECT toInt64(number) AS g, toInt32(g), toInt16(g % 32767), g % 2 = 0, g * 0.5, toFloat32(g) / 4, \
       toDecimal64(g, 2) * toDecimal64(0.01, 2), concat('row ', toString(g)), repeat('가', g % 5), \
       nullIf(toInt32(g % 3), 0), toDate32('2000-01-01') + toInt32(g % 10000), \
       toString(g % 86400), \
       toDateTime64('2020-01-01 00:00:00', 6, 'UTC') + toIntervalMinute(g), \
       toDateTime('2020-01-01 00:00:00', 'UTC') + toIntervalSecond(g), \
       toUUID('123e4567-e89b-12d3-a456-426614174000'), \
       concat('{\"g\":', toString(g), '}'), concat('{\"g\": ', toString(g), '}'), \
       unhex(hex(toInt32(g))), toString(g), [g, g + 1] \
FROM numbers(1, 100000)";

#[tokio::test(flavor = "multi_thread")]
#[ignore = "측정용(#185): 10만 행을 받는 시간(release로 돌린다)"]
async fn receive_time() {
    for tag in [LATEST, PREVIOUS] {
        let server = start(tag).await;
        let mut conn = connect(&server.config().await).await;
        let mut times = Vec::new();
        for _ in 0..5 {
            let started = Instant::now();
            let mut stream = rows(&mut *conn, HUNDRED_K_SQL).await;
            let mut received = ResultRows::new(stream.columns().clone());
            while let Some(chunk) = stream.next_chunk(CHUNK).await.expect("받아야 한다") {
                received.push_chunk(chunk).expect("열 수가 같아야 한다");
            }
            assert_eq!(received.row_count(), 100_000);
            times.push(started.elapsed());
        }
        times.sort();
        println!("{tag}: 10만 행 받기 중앙값 {:?} (5회 {times:?})", times[2]);
    }
}
