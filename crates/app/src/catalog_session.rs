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

use dadb_core::{
    Activity, ChunkLimit, ColumnInfo, ColumnMeta, Connection, ConstraintKind, DatabaseInfo, Ddl,
    DdlTarget, EditTarget, Execution, FoundName, FoundRows, ImportTarget, Link, LinkedRelation,
    MaintenanceTool, NameQuery, NotEditable, ObjectDetail, ObjectGroup, ObjectInfo, ObjectScope,
    OtherDatabases, QueryError, RelationDetails, RelationInfo, RelationKind, SchemaInfo, SchemaMap,
    SchemaOutline, SessionKey, SessionStop, SessionTools, SqlDialect, StatusGraph, StatusSample,
    StopOutcome, TableDesign, Tunnel, Value, ValueSearch, columns_probe_sql, edit_relation,
    edit_target, linked_relation, relation_links, row_keys, tr,
};
use tokio::sync::mpsc::{
    UnboundedReceiver, UnboundedSender, WeakUnboundedSender, unbounded_channel,
};

use crate::cancel_gate::{Begin, CancelGate};
use crate::catalog_tree::GroupTable;
use crate::session::{RunId, close_quietly};
use crate::tunnel::explain_lost;

/// 불러오기 요청 하나의 번호. 늘기만 한다. 늦게 온 응답을 가려낼 때와 [`CancelGate`]의 실행 번호로 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LoadId(pub u64);

/// 무엇을 불러올지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadTarget {
    /// 스키마 목록
    Schemas,
    /// 서버의 다른 DB 목록(#161)
    Databases,
    /// 스키마 안의 관계 목록
    Relations { schema: Arc<str> },
    /// 관계의 열 목록
    Columns {
        schema: Arc<str>,
        relation: Arc<str>,
    },
    /// 서버가 이름을 찾는 스키마(`search_path`). 자동완성이 짧은 이름으로 낼 관계를 정할 때 쓴다.
    SearchPath,
    /// 스키마(`relation`이 `None`)나 관계 아래 묶음 하나의 객체 목록
    Objects {
        schema: Arc<str>,
        relation: Option<Arc<str>>,
        group: ObjectGroup,
    },
    /// 관계나 객체 하나의 DDL(객체 패널, #69)
    Ddl(InspectTarget),
    /// 관계 정보와 그 관계 종류의 묶음마다 객체 목록(객체 패널, #69)
    Details {
        schema: Arc<str>,
        relation: Arc<str>,
        groups: &'static [ObjectGroup],
    },
    /// 결과를 고칠 대상(셀 편집, #71). `statement`는 결과를 낸 문장, `columns`는 그 결과 열이다. 연결에는 방언을 읽는
    /// 길이 없어 요청한 쪽이 넣는다.
    EditTarget {
        statement: Arc<str>,
        columns: Arc<[ColumnInfo]>,
        dialect: SqlDialect,
    },
    /// 결과의 `col`열이 온 테이블과 외래 키로 이어진 테이블들(연결된 행 열기, #158). `columns`는 그 결과 열이다.
    Links {
        columns: Arc<[ColumnInfo]>,
        col: usize,
        dialect: SqlDialect,
    },
    /// 이름에 `text`가 든 테이블, 열, 함수를 `limit`개까지(서버에서 찾기, #168)
    Names { text: Arc<str>, limit: usize },
    /// `text`가 든 행을 그 테이블에서 찾아 센다(서버에서 찾기, #168)
    Value {
        schema: Arc<str>,
        relation: Arc<str>,
        text: Arc<str>,
        dialect: SqlDialect,
    },
    /// 결과의 전체 행 수(#160). `sql`은 한 행 한 열의 정수를 내는 글이다([`dadb_core::server_count_sql`]).
    RowCount { sql: Arc<str> },
    /// 행을 넣을 테이블의 열(#169, #170).
    ImportTarget {
        schema: Arc<str>,
        relation: Arc<str>,
        dialect: SqlDialect,
    },
    /// 화면에서 고칠 테이블의 지금 구조(#172).
    TableDesign {
        schema: Arc<str>,
        relation: Arc<str>,
    },
    /// 스키마의 테이블과 외래 키 전체(ER 다이어그램, #173).
    SchemaMap { schema: Arc<str> },
    /// 스키마나 관계 하나의 구조 전체(구조 비교, #174).
    SchemaOutline {
        schema: Arc<str>,
        relation: Option<Arc<str>>,
    },
    /// 서버의 세션과 락(#175).
    Activity,
    /// 지금의 서버 상태(#176).
    ServerStatus,
    /// 다른 세션의 쿼리를 취소하거나 세션을 끊는다(#175).
    StopSession { key: SessionKey, stop: SessionStop },
    /// 다른 DB로 옮길 테이블이나 뷰의 열(#170).
    ReadColumns {
        schema: Arc<str>,
        relation: Arc<str>,
        dialect: SqlDialect,
    },
}

/// 객체 패널이 보이는 대상(#69). 트리 노드에서 만든다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InspectTarget {
    Relation {
        schema: Arc<str>,
        name: Arc<str>,
        kind: RelationKind,
    },
    /// 스키마(`relation`이 `None`)나 관계 아래의 객체. 이름이 없는 객체(SQLite 제약)는 이름이 빈 글이다.
    Object {
        schema: Arc<str>,
        relation: Option<Arc<str>>,
        group: ObjectGroup,
        name: Arc<str>,
        /// 함수·프로시저의 인자 표기. 같은 이름으로 겹쳐 정의한 함수를 가른다.
        arguments: Option<Arc<str>>,
    },
}

impl InspectTarget {
    pub fn ddl_target(&self) -> DdlTarget<'_> {
        match self {
            Self::Relation { schema, name, kind } => DdlTarget::Relation {
                schema,
                name,
                kind: *kind,
            },
            Self::Object {
                schema,
                relation,
                group,
                name,
                arguments,
            } => DdlTarget::Object {
                scope: match relation {
                    Some(relation) => ObjectScope::Relation { schema, relation },
                    None => ObjectScope::Schema(schema),
                },
                group: *group,
                name,
                arguments: arguments.as_deref(),
            },
        }
    }
}

/// 관계 정보와 묶음마다의 객체 목록. 관계가 없으면(지워졌다) `details`가 `None`이다.
#[derive(Debug)]
pub struct DetailsLoaded {
    pub details: Option<RelationDetails>,
    pub objects: Vec<(ObjectGroup, Vec<ObjectInfo>)>,
}

/// 불러온 것.
#[derive(Debug)]
pub enum Loaded {
    Schemas(Vec<SchemaInfo>),
    Databases(Vec<DatabaseInfo>),
    Relations(Vec<RelationInfo>),
    Columns(Vec<ColumnMeta>),
    /// 서버가 이름을 찾는 스키마(`search_path`). 찾는 순서다.
    SearchPath(Vec<SchemaInfo>),
    Objects(Vec<ObjectInfo>),
    Ddl(Ddl),
    Details(Box<DetailsLoaded>),
    /// 고칠 대상이나 고칠 수 없는 까닭(#71).
    EditTarget(Result<EditTarget, NotEditable>),
    /// 외래 키로 이어진 테이블들(#158). 테이블 열에서 온 열이 아니면 `None`이다.
    Links(Option<Box<LinksLoaded>>),
    /// 찾은 이름들(#168). 보일 순서다.
    Names(Vec<FoundName>),
    /// 테이블 하나에서 찾은 행(#168). 찾아볼 열이 없으면 `None`이다.
    Value(Option<FoundRows>),
    /// 센 행 수(#160).
    RowCount(u64),
    /// 행을 넣을 테이블의 열(#169, #170). 테이블이 없으면 `None`이다.
    ImportTarget(Option<Box<ImportTarget>>),
    /// 화면에서 고칠 테이블의 지금 구조(#172). 테이블이 없으면 `None`이다.
    TableDesign(Option<Box<TableDesign>>),
    /// 스키마의 테이블과 외래 키 전체(#173).
    SchemaMap(Box<SchemaMap>),
    /// 스키마나 관계 하나의 구조 전체(#174).
    SchemaOutline(Box<SchemaOutline>),
    /// 서버의 세션과 락(#175).
    Activity(Box<Activity>),
    /// 지금의 서버 상태(#176).
    ServerStatus(StatusSample),
    /// 다른 세션을 멈추라고 한 결과(#175).
    Stopped(StopOutcome),
    /// 다른 DB로 옮길 테이블이나 뷰의 열(#170).
    ReadColumns(Arc<[ColumnInfo]>),
}

/// 결과의 셀이 온 테이블과, 그 테이블과 외래 키로 이어진 테이블들(#158).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinksLoaded {
    pub table: LinkedRelation,
    /// 고른 열이 든 외래 키가 먼저다.
    pub links: Vec<Link>,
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
    /// 부모마다의 객체 묶음. 연결을 맺을 때 드라이버에게 읽었다.
    groups: GroupTable,
    /// 서버에 다른 DB가 있을 수 있는지. 묶음과 함께 읽었다.
    other_databases: OtherDatabases,
    /// 서버의 다른 세션에 할 수 있는 일. 묶음과 함께 읽었다.
    session_tools: SessionTools,
    /// 서버 상태로 그릴 그래프. 묶음과 함께 읽었다. 없으면 비어 있다.
    status_graphs: Arc<[StatusGraph]>,
    /// 이 서버에서 되는 유지보수 작업. 묶음과 함께 읽었다.
    maintenance: Vec<MaintenanceTool>,
    /// 명령 채널을 열어 두는 유일한 송신자. [`CatalogHandle`]은 약한 송신자만 든다.
    _commands: UnboundedSender<Command>,
}

impl CatalogSession {
    pub fn handle(&self) -> CatalogHandle {
        self.handle.clone()
    }

    /// 부모마다의 객체 묶음(폴더)과 그 순서.
    pub fn groups(&self) -> GroupTable {
        self.groups
    }

    /// 서버에 이 연결로 보이지 않는 다른 DB가 있을 수 있는지(#161).
    pub fn other_databases(&self) -> OtherDatabases {
        self.other_databases
    }

    /// 서버의 다른 세션에 할 수 있는 일(#175).
    pub fn session_tools(&self) -> SessionTools {
        self.session_tools
    }

    /// 서버 상태로 그릴 그래프(#176).
    pub fn status_graphs(&self) -> &Arc<[StatusGraph]> {
        &self.status_graphs
    }

    /// 이 서버에서 되는 유지보수 작업(#177).
    pub fn maintenance(&self) -> &[MaintenanceTool] {
        &self.maintenance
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
/// 객체 묶음 표는 연결을 맺은 뒤 바뀌지 않으므로 여기서 한 번 읽는다.
pub(crate) fn start(
    connection: Box<dyn Connection>,
    cancel_wait: Duration,
    tunnel: Option<Arc<dyn Tunnel>>,
) -> (CatalogSession, UnboundedReceiver<CatalogEvent>) {
    let groups = GroupTable::read(|parent| connection.object_groups(parent))
        .with_scopes(|group| connection.name_scope(group));
    let other_databases = connection.other_databases();
    let session_tools = connection.session_tools();
    let status_graphs = connection.status_graphs().into();
    let maintenance = connection.maintenance();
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
        groups,
        other_databases,
        session_tools,
        status_graphs,
        maintenance,
        _commands: commands,
    };
    (session, events)
}

async fn run(
    mut connection: Box<dyn Connection>,
    commands: UnboundedReceiver<Command>,
    events: UnboundedSender<CatalogEvent>,
    gate: Arc<CancelGate>,
    cancel_wait: Duration,
    tunnel: Option<Arc<dyn Tunnel>>,
) {
    serve(
        &mut *connection,
        commands,
        events,
        gate,
        cancel_wait,
        tunnel,
    )
    .await;
    close_quietly(&mut *connection).await;
}

/// 트리 요청을 받아 차례로 읽는다. 명령 채널이 닫히거나 세션을 버리면 돌아온다.
async fn serve(
    connection: &mut dyn Connection,
    mut commands: UnboundedReceiver<Command>,
    events: UnboundedSender<CatalogEvent>,
    gate: Arc<CancelGate>,
    cancel_wait: Duration,
    tunnel: Option<Arc<dyn Tunnel>>,
) {
    let mut queue: VecDeque<(LoadId, LoadTarget)> = VecDeque::new();
    let mut closed = false;
    // 시작한 마지막 요청. 아래 `Begin::Cancelled`가 기대는 불변식을 확인한다.
    let mut last_begun: Option<LoadId> = None;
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
        // 불변식: 트리 저장소는 `LoadId`를 늘리기만 하며 매기고, 화면은 매긴 순서대로 보내며, 이 작업은 받은 순서대로
        // 시작한다. 그래서 시작하는 번호는 늘기만 한다. 게이트는 취소한 실행 번호까지를 모두 취소된 것으로 보므로, 이
        // 불변식이 깨지면 뒤에 보낸 요청이 앞 요청의 취소에 걸려 이벤트 없이 건너뛰어지고 트리 자리가 불러오는 중에
        // 머문다. 지금은 거둔 요청만 취소하므로 `Begin::Cancelled`는 오지 않는다.
        debug_assert!(
            last_begun.is_none_or(|last| last < id),
            "트리 요청 번호는 늘기만 해야 한다: {last_begun:?} 뒤 {id:?}"
        );
        last_begun = Some(id);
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

async fn read_activity(connection: &mut dyn Connection) -> Result<Loaded, QueryError> {
    let activity = connection.activity().await?;
    Ok(Loaded::Activity(Box::new(activity)))
}

async fn fetch(connection: &mut dyn Connection, target: &LoadTarget) -> Result<Loaded, QueryError> {
    match target {
        LoadTarget::Schemas => connection.schemas().await.map(Loaded::Schemas),
        LoadTarget::Databases => connection.databases().await.map(Loaded::Databases),
        LoadTarget::Relations { schema } => {
            connection.relations(schema).await.map(Loaded::Relations)
        }
        LoadTarget::Columns { schema, relation } => connection
            .columns(schema, relation)
            .await
            .map(Loaded::Columns),
        LoadTarget::SearchPath => connection.search_path().await.map(Loaded::SearchPath),
        LoadTarget::Objects {
            schema,
            relation,
            group,
        } => {
            let scope = match relation {
                Some(relation) => ObjectScope::Relation { schema, relation },
                None => ObjectScope::Schema(schema),
            };
            connection.objects(scope, *group).await.map(Loaded::Objects)
        }
        LoadTarget::Ddl(target) => connection.ddl(target.ddl_target()).await.map(Loaded::Ddl),
        LoadTarget::Details {
            schema,
            relation,
            groups,
        } => {
            let details = fetch_details(connection, (schema, relation), groups).await?;
            Ok(Loaded::Details(Box::new(details)))
        }
        LoadTarget::EditTarget {
            statement,
            columns,
            dialect,
        } => fetch_edit_target(connection, statement, columns, *dialect)
            .await
            .map(Loaded::EditTarget),
        LoadTarget::Links {
            columns,
            col,
            dialect,
        } => fetch_links(connection, columns, *col, *dialect)
            .await
            .map(Loaded::Links),
        LoadTarget::Names { text, limit } => {
            let query = NameQuery {
                text,
                limit: *limit,
            };
            connection.find_names(query).await.map(Loaded::Names)
        }
        LoadTarget::Value {
            schema,
            relation,
            text,
            dialect,
        } => fetch_value(connection, (schema, relation), text, *dialect)
            .await
            .map(Loaded::Value),
        LoadTarget::RowCount { sql } => fetch_count(connection, sql).await.map(Loaded::RowCount),
        LoadTarget::ImportTarget {
            schema,
            relation,
            dialect,
        } => fetch_import_target(connection, (schema, relation), *dialect)
            .await
            .map(Loaded::ImportTarget),
        LoadTarget::SchemaMap { schema } => {
            let map = connection.schema_map(schema).await?;
            Ok(Loaded::SchemaMap(Box::new(map)))
        }
        LoadTarget::SchemaOutline { schema, relation } => {
            let outline = connection
                .schema_outline(schema, relation.as_deref())
                .await?;
            Ok(Loaded::SchemaOutline(Box::new(outline)))
        }
        LoadTarget::Activity => read_activity(connection).await,
        LoadTarget::ServerStatus => connection.status_sample().await.map(Loaded::ServerStatus),
        LoadTarget::StopSession { key, stop } => connection
            .stop_session(key, *stop)
            .await
            .map(Loaded::Stopped),
        LoadTarget::TableDesign { schema, relation } => {
            let design = read_design(connection, (schema, relation)).await?;
            Ok(Loaded::TableDesign(design.map(Box::new)))
        }
        LoadTarget::ReadColumns {
            schema,
            relation,
            dialect,
        } => fetch_columns(connection, (schema, relation), *dialect)
            .await
            .map(Loaded::ReadColumns),
    }
}

/// 관계의 정보와 그 묶음들을 읽는다.
async fn fetch_details(
    connection: &mut dyn Connection,
    (schema, relation): (&str, &str),
    groups: &[ObjectGroup],
) -> Result<DetailsLoaded, QueryError> {
    let details = connection.relation_details(schema, relation).await?;
    let mut objects = Vec::with_capacity(groups.len());
    // 관계가 없으면 묶음을 읽지 않는다.
    if details.is_some() {
        for group in groups {
            let scope = ObjectScope::Relation { schema, relation };
            objects.push((*group, connection.objects(scope, *group).await?));
        }
    }
    Ok(DetailsLoaded { details, objects })
}

/// 화면에서 고칠 테이블의 지금 구조를 읽는다(#172). 테이블이 아니거나 없으면 `None`이다.
pub async fn read_design(
    connection: &mut dyn Connection,
    (schema, table): (&str, &str),
) -> Result<Option<TableDesign>, QueryError> {
    let Some(shape) = connection.table_shape(schema, table).await? else {
        return Ok(None);
    };
    let scope = ObjectScope::Relation {
        schema,
        relation: table,
    };
    let constraints = connection.objects(scope, ObjectGroup::Constraints).await?;
    let indexes = connection.objects(scope, ObjectGroup::Indexes).await?;
    Ok(Some(TableDesign::new(
        (schema, table),
        shape,
        constraints,
        indexes,
    )))
}

/// 행을 넣을 테이블의 열을 읽는다. 값 종류는 행 없는 결과의 열에서 얻는다.
async fn fetch_import_target(
    connection: &mut dyn Connection,
    (schema, relation): (&str, &str),
    dialect: SqlDialect,
) -> Result<Option<Box<ImportTarget>>, QueryError> {
    let Some(details) = connection.relation_details(schema, relation).await? else {
        return Ok(None);
    };
    let shown = fetch_columns(connection, (schema, relation), dialect).await?;
    let target = ImportTarget::new(&details, &shown, dialect);
    Ok(Some(Box::new(target)))
}

/// 관계의 행 없는 결과를 받아 그 열을 준다.
async fn fetch_columns(
    connection: &mut dyn Connection,
    (schema, relation): (&str, &str),
    dialect: SqlDialect,
) -> Result<Arc<[ColumnInfo]>, QueryError> {
    let sql = columns_probe_sql(schema, relation, dialect);
    let Execution::Rows(mut rows) = connection.execute(&sql).await? else {
        return Ok(Arc::from([]));
    };
    let columns = Arc::clone(rows.columns());
    let limit = ChunkLimit {
        rows: 1,
        bytes: 1024,
    };
    // 끝까지 읽어 다음 조회가 남은 응답을 받지 않게 한다.
    while rows.next_chunk(limit).await?.is_some() {}
    Ok(columns)
}

/// 행 수를 세는 글을 실행해 그 수를 읽는다.
async fn fetch_count(connection: &mut dyn Connection, sql: &str) -> Result<u64, QueryError> {
    let (_, counts) = fetch_counts(connection, sql).await?;
    counts.first().copied().ok_or_else(not_counts)
}

fn not_counts() -> QueryError {
    QueryError::Unexpected(
        tr!(
            "행 수가 정수로 오지 않았습니다",
            "The row count was not an integer"
        )
        .into(),
    )
}

/// `sql`의 결과 열과, 정수로 읽은 첫 행. 정수가 아닌 값이 있거나 행이 없으면 첫 행은 비어 있다.
async fn fetch_counts(
    connection: &mut dyn Connection,
    sql: &str,
) -> Result<(Arc<[ColumnInfo]>, Vec<u64>), QueryError> {
    let limit = ChunkLimit {
        rows: 2,
        bytes: 1024,
    };
    let Execution::Rows(mut rows) = connection.execute(sql).await? else {
        return Err(not_counts());
    };
    let mut counts = Vec::new();
    // 끝까지 읽어 다음 조회가 남은 응답을 받지 않게 한다.
    while let Some(chunk) = rows.next_chunk(limit).await? {
        if counts.is_empty()
            && let Some(row) = chunk.row(0)
        {
            let read = row.iter().map(|value| match value {
                Value::Int(value) => u64::try_from(*value).ok(),
                _ => None,
            });
            counts = read.collect::<Option<_>>().unwrap_or_default();
        }
    }
    Ok((Arc::clone(rows.columns()), counts))
}

/// 테이블 하나에서 `text`를 찾는다. 열을 알아낸 뒤 맞는 행을 세는 글을 보낸다(core `find_value` 모듈).
async fn fetch_value(
    connection: &mut dyn Connection,
    (schema, relation): (&str, &str),
    text: &str,
    dialect: SqlDialect,
) -> Result<Option<FoundRows>, QueryError> {
    let probe = columns_probe_sql(schema, relation, dialect);
    let (columns, _) = fetch_counts(connection, &probe).await?;
    let Some(search) = ValueSearch::new((schema, relation), &columns, text, dialect) else {
        return Ok(None);
    };
    let (_, counts) = fetch_counts(connection, &search.count_sql()).await?;
    search.found(&counts).map(Some).ok_or_else(not_counts)
}

/// 결과의 `col`열이 온 테이블의 외래 키와 그 테이블을 참조하는 외래 키를 읽는다(core `links` 모듈의 차례).
async fn fetch_links(
    connection: &mut dyn Connection,
    columns: &[ColumnInfo],
    col: usize,
    dialect: SqlDialect,
) -> Result<Option<Box<LinksLoaded>>, QueryError> {
    let origins = connection.column_origins(columns).await?;
    let Some(table) = linked_relation(&origins, col) else {
        return Ok(None);
    };
    let (schema, relation) = (&table.relation.schema, &table.relation.relation);
    let scope = ObjectScope::Relation { schema, relation };
    let mut constraints = connection.objects(scope, ObjectGroup::Constraints).await?;
    for constraint in &mut constraints {
        // SQLite는 대상 열을 적지 않은 외래 키(`REFERENCES orders`)를 그대로 준다. 대상의 기본 키를 뜻한다.
        if let ObjectDetail::Constraint {
            kind: ConstraintKind::ForeignKey(target),
            ..
        } = &mut constraint.detail
            && target.columns.is_empty()
        {
            target.columns = primary_key(connection, &target.schema, &target.relation).await?;
        }
    }
    let referencing = connection.referencing_keys(schema, relation).await?;
    let links = relation_links(&table, col, &constraints, &referencing, dialect);
    Ok(Some(Box::new(LinksLoaded { table, links })))
}

/// `relation`의 기본 키 열. 기본 키가 없으면 비어 있다.
async fn primary_key(
    connection: &mut dyn Connection,
    schema: &str,
    relation: &str,
) -> Result<Box<[Box<str>]>, QueryError> {
    let scope = ObjectScope::Relation { schema, relation };
    let constraints = connection.objects(scope, ObjectGroup::Constraints).await?;
    Ok(constraints
        .into_iter()
        .find_map(|constraint| match constraint.detail {
            ObjectDetail::Constraint {
                kind: ConstraintKind::PrimaryKey,
                columns,
            } => Some(columns),
            _ => None,
        })
        .unwrap_or_default())
}

/// 결과를 고칠 대상을 정한다(core `edit` 모듈의 차례): 출처 이름, 판별, 테이블의 열과 제약, 키, 자동 번호 키(#104).
async fn fetch_edit_target(
    connection: &mut dyn Connection,
    statement: &str,
    columns: &[ColumnInfo],
    dialect: SqlDialect,
) -> Result<Result<EditTarget, NotEditable>, QueryError> {
    let origins = connection.column_origins(columns).await?;
    let relation = match edit_relation(statement, dialect, &origins) {
        Ok(relation) => relation,
        Err(reason) => return Ok(Err(reason)),
    };
    let table = connection
        .columns(&relation.schema, &relation.relation)
        .await?;
    let scope = ObjectScope::Relation {
        schema: &relation.schema,
        relation: &relation.relation,
    };
    let constraints = connection.objects(scope, ObjectGroup::Constraints).await?;
    let keys = row_keys(&table, &constraints);
    let target = match edit_target(relation, &origins, &keys, dialect) {
        Ok(target) => target.with_fills(&table, dialect),
        Err(reason) => return Ok(Err(reason)),
    };
    // 새 행(#104)을 다시 읽을 때 키가 자동 번호 열인지 본다. 쓰는 곳은 `RETURNING`이 없는 방언뿐이다.
    // 다른 방언은 읽지 않는다: PostgreSQL의 상세 조회는 테이블 크기를 재느라 테이블 잠금을 기다려, 같은 테이블을
    // 잠근 트랜잭션(`TRUNCATE`, `ALTER TABLE`)이 열린 동안 판별이 끝나지 않는다. 읽지 못하면 자동 번호를 모르는
    // 것으로 두고(그 새 행은 다시 읽지 못한다) 고치기는 막지 않는다.
    if !EditTarget::needs_column_sources(dialect) {
        return Ok(Ok(target));
    }
    let details = connection
        .relation_details(target.schema(), target.relation())
        .await
        .ok()
        .flatten();
    Ok(Ok(match details {
        Some(details) => target.with_column_sources(&details.columns, dialect),
        None => target,
    }))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use dadb_core::{
        AccessMode, ColumnDetail, ColumnFill, ColumnKey, ColumnMeta, ColumnSource,
        ConnectionConfig, Ddl, DdlTarget, Driver, FixedOffset, GroupParent, IdentityKind,
        LoginMethod, NameScope, NetworkTarget, NotEditable, Nullability, ObjectDetail, ObjectGroup,
        ObjectInfo, ObjectScope, Password, QueryError, RelationDetails, RelationKind, Reread,
        Route, SqlDialect, Target, TlsMode,
    };
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::{CatalogEvent, CatalogSession, InspectTarget, LoadId, LoadTarget, Loaded, start};
    use crate::fake_driver::{FakeDriver, FakeState};
    use crate::fake_result::fake_item_columns;

    fn config() -> ConnectionConfig {
        ConnectionConfig {
            target: Target::Network(NetworkTarget {
                host: "localhost".into(),
                port: 5432,
                user: "postgres".into(),
                login: LoginMethod::Password,
                password: Password::new("pw"),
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

    /// 트리 연결을 버리면 연결에 끝 인사를 한 뒤 버린다(#75).
    #[tokio::test]
    async fn dropped_catalog_session_closes_connection() {
        let (session, _events, state) = started().await;
        drop(session);
        wait_for(|| state.live_connections.load(Ordering::SeqCst) == 0).await;
        assert_eq!(state.closes.load(Ordering::SeqCst), 1);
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
        state.hold_catalog_calls.store(true, Ordering::SeqCst);
        let handle = session.handle();

        handle.load(LoadId(1), LoadTarget::Schemas);
        handle.load(LoadId(2), relations("public"));
        handle.withdraw(LoadId(2));
        // 스레드가 하나인 런타임이라, 첫 조회가 답을 기다리고 있으면 트리 작업이 나머지 명령도 읽은 뒤다.
        wait_for(|| calls(&state).len() == 1).await;
        state.release_catalog_calls();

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

    /// 묶음 표는 연결을 맺을 때 읽고, 객체는 스키마·관계 자리마다 불러온다.
    #[tokio::test]
    async fn reads_groups_and_loads_objects() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        {
            let mut catalog = state.catalog.lock().unwrap();
            catalog
                .groups
                .insert(GroupParent::Schema, &[ObjectGroup::Functions]);
            catalog.set_objects(
                ObjectScope::Relation {
                    schema: "public",
                    relation: "users",
                },
                ObjectGroup::Indexes,
                vec![ObjectInfo {
                    name: Some("users_pkey".into()),
                    detail: ObjectDetail::Sequence,
                }],
            );
        }
        let connection = driver.connect(&config()).await.unwrap();
        let (session, mut events) = start(connection, Duration::from_secs(5), None);

        assert_eq!(
            session.groups().groups(GroupParent::Schema),
            [ObjectGroup::Functions]
        );
        assert_eq!(
            session
                .groups()
                .groups(GroupParent::Relation(RelationKind::Table)),
            []
        );
        session.handle().load(
            LoadId(1),
            LoadTarget::Objects {
                schema: "public".into(),
                relation: Some("users".into()),
                group: ObjectGroup::Indexes,
            },
        );
        session.handle().load(
            LoadId(2),
            LoadTarget::Objects {
                schema: "public".into(),
                relation: None,
                group: ObjectGroup::Functions,
            },
        );

        let Ok(Loaded::Objects(indexes)) = next(&mut events).await.result else {
            panic!("객체 결과여야 한다");
        };
        let Ok(Loaded::Objects(functions)) = next(&mut events).await.result else {
            panic!("객체 결과여야 한다");
        };
        assert_eq!(indexes.len(), 1);
        assert_eq!(functions, []);
        assert_eq!(
            calls(&state),
            ["objects:public.users:Indexes", "objects:public:Functions"]
        );
    }

    /// 객체 패널 요청의 가짜 카탈로그: `public.users`의 DDL과 정보, 인덱스 하나, 스키마 안의 이름인 인덱스.
    /// 넣은 관계 정보를 돌려준다.
    fn inspect_catalog(state: &FakeState) -> RelationDetails {
        let details = RelationDetails {
            columns: Vec::new(),
            estimated_rows: Some(3),
            sizes: None,
            storage: None,
            comment: None,
        };
        let mut catalog = state.catalog.lock().unwrap();
        catalog.set_ddl(
            DdlTarget::Relation {
                schema: "public",
                name: "users",
                kind: RelationKind::Table,
            },
            Ddl::Text("CREATE TABLE public.users ();".into()),
        );
        catalog
            .details
            .insert(("public".into(), "users".into()), details.clone());
        catalog
            .name_scopes
            .insert(ObjectGroup::Indexes, NameScope::Schema);
        catalog.set_objects(
            ObjectScope::Relation {
                schema: "public",
                relation: "users",
            },
            ObjectGroup::Indexes,
            vec![ObjectInfo {
                name: Some("users_pkey".into()),
                detail: ObjectDetail::Sequence,
            }],
        );
        details
    }

    /// 객체 패널 요청(#69): DDL, 관계 정보와 그 묶음의 객체. 없는 관계는 묶음을 읽지 않는다. 이름 범위는 묶음
    /// 표와 함께 연결을 맺을 때 읽는다.
    #[tokio::test]
    async fn loads_ddl_details_and_name_scopes() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let details = inspect_catalog(&state);
        let connection = driver.connect(&config()).await.unwrap();
        let (session, mut events) = start(connection, Duration::from_secs(5), None);
        assert_eq!(
            session.groups().name_scope(ObjectGroup::Indexes),
            NameScope::Schema
        );
        assert_eq!(
            session.groups().name_scope(ObjectGroup::Triggers),
            NameScope::Relation
        );
        assert_eq!(
            session.groups().name_scope(ObjectGroup::Functions),
            NameScope::Schema
        );

        let handle = session.handle();
        handle.load(
            LoadId(1),
            LoadTarget::Ddl(InspectTarget::Relation {
                schema: "public".into(),
                name: "users".into(),
                kind: RelationKind::Table,
            }),
        );
        let groups: &'static [ObjectGroup] = &[ObjectGroup::Constraints, ObjectGroup::Indexes];
        for (id, relation) in [(2, "users"), (3, "nope")] {
            handle.load(
                LoadId(id),
                LoadTarget::Details {
                    schema: "public".into(),
                    relation: relation.into(),
                    groups,
                },
            );
        }

        let Ok(Loaded::Ddl(ddl)) = next(&mut events).await.result else {
            panic!("DDL 결과여야 한다");
        };
        assert_eq!(ddl, Ddl::Text("CREATE TABLE public.users ();".into()));
        let Ok(Loaded::Details(found)) = next(&mut events).await.result else {
            panic!("관계 정보 결과여야 한다");
        };
        assert_eq!(found.details, Some(details));
        let counts: Vec<(ObjectGroup, usize)> = found
            .objects
            .iter()
            .map(|(group, objects)| (*group, objects.len()))
            .collect();
        assert_eq!(
            counts,
            [(ObjectGroup::Constraints, 0), (ObjectGroup::Indexes, 1)]
        );
        let Ok(Loaded::Details(missing)) = next(&mut events).await.result else {
            panic!("관계 정보 결과여야 한다");
        };
        assert_eq!(missing.details, None);
        assert_eq!(missing.objects.len(), 0);
        assert_eq!(
            calls(&state),
            [
                "ddl:public.users",
                "details:public.users",
                "objects:public.users:Constraints",
                "objects:public.users:Indexes",
                "details:public.nope",
            ]
        );
    }

    /// 고칠 대상(#71)은 출처 이름, 판별, 테이블의 열과 제약, 키 차례로 정한다. 요청에 든 방언을 쓴다.
    #[tokio::test]
    async fn edit_target_load_runs_origin_key_steps() {
        let (session, mut events, state) = started().await;
        state.catalog.lock().unwrap().add_fake_items();
        let edit_target = |statement: &str| LoadTarget::EditTarget {
            statement: statement.into(),
            columns: fake_item_columns(),
            dialect: SqlDialect::Postgres,
        };
        let handle = session.handle();
        handle.load(LoadId(1), edit_target("select * from fake_items limit 5"));
        handle.load(
            LoadId(2),
            edit_target("select * from fake_items a join fake_items b on true"),
        );

        let Ok(Loaded::EditTarget(Ok(target))) = next(&mut events).await.result else {
            panic!("고칠 대상이어야 한다");
        };
        assert_eq!(
            (target.schema(), target.relation(), target.key()),
            ("public", "fake_items", &[0][..])
        );
        let Ok(Loaded::EditTarget(not)) = next(&mut events).await.result else {
            panic!("판별 결과여야 한다");
        };
        assert_eq!(not, Err(NotEditable::NotOneRelation));
        // `PostgreSQL` 방언이라 상세 조회(`details:`)는 하지 않는다(#104).
        assert_eq!(
            calls(&state),
            [
                "columns:public.fake_items",
                "objects:public.fake_items:Constraints",
            ]
        );
    }

    /// 고칠 대상(#104)은 테이블 열 정보로 키가 자동 번호 열인지 적는다. `RETURNING`이 없는 방언은 주지 않은
    /// 키를 서버가 방금 매긴 번호로 다시 읽는다. 열 정보가 없으면(관계가 사라짐) 다시 읽지 못한다.
    #[tokio::test]
    async fn edit_target_marks_auto_key() {
        let (session, mut events, state) = started().await;
        let auto = |source: Option<ColumnSource>| {
            let mut catalog = state.catalog.lock().unwrap();
            catalog.add_fake_items();
            let columns = fake_item_columns()
                .iter()
                .map(|column| ColumnDetail {
                    meta: ColumnMeta {
                        name: column.name.clone(),
                        type_name: column.db_type.clone(),
                        nullability: Nullability::NotNull,
                        key: ColumnKey::Plain,
                        fill: ColumnFill::Client,
                    },
                    source: (&*column.name == "id").then(|| source.clone()).flatten(),
                    comment: None,
                })
                .collect();
            catalog.details.insert(
                ("public".into(), "fake_items".into()),
                RelationDetails {
                    columns,
                    estimated_rows: None,
                    sizes: None,
                    storage: None,
                    comment: None,
                },
            );
        };
        let handle = session.handle();

        auto(Some(ColumnSource::Identity(IdentityKind::AutoIncrement)));
        for (id, dialect, by) in [
            (1, SqlDialect::MySql, "WHERE id = LAST_INSERT_ID()"),
            (2, SqlDialect::SqlServer, "WHERE id = SCOPE_IDENTITY()"),
        ] {
            let Reread::Select(select) = reread(&handle, id, dialect, &mut events).await else {
                panic!("다시 읽어야 한다");
            };
            assert!(select.ends_with(by), "{select}");
        }

        auto(None);
        let mysql = SqlDialect::MySql;
        assert_eq!(
            reread(&handle, 3, mysql, &mut events).await,
            Reread::Unavailable
        );

        state.catalog.lock().unwrap().details.clear();
        assert_eq!(
            reread(&handle, 4, mysql, &mut events).await,
            Reread::Unavailable
        );

        // 상세 조회가 실패해도 고칠 수 있다. 자동 번호를 모르므로 다시 읽지 못한다.
        auto(Some(ColumnSource::Identity(IdentityKind::AutoIncrement)));
        state
            .fail_catalog_calls
            .lock()
            .unwrap()
            .push("details:public.fake_items".into());
        assert_eq!(
            reread(&handle, 5, mysql, &mut events).await,
            Reread::Unavailable
        );
    }

    /// 새 행을 `RETURNING`으로 읽는 방언은 상세 조회를 하지 않는다(`PostgreSQL`의 상세 조회는 테이블 잠금을 기다린다).
    #[tokio::test]
    async fn edit_target_skips_details_with_returning() {
        let (session, mut events, state) = started().await;
        state.catalog.lock().unwrap().add_fake_items();
        for (id, dialect) in [(1, SqlDialect::Postgres), (2, SqlDialect::Sqlite)] {
            session.handle().load(
                LoadId(id),
                LoadTarget::EditTarget {
                    statement: "select * from fake_items limit 5".into(),
                    columns: fake_item_columns(),
                    dialect,
                },
            );
            assert!(
                matches!(
                    next(&mut events).await.result,
                    Ok(Loaded::EditTarget(Ok(_)))
                ),
                "{dialect:?}"
            );
        }
        let calls = state.catalog_calls.lock().unwrap().clone();
        assert!(
            !calls.iter().any(|call| call.starts_with("details:")),
            "{calls:?}"
        );
    }

    /// `fake_items`의 고칠 대상을 `dialect`로 읽고, 값을 주지 않은 새 행을 어떻게 다시 읽는지 돌려준다.
    async fn reread(
        handle: &super::CatalogHandle,
        id: u64,
        dialect: SqlDialect,
        events: &mut UnboundedReceiver<CatalogEvent>,
    ) -> Reread {
        handle.load(
            LoadId(id),
            LoadTarget::EditTarget {
                statement: "select * from fake_items".into(),
                columns: fake_item_columns(),
                dialect,
            },
        );
        let Ok(Loaded::EditTarget(Ok(target))) = next(events).await.result else {
            panic!("고칠 대상이어야 한다");
        };
        target
            .insert_row_sql(&[], dialect, &FixedOffset::UTC)
            .expect("넣는 문장을 만든다")
            .reread
    }
}
