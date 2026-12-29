//! 취소와 버린 결과. 멈춘 것은 서버의 목록에서 사라진 것까지 본다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::{Duration, Instant};

use common::{CHUNK, LATEST, NetConfig as _, PREVIOUS, Running, all_rows, command, connect, start};
use dadb_core::{Connection, Execution, Password, QueryError, Value};

/// 로드맵 합격 기준: 취소하면 1초 안에 멈춘다.
const CANCEL_LIMIT: Duration = Duration::from_secs(1);

/// 행을 내지 않고 계산만 한다. 멈추지 않으면 몇 시간이 걸린다.
const COMPUTING: &str = "SELECT count() FROM numbers(100000000000000) WHERE sipHash64(number) = 1";

/// 받는 만큼 끝없이 보낸다.
const SENDING: &str = "SELECT number, repeat('x', 1000) FROM numbers(100000000000)";

#[tokio::test(flavor = "multi_thread")]
async fn cancels_latest() {
    checks(&start(LATEST).await).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancels_previous() {
    checks(&start(PREVIOUS).await).await;
}

async fn checks(server: &Running) {
    let config = server.config().await;
    let mut conn = connect(&config).await;
    let conn = &mut *conn;
    computing_stops(server, conn).await;
    writing_stops(server, conn).await;
    open_result_stops(server, conn).await;
    late_cancel_does_not_stop_the_next(conn).await;
    cancel_before_sending_does_not_run(conn).await;
    dropped_work_stops(server, conn).await;
    cancel_while_the_session_is_locked(conn).await;
    drop(
        server
            .client("CREATE USER lowly IDENTIFIED BY 'lowly-pw'")
            .await,
    );

    // `system.processes`를 읽을 권한이 없는 보통 사용자도 자기 문장을 멈춘다.
    let mut plain = config.clone();
    plain.net().user = "lowly".into();
    plain.net().password = Password::new("lowly-pw");
    let mut conn = connect(&plain).await;
    let conn = &mut *conn;
    computing_stops(server, conn).await;
    dropped_work_stops(server, conn).await;
}

async fn run_to_end(conn: &mut dyn Connection, sql: &str) -> Result<(), QueryError> {
    if let Execution::Rows(mut stream) = conn.execute(sql).await? {
        while stream.next_chunk(CHUNK).await?.is_some() {}
    }
    Ok(())
}

/// `sql`을 실행하고 0.5초 뒤에 취소한다. 취소한 뒤 끝날 때까지의 시간.
async fn cancel_running(conn: &mut dyn Connection, sql: &str) -> Duration {
    let cancel = conn.cancel_handle();
    cancel.reset();
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let asked = Instant::now();
        cancel.cancel().await.expect("취소가 닿아야 한다");
        asked
    });
    let err = run_to_end(conn, sql).await.expect_err("취소돼야 한다");
    let ended = Instant::now();
    assert!(matches!(err, QueryError::Cancelled), "{sql}: {err:?}");
    let asked = canceller.await.expect("취소가 끝나야 한다");
    conn.cancel_handle().reset();
    ended.duration_since(asked)
}

async fn still_works(conn: &mut dyn Connection) {
    assert_eq!(all_rows(conn, "SELECT 1").await, [[Value::Int(1)]]);
}

/// 서버에 시험의 문장이 하나도 남지 않는다.
async fn nothing_runs(server: &Running) {
    let began = Instant::now();
    loop {
        let left = server
            .client(
                "SELECT query FROM system.processes \
                 WHERE query LIKE '%numbers(1000%' AND query NOT LIKE '%processes%'",
            )
            .await;
        if left.is_empty() {
            return;
        }
        assert!(began.elapsed() < Duration::from_secs(10), "{left}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn computing_stops(server: &Running, conn: &mut dyn Connection) {
    let took = cancel_running(conn, COMPUTING).await;
    assert!(took < CANCEL_LIMIT, "{took:?}");
    nothing_runs(server).await;
    still_works(conn).await;
}

/// 열이 없는 문장.
async fn writing_stops(server: &Running, conn: &mut dyn Connection) {
    command(
        conn,
        "CREATE TABLE sink (n UInt64) ENGINE = MergeTree ORDER BY n",
    )
    .await;
    let sql = "INSERT INTO sink SELECT number FROM numbers(100000000000000) \
               WHERE sipHash64(number) = 1";
    let took = cancel_running(conn, sql).await;
    assert!(took < CANCEL_LIMIT, "{took:?}");
    nothing_runs(server).await;
    command(conn, "DROP TABLE sink").await;
}

/// 받기를 멈춘 큰 결과. 서버는 보내다 막혀 있다.
async fn open_result_stops(server: &Running, conn: &mut dyn Connection) {
    let cancel = conn.cancel_handle();
    cancel.reset();
    let Execution::Rows(mut stream) = conn.execute(SENDING).await.expect("실행해야 한다")
    else {
        panic!("열 있는 결과여야 한다");
    };
    let first = stream.next_chunk(CHUNK).await.expect("행을 받아야 한다");
    assert!(first.is_some());
    tokio::time::sleep(Duration::from_millis(500)).await;
    let asked = Instant::now();
    cancel.cancel().await.expect("취소가 닿아야 한다");
    let err = loop {
        match stream.next_chunk(CHUNK).await {
            Ok(Some(_)) => {}
            Ok(None) => panic!("취소로 끝나야 한다"),
            Err(err) => break err,
        }
    };
    assert!(matches!(err, QueryError::Cancelled), "{err:?}");
    // 서버가 막힌 보내기를 끝내지 못하면 소켓을 닫을 때까지 1초를 더 기다린다.
    let took = asked.elapsed();
    assert!(took < CANCEL_LIMIT * 2, "{took:?}");
    assert!(stream.finished());
    drop(stream);
    cancel.reset();
    nothing_runs(server).await;
    still_works(conn).await;
}

async fn late_cancel_does_not_stop_the_next(conn: &mut dyn Connection) {
    let cancel = conn.cancel_handle();
    for _ in 0..20 {
        cancel.reset();
        still_works(conn).await;
        cancel.cancel().await.expect("쉬는 연결에도 된다");
        cancel.reset();
        run_to_end(conn, "SELECT sleep(0.05)")
            .await
            .expect("다음 문장은 멈추지 않는다");
    }
}

async fn cancel_before_sending_does_not_run(conn: &mut dyn Connection) {
    let cancel = conn.cancel_handle();
    cancel.reset();
    cancel.cancel().await.expect("할 일이 없어도 된다");
    let sql = "CREATE TABLE never (n UInt8) ENGINE = Memory";
    let err = conn.execute(sql).await.expect_err("보내지 않아야 한다");
    assert!(matches!(err, QueryError::Cancelled), "{err:?}");
    cancel.reset();
    let found = all_rows(
        conn,
        "SELECT count() FROM system.tables WHERE name = 'never'",
    )
    .await;
    assert_eq!(found, [[Value::Int(0)]]);
}

/// 끝나지 않은 실행을 버리면 서버에서도 멈추고, 세션이 풀려 다음 문장이 곧 돈다.
async fn dropped_work_stops(server: &Running, conn: &mut dyn Connection) {
    // 답이 오기 전.
    let waited = tokio::time::timeout(Duration::from_millis(500), conn.execute(COMPUTING)).await;
    assert!(waited.is_err(), "아직 돌고 있어야 한다");
    drop(waited);
    let began = Instant::now();
    still_works(conn).await;
    let took = began.elapsed();
    assert!(took < Duration::from_secs(2), "{took:?}");
    nothing_runs(server).await;

    // 첫 행만 받고 뒤는 계산하는 중.
    let sql = "SELECT number FROM numbers(100000000000000) \
               WHERE number < 5000 OR sipHash64(number) = 1 SETTINGS max_block_size = 1000";
    let Execution::Rows(mut stream) = conn.execute(sql).await.expect("실행해야 한다") else {
        panic!("열 있는 결과여야 한다");
    };
    let first = stream.next_chunk(CHUNK).await.expect("행을 받아야 한다");
    assert!(first.is_some());
    drop(stream);
    let began = Instant::now();
    still_works(conn).await;
    let took = began.elapsed();
    assert!(took < Duration::from_secs(2), "{took:?}");
    nothing_runs(server).await;
}

/// 버린 문장이 멈추기를 기다리는 동안에도 취소된다. 다음 문장은 돌지 않는다.
async fn cancel_while_the_session_is_locked(conn: &mut dyn Connection) {
    // 한 행에 3초씩 쉬어 멈추라고 해도 그 행이 끝나야 멈춘다.
    let slow = "SELECT sleepEachRow(3) FROM numbers(2) SETTINGS max_block_size = 1";
    let cancel = conn.cancel_handle();
    cancel.reset();
    let waited = tokio::time::timeout(Duration::from_millis(300), conn.execute(slow)).await;
    drop(waited);
    let took = cancel_running(conn, "CREATE TABLE never (n UInt8) ENGINE = Memory").await;
    assert!(took < CANCEL_LIMIT * 2, "{took:?}");
    let found = all_rows(
        conn,
        "SELECT count() FROM system.tables WHERE name = 'never'",
    )
    .await;
    assert_eq!(found, [[Value::Int(0)]]);
}

/// 계산만 하는 문장을 취소해 끝날 때까지의 시간. 서버마다 10회.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "측정용(#185): 취소에 걸리는 시간(release로 돌린다)"]
async fn cancel_time() {
    for tag in [LATEST, PREVIOUS] {
        let server = start(tag).await;
        let mut conn = connect(&server.config().await).await;
        let mut times = Vec::new();
        for _ in 0..10 {
            times.push(cancel_running(&mut *conn, COMPUTING).await);
        }
        times.sort();
        println!("{tag}: 취소 중앙값 {:?}, 최대 {:?}", times[5], times[9]);
    }
}
