//! `COPY … TO STDOUT`의 줄을 결과로 보인다(#82).
//!
//! 서버는 줄마다 `CopyData` 메시지 하나를 보낸다. 형식과 선택지는 문장에서 읽고([`copy_layout`]), 열 이름은 `HEADER`면
//! 첫 줄, 아니면 같은 열을 내는 조회를 준비해서 얻는다([`copy_source_query`]). 값은 모두 글자다.

use std::pin::Pin;
use std::sync::Arc;

use bytes::Bytes;
use dadb_core::{
    ChunkLimit, ColumnInfo, ColumnKind, CommandOutcome, CopyLayout, Execution, QueryError,
    ResultChunk, ResultStream, Value, copy_layout, copy_source_query, decode_copy_line, tr_format,
};
use futures_util::StreamExt as _;
use tokio_postgres::CopyOutStream;

use crate::cancel::PgCancelHandle;
use crate::connection::{
    PREALLOC_MAX_ROWS, PgConnection, StreamState, note_read_error, settled, unexpected,
};
use crate::error::query_error;
use crate::ready::ReadyLog;

/// 머리글에 보일 타입 이름. 값은 서버가 글자로 보낸 그대로다.
const COPY_TYPE: &str = "text";

/// 선택지를 읽지 못해 줄을 통째로 보일 때의 열 이름.
const LINE_COLUMN: &str = "COPY";

/// `COPY … TO STDOUT`을 실행하고 첫 줄까지 읽어 열을 정한다.
pub(crate) async fn execute<'c>(
    conn: &'c PgConnection,
    sql: &str,
) -> Result<Execution<'c>, QueryError> {
    let (client, cancel, ready) = (&conn.client, &*conn.cancel, &*conn.ready);
    let to_query_error = |err| query_error(err, cancel);
    let layout = copy_layout(sql).unwrap_or(CopyLayout::Lines);
    let header = matches!(&layout, CopyLayout::Columns(options) if options.header);
    // 머리글이 없으면 같은 열을 내는 조회를 준비해 이름을 얻는다. 준비가 실패하면 `COPY`도 같은 까닭으로 실패하므로
    // 그 에러를 알린다(트랜잭션 안이면 실패한 준비가 트랜잭션을 깨서 `COPY`의 에러가 가려진다).
    let mut names: Option<Vec<Box<str>>> = None;
    if !header
        && matches!(layout, CopyLayout::Columns(_))
        && let Some(source) = copy_source_query(sql)
    {
        let statement =
            settled(client.prepare(&source).await.map_err(to_query_error), ready).await?;
        names = Some(
            statement
                .columns()
                .iter()
                .map(|column| Box::from(column.name()))
                .collect(),
        )
        .filter(|names: &Vec<Box<str>>| !names.is_empty());
    }
    cancel.refuse_if_requested()?;
    let mut lines =
        Box::pin(settled(client.copy_out(sql).await.map_err(to_query_error), ready).await?);
    let mut first = next_line(&mut lines, cancel, ready).await?;
    if header && let Some(line) = first.take() {
        let mut values = Vec::new();
        decode_copy_line(&line, &layout, &mut values);
        names = Some(values.into_iter().map(header_name).collect());
        first = next_line(&mut lines, cancel, ready).await?;
    }
    // 첫 줄의 칸 수. 열로 나눌 때만 센다.
    let fields = match (&layout, &first) {
        (CopyLayout::Columns(_), Some(line)) => {
            let mut values = Vec::new();
            decode_copy_line(line, &layout, &mut values);
            Some(values.len())
        }
        _ => None,
    };
    let names = match (names, fields) {
        // 준비한 조회의 열이 칸 수와 다르면 이름을 버린다. `COPY 표`는 생성 열을 빼는데 `SELECT *`는 넣는다.
        (Some(names), Some(fields)) if names.len() != fields => numbered(fields),
        (Some(names), _) => names,
        // 이름을 모르면 첫 줄의 칸 수로 "1", "2", …를 붙인다.
        (None, Some(fields)) => numbered(fields),
        (None, None) => {
            if matches!(layout, CopyLayout::Columns(_)) {
                // 줄이 없으면 열도 모른다.
                return Ok(Execution::Command {
                    rows_affected: Some(0),
                    outcome: CommandOutcome::Done,
                });
            }
            vec![Box::from(LINE_COLUMN)]
        }
    };
    let columns: Arc<[ColumnInfo]> = names
        .into_iter()
        .map(|name| ColumnInfo::new(name, COPY_TYPE, ColumnKind::Text))
        .collect();
    let state = if first.is_some() {
        StreamState::Open
    } else {
        StreamState::Finished
    };
    Ok(Execution::Rows(Box::new(PgCopyStream {
        lines,
        layout,
        columns,
        first,
        conn,
        state,
        failure: None,
    })))
}

/// 이름을 모르는 열 `count`개의 이름 "1", "2", ….
fn numbered(count: usize) -> Vec<Box<str>> {
    (1..=count)
        .map(|number| number.to_string().into_boxed_str())
        .collect()
}

/// 열을 정하기 전에 줄 하나를 읽는다. 에러면 `ReadyForQuery`까지 기다린다.
async fn next_line(
    lines: &mut Pin<Box<CopyOutStream>>,
    cancel: &PgCancelHandle,
    ready: &ReadyLog,
) -> Result<Option<Bytes>, QueryError> {
    match lines.next().await {
        Some(line) => {
            let line = line.map_err(|err| query_error(err, cancel));
            settled(line, ready).await.map(Some)
        }
        None => Ok(None),
    }
}

/// 머리글 줄의 칸. 이름이 NULL 글자와 같으면 빈 이름이다.
fn header_name(value: Value) -> Box<str> {
    match value {
        Value::Text(name) => name,
        _ => Box::from(""),
    }
}

/// `COPY … TO STDOUT`의 결과. 받는 쪽이 `next_chunk`를 부를 때만 소켓에서 읽는다.
struct PgCopyStream<'c> {
    lines: Pin<Box<CopyOutStream>>,
    layout: CopyLayout,
    columns: Arc<[ColumnInfo]>,
    /// 열을 정하려고 먼저 읽은 첫 데이터 줄.
    first: Option<Bytes>,
    /// `execute`가 연결을 `&mut`로 빌려, 결과가 열려 있는 동안 같은 연결로 다음 문장을 실행하지 못한다.
    conn: &'c PgConnection,
    state: StreamState,
    /// 결과를 끝낸 에러. 돌려주기 전에 되돌리는 동안 `next_chunk`가 버려질 수 있어 여기 둔다.
    failure: Option<QueryError>,
}

/// 끝까지 읽기 전에 버려지면 연결에 알린다(27-12).
impl Drop for PgCopyStream<'_> {
    fn drop(&mut self) {
        if self.state == StreamState::Open {
            self.conn.ready.abandon();
        }
    }
}

impl PgCopyStream<'_> {
    async fn collect(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        let max_rows = limit.rows.max(1);
        let width = self.columns.len();
        let mut values = Vec::with_capacity(max_rows.min(PREALLOC_MAX_ROWS) * width);
        let mut rows = 0;
        let mut bytes = 0_usize;
        while rows < max_rows {
            let line = if let Some(line) = self.first.take() {
                line
            } else if let Some(line) = self.lines.next().await {
                line.map_err(|err| query_error(err, &self.conn.cancel))?
            } else {
                self.state = StreamState::Finished;
                break;
            };
            bytes = bytes.saturating_add(line.len());
            let before = values.len();
            decode_copy_line(&line, &self.layout, &mut values);
            let fields = values.len() - before;
            if fields != width {
                return Err(unexpected(tr_format!(
                    "COPY 줄의 항목 수({fields})가 열 수({width})와 다릅니다",
                    "The number of COPY fields ({fields}) does not match the number of columns \
                     ({width})"
                )));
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
impl ResultStream for PgCopyStream<'_> {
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
