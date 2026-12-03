//! 연결 스레드. 연결과 열린 결과를 들고 요청을 하나씩 처리한다.
//!
//! 열린 결과는 연결을 빌리므로 [`execute`] 안에만 있다. 결과가 열려 있는 동안 온 요청은 [`stream`]이 받고, 결과를
//! 끝내는 요청(다음 문장, 조회)이 오면 결과를 닫은 뒤 [`serve`]에 돌려준다.
//!
//! 요청이 없으면 열린 결과를 이어 읽어 [`ReadAhead`]에 쌓는다. 끝까지 읽으면 문장이 닫혀 파일 잠금이 풀린다. 새 요청은 한
//! 행을 읽을 때마다 본다.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

use dadb_core::{ChunkLimit, ColumnInfo, QueryError, ResultChunk, Value};
use rusqlite::{Connection, Rows, Statement};
use tokio::sync::oneshot;

use crate::ahead::ReadAhead;
use crate::cancel::{CancelMarks, StatementId};
use crate::error::query_error;
use crate::value::{Described, column_info, value};

/// 연결을 빌려 하는 일(스키마 트리 조회).
pub(crate) type Job = Box<dyn FnOnce(&Connection) + Send>;

/// 연결 스레드에 보내는 요청.
pub(crate) enum Request {
    /// 문장 하나를 실행한다.
    Execute {
        id: StatementId,
        sql: String,
        /// 열 있는 결과면 답에 실어 돌려준다.
        result: OpenResult,
        reply: oneshot::Sender<Result<Executed, QueryError>>,
    },
    /// `id` 문장이 연 결과의 다음 묶음.
    NextChunk {
        id: StatementId,
        limit: ChunkLimit,
        reply: oneshot::Sender<Result<Chunk, QueryError>>,
    },
    /// `id` 문장이 연 결과를 닫는다.
    Close { id: StatementId },
    /// 조회 하나.
    Run { id: StatementId, job: Job },
}

/// 문장을 실행한 답.
pub(crate) enum Executed {
    Rows {
        columns: Arc<[ColumnInfo]>,
        result: OpenResult,
    },
    Command {
        rows_affected: u64,
    },
}

/// 묶음 하나와, 결과의 끝까지 다 돌려주었는지.
pub(crate) struct Chunk {
    pub(crate) rows: Option<ResultChunk>,
    pub(crate) finished: bool,
}

impl Chunk {
    const END: Self = Self {
        rows: None,
        finished: true,
    };
}

/// 열린 결과의 손잡이. 버리면 결과를 닫는다. 실행의 답을 받지 않고 버려도 답과 함께 버려져 결과가 닫힌다.
pub(crate) struct OpenResult {
    id: StatementId,
    requests: Sender<Request>,
}

impl OpenResult {
    pub(crate) fn new(id: StatementId, requests: Sender<Request>) -> Self {
        Self { id, requests }
    }

    pub(crate) fn id(&self) -> StatementId {
        self.id
    }

    pub(crate) fn requests(&self) -> &Sender<Request> {
        &self.requests
    }
}

impl Drop for OpenResult {
    fn drop(&mut self) {
        // 연결 스레드가 끝났으면 닫을 것이 없다. 이미 끝난 결과의 번호는 연결 스레드가 무시한다.
        let _ = self.requests.send(Request::Close { id: self.id });
    }
}

/// 요청을 처리한다. 보내는 쪽이 모두 사라지면 돌아온다.
pub(crate) fn serve(conn: &Connection, requests: &Receiver<Request>, marks: &CancelMarks) {
    let mut pending = None;
    while let Some(request) = pending.take().or_else(|| requests.recv().ok()) {
        match request {
            Request::Execute {
                id,
                sql,
                result,
                reply,
            } => {
                marks.start(id);
                let running = Running {
                    conn,
                    requests,
                    marks,
                    id,
                    sql: &sql,
                };
                pending = running.execute(result, reply);
                marks.finish();
            }
            Request::Run { id, job } => {
                marks.start(id);
                job(conn);
                marks.finish();
            }
            // 이미 끝난 결과에 온 요청.
            Request::NextChunk { reply, .. } => {
                let _ = reply.send(Ok(Chunk::END));
            }
            Request::Close { .. } => {}
        }
    }
}

/// 실행 중인 문장 하나.
struct Running<'a> {
    conn: &'a Connection,
    requests: &'a Receiver<Request>,
    marks: &'a CancelMarks,
    id: StatementId,
    sql: &'a str,
}

impl Running<'_> {
    /// 문장을 실행해 답하고, 열 있는 결과면 닫힐 때까지 요청을 받는다. 결과를 끝낸 다음 요청을 돌려준다.
    fn execute(
        &self,
        result: OpenResult,
        reply: oneshot::Sender<Result<Executed, QueryError>>,
    ) -> Option<Request> {
        let mut statement = match self.prepare() {
            Ok(statement) => statement,
            Err(err) => {
                let _ = reply.send(Err(err));
                return None;
            }
        };
        if statement.column_count() == 0 {
            let done = self.command(&mut statement);
            drop(statement);
            let _ = reply.send(done);
            return None;
        }
        let empty = describe(&statement);
        let mut source = Source {
            rows: Some(statement.raw_query()),
            ahead: ReadAhead::new(empty.len()),
            error: None,
        };
        let columns = match self.open(&mut source, empty) {
            Ok(columns) => columns,
            Err(err) => {
                drop(source);
                let _ = reply.send(Err(err));
                return None;
            }
        };
        // 받는 쪽이 사라졌으면 `result`도 버려져 곧 `Close`가 온다.
        let _ = reply.send(Ok(Executed::Rows { columns, result }));
        self.stream(&mut source)
    }

    /// 문장을 준비한다. 시작하기 전에 취소했으면 실행하지 않는다.
    fn prepare(&self) -> Result<Statement<'_>, QueryError> {
        if self.marks.is_cancelled(self.id) {
            return Err(QueryError::Cancelled);
        }
        let statement = self.conn.prepare(self.sql).map_err(|err| self.error(err))?;
        match statement.parameter_count() {
            0 => Ok(statement),
            count => Err(QueryError::ParametersUnsupported { count }),
        }
    }

    /// 열 없는 문장을 끝까지 실행한다. `changes()`는 앞 DML의 값을 그대로 두므로, 바꾼 행이 없으면 0이다.
    fn command(&self, statement: &mut Statement<'_>) -> Result<Executed, QueryError> {
        let before = self.conn.total_changes();
        statement.raw_execute().map_err(|err| self.error(err))?;
        let rows_affected = if self.conn.total_changes() == before {
            0
        } else {
            self.conn.changes()
        };
        Ok(Executed::Command { rows_affected })
    }

    /// 첫 행까지 실행하고 열 정보를 만든다. `described`는 실행하기 전의 열이다.
    fn open(
        &self,
        source: &mut Source<'_>,
        described: Vec<Described>,
    ) -> Result<Arc<[ColumnInfo]>, QueryError> {
        let Some(rows) = &mut source.rows else {
            return Ok(Arc::from([]));
        };
        let Some(row) = rows.next().map_err(|err| self.error(err))? else {
            source.rows = None;
            return Ok(described
                .into_iter()
                .map(|column| column_info(column, None))
                .collect());
        };
        // 준비한 뒤 다른 프로그램이 스키마를 바꿨으면 SQLite가 다시 준비해 열이 달라질 수 있다.
        let described = describe(row.as_ref());
        let first: Vec<Value> = (0..described.len())
            .map(|index| row.get_ref(index).map(value))
            .collect::<Result<_, _>>()
            .map_err(|err| self.error(err))?;
        source.ahead = ReadAhead::new(described.len());
        let columns = described
            .into_iter()
            .zip(&first)
            .map(|(column, value)| column_info(column, Some(value)))
            .collect();
        source.ahead.push(first.into_iter());
        Ok(columns)
    }

    /// 열린 결과의 요청을 받는다. 결과를 끝낸 다음 요청을 돌려준다. 닫으라는 요청이거나 보내는 쪽이 사라졌으면 `None`이다.
    fn stream(&self, source: &mut Source<'_>) -> Option<Request> {
        let mut waiting: Option<(ChunkLimit, oneshot::Sender<Result<Chunk, QueryError>>)> = None;
        loop {
            // 기다리던 쪽이 사라졌으면 행을 꺼내지 않고 다음 요청을 위해 둔다.
            waiting = waiting.filter(|(_, reply)| !reply.is_closed());
            if self.marks.is_cancelled(self.id) {
                source.cancel();
            }
            if let Some((limit, reply)) =
                waiting.take_if(|(limit, _)| source.ended() || source.ahead.fills(*limit))
            {
                let _ = reply.send(source.answer(limit));
            }
            let reading = !source.ended() && (waiting.is_some() || !source.ahead.is_full());
            let request = if reading {
                match self.requests.try_recv() {
                    Ok(request) => request,
                    Err(TryRecvError::Empty) => {
                        self.advance(source);
                        continue;
                    }
                    Err(TryRecvError::Disconnected) => return None,
                }
            } else {
                self.requests.recv().ok()?
            };
            match request {
                Request::NextChunk { id, limit, reply } if id == self.id => {
                    waiting = Some((limit, reply));
                }
                Request::NextChunk { reply, .. } => {
                    let _ = reply.send(Ok(Chunk::END));
                }
                Request::Close { id } if id == self.id => return None,
                Request::Close { .. } => {}
                next @ (Request::Execute { .. } | Request::Run { .. }) => return Some(next),
            }
        }
    }

    /// 한 행을 더 읽는다. 끝이나 에러면 문장을 닫아 잠금을 놓는다.
    fn advance(&self, source: &mut Source<'_>) {
        let Some(rows) = &mut source.rows else {
            return;
        };
        match rows.next() {
            Ok(Some(row)) => {
                let width = row.as_ref().column_count();
                let values: Result<Vec<Value>, _> = (0..width)
                    .map(|index| row.get_ref(index).map(value))
                    .collect();
                match values {
                    Ok(values) => source.ahead.push(values.into_iter()),
                    Err(err) => source.fail(self.error(err)),
                }
            }
            Ok(None) => source.rows = None,
            Err(err) => source.fail(self.error(err)),
        }
    }

    fn error(&self, err: rusqlite::Error) -> QueryError {
        query_error(err, self.sql, self.marks.is_cancelled(self.id))
    }
}

/// 열린 결과: 아직 읽는 중인 문장과 미리 읽은 행.
struct Source<'stmt> {
    /// 끝까지 읽었거나 실패했으면 `None`이다.
    rows: Option<Rows<'stmt>>,
    ahead: ReadAhead,
    /// 쌓아 둔 행을 다 돌려준 뒤에 돌려줄 에러.
    error: Option<QueryError>,
}

impl Source<'_> {
    /// SQLite 엔진에서 더 읽을 것이 없는지.
    fn ended(&self) -> bool {
        self.rows.is_none()
    }

    fn fail(&mut self, err: QueryError) {
        self.rows = None;
        self.error = Some(err);
    }

    /// 취소했다. 아직 돌려주지 않은 것이 있으면 버리고 취소로 끝낸다.
    fn cancel(&mut self) {
        if !self.ended() || !self.ahead.is_empty() {
            self.ahead = ReadAhead::new(1);
            self.fail(QueryError::Cancelled);
        }
    }

    /// 쌓아 둔 행을 `limit`까지 돌려준다. 다 돌려주었으면 에러나 끝이다.
    fn answer(&mut self, limit: ChunkLimit) -> Result<Chunk, QueryError> {
        let rows = self.ahead.take(limit);
        if rows.is_none()
            && let Some(err) = self.error.take()
        {
            return Err(err);
        }
        Ok(Chunk {
            rows,
            finished: self.ended() && self.ahead.is_empty() && self.error.is_none(),
        })
    }
}

/// 문장의 열 이름과 선언 타입.
fn describe(statement: &Statement<'_>) -> Vec<Described> {
    statement
        .columns()
        .map(|column| Described {
            name: column.name().into(),
            declared: column.decl_type().map(Into::into),
        })
        .collect()
}
