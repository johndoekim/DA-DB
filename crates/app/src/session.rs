//! 연결 하나를 맡는 세션. tokio 작업 하나가 연결과 열린 결과를 들고, 화면과는 채널로 주고받는다.
//!
//! 결과 스트림이 연결을 빌리므로(한 연결에 결과 하나) 둘을 한 작업 안에 둔다. 화면은 명령을 보내고
//! 이벤트를 받는다. 취소는 명령 채널을 거치지 않고 [`CancelGate`]로 바로 보낸다. 세션이 실행이나 결과
//! 받기를 기다리는 중에도 보낼 수 있어야 하기 때문이다. 다음 문장은 그 취소 요청이 서버에 닿은 뒤에
//! 시작한다.

mod alter;
mod import;
mod messages;
mod read_out;

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context as TaskContext, Poll};
use std::time::{Duration, Instant};

use dadb_core::{
    AccessMode, ChunkLimit, ColumnInfo, CommandOutcome, CommitMode, ConnectError, Connection,
    ConnectionConfig, ConnectionPurpose, DatabaseWatch, Driver, EditSavepoint, EditTransaction,
    Execution, MessageTail, PlanMode, ProductVersion, QueryError, ResultChunk, ResultRows,
    ResultStream, SqlDialect, SshFailure, TransactionStatus, TransactionWatch, Transport, Tunnel,
    Value, tr,
};
use tokio::sync::mpsc::{
    UnboundedReceiver, UnboundedSender, WeakUnboundedSender, unbounded_channel,
};

use crate::cancel_gate::{Begin, CancelGate, CancelReport, SLOW_CANCEL};
use crate::catalog_session::{self, CatalogEvent, CatalogSession};
use crate::cell_edit::{RowCheck, RowConflict, SaveCheck, SaveSql};
use crate::query_state::{CHUNK, IDLE_CLOSE_MINUTES};
use crate::run_guard::{CloseHow, close_rule};
use crate::runtime::{self, DbTask};
use crate::tunnel::{TunnelRequest, explain_lost, route_through};

pub use self::alter::{AlterError, AlterFailure, AlterJob, AlterLeft};
pub use self::import::{ImportError, ImportFailure, ImportJob, Imported};
use self::messages::MessageRelay;
pub use self::read_out::{ReadOutError, ReadOutJob};

/// 다음 문장을 보내기 전에 나가 있는 취소 요청을 기다리는 최대 시간. 원격 서버의 취소 요청(TLS 연결
/// 포함)이 닿기에 넉넉하고, 닿지 못하는 취소 때문에 세션이 오래 멈추지 않을 만큼이다.
const CANCEL_WAIT: Duration = Duration::from_secs(5);

/// 연결을 버리기 전에 서버에 끝 인사([`Connection::close`])를 하며 기다리는 최대 시간(#75). 답하지 않는 서버 때문에
/// 세션 작업이 오래 남지 않게 한다.
pub(crate) const CLOSE_WAIT: Duration = Duration::from_secs(1);

/// 연결을 버리기 전에 서버에 끝 인사를 한다. [`CLOSE_WAIT`]이 지나면 그만둔다.
pub(crate) async fn close_quietly(connection: &mut dyn Connection) {
    let _ = tokio::time::timeout(CLOSE_WAIT, connection.close()).await;
}

/// 실행 하나의 번호. 다시 실행했을 때 이전 실행의 늦은 이벤트를 가려내려고 이벤트마다 붙인다. 늘기만
/// 하므로 크기를 비교해 "이 번호 이하는 취소됨"을 나타낸다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct RunId(pub u64);

/// 예상 실행 계획(#163)을 묻는 중인 문장을 이 읽기로 본다. 서버는 문장을 실행하지 않으므로 쓰기 문장의 계획도 취소해서 잃을
/// 것이 없다.
pub const ESTIMATE_AS_READ: &str = "SELECT 1";

/// 세션의 시간 설정. 테스트가 짧은 값을 넣는다.
#[derive(Debug, Clone, Copy)]
pub struct SessionOptions {
    /// 다음 문장을 보내기 전에 나가 있는 취소 요청을 기다리는 최대 시간.
    pub cancel_wait: Duration,
    /// 더 받을 행이 남은 결과를 이만큼 더 받지 않으면 닫는다.
    pub idle_close: Duration,
}

impl Default for SessionOptions {
    fn default() -> Self {
        Self {
            cancel_wait: CANCEL_WAIT,
            idle_close: Duration::from_secs(IDLE_CLOSE_MINUTES * 60),
        }
    }
}

/// 세션이 화면에 보내는 일.
#[derive(Debug)]
pub enum SessionEvent {
    /// 실행의 `index`번째(0부터) 문장의 차례가 됐다. 문장은 모두 `count`개다. 보내기 직전에 보낸다. 그
    /// 실행이 이미 취소됐으면 그 문장은 보내지 않고, 이 이벤트 뒤에 취소로 끝난다(앞 문장들은 실행됐다).
    /// `transaction`은 이 문장을 보내기 직전의 트랜잭션 상태다(앞 문장까지 반영, #63 28-1).
    Statement {
        run: RunId,
        index: usize,
        count: usize,
        transaction: TransactionStatus,
    },
    /// 열이 있는 결과가 열렸다.
    Columns {
        run: RunId,
        columns: Arc<[ColumnInfo]>,
    },
    /// 결과 묶음 하나.
    Chunk {
        run: RunId,
        chunk: ResultChunk,
        /// 드라이버가 남은 행을 모두 받아 두었다([`ResultStream::fully_read`]). 이 결과는 쉬어도 닫지 않는다.
        fully_read: bool,
    },
    /// 결과를 끝까지 받았지만 문장이 끝나지 않았다(#76). 같은 문장의 다음 결과면 `Columns`가 다시 오고, 결과가 더
    /// 없었으면 `End`, 나머지에서 실패하면 `Failed`가 온다.
    ResultEnd { run: RunId },
    /// 결과를 끝까지 받았고 문장도 끝났다.
    End { run: RunId },
    /// 열이 없는 문장이 끝났다. 마지막이 아닌 문장에서는 커밋 문장이 롤백으로 끝났을 때만 보내고 실행을 멈춘다.
    Command {
        run: RunId,
        rows_affected: Option<u64>,
        outcome: CommandOutcome,
    },
    /// 실행하거나 받는 중에 실패했다(취소 포함).
    Failed { run: RunId, error: QueryError },
    /// 다 받지 않은 결과를 닫았다.
    Closed { run: RunId },
    /// 첫 문장을 보낸 때부터 마지막 문장의 첫 응답(또는 실패, 멈춤)까지 걸린 시간.
    Timing { run: RunId, elapsed: Duration },
    /// 더 받을 행이 남은 결과를 오래 더 받지 않아 닫았다. 세션은 열린 결과 닫기 규칙([`close_rule`])대로 취소를 보낸
    /// 뒤, 아니면 취소하지 않고, 결과가 끝날 때까지 받아서 버린다. `how`는 그 방법이다(54-2). 이 뒤로 이 실행의
    /// 이벤트는 오지 않는다.
    IdleClosed { run: RunId, how: CloseHow },
    /// 앞 결과의 남은 행을 받아서 버리는 동안 온 실행이다. 다 버린 뒤 시작한다(취소하면 트랜잭션이나 쓰기를 잃는다,
    /// 22-1·54-1).
    Queued { run: RunId },
    /// 커밋 방식을 바꿨다(#63). 실패하면 커밋 방식은 그대로다.
    CommitModeSet {
        run: RunId,
        mode: CommitMode,
        result: Result<(), SetModeError>,
    },
    /// 커밋이나 롤백이 끝났다(#63). 트랜잭션이 없었으면 보내지 않고 `Ok(Done)`이다.
    Finished {
        run: RunId,
        kind: FinishKind,
        result: Result<CommandOutcome, QueryError>,
    },
    /// 마지막이 아닌 `index`번째(0부터) 문장이 열 있는 결과를 냈다. 다음 문장을 같은 연결로 보내려면 이
    /// 결과를 끝내야 하므로, 첫 묶음까지만 보내고 남은 행은 세션이 받아서 버린다. `part`는 그 문장의 몇 번째(0부터)
    /// 결과인지다(#76). 마지막 문장의 결과는 탭 상한을 넘어 건너뛴 것([`EarlierResult::Dropped`])만 이렇게 온다.
    Earlier {
        run: RunId,
        index: usize,
        part: usize,
        result: EarlierResult,
    },
    /// 셀 편집 저장이 끝났다(#71). 실패면 되돌린 결과도 든다.
    Saved {
        run: RunId,
        result: Result<Saved, Box<SaveError>>,
    },
    /// 파일 가져오기(#169)가 묶음 하나를 넣었다. `rows`는 지금까지 넣은 행, `read`는 읽은 파일의 바이트다.
    Importing { run: RunId, rows: u64, read: u64 },
    /// 파일 가져오기가 끝났다(#169). 실패면 되돌린 결과도 든다.
    Imported {
        run: RunId,
        result: Result<Imported, Box<ImportError>>,
    },
    /// 구조 바꾸기가 끝났다(#172). 실패면 남은 것도 든다.
    Altered {
        run: RunId,
        result: Result<SaveOutcome, Box<AlterError>>,
    },
    /// 다른 DB로 넘길 행을 다 읽었거나 그만뒀다(#170). 넘긴 행 수다.
    ReadOut {
        run: RunId,
        result: Result<u64, ReadOutError>,
    },
    /// 이 실행의 취소 요청이 느렸거나 실패했다(#75, 22-14). 실행이 끝난 뒤에 올 수 있다. 실행 상태는 바꾸지 않는다.
    CancelNotice { run: RunId, report: CancelReport },
    /// 이 실행 동안 서버가 보낸 메시지(#155). 그 문장의 끝보다 먼저 오고, 문장이 끝난 뒤 물어야 아는 경고(MySQL)만 뒤에 온다.
    /// 실행 상태는 바꾸지 않는다.
    Messages { run: RunId, messages: MessageTail },
}

/// 저장한 결과(#71, #104).
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub outcome: SaveOutcome,
    /// 새 행을 다시 읽은 문장([`SaveCheck::ReturnsRow`], [`SaveCheck::Reread`])마다 그 행. 문장 차례다. 다시 읽는
    /// `SELECT`가 행 하나를 내지 않았으면 `None`이다.
    pub rows: Vec<Option<Box<[Value]>>>,
}

/// 저장한 뒤의 트랜잭션(#71).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    /// 커밋했다(자동 커밋).
    Committed,
    /// 트랜잭션 안에 남았다(수동 커밋이거나 이미 열린 트랜잭션). 커밋·롤백은 사용자가 한다.
    InTransaction,
}

/// 저장하지 못한 까닭과 되돌린 결과(#71).
#[derive(Debug)]
pub struct SaveError {
    pub failure: SaveFailure,
    pub undo: Undo,
}

impl SaveError {
    /// 저장하거나 되돌리다 연결이 끊겼다. 화면은 세션을 버린다.
    pub fn connection_lost(&self) -> bool {
        let lost = |error: &QueryError| matches!(error, QueryError::ConnectionLost(_));
        let failure = match &self.failure {
            SaveFailure::Wrap(error)
            | SaveFailure::Check(error)
            | SaveFailure::Statement { error, .. }
            | SaveFailure::Commit(error) => lost(error),
            SaveFailure::TransactionFailed
            | SaveFailure::NoSavepoint
            | SaveFailure::Cancelled
            | SaveFailure::Conflict(_)
            | SaveFailure::RowsAffected { .. }
            | SaveFailure::NotReturned { .. }
            | SaveFailure::CommitRolledBack => false,
        };
        failure || matches!(&self.undo, Undo::Failed(error) if lost(error))
    }
}

/// 저장하지 못한 까닭(#71). 문장 번호는 저장 문장(감싸기 빼고)의 0부터다.
#[derive(Debug)]
pub enum SaveFailure {
    /// 실패한 트랜잭션 안이라 저장하지 않았다.
    TransactionFailed,
    /// 열린 트랜잭션이 있는데 저장점이 없는 DB라 저장하지 않았다(#186).
    NoSavepoint,
    /// 사용자가 취소했다.
    Cancelled,
    /// 트랜잭션이나 저장점을 열지 못했다.
    Wrap(QueryError),
    /// 지금 값을 읽지 못했다(#121).
    Check(QueryError),
    /// 받은 뒤 다른 곳에서 바뀐 행이 있다(#121). 바꾸는 문장은 하나도 보내지 않았다.
    Conflict(Arc<[RowConflict]>),
    /// 문장이 실패했다.
    Statement { index: usize, error: QueryError },
    /// 문장의 영향받은 행이 1이 아니다(행이 바뀌었거나 지워졌다).
    RowsAffected { index: usize, rows: Option<u64> },
    /// 새 행의 `INSERT … RETURNING`(#104)이 행 하나를 돌려주지 않았다(트리거나 규칙이 넣을 행을 바꿨다).
    NotReturned { index: usize, rows: Option<u64> },
    /// 커밋(`COMMIT`, `RELEASE SAVEPOINT`)이 실패했다.
    Commit(QueryError),
    /// 서버가 커밋 문장을 롤백으로 끝냈다.
    CommitRolledBack,
}

/// 실패한 저장을 되돌린 결과(#71).
#[derive(Debug)]
pub enum Undo {
    /// 되돌릴 것이 없다(아무것도 바꾸지 않았다).
    Nothing,
    /// 저장하려고 연 트랜잭션을 롤백했다(서버가 이미 되돌렸으면 그대로 둔다).
    RolledBack,
    /// 저장점까지 되돌렸다. 앞서 열린 트랜잭션은 그대로다.
    ToSavepoint,
    /// 앞서 열린 트랜잭션까지 전체가 되돌려졌다(서버가 되돌렸거나 저장점까지 되돌리지 못해 롤백했다).
    WholeTransaction,
    /// 되돌리기가 실패했다. 트랜잭션 상태는 상태 칸을 본다.
    Failed(QueryError),
    /// 바꾼 것은 없지만 저장점을 열다 실패해 앞서 열린 트랜잭션이 실패 상태가 됐다(PostgreSQL, #71 최종 검토).
    LeftFailed,
    /// 트랜잭션이 없는 DB라 되돌리지 못한다. 앞서 보낸 문장은 저장됐다(ClickHouse, #185).
    NoTransaction,
}

/// 마지막이 아닌 문장의 결과.
#[derive(Debug)]
pub enum EarlierResult {
    /// 열 정보와 첫 묶음. 행이 없으면 `chunk`가 `None`이다. `truncated`이면 첫 묶음 뒤에 행이 더 있었다.
    Rows {
        columns: Arc<[ColumnInfo]>,
        chunk: Option<ResultChunk>,
        truncated: bool,
    },
    /// 탭 상한을 넘어 보내지 않은 결과 `count`개. 행은 받아서 버린다. 이벤트의 `part`는 그 첫 결과의 번호다.
    Dropped { count: usize },
}

impl SessionEvent {
    /// 이 이벤트가 속한 실행.
    pub fn run(&self) -> RunId {
        match self {
            Self::Statement { run, .. }
            | Self::Columns { run, .. }
            | Self::Chunk { run, .. }
            | Self::ResultEnd { run }
            | Self::End { run }
            | Self::Command { run, .. }
            | Self::Failed { run, .. }
            | Self::Closed { run }
            | Self::Timing { run, .. }
            | Self::IdleClosed { run, .. }
            | Self::Queued { run }
            | Self::CommitModeSet { run, .. }
            | Self::Finished { run, .. }
            | Self::Earlier { run, .. }
            | Self::Saved { run, .. }
            | Self::Importing { run, .. }
            | Self::Imported { run, .. }
            | Self::Altered { run, .. }
            | Self::ReadOut { run, .. }
            | Self::CancelNotice { run, .. }
            | Self::Messages { run, .. } => *run,
        }
    }
}

/// 화면이 세션에 보내는 명령.
#[derive(Debug)]
enum Command {
    Execute {
        run: RunId,
        statements: Arc<[String]>,
        first: ChunkLimit,
        earlier: usize,
        /// 문장을 실행하지 않고 마지막 문장의 실행 계획을 묻는다(#163).
        plan: Option<PlanMode>,
    },
    NextChunk {
        run: RunId,
        limit: ChunkLimit,
    },
    Close {
        run: RunId,
    },
    SetCommitMode {
        run: RunId,
        mode: CommitMode,
    },
    Finish {
        run: RunId,
        kind: FinishKind,
    },
    Save {
        run: RunId,
        job: Box<SaveJob>,
    },
    Import {
        run: RunId,
        job: Box<ImportJob>,
    },
    Alter {
        run: RunId,
        job: Box<AlterJob>,
    },
    ReadOut {
        run: RunId,
        job: Box<ReadOutJob>,
    },
}

/// 셀 편집 저장 하나에 보낼 것(#71).
#[derive(Debug)]
pub struct SaveJob {
    /// 바꾸기 전에 지금 값을 읽어 견줄 행(#121).
    pub checks: Vec<RowCheck>,
    /// 받은 행. 견줄 값이 여기에 있다. 묶음을 화면과 나눠 가져 값을 베끼지 않는다.
    pub rows: ResultRows,
    /// 바꾸는 문장.
    pub statements: Vec<SaveSql>,
}

/// 커밋 방식을 바꾸지 못한 까닭(#63).
#[derive(Debug)]
pub enum SetModeError {
    /// 트랜잭션이 열려 있어 자동 커밋으로 바꾸지 않았다. MySQL 서버는 `autocommit`을 켜면서 열린 트랜잭션을 커밋해
    /// 버린다(수행계획서 3.5). 화면도 막지만 상태 칸이 늦을 수 있어 세션이 다시 본다(최종 검토).
    TransactionOpen,
    /// 드라이버가 실패했다.
    Query(QueryError),
}

/// 트랜잭션을 끝내는 방법(#63).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishKind {
    Commit,
    Rollback,
}

impl FinishKind {
    /// 보내는 문장.
    pub fn sql(self) -> &'static str {
        match self {
            Self::Commit => "COMMIT",
            Self::Rollback => "ROLLBACK",
        }
    }
}

/// 서버에 연결하고 세션 작업을 띄운다. 에디터 연결 하나만 연다(화면은 [`open`]을 쓴다).
///
/// # Errors
///
/// 드라이버가 연결하지 못하면 그 에러를 돌려준다. 런타임을 만들지 못했거나 작업이 중단되면
/// [`ConnectError::Unreachable`]이다.
#[cfg(test)]
pub async fn connect(
    driver: Arc<dyn Driver>,
    config: ConnectionConfig,
    options: SessionOptions,
) -> Result<(Session, UnboundedReceiver<SessionEvent>), ConnectError> {
    let dialect = driver.dialect();
    let access = config.access;
    let rules = Arc::clone(&driver);
    let task = runtime::spawn(async move {
        let connection = driver.connect(&config).await?;
        Ok::<_, ConnectError>(start_session(connection, options, None, (access, rules)))
    })
    .map_err(|err| ConnectError::Unreachable(Box::new(err)))?;
    let started = task.await.ok_or_else(aborted)??;
    Ok(started.into_session(dialect, access))
}

/// [`open`]이 맺은 에디터 연결과 맺는 중인 트리 연결.
pub struct Opened {
    /// 에디터 연결의 세션
    pub session: Session,
    pub events: UnboundedReceiver<SessionEvent>,
    /// 에디터 연결을 맺은 뒤 맺기 시작한 트리 연결
    pub catalog: CatalogConnect,
}

/// 맺는 중인 트리 연결. 기다리면 [`CatalogOpen`]이다. 버리면 맺기를 멈추고, 이미 맺었으면 닫는다.
pub struct CatalogConnect(DbTask<CatalogOpen>);

impl Future for CatalogConnect {
    type Output = CatalogOpen;

    fn poll(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<CatalogOpen> {
        Pin::new(&mut self.0)
            .poll(cx)
            .map(|open| open.unwrap_or_else(|| CatalogOpen::Failed(aborted())))
    }
}

/// 트리 연결을 열었는지.
pub enum CatalogOpen {
    Open {
        session: CatalogSession,
        events: UnboundedReceiver<CatalogEvent>,
    },
    Failed(ConnectError),
}

/// 에디터 연결을 맺어 세션 작업을 띄우고, 그 뒤 스키마 트리 전용 연결을 맺기 시작한다. 에디터는 트리
/// 연결을 기다리지 않는다. 연결 시간은 에디터 연결 하나다.
///
/// 차례로 맺는 까닭은 서버 연결 한도에 자리가 하나만 남았을 때 에디터 연결이 그 자리를 얻게 하려는 것이다.
/// 둘을 동시에 맺으면 서버(PostgreSQL의 역할 한도)가 맺는 중인 연결까지 세어 에디터 연결이 거절될 수
/// 있다(#24 6단계에서 실제 서버로 확인).
///
/// 두 연결은 같은 설정(TLS, 읽기 전용, 시간 제한)이다. 비밀번호는 한 번만 받고, 트리 연결을 맺은 뒤(에디터
/// 연결을 맺지 못하면 그때) 설정과 함께 버린다.
///
/// `tunnel`이 있으면 먼저 SSH 터널을 열고 두 연결이 그 터널로 간다. 첫 로그인이 실패하면 드라이버는 연결하지
/// 않는다. 취소는 두 번째 로그인이 맺는 세션으로 가므로, 에디터 연결을 맺는 동안 함께 하고 둘 다 되어야
/// 성공이다.
///
/// # Errors
///
/// 터널을 열지 못하면 [`ConnectError::Ssh`]다. 에디터 연결을 맺지 못하면 그 에러다(트리 연결은 맺지 않는다). 트리 연결만 실패하면 성공이고, 기다린
/// [`Opened::catalog`]가 [`CatalogOpen::Failed`]다. 런타임을 만들지 못했거나 작업이 중단되면
/// [`ConnectError::Unreachable`]이다.
pub async fn open(
    driver: Arc<dyn Driver>,
    mut config: ConnectionConfig,
    tunnel: Option<TunnelRequest>,
    options: SessionOptions,
) -> Result<Opened, ConnectError> {
    let dialect = driver.dialect();
    let access = config.access;
    let rules = Arc::clone(&driver);
    let task = runtime::spawn(async move {
        let (editor, editor_tunnel, tree_tunnel) = match tunnel {
            None => (driver.connect(&config).await?, None, None),
            Some(TunnelRequest {
                opener,
                config: ssh,
            }) => {
                let opened = opener.open(ssh).await.map_err(ConnectError::Ssh)?;
                route_through(&mut config, &opened.editor);
                let ready = async { opened.ready.await.map_err(ConnectError::Ssh) };
                let connect = connect_through(&*driver, &config, &*opened.editor);
                let (editor, ()) = tokio::try_join!(connect, ready)?;
                (editor, Some(opened.editor), Some(opened.tree))
            }
        };
        let started = start_session(editor, options, editor_tunnel, (access, rules));
        // 트리 연결은 서버에 다른 앱 이름으로 알린다(연결 목록에서 에디터 연결과 가린다).
        config.purpose = ConnectionPurpose::Catalog;
        let catalog = runtime::spawn(async move {
            let result = match &tree_tunnel {
                None => driver.connect(&config).await,
                Some(tunnel) => {
                    route_through(&mut config, tunnel);
                    connect_through(&*driver, &config, &**tunnel).await
                }
            };
            drop(config);
            match result {
                Ok(connection) => {
                    let (session, events) =
                        catalog_session::start(connection, options.cancel_wait, tree_tunnel);
                    CatalogOpen::Open { session, events }
                }
                Err(err) => CatalogOpen::Failed(err),
            }
        })
        .map_err(|err| ConnectError::Unreachable(Box::new(err)))?;
        Ok::<_, ConnectError>((started, CatalogConnect(catalog)))
    })
    .map_err(|err| ConnectError::Unreachable(Box::new(err)))?;
    let (started, catalog) = task.await.ok_or_else(aborted)??;
    let (session, events) = started.into_session(dialect, access);
    Ok(Opened {
        session,
        events,
        catalog,
    })
}

/// 연결 테스트(#85): 연결 하나를 맺고 바로 닫는다. 세션과 트리 연결을 만들지 않는다.
///
/// `tunnel`이 있으면 SSH에 로그인하고 터널의 에디터 길로 연결한다. 두 번째 로그인(취소에 쓰는 세션)은 기다리지 않는다.
/// 끝나면 연결과 터널을 버린다. 기다리는 쪽이 이 작업을 버리면 런타임의 작업도 멈춘다.
///
/// # Errors
///
/// 터널을 열지 못하면 [`ConnectError::Ssh`], 드라이버가 연결하지 못하면 그 에러다. 런타임을 만들지 못했거나 작업이
/// 중단되면 [`ConnectError::Unreachable`]이다.
pub async fn try_connect(
    driver: Arc<dyn Driver>,
    mut config: ConnectionConfig,
    tunnel: Option<TunnelRequest>,
) -> Result<(), ConnectError> {
    let task = runtime::spawn(async move {
        let connection = match tunnel {
            None => driver.connect(&config).await?,
            Some(TunnelRequest {
                opener,
                config: ssh,
            }) => {
                let opened = opener.open(ssh).await.map_err(ConnectError::Ssh)?;
                route_through(&mut config, &opened.editor);
                connect_through(&*driver, &config, &*opened.editor).await?
            }
        };
        let mut connection = connection;
        close_quietly(&mut *connection).await;
        Ok(())
    })
    .map_err(|err| ConnectError::Unreachable(Box::new(err)))?;
    task.await.ok_or_else(aborted)?
}

/// 터널로 연결한다. 연결하는 동안 터널이 끊겼으면 드라이버의 에러 대신 터널의 까닭을 준다.
async fn connect_through(
    driver: &dyn Driver,
    config: &ConnectionConfig,
    tunnel: &dyn Tunnel,
) -> Result<Box<dyn Connection>, ConnectError> {
    driver.connect(config).await.map_err(|err| {
        tunnel
            .lost()
            .map_or(err, |reason| ConnectError::Ssh(SshFailure::Lost(reason)))
    })
}

fn aborted() -> ConnectError {
    ConnectError::Unreachable(
        tr!(
            "연결 작업이 중단되었습니다",
            "The connection task was interrupted"
        )
        .into(),
    )
}

/// tokio 쪽에서 띄운 세션 작업과 그 손잡이 재료.
struct Started {
    commands: UnboundedSender<Command>,
    gate: Arc<CancelGate>,
    events: UnboundedReceiver<SessionEvent>,
    transport: Transport,
    transaction: Arc<TransactionWatch>,
    database: Option<Arc<DatabaseWatch>>,
    commit: CommitMode,
    draining: Arc<Draining>,
    driver: Arc<dyn Driver>,
    server: Option<ProductVersion>,
}

impl Started {
    fn into_session(
        self,
        dialect: SqlDialect,
        access: AccessMode,
    ) -> (Session, UnboundedReceiver<SessionEvent>) {
        let handle = SessionHandle {
            commands: self.commands.downgrade(),
            gate: self.gate,
            dialect,
        };
        let session = Session {
            handle,
            _commands: self.commands,
            transport: self.transport,
            transaction: self.transaction,
            database: self.database,
            dialect,
            access,
            commit: self.commit,
            draining: self.draining,
            driver: self.driver,
            server: self.server,
        };
        (session, self.events)
    }
}

/// 연결 하나로 세션 작업을 띄운다. tokio 런타임 안에서 부른다. `tunnel`은 이 연결의 길이고, 끊긴 까닭을 물을 때
/// 쓴다. `access`와 `driver`(방언, 능력)는 열린 결과를 닫는 방법을 정할 때 쓴다.
fn start_session(
    connection: Box<dyn Connection>,
    options: SessionOptions,
    tunnel: Option<Arc<dyn Tunnel>>,
    (access, driver): (AccessMode, Arc<dyn Driver>),
) -> Started {
    let (event_tx, events) = unbounded_channel();
    // 문은 세션이 끝난 뒤에도 남을 수 있어 약한 송신자만 든다. 이벤트 채널이 닫히는 것이 세션이 끝났다는 알림이다.
    let notices = event_tx.downgrade();
    let gate = CancelGate::reporting(
        connection.cancel_handle(),
        SLOW_CANCEL,
        Box::new(move |run, report| {
            if let Some(events) = notices.upgrade() {
                let _ = events.send(SessionEvent::CancelNotice { run, report });
            }
        }),
    );
    let relay = MessageRelay::start(&*connection, event_tx.downgrade());
    let transport = connection.transport();
    let transaction = connection.transaction_watch();
    let database = connection.database_watch();
    let commit = connection.commit_mode();
    let server = connection.server_version();
    let draining = Arc::new(Draining::default());
    let (commands, command_rx) = unbounded_channel();
    let close_rule = CloseRule {
        dialect: driver.dialect(),
        access,
        transaction: Arc::clone(&transaction),
        driver: Arc::clone(&driver),
    };
    tokio::spawn(run_session(
        connection,
        command_rx,
        event_tx,
        Arc::clone(&gate),
        options,
        tunnel,
        (close_rule, Arc::clone(&draining), relay),
    ));
    Started {
        commands,
        gate,
        events,
        transport,
        transaction,
        database,
        commit,
        draining,
        driver,
        server,
    }
}

/// 연결 하나의 주인. 버리면 세션 작업이 끝나고 연결이 닫힌다.
pub struct Session {
    handle: SessionHandle,
    /// 명령 채널을 열어 두는 유일한 송신자. `SessionHandle`은 약한 송신자만 든다.
    _commands: UnboundedSender<Command>,
    /// 연결이 실제로 암호화됐는지.
    transport: Transport,
    /// 드라이버가 응답을 받을 때마다 맞추는 트랜잭션 상태. 연결을 버리기 전에 읽는다.
    transaction: Arc<TransactionWatch>,
    /// 지금 쓰는 DB의 이름(#161). 드라이버가 알려 주지 않으면 없다.
    database: Option<Arc<DatabaseWatch>>,
    /// 드라이버의 SQL 방언. 실행 전 판별에 쓴다.
    dialect: SqlDialect,
    /// 연결할 때 요청한 접근 방식. 드라이버가 걸었는지 확인한 값이다.
    access: AccessMode,
    /// 연결할 때 드라이버가 건 커밋 방식(#63). 바꾸면 [`SessionEvent::CommitModeSet`]으로 알린다.
    commit: CommitMode,
    /// 취소하지 않고 남은 행을 받아서 버리는 중인 결과의 SQL(22-1).
    draining: Arc<Draining>,
    /// 문장을 취소해도 트랜잭션이 남는지 묻는다(#63, #122).
    driver: Arc<dyn Driver>,
    /// 서버의 제품과 버전(#171).
    server: Option<ProductVersion>,
}

impl Session {
    pub fn handle(&self) -> SessionHandle {
        self.handle.clone()
    }

    pub fn transport(&self) -> Transport {
        self.transport
    }

    /// 드라이버가 마지막으로 본 트랜잭션 상태. 실행 중이면 그 문장 앞의 상태다.
    pub fn transaction(&self) -> TransactionStatus {
        self.transaction.get()
    }

    /// 서버의 제품과 버전. 드라이버가 알려 주지 않으면 없다(#171).
    pub fn server_version(&self) -> Option<ProductVersion> {
        self.server
    }

    /// 지금 쓰는 DB의 이름(#161). 드라이버가 알려 주지 않으면 없다.
    pub fn database(&self) -> Option<Arc<str>> {
        self.database.as_ref().map(|database| database.get())
    }

    pub fn dialect(&self) -> SqlDialect {
        self.dialect
    }

    pub fn access(&self) -> AccessMode {
        self.access
    }

    /// 연결할 때의 커밋 방식. 지금 커밋 방식은 화면이 [`SessionEvent::CommitModeSet`]으로 맞춘다.
    pub fn commit_mode(&self) -> CommitMode {
        self.commit
    }

    /// 취소하지 않고 남은 행을 받아서 버리는 중인 결과의 SQL(쓰기이거나 트랜잭션 안의 결과, #63). 연결을 버리면
    /// 취소되므로 잃는 작업 확인에 넣는다(22-1).
    pub fn draining(&self) -> Option<String> {
        self.draining.get()
    }

    /// 드라이버 능력([`dadb_core::Driver::cancel_keeps_transaction`]). 실행 중인 문장 `sql`을 취소하면 트랜잭션을
    /// 잃는지 볼 때 쓴다.
    pub fn cancel_keeps_transaction(&self, sql: &str) -> bool {
        self.driver.cancel_keeps_transaction(sql)
    }
}

/// 받아서 버리는 중인 결과의 SQL 칸. 세션 작업이 쓰고 화면이 읽는다.
#[derive(Default)]
struct Draining(Mutex<Option<String>>);

impl Draining {
    fn get(&self) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, sql: Option<&str>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = sql.map(str::to_owned);
    }
}

/// 받아서 버리는 동안 [`Draining`]에 SQL을 적어 두고, 끝나면(어느 길로 나가든) 지운다.
struct DrainMark(Arc<Draining>);

impl DrainMark {
    fn new(draining: &Arc<Draining>, sql: &str) -> Self {
        draining.set(Some(sql));
        Self(Arc::clone(draining))
    }
}

impl Drop for DrainMark {
    fn drop(&mut self) {
        self.0.set(None);
    }
}

impl Drop for Session {
    /// 실행 중이거나 다 받지 않은 결과가 있으면 먼저 취소한다. 그냥 닫으면 서버 쿼리는 끝까지 돌고,
    /// 다 받지 않은 결과는 남은 행을 모두 받아서 버린다. 줄 서 있던 실행은 보내지 않는다.
    fn drop(&mut self) {
        self.handle.gate.close();
    }
}

/// 세션에 명령을 보내는 손잡이. 세션이 없어졌으면 아무 일도 하지 않는다.
#[derive(Clone)]
pub struct SessionHandle {
    commands: WeakUnboundedSender<Command>,
    gate: Arc<CancelGate>,
    /// 연결의 SQL 방언. 결과 패널이 서버에서 정렬할 글을 만들 때 쓴다(#82).
    dialect: SqlDialect,
}

impl SessionHandle {
    pub fn dialect(&self) -> SqlDialect {
        self.dialect
    }

    /// 문장들을 순서대로 실행하고 첫 에러에서 멈춘다. 마지막 문장의 결과는 열어 두고, 열이 있으면 첫
    /// 묶음(`first`)까지 받는다.
    ///
    /// 앞 문장이 열 있는 결과를 내면 처음 `earlier`개까지는 첫 묶음을 [`SessionEvent::Earlier`]로
    /// 보내고, 넘는 것은 [`EarlierResult::Dropped`]로 알린다. 어느 쪽이든 남은 행은 받아서 버린다.
    pub fn execute(
        &self,
        run: RunId,
        statements: impl Into<Arc<[String]>>,
        first: ChunkLimit,
        earlier: usize,
    ) {
        self.send(Command::Execute {
            run,
            statements: statements.into(),
            first,
            earlier,
            plan: None,
        });
    }

    /// `sql`의 실행 계획을 묻는다(#163). 답은 [`Self::execute`]의 마지막 문장처럼 행으로 온다.
    pub fn explain(&self, run: RunId, sql: Arc<[String]>, mode: PlanMode, first: ChunkLimit) {
        self.send(Command::Execute {
            run,
            statements: sql,
            first,
            earlier: 0,
            plan: Some(mode),
        });
    }

    /// 열린 결과의 다음 묶음을 받는다.
    pub fn next_chunk(&self, run: RunId, limit: ChunkLimit) {
        self.send(Command::NextChunk { run, limit });
    }

    /// 열린 결과를 닫는다. 취소할지는 세션이 열린 결과 닫기 규칙([`close_rule`])으로 정한다. 사용자가 누른 취소는
    /// [`Self::cancel`]을 먼저 부른다.
    pub fn close(&self, run: RunId) {
        self.send(Command::Close { run });
    }

    /// 커밋 방식을 바꾼다(#63). 앞 명령이 끝난 뒤 하고 [`SessionEvent::CommitModeSet`]으로 알린다. 열린 결과가 있으면
    /// 닫기 규칙대로 닫은 뒤 한다.
    pub fn set_commit_mode(&self, run: RunId, mode: CommitMode) {
        self.send(Command::SetCommitMode { run, mode });
    }

    /// 트랜잭션을 커밋하거나 롤백한다(#63). 열린 결과가 있으면 닫기 규칙대로 닫은 뒤 한다(커밋 앞에서 PostgreSQL
    /// 결과는 취소하지 않고 받아서 버린다. 롤백은 화면이 먼저 취소한다). [`SessionEvent::Finished`]로 알린다.
    pub fn finish(&self, run: RunId, kind: FinishKind) {
        self.send(Command::Finish { run, kind });
    }

    /// 셀 편집 문장들을 트랜잭션 안에서 저장한다(#71). 앞 명령이 끝난 뒤 하고, 열린 결과가 있으면 닫기 규칙대로 닫은 뒤
    /// 한다. 문장마다 확인 방법([`SaveCheck`])대로 보고, 맞지 않으면 되돌린다. [`SessionEvent::Saved`]로 알린다.
    pub fn save(&self, run: RunId, job: SaveJob) {
        self.send(Command::Save {
            run,
            job: Box::new(job),
        });
    }

    /// 파일에서 읽은 묶음들을 한 트랜잭션으로 넣는다(#169). 순서와 감싸는 방법은 [`Self::save`]와 같다. 묶음마다
    /// [`SessionEvent::Importing`]을, 끝나면 [`SessionEvent::Imported`]를 보낸다.
    pub fn import(&self, run: RunId, job: ImportJob) {
        self.send(Command::Import {
            run,
            job: Box::new(job),
        });
    }

    /// 구조를 바꾸는 문장들을 실행한다(#172). 순서와 감싸는 방법은 [`Self::save`]와 같다. 끝나면 [`SessionEvent::Altered`]가
    /// 온다.
    pub fn alter(&self, run: RunId, job: AlterJob) {
        self.send(Command::Alter {
            run,
            job: Box::new(job),
        });
    }

    /// 문장을 실행해 받은 행을 다른 DB에 넣을 묶음으로 넘긴다(#170). 끝나면 [`SessionEvent::ReadOut`]이 온다.
    pub fn read_out(&self, run: RunId, job: ReadOutJob) {
        self.send(Command::ReadOut {
            run,
            job: Box::new(job),
        });
    }

    /// `run` 실행을 취소하고, 나간 취소 요청이 서버에 닿을 때까지 최대 `limit` 기다린다. 창을 닫을 때
    /// 쓴다. 돌려준 future는 어느 실행기에서나 기다릴 수 있다(기다리는 일은 tokio에서 한다).
    pub fn cancel_and_wait(&self, run: RunId, limit: Duration) -> impl Future<Output = ()> + use<> {
        self.gate.cancel(run);
        let gate = Arc::clone(&self.gate);
        let waiting = runtime::spawn(async move { gate.wait_idle(limit).await });
        async move {
            // 런타임은 연결할 때 이미 만들었다. 못 띄웠으면 기다릴 것 없이 닫는다.
            if let Ok(waiting) = waiting {
                waiting.await;
            }
        }
    }

    /// `run` 실행을 취소한다. 실행 중이면 서버에 취소를 보내고 기다리지 않는다. 아직 시작하지 않았으면
    /// 보내지 않는다. 다음 실행은 이 취소 요청이 서버에 닿은 뒤에 시작한다.
    pub fn cancel(&self, run: RunId) {
        self.gate.cancel(run);
    }

    fn send(&self, command: Command) {
        if let Some(commands) = self.commands.upgrade() {
            // 세션 작업이 끝났으면(연결 끊김) 보낼 곳이 없다. 화면은 이벤트로 이미 알았다.
            let _ = commands.send(command);
        }
    }
}

/// 열린 결과를 다룬 뒤 세션 작업이 할 일.
enum Flow {
    /// 다음 명령을 채널에서 기다린다.
    Idle,
    /// 열린 결과를 닫게 만든 명령을 이어서 처리한다.
    Next(Command),
    /// 화면이 세션을 버렸다.
    Closed,
}

/// 세션 작업이 실행을 처리하는 동안 쓰는 채널, 취소 순서, 설정.
struct Exchange<'a> {
    commands: &'a mut UnboundedReceiver<Command>,
    events: &'a UnboundedSender<SessionEvent>,
    gate: &'a Arc<CancelGate>,
    options: SessionOptions,
    tunnel: Option<&'a dyn Tunnel>,
    close_rule: CloseRule,
    draining: Arc<Draining>,
    /// 서버 메시지를 나르는 일(#155). 메시지를 보내지 않는 DB면 없다.
    relay: Option<MessageRelay>,
}

/// 열린 결과를 닫는 방법을 정할 때 보는 연결의 성질과 상태 칸.
struct CloseRule {
    dialect: SqlDialect,
    access: AccessMode,
    /// 결과를 받는 동안에는 그 문장 앞의 상태다.
    transaction: Arc<TransactionWatch>,
    /// 문장을 취소해도 트랜잭션이 남는지 묻는다.
    driver: Arc<dyn Driver>,
}

impl CloseRule {
    /// 지금 열린 결과(`sql`)를 닫는 방법.
    fn for_result(&self, sql: &str) -> CloseHow {
        close_rule(
            self.dialect,
            self.access,
            sql,
            self.transaction.get(),
            self.driver.cancel_keeps_transaction(sql),
        )
    }
}

impl Exchange<'_> {
    fn send(&self, event: SessionEvent) {
        let event = match event {
            SessionEvent::Failed { run, error } => SessionEvent::Failed {
                run,
                error: explain_lost(error, self.tunnel),
            },
            event => event,
        };
        // 이 이벤트까지 온 메시지를 먼저 보낸다.
        self.flush_messages();
        // 화면이 없어졌으면 보낼 곳이 없다. 세션은 명령 채널이 닫힐 때 끝난다.
        let _ = self.events.send(event);
    }

    fn flush_messages(&self) {
        if let Some(relay) = &self.relay {
            relay.flush();
        }
    }

    /// 실행 하나를 시작한다. 이 뒤의 서버 메시지는 이 실행의 것이다.
    fn begin_messages(&self, run: RunId) {
        if let Some(relay) = &self.relay {
            relay.begin(run);
        }
    }

    /// 방금 끝난 문장의 경고를 물어 보낸다(#155). 취소 문 안에서 부른다. 다음 문장의 취소가 이 물음에 닿지 않는다.
    /// `next`는 이어서 보낼 문장이다.
    async fn send_warnings(&self, connection: &mut dyn Connection, next: Option<&str>) {
        // 문장은 이미 끝났다. 묻지 못했으면 경고 글만 없다. 연결이 끊겼으면 다음 문장이 알린다.
        let _ = connection.fetch_warnings(next).await;
        self.flush_messages();
    }
}

async fn run_session(
    mut connection: Box<dyn Connection>,
    commands: UnboundedReceiver<Command>,
    events: UnboundedSender<SessionEvent>,
    gate: Arc<CancelGate>,
    options: SessionOptions,
    tunnel: Option<Arc<dyn Tunnel>>,
    rules: (CloseRule, Arc<Draining>, Option<MessageRelay>),
) {
    serve_session(
        &mut *connection,
        commands,
        events,
        gate,
        options,
        tunnel,
        rules,
    )
    .await;
    close_quietly(&mut *connection).await;
}

/// 명령을 받아 실행한다. 명령 채널이 닫히거나 세션을 버리면 돌아온다.
async fn serve_session(
    connection: &mut dyn Connection,
    mut commands: UnboundedReceiver<Command>,
    events: UnboundedSender<SessionEvent>,
    gate: Arc<CancelGate>,
    options: SessionOptions,
    tunnel: Option<Arc<dyn Tunnel>>,
    (close_rule, draining, relay): (CloseRule, Arc<Draining>, Option<MessageRelay>),
) {
    let mut exchange = Exchange {
        commands: &mut commands,
        events: &events,
        gate: &gate,
        options,
        tunnel: tunnel.as_deref(),
        close_rule,
        draining,
        relay,
    };
    let mut pending = None;
    loop {
        let command = match pending.take() {
            Some(command) => command,
            None => match exchange.commands.recv().await {
                Some(command) => command,
                None => return,
            },
        };
        // 열린 결과가 없을 때 온 NextChunk와 Close는 할 일이 없다(이미 끝났거나 실패했다).
        let batch = match command {
            Command::Execute {
                run,
                statements,
                first,
                earlier,
                plan,
            } => Batch {
                run,
                statements,
                first,
                earlier,
                plan,
            },
            Command::SetCommitMode { run, mode } => {
                exchange.begin_messages(run);
                let result = set_commit_mode(&mut *connection, run, mode, &exchange).await;
                exchange.send(SessionEvent::CommitModeSet { run, mode, result });
                continue;
            }
            Command::Finish { run, kind } => {
                exchange.begin_messages(run);
                let result = finish(&mut *connection, run, kind, &exchange).await;
                exchange.send(SessionEvent::Finished { run, kind, result });
                continue;
            }
            Command::Save { run, job } => {
                exchange.begin_messages(run);
                let result = save(&mut *connection, run, &job, &exchange).await;
                exchange.send(SessionEvent::Saved { run, result });
                continue;
            }
            Command::Import { run, job } => {
                exchange.begin_messages(run);
                let result = import::import(&mut *connection, run, *job, &exchange).await;
                exchange.send(SessionEvent::Imported { run, result });
                continue;
            }
            Command::Alter { run, job } => {
                exchange.begin_messages(run);
                let result = alter::alter(&mut *connection, run, &job, &exchange).await;
                exchange.send(SessionEvent::Altered { run, result });
                continue;
            }
            Command::ReadOut { run, job } => {
                exchange.begin_messages(run);
                let result = read_out::read_out(&mut *connection, run, *job, &exchange).await;
                exchange.send(SessionEvent::ReadOut { run, result });
                continue;
            }
            Command::NextChunk { .. } | Command::Close { .. } => continue,
        };
        exchange.begin_messages(batch.run);
        match run_batch(&mut *connection, &batch, &mut exchange).await {
            Flow::Idle => {}
            Flow::Next(command) => pending = Some(command),
            Flow::Closed => return,
        }
    }
}

/// 커밋 방식을 바꾼다. 트랜잭션이 열려 있으면 자동으로 바꾸지 않는다. 다른 문장처럼 나가 있는 취소 요청이 서버에 닿은
/// 뒤에 하고(MySQL `KILL QUERY`가 `SET`에 닿지 않게), 세션을 닫았으면 하지 않는다(최종 검토).
async fn set_commit_mode(
    connection: &mut dyn Connection,
    run: RunId,
    mode: CommitMode,
    exchange: &Exchange<'_>,
) -> Result<(), SetModeError> {
    if mode == CommitMode::Auto && exchange.close_rule.transaction.get() != TransactionStatus::Idle
    {
        return Err(SetModeError::TransactionOpen);
    }
    match exchange
        .gate
        .begin_command(run, exchange.options.cancel_wait)
        .await
    {
        Begin::Go => {}
        Begin::Cancelled => return Err(SetModeError::Query(QueryError::Cancelled)),
        Begin::Closed => {
            return Err(SetModeError::Query(QueryError::ConnectionLost(
                tr!("세션을 닫았습니다", "The session was closed").into(),
            )));
        }
    }
    let result = connection
        .set_commit_mode(mode)
        .await
        .map_err(SetModeError::Query);
    exchange.gate.end();
    result
}

/// 트랜잭션을 커밋하거나 롤백한다. 트랜잭션 밖이면 보내지 않는다(SQLite는 트랜잭션 없는 `COMMIT`을 에러로 낸다).
/// 다른 문장처럼 나가 있는 취소 요청이 서버에 닿은 뒤에 보낸다. 뒤 실행의 취소에는 걸리지 않는다
/// ([`CancelGate::begin_command`]).
async fn finish(
    connection: &mut dyn Connection,
    run: RunId,
    kind: FinishKind,
    exchange: &Exchange<'_>,
) -> Result<CommandOutcome, QueryError> {
    if exchange.close_rule.transaction.get() == TransactionStatus::Idle {
        return Ok(CommandOutcome::Done);
    }
    match exchange
        .gate
        .begin_command(run, exchange.options.cancel_wait)
        .await
    {
        Begin::Go => {}
        Begin::Cancelled => return Err(QueryError::Cancelled),
        Begin::Closed => {
            return Err(QueryError::ConnectionLost(
                tr!("세션을 닫았습니다", "The session was closed").into(),
            ));
        }
    }
    let result = match connection.execute(kind.sql()).await {
        Ok(Execution::Command { outcome, .. }) => Ok(outcome),
        // 트랜잭션 명령은 열 있는 결과를 내지 않는다. 냈으면 닫는다.
        Ok(Execution::Rows(_)) => Ok(CommandOutcome::Done),
        Err(error) => Err(error),
    };
    exchange.gate.end();
    result
}

/// 저장을 감싸는 방법. 트랜잭션이 없는 DB(ClickHouse, #185)는 감싸지 않아 `None`이고, 문장마다 바로 저장된다.
type Wrap = Option<SaveWrap>;

/// 저장을 감싸는 방법(#71).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SaveWrap {
    /// 새 트랜잭션. `commit`이면 끝에 커밋한다(자동 커밋). 아니면 트랜잭션을 열어 둔다(수동 커밋).
    Transaction { commit: bool },
    /// 이미 열린 트랜잭션 안의 저장점. 실패하면 저장점까지만 되돌린다.
    Savepoint(EditSavepoint),
}

/// 지금 트랜잭션 상태와 커밋 방식으로 저장을 감싸는 방법. 실패한 트랜잭션에서는 저장하지 않는다(서버가 문장을 거절한다).
/// 저장점이 없는 DB(DuckDB, #186)는 열린 트랜잭션 안에서도 저장하지 않는다. 실패하면 앞서 실행한 문장까지 잃는다.
fn save_wrap(
    status: TransactionStatus,
    mode: CommitMode,
    sql: EditTransaction,
) -> Result<SaveWrap, SaveFailure> {
    match status {
        TransactionStatus::Idle => Ok(SaveWrap::Transaction {
            commit: mode == CommitMode::Auto,
        }),
        TransactionStatus::InTransaction => sql
            .savepoint
            .map(SaveWrap::Savepoint)
            .ok_or(SaveFailure::NoSavepoint),
        TransactionStatus::Failed => Err(SaveFailure::TransactionFailed),
    }
}

impl SaveWrap {
    fn open(self, sql: EditTransaction) -> &'static str {
        match self {
            Self::Transaction { .. } => sql.begin,
            Self::Savepoint(savepoint) => savepoint.open,
        }
    }

    /// 저장 문장이 모두 맞았을 때 보낼 문장. 수동 커밋의 새 트랜잭션은 열어 둔다.
    fn close(self) -> Option<&'static str> {
        match self {
            Self::Transaction { commit: true } => Some("COMMIT"),
            Self::Transaction { commit: false } => None,
            Self::Savepoint(savepoint) => savepoint.release,
        }
    }

    fn outcome(self) -> SaveOutcome {
        match self {
            Self::Transaction { commit: true } => SaveOutcome::Committed,
            Self::Transaction { commit: false } | Self::Savepoint(_) => SaveOutcome::InTransaction,
        }
    }
}

/// 저장 문장 하나의 답.
enum Sent {
    Command {
        rows_affected: Option<u64>,
        outcome: CommandOutcome,
    },
    /// 열 있는 결과(`RETURNING`, 다시 읽는 `SELECT`, #104). 끝까지 받았다. `count`는 행 수, `first`는 첫 행이다.
    Rows {
        count: u64,
        first: Option<Box<[Value]>>,
    },
}

/// 저장 문장을 보내지 않은 까닭.
enum NotSent {
    Cancelled,
    Closed,
}

fn session_closed() -> QueryError {
    QueryError::ConnectionLost(tr!("세션을 닫았습니다", "The session was closed").into())
}

/// 저장 문장이 저장을 하는지, 되돌리는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SaveStep {
    /// 감싸기·저장 문장·커밋. 취소된 저장이면 보내지 않고, 보내는 동안 온 취소는 서버에 보낸다.
    Forward,
    /// 되돌리기. 취소된 저장도 되돌려야 해서 보내고, 보내는 동안 온 취소는 서버에 보내지 않는다
    /// ([`CancelGate::begin_shielded`]).
    Undo,
}

/// 저장 문장 하나를 보낸다. 다른 문장처럼 나가 있는 취소 요청이 서버에 닿은 뒤에 보낸다.
async fn send_save_sql(
    connection: &mut dyn Connection,
    (run, sql): (RunId, &str),
    step: SaveStep,
    exchange: &Exchange<'_>,
) -> Result<Result<Sent, QueryError>, NotSent> {
    let wait = exchange.options.cancel_wait;
    let begin = match step {
        SaveStep::Forward => exchange.gate.begin(run, wait).await,
        SaveStep::Undo => exchange.gate.begin_shielded(run, wait).await,
    };
    match begin {
        Begin::Go => {}
        Begin::Cancelled => return Err(NotSent::Cancelled),
        Begin::Closed => return Err(NotSent::Closed),
    }
    let result = match connection.execute(sql).await {
        Ok(Execution::Command {
            rows_affected,
            outcome,
        }) => Ok(Sent::Command {
            rows_affected,
            outcome,
        }),
        Ok(Execution::Rows(stream)) => read_all(stream).await,
        Err(error) => Err(error),
    };
    exchange.send_warnings(connection, None).await;
    exchange.gate.end();
    Ok(result)
}

/// 저장 문장의 열 있는 결과를 끝까지 받는다(다음 문장을 같은 연결로 보내려면 끝내야 한다). 첫 행만 든다.
async fn read_all(mut stream: Box<dyn ResultStream + '_>) -> Result<Sent, QueryError> {
    let (mut count, mut first) = (0_u64, None);
    while let Some(chunk) = stream.next_chunk(CHUNK).await? {
        if first.is_none() {
            first = chunk.row(0).map(Box::<[Value]>::from);
        }
        count += chunk.row_count() as u64;
    }
    Ok(Sent::Rows { count, first })
}

/// 바꾸거나 지울 행의 지금 값을 읽어 받은 값과 견주고, 다른 행을 모두 모은다(#121). 하나를 찾고 멈추면 사용자가 저장을
/// 되풀이하며 하나씩 알게 된다.
async fn find_conflicts(
    connection: &mut dyn Connection,
    run: RunId,
    job: &SaveJob,
    exchange: &Exchange<'_>,
) -> Result<Vec<RowConflict>, SaveFailure> {
    let mut conflicts = Vec::new();
    for check in &job.checks {
        let sent = send_save_sql(connection, (run, &check.sql), SaveStep::Forward, exchange).await;
        let current = match sent {
            Ok(Ok(Sent::Rows { first, .. })) => first,
            Ok(Ok(Sent::Command { .. })) => {
                return Err(SaveFailure::Check(QueryError::Unexpected(
                    tr!(
                        "현재 값을 읽는 문장에 결과가 없습니다",
                        "The statement that reads the current values returned no result"
                    )
                    .into(),
                )));
            }
            Ok(Err(QueryError::Cancelled)) | Err(NotSent::Cancelled) => {
                return Err(SaveFailure::Cancelled);
            }
            Ok(Err(error)) => return Err(SaveFailure::Check(error)),
            Err(NotSent::Closed) => return Err(SaveFailure::Check(session_closed())),
        };
        let received = job.rows.row(check.row).unwrap_or_default();
        conflicts.extend(check.conflict(received, current));
    }
    Ok(conflicts)
}

/// 지금 트랜잭션 상태와 커밋 방식에 맞게 트랜잭션이나 저장점을 연다. 열지 못했으면 바꾼 것이 없다.
async fn open_wrap(
    connection: &mut dyn Connection,
    run: RunId,
    exchange: &Exchange<'_>,
) -> Result<Wrap, Box<SaveError>> {
    let nothing = |failure| {
        Box::new(SaveError {
            failure,
            undo: Undo::Nothing,
        })
    };
    let mode = connection.commit_mode();
    let Some(sql) = EditTransaction::new(exchange.close_rule.dialect, mode) else {
        return Ok(None);
    };
    let wrap = save_wrap(exchange.close_rule.transaction.get(), mode, sql).map_err(nothing)?;
    let open = wrap.open(sql);
    match send_save_sql(connection, (run, open), SaveStep::Forward, exchange).await {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => {
            // 저장점을 여는 문장이 실패하면(PostgreSQL에서 취소 등) 앞서 열린 트랜잭션이 실패 상태가 될 수 있다.
            let undo = if matches!(wrap, SaveWrap::Savepoint(_))
                && exchange.close_rule.transaction.get() == TransactionStatus::Failed
            {
                Undo::LeftFailed
            } else {
                Undo::Nothing
            };
            return Err(Box::new(SaveError {
                failure: SaveFailure::Wrap(error),
                undo,
            }));
        }
        Err(NotSent::Cancelled) => return Err(nothing(SaveFailure::Cancelled)),
        Err(NotSent::Closed) => return Err(nothing(SaveFailure::Wrap(session_closed()))),
    }
    Ok(Some(wrap))
}

/// 문장이 모두 맞았다. [`open_wrap`]이 연 것을 닫는다(자동 커밋이면 커밋). 실패하면 부른 쪽이 되돌린다.
async fn close_wrap(
    connection: &mut dyn Connection,
    run: RunId,
    wrap: Wrap,
    exchange: &Exchange<'_>,
) -> Result<SaveOutcome, SaveFailure> {
    let Some(wrap) = wrap else {
        return Ok(SaveOutcome::Committed);
    };
    let Some(close) = wrap.close() else {
        return Ok(wrap.outcome());
    };
    match send_save_sql(connection, (run, close), SaveStep::Forward, exchange).await {
        Ok(Ok(Sent::Command {
            outcome: CommandOutcome::CommitRolledBack,
            ..
        })) => Err(SaveFailure::CommitRolledBack),
        // 바깥 트랜잭션이 남았다(SQL Server의 `COMMIT`은 가장 안쪽 하나만 닫는다).
        Ok(Ok(Sent::Command {
            outcome: CommandOutcome::CommitLeftOpen,
            ..
        })) => Ok(SaveOutcome::InTransaction),
        Ok(Ok(_)) => Ok(wrap.outcome()),
        Ok(Err(error)) => Err(SaveFailure::Commit(error)),
        Err(NotSent::Cancelled) => Err(SaveFailure::Cancelled),
        Err(NotSent::Closed) => Err(SaveFailure::Commit(session_closed())),
    }
}

/// 셀 편집 문장들을 저장한다(#71, 수행계획서 3.5).
///
/// 바꾸기 전에 지금 값을 받은 값과 견준다(#121). 다른 행이 있으면 바꾸는 문장을 보내지 않고 되돌린다.
///
/// 트랜잭션 밖이면 `BEGIN`으로 열고(자동 커밋이면 끝에 `COMMIT`), 트랜잭션 안이면 저장점 안에서 한다. 문장마다 영향받은
/// 행이 1이어야 한다. 실패하거나 취소되면 되돌린다([`undo_save`]). 감싸기와 저장 문장은 사용자의 취소를 받고, 커밋 앞에서
/// 취소를 한 번 더 본다.
async fn save(
    connection: &mut dyn Connection,
    run: RunId,
    job: &SaveJob,
    exchange: &Exchange<'_>,
) -> Result<Saved, Box<SaveError>> {
    let wrap = open_wrap(connection, run, exchange).await?;
    let mut rows = Vec::new();
    let failure = 'saving: {
        match find_conflicts(connection, run, job, exchange).await {
            Ok(conflicts) if conflicts.is_empty() => {}
            Ok(conflicts) => break 'saving SaveFailure::Conflict(conflicts.into()),
            Err(failure) => break 'saving failure,
        }
        for (index, statement) in job.statements.iter().enumerate() {
            let sent = match send_save_sql(
                connection,
                (run, &statement.sql),
                SaveStep::Forward,
                exchange,
            )
            .await
            {
                Ok(Ok(sent)) => sent,
                Ok(Err(QueryError::Cancelled)) | Err(NotSent::Cancelled) => {
                    break 'saving SaveFailure::Cancelled;
                }
                Ok(Err(error)) => break 'saving SaveFailure::Statement { index, error },
                Err(NotSent::Closed) => {
                    break 'saving SaveFailure::Statement {
                        index,
                        error: session_closed(),
                    };
                }
            };
            match checked(statement.check, sent) {
                Ok(Checked::Read(row)) => rows.push(row),
                Ok(Checked::Done) => {}
                Err(rows) if matches!(statement.check, SaveCheck::ReturnsRow) => {
                    break 'saving SaveFailure::NotReturned { index, rows };
                }
                Err(rows) => break 'saving SaveFailure::RowsAffected { index, rows },
            }
        }
        match close_wrap(connection, run, wrap, exchange).await {
            Ok(outcome) => return Ok(Saved { outcome, rows }),
            Err(failure) => failure,
        }
    };
    let undo = undo_save(connection, run, wrap, exchange).await;
    Err(Box::new(SaveError { failure, undo }))
}

/// 확인 방법대로 본 저장 문장의 답.
enum Checked {
    /// 맞다. 다시 읽는 문장이 아니다.
    Done,
    /// 새 행을 다시 읽는 문장이다. 행 하나를 읽었으면 `Some`.
    Read(Option<Box<[Value]>>),
}

/// 저장 문장의 답을 확인 방법대로 본다. 맞지 않으면 영향받은 행 수([`SaveFailure::RowsAffected`]·
/// [`SaveFailure::NotReturned`]의 `rows`).
fn checked(check: SaveCheck, sent: Sent) -> Result<Checked, Option<u64>> {
    match (check, sent) {
        (
            SaveCheck::OneRow,
            Sent::Command {
                rows_affected: Some(1),
                ..
            },
        ) => Ok(Checked::Done),
        (SaveCheck::OneRow | SaveCheck::ReturnsRow, Sent::Command { rows_affected, .. }) => {
            Err(rows_affected)
        }
        (SaveCheck::OneRow, Sent::Rows { .. }) => Err(None),
        (SaveCheck::ReturnsRow | SaveCheck::Reread, Sent::Rows { count: 1, first }) => {
            Ok(Checked::Read(first))
        }
        (SaveCheck::ReturnsRow, Sent::Rows { count, .. }) => Err(Some(count)),
        (SaveCheck::Reread, Sent::Rows { .. } | Sent::Command { .. }) => Ok(Checked::Read(None)),
    }
}

/// 실패한 저장을 되돌린다. 먼저 트랜잭션 상태를 다시 읽는다: 트랜잭션이 이미 없으면(SQLite 중단·I/O 에러, PostgreSQL 지연
/// 제약의 `COMMIT` 실패) 서버가 되돌렸으므로 보내지 않는다. 저장점까지 되돌리지 못하면(MySQL 교착 상태는 트랜잭션 전체를
/// 되돌리고 저장점도 없앤다) 반쯤 저장한 트랜잭션이 커밋되지 않게 롤백한다.
async fn undo_save(
    connection: &mut dyn Connection,
    run: RunId,
    wrap: Wrap,
    exchange: &Exchange<'_>,
) -> Undo {
    let Some(wrap) = wrap else {
        return Undo::NoTransaction;
    };
    let gone = || exchange.close_rule.transaction.get() == TransactionStatus::Idle;
    let rollback = async |connection: &mut dyn Connection, done: Undo| match send_save_sql(
        connection,
        (run, "ROLLBACK"),
        SaveStep::Undo,
        exchange,
    )
    .await
    {
        Ok(Ok(_)) => done,
        Ok(Err(error)) => Undo::Failed(error),
        Err(_) => Undo::Failed(session_closed()),
    };
    match wrap {
        SaveWrap::Transaction { .. } if gone() => Undo::RolledBack,
        SaveWrap::Transaction { .. } => rollback(connection, Undo::RolledBack).await,
        SaveWrap::Savepoint(_) if gone() => Undo::WholeTransaction,
        SaveWrap::Savepoint(savepoint) => {
            match send_save_sql(
                connection,
                (run, savepoint.rollback),
                SaveStep::Undo,
                exchange,
            )
            .await
            {
                Ok(Ok(_)) => {
                    // 되돌린 뒤에도 저장점은 남는다. 지우지 못해도 값은 되돌렸다.
                    if let Some(release) = savepoint.release {
                        let _ = send_save_sql(connection, (run, release), SaveStep::Undo, exchange)
                            .await;
                    }
                    Undo::ToSavepoint
                }
                Ok(Err(_)) if gone() => Undo::WholeTransaction,
                Ok(Err(_)) => rollback(connection, Undo::WholeTransaction).await,
                Err(_) => Undo::Failed(session_closed()),
            }
        }
    }
}

/// 실행 하나: 같은 실행 번호로 순서대로 보낼 문장들.
struct Batch {
    run: RunId,
    statements: Arc<[String]>,
    first: ChunkLimit,
    /// 첫 묶음을 보낼 앞 결과의 최대 수.
    earlier: usize,
    /// 마지막 문장을 실행하지 않고 계획을 묻는다(#163).
    plan: Option<PlanMode>,
}

/// 실행 하나의 번호와 첫 문장을 보낸 시각.
#[derive(Clone, Copy)]
struct Clock {
    run: RunId,
    started: Instant,
}

impl Clock {
    /// 첫 문장을 보낸 때부터 지금까지. 마지막 문장의 첫 응답이나 실패 바로 앞에 한 번 보낸다.
    fn timing(self) -> SessionEvent {
        SessionEvent::Timing {
            run: self.run,
            elapsed: self.started.elapsed(),
        }
    }
}

/// 문장들을 순서대로 실행한다. 문장마다 [`CancelGate::begin`]으로 시작하고 끝나면 `end`를 부른다.
/// 첫 에러나 취소, 롤백으로 끝난 커밋 문장에서 멈추고, 마지막 문장만 결과를 보낸다.
async fn run_batch(
    connection: &mut dyn Connection,
    batch: &Batch,
    exchange: &mut Exchange<'_>,
) -> Flow {
    let Batch {
        run,
        ref statements,
        first,
        earlier,
        plan,
    } = *batch;
    let count = statements.len();
    let mut started = None;
    let mut earlier_left = earlier;
    for (index, sql) in statements.iter().enumerate() {
        match exchange.gate.begin(run, exchange.options.cancel_wait).await {
            Begin::Go => {}
            Begin::Cancelled => {
                // 보내기 전에 취소됐다. 화면은 이 실행을 취소 중으로 보고 있다. 앞 문장들이 이미 실행됐으면
                // 이 문장의 차례를 알려, 화면이 몇 개가 실행됐는지 보이게 한다.
                if index > 0 {
                    exchange.send(SessionEvent::Statement {
                        run,
                        index,
                        count,
                        transaction: exchange.close_rule.transaction.get(),
                    });
                }
                exchange.send(SessionEvent::Failed {
                    run,
                    error: QueryError::Cancelled,
                });
                return Flow::Idle;
            }
            Begin::Closed => return Flow::Closed,
        }
        // 취소를 기다린 시간은 넣지 않는다. 첫 문장을 실제로 보낸 때부터 잰다.
        let clock = Clock {
            run,
            started: *started.get_or_insert_with(Instant::now),
        };
        exchange.send(SessionEvent::Statement {
            run,
            index,
            count,
            transaction: exchange.close_rule.transaction.get(),
        });
        if index + 1 == count {
            let last = LastStatement {
                sql,
                index,
                first,
                tabs: earlier_left,
                clock,
                plan,
            };
            let flow = execute(connection, last, exchange).await;
            if !matches!(flow, Flow::Closed) {
                exchange.send_warnings(connection, None).await;
            }
            exchange.gate.end();
            return flow;
        }
        let previous = PreviousStatement {
            index,
            first,
            clock,
        };
        let go_on = discard(connection, sql, previous, &mut earlier_left, exchange).await;
        let next = statements.get(index + 1).map(String::as_str);
        exchange.send_warnings(connection, next).await;
        exchange.gate.end();
        if !go_on {
            return Flow::Idle;
        }
    }
    Flow::Idle
}

/// 마지막이 아닌 문장 하나.
#[derive(Clone, Copy)]
struct PreviousStatement {
    /// 실행 안의 문장 번호(0부터).
    index: usize,
    /// 첫 묶음 한도.
    first: ChunkLimit,
    clock: Clock,
}

/// 마지막이 아닌 문장을 실행한다. 열 있는 결과를 내면(여럿이면 하나씩) `earlier_left`가 남았을 때 첫 묶음을
/// [`SessionEvent::Earlier`]로 보내고(남은 수를 하나 줄인다), 남은 행은 끝까지 받아서 버린다. 문장을 하나씩
/// 실행했을 때와 결과가 같도록 취소하지 않는다. 다음 문장으로 가도 되면 `true`, 실패했으면 `Failed`를
/// 보내고 `false`.
///
/// 커밋 문장이 롤백으로 끝났으면 `Command`를 보내고 `false`다. 에러는 아니지만, 커밋된 줄 알고 쓴 뒤 문장(작업용
/// 테이블 지우기 등)이 트랜잭션 밖에서 실행되지 않게 멈춘다.
async fn discard(
    connection: &mut dyn Connection,
    sql: &str,
    previous: PreviousStatement,
    earlier_left: &mut usize,
    exchange: &Exchange<'_>,
) -> bool {
    let PreviousStatement {
        index,
        first,
        clock,
    } = previous;
    let run = clock.run;
    let failed = |error| {
        exchange.send(clock.timing());
        exchange.send(SessionEvent::Failed { run, error });
        false
    };
    let mut stream = match connection.execute(sql).await {
        Ok(Execution::Command {
            rows_affected,
            outcome: outcome @ CommandOutcome::CommitRolledBack,
        }) => {
            exchange.send(clock.timing());
            exchange.send(SessionEvent::Command {
                run,
                rows_affected,
                outcome,
            });
            return false;
        }
        Ok(Execution::Command {
            outcome: CommandOutcome::Done | CommandOutcome::CommitLeftOpen,
            ..
        }) => return true,
        Ok(Execution::Rows(stream)) => stream,
        Err(error) => return failed(error),
    };
    let mut shown = 0;
    let mut dropped = 0;
    let send = |part, result| {
        exchange.send(SessionEvent::Earlier {
            run,
            index,
            part,
            result,
        });
    };
    let read = async {
        loop {
            if *earlier_left == 0 {
                dropped += 1;
            } else {
                *earlier_left -= 1;
                let columns = Arc::clone(stream.columns());
                let (chunk, rest) = first_rows(&mut *stream, first).await;
                // 첫 묶음을 받았으면 뒤에서 실패해도 받은 만큼은 보인다.
                if chunk.is_some() || matches!(rest, Rest::Finished) {
                    let truncated = !matches!(rest, Rest::Finished);
                    let result = EarlierResult::Rows {
                        columns,
                        chunk,
                        truncated,
                    };
                    send(shown, result);
                    shown += 1;
                }
                if let Rest::Failed(error) = rest {
                    return Err(error);
                }
            }
            while stream.next_chunk(CHUNK).await?.is_some() {}
            if !stream.next_result().await? {
                return Ok(());
            }
        }
    }
    .await;
    if dropped > 0 {
        send(shown, EarlierResult::Dropped { count: dropped });
    }
    match read {
        Ok(()) => true,
        Err(error) => failed(error),
    }
}

/// 앞 결과의 첫 묶음 뒤에 남은 것.
enum Rest {
    /// 끝까지 받았다.
    Finished,
    /// 행이 더 있다(한 묶음을 더 받아 버렸다).
    More,
    /// 받다가 실패했다.
    Failed(QueryError),
}

/// 앞 결과의 첫 묶음을 받고, 끝났는지 본다. 스트림이 끝을 아직 읽지 않았으면 한 묶음을 더 받아 본다. 행
/// 수가 묶음 한도와 같은 결과를 "다 받지 않음"으로 보이지 않으려는 것이다.
async fn first_rows(
    stream: &mut dyn ResultStream,
    first: ChunkLimit,
) -> (Option<ResultChunk>, Rest) {
    let chunk = match stream.next_chunk(first).await {
        Ok(Some(chunk)) => chunk,
        Ok(None) => return (None, Rest::Finished),
        Err(error) => return (None, Rest::Failed(error)),
    };
    if stream.finished() {
        return (Some(chunk), Rest::Finished);
    }
    let rest = match stream.next_chunk(CHUNK).await {
        Ok(None) => Rest::Finished,
        Ok(Some(_)) => Rest::More,
        Err(error) => Rest::Failed(error),
    };
    (Some(chunk), rest)
}

/// 마지막 문장을 실행하고, 열이 있는 결과면 닫힐 때까지 명령을 받아 묶음을 보낸다.
/// 결과 스트림이 연결을 빌리므로 이 함수가 끝날 때 빌림도 끝난다.
///
/// 더 받을 행이 남은 결과를 [`SessionOptions::idle_close`] 동안 더 받지 않으면 닫는다(`IdleClosed`). 다 받지 않은 결과는
/// 서버 쿼리가 스냅숏과 잠금을 쥔 채 남아 VACUUM과 DDL을 막기 때문이다. 트랜잭션 밖의 읽기 결과면 취소를
/// 보내고, 어느 쪽이든 결과가 끝날 때까지 받아서 버린다([`drain`]). 드라이버가 남은 행을 모두 받아 둔 결과는 그런
/// 것을 쥐지 않으므로 닫지 않는다([`ResultStream::fully_read`]).
async fn execute(
    connection: &mut dyn Connection,
    last: LastStatement<'_>,
    exchange: &mut Exchange<'_>,
) -> Flow {
    let LastStatement {
        sql, clock, plan, ..
    } = last;
    let run = clock.run;
    let asked = match plan {
        None => connection.execute(sql).await,
        Some(mode) => connection.explain(sql, mode).await,
    };
    // 아래에서는 이 결과를 닫는 방법을 정할 때만 문장을 본다.
    let sql = last.closes_as();
    let stream = match asked {
        Ok(Execution::Rows(stream)) => stream,
        Ok(Execution::Command {
            rows_affected,
            outcome,
        }) => {
            exchange.send(clock.timing());
            exchange.send(SessionEvent::Command {
                run,
                rows_affected,
                outcome,
            });
            return Flow::Idle;
        }
        Err(error) => {
            exchange.send(clock.timing());
            exchange.send(SessionEvent::Failed { run, error });
            return Flow::Idle;
        }
    };
    exchange.send(clock.timing());
    exchange.send(SessionEvent::Columns {
        run,
        columns: Arc::clone(stream.columns()),
    });
    let mut results = OpenResults {
        stream,
        last,
        part: 0,
    };
    let mut after = results.send_rows(last.first, exchange).await;
    let mut deadline = idle_deadline(&*results.stream, exchange.options.idle_close);
    loop {
        let received = match (std::mem::replace(&mut after, AfterRows::Open), deadline) {
            (AfterRows::Over, _) => return Flow::Idle,
            (AfterRows::Interrupted(command), _) => Ok(command),
            (AfterRows::Open, Some(deadline)) => {
                tokio::time::timeout_at(deadline, exchange.commands.recv()).await
            }
            (AfterRows::Open, None) => Ok(exchange.commands.recv().await),
        };
        let command = match received {
            Err(_) => {
                // 행 수가 묶음 한도의 배수인 결과는 드라이버가 끝을 아직 읽지 않았을 뿐일 수 있다. 한 묶음을
                // 더 받아 보고, 남은 행이 있을 때만 닫았다고 알린다. 그동안 화면의 취소는 명령 채널을 거치지
                // 않으므로 막히지 않는다.
                match results.stream.next_chunk(CHUNK).await {
                    Ok(None) => {
                        after = results.send_next_result(exchange).await;
                        deadline = idle_deadline(&*results.stream, exchange.options.idle_close);
                        continue;
                    }
                    Err(error) => exchange.send(SessionEvent::Failed { run, error }),
                    Ok(Some(_)) => {
                        let how = exchange.close_rule.for_result(sql);
                        exchange.send(SessionEvent::IdleClosed { run, how });
                        return close_open(&mut *results.stream, (run, sql), how, None, exchange)
                            .await;
                    }
                }
                return Flow::Idle;
            }
            Ok(None) => return Flow::Closed,
            Ok(Some(command)) => command,
        };
        match command {
            Command::NextChunk { run: asked, limit } if asked == run => {
                after = results.send_rows(limit, exchange).await;
                deadline = idle_deadline(&*results.stream, exchange.options.idle_close);
            }
            Command::Close { run: asked } if asked == run => {
                exchange.send(SessionEvent::Closed { run });
                let how = exchange.close_rule.for_result(sql);
                return close_open(&mut *results.stream, (run, sql), how, None, exchange).await;
            }
            // 이전 실행에 늦게 보낸 것이다. 지금 결과를 닫지 않는다.
            Command::NextChunk { .. } | Command::Close { .. } => {}
            next @ (Command::Execute { .. }
            | Command::SetCommitMode { .. }
            | Command::Finish { .. }
            | Command::Save { .. }
            | Command::Import { .. }
            | Command::Alter { .. }
            | Command::ReadOut { .. }) => {
                exchange.send(SessionEvent::Closed { run });
                let how = exchange.close_rule.for_result(sql);
                return close_open(&mut *results.stream, (run, sql), how, Some(next), exchange)
                    .await;
            }
        }
    }
}

/// 열린 결과를 `how`대로 닫는다(#63, [`close_rule`]). 취소면 취소를 보낸 뒤, 어느 쪽이든 남은 행을 끝까지 받아서
/// 버린다. `next`는 결과를 닫게 만든 다음 명령이다(없으면 채널에서 기다린다).
///
/// 취소한 결과도 취소 에러가 올 때까지 이어 읽는다. 결과를 그냥 버리면 서버가 보내다 막힌 채 남을 수 있고(MySQL
/// 드라이버는 버린 결과를 다음 명령 때에야 읽는다), 취소가 닿지 않으면 끝까지 받는다.
///
/// 받아서 버리는 동안 다음 명령(실행, 커밋 방식 바꾸기, 커밋·롤백)이 오면 그때 규칙이 취소면 취소하고 바로 넘긴다.
/// 받아서 버리는 결과면 끝까지 버린 뒤 넘긴다. 실행이면 기다린다고 알린다([`SessionEvent::Queued`]). 트랜잭션 안의
/// 결과나 쓰기 결과를 사용자가 누르지 않은 일로 취소하지 않으려는 것이다(22-1, 54-1). 다음 명령을 든 동안에는 명령
/// 채널을 보지 않는다(뒤 명령은 채널에 남는다). 사용자의 취소와 창 닫기는 채널을 거치지 않아 그대로 닿는다.
///
/// 버리기를 기다리지 않는 두 경우(최종 검토):
/// - 줄 선 실행을 사용자가 취소하면 그 실행은 바로 취소로 끝낸다. 받아서 버리기는 이어 간다(트랜잭션을 지킨다).
/// - 트랜잭션 안에서 롤백이 오면 받아서 버리던 결과를 취소한다. 어차피 버릴 트랜잭션이다.
async fn close_open(
    stream: &mut dyn ResultStream,
    (run, sql): (RunId, &str),
    how: CloseHow,
    mut next: Option<Command>,
    exchange: &mut Exchange<'_>,
) -> Flow {
    // 받아서 버리는 동안 연결을 버리면(다시 연결, 끊기, 창 닫기) 취소되므로 화면이 묻는다(22-1).
    let _mark = (how == CloseHow::Drain).then(|| DrainMark::new(&exchange.draining, sql));
    if how == CloseHow::Cancel {
        // 화면이 실행 중인 결과를 취소한 뒤 닫았으면 이미 보냈다.
        exchange.gate.cancel_once(run);
        if let Some(next) = next {
            // 다음 문장은 이 취소 요청이 서버에 닿은 뒤에 시작한다(CancelGate::begin). 남은 행은 드라이버가 버린다.
            return Flow::Next(next);
        }
    }
    if let Some(command) = &next {
        note_queued(command, exchange);
    }
    let gate = Arc::clone(exchange.gate);
    loop {
        if matches!(
            next,
            Some(Command::Finish {
                kind: FinishKind::Rollback,
                ..
            })
        ) && exchange.close_rule.transaction.get() != TransactionStatus::Idle
        {
            exchange.gate.cancel_once(run);
            return next.map_or(Flow::Idle, Flow::Next);
        }
        // 줄 선 실행과 저장은 사용자가 취소할 수 있다(저장 단추 옆 취소, #71).
        let queued = match &next {
            Some(
                Command::Execute { run, .. }
                | Command::Save { run, .. }
                | Command::Import { run, .. }
                | Command::Alter { run, .. }
                | Command::ReadOut { run, .. },
            ) => Some(*run),
            _ => None,
        };
        tokio::select! {
            more = skip_rows(stream) => {
                if !matches!(more, Ok(true)) {
                    return next.map_or(Flow::Idle, Flow::Next);
                }
            }
            () = wait_queued_cancel(&gate, queued) => {
                if let Some(run) = queued {
                    exchange.send(match next {
                        Some(Command::Save { .. }) => SessionEvent::Saved {
                            run,
                            result: Err(Box::new(SaveError {
                                failure: SaveFailure::Cancelled,
                                undo: Undo::Nothing,
                            })),
                        },
                        Some(Command::Import { .. }) => SessionEvent::Imported {
                            run,
                            result: Err(ImportError::cancelled()),
                        },
                        Some(Command::Alter { .. }) => SessionEvent::Altered {
                            run,
                            result: Err(AlterError::cancelled()),
                        },
                        Some(Command::ReadOut { .. }) => SessionEvent::ReadOut {
                            run,
                            result: Err(ReadOutError::cancelled()),
                        },
                        _ => SessionEvent::Failed {
                            run,
                            error: QueryError::Cancelled,
                        },
                    });
                }
                next = None;
            }
            command = exchange.commands.recv(), if next.is_none() => match command {
                None => return Flow::Closed,
                Some(command @ (Command::Execute { .. }
                | Command::SetCommitMode { .. }
                | Command::Finish { .. }
                | Command::Save { .. }
                | Command::Import { .. }
                | Command::Alter { .. }
                | Command::ReadOut { .. })) => {
                    if how == CloseHow::Cancel {
                        // 취소는 위에서 보냈다. 다음 문장은 그 취소가 서버에 닿은 뒤에 시작하고(CancelGate::begin), 남은
                        // 행은 드라이버가 버린다.
                        return Flow::Next(command);
                    }
                    note_queued(&command, exchange);
                    next = Some(command);
                }
                Some(Command::NextChunk { .. } | Command::Close { .. }) => {}
            },
        }
    }
}

/// 열린 결과를 쉬면 닫을 때. 드라이버가 남은 행을 모두 받아 두었으면 서버가 이 결과로 쥔 것이 없어 닫지 않는다(28-8).
fn idle_deadline(stream: &dyn ResultStream, idle_close: Duration) -> Option<tokio::time::Instant> {
    (!stream.fully_read()).then(|| tokio::time::Instant::now() + idle_close)
}

/// 받아서 버리기를 기다리는 명령이 실행이면 화면에 알린다([`SessionEvent::Queued`]).
fn note_queued(command: &Command, exchange: &Exchange<'_>) {
    if let Command::Execute { run, .. } = command {
        exchange.send(SessionEvent::Queued { run: *run });
    }
}

/// 줄 선 실행(`queued`)이 취소될 때까지 기다린다. 줄 선 실행이 없으면 끝나지 않는다.
async fn wait_queued_cancel(gate: &CancelGate, queued: Option<RunId>) {
    match queued {
        Some(run) => gate.wait_cancelled(run).await,
        None => std::future::pending().await,
    }
}

/// 닫는 결과의 행을 한 묶음 받아서 버리거나, 다 받았으면 같은 문장의 다음 결과로 넘어간다. 문장이 끝나지 않았으면
/// `true`.
async fn skip_rows(stream: &mut dyn ResultStream) -> Result<bool, QueryError> {
    match stream.next_chunk(CHUNK).await? {
        Some(_) => Ok(true),
        None => stream.next_result().await,
    }
}

/// 실행의 마지막 문장.
#[derive(Clone, Copy)]
struct LastStatement<'a> {
    sql: &'a str,
    /// 실행 안의 문장 번호(0부터).
    index: usize,
    /// 첫 묶음 한도.
    first: ChunkLimit,
    /// 이 문장의 앞 결과에 줄 수 있는 탭의 수.
    tabs: usize,
    clock: Clock,
    /// 실행하지 않고 계획을 묻는다(#163).
    plan: Option<PlanMode>,
}

impl<'a> LastStatement<'a> {
    /// 결과를 닫는 방법을 정할 때 볼 문장. 예상 계획은 문장을 실행하지 않았으므로 읽기다.
    fn closes_as(&self) -> &'a str {
        if self.plan == Some(PlanMode::Estimate) {
            ESTIMATE_AS_READ
        } else {
            self.sql
        }
    }
}

/// 마지막 문장의 열린 결과와 그 뒤의 결과들.
struct OpenResults<'a, 'c> {
    stream: Box<dyn ResultStream + 'c>,
    last: LastStatement<'a>,
    /// 지금 결과의 번호(0부터).
    part: usize,
}

/// 결과의 행을 보낸 뒤.
enum AfterRows {
    /// 화면이 더 받을 결과가 열려 있다.
    Open,
    /// 문장이 끝났거나 실패했고 알렸다.
    Over,
    /// 다음 결과를 기다리는 동안 명령이 왔다. 채널이 닫혔으면 `None`이다.
    Interrupted(Option<Command>),
}

/// 결과의 묶음 하나를 받은 뒤. 아직 보내지 않았다.
enum Received {
    /// 더 받을 행이 있을 수 있다.
    Open(ResultChunk),
    /// 이 결과의 끝까지 받았다.
    Ended(Option<ResultChunk>),
    Failed(QueryError),
}

/// 탭이 다 찬 뒤 한 번에 건너뛰는 결과의 최대 수. 결과를 끝없이 내는 문장도 화면이 바뀌고 닫기를 듣게 한다.
const SKIP_AT_ONCE: usize = 1_000;

impl OpenResults<'_, '_> {
    /// 묶음 하나를 받아 보내고, 결과가 거기서 끝났으면 다음 결과로 넘어간다.
    async fn send_rows(&mut self, limit: ChunkLimit, exchange: &mut Exchange<'_>) -> AfterRows {
        let received = self.receive(limit).await;
        match self.send_received(received, exchange) {
            Some(after) => after,
            None => self.send_next_result(exchange).await,
        }
    }

    async fn receive(&mut self, limit: ChunkLimit) -> Received {
        match self.stream.next_chunk(limit).await {
            // 끝을 이미 읽었으면 바로 안다. 작은 결과가 다음 요청을 기다리지 않고 "다 받음"이 된다.
            Ok(Some(chunk)) if self.stream.finished() => Received::Ended(Some(chunk)),
            Ok(Some(chunk)) => Received::Open(chunk),
            Ok(None) => Received::Ended(None),
            Err(error) => Received::Failed(error),
        }
    }

    /// 받은 것을 보낸다. 결과가 끝나 다음 결과로 넘어가야 하면 `None`이다.
    fn send_received(&self, received: Received, exchange: &Exchange<'_>) -> Option<AfterRows> {
        let run = self.last.clock.run;
        let send = |chunk| {
            exchange.send(SessionEvent::Chunk {
                run,
                chunk,
                fully_read: self.stream.fully_read(),
            });
        };
        match received {
            Received::Open(chunk) => {
                send(chunk);
                Some(AfterRows::Open)
            }
            Received::Ended(chunk) => {
                chunk.map(send);
                None
            }
            Received::Failed(error) => {
                exchange.send(SessionEvent::Failed { run, error });
                Some(AfterRows::Over)
            }
        }
    }

    /// 결과를 다 받은 뒤: 같은 문장의 다음 결과를 열어 첫 묶음까지 보낸다(#76). 그 결과도 첫 묶음에서 끝나면 또 넘어간다.
    /// 결과가 더 없으면 [`SessionEvent::End`]다.
    ///
    /// 탭이 다 찼으면 화면은 새 결과가 올 때마다 앞의 것을 버린다. 루프가 결과를 쏟아 내면 화면이 그것을 만들고 버리느라
    /// 멈추므로, 이미 받아 둔 결과가 이어지는 동안은 보내지 않고 수만 센다([`EarlierResult::Dropped`]).
    async fn send_next_result(&mut self, exchange: &mut Exchange<'_>) -> AfterRows {
        let run = self.last.clock.run;
        loop {
            let mut next = match self.wait_next(exchange).await {
                Ok(next) => Some(next),
                Err(command) => return AfterRows::Interrupted(command),
            };
            let mut shown = None;
            let mut skipped = 0;
            while let Some(Ok(true)) = next {
                if shown.is_some() {
                    skipped += 1;
                }
                self.part += 1;
                let received = self.receive(self.last.first).await;
                let may_skip = self.part > self.last.tabs
                    && skipped < SKIP_AT_ONCE
                    && matches!(received, Received::Ended(_));
                shown = Some((Arc::clone(self.stream.columns()), received));
                next = if may_skip {
                    next_if_ready(&mut *self.stream).await
                } else {
                    None
                };
            }
            if skipped > 0 {
                exchange.send(SessionEvent::Earlier {
                    run,
                    index: self.last.index,
                    part: self.part - skipped,
                    result: EarlierResult::Dropped { count: skipped },
                });
            }
            if let Some((columns, received)) = shown {
                exchange.send(SessionEvent::Columns { run, columns });
                if let Some(after) = self.send_received(received, exchange) {
                    return after;
                }
            }
            match next {
                None | Some(Ok(true)) => {}
                Some(Ok(false)) => {
                    exchange.send(SessionEvent::End { run });
                    return AfterRows::Over;
                }
                Some(Err(error)) => {
                    exchange.send(SessionEvent::Failed { run, error });
                    return AfterRows::Over;
                }
            }
        }
    }

    /// 다음 결과로 넘어가기를 기다린다. 다음 결과가 있거나 기다려야 하면(앞 결과 뒤에 오래 걸리는 문장이 있다)
    /// [`SessionEvent::ResultEnd`]를 보내 화면이 기다리는 중임을 보인다. 결과가 하나뿐인 문장은 바로 끝을 알아 보내지 않는다.
    ///
    /// 그동안 이 실행을 닫거나 다른 일을 시키는 명령이 오면 기다리기를 그만두고 그 명령을 돌려준다(`Err`). 앞 결과를 파일로
    /// 내보낸 화면은 실행 중이 아니어서 닫기를 보낸다.
    async fn wait_next(
        &mut self,
        exchange: &mut Exchange<'_>,
    ) -> Result<Result<bool, QueryError>, Option<Command>> {
        let run = self.last.clock.run;
        let ready = match next_if_ready(&mut *self.stream).await {
            Some(over @ (Ok(false) | Err(_))) => return Ok(over),
            ready => ready,
        };
        exchange.send(SessionEvent::ResultEnd { run });
        let next = async {
            match ready {
                Some(next) => next,
                None => self.stream.next_result().await,
            }
        };
        let mut next = std::pin::pin!(next);
        loop {
            tokio::select! {
                // 결과가 쉬지 않고 이어지는 문장에서도 닫기를 듣게 명령을 먼저 본다.
                biased;
                command = exchange.commands.recv() => match command {
                    // 앞 결과에 보낸 늦은 요청과 이전 실행의 늦은 닫기.
                    Some(Command::NextChunk { .. }) => {}
                    Some(Command::Close { run: asked }) if asked != run => {}
                    command => return Err(command),
                },
                next = &mut next => return Ok(next),
            }
        }
    }
}

/// 기다리지 않고 알 수 있으면 다음 결과로 넘어간 답.
async fn next_if_ready(stream: &mut dyn ResultStream) -> Option<Result<bool, QueryError>> {
    tokio::select! {
        biased;
        next = stream.next_result() => Some(next),
        () = std::future::ready(()) => None,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use dadb_core::{
        AccessMode, ChunkLimit, CommandOutcome, CommitMode, ConnectError, ConnectionConfig,
        LoginMethod, NetworkTarget, Password, QueryError, ResultChunk, Route, SqlDialect, SshAuth,
        SshConfig, SshFailure, SshServer, Target, TlsMode, TransactionStatus, Transport,
        TunnelConfig,
    };
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::{
        CLOSE_WAIT, CatalogOpen, EarlierResult, FinishKind, Opened, RunId, Session, SessionEvent,
        SessionOptions, SetModeError, connect, open, try_connect,
    };
    use crate::cancel_gate::CancelReport;
    use crate::catalog_session::{LoadId, LoadTarget, Loaded};
    use crate::fake_driver::{FakeDriver, FakeState};
    use crate::fake_tunnel::FakeOpener;
    use crate::query_state::{CHUNK, EARLIER_TABS};
    use crate::run_guard::CloseHow;
    use crate::tunnel::{TunnelOpener, TunnelRequest};

    mod alter;
    mod import;
    mod read_out;
    mod save;

    const RUN: RunId = RunId(1);

    fn config(password: &str) -> ConnectionConfig {
        ConnectionConfig {
            target: Target::Network(NetworkTarget {
                host: "localhost".into(),
                port: 5432,
                user: "postgres".into(),
                login: LoginMethod::Password,
                password: Password::new(password),
                database: "postgres".into(),
                tls: TlsMode::Prefer,
                route: Route::Direct,
                client_cert: None,
            }),
            access: AccessMode::ReadWrite,
            purpose: dadb_core::ConnectionPurpose::Editor,
            commit: dadb_core::CommitMode::Auto,
        }
    }

    async fn connected() -> (Session, UnboundedReceiver<SessionEvent>, Arc<FakeState>) {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let (session, events) = connect(Arc::new(driver), config("pw"), SessionOptions::default())
            .await
            .unwrap();
        (session, events, state)
    }

    /// `done`이 참이 될 때까지 5초까지 기다린다.
    async fn wait_for(mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "5초 안에 되어야 한다"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// 다음 이벤트. 진행 알림(`Statement`, `Timing`)은 건너뛴다. 그것까지 보려면 [`next_any_event`]를
    /// 쓴다.
    async fn next_event(events: &mut UnboundedReceiver<SessionEvent>) -> SessionEvent {
        loop {
            let event = next_any_event(events).await;
            if !matches!(
                event,
                SessionEvent::Statement { .. } | SessionEvent::Timing { .. }
            ) {
                return event;
            }
        }
    }

    async fn connected_with(
        options: SessionOptions,
    ) -> (Session, UnboundedReceiver<SessionEvent>, Arc<FakeState>) {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let (session, events) = connect(Arc::new(driver), config("pw"), options)
            .await
            .unwrap();
        (session, events, state)
    }

    fn idle_after(idle_close: Duration) -> SessionOptions {
        SessionOptions {
            idle_close,
            ..SessionOptions::default()
        }
    }

    /// `limit` 동안 이벤트가 오지 않으면 `true`.
    async fn quiet_for(events: &mut UnboundedReceiver<SessionEvent>, limit: Duration) -> bool {
        tokio::time::timeout(limit, events.recv()).await.is_err()
    }

    async fn next_any_event(events: &mut UnboundedReceiver<SessionEvent>) -> SessionEvent {
        tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("5초 안에 이벤트가 와야 한다")
            .expect("세션이 살아 있어야 한다")
    }

    fn chunk_rows(event: &SessionEvent) -> usize {
        match event {
            SessionEvent::Chunk { run, chunk, .. } if *run == RUN => chunk.row_count(),
            other => panic!("묶음이어야 한다: {other:?}"),
        }
    }

    #[tokio::test]
    async fn session_keeps_connection_transport() {
        let driver = Arc::new(FakeDriver::default());
        let mut plain = config("pw");
        if let Target::Network(network) = &mut plain.target {
            network.tls = TlsMode::Disable;
        }

        let (plain_session, _plain_events) =
            connect(driver.clone(), plain, SessionOptions::default())
                .await
                .unwrap();
        let (tls_session, _tls_events) = connect(driver, config("pw"), SessionOptions::default())
            .await
            .unwrap();

        assert_eq!(plain_session.transport(), Transport::Plain);
        assert_eq!(tls_session.transport(), Transport::Tls);
    }

    #[tokio::test]
    async fn session_keeps_dialect_and_access() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let mut read_only = config("pw");
        read_only.access = AccessMode::ReadOnly;

        let (session, _events) = connect(Arc::new(driver), read_only, SessionOptions::default())
            .await
            .unwrap();

        assert_eq!(session.access(), AccessMode::ReadOnly);
        assert_eq!(session.dialect(), SqlDialect::Postgres);
        assert_eq!(
            *state.last_access.lock().unwrap(),
            Some(AccessMode::ReadOnly)
        );
    }

    #[tokio::test]
    async fn execute_streams_columns_then_chunks_until_end() {
        let (session, mut events, _) = connected().await;
        let handle = session.handle();

        handle.execute(RUN, vec!["fake rows 2500".into()], CHUNK, EARLIER_TABS);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Columns { run: RUN, ref columns } if columns.len() == 20
        ));
        assert_eq!(chunk_rows(&next_event(&mut events).await), 1_000);
        handle.next_chunk(RUN, CHUNK);
        assert_eq!(chunk_rows(&next_event(&mut events).await), 1_000);
        handle.next_chunk(RUN, CHUNK);
        assert_eq!(chunk_rows(&next_event(&mut events).await), 500);
        handle.next_chunk(RUN, CHUNK);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::End { run: RUN }
        ));
    }

    #[tokio::test]
    async fn command_reports_rows_affected() {
        let (session, mut events, _) = connected().await;

        session
            .handle()
            .execute(RUN, vec!["fake update".into()], CHUNK, EARLIER_TABS);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Command {
                run: RUN,
                rows_affected: Some(3),
                outcome: CommandOutcome::Done
            }
        ));
    }

    /// 실패 상태로 만든다: `begin`, `fake error`를 [`RUN`] 앞의 실행으로 보내고 끝날 때까지 기다린다.
    async fn fail_transaction(session: &Session, events: &mut UnboundedReceiver<SessionEvent>) {
        session.handle().execute(
            RunId(0),
            sqls(&["begin", "fake error"]),
            CHUNK,
            EARLIER_TABS,
        );
        assert!(matches!(
            next_event(events).await,
            SessionEvent::Failed { run: RunId(0), .. }
        ));
    }

    #[tokio::test]
    async fn commit_rolled_back_is_reported() {
        let (session, mut events, _) = connected().await;
        fail_transaction(&session, &mut events).await;

        session
            .handle()
            .execute(RUN, sqls(&["commit"]), CHUNK, EARLIER_TABS);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Command {
                run: RUN,
                outcome: CommandOutcome::CommitRolledBack,
                ..
            }
        ));
    }

    /// 앞 문장의 COMMIT이 롤백으로 끝나면 뒤 문장을 보내지 않는다.
    #[tokio::test]
    async fn batch_stops_at_rolled_back_commit() {
        let (session, mut events, state) = connected().await;
        fail_transaction(&session, &mut events).await;

        session
            .handle()
            .execute(RUN, sqls(&["commit", "fake update"]), CHUNK, EARLIER_TABS);

        assert!(is_statement(&next_any_event(&mut events).await, 0, 2));
        assert!(matches!(
            next_any_event(&mut events).await,
            SessionEvent::Timing { run: RUN, .. }
        ));
        assert!(matches!(
            next_any_event(&mut events).await,
            SessionEvent::Command {
                run: RUN,
                outcome: CommandOutcome::CommitRolledBack,
                ..
            }
        ));
        assert!(quiet_for(&mut events, Duration::from_millis(100)).await);
        assert_eq!(
            *state.executed.lock().unwrap(),
            ["begin", "fake error", "commit"]
        );
    }

    /// 커밋된 COMMIT 뒤에는 다음 문장으로 간다.
    #[tokio::test]
    async fn batch_goes_on_after_plain_commit() {
        let (session, mut events, state) = connected().await;
        let handle = session.handle();
        handle.execute(RunId(0), sqls(&["begin"]), CHUNK, EARLIER_TABS);
        next_event(&mut events).await;

        handle.execute(RUN, sqls(&["commit", "fake update"]), CHUNK, EARLIER_TABS);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Command {
                run: RUN,
                rows_affected: Some(3),
                outcome: CommandOutcome::Done
            }
        ));
        assert_eq!(
            *state.executed.lock().unwrap(),
            ["begin", "commit", "fake update"]
        );
    }

    #[tokio::test]
    async fn server_error_is_reported_with_run() {
        let (session, mut events, _) = connected().await;

        session
            .handle()
            .execute(RUN, vec!["fake error".into()], CHUNK, EARLIER_TABS);

        let event = next_event(&mut events).await;
        let SessionEvent::Failed {
            run: RUN,
            error: QueryError::Server(err),
        } = event
        else {
            panic!("서버 에러여야 한다: {event:?}");
        };
        assert_eq!(&*err.sqlstate, "42601");
    }

    #[tokio::test]
    async fn cancel_while_executing_reports_cancelled() {
        let (session, mut events, _) = connected().await;
        let handle = session.handle();

        handle.execute(RUN, vec!["fake sleep".into()], CHUNK, EARLIER_TABS);
        handle.cancel(RUN);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Failed {
                run: RUN,
                error: QueryError::Cancelled
            }
        ));
    }

    /// 서버에 닿지 못한 취소는 그 실행의 알림 이벤트로 알린다. 실행 상태는 바꾸지 않아, 다시 취소할 수 있다(22-14).
    #[tokio::test]
    async fn failed_cancel_is_reported() {
        let (session, mut events, state) = connected().await;
        state.cancel_fails.store(true, Ordering::SeqCst);
        let handle = session.handle();
        handle.execute(RUN, vec!["fake sleep".into()], CHUNK, EARLIER_TABS);
        wait_for(|| !state.executed.lock().unwrap().is_empty()).await;

        handle.cancel(RUN);

        let SessionEvent::CancelNotice { run, report } = next_event(&mut events).await else {
            panic!("취소 실패를 알려야 한다");
        };
        assert_eq!(run, RUN);
        assert_eq!(report, CancelReport::Failed("가짜 취소 실패".to_owned()));

        state.cancel_fails.store(false, Ordering::SeqCst);
        handle.cancel(RUN);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Failed {
                run: RUN,
                error: QueryError::Cancelled
            }
        ));
    }

    #[tokio::test]
    async fn close_releases_stream_and_next_execute_runs() {
        let (session, mut events, state) = connected().await;
        let handle = session.handle();
        // 남은 묶음을 붙잡아, 다음 실행이 늦게 닿아도 아직 버리는 중이게 한다.
        handle.execute(RUN, vec!["fake held rows 2000".into()], CHUNK, EARLIER_TABS);
        next_event(&mut events).await;
        next_event(&mut events).await;

        handle.close(RUN);
        handle.execute(RunId(2), vec!["fake update".into()], CHUNK, EARLIER_TABS);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Closed { run: RUN }
        ));
        // `fake …`는 쓰기로 분류되어 취소하지 않고 남은 행을 받아서 버린 뒤 다음 실행을 보낸다(#63, 22-1).
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Queued { run: RunId(2) }
        ));
        state.release.notify_one();
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Command { run: RunId(2), .. }
        ));
    }

    #[tokio::test]
    async fn dropping_busy_session_sends_cancel() {
        let (session, _events, state) = connected().await;
        session
            .handle()
            .execute(RUN, vec!["fake sleep".into()], CHUNK, EARLIER_TABS);
        // 세션 작업이 실행을 시작할 때까지 기다린다.
        tokio::time::sleep(Duration::from_millis(100)).await;

        drop(session);

        let start = Instant::now();
        while state.cancels.load(Ordering::SeqCst) == 0 {
            assert!(start.elapsed() < Duration::from_secs(5), "취소가 가야 한다");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn sqls(list: &[&str]) -> Vec<String> {
        list.iter().map(|sql| (*sql).to_owned()).collect()
    }

    fn is_statement(event: &SessionEvent, index: usize, count: usize) -> bool {
        matches!(
            event,
            SessionEvent::Statement { run: RUN, index: i, count: n, .. } if *i == index && *n == count
        )
    }

    #[tokio::test]
    async fn batch_runs_in_order_and_reports_last_result() {
        let (session, mut events, state) = connected().await;

        session.handle().execute(
            RUN,
            sqls(&["fake update", "fake rows 10"]),
            CHUNK,
            EARLIER_TABS,
        );

        assert!(is_statement(&next_any_event(&mut events).await, 0, 2));
        assert!(is_statement(&next_any_event(&mut events).await, 1, 2));
        assert!(matches!(
            next_any_event(&mut events).await,
            SessionEvent::Timing { run: RUN, .. }
        ));
        assert!(matches!(
            next_any_event(&mut events).await,
            SessionEvent::Columns { run: RUN, .. }
        ));
        assert_eq!(chunk_rows(&next_any_event(&mut events).await), 10);
        assert!(matches!(
            next_any_event(&mut events).await,
            SessionEvent::End { run: RUN }
        ));
        assert_eq!(
            *state.executed.lock().unwrap(),
            ["fake update", "fake rows 10"]
        );
    }

    #[tokio::test]
    async fn batch_stops_at_first_error() {
        let (session, mut events, state) = connected().await;

        session.handle().execute(
            RUN,
            sqls(&["fake update", "fake error", "fake update"]),
            CHUNK,
            EARLIER_TABS,
        );

        assert!(is_statement(&next_any_event(&mut events).await, 0, 3));
        assert!(is_statement(&next_any_event(&mut events).await, 1, 3));
        assert!(matches!(
            next_any_event(&mut events).await,
            SessionEvent::Timing { run: RUN, .. }
        ));
        let event = next_any_event(&mut events).await;
        let SessionEvent::Failed {
            run: RUN,
            error: QueryError::Server(err),
        } = event
        else {
            panic!("서버 에러여야 한다: {event:?}");
        };
        assert_eq!(&*err.sqlstate, "42601");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(
            *state.executed.lock().unwrap(),
            ["fake update", "fake error"]
        );
    }

    #[tokio::test]
    async fn batch_discards_intermediate_rows() {
        let (session, mut events, state) = connected().await;

        session.handle().execute(
            RUN,
            sqls(&["fake rows 2500", "fake update"]),
            CHUNK,
            EARLIER_TABS,
        );

        assert_eq!(
            earlier(&next_event(&mut events).await),
            Some((0, Some((1_000, true))))
        );
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Command {
                run: RUN,
                rows_affected: Some(3),
                outcome: CommandOutcome::Done
            }
        ));
        // 앞 문장의 남은 행은 받아서 버렸다(문장을 하나씩 실행했을 때와 같다).
        assert_eq!(state.read_rows.load(Ordering::SeqCst), 2_500);
    }

    #[tokio::test]
    async fn cancel_stops_batch() {
        let (session, mut events, state) = connected().await;
        let handle = session.handle();
        handle.execute(
            RUN,
            sqls(&["fake sleep", "fake update"]),
            CHUNK,
            EARLIER_TABS,
        );
        wait_for(|| !state.executed.lock().unwrap().is_empty()).await;

        handle.cancel(RUN);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Failed {
                run: RUN,
                error: QueryError::Cancelled
            }
        ));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(*state.executed.lock().unwrap(), ["fake sleep"]);
    }

    /// 드라이버가 남은 행을 모두 받아 둔 결과는 쉬어도 닫지 않는다. 묶음이 그 사실을 화면에 알린다(28-8).
    #[tokio::test]
    async fn fully_read_result_is_not_idle_closed() {
        let (session, mut events, state) =
            connected_with(idle_after(Duration::from_millis(200))).await;
        state.fully_read_streams.store(true, Ordering::SeqCst);
        let handle = session.handle();

        handle.execute(RUN, vec!["fake rows 5000".into()], CHUNK, EARLIER_TABS);

        next_event(&mut events).await;
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Chunk {
                run: RUN,
                fully_read: true,
                ..
            }
        ));
        assert!(
            quiet_for(&mut events, Duration::from_millis(600)).await,
            "쉬어도 닫지 않는다"
        );
        handle.next_chunk(RUN, CHUNK);
        assert_eq!(chunk_rows(&next_event(&mut events).await), 1_000);
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn idle_result_is_closed_and_drained() {
        let (session, mut events, state) =
            connected_with(idle_after(Duration::from_millis(200))).await;

        session
            .handle()
            .execute(RUN, vec!["fake rows 5000".into()], CHUNK, EARLIER_TABS);

        next_event(&mut events).await;
        assert_eq!(chunk_rows(&next_event(&mut events).await), 1_000);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::IdleClosed { run: RUN, .. }
        ));
        wait_for(|| state.read_rows.load(Ordering::SeqCst) == 5_000).await;
        assert!(quiet_for(&mut events, Duration::from_millis(100)).await);
    }

    /// `fake …`는 쓰기 문장으로 분류된다. 트랜잭션 밖이어도 쓰기 결과는 취소하지 않고 받아서 버린다.
    #[tokio::test]
    async fn idle_write_result_is_drained() {
        let (session, mut events, state) =
            connected_with(idle_after(Duration::from_millis(200))).await;

        session
            .handle()
            .execute(RUN, vec!["fake rows 5000".into()], CHUNK, EARLIER_TABS);

        next_event(&mut events).await;
        next_event(&mut events).await;
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::IdleClosed { run: RUN, .. }
        ));
        wait_for(|| state.read_rows.load(Ordering::SeqCst) == 5_000).await;
        // 취소 요청은 다른 작업에서 센다. 보냈다면 셀 틈을 준다.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    }

    /// 트랜잭션 밖의 읽기 결과는 취소로 닫는다. 결과는 취소 에러로 일찍 끝나고, 화면에는 그 에러를 알리지 않는다
    /// (상태 줄은 "결과를 닫았다"로 남는다).
    #[tokio::test]
    async fn idle_read_outside_transaction_is_cancelled() {
        let (session, mut events, state) =
            connected_with(idle_after(Duration::from_millis(200))).await;
        state.stop_streams_on_cancel.store(true, Ordering::SeqCst);

        session.handle().execute(
            RUN,
            vec!["select fake slow rows 5000".into()],
            CHUNK,
            EARLIER_TABS,
        );

        next_event(&mut events).await;
        assert_eq!(chunk_rows(&next_event(&mut events).await), 1_000);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::IdleClosed { run: RUN, .. }
        ));
        wait_for(|| state.cancels.load(Ordering::SeqCst) == 1).await;
        assert!(quiet_for(&mut events, Duration::from_millis(400)).await);
        assert!(state.read_rows.load(Ordering::SeqCst) < 5_000);
    }

    /// 트랜잭션 안의 읽기 결과는 취소하지 않고 받아서 버린다.
    #[tokio::test]
    async fn idle_read_inside_transaction_is_drained() {
        let (session, mut events, state) =
            connected_with(idle_after(Duration::from_millis(200))).await;
        let handle = session.handle();
        handle.execute(RUN, vec!["begin".into()], CHUNK, EARLIER_TABS);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Command { run: RUN, .. }
        ));

        handle.execute(
            RunId(2),
            vec!["select fake rows 5000".into()],
            CHUNK,
            EARLIER_TABS,
        );

        next_event(&mut events).await;
        next_event(&mut events).await;
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::IdleClosed { run: RunId(2), .. }
        ));
        wait_for(|| state.read_rows.load(Ordering::SeqCst) == 5_000).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    }

    /// 읽기 전용 연결은 쓸 수 없으므로 트랜잭션 밖이면 쓰기로 분류되는 결과도 취소로 닫는다.
    #[tokio::test]
    async fn idle_close_on_read_only_connection_cancels() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let mut read_only = config("pw");
        read_only.access = AccessMode::ReadOnly;
        let (session, mut events) = connect(
            Arc::new(driver),
            read_only,
            idle_after(Duration::from_millis(200)),
        )
        .await
        .unwrap();

        session
            .handle()
            .execute(RUN, vec!["fake rows 5000".into()], CHUNK, EARLIER_TABS);

        next_event(&mut events).await;
        next_event(&mut events).await;
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::IdleClosed { run: RUN, .. }
        ));
        wait_for(|| state.cancels.load(Ordering::SeqCst) == 1).await;
    }

    /// 취소가 서버에 닿지 않아도 남은 행을 끝까지 받아서 버린다.
    #[tokio::test]
    async fn idle_cancel_that_never_arrives_still_drains() {
        let (session, mut events, state) =
            connected_with(idle_after(Duration::from_millis(200))).await;
        *state.cancel_delay.lock().unwrap() = Duration::MAX;

        session.handle().execute(
            RUN,
            vec!["select fake rows 5000".into()],
            CHUNK,
            EARLIER_TABS,
        );

        next_event(&mut events).await;
        next_event(&mut events).await;
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::IdleClosed { run: RUN, .. }
        ));
        wait_for(|| state.cancels.load(Ordering::SeqCst) == 1).await;
        wait_for(|| state.read_rows.load(Ordering::SeqCst) == 5_000).await;
    }

    /// 취소한 뒤 남은 행을 받는 동안 새로 실행하면, 그 실행은 받기를 기다리지 않고, 나가 있는 취소 요청이 서버에
    /// 닿은 뒤에 보낸다. 늦게 닿은 취소가 새 문장을 멈추지 않게 하려는 것이다.
    #[tokio::test]
    async fn execute_after_idle_cancel_waits_for_cancels() {
        let (session, mut events, state) =
            connected_with(idle_after(Duration::from_millis(200))).await;
        state.hold_cancels.store(true, Ordering::SeqCst);
        let handle = session.handle();
        handle.execute(
            RUN,
            vec!["select fake slow rows 50000".into()],
            CHUNK,
            EARLIER_TABS,
        );
        next_event(&mut events).await;
        next_event(&mut events).await;
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::IdleClosed { run: RUN, .. }
        ));

        handle.execute(RunId(2), vec!["fake update".into()], CHUNK, EARLIER_TABS);

        assert!(
            quiet_for(&mut events, Duration::from_millis(300)).await,
            "취소 요청이 서버에 닿기 전에는 보내지 않는다"
        );
        state.release_cancels();
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Command { run: RunId(2), .. }
        ));
        // 오래 열린 결과를 닫을 때 한 번만 보낸다. 새 실행이 와도 다시 보내지 않는다(#63).
        assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
        let log = state.log.lock().unwrap().clone();
        let last_cancel = log.iter().rposition(|e| e == "cancel-end").unwrap();
        let next = log.iter().position(|e| e == "execute:fake update").unwrap();
        assert!(last_cancel < next, "{log:?}");
        assert!(state.read_rows.load(Ordering::SeqCst) < 50_000);
    }

    /// 행 수가 묶음 한도의 배수인 결과는 드라이버가 끝을 아직 읽지 않아 "더 있음"으로 남는다. 오래
    /// 지나도 닫힘이 아니라 끝으로 알려야 한다(받은 행이 전부다).
    #[tokio::test]
    async fn idle_close_of_complete_result_reports_end() {
        let (session, mut events, _) = connected_with(idle_after(Duration::from_millis(200))).await;

        session
            .handle()
            .execute(RUN, vec!["fake rows 1000 lazy".into()], CHUNK, EARLIER_TABS);

        next_event(&mut events).await;
        assert_eq!(chunk_rows(&next_event(&mut events).await), 1_000);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::End { run: RUN }
        ));
    }

    /// 문장 사이에서 취소되면(앞 문장은 끝났고 다음 문장은 보내지 않음) 그 다음 문장의 차례를 알린 뒤 끝낸다.
    /// 화면이 앞 문장 몇 개가 실행됐는지 알 수 있다.
    #[tokio::test]
    async fn cancel_between_statements_reports_next_turn() {
        let (session, mut events, state) = connected().await;
        let handle = session.handle();
        handle.execute(
            RUN,
            sqls(&["fake held rows 3000", "fake update"]),
            CHUNK,
            EARLIER_TABS,
        );
        assert!(is_statement(&next_any_event(&mut events).await, 0, 2));
        // 세션은 앞 결과에 행이 더 있는지 한 묶음을 더 받아 본다. 그 묶음만 내보내고, 버릴 묶음은 취소할 때까지 붙잡는다.
        state.release.notify_one();
        // 첫 문장의 첫 묶음은 앞 결과로 온다.
        assert!(earlier(&next_any_event(&mut events).await).is_some());
        // 첫 문장의 남은 행을 받아서 버리는 동안 취소한다. 가짜 스트림은 취소에 멈추지 않으므로 첫 문장은 끝난다.
        handle.cancel(RUN);
        state.release.notify_one();

        assert!(is_statement(&next_any_event(&mut events).await, 1, 2));
        assert!(matches!(
            next_any_event(&mut events).await,
            SessionEvent::Failed {
                run: RUN,
                error: QueryError::Cancelled
            }
        ));
        assert_eq!(*state.executed.lock().unwrap(), ["fake held rows 3000"]);
    }

    #[tokio::test]
    async fn fetch_restarts_idle_timer() {
        let (session, mut events, _) = connected_with(idle_after(Duration::from_millis(400))).await;
        let handle = session.handle();
        handle.execute(RUN, vec!["fake rows 5000".into()], CHUNK, EARLIER_TABS);
        next_event(&mut events).await;
        next_event(&mut events).await;

        tokio::time::sleep(Duration::from_millis(250)).await;
        handle.next_chunk(RUN, CHUNK);
        assert_eq!(chunk_rows(&next_event(&mut events).await), 1_000);

        assert!(quiet_for(&mut events, Duration::from_millis(300)).await);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::IdleClosed { run: RUN, .. }
        ));
    }

    /// 받아서 버리는 중인 쓰기 결과는 새 실행이 와도 취소하지 않는다. 다 버린 뒤 새 실행을 보내고, 기다린다고
    /// 알린다(#63, 22-1).
    #[tokio::test]
    async fn write_being_drained_is_not_cancelled_by_next_execute() {
        let (session, mut events, state) =
            connected_with(idle_after(Duration::from_millis(200))).await;
        let handle = session.handle();
        handle.execute(RUN, vec!["fake held rows 3000".into()], CHUNK, EARLIER_TABS);
        next_event(&mut events).await;
        next_event(&mut events).await;
        // 세션은 닫기 전에 한 묶음을 더 받아 본다. 그 묶음만 내보내고, 버릴 묶음은 다음 실행이 닿을 때까지 붙잡는다.
        state.release.notify_one();
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::IdleClosed {
                run: RUN,
                how: CloseHow::Drain
            }
        ));

        handle.execute(RunId(2), vec!["fake update".into()], CHUNK, EARLIER_TABS);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Queued { run: RunId(2) }
        ));
        state.release.notify_one();
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Command { run: RunId(2), .. }
        ));
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
        assert_eq!(state.read_rows.load(Ordering::SeqCst), 3_000);
    }

    /// 트랜잭션 안의 읽기를 닫을 때 드라이버가 읽기 취소에도 트랜잭션이 남는다고 하면 취소하고, 아니면(PostgreSQL)
    /// 받아서 버린다(#63, 54-1·54-3).
    #[tokio::test]
    async fn read_in_transaction_closes_by_driver_capability() {
        for keeps in [false, true] {
            let driver = FakeDriver::default();
            let state = Arc::clone(&driver.state);
            state
                .cancel_keeps_transaction
                .store(keeps, Ordering::SeqCst);
            let (session, mut events) =
                connect(Arc::new(driver), config("pw"), SessionOptions::default())
                    .await
                    .unwrap();
            let handle = session.handle();
            handle.execute(RUN, vec!["begin".into()], CHUNK, EARLIER_TABS);
            next_event(&mut events).await;
            handle.execute(
                RunId(2),
                vec!["select fake held rows 2000".into()],
                CHUNK,
                EARLIER_TABS,
            );
            next_event(&mut events).await;
            next_event(&mut events).await;

            handle.close(RunId(2));
            handle.execute(RunId(3), vec!["select 1".into()], CHUNK, EARLIER_TABS);
            assert!(matches!(
                next_event(&mut events).await,
                SessionEvent::Closed { run: RunId(2) }
            ));
            let next = next_event(&mut events).await;

            if keeps {
                assert!(!matches!(next, SessionEvent::Queued { .. }), "{next:?}");
                assert!(state.cancels.load(Ordering::SeqCst) >= 1);
                assert!(state.read_rows.load(Ordering::SeqCst) < 2_000);
            } else {
                assert!(
                    matches!(next, SessionEvent::Queued { run: RunId(3) }),
                    "{next:?}"
                );
                state.release.notify_one();
                assert_eq!(next_event(&mut events).await.run(), RunId(3));
                assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
                assert_eq!(state.read_rows.load(Ordering::SeqCst), 2_000);
            }
        }
    }

    /// 커밋·롤백은 트랜잭션을 끝내고 [`SessionEvent::Finished`]로 알린다. 트랜잭션 밖이면 보내지 않는다(#63).
    #[tokio::test]
    async fn finish_commits_or_rolls_back() {
        let (session, mut events, state) = connected().await;
        let handle = session.handle();
        handle.execute(RUN, vec!["begin".into()], CHUNK, EARLIER_TABS);
        next_event(&mut events).await;
        assert_eq!(session.transaction(), TransactionStatus::InTransaction);

        handle.finish(RunId(2), FinishKind::Commit);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Finished {
                run: RunId(2),
                kind: FinishKind::Commit,
                result: Ok(CommandOutcome::Done)
            }
        ));
        assert_eq!(session.transaction(), TransactionStatus::Idle);

        handle.finish(RunId(3), FinishKind::Rollback);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Finished {
                run: RunId(3),
                kind: FinishKind::Rollback,
                result: Ok(CommandOutcome::Done)
            }
        ));
        let executed = state.executed.lock().unwrap().clone();
        assert_eq!(
            executed,
            ["begin", "COMMIT"],
            "트랜잭션 밖의 롤백은 보내지 않는다"
        );
    }

    /// 커밋 앞의 열린 결과(PostgreSQL 트랜잭션 안의 읽기)는 취소하지 않고 받아서 버린다. 취소하면 트랜잭션이 실패해
    /// 커밋이 롤백된다(#63).
    #[tokio::test]
    async fn commit_drains_open_result_without_cancel() {
        let (session, mut events, state) = connected().await;
        let handle = session.handle();
        handle.execute(RUN, vec!["begin".into()], CHUNK, EARLIER_TABS);
        next_event(&mut events).await;
        handle.execute(
            RunId(2),
            vec!["select fake rows 5000".into()],
            CHUNK,
            EARLIER_TABS,
        );
        next_event(&mut events).await;
        next_event(&mut events).await;

        handle.finish(RunId(3), FinishKind::Commit);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Closed { run: RunId(2) }
        ));
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Finished {
                run: RunId(3),
                result: Ok(CommandOutcome::Done),
                ..
            }
        ));
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
        assert_eq!(state.read_rows.load(Ordering::SeqCst), 5_000);
        assert_eq!(session.transaction(), TransactionStatus::Idle);
    }

    /// 커밋 방식을 바꾸고 알린다. 수동이면 다음 문장이 트랜잭션을 연다(#63).
    #[tokio::test]
    async fn set_commit_mode_applies_to_next_statement() {
        let (session, mut events, _) = connected().await;
        let handle = session.handle();

        handle.set_commit_mode(RUN, CommitMode::Manual);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::CommitModeSet {
                run: RUN,
                mode: CommitMode::Manual,
                result: Ok(())
            }
        ));
        handle.execute(RunId(2), vec!["fake update".into()], CHUNK, EARLIER_TABS);
        next_event(&mut events).await;

        assert_eq!(session.transaction(), TransactionStatus::InTransaction);
    }

    /// 트랜잭션이 열려 있으면 자동 커밋으로 바꾸지 않는다. MySQL 서버는 바꾸면서 열린 트랜잭션을 커밋해 버린다
    /// (#63 최종 검토).
    #[tokio::test]
    async fn switching_to_auto_is_refused_in_transaction() {
        let (session, mut events, state) = connected().await;
        let handle = session.handle();
        handle.execute(RUN, vec!["begin".into()], CHUNK, EARLIER_TABS);
        next_event(&mut events).await;

        handle.set_commit_mode(RunId(2), CommitMode::Auto);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::CommitModeSet {
                run: RunId(2),
                result: Err(SetModeError::TransactionOpen),
                ..
            }
        ));
        let log = state.log.lock().unwrap().clone();
        assert!(
            !log.iter().any(|e| e.starts_with("commit-mode:")),
            "{log:?}"
        );
        assert_eq!(session.transaction(), TransactionStatus::InTransaction);
    }

    /// 문장마다 보내기 직전의 트랜잭션 상태를 싣는다. 화면이 취소로 롤백된 트랜잭션을 알릴 때 본다(28-1, 최종 검토).
    #[tokio::test]
    async fn statement_carries_transaction_before_it() {
        let (session, mut events, _) = connected().await;
        let handle = session.handle();
        handle.execute(RUN, vec!["begin".into()], CHUNK, EARLIER_TABS);
        next_event(&mut events).await;

        handle.execute(
            RunId(2),
            vec!["fake update".into(), "commit".into(), "fake update".into()],
            CHUNK,
            EARLIER_TABS,
        );

        let mut before = Vec::new();
        while before.len() < 3 {
            if let SessionEvent::Statement {
                run: RunId(2),
                transaction,
                ..
            } = next_any_event(&mut events).await
            {
                before.push(transaction);
            }
        }
        assert_eq!(
            before,
            [
                TransactionStatus::InTransaction,
                TransactionStatus::InTransaction,
                TransactionStatus::Idle
            ]
        );
    }

    /// 받아서 버리는 동안 줄 선 실행을 사용자가 취소하면 버리기를 기다리지 않고 바로 취소로 끝낸다. 버리던 결과는
    /// 취소하지 않는다(최종 검토).
    #[tokio::test]
    async fn queued_run_is_cancelled_without_waiting_for_drain() {
        let (session, mut events, state) = connected().await;
        let handle = session.handle();
        // `fake …`는 쓰기라 받아서 버린다. 남은 묶음은 붙잡혀 버리기가 끝나지 않는다.
        handle.execute(RUN, vec!["fake held rows 3000".into()], CHUNK, EARLIER_TABS);
        next_event(&mut events).await;
        next_event(&mut events).await;
        handle.close(RUN);
        handle.execute(RunId(2), vec!["select 1".into()], CHUNK, EARLIER_TABS);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Closed { run: RUN }
        ));
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Queued { run: RunId(2) }
        ));

        handle.cancel(RunId(2));

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Failed {
                run: RunId(2),
                error: QueryError::Cancelled
            }
        ));
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
        assert_eq!(session.draining().as_deref(), Some("fake held rows 3000"));
        // 다 버린 뒤에는 다음 실행이 돈다.
        let release = {
            let state = Arc::clone(&state);
            tokio::spawn(async move {
                for _ in 0..50 {
                    state.release.notify_waiters();
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
        };
        // 아직 버리는 중이라 다음 실행도 기다린다고 알린 뒤, 다 버리면 실행한다.
        handle.execute(RunId(3), vec!["select 1".into()], CHUNK, EARLIER_TABS);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Queued { run: RunId(3) }
        ));
        assert_eq!(next_event(&mut events).await.run(), RunId(3));
        release.await.unwrap();
        assert_eq!(session.draining(), None);
    }

    /// 트랜잭션 안에서 롤백이 오면 받아서 버리던 결과를 취소한다. 어차피 버릴 트랜잭션이라 다 받기를 기다리지 않는다
    /// (최종 검토).
    #[tokio::test]
    async fn rollback_cancels_drained_result() {
        let (session, mut events, state) = connected().await;
        let handle = session.handle();
        handle.execute(RUN, vec!["begin".into()], CHUNK, EARLIER_TABS);
        next_event(&mut events).await;
        handle.execute(
            RunId(2),
            vec!["select fake held rows 3000".into()],
            CHUNK,
            EARLIER_TABS,
        );
        next_event(&mut events).await;
        next_event(&mut events).await;

        handle.close(RunId(2));
        handle.finish(RunId(3), FinishKind::Rollback);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Closed { run: RunId(2) }
        ));
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Finished {
                run: RunId(3),
                kind: FinishKind::Rollback,
                result: Ok(_)
            }
        ));
        assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
        assert_eq!(session.transaction(), TransactionStatus::Idle);
    }

    fn kind(event: &SessionEvent) -> &'static str {
        match event {
            SessionEvent::Statement { .. } => "statement",
            SessionEvent::Timing { .. } => "timing",
            SessionEvent::Columns { .. } => "columns",
            SessionEvent::Chunk { .. } => "chunk",
            SessionEvent::ResultEnd { .. } => "result-end",
            SessionEvent::End { .. } => "end",
            SessionEvent::Command { .. } => "command",
            SessionEvent::Failed { .. } => "failed",
            SessionEvent::Closed { .. } => "closed",
            SessionEvent::IdleClosed { .. } => "idle-closed",
            SessionEvent::Queued { .. } => "queued",
            SessionEvent::CommitModeSet { .. } => "commit-mode",
            SessionEvent::Finished { .. } => "finished",
            SessionEvent::Earlier { .. } => "earlier",
            SessionEvent::Saved { .. } => "saved",
            SessionEvent::Importing { .. } => "importing",
            SessionEvent::Imported { .. } => "imported",
            SessionEvent::Altered { .. } => "altered",
            SessionEvent::ReadOut { .. } => "read-out",
            SessionEvent::CancelNotice { .. } => "cancel-notice",
            SessionEvent::Messages { .. } => "messages",
        }
    }

    async fn kinds_until(
        events: &mut UnboundedReceiver<SessionEvent>,
        last: &str,
    ) -> Vec<&'static str> {
        let mut kinds = Vec::new();
        loop {
            let kind = kind(&next_any_event(events).await);
            kinds.push(kind);
            if kind == last {
                return kinds;
            }
        }
    }

    #[tokio::test]
    async fn timing_precedes_first_response() {
        let (session, mut events, _) = connected().await;
        let handle = session.handle();

        handle.execute(RUN, vec!["fake update".into()], CHUNK, EARLIER_TABS);
        assert_eq!(
            kinds_until(&mut events, "command").await,
            ["statement", "timing", "command"]
        );
        handle.execute(RunId(2), vec!["fake error".into()], CHUNK, EARLIER_TABS);
        assert_eq!(
            kinds_until(&mut events, "failed").await,
            ["statement", "timing", "failed"]
        );
        handle.execute(
            RunId(3),
            sqls(&["fake update", "fake rows 10"]),
            CHUNK,
            EARLIER_TABS,
        );
        assert_eq!(
            kinds_until(&mut events, "end").await,
            [
                "statement",
                "statement",
                "timing",
                "columns",
                "chunk",
                "end"
            ]
        );
    }

    /// 메시지는 그 문장의 끝보다 먼저 온다. 물어야 아는 경고(MySQL)만 뒤에 오고, 다음 실행과 섞이지 않는다(#155).
    #[tokio::test]
    async fn messages_precede_the_end_and_warnings_follow() {
        let (session, mut events, state) = connected().await;
        let handle = session.handle();
        state.say("fake update", ["one", "two"]);
        state
            .warnings
            .lock()
            .unwrap()
            .push("Data truncated".to_owned());

        handle.execute(RUN, vec!["fake update".into()], CHUNK, EARLIER_TABS);
        handle.execute(RunId(2), vec!["fake update".into()], CHUNK, EARLIER_TABS);

        let mut seen: Vec<(&str, RunId, u64)> = Vec::new();
        while seen.iter().filter(|(kind, ..)| *kind == "command").count() < 2 {
            let event = next_any_event(&mut events).await;
            let messages = match &event {
                SessionEvent::Messages { messages, .. } => messages.total(),
                _ => 0,
            };
            seen.push((kind(&event), event.run(), messages));
        }
        assert_eq!(
            seen,
            [
                ("statement", RUN, 0),
                ("messages", RUN, 2),
                ("timing", RUN, 0),
                ("command", RUN, 0),
                ("messages", RUN, 1),
                ("statement", RunId(2), 0),
                ("messages", RunId(2), 2),
                ("timing", RunId(2), 0),
                ("command", RunId(2), 0),
            ]
        );
    }

    #[tokio::test]
    async fn byte_cut_chunk_does_not_end_result() {
        let (session, mut events, _) = connected().await;
        let handle = session.handle();
        let small = ChunkLimit {
            rows: 1_000,
            bytes: 10 * 1_024,
        };

        handle.execute(RUN, vec!["fake rows 25".into()], small, EARLIER_TABS);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Columns { run: RUN, .. }
        ));
        assert_eq!(chunk_rows(&next_event(&mut events).await), 10);
        handle.next_chunk(RUN, small);
        assert_eq!(chunk_rows(&next_event(&mut events).await), 10);
        handle.next_chunk(RUN, small);
        assert_eq!(chunk_rows(&next_event(&mut events).await), 5);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::End { run: RUN }
        ));
    }

    #[tokio::test]
    async fn rerun_waits_for_cancel_before_next_execute() {
        let (session, mut events, state) = connected().await;
        *state.cancel_delay.lock().unwrap() = Duration::from_millis(200);
        let handle = session.handle();
        handle.execute(RUN, vec!["fake rows 5000".into()], CHUNK, EARLIER_TABS);
        next_event(&mut events).await;
        next_event(&mut events).await;

        handle.cancel(RUN);
        handle.close(RUN);
        handle.execute(RunId(2), vec!["fake update".into()], CHUNK, EARLIER_TABS);

        loop {
            if let SessionEvent::Command { run: RunId(2), .. } = next_event(&mut events).await {
                break;
            }
        }
        let log = state.log.lock().unwrap().clone();
        let position = |entry: &str| log.iter().position(|e| e == entry);
        let cancel_end = position("cancel-end").expect("취소가 끝나야 한다");
        let update = position("execute:fake update").expect("새 문장이 실행되어야 한다");
        assert!(cancel_end < update, "{log:?}");
    }

    #[tokio::test]
    async fn dropping_session_skips_queued_execute() {
        let (session, _events, state) = connected().await;
        let handle = session.handle();
        handle.execute(RUN, vec!["fake sleep".into()], CHUNK, EARLIER_TABS);
        wait_for(|| !state.executed.lock().unwrap().is_empty()).await;

        handle.execute(RunId(2), vec!["fake update".into()], CHUNK, EARLIER_TABS);
        drop(session);

        wait_for(|| state.cancels.load(Ordering::SeqCst) == 1).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(*state.executed.lock().unwrap(), ["fake sleep"]);
    }

    #[tokio::test]
    async fn session_panic_closes_events() {
        let (session, mut events, _) = connected().await;

        session
            .handle()
            .execute(RUN, vec!["fake panic".into()], CHUNK, EARLIER_TABS);

        // 문장 진행 알림 뒤에 패닉한다. 그 밖의 이벤트 없이 채널이 닫혀야 한다.
        let closed = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match events.recv().await {
                    Some(SessionEvent::Statement { .. }) => {}
                    other => break other,
                }
            }
        })
        .await
        .expect("5초 안에 채널이 닫혀야 한다");
        assert!(closed.is_none(), "{closed:?}");
    }

    /// 앞 결과 이벤트를 `(문장 번호, 행 수, 다 받지 않았는지)`로, 버린 것은 `None`으로.
    fn earlier(event: &SessionEvent) -> Option<(usize, Option<(usize, bool)>)> {
        match event {
            SessionEvent::Earlier {
                run: RUN,
                index,
                part: _,
                result:
                    EarlierResult::Rows {
                        chunk, truncated, ..
                    },
            } => Some((
                *index,
                Some((chunk.as_ref().map_or(0, ResultChunk::row_count), *truncated)),
            )),
            SessionEvent::Earlier {
                run: RUN,
                index,
                part: _,
                result: EarlierResult::Dropped { .. },
            } => Some((*index, None)),
            _ => None,
        }
    }

    /// 문장 하나가 낸 결과들(#76): 결과마다 열과 묶음이 오고 사이에 `ResultEnd`가 있다. 행이 없는 결과와, 끝을 다음
    /// 요청에서야 아는 결과도 같다.
    #[tokio::test]
    async fn statement_reports_every_result() {
        let (session, mut events, _) = connected().await;
        let handle = session.handle();

        for (run, sql, expected) in [
            (
                RunId(1),
                "fake results rows 3 | done | rows 0 | rows 5 | done",
                vec![
                    "columns",
                    "chunk",
                    "result-end",
                    "columns",
                    "result-end",
                    "columns",
                    "chunk",
                    "end",
                ],
            ),
            (
                RunId(2),
                "fake results rows 2 | done",
                vec!["columns", "chunk", "end"],
            ),
            (
                RunId(3),
                "fake results rows 2 | error",
                vec!["columns", "chunk", "failed"],
            ),
        ] {
            handle.execute(run, vec![sql.into()], CHUNK, EARLIER_TABS);
            let last = expected.last().copied().unwrap();
            let kinds = kinds_until(&mut events, last).await;
            assert_eq!(kinds[2..], expected, "{sql}");
        }
    }

    /// 첫 묶음 한도에 걸린 결과는 스크롤을 기다린다. 남은 행을 다 받으면 다음 결과가 이어진다.
    #[tokio::test]
    async fn next_result_waits_for_remaining_rows() {
        let (session, mut events, _) = connected().await;
        let handle = session.handle();
        handle.execute(
            RUN,
            sqls(&["fake results rows 1500 | rows 2"]),
            CHUNK,
            EARLIER_TABS,
        );
        assert_eq!(
            kinds_until(&mut events, "chunk").await,
            ["statement", "timing", "columns", "chunk"]
        );
        assert!(quiet_for(&mut events, Duration::from_millis(100)).await);

        handle.next_chunk(RUN, CHUNK);

        assert_eq!(chunk_rows(&next_event(&mut events).await), 500);
        assert_eq!(
            kinds_until(&mut events, "end").await,
            ["result-end", "columns", "chunk", "end"]
        );
    }

    /// 다음 결과를 기다리는 동안 화면이 알고, 취소할 수 있다.
    #[tokio::test]
    async fn waiting_for_next_result_is_told_and_cancellable() {
        let (session, mut events, state) = connected().await;
        let handle = session.handle();
        handle.execute(
            RUN,
            sqls(&["fake results rows 1 | wait | rows 1", "fake rows 1"][..1]),
            CHUNK,
            EARLIER_TABS,
        );
        assert_eq!(
            kinds_until(&mut events, "result-end").await[2..],
            ["columns", "chunk", "result-end"]
        );
        state.release.notify_one();
        assert_eq!(
            kinds_until(&mut events, "end").await,
            ["columns", "chunk", "end"]
        );

        handle.execute(
            RunId(2),
            sqls(&["fake results rows 1 | wait | rows 1"]),
            CHUNK,
            EARLIER_TABS,
        );
        kinds_until(&mut events, "result-end").await;
        handle.cancel(RunId(2));
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Failed {
                error: QueryError::Cancelled,
                ..
            }
        ));
    }

    /// 마지막이 아닌 문장의 결과도 하나씩 보낸다. 탭 상한은 실행 전체로 센다. 둘째 결과에서 실패하면 실행이 멈춘다.
    #[tokio::test]
    async fn earlier_statement_reports_every_result() {
        let (session, mut events, _) = connected().await;
        let handle = session.handle();
        handle.execute(
            RUN,
            sqls(&["fake results rows 3 | rows 1500 | rows 4", "fake rows 1"]),
            CHUNK,
            2,
        );
        let mut seen = Vec::new();
        for _ in 0..3 {
            let event = next_event(&mut events).await;
            let SessionEvent::Earlier { part, .. } = event else {
                panic!("{event:?}");
            };
            seen.push((part, earlier(&event)));
        }
        assert_eq!(
            seen,
            [
                (0, Some((0, Some((3, false))))),
                (1, Some((0, Some((1_000, true))))),
                (2, Some((0, None)))
            ]
        );
        kinds_until(&mut events, "end").await;

        handle.execute(
            RunId(2),
            sqls(&["fake results rows 3 | error", "fake rows 1"]),
            CHUNK,
            EARLIER_TABS,
        );
        assert_eq!(
            kinds_until(&mut events, "failed").await,
            ["statement", "earlier", "timing", "failed"]
        );
    }

    /// 첫 결과를 파일로 내보낸 화면은 실행 중이 아니어서 닫기를 보낸다. 다음 결과를 기다리는 동안에도 그 닫기를 들어, 읽기
    /// 문장이면 취소하고 다음 실행을 받는다.
    #[tokio::test]
    async fn close_is_heard_while_waiting_for_next_result() {
        let (session, mut events, state) = connected().await;
        let handle = session.handle();
        handle.execute(
            RUN,
            sqls(&["select fake results rows 1 | wait | rows 1"]),
            CHUNK,
            EARLIER_TABS,
        );
        kinds_until(&mut events, "result-end").await;

        // 이전 실행의 늦은 닫기와 앞 결과에 보낸 늦은 요청은 기다리기를 멈추지 않는다.
        handle.close(RunId(0));
        handle.next_chunk(RUN, CHUNK);
        assert!(quiet_for(&mut events, Duration::from_millis(50)).await);
        handle.close(RUN);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Closed { run: RUN }
        ));
        handle.execute(RunId(2), sqls(&["fake rows 1"]), CHUNK, EARLIER_TABS);
        kinds_until(&mut events, "end").await;
        assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
    }

    /// 탭이 다 찬 뒤 결과가 쏟아지면 건너뛴 수만 알리고 마지막 결과를 보낸다.
    #[tokio::test]
    async fn flood_of_results_is_counted() {
        let (session, mut events, state) = connected().await;
        let flood = vec!["rows 1"; 5_000].join(" | ");
        session.handle().execute(
            RUN,
            vec![format!("fake results {flood} | rows 7")],
            CHUNK,
            2,
        );

        let mut columns = 0;
        let mut dropped = 0;
        let mut last_rows = 0;
        loop {
            match next_any_event(&mut events).await {
                SessionEvent::Columns { .. } => columns += 1,
                SessionEvent::Chunk { chunk, .. } => last_rows = chunk.row_count(),
                SessionEvent::Earlier {
                    index: 0,
                    part,
                    result: EarlierResult::Dropped { count },
                    ..
                } => {
                    assert_eq!(part, columns + dropped, "건너뛴 첫 결과의 번호");
                    dropped += count;
                }
                SessionEvent::End { .. } => break,
                _ => {}
            }
        }

        assert_eq!(columns + dropped, 5_001);
        assert!(columns < 20, "{columns}");
        assert_eq!(last_rows, 7);
        assert_eq!(state.read_rows.load(Ordering::SeqCst), 5_007);
    }

    /// 결과를 끝없이 내는 문장도 건너뛴 수를 그때그때 알리고 닫기를 듣는다.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn endless_results_can_be_closed() {
        let (session, mut events, state) = connected().await;
        let handle = session.handle();
        handle.execute(
            RUN,
            sqls(&["select fake results rows 1 | endless"]),
            CHUNK,
            2,
        );
        let mut told = 0;
        while told < 2 {
            let event = next_any_event(&mut events).await;
            told += usize::from(matches!(
                event,
                SessionEvent::Earlier {
                    result: EarlierResult::Dropped { .. },
                    ..
                }
            ));
        }

        handle.close(RUN);

        let closed = async {
            while !matches!(
                next_any_event(&mut events).await,
                SessionEvent::Closed { run: RUN }
            ) {}
        };
        tokio::time::timeout(Duration::from_secs(5), closed)
            .await
            .expect("닫기를 들어야 한다");
        handle.execute(RunId(2), sqls(&["fake rows 1"]), CHUNK, EARLIER_TABS);
        kinds_until(&mut events, "end").await;
        assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
    }

    /// 쓰기가 든 문장의 열린 결과를 닫으면 취소하지 않고 뒤 결과까지 끝까지 받은 뒤 다음 문장을 실행한다.
    #[tokio::test]
    async fn closing_write_runs_the_rest_of_the_statement() {
        let (session, mut events, state) = connected().await;
        let handle = session.handle();
        handle.execute(
            RUN,
            sqls(&["fake results rows 1500 | rows 1200 | rows 7"]),
            CHUNK,
            EARLIER_TABS,
        );
        kinds_until(&mut events, "chunk").await;

        handle.execute(RunId(2), sqls(&["fake update"]), CHUNK, EARLIER_TABS);

        kinds_until(&mut events, "command").await;
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
        assert_eq!(state.read_rows.load(Ordering::SeqCst), 1_500 + 1_200 + 7);
    }

    /// 쉬는 동안 끝을 확인하다 결과가 끝났으면 다음 결과로 넘어간다.
    #[tokio::test]
    async fn idle_check_moves_on_to_next_result() {
        let (session, mut events, _) = connected_with(idle_after(Duration::from_millis(50))).await;
        session.handle().execute(
            RUN,
            sqls(&["fake results rows 1000 lazy | rows 2"]),
            CHUNK,
            EARLIER_TABS,
        );
        assert_eq!(
            kinds_until(&mut events, "end").await[2..],
            ["columns", "chunk", "result-end", "columns", "chunk", "end"]
        );
    }

    #[tokio::test]
    async fn batch_reports_each_earlier_result() {
        let (session, mut events, _) = connected().await;

        session.handle().execute(
            RUN,
            sqls(&[
                "fake rows 10",
                "fake update",
                "fake rows 1500",
                "fake rows 5",
            ]),
            CHUNK,
            EARLIER_TABS,
        );

        assert_eq!(
            earlier(&next_event(&mut events).await),
            Some((0, Some((10, false))))
        );
        assert_eq!(
            earlier(&next_event(&mut events).await),
            Some((2, Some((1_000, true))))
        );
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Columns { run: RUN, .. }
        ));
        assert_eq!(chunk_rows(&next_event(&mut events).await), 5);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::End { run: RUN }
        ));
    }

    #[tokio::test]
    async fn exact_chunk_earlier_result_is_not_truncated() {
        let (session, mut events, _) = connected().await;

        session.handle().execute(
            RUN,
            sqls(&["fake rows 1000 lazy", "fake rows 1"]),
            CHUNK,
            EARLIER_TABS,
        );

        assert_eq!(
            earlier(&next_event(&mut events).await),
            Some((0, Some((1_000, false))))
        );
    }

    #[tokio::test]
    async fn earlier_result_without_rows_has_no_chunk() {
        let (session, mut events, _) = connected().await;

        session.handle().execute(
            RUN,
            sqls(&["fake rows 0", "fake rows 1"]),
            CHUNK,
            EARLIER_TABS,
        );

        let event = next_event(&mut events).await;
        assert!(
            matches!(
                &event,
                SessionEvent::Earlier {
                    index: 0,
                    result: EarlierResult::Rows {
                        chunk: None,
                        truncated: false,
                        ..
                    },
                    ..
                }
            ),
            "{event:?}"
        );
    }

    #[tokio::test]
    async fn earlier_results_over_limit_are_dropped() {
        let (session, mut events, state) = connected().await;

        session.handle().execute(
            RUN,
            sqls(&["fake rows 3", "fake rows 3", "fake rows 3", "fake rows 3"]),
            CHUNK,
            2,
        );

        assert_eq!(
            earlier(&next_event(&mut events).await),
            Some((0, Some((3, false))))
        );
        assert_eq!(
            earlier(&next_event(&mut events).await),
            Some((1, Some((3, false))))
        );
        assert_eq!(earlier(&next_event(&mut events).await), Some((2, None)));
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Columns { run: RUN, .. }
        ));
        assert_eq!(chunk_rows(&next_event(&mut events).await), 3);
        assert_eq!(state.read_rows.load(Ordering::SeqCst), 12);
    }

    #[tokio::test]
    async fn cancel_during_earlier_result_stops_batch() {
        let (session, mut events, state) = connected().await;
        let handle = session.handle();
        handle.execute(
            RUN,
            sqls(&["fake held rows 3000", "fake rows 1"]),
            CHUNK,
            EARLIER_TABS,
        );
        // 세션은 앞 결과에 행이 더 있는지 한 묶음을 더 받아 본다. 그 묶음만 내보내고, 버릴 묶음은 취소할 때까지 붙잡는다.
        state.release.notify_one();
        assert_eq!(
            earlier(&next_event(&mut events).await),
            Some((0, Some((1_000, true))))
        );

        handle.cancel(RUN);
        state.release.notify_one();

        loop {
            match next_event(&mut events).await {
                SessionEvent::Failed {
                    run: RUN,
                    error: QueryError::Cancelled,
                } => break,
                SessionEvent::Columns { .. } => panic!("마지막 문장을 보내면 안 된다"),
                _ => {}
            }
        }
        assert_eq!(*state.executed.lock().unwrap(), ["fake held rows 3000"]);
    }

    #[tokio::test]
    async fn connect_rejects_wrong_password_without_leaking_it() {
        let result = connect(
            Arc::new(FakeDriver::default()),
            config("wrong-7f3a"),
            SessionOptions::default(),
        )
        .await;

        let Err(err) = result else {
            panic!("연결이 실패해야 한다");
        };
        assert!(matches!(err, ConnectError::Rejected(_)), "{err:?}");
        assert!(!err.to_string().contains("wrong-7f3a"), "{err}");
        assert!(!format!("{err:?}").contains("wrong-7f3a"), "{err:?}");
    }

    fn rejected_with(open: &CatalogOpen, sqlstate: &str) -> bool {
        matches!(open, CatalogOpen::Failed(ConnectError::Rejected(err)) if &*err.sqlstate == sqlstate)
    }

    #[tokio::test]
    async fn open_connects_editor_and_catalog() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);

        let Opened {
            session,
            mut events,
            catalog,
        } = open(
            Arc::new(driver),
            config("pw"),
            None,
            SessionOptions::default(),
        )
        .await
        .unwrap();

        let CatalogOpen::Open {
            session: catalog,
            events: mut catalog_events,
        } = catalog.await
        else {
            panic!("트리 연결이 열려야 한다");
        };
        // `open`은 트리 연결을 맺기 시작한 뒤 돌아온다. 그래서 트리 연결이 열린 뒤에 센다(#26: 바쁜 CI에서
        // 돌아온 직후에는 1일 때가 있었다).
        assert_eq!(state.connects.load(Ordering::SeqCst), 2);
        session
            .handle()
            .execute(RUN, vec!["fake rows 1".into()], CHUNK, EARLIER_TABS);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Columns { .. }
        ));
        catalog.handle().load(LoadId(1), LoadTarget::Schemas);
        let loaded = tokio::time::timeout(Duration::from_secs(5), catalog_events.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(loaded.result, Ok(Loaded::Schemas(_))),
            "{:?}",
            loaded.result
        );
    }

    #[tokio::test]
    async fn open_keeps_editor_when_catalog_refused() {
        let driver = FakeDriver::default();
        driver.state.refuse_catalog.store(true, Ordering::SeqCst);

        let opened = open(
            Arc::new(driver),
            config("pw"),
            None,
            SessionOptions::default(),
        )
        .await
        .unwrap();

        assert!(rejected_with(&opened.catalog.await, "53300"));
    }

    #[tokio::test]
    async fn open_fails_when_editor_refused() {
        let result = open(
            Arc::new(FakeDriver::default()),
            config("wrong-pw"),
            None,
            SessionOptions::default(),
        )
        .await;

        assert!(
            matches!(&result, Err(ConnectError::Rejected(err)) if &*err.sqlstate == "28P01"),
            "{:?}",
            result.err()
        );
    }

    #[tokio::test]
    async fn open_applies_access_to_both_connections() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let mut read_only = config("pw");
        read_only.access = AccessMode::ReadOnly;

        let opened = open(Arc::new(driver), read_only, None, SessionOptions::default())
            .await
            .unwrap();
        let _catalog = opened.catalog.await;

        assert_eq!(opened.session.access(), AccessMode::ReadOnly);
        assert_eq!(
            *state.connect_accesses.lock().unwrap(),
            [AccessMode::ReadOnly, AccessMode::ReadOnly]
        );
    }

    #[tokio::test]
    async fn open_at_connection_limit_keeps_editor() {
        let driver = FakeDriver::default();
        *driver.state.connection_limit.lock().unwrap() = Some(1);

        let opened = open(
            Arc::new(driver),
            config("pw"),
            None,
            SessionOptions::default(),
        )
        .await
        .expect("한도가 1이면 에디터 연결은 맺어지고 트리 연결만 거절되어야 한다");

        assert!(rejected_with(&opened.catalog.await, "53300"));
    }

    #[tokio::test]
    async fn open_does_not_wait_for_catalog_connect() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        state.hold_catalog_connect.store(true, Ordering::SeqCst);

        let opened = tokio::time::timeout(
            Duration::from_secs(2),
            open(
                Arc::new(driver),
                config("pw"),
                None,
                SessionOptions::default(),
            ),
        )
        .await
        .expect("에디터 연결은 트리 연결을 기다리지 않아야 한다")
        .unwrap();
        state.connect_release.notify_one();

        assert!(matches!(opened.catalog.await, CatalogOpen::Open { .. }));
    }

    /// 터널을 쓰는 설정과 여는 쪽.
    fn tunneled(opener: &Arc<FakeOpener>) -> (ConnectionConfig, TunnelRequest) {
        let mut config = config("pw");
        if let Target::Network(network) = &mut config.target {
            network.host = "db.internal".into();
            network.route = Route::Unopened;
        }
        let request = TunnelRequest {
            opener: Arc::clone(opener) as Arc<dyn TunnelOpener>,
            config: TunnelConfig::Ssh(SshConfig {
                proxy: None,
                jumps: Vec::new(),
                server: SshServer {
                    host: "bastion".into(),
                    port: 22,
                    user: "dev".into(),
                    auth: SshAuth::Password(Password::new("ssh-pw")),
                },
            }),
        };
        (config, request)
    }

    async fn open_tunneled(
        opener: &Arc<FakeOpener>,
        driver: FakeDriver,
    ) -> Result<Opened, ConnectError> {
        let (config, request) = tunneled(opener);
        open(
            Arc::new(driver),
            config,
            Some(request),
            SessionOptions::default(),
        )
        .await
    }

    /// 로그인한 뒤에 드라이버가 연결하고, 에디터와 트리는 각자의 길로 간다.
    #[tokio::test]
    async fn editor_and_tree_use_their_tunnels() {
        let opener = Arc::new(FakeOpener::default());

        let Opened { catalog, .. } = open_tunneled(&opener, FakeDriver::default()).await.unwrap();

        assert!(matches!(catalog.await, CatalogOpen::Open { .. }));
        assert_eq!(
            opener.log(),
            [
                "open",
                "editor main db.internal:5432",
                "ready",
                "tree main db.internal:5432"
            ]
        );
    }

    #[tokio::test]
    async fn first_login_failure_stops_before_driver() {
        let opener = Arc::new(FakeOpener::default());
        opener.fail_with(SshFailure::MoreStepsRequired);
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);

        let result = open_tunneled(&opener, driver).await;

        assert!(
            matches!(
                result,
                Err(ConnectError::Ssh(SshFailure::MoreStepsRequired))
            ),
            "{:?}",
            result.err()
        );
        assert_eq!(state.connects.load(Ordering::SeqCst), 0);
    }

    /// 제어 세션이 없으면 취소할 수 없는 연결이다. 에디터 연결을 돌려주지 않고 트리 연결도 맺지 않는다.
    #[tokio::test]
    async fn control_login_failure_fails_connect() {
        let opener = Arc::new(FakeOpener::default());
        *opener.ready_failure.lock().unwrap() = Some(SshFailure::ForwardingRefused);
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);

        let result = open_tunneled(&opener, driver).await;

        assert!(
            matches!(
                result,
                Err(ConnectError::Ssh(SshFailure::ForwardingRefused))
            ),
            "{:?}",
            result.err()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(state.connects.load(Ordering::SeqCst), 1);
    }

    /// 터널이 끊겨 드라이버가 실패하면 드라이버의 원인 대신 터널의 까닭을 알린다.
    #[tokio::test]
    async fn lost_tunnel_reason_replaces_cause() {
        let opener = Arc::new(FakeOpener::default());
        let Opened {
            session,
            mut events,
            catalog,
        } = open_tunneled(&opener, FakeDriver::default()).await.unwrap();
        let CatalogOpen::Open {
            session: catalog,
            events: mut catalog_events,
        } = catalog.await
        else {
            panic!("트리 연결이 열려야 한다");
        };
        let reason = "SSH 터널이 끊겼습니다: 응답이 없습니다";
        *opener.lost.lock().unwrap() = Some(reason.into());

        session
            .handle()
            .execute(RUN, vec!["fake lost".into()], CHUNK, EARLIER_TABS);
        let SessionEvent::Failed {
            error: QueryError::ConnectionLost(cause),
            ..
        } = next_event(&mut events).await
        else {
            panic!("연결 끊김이어야 한다");
        };
        assert_eq!(cause.to_string(), reason);

        catalog.handle().load(
            LoadId(1),
            LoadTarget::Relations {
                schema: "gone".into(),
            },
        );
        let lost = tokio::time::timeout(Duration::from_secs(5), catalog_events.recv())
            .await
            .unwrap()
            .unwrap();
        let Err(QueryError::ConnectionLost(cause)) = lost.result else {
            panic!("연결 끊김이어야 한다: {:?}", lost.result);
        };
        assert_eq!(cause.to_string(), reason);
    }

    /// 드라이버가 연결하다 터널이 끊긴 것도 터널의 까닭으로 알린다.
    #[tokio::test]
    async fn tunnel_lost_while_connecting_is_reported() {
        let opener = Arc::new(FakeOpener::default());
        *opener.lost.lock().unwrap() = Some("SSH 터널이 끊겼습니다: 응답이 없습니다".into());
        let (mut config, request) = tunneled(&opener);
        if let Target::Network(network) = &mut config.target {
            network.host = "unreachable".into();
        }

        let result = open(
            Arc::new(FakeDriver::default()),
            config,
            Some(request),
            SessionOptions::default(),
        )
        .await;

        assert!(
            matches!(result, Err(ConnectError::Ssh(SshFailure::Lost(_)))),
            "{:?}",
            result.err()
        );
    }
    /// 연결 테스트(#85)는 연결 하나를 맺고, 끝나면 그 연결을 닫는다. 트리 연결은 맺지 않는다.
    #[tokio::test]
    async fn try_connect_opens_one_connection_and_drops_it() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);

        try_connect(Arc::new(driver), config("pw"), None)
            .await
            .unwrap();

        assert_eq!(state.connects.load(Ordering::SeqCst), 1);
        assert_eq!(
            state.closes.load(Ordering::SeqCst),
            1,
            "끝 인사를 한다(#75)"
        );
        assert_eq!(state.live_connections.load(Ordering::SeqCst), 0);
    }

    /// 세션을 버리면 연결에 끝 인사(`Connection::close`)를 한 뒤 버린다. 답하지 않는 연결도 `CLOSE_WAIT` 뒤에
    /// 버린다(#75).
    #[tokio::test]
    async fn dropped_session_closes_connection() {
        let (session, _events, state) = connected().await;
        drop(session);
        wait_for(|| state.live_connections.load(Ordering::SeqCst) == 0).await;
        assert_eq!(state.closes.load(Ordering::SeqCst), 1);

        let (session, _events, state) = connected().await;
        state.hang_close.store(true, Ordering::SeqCst);
        let dropped = Instant::now();
        drop(session);
        wait_for(|| state.live_connections.load(Ordering::SeqCst) == 0).await;
        assert_eq!(state.closes.load(Ordering::SeqCst), 1);
        assert!(dropped.elapsed() >= CLOSE_WAIT, "{:?}", dropped.elapsed());
    }

    /// 터널이 있으면 로그인한 뒤 에디터 길로만 연결한다. 두 번째 로그인과 트리 길은 쓰지 않는다.
    #[tokio::test]
    async fn try_connect_through_tunnel() {
        let opener = Arc::new(FakeOpener::default());
        let (config, request) = tunneled(&opener);
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);

        try_connect(Arc::new(driver), config, Some(request))
            .await
            .unwrap();

        assert_eq!(opener.log(), ["open", "editor main db.internal:5432"]);
        assert_eq!(state.live_connections.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn try_connect_reports_driver_error() {
        let result = try_connect(Arc::new(FakeDriver::default()), config("wrong-pw"), None).await;

        assert!(
            matches!(result, Err(ConnectError::Rejected(_))),
            "{:?}",
            result.err()
        );
    }
}
