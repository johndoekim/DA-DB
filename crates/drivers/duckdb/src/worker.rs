//! 연결 스레드. 연결과 열린 결과를 들고 요청을 하나씩 처리한다.
//!
//! 열린 결과는 연결을 빌리므로 [`Running::execute`] 안에만 있다. 결과가 열려 있는 동안 온 요청은 [`Running::stream`]이 받고,
//! 결과를 끝내는 요청(다음 문장, 조회)이 오면 결과를 닫은 뒤 [`serve`]에 돌려준다. 엔진은 한 연결에서 결과가 열려 있는 동안 다른
//! 문장을 받지 않는다.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

use dadb_core::{
    ChunkLimit, ColumnInfo, QueryError, ResultChunk, SqlDialect, TransactionStatus,
    TransactionWatch, Value, is_commit, tr,
};
use tokio::sync::oneshot;

use crate::cancel::{CancelMarks, StatementId};
use crate::engine::{self, Answer, Fault, Returns, Session};
use crate::error::{query_error, refused_sql};
use crate::exit::Inside;
use crate::kind::{Kind, Width};
use crate::names::{self, Sources};
use crate::vector::Column;

/// 연결을 빌려 하는 일(스키마 트리 조회).
pub(crate) type Job = Box<dyn FnOnce(&Session) + Send>;

/// 연결 스레드에 보내는 요청.
pub(crate) enum Request {
    /// 문장 하나를 실행한다.
    Execute {
        id: StatementId,
        sql: String,
        /// 수동 커밋(#63)이고 `BEGIN`을 붙일 문장이다. 트랜잭션 밖이면 먼저 `BEGIN`을 실행한다.
        begin: bool,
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
    Run { job: Job },
}

/// 문장을 실행한 답.
pub(crate) enum Executed {
    Rows {
        columns: Arc<[ColumnInfo]>,
        result: OpenResult,
    },
    Command {
        rows_affected: Option<u64>,
        /// 커밋을 보냈지만 못 쓰게 된 트랜잭션이라 되돌려졌다.
        rolled_back: bool,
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

/// 받는 쪽이 드는 열린 결과의 표. 버리면 연결 스레드에 닫으라고 알린다.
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

/// 요청을 받는 쪽. 기다리는 동안에는 엔진에서 나와 있는다([`crate::exit`]).
pub(crate) struct Requests {
    queue: Receiver<Request>,
    inside: Inside,
}

impl Requests {
    pub(crate) fn new(queue: Receiver<Request>, inside: Inside) -> Self {
        Self { queue, inside }
    }

    /// 다음 요청. 보내는 쪽이 모두 사라지면 `None`이다.
    fn next(&self) -> Option<Request> {
        self.inside.outside(|| self.queue.recv()).ok()
    }
}

/// 요청을 처리한다. 보내는 쪽이 모두 사라지면 돌아온다.
pub(crate) fn serve(
    session: &Session,
    requests: &Requests,
    marks: &CancelMarks,
    transaction: &TransactionWatch,
) {
    // 연 파일의 DB 이름. `USE`로 바꾸기 전에 읽어 둔다. 읽지 못하면 셀을 고치지 못할 뿐이다.
    let home = session
        .rows("SELECT current_database()", &[])
        .ok()
        .and_then(|rows| match rows.into_iter().next()?.into_iter().next()? {
            Value::Text(name) => Some(name),
            _ => None,
        });
    let mut pending = None;
    while let Some(request) = pending.take().or_else(|| requests.next()) {
        match request {
            Request::Execute {
                id,
                sql,
                begin,
                result,
                reply,
            } => {
                let running = Running {
                    session,
                    requests,
                    marks,
                    transaction,
                    home: home.as_deref(),
                    id,
                    sql: &sql,
                };
                pending = running.execute(begin, result, reply);
            }
            Request::Run { job } => job(session),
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
    session: &'a Session,
    requests: &'a Requests,
    marks: &'a CancelMarks,
    transaction: &'a TransactionWatch,
    home: Option<&'a str>,
    id: StatementId,
    sql: &'a str,
}

impl Running<'_> {
    /// 문장을 실행해 답하고, 열 있는 결과면 닫힐 때까지 요청을 받는다. 결과를 끝낸 다음 요청을 돌려준다.
    fn execute(
        &self,
        begin: bool,
        result: OpenResult,
        reply: oneshot::Sender<Result<Executed, QueryError>>,
    ) -> Option<Request> {
        let (mut answer, sources) = match self.open(begin) {
            Ok(Opened::Rows { answer, sources }) => (answer, sources),
            Ok(Opened::Command {
                rows_affected,
                rolled_back,
            }) => {
                let _ = reply.send(Ok(Executed::Command {
                    rows_affected,
                    rolled_back,
                }));
                return None;
            }
            Err(err) => {
                let _ = reply.send(Err(err));
                return None;
            }
        };
        let described = answer.columns();
        let origins = sources.origins(described.len());
        let (columns, kinds): (Vec<ColumnInfo>, Vec<Kind>) = described
            .into_iter()
            .zip(origins)
            .map(|((name, kind), origin)| {
                let info = ColumnInfo::new(name, kind.to_string(), kind.column_kind());
                (info.with_origin(origin), kind)
            })
            .unzip();
        // 받는 쪽이 사라졌으면 `result`도 버려져 곧 `Close`가 온다.
        let _ = reply.send(Ok(Executed::Rows {
            columns: columns.into(),
            result,
        }));
        self.stream(Source {
            answer: Some(answer),
            kinds,
            chunk: None,
        })
    }

    /// 문장을 실행하고 상태 칸을 맞춘다. 행이 없는 문장은 여기서 끝난다.
    fn open(&self, begin: bool) -> Result<Opened<'_>, QueryError> {
        if self.is_cancelled() {
            return Err(QueryError::Cancelled);
        }
        // 엔진에 넘기는 글은 0으로 끝난다. 화면은 뒤의 글까지 보고 확인을 건너뛰었을 수 있어 잘라 보내지 않는다.
        if self.sql.contains('\0') {
            return Err(refused_sql(tr!(
                "SQL에 NUL 문자가 있어 실행하지 않았습니다",
                "The SQL was not run because it contains a NUL character"
            )));
        }
        let before = self.transaction.get();
        if begin && before == TransactionStatus::Idle {
            self.session
                .rows("BEGIN", &[])
                .map_err(|fault| self.failed(&fault))?;
            self.transaction.set(TransactionStatus::InTransaction);
        }
        let sources = self.sources()?;
        let statement = self
            .session
            .prepare(self.sql)
            .map_err(|fault| self.failed(&fault))?;
        if let count @ 1.. = statement.parameters() {
            let count = usize::try_from(count).unwrap_or(usize::MAX);
            return Err(QueryError::ParametersUnsupported { count });
        }
        let turns = statement.is_transaction();
        let started = statement.start().map_err(|fault| self.failed(&fault))?;
        // 시작하기 전에 온 멈추기는 걸리지 않았다. 이 뒤에 오는 것은 걸린다.
        if self.is_cancelled() {
            return Err(QueryError::Cancelled);
        }
        let mut answer = started.finish().map_err(|fault| self.failed(&fault))?;
        if turns {
            // 이런 문장은 트랜잭션 밖에서는 `BEGIN`만, 안에서는 끝내는 것만 성공한다.
            self.transaction.set(match before {
                TransactionStatus::Idle => TransactionStatus::InTransaction,
                TransactionStatus::InTransaction | TransactionStatus::Failed => {
                    TransactionStatus::Idle
                }
            });
        }
        let returns = answer.returns();
        if returns == Returns::Rows {
            return Ok(Opened::Rows { answer, sources });
        }
        let mut rows_affected = None;
        while let Some(chunk) = answer.next().map_err(|fault| self.failed(&fault))? {
            if returns == Returns::ChangedRows && chunk.rows() > 0 {
                let columns = Column::all(&chunk, &[Kind::Int(Width::I64)]);
                if let Some(Value::Int(count)) = columns.first().map(|column| column.value(0)) {
                    rows_affected = u64::try_from(count).ok();
                }
            }
        }
        Ok(Opened::Command {
            rows_affected,
            rolled_back: before == TransactionStatus::Failed && self.is_commit(),
        })
    }

    /// 결과 열이 온 테이블 열. 결과가 열린 동안에는 연결에 물을 수 없어 실행하기 전에 알아 둔다.
    ///
    /// 묻다가 난 오류도 열린 트랜잭션을 못 쓰게 하므로 그때는 실행하지 않고 알린다. 트랜잭션 밖이면 출처 없이 실행한다.
    fn sources(&self) -> Result<Sources, QueryError> {
        let Some(home) = self.home else {
            return Ok(Sources::default());
        };
        if self.transaction.get() == TransactionStatus::Failed {
            return Ok(Sources::default());
        }
        match names::sources(self.session, self.sql, home) {
            Ok(sources) => Ok(sources),
            Err(fault)
                if self.is_cancelled()
                    || self.transaction.get() == TransactionStatus::InTransaction =>
            {
                Err(self.failed(&fault))
            }
            Err(_) => Ok(Sources::default()),
        }
    }

    /// 열린 결과가 닫힐 때까지 요청을 받는다. 결과를 끝낸 다음 요청을 돌려준다.
    fn stream(&self, mut source: Source<'_>) -> Option<Request> {
        loop {
            match self.requests.next()? {
                Request::NextChunk { id, limit, reply } if id == self.id => {
                    // 기다리던 쪽이 사라졌으면 행을 꺼내지 않고 다음 요청을 위해 둔다.
                    if reply.is_closed() {
                        continue;
                    }
                    let _ = reply.send(self.next_chunk(&mut source, limit));
                }
                Request::NextChunk { reply, .. } => {
                    let _ = reply.send(Ok(Chunk::END));
                }
                Request::Close { id } if id == self.id => {
                    source.close();
                    // 받지 않은 채 취소하고 닫았다.
                    if self.is_cancelled() {
                        self.check_transaction();
                    }
                    return None;
                }
                Request::Close { .. } => {}
                next @ (Request::Execute { .. } | Request::Run { .. }) => return Some(next),
            }
        }
    }

    fn next_chunk(&self, source: &mut Source<'_>, limit: ChunkLimit) -> Result<Chunk, QueryError> {
        match source.take(limit, || self.is_cancelled()) {
            Ok(Some(values)) => Ok(Chunk {
                rows: (!values.is_empty())
                    .then(|| ResultChunk::new(source.kinds.len(), values))
                    .transpose()
                    .map_err(|err| QueryError::Unexpected(Box::new(err)))?,
                finished: source.ended(),
            }),
            Ok(None) => {
                source.close();
                self.check_transaction();
                Err(QueryError::Cancelled)
            }
            Err(fault) => {
                source.close();
                Err(self.failed(&fault))
            }
        }
    }

    fn is_cancelled(&self) -> bool {
        self.marks.is_cancelled(self.id)
    }

    fn is_commit(&self) -> bool {
        is_commit(self.sql, SqlDialect::DuckDb)
    }

    /// 문장이 실패했다. 엔진은 트랜잭션 안에서 난 오류 하나로 트랜잭션 전체를 못 쓰게 한다. 실패한 `COMMIT`은 되돌리고 끝낸다.
    fn failed(&self, fault: &Fault) -> QueryError {
        if self.transaction.get() == TransactionStatus::InTransaction {
            self.transaction.set(if self.is_commit() {
                TransactionStatus::Idle
            } else {
                TransactionStatus::Failed
            });
        }
        query_error(fault, self.sql, self.is_cancelled())
    }

    /// 취소한 결과를 닫은 뒤 트랜잭션이 아직 쓸 만한지 엔진에 묻는다. 멈춰 있던 결과를 닫으면 그대로이고, 행을 만들던 중에 멈췄으면 못
    /// 쓰게 된다.
    fn check_transaction(&self) {
        if self.transaction.get() == TransactionStatus::InTransaction
            && self.session.rows("SELECT 1", &[]).is_err()
        {
            self.transaction.set(TransactionStatus::Failed);
        }
    }
}

enum Opened<'s> {
    Rows {
        answer: Answer<'s>,
        sources: Sources,
    },
    Command {
        rows_affected: Option<u64>,
        rolled_back: bool,
    },
}

/// 열린 결과: 엔진의 결과와, 아직 다 돌려주지 않은 묶음.
struct Source<'s> {
    /// 끝까지 받았거나 실패했으면 `None`이다.
    answer: Option<Answer<'s>>,
    kinds: Vec<Kind>,
    /// 엔진이 준 묶음과 다음에 돌려줄 행.
    chunk: Option<(engine::Chunk, usize)>,
}

impl Source<'_> {
    fn ended(&self) -> bool {
        self.answer.is_none() && self.chunk.is_none()
    }

    fn close(&mut self) {
        self.answer = None;
        self.chunk = None;
    }

    /// `limit`까지의 값(행 우선). 취소했으면 `None`이다. 묶음을 채우지 못하고 오류로 끝나면 그 행은 버린다(다른 드라이버와
    /// 같다). 이미 끝난 쓰기 문장의 `RETURNING` 행은 취소해도 준다. 취소됐다고 알리면 바뀐 행이 되돌려진 것으로 보인다.
    fn take(
        &mut self,
        limit: ChunkLimit,
        cancelled: impl Fn() -> bool,
    ) -> Result<Option<Vec<Value>>, Fault> {
        let mut values = Vec::new();
        let (mut rows, mut bytes) = (0, 0);
        while rows < limit.rows.max(1) && (rows == 0 || bytes < limit.bytes) {
            if self.ended() {
                break;
            }
            if cancelled() && self.answer.as_ref().is_some_and(Answer::is_running) {
                return Ok(None);
            }
            let Some((chunk, next)) = &mut self.chunk else {
                self.chunk = match &mut self.answer {
                    Some(answer) => answer.next()?.map(|chunk| (chunk, 0)),
                    None => None,
                };
                if self.chunk.is_none() {
                    self.answer = None;
                }
                continue;
            };
            let columns = Column::all(chunk, &self.kinds);
            while *next < chunk.rows()
                && rows < limit.rows.max(1)
                && (rows == 0 || bytes < limit.bytes)
            {
                for column in &columns {
                    let value = column.value(*next);
                    bytes += value.approx_bytes();
                    values.push(value);
                }
                *next += 1;
                rows += 1;
            }
            drop(columns);
            if *next >= chunk.rows() {
                self.chunk = None;
            }
        }
        Ok(Some(values))
    }
}
