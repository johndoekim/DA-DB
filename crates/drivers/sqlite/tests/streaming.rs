//! 결과 받기: 묶음 한도, 끝 알기, 미리 읽기와 파일 잠금.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::Duration;

use dadb_core::{ChunkLimit, Connection, Execution, QueryError, ResultStream, Value};
use dadb_driver_sqlite::READ_AHEAD_BYTES;

use common::{CHUNK, Db, connect, numbers, single, wait_for};

async fn open<'c>(conn: &'c mut dyn Connection, sql: &str) -> Box<dyn ResultStream + 'c> {
    match conn.execute(sql).await.expect("실행되어야 한다") {
        Execution::Rows(stream) => stream,
        Execution::Command { .. } => panic!("열이 있는 결과여야 한다"),
    }
}

fn limit(rows: usize, bytes: usize) -> ChunkLimit {
    ChunkLimit { rows, bytes }
}

async fn rows(stream: &mut dyn ResultStream, limit: ChunkLimit) -> usize {
    stream
        .next_chunk(limit)
        .await
        .expect("묶음을 받아야 한다")
        .map_or(0, |chunk| chunk.row_count())
}

/// 다른 프로그램이 지금 쓸 수 있는지.
fn writable(db: &Db) -> bool {
    db.other_program()
        .execute_batch("INSERT INTO w VALUES (1)")
        .is_ok()
}

#[tokio::test]
async fn chunks_follow_limits() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    let sql = format!("{} SELECT i, 'abcdefgh' FROM n", numbers(100));
    let mut stream = open(conn.as_mut(), &sql).await;

    assert_eq!(rows(&mut *stream, limit(0, usize::MAX)).await, 1);
    assert_eq!(rows(&mut *stream, limit(10, usize::MAX)).await, 10);
    // 한 행이 16바이트(정수 8, 글자 8)다. 한도에 닿는 행까지 넣는다.
    assert_eq!(rows(&mut *stream, limit(50, 33)).await, 3);
    assert_eq!(rows(&mut *stream, limit(50, 1)).await, 1);
    assert_eq!(rows(&mut *stream, limit(1_000, usize::MAX)).await, 85);
    assert_eq!(rows(&mut *stream, CHUNK).await, 0);
    assert_eq!(rows(&mut *stream, CHUNK).await, 0);
}

#[tokio::test]
async fn rows_come_in_order() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    let sql = format!("{} SELECT i FROM n", numbers(5_000));
    let mut stream = open(conn.as_mut(), &sql).await;
    let mut next = 1_i64;

    while let Some(chunk) = stream.next_chunk(limit(700, usize::MAX)).await.unwrap() {
        for row in 0..chunk.row_count() {
            assert_eq!(chunk.row(row).unwrap(), [Value::Int(next)]);
            next += 1;
        }
    }

    assert_eq!(next, 5_001);
}

#[tokio::test]
async fn finished_is_known_at_the_last_chunk() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    let sql = format!("{} SELECT i FROM n", numbers(1_500));
    let mut stream = open(conn.as_mut(), &sql).await;

    assert_eq!(rows(&mut *stream, CHUNK).await, 1_000);
    assert!(!stream.finished());
    assert_eq!(rows(&mut *stream, CHUNK).await, 500);
    assert!(stream.finished());
}

#[tokio::test]
async fn error_after_rows_comes_next() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    // 3번째 행에서 실패한다.
    let sql = format!(
        "{} SELECT CASE WHEN i < 3 THEN i ELSE abs(-9223372036854775808) END FROM n",
        numbers(5)
    );
    let mut stream = open(conn.as_mut(), &sql).await;

    assert_eq!(rows(&mut *stream, CHUNK).await, 2);
    assert!(!stream.finished());
    let err = stream.next_chunk(CHUNK).await;
    assert!(
        matches!(&err, Err(QueryError::Server(err)) if err.message.contains("overflow")),
        "{err:?}"
    );
    assert!(stream.finished());
    assert_eq!(stream.next_chunk(CHUNK).await.unwrap(), None);
    drop(stream);
    assert_eq!(single(conn.as_mut(), "SELECT 1").await, Value::Int(1));
}

/// 세션은 다른 명령을 기다리며 `next_chunk`를 버린다. 버려도 같은 스트림과 다음 문장이 맞아야 한다.
#[tokio::test]
async fn dropped_chunk_future_keeps_the_stream_usable() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    // 첫 행은 바로 나오고 둘째 행은 약 0.3초 넘게 걸린다.
    let sql = format!(
        "SELECT 1 UNION ALL SELECT * FROM ({} SELECT max(i) FROM n)",
        numbers(5_000_000)
    );
    let mut stream = open(conn.as_mut(), &sql).await;

    let dropped = tokio::time::timeout(Duration::from_millis(5), stream.next_chunk(CHUNK)).await;
    assert!(dropped.is_err(), "아직 받는 중이어야 한다");
    let mut seen = 0;
    while let Some(chunk) = stream.next_chunk(CHUNK).await.unwrap() {
        seen += chunk.row_count();
    }
    assert_eq!(seen, 2);

    drop(stream);
    assert_eq!(single(conn.as_mut(), "SELECT 1").await, Value::Int(1));
}

/// 보기만 하는 결과가 다른 프로그램의 쓰기를 막지 않는다. 첫 묶음만 받아도 드라이버가 끝까지 읽어 잠금을 놓는다.
#[tokio::test]
async fn small_result_releases_lock() {
    let db = Db::new(&format!(
        "CREATE TABLE w(a); CREATE TABLE t(a, b);
         {} INSERT INTO t SELECT i, '값' || i FROM n",
        numbers(10_000)
    ));
    let mut conn = connect(&db.read_only()).await;
    let mut stream = open(conn.as_mut(), "SELECT * FROM t").await;
    assert_eq!(rows(&mut *stream, CHUNK).await, 1_000);

    wait_for(|| writable(&db)).await;

    // 미리 읽은 행은 그대로 받는다.
    let mut rest = 0;
    while let Some(chunk) = stream.next_chunk(CHUNK).await.unwrap() {
        rest += chunk.row_count();
    }
    assert_eq!(rest, 9_000);
}

/// 한도보다 큰 결과는 닫을 때까지 잠금을 쥔다. 버리면 바로 놓는다.
#[tokio::test]
async fn big_result_holds_lock_until_dropped() {
    let rows_over_limit = READ_AHEAD_BYTES / 1_000 + 2_000;
    let db = Db::new(&format!(
        "CREATE TABLE w(a); CREATE TABLE t(b);
         {} INSERT INTO t SELECT zeroblob(1000) FROM n",
        numbers(u32::try_from(rows_over_limit).unwrap())
    ));
    let mut conn = connect(&db.config()).await;
    let mut stream = open(conn.as_mut(), "SELECT * FROM t").await;
    assert_eq!(rows(&mut *stream, CHUNK).await, 1_000);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!writable(&db), "미리 읽기 한도를 넘었으므로 아직 열려 있다");

    drop(stream);

    wait_for(|| writable(&db)).await;
}

#[tokio::test]
async fn dropped_result_releases_lock_before_next_write() {
    let db = Db::new(&format!(
        "CREATE TABLE t(a); {} INSERT INTO t SELECT i FROM n",
        numbers(200_000)
    ));
    let mut conn = connect(&db.config()).await;
    for _ in 0..20 {
        let mut stream = open(conn.as_mut(), "SELECT * FROM t a, t b").await;
        assert_eq!(rows(&mut *stream, CHUNK).await, 1_000);
        drop(stream);
        // 같은 연결의 다음 문장은 앞 결과를 닫은 뒤에 실행된다.
        common::command(conn.as_mut(), "UPDATE t SET a = a WHERE rowid = 1").await;
        assert!(
            db.other_program()
                .execute_batch("UPDATE t SET a = a WHERE rowid = 2")
                .is_ok()
        );
    }
}
