//! 실행 기록 상태 기계(#64). 세션 이벤트로 문장마다 결과를 정해 기록을 만든다. I/O가 없는 순수 코드다.
//!
//! 실행마다 상태를 든다(연결과 실행 번호로 찾는다). 세션은 실행마다 끝 이벤트(`End`, `Closed`, `Failed` 등)를 늘
//! 보내므로, 같은 연결에서 새 실행이 시작돼도 앞 실행은 자기 이벤트로 끝난다(최종 검토). 세션을 버리면(끊기, 다시
//! 연결, 연결 끊김, 창 닫기, 앱 끝내기) 그 연결의 실행을 받은 만큼으로 끝낸다. 끝 이벤트를 잃어도 상태가 쌓이지 않게
//! 연결마다 [`MAX_OPEN_RUNS`]개까지만 들고, 넘으면 가장 오래된 실행을 받은 만큼으로 끝낸다.
//!
//! 문장의 결과가 정해지면 그 문장의 기록을 하나 만든다.
//! - 마지막이 아닌 문장: 다음 문장의 `Statement`(성공. 열 있는 결과면 `Earlier`로 받은 첫 묶음의 행 수),
//!   `Command`(롤백으로 끝난 커밋, 실행이 멈춘다), `Failed`(실패·취소, 실행이 멈춘다). 앞 결과의 남은 행을 받아
//!   버리다 실패해도 그 문장의 실패로 남는다.
//! - 마지막 문장: `Command`, `End`(끝까지 받음), `Closed`·`IdleClosed`(받은 만큼, 남은 행 있음), `Failed`.
//! - 커밋·롤백 단추: `Finished`.
//! - 셀 편집 저장(#71): 문장들을 이은 글 하나로 남기고 `Saved`로 정한다. 성공은 저장한 건수를 영향받은 행으로 남긴다.
//!
//! 실행되지 않은 문장(앞 문장에서 멈춤, 줄 서 있다 취소된 실행)은 남기지 않는다. 글은 비밀값을 가리고
//! ([`mask_secrets`]) [`dadb_config::MAX_SQL_BYTES`]까지 자른다. 값을 가린 문장은 실패 문구를 남기지 않는다. 서버
//! 문구가 SQL을 되풀이하기 때문이다(MySQL 1064의 `near '…'`).
//!
//! 실행 하나에서 글을 남기는 문장은 앞 [`MAX_RECORDED_STATEMENTS`]개다. 큰 SQL 파일 하나가 기록 전체를 밀어내지
//! 않게 한다. 그 뒤 문장에서 실행이 끝나면 어디서 어떻게 끝났는지를 요약 한 줄로 남긴다.

use dadb_config::{ConnectionId, HistoryEntry, HistoryResult};
use dadb_core::{CommandOutcome, QueryError, SqlDialect, Text, mask_secrets, tr_format};

use crate::alter_dialog::failed_text;
use crate::cell_edit::SaveSql;
use crate::cell_edit::save_script;
use crate::live::LiveKey;
use crate::query_state::{query_error_text, save_text};
use crate::run_text::RunText;
use crate::session::{
    AlterError, AlterFailure, EarlierResult, ImportError, ImportFailure, Imported, ReadOutError,
    RunId, SaveError, SaveFailure, SaveOutcome, Saved, SessionEvent,
};

/// 실행 하나에서 글을 남기는 문장 수.
pub const MAX_RECORDED_STATEMENTS: usize = 1_000;
/// 연결마다 드는 끝나지 않은 실행 수.
const MAX_OPEN_RUNS: usize = 4;
/// 값을 가린 문장의 실패 문구 대신 남기는 글. 서버 에러면 뒤에 SQLSTATE와 에러 번호를 붙인다.
pub const HIDDEN_ERROR: Text = Text::new(
    "비밀값을 가린 문장이라 실패 문구는 남기지 않았습니다",
    "The error text was not saved because the statement contains masked secrets",
);

/// 기록할 실행의 번호와 연결.
#[derive(Debug, Clone)]
pub struct RunInfo {
    pub run: RunId,
    /// 연결 이름.
    pub connection: String,
    /// 저장된 연결의 id. 측정 모드 연결은 없다.
    pub connection_id: Option<ConnectionId>,
    /// 비밀값을 가릴 때 쓰는 방언.
    pub dialect: SqlDialect,
}

/// 끝나지 않은 실행들의 기록 상태.
#[derive(Debug, Default)]
pub struct HistoryRecorder {
    /// 시작한 순서다. 연결마다 [`MAX_OPEN_RUNS`]개까지라 짧다.
    runs: Vec<(LiveKey, RunState)>,
}

#[derive(Debug)]
struct RunState {
    info: RunInfo,
    /// 앞 [`MAX_RECORDED_STATEMENTS`]개 문장의 남길 글.
    statements: Vec<Prepared>,
    /// 실행의 문장 수. 셀 편집 저장이면 저장하는 변경 건수다(글은 이어 하나로 남긴다).
    count: usize,
    /// 보냈지만 결과가 아직 정해지지 않은 문장.
    current: Option<Pending>,
}

/// 남길 문장 글. 실행을 시작할 때 가리고 잘라 둔다(실행 동안 원문 사본을 들지 않는다).
#[derive(Debug)]
struct Prepared {
    sql: String,
    truncated: bool,
    /// 가린 값이 있다.
    masked: bool,
}

impl Prepared {
    fn new(sql: &str, dialect: SqlDialect) -> Self {
        let masked = mask_secrets(sql, dialect);
        let (sql, truncated) = HistoryEntry::clip_sql(&masked);
        Self {
            sql,
            truncated,
            masked: matches!(masked, std::borrow::Cow::Owned(_)),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Pending {
    index: usize,
    at_ms: i64,
    /// 받은 행 수.
    rows: u64,
    /// 열 있는 결과가 열렸다.
    columns: bool,
    /// 받지 않은 행이 남았다(앞 문장의 결과를 첫 묶음까지만 받았다).
    more: bool,
    elapsed_ms: Option<u64>,
}

impl Pending {
    fn new(index: usize, at_ms: i64) -> Self {
        Self {
            index,
            at_ms,
            rows: 0,
            columns: false,
            more: false,
            elapsed_ms: None,
        }
    }
}

/// 문장의 결과가 정해진 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Settled {
    /// 다음 문장으로 넘어갔다.
    MovedOn,
    /// 실행이 그 문장에서 끝났다.
    RunEnded,
}

/// 실패 문구를 얼마나 남기는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ErrorText {
    Full,
    /// 값을 가렸거나 글을 모르는 문장: 문구 대신 [`HIDDEN_ERROR`]와 에러 코드만 남긴다.
    CodesOnly,
}

/// 이벤트를 받은 뒤 실행의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    Running,
    Ended,
}

impl HistoryRecorder {
    /// `key` 연결에서 `text`의 문장들을 차례로 보내는 실행을 시작한다. 그 연결의 끝나지 않은 실행이 너무 많으면 가장
    /// 오래된 것을 받은 만큼으로 끝내 그 기록을 돌려준다.
    pub fn start(&mut self, key: LiveKey, info: RunInfo, text: &RunText) -> Vec<HistoryEntry> {
        let prepared = text
            .statements()
            .take(MAX_RECORDED_STATEMENTS)
            .enumerate()
            .map(|(index, sql)| match text.recorded(index) {
                // 넣은 값이 비밀번호다(#165). 실패 문구에도 그 값이 있을 수 있다.
                Some(recorded) => Prepared {
                    masked: true,
                    ..Prepared::new(recorded, info.dialect)
                },
                None => Prepared::new(sql, info.dialect),
            })
            .collect();
        let count = text.ranges().len();
        self.push(key, RunState::new(info, prepared, count, None))
    }

    /// 커밋·롤백 단추처럼 문장 하나를 곧바로 보내는 일을 시작한다(#63). 결과는 `Finished`로 온다. `now_ms`는 보낸
    /// 시각이다.
    pub fn start_command(
        &mut self,
        key: LiveKey,
        info: RunInfo,
        sql: &str,
        now_ms: i64,
    ) -> Vec<HistoryEntry> {
        let prepared = vec![Prepared::new(sql, info.dialect)];
        let current = Some(Pending::new(0, now_ms));
        self.push(key, RunState::new(info, prepared, 1, current))
    }

    /// 셀 편집 저장을 시작한다(#71). `statements`를 이은 글 하나로 남기고, 결과는 `Saved`로 온다. `now_ms`는 보낸
    /// 시각이다.
    pub fn start_save(
        &mut self,
        key: LiveKey,
        info: RunInfo,
        statements: &[SaveSql],
        now_ms: i64,
    ) -> Vec<HistoryEntry> {
        let prepared = vec![Prepared::new(&save_script(statements), info.dialect)];
        let current = Some(Pending::new(0, now_ms));
        self.push(
            key,
            RunState::new(info, prepared, statements.len(), current),
        )
    }

    /// 파일 가져오기(#169)나 DB 간 복사(#170)의 한쪽, 구조 바꾸기(#172)를 시작한다. `sql`은 넣는 쪽이면 값을 뺀 글이고, 나머지는
    /// 실행하는 문장이다. 결과는 `Imported`, `ReadOut`, `Altered`로 온다.
    pub fn start_transfer(
        &mut self,
        key: LiveKey,
        info: RunInfo,
        sql: &str,
        now_ms: i64,
    ) -> Vec<HistoryEntry> {
        let prepared = vec![Prepared::new(sql, info.dialect)];
        let current = Some(Pending::new(0, now_ms));
        self.push(key, RunState::new(info, prepared, 1, current))
    }

    fn push(&mut self, key: LiveKey, state: RunState) -> Vec<HistoryEntry> {
        let open = self.runs.iter().filter(|(open, _)| *open == key).count();
        let mut ended = Vec::new();
        if open >= MAX_OPEN_RUNS
            && let Some(oldest) = self.runs.iter().position(|(open, _)| *open == key)
        {
            ended.extend(self.runs.remove(oldest).1.abandon());
        }
        self.runs.push((key, state));
        ended
    }

    /// `key` 연결의 세션을 버렸다(끊기, 다시 연결, 연결 끊김). 결과가 정해지지 않은 문장을 받은 만큼으로 끝낸다:
    /// 결과를 받던 중이면 남은 행이 있는 결과, 첫 응답 전이면 취소다.
    pub fn abandon(&mut self, key: LiveKey) -> Vec<HistoryEntry> {
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.runs)
            .into_iter()
            .partition(|(open, _)| *open == key);
        self.runs = kept;
        gone.into_iter()
            .filter_map(|(_, state)| state.abandon())
            .collect()
    }

    /// 결과가 정해지지 않은 문장이 있는지. 창을 바로 닫으면 기록을 쓰기 전에 앱이 끝날 수 있어, 있으면 쓰기를
    /// 기다리며 닫는다.
    pub fn has_open_statement(&self) -> bool {
        self.runs.iter().any(|(_, state)| state.current.is_some())
    }

    /// 모든 연결의 세션을 버린다(창 닫기, 앱 끝내기). [`Self::abandon`]과 같다.
    pub fn abandon_all(&mut self) -> Vec<HistoryEntry> {
        std::mem::take(&mut self.runs)
            .into_iter()
            .filter_map(|(_, state)| state.abandon())
            .collect()
    }

    /// 세션 이벤트 하나를 받는다. `now_ms`는 지금 시각(유닉스 밀리초)으로, 문장을 보낸 시각에 쓴다. 결과가 정해진
    /// 문장의 기록을 돌려준다.
    pub fn on_event(
        &mut self,
        key: LiveKey,
        event: &SessionEvent,
        now_ms: i64,
    ) -> Option<HistoryEntry> {
        let run = event.run();
        let at = self
            .runs
            .iter()
            .position(|(open, state)| *open == key && state.info.run == run)?;
        let (entry, after) = self.runs[at].1.on_event(event, now_ms);
        if after == After::Ended {
            self.runs.remove(at);
        }
        entry
    }
}

impl RunState {
    fn new(
        info: RunInfo,
        statements: Vec<Prepared>,
        count: usize,
        current: Option<Pending>,
    ) -> Self {
        Self {
            info,
            statements,
            count,
            current,
        }
    }

    fn on_event(&mut self, event: &SessionEvent, now_ms: i64) -> (Option<HistoryEntry>, After) {
        let ended = match event {
            SessionEvent::Statement { index, .. } => {
                // 앞 문장이 남아 있으면 성공으로 끝났다.
                let previous = self.current.replace(Pending::new(*index, now_ms));
                let entry = previous.and_then(|previous| {
                    self.entry(previous, quiet_success(previous), Settled::MovedOn)
                });
                return (entry, After::Running);
            }
            SessionEvent::Timing { elapsed, .. } => {
                if let Some(pending) = &mut self.current {
                    pending.elapsed_ms =
                        Some(u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX));
                }
                return (None, After::Running);
            }
            SessionEvent::Columns { .. } => {
                if let Some(pending) = &mut self.current {
                    pending.columns = true;
                }
                return (None, After::Running);
            }
            SessionEvent::Chunk { chunk, .. } => {
                if let Some(pending) = &mut self.current {
                    pending.rows += chunk.row_count() as u64;
                }
                return (None, After::Running);
            }
            SessionEvent::Earlier { index, result, .. } => {
                // 남은 행을 받아 버리다 실패할 수 있어 여기서 끝내지 않는다. 다음 `Statement`나 `Failed`가 정한다. 결과가
                // 여럿이면 행 수를 더한다(#76).
                if let Some(pending) = &mut self.current
                    && pending.index == *index
                {
                    pending.columns = true;
                    match result {
                        EarlierResult::Rows {
                            chunk, truncated, ..
                        } => {
                            pending.rows +=
                                chunk.as_ref().map_or(0, |chunk| chunk.row_count() as u64);
                            pending.more |= *truncated;
                        }
                        EarlierResult::Dropped { .. } => pending.more = true,
                    }
                }
                return (None, After::Running);
            }
            SessionEvent::ResultEnd { .. }
            | SessionEvent::Queued { .. }
            | SessionEvent::CommitModeSet { .. }
            | SessionEvent::Importing { .. }
            | SessionEvent::CancelNotice { .. }
            | SessionEvent::Messages { .. } => {
                return (None, After::Running);
            }
            SessionEvent::Saved { result, .. } => {
                let count = self.count;
                self.finish(|_, text| saved(result, count, text))
            }
            SessionEvent::Imported { result, .. } => self.finish(|_, _| imported(result)),
            SessionEvent::Altered { result, .. } => self.finish(|_, text| altered(result, text)),
            SessionEvent::ReadOut { result, .. } => self.finish(|_, text| match result {
                Ok(rows) => HistoryResult::Rows {
                    rows: *rows,
                    more: false,
                },
                Err(ReadOutError::Given { rows }) => HistoryResult::Rows {
                    rows: *rows,
                    more: true,
                },
                Err(ReadOutError::Query(error)) => failure(error, 0, text),
            }),
            // 탭 상한을 넘어 보지 못한 결과가 있으면 행이 더 있었다.
            SessionEvent::End { .. } => self.finish(|pending, _| HistoryResult::Rows {
                rows: pending.rows,
                more: pending.more,
            }),
            SessionEvent::Closed { .. } | SessionEvent::IdleClosed { .. } => {
                self.finish(|pending, _| HistoryResult::Rows {
                    rows: pending.rows,
                    more: true,
                })
            }
            // 마지막 문장이거나, 롤백으로 끝난 커밋에서 실행이 멈췄다.
            SessionEvent::Command {
                rows_affected,
                outcome,
                ..
            } => self.finish(|_, _| command_result(*rows_affected, *outcome)),
            SessionEvent::Failed { error, .. } => {
                self.finish(|pending, text| failure(error, pending.rows, text))
            }
            SessionEvent::Finished { result, .. } => self.finish(|_, text| match result {
                Ok(outcome) => command_result(None, *outcome),
                Err(error) => failure(error, 0, text),
            }),
        };
        (ended, After::Ended)
    }

    /// 지금 문장을 `result`로 끝낸 기록. 실행이 그 문장에서 끝났다. 지금 문장이 없으면 없다.
    fn finish(
        &mut self,
        result: impl FnOnce(Pending, ErrorText) -> HistoryResult,
    ) -> Option<HistoryEntry> {
        let pending = self.current.take()?;
        let text = match self.statements.get(pending.index) {
            Some(prepared) if !prepared.masked => ErrorText::Full,
            _ => ErrorText::CodesOnly,
        };
        let result = result(pending, text);
        self.entry(pending, result, Settled::RunEnded)
    }

    /// 세션을 버렸다. 결과가 정해지지 않은 문장을 받은 만큼으로 끝낸다.
    fn abandon(mut self) -> Option<HistoryEntry> {
        self.finish(|pending, _| {
            if pending.columns {
                HistoryResult::Rows {
                    rows: pending.rows,
                    more: true,
                }
            } else {
                HistoryResult::Cancelled { rows: 0 }
            }
        })
    }

    /// 문장 하나의 기록. 글을 남기지 않는 문장(앞 [`MAX_RECORDED_STATEMENTS`]개 뒤)은 실행이 그 문장에서 끝났을 때만
    /// 요약 한 줄을 남긴다.
    fn entry(
        &self,
        pending: Pending,
        result: HistoryResult,
        settled: Settled,
    ) -> Option<HistoryEntry> {
        let (sql, truncated) = match self.statements.get(pending.index) {
            Some(prepared) => (prepared.sql.clone(), prepared.truncated),
            None if settled == Settled::RunEnded => (
                tr_format!(
                    "-- 문장 {}개 중 {}번째에서 끝났습니다. 문장 내용은 앞 \
                     {MAX_RECORDED_STATEMENTS}개까지만 남깁니다",
                    "-- Out of {} statements, the run ended at statement {}. Only the text of the \
                     first {MAX_RECORDED_STATEMENTS} is kept",
                    self.count,
                    pending.index + 1
                ),
                false,
            ),
            None => return None,
        };
        Some(HistoryEntry {
            at_ms: pending.at_ms,
            connection: self.info.connection.clone(),
            connection_id: self.info.connection_id,
            sql,
            truncated,
            result,
            elapsed_ms: pending.elapsed_ms,
        })
    }
}

/// 결과 없이 다음 문장으로 넘어간 문장의 결과. 열 없는 문장이면 영향받은 행 수를 모른다(세션은 마지막이 아닌
/// 문장의 행 수를 보내지 않는다).
fn quiet_success(pending: Pending) -> HistoryResult {
    if pending.columns {
        HistoryResult::Rows {
            rows: pending.rows,
            more: pending.more,
        }
    } else {
        HistoryResult::Command { rows: None }
    }
}

/// 열 없는 문장의 결과. 롤백으로 끝난 커밋은 커밋됐다고 보지 않게 따로 남긴다. 겹친 트랜잭션의 안쪽 커밋은 보낸 대로
/// 실행된 문장이고, 바깥을 닫는 커밋이나 롤백이 이어서 남는다.
fn command_result(rows: Option<u64>, outcome: CommandOutcome) -> HistoryResult {
    match outcome {
        CommandOutcome::Done | CommandOutcome::CommitLeftOpen => HistoryResult::Command { rows },
        CommandOutcome::CommitRolledBack => HistoryResult::CommitRolledBack,
    }
}

/// 셀 편집 저장의 결과(#71). 성공은 저장한 건수를 영향받은 행으로 남긴다(문장마다 한 행이어야 한다). 실패는 알림
/// 줄과 같은 문구다. 값을 가린 글이면 서버 문구 대신 에러 코드만 남긴다.
fn saved(result: &Result<Saved, Box<SaveError>>, count: usize, text: ErrorText) -> HistoryResult {
    let Err(error) = result else {
        return HistoryResult::Command {
            rows: Some(count as u64),
        };
    };
    match (&error.failure, text) {
        (SaveFailure::Cancelled, _) => HistoryResult::Cancelled { rows: 0 },
        (SaveFailure::CommitRolledBack, _) => HistoryResult::CommitRolledBack,
        (
            SaveFailure::Wrap(error)
            | SaveFailure::Check(error)
            | SaveFailure::Statement { error, .. }
            | SaveFailure::Commit(error),
            ErrorText::CodesOnly,
        ) => failure(error, 0, text),
        _ => HistoryResult::Failed {
            message: HistoryEntry::clip_error(&save_text(result, count)),
        },
    }
}

/// 파일 가져오기의 결과(#169). 서버의 오류 문구에는 파일의 값이 들 수 있어 코드만 남긴다.
fn imported(result: &Result<Imported, Box<ImportError>>) -> HistoryResult {
    let error = match result {
        Ok(imported) => {
            return HistoryResult::Command {
                rows: Some(imported.inserted.unwrap_or(imported.rows)),
            };
        }
        Err(error) => error,
    };
    match &error.failure {
        ImportFailure::Cancelled => HistoryResult::Cancelled { rows: 0 },
        ImportFailure::Rows { error, .. }
        | ImportFailure::Transaction(SaveFailure::Wrap(error) | SaveFailure::Commit(error)) => {
            failure(error, 0, ErrorText::CodesOnly)
        }
        ImportFailure::Transaction(SaveFailure::CommitRolledBack) => {
            HistoryResult::CommitRolledBack
        }
        ImportFailure::Transaction(_) | ImportFailure::Feed(_) => HistoryResult::Failed {
            message: HIDDEN_ERROR.get().to_owned(),
        },
    }
}

/// 구조 바꾸기의 결과(#172).
fn altered(result: &Result<SaveOutcome, Box<AlterError>>, text: ErrorText) -> HistoryResult {
    let Err(error) = result else {
        return HistoryResult::Command { rows: None };
    };
    match &error.failure {
        AlterFailure::Cancelled => HistoryResult::Cancelled { rows: 0 },
        AlterFailure::Read(error)
        | AlterFailure::Statement { error, .. }
        | AlterFailure::Transaction(SaveFailure::Wrap(error) | SaveFailure::Commit(error)) => {
            failure(error, 0, text)
        }
        AlterFailure::Transaction(SaveFailure::CommitRolledBack) => HistoryResult::CommitRolledBack,
        AlterFailure::Transaction(_) | AlterFailure::OpenTransaction | AlterFailure::Changed => {
            HistoryResult::Failed {
                message: failed_text(error),
            }
        }
    }
}

/// 실패의 결과. 취소는 그때까지 받은 행 수를 남긴다.
fn failure(error: &QueryError, rows: u64, text: ErrorText) -> HistoryResult {
    let message = match (error, text) {
        (QueryError::Cancelled, _) => return HistoryResult::Cancelled { rows },
        (error, ErrorText::Full) => HistoryEntry::clip_error(&query_error_text(error)),
        (QueryError::Server(server), ErrorText::CodesOnly) => {
            let codes: Vec<String> = [
                (!server.sqlstate.is_empty()).then(|| format!("SQLSTATE {}", server.sqlstate)),
                server
                    .native_code
                    .map(|code| tr_format!("오류 {code}", "Error {code}")),
            ]
            .into_iter()
            .flatten()
            .collect();
            if codes.is_empty() {
                HIDDEN_ERROR.get().to_owned()
            } else {
                format!("{HIDDEN_ERROR} ({})", codes.join(", "))
            }
        }
        (_, ErrorText::CodesOnly) => HIDDEN_ERROR.get().to_owned(),
    };
    HistoryResult::Failed { message }
}

#[cfg(test)]
mod tests;
