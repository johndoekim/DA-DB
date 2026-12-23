//! 취소(Attention)와 트랜잭션 상태. 컨테이너 하나에서 차례로 본다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{
    CHUNK, MAIN, Running, all_results, command, connect, failure, remaining_rows, rows, scalar,
    start,
};
use dadb_core::{
    CancelHandle, CommandOutcome, CommitMode, Connection, ConnectionConfig, ConnectionPurpose,
    Driver as _, Execution, QueryError, TransactionStatus, Value,
};
use dadb_driver_sqlserver::SqlServerDriver;

/// 로드맵 합격 기준: 취소하면 1초 안에 멈춘다.
const CANCEL_LIMIT: Duration = Duration::from_secs(1);
/// 취소를 누르기까지 문장이 도는 시간.
const RUNNING: Duration = Duration::from_millis(300);

/// 800 MB쯤의 결과.
const BIG: &str = "SELECT TOP (100000) REPLICATE('x', 8000) \
     FROM sys.all_columns AS a CROSS JOIN sys.all_columns AS b";

fn int(value: i64) -> Value {
    Value::Int(value)
}

/// `after` 뒤에 취소를 누르고, 누른 때를 돌려준다.
fn cancel_after(
    cancel: Arc<dyn CancelHandle>,
    after: Duration,
) -> tokio::task::JoinHandle<Instant> {
    tokio::spawn(async move {
        tokio::time::sleep(after).await;
        let pressed = Instant::now();
        cancel.cancel().await.expect("취소 요청을 보내야 한다");
        pressed
    })
}

/// 문장을 실행하고 `RUNNING` 뒤에 취소한다. 1초 안에 `Cancelled`여야 한다.
async fn cancelled(conn: &mut dyn Connection, sql: &str) {
    let cancel = conn.cancel_handle();
    cancel.reset();
    let pressed = cancel_after(Arc::clone(&cancel), RUNNING);
    let result = all_results(conn, sql).await;
    let took = pressed.await.expect("취소 작업이 끝나야 한다").elapsed();
    assert!(
        matches!(result, Err(QueryError::Cancelled)),
        "{sql}: {:?}",
        result.map(|results| results.len())
    );
    assert!(took < CANCEL_LIMIT, "{sql}: {took:?}");
    cancel.reset();
}

/// 기다리는 문장, 도는 문장, 행을 보내는 문장, 프로시저와 `TRY` 안에서 모두 멈춘다.
async fn running_statements_are_cancelled(conn: &mut dyn Connection) {
    for sql in [
        "WAITFOR DELAY '00:00:30'",
        "SELECT COUNT_BIG(*) FROM sys.all_columns AS a CROSS JOIN sys.all_columns AS b \
         CROSS JOIN sys.all_columns AS c OPTION (MAXDOP 1)",
        "DECLARE @i bigint = 0; WHILE @i >= 0 SET @i = @i + 1",
        BIG,
        "SELECT 1; WAITFOR DELAY '00:00:30'; SELECT 2",
        "BEGIN TRY WAITFOR DELAY '00:00:30' END TRY BEGIN CATCH SELECT 'caught' END CATCH",
        "EXEC sp_executesql N'WAITFOR DELAY ''00:00:30'''",
        "SELECT 1/0; WAITFOR DELAY '00:00:30'",
    ] {
        cancelled(conn, sql).await;
        assert_eq!(scalar(conn, "SELECT 1").await, int(1), "{sql}");
    }
}

/// 결과를 연 채로 읽지 않는 동안에도 취소 요청이 나가고, 남은 행이 취소로 끝난다.
async fn open_result_is_cancelled(conn: &mut dyn Connection) {
    let cancel = conn.cancel_handle();
    cancel.reset();
    let Execution::Rows(mut stream) = conn.execute(BIG).await.expect("실행해야 한다") else {
        panic!("열이 있는 결과여야 한다");
    };
    stream
        .next_chunk(CHUNK)
        .await
        .expect("묶음을 받아야 한다")
        .expect("행이 있어야 한다");
    tokio::time::sleep(RUNNING).await;

    let pressed = Instant::now();
    cancel.cancel().await.expect("취소 요청을 보내야 한다");
    let end = remaining_rows(stream.as_mut()).await;

    assert!(matches!(end, Err(QueryError::Cancelled)));
    assert!(pressed.elapsed() < CANCEL_LIMIT, "{:?}", pressed.elapsed());
    drop(stream);
    cancel.reset();
    assert_eq!(scalar(conn, "SELECT 1").await, int(1));
}

/// 받다 만 결과를 버리는 동안 누른 취소는 다음 문장의 것이다. 다음 문장은 실행되지 않는다(27-12).
async fn cancel_while_discarding_does_not_run_next(conn: &mut dyn Connection) {
    command(conn, "CREATE TABLE #next (a int)").await;
    let cancel = conn.cancel_handle();
    cancel.reset();
    // 8 GB쯤이라 다 버리려면 몇 초가 걸린다.
    let huge = BIG.replace("100000", "1000000");
    let Execution::Rows(mut stream) = conn.execute(&huge).await.expect("실행해야 한다")
    else {
        panic!("열이 있는 결과여야 한다");
    };
    stream
        .next_chunk(CHUNK)
        .await
        .expect("묶음을 받아야 한다")
        .expect("행이 있어야 한다");
    drop(stream);

    let pressed = cancel_after(Arc::clone(&cancel), RUNNING);
    let next = conn.execute("INSERT #next VALUES (1)").await.map(|_| ());

    assert!(matches!(next, Err(QueryError::Cancelled)), "{next:?}");
    assert!(pressed.await.expect("취소 작업이 끝나야 한다").elapsed() < CANCEL_LIMIT);
    cancel.reset();
    assert_eq!(scalar(conn, "SELECT COUNT(*) FROM #next").await, int(0));
}

/// 문장이 끝나는 즈음에 누른 취소가 그 문장을 취소하든 늦든, 다음 문장은 멈추지 않고 제 답을 받는다.
async fn late_cancel_never_reaches_next_statement(conn: &mut dyn Connection) {
    const ROUNDS: u32 = 200;
    // 취소는 문장을 보낸 지 0.1초 뒤부터 나간다. 그보다 조금 긴 문장이어야 끝나는 때의 앞뒤에 닿는다.
    const SQL: &str = "SELECT 1; WAITFOR DELAY '00:00:00.110'; SELECT 2";
    const SPREAD: Duration = Duration::from_millis(10);
    let cancel = conn.cancel_handle();
    let mut samples = Vec::new();
    for _ in 0..11 {
        let start = Instant::now();
        all_results(conn, SQL).await.expect("실행해야 한다");
        samples.push(start.elapsed());
    }
    samples.sort_unstable();
    let typical = samples[5];
    let mut cancelled = 0;
    for round in 0..ROUNDS {
        cancel.reset();
        // 타이머는 1ms보다 촘촘하지 않아 시계를 보며 기다린다.
        let delay = typical.saturating_sub(SPREAD) + SPREAD * 2 * round / ROUNDS;
        let press = async {
            let start = Instant::now();
            while start.elapsed() < delay {
                tokio::task::yield_now().await;
            }
            cancel.cancel().await.expect("취소 요청을 보내야 한다");
        };
        let (result, ()) = tokio::join!(all_results(conn, SQL), press);
        match result {
            Ok(results) => assert_eq!(results.len(), 2, "{round}회"),
            Err(QueryError::Cancelled) => cancelled += 1,
            Err(err) => panic!("{round}회: {err:?}"),
        }
        cancel.reset();
        let expected = int(1_000 + i64::from(round));
        assert_eq!(
            rows(conn, &format!("SELECT {}", 1_000 + round)).await,
            [[expected]],
            "{round}회"
        );
    }
    // 앞뒤에 고루 닿지 않았으면 이 시험은 아무것도 보지 못한 것이다.
    assert!(
        (1..ROUNDS).contains(&cancelled),
        "평소 {typical:?}, 취소된 것 {cancelled}회"
    );
}

/// 문장을 보내자마자 누른 취소도 듣는다. 서버는 문장과 거의 동시에 닿은 취소를 문장이 끝난 뒤에야 본다(2025).
async fn immediate_cancel_is_heard(conn: &mut dyn Connection) {
    let cancel = conn.cancel_handle();
    for _ in 0..10 {
        cancel.reset();
        let started = Instant::now();
        let (result, pressed) = tokio::join!(
            all_results(conn, "WAITFOR DELAY '00:00:10'"),
            cancel.cancel()
        );
        pressed.expect("취소 요청을 보내야 한다");
        assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
        assert!(started.elapsed() < CANCEL_LIMIT, "{:?}", started.elapsed());
    }
    cancel.reset();
}

async fn status_follows_the_server(conn: &mut dyn Connection) {
    use TransactionStatus::{Idle, InTransaction};
    let watch = conn.transaction_watch();
    command(conn, "CREATE TABLE dbo.tx (a int PRIMARY KEY)").await;
    assert_eq!(watch.get(), Idle, "처음");
    for (sql, expected) in [
        ("BEGIN TRAN", InTransaction),
        ("INSERT dbo.tx VALUES (1)", InTransaction),
        // 겹친 트랜잭션은 바깥을 커밋해야 끝난다.
        ("BEGIN TRAN", InTransaction),
        ("COMMIT", InTransaction),
        ("SAVE TRAN s", InTransaction),
        ("ROLLBACK TRAN s", InTransaction),
        ("COMMIT", Idle),
        ("BEGIN TRAN; INSERT dbo.tx VALUES (2); ROLLBACK", Idle),
        ("BEGIN TRAN; INSERT dbo.tx VALUES (2)", InTransaction),
    ] {
        let Execution::Command { outcome, .. } = conn.execute(sql).await.expect("실행해야 한다")
        else {
            panic!("열 없는 결과여야 한다: {sql}");
        };
        assert_eq!(watch.get(), expected, "{sql}");
        let left_open = sql.starts_with("COMMIT") && expected == InTransaction;
        assert_eq!(
            outcome == CommandOutcome::CommitLeftOpen,
            left_open,
            "{sql}"
        );
    }
    // 문장의 에러는 트랜잭션을 끝내지 않는다. `XACT_ABORT`가 켜져 있으면 끝낸다.
    failure(conn, "INSERT dbo.tx VALUES (2)").await;
    assert_eq!(watch.get(), InTransaction, "에러 뒤");
    failure(conn, "SET XACT_ABORT ON; INSERT dbo.tx VALUES (2)").await;
    assert_eq!(watch.get(), Idle, "XACT_ABORT의 에러 뒤");
    command(conn, "SET XACT_ABORT OFF").await;
    assert_eq!(rows(conn, "SELECT a FROM dbo.tx").await, [[int(1)]]);
}

/// 트랜잭션 안에서 취소하면 그 문장만 멈추고 앞의 쓰기가 남는다(`Driver::cancel_keeps_transaction`). `XACT_ABORT`를 켠
/// 세션이면 서버가 트랜잭션을 롤백하고, 그 상태를 따른다.
async fn cancel_keeps_transaction(conn: &mut dyn Connection) {
    assert!(SqlServerDriver.cancel_keeps_transaction("SELECT 1"));
    let watch = conn.transaction_watch();
    command(conn, "BEGIN TRAN; INSERT dbo.tx VALUES (10)").await;

    cancelled(conn, "SELECT a FROM dbo.tx; WAITFOR DELAY '00:00:30'").await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    cancelled(
        conn,
        "INSERT dbo.tx SELECT 100 + ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) \
         FROM sys.all_columns AS a CROSS JOIN sys.all_columns AS b",
    )
    .await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(conn, "COMMIT").await;
    assert_eq!(
        rows(conn, "SELECT a FROM dbo.tx ORDER BY a").await,
        [[int(1)], [int(10)]]
    );

    command(conn, "SET XACT_ABORT ON").await;
    command(conn, "BEGIN TRAN; INSERT dbo.tx VALUES (11)").await;
    cancelled(conn, "WAITFOR DELAY '00:00:30'").await;
    assert_eq!(watch.get(), TransactionStatus::Idle, "XACT_ABORT");
    assert_eq!(scalar(conn, "SELECT @@TRANCOUNT").await, int(0));
    command(conn, "SET XACT_ABORT OFF").await;
}

/// 수동 커밋(#63): 트랜잭션 밖의 문장이 트랜잭션을 연다. 연결 중에 바꿀 수 있고 트리 연결은 자동이다.
async fn commit_mode_is_applied(running: &Running) {
    use TransactionStatus::{Idle, InTransaction};
    let config = running.config().await;
    let manual = ConnectionConfig {
        commit: CommitMode::Manual,
        ..config.clone()
    };
    let mut other = connect(&config).await;
    let mut conn = connect(&manual).await;
    let watch = conn.transaction_watch();
    assert_eq!(
        (conn.commit_mode(), watch.get()),
        (CommitMode::Manual, Idle)
    );
    // 커밋하지 않은 행을 기다리지 않고 건너뛴다.
    let visible = "SELECT COUNT(*) FROM dbo.mc WITH (READPAST)";

    command(other.as_mut(), "CREATE TABLE dbo.mc (a int PRIMARY KEY)").await;
    command(conn.as_mut(), "INSERT dbo.mc VALUES (1)").await;
    assert_eq!(watch.get(), InTransaction);
    assert_eq!(scalar(other.as_mut(), visible).await, int(0));
    command(conn.as_mut(), "COMMIT").await;
    assert_eq!(watch.get(), Idle);
    assert_eq!(scalar(other.as_mut(), visible).await, int(1));
    command(conn.as_mut(), "INSERT dbo.mc VALUES (2)").await;
    command(conn.as_mut(), "ROLLBACK").await;
    assert_eq!(watch.get(), Idle);

    conn.set_commit_mode(CommitMode::Auto)
        .await
        .expect("커밋 방식을 바꿔야 한다");
    command(conn.as_mut(), "INSERT dbo.mc VALUES (3)").await;
    assert_eq!((conn.commit_mode(), watch.get()), (CommitMode::Auto, Idle));
    assert_eq!(scalar(other.as_mut(), visible).await, int(2));

    let tree = ConnectionConfig {
        purpose: ConnectionPurpose::Catalog,
        ..manual
    };
    let mut tree = connect(&tree).await;
    assert_eq!(tree.commit_mode(), CommitMode::Auto);
    command(tree.as_mut(), "INSERT dbo.mc VALUES (4)").await;
    assert_eq!(tree.transaction_watch().get(), Idle);
}

/// 서버가 연결을 끊으면 까닭과 함께 연결 끊김으로 알리고, 그 연결은 더 쓰지 않는다.
async fn killed_connection_is_lost(running: &Running) {
    let config = running.config().await;
    let mut admin = connect(&config).await;
    let mut conn = connect(&config).await;
    let Value::Int(id) = scalar(conn.as_mut(), "SELECT @@SPID").await else {
        panic!("번호여야 한다");
    };
    let kill = tokio::spawn(async move {
        tokio::time::sleep(RUNNING).await;
        command(admin.as_mut(), &format!("KILL {id}")).await;
    });

    let err = all_results(conn.as_mut(), "WAITFOR DELAY '00:00:30'")
        .await
        .expect_err("연결이 끊겨야 한다");

    kill.await.expect("KILL이 끝나야 한다");
    assert!(matches!(err, QueryError::ConnectionLost(_)), "{err:?}");
    let next = all_results(conn.as_mut(), "SELECT 1").await;
    assert!(
        matches!(next, Err(QueryError::ConnectionLost(_))),
        "{next:?}"
    );
}

async fn checks(version: &str) {
    let running = start(version).await;
    let mut conn = connect(&running.config().await).await;
    let conn = conn.as_mut();

    running_statements_are_cancelled(conn).await;
    open_result_is_cancelled(conn).await;
    cancel_while_discarding_does_not_run_next(conn).await;
    late_cancel_never_reaches_next_statement(conn).await;
    immediate_cancel_is_heard(conn).await;
    status_follows_the_server(conn).await;
    cancel_keeps_transaction(conn).await;
    commit_mode_is_applied(&running).await;
    killed_connection_is_lost(&running).await;
}

#[tokio::test]
async fn sqlserver_2022() {
    checks(MAIN).await;
}

#[tokio::test]
#[ignore = "이미지가 커서 CI에서는 2022만 돈다"]
async fn sqlserver_2025() {
    checks("2025-latest").await;
}

#[tokio::test]
#[ignore = "이미지가 커서 CI에서는 2022만 돈다"]
async fn sqlserver_2017() {
    checks("2017-latest").await;
}
