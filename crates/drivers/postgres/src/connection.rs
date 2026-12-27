//! 연결 하나와 그 결과 스트림.

use std::error::Error;
use std::pin::{Pin, pin};
use std::sync::Arc;

use dadb_core::{
    Activity, BoxError, CancelHandle, ChunkLimit, ClientCopy, ColumnInfo, ColumnMeta, ColumnOrigin,
    CommandOutcome, CommitMode, Connection, DatabaseInfo, DatabaseWatch, Ddl, DdlTarget, Execution,
    FoundName, GroupParent, MaintenanceTool, MessageLog, NameQuery, NameScope, ObjectGroup,
    ObjectInfo, ObjectScope, OriginName, OtherDatabases, PlanMode, ProductVersion, QueryError,
    ReferencingKey, RelationDetails, RelationInfo, ResultChunk, ResultStream, SchemaInfo,
    SchemaMap, SchemaOutline, SessionKey, SessionStop, SessionTools, SqlDialect, StatusGraph,
    StatusSample, StopOutcome, TableShape, Text, TransactionStatus, TransactionWatch, Transport,
    begins_implicitly, client_copy, is_commit, is_undoable_read, tr, tr_format,
};
use futures_util::StreamExt as _;
use futures_util::future::join;
use tokio_postgres::types::{FromSql, ToSql, Type};
use tokio_postgres::{Client, Column, RowStream, SimpleQueryMessage, Statement};
use tokio_postgres_rustls::MakeRustlsConnect;

use crate::activity;
use crate::cancel::{CancelTarget, PgCancelHandle};
use crate::catalog;
use crate::copy_out;
use crate::ddl;
use crate::decode::{Decoder, decoder_for, needs_money_scale};
use crate::error::{Heard, query_error};
use crate::maintenance;
use crate::outline;
use crate::read_point::{Prelude, ReadPoint, prelude};
use crate::ready::ReadyLog;
use crate::status;

/// 묶음 버퍼를 미리 잡을 때의 최대 행 수. 행 한도가 비정상적으로 커도 미리 잡는 메모리를
/// 이만큼으로 막는다. 앱은 1,000행씩 부른다.
pub(crate) const PREALLOC_MAX_ROWS: usize = 10_000;

/// 지금(마지막) 문장으로 무엇을 묻는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asking {
    /// 문장의 결과.
    Result,
    /// 문장의 실행 계획(#163).
    Plan,
}

pub(crate) struct PgConnection {
    pub(crate) client: Client,
    pub(crate) cancel: Arc<PgCancelHandle>,
    transport: Transport,
    /// 소켓에서 엿본 트랜잭션 상태(`ready.rs`).
    pub(crate) ready: Arc<ReadyLog>,
    /// 읽기 앞에 둔 저장점(`read_point.rs`, #122).
    pub(crate) read_point: ReadPoint,
    pub(crate) asking: Asking,
    /// 커밋 방식(#63). 수동이면 트랜잭션 밖의 문장 앞에 `BEGIN`을 보낸다.
    commit: CommitMode,
    /// 실행 중에 온 서버 메시지(#155). 연결 작업이 넣는다.
    messages: Arc<MessageLog>,
    /// 연결한 DB의 이름(#161). PostgreSQL 연결의 DB는 바뀌지 않는다.
    database: Arc<DatabaseWatch>,
    /// 서버가 인사하며 알린 버전(#171).
    server: Option<ProductVersion>,
}

impl PgConnection {
    /// 연결마다 커밋 방식, DB 이름, 서버 버전을 받는다.
    pub(crate) fn new(
        client: Client,
        tls: MakeRustlsConnect,
        transport: Transport,
        target: CancelTarget,
        ready: Arc<ReadyLog>,
        (commit, database, server): (CommitMode, &str, Option<ProductVersion>),
        heard: Arc<Heard>,
    ) -> Self {
        let messages = Arc::clone(heard.messages());
        let cancel = Arc::new(PgCancelHandle::new(
            client.cancel_token(),
            tls,
            target,
            heard,
        ));
        Self {
            client,
            cancel,
            transport,
            ready,
            read_point: ReadPoint::new(),
            asking: Asking::Result,
            commit,
            messages,
            database: Arc::new(DatabaseWatch::new(database)),
            server,
        }
    }

    /// 새 문장을 보내기 전에 부른다(27-12). 끝까지 읽지 않고 놓은 결과가 있으면 그 남은 응답이 다 올 때까지
    /// 기다린다. `tokio-postgres`는 놓은 결과의 남은 응답을 연결 작업이 버리고 새 요청은 곧바로 보낸다. 서버는 요청
    /// 순서대로 답하므로 빈 단순 질의의 답이 오면 앞 결과는 끝났다. 놓은 결과가 없으면 왕복하지 않는다.
    ///
    /// 그사이 누른 취소는 이 문장의 것이다(세션이 문장을 시작하기 전에 표시를 지웠다). 그 취소는 앞 문장에 닿았으므로,
    /// 표시가 있으면 이 문장은 보내지 않고 취소로 끝낸다.
    ///
    /// 놓은 결과나 끝맺는 도중에 버린 읽기가 되돌릴 수 있는 것이었고 트랜잭션을 실패시켰으면 까닭과 상관없이 되돌린다.
    /// 사용자가 보지 못한 에러로 트랜잭션을 잃지 않는다(#122).
    async fn before_send(&self) -> Result<(), QueryError> {
        // 붙잡은 실패가 남아 있으면 앞 읽기를 끝맺지 못했다. 그 상태가 늦어도 끝까지 기다려야 되돌릴 수 있다.
        let emptied = if self.ready.take_abandoned() || self.ready.holds_failure() {
            let result = self
                .client
                .batch_execute("")
                .await
                .map_err(|err| query_error(err, &self.cancel));
            settled(result, &self.ready).await
        } else {
            Ok(())
        };
        if self.ready.holds_failure() {
            self.undo_read().await;
            self.ready.release_failure();
        }
        emptied?;
        self.cancel.refuse_if_requested()
    }

    /// 수동 커밋에서 이 문장 앞에 `BEGIN`을 보낼지(psql `AUTOCOMMIT off`와 같다). 트랜잭션 밖(`I`)이거나 상태를 알 수
    /// 없을 때(경계를 잃음) 보낸다. 이미 트랜잭션 안이면 서버는 `BEGIN`에 경고만 낸다. 실패한 트랜잭션에서는
    /// 보내지 않는다(어차피 거절된다).
    fn needs_begin(&self, sql: &str) -> bool {
        self.commit == CommitMode::Manual
            && (self.ready.is_blind() || self.ready.server_status() == TransactionStatus::Idle)
            && begins_implicitly(sql, SqlDialect::Postgres)
    }

    /// 이 문장 앞에 보낼 것(`BEGIN`, 저장점, `read_point.rs`)을 정한다. 되돌릴 수 있는 읽기를 트랜잭션 안에서 실행하면
    /// 그동안의 실패를 붙잡는다.
    fn prepare_transaction(&self, sql: &str) -> Prelude {
        let begin = self.needs_begin(sql);
        let inside = !self.ready.is_blind()
            && self.ready.server_status() == TransactionStatus::InTransaction;
        let undoable = (begin || inside) && is_undoable_read(sql);
        let prelude = prelude(begin, inside, self.read_point.get(), undoable);
        if undoable {
            self.ready.hold_failure();
        }
        prelude
    }

    /// 문장 앞의 것을 보낸다. 보낼 것이 없으면 왕복하지 않는다.
    async fn send_prelude(&self, prelude: Prelude) -> Result<(), QueryError> {
        if let Some(sql) = prelude.sql {
            self.client
                .batch_execute(sql)
                .await
                .map_err(|err| query_error(err, &self.cancel))?;
        }
        self.read_point.set(prelude.point);
        Ok(())
    }

    /// 준비한 문장을 실행한다. 준비한 뒤 결과 열이 바뀌었으면 앞서 정한 해석기로 읽을 수 없으므로 에러다. 실행 앞에
    /// 끼운 준비(`unnamed.rs`)의 응답은 `query_raw`가 돌아오기 전에 온다.
    async fn run(&self, statement: &Statement) -> Result<RowStream, QueryError> {
        self.ready.take_columns_changed();
        let rows = settled(
            self.client
                .query_raw(statement, std::iter::empty::<&(dyn ToSql + Sync)>())
                .await
                .map_err(|err| query_error(err, &self.cancel)),
            &self.ready,
        )
        .await?;
        if self.ready.take_columns_changed() {
            self.ready.abandon();
            return Err(unexpected(COLUMNS_CHANGED.get()));
        }
        Ok(rows)
    }

    /// 문장을 보내고 결과를 연다. 행을 더 받을 것이 없으면 문장을 끝맺는다([`Self::end_read`]).
    async fn open(&self, sql: &str, copy: Option<ClientCopy>) -> Result<Execution<'_>, QueryError> {
        let result = self.start(sql, copy).await;
        match &result {
            // 더 받을 행이 있다. 끝은 결과 스트림이 알린다.
            Ok(Execution::Rows(rows)) if !rows.finished() => {}
            Ok(_) => self.end_read(None).await,
            Err(err) => self.end_read(Some(err)).await,
        }
        result
    }

    /// 문장을 보내고 결과를 연다. 끝난 뒤의 일(되돌리기, 상태 칸)은 부른 쪽이 한다.
    async fn start(
        &self,
        sql: &str,
        copy: Option<ClientCopy>,
    ) -> Result<Execution<'_>, QueryError> {
        self.before_send().await?;
        let to_query_error = |err| query_error(err, &self.cancel);
        let prelude = self.prepare_transaction(sql);
        if copy == Some(ClientCopy::ToStdout) {
            settled(self.send_prelude(prelude).await, &self.ready).await?;
            return copy_out::execute(self, sql).await;
        }

        // prepare로 열 정보를 먼저 얻는다. 왕복 한 번으로 실행하는 방식(query_typed_raw)은 쓰지 않는다.
        // - 처음 보는 사용자 정의 타입의 열이 있으면, 같은 연결로 타입을 조회하는 응답이 이 결과 뒤에 줄을
        //   서서 큰 결과(수만 행)에서 멈춘다.
        // - 결과 스트림이 열 정보를 내주지 않아, 행이 없는 결과는 열을 알 수 없다.
        // - money 소수 자리 질의는 열 타입을 실행 전에 알아야 끼울 수 있다.
        // 준비와 실행이 풀러 뒤의 다른 서버 연결로 가도 되게 소켓 층이 이름을 없애고 실행 앞에 준비를 끼운다
        // (`unnamed.rs`, #117).
        // 문장 앞에 보낼 것은 준비와 이어 보내 왕복을 늘리지 않는다. 앞의 것이 실패하면 준비도 실패하므로 앞의 에러를 먼저
        // 본다.
        let (before, statement) = join(self.send_prelude(prelude), self.client.prepare(sql)).await;
        settled(before, &self.ready).await?;
        let statement = settled(statement.map_err(to_query_error), &self.ready).await?;
        // 매개변수 값을 넣을 방법이 없다. 서버에서 실행하기 전에 막는다.
        if !statement.params().is_empty() {
            return Err(QueryError::ParametersUnsupported {
                count: statement.params().len(),
            });
        }
        // money는 서버 locale의 소수 자리를 알아야 읽는다. 세션에서 `lc_monetary`를 바꿀 수 있어 실행마다
        // 묻는다. money가 든 열이 있을 때만 왕복이 한 번 는다.
        let money_scale = if statement
            .columns()
            .iter()
            .any(|column| needs_money_scale(column.type_()))
        {
            let scale = money_scale(&self.client).await.map_err(|err| match err {
                MoneyScaleError::Query(err) => to_query_error(err),
                MoneyScaleError::BadScale(scale) => unexpected(tr_format!(
                    "money 소수 자리가 범위를 벗어났습니다: {}",
                    "The number of decimal places for money is out of range: {}",
                    scale.as_deref().unwrap_or(tr!("(없음)", "(none)"))
                )),
            });
            Some(settled(scale, &self.ready).await?)
        } else {
            None
        };
        let decoders: Box<[Decoder]> = statement
            .columns()
            .iter()
            .map(|column| decoder_for(column.type_(), money_scale))
            .collect();
        let columns = result_columns(statement.columns(), &decoders);
        self.cancel.refuse_if_requested()?;
        let rows = self.run(&statement).await?;

        if columns.is_empty() {
            let mut rows = pin!(rows);
            while let Some(row) = rows.next().await {
                settled(row.map_err(to_query_error), &self.ready).await?;
            }
            // 스트림은 이 문장의 `ReadyForQuery`에서 끝나므로 관찰기의 마지막 응답 주기가 이 문장의 실행 주기다.
            // 태그 `ROLLBACK`은 롤백 문장도 내므로 커밋 문장일 때만 알린다.
            let outcome =
                if self.ready.last_cycle_rolled_back() && is_commit(sql, SqlDialect::Postgres) {
                    CommandOutcome::CommitRolledBack
                } else {
                    CommandOutcome::Done
                };
            // 행 수가 없는 태그(`COMMIT`, `CREATE TABLE` 등)는 `tokio-postgres`가 0행으로 바꾼다. 행 수 없이 알린다(53-1).
            let rows_affected = if self.ready.last_cycle_uncounted() {
                None
            } else {
                rows.rows_affected()
            };
            return Ok(Execution::Command {
                rows_affected,
                outcome,
            });
        }
        Ok(Execution::Rows(Box::new(PgResultStream {
            rows: Box::pin(rows),
            columns,
            decoders,
            conn: self,
            state: StreamState::Open,
            failure: None,
        })))
    }
}

/// 서버가 돌려준 에러(취소 포함)면, 돌려주기 전에 그 에러 응답 뒤의 `ReadyForQuery`를 기다린다
/// ([`ReadyLog::settle`]). 서버는 에러 응답을 먼저 내보내므로 `tokio-postgres`가 에러를 돌려줄 때 상태가 아직 오지
/// 않았을 수 있다. 연결이 끊긴 에러처럼 더 올 것이 없는 에러는 기다리지 않는다.
pub(crate) async fn settled<T>(
    result: Result<T, QueryError>,
    ready: &ReadyLog,
) -> Result<T, QueryError> {
    if result.as_ref().is_err_and(from_server) {
        ready.settle().await;
    }
    result
}

/// 서버가 에러 응답으로 끝낸 것인지. 그 뒤에 `ReadyForQuery`가 온다.
pub(crate) fn from_server(err: &QueryError) -> bool {
    matches!(err, QueryError::Server(_) | QueryError::Cancelled)
}

/// 결과를 읽다 에러가 났다. 서버가 끝낸 에러(서버 에러, 취소, 끊김)가 아니면(값 해석 실패 등) 서버는 남은 행을 아직
/// 보내고 있으므로 놓은 결과로 적는다. 다음 문장이 그 끝을 기다린다(27-12, [`ReadyLog::abandon`]).
pub(crate) fn note_read_error(err: &QueryError, ready: &ReadyLog) {
    if !matches!(
        err,
        QueryError::Server(_) | QueryError::Cancelled | QueryError::ConnectionLost(_)
    ) {
        ready.abandon();
    }
}

#[async_trait::async_trait]
impl Connection for PgConnection {
    fn transport(&self) -> Transport {
        self.transport
    }

    fn server_version(&self) -> Option<ProductVersion> {
        self.server
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        Arc::clone(&self.cancel) as Arc<dyn CancelHandle>
    }

    fn transaction_watch(&self) -> Arc<TransactionWatch> {
        self.ready.watch()
    }

    fn database_watch(&self) -> Option<Arc<DatabaseWatch>> {
        Some(Arc::clone(&self.database))
    }

    fn message_log(&self) -> Option<Arc<MessageLog>> {
        Some(Arc::clone(&self.messages))
    }

    fn commit_mode(&self) -> CommitMode {
        self.commit
    }

    async fn set_commit_mode(&mut self, mode: CommitMode) -> Result<(), QueryError> {
        // 서버에 알릴 것이 없다. 다음 문장부터 `BEGIN`을 붙이거나 붙이지 않는다.
        self.commit = mode;
        Ok(())
    }

    async fn execute(&mut self, sql: &str) -> Result<Execution<'_>, QueryError> {
        self.asking = Asking::Result;
        // 취소 표시는 세션이 문장을 시작하기 전에 `CancelHandle::reset`으로 지운다.
        // STDIN COPY는 보낼 데이터가 없고 binary STDOUT은 글자로 보일 수 없다. 일반 실행 경로로 보내면 연결이 COPY
        // 상태에 묶인다. 글자 STDOUT은 따로 받는다(#82).
        let copy = client_copy(sql, SqlDialect::Postgres);
        if let Some(
            refused @ (ClientCopy::FromStdin
            | ClientCopy::BinaryToStdout
            | ClientCopy::OtherEncodingToStdout),
        ) = copy
        {
            return Err(QueryError::ClientCopy(refused));
        }
        self.open(sql, copy).await
    }

    async fn explain(&mut self, sql: &str, mode: PlanMode) -> Result<Execution<'_>, QueryError> {
        let prefix = match mode {
            PlanMode::Estimate => "EXPLAIN (VERBOSE, FORMAT JSON) ",
            PlanMode::Measure => "EXPLAIN (ANALYZE, BUFFERS, VERBOSE, FORMAT JSON) ",
        };
        self.asking = Asking::Plan;
        self.open(&format!("{prefix}{sql}"), None)
            .await
            .map_err(|err| err.after_prefix(prefix))
    }

    async fn schemas(&mut self) -> Result<Vec<SchemaInfo>, QueryError> {
        catalog::schemas(&self.client, &self.cancel).await
    }

    fn other_databases(&self) -> OtherDatabases {
        OtherDatabases::Listed
    }

    async fn databases(&mut self) -> Result<Vec<DatabaseInfo>, QueryError> {
        catalog::databases(&self.client, &self.cancel).await
    }

    fn session_tools(&self) -> SessionTools {
        SessionTools::CancelAndEnd
    }

    fn status_graphs(&self) -> Vec<StatusGraph> {
        status::graphs()
    }

    async fn status_sample(&mut self) -> Result<StatusSample, QueryError> {
        status::sample(&self.client, &self.cancel, self.server).await
    }

    async fn activity(&mut self) -> Result<Activity, QueryError> {
        activity::activity(&self.client, &self.cancel).await
    }

    async fn stop_session(
        &mut self,
        key: &SessionKey,
        stop: SessionStop,
    ) -> Result<StopOutcome, QueryError> {
        activity::stop(&self.client, &self.cancel, key, stop).await
    }

    async fn relations(&mut self, schema: &str) -> Result<Vec<RelationInfo>, QueryError> {
        catalog::relations(&self.client, &self.cancel, schema).await
    }

    async fn columns(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Vec<ColumnMeta>, QueryError> {
        catalog::columns(&self.client, &self.cancel, schema, relation).await
    }

    async fn search_path(&mut self) -> Result<Vec<SchemaInfo>, QueryError> {
        catalog::search_path(&self.client, &self.cancel).await
    }

    fn maintenance(&self) -> Vec<MaintenanceTool> {
        maintenance::tools(self.server)
    }

    fn object_groups(&self, parent: GroupParent) -> &'static [ObjectGroup] {
        catalog::object_groups(parent)
    }

    async fn objects(
        &mut self,
        scope: ObjectScope<'_>,
        group: ObjectGroup,
    ) -> Result<Vec<ObjectInfo>, QueryError> {
        catalog::objects(&self.client, &self.cancel, scope, group).await
    }

    async fn referencing_keys(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Vec<ReferencingKey>, QueryError> {
        catalog::referencing_keys(&self.client, &self.cancel, schema, relation).await
    }

    async fn find_names(&mut self, query: NameQuery<'_>) -> Result<Vec<FoundName>, QueryError> {
        catalog::find_names(&self.client, &self.cancel, query).await
    }

    fn name_scope(&self, group: ObjectGroup) -> NameScope {
        catalog::name_scope(group)
    }

    async fn ddl(&mut self, target: DdlTarget<'_>) -> Result<Ddl, QueryError> {
        ddl::ddl(&self.client, &self.cancel, target).await
    }

    async fn relation_details(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Option<RelationDetails>, QueryError> {
        ddl::relation_details(&self.client, &self.cancel, schema, relation).await
    }

    async fn table_shape(
        &mut self,
        schema: &str,
        table: &str,
    ) -> Result<Option<TableShape>, QueryError> {
        ddl::table_shape(&self.client, &self.cancel, schema, table).await
    }

    async fn schema_map(&mut self, schema: &str) -> Result<SchemaMap, QueryError> {
        catalog::schema_map(&self.client, &self.cancel, schema).await
    }

    async fn schema_outline(
        &mut self,
        schema: &str,
        relation: Option<&str>,
    ) -> Result<SchemaOutline, QueryError> {
        outline::schema_outline(&self.client, &self.cancel, &self.ready, schema, relation).await
    }

    async fn column_origins(
        &mut self,
        columns: &[ColumnInfo],
    ) -> Result<Vec<Option<OriginName>>, QueryError> {
        catalog::column_origins(&self.client, &self.cancel, columns).await
    }
}

/// 결과 열 정보. 값 종류는 해석기가 정한다.
fn result_columns(columns: &[Column], decoders: &[Decoder]) -> Arc<[ColumnInfo]> {
    columns
        .iter()
        .zip(decoders)
        .map(|(column, decoder)| {
            ColumnInfo::new(column.name(), column.type_().name(), decoder.kind())
                .with_origin(origin(column))
        })
        .collect()
}

/// 열이 테이블 열에서 왔으면 그 번호(#70). 서버는 식·집계 열에 테이블을 알려 주지 않는다.
fn origin(column: &Column) -> Option<ColumnOrigin> {
    Some(ColumnOrigin::Numbered {
        relation: column.table_oid()?,
        column: column.column_id()?,
    })
}

/// 준비와 실행 사이(왕복 한 번)에 다른 세션이 표를 바꿨을 때의 에러. 알아챘을 때 문장은 이미 서버로 갔다.
const COLUMNS_CHANGED: Text = Text::new(
    "실행하는 사이에 표의 열이 바뀌어 결과를 읽지 못했습니다. 문장은 이미 실행됐을 수 있으니 \
     확인한 뒤 다시 실행하세요",
    "The columns of the table changed while the statement was running, so the result could not be \
     read. The statement may already have run. Check before you run it again",
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamState {
    Open,
    Finished,
}

/// 열이 있는 결과. 받는 쪽이 `next_chunk`를 부를 때만 소켓에서 읽는다.
struct PgResultStream<'c> {
    rows: Pin<Box<RowStream>>,
    columns: Arc<[ColumnInfo]>,
    decoders: Box<[Decoder]>,
    /// `execute`가 연결을 `&mut`로 빌려, 결과가 열려 있는 동안 같은 연결로 다음 문장을 실행하지 못한다.
    conn: &'c PgConnection,
    state: StreamState,
    /// 결과를 끝낸 에러. 돌려주기 전에 되돌리는 동안 `next_chunk`가 버려질 수 있어 여기 둔다.
    failure: Option<QueryError>,
}

/// 끝까지 읽기 전에 버려지면 연결에 알린다(27-12).
impl Drop for PgResultStream<'_> {
    fn drop(&mut self) {
        if self.state == StreamState::Open {
            self.conn.ready.abandon();
        }
    }
}

impl PgResultStream<'_> {
    async fn collect(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        let max_rows = limit.rows.max(1);
        let width = self.columns.len();
        let mut values = Vec::with_capacity(max_rows.min(PREALLOC_MAX_ROWS) * width);
        let mut rows = 0;
        let mut bytes = 0_usize;
        while rows < max_rows {
            let Some(row) = self.rows.next().await else {
                self.state = StreamState::Finished;
                break;
            };
            let row = row.map_err(|err| query_error(err, &self.conn.cancel))?;
            for (ix, decoder) in self.decoders.iter().enumerate() {
                let raw: RawValue<'_> = row.try_get(ix).map_err(unexpected)?;
                bytes = bytes.saturating_add(raw.0.map_or(0, <[u8]>::len));
                let value = decoder.decode(raw.0).map_err(|err| QueryError::Decode {
                    column: self
                        .columns
                        .get(ix)
                        .map_or_else(|| Box::from(""), |column| column.name.clone()),
                    source: Box::new(err),
                })?;
                values.push(value);
            }
            rows += 1;
            // 행 하나는 바이트 한도보다 커도 넣는다. 묶음이 적어도 1행이 되게 한도는 행을 넣은 뒤에 본다.
            if bytes >= limit.bytes {
                break;
            }
        }
        if rows == 0 {
            return Ok(None);
        }
        if rows < max_rows {
            values.shrink_to_fit();
        }
        ResultChunk::new(width, values)
            .map(Some)
            .map_err(unexpected)
    }
}

#[async_trait::async_trait]
impl ResultStream for PgResultStream<'_> {
    fn columns(&self) -> &Arc<[ColumnInfo]> {
        &self.columns
    }

    async fn next_chunk(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        if self.state == StreamState::Open {
            match self.collect(limit).await {
                Ok(chunk) => {
                    if self.state == StreamState::Finished {
                        self.conn.end_read(None).await;
                    }
                    return Ok(chunk);
                }
                Err(err) => {
                    note_read_error(&err, &self.conn.ready);
                    self.state = StreamState::Finished;
                    self.failure = Some(err);
                }
            }
        }
        self.conn.end_failed(&mut self.failure).await?;
        Ok(None)
    }

    fn finished(&self) -> bool {
        self.state == StreamState::Finished
    }
}

/// 서버 locale의 money 소수 자리를 묻는 질의. `money → numeric` 변환이 그 소수 자리를 쓴다.
const MONEY_SCALE_SQL: &str = "SELECT scale(1::money::numeric)";

enum MoneyScaleError {
    Query(tokio_postgres::Error),
    /// 서버가 돌려준 글이 0~255의 정수가 아니다.
    BadScale(Option<String>),
}

/// 단순 질의 프로토콜로 물어 왕복이 한 번이다(확장 질의는 prepare와 실행으로 두 번, #75).
async fn money_scale(client: &Client) -> Result<u8, MoneyScaleError> {
    let messages = client
        .simple_query(MONEY_SCALE_SQL)
        .await
        .map_err(MoneyScaleError::Query)?;
    let shown = messages.iter().find_map(|message| match message {
        // `get`은 칸이 없으면 패닉한다.
        SimpleQueryMessage::Row(row) => row.try_get(0).ok().flatten(),
        _ => None,
    });
    shown
        .and_then(|shown| shown.parse::<u8>().ok())
        .ok_or_else(|| MoneyScaleError::BadScale(shown.map(str::to_owned)))
}

pub(crate) fn unexpected(err: impl Into<BoxError>) -> QueryError {
    QueryError::Unexpected(err.into())
}

/// 어느 타입이든 바이트 그대로 꺼낸다. 해석은 [`Decoder`]가 한다.
struct RawValue<'a>(Option<&'a [u8]>);

impl<'a> FromSql<'a> for RawValue<'a> {
    fn from_sql(_: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        Ok(Self(Some(raw)))
    }

    fn from_sql_null(_: &Type) -> Result<Self, Box<dyn Error + Sync + Send>> {
        Ok(Self(None))
    }

    fn accepts(_: &Type) -> bool {
        true
    }
}
