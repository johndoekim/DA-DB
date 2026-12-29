//! 파일 가져오기(#169)와 DB 간 복사(#170)의 받는 쪽: 묶음을 차례로 넣는다. 감싸기, 취소, 되돌리기는 셀 편집 저장(#71)과 같다.
//!
//! 묶음이 실패하면 반씩 나눠 다시 넣으며 틀린 첫 행을 찾고, 그 뒤 모두 되돌린다. 앞 묶음이 들어 있는 채로 찾으므로 앞의
//! 줄과 키가 겹친 행도 찾는다.

use std::ops::ControlFlow;

use dadb_core::{
    Connection, ImportBatch, ImportPlan, QueryError, StatementGuard, TransactionStatus,
};

use super::{
    Exchange, NotSent, RunId, SaveError, SaveFailure, SaveOutcome, SaveStep, Sent, SessionEvent,
    Undo, close_wrap, open_wrap, send_save_sql, session_closed, undo_save,
};
use crate::import_feed::{FeedError, FeedReceiver, FeedStep};

/// 가져오기 하나.
#[derive(Debug)]
pub struct ImportJob {
    /// 넣기 전에 보낼 문장([`ImportPlan::before`]).
    before: Option<String>,
    /// 다 넣거나 되돌린 뒤에 보낼 문장([`ImportPlan::after`]).
    after: Option<String>,
    /// 읽은 묶음.
    batches: FeedReceiver,
}

impl ImportJob {
    /// `plan`대로 만든 `batches`를 넣는다.
    pub fn new(plan: &ImportPlan, batches: FeedReceiver) -> Self {
        Self {
            before: plan.before(),
            after: plan.after(),
            batches,
        }
    }
}

/// 가져온 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Imported {
    pub outcome: SaveOutcome,
    /// 보낸 행.
    pub rows: u64,
    /// 서버가 넣었다고 알린 행. 알리지 않은 문장이 있으면 `None`이다. 트리거가 행을 걸러 내면 보낸 행보다 적다.
    pub inserted: Option<u64>,
}

/// 가져오지 못한 까닭과 되돌린 결과.
#[derive(Debug)]
pub struct ImportError {
    pub failure: ImportFailure,
    pub undo: Undo,
}

/// 가져오지 못한 까닭.
#[derive(Debug)]
pub enum ImportFailure {
    /// 사용자가 취소했다.
    Cancelled,
    /// 트랜잭션을 열거나 커밋하지 못했다.
    Transaction(SaveFailure),
    /// 넣을 행을 끝까지 읽지 못했다.
    Feed(FeedError),
    /// 서버가 행을 받지 않았다. `lines`는 틀린 행이 있는 줄(다른 DB에서 읽었으면 몇 번째 행)의 처음과 끝이다. 행을 찾았으면
    /// 둘이 같다.
    Rows {
        lines: (u64, u64),
        error: QueryError,
    },
}

impl From<SaveFailure> for ImportFailure {
    fn from(failure: SaveFailure) -> Self {
        match failure {
            SaveFailure::Cancelled => Self::Cancelled,
            failure => Self::Transaction(failure),
        }
    }
}

impl ImportFailure {
    /// 실패한 묶음의 행이 하나도 들어가지 않은 것이 분명한지. 취소했거나 연결이 끊겼으면 서버가 이미 넣었을 수 있다.
    fn adds_nothing(&self) -> bool {
        match self {
            Self::Rows { error, .. } => !matches!(error, QueryError::ConnectionLost(_)),
            Self::Feed(_) => true,
            Self::Cancelled | Self::Transaction(_) => false,
        }
    }
}

impl ImportError {
    /// 시작하기 전에 취소했다.
    pub fn cancelled() -> Box<Self> {
        Box::new(Self {
            failure: ImportFailure::Cancelled,
            undo: Undo::Nothing,
        })
    }

    /// 넣거나 되돌리다 연결이 끊겼다. 화면은 세션을 버린다.
    pub fn connection_lost(&self) -> bool {
        let lost = |error: &QueryError| matches!(error, QueryError::ConnectionLost(_));
        let failure = match &self.failure {
            ImportFailure::Rows { error, .. }
            | ImportFailure::Transaction(SaveFailure::Wrap(error) | SaveFailure::Commit(error)) => {
                lost(error)
            }
            ImportFailure::Cancelled | ImportFailure::Transaction(_) | ImportFailure::Feed(_) => {
                false
            }
        };
        failure || matches!(&self.undo, Undo::Failed(error) if lost(error))
    }
}

/// 묶음을 차례로 넣는다. 끝까지 넣으면 닫고, 하나라도 실패하거나 취소되면 모두 되돌린다.
pub(super) async fn import(
    connection: &mut dyn Connection,
    run: RunId,
    mut job: ImportJob,
    exchange: &Exchange<'_>,
) -> Result<Imported, Box<ImportError>> {
    let wrap = open_wrap(connection, run, exchange)
        .await
        .map_err(|error| {
            let SaveError { failure, undo } = *error;
            Box::new(ImportError {
                failure: failure.into(),
                undo,
            })
        })?;
    let mut rows = 0;
    let inserted = insert_all(connection, run, &mut job, &mut rows, exchange).await;
    // 세션의 설정은 되돌리기와 상관없이 남으므로 어느 쪽이든 돌려놓는다. 커밋하면 세션을 바꿀 문장이 새 트랜잭션을 여는
    // DB가 있어 커밋보다 먼저 한다.
    let failure = match inserted {
        Ok(inserted) => {
            restore(connection, run, &job, exchange).await;
            match close_wrap(connection, run, wrap, exchange).await {
                Ok(outcome) => {
                    return Ok(Imported {
                        outcome,
                        rows,
                        inserted,
                    });
                }
                Err(failure) => failure.into(),
            }
        }
        Err(failure) => failure,
    };
    let undo = match undo_save(connection, run, wrap, exchange).await {
        Undo::NoTransaction if rows == 0 && failure.adds_nothing() => Undo::Nothing,
        undo => undo,
    };
    restore(connection, run, &job, exchange).await;
    Err(Box::new(ImportError { failure, undo }))
}

/// 세션의 설정을 되돌린다. 실패해도 가져온 결과는 그대로다.
async fn restore(
    connection: &mut dyn Connection,
    run: RunId,
    job: &ImportJob,
    exchange: &Exchange<'_>,
) {
    if let Some(after) = &job.after {
        let _ = send_save_sql(connection, (run, after), SaveStep::Undo, exchange).await;
    }
}

/// 모든 묶음을 넣는다. 서버가 넣었다고 알린 행을 준다. `rows`에는 보낸 행을 더한다.
async fn insert_all(
    connection: &mut dyn Connection,
    run: RunId,
    job: &mut ImportJob,
    rows: &mut u64,
    exchange: &Exchange<'_>,
) -> Result<Option<u64>, ImportFailure> {
    if let Some(before) = &job.before {
        match send_save_sql(connection, (run, before), SaveStep::Forward, exchange).await {
            Ok(Ok(_)) => {}
            Ok(Err(QueryError::Cancelled)) | Err(NotSent::Cancelled) => {
                return Err(ImportFailure::Cancelled);
            }
            Ok(Err(error)) => return Err(ImportFailure::Transaction(SaveFailure::Wrap(error))),
            Err(NotSent::Closed) => {
                return Err(ImportFailure::Transaction(SaveFailure::Wrap(
                    session_closed(),
                )));
            }
        }
    }
    let mut parts = Parts {
        connection,
        run,
        guard: StatementGuard::new(exchange.close_rule.dialect),
        exchange,
    };
    let mut inserted = Some(0);
    loop {
        // 느린 디스크나 네트워크 드라이브를 기다리는 동안에도 취소할 수 있다.
        // 취소가 먼저다. 다른 DB에서 읽던 쪽(#170)도 함께 취소돼 길이 닫혔을 수 있다.
        let next = tokio::select! {
            biased;
            () = exchange.gate.wait_cancelled(run) => return Err(ImportFailure::Cancelled),
            next = job.batches.recv() => next,
        };
        let read = match next {
            Some(FeedStep::Batch(read)) => read,
            Some(FeedStep::End) => return Ok(inserted),
            Some(FeedStep::Failed(error)) => return Err(ImportFailure::Feed(error)),
            None => return Err(ImportFailure::Feed(FeedError::Stopped)),
        };
        match parts.insert(read.batch.sql()).await {
            Ok(affected) => {
                inserted = inserted.zip(affected).map(|(sum, rows)| sum + rows);
            }
            Err(NotInserted::Cancelled) => return Err(ImportFailure::Cancelled),
            Err(NotInserted::Failed(error)) => {
                return Err(parts.find_row(&read.batch, error).await);
            }
        }
        *rows += read.batch.row_count() as u64;
        exchange.send(SessionEvent::Importing {
            run,
            rows: *rows,
            read: read.read,
        });
    }
}

/// 문장 하나가 행을 넣지 못한 까닭.
enum NotInserted {
    Cancelled,
    Failed(QueryError),
}

/// 묶음을 넣는 손. 실패한 문장만 되돌려 이어서 넣을 수 있게 한다.
struct Parts<'c, 'e> {
    connection: &'c mut dyn Connection,
    run: RunId,
    guard: Option<StatementGuard>,
    exchange: &'c Exchange<'e>,
}

impl Parts<'_, '_> {
    /// 문장 하나를 넣는다. 실패하면 그 문장만 되돌린다. 서버가 알린 행 수를 준다.
    async fn insert(&mut self, sql: &str) -> Result<Option<u64>, NotInserted> {
        if let Some(guard) = self.guard {
            self.send(guard.open).await?;
        }
        match self.send(sql).await {
            Ok(affected) => {
                if let Some(guard) = self.guard {
                    self.send(guard.release).await?;
                }
                Ok(affected)
            }
            Err(NotInserted::Failed(error)) => {
                if let Some(guard) = self.guard {
                    // 되돌리지 못했으면 트랜잭션이 실패 상태로 남고, 틀린 행을 더 찾지 않는다.
                    for sql in [guard.rollback, guard.release] {
                        let _ = self.send(sql).await;
                    }
                }
                Err(NotInserted::Failed(error))
            }
            cancelled => cancelled,
        }
    }

    async fn send(&mut self, sql: &str) -> Result<Option<u64>, NotInserted> {
        let sent = send_save_sql(
            self.connection,
            (self.run, sql),
            SaveStep::Forward,
            self.exchange,
        )
        .await;
        match sent {
            Ok(Ok(Sent::Command { rows_affected, .. })) => Ok(rows_affected),
            Ok(Ok(Sent::Rows { .. })) => Ok(None),
            Ok(Err(QueryError::Cancelled)) | Err(NotSent::Cancelled) => Err(NotInserted::Cancelled),
            Ok(Err(error)) => Err(NotInserted::Failed(error)),
            Err(NotSent::Closed) => Err(NotInserted::Failed(session_closed())),
        }
    }

    /// `batch`를 넣지 못했다. 틀린 첫 행을 찾는다. 되돌릴 것이므로 맞는 행을 넣어 가며 찾는다.
    async fn find_row(&mut self, batch: &ImportBatch, error: QueryError) -> ImportFailure {
        // `first` 앞은 넣었고, `first..end`에 틀린 행이 있다.
        let (mut first, mut end, mut error) = (0, batch.row_count(), error);
        while end - first > 1 && self.can_go_on(&error) {
            let middle = first.midpoint(end);
            match self.try_rows(batch, first..middle, &mut error).await {
                ControlFlow::Continue(true) => first = middle,
                ControlFlow::Continue(false) => end = middle,
                ControlFlow::Break(()) => return ImportFailure::Cancelled,
            }
        }
        // 남은 행 하나의 까닭을 다시 듣는다. 앞의 까닭은 여러 행을 넣다 들은 것이다.
        if end - first == 1 && batch.row_count() > 1 && self.can_go_on(&error) {
            match self.try_rows(batch, first..end, &mut error).await {
                ControlFlow::Continue(false) => {}
                // 혼자서는 들어간다. 어느 행인지 말할 수 없다.
                ControlFlow::Continue(true) => (first, end) = (0, batch.row_count()),
                ControlFlow::Break(()) => return ImportFailure::Cancelled,
            }
        }
        ImportFailure::Rows {
            lines: (batch.line(first), batch.line(end - 1)),
            error,
        }
    }

    /// `rows`번째 행들을 넣어 본다. 들어갔는지를 주고, 실패했으면 `error`를 그 까닭으로 바꾼다. 취소되면 멈춘다.
    async fn try_rows(
        &mut self,
        batch: &ImportBatch,
        rows: std::ops::Range<usize>,
        error: &mut QueryError,
    ) -> ControlFlow<(), bool> {
        match self.insert(&batch.part(rows)).await {
            Ok(_) => ControlFlow::Continue(true),
            Err(NotInserted::Cancelled) => ControlFlow::Break(()),
            Err(NotInserted::Failed(failed)) => {
                *error = failed;
                ControlFlow::Continue(false)
            }
        }
    }

    /// 트랜잭션이 남아 있어 더 넣어 볼 수 있는지. 서버가 트랜잭션까지 버렸으면(SQL Server의 일부 오류, 교착 상태) 이어서
    /// 넣는 문장이 바로 커밋된다.
    fn can_go_on(&self, error: &QueryError) -> bool {
        !matches!(error, QueryError::ConnectionLost(_))
            && self.exchange.close_rule.transaction.get() == TransactionStatus::InTransaction
    }
}
