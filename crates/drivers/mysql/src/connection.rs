//! 연결 하나와 그 결과 스트림.
//!
//! 문장은 `COM_QUERY`(텍스트 프로토콜)로 보낸다. 행은 `next_chunk`가 당길 때만 소켓에서 읽는다. 다 받지 않고
//! 버린 결과는 다음 명령 전에 받아서 버린다(PostgreSQL 드라이버와 같은 뜻). 프로시저가 결과 집합을 여럿 내면
//! 열 있는 첫 결과를 돌려주고, 나머지는 첫 결과가 끝날 때 받아서 버린다.

use std::sync::Arc;

use dadb_core::{
    CancelHandle, ChunkLimit, ColumnInfo, ColumnMeta, Connection, Execution, QueryError,
    RelationInfo, ResultChunk, ResultStream, SchemaInfo, ServerError, Transport, Value,
};
use mysql_common::constants::{CapabilityFlags, StatusFlags};

use crate::cancel::MySqlCancelHandle;
use crate::catalog;
use crate::columns::{ColumnDef, column_def, lenenc_int, split_row};
use crate::command::{
    CommandOk, Reply, classify, query_payload, refuse_local_infile, run_command, terminator,
};
use crate::decode::{column_kind, decode_text, type_name};
use crate::error::{lost, query_error, server_error, unexpected};
use crate::handshake::Established;
use crate::packet::Packets;
use crate::stream::Stream;

/// 묶음 버퍼를 미리 잡을 때의 최대 행 수. 행 한도가 비정상적으로 커도 미리 잡는 메모리를 이만큼으로 막는다.
/// 앱은 1,000행씩 부른다.
const PREALLOC_MAX_ROWS: usize = 10_000;

/// 서버가 KILL로 멈춘 문장의 에러 번호(`ER_QUERY_INTERRUPTED`).
const QUERY_INTERRUPTED: i32 = 1317;

/// 다 받지 않고 버린 결과. 다음 명령 전에 받아서 버린다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leftover {
    Nothing,
    /// 결과 집합의 행이 남았다.
    Rows,
    /// 결과 집합은 끝났고 뒤에 결과가 더 있다(`CALL`).
    MoreResults,
}

pub(crate) struct MySqlConnection {
    packets: Packets<Stream>,
    capabilities: CapabilityFlags,
    transport: Transport,
    cancel: Arc<MySqlCancelHandle>,
    leftover: Leftover,
}

impl MySqlConnection {
    pub(crate) fn new(established: Established, cancel: Arc<MySqlCancelHandle>) -> Self {
        Self {
            packets: established.packets,
            capabilities: established.capabilities,
            transport: established.transport,
            cancel,
            leftover: Leftover::Nothing,
        }
    }

    /// 결과 없는 문장(연결 설정 등).
    pub(crate) async fn command(&mut self, sql: &str) -> Result<CommandOk, QueryError> {
        self.discard_leftover().await?;
        run_command(&mut self.packets, self.capabilities, sql).await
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

    /// 남은 결과를 받아서 버린다. 버리는 결과의 서버 에러는 그 결과를 끝낼 뿐이라 돌려주지 않는다. 소켓 에러는
    /// 돌려준다(연결이 끊겼다).
    async fn discard_leftover(&mut self) -> Result<(), QueryError> {
        let caps = self.capabilities;
        loop {
            match self.leftover {
                Leftover::Nothing => return Ok(()),
                Leftover::Rows => {
                    self.leftover = Leftover::Nothing;
                    if let Some(status) = discard_rows(&mut self.packets, caps).await?
                        && status.contains(StatusFlags::SERVER_MORE_RESULTS_EXISTS)
                    {
                        self.leftover = Leftover::MoreResults;
                    }
                }
                Leftover::MoreResults => {
                    self.leftover = Leftover::Nothing;
                    if discard_next_result(&mut self.packets, caps).await? {
                        self.leftover = Leftover::MoreResults;
                    }
                }
            }
        }
    }
}

/// 행을 결과 끝까지 받아서 버린다. 끝의 상태를 돌려주고, 서버 에러로 끝나면 `None`이다.
async fn discard_rows(
    packets: &mut Packets<Stream>,
    caps: CapabilityFlags,
) -> Result<Option<StatusFlags>, QueryError> {
    loop {
        let payload = packets.read().await.map_err(lost)?;
        if payload.first() == Some(&0xFF) {
            return Ok(None);
        }
        if let Some(status) = terminator(payload, caps).map_err(unexpected)? {
            return Ok(Some(status));
        }
    }
}

/// 다음 결과 하나를 받아서 버린다. 뒤에 결과가 더 있으면 `true`다.
async fn discard_next_result(
    packets: &mut Packets<Stream>,
    caps: CapabilityFlags,
) -> Result<bool, QueryError> {
    let payload = packets.read().await.map_err(lost)?;
    match classify(payload, caps).map_err(unexpected)? {
        Reply::Ok { status, .. } => Ok(status.contains(StatusFlags::SERVER_MORE_RESULTS_EXISTS)),
        Reply::Err => Ok(false),
        Reply::LocalInfile => {
            refuse_local_infile(packets, caps).await?;
            Ok(false)
        }
        Reply::Columns => {
            let count = column_count(payload)?;
            skip_column_defs(packets, caps, count).await?;
            Ok(discard_rows(packets, caps)
                .await?
                .is_some_and(|status| status.contains(StatusFlags::SERVER_MORE_RESULTS_EXISTS)))
        }
    }
}

fn column_count(payload: &[u8]) -> Result<usize, QueryError> {
    lenenc_int(payload)
        .and_then(|(count, _)| usize::try_from(count).ok())
        .filter(|&count| count > 0)
        .ok_or_else(|| unexpected("열 수를 읽지 못했다"))
}

/// 열 정의 패킷과(옛 프로토콜이면) 뒤의 EOF를 읽는다.
async fn read_column_defs(
    packets: &mut Packets<Stream>,
    caps: CapabilityFlags,
    count: usize,
) -> Result<Box<[ColumnDef]>, QueryError> {
    let mut defs = Vec::with_capacity(count);
    for _ in 0..count {
        let payload = packets.read().await.map_err(lost)?;
        defs.push(column_def(payload).map_err(unexpected)?);
    }
    if !caps.contains(CapabilityFlags::CLIENT_DEPRECATE_EOF) {
        packets.read().await.map_err(lost)?;
    }
    Ok(defs.into())
}

async fn skip_column_defs(
    packets: &mut Packets<Stream>,
    caps: CapabilityFlags,
    count: usize,
) -> Result<(), QueryError> {
    let extra = usize::from(!caps.contains(CapabilityFlags::CLIENT_DEPRECATE_EOF));
    for _ in 0..count + extra {
        packets.read().await.map_err(lost)?;
    }
    Ok(())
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

    async fn execute(&mut self, sql: &str) -> Result<Execution<'_>, QueryError> {
        // 취소 표시는 세션이 문장을 시작하기 전에 `CancelHandle::reset`으로 지운다.
        self.discard_leftover().await?;
        let caps = self.capabilities;
        self.packets.reset_seq();
        self.packets
            .write(&query_payload(sql))
            .await
            .map_err(lost)?;
        loop {
            let payload = self.packets.read().await.map_err(lost)?;
            match classify(payload, caps).map_err(unexpected)? {
                Reply::Ok {
                    affected_rows,
                    status,
                } => {
                    // 프로시저는 열 있는 결과마다 "뒤에 더 있음"을 단 OK를 보낸다. 열 있는 결과가 없이
                    // 끝나면 마지막 OK의 행 수다.
                    if !status.contains(StatusFlags::SERVER_MORE_RESULTS_EXISTS) {
                        return Ok(Execution::Command {
                            rows_affected: Some(affected_rows),
                        });
                    }
                }
                Reply::Err => return Err(failure(server_error(payload, caps), &self.cancel)),
                Reply::LocalInfile => {
                    refuse_local_infile(&mut self.packets, caps).await?;
                    return Err(unexpected(
                        "서버가 클라이언트 파일을 요청했다(보내지 않았다)",
                    ));
                }
                Reply::Columns => {
                    let count = column_count(payload)?;
                    let defs = read_column_defs(&mut self.packets, caps, count).await?;
                    let columns: Arc<[ColumnInfo]> = defs
                        .iter()
                        .map(|def| {
                            ColumnInfo::new(def.name.clone(), type_name(def), column_kind(def))
                        })
                        .collect();
                    return Ok(Execution::Rows(Box::new(MySqlResultStream {
                        conn: self,
                        columns,
                        defs,
                        finished: false,
                    })));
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
}

/// 열 있는 결과. 연결을 빌린다.
struct MySqlResultStream<'c> {
    conn: &'c mut MySqlConnection,
    columns: Arc<[ColumnInfo]>,
    defs: Box<[ColumnDef]>,
    finished: bool,
}

impl MySqlResultStream<'_> {
    /// 결과가 끝났다. 뒤에 결과가 더 있으면 지금 받아서 버린다.
    async fn finish(&mut self, status: StatusFlags) -> Result<(), QueryError> {
        self.finished = true;
        if status.contains(StatusFlags::SERVER_MORE_RESULTS_EXISTS) {
            self.conn.leftover = Leftover::MoreResults;
            self.conn.discard_leftover().await?;
        }
        Ok(())
    }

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

impl Drop for MySqlResultStream<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.conn.leftover = Leftover::Rows;
        }
    }
}

#[async_trait::async_trait]
impl ResultStream for MySqlResultStream<'_> {
    fn columns(&self) -> &Arc<[ColumnInfo]> {
        &self.columns
    }

    async fn next_chunk(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        if self.finished {
            return Ok(None);
        }
        let caps = self.conn.capabilities;
        let width = self.defs.len();
        let max_rows = limit.rows.max(1);
        let mut values = Vec::with_capacity(max_rows.min(PREALLOC_MAX_ROWS) * width);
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
                self.finished = true;
                return Err(failure(server_error(payload, caps), &self.conn.cancel));
            }
            match terminator(payload, caps) {
                Ok(Some(status)) => {
                    self.finish(status).await?;
                    break;
                }
                Ok(None) => {}
                Err(err) => {
                    self.finished = true;
                    return Err(unexpected(err));
                }
            }
            match Self::push_row(&self.defs, payload, &mut values) {
                Ok(row_bytes) => bytes += row_bytes,
                Err(err) => {
                    // 그 뒤의 행은 받지 않는다. 남은 행은 다음 명령 전에 받아서 버린다.
                    self.finished = true;
                    self.conn.leftover = Leftover::Rows;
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
