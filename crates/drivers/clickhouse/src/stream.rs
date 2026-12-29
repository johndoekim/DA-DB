//! 열이 있는 결과. 앱이 당기는 만큼 행으로 바꿔 준다.

use std::sync::Arc;
use std::time::Duration;

use dadb_core::{
    BoxError, ChunkLimit, ColumnInfo, QueryError, ResultChunk, ResultStream, tr, tr_format,
};

use crate::cancel::Running;
use crate::connection::ClickHouseConnection;
use crate::error::{cut_reason, server_error, unexpected};
use crate::exchange::{End, Exchange};
use crate::rows::{Rows, Unread};

/// 묶음 버퍼를 미리 잡을 때의 최대 행 수. 앱은 1,000행씩 부른다.
const PREALLOC_MAX_ROWS: usize = 10_000;
/// 묶음 버퍼를 미리 잡을 때의 최대 값 수(약 3 MB).
const PREALLOC_MAX_VALUES: usize = 1 << 17;

/// 다 오지 않은 행이 이보다 크면 조금 더 모아서 다시 읽는다. 큰 배열을 조각마다 처음부터 다시 읽지 않게 한다.
const LARGE_ROW: usize = 1024 * 1024;

/// 모으는 동안 이만큼 조용하면 그때까지 온 것으로 읽어 본다.
const QUIET: Duration = Duration::from_millis(100);

/// 결과 하나. 연결을 빌린다. 끝까지 받지 않고 버리면 소켓을 닫고 서버의 문장을 멈춘다.
pub(crate) struct RowStream<'c> {
    conn: &'c mut ClickHouseConnection,
    exchange: Exchange,
    /// 서버가 문장을 끝냈으면 `None`이다.
    running: Option<Running>,
    rows: Rows,
    columns: Arc<[ColumnInfo]>,
    progress: Progress,
}

/// 결과를 어디까지 받았는지.
enum Progress {
    Coming,
    /// 본문을 다 받았다. 행으로 바꿀 것이 남았을 수 있다.
    Received,
    /// 오류로 끝났다. 그 앞의 행을 다 준 뒤에 알린다.
    Failed(QueryError),
    /// 끝이나 오류를 알렸다.
    Over,
}

impl<'c> RowStream<'c> {
    /// 열이 올 때까지 받는다. 문법 오류는 이 앞에서 상태로 온다.
    pub(crate) async fn open(
        conn: &'c mut ClickHouseConnection,
        exchange: Exchange,
        running: Running,
        rows: Rows,
    ) -> Result<Self, QueryError> {
        running.receives(exchange.hang_up());
        let mut stream = Self {
            conn,
            exchange,
            running: Some(running),
            rows,
            columns: Arc::new([]),
            progress: Progress::Coming,
        };
        loop {
            if let Some(columns) = stream.rows.columns().map_err(unread)? {
                stream.columns = columns;
                return Ok(stream);
            }
            stream.receive().await;
            if let Progress::Failed(err) = &mut stream.progress {
                return Err(std::mem::replace(err, QueryError::Cancelled));
            }
        }
    }

    /// 자료를 더 받는다. 다 받았거나 끊겼으면 [`Progress`]를 바꾼다. 어디서 버려도 된다.
    async fn receive(&mut self) {
        let held = self.rows.held();
        let goal = if held > LARGE_ROW { held + held / 4 } else { 0 };
        let mut piece = tokio::select! {
            piece = self.exchange.next() => piece,
            () = unanswered(self.running.as_ref()) => {
                self.progress = Progress::Failed(QueryError::Cancelled);
                return;
            }
        };
        loop {
            match piece {
                Some(piece) => self.rows.feed(piece),
                None if self.exchange.hung_up() => return self.hung_up().await,
                None => return self.ended(),
            }
            if self.rows.held() >= goal {
                return;
            }
            match tokio::time::timeout(QUIET, self.exchange.next()).await {
                Ok(next) => piece = next,
                Err(_) => return,
            }
        }
    }

    /// 취소가 소켓을 닫았다. 서버가 답하지 않았으면 결과를 버릴 때 다시 멈추라고 한다. 어디서 버려도 된다.
    async fn hung_up(&mut self) {
        if let Some(running) = &self.running
            && running.stopped().await
            && let Some(running) = self.running.take()
        {
            running.over();
        }
        self.progress = Progress::Failed(QueryError::Cancelled);
    }

    fn ended(&mut self) {
        if let Some(running) = self.running.take() {
            running.over();
        }
        self.progress = match self.exchange.end() {
            Some(End::Whole) => {
                self.rows.end();
                self.conn.client.keep(&self.exchange);
                Progress::Received
            }
            end => Progress::Failed(match self.rows.fault() {
                Some(text) => self.conn.failure(server_error(&text, "")),
                None => QueryError::ConnectionLost(cut_reason(end)),
            }),
        };
    }

    async fn read_rows(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        let width = self.columns.len();
        let max_rows = limit.rows.max(1);
        let mut values =
            Vec::with_capacity((max_rows.min(PREALLOC_MAX_ROWS) * width).min(PREALLOC_MAX_VALUES));
        let mut rows = 0;
        let mut bytes = 0;
        while rows < max_rows && (rows == 0 || bytes < limit.bytes) {
            match self.rows.next(&mut values) {
                Ok(Some(size)) => {
                    rows += 1;
                    bytes += size;
                }
                Ok(None) if matches!(self.progress, Progress::Coming) => self.receive().await,
                Ok(None) => break,
                Err(err) => {
                    self.progress = Progress::Failed(unread(err));
                    break;
                }
            }
        }
        if rows > 0 {
            return ResultChunk::new(width, values)
                .map(Some)
                .map_err(unexpected);
        }
        match std::mem::replace(&mut self.progress, Progress::Over) {
            Progress::Failed(err) => Err(err),
            _ => Ok(None),
        }
    }
}

/// 서버가 취소를 받고도 답이 없을 때 돌아온다.
async fn unanswered(running: Option<&Running>) {
    match running {
        Some(running) => running.unanswered().await,
        None => std::future::pending().await,
    }
}

/// 읽지 못한 까닭을 알린다.
fn unread(err: Unread) -> QueryError {
    let advice = |kind: &str| -> BoxError {
        tr_format!(
            "{kind} 타입은 표시할 수 없습니다. toString()이나 finalizeAggregation()으로 바꿔 조회하세요",
            "Values of type {kind} cannot be shown. Convert them in the query with toString() or \
             finalizeAggregation()"
        )
        .into()
    };
    match err {
        Unread::Column { name, kind } => QueryError::Decode {
            source: advice(&kind),
            column: name,
        },
        Unread::Value { column } => QueryError::Decode {
            source: advice("Dynamic"),
            column,
        },
        Unread::Broken => unexpected(tr!(
            "결과가 형식에 맞지 않습니다",
            "The result does not match its format"
        )),
    }
}

#[async_trait::async_trait]
impl ResultStream for RowStream<'_> {
    fn columns(&self) -> &Arc<[ColumnInfo]> {
        &self.columns
    }

    async fn next_chunk(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        self.read_rows(limit).await
    }

    fn finished(&self) -> bool {
        match &self.progress {
            Progress::Over => true,
            Progress::Received => self.rows.held() == 0,
            Progress::Coming | Progress::Failed(_) => false,
        }
    }

    /// 서버가 보낼 것을 모두 보냈다. 남은 행은 메모리에 있다.
    fn fully_read(&self) -> bool {
        self.running.is_none() || self.exchange.ended()
    }
}
