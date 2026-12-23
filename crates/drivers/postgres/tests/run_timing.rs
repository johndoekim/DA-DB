//! 기록용 측정(#117): 에디터 실행 한 번의 시간, 첫 묶음까지의 시간, 10만 행 받기. 실행할 때만 돈다:
//! `cargo test --release -p dadb-driver-postgres --test run_timing -- --ignored --nocapture`
//!
//! 바꾸기 전과 견줄 때는 두 빌드의 실행 파일을 번갈아 돌린다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::{Duration, Instant};

use common::{CHUNK, connect, first_chunk, start_postgres};
use dadb_core::{Connection, Execution};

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
    let columns: Vec<String> = (1..=100).map(|i| format!("g + {i} AS c{i}")).collect();
    let wide = format!("SELECT {} FROM generate_series(1, 1) g", columns.join(", "));
    let large = format!(
        "SELECT g, repeat('x', 40), g * 1.5, now() FROM generate_series(1, {LARGE_ROWS}) g"
    );
    // 서버와 연결을 데운다.
    for sql in ["SELECT 1", &wide, &large] {
        run(&mut *conn, sql).await;
    }

    for (name, sql, rounds) in [
        ("short", "SELECT 1", SHORT_ROUNDS),
        ("wide", wide.as_str(), WIDE_ROUNDS),
    ] {
        let mut times = Vec::with_capacity(rounds);
        for _ in 0..rounds {
            times.push(run(&mut *conn, sql).await.1);
        }
        println!("{name}_us={}", median(times).as_micros());
    }
    let (mut firsts, mut totals) = (Vec::new(), Vec::new());
    for _ in 0..LARGE_ROUNDS {
        let (first, total, rows) = run(&mut *conn, &large).await;
        assert_eq!(rows, LARGE_ROWS);
        firsts.push(first);
        totals.push(total);
    }
    println!("first_us={}", median(firsts).as_micros());
    println!("large_us={}", median(totals).as_micros());
    // 받다가 놓은 뒤에도 이어서 쓴다.
    first_chunk(&mut *conn, &large)
        .await
        .expect("첫 묶음을 받아야 한다");
    run(&mut *conn, "SELECT 1").await;
}
