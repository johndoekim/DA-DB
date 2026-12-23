#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::NetConfig as _;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{
    CHUNK, all_rows, backend_pid, cancel_during, command, connect, first_chunk, observer,
    start_postgres, wait_until,
};
use dadb_core::{CancelHandle, Connection, Execution, QueryError, TlsMode, Value};

/// 로드맵 합격 기준: 취소하면 1초 안에 서버에서 쿼리가 멈춘다.
const CANCEL_LIMIT: Duration = Duration::from_secs(1);
const CANCEL_REPEATS: usize = 10;

#[tokio::test(flavor = "multi_thread")]
async fn cancel_stops_running_query_and_keeps_connection() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();

    let mut elapsed = Vec::with_capacity(CANCEL_REPEATS);
    for _ in 0..CANCEL_REPEATS {
        // 세션처럼 문장마다 앞 취소의 표시를 지운다.
        cancel.reset();
        let (result, took) = cancel_during(
            first_chunk(&mut *conn, "SELECT pg_sleep(60)"),
            &*cancel,
            &observer,
            pid,
        )
        .await;

        assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
        assert!(took < CANCEL_LIMIT, "{took:?}");
        elapsed.push(took);
    }

    cancel.reset();
    assert_eq!(backend_pid(&mut *conn).await, pid);
    elapsed.sort();
    println!(
        "cancel→idle: max {:?}, median {:?}",
        elapsed[elapsed.len() - 1],
        elapsed[elapsed.len() / 2]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_stops_running_command() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();

    let (result, took) = cancel_during(
        conn.execute("DO $$ BEGIN PERFORM pg_sleep(60); END $$"),
        &*cancel,
        &observer,
        pid,
    )
    .await;

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    assert!(took < CANCEL_LIMIT, "{took:?}");
    // 실행 결과는 연결을 빌리므로 놓아준 뒤에 같은 연결을 쓴다.
    drop(result);
    cancel.reset();
    assert_eq!(backend_pid(&mut *conn).await, pid);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_on_idle_connection_is_harmless() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let cancel = conn.cancel_handle();

    cancel.cancel().await.unwrap();
    // 늦게 도착한 취소가 다음 쿼리를 멈추는 경합은 이 테스트가 보는 것이 아니다.
    tokio::time::sleep(Duration::from_millis(200)).await;
    // 세션처럼 다음 문장 전에 취소 표시를 지운다. 표시가 남으면 `execute`는 보내지 않고 `Cancelled`다.
    cancel.reset();

    assert_eq!(
        all_rows(&mut *conn, "SELECT 1::int4").await,
        vec![vec![Value::Int(1)]]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn statement_timeout_is_not_reported_as_cancel() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    command(&mut *conn, "SET statement_timeout = '100ms'").await;

    let result = first_chunk(&mut *conn, "SELECT pg_sleep(5)").await;

    let Err(QueryError::Server(err)) = result else {
        panic!("시간 초과는 서버 에러여야 한다: {result:?}");
    };
    assert_eq!(&*err.sqlstate, "57014");
}

/// 저장점을 두지 않는 문장(여기서는 따옴표로 쓴 함수 이름을 몰라서)의 취소는 PostgreSQL 그대로 트랜잭션을 실패시킨다.
/// 저장점을 두는 읽기는 `tests/read_point.rs`에 있다(#122).
#[tokio::test(flavor = "multi_thread")]
async fn cancel_inside_transaction_aborts_it() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();
    command(&mut *conn, "BEGIN").await;

    let (result, _) = cancel_during(
        first_chunk(&mut *conn, r#"SELECT "pg_sleep"(60)"#),
        &*cancel,
        &observer,
        pid,
    )
    .await;
    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    cancel.reset();

    let err = match conn.execute("SELECT 1::int4").await {
        Err(QueryError::Server(err)) => err,
        other => panic!("깨진 트랜잭션은 서버 에러여야 한다: {other:?}"),
    };
    assert_eq!(&*err.sqlstate, "25P02");
    command(&mut *conn, "ROLLBACK").await;
    assert_eq!(
        all_rows(&mut *conn, "SELECT 1::int4").await,
        vec![vec![Value::Int(1)]]
    );
}

/// 트랜잭션 밖의 `DELETE … RETURNING`을 첫 묶음 뒤(서버가 남은 행을 보내려고 기다리는 중)에 취소하고 이어 읽는다.
///
/// PostgreSQL 서버는 `RETURNING` 행을 문장을 끝까지 실행해 모아 둔 뒤 보낸다. 보내는 동안에는 취소를 받지 않아 결과는
/// 끝까지 오고, 문장은 커밋된다(2026-12-07 PostgreSQL 18에서 확인). 앱은 오래 열린 쓰기 결과를 취소하지 않는다.
/// 이 서버에서는 취소해도 잃지 않지만 멈추지도 않는다. 열린 `RETURNING`을 취소하면 SQLite 엔진은 되돌린다.
#[tokio::test(flavor = "multi_thread")]
async fn returning_rows_ignore_cancel_while_sending() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();
    command(
        &mut *conn,
        "CREATE TABLE big AS \
         SELECT g::int8 AS id, repeat('x', 100) AS pad FROM generate_series(1, 1000000) AS g",
    )
    .await;

    let ended;
    {
        let Execution::Rows(mut stream) = conn
            .execute("DELETE FROM big RETURNING id, pad")
            .await
            .unwrap()
        else {
            panic!("열이 있는 결과여야 한다");
        };
        stream.next_chunk(CHUNK).await.unwrap().unwrap();
        wait_until(
            &observer,
            pid,
            |a| a.and_then(|a| a.wait_event.as_deref()) == Some("ClientWrite"),
            Duration::from_secs(15),
        )
        .await
        .expect("서버가 남은 행을 보내려고 기다려야 한다");

        cancel.cancel().await.unwrap();
        ended = loop {
            match stream.next_chunk(CHUNK).await {
                Ok(Some(_)) => {}
                other => break other,
            }
        };
    }
    cancel.reset();

    assert!(matches!(ended, Ok(None)), "끝까지 와야 한다: {ended:?}");
    assert_eq!(
        all_rows(&mut *conn, "SELECT count(*) FROM big").await,
        vec![vec![Value::Int(0)]],
        "커밋되어야 한다"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_after_connection_dropped_returns() {
    let (_pg, config) = start_postgres().await;
    let conn = connect(&config).await;
    let cancel = conn.cancel_handle();
    drop(conn);

    let finished = tokio::time::timeout(Duration::from_secs(5), cancel.cancel()).await;

    assert!(finished.is_ok(), "취소 요청이 멈추지 않고 끝나야 한다");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_flag_is_cleared_only_by_reset() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let cancel = conn.cancel_handle();

    command(&mut *conn, "SET statement_timeout = '50ms'").await;
    // 쉬고 있는 백엔드에 닿은 취소는 서버가 버린다. 드라이버의 취소 표시만 남는다. 표시가 있으면 문장을 보내지 않고
    // 취소로 끝낸다(#75, 27-12).
    cancel.cancel().await.unwrap();
    let kept = first_chunk(&mut *conn, "SELECT pg_sleep(1)").await;
    cancel.reset();
    let cleared = first_chunk(&mut *conn, "SELECT pg_sleep(1)").await;

    assert!(matches!(kept, Err(QueryError::Cancelled)), "{kept:?}");
    let Err(QueryError::Server(err)) = cleared else {
        panic!("표시를 지운 뒤 시간 초과는 서버 에러여야 한다: {cleared:?}");
    };
    assert_eq!(&*err.sqlstate, "57014");
}

/// 앞 결과를 놓은 뒤 실행해 취소할 쓰기 둘. `INSERT`는 prepare 왕복 뒤 보내기 직전의 표시 확인으로도 막힌다. 머리글이
/// 있는 `COPY`는 prepare 없이 곧바로 보내므로 놓은 결과가 끝나기를 기다려야만 막힌다.
const NEXT_WRITES: [&str; 2] = [
    "INSERT INTO discard_next VALUES (1)",
    "COPY (INSERT INTO discard_next VALUES (1) RETURNING id) TO STDOUT WITH (FORMAT csv, HEADER)",
];

/// 행마다 10 KB를 내며 5 ms씩 쉬는 결과. 취소하지 않으면 500초 걸린다. `extra`는 더할 열이다.
fn slow_result(extra: &str) -> String {
    format!(
        "SELECT g, repeat('x', 10000){extra} FROM generate_series(1, 100000) AS g \
         WHERE pg_sleep(0.005) IS NOT NULL"
    )
}

/// 끝까지 읽지 않고 놓은 결과를 버리는 동안 취소하면, 다음 문장은 보내지 않고 취소로 끝난다(#75, 27-12). 그 취소는
/// 앞 문장에 닿았다. 고치기 전에는 앞 문장만 멈추고 다음 문장(`INSERT`)이 그대로 실행됐다.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_while_discarding_does_not_run_next() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let cancel = conn.cancel_handle();
    command(&mut *conn, "CREATE TABLE discard_next (id int)").await;
    let one = dadb_core::ChunkLimit {
        rows: 1,
        bytes: usize::MAX,
    };

    for next in NEXT_WRITES {
        cancel.reset();
        let Execution::Rows(mut rows) =
            conn.execute(&slow_result("")).await.expect("실행해야 한다")
        else {
            panic!("열 있는 결과여야 한다");
        };
        assert!(rows.next_chunk(one).await.expect("첫 행").is_some());
        drop(rows);

        write_is_cancelled(&mut *conn, &*cancel, next).await;
    }
}

/// 값 해석 실패로 끝난 결과도 서버는 남은 행을 계속 보낸다. 그 결과를 놓고 다음 문장을 실행하다 누른 취소도 다음
/// 문장을 실행하지 않는다(27-12).
#[tokio::test(flavor = "multi_thread")]
async fn cancel_after_decode_error_does_not_run_next() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let cancel = conn.cancel_handle();
    command(&mut *conn, "CREATE TABLE discard_next (id int)").await;
    // 행마다 해석 한도(32겹)를 넘는 값을 낸다. 첫 행에서 해석이 실패해도 서버는 계속 보낸다.
    let deep = format!(", {}1{} AS bad", "ROW(".repeat(33), ")".repeat(33));

    for next in NEXT_WRITES {
        cancel.reset();
        let Execution::Rows(mut rows) = conn
            .execute(&slow_result(&deep))
            .await
            .expect("실행해야 한다")
        else {
            panic!("열 있는 결과여야 한다");
        };
        let first = rows.next_chunk(CHUNK).await;
        assert!(matches!(first, Err(QueryError::Decode { .. })), "{first:?}");
        drop(rows);

        write_is_cancelled(&mut *conn, &*cancel, next).await;
    }
}

/// 쓰기 `sql`을 실행하고 300 ms 뒤 취소한다. 앞 결과가 서버에서 아직 끝나지 않았으면 취소는 앞 문장에 닿는다. 그래도
/// 쓰기는 `Cancelled`로 끝나고 실행되지 않아야 한다.
async fn write_is_cancelled(conn: &mut dyn Connection, cancel: &dyn CancelHandle, sql: &str) {
    cancel.reset();
    let (next, ()) = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::join!(async { conn.execute(sql).await.map(|_| ()) }, async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            cancel.cancel().await.expect("취소가 닿아야 한다");
        })
    })
    .await
    .expect("앞 결과를 버리기가 취소로 끝나야 한다");

    assert!(
        matches!(next, Err(QueryError::Cancelled)),
        "{sql}: {next:?}"
    );
    cancel.reset();
    assert_eq!(
        all_rows(conn, "SELECT count(*) FROM discard_next").await,
        [[Value::Int(0)]],
        "{sql}"
    );
}

/// 앱 세션이 다시 실행하는 순서를 드라이버만으로 따라 해, 늦은 취소가 다음 쿼리를 멈추지 않는지 본다.
///
/// - 사람이 첫 묶음을 보다가 다시 실행하는 흐름이라 그사이(300 ms) 서버는 남은 행을 다 보내 둔다.
/// - 화면은 취소와 닫기를 함께 보내므로, 취소 요청이 나가는 동안 스트림이 버려져 남은 행이 곧바로 읽힌다.
///   이전 쿼리는 금방 끝나고 취소는 쉬는 백엔드에 닿는다.
/// - 세션은 취소 요청이 끝난 뒤 다음 쿼리를 보낸다. `cancel`이 보낸 직후가 아니라 서버가 처리한 뒤에
///   돌아와야 다음 쿼리가 늦게 닿은 취소에 멈추지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_before_next_query_does_not_hit_it() {
    const REPEATS: usize = 20;
    let (_pg, base) = start_postgres().await;
    // TLS를 시도하면 취소 요청도 SSLRequest 왕복을 거쳐 서버 쪽 연결이 먼저 열린다. 평문이면 그 왕복이 없어
    // 취소 요청을 보낸 뒤 서버가 처리하기까지의 틈이 가장 크다. 둘 다 본다.
    for tls in [TlsMode::Disable, TlsMode::Prefer] {
        let mut config = base.clone();
        config.net().tls = tls.clone();
        let mut conn = connect(&config).await;
        let cancel = conn.cancel_handle();

        let mut waits = Vec::with_capacity(REPEATS);
        for round in 0..REPEATS {
            {
                let Execution::Rows(mut stream) = conn
                    .execute("SELECT generate_series(1, 100000)")
                    .await
                    .unwrap()
                else {
                    panic!("열이 있는 결과여야 한다");
                };
                stream.next_chunk(CHUNK).await.unwrap();
                tokio::time::sleep(Duration::from_millis(300)).await;
                let started = Instant::now();
                let sending = Arc::clone(&cancel);
                let sent = tokio::spawn(async move { sending.cancel().await });
                drop(stream);
                sent.await.unwrap().unwrap();
                waits.push(started.elapsed());
            }
            cancel.reset();

            let next = first_chunk(&mut *conn, "SELECT pg_sleep(0.05), 1").await;

            assert!(next.is_ok(), "{tls:?} {round}번째: {next:?}");
        }
        waits.sort();
        let (median, max) = (waits[waits.len() / 2], waits[waits.len() - 1]);
        println!("{tls:?} 취소 요청 대기: 중앙값 {median:?}, 최대 {max:?}");
        // 다시 실행이 이만큼 늦어진다. 다른 주소(예: localhost의 ::1)로 보내면 Windows에서 약 2초가 걸린다.
        assert!(
            max < CANCEL_LIMIT,
            "{tls:?} 취소 요청이 오래 걸렸다: {max:?}"
        );
    }
}
