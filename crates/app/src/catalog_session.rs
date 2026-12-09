//! 스키마 트리 전용 연결을 맡는 트리 작업. tokio 작업 하나가 연결을 들고, 화면과는 채널로 주고받는다.
//!
//! 에디터 연결과 따로 둔다. 에디터 연결은 실행 중인 쿼리나 다 받지 않은 결과가 빌리고 있을 수 있어서다
//! (Task #24 수행계획서 4.1절). 요청은 받은 순서대로 하나씩 처리한다.
//!
//! 화면이 요청을 거두면(불러오는 중에 노드를 접음) 줄 서 있던 요청은 빼고, 실행 중인 요청에는 서버에 취소를
//! 보낸다. 거둔 요청은 이벤트를 보내지 않는다. 취소 순서는 에디터 세션처럼 [`CancelGate`]가 맞춘다.
//! PostgreSQL 취소는 백엔드를 가리켜, 늦게 닿은 취소가 다음 조회를 멈출 수 있기 때문이다.

use std::collections::VecDeque;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use dadb_core::{ColumnMeta, Connection, QueryError, RelationInfo, SchemaInfo, Tunnel};
use tokio::sync::mpsc::{
    UnboundedReceiver, UnboundedSender, WeakUnboundedSender, unbounded_channel,
};

use crate::cancel_gate::{Begin, CancelGate};
use crate::session::RunId;
use crate::tunnel::explain_lost;

/// 불러오기 요청 하나의 번호. 늘기만 한다. 늦게 온 응답을 가려낼 때와 [`CancelGate`]의 실행 번호로 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LoadId(pub u64);

/// 무엇을 불러올지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadTarget {
    /// 스키마 목록
    Schemas,
    /// 스키마 안의 관계 목록
    Relations { schema: Arc<str> },
    /// 관계의 열 목록
    Columns {
        schema: Arc<str>,
        relation: Arc<str>,
    },
    /// 서버가 이름을 찾는 스키마(`search_path`). 자동완성이 짧은 이름으로 낼 관계를 정할 때 쓴다.
    SearchPath,
}

/// 불러온 것.
#[derive(Debug)]
pub enum Loaded {
    Schemas(Vec<SchemaInfo>),
    Relations(Vec<RelationInfo>),
    Columns(Vec<ColumnMeta>),
    /// 서버가 이름을 찾는 스키마(`search_path`). 찾는 순서다.
    SearchPath(Vec<SchemaInfo>),
}

/// 트리 작업이 화면에 보내는 결과. 거둔 요청에는 보내지 않는다.
#[derive(Debug)]
pub struct CatalogEvent {
    pub id: LoadId,
    pub result: Result<Loaded, QueryError>,
}

/// 화면이 트리 작업에 보내는 명령.
#[derive(Debug)]
enum Command {
    Load(LoadId, LoadTarget),
    Withdraw(LoadId),
}

/// 트리 연결 하나의 주인. 버리면 실행 중인 조회에 취소를 보내고 트리 작업을 끝낸다(연결이 닫힌다).
pub struct CatalogSession {
    handle: CatalogHandle,
    /// 명령 채널을 열어 두는 유일한 송신자. [`CatalogHandle`]은 약한 송신자만 든다.
    _commands: UnboundedSender<Command>,
}

impl CatalogSession {
    pub fn handle(&self) -> CatalogHandle {
        self.handle.clone()
    }
}

impl Drop for CatalogSession {
    fn drop(&mut self) {
        self.handle.gate.close();
    }
}

/// 트리 작업에 명령을 보내는 손잡이. 트리 작업이 없어졌으면 아무 일도 하지 않는다.
#[derive(Clone)]
pub struct CatalogHandle {
    commands: WeakUnboundedSender<Command>,
    gate: Arc<CancelGate>,
}

impl CatalogHandle {
    /// `target`을 불러온다. 결과는 `id`를 붙인 [`CatalogEvent`]로 온다.
    pub fn load(&self, id: LoadId, target: LoadTarget) {
        self.send(Command::Load(id, target));
    }

    /// `id` 요청을 거둔다. 줄 서 있으면 빼고, 실행 중이면 서버에 취소를 보낸다. 이벤트는 오지 않는다.
    pub fn withdraw(&self, id: LoadId) {
        self.send(Command::Withdraw(id));
    }

    fn send(&self, command: Command) {
        if let Some(commands) = self.commands.upgrade() {
            // 트리 작업이 끝났으면 보낼 곳이 없다.
            let _ = commands.send(command);
        }
    }
}

/// 트리 작업을 띄운다. tokio 런타임 안에서 부른다. `tunnel`은 이 연결의 길이고, 끊긴 까닭을 물을 때 쓴다.
pub(crate) fn start(
    connection: Box<dyn Connection>,
    cancel_wait: Duration,
    tunnel: Option<Arc<dyn Tunnel>>,
) -> (CatalogSession, UnboundedReceiver<CatalogEvent>) {
    let gate = CancelGate::new(connection.cancel_handle());
    let (commands, command_rx) = unbounded_channel();
    let (event_tx, events) = unbounded_channel();
    tokio::spawn(run(
        connection,
        command_rx,
        event_tx,
        Arc::clone(&gate),
        cancel_wait,
        tunnel,
    ));
    let session = CatalogSession {
        handle: CatalogHandle {
            commands: commands.downgrade(),
            gate,
        },
        _commands: commands,
    };
    (session, events)
}

async fn run(
    mut connection: Box<dyn Connection>,
    mut commands: UnboundedReceiver<Command>,
    events: UnboundedSender<CatalogEvent>,
    gate: Arc<CancelGate>,
    cancel_wait: Duration,
    tunnel: Option<Arc<dyn Tunnel>>,
) {
    let mut queue: VecDeque<(LoadId, LoadTarget)> = VecDeque::new();
    let mut closed = false;
    loop {
        let (id, target) = match queue.pop_front() {
            Some(next) => next,
            None if closed => return,
            None => match commands.recv().await {
                Some(Command::Load(id, target)) => (id, target),
                // 줄에도 없고 실행 중도 아니다. 이미 끝났거나 보낸 적이 없다.
                Some(Command::Withdraw(_)) => continue,
                None => return,
            },
        };
        match gate.begin(RunId(id.0), cancel_wait).await {
            Begin::Go => {}
            Begin::Cancelled => continue,
            Begin::Closed => return,
        }
        let mut withdrawn = false;
        let result = {
            let mut call = pin!(fetch(&mut *connection, &target));
            loop {
                tokio::select! {
                    biased;
                    result = &mut call => break result,
                    command = commands.recv(), if !closed => match command {
                        Some(Command::Load(next, target)) => queue.push_back((next, target)),
                        Some(Command::Withdraw(withdraw)) if withdraw == id => {
                            withdrawn = true;
                            gate.cancel(RunId(id.0));
                        }
                        Some(Command::Withdraw(withdraw)) => {
                            queue.retain(|(queued, _)| *queued != withdraw);
                        }
                        // 화면이 트리 연결을 버렸다. `CancelGate::close`가 이미 취소를 보냈다.
                        None => closed = true,
                    },
                }
            }
        };
        gate.end();
        if closed {
            return;
        }
        if !withdrawn {
            let result = result.map_err(|error| explain_lost(error, tunnel.as_deref()));
            // 화면이 없어졌으면 보낼 곳이 없다. 트리 작업은 명령 채널이 닫힐 때 끝난다.
            let _ = events.send(CatalogEvent { id, result });
        }
    }
}

async fn fetch(connection: &mut dyn Connection, target: &LoadTarget) -> Result<Loaded, QueryError> {
    match target {
        LoadTarget::Schemas => connection.schemas().await.map(Loaded::Schemas),
        LoadTarget::Relations { schema } => {
            connection.relations(schema).await.map(Loaded::Relations)
        }
        LoadTarget::Columns { schema, relation } => connection
            .columns(schema, relation)
            .await
            .map(Loaded::Columns),
        LoadTarget::SearchPath => connection.search_path().await.map(Loaded::SearchPath),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use dadb_core::{
        AccessMode, ConnectionConfig, Driver, NetworkTarget, Password, QueryError, Route, Target,
        TlsMode,
    };
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::{CatalogEvent, CatalogSession, LoadId, LoadTarget, Loaded, start};
    use crate::fake_driver::{FakeDriver, FakeState};

    fn config() -> ConnectionConfig {
        ConnectionConfig {
            target: Target::Network(NetworkTarget {
                host: "localhost".into(),
                port: 5432,
                user: "postgres".into(),
                password: Password::new("pw"),
                database: "postgres".into(),
                tls: TlsMode::Prefer,
                route: Route::Direct,
            }),
            access: AccessMode::ReadWrite,
            purpose: dadb_core::ConnectionPurpose::Editor,
            commit: dadb_core::CommitMode::Auto,
        }
    }

    async fn started() -> (
        CatalogSession,
        UnboundedReceiver<CatalogEvent>,
        Arc<FakeState>,
    ) {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let connection = driver.connect(&config()).await.unwrap();
        let (session, events) = start(connection, Duration::from_secs(5), None);
        (session, events, state)
    }

    async fn next(events: &mut UnboundedReceiver<CatalogEvent>) -> CatalogEvent {
        tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("5초 안에 이벤트가 와야 한다")
            .expect("트리 작업이 살아 있어야 한다")
    }

    /// `limit` 동안 이벤트가 오지 않으면 `true`.
    async fn quiet_for(events: &mut UnboundedReceiver<CatalogEvent>, limit: Duration) -> bool {
        tokio::time::timeout(limit, events.recv()).await.is_err()
    }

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

    fn calls(state: &FakeState) -> Vec<String> {
        state.catalog_calls.lock().unwrap().clone()
    }

    fn relations(schema: &str) -> LoadTarget {
        LoadTarget::Relations {
            schema: schema.into(),
        }
    }

    #[tokio::test]
    async fn loads_in_request_order() {
        let (session, mut events, state) = started().await;
        let handle = session.handle();

        handle.load(LoadId(1), LoadTarget::Schemas);
        handle.load(LoadId(2), relations("public"));
        handle.load(
            LoadId(3),
            LoadTarget::Columns {
                schema: "public".into(),
                relation: "users".into(),
            },
        );

        let first = next(&mut events).await;
        let second = next(&mut events).await;
        let third = next(&mut events).await;
        assert_eq!(first.id, LoadId(1));
        assert!(matches!(&first.result, Ok(Loaded::Schemas(s)) if s.len() == 2));
        assert_eq!(second.id, LoadId(2));
        assert!(matches!(&second.result, Ok(Loaded::Relations(r)) if r.len() == 3));
        assert_eq!(third.id, LoadId(3));
        assert!(matches!(&third.result, Ok(Loaded::Columns(c)) if c.len() == 3));
        assert_eq!(
            calls(&state),
            ["schemas", "relations:public", "columns:public.users"]
        );
    }

    #[tokio::test]
    async fn withdrawing_queued_load_skips_it() {
        let (session, mut events, state) = started().await;
        *state.catalog_delay.lock().unwrap() = Duration::from_millis(100);
        let handle = session.handle();

        handle.load(LoadId(1), LoadTarget::Schemas);
        handle.load(LoadId(2), relations("public"));
        handle.withdraw(LoadId(2));

        assert_eq!(next(&mut events).await.id, LoadId(1));
        assert!(quiet_for(&mut events, Duration::from_millis(300)).await);
        assert_eq!(calls(&state), ["schemas"]);
    }

    #[tokio::test]
    async fn withdrawing_running_load_cancels_it() {
        let (session, mut events, state) = started().await;
        *state.catalog_delay.lock().unwrap() = Duration::MAX;
        let handle = session.handle();
        handle.load(LoadId(1), LoadTarget::Schemas);
        wait_for(|| calls(&state).len() == 1).await;

        handle.withdraw(LoadId(1));
        wait_for(|| state.catalog_cancels.load(Ordering::SeqCst) == 1).await;
        *state.catalog_delay.lock().unwrap() = Duration::ZERO;
        handle.load(LoadId(2), LoadTarget::Schemas);

        let event = next(&mut events).await;
        assert_eq!(event.id, LoadId(2));
        assert!(event.result.is_ok(), "{:?}", event.result);
        assert_eq!(state.catalog_cancels.load(Ordering::SeqCst), 1);
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
        let log = state.log.lock().unwrap().clone();
        let cancel_end = log.iter().position(|e| e == "cancel-end").unwrap();
        let second_call = log.iter().rposition(|e| e == "catalog:schemas").unwrap();
        assert!(cancel_end < second_call, "{log:?}");
    }

    #[tokio::test]
    async fn dropping_catalog_session_cancels_running_load() {
        let (session, _events, state) = started().await;
        *state.catalog_delay.lock().unwrap() = Duration::MAX;
        session.handle().load(LoadId(1), LoadTarget::Schemas);
        wait_for(|| calls(&state).len() == 1).await;

        drop(session);

        wait_for(|| state.catalog_cancels.load(Ordering::SeqCst) == 1).await;
    }

    #[tokio::test]
    async fn lost_connection_is_reported() {
        let (session, mut events, _state) = started().await;

        session.handle().load(LoadId(1), relations("gone"));

        let event = next(&mut events).await;
        assert!(
            matches!(event.result, Err(QueryError::ConnectionLost(_))),
            "{:?}",
            event.result
        );
    }

    #[tokio::test]
    async fn loads_search_path() {
        let (session, mut events, state) = started().await;

        session.handle().load(LoadId(1), LoadTarget::SearchPath);

        let event = next(&mut events).await;
        assert_eq!(event.id, LoadId(1));
        let Ok(Loaded::SearchPath(path)) = event.result else {
            panic!("search_path 결과여야 한다: {event:?}");
        };
        let names: Vec<&str> = path.iter().map(|schema| &*schema.name).collect();
        assert_eq!(names, ["public"]);
        assert_eq!(calls(&state), ["search_path"]);
    }
}
