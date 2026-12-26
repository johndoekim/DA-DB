//! 세션 이벤트에서 실행의 시작과 끝을 가려 사건으로 만든다. 결과 묶음이 올 때는 행 수만 세고 남기지 않는다.

use std::collections::VecDeque;
use std::time::Duration;

use dadb_core::CommandOutcome;

use super::ErrorKind;
use super::event::{Event, RunEnd};
use crate::session::{EarlierResult, FinishKind, ReadOutError, RunId, SessionEvent};

/// 끝나지 않은 실행을 드는 수. 세션을 버리면 끝 이벤트가 오지 않아, 넘치면 오래된 것부터 잊는다.
const MAX_OPEN_RUNS: usize = 16;

/// 끝나지 않은 실행들.
#[derive(Debug, Default)]
pub struct RunLog {
    open: VecDeque<Progress>,
}

#[derive(Debug, Clone, Copy)]
struct Progress {
    run: RunId,
    /// 지금 문장의 번호(0부터).
    statement: usize,
    /// 지금까지 받은 행 수.
    rows: u64,
    elapsed: Option<Duration>,
}

impl Progress {
    fn new(run: RunId) -> Self {
        Self {
            run,
            statement: 0,
            rows: 0,
            elapsed: None,
        }
    }
}

impl RunLog {
    /// `connection`번째 연결의 세션 이벤트 하나를 받는다. 남길 것이 있으면 돌려준다.
    pub fn on_event(&mut self, connection: u64, event: &SessionEvent) -> Option<Event> {
        let run = event.run();
        match event {
            SessionEvent::Statement { index, count, .. } => {
                if *index > 0 {
                    if let Some(progress) = self.progress(run) {
                        progress.statement = *index;
                    }
                    return None;
                }
                if self.open.len() == MAX_OPEN_RUNS {
                    self.open.pop_front();
                }
                self.open.push_back(Progress::new(run));
                Some(Event::RunStarted {
                    run: run.0,
                    connection,
                    statements: *count,
                })
            }
            SessionEvent::Chunk { chunk, .. }
            | SessionEvent::Earlier {
                result:
                    EarlierResult::Rows {
                        chunk: Some(chunk), ..
                    },
                ..
            } => {
                self.add_rows(run, chunk.row_count());
                None
            }
            SessionEvent::Timing { elapsed, .. } => {
                if let Some(progress) = self.progress(run) {
                    progress.elapsed = Some(*elapsed);
                }
                None
            }
            SessionEvent::End { .. } => Some(self.ended(run, RunEnd::Rows)),
            SessionEvent::Closed { .. } => Some(self.ended(run, RunEnd::Partial)),
            SessionEvent::IdleClosed { .. } => Some(self.ended(run, RunEnd::IdleClosed)),
            SessionEvent::Command { outcome, .. } => {
                Some(self.ended(run, command_end(*outcome, RunEnd::Command)))
            }
            SessionEvent::Finished { kind, result, .. } => Some(match result {
                Ok(outcome) => {
                    let done = match kind {
                        FinishKind::Commit => RunEnd::Commit,
                        FinishKind::Rollback => RunEnd::Rollback,
                    };
                    self.ended(run, command_end(*outcome, done))
                }
                Err(error) => self.failed(run, ErrorKind::of_query(error)),
            }),
            SessionEvent::Saved { result, .. } => Some(match result {
                Ok(_) => self.ended(run, RunEnd::EditsSaved),
                Err(error) => self.failed(run, ErrorKind::of_edit_save(&error.failure)),
            }),
            SessionEvent::Imported { result, .. } => Some(match result {
                Ok(_) => self.ended(run, RunEnd::FileImported),
                Err(error) => self.failed(run, ErrorKind::of_import(&error.failure)),
            }),
            SessionEvent::Altered { result, .. } => Some(match result {
                Ok(_) => self.ended(run, RunEnd::Altered),
                Err(error) => self.failed(run, ErrorKind::of_alter(&error.failure)),
            }),
            SessionEvent::ReadOut { result, .. } => Some(match result {
                Ok(_) | Err(ReadOutError::Given { .. }) => self.ended(run, RunEnd::ReadOut),
                Err(ReadOutError::Query(error)) => self.failed(run, ErrorKind::of_query(error)),
            }),
            SessionEvent::Failed { error, .. } => {
                Some(self.failed(run, ErrorKind::of_query(error)))
            }
            SessionEvent::Columns { .. }
            | SessionEvent::ResultEnd { .. }
            | SessionEvent::Queued { .. }
            | SessionEvent::Earlier { .. }
            | SessionEvent::CommitModeSet { .. }
            | SessionEvent::Importing { .. }
            | SessionEvent::CancelNotice { .. }
            | SessionEvent::Messages { .. } => None,
        }
    }

    fn progress(&mut self, run: RunId) -> Option<&mut Progress> {
        self.open.iter_mut().find(|progress| progress.run == run)
    }

    fn add_rows(&mut self, run: RunId, rows: usize) {
        if let Some(progress) = self.progress(run) {
            progress.rows += rows as u64;
        }
    }

    /// 실행을 잊고 모은 것을 돌려준다. 문장 없이 끝난 일(커밋 단추 등)이면 빈 값이다.
    fn take(&mut self, run: RunId) -> Progress {
        self.open
            .iter()
            .position(|progress| progress.run == run)
            .and_then(|at| self.open.remove(at))
            .unwrap_or_else(|| Progress::new(run))
    }

    fn ended(&mut self, run: RunId, end: RunEnd) -> Event {
        let progress = self.take(run);
        Event::RunEnded {
            run: run.0,
            end,
            rows: progress.rows,
            elapsed: progress.elapsed,
        }
    }

    fn failed(&mut self, run: RunId, error: ErrorKind) -> Event {
        let progress = self.take(run);
        Event::RunFailed {
            run: run.0,
            statement: progress.statement + 1,
            error,
        }
    }
}

/// 커밋 문장이 뜻대로 끝나지 않았으면 그것을, 아니면 `done`을 남긴다.
fn command_end(outcome: CommandOutcome, done: RunEnd) -> RunEnd {
    match outcome {
        CommandOutcome::Done => done,
        CommandOutcome::CommitRolledBack => RunEnd::CommitRolledBack,
        CommandOutcome::CommitLeftOpen => RunEnd::CommitLeftOpen,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use dadb_core::{CommandOutcome, QueryError, TransactionStatus};

    use super::{MAX_OPEN_RUNS, RunLog};
    use crate::session::{RunId, SessionEvent};

    fn statement(run: u64, index: usize, count: usize) -> SessionEvent {
        SessionEvent::Statement {
            run: RunId(run),
            index,
            count,
            transaction: TransactionStatus::Idle,
        }
    }

    fn lines(log: &mut RunLog, events: &[SessionEvent]) -> Vec<String> {
        events
            .iter()
            .filter_map(|event| log.on_event(2, event))
            .map(|event| event.to_string())
            .collect()
    }

    /// 문장이 여럿이어도 시작과 끝 두 줄이다.
    #[test]
    fn run_leaves_start_and_end() {
        let run = RunId(7);
        let mut log = RunLog::default();
        assert_eq!(
            lines(
                &mut log,
                &[
                    statement(7, 0, 3),
                    statement(7, 1, 3),
                    statement(7, 2, 3),
                    SessionEvent::Timing {
                        run,
                        elapsed: Duration::from_millis(12),
                    },
                    SessionEvent::Command {
                        run,
                        rows_affected: Some(5),
                        outcome: CommandOutcome::Done,
                    },
                ],
            ),
            [
                "run started run=7 connection=2 statements=3",
                "run ended run=7 end=command rows=0 ms=12",
            ]
        );
        assert!(log.open.is_empty());
    }

    /// 몇 번째 문장에서 실패했는지 남는다. 줄 서 있다 취소된 실행처럼 시작하지 않은 실행도 끝은 남는다.
    #[test]
    fn failure_tells_statement() {
        let failed = |run| SessionEvent::Failed {
            run: RunId(run),
            error: QueryError::Cancelled,
        };
        let mut log = RunLog::default();
        assert_eq!(
            lines(
                &mut log,
                &[statement(1, 0, 2), statement(1, 1, 2), failed(1), failed(2)],
            ),
            [
                "run started run=1 connection=2 statements=2",
                "run failed run=1 statement=2 error=cancelled",
                "run failed run=2 statement=1 error=cancelled",
            ]
        );
    }

    /// 끝 이벤트가 오지 않은 실행(연결을 끊음)이 쌓이지 않는다.
    #[test]
    fn abandoned_runs_do_not_pile_up() {
        let mut log = RunLog::default();
        for run in 0..100 {
            log.on_event(1, &statement(run, 0, 1));
        }
        assert_eq!(log.open.len(), MAX_OPEN_RUNS);
    }
}
