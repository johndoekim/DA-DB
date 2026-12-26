//! 실행 계획(#163)을 서버로 확인한다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[allow(dead_code, reason = "드라이버마다 쓰는 도우미가 다르다")]
#[path = "../../../core/tests/common/plans.rs"]
mod plans;

use common::{all_rows, backend_pid, cancel_during, command, connect, observer, start_postgres};
use dadb_core::{
    AccessMode, CommitMode, Connection, PlanMode, QueryError, ShareOf, SqlDialect,
    TransactionStatus, Value,
};
use plans::{JOINED, SETUP, check_shape, explain, plan, step};

const DIALECT: SqlDialect = SqlDialect::Postgres;
const COUNT: &str = "SELECT COUNT(*) FROM plan_order";

async fn estimates(conn: &mut dyn Connection) {
    let estimate = plan(conn, JOINED, PlanMode::Estimate, DIALECT).await;
    check_shape(&estimate);
    assert_eq!(estimate.share_of, Some(ShareOf::Cost));
    let top = &estimate.nodes[0];
    assert_eq!(&*top.operation, "Sort");
    assert!(top.cost.is_some() && top.rows.is_some(), "{top:?}");
    assert_eq!((top.actual_rows, top.time_ms), (None, None));
    assert!(step(&estimate, "Aggregate").depth > 0);
    assert_eq!(
        step(&estimate, "plan_order").target.as_deref(),
        Some("plan_order o")
    );
    step(&estimate, "InitPlan");
}

async fn measures(conn: &mut dyn Connection) {
    let measured = plan(conn, JOINED, PlanMode::Measure, DIALECT).await;
    check_shape(&measured);
    assert_eq!(measured.share_of, Some(ShareOf::Time));
    assert_eq!(measured.nodes[0].actual_rows, Some(2.0));
    assert_eq!(measured.nodes[0].loops, Some(1.0));
    assert!(
        measured
            .facts
            .iter()
            .any(|fact| &*fact.name == "Execution Time"),
        "{:?}",
        measured.facts
    );
    // 평행 실행, 인덱스, 앞쪽만 읽는 문장.
    for sql in [
        "SELECT * FROM plan_order ORDER BY id DESC LIMIT 3",
        "SELECT * FROM plan_order o LEFT JOIN plan_customer c ON c.id = o.customer_id AND c.id > 1",
        "SELECT id FROM plan_order EXCEPT SELECT id FROM plan_customer",
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5) SELECT * FROM n",
        "VALUES (1), (2)",
    ] {
        check_shape(&plan(conn, sql, PlanMode::Measure, DIALECT).await);
    }
}

async fn writes_are_not_run(conn: &mut dyn Connection) {
    let before = all_rows(conn, COUNT).await;
    for (sql, operation) in [
        ("DELETE FROM plan_order", "Delete"),
        ("UPDATE plan_order SET amount = 0", "Update"),
        (
            "INSERT INTO plan_order SELECT id + 1000, 1, 1 FROM plan_order",
            "Insert",
        ),
    ] {
        let estimate = plan(conn, sql, PlanMode::Estimate, DIALECT).await;
        assert_eq!(&*estimate.nodes[0].operation, operation);
    }
    assert_eq!(all_rows(conn, COUNT).await, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn plans_of_a_server() {
    let (_pg, mut config) = start_postgres().await;
    let watcher = observer(&config).await;
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    for sql in SETUP {
        command(conn, sql).await;
    }
    estimates(conn).await;
    measures(conn).await;
    writes_are_not_run(conn).await;

    // 에러의 위치는 사용자의 SQL에서 센 것이다. 한글 뒤의 위치도 글자로 센다.
    for mode in [PlanMode::Estimate, PlanMode::Measure] {
        let sql = "SELECT '한글', nope FROM plan_order";
        let QueryError::Server(err) = explain(conn, sql, mode).await.unwrap_err() else {
            panic!("서버 에러여야 한다");
        };
        assert_eq!(err.position, Some(14), "{err:?}");
    }
    assert_eq!(all_rows(conn, "SELECT 1").await, [[Value::Int(1)]]);

    // 실제로 실행하는 계획은 취소할 수 있고, 다음 문장이 된다.
    let pid = backend_pid(conn).await;
    let cancel = conn.cancel_handle();
    let work = explain(conn, "SELECT pg_sleep(30)", PlanMode::Measure);
    let (result, _) = cancel_during(work, &*cancel, &watcher, pid).await;
    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    cancel.reset();
    assert_eq!(all_rows(conn, "SELECT 1").await, [[Value::Int(1)]]);

    // 열린 트랜잭션 안에서 물어도 트랜잭션이 그대로다.
    conn.set_commit_mode(CommitMode::Manual).await.unwrap();
    command(conn, "DELETE FROM plan_order WHERE amount > 15").await;
    // 틀린 문장의 계획을 물어도 커밋하지 않은 변경이 남는다.
    for (sql, mode) in [
        ("SELECT nope FROM plan_order", PlanMode::Estimate),
        // 실행하다 난 에러는 결과를 받을 때 온다.
        (
            "SELECT 1 / (amount - amount) FROM plan_order",
            PlanMode::Measure,
        ),
        ("DELETE FROM plan_order WHERE nope", PlanMode::Estimate),
    ] {
        let result = explain(conn, sql, mode).await;
        assert!(matches!(result, Err(QueryError::Server(_))), "{result:?}");
        assert_eq!(
            conn.transaction_watch().get(),
            TransactionStatus::InTransaction,
            "{sql}"
        );
    }
    let inside = plan(conn, COUNT, PlanMode::Measure, DIALECT).await;
    assert_eq!(step(&inside, "plan_order").actual_rows, Some(9.0));
    assert_eq!(
        conn.transaction_watch().get(),
        TransactionStatus::InTransaction
    );
    command(conn, "ROLLBACK").await;

    config.access = AccessMode::ReadOnly;
    let mut reader = connect(&config).await;
    let reader = reader.as_mut();
    check_shape(&plan(reader, JOINED, PlanMode::Measure, DIALECT).await);
    let estimate = plan(
        reader,
        "DELETE FROM plan_order",
        PlanMode::Estimate,
        DIALECT,
    )
    .await;
    assert_eq!(&*estimate.nodes[0].operation, "Delete");
    assert_eq!(all_rows(reader, COUNT).await, [[Value::Int(27)]]);
}
