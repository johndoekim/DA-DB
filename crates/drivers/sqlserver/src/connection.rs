//! 연결 하나와 그 결과 스트림.
//!
//! 문장은 SQL 배치 메시지로 보낸다. 배치 하나가 결과 집합을 여럿 낼 수 있고, 에러 뒤의 문장도 이어서 실행된다(`XACT_ABORT`가
//! 꺼져 있을 때). 그래서 에러는 모아 두고 응답을 끝까지 읽은 뒤 돌려준다. 행은 `next_chunk`가 당길 때만 소켓에서 읽는다. 다
//! 받지 않고 버린 결과는 다음 문장 전에 받아서 버린다(다른 드라이버와 같은 뜻).
//!
//! **어디서 버려도 어긋나지 않는다.** 세션은 다른 명령을 기다리며 `next_chunk`를 버린다. 패킷, 토큰, 행을 읽다 멈춘 자리와
//! 응답을 어디까지 읽었는지([`Response`])를 연결이 들고 있어, 다음 호출이 거기서 잇는다. 버린 묶음의 행은 잃는다.

use std::sync::Arc;

use dadb_core::{
    AccessMode, Activity, CancelHandle, ChunkLimit, ColumnInfo, ColumnMeta, ColumnOrigin,
    CommandOutcome, CommitMode, Connection, DatabaseInfo, DatabaseWatch, Ddl, DdlTarget,
    DescribedStatement, Execution, FoundName, GroupParent, MaintenanceTool, MessageLog, NameQuery,
    NameScope, ObjectGroup, ObjectInfo, ObjectScope, OriginName, OtherDatabases, PlanMode,
    QueryError, ReferencingKey, RelationDetails, RelationInfo, ResultChunk, ResultStream,
    SchemaInfo, SchemaMap, SchemaOutline, SessionKey, SessionStop, SessionTools, SqlDialect,
    StopOutcome, TableShape, TransactionStatus, TransactionWatch, Transport, Value, is_commit, tr,
};
use tokio::io::ReadHalf;
use tokio::sync::Mutex;

use crate::activity;
use crate::cancel::{Link, SqlServerCancelHandle};
use crate::catalog;
use crate::cursor::{ReadError, push_utf16};
use crate::ddl;
use crate::decode;
use crate::error::{Kind, Messages, lost, shown_message, unexpected};
use crate::handshake::Established;
use crate::maintenance;
use crate::packet::Reader;
use crate::read_only;
use crate::rows::{Keep, RowReader};
use crate::stream::Stream;
use crate::token::{Done, EnvChange, Token, describes_columns, token};
use crate::types::Column;

/// 묶음 버퍼를 미리 잡을 때의 최대 행 수. 행 한도가 비정상적으로 커도 미리 잡는 메모리를 이만큼으로 막는다.
/// 앱은 1,000행씩 부른다.
const PREALLOC_MAX_ROWS: usize = 10_000;
/// 묶음 버퍼를 미리 잡을 때의 최대 값 수(약 3 MB). 열이 아주 많은 결과에서 미리 잡는 메모리를 막는다.
const PREALLOC_MAX_VALUES: usize = 1 << 17;

/// 보낸 문장의 응답을 어디까지 읽었는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Response {
    /// 남은 것이 없다. 다음 문장을 보낼 수 있다.
    Idle,
    /// 문장을 보내는 중이다.
    Sending,
    /// 응답을 읽는 중이다.
    Reading,
    /// 응답을 끝까지 읽었다. 취소 요청이 나갔는지 아직 보지 않았다.
    Ended,
    /// 응답은 끝났고, 보낸 취소 요청의 확인이 다음 메시지로 온다. 다음 문장 전에 읽는다.
    Acknowledging,
    /// 프로토콜과 맞지 않는 응답이라 어디까지 읽었는지 모른다. 연결을 더 쓰지 않는다.
    Broken,
}

pub(crate) struct SqlServerConnection {
    reader: Reader<ReadHalf<Stream>>,
    link: Arc<Mutex<Link>>,
    cancel: Arc<SqlServerCancelHandle>,
    transport: Transport,
    access: AccessMode,
    commit: CommitMode,
    /// 지금 쓰는 DB. `USE`로 바뀐다.
    database: Arc<DatabaseWatch>,
    response: Response,
    /// 지금 결과의 열. 행을 읽고 건너뛸 때 쓴다.
    columns: Vec<Column>,
    /// 결과의 열을 읽었고 아직 내주지 않았다. 열의 설명을 기다리다 버려져도 그 결과를 잃지 않는다.
    opening: bool,
    /// 읽다 멈춘 행.
    row: Option<RowReader>,
    messages: Messages,
    /// 실행 중에 온 서버 메시지(`PRINT` 등, #155). `messages`와 달리 에러가 없어도 화면이 읽는다.
    log: Arc<MessageLog>,
    counts: Counts,
    ending: Ending,
    /// 열린 트랜잭션의 번호. 요청마다 붙인다. 트랜잭션 밖이면 0이다.
    transaction_id: u64,
    transaction: Arc<TransactionWatch>,
    /// 켜 둔(켜는 중인) 실행 계획 설정의 이름(#163). 다음 문장을 보내기 전에 끈다. `SHOWPLAN_ALL`이 켜져 있으면 서버는 어떤
    /// 문장도 실행하지 않는다.
    planning: Option<&'static str>,
}

/// 행마다 단계 하나인 계획의 열. 실행하며 잰 계획은 문장의 결과 뒤에 온다.
const PLAN_COLUMN: &str = "StmtText";

/// 문장들이 알려 준 영향받은 행 수의 합. 하나도 없으면 `None`이다.
#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    batch: Option<u64>,
    /// 프로시저 안의 문장. 배치의 문장이 하나도 알려 주지 않았을 때만 쓴다(`SET NOCOUNT`가 없는 프로시저).
    procedure: Option<u64>,
}

impl Counts {
    fn add(&mut self, done: Done) {
        let sum = if done.in_procedure {
            &mut self.procedure
        } else {
            &mut self.batch
        };
        if let Some(rows) = done.rows {
            *sum = Some(sum.unwrap_or(0).saturating_add(rows));
        }
    }

    fn total(self) -> Option<u64> {
        self.batch.or(self.procedure)
    }
}

/// 지금 응답이 어떻게 끝났는지.
///
/// 서버는 취소한 응답을 에러 메시지 없이 "실패" 표시만 있는 완료로 끝내고, 확인(`DONE_ATTN`)은 다음 메시지로 보낸다(2017~2025).
/// 취소가 늦어 문장이 다 돌았으면 완료에 실패 표시가 없다. 그때는 취소가 아니라 성공이다.
#[derive(Debug, Clone, Copy, Default)]
struct Ending {
    /// 배치의 마지막 문장까지 돌았다.
    complete: bool,
    attention: Attention,
    /// 읽기 전용 연결에서 배치 끝의 되돌림을 읽었다. 배치가 끝까지 돌았다는 뜻이다(취소되면 오지 않는다).
    rolled_back_at_end: bool,
}

/// 이 응답에 보낸 취소 요청.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Attention {
    #[default]
    NotSent,
    /// 보냈고 확인은 아직 읽지 않았다.
    Sent,
    Acknowledged,
}

impl Ending {
    fn done(&mut self, done: Done) {
        self.complete = !done.more && (!done.failed || self.rolled_back_at_end);
    }

    /// 취소로 끊겼다. 취소를 눌렀는데 마지막 문장이 에러로 끝난 것과는 구별되지 않는다. 그때도 취소로 본다.
    fn cancelled(self) -> bool {
        self.attention != Attention::NotSent && !self.complete
    }
}

/// 취소 표시가 있을 때도 보낼지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SendWhen {
    NotCancelled,
    Always,
}

/// 배치 메시지의 내용: 트랜잭션 번호가 든 머리글과 UTF-16 SQL.
fn batch(sql: &str, transaction_id: u64) -> Vec<u8> {
    const HEADERS: u32 = 22;
    const TRANSACTION_HEADER: u32 = 18;
    const TRANSACTION: u16 = 2;
    let mut out = Vec::with_capacity(22 + sql.len() * 2);
    out.extend_from_slice(&HEADERS.to_le_bytes());
    out.extend_from_slice(&TRANSACTION_HEADER.to_le_bytes());
    out.extend_from_slice(&TRANSACTION.to_le_bytes());
    out.extend_from_slice(&transaction_id.to_le_bytes());
    // 한 연결에 요청은 하나다(MARS를 쓰지 않는다).
    out.extend_from_slice(&1_u32.to_le_bytes());
    push_utf16(&mut out, sql);
    out
}

impl SqlServerConnection {
    pub(crate) fn new(established: Established, access: AccessMode) -> Self {
        let link = Arc::new(Mutex::new(Link::new(established.sender)));
        Self {
            reader: established.reader,
            cancel: Arc::new(SqlServerCancelHandle::new(Arc::downgrade(&link))),
            link,
            transport: established.transport,
            access,
            commit: CommitMode::Auto,
            database: Arc::new(DatabaseWatch::new(&established.database)),
            response: Response::Idle,
            columns: Vec::new(),
            opening: false,
            row: None,
            messages: Messages::default(),
            log: Arc::new(MessageLog::new()),
            counts: Counts::default(),
            ending: Ending::default(),
            transaction_id: 0,
            transaction: Arc::new(TransactionWatch::new()),
            planning: None,
        }
    }

    /// 결과가 없는 문장(연결 설정 등).
    pub(crate) async fn command(&mut self, sql: &str) -> Result<(), QueryError> {
        self.start(sql).await?;
        self.finish(sql).await
    }

    /// 첫 행 첫 칸의 값. 행이 없으면 `None`이다. 나머지는 받아서 버린다.
    pub(crate) async fn single_value(&mut self, sql: &str) -> Result<Option<Value>, QueryError> {
        let Execution::Rows(mut stream) = self.execute(sql).await? else {
            return Ok(None);
        };
        let limit = ChunkLimit {
            rows: 1,
            bytes: usize::MAX,
        };
        Ok(stream
            .next_chunk(limit)
            .await?
            .and_then(|chunk| chunk.row(0).and_then(|row| row.first().cloned())))
    }

    /// 켜 둔 실행 계획 설정을 끄고 문장을 보낸다.
    async fn start(&mut self, sql: &str) -> Result<(), QueryError> {
        self.stop_planning().await?;
        self.begin(sql).await
    }

    /// 남은 응답을 받아서 버리고 문장을 보낸다. 읽기 전용이면 머리글을 붙인다.
    async fn begin(&mut self, sql: &str) -> Result<(), QueryError> {
        let guarded;
        let text = match self.access {
            AccessMode::ReadWrite => sql,
            AccessMode::ReadOnly => {
                guarded = read_only::guarded(sql).map_err(QueryError::Server)?;
                &guarded
            }
        };
        self.discard().await?;
        // 앞 결과를 버리는 동안 누른 취소는 이 문장의 것이다. 표시가 있으면 보내지 않고 취소로 끝낸다(27-12).
        self.send(text, SendWhen::NotCancelled).await
    }

    /// 배치를 보낸다. 앞 응답은 다 읽었어야 한다.
    async fn send(&mut self, text: &str, when: SendWhen) -> Result<(), QueryError> {
        let payload = batch(text, self.transaction_id);
        let mut link = self.link.lock().await;
        if when == SendWhen::NotCancelled && self.cancel.was_requested() {
            return Err(QueryError::Cancelled);
        }
        // 여기서 버려지면 다음 문장이 마저 보내고 답을 받아서 버린다.
        self.response = Response::Sending;
        self.reader.next_message();
        link.send_batch(&payload).await.map_err(lost)
    }

    /// 실행 계획 설정을 켠다(#163). `SHOWPLAN_ALL`은 배치에 혼자 있어야 해서 읽기 전용의 머리글도 붙이지 않는다. 설정만 바꾸므로
    /// 데이터를 쓰지 않는다.
    async fn start_planning(&mut self, setting: &'static str) -> Result<(), QueryError> {
        self.stop_planning().await?;
        self.discard().await?;
        // 보내다 버려져도 다음 문장이 끄게 먼저 적는다. 켜지지 않은 것을 꺼도 괜찮다.
        self.planning = Some(setting);
        let sql = format!("SET {setting} ON");
        self.send(&sql, SendWhen::NotCancelled).await?;
        self.finish(&sql).await
    }

    /// 켜 둔 실행 계획 설정을 끈다. 취소한 뒤의 문장도 제대로 실행되게 취소 표시가 있어도 보낸다.
    async fn stop_planning(&mut self) -> Result<(), QueryError> {
        let Some(setting) = self.planning else {
            return Ok(());
        };
        self.discard().await?;
        let sql = format!("SET {setting} OFF");
        self.send(&sql, SendWhen::Always).await?;
        self.finish(&sql).await?;
        self.planning = None;
        Ok(())
    }

    /// 방금 열린 결과의 스트림.
    fn open_rows(&mut self, sql: &str) -> Execution<'_> {
        let statement = Arc::new(DescribedStatement {
            database: (*self.database.get()).into(),
            sql: sql.into(),
        });
        Execution::Rows(Box::new(SqlServerResultStream {
            columns: column_infos(&self.columns, Some(&statement)),
            conn: self,
            statement,
            state: StreamState::Rows,
        }))
    }

    /// 다음 토큰. 응답이 끝났으면 `None`이다. 읽다 만 행은 건너뛴다.
    ///
    /// 행이 시작하면 `self.row`에 둔다. 에러와 알림, 트랜잭션 상태, 행 수는 여기서 모은다.
    async fn next_token(&mut self) -> Result<Option<Token>, QueryError> {
        loop {
            match self.response {
                Response::Idle | Response::Acknowledging => return Ok(None),
                Response::Broken => {
                    return Err(QueryError::ConnectionLost(
                        tr!(
                            "서버 응답이 프로토콜과 맞지 않아 연결을 더 쓸 수 없습니다",
                            "The server response does not follow the protocol, so the connection \
                             can no longer be used"
                        )
                        .into(),
                    ));
                }
                Response::Sending => {
                    let mut link = self.link.lock().await;
                    link.finish_sending().await.map_err(lost)?;
                    // 보내는 동안 잠금을 쥐고 있어 취소 핸들이 기다리다 포기했을 수 있다.
                    if self.cancel.was_requested() {
                        link.interrupt().await.map_err(lost)?;
                    }
                    self.response = Response::Reading;
                }
                Response::Reading => {
                    if self.row.is_some() {
                        self.read_row(Keep::Nothing, |_, _| {}).await?;
                    }
                    if let Some(mut read) = self.read_token().await? {
                        self.note(&mut read);
                        return Ok(Some(read));
                    }
                    self.response = Response::Ended;
                }
                Response::Ended => {
                    let mut link = self.link.lock().await;
                    // 보내다 멈춘 취소 요청이 있으면 마저 보낸다.
                    link.finish_sending().await.map_err(lost)?;
                    let acknowledged = self.ending.attention == Attention::Acknowledged;
                    self.response = if link.response_ended(acknowledged) {
                        self.ending.attention = Attention::Sent;
                        Response::Acknowledging
                    } else {
                        Response::Idle
                    };
                }
            }
        }
    }

    /// 버퍼에서 토큰 하나를 읽는다. 모자라면 더 받는다. 응답이 끝났으면 `None`이다.
    async fn read_token(&mut self) -> Result<Option<Token>, QueryError> {
        loop {
            let mut cursor = self.reader.cursor();
            match token(&mut cursor) {
                Ok(read) => {
                    cursor.commit();
                    let used = cursor.committed();
                    self.reader.consume(used);
                    return Ok(Some(read));
                }
                Err(ReadError::Short) => {
                    if !self.fill().await? {
                        return if self.reader.message_done() {
                            Ok(None)
                        } else {
                            Err(self.broken(tr!(
                                "응답이 토큰 중간에서 끝났습니다",
                                "The response ended in the middle of a token"
                            )))
                        };
                    }
                }
                Err(ReadError::Invalid(reason)) => return Err(self.broken(reason)),
            }
        }
    }

    /// 행의 나머지를 읽는다. 중간에 버려지면 다음 호출이 다음 열부터 잇는다.
    async fn read_row(
        &mut self,
        keep: Keep,
        mut cell: impl FnMut(&Column, Option<&[u8]>) + Send,
    ) -> Result<(), QueryError> {
        while let Some(row) = &mut self.row {
            let mut cursor = self.reader.cursor();
            let read = row.read(&self.columns, &mut cursor, keep, &mut cell);
            let used = cursor.committed();
            self.reader.consume(used);
            match read {
                Ok(()) => self.row = None,
                Err(ReadError::Short) => {
                    if !self.fill().await? {
                        return Err(self.broken(tr!(
                            "응답이 행 중간에서 끝났습니다",
                            "The response ended in the middle of a row"
                        )));
                    }
                }
                Err(ReadError::Invalid(reason)) => return Err(self.broken(reason)),
            }
        }
        Ok(())
    }

    async fn fill(&mut self) -> Result<bool, QueryError> {
        match self.reader.fill().await {
            Ok(more) => Ok(more),
            Err(err) => {
                self.response = Response::Broken;
                Err(self.messages.take_lost(err))
            }
        }
    }

    fn broken(&mut self, reason: &'static str) -> QueryError {
        self.response = Response::Broken;
        unexpected(reason)
    }

    /// 토큰이 알려 준 것을 적는다. 열은 여기로 옮긴다.
    fn note(&mut self, read: &mut Token) {
        match read {
            Token::Columns(Some(columns)) => {
                self.columns = std::mem::take(columns);
                self.opening = true;
                self.messages.statement_ran();
            }
            Token::HiddenColumns(hidden) => {
                for index in hidden {
                    if let Some(column) = self.columns.get_mut(*index) {
                        column.hidden = true;
                    }
                }
            }
            Token::Row(kind) => self.row = Some(RowReader::new(*kind)),
            Token::Done(done) => {
                self.counts.add(*done);
                if done.failed && !self.ending.rolled_back_at_end {
                    self.messages.statement_failed();
                } else if done.rows.is_some() {
                    self.messages.statement_ran();
                }
                self.ending.done(*done);
            }
            Token::AttentionAcknowledged => self.ending.attention = Attention::Acknowledged,
            Token::Error(message) => {
                if self.access == AccessMode::ReadOnly
                    && message.number == read_only::ROLLED_BACK_AT_END
                {
                    self.ending.rolled_back_at_end = true;
                } else {
                    self.messages.add(message.clone(), Kind::Error);
                }
            }
            Token::Info(message) => {
                if let Some(message) = shown_message(message) {
                    self.log.push(message);
                }
                self.messages.add(message.clone(), Kind::Info);
            }
            Token::EnvChange(change) => match change {
                EnvChange::TransactionBegan(id) => self.in_transaction(*id),
                EnvChange::TransactionEnded => self.in_transaction(0),
                EnvChange::Database(name) => self.database.set(name),
                _ => {}
            },
            Token::Columns(None) | Token::LoginAck | Token::Sspi(_) | Token::Skipped => {}
        }
    }

    fn in_transaction(&mut self, id: u64) {
        self.transaction_id = id;
        // 읽기 전용 연결의 트랜잭션은 드라이버가 배치마다 여닫는 것이라 사용자의 것이 아니다.
        if self.access == AccessMode::ReadWrite {
            self.transaction.set(if id == 0 {
                TransactionStatus::Idle
            } else {
                TransactionStatus::InTransaction
            });
        }
    }

    /// 열 있는 다음 결과가 나올 때까지 읽는다. 응답이 끝났으면 `false`다(모은 에러가 있으면 그 에러).
    async fn next_rows(&mut self, sql: &str) -> Result<bool, QueryError> {
        while !self.opening {
            if self.next_token().await?.is_none() {
                return self.outcome(sql).map(|()| false);
            }
        }
        self.read_column_notes().await?;
        self.opening = false;
        Ok(true)
    }

    /// 열을 설명하는 토큰이 열 뒤에 바로 오면 읽는다. 열 목록을 내주기 전에 숨길 열을 알아야 한다.
    async fn read_column_notes(&mut self) -> Result<(), QueryError> {
        loop {
            match self.reader.cursor().u8() {
                Ok(first) if describes_columns(first) => {
                    self.next_token().await?;
                }
                Ok(_) => return Ok(()),
                Err(_) => {
                    if !self.fill().await? {
                        return Ok(());
                    }
                }
            }
        }
    }

    /// 응답을 끝까지 읽고 문장이 어떻게 끝났는지 본다. 남은 결과는 버린다.
    async fn finish(&mut self, sql: &str) -> Result<(), QueryError> {
        while self.next_token().await?.is_some() {}
        self.outcome(sql)
    }

    /// 끝까지 읽은 응답의 결과: 취소, 에러, 성공.
    fn outcome(&mut self, sql: &str) -> Result<(), QueryError> {
        let error = self.messages.take_error(sql);
        if self.ending.cancelled() {
            return Err(QueryError::Cancelled);
        }
        match error {
            Some(QueryError::Server(err)) if self.access == AccessMode::ReadOnly => {
                Err(QueryError::Server(read_only::explain(err)))
            }
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    /// 앞 문장의 남은 응답을 받아서 버리고, 다음 응답을 읽을 준비를 한다.
    async fn discard(&mut self) -> Result<(), QueryError> {
        loop {
            while self.next_token().await?.is_some() {}
            if self.response == Response::Idle {
                break;
            }
            // 취소의 확인은 따로 온 응답이다.
            self.reader.next_message();
            self.response = Response::Reading;
        }
        self.messages = Messages::default();
        self.counts = Counts::default();
        self.ending = Ending::default();
        self.opening = false;
        self.row = None;
        Ok(())
    }
}

#[async_trait::async_trait]
impl Connection for SqlServerConnection {
    fn transport(&self) -> Transport {
        self.transport
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        Arc::clone(&self.cancel) as Arc<dyn CancelHandle>
    }

    fn transaction_watch(&self) -> Arc<TransactionWatch> {
        Arc::clone(&self.transaction)
    }

    fn database_watch(&self) -> Option<Arc<DatabaseWatch>> {
        Some(Arc::clone(&self.database))
    }

    fn message_log(&self) -> Option<Arc<MessageLog>> {
        Some(Arc::clone(&self.log))
    }

    fn commit_mode(&self) -> CommitMode {
        self.commit
    }

    /// 서버의 `IMPLICIT_TRANSACTIONS`를 맞춘다. 수동이면 켠다(트랜잭션 밖의 문장이 트랜잭션을 연다). 열린 트랜잭션은
    /// 그대로다. 읽기 전용 연결에는 커밋할 것이 없어 적어만 둔다.
    async fn set_commit_mode(&mut self, mode: CommitMode) -> Result<(), QueryError> {
        if self.access == AccessMode::ReadWrite {
            let value = match mode {
                CommitMode::Auto => "OFF",
                CommitMode::Manual => "ON",
            };
            self.command(&format!("SET IMPLICIT_TRANSACTIONS {value}"))
                .await?;
        }
        self.commit = mode;
        Ok(())
    }

    async fn execute(&mut self, sql: &str) -> Result<Execution<'_>, QueryError> {
        self.start(sql).await?;
        if self.next_rows(sql).await? {
            return Ok(self.open_rows(sql));
        }
        // `BEGIN TRAN`을 겹쳐 썼으면 `COMMIT`은 안쪽 하나만 닫는다.
        let left_open = self.transaction_id != 0 && is_commit(sql, SqlDialect::SqlServer);
        Ok(Execution::Command {
            rows_affected: self.counts.total(),
            outcome: if left_open {
                CommandOutcome::CommitLeftOpen
            } else {
                CommandOutcome::Done
            },
        })
    }

    async fn explain(&mut self, sql: &str, mode: PlanMode) -> Result<Execution<'_>, QueryError> {
        match mode {
            PlanMode::Estimate => {
                if self.access == AccessMode::ReadOnly {
                    read_only::guarded(sql).map_err(QueryError::Server)?;
                }
                self.start_planning("SHOWPLAN_ALL").await?;
                // 서버가 실행하지 않으므로 읽기 전용의 머리글을 붙이지 않는다. 붙이면 머리글의 계획도 온다.
                self.send(sql, SendWhen::NotCancelled).await?;
            }
            PlanMode::Measure => {
                self.start_planning("STATISTICS PROFILE").await?;
                self.begin(sql).await?;
            }
        }
        while self.next_rows(sql).await? {
            if self
                .columns
                .iter()
                .any(|column| *column.name == *PLAN_COLUMN)
            {
                return Ok(self.open_rows(sql));
            }
        }
        Ok(Execution::Command {
            rows_affected: None,
            outcome: CommandOutcome::Done,
        })
    }

    async fn schemas(&mut self) -> Result<Vec<SchemaInfo>, QueryError> {
        catalog::schemas(self).await
    }

    fn other_databases(&self) -> OtherDatabases {
        OtherDatabases::Listed
    }

    async fn databases(&mut self) -> Result<Vec<DatabaseInfo>, QueryError> {
        catalog::databases(self).await
    }

    fn session_tools(&self) -> SessionTools {
        SessionTools::End
    }

    async fn activity(&mut self) -> Result<Activity, QueryError> {
        activity::activity(self).await
    }

    async fn stop_session(
        &mut self,
        key: &SessionKey,
        stop: SessionStop,
    ) -> Result<StopOutcome, QueryError> {
        activity::stop(self, key, stop).await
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
        catalog::objects(self, scope, group).await
    }

    async fn referencing_keys(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Vec<ReferencingKey>, QueryError> {
        catalog::referencing_keys(self, schema, relation).await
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

    async fn table_shape(
        &mut self,
        schema: &str,
        table: &str,
    ) -> Result<Option<TableShape>, QueryError> {
        ddl::table_shape(self, schema, table).await
    }

    async fn schema_map(&mut self, schema: &str) -> Result<SchemaMap, QueryError> {
        catalog::schema_map(self, schema).await
    }

    async fn schema_outline(
        &mut self,
        schema: &str,
        relation: Option<&str>,
    ) -> Result<SchemaOutline, QueryError> {
        ddl::schema_outline(self, schema, relation).await
    }

    async fn column_origins(
        &mut self,
        columns: &[ColumnInfo],
    ) -> Result<Vec<Option<OriginName>>, QueryError> {
        catalog::column_origins(self, columns).await
    }
}

/// 열 있는 결과. 연결을 빌린다. 버리면 남은 응답은 다음 문장 전에 받아서 버린다.
struct SqlServerResultStream<'c> {
    conn: &'c mut SqlServerConnection,
    columns: Arc<[ColumnInfo]>,
    /// 보낸 글과 그때의 DB. 에러의 줄 번호를 위치로 바꿀 때와 열의 출처를 물을 때 쓴다.
    statement: Arc<DescribedStatement>,
    state: StreamState,
}

#[derive(Debug)]
enum StreamState {
    /// 지금 결과의 행이 남았다.
    Rows,
    /// 지금 결과의 행을 다 읽었고, 그것이 응답의 마지막 답이다. 에러가 남았는지 아직 보지 않았다.
    LastRead,
    /// 지금 결과의 행을 다 줬고, 그 뒤에 알릴 에러가 있다.
    Failed(QueryError),
    /// 지금 결과가 끝났다. 뒤에 결과가 더 있을 수 있다.
    Finished,
    /// 문장이 끝났거나 에러를 알렸다.
    Over,
}

/// 화면에 줄 열들. `statement`는 이 열들이 첫 결과인 문장이다. 서버는 문장의 첫 결과만 설명하므로 뒤의 결과에는 없다.
fn column_infos(
    columns: &[Column],
    statement: Option<&Arc<DescribedStatement>>,
) -> Arc<[ColumnInfo]> {
    columns
        .iter()
        .filter(|column| !column.hidden)
        .enumerate()
        .map(|(index, column)| {
            let origin = statement.map(|statement| ColumnOrigin::Described {
                statement: Arc::clone(statement),
                column: index,
            });
            ColumnInfo::new(column.name.clone(), column.ty.name(), column.ty.kind())
                .with_origin(origin)
        })
        .collect()
}

impl SqlServerResultStream<'_> {
    /// 행을 한도까지 읽는다. 결과의 끝을 읽으면 `state`를 바꾼다.
    async fn read_rows(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        let width = self.columns.len();
        let max_rows = limit.rows.max(1);
        let mut values =
            Vec::with_capacity((max_rows.min(PREALLOC_MAX_ROWS) * width).min(PREALLOC_MAX_VALUES));
        let mut rows = 0;
        let mut bytes = 0;
        while rows < max_rows && (rows == 0 || bytes < limit.bytes) {
            match self.conn.next_token().await? {
                Some(Token::Row(_)) => {}
                Some(Token::Done(done)) => {
                    self.state = if done.more {
                        StreamState::Finished
                    } else {
                        StreamState::LastRead
                    };
                    break;
                }
                // 행 사이의 알림이나 에러. 연결이 모아 둔다.
                Some(_) => continue,
                None => {
                    self.state = StreamState::LastRead;
                    break;
                }
            }
            let mut failed = None;
            self.conn
                .read_row(Keep::Values, |column, cell| {
                    if column.hidden {
                        return;
                    }
                    bytes += cell.map_or(0, <[u8]>::len);
                    values.push(match cell.map(|raw| decode::value(&column.ty, raw)) {
                        None => Value::Null,
                        Some(Ok(value)) => value,
                        Some(Err(reason)) => {
                            failed.get_or_insert_with(|| QueryError::Decode {
                                column: column.name.clone(),
                                source: reason.into(),
                            });
                            Value::Null
                        }
                    });
                })
                .await?;
            // 값을 읽지 못하면 그 뒤의 행은 받지 않는다. 남은 행은 다음 문장 전에 받아서 버린다.
            if let Some(err) = failed {
                return Err(err);
            }
            rows += 1;
        }
        if rows == 0 {
            return Ok(None);
        }
        ResultChunk::new(width, values)
            .map(Some)
            .map_err(unexpected)
    }

    async fn advance(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        let chunk = match self.state {
            StreamState::Rows => self.read_rows(limit).await?,
            _ => None,
        };
        // 마지막 결과면 에러가 남았는지 바로 본다. 그래야 다 받은 작은 결과가 끝난 것으로 보이고, 행을 받다 난 에러가
        // 이 결과의 에러로 전해진다.
        if matches!(self.state, StreamState::LastRead) {
            self.state = match (self.conn.finish(&self.statement.sql).await, &chunk) {
                (Ok(()), _) => StreamState::Over,
                // 에러보다 먼저 받은 행을 버리지 않는다. 에러는 다음 호출이 알린다. 취소는 바로 알린다.
                (Err(err), Some(_)) if !matches!(err, QueryError::Cancelled) => {
                    StreamState::Failed(err)
                }
                (Err(err), _) => return Err(err),
            };
        }
        Ok(chunk)
    }
}

#[async_trait::async_trait]
impl ResultStream for SqlServerResultStream<'_> {
    fn columns(&self) -> &Arc<[ColumnInfo]> {
        &self.columns
    }

    async fn next_chunk(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        let chunk = match std::mem::replace(&mut self.state, StreamState::Over) {
            StreamState::Failed(err) => return Err(err),
            state => {
                self.state = state;
                self.advance(limit).await
            }
        };
        if chunk.is_err() {
            self.state = StreamState::Over;
        }
        chunk
    }

    async fn next_result(&mut self) -> Result<bool, QueryError> {
        if !matches!(self.state, StreamState::Finished) {
            return Ok(false);
        }
        match self.conn.next_rows(&self.statement.sql).await {
            Ok(true) => {
                self.columns = column_infos(&self.conn.columns, None);
                self.state = StreamState::Rows;
                Ok(true)
            }
            Ok(false) => {
                self.state = StreamState::Over;
                Ok(false)
            }
            Err(err) => {
                self.state = StreamState::Over;
                Err(err)
            }
        }
    }

    fn finished(&self) -> bool {
        matches!(self.state, StreamState::Finished | StreamState::Over)
    }
}

#[cfg(test)]
mod tests;
