//! 실행 계획(#163)을 엔진으로 확인한다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[allow(dead_code, reason = "드라이버마다 쓰는 도우미가 다르다")]
#[path = "../../../core/tests/common/plans.rs"]
mod plans;

use common::{Db, all_rows, command, connect, single};
use dadb_core::{CommitMode, PlanMode, QueryError, SqlDialect, TransactionStatus, Value};
use plans::{JOINED, SETUP, check_shape, explain, plan, step};

fn db() -> Db {
    Db::new(&SETUP.join(";"))
}

#[tokio::test]
async fn steps_of_a_joined_statement() {
    let db = db();
    let mut conn = connect(&db.config()).await;
    let plan = plan(&mut *conn, JOINED, PlanMode::Estimate, SqlDialect::Sqlite).await;
    check_shape(&plan);
    step(&plan, "SCAN o");
    step(&plan, "SEARCH c USING INDEX");
    assert_eq!(step(&plan, "SCALAR SUBQUERY").depth, 0);
    assert_eq!(step(&plan, "SEARCH plan_customer").depth, 1);
    step(&plan, "USE TEMP B-TREE FOR ORDER BY");
    assert_eq!(plan.share_of, None);
}

#[tokio::test]
async fn a_write_is_not_run_and_the_connection_stays_as_it_was() {
    let db = db();
    let mut conn = connect(&db.config()).await;
    let count = "SELECT COUNT(*) FROM plan_order";
    let before = single(&mut *conn, count).await;
    for sql in [
        "DELETE FROM plan_order",
        "INSERT INTO plan_order SELECT id + 1000, 1, 1 FROM plan_order",
        "UPDATE plan_order SET amount = 0",
    ] {
        explain(&mut *conn, sql, PlanMode::Estimate).await.unwrap();
    }
    assert_eq!(single(&mut *conn, count).await, before);

    // 문장이 틀리면 위치는 사용자의 SQL에서 센 것이다. 그 뒤의 문장은 제대로 돈다.
    let err = explain(
        &mut *conn,
        "SELECT nope FROM plan_order",
        PlanMode::Estimate,
    )
    .await
    .unwrap_err();
    let QueryError::Server(err) = err else {
        panic!("{err:?}");
    };
    assert_eq!(err.position, Some(8), "{err:?}");
    assert_eq!(single(&mut *conn, "SELECT 1").await, Value::Int(1));

    // 열린 트랜잭션과 읽기 전용 연결에서도 된다. 계획을 묻는 일은 트랜잭션을 끝내지 않는다.
    conn.set_commit_mode(CommitMode::Manual).await.unwrap();
    command(&mut *conn, "DELETE FROM plan_order WHERE id = 13").await;
    explain(&mut *conn, "SELECT * FROM plan_order", PlanMode::Estimate)
        .await
        .unwrap();
    assert_eq!(
        conn.transaction_watch().get(),
        TransactionStatus::InTransaction
    );
    command(&mut *conn, "ROLLBACK").await;
    let mut reader = connect(&db.read_only()).await;
    explain(&mut *reader, "DELETE FROM plan_order", PlanMode::Estimate)
        .await
        .unwrap();
    assert_eq!(all_rows(&mut *reader, count).await, [[before]]);
}
