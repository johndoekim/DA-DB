//! 실행 기록 상태 기계(#64). 세션 이벤트로 문장마다 결과를 정해 기록을 만든다. I/O가 없는 순수 코드다.
//!
//! 연결마다 지금 실행 하나를 든다(세션은 실행을 차례로 한다). 문장의 결과가 정해지면 그 문장의 기록을 하나 만든다.
//! - 마지막이 아닌 문장: 다음 문장의 `Statement`(성공), `Earlier`(결과 행, 첫 묶음까지), `Command`(롤백으로 끝난
//!   커밋, 실행이 멈춘다), `Failed`(실패·취소, 실행이 멈춘다).
//! - 마지막 문장: `Command`, `End`(끝까지 받음), `Closed`·`IdleClosed`(받은 만큼, 남은 행 있음), `Failed`.
//! - 결과를 다 받기 전에 같은 연결의 새 실행이 시작되거나 세션을 버리면 받은 만큼으로 끝낸다.
//!
//! 실행되지 않은 문장(앞 문장에서 멈춤, 줄 서 있다 취소된 실행)은 남기지 않는다. 글은 비밀값을 가리고
//! ([`mask_secrets`]) [`dadb_config::MAX_SQL_BYTES`]까지 자른다.

use std::collections::HashMap;

use dadb_config::{ConnectionId, HistoryEntry, HistoryResult};
use dadb_core::{QueryError, SqlDialect, mask_secrets};

use crate::live::LiveKey;
use crate::query_state::query_error_text;
use crate::session::{EarlierResult, RunId, SessionEvent};

/// 기록할 실행 하나.
#[derive(Debug, Clone)]
pub struct RunStart {
    pub run: RunId,
    /// 보낸 문장들의 글(순서대로).
    pub statements: Vec<String>,
    /// 연결 이름.
    pub connection: String,
    /// 저장된 연결의 id. 측정 모드 연결은 없다.
    pub connection_id: Option<ConnectionId>,
    /// 비밀값을 가릴 때 쓰는 방언.
    pub dialect: SqlDialect,
}

/// 연결마다 지금 실행의 기록 상태.
#[derive(Debug, Default)]
pub struct HistoryRecorder {
    runs: HashMap<LiveKey, RunState>,
}

#[derive(Debug)]
struct RunState {
    start: RunStart,
    /// 보냈지만 결과가 아직 정해지지 않은 문장.
    current: Option<Pending>,
}

#[derive(Debug, Clone, Copy)]
struct Pending {
    index: usize,
    at_ms: i64,
    /// 받은 행 수.
    rows: u64,
    /// 열 있는 결과가 열렸다.
    columns: bool,
    elapsed_ms: Option<u64>,
}

impl HistoryRecorder {
    /// `key` 연결의 새 실행을 시작한다. 그 연결의 앞 실행이 끝나지 않았으면 받은 만큼으로 끝내 그 기록을 돌려준다.
    pub fn start(&mut self, key: LiveKey, start: RunStart) -> Vec<HistoryEntry> {
        let ended = self.abandon(key);
        self.runs.insert(
            key,
            RunState {
                start,
                current: None,
            },
        );
        ended
    }

    /// `key` 연결의 세션을 버렸다(끊기, 다시 연결, 연결 끊김, 창 닫기). 결과가 정해지지 않은 문장을 받은 만큼으로
    /// 끝낸다: 결과를 받던 중이면 남은 행이 있는 결과, 첫 응답 전이면 취소다.
    pub fn abandon(&mut self, key: LiveKey) -> Vec<HistoryEntry> {
        let Some(mut state) = self.runs.remove(&key) else {
            return Vec::new();
        };
        let Some(pending) = state.current.take() else {
            return Vec::new();
        };
        let result = if pending.columns {
            HistoryResult::Rows {
                rows: pending.rows,
                more: true,
            }
        } else {
            HistoryResult::Cancelled { rows: 0 }
        };
        state.entry(pending, result).into_iter().collect()
    }

    /// 세션 이벤트 하나를 받는다. `now_ms`는 지금 시각(유닉스 밀리초)으로, 문장을 보낸 시각에 쓴다. 결과가 정해진
    /// 문장들의 기록을 돌려준다.
    pub fn on_event(
        &mut self,
        key: LiveKey,
        event: &SessionEvent,
        now_ms: i64,
    ) -> Vec<HistoryEntry> {
        let Some(state) = self.runs.get_mut(&key) else {
            return Vec::new();
        };
        if state.start.run != event.run() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut run_ended = false;
        match event {
            SessionEvent::Statement { index, .. } => {
                // 앞 문장이 결과 없이 남아 있으면 성공으로 끝났다(열 없는 문장).
                if let Some(previous) = state.current.take() {
                    out.extend(state.entry(previous, quiet_success(previous)));
                }
                state.current = Some(Pending {
                    index: *index,
                    at_ms: now_ms,
                    rows: 0,
                    columns: false,
                    elapsed_ms: None,
                });
            }
            SessionEvent::Timing { elapsed, .. } => {
                if let Some(pending) = &mut state.current {
                    pending.elapsed_ms =
                        Some(u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX));
                }
            }
            SessionEvent::Columns { .. } => {
                if let Some(pending) = &mut state.current {
                    pending.columns = true;
                }
            }
            SessionEvent::Chunk { chunk, .. } => {
                if let Some(pending) = &mut state.current {
                    pending.rows += chunk.row_count() as u64;
                }
            }
            SessionEvent::End { .. } => {
                out.extend(state.finish(|pending| HistoryResult::Rows {
                    rows: pending.rows,
                    more: false,
                }));
                run_ended = true;
            }
            SessionEvent::Closed { .. } | SessionEvent::IdleClosed { .. } => {
                out.extend(state.finish(|pending| HistoryResult::Rows {
                    rows: pending.rows,
                    more: true,
                }));
                run_ended = true;
            }
            SessionEvent::Command { rows_affected, .. } => {
                let rows = *rows_affected;
                out.extend(state.finish(|_| HistoryResult::Command { rows }));
                // 마지막 문장이거나, 롤백으로 끝난 커밋에서 실행이 멈췄다.
                run_ended = true;
            }
            SessionEvent::Failed { error, .. } => {
                out.extend(state.finish(|pending| match error {
                    QueryError::Cancelled => HistoryResult::Cancelled { rows: pending.rows },
                    error => HistoryResult::Failed {
                        message: HistoryEntry::clip_error(&query_error_text(error)),
                    },
                }));
                run_ended = true;
            }
            SessionEvent::Earlier { index, result, .. } => {
                if state.current.is_some_and(|pending| pending.index == *index) {
                    let result = match result {
                        EarlierResult::Rows {
                            chunk, truncated, ..
                        } => HistoryResult::Rows {
                            rows: chunk.as_ref().map_or(0, |chunk| chunk.row_count() as u64),
                            more: *truncated,
                        },
                        EarlierResult::Dropped => HistoryResult::Rows {
                            rows: 0,
                            more: true,
                        },
                    };
                    out.extend(state.finish(|_| result));
                }
            }
            SessionEvent::Queued { .. }
            | SessionEvent::CommitModeSet { .. }
            | SessionEvent::Finished { .. } => {}
        }
        if run_ended {
            self.runs.remove(&key);
        }
        out
    }
}

/// 결과 없이 다음 문장으로 넘어간 문장의 결과. 열 없는 문장이면 영향받은 행 수를 모른다(세션은 마지막이 아닌
/// 문장의 행 수를 보내지 않는다).
fn quiet_success(pending: Pending) -> HistoryResult {
    if pending.columns {
        HistoryResult::Rows {
            rows: pending.rows,
            more: false,
        }
    } else {
        HistoryResult::Command { rows: None }
    }
}

impl RunState {
    /// 지금 문장을 `result`로 끝낸 기록. 지금 문장이 없으면 없다.
    fn finish(&mut self, result: impl FnOnce(Pending) -> HistoryResult) -> Option<HistoryEntry> {
        let pending = self.current.take()?;
        let result = result(pending);
        self.entry(pending, result)
    }

    /// 문장 하나의 기록. 비밀값을 가리고 자른다.
    fn entry(&self, pending: Pending, result: HistoryResult) -> Option<HistoryEntry> {
        let sql = self.start.statements.get(pending.index)?;
        let (sql, truncated) = HistoryEntry::clip_sql(&mask_secrets(sql, self.start.dialect));
        Some(HistoryEntry {
            at_ms: pending.at_ms,
            connection: self.start.connection.clone(),
            connection_id: self.start.connection_id,
            sql,
            truncated,
            result,
            elapsed_ms: pending.elapsed_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use dadb_config::{ConnectionId, HistoryEntry, HistoryResult};
    use dadb_core::{
        CommandOutcome, QueryError, ResultChunk, SqlDialect, TransactionStatus, Value,
    };

    use super::{HistoryRecorder, RunStart};
    use crate::live::LiveKey;
    use crate::run_guard::CloseHow;
    use crate::session::{EarlierResult, RunId, SessionEvent};

    const KEY: LiveKey = LiveKey::Saved(ConnectionId(7));
    const RUN: RunId = RunId(1);

    fn start(statements: &[&str]) -> RunStart {
        RunStart {
            run: RUN,
            statements: statements.iter().map(|s| (*s).to_owned()).collect(),
            connection: "로컬 PG".into(),
            connection_id: Some(ConnectionId(7)),
            dialect: SqlDialect::Postgres,
        }
    }

    fn statement(index: usize, count: usize) -> SessionEvent {
        SessionEvent::Statement {
            run: RUN,
            index,
            count,
            transaction: TransactionStatus::Idle,
        }
    }

    fn chunk(rows: usize) -> SessionEvent {
        SessionEvent::Chunk {
            run: RUN,
            chunk: ResultChunk::new(1, vec![Value::Int(1); rows]).unwrap(),
        }
    }

    fn columns() -> SessionEvent {
        SessionEvent::Columns {
            run: RUN,
            columns: Arc::from(Vec::new()),
        }
    }

    /// 이벤트들을 차례로 넣고 나온 기록을 모은다. 시각은 이벤트 순서다.
    fn feed(recorder: &mut HistoryRecorder, events: &[SessionEvent]) -> Vec<HistoryEntry> {
        events
            .iter()
            .enumerate()
            .flat_map(|(at, event)| recorder.on_event(KEY, event, i64::try_from(at).unwrap()))
            .collect()
    }

    fn results(entries: &[HistoryEntry]) -> Vec<(&str, HistoryResult)> {
        entries
            .iter()
            .map(|entry| (entry.sql.as_str(), entry.result.clone()))
            .collect()
    }

    #[test]
    fn command_records_rows_affected_and_time() {
        let mut recorder = HistoryRecorder::default();
        recorder.start(KEY, start(&["UPDATE t SET a = 1"]));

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
            let mut recorder = HistoryRecorder::default();
            recorder.start(KEY, start(&["SELECT * FROM t"]));

            let entries = feed(
                &mut recorder,
                &[statement(0, 1), columns(), chunk(1000), chunk(500), end],
            );

            assert_eq!(
                results(&entries),
                [("SELECT * FROM t", HistoryResult::Rows { rows: 1500, more })]
            );
        }
    }

    #[test]
    fn failure_and_cancel() {
        let mut recorder = HistoryRecorder::default();
        recorder.start(KEY, start(&["SELECT x"]));
        let failed = feed(
            &mut recorder,
            &[
                statement(0, 1),
                SessionEvent::Failed {
                    run: RUN,
                    error: QueryError::ConnectionLost("끊김".into()),
                },
            ],
        );
        assert!(
            matches!(&failed[0].result, HistoryResult::Failed { message } if message.starts_with("연결이 끊겼습니다"))
        );

        recorder.start(KEY, start(&["SELECT pg_sleep(10)"]));
        let cancelled = feed(
            &mut recorder,
            &[
                statement(0, 1),
                SessionEvent::Failed {
                    run: RUN,
                    error: QueryError::Cancelled,
                },
            ],
        );
        assert_eq!(cancelled[0].result, HistoryResult::Cancelled { rows: 0 });
    }

    /// 여러 문장: 문장마다 남기고, 앞 결과는 첫 묶음까지, 실패한 문장 뒤는 남기지 않는다.
    #[test]
    fn script_records_each_executed_statement() {
        let mut recorder = HistoryRecorder::default();
        recorder.start(
            KEY,
            start(&[
                "INSERT INTO t VALUES (1)",
                "SELECT * FROM t",
                "SELECT x",
                "DELETE FROM t",
            ]),
        );

        let entries = feed(
            &mut recorder,
            &[
                statement(0, 4),
                statement(1, 4),
                SessionEvent::Earlier {
                    run: RUN,
                    index: 1,
                    result: EarlierResult::Rows {
                        columns: Arc::from(Vec::new()),
                        chunk: Some(ResultChunk::new(1, vec![Value::Int(1); 1000]).unwrap()),
                        truncated: true,
                    },
                },
                statement(2, 4),
                SessionEvent::Failed {
                    run: RUN,
                    error: QueryError::Unexpected("x".into()),
                },
            ],
        );

        assert_eq!(
            results(&entries)
                .into_iter()
                .map(|(sql, result)| (sql, std::mem::discriminant(&result)))
                .collect::<Vec<_>>(),
            [
                (
                    "INSERT INTO t VALUES (1)",
                    std::mem::discriminant(&HistoryResult::Command { rows: None })
                ),
                (
                    "SELECT * FROM t",
                    std::mem::discriminant(&HistoryResult::Rows {
                        rows: 0,
                        more: false
                    })
                ),
                (
                    "SELECT x",
                    std::mem::discriminant(&HistoryResult::Failed {
                        message: String::new()
                    })
                ),
            ]
        );
        assert_eq!(entries[0].result, HistoryResult::Command { rows: None });
        assert_eq!(
            entries[1].result,
            HistoryResult::Rows {
                rows: 1000,
                more: true
            }
        );
        // 실행이 끝나 늦은 이벤트는 남기지 않는다.
        assert_eq!(
            recorder.on_event(KEY, &statement(3, 4), 9),
            Vec::<HistoryEntry>::new()
        );
    }

    /// 결과를 다 받기 전에 같은 연결의 새 실행이 시작되면 받은 만큼으로 끝낸다. 그 실행의 늦은 이벤트는 남기지 않는다.
    #[test]
    fn new_run_ends_open_result() {
        let mut recorder = HistoryRecorder::default();
        recorder.start(KEY, start(&["SELECT * FROM big"]));
        feed(&mut recorder, &[statement(0, 1), columns(), chunk(1000)]);

        let ended = recorder.start(
            KEY,
            RunStart {
                run: RunId(2),
                ..start(&["SELECT 1"])
            },
        );

        assert_eq!(
            results(&ended),
            [(
                "SELECT * FROM big",
                HistoryResult::Rows {
                    rows: 1000,
                    more: true
                }
            )]
        );
        assert_eq!(
            recorder.on_event(KEY, &SessionEvent::Closed { run: RUN }, 5),
            Vec::<HistoryEntry>::new()
        );
    }

    /// 세션을 버리면 실행 중인 문장은 취소, 결과를 받던 문장은 받은 만큼으로 끝낸다.
    #[test]
    fn abandoned_session_ends_pending_statement() {
        let mut recorder = HistoryRecorder::default();
        recorder.start(KEY, start(&["UPDATE t SET a = 1"]));
        feed(&mut recorder, &[statement(0, 1)]);
        assert_eq!(
            results(&recorder.abandon(KEY)),
            [("UPDATE t SET a = 1", HistoryResult::Cancelled { rows: 0 })]
        );
        assert_eq!(recorder.abandon(KEY), Vec::<HistoryEntry>::new());

        recorder.start(KEY, start(&["SELECT * FROM t"]));
        feed(&mut recorder, &[statement(0, 1), columns(), chunk(10)]);
        assert_eq!(
            results(&recorder.abandon(KEY)),
            [(
                "SELECT * FROM t",
                HistoryResult::Rows {
                    rows: 10,
                    more: true
                }
            )]
        );
    }

    /// 실행되지 않은 실행(줄 서 있다 취소됨)은 남기지 않는다.
    #[test]
    fn never_started_run_is_not_recorded() {
        let mut recorder = HistoryRecorder::default();
        recorder.start(KEY, start(&["SELECT 1"]));

        let entries = feed(
            &mut recorder,
            &[SessionEvent::Failed {
                run: RUN,
                error: QueryError::Cancelled,
            }],
        );

        assert_eq!(entries, Vec::<HistoryEntry>::new());
        assert_eq!(recorder.abandon(KEY), Vec::<HistoryEntry>::new());
    }

    /// 다른 실행의 이벤트와 다른 연결은 보지 않는다.
    #[test]
    fn other_runs_and_connections_are_ignored() {
        let mut recorder = HistoryRecorder::default();
        recorder.start(KEY, start(&["SELECT 1"]));

        assert_eq!(
            recorder.on_event(LiveKey::Probe(0), &statement(0, 1), 0),
            Vec::<HistoryEntry>::new()
        );
        let other = SessionEvent::Statement {
            run: RunId(9),
            index: 0,
            count: 1,
            transaction: TransactionStatus::Idle,
        };
        assert_eq!(
            recorder.on_event(KEY, &other, 0),
            Vec::<HistoryEntry>::new()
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
        let mut recorder = HistoryRecorder::default();
        let long = format!("SELECT '{}'", "가".repeat(30_000));
        recorder.start(KEY, start(&["ALTER ROLE r PASSWORD 's3cr3t'", &long]));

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
}
