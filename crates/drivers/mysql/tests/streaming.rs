//! 묶음 받기: 행 한도, 바이트 한도, 끝. 10만 행 받는 시간(측정용).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::Instant;

use dadb_core::{ChunkLimit, Connection, Execution, ResultStream};

use common::{MARIADB_LATEST, MYSQL_LATEST, Server, command, connect, numbers_sql, start};

async fn open<'c>(conn: &'c mut dyn Connection, sql: &str) -> Box<dyn ResultStream + 'c> {
    match conn.execute(sql).await.expect("실행해야 한다") {
        Execution::Rows(stream) => stream,
        Execution::Command { .. } => panic!("열 있는 결과여야 한다"),
    }
}

async fn checks(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.config().await).await;
    let conn = conn.as_mut();

    // 행 한도: 5,000행을 1,000행씩.
    let sql = numbers_sql(conn, 5_000).await;
    let mut stream = open(conn, &sql).await;
    let limit = ChunkLimit {
        rows: 1_000,
        bytes: usize::MAX,
    };
    let mut sizes = Vec::new();
    while let Some(chunk) = stream.next_chunk(limit).await.expect("성공해야 한다") {
        sizes.push(chunk.row_count());
    }
    assert_eq!(sizes, [1_000; 5]);
    assert!(stream.finished());
    drop(stream);

    // 바이트 한도: 1,000바이트 값 30행을 4,000바이트씩. 한도에 닿은 행까지 넣는다.
    command(conn, "CREATE TABLE wide (v VARCHAR(1000))").await;
    command(
        conn,
        "INSERT INTO wide SELECT REPEAT('x', 1000) FROM digits a, digits b LIMIT 30",
    )
    .await;
    let mut stream = open(conn, "SELECT v FROM wide").await;
    let limit = ChunkLimit {
        rows: 1_000,
        bytes: 4_000,
    };
    let first = stream
        .next_chunk(limit)
        .await
        .expect("묶음을 받아야 한다")
        .expect("묶음이 있어야 한다");
    assert_eq!(first.row_count(), 4);
    assert!(!stream.finished());
    drop(stream);

    // 행 한도 0은 1이다. 값이 한도보다 커도 한 행은 넣는다.
    let mut stream = open(conn, "SELECT v FROM wide").await;
    let tiny = ChunkLimit { rows: 0, bytes: 1 };
    assert_eq!(
        stream
            .next_chunk(tiny)
            .await
            .expect("묶음을 받아야 한다")
            .expect("묶음이 있어야 한다")
            .row_count(),
        1
    );
}

#[tokio::test]
async fn mysql_latest() {
    checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mariadb_latest() {
    checks(Server::MariaDb(MARIADB_LATEST)).await;
}

#[tokio::test]
#[ignore = "측정용: 10만 행을 받는 시간(release로 돌린다)"]
async fn hundred_thousand_rows_receive_time() {
    for server in [Server::MySql(MYSQL_LATEST), Server::MariaDb(MARIADB_LATEST)] {
        let running = start(server).await;
        let mut conn = connect(&running.config().await).await;
        let sql = numbers_sql(conn.as_mut(), 100_000).await;
        let mut times = Vec::new();
        for _ in 0..5 {
            let started = Instant::now();
            let mut stream = open(conn.as_mut(), &sql).await;
            let mut rows = 0;
            while let Some(chunk) = stream
                .next_chunk(common::CHUNK)
                .await
                .expect("성공해야 한다")
            {
                rows += chunk.row_count();
            }
            assert_eq!(rows, 100_000);
            times.push(started.elapsed());
        }
        times.sort();
        println!(
            "{server:?}: 10만 행 받기 중앙값 {:?} (5회 {times:?})",
            times[2]
        );
    }
}
