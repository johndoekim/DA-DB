//! 실행 중에 서버가 보낸 메시지(#155): `PRINT`, 낮은 심각도의 `RAISERROR`, 문장이 끝나기 전에 온 메시지. 컨테이너 하나에서
//! 차례로 본다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{MAIN, all_results, command, connect, failure, start};
use dadb_core::{Connection, MessageLog, MessageTail};
use tokio::sync::Notify;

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
async fn messages_arrive_with_their_batch() {
    let server = start(MAIN).await;
    let mut conn = connect(&server.config().await).await;
    let conn = conn.as_mut();
    let log = conn.message_log().expect("SQL Server는 메시지를 보낸다");
    let arrived = Arc::new(Notify::new());
    let wake = Arc::clone(&arrived);
    log.listen(move || wake.notify_one());

    // 글만 있는 메시지에는 번호를 붙이지 않는다.
    command(conn, "PRINT N'하나'; RAISERROR('둘', 5, 1)").await;
    assert_eq!(texts(&log.take()), ["하나", "둘"]);

    // 결과 사이와 뒤에 온 메시지도 받는다.
    let results = all_results(conn, "SELECT 1; PRINT 'a'; SELECT 2; PRINT 'b'")
        .await
        .expect("실행해야 한다");
    assert_eq!(results.len(), 2);
    assert_eq!(texts(&log.take()), ["a", "b"]);

    // DB를 바꾼 알림은 사용자의 문장이 낸 메시지가 아니다.
    command(conn, "USE tempdb; USE master").await;
    assert!(log.take().is_empty());

    // 서버가 낸 메시지에는 번호가 있다.
    command(conn, "CREATE TABLE #t (a int PRIMARY KEY)").await;
    failure(conn, "PRINT 'before'; INSERT #t VALUES (1), (1)").await;
    let seen = texts(&log.take());
    assert_eq!(seen[0], "before", "{seen:?}");
    assert!(seen[1].starts_with("Msg 3621: "), "{seen:?}");

    while_running(conn, &log, &arrived).await;
}

/// 배치가 도는 동안 온 메시지를 끝나기 전에 읽는다.
async fn while_running(conn: &mut dyn Connection, log: &MessageLog, arrived: &Notify) {
    let cancel = conn.cancel_handle();
    // 앞 문장들이 남긴 알림을 비운다.
    let _ = tokio::time::timeout(Duration::from_millis(1), arrived.notified()).await;
    let run = conn.execute("RAISERROR('started', 0, 1) WITH NOWAIT; WAITFOR DELAY '00:01:00'");
    let watch = async {
        arrived.notified().await;
        let seen = texts(&log.take());
        cancel.cancel().await.expect("취소를 보내야 한다");
        seen
    };
    let (result, seen) =
        tokio::time::timeout(Duration::from_secs(20), async { tokio::join!(run, watch) })
            .await
            .expect("메시지가 배치가 끝나기 전에 와야 한다");
    assert!(result.is_err(), "취소로 끝나야 한다");
    assert_eq!(seen, ["started"]);
}
