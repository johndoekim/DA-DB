//! 묶음으로 받기: 행이 빠지거나 겹치지 않는다. 열어 둔 결과가 메모리를 채우지 않는다. 다 받지 않고 다음 문장을 실행한다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::Instant;

use dadb_core::{ChunkLimit, Execution, TransactionStatus, Value};

use common::{CHUNK, Db, all_rows, command, connect, single};

#[tokio::test]
async fn every_row_comes_once_in_order() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    // 엔진의 묶음(2,048행)과 나누어떨어지지 않는 크기, 같은 크기, 한 행.
    for (rows, total) in [
        (1_000, 10_000),
        (2_048, 6_144),
        (7, 100),
        (1, 3),
        (5_000, 12_345),
    ] {
        let limit = ChunkLimit { rows, ..CHUNK };
        let Execution::Rows(mut stream) = conn
            .execute(&format!("SELECT i FROM range({total}) t(i)"))
            .await
            .unwrap()
        else {
            panic!("열이 있어야 한다");
        };
        let mut next = 0;
        while let Some(chunk) = stream.next_chunk(limit).await.unwrap() {
            assert!(chunk.row_count() <= rows, "{rows}행까지");
            for row in 0..chunk.row_count() {
                assert_eq!(chunk.row(row), Some(&[Value::Int(next)][..]));
                next += 1;
            }
        }
        assert_eq!(next, total);
    }
}

#[tokio::test]
async fn chunks_stop_at_the_byte_limit() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let limit = ChunkLimit {
        rows: 1_000,
        bytes: 100_000,
    };
    let Execution::Rows(mut stream) = conn
        .execute("SELECT repeat('x', 40000) FROM range(10)")
        .await
        .unwrap()
    else {
        panic!("열이 있어야 한다");
    };
    let mut sizes = Vec::new();
    while let Some(chunk) = stream.next_chunk(limit).await.unwrap() {
        sizes.push(chunk.row_count());
    }
    assert_eq!(sizes.iter().sum::<usize>(), 10);
    assert!(sizes.iter().all(|&rows| rows <= 3), "{sizes:?}");
}

/// 첫 묶음은 결과 전체를 만들기 전에 온다. 그러지 않으면 큰 테이블을 열 때마다 끝까지 읽는다.
#[tokio::test]
async fn the_first_chunk_does_not_wait_for_the_rest() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let started = Instant::now();
    let Execution::Rows(mut stream) = conn
        .execute("SELECT i, repeat('x', 1000) FROM range(100000000) t(i)")
        .await
        .unwrap()
    else {
        panic!("열이 있어야 한다");
    };
    let chunk = stream.next_chunk(CHUNK).await.unwrap().unwrap();
    assert_eq!(chunk.row_count(), 1_000);
    assert!(!stream.finished());
    drop(stream);
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());

    // 다 받지 않고 버린 결과 뒤에도 연결을 쓴다.
    assert_eq!(single(conn.as_mut(), "SELECT 1").await, Value::Int(1));
}

/// 열어 둔 결과를 버리면 그 읽기만 끝난다. 트랜잭션과 앞의 변경은 남는다.
#[tokio::test]
async fn a_dropped_result_keeps_the_transaction() {
    let db = Db::new("CREATE TABLE t AS SELECT * FROM range(100000) r(a)").await;
    let mut conn = connect(&db.config()).await;
    let watch = conn.transaction_watch();
    command(conn.as_mut(), "BEGIN").await;
    command(conn.as_mut(), "INSERT INTO t VALUES (-1)").await;
    {
        let Execution::Rows(mut stream) = conn.execute("FROM t").await.unwrap() else {
            panic!("열이 있어야 한다");
        };
        stream.next_chunk(CHUNK).await.unwrap();
    }
    assert_eq!(
        single(conn.as_mut(), "SELECT count(*) FROM t WHERE a = -1").await,
        Value::Int(1)
    );
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(conn.as_mut(), "COMMIT").await;
    assert_eq!(
        all_rows(conn.as_mut(), "FROM t WHERE a = -1").await,
        [[Value::Int(-1)]]
    );
}

/// 받는 속도(#186 보고서). release로 재야 뜻이 있다.
#[tokio::test]
#[ignore = "속도를 잴 때만 돌린다"]
async fn measure_receive_time() {
    const ROWS: usize = 1_000_000;
    let db = Db::new(&format!(
        "CREATE TABLE t AS SELECT i::INTEGER AS id, 'name ' || i AS name, i * 1.5 AS price, \
           DATE '2026-01-01' + (i % 365)::INTEGER AS day, i % 2 = 0 AS ok \
         FROM range({ROWS}) r(i)"
    ))
    .await;
    let mut conn = connect(&db.config()).await;
    let mut taken = Vec::new();
    for _ in 0..5 {
        let started = Instant::now();
        let Execution::Rows(mut stream) = conn.execute("SELECT * FROM t").await.unwrap() else {
            panic!("열이 있어야 한다");
        };
        let mut rows = 0;
        while let Some(chunk) = stream.next_chunk(CHUNK).await.unwrap() {
            rows += chunk.row_count();
        }
        assert_eq!(rows, ROWS);
        taken.push(started.elapsed().as_millis());
    }
    taken.sort_unstable();
    println!("{ROWS}행 5열: {taken:?} ms");
}
