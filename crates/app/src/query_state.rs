//! 실행 하나의 상태와 화면 문구. 화면과 상관없는 순수 함수라 DB 없이 테스트한다.
//!
//! 세션 이벤트가 오면 [`QueryState::on_event`]로 다음 상태를 정한다. 지금 실행이 아닌 이벤트(다시
//! 실행하기 전에 보낸 실행의 늦은 응답)는 상태를 바꾸지 않는다.

use dadb_core::{ChunkLimit, QueryError};

use crate::session::{RunId, SessionEvent};

/// 한 번에 받는 행 수.
pub const CHUNK_ROWS: usize = 1_000;
/// 한 번에 받는 값 바이트. 측정 쿼리(10만 행 × 20열, 작은 값)는 1,000행이 이보다 훨씬 작아 묶음 크기가
/// 그대로다. 긴 값이 많은 결과만 묶음이 작아져, 묶음 하나가 수백 MB가 되는 일을 막는다.
pub const CHUNK_BYTES: usize = 4 * 1024 * 1024;
/// 한 번에 받는 묶음의 한도.
pub const CHUNK: ChunkLimit = ChunkLimit {
    rows: CHUNK_ROWS,
    bytes: CHUNK_BYTES,
};
/// 세션 작업이 예기치 않게 끝났을 때(패닉 포함) 연결 상태와 실행 상태에 보이는 문구.
pub const SESSION_ENDED_TEXT: &str = "연결 작업이 예기치 않게 끝났다. 다시 연결한다";
/// 표 끝까지 남은 행이 이보다 적으면 다음 묶음을 요청한다. 묶음의 절반이다. GPUI Kit 기본값(20행)은
/// 빠르게 스크롤하면 빈 끝에 닿는다.
pub const LOAD_MORE_THRESHOLD: usize = 500;

/// 다음 묶음을 요청할 남은 행 수. 마지막 묶음의 절반이고 [`LOAD_MORE_THRESHOLD`]를 넘지 않는다.
///
/// 바이트 한도로 묶음이 작아진 결과(긴 값)에서 500행을 기준으로 두면, 묶음이 올 때마다 곧바로 다음을
/// 요청해 바이트 한도가 막으려던 메모리를 결국 잡는다.
pub fn load_more_threshold(last_chunk_rows: usize) -> usize {
    (last_chunk_rows / 2).clamp(1, LOAD_MORE_THRESHOLD)
}

/// 여러 문장을 실행할 때 지금 몇 번째 문장인지. `index`는 0부터 센다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub index: usize,
    pub count: usize,
}

impl Progress {
    /// 문장 하나만 실행한다.
    pub const ONE: Self = Self { index: 0, count: 1 };
}

/// 실행 하나의 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryState {
    /// 실행한 적 없음.
    Idle,
    /// 연결하지 않고 실행하려 했다.
    NotConnected,
    /// 실행을 보냈고 첫 응답을 기다린다. 오래 걸리는 쿼리는 여기서 기다린다(#8).
    Running { run: RunId },
    /// 결과를 받는 중이다. `fetching`이면 다음 묶음을 요청해 두었다.
    Streaming {
        run: RunId,
        received: usize,
        more: bool,
        fetching: bool,
    },
    /// 결과를 끝까지 받았다.
    Done { rows: usize },
    /// 열이 없는 문장이 끝났다.
    CommandDone { rows_affected: Option<u64> },
    /// 취소를 보냈고 응답을 기다린다. 이때 온 행은 붙이지 않는다.
    Cancelling { run: RunId, received: usize },
    /// 취소됐다. 그때까지 받은 행은 표에 남는다.
    Cancelled { received: usize },
    /// 실패했다. `position`은 SQL 안의 글자 위치(1부터)다.
    Failed {
        message: String,
        position: Option<u32>,
    },
    /// 읽기 전용 연결에서 읽기 전용을 푸는 문장이라 보내지 않았다.
    ReadOnlyBlocked,
    /// 커서나 선택 영역에 실행할 문장이 없었다(빈 에디터, 주석만).
    NothingToRun,
}

impl QueryState {
    /// 지금 실행의 번호. 끝났거나 실행 중이 아니면 `None`이다.
    pub fn active_run(&self) -> Option<RunId> {
        match self {
            Self::Running { run } | Self::Streaming { run, .. } | Self::Cancelling { run, .. } => {
                Some(*run)
            }
            Self::Idle
            | Self::NotConnected
            | Self::Done { .. }
            | Self::CommandDone { .. }
            | Self::Cancelled { .. }
            | Self::Failed { .. }
            | Self::ReadOnlyBlocked
            | Self::NothingToRun => None,
        }
    }

    /// 세션 이벤트를 받아 다음 상태를 정한다.
    #[must_use]
    pub fn on_event(self, event: &SessionEvent) -> Self {
        if self.active_run() != Some(event.run()) {
            return self;
        }
        match (self, event) {
            (Self::Running { run }, SessionEvent::Columns { .. }) => Self::Streaming {
                run,
                received: 0,
                more: true,
                fetching: true,
            },
            (Self::Streaming { run, received, .. }, SessionEvent::Chunk { chunk, .. }) => {
                Self::Streaming {
                    run,
                    received: received + chunk.row_count(),
                    more: true,
                    fetching: false,
                }
            }
            // 취소를 보냈어도 결과가 오면 붙인다. 쿼리가 먼저 끝났으면 정상 결과로 끝난다.
            (Self::Cancelling { run, received }, SessionEvent::Chunk { chunk, .. }) => {
                Self::Cancelling {
                    run,
                    received: received + chunk.row_count(),
                }
            }
            (
                Self::Streaming { received, .. } | Self::Cancelling { received, .. },
                SessionEvent::End { .. },
            ) => Self::Done { rows: received },
            (
                Self::Cancelling { received, .. },
                SessionEvent::Closed { .. }
                | SessionEvent::Failed {
                    error: QueryError::Cancelled,
                    ..
                },
            ) => Self::Cancelled { received },
            // 취소를 보냈어도 문장이 먼저 끝났으면 변경은 이미 반영됐다. 취소됨이 아니라 완료로 보인다.
            (_, SessionEvent::Command { rows_affected, .. }) => Self::CommandDone {
                rows_affected: *rows_affected,
            },
            (_, SessionEvent::Failed { error, .. }) => Self::Failed {
                message: query_error_text(error),
                position: error_position(error),
            },
            // 그 밖(취소 중에 온 열 포함)은 그대로다.
            (state, _) => state,
        }
    }

    /// 세션을 버렸다(다시 연결, 연결 끊김). 지금 실행에는 이벤트가 더 오지 않는다. 세션은 버려질
    /// 때 취소를 보내므로 취소됨으로 끝낸다.
    #[must_use]
    pub fn session_dropped(self) -> Self {
        match self {
            Self::Running { .. } => Self::Cancelled { received: 0 },
            Self::Streaming { received, .. } | Self::Cancelling { received, .. } => {
                Self::Cancelled { received }
            }
            state => state,
        }
    }

    /// 취소를 눌렀다. 실행 중이거나 받는 중이면 취소 중으로 바꾼다. 취소 중이면 그대로다(다시
    /// 누를 수 있다).
    #[must_use]
    pub fn request_cancel(self) -> Self {
        match self {
            Self::Running { run } => Self::Cancelling { run, received: 0 },
            Self::Streaming { run, received, .. } => Self::Cancelling { run, received },
            state => state,
        }
    }

    /// 취소 버튼을 보여 줄 때인지. 다 받지 않은 결과가 열려 있으면 서버 쿼리가 아직 돌고 있다.
    pub fn can_cancel(&self) -> bool {
        match self {
            Self::Running { .. } | Self::Cancelling { .. } => true,
            Self::Streaming { more, .. } => *more,
            Self::Idle
            | Self::NotConnected
            | Self::Done { .. }
            | Self::CommandDone { .. }
            | Self::Cancelled { .. }
            | Self::Failed { .. }
            | Self::ReadOnlyBlocked
            | Self::NothingToRun => false,
        }
    }

    /// 다음 묶음을 요청했다.
    #[must_use]
    pub fn fetch_requested(self) -> Self {
        match self {
            Self::Streaming {
                run,
                received,
                more,
                ..
            } => Self::Streaming {
                run,
                received,
                more,
                fetching: true,
            },
            state => state,
        }
    }

    /// 다음 묶음을 요청할 때인지(더 있고 요청 중이 아님).
    pub fn wants_more(&self) -> bool {
        matches!(
            self,
            Self::Streaming {
                more: true,
                fetching: false,
                ..
            }
        )
    }

    /// 상태 줄 문구. `columns`는 결과의 열 수, `progress`는 여러 문장 실행의 진행이다.
    ///
    /// 문장이 여럿이면 실행 중에는 몇 번째 문장인지, 끝나면 몇 개를 실행했는지 앞에 붙인다. 첫 문장이
    /// 아닌 곳에서 실패하면 앞 문장들이 이미 실행됐다고 알린다.
    pub fn status_text(&self, columns: usize, progress: Progress) -> String {
        let text = self.plain_text(columns);
        if progress.count <= 1 {
            return text;
        }
        let number = progress.index + 1;
        match self {
            Self::Running { .. } => format!("문장 {number}/{} 실행 중…", progress.count),
            Self::Streaming { .. } | Self::Done { .. } | Self::CommandDone { .. } => {
                format!("문장 {}개 실행 · {text}", progress.count)
            }
            Self::Failed { message, .. } if progress.index > 0 => format!(
                "문장 {number}/{}에서 실패(앞 {}개는 실행됨): {message}",
                progress.count, progress.index
            ),
            _ => text,
        }
    }

    /// 문장 하나일 때의 상태 줄 문구.
    fn plain_text(&self, columns: usize) -> String {
        match self {
            Self::Idle => "결과 없음. Ctrl+Enter로 실행한다".to_owned(),
            Self::NothingToRun => "실행할 문장이 없다".to_owned(),
            Self::NotConnected => "먼저 연결한다".to_owned(),
            Self::ReadOnlyBlocked => {
                "읽기 전용 연결이다. 쓰려면 연결 편집에서 읽기 전용을 끈다".to_owned()
            }
            Self::Running { .. } => "실행 중…".to_owned(),
            Self::Streaming {
                received,
                fetching: true,
                ..
            } => format!("{}행 받는 중…", with_commas(*received)),
            Self::Streaming { received, .. } => {
                format!("{}행 받음(더 있음)", with_commas(*received))
            }
            Self::Done { rows } => format!("{}행 × {columns}열", with_commas(*rows)),
            Self::CommandDone {
                rows_affected: Some(rows),
            } => format!("완료: 영향받은 행 {}", with_commas_u64(*rows)),
            Self::CommandDone {
                rows_affected: None,
            } => "완료".to_owned(),
            Self::Cancelling { .. } => "취소 중…".to_owned(),
            Self::Cancelled { received } => format!("취소됨({}행 받음)", with_commas(*received)),
            Self::Failed {
                message,
                position: Some(position),
            } => format!("오류: {message} ({position}번째 글자)"),
            Self::Failed {
                message,
                position: None,
            } => format!("오류: {message}"),
        }
    }
}

/// 실행 에러를 화면에 보일 문장으로 바꾼다. `_` 갈래를 두지 않아 에러 종류가 늘면 여기서 컴파일
/// 에러가 난다.
pub fn query_error_text(err: &QueryError) -> String {
    match err {
        QueryError::Server(server) => server.to_string(),
        QueryError::ConnectionLost(_) => "연결이 끊겼습니다. 다시 연결한다".to_owned(),
        QueryError::ParametersUnsupported { .. } => {
            "매개변수($1 등)가 든 SQL은 실행할 수 없다. 값을 SQL에 직접 쓴다".to_owned()
        }
        QueryError::Decode { column, source } => {
            format!("열 \"{column}\"의 값을 해석하지 못했다: {source}")
        }
        QueryError::ClientCopy(_) => "COPY의 STDIN·STDOUT은 이 앱에서 쓸 수 없다. \
                                      서버 파일 경로를 쓰거나 SELECT로 조회한다"
            .to_owned(),
        QueryError::Unexpected(_) => "드라이버가 처리하지 못한 SQL입니다".to_owned(),
        QueryError::Cancelled => "취소됨".to_owned(),
    }
}

fn error_position(err: &QueryError) -> Option<u32> {
    match err {
        QueryError::Server(server) => server.position,
        QueryError::Cancelled
        | QueryError::ConnectionLost(_)
        | QueryError::ParametersUnsupported { .. }
        | QueryError::Decode { .. }
        | QueryError::ClientCopy(_)
        | QueryError::Unexpected(_) => None,
    }
}

/// PostgreSQL 서버가 알려 준 에러 위치(1부터 센 글자)를 에디터 위치(0부터 센 줄, 글자)로 바꾼다.
/// 바이트가 아니라 글자로 센다. 위치가 글자 수 + 1이면 입력 끝(`SELECT * FROM`처럼 문장이 덜 끝난
/// 문법 에러)이라 마지막 글자 뒤를 돌려준다. 그보다 크면 `None`이다.
pub fn line_col(sql: &str, position: u32) -> Option<(u32, u32)> {
    let index = usize::try_from(position).ok()?.checked_sub(1)?;
    let mut line = 0_u32;
    let mut column = 0_u32;
    let mut count = 0;
    for (ix, ch) in sql.chars().enumerate() {
        if ix == index {
            return Some((line, column));
        }
        if ch == '\n' {
            line += 1;
            column = 0;
        } else {
            column += 1;
        }
        count = ix + 1;
    }
    (index == count).then_some((line, column))
}

/// 세 자리마다 쉼표를 넣는다: 100000 → "100,000".
pub fn with_commas(n: usize) -> String {
    group_digits(&n.to_string())
}

fn with_commas_u64(n: u64) -> String {
    group_digits(&n.to_string())
}

fn group_digits(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (ix, ch) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use dadb_core::{ColumnInfo, ColumnKind, QueryError, ResultChunk, ServerError, Value};

    use super::{QueryState, line_col, query_error_text, with_commas};
    use crate::session::{RunId, SessionEvent};

    use dadb_core::ClientCopy;

    use super::{Progress, load_more_threshold};

    const ONE: Progress = Progress::ONE;

    const RUN: RunId = RunId(7);
    const OLD: RunId = RunId(6);

    fn chunk(rows: usize) -> ResultChunk {
        ResultChunk::new(1, vec![Value::Int(1); rows]).unwrap()
    }

    fn columns() -> SessionEvent {
        SessionEvent::Columns {
            run: RUN,
            columns: Arc::from([ColumnInfo::new("a", "int4", ColumnKind::Int)]),
        }
    }

    fn server_error(position: Option<u32>) -> QueryError {
        QueryError::Server(ServerError {
            sqlstate: "42601".into(),
            message: "syntax error at or near \"fake\"".into(),
            detail: None,
            hint: None,
            position,
        })
    }

    fn streaming(received: usize) -> QueryState {
        QueryState::Running { run: RUN }
            .on_event(&columns())
            .on_event(&SessionEvent::Chunk {
                run: RUN,
                chunk: chunk(received),
            })
    }

    #[test]
    fn running_then_columns_and_chunk_is_streaming() {
        let after_columns = QueryState::Running { run: RUN }.on_event(&columns());
        assert_eq!(
            after_columns,
            QueryState::Streaming {
                run: RUN,
                received: 0,
                more: true,
                fetching: true
            }
        );

        assert_eq!(
            streaming(1_000),
            QueryState::Streaming {
                run: RUN,
                received: 1_000,
                more: true,
                fetching: false
            }
        );
    }

    #[test]
    fn end_is_done_with_row_count() {
        let done = streaming(1_000).on_event(&SessionEvent::End { run: RUN });

        assert_eq!(done, QueryState::Done { rows: 1_000 });
    }

    #[test]
    fn command_is_command_done() {
        let done = QueryState::Running { run: RUN }.on_event(&SessionEvent::Command {
            run: RUN,
            rows_affected: Some(3),
        });

        assert_eq!(
            done,
            QueryState::CommandDone {
                rows_affected: Some(3)
            }
        );
    }

    #[test]
    fn failed_keeps_message_and_position() {
        let failed = QueryState::Running { run: RUN }.on_event(&SessionEvent::Failed {
            run: RUN,
            error: server_error(Some(6)),
        });

        assert_eq!(
            failed,
            QueryState::Failed {
                message: "syntax error at or near \"fake\" (SQLSTATE 42601)".into(),
                position: Some(6)
            }
        );
    }

    #[test]
    fn events_of_old_run_are_ignored() {
        let running = QueryState::Running { run: RUN };

        for event in [
            SessionEvent::End { run: OLD },
            SessionEvent::Closed { run: OLD },
            SessionEvent::Command {
                run: OLD,
                rows_affected: None,
            },
            SessionEvent::Failed {
                run: OLD,
                error: QueryError::Cancelled,
            },
        ] {
            assert_eq!(running.clone().on_event(&event), running, "{event:?}");
        }
    }

    #[test]
    fn fetch_requested_blocks_wants_more_until_chunk() {
        let idle = streaming(1_000);
        assert!(idle.wants_more());

        let fetching = idle.fetch_requested();
        assert!(!fetching.wants_more());

        let next = fetching.on_event(&SessionEvent::Chunk {
            run: RUN,
            chunk: chunk(1_000),
        });
        assert!(next.wants_more());
        assert!(!QueryState::Done { rows: 1 }.wants_more());
    }

    #[test]
    fn status_texts() {
        assert_eq!(
            QueryState::Idle.status_text(0, ONE),
            "결과 없음. Ctrl+Enter로 실행한다"
        );
        assert_eq!(
            QueryState::Running { run: RUN }.status_text(0, ONE),
            "실행 중…"
        );
        assert_eq!(
            streaming(1_000).status_text(20, ONE),
            "1,000행 받음(더 있음)"
        );
        assert_eq!(
            streaming(1_000).fetch_requested().status_text(20, ONE),
            "1,000행 받는 중…"
        );
        assert_eq!(
            QueryState::Done { rows: 100_000 }.status_text(20, ONE),
            "100,000행 × 20열"
        );
        assert_eq!(
            QueryState::CommandDone {
                rows_affected: Some(3)
            }
            .status_text(0, ONE),
            "완료: 영향받은 행 3"
        );
        assert_eq!(
            QueryState::CommandDone {
                rows_affected: None
            }
            .status_text(0, ONE),
            "완료"
        );
        assert_eq!(
            QueryState::Failed {
                message: "문법 오류".into(),
                position: Some(6)
            }
            .status_text(0, ONE),
            "오류: 문법 오류 (6번째 글자)"
        );
        assert_eq!(
            QueryState::NotConnected.status_text(0, ONE),
            "먼저 연결한다"
        );
    }

    #[test]
    fn load_more_threshold_follows_last_chunk() {
        assert_eq!(load_more_threshold(1_000), 500);
        assert_eq!(load_more_threshold(40), 20);
        assert_eq!(load_more_threshold(1), 1);
        assert_eq!(load_more_threshold(0), 1);
    }

    #[test]
    fn batch_status_texts() {
        let at = |index, count| Progress { index, count };

        assert_eq!(
            QueryState::Running { run: RUN }.status_text(20, at(1, 5)),
            "문장 2/5 실행 중…"
        );
        assert_eq!(
            QueryState::Done { rows: 10 }.status_text(20, at(4, 5)),
            "문장 5개 실행 · 10행 × 20열"
        );
        assert_eq!(
            QueryState::Failed {
                message: "x".into(),
                position: None
            }
            .status_text(20, at(2, 5)),
            "문장 3/5에서 실패(앞 2개는 실행됨): x"
        );
        assert_eq!(
            QueryState::Failed {
                message: "x".into(),
                position: None
            }
            .status_text(20, at(0, 5)),
            "오류: x"
        );
        assert_eq!(
            QueryState::Done { rows: 10 }.status_text(20, at(0, 1)),
            "10행 × 20열"
        );
        assert_eq!(
            QueryState::NothingToRun.status_text(0, ONE),
            "실행할 문장이 없다"
        );
    }

    #[test]
    fn query_error_texts() {
        assert_eq!(
            query_error_text(&server_error(None)),
            "syntax error at or near \"fake\" (SQLSTATE 42601)"
        );
        assert_eq!(
            query_error_text(&QueryError::ConnectionLost("x".into())),
            "연결이 끊겼습니다. 다시 연결한다"
        );
        assert_eq!(
            query_error_text(&QueryError::Unexpected("x".into())),
            "드라이버가 처리하지 못한 SQL입니다"
        );
        assert_eq!(
            query_error_text(&QueryError::ClientCopy(ClientCopy::FromStdin)),
            "COPY의 STDIN·STDOUT은 이 앱에서 쓸 수 없다. 서버 파일 경로를 쓰거나 SELECT로 조회한다"
        );
        assert_eq!(query_error_text(&QueryError::Cancelled), "취소됨");
        assert_eq!(
            query_error_text(&QueryError::ParametersUnsupported { count: 1 }),
            "매개변수($1 등)가 든 SQL은 실행할 수 없다. 값을 SQL에 직접 쓴다"
        );
        assert_eq!(
            query_error_text(&QueryError::Decode {
                column: "c".into(),
                source: "UTF-8이 아닌 문자열입니다".into(),
            }),
            "열 \"c\"의 값을 해석하지 못했다: UTF-8이 아닌 문자열입니다"
        );
    }

    #[test]
    fn cancel_request_moves_to_cancelling() {
        assert_eq!(
            QueryState::Running { run: RUN }.request_cancel(),
            QueryState::Cancelling {
                run: RUN,
                received: 0
            }
        );
        assert_eq!(
            streaming(1_000).request_cancel(),
            QueryState::Cancelling {
                run: RUN,
                received: 1_000
            }
        );
        let cancelling = streaming(1_000).request_cancel();
        assert_eq!(cancelling.clone().request_cancel(), cancelling);
        assert_eq!(
            QueryState::Done { rows: 3 }.request_cancel(),
            QueryState::Done { rows: 3 }
        );
    }

    #[test]
    fn cancelling_keeps_rows_that_arrive_and_ends_cancelled_on_close() {
        let cancelling = streaming(1_000).request_cancel();

        let after_chunk = cancelling.clone().on_event(&SessionEvent::Chunk {
            run: RUN,
            chunk: chunk(1_000),
        });
        assert_eq!(
            after_chunk,
            QueryState::Cancelling {
                run: RUN,
                received: 2_000
            }
        );
        assert_eq!(
            after_chunk.on_event(&SessionEvent::Closed { run: RUN }),
            QueryState::Cancelled { received: 2_000 }
        );
        assert_eq!(
            cancelling.clone().on_event(&SessionEvent::Failed {
                run: RUN,
                error: QueryError::Cancelled
            }),
            QueryState::Cancelled { received: 1_000 }
        );
        assert!(matches!(
            cancelling.on_event(&SessionEvent::Failed {
                run: RUN,
                error: server_error(None)
            }),
            QueryState::Failed { .. }
        ));
    }

    /// 취소를 보냈어도 쿼리가 먼저 끝났으면 정상 결과로 끝난다(수행계획서 3.6절).
    #[test]
    fn cancel_ends_with_result_when_query_finishes_first() {
        let done = QueryState::Running { run: RUN }
            .request_cancel()
            .on_event(&columns())
            .on_event(&SessionEvent::Chunk {
                run: RUN,
                chunk: chunk(10),
            })
            .on_event(&SessionEvent::End { run: RUN });

        assert_eq!(done, QueryState::Done { rows: 10 });
    }

    /// 세션을 버리면(다시 연결, 연결 끊김) 그 실행에는 이벤트가 더 오지 않는다. 세션이 취소를
    /// 보내므로 취소됨으로 끝낸다.
    #[test]
    fn dropping_session_ends_active_run_as_cancelled() {
        assert_eq!(
            QueryState::Running { run: RUN }.session_dropped(),
            QueryState::Cancelled { received: 0 }
        );
        assert_eq!(
            streaming(1_000).session_dropped(),
            QueryState::Cancelled { received: 1_000 }
        );
        assert_eq!(
            streaming(1_000).request_cancel().session_dropped(),
            QueryState::Cancelled { received: 1_000 }
        );
        assert_eq!(
            QueryState::Done { rows: 3 }.session_dropped(),
            QueryState::Done { rows: 3 }
        );
        assert_eq!(QueryState::Idle.session_dropped(), QueryState::Idle);
    }

    #[test]
    fn command_after_cancel_is_command_done() {
        let cancelling = QueryState::Running { run: RUN }.request_cancel();

        let done = cancelling.on_event(&SessionEvent::Command {
            run: RUN,
            rows_affected: Some(5),
        });

        assert_eq!(
            done,
            QueryState::CommandDone {
                rows_affected: Some(5)
            }
        );
    }

    #[test]
    fn can_cancel_only_while_running_or_streaming_more() {
        assert!(QueryState::Running { run: RUN }.can_cancel());
        assert!(streaming(1_000).can_cancel());
        assert!(streaming(1_000).request_cancel().can_cancel());
        assert!(!QueryState::Idle.can_cancel());
        assert!(!QueryState::Done { rows: 1 }.can_cancel());
        assert!(!QueryState::Cancelled { received: 1 }.can_cancel());
        assert!(
            !QueryState::Failed {
                message: String::new(),
                position: None
            }
            .can_cancel()
        );
    }

    #[test]
    fn cancel_status_texts() {
        assert_eq!(
            streaming(1_000).request_cancel().status_text(20, ONE),
            "취소 중…"
        );
        assert_eq!(
            QueryState::Cancelled { received: 1_000 }.status_text(20, ONE),
            "취소됨(1,000행 받음)"
        );
    }

    #[test]
    fn with_commas_groups_thousands() {
        assert_eq!(with_commas(0), "0");
        assert_eq!(with_commas(999), "999");
        assert_eq!(with_commas(1_000), "1,000");
        assert_eq!(with_commas(100_000), "100,000");
        assert_eq!(with_commas(1_234_567), "1,234,567");
    }

    #[test]
    fn line_col_accepts_end_of_input() {
        assert_eq!(line_col("SELECT * FROM", 14), Some((0, 13)));
        assert_eq!(line_col("a\nbc", 5), Some((1, 2)));
        assert_eq!(line_col("ab", 4), None);
        assert_eq!(line_col("", 1), Some((0, 0)));
    }

    #[test]
    fn line_col_counts_characters_not_bytes() {
        let sql = "SELECT '가나'\nFRM x";

        assert_eq!(line_col(sql, 13), Some((1, 0)));
        assert_eq!(line_col(sql, 9), Some((0, 8)));
        assert_eq!(line_col(sql, 1), Some((0, 0)));
        assert_eq!(line_col(sql, 0), None);
        // 글자 수(17) + 1은 입력 끝이다.
        assert_eq!(line_col(sql, 18), Some((1, 5)));
        assert_eq!(line_col(sql, 19), None);
    }
}
