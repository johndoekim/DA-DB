//! 구조를 바꾸는 문장들을 차례로 실행한다(#172). 감싸기와 되돌리기는 셀 편집 저장(#71)과 같다.
//!
//! 구조를 바꾸는 문장을 트랜잭션으로 되돌릴 수 없는 DB(MySQL)에서는 감싸지 않는다. 문장마다 서버가 바로 저장하고, 그 앞에
//! 열려 있던 트랜잭션도 커밋한다. 그래서 열린 트랜잭션이 있으면 시작하지 않고, 중간에 실패하면 몇 문장이 실행됐는지 알린다.

use dadb_core::{
    Connection, DesignFeature, QueryError, StrictMode, TableDesign, TransactionStatus, supports,
};

use super::{
    Exchange, NotSent, RunId, SaveError, SaveFailure, SaveOutcome, SaveStep, Undo, close_wrap,
    open_wrap, send_save_sql, session_closed, undo_save,
};
use crate::cancel_gate::Begin;
use crate::catalog_session::read_design;

/// 구조 바꾸기 하나.
#[derive(Debug)]
pub struct AlterJob {
    /// 차례로 실행할 문장.
    pub statements: Vec<String>,
    /// 문장을 만들 때 본 구조. 실행하기 전에 다시 읽어 다르면 시작하지 않는다. 견줄 것이 없으면(만들기, 이름 바꾸기, 삭제)
    /// `None`이다.
    pub seen: Option<Box<TableDesign>>,
}

/// 바꾸지 못한 까닭과 남은 것.
#[derive(Debug)]
pub struct AlterError {
    pub failure: AlterFailure,
    pub left: AlterLeft,
}

/// 바꾸지 못한 까닭.
#[derive(Debug)]
pub enum AlterFailure {
    /// 사용자가 취소했다.
    Cancelled,
    /// 되돌릴 수 없는 DB에 열린 트랜잭션이 있다. 시작하면 그 트랜잭션이 커밋된다.
    OpenTransaction,
    /// 문장을 만든 뒤 테이블의 구조가 바뀌었다.
    Changed,
    /// 지금 구조를 읽지 못했다.
    Read(QueryError),
    /// 트랜잭션을 열거나 커밋하지 못했다.
    Transaction(SaveFailure),
    /// `index`번째(0부터) 문장이 실패했다.
    Statement { index: usize, error: QueryError },
}

/// 실패한 뒤 남은 것.
#[derive(Debug)]
pub enum AlterLeft {
    /// 되돌린 결과.
    Undone(Undo),
    /// 되돌릴 수 없는 DB에서 이미 실행한 문장의 수.
    Applied(usize),
}

impl From<SaveFailure> for AlterFailure {
    fn from(failure: SaveFailure) -> Self {
        match failure {
            SaveFailure::Cancelled => Self::Cancelled,
            failure => Self::Transaction(failure),
        }
    }
}

impl AlterError {
    fn untouched(failure: AlterFailure) -> Box<Self> {
        Box::new(Self {
            failure,
            left: AlterLeft::Undone(Undo::Nothing),
        })
    }

    /// 시작하기 전에 취소했다.
    pub fn cancelled() -> Box<Self> {
        Self::untouched(AlterFailure::Cancelled)
    }

    /// 되돌릴 수 없는 DB에서 앞의 문장이 이미 실행됐다.
    pub fn changed_something(&self) -> bool {
        matches!(self.left, AlterLeft::Applied(1..))
    }

    /// 바꾸거나 되돌리다 연결이 끊겼다. 화면은 세션을 버린다.
    pub fn connection_lost(&self) -> bool {
        let lost = |error: &QueryError| matches!(error, QueryError::ConnectionLost(_));
        let failure = match &self.failure {
            AlterFailure::Read(error)
            | AlterFailure::Statement { error, .. }
            | AlterFailure::Transaction(SaveFailure::Wrap(error) | SaveFailure::Commit(error)) => {
                lost(error)
            }
            AlterFailure::Cancelled
            | AlterFailure::OpenTransaction
            | AlterFailure::Changed
            | AlterFailure::Transaction(_) => false,
        };
        failure || matches!(&self.left, AlterLeft::Undone(Undo::Failed(error)) if lost(error))
    }
}

/// 문장들을 실행한다. 하나라도 실패하거나 취소되면 되돌린다.
pub(super) async fn alter(
    connection: &mut dyn Connection,
    run: RunId,
    job: &AlterJob,
    exchange: &Exchange<'_>,
) -> Result<SaveOutcome, Box<AlterError>> {
    if !supports(exchange.close_rule.dialect, DesignFeature::Transaction) {
        return alter_directly(connection, run, job, exchange).await;
    }
    let wrap = open_wrap(connection, run, exchange)
        .await
        .map_err(|error| {
            let SaveError { failure, undo } = *error;
            Box::new(AlterError {
                failure: failure.into(),
                left: AlterLeft::Undone(undo),
            })
        })?;
    let failure = match run_all(connection, run, job, exchange).await {
        Ok(()) => match close_wrap(connection, run, wrap, exchange).await {
            Ok(outcome) => return Ok(outcome),
            Err(failure) => failure.into(),
        },
        Err((_, failure)) => failure,
    };
    let undo = undo_save(connection, run, wrap, exchange).await;
    Err(Box::new(AlterError {
        failure,
        left: AlterLeft::Undone(undo),
    }))
}

/// 감싸지 않고 실행한다. 서버가 문장마다 저장한다. 엄격하지 않은 서버가 값을 잘라 넣지 않도록 그동안만 엄격하게 둔다.
async fn alter_directly(
    connection: &mut dyn Connection,
    run: RunId,
    job: &AlterJob,
    exchange: &Exchange<'_>,
) -> Result<SaveOutcome, Box<AlterError>> {
    let transaction = &exchange.close_rule.transaction;
    if transaction.get() != TransactionStatus::Idle {
        return Err(AlterError::untouched(AlterFailure::OpenTransaction));
    }
    let strict = StrictMode::new(exchange.close_rule.dialect);
    if let Some(strict) = strict {
        send(connection, (run, strict.on), exchange)
            .await
            .map_err(|failure| {
                AlterError::untouched(match failure {
                    NotRun::Cancelled => AlterFailure::Cancelled,
                    NotRun::Failed(error) => AlterFailure::Transaction(SaveFailure::Wrap(error)),
                })
            })?;
    }
    let result = run_all(connection, run, job, exchange).await;
    // 수동 커밋에서는 구조를 읽는 조회도 트랜잭션을 연다. 바꾸지 않았으면 그 트랜잭션이 남는다.
    if transaction.get() != TransactionStatus::Idle {
        let _ = send_save_sql(connection, (run, "ROLLBACK"), SaveStep::Undo, exchange).await;
    }
    if let Some(strict) = strict {
        // 되돌리지 못해도 바꾼 결과는 그대로다.
        let _ = send_save_sql(connection, (run, strict.restore), SaveStep::Undo, exchange).await;
    }
    match result {
        Ok(()) => Ok(SaveOutcome::Committed),
        Err((applied, failure)) => Err(Box::new(AlterError {
            failure,
            left: AlterLeft::Applied(applied),
        })),
    }
}

/// 구조가 그대로인지 보고 문장을 차례로 보낸다. 실패하면 그 앞까지 실행한 문장의 수도 준다.
async fn run_all(
    connection: &mut dyn Connection,
    run: RunId,
    job: &AlterJob,
    exchange: &Exchange<'_>,
) -> Result<(), (usize, AlterFailure)> {
    if let Some(seen) = &job.seen {
        check_unchanged(connection, run, seen, exchange)
            .await
            .map_err(|failure| (0, failure))?;
    }
    for (index, sql) in job.statements.iter().enumerate() {
        send(connection, (run, sql), exchange)
            .await
            .map_err(|failure| {
                let failure = match failure {
                    NotRun::Cancelled => AlterFailure::Cancelled,
                    NotRun::Failed(error) => AlterFailure::Statement { index, error },
                };
                (index, failure)
            })?;
    }
    Ok(())
}

/// 문장을 만들 때 본 구조가 그대로인지 다시 읽어 본다.
async fn check_unchanged(
    connection: &mut dyn Connection,
    run: RunId,
    seen: &TableDesign,
    exchange: &Exchange<'_>,
) -> Result<(), AlterFailure> {
    match exchange.gate.begin(run, exchange.options.cancel_wait).await {
        Begin::Go => {}
        Begin::Cancelled => return Err(AlterFailure::Cancelled),
        Begin::Closed => return Err(AlterFailure::Read(session_closed())),
    }
    let now = read_design(connection, (&seen.schema, &seen.name)).await;
    exchange.gate.end();
    match now {
        Ok(Some(now)) if seen.is_same(&now, exchange.close_rule.dialect) => Ok(()),
        Ok(_) => Err(AlterFailure::Changed),
        Err(QueryError::Cancelled) => Err(AlterFailure::Cancelled),
        Err(error) => Err(AlterFailure::Read(error)),
    }
}

/// 문장을 실행하지 못한 까닭.
enum NotRun {
    Cancelled,
    Failed(QueryError),
}

async fn send(
    connection: &mut dyn Connection,
    statement: (RunId, &str),
    exchange: &Exchange<'_>,
) -> Result<(), NotRun> {
    match send_save_sql(connection, statement, SaveStep::Forward, exchange).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(QueryError::Cancelled)) | Err(NotSent::Cancelled) => Err(NotRun::Cancelled),
        Ok(Err(error)) => Err(NotRun::Failed(error)),
        Err(NotSent::Closed) => Err(NotRun::Failed(session_closed())),
    }
}
