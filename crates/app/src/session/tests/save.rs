//! 셀 편집 저장(#71): 감싸기, 영향받은 행 확인, 되돌리기, 취소.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use dadb_core::{
    CommitMode, ConnectionConfig, EditTransaction, QueryError, ResultRows, SqlDialect,
    TransactionStatus, Value,
};
use tokio::sync::mpsc::UnboundedReceiver;

use super::{RUN, config, connected, next_event, wait_for};
use crate::cell_edit::{FoundRow, RowCheck, RowConflict, SaveCheck, SaveSql};
use crate::fake_driver::{FakeDriver, FakeState, FakeWrite, fake_server_error};
use crate::fake_result::{fake_chunk, fake_columns};
use crate::query_state::{CHUNK, EARLIER_TABS};
use crate::session::{
    RunId, SaveError, SaveFailure, SaveJob, SaveOutcome, SaveWrap, Saved, Session, SessionEvent,
    SessionOptions, Undo, connect, save_wrap,
};

const SAVE: RunId = RunId(7);

fn edit_sqls(count: usize) -> Vec<String> {
    (1..=count)
        .map(|id| format!("UPDATE fake_items SET memo = 'v{id}' WHERE id = {id}"))
        .collect()
}

/// 바꾸기 전에 견줄 행이 없는 저장. 감싸기와 되돌리기만 보는 테스트가 쓴다.
fn unchecked(statements: Vec<SaveSql>) -> SaveJob {
    SaveJob {
        checks: Vec::new(),
        rows: ResultRows::new(fake_columns()),
        statements,
    }
}

fn edit_job(count: usize) -> SaveJob {
    unchecked(edit_sqls(count).into_iter().map(SaveSql::one_row).collect())
}

async fn connected_manual() -> (Session, UnboundedReceiver<SessionEvent>, Arc<FakeState>) {
    connected_in(SqlDialect::Postgres, CommitMode::Manual).await
}

pub(super) async fn connected_in(
    dialect: SqlDialect,
    commit: CommitMode,
) -> (Session, UnboundedReceiver<SessionEvent>, Arc<FakeState>) {
    let driver = FakeDriver::default();
    let state = Arc::clone(&driver.state);
    state.dialect.set(dialect).expect("방언을 한 번 정한다");
    let config = ConnectionConfig {
        commit,
        ..config("pw")
    };
    let (session, events) = connect(Arc::new(driver), config, SessionOptions::default())
        .await
        .unwrap();
    (session, events, state)
}

/// 다음 저장 답. 다른 이벤트는 건너뛴다.
async fn saved_rows(events: &mut UnboundedReceiver<SessionEvent>) -> Result<Saved, Box<SaveError>> {
    loop {
        if let SessionEvent::Saved { run, result } = next_event(events).await {
            assert_eq!(run, SAVE);
            return result;
        }
    }
}

/// 다음 저장 답의 트랜잭션 결과.
async fn saved(
    events: &mut UnboundedReceiver<SessionEvent>,
) -> Result<SaveOutcome, Box<SaveError>> {
    saved_rows(events).await.map(|saved| saved.outcome)
}

pub(super) fn executed(state: &FakeState) -> Vec<String> {
    state.executed.lock().unwrap().clone()
}

/// `skip`개 뒤에 받은 SQL.
pub(super) fn executed_after(state: &FakeState, skip: usize) -> Vec<String> {
    executed(state).split_off(skip)
}

fn with_edits(head: &[&str], count: usize, tail: &[&str]) -> Vec<String> {
    head.iter()
        .map(|sql| (*sql).to_owned())
        .chain(edit_sqls(count))
        .chain(tail.iter().map(|sql| (*sql).to_owned()))
        .collect()
}

/// 트랜잭션을 열어 둔다(`begin` 하나).
pub(super) async fn begin(session: &Session, events: &mut UnboundedReceiver<SessionEvent>) {
    session
        .handle()
        .execute(RUN, vec!["begin".into()], CHUNK, EARLIER_TABS);
    assert!(matches!(
        next_event(events).await,
        SessionEvent::Command { run: RUN, .. }
    ));
}

#[test]
fn save_wrap_follows_status_and_mode() {
    for dialect in [SqlDialect::Postgres, SqlDialect::DuckDb] {
        let wrap = |status, mode| {
            let sql = EditTransaction::new(dialect, mode).expect("트랜잭션이 있는 DB다");
            save_wrap(status, mode, sql)
        };
        assert_eq!(
            wrap(TransactionStatus::Idle, CommitMode::Auto).unwrap(),
            SaveWrap::Transaction { commit: true }
        );
        assert_eq!(
            wrap(TransactionStatus::Idle, CommitMode::Manual).unwrap(),
            SaveWrap::Transaction { commit: false }
        );
        for mode in [CommitMode::Auto, CommitMode::Manual] {
            let open = wrap(TransactionStatus::InTransaction, mode);
            if dialect.has_savepoints() {
                assert!(matches!(open, Ok(SaveWrap::Savepoint(_))));
            } else {
                assert!(matches!(open, Err(SaveFailure::NoSavepoint)));
            }
            assert!(matches!(
                wrap(TransactionStatus::Failed, mode),
                Err(SaveFailure::TransactionFailed)
            ));
        }
    }
}

/// 저장점이 없는 DB에서는 열린 트랜잭션 안에서 저장하지 않는다. 실패하면 앞서 실행한 문장까지 잃기 때문이다(#186).
#[tokio::test]
async fn save_without_savepoints_leaves_open_transaction_alone() {
    let (session, mut events, state) = connected_in(SqlDialect::DuckDb, CommitMode::Auto).await;
    begin(&session, &mut events).await;

    session.handle().save(SAVE, edit_job(2));

    let error = saved(&mut events).await.unwrap_err();
    assert!(matches!(error.failure, SaveFailure::NoSavepoint));
    assert!(matches!(error.undo, Undo::Nothing));
    assert_eq!(executed(&state), ["begin"]);
    assert_eq!(session.transaction(), TransactionStatus::InTransaction);
}

/// 자동 커밋이면 새 트랜잭션으로 감싸고 커밋한다.
#[tokio::test]
async fn save_in_auto_commit_wraps_in_transaction() {
    let (session, mut events, state) = connected().await;

    session.handle().save(SAVE, edit_job(2));

    assert!(matches!(
        saved(&mut events).await,
        Ok(SaveOutcome::Committed)
    ));
    assert_eq!(executed(&state), with_edits(&["BEGIN"], 2, &["COMMIT"]));
    assert_eq!(session.transaction(), TransactionStatus::Idle);
}

/// SQL Server의 여는 문장은 영향받은 행 수를 다시 알리게 하고, 수동 커밋에서도 트랜잭션을 하나만 연다.
#[tokio::test]
async fn save_opens_transaction_in_sqlserver_words() {
    let (session, mut events, state) = connected_in(SqlDialect::SqlServer, CommitMode::Auto).await;
    session.handle().save(SAVE, edit_job(2));
    assert!(matches!(
        saved(&mut events).await,
        Ok(SaveOutcome::Committed)
    ));
    assert_eq!(
        executed(&state),
        with_edits(&["SET NOCOUNT OFF; BEGIN TRAN"], 2, &["COMMIT"])
    );

    let (session, mut events, state) =
        connected_in(SqlDialect::SqlServer, CommitMode::Manual).await;
    session.handle().save(SAVE, edit_job(1));
    assert!(matches!(
        saved(&mut events).await,
        Ok(SaveOutcome::InTransaction)
    ));
    assert_eq!(
        executed(&state),
        with_edits(
            &[
                "SET NOCOUNT OFF; SET IMPLICIT_TRANSACTIONS OFF; BEGIN TRAN; \
               SET IMPLICIT_TRANSACTIONS ON"
            ],
            1,
            &[]
        )
    );
    assert_eq!(session.transaction(), TransactionStatus::InTransaction);
}

/// 커밋했는데도 트랜잭션이 남으면(사용자가 `IMPLICIT_TRANSACTIONS`를 켰을 때 등) 커밋했다고 하지 않는다.
#[tokio::test]
async fn commit_that_leaves_a_transaction_is_not_committed() {
    let (session, mut events, state) = connected_in(SqlDialect::SqlServer, CommitMode::Auto).await;
    state.commit_leaves_open.store(true, Ordering::SeqCst);
    session.handle().save(SAVE, edit_job(1));
    assert!(matches!(
        saved(&mut events).await,
        Ok(SaveOutcome::InTransaction)
    ));
    assert_eq!(session.transaction(), TransactionStatus::InTransaction);
}

/// SQL Server에는 저장점을 지우는 문장이 없다. 저장을 마쳐도 되돌려도 보내지 않는다.
#[tokio::test]
async fn sqlserver_savepoint_is_never_released() {
    let (session, mut events, state) = connected_in(SqlDialect::SqlServer, CommitMode::Auto).await;
    begin(&session, &mut events).await;

    session.handle().save(SAVE, edit_job(1));
    assert!(matches!(
        saved(&mut events).await,
        Ok(SaveOutcome::InTransaction)
    ));
    let open = "SET NOCOUNT OFF; SAVE TRAN dadb_edit";
    assert_eq!(executed_after(&state, 1), with_edits(&[open], 1, &[]));

    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Fail(fake_server_error("23000", "duplicate key")));
    session.handle().save(SAVE, edit_job(2));
    let error = saved(&mut events).await.unwrap_err();
    assert!(matches!(error.undo, Undo::ToSavepoint), "{error:?}");
    assert_eq!(
        executed_after(&state, 3),
        [open, &edit_sqls(1)[0], "ROLLBACK TRAN dadb_edit"]
    );
    assert_eq!(session.transaction(), TransactionStatus::InTransaction);
}

/// 영향받은 행이 1이 아닌 문장에서 멈추고 롤백한다. 뒤 문장은 보내지 않는다.
#[tokio::test]
async fn save_rolls_back_when_rows_affected_is_not_one() {
    for rows in [Some(0), Some(2), None] {
        let (session, mut events, state) = connected().await;
        state
            .write_results
            .lock()
            .unwrap()
            .extend([FakeWrite::Rows(Some(1)), FakeWrite::Rows(rows)]);

        session.handle().save(SAVE, edit_job(3));

        let error = saved(&mut events).await.unwrap_err();
        assert!(
            matches!(
                error.failure,
                SaveFailure::RowsAffected { index: 1, rows: got } if got == rows
            ),
            "{rows:?}: {error:?}"
        );
        assert!(matches!(error.undo, Undo::RolledBack));
        assert_eq!(executed(&state), with_edits(&["BEGIN"], 2, &["ROLLBACK"]));
        assert_eq!(session.transaction(), TransactionStatus::Idle);
    }
}

/// 서버 에러로 실패한 문장에서 멈추고 롤백한다.
#[tokio::test]
async fn save_rolls_back_on_server_error() {
    let (session, mut events, state) = connected().await;
    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Fail(fake_server_error(
            "23505",
            "duplicate key value violates unique constraint",
        )));

    session.handle().save(SAVE, edit_job(2));

    let error = saved(&mut events).await.unwrap_err();
    assert!(
        matches!(
            &error.failure,
            SaveFailure::Statement { index: 0, error: QueryError::Server(server) }
                if &*server.sqlstate == "23505"
        ),
        "{error:?}"
    );
    assert!(matches!(error.undo, Undo::RolledBack));
    assert_eq!(executed(&state), ["BEGIN", &edit_sqls(1)[0], "ROLLBACK"]);
    assert_eq!(session.transaction(), TransactionStatus::Idle);
}

/// 수동 커밋이면 새 트랜잭션을 열어 둔다. 커밋은 사용자가 한다.
#[tokio::test]
async fn save_in_manual_commit_leaves_transaction_open() {
    let (session, mut events, state) = connected_manual().await;

    session.handle().save(SAVE, edit_job(2));

    assert!(matches!(
        saved(&mut events).await,
        Ok(SaveOutcome::InTransaction)
    ));
    assert_eq!(executed(&state), with_edits(&["BEGIN"], 2, &[]));
    assert_eq!(session.transaction(), TransactionStatus::InTransaction);
}

/// 열린 트랜잭션 안이면 저장점 안에서 하고, 실패하면 저장점까지만 되돌린다. 앞서 열린 트랜잭션은 남는다.
#[tokio::test]
async fn save_in_open_transaction_uses_savepoint() {
    let (session, mut events, state) = connected().await;
    begin(&session, &mut events).await;

    session.handle().save(SAVE, edit_job(1));
    assert!(matches!(
        saved(&mut events).await,
        Ok(SaveOutcome::InTransaction)
    ));
    assert_eq!(
        executed_after(&state, 1),
        with_edits(
            &["SAVEPOINT dadb_edit"],
            1,
            &["RELEASE SAVEPOINT dadb_edit"]
        )
    );
    assert_eq!(session.transaction(), TransactionStatus::InTransaction);

    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Fail(fake_server_error("23505", "duplicate key")));
    session.handle().save(SAVE, edit_job(2));
    let error = saved(&mut events).await.unwrap_err();
    assert!(matches!(
        error.failure,
        SaveFailure::Statement { index: 0, .. }
    ));
    assert!(matches!(error.undo, Undo::ToSavepoint), "{error:?}");
    assert_eq!(
        executed_after(&state, 4),
        [
            "SAVEPOINT dadb_edit",
            &edit_sqls(1)[0],
            "ROLLBACK TO SAVEPOINT dadb_edit",
            "RELEASE SAVEPOINT dadb_edit"
        ]
    );
    assert_eq!(session.transaction(), TransactionStatus::InTransaction);
}

/// 실패한 트랜잭션 안에서는 아무것도 보내지 않는다.
#[tokio::test]
async fn save_refused_in_failed_transaction() {
    let (session, mut events, state) = connected().await;
    begin(&session, &mut events).await;
    session
        .handle()
        .execute(RunId(2), vec!["fake error".into()], CHUNK, EARLIER_TABS);
    assert!(matches!(
        next_event(&mut events).await,
        SessionEvent::Failed { .. }
    ));
    assert_eq!(session.transaction(), TransactionStatus::Failed);
    let before = executed(&state).len();

    session.handle().save(SAVE, edit_job(1));

    let error = saved(&mut events).await.unwrap_err();
    assert!(matches!(error.failure, SaveFailure::TransactionFailed));
    assert!(matches!(error.undo, Undo::Nothing));
    assert_eq!(executed(&state).len(), before);
}

/// 열린 결과는 닫은 뒤 저장한다.
#[tokio::test]
async fn save_closes_open_result_first() {
    let (session, mut events, state) = connected().await;
    let handle = session.handle();
    handle.execute(RUN, vec!["fake rows 3000".into()], CHUNK, EARLIER_TABS);
    assert!(matches!(
        next_event(&mut events).await,
        SessionEvent::Columns { .. }
    ));
    assert!(matches!(
        next_event(&mut events).await,
        SessionEvent::Chunk { .. }
    ));

    handle.save(SAVE, edit_job(1));

    assert!(matches!(
        next_event(&mut events).await,
        SessionEvent::Closed { run: RUN }
    ));
    assert!(matches!(
        saved(&mut events).await,
        Ok(SaveOutcome::Committed)
    ));
    assert_eq!(
        executed(&state),
        with_edits(&["fake rows 3000", "BEGIN"], 1, &["COMMIT"])
    );
}

/// 행 잠금을 기다리는 문장을 취소하면 저장을 되돌린다. 되돌리기는 같은 실행의 취소에 막히지 않는다.
#[tokio::test]
async fn cancel_during_save_rolls_back() {
    let (session, mut events, state) = connected().await;
    state
        .write_results
        .lock()
        .unwrap()
        .extend([FakeWrite::Rows(Some(1)), FakeWrite::Wait]);
    session.handle().save(SAVE, edit_job(3));
    wait_for(|| executed(&state).len() == 3).await;

    session.handle().cancel(SAVE);

    let error = saved(&mut events).await.unwrap_err();
    assert!(matches!(error.failure, SaveFailure::Cancelled), "{error:?}");
    assert!(matches!(error.undo, Undo::RolledBack), "{error:?}");
    assert_eq!(executed(&state), with_edits(&["BEGIN"], 2, &["ROLLBACK"]));
    assert_eq!(session.transaction(), TransactionStatus::Idle);
}

/// 마지막 문장이 끝난 뒤 커밋 전에 취소됐으면 커밋하지 않고 되돌린다.
#[tokio::test]
async fn cancel_after_statements_rolls_back_before_commit() {
    let (session, mut events, state) = connected().await;
    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Held(Some(1)));
    session.handle().save(SAVE, edit_job(1));
    wait_for(|| executed(&state).len() == 2).await;

    // 취소는 서버에 닿지만 문장은 끝까지 실행된다(늦은 취소).
    session.handle().cancel(SAVE);
    wait_for(|| state.cancels.load(Ordering::SeqCst) == 1).await;
    state.release.notify_one();

    let error = saved(&mut events).await.unwrap_err();
    assert!(matches!(error.failure, SaveFailure::Cancelled), "{error:?}");
    assert!(matches!(error.undo, Undo::RolledBack), "{error:?}");
    assert_eq!(executed(&state), with_edits(&["BEGIN"], 1, &["ROLLBACK"]));
    assert_eq!(session.transaction(), TransactionStatus::Idle);
}

/// 커밋이 실패하며 서버가 트랜잭션을 이미 되돌렸으면(PostgreSQL 지연 제약) 롤백을 보내지 않는다.
#[tokio::test]
async fn failed_save_skips_rollback_when_transaction_is_gone() {
    let (session, mut events, state) = connected().await;
    state.fail_commit.store(true, Ordering::SeqCst);

    session.handle().save(SAVE, edit_job(1));

    let error = saved(&mut events).await.unwrap_err();
    assert!(
        matches!(&error.failure, SaveFailure::Commit(QueryError::Server(_))),
        "{error:?}"
    );
    assert!(matches!(error.undo, Undo::RolledBack), "{error:?}");
    assert_eq!(executed(&state), with_edits(&["BEGIN"], 1, &["COMMIT"]));
    assert_eq!(session.transaction(), TransactionStatus::Idle);
}

/// 저장점까지 되돌리지 못하면(교착 상태로 서버가 트랜잭션 전체를 되돌려 저장점이 없다) 롤백하고, 앞서 열린 트랜잭션까지
/// 되돌려졌다고 알린다.
#[tokio::test]
async fn failed_rollback_to_savepoint_reports_whole_rollback() {
    let (session, mut events, state) = connected().await;
    begin(&session, &mut events).await;
    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Fail(fake_server_error(
            "40P01",
            "deadlock detected",
        )));
    state.fail_savepoint_rollback.store(true, Ordering::SeqCst);

    session.handle().save(SAVE, edit_job(1));

    let error = saved(&mut events).await.unwrap_err();
    assert!(matches!(
        error.failure,
        SaveFailure::Statement { index: 0, .. }
    ));
    assert!(matches!(error.undo, Undo::WholeTransaction), "{error:?}");
    assert_eq!(
        executed_after(&state, 1),
        [
            "SAVEPOINT dadb_edit",
            &edit_sqls(1)[0],
            "ROLLBACK TO SAVEPOINT dadb_edit",
            "ROLLBACK"
        ]
    );
    assert_eq!(session.transaction(), TransactionStatus::Idle);
}

/// 앞 결과를 받아서 버리는 동안 줄 선 저장을 취소하면 아무것도 보내지 않고 취소로 끝난다. 버리던 결과는 취소하지 않는다.
#[tokio::test]
async fn cancel_queued_save_while_draining() {
    let (session, mut events, state) = connected().await;
    let handle = session.handle();
    // `fake …`는 쓰기라 받아서 버린다. 남은 묶음은 붙잡혀 버리기가 끝나지 않는다.
    handle.execute(RUN, vec!["fake held rows 3000".into()], CHUNK, EARLIER_TABS);
    next_event(&mut events).await;
    next_event(&mut events).await;
    handle.close(RUN);
    handle.save(SAVE, edit_job(1));
    assert!(matches!(
        next_event(&mut events).await,
        SessionEvent::Closed { run: RUN }
    ));
    wait_for(|| session.draining().is_some()).await;

    handle.cancel(SAVE);

    let error = saved(&mut events).await.unwrap_err();
    assert!(matches!(error.failure, SaveFailure::Cancelled), "{error:?}");
    assert!(matches!(error.undo, Undo::Nothing));
    assert_eq!(executed(&state), ["fake held rows 3000"]);
    assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    assert_eq!(session.draining().as_deref(), Some("fake held rows 3000"));
}

/// 저장하거나 되돌리다 연결이 끊겼는지(화면이 세션을 버린다). 서버 에러나 행 수 실패는 아니다.
#[test]
fn save_error_tells_connection_loss() {
    let lost = || QueryError::ConnectionLost("끊겼다".into());
    let server = || fake_server_error("40001", "교착");
    let error = |failure, undo| SaveError { failure, undo };
    let cases = [
        (error(SaveFailure::Wrap(lost()), Undo::Nothing), true),
        (
            error(
                SaveFailure::Statement {
                    index: 0,
                    error: lost(),
                },
                Undo::RolledBack,
            ),
            true,
        ),
        (error(SaveFailure::Check(lost()), Undo::RolledBack), true),
        (error(SaveFailure::Commit(lost()), Undo::RolledBack), true),
        (
            error(
                SaveFailure::RowsAffected {
                    index: 0,
                    rows: Some(0),
                },
                Undo::Failed(lost()),
            ),
            true,
        ),
        (
            error(
                SaveFailure::Statement {
                    index: 0,
                    error: server(),
                },
                Undo::RolledBack,
            ),
            false,
        ),
        (
            error(SaveFailure::Commit(server()), Undo::Failed(server())),
            false,
        ),
        (error(SaveFailure::Cancelled, Undo::RolledBack), false),
        (
            error(SaveFailure::Conflict(Arc::from([])), Undo::RolledBack),
            false,
        ),
    ];
    for (error, lost) in cases {
        assert_eq!(error.connection_lost(), lost, "{error:?}");
    }
}

/// 저장점을 여는 문장이 취소되면(PostgreSQL) 앞서 열린 트랜잭션이 실패 상태가 된다. 바꾼 것은 없지만 그렇다고 알린다
/// (#71 최종 검토).
#[tokio::test]
async fn failed_savepoint_open_reports_failed_transaction() {
    let (session, mut events, state) = connected().await;
    begin(&session, &mut events).await;
    state.fail_savepoint_open.store(true, Ordering::SeqCst);

    session.handle().save(SAVE, edit_job(1));

    let error = saved(&mut events).await.unwrap_err();
    assert!(matches!(error.failure, SaveFailure::Wrap(_)), "{error:?}");
    assert!(matches!(error.undo, Undo::LeftFailed), "{error:?}");
    assert_eq!(executed_after(&state, 1), ["SAVEPOINT dadb_edit"]);
    assert_eq!(session.transaction(), TransactionStatus::Failed);
}

/// 새 행(#104)을 넣는 문장들: `UPDATE`, `INSERT … RETURNING`, `INSERT` 뒤 다시 읽는 `SELECT`.
fn insert_steps() -> Vec<SaveSql> {
    vec![
        SaveSql::one_row("UPDATE fake_items SET memo = 'v1' WHERE id = 1".into()),
        SaveSql {
            sql: "INSERT INTO fake_items (memo) VALUES ('a') RETURNING id, memo".into(),
            check: SaveCheck::ReturnsRow,
        },
        SaveSql::one_row("INSERT INTO fake_items (memo) VALUES ('b')".into()),
        SaveSql {
            sql: "SELECT fake returned".into(),
            check: SaveCheck::Reread,
        },
    ]
}

fn row(values: &[i64]) -> Vec<Value> {
    values.iter().map(|&value| Value::Int(value)).collect()
}

/// `RETURNING`과 다시 읽는 `SELECT`가 돌려준 행을 문장 차례로 답에 넣고 커밋한다.
#[tokio::test]
async fn save_collects_returned_rows() {
    let (session, mut events, state) = connected().await;
    state.write_results.lock().unwrap().extend([
        FakeWrite::Rows(Some(1)),
        FakeWrite::Returned(vec![row(&[7, 1])]),
        FakeWrite::Rows(Some(1)),
        FakeWrite::Returned(vec![row(&[8, 2])]),
    ]);

    session.handle().save(SAVE, unchecked(insert_steps()));

    let saved = saved_rows(&mut events).await.unwrap();
    assert_eq!(saved.outcome, SaveOutcome::Committed);
    assert_eq!(
        saved.rows,
        [Some(row(&[7, 1]).into()), Some(row(&[8, 2]).into())]
    );
    let sqls: Vec<String> = insert_steps().into_iter().map(|step| step.sql).collect();
    let mut expected = vec!["BEGIN".to_owned()];
    expected.extend(sqls);
    expected.push("COMMIT".into());
    assert_eq!(executed(&state), expected);
}

/// `RETURNING`이 행 하나를 돌려주지 않으면(트리거가 행을 버림, 여러 행) 그 문장에서 멈추고 롤백한다.
#[tokio::test]
async fn returning_must_give_one_row() {
    for (rows, count) in [(vec![], 0), (vec![row(&[1]), row(&[2])], 2)] {
        let (session, mut events, state) = connected().await;
        state
            .write_results
            .lock()
            .unwrap()
            .extend([FakeWrite::Rows(Some(1)), FakeWrite::Returned(rows)]);

        session.handle().save(SAVE, unchecked(insert_steps()));

        let error = saved(&mut events).await.unwrap_err();
        assert!(
            matches!(
                error.failure,
                SaveFailure::NotReturned { index: 1, rows: Some(got) } if got == count
            ),
            "{count}: {error:?}"
        );
        assert!(matches!(error.undo, Undo::RolledBack));
        assert_eq!(
            executed(&state).last().map(String::as_str),
            Some("ROLLBACK")
        );
    }
}

/// 돌려받은 행을 받는 동안(`RETURNING`의 다음 묶음) 취소하면 다음 문장을 보내지 않고 되돌린다.
#[tokio::test]
async fn cancel_while_reading_returned_rows() {
    let (session, mut events, state) = connected().await;
    state.write_results.lock().unwrap().extend([
        FakeWrite::Rows(Some(1)),
        FakeWrite::ReturnedThenWait(vec![row(&[7, 1])]),
    ]);
    session.handle().save(SAVE, unchecked(insert_steps()));
    wait_for(|| executed(&state).len() == 3).await;

    session.handle().cancel(SAVE);

    let error = saved(&mut events).await.unwrap_err();
    assert!(matches!(error.failure, SaveFailure::Cancelled), "{error:?}");
    assert!(matches!(error.undo, Undo::RolledBack), "{error:?}");
    let sqls: Vec<String> = insert_steps().into_iter().map(|step| step.sql).collect();
    assert_eq!(
        executed(&state),
        ["BEGIN", sqls[0].as_str(), sqls[1].as_str(), "ROLLBACK"]
    );
}

/// 다시 읽는 `SELECT`가 행 하나를 내지 않으면 다시 읽지 못한 것으로 두고 저장은 마친다.
#[tokio::test]
async fn reread_without_one_row_is_not_failure() {
    let (session, mut events, state) = connected().await;
    state.write_results.lock().unwrap().extend([
        FakeWrite::Rows(Some(1)),
        FakeWrite::Returned(vec![row(&[7, 1])]),
        FakeWrite::Rows(Some(1)),
        FakeWrite::Returned(vec![]),
    ]);

    session.handle().save(SAVE, unchecked(insert_steps()));

    let saved = saved_rows(&mut events).await.unwrap();
    assert_eq!(saved.outcome, SaveOutcome::Committed);
    assert_eq!(saved.rows, [Some(row(&[7, 1]).into()), None]);
    assert_eq!(executed(&state).last().map(String::as_str), Some("COMMIT"));
}

/// 다시 읽는 `SELECT`가 실패하면 다른 저장 문장처럼 롤백한다.
#[tokio::test]
async fn reread_error_rolls_back() {
    let (session, mut events, state) = connected().await;
    state.write_results.lock().unwrap().extend([
        FakeWrite::Rows(Some(1)),
        FakeWrite::Returned(vec![row(&[7, 1])]),
        FakeWrite::Rows(Some(1)),
        FakeWrite::Fail(fake_server_error("42501", "permission denied")),
    ]);

    session.handle().save(SAVE, unchecked(insert_steps()));

    let error = saved(&mut events).await.unwrap_err();
    assert!(
        matches!(error.failure, SaveFailure::Statement { index: 3, .. }),
        "{error:?}"
    );
    assert!(matches!(error.undo, Undo::RolledBack));
}

/// 영향받은 행이 1이어야 하는 문장이 열 있는 결과를 내면 실패다(저장 문장은 열을 내지 않는다).
#[tokio::test]
async fn one_row_statement_with_rows_fails() {
    let (session, mut events, state) = connected().await;
    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Returned(vec![row(&[1])]));

    session.handle().save(SAVE, edit_job(1));

    let error = saved(&mut events).await.unwrap_err();
    assert!(
        matches!(
            error.failure,
            SaveFailure::RowsAffected {
                index: 0,
                rows: None
            }
        ),
        "{error:?}"
    );
}

/// `id`의 지금 `memo`를 읽는 문장.
fn check_sql(id: usize) -> String {
    format!("SELECT memo FROM public.fake_items WHERE id = {id} FOR NO KEY UPDATE")
}

/// `edit_sqls(count)`를 저장하면서, 그 행들의 `memo`가 받은 값 그대로인지 먼저 견준다(#121).
fn checked_job(count: usize) -> SaveJob {
    let mut rows = ResultRows::new(fake_columns());
    rows.push_chunk(fake_chunk(0, count)).unwrap();
    SaveJob {
        checks: (0..count)
            .map(|row| RowCheck {
                row,
                columns: vec![MEMO],
                sql: check_sql(row + 1),
            })
            .collect(),
        rows,
        statements: edit_sqls(count).into_iter().map(SaveSql::one_row).collect(),
    }
}

/// `memo`의 결과 열.
const MEMO: usize = 15;

/// 다른 세션이 `id`의 `memo`를 바꿨다.
fn change_memo(state: &FakeState, id: i64, value: &str) {
    state
        .changed_items
        .lock()
        .unwrap()
        .insert((id, "memo".into()), Value::Text(value.into()));
}

/// 받은 값 그대로면 트랜잭션 안에서 모두 읽은 뒤 쓴다.
#[tokio::test]
async fn save_reads_every_row_before_writing() {
    let (session, mut events, state) = connected().await;

    session.handle().save(SAVE, checked_job(2));

    assert!(matches!(
        saved(&mut events).await,
        Ok(SaveOutcome::Committed)
    ));
    let (first, second) = (check_sql(1), check_sql(2));
    assert_eq!(
        executed(&state),
        with_edits(&["BEGIN", &first, &second], 2, &["COMMIT"])
    );
}

/// 다른 곳에서 바뀐 행이 있으면 쓰는 문장을 하나도 보내지 않고 되돌린다. 다른 행을 모두 알린다.
#[tokio::test]
async fn save_with_changed_rows_writes_nothing() {
    let (session, mut events, state) = connected().await;
    change_memo(&state, 1, "남이 고침");
    state.gone_items.lock().unwrap().insert(3);

    session.handle().save(SAVE, checked_job(3));

    let error = saved(&mut events).await.unwrap_err();
    let SaveFailure::Conflict(conflicts) = &error.failure else {
        panic!("{error:?}");
    };
    assert_eq!(
        conflicts[..],
        [
            RowConflict {
                row: 0,
                found: FoundRow::Changed(vec![(MEMO, Value::Text("남이 고침".into()))]),
            },
            RowConflict {
                row: 2,
                found: FoundRow::Missing,
            },
        ]
    );
    assert!(matches!(error.undo, Undo::RolledBack), "{error:?}");
    let checks: Vec<String> = (1..=3).map(check_sql).collect();
    let mut expected = vec!["BEGIN".to_owned()];
    expected.extend(checks);
    expected.push("ROLLBACK".into());
    assert_eq!(executed(&state), expected);
    assert_eq!(session.transaction(), TransactionStatus::Idle);
}

/// 열린 트랜잭션에서 저장하다 바뀐 행을 만나면 저장점까지만 되돌린다. 앞서 한 일은 남는다.
#[tokio::test]
async fn changed_row_in_open_transaction_keeps_earlier_work() {
    let (session, mut events, state) = connected().await;
    begin(&session, &mut events).await;
    change_memo(&state, 1, "남이 고침");

    session.handle().save(SAVE, checked_job(1));

    let error = saved(&mut events).await.unwrap_err();
    assert!(
        matches!(error.failure, SaveFailure::Conflict(_)),
        "{error:?}"
    );
    assert!(matches!(error.undo, Undo::ToSavepoint), "{error:?}");
    assert_eq!(
        executed_after(&state, 1)[..3],
        [
            "SAVEPOINT dadb_edit".to_owned(),
            check_sql(1),
            "ROLLBACK TO SAVEPOINT dadb_edit".to_owned(),
        ]
    );
    assert_eq!(session.transaction(), TransactionStatus::InTransaction);
}

/// 다른 세션의 잠금을 기다리며 읽는 동안 취소하면 되돌린다.
#[tokio::test]
async fn cancel_while_reading_current_values_rolls_back() {
    let (session, mut events, state) = connected().await;
    state
        .check_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Wait);
    session.handle().save(SAVE, checked_job(2));
    wait_for(|| executed(&state).len() == 2).await;

    session.handle().cancel(SAVE);

    let error = saved(&mut events).await.unwrap_err();
    assert!(matches!(error.failure, SaveFailure::Cancelled), "{error:?}");
    assert!(matches!(error.undo, Undo::RolledBack), "{error:?}");
    assert_eq!(
        executed(&state),
        ["BEGIN".to_owned(), check_sql(1), "ROLLBACK".to_owned()]
    );
}

/// 지금 값을 읽지 못하면(볼 권한이 없음) 견주지 못한 채 쓰지 않는다.
#[tokio::test]
async fn unreadable_current_values_stop_the_save() {
    let (session, mut events, state) = connected().await;
    state
        .check_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Fail(fake_server_error(
            "42501",
            "permission denied",
        )));

    session.handle().save(SAVE, checked_job(1));

    let error = saved(&mut events).await.unwrap_err();
    assert!(
        matches!(error.failure, SaveFailure::Check(QueryError::Server(_))),
        "{error:?}"
    );
    assert!(matches!(error.undo, Undo::RolledBack), "{error:?}");
    assert_eq!(
        executed(&state),
        ["BEGIN".to_owned(), check_sql(1), "ROLLBACK".to_owned()]
    );
}
