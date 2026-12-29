//! 연결 하나와 그 결과 스트림. 연결 스레드에 요청을 보내고 답을 기다린다.

use std::sync::Arc;
use std::sync::mpsc::Sender;

use dadb_core::{
    CancelHandle, ChunkLimit, ColumnInfo, ColumnMeta, CommandOutcome, CommitMode, Connection, Ddl,
    DdlTarget, Execution, FoundName, GroupParent, MaintenanceTool, NameQuery, NameScope,
    ObjectGroup, ObjectInfo, ObjectScope, PlanMode, QueryError, ReferencingKey, RelationDetails,
    RelationInfo, ResultChunk, ResultStream, SchemaInfo, SchemaMap, SchemaOutline, SqlDialect,
    TableShape, TransactionStatus, TransactionWatch, Transport, begins_implicitly,
};
use tokio::sync::oneshot;

use crate::cancel::DuckDbCancelHandle;
use crate::engine::{Fault, Session};
use crate::error::{query_error, worker_gone};
use crate::worker::{Executed, OpenResult, Request};
use crate::{catalog, ddl, maintenance, outline};

pub(crate) struct DuckDbConnection {
    requests: Sender<Request>,
    cancel: Arc<DuckDbCancelHandle>,
    /// 연결 스레드가 답을 보내기 전마다 맞춘다.
    transaction: Arc<TransactionWatch>,
    /// 커밋 방식(#63). 수동이면 트랜잭션 밖의 문장 앞에 연결 스레드가 `BEGIN`을 실행한다.
    commit: CommitMode,
}

impl DuckDbConnection {
    pub(crate) fn new(
        requests: Sender<Request>,
        cancel: Arc<DuckDbCancelHandle>,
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
        query: impl FnOnce(&Session) -> Result<T, Fault> + Send + 'static,
    ) -> Result<T, QueryError> {
        let marks = Arc::clone(self.cancel.marks());
        let transaction = Arc::clone(&self.transaction);
        let id = marks.issue();
        let (reply, answer) = oneshot::channel();
        let job = Box::new(move |session: &Session| {
            let found = if marks.is_cancelled(id) {
                Err(QueryError::Cancelled)
            } else {
                query(session).map_err(|fault| {
                    // 엔진은 앱이 실행한 조회의 오류로도 열린 트랜잭션을 못 쓰게 한다.
                    if transaction.get() == TransactionStatus::InTransaction {
                        transaction.set(TransactionStatus::Failed);
                    }
                    query_error(&fault, "", marks.is_cancelled(id))
                })
            };
            let _ = reply.send(found);
        });
        self.requests
            .send(Request::Run { job })
            .map_err(|_| worker_gone())?;
        answer.await.map_err(|_| worker_gone())?
    }
}

impl Drop for DuckDbConnection {
    /// 실행 중인 문장을 멈춘다. 그대로 두면 문장이 끝날 때까지 파일이 열려 있다. 커밋하지 않은 트랜잭션은 연결 스레드가 연결을 닫을 때
    /// 되돌려진다.
    fn drop(&mut self) {
        self.cancel.stop();
    }
}

#[async_trait::async_trait]
impl Connection for DuckDbConnection {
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
        let begin = self.commit == CommitMode::Manual && begins_implicitly(sql, SqlDialect::DuckDb);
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
            Executed::Rows { columns, result } => Execution::Rows(Box::new(DuckDbResultStream {
                _connection: self,
                columns,
                result,
                finished: false,
            })),
            Executed::Command {
                rows_affected,
                rolled_back,
            } => Execution::Command {
                rows_affected,
                outcome: if rolled_back {
                    CommandOutcome::CommitRolledBack
                } else {
                    CommandOutcome::Done
                },
            },
        })
    }

    async fn explain(&mut self, sql: &str, mode: PlanMode) -> Result<Execution<'_>, QueryError> {
        let prefix = match mode {
            PlanMode::Estimate => "EXPLAIN (FORMAT json) ",
            PlanMode::Measure => "EXPLAIN (ANALYZE, FORMAT json) ",
        };
        self.execute(&format!("{prefix}{sql}"))
            .await
            .map_err(|err| err.after_prefix(prefix))
    }

    async fn schemas(&mut self) -> Result<Vec<SchemaInfo>, QueryError> {
        self.lookup(catalog::schemas).await
    }

    async fn relations(&mut self, schema: &str) -> Result<Vec<RelationInfo>, QueryError> {
        let schema = schema.to_owned();
        self.lookup(move |session| catalog::relations(session, &schema))
            .await
    }

    async fn columns(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Vec<ColumnMeta>, QueryError> {
        let (schema, relation) = (schema.to_owned(), relation.to_owned());
        self.lookup(move |session| catalog::columns(session, &schema, &relation))
            .await
    }

    async fn search_path(&mut self) -> Result<Vec<SchemaInfo>, QueryError> {
        self.lookup(catalog::search_path).await
    }

    fn object_groups(&self, parent: GroupParent) -> &'static [ObjectGroup] {
        catalog::object_groups(parent)
    }

    async fn objects(
        &mut self,
        scope: ObjectScope<'_>,
        group: ObjectGroup,
    ) -> Result<Vec<ObjectInfo>, QueryError> {
        match scope {
            ObjectScope::Schema(schema) => {
                let schema = schema.to_owned();
                self.lookup(move |session| catalog::schema_objects(session, &schema, group))
                    .await
            }
            ObjectScope::Relation { schema, relation } => {
                let (schema, relation) = (schema.to_owned(), relation.to_owned());
                self.lookup(move |session| {
                    catalog::relation_objects(session, &schema, &relation, group)
                })
                .await
            }
        }
    }

    async fn referencing_keys(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Vec<ReferencingKey>, QueryError> {
        let (schema, relation) = (schema.to_owned(), relation.to_owned());
        self.lookup(move |session| catalog::referencing_keys(session, &schema, &relation))
            .await
    }

    async fn find_names(&mut self, query: NameQuery<'_>) -> Result<Vec<FoundName>, QueryError> {
        let (text, limit) = (query.text.to_owned(), query.limit);
        self.lookup(move |session| {
            let query = NameQuery { text: &text, limit };
            catalog::find_names(session, query)
        })
        .await
    }

    fn name_scope(&self, group: ObjectGroup) -> NameScope {
        catalog::name_scope(group)
    }

    async fn ddl(&mut self, target: DdlTarget<'_>) -> Result<Ddl, QueryError> {
        let wanted = ddl::Wanted::of(target);
        self.lookup(move |session| ddl::ddl(session, &wanted)).await
    }

    async fn relation_details(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Option<RelationDetails>, QueryError> {
        let (schema, relation) = (schema.to_owned(), relation.to_owned());
        self.lookup(move |session| ddl::relation_details(session, &schema, &relation))
            .await
    }

    async fn table_shape(
        &mut self,
        schema: &str,
        table: &str,
    ) -> Result<Option<TableShape>, QueryError> {
        let (schema, table) = (schema.to_owned(), table.to_owned());
        self.lookup(move |session| ddl::table_shape(session, &schema, &table))
            .await
    }

    async fn schema_map(&mut self, schema: &str) -> Result<SchemaMap, QueryError> {
        let schema = schema.to_owned();
        self.lookup(move |session| catalog::schema_map(session, &schema))
            .await
    }

    async fn schema_outline(
        &mut self,
        schema: &str,
        relation: Option<&str>,
    ) -> Result<SchemaOutline, QueryError> {
        let (schema, relation) = (schema.to_owned(), relation.map(str::to_owned));
        self.lookup(move |session| outline::schema_outline(session, &schema, relation.as_deref()))
            .await
    }

    fn maintenance(&self) -> Vec<MaintenanceTool> {
        maintenance::TOOLS.to_vec()
    }
}

struct DuckDbResultStream<'c> {
    /// 결과가 열린 동안 연결을 쓰지 못하게 한다.
    _connection: &'c mut DuckDbConnection,
    columns: Arc<[ColumnInfo]>,
    result: OpenResult,
    /// 끝이나 오류를 이미 돌려받았다.
    finished: bool,
}

#[async_trait::async_trait]
impl ResultStream for DuckDbResultStream<'_> {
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
