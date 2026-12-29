//! 테스트용 가짜 드라이버. core trait을 구현하므로 화면 테스트가 Docker 없이 돈다.
//!
//! SQL 문자열에 따라 정해진 동작을 한다.
//!
//! | SQL | 동작 |
//! |---|---|
//! | `fake rows N` | 가짜 결과 열(20개)로 N행 |
//! | `fake slow rows N` | `fake rows N`과 같고 묶음마다 50 ms 기다린다 |
//! | `fake held rows N` | `fake rows N`과 같고, 첫 묶음 뒤의 묶음은 테스트가 `FakeState.release`를 알릴 때까지 기다린다(요청 중인 상태를 시간과 상관없이 만든다) |
//! | `fake rows N lazy` | `fake rows N`과 같고, 실제 드라이버처럼 한도에서 멈춘 묶음 뒤에는 끝을 아직 모른다(`finished`가 다음 요청에서 `None`을 돌려준 뒤에야 참) |
//! | `fake broken rows N` | `fake rows N`과 같고, 첫 묶음 뒤의 묶음 요청은 서버 에러(SQLSTATE 22012)로 실패한다(받는 중에 난 에러) |
//! | `fake results A \| B \| …` | 문장 하나가 결과를 여럿 낸다(#76). 조각은 `rows N`(`fake rows N`과 같다, `lazy`도 된다), `done`(열 없는 문장, 건너뛴다), `wait`(`FakeState.release`나 그 연결의 취소까지 기다린다), `endless`(앞 결과를 그 연결이 취소될 때까지 쉬지 않고 되풀이한다), `error`(서버 에러 22012)다. 첫 조각은 `rows N`이다 |
//! | `select * from fake_items limit N` | `fake rows N`과 같다. 관계 하나(`fake_items`)를 읽는 꼴이라 내보내기가 테이블 이름을 추정한다(#83). 열마다 출처 `public.fake_items.<열>`이 있다(#71, 이름을 바꾼 열 설정이면 없다) |
//! | `select * from fake_items calc limit N` | 위와 같고 마지막 열(`note_ko`)만 출처가 없다(식 열, #104) |
//! | `select * from 스키마.이름` | 트리의 데이터 보기(#154)가 보내는 꼴. `fake rows N`과 같고 `N`은 `FakeState.table_rows`다. 뒤에 `where …`가 붙어도 같다(연결된 행 열기, #158) |
//! | `fake sleep` | 취소될 때까지 `execute`에서 기다린 뒤 `Cancelled` |
//! | `update fake sleep where true` | `fake sleep`과 같다. 실행 전 판별에서 쓰기 문장으로 분류된다 |
//! | `fake update` | 열 없는 결과, 영향받은 행 3 |
//! | `fake tricky` | 열 4개(`id`, `memo`, `amount`, `at`) 3행. 감싸야 하는 글자, 한글, NULL, `timestamptz`가 든다 |
//! | `fake big` | 열 4개(`big_text`, `big_json`, `big_bytes`, `small`) 1행. 값 패널 한도(#66)를 조금 넘는 한 줄 글자, 한도 안의 한 줄 JSON, 한도를 조금 넘는 바이트열, 짧은 글자 |
//! | `fake error` | 서버 에러(SQLSTATE 42601, 6번째 글자) |
//! | `fake lost` | 연결 끊김 |
//! | `fake panic` | `execute`에서 패닉한다(세션 작업이 죽는 경우) |
//! | 첫 단어가 `insert`·`update`·`delete`·`drop`·`truncate`·`alter`·`create`·`set` | 열 없는 결과, 영향받은 행 1. `FakeState.write_results`에 든 것이 있으면 앞에서부터 꺼내 그대로 낸다(#71). 읽기 전용 연결이면 서버 에러 25006 |
//! | `fake returned` | 새 행을 다시 읽는 `SELECT`(#104) 흉내. 쓰기 문장처럼 `FakeState.write_results`에서 꺼낸다. 비었으면 영향받은 행 1의 열 없는 결과다 |
//! | `select … from public.fake_items where …` | MySQL 방언이 새 행을 다시 읽는 `SELECT`(#104). `fake returned`와 같다 |
//! | 위와 같고 저장하기 전에 지금 값을 읽는 `SELECT`(#121, [`reads_current_item`]) | `id`가 그 값인 행의 읽은 열. 값은 `fake rows`와 같고 `FakeState.changed_items`·`gone_items`로 바꾸거나 없앤다. `FakeState.check_results`에 든 것이 있으면 앞에서부터 꺼내 그대로 낸다 |
//! | 첫 단어가 `begin`·`start` | 열 없는 결과. 트랜잭션 안이 된다(읽기 전용이어도) |
//! | 첫 단어가 `commit`·`rollback`·`end` | 열 없는 결과. 트랜잭션 밖이 된다. 실패 상태의 `commit`·`end`는 롤백으로 끝났다고 알린다. `FakeState.fail_commit`을 켜면 커밋은 서버 에러(23503)이고 트랜잭션은 롤백된다(PostgreSQL 지연 제약) |
//! | `savepoint …`·`release …` | 열 없는 결과. 상태는 그대로다. 트랜잭션 밖이면 서버 에러 25P01, 실패한 트랜잭션이면 25P02 |
//! | `rollback to …` | 열 없는 결과. 실패한 트랜잭션도 트랜잭션 안으로 돌아온다. 트랜잭션 밖이면 25P01. `FakeState.fail_savepoint_rollback`을 켜면 서버 에러 3B001(저장점 없음) |
//!
//! 트랜잭션 안에서 서버 에러나 취소로 끝난 문장은 PostgreSQL 서버처럼 트랜잭션을 실패 상태로 만든다.
//!
//! 앞의 `select `는 떼고 같은 규칙으로 처리한다. `select fake sleep`, `select fake rows N`은 실행 전 판별에서
//! 읽기 문장으로 분류되게 쓰는 모양이다(`fake …`는 쓰기로 분류된다). 받은 SQL은 `FakeState.executed`에
//! 모두 남긴다.
//!
//! 실행 계획(#163, `explain`)은 문장을 실행하지 않고 `FakeState.plan`의 글을 한 칸으로 낸다. 부른 일은 `FakeState.log`에
//! `explain-Estimate:{sql}`이나 `explain-Measure:{sql}`로 남고 `executed`에는 남지 않는다. 문장에 `fake sleep`,
//! `fake error`, `fake lost`가 들어 있으면 같은 이름의 문장처럼 끝난다.
//!
//! 연결: 비밀번호가 `wrong`으로 시작하면 거절(28P01), 호스트가 `unreachable`이면 닿지 못함, 호스트가
//! `tls-untrusted`이면 TLS 실패(발급 기관을 믿을 수 없음). 모드가 `Disable`이면 평문, 아니면 TLS로
//! 연결한 것으로 본다. `FakeState.connection_limit`를 두면 맺는 중인 연결까지 세어 넘는 연결을 거절하고(53300),
//! `hold_catalog_connect`를 켜면 트리 연결이 `connect_release`를 받을 때까지 기다린다.
//! 길이 터널이면 실제 드라이버처럼 그 터널의 본 연결을 하나 연다. 터널을 열지 않은 설정(`Route::Unopened`)은
//! 거절한다.
//! [`FakeDriver::with_form`]으로 이름과 모양을 바꿀 수 있다. 파일 모양이면 경로만 받아 `Transport::Local`로
//! 연결하고, 모양이 다른 연결 설정은 `UnsupportedTarget`으로 거절한다.
//!
//! 메타데이터 조회는 `FakeState.catalog`(기본값 [`FakeCatalog::default`])를 돌려준다. 스키마 `broken`의
//! 관계·객체 조회는 서버 에러(42501), `gone`은 연결 끊김이다. 조회마다 `FakeState.catalog_delay`만큼 기다리고,
//! `Duration::MAX`면 그 연결이 취소될 때까지 기다린 뒤 `Cancelled`다. `hold_catalog_calls`를 켜면 조회가
//! [`FakeState::release_catalog_calls`]를 받을 때까지 답하지 않는다(응답이 오는 때를 시간과 상관없이 정한다).
//!
//! 결과 스트림은 기본으로 취소에 멈추지 않는다. `FakeState.stop_streams_on_cancel`을 켜면 열린 뒤 온 취소 요청에
//! 다음 묶음 요청에서 `Cancelled`로 끝난다. `fake held rows`가 붙잡은 묶음도 그 취소가 서버에 닿으면 깨어
//! `Cancelled`로 끝난다(실제 드라이버의 기다리던 요청처럼).
//!
//! `fake slow rows`는 시간에 기댄다. 결과를 끝까지 받지 않은 동안을 확인하는 테스트에는 `fake held rows`를 쓴다.
//! 바쁜 CI에서는 `run_until_parked`가 묶음을 계속 주고받아 몇십 초짜리 결과도 끝까지 받는다(#102).
//!
//! 연결은 처음 받은 호출로 역할을 정한다. `execute`면 에디터, 메타데이터 조회면 트리다. 트리 연결의 취소는
//! `catalog_cancels`에, 그 밖은 `cancels`에 센다. `fake sleep`을 깨우는 신호는 연결마다 따로라서 트리
//! 연결의 취소가 에디터의 `fake sleep`을 깨우지 않는다. `hold_cancels`를 켜면 취소 요청은 센 뒤
//! [`FakeState::release_cancels`]를 받을 때까지 서버에 닿지 않는다.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use dadb_core::{
    AccessMode, Activity, BackupTools, CancelError, CancelHandle, ChunkLimit, ColumnFill,
    ColumnInfo, ColumnKey, ColumnKind, ColumnMeta, CommandOutcome, CommitMode, ConnectError,
    Connection, ConnectionConfig, ConstraintKind, CreateFileError, DatabaseInfo, DatabaseWatch,
    Date, Ddl, DdlTarget, Driver, Execution, FoundKind, FoundName, GroupLevel, GroupParent,
    HostForm, LoginMethod, MaintenanceTool, MessageLog, NameQuery, NameScope, NetworkDefaults,
    Nullability, ObjectDetail, ObjectGroup, ObjectInfo, ObjectScope, OtherDatabases, PlanMode,
    ProductVersion, QueryError, ReferencingKey, RelationDetails, RelationInfo, RelationKind,
    ResultChunk, ResultStream, Route, SchemaInfo, SchemaMap, SchemaOutline, ServerError,
    ServerMessage, SessionKey, SessionStop, SessionTools, SqlDialect, SshFailure, StatusGraph,
    StatusSample, StopOutcome, TableLink, TableShape, Target, TargetForm, Time, TimestampTz,
    TlsFailure, TlsMode, TransactionStatus, TransactionWatch, Transport, VIEW_LIMITS, Value,
    begins_implicitly, rank_names,
};
use tokio::sync::Notify;

/// 가짜 카탈로그. 테스트가 바꿔 넣는다. 목록은 넣은 순서 그대로 돌려준다(이름순으로 넣는다).
#[derive(Debug, Clone)]
pub struct FakeCatalog {
    pub schemas: Vec<SchemaInfo>,
    /// 스키마 이름 → 관계들
    pub relations: HashMap<String, Vec<RelationInfo>>,
    /// (스키마, 관계) → 열들
    pub columns: HashMap<(String, String), Vec<ColumnMeta>>,
    /// `search_path` 조회의 결과
    pub search_path: Vec<SchemaInfo>,
    /// 부모 → 그 아래 객체 묶음(`object_groups`). 없는 부모는 묶음이 없다.
    pub groups: HashMap<GroupParent, &'static [ObjectGroup]>,
    /// (스키마, 관계(스키마 묶음이면 `None`), 묶음) → 객체들
    pub objects: HashMap<(String, Option<String>, ObjectGroup), Vec<ObjectInfo>>,
    /// DDL 대상의 열쇠([`ddl_key`]) → DDL. 없는 대상은 [`Ddl::Missing`]이다.
    pub ddl: HashMap<String, Ddl>,
    /// (스키마, 관계) → 관계 정보. 없는 관계는 `None`이다.
    pub details: HashMap<(String, String), RelationDetails>,
    /// (스키마, 관계) → 그 관계를 참조하는 외래 키들(#158).
    pub referencing: HashMap<(String, String), Vec<ReferencingKey>>,
    /// `스키마.관계` → 값 찾기(#168)가 세는 수: 맞는 행 수와 찾아본 열마다의 행 수. 넣지 않은 관계에는 맞는 행이 없다.
    pub value_counts: HashMap<String, Vec<i64>>,
    /// `스키마.관계` → 다른 연결로 복사(#170)가 읽는 행. 값은 `details`의 열 순서다.
    pub rows: HashMap<String, Vec<Vec<Value>>>,
    /// 스키마 → 구조 비교(#174)가 읽는 구조.
    pub outlines: HashMap<String, SchemaOutline>,
    /// 서버의 세션과 락(#175).
    pub activity: Activity,
    /// 다른 세션을 멈추라고 했을 때의 답(#175).
    pub stop_outcome: StopOutcome,
    /// 서버 상태로 그릴 그래프(#176). 비어 있으면 메뉴가 없다.
    pub status_graphs: Vec<StatusGraph>,
    /// 앞에서부터 꺼내 줄 표본. 마지막 것은 남아 되풀이한다.
    pub status_samples: VecDeque<StatusSample>,
    /// 유지보수 작업(#177). 비어 있으면 메뉴가 없다.
    pub maintenance: Vec<MaintenanceTool>,
    /// 묶음 → 이름 범위. 넣지 않은 묶음은 높이를 따른다(스키마 아래면 스키마, 관계 아래면 관계).
    pub name_scopes: HashMap<ObjectGroup, NameScope>,
}

impl FakeCatalog {
    /// 스키마 이름들로 만든다. 관계와 열은 비어 있고 `search_path`는 `public` 하나다.
    pub fn with_schemas(names: &[&str]) -> Self {
        Self {
            schemas: names
                .iter()
                .map(|name| SchemaInfo {
                    name: (*name).into(),
                })
                .collect(),
            relations: HashMap::new(),
            columns: HashMap::new(),
            search_path: vec![SchemaInfo {
                name: "public".into(),
            }],
            groups: HashMap::new(),
            objects: HashMap::new(),
            ddl: HashMap::new(),
            details: HashMap::new(),
            referencing: HashMap::new(),
            name_scopes: HashMap::new(),
            value_counts: HashMap::new(),
            rows: HashMap::new(),
            outlines: HashMap::new(),
            activity: Activity::default(),
            stop_outcome: StopOutcome::Sent,
            status_graphs: Vec::new(),
            status_samples: VecDeque::new(),
            maintenance: Vec::new(),
        }
    }

    /// 이름에 `text`가 든 관계, 열, 함수.
    fn names_with(&self, text: &str) -> Vec<FoundName> {
        let lower = text.to_lowercase();
        let matches = |name: &str| name.to_lowercase().contains(&lower);
        let kind_of = |schema: &str, relation: &str| {
            self.relations
                .get(schema)?
                .iter()
                .find(|info| &*info.name == relation)
                .map(|info| info.kind)
        };
        let relations = self.relations.iter().flat_map(|(schema, relations)| {
            relations.iter().map(|relation| FoundName {
                schema: schema.as_str().into(),
                name: relation.name.clone(),
                kind: FoundKind::Relation(relation.kind),
            })
        });
        let columns = self
            .columns
            .iter()
            .flat_map(|((schema, relation), columns)| {
                let relation_kind = kind_of(schema, relation).unwrap_or(RelationKind::Table);
                columns.iter().map(move |column| FoundName {
                    schema: schema.as_str().into(),
                    name: column.name.clone(),
                    kind: FoundKind::Column {
                        relation: relation.as_str().into(),
                        relation_kind,
                        type_name: column.type_name.clone(),
                    },
                })
            });
        let routines = self.objects.iter().flat_map(|((schema, _, _), objects)| {
            objects.iter().filter_map(|object| {
                let ObjectDetail::Routine { kind, arguments } = &object.detail else {
                    return None;
                };
                Some(FoundName {
                    schema: schema.as_str().into(),
                    name: object.name.clone()?,
                    kind: FoundKind::Routine {
                        kind: *kind,
                        arguments: Some(arguments.clone()),
                    },
                })
            })
        });
        relations
            .chain(columns)
            .chain(routines)
            .filter(|found| matches(&found.name))
            .collect()
    }

    /// `target`의 DDL을 넣는다.
    pub fn set_ddl(&mut self, target: DdlTarget<'_>, ddl: Ddl) {
        self.ddl.insert(ddl_key(target), ddl);
    }

    /// `scope` 안의 `group` 객체들을 넣는다. 묶음 표(`groups`)는 따로 넣는다.
    pub fn set_objects(
        &mut self,
        scope: ObjectScope<'_>,
        group: ObjectGroup,
        objects: Vec<ObjectInfo>,
    ) {
        self.objects.insert(scope_key(scope, group), objects);
    }

    /// `schema` 안의 관계들을 넣는다.
    pub fn set_relations(&mut self, schema: &str, relations: &[(&str, RelationKind)]) {
        self.relations.insert(
            schema.to_owned(),
            relations
                .iter()
                .map(|(name, kind)| RelationInfo {
                    name: (*name).into(),
                    kind: *kind,
                })
                .collect(),
        );
    }

    /// `schema.relation`의 열들을 넣는다.
    pub fn set_columns(
        &mut self,
        schema: &str,
        relation: &str,
        columns: &[(&str, &str, Nullability, ColumnKey)],
    ) {
        self.columns.insert(
            (schema.to_owned(), relation.to_owned()),
            columns
                .iter()
                .map(|(name, type_name, nullability, key)| ColumnMeta {
                    name: (*name).into(),
                    type_name: (*type_name).into(),
                    nullability: *nullability,
                    key: *key,
                    fill: ColumnFill::Client,
                })
                .collect(),
        );
    }

    /// `public.fake_items`의 열을 넣는다(#71 고칠 대상 판별). `select * from fake_items …`의 열과 같고 `id`가 기본 키다.
    pub fn add_fake_items(&mut self) {
        let columns = fake_columns();
        let columns: Vec<_> = columns
            .iter()
            .map(|column| {
                let (nullability, key) = if &*column.name == "id" {
                    (Nullability::NotNull, ColumnKey::Primary)
                } else {
                    (Nullability::Nullable, ColumnKey::Plain)
                };
                (&*column.name, &*column.db_type, nullability, key)
            })
            .collect();
        self.set_columns("public", "fake_items", &columns);
    }
}

/// `FakeCatalog.ddl`의 열쇠이자 부른 기록의 글: 관계는 `스키마.이름`, 객체는 `자리:묶음:이름`이고 함수는
/// `이름(인자)`다.
fn ddl_key(target: DdlTarget<'_>) -> String {
    match target {
        DdlTarget::Relation { schema, name, .. } => format!("{schema}.{name}"),
        DdlTarget::Object {
            scope,
            group,
            name,
            arguments,
        } => {
            let place = match scope {
                ObjectScope::Schema(schema) => schema.to_owned(),
                ObjectScope::Relation { schema, relation } => format!("{schema}.{relation}"),
            };
            match arguments {
                Some(arguments) => format!("{place}:{group:?}:{name}({arguments})"),
                None => format!("{place}:{group:?}:{name}"),
            }
        }
    }
}

/// 스키마 이름으로 정한 실패: `broken`은 권한 에러, `gone`은 연결 끊김이다.
fn failing_schema(schema: &str) -> Option<QueryError> {
    match schema {
        "broken" => Some(QueryError::Server(server_error(
            "42501",
            "permission denied for schema broken",
            None,
        ))),
        "gone" => Some(QueryError::ConnectionLost("fake catalog lost".into())),
        _ => None,
    }
}

/// `FakeCatalog.objects`의 열쇠.
fn scope_key(scope: ObjectScope<'_>, group: ObjectGroup) -> (String, Option<String>, ObjectGroup) {
    match scope {
        ObjectScope::Schema(schema) => (schema.to_owned(), None, group),
        ObjectScope::Relation { schema, relation } => {
            (schema.to_owned(), Some(relation.to_owned()), group)
        }
    }
}

impl Default for FakeCatalog {
    /// 스키마 `audit`(관계 `log` 파티션 테이블), `public`(관계 `active_users` 뷰, `orders`·`users`
    /// 테이블). `users`의 열은 `id int8` PK, `email text` NOT NULL, `note text`. 객체 묶음은 없다.
    fn default() -> Self {
        let mut catalog = Self::with_schemas(&["audit", "public"]);
        catalog.set_relations("audit", &[("log", RelationKind::PartitionedTable)]);
        catalog.set_relations(
            "public",
            &[
                ("active_users", RelationKind::View),
                ("orders", RelationKind::Table),
                ("users", RelationKind::Table),
            ],
        );
        catalog.set_columns(
            "public",
            "users",
            &[
                ("id", "int8", Nullability::NotNull, ColumnKey::Primary),
                ("email", "text", Nullability::NotNull, ColumnKey::Plain),
                ("note", "text", Nullability::Nullable, ColumnKey::Plain),
            ],
        );
        catalog
    }
}

use crate::backup::fake_tool::FakeTools;
use crate::fake_result::{
    calc_item_columns, fake_chunk, fake_chunk_descending, fake_columns, fake_item_columns,
    renamed_fake_columns,
};

/// 테스트가 들여다보는 가짜 드라이버의 기록.
#[derive(Default)]
pub struct FakeState {
    /// 백업 도구(#171). [`FakeState::has_tools`]를 켜야 드라이버가 내놓는다.
    pub tools: FakeTools,
    pub has_tools: AtomicBool,
    /// 연결한 서버의 버전.
    pub server_version: Mutex<Option<ProductVersion>>,
    /// 연결을 시도한 횟수.
    pub connects: AtomicUsize,
    /// 취소를 요청받은 횟수.
    pub cancels: AtomicUsize,
    /// 마지막 연결 시도의 TLS 모드.
    pub last_tls: Mutex<Option<TlsMode>>,
    /// 마지막 연결 시도의 접근 방식.
    pub last_access: Mutex<Option<AccessMode>>,
    /// 트리의 데이터 보기가 보내는 `select * from 스키마.이름`이 내는 행 수(#154).
    pub table_rows: AtomicUsize,
    /// 문장이 시작하자마자 서버가 보낼 메시지(#155): 문장의 앞 글자와 메시지들. [`FakeState::say`]로 넣는다.
    messages: Mutex<Vec<(String, Vec<String>)>>,
    /// 다음에 끝나는 문장이 남길 경고(#155). MySQL 드라이버처럼 문장이 끝난 뒤 물어야 온다.
    pub warnings: Mutex<Vec<String>>,
    /// `explain`이 낼 글(#163). 비었으면 [`FAKE_PLAN`]이다.
    pub plan: Mutex<String>,
    /// `execute`가 받은 SQL. 받은 그대로다.
    pub executed: Mutex<Vec<String>>,
    /// 부른 순서: `execute:{sql}`, `reset`, `cancel-start`, `cancel-end`.
    pub log: Mutex<Vec<String>>,
    /// 취소 요청이 서버에 닿기까지 걸리는 시간. `Duration::MAX`면 닿지 않는다.
    pub cancel_delay: Mutex<Duration>,
    /// 켜면 취소 요청이 [`FakeState::release_cancels`]를 받을 때까지 서버에 닿지 않는다. 받은 것은 바로 센다.
    pub hold_cancels: AtomicBool,
    /// 드라이버 능력 "트랜잭션 안의 문장을 취소해도 트랜잭션이 남는다"(#63). 문장을 가리지 않는다.
    pub cancel_keeps_transaction: AtomicBool,
    /// 켜면 트랜잭션 안의 문장을 취소했을 때 SQLite 엔진처럼 트랜잭션 전체를 되돌린다(28-1). 끄면 PostgreSQL 서버처럼
    /// 실패한 트랜잭션이 된다.
    pub cancel_rolls_back: AtomicBool,
    /// 켜면 취소 요청이 서버에 닿지 못하고 바로 `CancelError::Unreachable`로 끝난다(#75, 22-14).
    pub cancel_fails: AtomicBool,
    /// 켜면 `fake rows` 꼴 결과가 SQLite 미리 읽기처럼 남은 행을 모두 받아 두었다고 알린다(28-8).
    pub fully_read_streams: AtomicBool,
    cancel_release: Notify,
    /// 결과 스트림이 읽은 행 수(받아서 버린 행 포함).
    pub read_rows: AtomicUsize,
    /// 켜면 결과 스트림이 열린 뒤 취소 요청이 오면, 다음 묶음 요청에서 실제 드라이버처럼 `Cancelled`로 끝난다.
    /// `fake held rows`가 붙잡은 묶음은 취소가 서버에 닿을 때 끝난다. 끄면(기본) 취소에 멈추지 않는다.
    pub stop_streams_on_cancel: AtomicBool,
    /// 켜면 서버에서 정렬·필터(#82, #159)가 감싼 글을 위치(1글자)가 있는 문법 에러로 거절한다.
    pub refuse_server_view: AtomicBool,
    /// 드라이버의 SQL 방언(#83 고정 탭의 방언). 연결하기 전에 정한다. 정하지 않으면 `PostgreSQL`이다.
    pub dialect: OnceLock<SqlDialect>,
    /// 켜면 `fake rows` 결과의 첫 열 이름이 `renamed_id`다(#83 다시 실행해 내보낼 때 테이블이 바뀐 경우).
    pub rename_columns: AtomicBool,
    /// 결과 스트림의 `next_chunk`를 부른 횟수(묶음을 요청한 횟수).
    pub chunk_requests: AtomicUsize,
    /// `fake held rows`가 붙잡은 묶음 하나를 내보낸다(`notify_one`).
    pub release: Notify,
    /// 켜면 모든 `fake rows` 꼴 결과가 `fake held rows`처럼 첫 묶음 뒤의 묶음을 붙잡는다(#104: 고칠 수 있는
    /// `fake_items` 결과의 다음 묶음을 요청해 둔 동안).
    pub hold_later_chunks: AtomicBool,
    /// 메타데이터 조회가 돌려줄 카탈로그.
    pub catalog: Mutex<FakeCatalog>,
    /// 부른 메타데이터 조회: `schemas`, `relations:{schema}`, `columns:{schema}.{relation}`.
    pub catalog_calls: Mutex<Vec<String>>,
    /// 메타데이터 조회마다 기다리는 시간. `Duration::MAX`면 그 연결이 취소될 때까지 기다린다.
    pub catalog_delay: Mutex<Duration>,
    /// 트리 역할 연결이 받은 취소 횟수.
    pub catalog_cancels: AtomicUsize,
    /// 켜면 `connects`를 늘리기 전 값이 홀수인 연결 시도(`session::open`의 둘째, 곧 트리 연결)를 연결 수
    /// 초과(53300)로 거절한다. `open`이 에디터 연결부터 맺으므로 순서가 정해진다.
    pub refuse_catalog: AtomicBool,
    /// 연결 시도마다의 접근 방식.
    pub connect_accesses: Mutex<Vec<AccessMode>>,
    /// 네트워크 연결 시도마다의 DB 이름(#161).
    pub connect_databases: Mutex<Vec<String>>,
    /// 서버의 DB들(#161). 넣으면 `PostgreSQL` 서버처럼 연결마다 DB 하나만 보는 서버다. 지금 DB의 이름을 알려 주고, 다른 DB의
    /// 목록을 주고, SQL Server처럼 `use {이름}`으로 바꾼다. 연결하기 전에 넣는다.
    pub databases: Mutex<Vec<String>>,
    /// 서버의 연결 수 한도. 넘으면 53300으로 거절한다. `PostgreSQL`이 역할 한도를 셀 때처럼 맺는 중인 연결도
    /// 센다. 그래서 둘을 동시에 맺으면 먼저 시작한 쪽도 거절될 수 있다.
    pub connection_limit: Mutex<Option<usize>>,
    /// 맺는 중이거나 열린 연결 수. 연결을 버리면 준다.
    pub live_connections: AtomicUsize,
    /// 켜면 둘째 연결 시도(`session::open`의 트리 연결)가 `connect_release`를 받을 때까지 기다린다.
    pub hold_catalog_connect: AtomicBool,
    /// 켜면 모든 연결 시도가 `connect_release`를 받을 때까지 기다린다(#85 연결 테스트를 버리는 경우).
    pub hold_connects: AtomicBool,
    /// 마지막 네트워크 연결 시도가 받은 비밀번호(#85 연결 테스트). 가짜 드라이버만 남긴다.
    pub last_password: Mutex<Option<String>>,
    /// 마지막 네트워크 연결 시도가 받은 클라이언트 인증서(#182): 인증서 경로, 키 경로, 키 암호. 가짜 드라이버만 남긴다.
    pub last_client_cert: Mutex<Option<[String; 3]>>,
    /// 맺기를 마친 네트워크 연결 수(닫은 것 포함). 연결 시도를 도중에 버리면 늘지 않는다.
    pub opened: AtomicUsize,
    /// 끝 인사(`Connection::close`)를 받은 연결 수(#75).
    pub closes: AtomicUsize,
    /// 켜면 끝 인사가 돌아오지 않는다(답하지 않는 서버).
    pub hang_close: AtomicBool,
    pub connect_release: Notify,
    /// 켜면 메타데이터 조회가 모두 연결 끊김(`ConnectionLost`)이다. 트리 연결이 서버에서 끊긴 것을 흉내 낸다.
    pub lose_catalog: AtomicBool,
    /// 켜면 메타데이터 조회가 [`FakeState::release_catalog_calls`]를 받을 때까지 답하지 않는다. 부른 것은
    /// 바로 남긴다.
    pub hold_catalog_calls: AtomicBool,
    /// 이 조회(`catalog_calls`와 같은 이름)만 [`FakeState::release_catalog_calls`]를 받을 때까지 답하지 않는다.
    pub held_catalog_calls: Mutex<Vec<String>>,
    /// 이 조회(`catalog_calls`와 같은 이름)는 서버 에러로 실패한다. 연결은 그대로다(그 자리만 실패).
    pub fail_catalog_calls: Mutex<Vec<String>>,
    /// 이 조회는 취소할 때까지 끝나지 않는다.
    pub stuck_catalog_calls: Mutex<Vec<String>>,
    catalog_release: Notify,
    /// 쓰기 문장마다 앞에서부터 꺼내 쓸 결과(#71). 비면 영향받은 행 1이다.
    pub write_results: Mutex<VecDeque<FakeWrite>>,
    /// 이 글이 든 `INSERT`는 고유 키 오류(23505)로 실패하고, 트랜잭션은 함께 든 상태가 된다(#169). `PostgreSQL`은
    /// `Failed`, 트랜잭션까지 버리는 `SQL Server` 오류는 `Idle`이다.
    pub refused_insert: Mutex<Option<(String, TransactionStatus)>>,
    /// 지금 값을 읽는 문장마다(#121) 앞에서부터 꺼내 쓸 결과. 비면 `changed_items`와 `gone_items`로 만든다.
    pub check_results: Mutex<VecDeque<FakeWrite>>,
    /// 다른 세션이 바꾼 `fake_items`의 칸(#121): (`id`, 열) → 지금 값.
    pub changed_items: Mutex<BTreeMap<(i64, String), Value>>,
    /// 다른 세션이 지운 `fake_items`의 `id`(#121).
    pub gone_items: Mutex<BTreeSet<i64>>,
    /// 켜면 트랜잭션 안의 커밋이 서버 에러(23503)로 실패하고 트랜잭션은 롤백된다(PostgreSQL 지연 제약, #71).
    pub fail_commit: AtomicBool,
    /// 켜면 커밋 문장이 성공해도 트랜잭션이 남는다(SQL Server에서 겹쳐 연 트랜잭션).
    pub commit_leaves_open: AtomicBool,
    /// 켜면 `rollback to`가 서버 에러(3B001)로 실패한다. MySQL 교착 상태처럼 서버가 트랜잭션 전체를 되돌려 저장점이 없는
    /// 경우다(#71).
    pub fail_savepoint_rollback: AtomicBool,
    /// 켜면 `savepoint`가 취소(57014)로 실패하고 트랜잭션이 실패 상태가 된다. `PostgreSQL`에서 저장점을 여는 문장이
    /// 취소된 경우다(#71 최종 검토).
    pub fail_savepoint_open: AtomicBool,
}

/// 쓰기 문장 하나의 가짜 결과(#71).
#[derive(Debug)]
pub enum FakeWrite {
    /// 영향받은 행 수.
    Rows(Option<u64>),
    /// 이 에러로 실패한다.
    Fail(QueryError),
    /// 취소될 때까지 기다린 뒤 `Cancelled`다(행 잠금을 기다리는 문장).
    Wait,
    /// `FakeState.release`를 받을 때까지 기다린 뒤 이 영향받은 행 수로 끝난다. 취소에는 깨지 않는다(취소가 늦게 닿아 문장이
    /// 끝까지 실행된 경우).
    Held(Option<u64>),
    /// 이 행들을 열 있는 결과로 돌려준다(`INSERT … RETURNING`, 다시 읽는 `SELECT`, #104). 행마다 값 수가 같다.
    Returned(Vec<Vec<Value>>),
    /// `Returned`처럼 이 행들을 낸 뒤, 다음 묶음 요청에서 취소될 때까지 기다리고 `Cancelled`다(행을 받는 동안의 취소).
    ReturnedThenWait(Vec<Vec<Value>>),
}

/// 서버 에러(테스트가 `FakeWrite::Fail`에 넣는다).
pub fn fake_server_error(sqlstate: &str, message: &str) -> QueryError {
    QueryError::Server(server_error(sqlstate, message, None))
}

/// 연결 역할. 처음 받은 호출로 정한다.
const ROLE_UNKNOWN: u8 = 0;
const ROLE_EDITOR: u8 = 1;
const ROLE_CATALOG: u8 = 2;

/// 연결 하나와 그 취소 핸들이 함께 드는 것.
#[derive(Default)]
struct ConnState {
    /// `ROLE_*`
    role: AtomicU8,
    /// `fake sleep`과 취소될 때까지 기다리는 조회를 깨운다. 취소가 먼저 와도 잃지 않게 `notify_one`으로
    /// 남긴다. 남은 깨우기는 다음 문장 전의 `reset`이 버린다. 실제 서버도 쉬는 연결에 닿은 취소는 버린다(22-7).
    wake: Notify,
}

impl ConnState {
    /// 역할이 아직 없으면 `role`로 정한다.
    fn claim(&self, role: u8) {
        let _ = self
            .role
            .compare_exchange(ROLE_UNKNOWN, role, Ordering::SeqCst, Ordering::SeqCst);
    }
}

pub struct FakeDriver {
    pub state: Arc<FakeState>,
    id: &'static str,
    name: &'static str,
    form: TargetForm,
}

impl Default for FakeDriver {
    /// id `fake`, 이름 `가짜 DB`, 네트워크 모양(5432, `postgres`, `postgres`).
    fn default() -> Self {
        Self::with_form(
            "fake",
            "가짜 DB",
            TargetForm::Network(NetworkDefaults {
                port: 5432,
                user: "postgres",
                database: "postgres",
                logins: LoginMethod::PASSWORD_ONLY,
                host: HostForm::Address,
                client_cert: dadb_core::ClientCertSupport::Unsupported,
            }),
        )
    }
}

impl FakeDriver {
    /// 백업 도구가 있는 가짜 드라이버(#171).
    pub fn with_tools() -> Self {
        let driver = Self::default();
        driver.state.has_tools.store(true, Ordering::SeqCst);
        driver
    }

    /// 이름과 연결 설정 모양을 정한 가짜 드라이버. 파일 모양이면 경로만 받아 `Transport::Local`로 연결한다.
    pub fn with_form(id: &'static str, name: &'static str, form: TargetForm) -> Self {
        Self {
            state: Arc::default(),
            id,
            name,
            form,
        }
    }
}

#[async_trait::async_trait]
impl Driver for FakeDriver {
    fn id(&self) -> &'static str {
        self.id
    }

    fn name(&self) -> &'static str {
        self.name
    }

    fn target_form(&self) -> TargetForm {
        self.form
    }

    fn backup_tools(&self) -> Option<&dyn BackupTools> {
        let tools = self.state.has_tools.load(Ordering::SeqCst);
        tools.then_some(&self.state.tools)
    }

    fn cancel_keeps_transaction(&self, _sql: &str) -> bool {
        self.state.cancel_keeps_transaction.load(Ordering::SeqCst)
    }

    fn dialect(&self) -> SqlDialect {
        self.state.sql_dialect()
    }

    /// 파일 모양이면 빈 파일을 만든다(이미 있으면 거절한다). 네트워크 모양은 기본값처럼 만들지 않는다.
    async fn create_file(&self, path: &Path) -> Result<(), CreateFileError> {
        if self.form != TargetForm::File {
            return Err(CreateFileError::Unsupported);
        }
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map(drop)
            .map_err(|err| match err.kind() {
                std::io::ErrorKind::AlreadyExists => CreateFileError::Exists,
                _ => CreateFileError::Io(Box::new(err)),
            })
    }

    async fn connect(
        &self,
        config: &ConnectionConfig,
    ) -> Result<Box<dyn Connection>, ConnectError> {
        if config.target.kind() != self.form.kind() {
            return Err(ConnectError::UnsupportedTarget);
        }
        let attempt = self.state.connects.fetch_add(1, Ordering::SeqCst);
        let Target::Network(target) = &config.target else {
            self.state
                .connect_accesses
                .lock()
                .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다")
                .push(config.access);
            self.state.live_connections.fetch_add(1, Ordering::SeqCst);
            return Ok(Box::new(FakeConnection {
                state: Arc::clone(&self.state),
                conn: Arc::default(),
                log: Arc::new(MessageLog::new()),
                transport: Transport::Local,
                access: config.access,
                transaction: Arc::new(TransactionWatch::new()),
                database: Arc::new(DatabaseWatch::new("")),
                commit: editor_commit(config),
            }));
        };
        self.state.note_attempt(config, target);
        if self.state.hold_connects.load(Ordering::SeqCst) {
            self.state.connect_release.notified().await;
        }
        match &target.route {
            Route::Direct => {}
            Route::Tunnel(tunnel) => {
                tunnel
                    .connect(&target.host, target.port)
                    .await
                    .map_err(ConnectError::Ssh)?;
            }
            Route::Unopened => {
                return Err(ConnectError::Ssh(SshFailure::Other("unopened".into())));
            }
        }
        if target.host == "unreachable" {
            return Err(ConnectError::Unreachable("fake unreachable".into()));
        }
        if target.host == "tls-untrusted" {
            return Err(ConnectError::Tls(TlsFailure::UnknownIssuer));
        }
        if target.password.expose().starts_with("wrong") {
            return Err(ConnectError::Rejected(server_error(
                "28P01",
                &format!(
                    "password authentication failed for user \"{}\"",
                    target.user
                ),
                None,
            )));
        }
        if self.state.refuse_catalog.load(Ordering::SeqCst) && attempt % 2 == 1 {
            return Err(ConnectError::Rejected(server_error(
                "53300",
                "sorry, too many clients already",
                None,
            )));
        }
        if self.state.hold_catalog_connect.load(Ordering::SeqCst) && attempt % 2 == 1 {
            self.state.connect_release.notified().await;
        }
        self.state.live_connections.fetch_add(1, Ordering::SeqCst);
        // 서버가 연결을 받아 한도를 세기까지의 시간이다. 동시에 맺는 다른 연결이 함께 세어진다.
        tokio::task::yield_now().await;
        let limit = *self
            .state
            .connection_limit
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다");
        if limit.is_some_and(|limit| self.state.live_connections.load(Ordering::SeqCst) > limit) {
            self.state.live_connections.fetch_sub(1, Ordering::SeqCst);
            return Err(ConnectError::Rejected(server_error(
                "53300",
                &format!("too many connections for role \"{}\"", target.user),
                None,
            )));
        }
        self.state.opened.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(FakeConnection {
            state: Arc::clone(&self.state),
            conn: Arc::default(),
            log: Arc::new(MessageLog::new()),
            transport: match target.tls {
                TlsMode::Disable => Transport::Plain,
                _ => Transport::Tls,
            },
            access: config.access,
            transaction: Arc::new(TransactionWatch::new()),
            database: Arc::new(DatabaseWatch::new(&target.database)),
            commit: editor_commit(config),
        }))
    }
}

impl FakeState {
    /// `start`로 시작하는 문장을 실행하면 서버가 이 메시지들을 바로 보내게 한다(#155).
    pub fn say(&self, start: &str, texts: impl IntoIterator<Item = impl Into<String>>) {
        self.messages
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다")
            .push((
                start.to_owned(),
                texts.into_iter().map(Into::into).collect(),
            ));
    }

    /// 네트워크 연결 시도의 접근 방식, DB 이름, TLS 모드, 비밀번호, 클라이언트 인증서를 남긴다.
    fn note_attempt(&self, config: &ConnectionConfig, target: &dadb_core::NetworkTarget) {
        const HELD: &str = "가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다";
        self.connect_accesses
            .lock()
            .expect(HELD)
            .push(config.access);
        self.connect_databases
            .lock()
            .expect(HELD)
            .push(target.database.clone());
        *self.last_tls.lock().expect(HELD) = Some(target.tls.clone());
        *self.last_access.lock().expect(HELD) = Some(config.access);
        *self.last_password.lock().expect(HELD) = Some(target.password.expose().to_owned());
        *self.last_client_cert.lock().expect(HELD) = target.client_cert.as_deref().map(|client| {
            [
                client.cert_file.display().to_string(),
                client.key_file.display().to_string(),
                client.passphrase.expose().to_owned(),
            ]
        });
    }

    /// 거절하기로 한 `INSERT`([`FakeState::refused_insert`])면 그 뒤의 트랜잭션 상태.
    fn refuses_insert(&self, sql: &str) -> Option<TransactionStatus> {
        let refused = self
            .refused_insert
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다");
        refused
            .as_ref()
            .filter(|(text, _)| sql.contains(text.as_str()))
            .map(|(_, after)| *after)
    }
}

/// 트랜잭션 안의 문장이 `result`로 끝났을 때 바뀐 트랜잭션 상태. 서버 에러나 취소면 실패한 트랜잭션이고,
/// [`FakeState::cancel_rolls_back`]이 켜져 있으면 취소는 트랜잭션 전체를 되돌린다(28-1).
fn after_failure<T>(
    state: &FakeState,
    result: &Result<T, QueryError>,
) -> Option<TransactionStatus> {
    match result {
        Err(QueryError::Cancelled) if state.cancel_rolls_back.load(Ordering::SeqCst) => {
            Some(TransactionStatus::Idle)
        }
        Err(QueryError::Server(_) | QueryError::Cancelled) => Some(TransactionStatus::Failed),
        _ => None,
    }
}

/// 연결의 커밋 방식. 실제 드라이버처럼 트리 연결은 늘 자동 커밋이다.
fn editor_commit(config: &ConnectionConfig) -> CommitMode {
    match config.purpose {
        dadb_core::ConnectionPurpose::Editor => config.commit,
        dadb_core::ConnectionPurpose::Catalog => CommitMode::Auto,
    }
}

impl Drop for FakeConnection {
    fn drop(&mut self) {
        self.state.live_connections.fetch_sub(1, Ordering::SeqCst);
    }
}

struct FakeConnection {
    state: Arc<FakeState>,
    /// 서버 메시지의 칸(#155).
    log: Arc<MessageLog>,
    /// 이 연결의 역할과 깨우기 신호. 취소 핸들과 함께 든다.
    conn: Arc<ConnState>,
    /// 모드가 `Disable`이면 평문, 아니면 TLS로 연결한 것으로 본다.
    transport: Transport,
    /// 읽기 전용이면 쓰기 문장을 서버처럼 거절한다.
    access: AccessMode,
    transaction: Arc<TransactionWatch>,
    /// 지금 쓰는 DB(#161). `use`가 바꾼다.
    database: Arc<DatabaseWatch>,
    /// 커밋 방식(#63). 수동이면 PostgreSQL 드라이버처럼 트랜잭션 밖의 문장 앞에서 트랜잭션을 연다.
    commit: CommitMode,
}

impl FakeConnection {
    /// 메타데이터 조회 하나를 시작한다. 이 연결을 트리 역할로 정하고, 부른 것을 남기고, 정해진 만큼
    /// 기다린다. 취소될 때까지 기다리는 설정이면 `Cancelled`다.
    async fn catalog_call(&self, call: String) -> Result<(), QueryError> {
        self.conn.claim(ROLE_CATALOG);
        self.state
            .catalog_calls
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다")
            .push(call.clone());
        self.state.record(format!("catalog:{call}"));
        if self.state.lose_catalog.load(Ordering::SeqCst) {
            return Err(QueryError::ConnectionLost("fake catalog lost".into()));
        }
        wait_while_held(
            || {
                let held = self.state.held_catalog_calls.lock();
                self.state.hold_catalog_calls.load(Ordering::SeqCst)
                    || held
                        .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다")
                        .contains(&call)
            },
            &self.state.catalog_release,
        )
        .await;
        let fails = self
            .state
            .fail_catalog_calls
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다")
            .contains(&call);
        let stuck = self
            .state
            .stuck_catalog_calls
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다")
            .contains(&call);
        let delay = *self
            .state
            .catalog_delay
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다");
        if stuck || delay == Duration::MAX {
            self.conn.wake.notified().await;
            return Err(QueryError::Cancelled);
        }
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        if fails {
            return Err(QueryError::Server(server_error(
                "42501",
                "permission denied (fake)",
                None,
            )));
        }
        Ok(())
    }

    /// 서버의 DB들([`FakeState::databases`]).
    fn databases_of_server(&self) -> Vec<String> {
        self.state
            .databases
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다")
            .clone()
    }

    /// `use {이름}`이면 지금 DB를 바꾼다(#161). 서버에 없는 이름이면 에러이고 그대로다.
    fn use_database(&self, sql: &str) -> Option<Result<Execution<'static>, QueryError>> {
        let name = sql.strip_prefix("use ")?;
        Some(
            if self.databases_of_server().iter().any(|known| known == name) {
                self.database.set(name);
                Ok(Execution::Command {
                    rows_affected: None,
                    outcome: CommandOutcome::Done,
                })
            } else {
                Err(QueryError::Server(server_error(
                    "911",
                    &format!("Database '{name}' does not exist"),
                    None,
                )))
            },
        )
    }

    fn catalog(&self) -> std::sync::MutexGuard<'_, FakeCatalog> {
        self.state
            .catalog
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다")
    }
}

/// 열 없는 결과를 돌려주는 쓰기 문장의 첫 단어.
const WRITE_WORDS: [&str; 9] = [
    "insert", "update", "delete", "drop", "truncate", "alter", "create", "comment", "set",
];

/// 트랜잭션을 여는 문장과 끝내는 문장의 첫 단어.
const BEGIN_WORDS: [&str; 2] = ["begin", "start"];
const END_WORDS: [&str; 3] = ["commit", "rollback", "end"];
/// 끝내는 문장 가운데 커밋하는 문장의 첫 단어.
const COMMIT_WORDS: [&str; 2] = ["commit", "end"];
/// SQL Server에서 셀 편집의 저장이 보내는 문장의 끝과, 같은 일을 하는 첫 단어.
const TSQL_TRANSACTION: [(&str, &str); 3] = [
    ("BEGIN TRAN", "begin"),
    ("BEGIN TRAN; SET IMPLICIT_TRANSACTIONS ON", "begin"),
    ("SAVE TRAN dadb_edit", "savepoint"),
];

/// 첫 단어가 트랜잭션 문장이면 실행한 뒤의 상태.
fn transaction_word(first: &str) -> Option<TransactionStatus> {
    if BEGIN_WORDS.contains(&first) {
        Some(TransactionStatus::InTransaction)
    } else if END_WORDS.contains(&first) {
        Some(TransactionStatus::Idle)
    } else {
        None
    }
}

#[async_trait::async_trait]
impl Connection for FakeConnection {
    fn transport(&self) -> Transport {
        self.transport
    }

    fn transaction_watch(&self) -> Arc<TransactionWatch> {
        Arc::clone(&self.transaction)
    }

    fn server_version(&self) -> Option<ProductVersion> {
        *self
            .state
            .server_version
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다")
    }

    fn database_watch(&self) -> Option<Arc<DatabaseWatch>> {
        (!self.databases_of_server().is_empty()).then(|| Arc::clone(&self.database))
    }

    fn other_databases(&self) -> OtherDatabases {
        if self.databases_of_server().is_empty() {
            OtherDatabases::None
        } else {
            OtherDatabases::Listed
        }
    }

    async fn databases(&mut self) -> Result<Vec<DatabaseInfo>, QueryError> {
        self.catalog_call("databases".to_owned()).await?;
        let now = self.database.get();
        Ok(self
            .databases_of_server()
            .into_iter()
            .filter(|name| **name != *now)
            .map(|name| DatabaseInfo { name: name.into() })
            .collect())
    }

    fn message_log(&self) -> Option<Arc<MessageLog>> {
        Some(Arc::clone(&self.log))
    }

    async fn fetch_warnings(&mut self, _next: Option<&str>) -> Result<(), QueryError> {
        let warnings = std::mem::take(
            &mut *self
                .state
                .warnings
                .lock()
                .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다"),
        );
        for warning in warnings {
            self.log.push(ServerMessage::new(Some("Warning"), &warning));
        }
        Ok(())
    }

    fn commit_mode(&self) -> CommitMode {
        self.commit
    }

    async fn close(&mut self) {
        self.state.closes.fetch_add(1, Ordering::SeqCst);
        if self.state.hang_close.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
    }

    async fn set_commit_mode(&mut self, mode: CommitMode) -> Result<(), QueryError> {
        self.state.record(format!("commit-mode:{mode:?}"));
        self.commit = mode;
        Ok(())
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        Arc::new(FakeCancel {
            state: Arc::clone(&self.state),
            conn: Arc::clone(&self.conn),
        })
    }

    async fn schemas(&mut self) -> Result<Vec<SchemaInfo>, QueryError> {
        self.catalog_call("schemas".to_owned()).await?;
        Ok(self.catalog().schemas.clone())
    }

    async fn relations(&mut self, schema: &str) -> Result<Vec<RelationInfo>, QueryError> {
        self.catalog_call(format!("relations:{schema}")).await?;
        match schema {
            "broken" => Err(QueryError::Server(server_error(
                "42501",
                "permission denied for schema broken",
                None,
            ))),
            "gone" => Err(QueryError::ConnectionLost("fake catalog lost".into())),
            _ => Ok(self
                .catalog()
                .relations
                .get(schema)
                .cloned()
                .unwrap_or_default()),
        }
    }

    async fn columns(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Vec<ColumnMeta>, QueryError> {
        self.catalog_call(format!("columns:{schema}.{relation}"))
            .await?;
        Ok(self
            .catalog()
            .columns
            .get(&(schema.to_owned(), relation.to_owned()))
            .cloned()
            .unwrap_or_default())
    }

    async fn search_path(&mut self) -> Result<Vec<SchemaInfo>, QueryError> {
        self.catalog_call("search_path".to_owned()).await?;
        Ok(self.catalog().search_path.clone())
    }

    fn object_groups(&self, parent: GroupParent) -> &'static [ObjectGroup] {
        self.catalog()
            .groups
            .get(&parent)
            .copied()
            .unwrap_or_default()
    }

    async fn objects(
        &mut self,
        scope: ObjectScope<'_>,
        group: ObjectGroup,
    ) -> Result<Vec<ObjectInfo>, QueryError> {
        let (schema, place) = match scope {
            ObjectScope::Schema(schema) => (schema, schema.to_owned()),
            ObjectScope::Relation { schema, relation } => (schema, format!("{schema}.{relation}")),
        };
        self.catalog_call(format!("objects:{place}:{group:?}"))
            .await?;
        match schema {
            "broken" => Err(QueryError::Server(server_error(
                "42501",
                "permission denied for schema broken",
                None,
            ))),
            "gone" => Err(QueryError::ConnectionLost("fake catalog lost".into())),
            _ => Ok(self
                .catalog()
                .objects
                .get(&scope_key(scope, group))
                .cloned()
                .unwrap_or_default()),
        }
    }

    async fn referencing_keys(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Vec<ReferencingKey>, QueryError> {
        self.catalog_call(format!("referencing:{schema}.{relation}"))
            .await?;
        Ok(self
            .catalog()
            .referencing
            .get(&(schema.to_owned(), relation.to_owned()))
            .cloned()
            .unwrap_or_default())
    }

    async fn find_names(&mut self, query: NameQuery<'_>) -> Result<Vec<FoundName>, QueryError> {
        self.catalog_call(format!("names:{}", query.text)).await?;
        let mut found = self.catalog().names_with(query.text);
        rank_names(&mut found, query);
        Ok(found)
    }

    fn name_scope(&self, group: ObjectGroup) -> NameScope {
        self.catalog()
            .name_scopes
            .get(&group)
            .copied()
            .unwrap_or(match group.level() {
                GroupLevel::Schema => NameScope::Schema,
                GroupLevel::Relation => NameScope::Relation,
            })
    }

    async fn ddl(&mut self, target: DdlTarget<'_>) -> Result<Ddl, QueryError> {
        let key = ddl_key(target);
        self.catalog_call(format!("ddl:{key}")).await?;
        let schema = match target {
            DdlTarget::Relation { schema, .. }
            | DdlTarget::Object {
                scope: ObjectScope::Schema(schema) | ObjectScope::Relation { schema, .. },
                ..
            } => schema,
        };
        if let Some(err) = failing_schema(schema) {
            return Err(err);
        }
        Ok(self
            .catalog()
            .ddl
            .get(&key)
            .cloned()
            .unwrap_or(Ddl::Missing))
    }

    async fn relation_details(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Option<RelationDetails>, QueryError> {
        self.catalog_call(format!("details:{schema}.{relation}"))
            .await?;
        if let Some(err) = failing_schema(schema) {
            return Err(err);
        }
        Ok(self
            .catalog()
            .details
            .get(&(schema.to_owned(), relation.to_owned()))
            .cloned())
    }

    /// 관계 정보(`details`)의 열 그대로다.
    async fn table_shape(
        &mut self,
        schema: &str,
        table: &str,
    ) -> Result<Option<TableShape>, QueryError> {
        self.catalog_call(format!("shape:{schema}.{table}")).await?;
        if let Some(err) = failing_schema(schema) {
            return Err(err);
        }
        let key = (schema.to_owned(), table.to_owned());
        let details = self.catalog().details.get(&key).cloned();
        Ok(details.map(|details| TableShape {
            comment: details.comment,
            columns: details.columns.into_iter().map(Into::into).collect(),
        }))
    }

    /// 관계(`relations`)와 그 열(`columns`), 제약(`objects`)의 외래 키를 모은다.
    async fn schema_map(&mut self, schema: &str) -> Result<SchemaMap, QueryError> {
        self.catalog_call(format!("map:{schema}")).await?;
        if let Some(err) = failing_schema(schema) {
            return Err(err);
        }
        let catalog = self.catalog();
        let relations = catalog.relations.get(schema).cloned().unwrap_or_default();
        let columns: Vec<_> = catalog
            .columns
            .iter()
            .filter(|((of, _), _)| of == schema)
            .flat_map(|((_, table), columns)| {
                columns
                    .iter()
                    .map(|column| (table.as_str().into(), column.clone()))
            })
            .collect();
        let mut links: Vec<TableLink> = catalog
            .objects
            .iter()
            .flat_map(|((from, table, _), objects)| {
                objects.iter().filter_map(move |object| {
                    let ObjectDetail::Constraint {
                        kind: ConstraintKind::ForeignKey(target),
                        columns,
                    } = &object.detail
                    else {
                        return None;
                    };
                    Some(TableLink {
                        schema: from.as_str().into(),
                        table: table.as_deref()?.into(),
                        columns: columns.clone(),
                        target: target.clone(),
                    })
                })
            })
            .filter(|link| &*link.schema == schema || &*link.target.schema == schema)
            .collect();
        links.sort_by(|a, b| {
            (&a.schema, &a.table, &a.columns).cmp(&(&b.schema, &b.table, &b.columns))
        });
        Ok(SchemaMap::of(relations, columns, links))
    }

    fn session_tools(&self) -> SessionTools {
        match self.state.dialect.get() {
            Some(SqlDialect::Sqlite) => SessionTools::None,
            Some(SqlDialect::ClickHouse) => SessionTools::Cancel,
            Some(SqlDialect::SqlServer) => SessionTools::End,
            _ => SessionTools::CancelAndEnd,
        }
    }

    async fn activity(&mut self) -> Result<Activity, QueryError> {
        self.catalog_call("activity".to_owned()).await?;
        Ok(self.catalog().activity.clone())
    }

    fn maintenance(&self) -> Vec<MaintenanceTool> {
        self.catalog().maintenance.clone()
    }

    fn status_graphs(&self) -> Vec<StatusGraph> {
        self.catalog().status_graphs.clone()
    }

    async fn status_sample(&mut self) -> Result<StatusSample, QueryError> {
        self.catalog_call("status".to_owned()).await?;
        let samples = &mut self.catalog().status_samples;
        let next = if samples.len() > 1 {
            samples.pop_front()
        } else {
            samples.front().cloned()
        };
        Ok(next.expect("시험이 표본을 넣는다"))
    }

    async fn stop_session(
        &mut self,
        key: &SessionKey,
        stop: SessionStop,
    ) -> Result<StopOutcome, QueryError> {
        self.catalog_call(format!("stop:{stop:?}:{}", key.id))
            .await?;
        Ok(self.catalog().stop_outcome)
    }

    async fn schema_outline(
        &mut self,
        schema: &str,
        relation: Option<&str>,
    ) -> Result<SchemaOutline, QueryError> {
        let of = relation.map_or_else(String::new, |relation| format!(".{relation}"));
        self.catalog_call(format!("outline:{schema}{of}")).await?;
        if let Some(err) = failing_schema(schema) {
            return Err(err);
        }
        let mut outline = self
            .catalog()
            .outlines
            .get(schema)
            .cloned()
            .unwrap_or_default();
        outline
            .relations
            .retain(|found| relation.is_none_or(|relation| *found.name == *relation));
        Ok(outline)
    }

    async fn execute(&mut self, sql: &str) -> Result<Execution<'_>, QueryError> {
        let transaction = Arc::clone(&self.transaction);
        let state = Arc::clone(&self.state);
        self.speak(sql);
        if self.commit == CommitMode::Manual
            && transaction.get() == TransactionStatus::Idle
            && begins_implicitly(sql, state.sql_dialect())
        {
            state.record("begin".to_owned());
            transaction.set(TransactionStatus::InTransaction);
        }
        let result = self.run(sql).await;
        if transaction.get() != TransactionStatus::Idle
            && let Some(after) = after_failure(&state, &result)
        {
            transaction.set(state.refuses_insert(sql).unwrap_or(after));
        }
        result
    }

    async fn explain(&mut self, sql: &str, mode: PlanMode) -> Result<Execution<'_>, QueryError> {
        self.conn.claim(ROLE_EDITOR);
        self.state.record(format!("explain-{mode:?}:{sql}"));
        self.speak(sql);
        let result = self.plan_of(sql).await;
        if self.transaction.get() != TransactionStatus::Idle
            && let Some(after) = after_failure(&self.state, &result)
        {
            self.transaction.set(after);
        }
        Ok(Execution::Rows(Box::new(result?)))
    }
}

/// [`FakeState::plan`]을 넣지 않았을 때의 계획. PostgreSQL 서버의 모양이고, 비중은 정렬 10%, 조인 20%, 스캔 60%와 10%다.
pub const FAKE_PLAN: &str = r#"[{"Plan": {"Node Type": "Sort", "Total Cost": 100.0, "Plan Rows": 1200, "Sort Key": ["o.id"],
  "Plans": [{"Node Type": "Hash Join", "Join Type": "Inner", "Total Cost": 90.0, "Plan Rows": 1200,
    "Hash Cond": "(o.customer_id = c.id)", "Plans": [
      {"Node Type": "Seq Scan", "Relation Name": "orders", "Alias": "o", "Total Cost": 60.0, "Plan Rows": 50000,
       "Filter": "(o.amount > 15)"},
      {"Node Type": "Index Scan", "Relation Name": "customers", "Alias": "c", "Index Name": "customers_pkey",
       "Total Cost": 10.0, "Plan Rows": 3}]}]}}]"#;

impl FakeConnection {
    async fn plan_of(&self, sql: &str) -> Result<OneChunkStream, QueryError> {
        if sql.contains("fake sleep") {
            self.conn.wake.notified().await;
            return Err(QueryError::Cancelled);
        }
        if sql.contains("fake error") {
            let text = "syntax error at or near \"fake\"";
            return Err(QueryError::Server(server_error("42601", text, Some(8))));
        }
        if sql.contains("fake lost") {
            return Err(QueryError::ConnectionLost("fake lost".into()));
        }
        let mut plan = self
            .state
            .plan
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다")
            .clone();
        if plan.is_empty() {
            FAKE_PLAN.clone_into(&mut plan);
        }
        Ok(OneChunkStream::returned(vec![vec![Value::Text(
            plan.into(),
        )]]))
    }

    /// 이 문장에 넣어 둔 메시지를 보낸다.
    fn speak(&self, sql: &str) {
        self.state
            .messages
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다")
            .iter()
            .filter(|(start, _)| sql.starts_with(start.as_str()))
            .flat_map(|(_, texts)| texts)
            .for_each(|text| self.log.push(ServerMessage::new(Some("NOTICE"), text)));
    }

    /// 첫 단어가 트랜잭션 문장이면 상태를 바꾸고 결과를 돌려준다. PostgreSQL 서버처럼 실패한 트랜잭션의 커밋
    /// 문장은 에러 없이 롤백으로 끝난다. 저장점 문장(`savepoint`, `release`, `rollback to`)과 DB를 바꾸는 `use`(#161)도 여기서 한다.
    fn run_transaction_word(
        &self,
        sql: &str,
        first: &str,
    ) -> Option<Result<Execution<'static>, QueryError>> {
        if first == "use" {
            return self.use_database(sql);
        }
        let tsql = self.state.sql_dialect() == SqlDialect::SqlServer;
        let first = TSQL_TRANSACTION
            .iter()
            .find(|(end, _)| tsql && sql.ends_with(end))
            .map_or(first, |(_, word)| word);
        // `SQL Server`는 `ROLLBACK TRAN <저장점>`이다.
        let to = sql
            .split_whitespace()
            .nth(1)
            .is_some_and(|word| word.eq_ignore_ascii_case(if tsql { "tran" } else { "to" }));
        if first == "savepoint" || first == "release" || (first == "rollback" && to) {
            return Some(self.run_savepoint_word(first));
        }
        let status = transaction_word(first)?;
        let now = self.transaction.get();
        let commits = COMMIT_WORDS.contains(&first);
        if commits
            && now != TransactionStatus::Idle
            && self.state.fail_commit.load(Ordering::SeqCst)
        {
            self.transaction.set(TransactionStatus::Idle);
            return Some(Err(QueryError::Server(server_error(
                "23503",
                "insert or update on table \"fake_items\" violates foreign key constraint",
                None,
            ))));
        }
        if commits && self.state.commit_leaves_open.load(Ordering::SeqCst) {
            return Some(Ok(Execution::Command {
                rows_affected: None,
                outcome: CommandOutcome::CommitLeftOpen,
            }));
        }
        let outcome = if commits && now == TransactionStatus::Failed {
            CommandOutcome::CommitRolledBack
        } else {
            CommandOutcome::Done
        };
        self.transaction.set(status);
        Some(Ok(Execution::Command {
            rows_affected: None,
            outcome,
        }))
    }

    /// 저장점 문장(`first`는 `savepoint`, `release`, `rollback`). PostgreSQL 서버처럼 트랜잭션 밖이면 거절하고, 실패한
    /// 트랜잭션에서는 `rollback to`만 받는다.
    fn run_savepoint_word(&self, first: &str) -> Result<Execution<'static>, QueryError> {
        let refused = |sqlstate: &str, message: &str| {
            Err(QueryError::Server(server_error(sqlstate, message, None)))
        };
        match self.transaction.get() {
            TransactionStatus::Idle => {
                return refused(
                    "25P01",
                    &format!(
                        "{} can only be used in transaction blocks",
                        first.to_ascii_uppercase()
                    ),
                );
            }
            TransactionStatus::Failed if first != "rollback" => {
                return refused(
                    "25P02",
                    "current transaction is aborted, commands ignored until end of transaction block",
                );
            }
            _ => {}
        }
        if first == "savepoint" && self.state.fail_savepoint_open.load(Ordering::SeqCst) {
            self.transaction.set(TransactionStatus::Failed);
            return refused("57014", "canceling statement due to user request");
        }
        if first == "rollback" {
            if self.state.fail_savepoint_rollback.load(Ordering::SeqCst) {
                return refused("3B001", "savepoint \"dadb_edit\" does not exist");
            }
            self.transaction.set(TransactionStatus::InTransaction);
        }
        Ok(Execution::Command {
            rows_affected: None,
            outcome: CommandOutcome::Done,
        })
    }

    /// 쓰기 문장의 결과. `FakeState.write_results`에서 앞의 것을 꺼낸다. 비었으면 영향받은 행은 `VALUES`의 행 수이고, 다른
    /// 쓰기는 1이다.
    async fn write_result(&self, sql: &str) -> Result<Execution<'static>, QueryError> {
        if self.state.refuses_insert(sql).is_some() {
            return Err(fake_server_error(
                "23505",
                "duplicate key value violates unique constraint",
            ));
        }
        let next = self
            .state
            .write_results
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다")
            .pop_front();
        let rows = 1 + sql.matches("), (").count() as u64;
        self.give(next.or(Some(FakeWrite::Rows(Some(rows))))).await
    }

    /// 테스트가 정한 결과를 낸다. 없으면 영향받은 행 1이다.
    async fn give(&self, next: Option<FakeWrite>) -> Result<Execution<'static>, QueryError> {
        match next {
            None => Ok(Execution::Command {
                rows_affected: Some(1),
                outcome: CommandOutcome::Done,
            }),
            Some(FakeWrite::Rows(rows_affected)) => Ok(Execution::Command {
                rows_affected,
                outcome: CommandOutcome::Done,
            }),
            Some(FakeWrite::Fail(error)) => Err(error),
            Some(FakeWrite::Wait) => {
                self.conn.wake.notified().await;
                Err(QueryError::Cancelled)
            }
            Some(FakeWrite::Held(rows_affected)) => {
                self.state.release.notified().await;
                Ok(Execution::Command {
                    rows_affected,
                    outcome: CommandOutcome::Done,
                })
            }
            Some(FakeWrite::Returned(rows)) => {
                Ok(Execution::Rows(Box::new(OneChunkStream::returned(rows))))
            }
            Some(FakeWrite::ReturnedThenWait(rows)) => Ok(Execution::Rows(Box::new(StuckStream {
                first: OneChunkStream::returned(rows),
                conn: Some(Arc::clone(&self.conn)),
            }))),
        }
    }

    /// 앞 `select `를 뗀 글이 `fake_items` 한 행의 지금 값을 읽으면(#121) 그 값.
    async fn current_item(&self, sql: &str) -> Option<Result<Execution<'static>, QueryError>> {
        if !reads_current_item(sql, self.state.sql_dialect()) {
            return None;
        }
        let (list, rest) = sql.split_once(" FROM ")?;
        let id: i64 = rest
            .split_once("WHERE id = ")?
            .1
            .split_whitespace()
            .next()?
            .parse()
            .ok()?;
        let lock = "가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다";
        let next = self.state.check_results.lock().expect(lock).pop_front();
        if next.is_some() {
            return Some(self.give(next).await);
        }
        let row = usize::try_from(id - 1).ok()?;
        let gone = self.state.gone_items.lock().expect(lock).contains(&id);
        let rows = if gone {
            Vec::new()
        } else {
            let (columns, received) = (fake_columns(), fake_chunk(row, 1));
            let changed = self.state.changed_items.lock().expect(lock);
            let values = list
                .split(", ")
                .map(|name| {
                    changed.get(&(id, name.to_owned())).cloned().or_else(|| {
                        let col = columns.iter().position(|column| *column.name == *name)?;
                        received.row(0)?.get(col).cloned()
                    })
                })
                .collect::<Option<Vec<Value>>>()?;
            vec![values]
        };
        Some(self.give(Some(FakeWrite::Returned(rows))).await)
    }

    /// `rows`(`N`이나 `N lazy`)행의 결과.
    fn fake_stream(
        &self,
        rows: &str,
        columns: Arc<[ColumnInfo]>,
    ) -> Result<FakeStream, QueryError> {
        let (total, lazy_end) = parse_rows(rows)?;
        Ok(FakeStream {
            columns,
            next: 0,
            total,
            order: FakeOrder::Received,
            delay: None,
            later: LaterChunks::Ready,
            lazy_end,
            end_read: false,
            cancels_at_open: self.state.cancels.load(Ordering::SeqCst),
            state: Arc::clone(&self.state),
            conn: Arc::clone(&self.conn),
            transaction: Arc::clone(&self.transaction),
        })
    }

    /// `fake results`의 첫 조각.
    fn part_stream(&self, part: &str) -> Result<FakeStream, QueryError> {
        let rows = part
            .strip_prefix("rows ")
            .ok_or_else(|| QueryError::Unexpected("fake results의 첫 조각은 rows N".into()))?;
        self.fake_stream(rows, fake_columns())
    }

    async fn run(&mut self, sql: &str) -> Result<Execution<'_>, QueryError> {
        self.conn.claim(ROLE_EDITOR);
        self.state.record_executed(sql);
        let sql = sql.trim();
        if let Some(answer) = self.catalog_query(sql).await {
            return answer;
        }
        let (sql, wrapped) = self.wrapped_target(sql)?;
        let sql = sql
            .get(..7)
            .filter(|prefix| prefix.eq_ignore_ascii_case("select "))
            .map_or(sql, |_| &sql[7..]);
        let first = sql
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let writes = WRITE_WORDS.contains(&first.as_str());
        if let Some(done) = self.run_transaction_word(sql, &first) {
            return done;
        }
        if writes && self.access == AccessMode::ReadOnly {
            return Err(QueryError::Server(server_error(
                "25006",
                &format!(
                    "cannot execute {} in a read-only transaction",
                    first.to_ascii_uppercase()
                ),
                None,
            )));
        }
        if sql.eq_ignore_ascii_case("update fake sleep where true") {
            self.conn.wake.notified().await;
            return Err(QueryError::Cancelled);
        }
        if let Some(parts) = sql.strip_prefix("fake results ") {
            let mut parts: VecDeque<String> = parts
                .split('|')
                .map(|part| part.trim().to_owned())
                .collect();
            let first = parts.pop_front().unwrap_or_default();
            return Ok(Execution::Rows(Box::new(ManyResults {
                current: self.part_stream(&first)?,
                parts,
            })));
        }
        if reads_table(sql) {
            let rows = self.state.table_rows.load(Ordering::SeqCst).to_string();
            let stream = self.fake_stream(&rows, self.fake_rows_columns(sql))?;
            return Ok(Execution::Rows(Box::new(stream)));
        }
        if let Some((rows, delay, later)) = fake_rows(sql) {
            let later = if self.state.hold_later_chunks.load(Ordering::SeqCst) {
                LaterChunks::Held
            } else {
                later
            };
            let mut stream = self.fake_stream(rows, self.fake_rows_columns(sql))?;
            stream.order = wrapped.order;
            stream.total = stream.total.min(wrapped.last_id);
            stream.delay = delay;
            stream.later = later;
            return Ok(Execution::Rows(Box::new(stream)));
        }
        if let Some(current) = self.current_item(sql).await {
            return current;
        }
        match sql {
            "fake sleep" => {
                self.conn.wake.notified().await;
                Err(QueryError::Cancelled)
            }
            "fake update" => Ok(done(Some(3))),
            "fake tricky" => Ok(Execution::Rows(Box::new(OneChunkStream::tricky()))),
            "fake big" => Ok(Execution::Rows(Box::new(OneChunkStream::big()))),
            "fake error" => Err(QueryError::Server(server_error(
                "42601",
                "syntax error at or near \"fake\"",
                Some(6),
            ))),
            // 위치 = 글자 수(14) + 1: 서버가 "입력 끝"에서 난 문법 에러에 주는 위치
            "fake error end" => Err(QueryError::Server(server_error(
                "42601",
                "syntax error at end of input",
                Some(15),
            ))),
            "fake lost" => Err(QueryError::ConnectionLost("fake lost".into())),
            "fake returned" => self.write_result(sql).await,
            _ if rereads_fake_items(sql) => self.write_result(sql).await,
            "fake panic" => panic!("가짜 드라이버가 일부러 낸 패닉"),
            // 세션 설정은 행을 바꾸지 않아 `write_results`를 쓰지 않는다(#169).
            _ if first == "set" => Ok(done(None)),
            _ if writes => self.write_result(sql).await,
            other => Err(QueryError::Unexpected(
                format!("가짜 드라이버가 모르는 SQL: {other}").into(),
            )),
        }
    }
}

/// 결과가 없는 문장이 끝났다.
fn done(rows_affected: Option<u64>) -> Execution<'static> {
    Execution::Command {
        rows_affected,
        outcome: CommandOutcome::Done,
    }
}

struct FakeCancel {
    state: Arc<FakeState>,
    /// 취소할 연결의 역할과 깨우기 신호.
    conn: Arc<ConnState>,
}

impl FakeState {
    pub fn sql_dialect(&self) -> SqlDialect {
        self.dialect.get().copied().unwrap_or(SqlDialect::Postgres)
    }

    fn record_executed(&self, sql: &str) {
        self.executed
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다")
            .push(sql.to_owned());
        self.record(format!("execute:{sql}"));
    }

    fn record(&self, entry: String) {
        self.log
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다")
            .push(entry);
    }

    /// 붙잡은 메타데이터 조회를 모두 풀고 붙잡기를 끈다.
    pub fn release_catalog_calls(&self) {
        self.hold_catalog_calls.store(false, Ordering::SeqCst);
        self.held_catalog_calls
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다")
            .clear();
        self.catalog_release.notify_waiters();
    }

    /// 붙잡은 취소 요청을 모두 풀고 붙잡기를 끈다.
    pub fn release_cancels(&self) {
        self.hold_cancels.store(false, Ordering::SeqCst);
        self.cancel_release.notify_waiters();
    }
}

/// `held`가 참인 동안 `released` 알림을 기다린다. 알림을 받을 준비를 먼저 하고 깃발을 봐서, 그 사이에
/// 풀어도 놓치지 않는다.
async fn wait_while_held(held: impl Fn() -> bool, released: &Notify) {
    loop {
        let mut notified = std::pin::pin!(released.notified());
        notified.as_mut().enable();
        if !held() {
            return;
        }
        notified.await;
    }
}

#[async_trait::async_trait]
impl CancelHandle for FakeCancel {
    fn reset(&self) {
        self.state.record("reset".to_owned());
        // 앞 문장이 끝난 뒤(쉬는 연결)에 닿은 취소가 남긴 깨우기를 버린다. 남아 있으면 한 번 받아 없앤다.
        let mut stale = std::pin::pin!(self.conn.wake.notified());
        let _ = stale
            .as_mut()
            .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()));
    }

    async fn cancel(&self) -> Result<(), CancelError> {
        self.state.record("cancel-start".to_owned());
        if self.state.cancel_fails.load(Ordering::SeqCst) {
            self.state.record("cancel-failed".to_owned());
            return Err(CancelError::Unreachable("가짜 취소 실패".into()));
        }
        let counter = if self.conn.role.load(Ordering::SeqCst) == ROLE_CATALOG {
            &self.state.catalog_cancels
        } else {
            &self.state.cancels
        };
        counter.fetch_add(1, Ordering::SeqCst);
        wait_while_held(
            || self.state.hold_cancels.load(Ordering::SeqCst),
            &self.state.cancel_release,
        )
        .await;
        let delay = *self
            .state
            .cancel_delay
            .lock()
            .expect("가짜 드라이버 기록을 잡은 쪽이 패닉하지 않는다");
        if delay == Duration::MAX {
            std::future::pending::<()>().await;
        }
        tokio::time::sleep(delay).await;
        self.conn.wake.notify_one();
        self.state.record("cancel-end".to_owned());
        Ok(())
    }
}

/// 가짜 결과의 행 하나를 바이트 한도에서 셀 크기.
const FAKE_ROW_BYTES: usize = 1_024;

/// `fake slow rows`가 묶음마다 기다리는 시간.
const SLOW_CHUNK_DELAY: Duration = Duration::from_millis(50);

/// 가짜 결과가 첫 묶음 뒤의 묶음을 내보내는 방식.
#[derive(Clone, Copy)]
enum LaterChunks {
    /// 곧바로 내보낸다.
    Ready,
    /// `FakeState.release`가 알릴 때까지 붙잡는다(`fake held rows N`).
    Held,
    /// 서버 에러로 실패한다(`fake broken rows N`).
    Broken,
}

/// `fake rows`의 행 차례.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FakeOrder {
    /// 행 번호 차례(`id` 오름차순과 같다).
    Received,
    /// 서버에서 내림차순으로 정렬했다.
    Descending,
}

impl FakeConnection {
    /// `fake rows` 꼴 결과의 열: 이름을 바꾼 열(#83), 식 열이 든 `fake_items`(#104), `fake_items`, 기본 열.
    fn fake_rows_columns(&self, sql: &str) -> Arc<[ColumnInfo]> {
        if self.state.rename_columns.load(Ordering::SeqCst) {
            renamed_fake_columns()
        } else if sql.starts_with("* from fake_items calc ") {
            calc_item_columns()
        } else if sql.starts_with("* from fake_items ") {
            fake_item_columns()
        } else {
            fake_columns()
        }
    }

    /// 카탈로그로 답하는 글이면 그 답이다: 테이블 복사(#170), 값 찾기(#168), 행 수 세기(#160).
    async fn catalog_query(&self, sql: &str) -> Option<Result<Execution<'static>, QueryError>> {
        if let Some(rows) = self.table_rows(sql) {
            return Some(Ok(rows));
        }
        match self.find_value(sql).await {
            Some(answer) => Some(answer),
            None => self.count_rows(sql).await,
        }
    }

    /// `스키마.관계`의 열. 종류는 형식 이름으로 정한다.
    fn catalog_columns(&self, table: &str) -> Vec<ColumnInfo> {
        let columns: Vec<ColumnMeta> = table
            .split_once('.')
            .and_then(|(schema, relation)| {
                let key = (schema.to_owned(), relation.to_owned());
                let catalog = self.catalog();
                match catalog.details.get(&key) {
                    Some(details) => Some(
                        details
                            .columns
                            .iter()
                            .map(|column| column.meta.clone())
                            .collect(),
                    ),
                    None => catalog.columns.get(&key).cloned(),
                }
            })
            .unwrap_or_default();
        columns
            .iter()
            .map(|column| {
                let kind = match &*column.type_name {
                    "int8" | "integer" => ColumnKind::Int,
                    "text" => ColumnKind::Text,
                    "date" => ColumnKind::Date,
                    "timestamptz" => ColumnKind::TimestampTz,
                    "bytea" => ColumnKind::Bytes,
                    _ => ColumnKind::Other,
                };
                ColumnInfo::new(column.name.clone(), column.type_name.clone(), kind)
            })
            .collect()
    }

    /// 다른 연결로 복사(#170)가 테이블을 읽는 글(`SELECT 열, … FROM 스키마.관계`)이면 [`FakeCatalog::rows`]의 행에서 그
    /// 열을 낸다.
    fn table_rows(&self, sql: &str) -> Option<Execution<'static>> {
        let (names, table) = sql.strip_prefix("SELECT ")?.split_once(" FROM ")?;
        let rows = self.catalog().rows.get(table).cloned()?;
        let columns = self.catalog_columns(table);
        let picked: Vec<usize> = names
            .split(", ")
            .map(|name| columns.iter().position(|column| *column.name == *name))
            .collect::<Option<_>>()?;
        let values: Vec<Value> = rows
            .iter()
            .flat_map(|row| picked.iter().map(|&at| row[at].clone()))
            .collect();
        let chunk = (!values.is_empty())
            .then(|| ResultChunk::new(picked.len(), values).expect("행마다 값 수가 같다"));
        Some(Execution::Rows(Box::new(OneChunkStream {
            columns: picked.iter().map(|&at| columns[at].clone()).collect(),
            chunk,
        })))
    }

    /// 값 찾기(#168)의 두 글에 답한다. 열을 묻는 글(`probe:스키마.관계`, CSV 가져오기 #169도 보낸다)에는 카탈로그의 열을, 세는 글(`value:스키마.관계`)에는
    /// [`FakeCatalog::value_counts`]를 준다. 트리 조회처럼 붙잡고, 늦추고, 실패하게 할 수 있다.
    async fn find_value(&self, sql: &str) -> Option<Result<Execution<'static>, QueryError>> {
        if let Some(table) = sql
            .strip_prefix("SELECT * FROM ")
            .and_then(|rest| rest.strip_suffix(" WHERE 1 = 0"))
        {
            if let Err(error) = self.catalog_call(format!("probe:{table}")).await {
                return Some(Err(error));
            }
            let columns = self.catalog_columns(table).into();
            return Some(Ok(Execution::Rows(Box::new(OneChunkStream {
                columns,
                chunk: None,
            }))));
        }
        let (counts, inner) = sql
            .strip_suffix(") AS dadb_found")?
            .split_once(" FROM (SELECT ")?;
        let (_, table) = inner.split_once(" FROM ")?;
        let (table, _) = table.split_once(" WHERE ")?;
        if let Err(error) = self.catalog_call(format!("value:{table}")).await {
            return Some(Err(error));
        }
        let width = counts.matches("COUNT(").count();
        let counts = self.catalog().value_counts.get(table).cloned();
        let row = counts.unwrap_or_else(|| vec![0; width]);
        let row = row.into_iter().map(Value::Int).collect();
        Some(Ok(Execution::Rows(Box::new(OneChunkStream::returned(
            vec![row],
        )))))
    }

    /// `fake rows`를 감싸 행 수를 세는 글(#160)이면 센 결과다. 트리 조회처럼 붙잡고, 늦추고, 실패하게 할 수 있다
    /// (`count:{안의 문장}`).
    async fn count_rows(&self, sql: &str) -> Option<Result<Execution<'static>, QueryError>> {
        let rest = sql
            .strip_prefix("SELECT COUNT(*) FROM ")
            .or_else(|| sql.strip_prefix("SELECT COUNT_BIG(*) FROM "))?;
        let wrapped = format!("SELECT * FROM {rest}");
        let (inner, wrap) = unwrap_server_view(&wrapped)?;
        if let Err(error) = self.catalog_call(format!("count:{inner}")).await {
            return Some(Err(error));
        }
        let inner = inner.trim();
        let inner = inner.strip_prefix("select ").unwrap_or(inner);
        let (rows, ..) = fake_rows(inner)?;
        Some(parse_rows(rows).map(|(total, _)| {
            let count = i64::try_from(total.min(wrap.last_id)).unwrap_or(i64::MAX);
            Execution::Rows(Box::new(OneChunkStream::returned(vec![vec![Value::Int(
                count,
            )]])))
        }))
    }

    /// 서버에서 정렬·필터(#82, #159)가 감싼 `fake rows`는 `id`로 정렬하고 거른 행을 낸다. 감싼 글이면 안의 문장과 건 것을,
    /// 아니면 그대로를 돌려준다. `refuse_server_view`가 켜져 있으면 감싼 글을 거절한다.
    fn wrapped_target<'s>(&self, sql: &'s str) -> Result<(&'s str, FakeWrap), QueryError> {
        match unwrap_server_view(sql) {
            Some(_) if self.state.refuse_server_view.load(Ordering::SeqCst) => {
                Err(QueryError::Server(server_error(
                    "42601",
                    "syntax error at or near \"dadb_result\"",
                    Some(1),
                )))
            }
            Some((inner, wrap)) => Ok((inner.trim(), wrap)),
            None => Ok((sql, FakeWrap::NONE)),
        }
    }
}

/// 앞 `select `를 뗀 글이 새 행을 다시 읽는 `SELECT`(#104, `… FROM public.fake_items WHERE …`)인지.
fn rereads_fake_items(sql: &str) -> bool {
    sql.to_ascii_lowercase()
        .contains(" from public.fake_items where ")
}

/// 글이 저장하기 전에 지금 값을 읽는 `SELECT`(#121)인지. 새 행을 다시 읽는 `SELECT`와는 잠그는 말로 가른다. `PostgreSQL`
/// 방언은 새 행을 `RETURNING`으로 읽어 이런 `SELECT`가 견줄 때뿐이다.
pub fn reads_current_item(sql: &str, dialect: SqlDialect) -> bool {
    match dialect {
        SqlDialect::Postgres | SqlDialect::Sqlite | SqlDialect::ClickHouse | SqlDialect::DuckDb => {
            rereads_fake_items(sql)
        }
        SqlDialect::MySql => rereads_fake_items(sql) && sql.ends_with(" FOR UPDATE"),
        SqlDialect::SqlServer => sql.contains(" FROM public.fake_items WITH (REPEATABLEREAD) "),
    }
}

/// `* FROM 스키마.이름` 꼴인지(앞의 `select `는 뗀 뒤다). 뒤에는 연결된 행 열기(#158)의 `WHERE` 절만 올 수 있다.
fn reads_table(sql: &str) -> bool {
    sql.strip_prefix("* FROM ")
        .map(|rest| rest.split_once(" WHERE ").map_or(rest, |(table, _)| table))
        .is_some_and(|table| table.contains('.') && !table.contains([' ', '\n']))
}

/// `fake rows N` 꼴이면 (행 수 글자, 묶음마다 기다릴 시간, 첫 묶음 뒤 묶음의 동작).
fn fake_rows(sql: &str) -> Option<(&str, Option<Duration>, LaterChunks)> {
    if let Some(rows) = sql.strip_prefix("fake slow rows ") {
        Some((rows, Some(SLOW_CHUNK_DELAY), LaterChunks::Ready))
    } else if let Some(rows) = sql.strip_prefix("fake held rows ") {
        Some((rows, None, LaterChunks::Held))
    } else if let Some(rows) = sql.strip_prefix("fake broken rows ") {
        Some((rows, None, LaterChunks::Broken))
    } else if let Some(rows) = sql.strip_prefix("* from fake_items limit ") {
        // 관계 하나를 읽는 꼴의 `fake rows`(#83 테이블 이름 추정).
        Some((rows, None, LaterChunks::Ready))
    } else if let Some(rows) = sql.strip_prefix("* from fake_items calc limit ") {
        // 같은 관계에 식 열이 든 결과(#104).
        Some((rows, None, LaterChunks::Ready))
    } else {
        sql.strip_prefix("fake rows ")
            .map(|rows| (rows, None, LaterChunks::Ready))
    }
}

/// 감싼 글이 `fake rows`에 건 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FakeWrap {
    order: FakeOrder,
    /// 이 번호까지의 행만 낸다(`id <= N` 조건).
    last_id: usize,
}

impl FakeWrap {
    const NONE: Self = Self {
        order: FakeOrder::Received,
        last_id: usize::MAX,
    };
}

/// 서버에서 정렬·필터(#82, #159)가 감싼 글(`SELECT * FROM (\n문장\n) AS dadb_result [WHERE …] [ORDER BY 열 ASC|DESC]`)이면
/// (문장, 건 것). 가짜 결과는 어느 열로 정렬해도 `id` 차례로 내고, 조건은 `dadb_result.id <= N`만 따른다.
fn unwrap_server_view(sql: &str) -> Option<(&str, FakeWrap)> {
    let rest = sql.strip_prefix("SELECT * FROM (\n")?;
    let (inner, tail) = rest.rsplit_once("\n) AS dadb_result")?;
    let (conditions, order) = tail.split_once(" ORDER BY ").unwrap_or((tail, ""));
    let last_id = conditions
        .trim_start_matches(" WHERE ")
        .split(" AND ")
        .filter_map(|condition| condition.strip_prefix("dadb_result.id <= ")?.parse().ok())
        .min();
    let wrap = FakeWrap {
        order: if order.ends_with(" DESC") {
            FakeOrder::Descending
        } else {
            FakeOrder::Received
        },
        last_id: last_id.unwrap_or(FakeWrap::NONE.last_id),
    };
    Some((inner, wrap))
}

/// `N`이나 `N lazy`를 행 수와, 끝을 다음 요청에서야 아는지로.
fn parse_rows(text: &str) -> Result<(usize, bool), QueryError> {
    let (rows, lazy_end) = match text.trim().strip_suffix(" lazy") {
        Some(rows) => (rows, true),
        None => (text.trim(), false),
    };
    let total = rows
        .parse()
        .map_err(|_| QueryError::Unexpected("fake rows 뒤에는 행 수".into()))?;
    Ok((total, lazy_end))
}

struct FakeStream {
    columns: Arc<[ColumnInfo]>,
    next: usize,
    total: usize,
    order: FakeOrder,
    delay: Option<Duration>,
    later: LaterChunks,
    /// 끝을 다음 요청에서야 아는지(`fake rows N lazy`).
    lazy_end: bool,
    /// `next_chunk`가 끝(`None`)을 돌려줬는지.
    end_read: bool,
    /// 결과를 열 때의 취소 요청 수. `stop_streams_on_cancel`이 켜져 있으면 이보다 늘었을 때 취소로 끝난다.
    cancels_at_open: usize,
    state: Arc<FakeState>,
    /// 결과를 연 연결의 깨우기 신호. 취소가 서버에 닿으면 붙잡은 묶음을 깨운다.
    conn: Arc<ConnState>,
    /// 연결의 트랜잭션 상태. 받다가 실패하면 PostgreSQL 서버처럼 트랜잭션이 실패한다(35-5).
    transaction: Arc<TransactionWatch>,
}

#[async_trait::async_trait]
impl ResultStream for FakeStream {
    fn columns(&self) -> &Arc<[ColumnInfo]> {
        &self.columns
    }

    async fn next_chunk(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        let result = self.read_chunk(limit).await;
        // 실제 드라이버처럼 트랜잭션 안에서 받다가 실패(취소 포함)하면 실패한 트랜잭션이다(35-5).
        if self.transaction.get() != TransactionStatus::Idle
            && let Some(after) = after_failure(&self.state, &result)
        {
            self.transaction.set(after);
        }
        result
    }

    fn finished(&self) -> bool {
        self.next == self.total && (!self.lazy_end || self.end_read)
    }

    fn fully_read(&self) -> bool {
        self.state.fully_read_streams.load(Ordering::SeqCst)
    }
}

impl FakeStream {
    async fn read_chunk(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        // 행 하나를 FAKE_ROW_BYTES로 센다. 합이 한도 이상이 되는 행까지 넣는다.
        self.state.chunk_requests.fetch_add(1, Ordering::SeqCst);
        if self.state.stop_streams_on_cancel.load(Ordering::SeqCst)
            && self.state.cancels.load(Ordering::SeqCst) > self.cancels_at_open
        {
            self.next = self.total;
            self.end_read = true;
            return Err(QueryError::Cancelled);
        }
        let by_bytes = limit.bytes.div_ceil(FAKE_ROW_BYTES).max(1);
        let rows = limit.rows.max(1).min(by_bytes).min(self.total - self.next);
        if rows == 0 {
            self.end_read = true;
            return Ok(None);
        }
        if let Some(delay) = self.delay {
            tokio::time::sleep(delay).await;
        }
        if self.next > 0 {
            match self.later {
                LaterChunks::Ready => {}
                LaterChunks::Held => self.wait_release().await?,
                LaterChunks::Broken => {
                    return Err(QueryError::Server(server_error(
                        "22012",
                        "division by zero",
                        None,
                    )));
                }
            }
        }
        self.state.read_rows.fetch_add(rows, Ordering::SeqCst);
        let chunk = match self.order {
            FakeOrder::Received => fake_chunk(self.next, rows),
            FakeOrder::Descending => fake_chunk_descending(self.total, self.next, rows),
        };
        self.next += rows;
        Ok(Some(chunk))
    }

    /// `FakeState.release`가 알릴 때까지 묶음을 붙잡는다. `stop_streams_on_cancel`이 켜져 있으면 결과를 연 뒤 온
    /// 취소가 서버에 닿을 때도 깨어 `Cancelled`로 끝난다. 앞서 남은 깨우기(이 결과를 열기 전의 취소)에는 끝나지 않는다.
    async fn wait_release(&mut self) -> Result<(), QueryError> {
        if !self.state.stop_streams_on_cancel.load(Ordering::SeqCst) {
            self.state.release.notified().await;
            return Ok(());
        }
        loop {
            tokio::select! {
                () = self.state.release.notified() => return Ok(()),
                () = self.conn.wake.notified() => {
                    if self.state.cancels.load(Ordering::SeqCst) > self.cancels_at_open {
                        self.next = self.total;
                        self.end_read = true;
                        return Err(QueryError::Cancelled);
                    }
                }
            }
        }
    }
}

/// `fake results`: 문장 하나가 차례로 내는 결과들.
struct ManyResults {
    current: FakeStream,
    /// `current` 뒤의 조각들.
    parts: VecDeque<String>,
}

#[async_trait::async_trait]
impl ResultStream for ManyResults {
    fn columns(&self) -> &Arc<[ColumnInfo]> {
        self.current.columns()
    }

    async fn next_chunk(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        let chunk = self.current.next_chunk(limit).await;
        if chunk.is_err() {
            self.parts.clear();
        }
        chunk
    }

    fn finished(&self) -> bool {
        self.current.finished()
    }

    async fn next_result(&mut self) -> Result<bool, QueryError> {
        while let Some(part) = self.parts.front() {
            if part == "wait" {
                let cancelled = tokio::select! {
                    () = self.current.state.release.notified() => false,
                    () = self.current.conn.wake.notified() => true,
                };
                if cancelled {
                    self.parts.clear();
                    return Err(QueryError::Cancelled);
                }
            } else if part == "endless" {
                let cancelled = tokio::select! {
                    biased;
                    () = self.current.conn.wake.notified() => true,
                    () = std::future::ready(()) => false,
                };
                if cancelled {
                    self.parts.clear();
                    return Err(QueryError::Cancelled);
                }
                self.current.next = 0;
                self.current.end_read = false;
                return Ok(true);
            } else if part == "error" {
                self.parts.clear();
                return Err(QueryError::Server(server_error(
                    "22012",
                    "division by zero",
                    None,
                )));
            } else if let Some(rows) = part.strip_prefix("rows ") {
                (self.current.total, self.current.lazy_end) = parse_rows(rows)?;
                self.current.next = 0;
                self.current.end_read = false;
                self.parts.pop_front();
                return Ok(true);
            }
            self.parts.pop_front();
        }
        Ok(false)
    }
}

/// 묶음 하나로 끝나는 결과.
struct OneChunkStream {
    columns: Arc<[ColumnInfo]>,
    chunk: Option<ResultChunk>,
}

impl OneChunkStream {
    /// `FakeWrite::Returned`: 준 행들. 열 이름은 `c1`, `c2`, …이다. 행이 없으면 열 하나의 빈 결과다.
    fn returned(rows: Vec<Vec<Value>>) -> Self {
        let width = rows.first().map_or(1, Vec::len);
        let columns: Arc<[ColumnInfo]> = (1..=width)
            .map(|ix| ColumnInfo::new(format!("c{ix}"), "text", ColumnKind::Other))
            .collect();
        let values: Vec<Value> = rows.into_iter().flatten().collect();
        let chunk = (!values.is_empty())
            .then(|| ResultChunk::new(width, values).expect("행마다 값 수가 같다"));
        Self { columns, chunk }
    }

    /// `fake tricky`: 복사와 CSV가 감싸야 하는 값(쉼표, `"`, 탭, 줄바꿈), 한글, NULL, `timestamptz`가 든 3행.
    fn tricky() -> Self {
        let at = TimestampTz::from_utc(
            Date::from_ymd(2026, 11, 21).expect("있는 날짜다"),
            Time::from_hms_micro(2, 2, 53, 0).expect("있는 시각이다"),
        )
        .expect("범위 안의 시각이다");
        let values = vec![
            Value::Int(1),
            Value::Text("a,b \"q\"\t탭\n줄".into()),
            Value::Decimal("1234.50".into()),
            Value::TimestampTz(at),
            Value::Int(2),
            Value::Text("한글 값".into()),
            Value::Null,
            Value::Null,
            Value::Int(3),
            Value::Null,
            Value::Decimal("-0.5".into()),
            Value::TimestampTz(at),
        ];
        Self {
            columns: Arc::from([
                ColumnInfo::new("id", "int8", ColumnKind::Int),
                ColumnInfo::new("memo", "text", ColumnKind::Text),
                ColumnInfo::new("amount", "numeric", ColumnKind::Decimal),
                ColumnInfo::new("at", "timestamptz", ColumnKind::TimestampTz),
            ]),
            chunk: Some(ResultChunk::new(4, values).expect("값 12개는 열 4개로 나누어떨어진다")),
        }
    }

    /// `fake big`: 값 패널 한도(`VIEW_LIMITS`)를 조금 넘는 한 줄 글자, 한도 안의 한 줄 JSON(정리하면 여러 줄),
    /// 한도를 조금 넘는 바이트열, 짧은 글자 1행.
    fn big() -> Self {
        let text = "lorem ipsum dolor ".repeat(VIEW_LIMITS.text_bytes / 18 + 10);
        let mut json = String::from("[");
        let mut id = 0;
        while json.len() < VIEW_LIMITS.text_bytes - 100 {
            id += 1;
            if id > 1 {
                json.push(',');
            }
            let _ = write!(json, r#"{{"id":{id},"name":"user{id}","tags":["a","b"]}}"#);
        }
        json.push(']');
        let bytes: Box<[u8]> = (0..VIEW_LIMITS.bytes + 100)
            .map(|ix| u8::try_from(ix % 256).unwrap_or(0))
            .collect();
        let values = vec![
            Value::Text(text.into()),
            Value::Json(json.into()),
            Value::Bytes(bytes),
            Value::Text("small".into()),
        ];
        Self {
            columns: Arc::from([
                ColumnInfo::new("big_text", "text", ColumnKind::Text),
                ColumnInfo::new("big_json", "jsonb", ColumnKind::Json),
                ColumnInfo::new("big_bytes", "bytea", ColumnKind::Bytes),
                ColumnInfo::new("small", "text", ColumnKind::Text),
            ]),
            chunk: Some(ResultChunk::new(4, values).expect("값 4개는 열 4개로 나누어떨어진다")),
        }
    }
}

/// 묶음 하나를 낸 뒤 다음 요청에서 그 연결이 취소될 때까지 기다리고 `Cancelled`다(`FakeWrite::ReturnedThenWait`).
struct StuckStream {
    first: OneChunkStream,
    /// 아직 기다리지 않았으면 깨우기 신호.
    conn: Option<Arc<ConnState>>,
}

#[async_trait::async_trait]
impl ResultStream for StuckStream {
    fn columns(&self) -> &Arc<[ColumnInfo]> {
        self.first.columns()
    }

    async fn next_chunk(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        if let Some(chunk) = self.first.next_chunk(limit).await? {
            return Ok(Some(chunk));
        }
        match self.conn.take() {
            Some(conn) => {
                conn.wake.notified().await;
                Err(QueryError::Cancelled)
            }
            None => Ok(None),
        }
    }

    fn finished(&self) -> bool {
        self.conn.is_none()
    }
}

#[async_trait::async_trait]
impl ResultStream for OneChunkStream {
    fn columns(&self) -> &Arc<[ColumnInfo]> {
        &self.columns
    }

    async fn next_chunk(&mut self, _: ChunkLimit) -> Result<Option<ResultChunk>, QueryError> {
        Ok(self.chunk.take())
    }

    fn finished(&self) -> bool {
        self.chunk.is_none()
    }
}

fn server_error(sqlstate: &str, message: &str, position: Option<u32>) -> ServerError {
    ServerError {
        sqlstate: sqlstate.into(),
        message: message.into(),
        detail: None,
        hint: None,
        position,
        native_code: None,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use dadb_core::{
        AccessMode, ColumnKey, ConnectionConfig, Ddl, DdlGap, DdlTarget, Driver, GroupParent,
        IndexKey, LoginMethod, NameScope, NetworkTarget, Nullability, ObjectDetail, ObjectGroup,
        ObjectInfo, ObjectScope, Password, QueryError, RelationDetails, RelationKind, Route,
        RoutineKind, Target, TlsMode, TransactionStatus,
    };

    use super::FakeDriver;
    use crate::query_state::CHUNK;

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

    #[tokio::test]
    async fn fake_catalog_returns_fixture() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let mut conn = driver.connect(&config()).await.unwrap();

        let schemas: Vec<String> = conn
            .schemas()
            .await
            .unwrap()
            .into_iter()
            .map(|schema| schema.name.into())
            .collect();
        let relations: Vec<(String, RelationKind)> = conn
            .relations("public")
            .await
            .unwrap()
            .into_iter()
            .map(|relation| (relation.name.into(), relation.kind))
            .collect();
        let columns = conn.columns("public", "users").await.unwrap();
        let broken = conn.relations("broken").await;

        assert_eq!(schemas, ["audit", "public"]);
        assert_eq!(
            relations,
            [
                ("active_users".to_owned(), RelationKind::View),
                ("orders".to_owned(), RelationKind::Table),
                ("users".to_owned(), RelationKind::Table),
            ]
        );
        let summary: Vec<(&str, &str, Nullability, ColumnKey)> = columns
            .iter()
            .map(|c| (&*c.name, &*c.type_name, c.nullability, c.key))
            .collect();
        assert_eq!(
            summary,
            [
                ("id", "int8", Nullability::NotNull, ColumnKey::Primary),
                ("email", "text", Nullability::NotNull, ColumnKey::Plain),
                ("note", "text", Nullability::Nullable, ColumnKey::Plain),
            ]
        );
        assert!(
            matches!(&broken, Err(QueryError::Server(err)) if &*err.sqlstate == "42501"),
            "{broken:?}"
        );
        assert_eq!(
            *state.catalog_calls.lock().unwrap(),
            [
                "schemas",
                "relations:public",
                "columns:public.users",
                "relations:broken"
            ]
        );
    }

    /// 시험이 넣은 묶음 표와 객체를 그대로 돌려준다. 넣지 않은 자리는 비어 있다.
    #[tokio::test]
    async fn fake_objects_return_what_the_test_set() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let function = ObjectInfo {
            name: Some("touch".into()),
            detail: ObjectDetail::Routine {
                kind: RoutineKind::Function,
                arguments: "integer".into(),
            },
        };
        let index = ObjectInfo {
            name: Some("users_pkey".into()),
            detail: ObjectDetail::Index {
                key: IndexKey::Primary,
                columns: Box::new(["id".into()]),
            },
        };
        {
            let mut catalog = state.catalog.lock().unwrap();
            catalog
                .groups
                .insert(GroupParent::Schema, &[ObjectGroup::Functions]);
            catalog.groups.insert(
                GroupParent::Relation(RelationKind::Table),
                &[ObjectGroup::Indexes, ObjectGroup::Triggers],
            );
            catalog.set_objects(
                ObjectScope::Schema("public"),
                ObjectGroup::Functions,
                vec![function.clone()],
            );
            catalog.set_objects(
                ObjectScope::Relation {
                    schema: "public",
                    relation: "users",
                },
                ObjectGroup::Indexes,
                vec![index.clone()],
            );
        }
        let mut conn = driver.connect(&config()).await.unwrap();

        let users = ObjectScope::Relation {
            schema: "public",
            relation: "users",
        };
        assert_eq!(
            conn.object_groups(GroupParent::Relation(RelationKind::Table)),
            [ObjectGroup::Indexes, ObjectGroup::Triggers]
        );
        assert_eq!(
            conn.object_groups(GroupParent::Relation(RelationKind::View)),
            [] as [ObjectGroup; 0]
        );
        assert_eq!(
            conn.objects(ObjectScope::Schema("public"), ObjectGroup::Functions)
                .await
                .unwrap(),
            [function]
        );
        assert_eq!(
            conn.objects(users, ObjectGroup::Indexes).await.unwrap(),
            [index]
        );
        assert_eq!(
            conn.objects(users, ObjectGroup::Triggers).await.unwrap(),
            [] as [ObjectInfo; 0]
        );
        let broken = conn
            .objects(ObjectScope::Schema("broken"), ObjectGroup::Functions)
            .await;
        assert!(
            matches!(&broken, Err(QueryError::Server(err)) if &*err.sqlstate == "42501"),
            "{broken:?}"
        );
        assert_eq!(
            *state.catalog_calls.lock().unwrap(),
            [
                "objects:public:Functions",
                "objects:public.users:Indexes",
                "objects:public.users:Triggers",
                "objects:broken:Functions",
            ]
        );
    }

    /// 시험이 넣은 DDL·관계 정보·이름 범위를 그대로 돌려준다. 넣지 않은 대상은 없는 것이다.
    #[tokio::test]
    async fn fake_ddl_and_details_return_what_the_test_set() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let details = RelationDetails {
            columns: Vec::new(),
            estimated_rows: Some(3),
            sizes: None,
            storage: Some("heap".into()),
            comment: None,
        };
        let users = DdlTarget::Relation {
            schema: "public",
            name: "users",
            kind: RelationKind::Table,
        };
        let touch = DdlTarget::Object {
            scope: ObjectScope::Schema("public"),
            group: ObjectGroup::Functions,
            name: "touch",
            arguments: Some("integer"),
        };
        {
            let mut catalog = state.catalog.lock().unwrap();
            catalog.set_ddl(users, Ddl::Text("CREATE TABLE public.users ();".into()));
            catalog.set_ddl(touch, Ddl::Unavailable(DdlGap::Unsupported));
            catalog
                .details
                .insert(("public".into(), "users".into()), details.clone());
            catalog
                .name_scopes
                .insert(ObjectGroup::Triggers, NameScope::Schema);
        }
        let mut conn = driver.connect(&config()).await.unwrap();

        assert_eq!(
            conn.ddl(users).await.unwrap(),
            Ddl::Text("CREATE TABLE public.users ();".into())
        );
        assert_eq!(
            conn.ddl(touch).await.unwrap(),
            Ddl::Unavailable(DdlGap::Unsupported)
        );
        let other = DdlTarget::Object {
            scope: ObjectScope::Schema("public"),
            group: ObjectGroup::Functions,
            name: "touch",
            arguments: Some("text"),
        };
        assert_eq!(
            conn.ddl(other).await.unwrap(),
            Ddl::Missing,
            "인자가 다르다"
        );
        assert_eq!(
            conn.relation_details("public", "users").await.unwrap(),
            Some(details)
        );
        assert_eq!(conn.relation_details("public", "nope").await.unwrap(), None);
        // 넣지 않은 묶음은 높이를 따른다.
        assert_eq!(conn.name_scope(ObjectGroup::Triggers), NameScope::Schema);
        assert_eq!(conn.name_scope(ObjectGroup::Indexes), NameScope::Relation);
        assert_eq!(conn.name_scope(ObjectGroup::Sequences), NameScope::Schema);
        let broken = conn.relation_details("broken", "t").await;
        assert!(
            matches!(&broken, Err(QueryError::Server(err)) if &*err.sqlstate == "42501"),
            "{broken:?}"
        );
        assert_eq!(
            *state.catalog_calls.lock().unwrap(),
            [
                "ddl:public.users",
                "ddl:public:Functions:touch(integer)",
                "ddl:public:Functions:touch(text)",
                "details:public.users",
                "details:public.nope",
                "details:broken.t",
            ]
        );
    }

    #[tokio::test]
    async fn fake_search_path_returns_fixture() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let mut conn = driver.connect(&config()).await.unwrap();

        let path: Vec<String> = conn
            .search_path()
            .await
            .unwrap()
            .into_iter()
            .map(|schema| schema.name.into())
            .collect();

        assert_eq!(path, ["public"]);
        assert_eq!(*state.catalog_calls.lock().unwrap(), ["search_path"]);
    }

    /// 붙잡은 조회는 부른 것을 남기고 풀 때까지 답하지 않는다. 풀면 답한다.
    #[tokio::test]
    async fn held_catalog_call_answers_after_release() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let mut conn = driver.connect(&config()).await.unwrap();
        state.hold_catalog_calls.store(true, Ordering::SeqCst);

        let mut call = std::pin::pin!(conn.schemas());
        let early = tokio::time::timeout(Duration::from_millis(100), call.as_mut()).await;
        assert!(early.is_err(), "풀기 전에 답했다");
        assert_eq!(*state.catalog_calls.lock().unwrap(), ["schemas"]);

        state.release_catalog_calls();
        let answered = tokio::time::timeout(Duration::from_secs(5), call).await;
        assert!(matches!(answered, Ok(Ok(_))), "{answered:?}");
    }

    /// 붙잡은 취소 요청은 바로 세고, 풀 때까지 끝나지 않는다. 풀면 끝난다.
    #[tokio::test]
    async fn held_cancel_counts_then_waits_for_release() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let conn = driver.connect(&config()).await.unwrap();
        let cancel = conn.cancel_handle();
        state.hold_cancels.store(true, Ordering::SeqCst);

        let mut sent = std::pin::pin!(cancel.cancel());
        let early = tokio::time::timeout(Duration::from_millis(100), sent.as_mut()).await;
        assert!(early.is_err(), "풀기 전에 끝났다");
        assert_eq!(state.cancels.load(Ordering::SeqCst), 1);

        state.release_cancels();
        let done = tokio::time::timeout(Duration::from_secs(5), sent).await;
        assert!(matches!(done, Ok(Ok(()))), "{done:?}");
    }

    /// 쉬는 연결에 닿은 취소는 다음 문장을 멈추지 않는다(22-7). 실제 서버도 그 취소를 버린다. 세션은 문장 전에
    /// `reset`을 부른다. `reset` 뒤에 온 취소는 그 문장을 멈춘다.
    #[tokio::test]
    async fn fake_cancel_on_idle_connection_is_dropped() {
        let driver = FakeDriver::default();
        let mut conn = driver.connect(&config()).await.unwrap();
        let cancel = conn.cancel_handle();

        cancel.cancel().await.unwrap();
        cancel.reset();
        let still_running =
            tokio::time::timeout(Duration::from_millis(200), conn.execute("fake sleep"))
                .await
                .is_err();
        assert!(still_running, "쉬는 연결의 취소가 다음 문장을 멈췄다");

        cancel.reset();
        cancel.cancel().await.unwrap();
        let after_reset =
            tokio::time::timeout(Duration::from_secs(5), conn.execute("fake sleep")).await;
        assert!(
            matches!(after_reset, Ok(Err(QueryError::Cancelled))),
            "{after_reset:?}"
        );
    }

    /// 취소가 실패하게 하면 서버에 닿지 못했다고 돌려준다(22-14).
    #[tokio::test]
    async fn failing_cancel_is_unreachable() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let conn = driver.connect(&config()).await.unwrap();
        state.cancel_fails.store(true, Ordering::SeqCst);

        let result = conn.cancel_handle().cancel().await;

        assert!(
            matches!(result, Err(dadb_core::CancelError::Unreachable(_))),
            "{result:?}"
        );
    }

    /// `stop_streams_on_cancel`이 켜져 있으면 `fake held rows`가 붙잡은 묶음은 서버에 닿은 취소에 `Cancelled`로
    /// 끝난다. 결과를 열기 전의 취소가 남긴 깨우기에는 끝나지 않는다(#102).
    #[tokio::test]
    async fn held_chunk_ends_on_cancel_when_streams_stop() {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let mut conn = driver.connect(&config()).await.unwrap();
        let cancel = conn.cancel_handle();
        state.stop_streams_on_cancel.store(true, Ordering::SeqCst);
        cancel.cancel().await.unwrap();
        let Ok(dadb_core::Execution::Rows(mut stream)) = conn.execute("fake held rows 3000").await
        else {
            panic!("결과를 연다");
        };
        assert!(matches!(stream.next_chunk(CHUNK).await, Ok(Some(_))));

        let mut held = std::pin::pin!(stream.next_chunk(CHUNK));
        let early = tokio::time::timeout(Duration::from_millis(100), held.as_mut()).await;
        assert!(early.is_err(), "결과를 열기 전의 취소에 끝났다");

        cancel.cancel().await.unwrap();
        let ended = tokio::time::timeout(Duration::from_secs(5), held).await;
        assert!(
            matches!(ended, Ok(Err(QueryError::Cancelled))),
            "{:?}",
            ended.map(|chunk| chunk.map(|chunk| chunk.is_some()))
        );
    }

    /// 트랜잭션 문장과 트랜잭션 안의 에러가 PostgreSQL 서버처럼 상태를 바꾼다. 읽기 전용이어도 된다.
    #[tokio::test]
    async fn fake_transaction_follows_begin_commit_and_error() {
        for access in [AccessMode::ReadWrite, AccessMode::ReadOnly] {
            let mut conn = FakeDriver::default()
                .connect(&ConnectionConfig { access, ..config() })
                .await
                .unwrap();
            let watch = conn.transaction_watch();
            assert_eq!(watch.get(), TransactionStatus::Idle);

            let mut step = async |sql: &str, expected: TransactionStatus| {
                let _ = conn.execute(sql).await;
                assert_eq!(watch.get(), expected, "{access:?} {sql}");
            };
            step("fake error", TransactionStatus::Idle).await;
            step("begin", TransactionStatus::InTransaction).await;
            step("fake error", TransactionStatus::Failed).await;
            step("rollback", TransactionStatus::Idle).await;
            step("start transaction", TransactionStatus::InTransaction).await;
            step("commit", TransactionStatus::Idle).await;
        }
    }

    /// 저장점 문장(#71)은 PostgreSQL 서버처럼 트랜잭션 안에서만 받고, `rollback to`는 실패한 트랜잭션을 되살린다.
    #[tokio::test]
    async fn fake_savepoints_follow_postgres() {
        let mut conn = FakeDriver::default().connect(&config()).await.unwrap();
        let watch = conn.transaction_watch();
        let mut step = async |sql: &str, ok: bool, expected: TransactionStatus| {
            let result = conn.execute(sql).await;
            assert_eq!(result.is_ok(), ok, "{sql}");
            assert_eq!(watch.get(), expected, "{sql}");
        };
        step("SAVEPOINT dadb_edit", false, TransactionStatus::Idle).await;
        step(
            "ROLLBACK TO SAVEPOINT dadb_edit",
            false,
            TransactionStatus::Idle,
        )
        .await;
        step("BEGIN", true, TransactionStatus::InTransaction).await;
        step(
            "SAVEPOINT dadb_edit",
            true,
            TransactionStatus::InTransaction,
        )
        .await;
        step("fake error", false, TransactionStatus::Failed).await;
        step(
            "RELEASE SAVEPOINT dadb_edit",
            false,
            TransactionStatus::Failed,
        )
        .await;
        step(
            "ROLLBACK TO SAVEPOINT dadb_edit",
            true,
            TransactionStatus::InTransaction,
        )
        .await;
        step(
            "RELEASE SAVEPOINT dadb_edit",
            true,
            TransactionStatus::InTransaction,
        )
        .await;
        step("COMMIT", true, TransactionStatus::Idle).await;
    }
}
