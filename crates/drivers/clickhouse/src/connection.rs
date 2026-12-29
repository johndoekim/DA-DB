//! 연결 하나. 문장마다 HTTP 요청 하나를 보낸다.

use std::sync::Arc;
use std::time::{Duration, Instant};

use dadb_core::{
    Activity, CancelHandle, ColumnMeta, CommandOutcome, CommitMode, Connection, Ddl, DdlTarget,
    Execution, FoundName, GroupParent, NameQuery, NameScope, ObjectGroup, ObjectInfo, ObjectScope,
    PlanMode, ProductVersion, QueryError, ReferencingKey, RelationDetails, RelationInfo,
    SchemaInfo, SchemaMap, SchemaOutline, ServerError, SessionKey, SessionStop, SessionTools,
    StopOutcome, TableShape, TransactionWatch, Transport, tr, tr_format,
};

use crate::activity;
use crate::cancel::{ClickHouseCancelHandle, Running};
use crate::catalog;
use crate::client::{Client, Failure};
use crate::ddl;
use crate::error::{SESSION_NOT_FOUND, cut_reason, unexpected};
use crate::exchange::{End, Exchange};
use crate::http::Head;
use crate::login::{Context, Established, Server};
use crate::outline;
use crate::rows::Rows;
use crate::session::SESSION_LOCKED;
use crate::stream::RowStream;

/// 문장이 형식을 정하지 않았을 때 결과를 받는 형식.
const ROWS: &str = "RowBinaryWithNamesAndTypes";

/// 버린 문장이 서버에서 멈추기를 기다리는 시간. 버릴 때 서버에 멈추라고 했으므로([`Running`]) 대개 바로 풀린다.
const UNLOCK_WAIT: Duration = Duration::from_secs(10);
const UNLOCK_AGAIN: Duration = Duration::from_millis(30);

/// 문법이 틀렸다.
const SYNTAX_ERROR: i32 = 62;

/// 서버가 문장을 멈췄다. 이 연결의 취소뿐 아니라 관리자가 멈춘 것도 이 번호다.
const QUERY_CANCELLED: i32 = 394;

pub(crate) struct ClickHouseConnection {
    pub(crate) client: Client,
    context: Context,
    server: Server,
    /// 지금까지 보낸 문장 수. 문장의 이름을 짓는다.
    sent: u64,
    cancel: Arc<ClickHouseCancelHandle>,
    /// 트랜잭션이 없어 늘 쉬는 상태다.
    transaction: Arc<TransactionWatch>,
}

impl ClickHouseConnection {
    pub(crate) fn new(established: Established) -> Self {
        let Established {
            client,
            context,
            server,
        } = established;
        Self {
            cancel: Arc::new(ClickHouseCancelHandle::new(client.killer())),
            client,
            context,
            server,
            sent: 0,
            transaction: Arc::default(),
        }
    }

    /// 서버의 오류를 문장의 에러로 바꾼다. 취소를 요청한 뒤에 멈춘 것은 오류가 아니라 취소다.
    pub(crate) fn failure(&self, err: ServerError) -> QueryError {
        match err.native_code {
            Some(QUERY_CANCELLED) if self.cancel.was_requested() => QueryError::Cancelled,
            Some(SESSION_NOT_FOUND) => QueryError::ConnectionLost(
                tr!(
                    "서버의 세션이 끝났습니다. 서버가 다시 시작했거나 연결을 오래 쓰지 않았습니다",
                    "The server session ended. The server restarted, or the connection was idle \
                     for too long"
                )
                .into(),
            ),
            _ => QueryError::Server(err),
        }
    }

    /// 문장을 보내고 답의 머리까지 받는다. 앞에서 버린 문장이 아직 세션을 잠그고 있으면 풀릴 때까지 기다린다.
    async fn send(&mut self, sql: &str) -> Result<Answer, QueryError> {
        self.sent += 1;
        let query = format!("{}-{}", self.context.name, self.sent);
        let Some(running) = self.cancel.begin(query.clone()) else {
            return Err(QueryError::Cancelled);
        };
        let mut params = self.context.params(ROWS);
        params.push(("query_id", &query));
        let began = Instant::now();
        loop {
            let sent = tokio::select! {
                sent = self.client.send(sql, &params) => sent,
                () = running.unanswered() => return Err(QueryError::Cancelled),
            };
            let failure = match sent {
                Ok((exchange, head)) => {
                    return Ok(Answer {
                        exchange,
                        head,
                        running,
                    });
                }
                Err(failure) => failure,
            };
            if let Failure::Server(err) = &failure
                && err.native_code == Some(SESSION_LOCKED)
            {
                if self.cancel.was_requested() {
                    running.over();
                    return Err(QueryError::Cancelled);
                }
                if began.elapsed() < UNLOCK_WAIT {
                    tokio::time::sleep(UNLOCK_AGAIN).await;
                    continue;
                }
                running.over();
                return Err(unexpected(tr!(
                    "앞에서 닫은 결과의 문장이 서버에서 아직 멈추지 않았습니다. 잠시 뒤 다시 실행하세요",
                    "The statement of the result you closed is still running on the server. Try \
                     again in a moment"
                )));
            }
            running.over();
            return Err(match failure {
                Failure::Foreign(text) => unexpected(text),
                other => match other.into_cause() {
                    Ok(cause) => QueryError::ConnectionLost(cause),
                    Err(err) => self.failure(err),
                },
            });
        }
    }

    /// 답을 모양에 맞게 읽는다. 열이 없는 문장은 형식을 알리지 않고, 문장에 `FORMAT`이 있으면 그 형식으로 온다.
    async fn answer(&mut self, answer: Answer) -> Result<Execution<'_>, QueryError> {
        let head = &answer.head;
        let tag = head.get("x-clickhouse-exception-tag");
        let rows = match head.get("x-clickhouse-format") {
            None | Some("Null") => return self.command_done(answer).await,
            Some(ROWS) => Rows::values(self.context.json_form(), tag),
            Some(format) if head.is_binary() => {
                return Err(unexpected(tr_format!(
                    "{format} 형식의 결과는 표시할 수 없습니다. FORMAT 절을 빼고 실행하세요",
                    "Results in the {format} format cannot be shown. Run the statement without \
                     the FORMAT clause"
                )));
            }
            Some(format) => Rows::lines(format, tag),
        };
        let stream = RowStream::open(self, answer.exchange, answer.running, rows).await?;
        Ok(Execution::Rows(Box::new(stream)))
    }

    /// 열이 없는 문장의 끝을 본다. 본문은 비어 있다.
    async fn command_done(&mut self, answer: Answer) -> Result<Execution<'_>, QueryError> {
        let Answer {
            exchange,
            head,
            running,
        } = answer;
        tokio::select! {
            _ = exchange.rest(0) => {}
            () = running.unanswered() => return Err(QueryError::Cancelled),
        }
        running.over();
        match exchange.end() {
            Some(End::Whole) => self.client.keep(&exchange),
            end => return Err(QueryError::ConnectionLost(cut_reason(end))),
        }
        Ok(Execution::Command {
            rows_affected: head.get("x-clickhouse-summary").and_then(written_rows),
            outcome: CommandOutcome::Done,
        })
    }
}

/// 서버는 세션을 한 시간까지 둔다. 임시 테이블이 그동안 메모리에 남지 않게 닫는다.
impl Drop for ClickHouseConnection {
    fn drop(&mut self) {
        if let Some(session) = self.context.session() {
            session.close(self.client.killer());
        }
    }
}

/// 성공으로 시작한 답. 본문은 오는 중이다.
struct Answer {
    exchange: Exchange,
    head: Head,
    running: Running,
}

/// 문장이 넣은 행 수. 넣지 않은 문장(DDL, 뒤에서 도는 `ALTER … UPDATE`)이면 0이 오는데, 바뀐 행이 없다는 뜻이 아니라
/// 서버가 세지 않은 것이므로 `None`으로 둔다.
fn written_rows(summary: &str) -> Option<u64> {
    let (_, rest) = summary.split_once("\"written_rows\":\"")?;
    let (count, _) = rest.split_once('"')?;
    count.parse().ok().filter(|count| *count > 0)
}

/// `prefix`를 붙여 보낸 문장의 에러 위치를 원래 문장의 위치로 바꾼다.
fn after_prefix(err: QueryError, prefix: &str) -> QueryError {
    match err {
        QueryError::Server(mut err) => {
            let added = u32::try_from(prefix.len()).unwrap_or(u32::MAX);
            err.position = err
                .position
                .and_then(|at| at.checked_sub(added))
                .filter(|at| *at > 0);
            QueryError::Server(err)
        }
        other => other,
    }
}

#[async_trait::async_trait]
impl Connection for ClickHouseConnection {
    fn transport(&self) -> Transport {
        self.client.transport()
    }

    fn server_version(&self) -> Option<ProductVersion> {
        self.server.product()
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        Arc::clone(&self.cancel) as Arc<dyn CancelHandle>
    }

    fn transaction_watch(&self) -> Arc<TransactionWatch> {
        Arc::clone(&self.transaction)
    }

    fn commit_mode(&self) -> CommitMode {
        CommitMode::Auto
    }

    /// 화면은 이 방언에 커밋 방식을 보이지 않는다. 손으로 고친 연결 목록에서만 수동이 올 수 있다.
    async fn set_commit_mode(&mut self, mode: CommitMode) -> Result<(), QueryError> {
        match mode {
            CommitMode::Auto => Ok(()),
            CommitMode::Manual => Err(unexpected(tr!(
                "ClickHouse에는 트랜잭션이 없어 수동 커밋을 쓸 수 없습니다",
                "ClickHouse has no transactions, so manual commit is not available"
            ))),
        }
    }

    async fn execute(&mut self, sql: &str) -> Result<Execution<'_>, QueryError> {
        let answer = self.send(sql).await?;
        self.answer(answer).await
    }

    /// 계획은 글로 온다. 재는 문장은 새 서버에만 있다. 옛 서버는 그것을 문법 오류로 답하므로 어림한 계획을 준다.
    async fn explain(&mut self, sql: &str, mode: PlanMode) -> Result<Execution<'_>, QueryError> {
        const MEASURE: &str = "EXPLAIN ANALYZE ";
        const ESTIMATE: &str = "EXPLAIN indexes = 1 ";
        if mode == PlanMode::Measure {
            match self.send(&format!("{MEASURE}{sql}")).await {
                Err(QueryError::Server(err)) if err.native_code == Some(SYNTAX_ERROR) => {}
                Err(err) => return Err(after_prefix(err, MEASURE)),
                Ok(answer) => return self.answer(answer).await,
            }
        }
        let sent = self.send(&format!("{ESTIMATE}{sql}")).await;
        let answer = sent.map_err(|err| after_prefix(err, ESTIMATE))?;
        self.answer(answer).await
    }

    fn session_tools(&self) -> SessionTools {
        SessionTools::Cancel
    }

    async fn activity(&mut self) -> Result<Activity, QueryError> {
        activity::activity(self).await
    }

    /// 쿼리를 멈추는 것뿐이다([`SessionTools::Cancel`]).
    async fn stop_session(
        &mut self,
        key: &SessionKey,
        _stop: SessionStop,
    ) -> Result<StopOutcome, QueryError> {
        activity::stop(self, key).await
    }

    async fn schemas(&mut self) -> Result<Vec<SchemaInfo>, QueryError> {
        catalog::schemas(self).await
    }

    async fn relations(&mut self, schema: &str) -> Result<Vec<RelationInfo>, QueryError> {
        catalog::relations(self, schema).await
    }

    async fn columns(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Vec<ColumnMeta>, QueryError> {
        catalog::columns(self, schema, relation).await
    }

    async fn search_path(&mut self) -> Result<Vec<SchemaInfo>, QueryError> {
        catalog::search_path(self).await
    }

    fn object_groups(&self, parent: GroupParent) -> &'static [ObjectGroup] {
        catalog::object_groups(parent)
    }

    async fn objects(
        &mut self,
        scope: ObjectScope<'_>,
        group: ObjectGroup,
    ) -> Result<Vec<ObjectInfo>, QueryError> {
        catalog::objects(self, scope, group).await
    }

    /// 외래 키가 없다.
    async fn referencing_keys(
        &mut self,
        _schema: &str,
        _relation: &str,
    ) -> Result<Vec<ReferencingKey>, QueryError> {
        Ok(Vec::new())
    }

    async fn find_names(&mut self, query: NameQuery<'_>) -> Result<Vec<FoundName>, QueryError> {
        catalog::find_names(self, query).await
    }

    fn name_scope(&self, group: ObjectGroup) -> NameScope {
        catalog::name_scope(group)
    }

    async fn ddl(&mut self, target: DdlTarget<'_>) -> Result<Ddl, QueryError> {
        ddl::ddl(self, target).await
    }

    async fn relation_details(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Option<RelationDetails>, QueryError> {
        ddl::relation_details(self, schema, relation).await
    }

    /// 화면에서 테이블을 고치지 않는다([`DesignFeature::Tables`](dadb_core::DesignFeature::Tables)).
    async fn table_shape(
        &mut self,
        _schema: &str,
        _table: &str,
    ) -> Result<Option<TableShape>, QueryError> {
        Ok(None)
    }

    async fn schema_map(&mut self, schema: &str) -> Result<SchemaMap, QueryError> {
        catalog::schema_map(self, schema).await
    }

    async fn schema_outline(
        &mut self,
        schema: &str,
        relation: Option<&str>,
    ) -> Result<SchemaOutline, QueryError> {
        outline::schema_outline(self, schema, relation).await
    }
}

#[cfg(test)]
mod tests {
    use super::written_rows;

    #[test]
    fn only_written_rows_are_counted() {
        let summary = |count: &str| {
            format!(r#"{{"read_rows":"9","written_rows":"{count}","written_bytes":"16"}}"#)
        };
        assert_eq!(written_rows(&summary("2")), Some(2));
        assert_eq!(written_rows(&summary("0")), None);
        assert_eq!(written_rows(&summary("x")), None);
        assert_eq!(written_rows("{}"), None);
    }
}
