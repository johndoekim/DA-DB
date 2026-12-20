#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::{Duration, Instant};

use common::{
    CHUNK, CHUNK_ROWS, all_rows, backend_activity, backend_pid, connect, observer, start_postgres,
};
use dadb_core::{
    Array, ArrayDim, ChunkLimit, Date, Execution, Interval, QueryError, ResultRows, Time,
    Timestamp, TimestampTz, TransactionStatus, Value,
};

/// 10만 행 × 20열. 값은 행 번호 `g`만으로 정해진다(기대값은 [`expected_row`]).
const HUNDRED_K_SQL: &str = "\
SELECT g::int8, g::int4, (g % 32767)::int2, g % 2 = 0, g * 0.5::float8, g::float4 / 4, \
       g::numeric * 0.01, 'row ' || g, repeat('가', (g % 5)::int4), NULLIF(g % 3, 0)::int4, \
       DATE '2000-01-01' + (g % 10000)::int4, \
       TIME '00:00' + (g % 86400) * INTERVAL '1 second', \
       TIMESTAMP '2020-01-01' + g * INTERVAL '1 minute', \
       TIMESTAMPTZ '2020-01-01 00:00:00+00' + g * INTERVAL '1 second', \
       md5(g::text)::uuid, json_build_object('g', g), jsonb_build_object('g', g), \
       int4send(g::int4), g * INTERVAL '1 second', ARRAY[g, g + 1] \
FROM generate_series(1, 100000) AS g";

const HUNDRED_K: usize = 100_000;
const WIDTH: usize = 20;
/// 14열(`md5(..)::uuid`)은 기대값을 계산하지 않고 변형만 본다.
const UUID_COLUMN: usize = 14;
/// 2020-01-01 00:00:00 UTC의 epoch 마이크로초.
const MICROS_2020: i64 = 1_577_836_800_000_000;

fn expected_row(g: i64) -> Vec<Value> {
    let g32 = i32::try_from(g).expect("행 번호는 10만 이하다");
    vec![
        Value::Int(g),
        Value::Int(g),
        Value::Int(g % 32767),
        Value::Bool(g % 2 == 0),
        Value::Float(f64::from(g32) * 0.5),
        Value::Float(f64::from(g32) / 4.0),
        Value::Decimal(format!("{}.{:02}", g / 100, g % 100).into()),
        Value::Text(format!("row {g}").into()),
        Value::Text("가".repeat(usize::try_from(g % 5).expect("0~4다")).into()),
        if g % 3 == 0 {
            Value::Null
        } else {
            Value::Int(g % 3)
        },
        Value::Date(Date::from_days(10_957 + g32 % 10_000)),
        Value::Time(Time::from_micros((g % 86_400) * 1_000_000).expect("하루 안의 시각이다")),
        Value::Timestamp(Timestamp::from_micros(MICROS_2020 + g * 60_000_000)),
        Value::TimestampTz(TimestampTz::from_micros(MICROS_2020 + g * 1_000_000)),
        Value::Null, // UUID_COLUMN: 비교하지 않는다
        Value::Json(format!("{{\"g\" : {g}}}").into()),
        Value::Json(format!("{{\"g\": {g}}}").into()),
        Value::Bytes(g32.to_be_bytes().into()),
        Value::Interval(Interval::new(0, 0, g * 1_000_000)),
        Value::Array(Box::new(
            Array::new(
                vec![ArrayDim { lower: 1, len: 2 }],
                vec![Value::Int(g), Value::Int(g + 1)],
            )
            .expect("원소 2개짜리 1차원 배열이다"),
        )),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn hundred_thousand_rows_arrive_in_chunks() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let Execution::Rows(mut stream) = conn.execute(HUNDRED_K_SQL).await.unwrap() else {
        panic!("열이 있는 결과여야 한다");
    };
    let mut rows = ResultRows::new(stream.columns().clone());
    let mut chunks = 0;
    while let Some(chunk) = stream.next_chunk(CHUNK).await.unwrap() {
        assert_eq!((chunk.width(), chunk.row_count()), (WIDTH, CHUNK_ROWS));
        rows.push_chunk(chunk).unwrap();
        chunks += 1;
    }

    assert_eq!(chunks, HUNDRED_K / CHUNK_ROWS);
    assert_eq!(rows.row_count(), HUNDRED_K);
    for g in [1_usize, 1_000, 1_001, 50_000, 100_000] {
        let expected = expected_row(i64::try_from(g).unwrap());
        for (col, want) in expected.iter().enumerate() {
            let got = rows.cell(g - 1, col).unwrap();
            if col == UUID_COLUMN {
                assert!(matches!(got, Value::Uuid(_)), "g={g} col={col}: {got:?}");
            } else {
                assert_eq!(got, want, "g={g} col={col}");
            }
        }
    }
}

/// 시퀀스 `produced`의 마지막 값. 서버가 지금까지 만든 행 수다.
async fn produced_rows(observer: &tokio_postgres::Client) -> i64 {
    observer
        .query_one("SELECT last_value FROM produced", &[])
        .await
        .expect("시퀀스를 읽을 수 있어야 한다")
        .get(0)
}

/// 서버가 만든 행 수가 500ms 동안 그대로일 때까지 기다리고 그 값을 돌려준다. 15초 안에 멈추지
/// 않으면 패닉한다.
async fn wait_for_stall(observer: &tokio_postgres::Client) -> i64 {
    let start = Instant::now();
    let mut before = produced_rows(observer).await;
    while start.elapsed() < Duration::from_secs(15) {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let now = produced_rows(observer).await;
        if now == before {
            return now;
        }
        before = now;
    }
    panic!("받지 않는 동안 서버가 행 만들기를 멈춰야 한다: {before}");
}

#[tokio::test(flavor = "multi_thread")]
async fn large_result_is_not_read_ahead() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();
    let watch = conn.transaction_watch();
    // 서버가 만든 행 수를 관찰용 연결에서 세려고 행마다 시퀀스를 하나씩 올린다.
    observer
        .batch_execute("CREATE SEQUENCE produced")
        .await
        .unwrap();
    // FROM 절의 집합 함수는 결과를 먼저 다 만들어 두므로 목록 안에 둔다.
    let sql = "SELECT nextval('produced'), repeat('x', 100)                FROM (SELECT generate_series(1, 10000000)) s";

    let mut received;
    {
        let Execution::Rows(mut stream) = conn.execute(sql).await.unwrap() else {
            panic!("열이 있는 결과여야 한다");
        };
        let first = stream.next_chunk(CHUNK).await.unwrap().unwrap();
        assert_eq!(first.row_count(), CHUNK_ROWS);
        // 받는 쪽이 멈추면 사이의 버퍼(소켓, Docker 포트 포워딩)가 찬 뒤 서버도 멈춘다. 미리 다
        // 읽어 가는 구현이면 state는 active여도 서버가 1천만 행 끝까지 계속 만든다.
        let stalled = wait_for_stall(&observer).await;
        assert!(
            stalled < 1_000_000,
            "전체의 10% 안에서 멈춰야 한다: {stalled}"
        );
        let activity = backend_activity(&observer, pid).await.unwrap();
        assert_eq!(
            activity.wait_event.as_deref(),
            Some("ClientWrite"),
            "서버가 남은 행을 보내려고 기다려야 한다: {activity:?}"
        );
        println!("첫 묶음 뒤 서버가 만들고 멈춘 행: {stalled}");
        // 결과를 받는 동안 칸은 문장 앞의 상태다. 앱은 이 값으로 오래 열린 결과를 취소해도 되는지 정한다.
        assert_eq!(watch.get(), TransactionStatus::Idle, "받는 중");

        cancel.cancel().await.unwrap();
        received = first.row_count();
        let mut cancelled = false;
        for _ in 0..100_000 {
            match stream.next_chunk(CHUNK).await {
                Ok(Some(chunk)) => received += chunk.row_count(),
                Ok(None) => break,
                Err(QueryError::Cancelled) => {
                    cancelled = true;
                    break;
                }
                Err(other) => panic!("취소 말고 다른 에러가 났다: {other:?}"),
            }
        }
        assert!(cancelled, "결과가 끝나기 전에 취소되어야 한다");
        assert_eq!(watch.get(), TransactionStatus::Idle, "취소로 끝난 뒤");
    }

    assert!(received < 10_000_000, "{received}");
    println!("취소 전까지 받은 행: {received}");
    cancel.reset();
    assert_eq!(
        all_rows(&mut *conn, "SELECT 1::int4").await,
        vec![vec![Value::Int(1)]]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn dropped_stream_leaves_connection_usable() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    {
        let Execution::Rows(mut stream) = conn.execute(HUNDRED_K_SQL).await.unwrap() else {
            panic!("열이 있는 결과여야 한다");
        };
        stream.next_chunk(CHUNK).await.unwrap().unwrap();
    }

    let rows = tokio::time::timeout(
        Duration::from_secs(30),
        all_rows(&mut *conn, "SELECT 1::int4"),
    )
    .await
    .expect("버린 결과 뒤에도 30초 안에 다음 쿼리가 끝나야 한다");
    assert_eq!(rows, vec![vec![Value::Int(1)]]);
}

#[tokio::test(flavor = "multi_thread")]
async fn large_values_arrive_intact() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let texts = all_rows(
        &mut *conn,
        "SELECT repeat('가', 1000000) FROM generate_series(1, 5)",
    )
    .await;
    assert_eq!(texts.len(), 5);
    for row in &texts {
        let [Value::Text(text)] = row.as_slice() else {
            panic!("문자열 하나여야 한다");
        };
        assert_eq!(text.chars().count(), 1_000_000);
        assert!(text.chars().all(|c| c == '가'));
    }

    let bytes = all_rows(&mut *conn, "SELECT decode(repeat('ab', 2000000), 'hex')").await;
    let [row] = bytes.as_slice() else {
        panic!("행 하나여야 한다");
    };
    let [Value::Bytes(bytes)] = row.as_slice() else {
        panic!("바이트열 하나여야 한다");
    };
    assert_eq!(bytes.len(), 2_000_000);
    assert!(bytes.iter().all(|&b| b == 0xab));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "측정용. release 빌드에서 --ignored로 돌린다"]
async fn measure_receive_time() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let mut times = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        let Execution::Rows(mut stream) = conn.execute(HUNDRED_K_SQL).await.unwrap() else {
            panic!("열이 있는 결과여야 한다");
        };
        let mut rows = ResultRows::new(stream.columns().clone());
        while let Some(chunk) = stream.next_chunk(CHUNK).await.unwrap() {
            rows.push_chunk(chunk).unwrap();
        }
        assert_eq!(rows.row_count(), HUNDRED_K);
        times.push(start.elapsed());
    }

    println!("10만 행 수신: {times:?}");
    times.sort();
    println!("중앙값 {:?}", times[times.len() / 2]);

    // 수신 시간 가운데 서버가 값을 만드는 몫. EXPLAIN ANALYZE는 행을 보내지 않는다.
    let plan = all_rows(
        &mut *conn,
        &format!("EXPLAIN (ANALYZE, TIMING OFF) {HUNDRED_K_SQL}"),
    )
    .await;
    println!("서버 {:?}", plan.last().unwrap());
}

/// 원소 100만 개 배열 하나를 받는 시간. 원소마다 `Value`(24바이트) 하나라 받은 바이트(약 8 MB)보다 메모리를
/// 더 쓴다(#21 수행계획서 3.1절).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "측정용. release 빌드에서 --ignored로 돌린다"]
async fn measure_large_array() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let sql = "SELECT array_agg(g) FROM generate_series(1, 1000000) AS g";

    let mut times = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        let Execution::Rows(mut stream) = conn.execute(sql).await.unwrap() else {
            panic!("열이 있는 결과여야 한다");
        };
        let chunk = stream.next_chunk(CHUNK).await.unwrap().unwrap();
        times.push(start.elapsed());
        let [Value::Array(array)] = chunk.row(0).unwrap() else {
            panic!("배열이어야 한다");
        };
        assert_eq!(array.elements().len(), 1_000_000);
    }

    println!("원소 100만 개 배열 수신: {times:?}");
    times.sort();
    println!("중앙값 {:?}", times[times.len() / 2]);
}

/// 값 하나가 1 메비바이트인 10행.
const MEBIBYTE_ROWS_SQL: &str = "SELECT repeat('x', 1048576) FROM generate_series(1, 10)";
const MIB: usize = 1024 * 1024;

#[tokio::test(flavor = "multi_thread")]
async fn byte_limit_cuts_chunks() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let Execution::Rows(mut stream) = conn.execute(MEBIBYTE_ROWS_SQL).await.unwrap() else {
        panic!("열이 있는 결과여야 한다");
    };
    let limit = ChunkLimit {
        rows: 1_000,
        bytes: 4 * MIB,
    };

    let mut chunks = Vec::new();
    while let Some(chunk) = stream.next_chunk(limit).await.unwrap() {
        chunks.push((chunk.row_count(), stream.finished()));
    }

    assert_eq!(chunks, [(4, false), (4, false), (2, true)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn row_bigger_than_limit_is_its_own_chunk() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let Execution::Rows(mut stream) = conn.execute(MEBIBYTE_ROWS_SQL).await.unwrap() else {
        panic!("열이 있는 결과여야 한다");
    };
    let limit = ChunkLimit {
        rows: 1_000,
        bytes: 10,
    };

    let mut sizes = Vec::new();
    while let Some(chunk) = stream.next_chunk(limit).await.unwrap() {
        sizes.push(chunk.row_count());
    }

    assert_eq!(sizes, [1; 10]);
}
