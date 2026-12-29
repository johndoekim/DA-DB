//! 파일 가져오기(#169): 묶음마다의 문장, 실패한 줄 찾기, 되돌리기, 취소.

use dadb_core::{
    ColumnKind, CommitMode, CsvSeparator, EmptyFields, FixedOffset, IdentityValues, ImportColumn,
    ImportPlan, ImportWriter, SqlDialect, TextInBinary, TransactionStatus, csv_sample,
};
use tokio::sync::mpsc::{Sender, UnboundedReceiver, channel};

use super::save::{begin, connected_in, executed, executed_after};
use super::{next_event, wait_for};
use crate::csv_file::FileError;
use crate::fake_driver::FakeWrite;
use crate::import_feed::{FeedError, FeedStep, ReadBatch};
use crate::session::{
    ImportError, ImportFailure, ImportJob, Imported, RunId, SaveOutcome, SessionEvent, Undo,
};

const IMPORT: RunId = RunId(9);

type Batches = Sender<FeedStep>;

fn plan(dialect: SqlDialect) -> ImportPlan {
    ImportPlan {
        schema: "s".into(),
        relation: "t".into(),
        columns: vec![ImportColumn {
            name: "id".into(),
            kind: ColumnKind::Int,
            field: 0,
            limit: None,
            text: TextInBinary::default(),
        }],
        width: 1,
        empty: EmptyFields::default(),
        null_text: None,
        identity: IdentityValues::default(),
        dialect,
    }
}

/// `ids`를 넣는 묶음. 줄 번호는 `line`부터다.
fn batch(plan: &ImportPlan, line: usize, ids: std::ops::RangeInclusive<usize>) -> FeedStep {
    let mut writer = ImportWriter::new(plan.clone());
    let text: String = std::iter::repeat_n("0\n".to_owned(), line - 1)
        .chain(ids.map(|id| format!("{id}\n")))
        .collect();
    for record in csv_sample(&text, CsvSeparator::Comma, usize::MAX, true)
        .iter()
        .skip(line - 1)
    {
        writer.push(record, &FixedOffset::UTC).unwrap();
    }
    FeedStep::Batch(ReadBatch {
        batch: writer.finish().unwrap(),
        read: 100,
    })
}

fn job(plan: &ImportPlan) -> (ImportJob, Batches) {
    let (sender, batches) = channel(8);
    (ImportJob::new(plan, batches), sender)
}

/// 다음 가져오기 답과 그 앞에 온 진행(넣은 행).
async fn imported(
    events: &mut UnboundedReceiver<SessionEvent>,
) -> (Vec<u64>, Result<Imported, Box<ImportError>>) {
    let mut progress = Vec::new();
    loop {
        match next_event(events).await {
            SessionEvent::Importing { run, rows, .. } => {
                assert_eq!(run, IMPORT);
                progress.push(rows);
            }
            SessionEvent::Imported { run, result } => {
                assert_eq!(run, IMPORT);
                return (progress, result);
            }
            _ => {}
        }
    }
}

/// `MySQL`은 넣는 동안만 엄격 모드다.
fn strict(plan: &ImportPlan) -> (String, String) {
    (plan.before().unwrap(), plan.after().unwrap())
}

fn insert(ids: &str) -> String {
    let rows: Vec<String> = ids.split(',').map(|id| format!("({id})")).collect();
    format!("INSERT INTO s.t (id) VALUES {}", rows.join(", "))
}

/// 자동 커밋이면 모든 묶음을 한 트랜잭션으로 넣고 커밋한다. `PostgreSQL`은 묶음마다 저장점을 둔다.
#[tokio::test]
async fn batches_go_into_one_transaction() {
    for (dialect, guarded) in [(SqlDialect::Postgres, true), (SqlDialect::MySql, false)] {
        let (session, mut events, state) = connected_in(dialect, CommitMode::Auto).await;
        let plan = plan(dialect);
        let (job, batches) = job(&plan);
        batches.send(batch(&plan, 1, 1..=2)).await.unwrap();
        batches.send(batch(&plan, 3, 3..=3)).await.unwrap();
        batches.send(FeedStep::End).await.unwrap();
        session.handle().import(IMPORT, job);

        let (progress, result) = imported(&mut events).await;
        assert_eq!(
            result.unwrap(),
            Imported {
                outcome: SaveOutcome::Committed,
                rows: 3,
                inserted: Some(3)
            }
        );
        assert_eq!(progress, [2, 3]);
        let mut expected = vec!["BEGIN".to_owned()];
        expected.extend(plan.before());
        for ids in ["1,2", "3"] {
            if guarded {
                expected.push("SAVEPOINT dadb_part".to_owned());
            }
            expected.push(insert(ids));
            if guarded {
                expected.push("RELEASE SAVEPOINT dadb_part".to_owned());
            }
        }
        expected.extend(plan.after());
        expected.push("COMMIT".to_owned());
        assert_eq!(executed(&state), expected);
    }
}

/// 수동 커밋이면 트랜잭션을 열어 두고, 이미 열린 트랜잭션에서는 저장점 안에서 넣는다.
#[tokio::test]
async fn open_transactions_stay_open() {
    let (session, mut events, state) = connected_in(SqlDialect::MySql, CommitMode::Manual).await;
    let plan = plan(SqlDialect::MySql);
    let (on, off) = strict(&plan);
    for (line, expected) in [
        (
            1,
            vec!["BEGIN".to_owned(), on.clone(), insert("1"), off.clone()],
        ),
        (
            2,
            vec![
                "SAVEPOINT dadb_edit".to_owned(),
                on.clone(),
                insert("2"),
                off.clone(),
                "RELEASE SAVEPOINT dadb_edit".to_owned(),
            ],
        ),
    ] {
        let before = executed(&state).len();
        let (job, batches) = job(&plan);
        batches.send(batch(&plan, line, line..=line)).await.unwrap();
        batches.send(FeedStep::End).await.unwrap();
        session.handle().import(IMPORT, job);
        let result = imported(&mut events).await.1.unwrap();
        assert_eq!(result.outcome, SaveOutcome::InTransaction);
        assert_eq!(executed_after(&state, before), expected);
        assert_eq!(session.transaction(), TransactionStatus::InTransaction);
    }
}

/// 서버가 거절한 행을 찾아 그 줄을 알리고 모두 되돌린다.
#[tokio::test]
async fn refused_row_is_found_and_everything_is_undone() {
    for dialect in [SqlDialect::Postgres, SqlDialect::MySql] {
        let (session, mut events, state) = connected_in(dialect, CommitMode::Auto).await;
        let after = match dialect {
            SqlDialect::Postgres => TransactionStatus::Failed,
            _ => TransactionStatus::InTransaction,
        };
        *state.refused_insert.lock().unwrap() = Some(("(17)".into(), after));
        let plan = plan(dialect);
        let (job, batches) = job(&plan);
        batches.send(batch(&plan, 2, 1..=10)).await.unwrap();
        batches.send(batch(&plan, 12, 11..=30)).await.unwrap();
        batches.send(FeedStep::End).await.unwrap();
        session.handle().import(IMPORT, job);

        let (progress, result) = imported(&mut events).await;
        assert_eq!(progress, [10]);
        let error = result.unwrap_err();
        // 17은 1이 2번째 줄인 파일의 18번째 줄이다.
        assert!(
            matches!(
                error.failure,
                ImportFailure::Rows {
                    lines: (18, 18),
                    ..
                }
            ),
            "{error:?}"
        );
        assert!(matches!(error.undo, Undo::RolledBack), "{error:?}");
        assert_eq!(session.transaction(), TransactionStatus::Idle);
        let executed = executed(&state);
        let undone = executed.iter().rposition(|sql| sql == "ROLLBACK").unwrap();
        assert_eq!(executed[undone + 1..], Vec::from_iter(plan.after()));
        assert!(!executed.contains(&"COMMIT".to_owned()), "{executed:?}");
        // 틀린 행 앞은 다시 넣어 보고, 마지막에는 그 행만 넣어 까닭을 듣는다.
        assert!(executed.contains(&insert("17")), "{executed:?}");
    }
}

/// 서버가 트랜잭션까지 버렸으면 다시 넣어 보지 않는다. 트랜잭션 밖이라 바로 커밋되기 때문이다. 줄의 범위를 알린다.
#[tokio::test]
async fn lost_transaction_gives_a_range_of_lines() {
    let (session, mut events, state) = connected_in(SqlDialect::SqlServer, CommitMode::Auto).await;
    *state.refused_insert.lock().unwrap() = Some(("(3)".into(), TransactionStatus::Idle));
    let plan = plan(SqlDialect::SqlServer);
    let (job, batches) = job(&plan);
    batches.send(batch(&plan, 1, 1..=4)).await.unwrap();
    session.handle().import(IMPORT, job);

    let error = imported(&mut events).await.1.unwrap_err();
    assert!(
        matches!(error.failure, ImportFailure::Rows { lines: (1, 4), .. }),
        "{error:?}"
    );
    assert!(matches!(error.undo, Undo::RolledBack), "{error:?}");
    assert_eq!(
        executed_after(&state, 1),
        [insert("1,2,3,4")],
        "실패한 문장 뒤로 보내지 않는다"
    );
}

/// 파일을 읽다 실패하면 앞에 넣은 것을 되돌린다. 열린 트랜잭션에서는 가져온 것만 되돌린다.
#[tokio::test]
async fn file_error_undoes_only_the_import() {
    let (session, mut events, state) = connected_in(SqlDialect::MySql, CommitMode::Auto).await;
    begin(&session, &mut events).await;
    let plan = plan(SqlDialect::MySql);
    let (job, batches) = job(&plan);
    batches.send(batch(&plan, 1, 1..=1)).await.unwrap();
    batches
        .send(FeedStep::Failed(FeedError::File(FileError::Changed)))
        .await
        .unwrap();
    session.handle().import(IMPORT, job);

    let error = imported(&mut events).await.1.unwrap_err();
    assert!(
        matches!(
            error.failure,
            ImportFailure::Feed(FeedError::File(FileError::Changed))
        ),
        "{error:?}"
    );
    assert!(matches!(error.undo, Undo::ToSavepoint), "{error:?}");
    let (on, off) = strict(&plan);
    assert_eq!(
        executed_after(&state, 1),
        [
            "SAVEPOINT dadb_edit".to_owned(),
            on,
            insert("1"),
            "ROLLBACK TO SAVEPOINT dadb_edit".to_owned(),
            "RELEASE SAVEPOINT dadb_edit".to_owned(),
            off,
        ]
    );
    assert_eq!(session.transaction(), TransactionStatus::InTransaction);
}

/// 읽는 스레드가 끝을 알리지 않고 사라지면 일부만 넣은 것이라 커밋하지 않는다.
#[tokio::test]
async fn closed_channel_is_not_the_end_of_file() {
    let (session, mut events, state) = connected_in(SqlDialect::MySql, CommitMode::Auto).await;
    let plan = plan(SqlDialect::MySql);
    let (job, batches) = job(&plan);
    batches.send(batch(&plan, 1, 1..=1)).await.unwrap();
    drop(batches);
    session.handle().import(IMPORT, job);

    let error = imported(&mut events).await.1.unwrap_err();
    assert!(
        matches!(error.failure, ImportFailure::Feed(FeedError::Stopped)),
        "{error:?}"
    );
    let (on, off) = strict(&plan);
    assert_eq!(
        executed(&state),
        [
            "BEGIN".to_owned(),
            on,
            insert("1"),
            "ROLLBACK".to_owned(),
            off
        ]
    );
}

/// 서버가 넣는 중에도, 파일을 기다리는 중에도 취소하면 되돌린다.
#[tokio::test]
async fn cancel_undoes_the_import() {
    // 문장이 실행되는 중
    let (session, mut events, state) = connected_in(SqlDialect::MySql, CommitMode::Auto).await;
    state
        .write_results
        .lock()
        .unwrap()
        .extend([FakeWrite::Rows(Some(1)), FakeWrite::Wait]);
    let plan = plan(SqlDialect::MySql);
    let (first, batches) = job(&plan);
    batches.send(batch(&plan, 1, 1..=1)).await.unwrap();
    batches.send(batch(&plan, 2, 2..=2)).await.unwrap();
    session.handle().import(IMPORT, first);
    wait_for(|| executed(&state).len() == 4).await;
    session.handle().cancel(IMPORT);
    let error = imported(&mut events).await.1.unwrap_err();
    assert!(
        matches!(error.failure, ImportFailure::Cancelled) && matches!(error.undo, Undo::RolledBack),
        "{error:?}"
    );

    // 파일의 다음 묶음을 기다리는 중
    let (session, mut events, state) = connected_in(SqlDialect::MySql, CommitMode::Auto).await;
    let (second, batches) = job(&plan);
    session.handle().import(IMPORT, second);
    wait_for(|| executed(&state).len() == 2).await;
    session.handle().cancel(IMPORT);
    let error = imported(&mut events).await.1.unwrap_err();
    assert!(
        matches!(error.failure, ImportFailure::Cancelled) && matches!(error.undo, Undo::RolledBack),
        "{error:?}"
    );
    let (on, off) = strict(&plan);
    assert_eq!(
        executed(&state),
        ["BEGIN".to_owned(), on, "ROLLBACK".to_owned(), off]
    );
    assert!(batches.is_closed(), "읽는 쪽도 멈춘다");
}

/// SQL Server의 자동 번호 열에 값을 넣겠다고 알린 것은, 끝나거나 실패하면 되돌린다.
#[tokio::test]
async fn identity_insert_is_turned_off_again() {
    let (session, mut events, state) = connected_in(SqlDialect::SqlServer, CommitMode::Auto).await;
    let plan = ImportPlan {
        identity: IdentityValues::FromFile,
        ..plan(SqlDialect::SqlServer)
    };
    let (first, batches) = job(&plan);
    batches.send(batch(&plan, 1, 1..=1)).await.unwrap();
    batches.send(FeedStep::End).await.unwrap();
    session.handle().import(IMPORT, first);
    imported(&mut events).await.1.unwrap();
    let on = "SET IDENTITY_INSERT s.t ON".to_owned();
    let off = "SET IDENTITY_INSERT s.t OFF".to_owned();
    assert_eq!(
        executed_after(&state, 1),
        [on.clone(), insert("1"), off.clone(), "COMMIT".to_owned()]
    );

    let before = executed(&state).len();
    let (second, batches) = job(&plan);
    batches
        .send(FeedStep::Failed(FeedError::File(FileError::Changed)))
        .await
        .unwrap();
    session.handle().import(IMPORT, second);
    imported(&mut events).await.1.unwrap_err();
    assert_eq!(
        executed_after(&state, before + 1),
        [on, "ROLLBACK".to_owned(), off]
    );
}

/// 트리거가 걸러 낸 행이 있으면 보낸 행과 넣은 행이 다르다.
#[tokio::test]
async fn server_count_is_reported_apart() {
    let (session, mut events, state) = connected_in(SqlDialect::MySql, CommitMode::Auto).await;
    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Rows(Some(2)));
    let plan = plan(SqlDialect::MySql);
    let (job, batches) = job(&plan);
    batches.send(batch(&plan, 1, 1..=3)).await.unwrap();
    batches.send(FeedStep::End).await.unwrap();
    session.handle().import(IMPORT, job);
    let done = imported(&mut events).await.1.unwrap();
    assert_eq!((done.rows, done.inserted), (3, Some(2)));
}

/// 트랜잭션이 없는 DB(ClickHouse, #185)는 감싸지 않고 묶음만 보낸다. 실패하면 다시 넣어 보지 않고, 앞 묶음의 행이 남았는지를
/// 알린다.
#[tokio::test]
async fn database_without_transactions_sends_only_the_rows() {
    let plan = plan(SqlDialect::ClickHouse);
    let run = async |parts: Vec<FeedStep>, refused: Option<&str>| {
        let (session, mut events, state) =
            connected_in(SqlDialect::ClickHouse, CommitMode::Auto).await;
        *state.refused_insert.lock().unwrap() =
            refused.map(|row| (row.into(), TransactionStatus::Idle));
        let (job, batches) = job(&plan);
        for part in parts {
            batches.send(part).await.unwrap();
        }
        session.handle().import(IMPORT, job);
        let result = imported(&mut events).await.1;
        (result, executed(&state))
    };

    let steps = || vec![batch(&plan, 1, 1..=2), batch(&plan, 3, 3..=4)];
    let whole = steps().into_iter().chain([FeedStep::End]).collect();
    let (result, sent) = run(whole, None).await;
    assert_eq!(
        result.unwrap(),
        Imported {
            outcome: SaveOutcome::Committed,
            rows: 4,
            inserted: Some(4)
        }
    );
    assert_eq!(sent, [insert("1,2"), insert("3,4")]);

    for (refused, sent, kept) in [
        ("(3)", vec![insert("1,2"), insert("3,4")], true),
        ("(1)", vec![insert("1,2")], false),
    ] {
        let (result, executed) = run(steps(), Some(refused)).await;
        assert_eq!(executed, sent);
        let error = result.unwrap_err();
        assert!(
            matches!(error.failure, ImportFailure::Rows { lines: (first, last), .. } if last == first + 1),
            "{error:?}"
        );
        assert_eq!(matches!(error.undo, Undo::NoTransaction), kept, "{error:?}");
        assert_eq!(matches!(error.undo, Undo::Nothing), !kept, "{error:?}");
    }
}
