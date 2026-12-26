//! 실행 계획(#163)을 서버로 확인한다. 계획을 켠 설정이 다음 문장에 남지 않는지도 본다. 컨테이너 하나에서 차례로 본다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[allow(dead_code, reason = "드라이버마다 쓰는 도우미가 다르다")]
#[path = "../../../core/tests/common/plans.rs"]
mod plans;

use std::time::{Duration, Instant};

use common::{MAIN, all_results, command, connect, failure, rows, scalar, start};
use dadb_core::{
    AccessMode, CommitMode, Connection, Execution, PlanMode, QueryError, ShareOf, SqlDialect,
    TransactionStatus, Value,
};
use plans::{JOINED, SETUP, check_shape, explain, plan, step};

const DIALECT: SqlDialect = SqlDialect::SqlServer;
const COUNT: &str = "SELECT COUNT(*) FROM plan_order";

/// 취소하지 않으면 오래 도는 문장.
const SLOW: &str = "SELECT COUNT_BIG(*) FROM sys.all_columns a CROSS JOIN sys.all_columns b \
     CROSS JOIN sys.all_columns c";

async fn estimates(conn: &mut dyn Connection) {
    let estimate = plan(conn, JOINED, PlanMode::Estimate, DIALECT).await;
    check_shape(&estimate);
    assert_eq!(estimate.share_of, Some(ShareOf::Cost));
    let orders = step(&estimate, "plan_order o");
    assert!(orders.depth > 0 && orders.rows.is_some(), "{orders:?}");
    assert_eq!(orders.actual_rows, None);
    for sql in [
        "WITH a AS (SELECT * FROM plan_order) SELECT TOP (3) * FROM a ORDER BY amount",
        "SELECT * FROM plan_customer c WHERE EXISTS (SELECT 1 FROM plan_order o WHERE o.id = c.id)",
        "SELECT 1",
    ] {
        check_shape(&plan(conn, sql, PlanMode::Estimate, DIALECT).await);
    }
}

async fn measures(conn: &mut dyn Connection) {
    let measured = plan(conn, JOINED, PlanMode::Measure, DIALECT).await;
    check_shape(&measured);
    // 서버는 단계의 시간을 주지 않는다. 비중은 비용으로 센다.
    assert_eq!(measured.share_of, Some(ShareOf::Cost));
    assert_eq!(measured.nodes[0].actual_rows, Some(2.0));
    let whole = plan(conn, "SELECT * FROM plan_order", PlanMode::Measure, DIALECT).await;
    assert_eq!(step(&whole, "plan_order").actual_rows, Some(27.0));
}

/// 설정이 남지 않았다: 문장이 정말로 돌고, 결과는 그 문장의 것 하나뿐이다.
async fn is_back(conn: &mut dyn Connection) {
    assert_eq!(
        all_results(conn, "SELECT 1 AS one")
            .await
            .expect("실행해야 한다"),
        [[[Value::Int(1)]]]
    );
}

async fn writes_are_not_run(conn: &mut dyn Connection) {
    for sql in [
        "DELETE FROM plan_order",
        "UPDATE plan_order SET amount = 0",
        "INSERT INTO plan_order SELECT id + 1000, 1, 1 FROM plan_order",
    ] {
        check_shape(&plan(conn, sql, PlanMode::Estimate, DIALECT).await);
    }
    assert_eq!(scalar(conn, COUNT).await, Value::Int(27));
}

async fn failures_and_cancels(conn: &mut dyn Connection) {
    for mode in [PlanMode::Estimate, PlanMode::Measure] {
        let result = explain(conn, "SELECT nope FROM plan_order", mode).await;
        assert!(matches!(result, Err(QueryError::Server(_))), "{result:?}");
        // 바로 다음 문장이 쓰기여도 정말로 돈다.
        command(conn, "UPDATE plan_order SET amount = amount WHERE id = 13").await;
        is_back(conn).await;
    }

    let cancel = conn.cancel_handle();
    let presser = conn.cancel_handle();
    let press = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        presser.cancel().await.expect("취소 요청을 보내야 한다");
    });
    let started = Instant::now();
    let result = explain(conn, SLOW, PlanMode::Measure).await;
    press.await.expect("취소 작업이 끝나야 한다");
    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    assert!(started.elapsed() < Duration::from_secs(5));
    cancel.reset();
    is_back(conn).await;

    // 취소를 누른 채 다음 계획을 물으면 보내지 않는다. 그 뒤의 문장은 된다.
    explain(conn, "SELECT 1", PlanMode::Estimate)
        .await
        .expect("계획을 받아야 한다");
    cancel.cancel().await.expect("취소 요청을 보내야 한다");
    let result = explain(conn, "SELECT 1", PlanMode::Estimate).await;
    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    cancel.reset();
    is_back(conn).await;

    // 계획을 다 읽지 않고 놓는다.
    let Execution::Rows(stream) = conn
        .explain(JOINED, PlanMode::Measure)
        .await
        .expect("계획을 받아야 한다")
    else {
        panic!("계획은 행으로 와야 한다");
    };
    drop(stream);
    is_back(conn).await;
    // 카탈로그 조회도 문장이다. 계획 설정이 남아 있으면 빈 목록이 온다.
    explain(conn, "SELECT 1", PlanMode::Estimate)
        .await
        .expect("계획을 받아야 한다");
    let schemas = conn.schemas().await.expect("스키마를 읽어야 한다");
    assert!(schemas.iter().any(|schema| &*schema.name == "dbo"));
}

#[tokio::test(flavor = "multi_thread")]
async fn plans_of_a_server() {
    let running = start(MAIN).await;
    let mut config = running.config().await;
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    command(conn, "CREATE DATABASE plans").await;
    command(conn, "USE plans").await;
    for sql in SETUP {
        command(conn, sql).await;
    }
    estimates(conn).await;
    is_back(conn).await;
    measures(conn).await;
    is_back(conn).await;
    writes_are_not_run(conn).await;
    failures_and_cancels(conn).await;

    // 열린 트랜잭션 안에서 물어도 트랜잭션이 그대로다.
    conn.set_commit_mode(CommitMode::Manual).await.unwrap();
    command(conn, "DELETE FROM plan_order WHERE id = 13").await;
    let inside = plan(conn, "SELECT * FROM plan_order", PlanMode::Measure, DIALECT).await;
    assert_eq!(step(&inside, "plan_order").actual_rows, Some(26.0));
    assert_eq!(
        conn.transaction_watch().get(),
        TransactionStatus::InTransaction
    );
    command(conn, "ROLLBACK").await;
    assert_eq!(scalar(conn, COUNT).await, Value::Int(27));

    common::NetConfig::net(&mut config).database = "plans".into();
    config.access = AccessMode::ReadOnly;
    let mut reader = connect(&config).await;
    let reader = reader.as_mut();
    let estimate = plan(reader, JOINED, PlanMode::Estimate, DIALECT).await;
    check_shape(&estimate);
    let measured = plan(reader, JOINED, PlanMode::Measure, DIALECT).await;
    check_shape(&measured);
    assert_eq!(measured.nodes[0].actual_rows, Some(2.0));
    // 쓰기의 예상 계획을 물은 뒤에도 쓰기는 막힌다.
    explain(reader, "DELETE FROM plan_order", PlanMode::Estimate)
        .await
        .expect("계획을 받아야 한다");
    failure(reader, "DELETE FROM plan_order").await;
    let refused = explain(reader, "DELETE FROM plan_order", PlanMode::Measure).await;
    assert!(matches!(refused, Err(QueryError::Server(_))), "{refused:?}");
    assert_eq!(rows(reader, COUNT).await, [[Value::Int(27)]]);
}
