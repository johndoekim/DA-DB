//! 연결 하나와 그 결과 스트림. 연결 스레드에 요청을 보내고 답을 기다린다.

use std::sync::Arc;
use std::sync::mpsc::Sender;

use dadb_core::{
    CancelHandle, ChunkLimit, ColumnInfo, ColumnMeta, CommandOutcome, Connection, Execution,
    QueryError, RelationInfo, ResultChunk, ResultStream, SchemaInfo, TransactionWatch, Transport,
};
use tokio::sync::oneshot;

use crate::cancel::SqliteCancelHandle;
use crate::catalog;
use crate::error::{query_error, worker_gone};
use crate::worker::{Executed, OpenResult, Request};

pub(crate) struct SqliteConnection {
    requests: Sender<Request>,
    cancel: Arc<SqliteCancelHandle>,
    /// 연결 스레드가 답을 보내기 전마다 맞춘다.
    transaction: Arc<TransactionWatch>,
}

impl SqliteConnection {
    pub(crate) fn new(
        requests: Sender<Request>,
        cancel: Arc<SqliteCancelHandle>,
        transaction: Arc<TransactionWatch>,
    ) -> Self {
        Self {
            requests,
            cancel,
            transaction,
        }
    }

    /// 연결 스레드에서 조회 하나를 한다. 시작하기 전에 취소했으면 하지 않는다.
    async fn lookup<T: Send + 'static>(
        &self,
        query: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, QueryError> {
        let marks = Arc::clone(self.cancel.marks());
        let id = marks.issue();
        let (reply, answer) = oneshot::channel();
        let job = Box::new(move |conn: &rusqlite::Connection| {
            let found = if marks.is_cancelled(id) {
                Err(QueryError::Cancelled)
            } else {
                query(conn).map_err(|err| query_error(err, "", marks.is_cancelled(id)))
            };
            let _ = reply.send(found);
        });
        self.requests
            .send(Request::Run { id, job })
            .map_err(|_| worker_gone())?;
        answer.await.map_err(|_| worker_gone())?
    }
}

impl Drop for SqliteConnection {
    /// 실행 중인 문장을 멈춘다. 그대로 두면 문장이 끝날 때까지 파일이 열려 있고 잠금이 남는다. 커밋하지 않은
    /// 트랜잭션은 연결 스레드가 연결을 닫을 때 되돌려진다.
    fn drop(&mut self) {
        self.cancel.stop();
    }
}

#[async_trait::async_trait]
impl Connection for SqliteConnection {
    fn transport(&self) -> Transport {
        Transport::Local
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        Arc::clone(&self.cancel) as Arc<dyn CancelHandle>
    }

    fn transaction_watch(&self) -> Arc<TransactionWatch> {
        Arc::clone(&self.transaction)
    }

    async fn execute(&mut self, sql: &str) -> Result<Execution<'_>, QueryError> {
        let id = self.cancel.marks().issue();
        let (reply, answer) = oneshot::channel();
        self.requests
            .send(Request::Execute {
                id,
                sql: sql.to_owned(),
                result: OpenResult::new(id, self.requests.clone()),
                reply,
            })
            .map_err(|_| worker_gone())?;
        Ok(match answer.await.map_err(|_| worker_gone())?? {
            Executed::Rows { columns, result } => Execution::Rows(Box::new(SqliteResultStream {
                _connection: self,
                columns,
                result,
                finished: false,
            })),
            // 트랜잭션 전체를 되돌리는 에러 뒤의 COMMIT은 "트랜잭션이 없다"는 에러다. 에러 없이 롤백으로
            // 끝나는 COMMIT은 없다.
            Executed::Command { rows_affected } => Execution::Command {
                rows_affected: Some(rows_affected),
                outcome: CommandOutcome::Done,
            },
        })
    }

    async fn schemas(&mut self) -> Result<Vec<SchemaInfo>, QueryError> {
        self.lookup(catalog::schemas).await
    }

    async fn relations(&mut self, schema: &str) -> Result<Vec<RelationInfo>, QueryError> {
        let schema = schema.to_owned();
        self.lookup(move |conn| catalog::relations(conn, &schema))
            .await
    }

    async fn columns(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Vec<ColumnMeta>, QueryError> {
        let (schema, relation) = (schema.to_owned(), relation.to_owned());
        self.lookup(move |conn| catalog::columns(conn, &schema, &relation))
            .await
    }

    /// SQLite 엔진은 붙인 순서대로 모든 DB에서 이름을 찾는다.
    async fn search_path(&mut self) -> Result<Vec<SchemaInfo>, QueryError> {
        self.lookup(catalog::schemas).await
    }
}

struct SqliteResultStream<'c> {
    /// 결과가 열린 동안 연결을 쓰지 못하게 한다.
    _connection: &'c mut SqliteConnection,
    columns: Arc<[ColumnInfo]>,
    result: OpenResult,
    /// 끝이나 에러를 이미 돌려받았다.
    finished: bool,
}

#[async_trait::async_trait]
impl ResultStream for SqliteResultStream<'_> {
    fn columns(&self) -> &Arc<[ColumnInfo]> {
        &self.columns
    }

    async fn next_chunk(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        if self.finished {
            return Ok(None);
        }
        let (reply, answer) = oneshot::channel();
        let sent = self.result.requests().send(Request::NextChunk {
            id: self.result.id(),
            limit,
            reply,
        });
        let answered = match sent {
            Ok(()) => answer.await.unwrap_or_else(|_| Err(worker_gone())),
            Err(_) => Err(worker_gone()),
        };
        match answered {
            Ok(chunk) => {
                self.finished = chunk.finished;
                Ok(chunk.rows)
            }
            Err(err) => {
                self.finished = true;
                Err(err)
            }
        }
    }

    fn finished(&self) -> bool {
        self.finished
    }
}
