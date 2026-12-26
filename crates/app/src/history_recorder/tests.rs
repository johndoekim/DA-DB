//! 실행 기록 상태 기계 테스트.

use std::sync::Arc;
use std::time::Duration;

use dadb_config::{ConnectionId, HistoryEntry, HistoryResult};
use dadb_core::{
    CommandOutcome, QueryError, ResultChunk, ServerError, SqlDialect, TransactionStatus, Value,
    find_parameters, split_statements,
};

use super::{HIDDEN_ERROR, HistoryRecorder, MAX_RECORDED_STATEMENTS, RunInfo};
use crate::cell_edit::SaveSql;
use crate::live::LiveKey;
use crate::run_guard::CloseHow;
use crate::run_text::RunText;
use crate::session::{
    EarlierResult, FinishKind, RunId, SaveError, SaveFailure, SaveOutcome, Saved, SessionEvent,
    Undo,
};

const KEY: LiveKey = LiveKey::Saved(ConnectionId(7));
const RUN: RunId = RunId(1);

fn info(run: RunId) -> RunInfo {
    RunInfo {
        run,
        connection: "로컬 PG".into(),
        connection_id: Some(ConnectionId(7)),
        dialect: SqlDialect::Postgres,
    }
}

fn sqls(statements: &[&str]) -> Vec<String> {
    statements.iter().map(|s| (*s).to_owned()).collect()
}

/// `statements`를 차례로 보내는 실행의 글.
fn run_text(statements: &[&str]) -> RunText {
    let mut source = String::new();
    let ranges = statements
        .iter()
        .map(|sql| {
            let start = source.len();
            source.push_str(sql);
            let range = start..source.len();
            source.push_str(";\n");
            range
        })
        .collect();
    RunText::new(source, ranges)
}

/// 셀 편집 저장 문장(#71). 모두 영향받은 행이 1이어야 하는 문장이다.
fn save_sqls(statements: &[&str]) -> Vec<SaveSql> {
    sqls(statements).into_iter().map(SaveSql::one_row).collect()
}

/// `KEY` 연결에서 `RUN` 실행을 시작한다.
fn started(statements: &[&str]) -> HistoryRecorder {
    let mut recorder = HistoryRecorder::default();
    recorder.start(KEY, info(RUN), &run_text(statements));
    recorder
}

fn statement_of(run: RunId, index: usize, count: usize) -> SessionEvent {
    SessionEvent::Statement {
        run,
        index,
        count,
        transaction: TransactionStatus::Idle,
    }
}

fn statement(index: usize, count: usize) -> SessionEvent {
    statement_of(RUN, index, count)
}

fn chunk_of(run: RunId, rows: usize) -> SessionEvent {
    SessionEvent::Chunk {
        run,
        chunk: ResultChunk::new(1, vec![Value::Int(1); rows]).unwrap(),
        fully_read: false,
    }
}

fn columns_of(run: RunId) -> SessionEvent {
    SessionEvent::Columns {
        run,
        columns: Arc::from(Vec::new()),
    }
}

fn failed(error: QueryError) -> SessionEvent {
    SessionEvent::Failed { run: RUN, error }
}

fn earlier(index: usize, rows: usize, truncated: bool) -> SessionEvent {
    SessionEvent::Earlier {
        run: RUN,
        index,
        part: 0,
        result: EarlierResult::Rows {
            columns: Arc::from(Vec::new()),
            chunk: Some(ResultChunk::new(1, vec![Value::Int(1); rows]).unwrap()),
            truncated,
        },
    }
}

fn server_error(message: &str) -> QueryError {
    QueryError::Server(ServerError {
        sqlstate: "42000".into(),
        message: message.into(),
        detail: None,
        hint: None,
        position: None,
        native_code: Some(1064),
    })
}

/// 이벤트들을 차례로 넣고 나온 기록을 모은다. 시각은 이벤트 순서다.
fn feed(recorder: &mut HistoryRecorder, events: &[SessionEvent]) -> Vec<HistoryEntry> {
    events
        .iter()
        .enumerate()
        .filter_map(|(at, event)| recorder.on_event(KEY, event, i64::try_from(at).unwrap()))
        .collect()
}

fn results(entries: &[HistoryEntry]) -> Vec<(&str, HistoryResult)> {
    entries
        .iter()
        .map(|entry| (entry.sql.as_str(), entry.result.clone()))
        .collect()
}

fn rows(rows: u64, more: bool) -> HistoryResult {
    HistoryResult::Rows { rows, more }
}

#[test]
fn command_records_rows_affected_and_time() {
    let mut recorder = started(&["UPDATE t SET a = 1"]);

    let entries = feed(
        &mut recorder,
        &[
            statement(0, 1),
            SessionEvent::Timing {
                run: RUN,
                elapsed: Duration::from_millis(35),
            },
            SessionEvent::Command {
                run: RUN,
                rows_affected: Some(3),
                outcome: CommandOutcome::Done,
            },
        ],
    );

    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.result, HistoryResult::Command { rows: Some(3) });
    assert_eq!(entry.elapsed_ms, Some(35));
    assert_eq!(entry.at_ms, 0);
    assert_eq!(entry.connection, "로컬 PG");
    assert_eq!(entry.connection_id, Some(ConnectionId(7)));
}

#[test]
fn rows_record_received_count_and_whether_more_remained() {
    for (end, more) in [
        (SessionEvent::End { run: RUN }, false),
        (SessionEvent::Closed { run: RUN }, true),
        (
            SessionEvent::IdleClosed {
                run: RUN,
                how: CloseHow::Cancel,
            },
            true,
        ),
    ] {
        let mut recorder = started(&["SELECT * FROM t"]);

        let entries = feed(
            &mut recorder,
            &[
                statement(0, 1),
                columns_of(RUN),
                chunk_of(RUN, 1000),
                chunk_of(RUN, 500),
                end,
            ],
        );

        assert_eq!(results(&entries), [("SELECT * FROM t", rows(1500, more))]);
    }
}

#[test]
fn failure_and_cancel() {
    let mut recorder = started(&["SELECT x"]);
    let lost = feed(
        &mut recorder,
        &[
            statement(0, 1),
            failed(QueryError::ConnectionLost("끊김".into())),
        ],
    );
    assert!(
        matches!(&lost[0].result, HistoryResult::Failed { message } if message.starts_with("연결이 \
            끊겼습니다"))
    );

    let mut recorder = started(&["SELECT pg_sleep(10)"]);
    let cancelled = feed(
        &mut recorder,
        &[statement(0, 1), failed(QueryError::Cancelled)],
    );
    assert_eq!(cancelled[0].result, HistoryResult::Cancelled { rows: 0 });
}

/// 여러 문장: 문장마다 남기고, 앞 결과는 첫 묶음까지, 실패한 문장 뒤는 남기지 않는다.
#[test]
fn script_records_each_executed_statement() {
    let mut recorder = started(&[
        "INSERT INTO t VALUES (1)",
        "SELECT * FROM t",
        "SELECT x",
        "DELETE FROM t",
    ]);

    let entries = feed(
        &mut recorder,
        &[
            statement(0, 4),
            statement(1, 4),
            earlier(1, 1000, true),
            statement(2, 4),
            failed(QueryError::Unexpected("x".into())),
        ],
    );

    assert_eq!(
        results(&entries),
        [
            (
                "INSERT INTO t VALUES (1)",
                HistoryResult::Command { rows: None }
            ),
            ("SELECT * FROM t", rows(1000, true)),
            (
                "SELECT x",
                HistoryResult::Failed {
                    message: "드라이버가 처리하지 못한 SQL입니다".into()
                }
            ),
        ]
    );
    // 실행이 끝나 늦은 이벤트는 남기지 않는다.
    assert_eq!(recorder.on_event(KEY, &statement(3, 4), 9), None);
}

/// 앞 문장의 남은 행을 받아 버리다 실패하면 그 문장의 실패로 남는다(최종 검토).
#[test]
fn failure_while_discarding_earlier_rows_is_recorded() {
    let mut recorder = started(&["SELECT 1 / (100 - n) FROM big", "SELECT 2"]);

    let entries = feed(
        &mut recorder,
        &[
            statement(0, 2),
            earlier(0, 1000, true),
            failed(server_error("division by zero")),
        ],
    );

    assert_eq!(
        results(&entries),
        [(
            "SELECT 1 / (100 - n) FROM big",
            HistoryResult::Failed {
                message: "division by zero (SQLSTATE 42000, 오류 1064)".into()
            }
        )]
    );
}

/// 같은 연결에서 새 실행이 시작돼도 앞 실행은 자기 끝 이벤트로 끝난다(최종 검토).
#[test]
fn new_run_does_not_end_earlier_run() {
    let mut recorder = started(&["SELECT * FROM big"]);
    feed(
        &mut recorder,
        &[statement(0, 1), columns_of(RUN), chunk_of(RUN, 1000)],
    );

    let next = RunId(2);
    assert_eq!(
        recorder.start(KEY, info(next), &run_text(&["SELECT 1"])),
        Vec::<HistoryEntry>::new()
    );
    // 앞 실행이 끝까지 받고 끝났다. 새 실행이 끊지 않았다.
    let first = feed(
        &mut recorder,
        &[chunk_of(RUN, 20), SessionEvent::End { run: RUN }],
    );
    let second = feed(
        &mut recorder,
        &[
            statement_of(next, 0, 1),
            columns_of(next),
            chunk_of(next, 1),
            SessionEvent::End { run: next },
        ],
    );

    assert_eq!(results(&first), [("SELECT * FROM big", rows(1020, false))]);
    assert_eq!(results(&second), [("SELECT 1", rows(1, false))]);
}

/// 끝 이벤트를 잃어도 상태가 쌓이지 않는다. 너무 많으면 가장 오래된 실행을 받은 만큼으로 끝낸다.
#[test]
fn open_runs_per_connection_are_capped() {
    let mut recorder = HistoryRecorder::default();
    let mut ended = Vec::new();
    for run in 1..=5 {
        let run = RunId(run);
        ended.extend(recorder.start(KEY, info(run), &run_text(&[&format!("SELECT {}", run.0)])));
        recorder.on_event(KEY, &statement_of(run, 0, 1), 0);
    }

    assert_eq!(
        results(&ended),
        [("SELECT 1", HistoryResult::Cancelled { rows: 0 })]
    );
    // 다른 연결은 세지 않는다.
    let other = LiveKey::Probe(0);
    assert_eq!(
        recorder.start(other, info(RunId(9)), &run_text(&["SELECT 9"])),
        Vec::<HistoryEntry>::new()
    );
    assert_eq!(recorder.abandon_all().len(), 4, "열린 문장이 있는 실행");
}

/// 세션을 버리면 실행 중인 문장은 취소, 결과를 받던 문장은 받은 만큼으로 끝낸다. 그 연결의 실행 모두다.
#[test]
fn abandoned_session_ends_pending_statements() {
    let mut recorder = started(&["SELECT * FROM t"]);
    feed(
        &mut recorder,
        &[statement(0, 1), columns_of(RUN), chunk_of(RUN, 10)],
    );
    let next = RunId(2);
    recorder.start(KEY, info(next), &run_text(&["UPDATE t SET a = 1"]));
    recorder.on_event(KEY, &statement_of(next, 0, 1), 0);
    let other = LiveKey::Probe(0);
    recorder.start(other, info(RunId(3)), &run_text(&["SELECT 3"]));
    recorder.on_event(other, &statement_of(RunId(3), 0, 1), 0);

    assert_eq!(
        results(&recorder.abandon(KEY)),
        [
            ("SELECT * FROM t", rows(10, true)),
            ("UPDATE t SET a = 1", HistoryResult::Cancelled { rows: 0 }),
        ]
    );
    assert_eq!(recorder.abandon(KEY), Vec::<HistoryEntry>::new());
    assert_eq!(
        results(&recorder.abandon_all()),
        [("SELECT 3", HistoryResult::Cancelled { rows: 0 })]
    );
}

/// 실행되지 않은 실행(줄 서 있다 취소됨)은 남기지 않는다.
#[test]
fn never_started_run_is_not_recorded() {
    let mut recorder = started(&["SELECT 1"]);

    let entries = feed(&mut recorder, &[failed(QueryError::Cancelled)]);

    assert_eq!(entries, Vec::<HistoryEntry>::new());
    assert_eq!(recorder.abandon(KEY), Vec::<HistoryEntry>::new());
}

/// 다른 실행의 이벤트와 다른 연결은 보지 않는다.
#[test]
fn other_runs_and_connections_are_ignored() {
    let mut recorder = started(&["SELECT 1"]);

    assert_eq!(
        recorder.on_event(LiveKey::Probe(0), &statement(0, 1), 0),
        None
    );
    assert_eq!(
        recorder.on_event(KEY, &statement_of(RunId(9), 0, 1), 0),
        None
    );
    assert_eq!(
        recorder.abandon(KEY),
        Vec::<HistoryEntry>::new(),
        "문장을 시작하지 않았다"
    );
}

/// 비밀값을 가리고, 한도를 넘는 글은 자른다.
#[test]
fn sql_is_masked_and_clipped() {
    let long = format!("SELECT '{}'", "가".repeat(30_000));
    let mut recorder = started(&["ALTER ROLE r PASSWORD 's3cr3t'", &long]);

    let entries = feed(
        &mut recorder,
        &[
            statement(0, 2),
            statement(1, 2),
            SessionEvent::Command {
                run: RUN,
                rows_affected: None,
                outcome: CommandOutcome::Done,
            },
        ],
    );

    assert_eq!(entries[0].sql, "ALTER ROLE r PASSWORD '***'");
    assert!(entries[1].truncated);
    assert!(entries[1].sql.len() <= dadb_config::MAX_SQL_BYTES);
}

/// 값을 가린 문장은 실패 문구를 남기지 않는다. 서버 문구가 SQL을 되풀이한다(MySQL 1064, 최종 검토).
#[test]
fn masked_statement_keeps_only_error_codes() {
    let mut recorder = HistoryRecorder::default();
    let mysql = RunInfo {
        dialect: SqlDialect::MySql,
        ..info(RUN)
    };
    recorder.start(
        KEY,
        mysql,
        &run_text(&["GRANT ALL ON *.* TO 'u'@'%' IDENTIFIED BY 's3cr3t'"]),
    );

    let entries = feed(
        &mut recorder,
        &[
            statement(0, 1),
            failed(server_error(
                "You have an error in your SQL syntax; check the manual near \
                 'IDENTIFIED BY 's3cr3t'' at line 1",
            )),
        ],
    );

    let message = format!("{HIDDEN_ERROR} (SQLSTATE 42000, 오류 1064)");
    assert_eq!(
        results(&entries),
        [(
            "GRANT ALL ON *.* TO '***'@'***' IDENTIFIED BY '***'",
            HistoryResult::Failed { message }
        )]
    );
    assert!(!format!("{entries:?}").contains("s3cr3t"));
}

/// 롤백으로 끝난 커밋은 커밋됐다고 남기지 않는다(최종 검토).
#[test]
fn commit_rolled_back_is_recorded_as_such() {
    let mut recorder = started(&["INSERT INTO t VALUES (1)", "COMMIT", "SELECT 1"]);

    let entries = feed(
        &mut recorder,
        &[
            statement(0, 3),
            statement(1, 3),
            SessionEvent::Command {
                run: RUN,
                rows_affected: None,
                outcome: CommandOutcome::CommitRolledBack,
            },
        ],
    );

    assert_eq!(
        results(&entries),
        [
            (
                "INSERT INTO t VALUES (1)",
                HistoryResult::Command { rows: None }
            ),
            ("COMMIT", HistoryResult::CommitRolledBack),
        ]
    );
}

/// 커밋·롤백 단추도 남는다. 보낸 시각은 누른 때다(최종 검토).
#[test]
fn finish_buttons_are_recorded() {
    let cases = [
        (
            FinishKind::Commit,
            Ok(CommandOutcome::Done),
            HistoryResult::Command { rows: None },
        ),
        (
            FinishKind::Commit,
            Ok(CommandOutcome::CommitRolledBack),
            HistoryResult::CommitRolledBack,
        ),
        (
            FinishKind::Rollback,
            Err(QueryError::Cancelled),
            HistoryResult::Cancelled { rows: 0 },
        ),
    ];
    for (kind, result, expected) in cases {
        let mut recorder = HistoryRecorder::default();
        recorder.start_command(KEY, info(RUN), kind.sql(), 42);

        let entry = recorder.on_event(
            KEY,
            &SessionEvent::Finished {
                run: RUN,
                kind,
                result,
            },
            99,
        );

        let entry = entry.unwrap();
        assert_eq!((entry.sql.as_str(), &entry.result), (kind.sql(), &expected));
        assert_eq!(entry.at_ms, 42);
    }
}

/// 비밀번호 이름의 매개변수(#165)에 넣은 값은 문장에도 실패 문구에도 남지 않는다. 다른 문장은 값을 넣은 그대로 남는다.
#[test]
fn parameter_secrets_are_not_recorded() {
    let sql = "UPDATE t SET a = :a; UPDATE users SET hash = f(:password) WHERE id = :a";
    let ranges = split_statements(sql, SqlDialect::Postgres);
    let values = ["1".to_owned(), "'s3cr3t'".to_owned()];
    let bound = find_parameters(sql, &ranges, SqlDialect::Postgres)
        .bind(sql, &ranges, &values, SqlDialect::Postgres)
        .unwrap();
    let text = RunText::new(sql.to_owned(), ranges).with_values(bound);
    let mut recorder = HistoryRecorder::default();
    recorder.start(KEY, info(RUN), &text);

    let entries = feed(
        &mut recorder,
        &[
            statement(0, 2),
            statement(1, 2),
            failed(server_error("invalid value: s3cr3t")),
        ],
    );

    let sqls: Vec<&str> = entries.iter().map(|entry| entry.sql.as_str()).collect();
    assert_eq!(
        sqls,
        [
            "UPDATE t SET a = 1",
            "UPDATE users SET hash = f(:password) WHERE id = 1"
        ]
    );
    assert!(!format!("{entries:?}").contains("s3cr3t"), "{entries:?}");
}

/// 큰 스크립트는 앞 문장들만 글을 남기고, 그 뒤에서 끝나면 요약 한 줄을 남긴다(최종 검토).
#[test]
fn big_script_records_first_statements_and_where_it_ended() {
    let count = MAX_RECORDED_STATEMENTS + 500;
    let statements: Vec<String> = (0..count)
        .map(|n| format!("INSERT INTO t VALUES ({n})"))
        .collect();
    let statements: Vec<&str> = statements.iter().map(String::as_str).collect();
    let mut recorder = started(&statements);

    let mut events: Vec<SessionEvent> = (0..1200).map(|index| statement(index, count)).collect();
    events.push(failed(server_error("duplicate key")));
    let entries = feed(&mut recorder, &events);

    assert_eq!(entries.len(), MAX_RECORDED_STATEMENTS + 1);
    assert_eq!(entries[999].sql, "INSERT INTO t VALUES (999)");
    let last = &entries[MAX_RECORDED_STATEMENTS];
    assert!(
        last.sql
            .starts_with("-- 문장 1500개 중 1200번째에서 끝났습니다"),
        "{}",
        last.sql
    );
    // 글을 모르는 문장이라 실패 문구도 남기지 않는다.
    assert_eq!(
        last.result,
        HistoryResult::Failed {
            message: format!("{HIDDEN_ERROR} (SQLSTATE 42000, 오류 1064)")
        }
    );
}

fn saved(result: Result<SaveOutcome, SaveError>) -> SessionEvent {
    SessionEvent::Saved {
        run: RUN,
        result: result
            .map(|outcome| Saved {
                outcome,
                rows: Vec::new(),
            })
            .map_err(Box::new),
    }
}

fn save_error(failure: SaveFailure, undo: Undo) -> SaveError {
    SaveError { failure, undo }
}

/// 셀 편집 저장(#71)은 문장들을 이은 글 하나로 남고, 성공이면 저장한 건수가 영향받은 행이다.
#[test]
fn save_is_one_entry_with_saved_count() {
    let mut recorder = HistoryRecorder::default();
    recorder.start_save(
        KEY,
        info(RUN),
        &save_sqls(&[
            "UPDATE t SET a = 1 WHERE id = 1",
            "DELETE FROM t WHERE id = 2",
        ]),
        42,
    );

    let entries = feed(&mut recorder, &[saved(Ok(SaveOutcome::Committed))]);

    assert_eq!(
        results(&entries),
        [(
            "UPDATE t SET a = 1 WHERE id = 1;\nDELETE FROM t WHERE id = 2;",
            HistoryResult::Command { rows: Some(2) }
        )]
    );
    assert_eq!(entries[0].at_ms, 42);
    assert!(!recorder.has_open_statement());
}

/// 실패한 저장은 알림 줄과 같은 문구로, 취소와 롤백으로 끝난 커밋은 그대로 남는다.
#[test]
fn save_failures_are_recorded() {
    let cases = [
        (
            save_error(SaveFailure::Cancelled, Undo::RolledBack),
            HistoryResult::Cancelled { rows: 0 },
        ),
        (
            save_error(SaveFailure::CommitRolledBack, Undo::Nothing),
            HistoryResult::CommitRolledBack,
        ),
        (
            save_error(
                SaveFailure::RowsAffected {
                    index: 0,
                    rows: Some(0),
                },
                Undo::RolledBack,
            ),
            HistoryResult::Failed {
                message: "1번째 문장이 0개 행을 바꿨습니다(1개여야 합니다). 그 행이 바뀌었거나 \
                     삭제됐을 수 있습니다. 저장하지 않고 되돌렸습니다"
                    .into(),
            },
        ),
    ];
    for (error, expected) in cases {
        let mut recorder = HistoryRecorder::default();
        recorder.start_save(
            KEY,
            info(RUN),
            &save_sqls(&["UPDATE t SET a = 1 WHERE id = 1"]),
            0,
        );

        let entries = feed(&mut recorder, &[saved(Err(error))]);

        assert_eq!(
            results(&entries),
            [("UPDATE t SET a = 1 WHERE id = 1;", expected)]
        );
    }
}

/// 값을 가린 저장은 서버 문구 대신 에러 코드만 남긴다. 서버 문구가 SQL을 되풀이할 수 있다.
#[test]
fn masked_save_keeps_only_error_codes() {
    let mut recorder = HistoryRecorder::default();
    recorder.start_save(
        KEY,
        info(RUN),
        &save_sqls(&["UPDATE users SET password = 's3cr3t' WHERE id = 1"]),
        0,
    );
    let error = save_error(
        SaveFailure::Statement {
            index: 0,
            error: server_error("near 's3cr3t'"),
        },
        Undo::RolledBack,
    );

    let entries = feed(&mut recorder, &[saved(Err(error))]);

    assert_eq!(
        results(&entries),
        [(
            "UPDATE users SET password = '***' WHERE id = 1;",
            HistoryResult::Failed {
                message: format!("{HIDDEN_ERROR} (SQLSTATE 42000, 오류 1064)")
            }
        )]
    );
    assert!(!format!("{entries:?}").contains("s3cr3t"));
}

/// 문장 하나가 결과를 여럿 내면(#76) 기록의 행 수는 그 합이다.
#[test]
fn several_results_of_one_statement_add_up() {
    let mut recorder = started(&["call a()", "call b()"]);
    let entries = feed(
        &mut recorder,
        &[
            statement(0, 2),
            earlier(0, 3, true),
            earlier(0, 4, false),
            statement(1, 2),
            columns_of(RUN),
            chunk_of(RUN, 2),
            SessionEvent::ResultEnd { run: RUN },
            columns_of(RUN),
            chunk_of(RUN, 5),
            SessionEvent::End { run: RUN },
        ],
    );
    assert_eq!(
        results(&entries),
        [("call a()", rows(7, true)), ("call b()", rows(7, false))]
    );
}

/// 탭 상한을 넘어 세션이 건너뛴 결과의 행은 세지 못한다. 더 있었다고 남긴다.
#[test]
fn skipped_results_are_recorded_as_more() {
    let mut recorder = started(&["call a()"]);
    let entries = feed(
        &mut recorder,
        &[
            statement(0, 1),
            columns_of(RUN),
            chunk_of(RUN, 2),
            SessionEvent::ResultEnd { run: RUN },
            SessionEvent::Earlier {
                run: RUN,
                index: 0,
                part: 1,
                result: EarlierResult::Dropped { count: 9 },
            },
            columns_of(RUN),
            chunk_of(RUN, 5),
            SessionEvent::End { run: RUN },
        ],
    );
    assert_eq!(results(&entries), [("call a()", rows(7, true))]);
}
