//! 연결 하나와 그 결과 스트림. 연결 스레드에 요청을 보내고 답을 기다린다.

use std::sync::Arc;
use std::sync::mpsc::Sender;

use dadb_core::{
    CancelHandle, ChunkLimit, ColumnInfo, ColumnMeta, CommandOutcome, CommitMode, Connection, Ddl,
    DdlTarget, Execution, FoundName, GroupParent, MaintenanceTool, NameQuery, NameScope,
    ObjectGroup, ObjectInfo, ObjectScope, PlanMode, QueryError, ReferencingKey, RelationDetails,
    RelationInfo, ResultChunk, ResultStream, SchemaInfo, SchemaMap, SchemaOutline, SqlDialect,
    TableShape, TransactionWatch, Transport, begins_implicitly,
};
use tokio::sync::oneshot;

use crate::cancel::SqliteCancelHandle;
use crate::catalog;
use crate::ddl;
use crate::error::{query_error, worker_gone};
use crate::maintenance;
use crate::outline;
use crate::worker::{Executed, OpenResult, Request};

pub(crate) struct SqliteConnection {
    requests: Sender<Request>,
    cancel: Arc<SqliteCancelHandle>,
    /// 연결 스레드가 답을 보내기 전마다 맞춘다.
    transaction: Arc<TransactionWatch>,
    /// 커밋 방식(#63). 수동이면 트랜잭션 밖의 문장 앞에 연결 스레드가 `BEGIN`을 실행한다.
    commit: CommitMode,
}

impl SqliteConnection {
    pub(crate) fn new(
        requests: Sender<Request>,
        cancel: Arc<SqliteCancelHandle>,
        transaction: Arc<TransactionWatch>,
        commit: CommitMode,
    ) -> Self {
        Self {
            requests,
            cancel,
            transaction,
            commit,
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

    fn commit_mode(&self) -> CommitMode {
        self.commit
    }

    async fn set_commit_mode(&mut self, mode: CommitMode) -> Result<(), QueryError> {
        // 엔진에 알릴 것이 없다. 다음 문장부터 `BEGIN`을 붙이거나 붙이지 않는다.
        self.commit = mode;
        Ok(())
    }

    async fn execute(&mut self, sql: &str) -> Result<Execution<'_>, QueryError> {
        let id = self.cancel.marks().issue();
        let (reply, answer) = oneshot::channel();
        let begin = self.commit == CommitMode::Manual && begins_implicitly(sql, SqlDialect::Sqlite);
        self.requests
            .send(Request::Execute {
                id,
                sql: sql.to_owned(),
                begin,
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
                fully_read: false,
            })),
            // 트랜잭션 전체를 되돌리는 에러 뒤의 COMMIT은 "트랜잭션이 없다"는 에러다. 에러 없이 롤백으로
            // 끝나는 COMMIT은 없다.
            Executed::Command { rows_affected } => Execution::Command {
                rows_affected: Some(rows_affected),
                outcome: CommandOutcome::Done,
            },
        })
    }

    /// 엔진은 단계마다 잰 값을 주지 않는다. 어느 방식이든 어림한 계획이다.
    async fn explain(&mut self, sql: &str, _: PlanMode) -> Result<Execution<'_>, QueryError> {
        const PREFIX: &str = "EXPLAIN QUERY PLAN ";
        self.execute(&format!("{PREFIX}{sql}"))
            .await
            .map_err(|err| err.after_prefix(PREFIX))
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

    fn maintenance(&self) -> Vec<MaintenanceTool> {
        maintenance::TOOLS.to_vec()
    }

    fn object_groups(&self, parent: GroupParent) -> &'static [ObjectGroup] {
        catalog::object_groups(parent)
    }

    async fn objects(
        &mut self,
        scope: ObjectScope<'_>,
        group: ObjectGroup,
    ) -> Result<Vec<ObjectInfo>, QueryError> {
        // SQLite에는 스키마 묶음(함수 등)이 없다.
        let ObjectScope::Relation { schema, relation } = scope else {
            return Ok(Vec::new());
        };
        let (schema, relation) = (schema.to_owned(), relation.to_owned());
        self.lookup(move |conn| catalog::objects(conn, &schema, &relation, group))
            .await
    }

    async fn referencing_keys(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Vec<ReferencingKey>, QueryError> {
        let (schema, relation) = (schema.to_owned(), relation.to_owned());
        self.lookup(move |conn| catalog::referencing_keys(conn, &schema, &relation))
            .await
    }

    async fn find_names(&mut self, query: NameQuery<'_>) -> Result<Vec<FoundName>, QueryError> {
        let (text, limit) = (query.text.to_owned(), query.limit);
        self.lookup(move |conn| catalog::find_names(conn, NameQuery { text: &text, limit }))
            .await
    }

    fn name_scope(&self, group: ObjectGroup) -> NameScope {
        catalog::name_scope(group)
    }

    async fn ddl(&mut self, target: DdlTarget<'_>) -> Result<Ddl, QueryError> {
        let wanted = ddl::Wanted::of(target);
        self.lookup(move |conn| ddl::ddl(conn, &wanted)).await
    }

    async fn relation_details(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Option<RelationDetails>, QueryError> {
        let (schema, relation) = (schema.to_owned(), relation.to_owned());
        self.lookup(move |conn| ddl::relation_details(conn, &schema, &relation))
            .await
    }

    async fn table_shape(
        &mut self,
        schema: &str,
        table: &str,
    ) -> Result<Option<TableShape>, QueryError> {
        let (schema, table) = (schema.to_owned(), table.to_owned());
        self.lookup(move |conn| ddl::table_shape(conn, &schema, &table))
            .await
    }

    async fn schema_map(&mut self, schema: &str) -> Result<SchemaMap, QueryError> {
        let schema = schema.to_owned();
        self.lookup(move |conn| catalog::schema_map(conn, &schema))
            .await
    }

    async fn schema_outline(
        &mut self,
        schema: &str,
        relation: Option<&str>,
    ) -> Result<SchemaOutline, QueryError> {
        let (schema, relation) = (schema.to_owned(), relation.map(str::to_owned));
        self.lookup(move |conn| outline::schema_outline(conn, &schema, relation.as_deref()))
            .await
    }
}

struct SqliteResultStream<'c> {
    /// 결과가 열린 동안 연결을 쓰지 못하게 한다.
    _connection: &'c mut SqliteConnection,
    columns: Arc<[ColumnInfo]>,
    result: OpenResult,
    /// 끝이나 에러를 이미 돌려받았다.
    finished: bool,
    /// 남은 행을 모두 미리 읽어 두었다(28-8).
    fully_read: bool,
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
                self.fully_read = chunk.read_all;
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

    fn fully_read(&self) -> bool {
        self.fully_read
    }
}
