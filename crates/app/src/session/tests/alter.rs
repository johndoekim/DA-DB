//! 구조 바꾸기(#172): 문장을 보내는 차례, 되돌리기, 읽은 뒤 바뀐 구조, 트랜잭션으로 되돌릴 수 없는 DB.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use dadb_core::{
    ColumnDetail, ColumnFill, ColumnKey, ColumnMeta, CommitMode, Nullability, RelationDetails,
    SqlDialect, TableDesign, TableShape, TransactionStatus,
};
use tokio::sync::mpsc::UnboundedReceiver;

use super::save::{begin, connected_in, executed};
use super::{next_event, wait_for};
use crate::fake_driver::{FakeCatalog, FakeState, FakeWrite, fake_server_error};
use crate::session::{
    AlterError, AlterFailure, AlterJob, AlterLeft, RunId, SaveFailure, SaveOutcome, SessionEvent,
    Undo,
};

const ALTER: RunId = RunId(9);
const ADD: &str = "ALTER TABLE s.t ADD COLUMN a integer";
const DROP: &str = "ALTER TABLE s.t DROP COLUMN b";

fn job(seen: Option<TableDesign>) -> AlterJob {
    AlterJob {
        statements: vec![ADD.into(), DROP.into()],
        seen: seen.map(Box::new),
    }
}

/// 열이 `columns`인 테이블 `s.t`를 서버에 둔다.
fn set_table(state: &FakeState, columns: &[&str]) {
    let mut catalog = FakeCatalog::default();
    catalog.details.insert(
        ("s".into(), "t".into()),
        RelationDetails {
            columns: columns.iter().map(|name| column(name)).collect(),
            estimated_rows: None,
            sizes: None,
            storage: None,
            comment: None,
        },
    );
    *state.catalog.lock().unwrap() = catalog;
}

fn column(name: &str) -> ColumnDetail {
    ColumnDetail {
        meta: ColumnMeta {
            name: name.into(),
            type_name: "integer".into(),
            nullability: Nullability::Nullable,
            key: ColumnKey::Plain,
            fill: ColumnFill::Client,
        },
        source: None,
        comment: None,
    }
}

fn design(columns: &[&str]) -> TableDesign {
    let shape = TableShape {
        comment: None,
        columns: columns.iter().map(|name| column(name).into()).collect(),
    };
    TableDesign::new(("s", "t"), shape, Vec::new(), Vec::new())
}

async fn altered(
    events: &mut UnboundedReceiver<SessionEvent>,
) -> Result<SaveOutcome, Box<AlterError>> {
    loop {
        if let SessionEvent::Altered { run, result } = next_event(events).await {
            assert_eq!(run, ALTER);
            return result;
        }
    }
}

fn refuse(state: &Arc<FakeState>, after: usize) {
    let mut writes = state.write_results.lock().unwrap();
    writes.extend((0..after).map(|_| FakeWrite::Rows(None)));
    writes.push_back(FakeWrite::Fail(fake_server_error(
        "42703",
        "no such column",
    )));
}

/// 자동 커밋이면 한 트랜잭션으로 실행하고 커밋한다.
#[tokio::test]
async fn statements_run_in_one_transaction() {
    let (session, mut events, state) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
    session.handle().alter(ALTER, job(None));
    assert_eq!(altered(&mut events).await.unwrap(), SaveOutcome::Committed);
    assert_eq!(executed(&state), ["BEGIN", ADD, DROP, "COMMIT"]);
}

/// 둘째 문장이 실패하면 첫 문장까지 되돌린다. 열린 트랜잭션이 있으면 그 안의 앞선 일은 남긴다.
#[tokio::test]
async fn failed_statement_undoes_the_others() {
    let (session, mut events, state) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
    refuse(&state, 1);
    session.handle().alter(ALTER, job(None));
    let error = altered(&mut events).await.unwrap_err();
    assert!(
        matches!(
            *error,
            AlterError {
                failure: AlterFailure::Statement { index: 1, .. },
                left: AlterLeft::Undone(Undo::RolledBack),
            }
        ),
        "{error:?}"
    );
    assert_eq!(executed(&state), ["BEGIN", ADD, DROP, "ROLLBACK"]);

    let (session, mut events, state) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
    begin(&session, &mut events).await;
    refuse(&state, 1);
    session.handle().alter(ALTER, job(None));
    let error = altered(&mut events).await.unwrap_err();
    assert!(
        matches!(error.left, AlterLeft::Undone(Undo::ToSavepoint)),
        "{error:?}"
    );
    assert_eq!(session.transaction(), TransactionStatus::InTransaction);
}

/// 창을 연 뒤에 다른 사람이 구조를 바꿨으면 한 문장도 실행하지 않는다.
#[tokio::test]
async fn changed_table_is_left_alone() {
    let (session, mut events, state) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
    set_table(&state, &["b"]);
    session.handle().alter(ALTER, job(Some(design(&["b"]))));
    assert_eq!(altered(&mut events).await.unwrap(), SaveOutcome::Committed);

    set_table(&state, &["b", "c"]);
    let before = executed(&state).len();
    session.handle().alter(ALTER, job(Some(design(&["b"]))));
    let error = altered(&mut events).await.unwrap_err();
    assert!(matches!(error.failure, AlterFailure::Changed), "{error:?}");
    assert_eq!(executed(&state)[before..], ["BEGIN", "ROLLBACK"]);
}

/// 되돌릴 수 없는 DB에서는 실행한 문장의 수를 알린다. 그동안의 엄격 모드는 되돌린다.
#[tokio::test]
async fn applied_statements_are_counted_without_undo() {
    let (session, mut events, state) = connected_in(SqlDialect::MySql, CommitMode::Auto).await;
    refuse(&state, 1);
    session.handle().alter(ALTER, job(None));
    let error = altered(&mut events).await.unwrap_err();
    assert!(
        matches!(
            *error,
            AlterError {
                failure: AlterFailure::Statement { index: 1, .. },
                left: AlterLeft::Applied(1),
            }
        ),
        "{error:?}"
    );
    let sent = executed(&state);
    assert_eq!(sent[1..3], [ADD, DROP]);
    assert_eq!(sent[3], "SET SESSION sql_mode = @dadb_sql_mode");
    assert_eq!(sent.len(), 4, "{sent:?}");
}

/// 되돌릴 수 없는 DB에서 열린 트랜잭션이 있으면 아무것도 보내지 않는다.
#[tokio::test]
async fn open_transaction_is_not_committed_silently() {
    let (session, mut events, state) = connected_in(SqlDialect::MySql, CommitMode::Auto).await;
    begin(&session, &mut events).await;
    let before = executed(&state).len();
    session.handle().alter(ALTER, job(None));
    let error = altered(&mut events).await.unwrap_err();
    assert!(
        matches!(error.failure, AlterFailure::OpenTransaction),
        "{error:?}"
    );
    assert_eq!(executed(&state).len(), before);
    assert_eq!(session.transaction(), TransactionStatus::InTransaction);
}

/// 취소하면 되돌린다. 커밋하지 못한 것도 알린다.
#[tokio::test]
async fn cancel_and_failed_commit_are_told() {
    let (session, mut events, state) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Wait);
    session.handle().alter(ALTER, job(None));
    wait_for(|| executed(&state).last().is_some_and(|sql| sql == ADD)).await;
    session.handle().cancel(ALTER);
    let error = altered(&mut events).await.unwrap_err();
    assert!(
        matches!(
            *error,
            AlterError {
                failure: AlterFailure::Cancelled,
                left: AlterLeft::Undone(Undo::RolledBack),
            }
        ),
        "{error:?}"
    );

    let (session, mut events, state) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
    state.fail_commit.store(true, Ordering::SeqCst);
    session.handle().alter(ALTER, job(None));
    let error = altered(&mut events).await.unwrap_err();
    assert!(
        matches!(
            error.failure,
            AlterFailure::Transaction(SaveFailure::Commit(_))
        ),
        "{error:?}"
    );
    assert!(!error.connection_lost());
}
