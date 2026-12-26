//! DB 간 복사(#170)의 보내는 쪽: 문장 하나를 실행해 받은 행을 받는 DB의 `INSERT` 묶음으로 바꿔 넘긴다.
//!
//! 끝까지 읽었을 때만 끝을 알린다. 취소, 서버 오류, 끊긴 연결, 담을 수 없는 값이면 까닭을 넘기고, 받는 쪽은 모두 되돌린다.
//! 도중에 그만두면 서버의 문장을 취소하고 남은 행을 받아서 버린다. 화면은 이 연결에 열린 트랜잭션이 없을 때만 시작하므로
//! 취소해도 사용자의 변경을 잃지 않는다.

use std::pin::pin;
use std::sync::Arc;

use dadb_core::{
    ColumnInfo, ColumnKind, Connection, Execution, ImportPlan, ImportWriter, QueryError,
    ResultStream, tr,
};

use super::{Exchange, RunId, session_closed, skip_rows};
use crate::cancel_gate::Begin;
use crate::import_feed::{FeedError, FeedSender, FeedStep, ReadBatch, SourceError};
use crate::local_zone::pc_time_zone;
use crate::query_state::CHUNK;
use crate::tunnel::explain_lost;

/// 읽어서 넘기기 하나.
#[derive(Debug)]
pub struct ReadOutJob {
    /// 실행할 문장. 읽기 하나다.
    pub sql: String,
    /// 창에서 고를 때의 결과 열. 다르면 넘기지 않는다.
    pub columns: Vec<(Box<str>, ColumnKind)>,
    /// 받는 테이블. 열의 `field`는 이 결과의 열 번호다.
    pub plan: ImportPlan,
    pub feed: FeedSender,
}

/// 다 넘기지 못한 까닭.
#[derive(Debug, Clone)]
pub enum ReadOutError {
    /// 이 연결의 문장이 실패했다(취소 포함).
    Query(Arc<QueryError>),
    /// 담을 수 없는 값이거나 받는 쪽이 먼저 끝나 그만 읽었다. 까닭은 받는 쪽이 알린다. `rows`는 그때까지 읽은 행이다.
    Given { rows: u64 },
}

impl ReadOutError {
    /// 시작하기 전에 취소했다.
    pub(super) fn cancelled() -> Self {
        Self::Query(Arc::new(QueryError::Cancelled))
    }

    /// 연결이 끊겼다. 화면은 세션을 버린다.
    pub fn connection_lost(&self) -> bool {
        matches!(self, Self::Query(error) if matches!(**error, QueryError::ConnectionLost(_)))
    }
}

/// 그만 읽는 까닭.
enum Stop {
    Source(SourceError),
    /// 받는 쪽이 먼저 끝났다.
    NoReceiver,
}

impl From<QueryError> for Stop {
    fn from(error: QueryError) -> Self {
        Self::Source(SourceError::Query(Arc::new(error)))
    }
}

/// 받는 쪽으로 가는 길. 까닭을 알리면 닫힌다.
struct Outlet<'a> {
    feed: Option<FeedSender>,
    run: RunId,
    exchange: &'a Exchange<'a>,
}

impl Outlet<'_> {
    /// 받는 쪽에 넘긴다. 받는 쪽이 앞의 묶음을 넣는 동안 기다리고, 그동안 취소하면 그만둔다.
    async fn send(&self, step: FeedStep) -> Result<(), Stop> {
        let feed = self.feed.as_ref().ok_or(Stop::NoReceiver)?;
        tokio::select! {
            biased;
            () = self.exchange.gate.wait_cancelled(self.run) => Err(QueryError::Cancelled.into()),
            sent = feed.send(step) => sent.map_err(|_| Stop::NoReceiver),
        }
    }

    /// 받는 쪽에 까닭을 알리고 닫는다. 취소했으면 앞의 묶음을 넣기를 기다리지 않는다. 듣지 못한 받는 쪽도 길이 닫힌 것을
    /// 보고 되돌린다.
    async fn fail(&mut self, error: SourceError) {
        let Some(feed) = self.feed.take() else {
            return;
        };
        tokio::select! {
            biased;
            _ = feed.send(FeedStep::Failed(FeedError::Source(error))) => {}
            () = self.exchange.gate.wait_cancelled(self.run) => {}
        }
    }

    /// 서버의 답을 기다린다. 그동안 취소하거나 연결을 버리면 답이 오기 전에 받는 쪽에 알린다. 서버가 취소에 답하지 않아도
    /// 받는 쪽은 바로 되돌린다.
    async fn wait<T>(
        &mut self,
        answer: impl Future<Output = Result<T, QueryError>>,
    ) -> Result<T, QueryError> {
        let mut answer = pin!(answer);
        tokio::select! {
            biased;
            answered = &mut answer => return answered,
            () = self.exchange.gate.wait_cancelled(self.run) => {}
        }
        self.fail(SourceError::Query(Arc::new(QueryError::Cancelled)))
            .await;
        answer.await
    }

    /// 받는 쪽에 까닭을 알리고, 화면에 줄 까닭을 준다. `rows`는 그때까지 읽은 행이다.
    async fn stop(&mut self, stop: Stop, rows: u64) -> ReadOutError {
        let Stop::Source(error) = stop else {
            return ReadOutError::Given { rows };
        };
        let failure = match &error {
            SourceError::Query(error) => ReadOutError::Query(Arc::clone(error)),
            SourceError::ColumnsChanged | SourceError::Row(_) => ReadOutError::Given { rows },
        };
        self.fail(error).await;
        failure
    }
}

/// 문장을 실행해 행을 넘긴다. 넘긴 행 수를 준다.
pub(super) async fn read_out(
    connection: &mut dyn Connection,
    run: RunId,
    job: ReadOutJob,
    exchange: &Exchange<'_>,
) -> Result<u64, ReadOutError> {
    let mut outlet = Outlet {
        feed: Some(job.feed),
        run,
        exchange,
    };
    let sent = match exchange.gate.begin(run, exchange.options.cancel_wait).await {
        Begin::Go => {
            let writer = ImportWriter::new(job.plan);
            let sent = send_rows(connection, (&job.sql, &job.columns), writer, &mut outlet).await;
            exchange.gate.end();
            sent
        }
        Begin::Cancelled => Err(outlet.stop(QueryError::Cancelled.into(), 0).await),
        Begin::Closed => Err(outlet.stop(session_closed().into(), 0).await),
    };
    exchange.flush_messages();
    sent
}

async fn send_rows(
    connection: &mut dyn Connection,
    (sql, columns): (&str, &[(Box<str>, ColumnKind)]),
    writer: ImportWriter,
    outlet: &mut Outlet<'_>,
) -> Result<u64, ReadOutError> {
    let mut stream = match outlet.wait(connection.execute(sql)).await {
        Ok(Execution::Rows(stream)) => stream,
        Ok(Execution::Command { .. }) => {
            let error = QueryError::Unexpected(
                tr!("문장에 결과가 없습니다", "The statement returned no result").into(),
            );
            return Err(outlet.stop(error.into(), 0).await);
        }
        Err(error) => {
            let error = explain_lost(error, outlet.exchange.tunnel);
            return Err(outlet.stop(error.into(), 0).await);
        }
    };
    let mut rows = 0;
    match pass_rows(&mut *stream, columns, writer, &mut rows, outlet).await {
        Ok(()) => Ok(rows),
        Err(stop) => {
            // 까닭을 먼저 넘긴다. 취소가 서버에 닿지 않아도 받는 쪽은 바로 되돌리기 시작한다.
            let failure = outlet.stop(stop, rows).await;
            outlet.exchange.gate.cancel_once(outlet.run);
            while matches!(skip_rows(&mut *stream).await, Ok(true)) {}
            Err(failure)
        }
    }
}

/// 결과의 행을 묶음으로 바꿔 끝까지 넘긴다. 읽은 행을 `rows`에 센다.
async fn pass_rows(
    stream: &mut dyn ResultStream,
    columns: &[(Box<str>, ColumnKind)],
    mut writer: ImportWriter,
    rows: &mut u64,
    outlet: &mut Outlet<'_>,
) -> Result<(), Stop> {
    if !same_columns(stream.columns(), columns) {
        return Err(Stop::Source(SourceError::ColumnsChanged));
    }
    let tunnel = outlet.exchange.tunnel;
    let lost = |error| Stop::from(explain_lost(error, tunnel));
    let zone = pc_time_zone();
    while let Some(chunk) = outlet.wait(stream.next_chunk(CHUNK)).await.map_err(lost)? {
        for row in (0..chunk.row_count()).filter_map(|row| chunk.row(row)) {
            *rows += 1;
            let full = writer
                .push_values(row, *rows, &zone)
                .map_err(|error| Stop::Source(SourceError::Row(error)))?;
            if let Some(batch) = full {
                outlet
                    .send(FeedStep::Batch(ReadBatch { batch, read: 0 }))
                    .await?;
            }
        }
    }
    // 문장이 끝까지 성공해야 끝이다. 행을 다 보낸 뒤에 실패하는 문장도 있다.
    if outlet.wait(stream.next_result()).await.map_err(lost)? {
        while outlet.wait(skip_rows(stream)).await.map_err(lost)? {}
    }
    if let Some(batch) = writer.finish() {
        outlet
            .send(FeedStep::Batch(ReadBatch { batch, read: 0 }))
            .await?;
    }
    outlet.send(FeedStep::End).await
}

fn same_columns(now: &[ColumnInfo], chosen: &[(Box<str>, ColumnKind)]) -> bool {
    now.len() == chosen.len()
        && now
            .iter()
            .zip(chosen)
            .all(|(now, (name, kind))| now.name == *name && now.kind == *kind)
}
