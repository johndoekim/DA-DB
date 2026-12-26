//! 실행 중에 서버가 보낸 메시지(#155): 등급과 덧붙인 글, 문장이 끝나기 전에 온 메시지, 실패한 문장의 메시지, 상한.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{CHUNK, all_rows, command, connect, start_postgres};
use dadb_core::{Connection, Execution, MAX_MESSAGES, MessageLog, MessageTail};
use tokio::sync::Notify;

/// 듣기 시작한 칸과, 메시지가 오면 깨는 알림.
fn listen(conn: &dyn Connection) -> (Arc<MessageLog>, Arc<Notify>) {
    let log = conn.message_log().expect("PostgreSQL은 메시지를 보낸다");
    let arrived = Arc::new(Notify::new());
    let wake = Arc::clone(&arrived);
    log.listen(move || wake.notify_one());
    (log, arrived)
}

fn texts(tail: &MessageTail) -> Vec<String> {
    tail.iter()
        .map(|message| {
            let mut text = String::new();
            message.write_to(&mut text);
            text
        })
        .collect()
}

#[tokio::test]
async fn messages_arrive_with_their_statement() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    let (log, arrived) = listen(conn);

    command(conn, "DROP TABLE IF EXISTS no_such_table").await;
    assert_eq!(
        texts(&log.take()),
        ["NOTICE: table \"no_such_table\" does not exist, skipping"]
    );

    command(
        conn,
        "DO $$ BEGIN \
         RAISE WARNING 'careful' USING DETAIL = 'why', HINT = 'how'; \
         RAISE INFO 'for you'; RAISE DEBUG 'hidden by default'; END $$",
    )
    .await;
    assert_eq!(
        texts(&log.take()),
        ["WARNING: careful\nDETAIL: why\nHINT: how", "INFO: for you"]
    );

    // 결과가 있는 문장의 메시지는 행과 함께 온다.
    command(
        conn,
        "CREATE FUNCTION noisy(n int) RETURNS int LANGUAGE plpgsql AS \
         $$ BEGIN RAISE NOTICE 'row %', n; RETURN n; END $$",
    )
    .await;
    assert_eq!(
        all_rows(conn, "SELECT noisy(g) FROM generate_series(1, 2) g")
            .await
            .len(),
        2
    );
    assert_eq!(texts(&log.take()), ["NOTICE: row 1", "NOTICE: row 2"]);

    // 실패한 문장도 그 앞의 메시지를 남긴다.
    assert!(
        conn.execute("DO $$ BEGIN RAISE NOTICE 'before'; RAISE EXCEPTION 'boom'; END $$")
            .await
            .is_err()
    );
    assert_eq!(texts(&log.take()), ["NOTICE: before"]);

    // 문장이 도는 동안 온 메시지를 끝나기 전에 읽는다.
    while_running(conn, &log, &arrived).await;

    // 메시지가 쏟아져도 마지막 것만 담고 수를 센다. 연결은 그대로 쓴다.
    command(
        conn,
        "DO $$ BEGIN FOR i IN 1..50000 LOOP RAISE NOTICE '%', i; END LOOP; END $$",
    )
    .await;
    let flood = log.take();
    assert_eq!(flood.total(), 50_000);
    let kept = texts(&flood);
    assert_eq!(kept.len(), MAX_MESSAGES);
    assert_eq!(kept.last().map(String::as_str), Some("NOTICE: 50000"));
    assert_eq!(all_rows(conn, "SELECT 1").await.len(), 1);
}

async fn while_running(conn: &mut dyn Connection, log: &MessageLog, arrived: &Notify) {
    let cancel = conn.cancel_handle();
    // 앞 문장들이 남긴 알림을 비운다.
    let _ = tokio::time::timeout(Duration::from_millis(1), arrived.notified()).await;
    let run = conn.execute("DO $$ BEGIN RAISE NOTICE 'started'; PERFORM pg_sleep(60); END $$");
    let watch = async {
        arrived.notified().await;
        let seen = texts(&log.take());
        cancel.cancel().await.expect("취소를 보내야 한다");
        seen
    };
    let (result, seen) =
        tokio::time::timeout(Duration::from_secs(20), async { tokio::join!(run, watch) })
            .await
            .expect("메시지가 문장이 끝나기 전에 와야 한다");
    assert!(result.is_err(), "취소로 끝나야 한다");
    assert_eq!(seen, ["NOTICE: started"]);
    // 세션처럼 다음 문장 앞에서 취소 표시를 지운다.
    cancel.reset();
}

/// 듣는 쪽이 없는 연결(트리 연결)은 메시지를 담지 않는다.
#[tokio::test]
async fn unheard_messages_are_not_kept() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    command(conn, "DROP TABLE IF EXISTS no_such_table").await;
    let log = conn.message_log().expect("PostgreSQL은 메시지를 보낸다");
    assert!(log.take().is_empty());
}

/// 기록용 측정: 메시지가 없는 10만 행 결과를 받는 시간. 연결 작업이 메시지를 꺼내도록 바꾼 비용을 `main`과 견준다.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "기록용 측정이다"]
async fn quiet_result_timing() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let sql = "SELECT g, repeat('x', 40) FROM generate_series(1, 100000) g";
    let mut times = Vec::new();
    for _ in 0..15 {
        let start = std::time::Instant::now();
        let Ok(Execution::Rows(mut rows)) = conn.execute(sql).await else {
            panic!("열이 있는 결과여야 한다");
        };
        while rows
            .next_chunk(CHUNK)
            .await
            .expect("행을 받아야 한다")
            .is_some()
        {}
        times.push(start.elapsed());
    }
    times.sort();
    println!("10만 행: 중앙값 {:?}", times[times.len() / 2]);
}

/// 기록용 측정: `NOTICE` 100만 개. 세션처럼 0.1초마다 꺼내며 끝날 때까지 걸린 시간을 남긴다. 메모리는 프로세스의 최대
/// 작업 집합으로 밖에서 본다.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "기록용 측정이다"]
async fn flood_timing() {
    let count: u64 = std::env::var("NOTICES").map_or(1_000_000, |n| n.parse().unwrap());
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    let (log, _) = listen(conn);
    let sql = format!(
        "DO $$ BEGIN FOR i IN 1..{count} LOOP RAISE NOTICE 'row % %', i, repeat('x', 40); END LOOP; END $$"
    );
    let start = std::time::Instant::now();
    let mut shown = MessageTail::default();
    {
        let run = command(conn, &sql);
        tokio::pin!(run);
        loop {
            tokio::select! {
                _ = &mut run => break,
                () = tokio::time::sleep(Duration::from_millis(100)) => shown.append(log.take()),
            }
        }
    }
    shown.append(log.take());
    println!("NOTICE {count}개: {:?}", start.elapsed());
    assert_eq!(shown.total(), count);
}
