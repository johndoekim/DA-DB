//! 셀 편집 저장(#71): 감싸기, 영향받은 행 확인, 되돌리기, 취소.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use dadb_core::{CommitMode, ConnectionConfig, QueryError, TransactionStatus};
use tokio::sync::mpsc::UnboundedReceiver;

use super::{RUN, config, connected, next_event, wait_for};
use crate::fake_driver::{FakeDriver, FakeState, FakeWrite, fake_server_error};
use crate::query_state::{CHUNK, EARLIER_TABS};
use crate::session::{
    RunId, SaveError, SaveFailure, SaveOutcome, SaveWrap, Session, SessionEvent, SessionOptions,
    Undo, connect, save_wrap,
};

const SAVE: RunId = RunId(7);

fn edits(count: usize) -> Vec<String> {
    (1..=count)
        .map(|id| format!("UPDATE fake_items SET memo = 'v{id}' WHERE id = {id}"))
        .collect()
}

async fn connected_manual() -> (Session, UnboundedReceiver<SessionEvent>, Arc<FakeState>) {
    let driver = FakeDriver::default();
    let state = Arc::clone(&driver.state);
    let config = ConnectionConfig {
        commit: CommitMode::Manual,
        ..config("pw")
    };
    let (session, events) = connect(Arc::new(driver), config, SessionOptions::default())
        .await
        .unwrap();
    (session, events, state)
}

/// 다음 저장 답. 다른 이벤트는 건너뛴다.
async fn saved(
    events: &mut UnboundedReceiver<SessionEvent>,
) -> Result<SaveOutcome, Box<SaveError>> {
    loop {
        if let SessionEvent::Saved { run, result } = next_event(events).await {
            assert_eq!(run, SAVE);
            return result;
        }
    }
}

fn executed(state: &FakeState) -> Vec<String> {
    state.executed.lock().unwrap().clone()
}

/// `skip`개 뒤에 받은 SQL.
fn executed_after(state: &FakeState, skip: usize) -> Vec<String> {
    executed(state).split_off(skip)
}

fn with_edits(head: &[&str], count: usize, tail: &[&str]) -> Vec<String> {
    head.iter()
        .map(|sql| (*sql).to_owned())
        .chain(edits(count))
        .chain(tail.iter().map(|sql| (*sql).to_owned()))
        .collect()
}

/// 트랜잭션을 열어 둔다(`begin` 하나).
async fn begin(session: &Session, events: &mut UnboundedReceiver<SessionEvent>) {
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
    assert_eq!(
        save_wrap(TransactionStatus::Idle, CommitMode::Auto).unwrap(),
        SaveWrap::Transaction { commit: true }
    );
    assert_eq!(
        save_wrap(TransactionStatus::Idle, CommitMode::Manual).unwrap(),
        SaveWrap::Transaction { commit: false }
    );
    for mode in [CommitMode::Auto, CommitMode::Manual] {
        assert_eq!(
            save_wrap(TransactionStatus::InTransaction, mode).unwrap(),
            SaveWrap::Savepoint
        );
        assert!(matches!(
            save_wrap(TransactionStatus::Failed, mode),
            Err(SaveFailure::TransactionFailed)
        ));
    }
}

/// 자동 커밋이면 새 트랜잭션으로 감싸고 커밋한다.
#[tokio::test]
async fn save_in_auto_commit_wraps_in_transaction() {
    let (session, mut events, state) = connected().await;

    session.handle().save(SAVE, edits(2));

    assert!(matches!(
        saved(&mut events).await,
        Ok(SaveOutcome::Committed)
    ));
    assert_eq!(executed(&state), with_edits(&["BEGIN"], 2, &["COMMIT"]));
    assert_eq!(session.transaction(), TransactionStatus::Idle);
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

        session.handle().save(SAVE, edits(3));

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

    session.handle().save(SAVE, edits(2));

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
    assert_eq!(executed(&state), ["BEGIN", &edits(1)[0], "ROLLBACK"]);
    assert_eq!(session.transaction(), TransactionStatus::Idle);
}

/// 수동 커밋이면 새 트랜잭션을 열어 둔다. 커밋은 사용자가 한다.
#[tokio::test]
async fn save_in_manual_commit_leaves_transaction_open() {
    let (session, mut events, state) = connected_manual().await;

    session.handle().save(SAVE, edits(2));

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

    session.handle().save(SAVE, edits(1));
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
    session.handle().save(SAVE, edits(2));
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
            &edits(1)[0],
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

    session.handle().save(SAVE, edits(1));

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

    handle.save(SAVE, edits(1));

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
    session.handle().save(SAVE, edits(3));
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
    session.handle().save(SAVE, edits(1));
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

    session.handle().save(SAVE, edits(1));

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

    session.handle().save(SAVE, edits(1));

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
            &edits(1)[0],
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
    handle.save(SAVE, edits(1));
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

    session.handle().save(SAVE, edits(1));

    let error = saved(&mut events).await.unwrap_err();
    assert!(matches!(error.failure, SaveFailure::Wrap(_)), "{error:?}");
    assert!(matches!(error.undo, Undo::LeftFailed), "{error:?}");
    assert_eq!(executed_after(&state, 1), ["SAVEPOINT dadb_edit"]);
    assert_eq!(session.transaction(), TransactionStatus::Failed);
}
