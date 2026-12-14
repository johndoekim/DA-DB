//! 취소: `KILL QUERY`를 다른 연결로 보내 실행 중인 문장을 멈춘다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::NetConfig as _;

use std::time::{Duration, Instant};

use dadb_core::{Connection, Execution, QueryError, TransactionStatus, Value};

use common::{
    MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, Running, Server, all_rows,
    command, connect, start,
};

/// 서버가 KILL을 받으면 1317로 멈추는, 오래 걸리는 문장(행마다 5초, 30초).
///
/// MySQL 서버에서 `SELECT SLEEP(30)`처럼 SLEEP만 하는 문장과 `BENCHMARK`는 KILL을 받아도 에러 없이 끝난다(`1`, `0`).
/// MariaDB 서버는 SLEEP만 해도 1317이다. 두 서버 모두 1317로 멈추는 꼴은 행마다 SLEEP을 부르는 조건이다(2026-12-02
/// MySQL 9.7·MariaDB 12.3에서 확인).
const LONG_QUERY: &str = "SELECT * FROM (SELECT 1 AS x UNION ALL SELECT 2 UNION ALL SELECT 3 \
     UNION ALL SELECT 4 UNION ALL SELECT 5 UNION ALL SELECT 6) AS t WHERE SLEEP(5) = 0";

/// 문장을 끝까지 실행한다. 서버는 열 정의를 먼저 보내고 행을 만들므로 멈춤 에러는 `execute`나
/// `next_chunk` 어느 쪽에서든 온다.
async fn run_to_end(conn: &mut dyn Connection, sql: &str) -> Result<(), QueryError> {
    if let Execution::Rows(mut stream) = conn.execute(sql).await? {
        while stream.next_chunk(common::CHUNK).await?.is_some() {}
    }
    Ok(())
}

/// 실행 중인 문장을 취소하면 `Cancelled`로 끝나고, 연결은 그대로 쓴다.
async fn cancel_stops_query(running: &Running, server: Server) {
    let mut conn = connect(&running.config().await).await;
    let cancel = conn.cancel_handle();
    cancel.reset();

    let started = Instant::now();
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        cancel.cancel().await
    });
    let err = run_to_end(conn.as_mut(), LONG_QUERY)
        .await
        .expect_err("취소되어야 한다");

    canceller
        .await
        .expect("취소 작업이 끝나야 한다")
        .expect("취소 요청이 닿아야 한다");
    assert!(matches!(err, QueryError::Cancelled), "{server:?}: {err:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    conn.cancel_handle().reset();
    assert_eq!(all_rows(conn.as_mut(), "SELECT 1").await.len(), 1);
}

/// 문장이 끝난 뒤(쉬는 연결) 보낸 취소는 다음 문장을 멈추지 않는다. 세션은 취소가 돌아온 뒤 표시를 지우고
/// 다음 문장을 보낸다(`CancelGate`). 20회 되풀이한다.
async fn late_kill_does_not_stop_next_statement(running: &Running, server: Server) {
    let mut conn = connect(&running.config().await).await;
    let cancel = conn.cancel_handle();
    for round in 0..20 {
        cancel.reset();
        assert_eq!(all_rows(conn.as_mut(), "SELECT 1").await.len(), 1);
        cancel
            .cancel()
            .await
            .expect("쉬는 연결에도 취소가 닿아야 한다");
        cancel.reset();
        let next = run_to_end(
            conn.as_mut(),
            "SELECT * FROM (SELECT 1 AS x UNION ALL SELECT 2) AS t WHERE SLEEP(0.05) = 0",
        )
        .await;
        assert!(
            next.is_ok(),
            "{server:?} {round}회: 다음 문장이 멈추면 안 된다: {next:?}"
        );
    }
}

/// 끝까지 읽지 않고 놓은 결과를 버리는 동안 취소하면, 다음 문장은 보내지 않고 취소로 끝난다(#75, 27-12). `KILL`은
/// 앞 문장에 닿았다. 고치기 전에는 앞 문장만 멈추고 다음 문장(`INSERT`)이 그대로 실행됐다.
async fn cancel_while_discarding_does_not_run_next(running: &Running, server: Server) {
    let mut conn = connect(&running.config().await).await;
    let conn = conn.as_mut();
    let cancel = conn.cancel_handle();
    command(conn, "CREATE TABLE discard_next (id INT)").await;
    let numbers = common::numbers_sql(conn, 100_000).await;
    // 행마다 10 KB를 내며 5 ms씩 쉰다. 취소하지 않으면 500초 걸린다.
    let slow =
        format!("SELECT n, REPEAT('x', 10000) AS pad FROM ({numbers}) AS t WHERE SLEEP(0.005) = 0");

    cancel.reset();
    let Execution::Rows(mut rows) = conn.execute(&slow).await.expect("실행해야 한다") else {
        panic!("열 있는 결과여야 한다");
    };
    let one = dadb_core::ChunkLimit {
        rows: 1,
        bytes: usize::MAX,
    };
    assert!(rows.next_chunk(one).await.expect("첫 행").is_some());
    drop(rows);

    cancel.reset();
    let (next, ()) = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::join!(
            async {
                conn.execute("INSERT INTO discard_next VALUES (1)")
                    .await
                    .map(|_| ())
            },
            async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                cancel.cancel().await.expect("취소가 닿아야 한다");
            }
        )
    })
    .await
    .expect("앞 결과를 버리기가 취소로 끝나야 한다");

    assert!(
        matches!(next, Err(QueryError::Cancelled)),
        "{server:?}: {next:?}"
    );
    cancel.reset();
    assert_eq!(
        all_rows(conn, "SELECT COUNT(*) FROM discard_next").await,
        [[Value::Int(0)]],
        "{server:?}"
    );
}

/// 취소 연결은 DB 없이 연다. 프로필의 DB를 지운 뒤에도 취소가 된다(#75, 27-11).
async fn cancel_after_database_dropped(running: &Running, server: Server) {
    let mut root = connect(&running.root_config().await).await;
    command(root.as_mut(), "CREATE DATABASE doomed").await;
    command(root.as_mut(), "GRANT ALL ON doomed.* TO 'dadb'@'%'").await;
    let mut config = running.config().await;
    if let dadb_core::Target::Network(target) = &mut config.target {
        target.database = "doomed".into();
    }
    let mut conn = connect(&config).await;
    command(root.as_mut(), "DROP DATABASE doomed").await;
    let cancel = conn.cancel_handle();
    cancel.reset();

    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        cancel.cancel().await
    });
    let err = run_to_end(conn.as_mut(), LONG_QUERY)
        .await
        .expect_err("취소되어야 한다");

    canceller
        .await
        .expect("취소 작업이 끝나야 한다")
        .expect("DB가 없어도 취소 요청이 닿아야 한다");
    assert!(matches!(err, QueryError::Cancelled), "{server:?}: {err:?}");
}

/// 서버의 `Aborted_clients`(인사 없이 끊긴 연결 수).
async fn aborted_clients(root: &mut dyn Connection) -> i64 {
    let rows = all_rows(root, "SHOW GLOBAL STATUS LIKE 'Aborted_clients'").await;
    match rows.as_slice() {
        [row] => match row.as_slice() {
            [_, Value::Text(count)] => count.parse().expect("수여야 한다"),
            other => panic!("이름과 값이어야 한다: {other:?}"),
        },
        other => panic!("행이 하나여야 한다: {other:?}"),
    }
}

/// 연결을 닫을 때와 취소 연결이 KILL을 보낸 뒤 `COM_QUIT`으로 인사하고 끊는다. 서버의 `Aborted_clients`가
/// 늘지 않는다(#75, 27-10).
async fn quit_on_close(running: &Running, server: Server) {
    let mut root = connect(&running.root_config().await).await;
    let before = aborted_clients(root.as_mut()).await;

    let mut conn = connect(&running.config().await).await;
    assert_eq!(all_rows(conn.as_mut(), "SELECT 1").await.len(), 1);
    let cancel = conn.cancel_handle();
    cancel.reset();
    cancel
        .cancel()
        .await
        .expect("쉬는 연결에도 취소가 닿아야 한다");
    conn.close().await;
    drop(conn);
    // 서버가 끊김을 알아차릴 때까지 기다린다.
    tokio::time::sleep(Duration::from_millis(500)).await;

    assert_eq!(aborted_clients(root.as_mut()).await, before, "{server:?}");

    // 다 읽지 않은 결과가 있으면 보내다 만 패킷 뒤에 섞일 수 있어 인사 없이 끊는다.
    let mut conn = connect(&running.config().await).await;
    drop(conn.execute("SELECT 1").await.expect("실행해야 한다"));
    conn.close().await;
    drop(conn);
    tokio::time::sleep(Duration::from_millis(500)).await;

    assert_eq!(
        aborted_clients(root.as_mut()).await,
        before + 1,
        "{server:?}"
    );
}

/// 이전 LTS: 실행 중 취소와 늦은 `KILL`(#75, 27-16). 컨테이너를 한꺼번에 많이 띄우면 시작 시간 제한을 넘으므로 서버마다
/// 컨테이너 하나에서 경우를 차례로 본다.
async fn cancel_cases(server: Server) {
    let running = start(server).await;
    cancel_stops_query(&running, server).await;
    late_kill_does_not_stop_next_statement(&running, server).await;
    cancel_while_discarding_does_not_run_next(&running, server).await;
}

/// 최신: 위에 더해 끝 인사와 DB를 지운 뒤의 취소. `Aborted_clients`는 서버 전체의 수라 다른 경우보다 먼저 본다.
async fn latest_cancel_cases(server: Server) {
    let running = start(server).await;
    quit_on_close(&running, server).await;
    cancel_after_database_dropped(&running, server).await;
    cancel_stops_query(&running, server).await;
    late_kill_does_not_stop_next_statement(&running, server).await;
    cancel_while_discarding_does_not_run_next(&running, server).await;
}

#[tokio::test]
async fn mysql_latest_cancel() {
    latest_cancel_cases(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mysql_previous_cancel() {
    cancel_cases(Server::MySql(MYSQL_PREVIOUS)).await;
}

#[tokio::test]
async fn mariadb_latest_cancel() {
    latest_cancel_cases(Server::MariaDb(MARIADB_LATEST)).await;
}

#[tokio::test]
async fn mariadb_previous_cancel() {
    cancel_cases(Server::MariaDb(MARIADB_PREVIOUS)).await;
}

/// 서버가 스스로 멈춘 것(문장 시간 제한)과 다른 세션의 KILL은 사용자 취소가 아니라 서버 에러다.
async fn server_stops_are_not_cancelled(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.config().await).await;
    conn.cancel_handle().reset();

    let (limit_sql, reset_sql, timeout_code) = if server.is_mariadb() {
        (
            "SET SESSION max_statement_time = 0.2",
            "SET SESSION max_statement_time = 0",
            1969,
        )
    } else {
        (
            "SET SESSION max_execution_time = 200",
            "SET SESSION max_execution_time = 0",
            3024,
        )
    };
    run_to_end(conn.as_mut(), limit_sql)
        .await
        .expect("설정해야 한다");
    let err = run_to_end(conn.as_mut(), LONG_QUERY)
        .await
        .expect_err("시간 제한에 걸려야 한다");
    assert_eq!(common::native_code(&err), Some(timeout_code), "{err:?}");
    run_to_end(conn.as_mut(), reset_sql)
        .await
        .expect("되돌려야 한다");

    let id = match all_rows(conn.as_mut(), "SELECT CONNECTION_ID()")
        .await
        .as_slice()
    {
        [row] => match row.as_slice() {
            [dadb_core::Value::Int(id)] => *id,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    let mut admin = connect(&running.root_config().await).await;
    let killer = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        run_to_end(admin.as_mut(), &format!("KILL QUERY {id}")).await
    });
    let err = run_to_end(conn.as_mut(), LONG_QUERY)
        .await
        .expect_err("다른 세션의 KILL로 멈춰야 한다");
    killer
        .await
        .expect("작업이 끝나야 한다")
        .expect("KILL이 끝나야 한다");
    assert_eq!(common::native_code(&err), Some(1317), "{err:?}");
}

#[tokio::test]
async fn mysql_latest_server_stops() {
    server_stops_are_not_cancelled(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mariadb_latest_server_stops() {
    server_stops_are_not_cancelled(Server::MariaDb(MARIADB_LATEST)).await;
}

/// 넓은 10만 행(약 100 MB). 받는 쪽이 멈추면 서버도 보내다 멈춘다.
async fn wide_rows_sql(conn: &mut dyn Connection) -> String {
    let numbers = common::numbers_sql(conn, 100_000).await;
    format!("SELECT n, REPEAT('x', 1000) AS pad FROM ({numbers}) AS t")
}

/// 열 있는 결과의 첫 묶음을 받고, 받기를 멈춘 채 잠깐 둔 뒤 취소하고 끝까지 읽는다. 어떻게 끝났는지와 받은 행 수.
async fn cancel_open_result(
    conn: &mut dyn Connection,
    sql: &str,
) -> (Result<(), QueryError>, usize) {
    let cancel = conn.cancel_handle();
    cancel.reset();
    let Execution::Rows(mut stream) = conn.execute(sql).await.expect("실행해야 한다") else {
        panic!("열 있는 결과여야 한다: {sql}");
    };
    let mut received = stream
        .next_chunk(common::CHUNK)
        .await
        .expect("첫 묶음을 받아야 한다")
        .expect("행이 있어야 한다")
        .row_count();
    tokio::time::sleep(Duration::from_millis(500)).await;
    cancel.cancel().await.expect("취소 요청이 닿아야 한다");
    let ended = loop {
        match stream.next_chunk(common::CHUNK).await {
            Ok(Some(chunk)) => received += chunk.row_count(),
            Ok(None) => break Ok(()),
            Err(err) => break Err(err),
        }
    };
    cancel.reset();
    (ended, received)
}

/// 앱이 오래 열린 결과를 취소로 닫는 전제(#54).
/// - 트랜잭션 밖: 받기를 멈춘 큰 결과도 취소하면 남은 행을 다 받기 전에 취소로 끝난다. 상태는 유휴다.
/// - 트랜잭션 안: 읽기를 취소해도(`KILL QUERY`) 그 문장만 멈춘다. 트랜잭션과 앞의 변경은 남는다.
async fn open_result_cancel(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.config().await).await;
    let conn = conn.as_mut();
    let watch = conn.transaction_watch();
    let sql = wide_rows_sql(conn).await;

    let (ended, received) = cancel_open_result(conn, &sql).await;
    assert!(
        matches!(ended, Err(QueryError::Cancelled)),
        "{server:?} 트랜잭션 밖: {ended:?}"
    );
    assert!(received < 100_000, "{server:?}: {received}");
    assert_eq!(watch.get(), TransactionStatus::Idle);
    assert_eq!(all_rows(conn, "SELECT 1").await.len(), 1);

    common::command(conn, "CREATE TABLE kept (id INT PRIMARY KEY)").await;
    common::command(conn, "BEGIN").await;
    common::command(conn, "INSERT INTO kept VALUES (1)").await;
    let (ended, received) = cancel_open_result(conn, &sql).await;
    assert!(
        matches!(ended, Err(QueryError::Cancelled)),
        "{server:?} 트랜잭션 안: {ended:?}"
    );
    assert!(received < 100_000, "{server:?}: {received}");
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    common::command(conn, "COMMIT").await;
    assert_eq!(
        all_rows(conn, "SELECT id FROM kept").await,
        [[Value::Int(1)]]
    );

    // MariaDB 서버의 `DELETE … RETURNING`은 지우면서 행을 보낸다. 트랜잭션 밖이어도 받는 도중에 취소하면 문장이
    // 되돌려진다. 앱이 오래 열린 쓰기 결과를 취소하지 않는 까닭이다.
    if server.is_mariadb() {
        common::command(conn, &format!("CREATE TABLE wide AS {sql}")).await;
        let (ended, received) = cancel_open_result(conn, "DELETE FROM wide RETURNING n, pad").await;
        assert!(matches!(ended, Err(QueryError::Cancelled)), "{ended:?}");
        assert!(received < 100_000, "{received}");
        assert_eq!(
            all_rows(conn, "SELECT count(*) FROM wide").await,
            [[Value::Int(100_000)]],
            "되돌려져야 한다"
        );
    }
}

#[tokio::test]
async fn mysql_latest_open_result_cancel() {
    open_result_cancel(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mariadb_latest_open_result_cancel() {
    open_result_cancel(Server::MariaDb(MARIADB_LATEST)).await;
}

/// 취소 요청 왕복 시간(새 연결 + `KILL QUERY`, 쉬는 연결 대상). 평문과 TLS, 20회 중앙값.
#[tokio::test]
#[ignore = "측정용: 취소 왕복 시간(release로 돌린다)"]
async fn cancel_round_trip_time() {
    for server in [Server::MySql(MYSQL_LATEST), Server::MariaDb(MARIADB_LATEST)] {
        let running = start(server).await;
        for tls in [dadb_core::TlsMode::Disable, dadb_core::TlsMode::Require] {
            let mut config = running.config().await;
            config.net().tls = tls.clone();
            let conn = connect(&config).await;
            let cancel = conn.cancel_handle();
            let mut times = Vec::new();
            for _ in 0..20 {
                let started = Instant::now();
                cancel.cancel().await.expect("취소가 닿아야 한다");
                times.push(started.elapsed());
            }
            times.sort();
            println!(
                "{server:?} {tls:?}: 취소 왕복 중앙값 {:?}, 최대 {:?}",
                times[10], times[19]
            );
        }
    }
}
