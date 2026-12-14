//! 연결 하나와 그 결과 스트림.
//!
//! 문장은 `COM_QUERY`(텍스트 프로토콜)로 보낸다. 행은 `next_chunk`가 당길 때만 소켓에서 읽는다. 다 받지 않고
//! 버린 결과는 다음 명령 전에 받아서 버린다(PostgreSQL 드라이버와 같은 뜻). 프로시저가 결과 집합을 여럿 내면
//! 열 있는 첫 결과를 돌려주고, 나머지는 첫 결과가 끝날 때 받아서 버린다. 그 뒤 결과의 에러는 알린다.
//!
//! **어디서 버려도 어긋나지 않는다.** 세션은 다른 명령을 기다리며 `next_chunk`를 버린다. 패킷 읽기는 멈춘
//! 자리에서 잇고(`packet.rs`), 서버가 아직 보낼 것([`Leftover`])은 패킷 하나를 읽을 때마다 바꾼다. 그래서
//! 다음 명령은 남은 것을 정확히 받아서 버린다. 버린 묶음의 행은 잃는다.

use std::sync::Arc;

use dadb_core::{
    CancelHandle, ChunkLimit, ColumnInfo, ColumnMeta, ColumnOrigin, CommandOutcome, CommitMode,
    Connection, Ddl, DdlTarget, Execution, GroupParent, NameScope, ObjectGroup, ObjectInfo,
    ObjectScope, QueryError, RelationDetails, RelationInfo, ResultChunk, ResultStream, SchemaInfo,
    ServerError, TransactionStatus, TransactionWatch, Transport, Value,
};
use mysql_common::constants::{CapabilityFlags, StatusFlags};

use crate::cancel::MySqlCancelHandle;
use crate::catalog::{self, IndexExpressions};
use crate::columns::{ColumnDef, column_def, lenenc_int, split_row};
use crate::command::{
    CommandOk, Reply, classify, query_payload, run_command, send_quit, terminator,
};
use crate::ddl;
use crate::decode::{column_kind, decode_text, type_name};
use crate::error::{lost, query_error, server_error, unexpected};
use crate::handshake::{Established, Flavor};
use crate::packet::Packets;
use crate::stream::Stream;

/// 묶음 버퍼를 미리 잡을 때의 최대 행 수. 행 한도가 비정상적으로 커도 미리 잡는 메모리를 이만큼으로 막는다.
/// 앱은 1,000행씩 부른다.
const PREALLOC_MAX_ROWS: usize = 10_000;
/// 묶음 버퍼를 미리 잡을 때의 최대 값 수(약 3 MB). 열이 아주 많은 결과에서 미리 잡는 메모리를 막는다.
const PREALLOC_MAX_VALUES: usize = 1 << 17;
/// 결과의 열 수 상한. 서버가 보낸 길이 정수를 그대로 믿고 메모리를 잡지 않는다.
const MAX_COLUMNS: usize = 0xFFFF;
/// 열 정의를 미리 잡을 때의 최대 개수.
const PREALLOC_MAX_COLUMNS: usize = 1024;

/// 서버가 KILL로 멈춘 문장의 에러 번호(`ER_QUERY_INTERRUPTED`).
const QUERY_INTERRUPTED: i32 = 1317;

/// 서버가 아직 보낼 것. 패킷 하나를 읽을 때마다 바꾼다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leftover {
    Nothing,
    /// 결과 하나가 통째로 남았다(보낸 문장의 답을 아직 읽지 않았거나 `CALL`의 뒤 결과).
    Result,
    /// 열 정의 패킷(옛 프로토콜이면 끝의 EOF 포함)이 `remaining`개 남았다. 그 뒤에 행이 온다.
    ColumnDefs {
        remaining: usize,
    },
    /// 행과 결과의 끝 표시가 남았다.
    Rows,
    /// 서버 응답이 프로토콜과 맞지 않아 어디까지 읽었는지 모른다. 연결을 더 쓰지 않는다.
    Broken,
}

/// 남은 결과의 서버 에러를 어떻게 하는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Errors {
    /// 버린 결과(사용자가 다 받지 않음): 에러는 그 결과를 끝낼 뿐이라 돌려주지 않는다.
    Swallow,
    /// 실행한 문장의 뒤 결과(`CALL`): 에러를 돌려준다.
    Report,
}

pub(crate) struct MySqlConnection {
    packets: Packets<Stream>,
    /// 서버 종류. 묶음 표(MariaDB에만 시퀀스)와 조회 모양(식 인덱스 열)이 다르다.
    flavor: Flavor,
    /// 서버가 인덱스의 식(`STATISTICS.EXPRESSION`)을 알려 주는지.
    index_expressions: IndexExpressions,
    capabilities: CapabilityFlags,
    transport: Transport,
    cancel: Arc<MySqlCancelHandle>,
    leftover: Leftover,
    /// 서버가 마지막으로 알려 준 트랜잭션 상태. OK·EOF 패킷을 읽을 때 바꾼다. ERR 패킷에는 상태가 없어
    /// 이전 값을 둔다.
    transaction: Arc<TransactionWatch>,
    /// 커밋 방식(#63). 서버의 `autocommit`에 건 값이다.
    commit: CommitMode,
}

/// 커밋 방식의 `autocommit` 값. 수동이면 `0`이다.
pub(crate) fn autocommit_value(mode: CommitMode) -> u8 {
    match mode {
        CommitMode::Auto => 1,
        CommitMode::Manual => 0,
    }
}

impl MySqlConnection {
    pub(crate) fn new(established: Established, cancel: Arc<MySqlCancelHandle>) -> Self {
        Self {
            packets: established.packets,
            flavor: established.flavor,
            index_expressions: IndexExpressions::of(established.flavor, established.version),
            capabilities: established.capabilities,
            transport: established.transport,
            cancel,
            leftover: Leftover::Nothing,
            transaction: Arc::new(TransactionWatch::new()),
            commit: CommitMode::Auto,
        }
    }

    /// 서버의 `autocommit`을 커밋 방식에 맞춘다. 수동이면 `0`이다(DDL은 그래도 저절로 커밋된다). 자동으로 바꾸면 서버가
    /// 열린 트랜잭션을 커밋한다.
    pub(crate) async fn apply_commit_mode(&mut self, mode: CommitMode) -> Result<(), QueryError> {
        self.command(&format!("SET autocommit = {}", autocommit_value(mode)))
            .await?;
        self.commit = mode;
        Ok(())
    }

    /// 연결할 때 `SET`으로 건 커밋 방식을 적는다([`autocommit_value`]).
    pub(crate) fn commit_applied(&mut self, mode: CommitMode) {
        self.commit = mode;
    }

    /// 서버가 알려 준 상태 플래그를 트랜잭션 칸에 옮긴다.
    fn note(&self, status: StatusFlags) {
        self.transaction.set(transaction_status(status));
    }

    /// 결과 하나가 끝났다(OK·EOF 패킷).
    fn result_ended(&mut self, status: StatusFlags) {
        self.note(status);
        self.leftover = after_result(status);
    }

    /// 결과 없는 문장(연결 설정 등).
    pub(crate) async fn command(&mut self, sql: &str) -> Result<CommandOk, QueryError> {
        self.discard(Errors::Swallow).await?;
        // 끝까지 읽기 전에 버려지면 어디까지 읽었는지 모른다.
        self.leftover = Leftover::Broken;
        let result = run_command(&mut self.packets, self.capabilities, sql).await;
        if !matches!(
            result,
            Err(QueryError::ConnectionLost(_) | QueryError::Unexpected(_))
        ) {
            self.leftover = Leftover::Nothing;
        }
        if let Ok(done) = &result {
            self.note(done.status);
        }
        result
    }

    /// 첫 행 첫 칸의 값. 행이 없으면 `None`이다. 나머지 행은 받아서 버린다.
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

    /// 옛 프로토콜(EOF 패킷)이면 열 정의 뒤에 EOF가 하나 더 온다.
    fn eof_packets(&self) -> usize {
        usize::from(
            !self
                .capabilities
                .contains(CapabilityFlags::CLIENT_DEPRECATE_EOF),
        )
    }

    /// 남은 것을 받아서 버린다. 소켓 에러는 돌려준다(연결이 끊겼다). 서버 에러는 `errors`대로 한다.
    async fn discard(&mut self, errors: Errors) -> Result<(), QueryError> {
        let caps = self.capabilities;
        loop {
            match self.leftover {
                Leftover::Nothing => return Ok(()),
                Leftover::Broken => return Err(broken()),
                Leftover::Result => {
                    let payload = self.packets.read().await.map_err(lost)?;
                    match classify(payload, caps) {
                        Ok(Reply::Ok { status, .. }) => self.result_ended(status),
                        Ok(Reply::Err) => {
                            let err = server_error(payload, caps);
                            self.leftover = Leftover::Nothing;
                            if errors == Errors::Report {
                                return Err(failure(err, &self.cancel));
                            }
                        }
                        Ok(Reply::LocalInfile) => {
                            // 파일은 읽지 않고 빈 패킷으로 답한다. 그 답에 대한 서버의 답이 남는다.
                            self.packets.write(&[]).await.map_err(lost)?;
                        }
                        Ok(Reply::Columns) => match column_count(payload) {
                            Ok(count) => {
                                self.leftover = Leftover::ColumnDefs {
                                    remaining: count + self.eof_packets(),
                                };
                            }
                            Err(err) => {
                                self.leftover = Leftover::Broken;
                                return Err(err);
                            }
                        },
                        Err(err) => {
                            self.leftover = Leftover::Broken;
                            return Err(unexpected(err));
                        }
                    }
                }
                Leftover::ColumnDefs { remaining: 0 } => self.leftover = Leftover::Rows,
                Leftover::ColumnDefs { remaining } => {
                    self.packets.read().await.map_err(lost)?;
                    self.leftover = Leftover::ColumnDefs {
                        remaining: remaining - 1,
                    };
                }
                Leftover::Rows => {
                    let payload = self.packets.read().await.map_err(lost)?;
                    if payload.first() == Some(&0xFF) {
                        let err = server_error(payload, caps);
                        self.leftover = Leftover::Nothing;
                        if errors == Errors::Report {
                            return Err(failure(err, &self.cancel));
                        }
                    } else {
                        match terminator(payload, caps) {
                            Ok(Some(status)) => self.result_ended(status),
                            Ok(None) => {}
                            Err(err) => {
                                self.leftover = Leftover::Broken;
                                return Err(unexpected(err));
                            }
                        }
                    }
                }
            }
        }
    }

    /// 열 정의 패킷과(옛 프로토콜이면) 뒤의 EOF를 읽는다. 하나 읽을 때마다 남은 수를 줄인다.
    async fn read_column_defs(&mut self, count: usize) -> Result<Box<[ColumnDef]>, QueryError> {
        let total = count + self.eof_packets();
        self.leftover = Leftover::ColumnDefs { remaining: total };
        let mut defs = Vec::with_capacity(count.min(PREALLOC_MAX_COLUMNS));
        for read in 1..=total {
            let payload = self.packets.read().await.map_err(lost)?;
            let def = (read <= count).then(|| column_def(payload));
            self.leftover = Leftover::ColumnDefs {
                remaining: total - read,
            };
            if let Some(def) = def {
                defs.push(def.map_err(unexpected)?);
            }
        }
        Ok(defs.into())
    }
}

/// 서버가 OK·EOF 패킷에 실어 보낸 상태 플래그의 트랜잭션 상태. MySQL 서버에는 실패한 트랜잭션 상태가 없다.
fn transaction_status(status: StatusFlags) -> TransactionStatus {
    if status.contains(StatusFlags::SERVER_STATUS_IN_TRANS) {
        TransactionStatus::InTransaction
    } else {
        TransactionStatus::Idle
    }
}

/// 결과 하나가 끝났을 때 남은 것: 뒤에 결과가 더 있으면 그 결과다.
fn after_result(status: StatusFlags) -> Leftover {
    if status.contains(StatusFlags::SERVER_MORE_RESULTS_EXISTS) {
        Leftover::Result
    } else {
        Leftover::Nothing
    }
}

fn broken() -> QueryError {
    QueryError::ConnectionLost("서버 응답이 프로토콜과 맞지 않아 연결을 더 쓸 수 없다".into())
}

fn column_count(payload: &[u8]) -> Result<usize, QueryError> {
    lenenc_int(payload)
        .and_then(|(count, _)| usize::try_from(count).ok())
        .filter(|count| (1..=MAX_COLUMNS).contains(count))
        .ok_or_else(|| unexpected("열 수를 읽지 못했다"))
}

/// 실행 중 받은 서버 에러. 사용자가 취소를 요청한 뒤의 "멈춤"(1317)은 취소다. 시간 제한(`max_execution_time`)
/// 같은 서버의 멈춤은 다른 번호로 온다.
fn failure(err: ServerError, cancel: &MySqlCancelHandle) -> QueryError {
    if err.native_code == Some(QUERY_INTERRUPTED) && cancel.was_requested() {
        QueryError::Cancelled
    } else {
        query_error(err)
    }
}

#[async_trait::async_trait]
impl Connection for MySqlConnection {
    fn transport(&self) -> Transport {
        self.transport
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
        self.apply_commit_mode(mode).await
    }

    async fn close(&mut self) {
        // 답이 남았으면 서버가 아직 보내는 중이라 끝 인사가 섞인다. 그때는 그냥 끊는다.
        if self.leftover == Leftover::Nothing {
            let _ = send_quit(&mut self.packets).await;
        }
    }

    async fn execute(&mut self, sql: &str) -> Result<Execution<'_>, QueryError> {
        // 취소 표시는 세션이 문장을 시작하기 전에 `CancelHandle::reset`으로 지운다.
        self.discard(Errors::Swallow).await?;
        // 앞 결과를 버리는 동안 누른 취소는 이 문장의 것인데 `KILL`은 앞 문장에 닿았다. 표시가 있으면 이 문장은
        // 보내지 않고 취소로 끝낸다(27-12).
        if self.cancel.was_requested() {
            return Err(QueryError::Cancelled);
        }
        let caps = self.capabilities;
        self.packets.reset_seq();
        // 보내기 전부터 "답이 남았다"로 둔다. 여기서 버려지면 다음 명령이 답을 받아서 버린다.
        self.leftover = Leftover::Result;
        self.packets
            .write(&query_payload(sql))
            .await
            .map_err(lost)?;
        loop {
            let payload = self.packets.read().await.map_err(lost)?;
            match classify(payload, caps) {
                Ok(Reply::Ok {
                    affected_rows,
                    status,
                }) => {
                    self.note(status);
                    // 프로시저는 열 있는 결과마다 "뒤에 더 있음"을 단 OK를 보낸다. 열 있는 결과가 없이
                    // 끝나면 마지막 OK의 행 수다.
                    if !status.contains(StatusFlags::SERVER_MORE_RESULTS_EXISTS) {
                        self.leftover = Leftover::Nothing;
                        // 문장 에러는 그 문장만 되돌리고, 트랜잭션 전체를 되돌리는 에러(교착)는 그 문장의
                        // 에러로 알린다. 그래서 COMMIT이 에러 없이 롤백으로 바뀌는 일이 없다.
                        return Ok(Execution::Command {
                            rows_affected: Some(affected_rows),
                            outcome: CommandOutcome::Done,
                        });
                    }
                }
                Ok(Reply::Err) => {
                    let err = server_error(payload, caps);
                    self.leftover = Leftover::Nothing;
                    return Err(failure(err, &self.cancel));
                }
                Ok(Reply::LocalInfile) => {
                    // 파일은 읽지 않고 빈 패킷으로 답한 뒤, 그 답에 대한 서버의 답을 받아서 버린다.
                    self.packets.write(&[]).await.map_err(lost)?;
                    self.discard(Errors::Swallow).await?;
                    return Err(unexpected(
                        "서버가 클라이언트 파일을 요청했다(보내지 않았다)",
                    ));
                }
                Ok(Reply::Columns) => {
                    let count = match column_count(payload) {
                        Ok(count) => count,
                        Err(err) => {
                            self.leftover = Leftover::Broken;
                            return Err(err);
                        }
                    };
                    let defs = self.read_column_defs(count).await?;
                    self.leftover = Leftover::Rows;
                    let columns: Arc<[ColumnInfo]> = defs
                        .iter()
                        .map(|def| {
                            ColumnInfo::new(def.name.clone(), type_name(def), column_kind(def))
                                .with_origin(def.origin.clone().map(ColumnOrigin::Named))
                        })
                        .collect();
                    return Ok(Execution::Rows(Box::new(MySqlResultStream {
                        conn: self,
                        columns,
                        defs,
                        finished: false,
                        failed: None,
                    })));
                }
                Err(err) => {
                    self.leftover = Leftover::Broken;
                    return Err(unexpected(err));
                }
            }
        }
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
        catalog::object_groups(self.flavor, parent)
    }

    async fn objects(
        &mut self,
        scope: ObjectScope<'_>,
        group: ObjectGroup,
    ) -> Result<Vec<ObjectInfo>, QueryError> {
        let expressions = self.index_expressions;
        catalog::objects(self, expressions, scope, group).await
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
        let flavor = self.flavor;
        ddl::relation_details(self, flavor, schema, relation).await
    }
}

/// 열 있는 결과. 연결을 빌린다. 버리면 남은 행은 연결의 [`Leftover`]대로 다음 명령 전에 받아서 버린다.
struct MySqlResultStream<'c> {
    conn: &'c mut MySqlConnection,
    columns: Arc<[ColumnInfo]>,
    defs: Box<[ColumnDef]>,
    finished: bool,
    /// 뒤 결과(`CALL`)에서 난 에러. 이미 읽은 행을 먼저 돌려주고 다음 호출에서 돌려준다.
    failed: Option<QueryError>,
}

impl MySqlResultStream<'_> {
    /// 행 하나를 값으로 바꿔 넣는다. 서버가 보낸 값의 바이트 수를 돌려준다.
    fn push_row(
        defs: &[ColumnDef],
        payload: &[u8],
        values: &mut Vec<Value>,
    ) -> Result<usize, QueryError> {
        let mut bytes = 0;
        let mut failed = None;
        let mut index = 0;
        split_row(payload, defs.len(), |cell| {
            let def = &defs[index];
            index += 1;
            match cell {
                None => values.push(Value::Null),
                Some(raw) => {
                    bytes += raw.len();
                    match decode_text(def, raw) {
                        Ok(value) => values.push(value),
                        Err(err) => {
                            values.push(Value::Null);
                            failed.get_or_insert(QueryError::Decode {
                                column: def.name.clone(),
                                source: Box::new(err),
                            });
                        }
                    }
                }
            }
        })
        .map_err(unexpected)?;
        failed.map_or(Ok(bytes), Err)
    }
}

#[async_trait::async_trait]
impl ResultStream for MySqlResultStream<'_> {
    fn columns(&self) -> &Arc<[ColumnInfo]> {
        &self.columns
    }

    async fn next_chunk(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        if let Some(err) = self.failed.take() {
            self.finished = true;
            return Err(err);
        }
        if self.finished {
            return Ok(None);
        }
        if self.conn.leftover != Leftover::Rows {
            // 행은 다 읽었고 뒤 결과를 버리다 멈췄다(앞 호출을 버렸다). 마저 버린다.
            let outcome = self.conn.discard(Errors::Report).await;
            self.finished = true;
            return outcome.map(|()| None);
        }
        let caps = self.conn.capabilities;
        let width = self.defs.len();
        let max_rows = limit.rows.max(1);
        let mut values =
            Vec::with_capacity((max_rows.min(PREALLOC_MAX_ROWS) * width).min(PREALLOC_MAX_VALUES));
        let mut rows = 0;
        let mut bytes = 0;
        while rows < max_rows && (rows == 0 || bytes < limit.bytes) {
            let payload = match self.conn.packets.read().await {
                Ok(payload) => payload,
                Err(err) => {
                    self.finished = true;
                    return Err(lost(err));
                }
            };
            if payload.first() == Some(&0xFF) {
                let err = server_error(payload, caps);
                self.conn.leftover = Leftover::Nothing;
                self.finished = true;
                return Err(failure(err, &self.conn.cancel));
            }
            match terminator(payload, caps) {
                Ok(Some(status)) => {
                    self.conn.result_ended(status);
                    // 뒤 결과(`CALL`)는 지금 받아서 버리고, 그 에러는 알린다.
                    match self.conn.discard(Errors::Report).await {
                        Ok(()) => self.finished = true,
                        Err(err) if rows == 0 => {
                            self.finished = true;
                            return Err(err);
                        }
                        Err(err) => self.failed = Some(err),
                    }
                    break;
                }
                Ok(None) => {}
                Err(err) => {
                    self.conn.leftover = Leftover::Broken;
                    self.finished = true;
                    return Err(unexpected(err));
                }
            }
            match Self::push_row(&self.defs, payload, &mut values) {
                Ok(row_bytes) => bytes += row_bytes,
                Err(err) => {
                    // 그 뒤의 행은 받지 않는다. 남은 행은 다음 명령 전에 받아서 버린다.
                    self.finished = true;
                    return Err(err);
                }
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

    fn finished(&self) -> bool {
        self.finished
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::TransactionStatus;
    use mysql_common::constants::StatusFlags;

    use super::{column_count, transaction_status};

    /// `SERVER_STATUS_IN_TRANS`만 본다. 자동 커밋 여부나 다른 플래그와 함께 와도 같다.
    #[test]
    fn transaction_status_follows_in_trans_flag() {
        assert_eq!(
            transaction_status(StatusFlags::SERVER_STATUS_AUTOCOMMIT),
            TransactionStatus::Idle
        );
        assert_eq!(
            transaction_status(StatusFlags::empty()),
            TransactionStatus::Idle
        );
        assert_eq!(
            transaction_status(
                StatusFlags::SERVER_STATUS_IN_TRANS | StatusFlags::SERVER_STATUS_AUTOCOMMIT
            ),
            TransactionStatus::InTransaction
        );
        assert_eq!(
            transaction_status(
                StatusFlags::SERVER_STATUS_IN_TRANS | StatusFlags::SERVER_MORE_RESULTS_EXISTS
            ),
            TransactionStatus::InTransaction
        );
    }

    /// 열 수는 서버가 보낸 길이 정수다. 엉뚱하게 큰 값으로 메모리를 잡거나 패닉하지 않는다.
    #[test]
    fn column_count_is_bounded() {
        assert_eq!(column_count(&[3]).ok(), Some(3));
        assert_eq!(column_count(&[0xFC, 0xFF, 0xFF]).ok(), Some(0xFFFF));
        for hostile in [
            &[0xFD, 0x00, 0x00, 0x01][..],
            &[0xFE, 0, 0, 0, 0, 0x10, 0, 0, 0],
            &[0xFE, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
            &[0],
        ] {
            assert!(column_count(hostile).is_err(), "{hostile:?}");
        }
    }
}
