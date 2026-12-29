//! DB 간 복사(#170)의 보내는 쪽: 묶음으로 넘기기, 그만두기, 까닭 알리기. 받는 쪽 세션과 이어서도 본다.

use std::sync::atomic::Ordering;

use dadb_core::{
    ColumnKind, CommitMode, EmptyFields, IdentityValues, ImportColumn, ImportPlan, QueryError,
    RowProblem, SqlDialect, TextInBinary, TransactionStatus,
};
use tokio::sync::mpsc::UnboundedReceiver;

use super::save::{connected_in, executed};
use super::{next_event, wait_for};
use crate::fake_result::fake_columns;
use crate::import_feed::{FeedError, FeedReceiver, FeedStep, SourceError, feed_channel};
use crate::session::{
    ImportFailure, ImportJob, ReadOutError, ReadOutJob, RunId, SaveOutcome, Session, SessionEvent,
};

const READ: RunId = RunId(7);
const NEXT: RunId = RunId(8);

/// 결과의 `field`번째 열만 `t.id`에 넣는다.
fn plan(field: usize) -> ImportPlan {
    ImportPlan {
        schema: "s".into(),
        relation: "t".into(),
        columns: vec![ImportColumn {
            name: "id".into(),
            kind: ColumnKind::Int,
            field,
            limit: None,
            text: TextInBinary::default(),
        }],
        width: fake_columns().len(),
        empty: EmptyFields::default(),
        null_text: None,
        identity: IdentityValues::default(),
        dialect: SqlDialect::MySql,
    }
}

fn job(sql: &str, plan: &ImportPlan) -> (ReadOutJob, FeedReceiver) {
    let (feed, batches) = feed_channel();
    let columns = fake_columns()
        .iter()
        .map(|column| (Box::from(&*column.name), column.kind))
        .collect();
    let job = ReadOutJob {
        sql: sql.to_owned(),
        columns,
        plan: plan.clone(),
        feed,
    };
    (job, batches)
}

async fn read(events: &mut UnboundedReceiver<SessionEvent>) -> Result<u64, ReadOutError> {
    read_run(events, READ).await
}

async fn read_run(
    events: &mut UnboundedReceiver<SessionEvent>,
    expected: RunId,
) -> Result<u64, ReadOutError> {
    loop {
        if let SessionEvent::ReadOut { run, result } = next_event(events).await {
            assert_eq!(run, expected);
            return result;
        }
    }
}

/// 받는 쪽이 받은 묶음의 행 수와 마지막에 온 것.
async fn drain(mut batches: FeedReceiver) -> (Vec<usize>, Option<FeedStep>) {
    let mut rows = Vec::new();
    while let Some(step) = batches.recv().await {
        match step {
            FeedStep::Batch(read) => rows.push(read.batch.row_count()),
            last => return (rows, Some(last)),
        }
    }
    (rows, None)
}

/// 같은 세션이 다음 문장을 그대로 실행한다. 앞 읽기가 남긴 결과나 취소에 걸리지 않는다.
async fn still_works(session: &Session, events: &mut UnboundedReceiver<SessionEvent>) {
    let (again, batches) = job("fake rows 3", &plan(0));
    session.handle().read_out(NEXT, again);
    let (rows, last) = drain(batches).await;
    assert_eq!(rows, [3]);
    assert!(matches!(last, Some(FeedStep::End)), "{last:?}");
    assert_eq!(read_run(events, NEXT).await.unwrap(), 3);
}

#[tokio::test]
async fn every_row_is_passed_on() {
    let (session, mut events, state) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
    let (job, batches) = job("fake rows 2500", &plan(0));
    session.handle().read_out(READ, job);

    let (rows, last) = drain(batches).await;
    assert_eq!(rows.iter().sum::<usize>(), 2_500);
    assert!(rows.len() > 1, "한 번에 모두 넘기지 않는다: {rows:?}");
    assert!(matches!(last, Some(FeedStep::End)), "{last:?}");
    assert_eq!(read(&mut events).await.unwrap(), 2_500);
    assert_eq!(executed(&state), ["fake rows 2500"]);
    assert_eq!(session.transaction(), TransactionStatus::Idle);
}

/// 행이 없어도 끝까지 읽은 것이다.
#[tokio::test]
async fn empty_result_is_a_normal_end() {
    let (session, mut events, _) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
    let (job, batches) = job("fake rows 0", &plan(0));
    session.handle().read_out(READ, job);
    let (rows, last) = drain(batches).await;
    assert_eq!(rows.len(), 0, "{rows:?}");
    assert!(matches!(last, Some(FeedStep::End)), "{last:?}");
    assert_eq!(read(&mut events).await.unwrap(), 0);
}

/// 읽은 묶음은 받는 쪽이 넣을 때까지 셋을 넘게 쌓이지 않는다.
#[tokio::test]
async fn slow_target_holds_the_source_back() {
    let (session, mut events, state) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
    let (job, batches) = job("fake rows 100000", &plan(0));
    session.handle().read_out(READ, job);
    wait_for(|| batches.len() == 2).await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let waiting = state.read_rows.load(Ordering::SeqCst);
    assert!(waiting <= 5_000, "{waiting}행을 미리 읽었다");
    let (rows, _) = drain(batches).await;
    assert_eq!(rows.iter().sum::<usize>(), 100_000);
    assert_eq!(read(&mut events).await.unwrap(), 100_000);
}

/// 도중에 실패하면 까닭을 넘긴다. 끝은 알리지 않는다.
#[tokio::test]
async fn failures_are_passed_on() {
    for (sql, passed) in [("fake broken rows 2500", 1_000), ("fake error", 0)] {
        let (session, mut events, _) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
        let (job, batches) = job(sql, &plan(0));
        session.handle().read_out(READ, job);
        let (rows, last) = drain(batches).await;
        assert!(rows.iter().sum::<usize>() <= passed, "{sql}: {rows:?}");
        assert!(
            matches!(
                last,
                Some(FeedStep::Failed(FeedError::Source(SourceError::Query(ref error))))
                    if matches!(**error, QueryError::Server(_))
            ),
            "{sql}: {last:?}"
        );
        let error = read(&mut events).await.unwrap_err();
        assert!(
            matches!(error, ReadOutError::Query(ref error) if matches!(**error, QueryError::Server(_))),
            "{sql}: {error:?}"
        );
        assert!(!error.connection_lost());
        still_works(&session, &mut events).await;
    }
}

#[tokio::test]
async fn lost_connection_is_told_to_both() {
    let (session, mut events, _) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
    let (job, batches) = job("fake lost", &plan(0));
    session.handle().read_out(READ, job);
    let (_, last) = drain(batches).await;
    assert!(
        matches!(
            last,
            Some(FeedStep::Failed(FeedError::Source(SourceError::Query(ref error))))
                if matches!(**error, QueryError::ConnectionLost(_))
        ),
        "{last:?}"
    );
    assert!(read(&mut events).await.unwrap_err().connection_lost());
}

/// 창을 연 뒤에 열이 바뀌었으면 다른 열에 넣지 않게 그만둔다. 읽던 문장은 서버에서 취소한다.
#[tokio::test]
async fn changed_columns_stop_the_copy() {
    let (session, mut events, state) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
    let (job, batches) = job("fake rows 2500", &plan(0));
    state.rename_columns.store(true, Ordering::SeqCst);
    session.handle().read_out(READ, job);
    let (rows, last) = drain(batches).await;
    assert_eq!(rows.len(), 0, "{rows:?}");
    assert!(
        matches!(
            last,
            Some(FeedStep::Failed(FeedError::Source(
                SourceError::ColumnsChanged
            )))
        ),
        "{last:?}"
    );
    let error = read(&mut events).await.unwrap_err();
    assert!(
        matches!(error, ReadOutError::Given { rows: 0 }),
        "{error:?}"
    );
    wait_for(|| state.cancels.load(Ordering::SeqCst) == 1).await;
    state.rename_columns.store(false, Ordering::SeqCst);
    still_works(&session, &mut events).await;
}

/// 담을 수 없는 값이면 몇 번째 행인지 알리고 그만둔다.
#[tokio::test]
async fn unfit_value_names_its_row() {
    let (session, mut events, _) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
    let text = fake_columns()
        .iter()
        .position(|column| column.kind == ColumnKind::Text)
        .unwrap();
    let (job, batches) = job("fake rows 2500", &plan(text));
    session.handle().read_out(READ, job);
    let (rows, last) = drain(batches).await;
    assert_eq!(rows.len(), 0, "{rows:?}");
    let Some(FeedStep::Failed(FeedError::Source(SourceError::Row(error)))) = last else {
        panic!("행의 까닭이어야 한다: {last:?}");
    };
    assert_eq!(error.line, 1);
    assert!(
        matches!(error.problem, RowProblem::Copy { .. }),
        "{error:?}"
    );
    let error = read(&mut events).await.unwrap_err();
    assert!(matches!(error, ReadOutError::Given { .. }), "{error:?}");
    still_works(&session, &mut events).await;
}

/// 받는 쪽을 기다리는 중에도, 서버가 답하지 않는 중에도 취소하면 끝난다.
#[tokio::test]
async fn cancel_stops_the_reading() {
    for sql in ["fake rows 100000", "fake sleep"] {
        let (session, mut events, state) =
            connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
        let (job, batches) = job(sql, &plan(0));
        session.handle().read_out(READ, job);
        wait_for(|| batches.len() == 2 || (sql == "fake sleep" && executed(&state).len() == 1))
            .await;
        session.handle().cancel(READ);
        let error = read(&mut events).await.unwrap_err();
        assert!(
            matches!(error, ReadOutError::Query(ref error) if matches!(**error, QueryError::Cancelled)),
            "{sql}: {error:?}"
        );
        assert_eq!(state.cancels.load(Ordering::SeqCst), 1, "{sql}");
        let (_, last) = drain(batches).await;
        assert!(!matches!(last, Some(FeedStep::End)), "{sql}: {last:?}");
    }
}

/// 받는 쪽이 먼저 끝나면 더 읽지 않는다.
#[tokio::test]
async fn gone_target_stops_the_reading() {
    let (session, mut events, state) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
    let (job, mut batches) = job("fake rows 100000", &plan(0));
    session.handle().read_out(READ, job);
    assert!(matches!(batches.recv().await, Some(FeedStep::Batch(_))));
    drop(batches);
    let error = read(&mut events).await.unwrap_err();
    assert!(
        matches!(error, ReadOutError::Given { rows } if rows < 100_000),
        "{error:?}"
    );
    wait_for(|| state.cancels.load(Ordering::SeqCst) == 1).await;
    still_works(&session, &mut events).await;
}

/// 두 세션을 이으면 모두 넣고 커밋하거나, 하나도 넣지 않는다.
#[tokio::test]
async fn both_ends_agree() {
    let (source, mut from, _) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
    let (target, mut to, state) = connected_in(SqlDialect::MySql, CommitMode::Auto).await;
    let mut before = 0;
    for (id, sql, copied) in [
        (1, "fake rows 2500", Some(2_500)),
        (2, "fake broken rows 2500", None),
        (3, "fake rows 10", Some(10)),
    ] {
        let copy = RunId(id);
        let plan = plan(0);
        let (reading, batches) = job(sql, &plan);
        target.handle().import(copy, ImportJob::new(&plan, batches));
        source.handle().read_out(copy, reading);
        let result = loop {
            if let SessionEvent::Imported { run, result } = next_event(&mut to).await {
                assert_eq!(run, copy);
                break result;
            }
        };
        let sent = read_run(&mut from, copy).await;
        let ran = executed(&state).split_off(before);
        before += ran.len();
        if let Some(rows) = copied {
            let done = result.unwrap();
            assert_eq!((done.rows, done.outcome), (rows, SaveOutcome::Committed));
            assert_eq!(sent.unwrap(), rows);
            assert_eq!(ran.last().map(String::as_str), Some("COMMIT"));
        } else {
            let error = result.unwrap_err();
            assert!(
                matches!(
                    error.failure,
                    ImportFailure::Feed(FeedError::Source(SourceError::Query(_)))
                ),
                "{error:?}"
            );
            sent.unwrap_err();
            assert!(!ran.contains(&"COMMIT".to_owned()), "{ran:?}");
            assert!(ran.contains(&"ROLLBACK".to_owned()), "{ran:?}");
        }
        assert_eq!(target.transaction(), TransactionStatus::Idle);
    }
}

/// 보내는 연결을 끊으면 서버가 취소에 답하지 않아도 받는 쪽은 바로 알고 되돌린다.
#[tokio::test]
async fn dropped_source_undoes_the_copy() {
    let (source, from, reading_from) = connected_in(SqlDialect::Postgres, CommitMode::Auto).await;
    let (target, mut to, state) = connected_in(SqlDialect::MySql, CommitMode::Auto).await;
    let plan = plan(0);
    // 취소에 멈추지 않는 결과다. 첫 묶음 뒤에서 기다린다.
    let (reading, batches) = job("fake held rows 5000", &plan);
    target.handle().import(NEXT, ImportJob::new(&plan, batches));
    source.handle().read_out(READ, reading);
    // 읽던 문장은 첫 묶음 뒤에서 멈추고, 받는 쪽은 트랜잭션을 연 뒤다.
    wait_for(|| executed(&reading_from).len() == 1 && executed(&state).len() >= 2).await;
    drop((source, from));
    let error = loop {
        if let SessionEvent::Imported { result, .. } = next_event(&mut to).await {
            break result.unwrap_err();
        }
    };
    assert!(
        matches!(
            &error.failure,
            ImportFailure::Feed(FeedError::Source(SourceError::Query(error)))
                if matches!(**error, QueryError::Cancelled)
        ),
        "{error:?}"
    );
    let ran = executed(&state);
    assert_eq!(
        ran[ran.len() - 2..],
        ["ROLLBACK".to_owned(), plan.after().unwrap()]
    );
    assert!(!ran.contains(&"COMMIT".to_owned()), "{ran:?}");
}
