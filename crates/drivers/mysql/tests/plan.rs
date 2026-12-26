//! 실행 계획(#163)을 서버로 확인한다. 버전과 서버 종류마다 답의 모양이 다르다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[allow(dead_code, reason = "드라이버마다 쓰는 도우미가 다르다")]
#[path = "../../../core/tests/common/plans.rs"]
mod plans;

use std::time::Duration;

use common::{
    MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, Server, all_rows, command,
    connect, start,
};
use dadb_core::{
    AccessMode, CommitMode, Connection, PlanMode, QueryError, ShareOf, SqlDialect,
    TransactionStatus, Value,
};
use plans::{JOINED, SETUP, check_shape, explain, on_table, plan};

const DIALECT: SqlDialect = SqlDialect::MySql;
const COUNT: &str = "SELECT COUNT(*) FROM plan_order";

async fn estimates(conn: &mut dyn Connection) {
    let estimate = plan(conn, JOINED, PlanMode::Estimate, DIALECT).await;
    check_shape(&estimate);
    assert_eq!(estimate.share_of, Some(ShareOf::Cost));
    let orders = on_table(&estimate, "o");
    assert!(orders.depth > 0 && orders.rows.is_some(), "{orders:?}");
    assert_eq!(orders.actual_rows, None);
    for sql in [
        "WITH a AS (SELECT * FROM plan_order) SELECT * FROM a UNION SELECT * FROM a ORDER BY 1 LIMIT 2",
        "SELECT * FROM plan_customer c WHERE EXISTS (SELECT 1 FROM plan_order o WHERE o.id = c.id)",
        "SELECT 1",
    ] {
        check_shape(&plan(conn, sql, PlanMode::Estimate, DIALECT).await);
    }
}

async fn measures(conn: &mut dyn Connection) {
    let measured = plan(conn, JOINED, PlanMode::Measure, DIALECT).await;
    check_shape(&measured);
    assert_eq!(measured.share_of, Some(ShareOf::Time));
    let orders = on_table(&measured, "o");
    assert!(orders.loops.is_some(), "{orders:?}");
    // 행마다 10 ms를 쉬는 조건: 임시 테이블을 거치는 정렬과 바로 읽어 정렬하는 것.
    for sql in [
        "SELECT customer_id, COUNT(*) AS n FROM plan_order WHERE SLEEP(0.01) = 0 GROUP BY customer_id ORDER BY n",
        "SELECT * FROM plan_order WHERE SLEEP(0.01) = 0 ORDER BY amount",
    ] {
        let slept = plan(conn, sql, PlanMode::Measure, DIALECT).await;
        check_shape(&slept);
        let slowest = slept
            .nodes
            .iter()
            .max_by(|a, b| a.share.partial_cmp(&b.share).expect("셀 수 있는 값이다"))
            .expect("단계가 있다");
        assert!(
            slowest.share > Some(0.9)
                && (slowest.operation.contains("SLEEP")
                    || slowest.operation.contains("sleep")
                    || slowest.target.as_deref() == Some("plan_order")),
            "{slowest:?}"
        );
    }
    let whole = plan(conn, "SELECT * FROM plan_order", PlanMode::Measure, DIALECT).await;
    assert_eq!(on_table(&whole, "plan_order").actual_rows, Some(27.0));
}

async fn writes_are_not_run(conn: &mut dyn Connection) {
    let before = all_rows(conn, COUNT).await;
    for sql in [
        "DELETE FROM plan_order",
        "UPDATE plan_order SET amount = 0",
        "INSERT INTO plan_order SELECT id + 1000, 1, 1 FROM plan_order",
        "REPLACE INTO plan_customer VALUES (1, 'z')",
        "UPDATE plan_order o JOIN plan_customer c ON c.id = o.customer_id SET o.amount = 1",
    ] {
        check_shape(&plan(conn, sql, PlanMode::Estimate, DIALECT).await);
    }
    assert_eq!(all_rows(conn, COUNT).await, before);
    assert_eq!(
        all_rows(conn, "SELECT name FROM plan_customer WHERE id = 1").await,
        [[Value::Text("a".into())]]
    );
}

async fn checks(server: Server) {
    let running = start(server).await;
    let mut config = running.config().await;
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    for sql in SETUP {
        command(conn, sql).await;
    }
    all_rows(conn, "ANALYZE TABLE plan_order, plan_customer").await;
    estimates(conn).await;
    measures(conn).await;
    writes_are_not_run(conn).await;

    for mode in [PlanMode::Estimate, PlanMode::Measure] {
        let result = explain(conn, "SELECT nope FROM plan_order", mode).await;
        assert!(matches!(result, Err(QueryError::Server(_))), "{result:?}");
    }
    assert_eq!(all_rows(conn, "SELECT 1").await, [[Value::Int(1)]]);

    // 실제로 실행하는 계획은 취소할 수 있고, 다음 문장이 된다.
    let cancel = conn.cancel_handle();
    let presser = conn.cancel_handle();
    let press = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        presser.cancel().await.expect("취소 요청을 보내야 한다");
    });
    // 한 행이 1초라 취소하지 않으면 27초를 돈다. 계획의 상수로 접히지 않게 열을 쓴다.
    let slow = "SELECT SUM(SLEEP(1 + id * 0)) FROM plan_order";
    let started = std::time::Instant::now();
    let result = explain(conn, slow, PlanMode::Measure).await;
    press.await.expect("취소 작업이 끝나야 한다");
    assert!(started.elapsed() < Duration::from_secs(10), "{result:?}");
    cancel.reset();
    assert_eq!(all_rows(conn, "SELECT 1").await, [[Value::Int(1)]]);

    conn.set_commit_mode(CommitMode::Manual)
        .await
        .expect("바꿔야 한다");
    command(conn, "DELETE FROM plan_order WHERE id = 13").await;
    let inside = plan(conn, "SELECT * FROM plan_order", PlanMode::Measure, DIALECT).await;
    assert_eq!(on_table(&inside, "plan_order").actual_rows, Some(26.0));
    assert_eq!(
        conn.transaction_watch().get(),
        TransactionStatus::InTransaction
    );
    command(conn, "ROLLBACK").await;

    config.access = AccessMode::ReadOnly;
    let mut reader = connect(&config).await;
    let reader = reader.as_mut();
    check_shape(&plan(reader, JOINED, PlanMode::Measure, DIALECT).await);
    assert_eq!(all_rows(reader, COUNT).await, [[Value::Int(27)]]);
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql_latest() {
    checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql_previous() {
    checks(Server::MySql(MYSQL_PREVIOUS)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb_latest() {
    checks(Server::MariaDb(MARIADB_LATEST)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb_previous() {
    checks(Server::MariaDb(MARIADB_PREVIOUS)).await;
}
