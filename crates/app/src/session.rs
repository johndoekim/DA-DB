//! 연결 하나를 맡는 세션. tokio 작업 하나가 연결과 열린 결과를 들고, 화면과는 채널로 주고받는다.
//!
//! 결과 스트림이 연결을 빌리므로(한 연결에 결과 하나) 둘을 한 작업 안에 둔다. 화면은 명령을 보내고
//! 이벤트를 받는다. 취소는 세션을 거치지 않고 취소 핸들로 바로 보낸다. 세션이 실행이나 결과 받기를
//! 기다리는 중에도 보낼 수 있어야 하기 때문이다.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dadb_core::{
    AccessMode, CancelHandle, ColumnInfo, ConnectError, Connection, ConnectionConfig, Driver,
    Execution, QueryError, ResultChunk, ResultStream, SqlDialect, Transport,
};
use tokio::sync::mpsc::{
    UnboundedReceiver, UnboundedSender, WeakUnboundedSender, unbounded_channel,
};

use crate::runtime;

/// 실행 하나의 번호. 다시 실행했을 때 이전 실행의 늦은 이벤트를 가려내려고 이벤트마다 붙인다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunId(pub u64);

/// 세션이 화면에 보내는 일.
#[derive(Debug)]
pub enum SessionEvent {
    /// 열이 있는 결과가 열렸다.
    Columns {
        run: RunId,
        columns: Arc<[ColumnInfo]>,
    },
    /// 결과 묶음 하나.
    Chunk { run: RunId, chunk: ResultChunk },
    /// 결과를 끝까지 받았다.
    End { run: RunId },
    /// 열이 없는 문장이 끝났다.
    Command {
        run: RunId,
        rows_affected: Option<u64>,
    },
    /// 실행하거나 받는 중에 실패했다(취소 포함).
    Failed { run: RunId, error: QueryError },
    /// 다 받지 않은 결과를 닫았다.
    Closed { run: RunId },
}

impl SessionEvent {
    /// 이 이벤트가 속한 실행.
    pub fn run(&self) -> RunId {
        match self {
            Self::Columns { run, .. }
            | Self::Chunk { run, .. }
            | Self::End { run }
            | Self::Command { run, .. }
            | Self::Failed { run, .. }
            | Self::Closed { run } => *run,
        }
    }
}

/// 화면이 세션에 보내는 명령.
#[derive(Debug)]
enum Command {
    Execute {
        run: RunId,
        sql: String,
        first_rows: usize,
    },
    NextChunk {
        run: RunId,
        max_rows: usize,
    },
    Close {
        run: RunId,
    },
}

/// 서버에 연결하고 세션 작업을 띄운다.
///
/// # Errors
///
/// 드라이버가 연결하지 못하면 그 에러를 돌려준다. 런타임을 만들지 못했거나 작업이 중단되면
/// [`ConnectError::Unreachable`]이다.
pub async fn connect(
    driver: Arc<dyn Driver>,
    config: ConnectionConfig,
) -> Result<(Session, UnboundedReceiver<SessionEvent>), ConnectError> {
    let dialect = driver.dialect();
    let access = config.access;
    let task = runtime::spawn(async move {
        let connection = driver.connect(&config).await?;
        let cancel = connection.cancel_handle();
        let transport = connection.transport();
        let (commands, command_rx) = unbounded_channel();
        let (event_tx, events) = unbounded_channel();
        let busy = Arc::new(AtomicBool::new(false));
        tokio::spawn(run_session(
            connection,
            command_rx,
            event_tx,
            Arc::clone(&busy),
        ));
        Ok::<_, ConnectError>((commands, cancel, busy, events, transport))
    })
    .map_err(|err| ConnectError::Unreachable(Box::new(err)))?;
    let (commands, cancel, busy, events, transport) = task
        .await
        .ok_or_else(|| ConnectError::Unreachable("연결 작업이 중단되었습니다".into()))??;
    let handle = SessionHandle {
        commands: commands.downgrade(),
        cancel,
    };
    Ok((
        Session {
            handle,
            _commands: commands,
            busy,
            transport,
            dialect,
            access,
        },
        events,
    ))
}

/// 연결 하나의 주인. 버리면 세션 작업이 끝나고 연결이 닫힌다.
pub struct Session {
    handle: SessionHandle,
    /// 명령 채널을 열어 두는 유일한 송신자. `SessionHandle`은 약한 송신자만 든다.
    _commands: UnboundedSender<Command>,
    /// 세션 작업이 실행 중이거나 결과를 열고 있다.
    busy: Arc<AtomicBool>,
    /// 연결이 실제로 암호화됐는지.
    transport: Transport,
    /// 드라이버의 SQL 방언. 실행 전 판별에 쓴다.
    dialect: SqlDialect,
    /// 연결할 때 요청한 접근 방식. 드라이버가 걸었는지 확인한 값이다.
    access: AccessMode,
}

impl Session {
    pub fn handle(&self) -> SessionHandle {
        self.handle.clone()
    }

    pub fn transport(&self) -> Transport {
        self.transport
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "화면(4·5단계)이 쓰기 전까지 테스트에서만 쓴다")
    )]
    pub fn dialect(&self) -> SqlDialect {
        self.dialect
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "화면(4·5단계)이 쓰기 전까지 테스트에서만 쓴다")
    )]
    pub fn access(&self) -> AccessMode {
        self.access
    }
}

impl Drop for Session {
    /// 실행 중이거나 다 받지 않은 결과가 있으면 먼저 취소한다. 그냥 닫으면 서버 쿼리는 끝까지 돌고,
    /// 다 받지 않은 결과는 남은 행을 모두 받아서 버린다.
    fn drop(&mut self) {
        if self.busy.load(Ordering::SeqCst) {
            self.handle.cancel();
        }
    }
}

/// 세션에 명령을 보내는 손잡이. 세션이 없어졌으면 아무 일도 하지 않는다.
#[derive(Clone)]
pub struct SessionHandle {
    commands: WeakUnboundedSender<Command>,
    cancel: Arc<dyn CancelHandle>,
}

impl SessionHandle {
    /// 문장을 실행하고, 열이 있는 결과면 첫 `first_rows`행까지 받는다.
    pub fn execute(&self, run: RunId, sql: String, first_rows: usize) {
        self.send(Command::Execute {
            run,
            sql,
            first_rows,
        });
    }

    /// 열린 결과의 다음 묶음을 받는다.
    pub fn next_chunk(&self, run: RunId, max_rows: usize) {
        self.send(Command::NextChunk { run, max_rows });
    }

    /// 열린 결과를 닫는다.
    pub fn close(&self, run: RunId) {
        self.send(Command::Close { run });
    }

    /// 서버에 취소를 보낸다. 기다리지 않는다.
    pub fn cancel(&self) {
        let cancel = Arc::clone(&self.cancel);
        // 런타임은 연결할 때 이미 만들었으므로 실패하지 않는다. 실패해도 취소만 못 보낼 뿐이다.
        let _ = runtime::spawn_detached(async move {
            // 취소 요청이 실패해도 알릴 곳이 없다. 화면은 취소 중 상태에서 다시 누를 수 있다.
            let _ = cancel.cancel().await;
        });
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

async fn run_session(
    mut connection: Box<dyn Connection>,
    mut commands: UnboundedReceiver<Command>,
    events: UnboundedSender<SessionEvent>,
    busy: Arc<AtomicBool>,
) {
    let mut pending = None;
    loop {
        let command = match pending.take() {
            Some(command) => command,
            None => match commands.recv().await {
                Some(command) => command,
                None => return,
            },
        };
        // 열린 결과가 없을 때 온 NextChunk와 Close는 할 일이 없다(이미 끝났거나 실패했다).
        let Command::Execute {
            run,
            sql,
            first_rows,
        } = command
        else {
            continue;
        };
        busy.store(true, Ordering::SeqCst);
        let flow = execute(
            &mut *connection,
            run,
            &sql,
            first_rows,
            &mut commands,
            &events,
        )
        .await;
        busy.store(false, Ordering::SeqCst);
        match flow {
            Flow::Idle => {}
            Flow::Next(command) => pending = Some(command),
            Flow::Closed => return,
        }
    }
}

/// 문장 하나를 실행하고, 열이 있는 결과면 닫힐 때까지 명령을 받아 묶음을 보낸다.
/// 결과 스트림이 연결을 빌리므로 이 함수가 끝날 때 빌림도 끝난다.
async fn execute(
    connection: &mut dyn Connection,
    run: RunId,
    sql: &str,
    first_rows: usize,
    commands: &mut UnboundedReceiver<Command>,
    events: &UnboundedSender<SessionEvent>,
) -> Flow {
    let send = |event| {
        // 화면이 없어졌으면 보낼 곳이 없다. 세션은 명령 채널이 닫힐 때 끝난다.
        let _ = events.send(event);
    };
    let mut stream = match connection.execute(sql).await {
        Ok(Execution::Rows(stream)) => stream,
        Ok(Execution::Command { rows_affected }) => {
            send(SessionEvent::Command { run, rows_affected });
            return Flow::Idle;
        }
        Err(error) => {
            send(SessionEvent::Failed { run, error });
            return Flow::Idle;
        }
    };
    send(SessionEvent::Columns {
        run,
        columns: Arc::clone(stream.columns()),
    });
    if !send_chunk(&mut *stream, run, first_rows, &send).await {
        return Flow::Idle;
    }
    loop {
        match commands.recv().await {
            None => return Flow::Closed,
            Some(Command::NextChunk {
                run: asked,
                max_rows,
            }) => {
                if asked == run && !send_chunk(&mut *stream, run, max_rows, &send).await {
                    return Flow::Idle;
                }
            }
            Some(Command::Close { run: asked }) => {
                // 이전 실행에 보낸 늦은 Close는 지금 결과를 닫지 않는다.
                if asked == run {
                    drop(stream);
                    send(SessionEvent::Closed { run });
                    return Flow::Idle;
                }
            }
            Some(next @ Command::Execute { .. }) => {
                drop(stream);
                send(SessionEvent::Closed { run });
                return Flow::Next(next);
            }
        }
    }
}

/// 묶음 하나를 받아 보낸다. 결과가 아직 열려 있으면 `true`.
async fn send_chunk(
    stream: &mut dyn ResultStream,
    run: RunId,
    max_rows: usize,
    send: &impl Fn(SessionEvent),
) -> bool {
    match stream.next_chunk(max_rows).await {
        Ok(Some(chunk)) => {
            // 요청보다 적게 왔으면 결과가 끝났다(next_chunk의 약속). 바로 끝을 알려, 작은 결과가
            // 다음 요청을 기다리지 않고 "다 받음"이 되게 한다.
            let short = chunk.row_count() < max_rows.max(1);
            send(SessionEvent::Chunk { run, chunk });
            if short {
                return Box::pin(send_chunk(stream, run, max_rows, send)).await;
            }
            true
        }
        Ok(None) => {
            send(SessionEvent::End { run });
            false
        }
        Err(error) => {
            send(SessionEvent::Failed { run, error });
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use dadb_core::{
        AccessMode, ConnectError, ConnectionConfig, Password, QueryError, SqlDialect, TlsMode,
        Transport,
    };
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::{RunId, Session, SessionEvent, connect};
    use crate::fake_driver::{FakeDriver, FakeState};

    const RUN: RunId = RunId(1);

    fn config(password: &str) -> ConnectionConfig {
        ConnectionConfig {
            host: "localhost".into(),
            port: 5432,
            user: "postgres".into(),
            password: Password::new(password),
            database: "postgres".into(),
            tls: TlsMode::Prefer,
            access: AccessMode::ReadWrite,
        }
    }

    async fn connected() -> (Session, UnboundedReceiver<SessionEvent>, Arc<FakeState>) {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let (session, events) = connect(Arc::new(driver), config("pw")).await.unwrap();
        (session, events, state)
    }

    async fn next_event(events: &mut UnboundedReceiver<SessionEvent>) -> SessionEvent {
        tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("5초 안에 이벤트가 와야 한다")
            .expect("세션이 살아 있어야 한다")
    }

    fn chunk_rows(event: &SessionEvent) -> usize {
        match event {
            SessionEvent::Chunk { run, chunk } if *run == RUN => chunk.row_count(),
            other => panic!("묶음이어야 한다: {other:?}"),
        }
    }

    #[tokio::test]
    async fn session_keeps_connection_transport() {
        let driver = Arc::new(FakeDriver::default());
        let mut plain = config("pw");
        plain.tls = TlsMode::Disable;

        let (plain_session, _plain_events) = connect(driver.clone(), plain).await.unwrap();
        let (tls_session, _tls_events) = connect(driver, config("pw")).await.unwrap();

        assert_eq!(plain_session.transport(), Transport::Plain);
        assert_eq!(tls_session.transport(), Transport::Tls);
    }

    #[tokio::test]
    async fn session_keeps_dialect_and_access() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let mut read_only = config("pw");
        read_only.access = AccessMode::ReadOnly;

        let (session, _events) = connect(Arc::new(driver), read_only).await.unwrap();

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

        handle.execute(RUN, "fake rows 2500".into(), 1_000);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Columns { run: RUN, ref columns } if columns.len() == 20
        ));
        assert_eq!(chunk_rows(&next_event(&mut events).await), 1_000);
        handle.next_chunk(RUN, 1_000);
        assert_eq!(chunk_rows(&next_event(&mut events).await), 1_000);
        handle.next_chunk(RUN, 1_000);
        assert_eq!(chunk_rows(&next_event(&mut events).await), 500);
        handle.next_chunk(RUN, 1_000);
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::End { run: RUN }
        ));
    }

    #[tokio::test]
    async fn command_reports_rows_affected() {
        let (session, mut events, _) = connected().await;

        session.handle().execute(RUN, "fake update".into(), 1_000);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Command {
                run: RUN,
                rows_affected: Some(3)
            }
        ));
    }

    #[tokio::test]
    async fn server_error_is_reported_with_run() {
        let (session, mut events, _) = connected().await;

        session.handle().execute(RUN, "fake error".into(), 1_000);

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

        handle.execute(RUN, "fake sleep".into(), 1_000);
        handle.cancel();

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
        let (session, mut events, _) = connected().await;
        let handle = session.handle();
        handle.execute(RUN, "fake rows 5000".into(), 1_000);
        next_event(&mut events).await;
        next_event(&mut events).await;

        handle.close(RUN);
        handle.execute(RunId(2), "fake update".into(), 1_000);

        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Closed { run: RUN }
        ));
        assert!(matches!(
            next_event(&mut events).await,
            SessionEvent::Command { run: RunId(2), .. }
        ));
    }

    #[tokio::test]
    async fn dropping_busy_session_sends_cancel() {
        let (session, _events, state) = connected().await;
        session.handle().execute(RUN, "fake sleep".into(), 1_000);
        // 세션 작업이 실행을 시작할 때까지 기다린다.
        tokio::time::sleep(Duration::from_millis(100)).await;

        drop(session);

        let start = Instant::now();
        while state.cancels.load(Ordering::SeqCst) == 0 {
            assert!(start.elapsed() < Duration::from_secs(5), "취소가 가야 한다");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn connect_rejects_wrong_password_without_leaking_it() {
        let result = connect(Arc::new(FakeDriver::default()), config("wrong-7f3a")).await;

        let Err(err) = result else {
            panic!("연결이 실패해야 한다");
        };
        assert!(matches!(err, ConnectError::Rejected(_)), "{err:?}");
        assert!(!err.to_string().contains("wrong-7f3a"), "{err}");
        assert!(!format!("{err:?}").contains("wrong-7f3a"), "{err:?}");
    }
}
