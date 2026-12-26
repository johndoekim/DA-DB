//! 측정용. release 빌드에서 `cargo test -p dadb-driver-sqlite --release --test timing -- --ignored --nocapture`로 돌린다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/find.rs"]
#[allow(dead_code, reason = "여기서는 시간만 잰다")]
mod find;

use std::time::{Duration, Instant};

use common::{Db, ENDLESS, all_rows, connect, numbers, run};

const REPEATS: usize = 5;

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "측정용: release 빌드에서 --ignored로 돌린다"]
async fn hundred_thousand_rows() {
    let db = Db::new(&format!(
        "CREATE TABLE t(a INTEGER, b TEXT, c REAL, d, e, f); \
         {} INSERT INTO t SELECT i, '이름 ' || i, i * 0.5, i, '2026-12-03', NULL FROM n",
        numbers(100_000)
    ));
    let mut conn = connect(&db.config()).await;
    for sql in ["SELECT a FROM t", "SELECT * FROM t"] {
        let mut times = Vec::new();
        for _ in 0..REPEATS {
            let start = Instant::now();
            assert_eq!(all_rows(conn.as_mut(), sql).await.len(), 100_000);
            times.push(start.elapsed());
        }
        println!("{sql} 10만 행: 중앙값 {:?}", median(times));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "측정용: release 빌드에서 --ignored로 돌린다"]
async fn cancel_time() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    let handle = conn.cancel_handle();
    let mut times = Vec::new();
    for _ in 0..20 {
        handle.reset();
        let cancel = std::sync::Arc::clone(&handle);
        let pressed = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let pressed = Instant::now();
            cancel.cancel().await.unwrap();
            pressed
        });
        assert!(run(conn.as_mut(), ENDLESS).await.is_err());
        times.push(pressed.await.unwrap().elapsed());
    }
    println!(
        "취소부터 끝까지 20회: 중앙값 {:?}, 최대 {:?}",
        median(times.clone()),
        times.iter().max().unwrap()
    );
}

#[tokio::test]
#[ignore = "측정용: release 빌드에서 --ignored로 돌린다"]
async fn ten_thousand_tables() {
    let tables: Vec<String> = (0..10_000)
        .map(|i| format!("CREATE TABLE t{i}(id INTEGER PRIMARY KEY, name TEXT);"))
        .collect();
    let db = Db::new(&format!("BEGIN; {} COMMIT;", tables.concat()));
    let mut times = Vec::new();
    for _ in 0..REPEATS {
        // 연결마다 스키마를 처음 읽는다.
        let mut conn = connect(&db.config()).await;
        let start = Instant::now();
        assert_eq!(conn.relations("main").await.unwrap().len(), 10_000);
        times.push(start.elapsed());
    }
    println!("1만 테이블 관계 목록: 중앙값 {:?}", median(times));
    let mut conn = connect(&db.config()).await;
    println!("{}", find::name_times(conn.as_mut(), "t5000").await);
}
