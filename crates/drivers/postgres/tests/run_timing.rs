//! 기록용 측정(#117, #122): 에디터 실행 한 번의 시간, 첫 묶음까지의 시간, 10만 행 받기. 트랜잭션 밖과 안에서 잰다.
//! 트리의 데이터 보기(#154)가 100만 행 테이블을 열 때의 첫 묶음도 잰다.
//! 실행할 때만 돈다:
//! `cargo test --release -p dadb-driver-postgres --test run_timing -- --ignored --nocapture`
//!
//! 바꾸기 전과 견줄 때는 두 빌드의 실행 파일을 번갈아 돌린다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::{Duration, Instant};

use common::{CHUNK, command, connect, first_chunk, start_postgres};
use dadb_core::{Connection, Execution, SqlDialect, preview_select, table_select};

const SHORT_ROUNDS: usize = 500;
const WIDE_ROUNDS: usize = 200;
const LARGE_ROUNDS: usize = 9;
const LARGE_ROWS: usize = 100_000;

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

/// 문장을 끝까지 받는다. 첫 묶음까지의 시간과 전체 시간을 돌려준다.
async fn run(conn: &mut dyn Connection, sql: &str) -> (Duration, Duration, usize) {
    let start = Instant::now();
    let Execution::Rows(mut stream) = conn.execute(sql).await.expect("실행되어야 한다")
    else {
        panic!("열이 있는 결과여야 한다: {sql}");
    };
    let mut first = None;
    let mut rows = 0;
    while let Some(chunk) = stream.next_chunk(CHUNK).await.expect("결과를 받아야 한다") {
        first.get_or_insert_with(|| start.elapsed());
        rows += chunk.row_count();
    }
    let total = start.elapsed();
    (first.unwrap_or(total), total, rows)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "기록용 측정이다"]
async fn run_timing() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    let columns: Vec<String> = (1..=100).map(|i| format!("g + {i} AS c{i}")).collect();
    let wide = format!("SELECT {} FROM generate_series(1, 1) g", columns.join(", "));
    let large = format!(
        "SELECT g, repeat('x', 40), g * 1.5, now() FROM generate_series(1, {LARGE_ROWS}) g"
    );
    // 서버와 연결을 데운다.
    for sql in ["SELECT 1", &wide, &large] {
        run(conn, sql).await;
    }

    for prefix in ["", "tx_"] {
        if !prefix.is_empty() {
            // 트랜잭션 안의 읽기에는 저장점을 둔다(#122).
            command(conn, "BEGIN").await;
        }
        for (name, time) in measure(conn, &wide, &large).await {
            println!("{prefix}{name}_us={}", time.as_micros());
        }
    }
    // 읽기가 이어지지 않으면 읽기마다 저장점을 새로 두고 푼다.
    let mut times = Vec::with_capacity(SHORT_ROUNDS);
    for _ in 0..SHORT_ROUNDS {
        let start = Instant::now();
        command(conn, "SET LOCAL application_name = 'timing'").await;
        run(conn, "SELECT 1").await;
        times.push(start.elapsed());
    }
    println!("tx_pair_us={}", median(times).as_micros());
    command(conn, "COMMIT").await;
}

/// 짧은 문장, 열이 많은 문장, 큰 결과(첫 묶음과 전체)를 잰다.
async fn measure(
    conn: &mut dyn Connection,
    wide: &str,
    large: &str,
) -> [(&'static str, Duration); 4] {
    let mut medians = Vec::with_capacity(2);
    for (sql, rounds) in [("SELECT 1", SHORT_ROUNDS), (wide, WIDE_ROUNDS)] {
        let mut times = Vec::with_capacity(rounds);
        for _ in 0..rounds {
            times.push(run(conn, sql).await.1);
        }
        medians.push(median(times));
    }
    let (mut firsts, mut totals) = (Vec::new(), Vec::new());
    for _ in 0..LARGE_ROUNDS {
        let (first, total, rows) = run(conn, large).await;
        assert_eq!(rows, LARGE_ROWS);
        firsts.push(first);
        totals.push(total);
    }
    // 받다가 놓은 뒤에도 이어서 쓴다.
    first_chunk(conn, large)
        .await
        .expect("첫 묶음을 받아야 한다");
    run(conn, "SELECT 1").await;
    [
        ("short", medians[0]),
        ("wide", medians[1]),
        ("first", median(firsts)),
        ("large", median(totals)),
    ]
}

/// 트리의 데이터 보기(#154): 100만 행 테이블의 첫 묶음 시간과 받은 양을 200행 문장과 견준다. 첫 묶음만 받고 취소로
/// 닫은 뒤 다음 문장이 끝날 때까지의 시간도 잰다(남은 행을 다 받지 않는지 본다).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "기록용 측정이다"]
async fn table_open_timing() {
    const ROWS: usize = 1_000_000;
    const ROUNDS: usize = 50;
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    let cancel = conn.cancel_handle();
    command(
        conn,
        &format!(
            "CREATE TABLE big AS SELECT g AS id, repeat('x', 40) AS memo, g * 1.5 AS amount, \
             now() AS at FROM generate_series(1, {ROWS}) g"
        ),
    )
    .await;
    for (name, sql) in [
        ("all", table_select("public", "big", SqlDialect::Postgres)),
        (
            "limit200",
            preview_select("public", "big", SqlDialect::Postgres),
        ),
    ] {
        first_chunk(conn, &sql).await.expect("데운다");
        let (mut firsts, mut nexts) = (Vec::new(), Vec::new());
        let (mut rows, mut bytes) = (0, 0);
        for _ in 0..ROUNDS {
            let start = Instant::now();
            let chunk = first_chunk(conn, &sql)
                .await
                .expect("첫 묶음을 받아야 한다")
                .expect("행이 있다");
            firsts.push(start.elapsed());
            (rows, bytes) = (chunk.row_count(), chunk.approx_bytes());
            // 앱처럼 남은 행을 받지 않고 취소로 닫은 뒤 다음 문장을 보낸다.
            let start = Instant::now();
            cancel.cancel().await.expect("취소가 닿아야 한다");
            cancel.reset();
            run(conn, "SELECT 1").await;
            nexts.push(start.elapsed());
        }
        println!(
            "{name}: rows={rows} approx_bytes={bytes} first_us={} next_us={}",
            median(firsts).as_micros(),
            median(nexts).as_micros()
        );
    }
}
