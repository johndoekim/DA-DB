//! 드라이버가 구현하는 trait. 화면은 이 trait으로만 DB를 다룬다.
//!
//! 드라이버 구현은 tokio 런타임 안에서 부른다고 본다. PostgreSQL 드라이버는 연결마다 소켓을
//! 맡는 작업을 tokio에 띄우므로 런타임 밖에서 부르면 동작하지 않는다.

use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use crate::activity::{Activity, SessionKey, SessionStop, SessionTools, StopOutcome};
use crate::backup::{BackupTools, ProductVersion};
use crate::catalog::{
    ColumnMeta, Ddl, DdlTarget, GroupParent, NameScope, ObjectGroup, ObjectInfo, ObjectScope,
    RelationDetails, RelationInfo, SchemaInfo,
};
use crate::connection::{ConnectionConfig, LoginMethod, TargetKind};
use crate::database::{DatabaseInfo, DatabaseWatch, OtherDatabases};
use crate::error::{CancelError, ConnectError, CreateFileError, QueryError};
use crate::find_name::{FoundName, NameQuery};
use crate::links::ReferencingKey;
use crate::maintenance::MaintenanceTool;
use crate::message::MessageLog;
use crate::outline::SchemaOutline;
use crate::plan::PlanMode;
use crate::result::{ColumnInfo, ColumnOrigin, OriginName, ResultChunk};
use crate::schema_map::SchemaMap;
use crate::server_status::{StatusGraph, StatusSample};
use crate::sql_check::SqlDialect;
use crate::table_design::TableShape;
use crate::transaction::{CommitMode, TransactionWatch};

/// DB 종류 하나의 드라이버.
#[async_trait::async_trait]
pub trait Driver: Send + Sync {
    /// 드라이버를 구분하는 이름(예: `postgres`). 연결 목록 파일에 쓴다.
    fn id(&self) -> &'static str;

    /// 화면에 보일 DB 이름(예: `PostgreSQL`).
    fn name(&self) -> &'static str;

    /// 연결 설정의 모양과 새 연결 폼의 처음 값. 화면은 이 모양대로 입력 칸을 그린다.
    fn target_form(&self) -> TargetForm;

    /// 이 DB의 SQL 방언. 화면은 실행 전 판별([`crate::find_risks`] 등)에 이 값을 넘긴다.
    fn dialect(&self) -> SqlDialect;

    /// 서버에 연결한다.
    ///
    /// `config.access`가 [`AccessMode::ReadOnly`](crate::AccessMode::ReadOnly)면 DB가 쓰기를 거절하게
    /// 걸고, 걸렸는지 확인한 뒤에 연결을 돌려준다. 확인하지 못하면 쓰기가 되는 연결을 돌려주지 않고
    /// [`ConnectError::ReadOnlyNotApplied`]로 실패한다.
    ///
    /// # Errors
    ///
    /// 서버에 닿지 못하면 [`ConnectError::Unreachable`], 서버가 거절하면 [`ConnectError::Rejected`],
    /// TLS 연결이나 인증서 검증에 실패하면 [`ConnectError::Tls`], 읽기 전용을 걸지 못하면
    /// [`ConnectError::ReadOnlyNotApplied`].
    async fn connect(&self, config: &ConnectionConfig)
    -> Result<Box<dyn Connection>, ConnectError>;

    /// 트랜잭션 안에서 `sql`을 취소해도 트랜잭션이 남고 그 앞의 일도 그대로인지(#63, 54-3). 화면은 트랜잭션 안의 열린
    /// 결과를 닫을 때 이 값이 참이면 취소하고, 거짓이면 남은 행을 받아서 버린다. 쓰기 결과는 이 값과 상관없이 취소하지
    /// 않는다(쓰기를 잃는다).
    ///
    /// 기본값은 거짓(받아서 버린다, 안전 쪽)이다. MySQL·SQLite·SQL Server는 취소가 그 문장만 멈춰 늘 참이다. PostgreSQL
    /// 서버는 트랜잭션 안의 취소가 트랜잭션 전체를 실패시키므로, 드라이버가 저장점으로 되돌릴 수 있는 읽기만 참이다
    /// (#122).
    fn cancel_keeps_transaction(&self, sql: &str) -> bool {
        let _ = sql;
        false
    }

    /// `path`에 빈 DB 파일을 새로 만든다. 파일 DB 드라이버만 구현한다. 사용자가 새 파일을 고를 때만 부르고,
    /// 연결할 때는 부르지 않는다(없는 파일로 연결하면 거절한다).
    ///
    /// 이미 있는 파일은 건드리지 않고 거절한다. 사용자가 OS 저장 창에서 바꾸기를 골라도 그렇다.
    ///
    /// # Errors
    ///
    /// 파일 DB 드라이버가 아니면 [`CreateFileError::Unsupported`](기본값), 파일이 이미 있으면
    /// [`CreateFileError::Exists`], 만들거나 쓰지 못하면 [`CreateFileError::Io`].
    async fn create_file(&self, path: &Path) -> Result<(), CreateFileError> {
        let _ = path;
        Err(CreateFileError::Unsupported)
    }

    /// DB의 기본 도구로 백업하고 복원하는 방법(#171). 그런 도구가 없으면 없다(기본값).
    fn backup_tools(&self) -> Option<&dyn BackupTools> {
        None
    }
}

/// 드라이버가 받는 연결 설정의 모양.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetForm {
    /// 네트워크 서버: 호스트, 포트, 사용자, 비밀번호, DB, TLS. 새 연결 폼의 처음 값을 함께 준다.
    Network(NetworkDefaults),
    /// 파일 DB: 경로.
    File,
}

impl TargetForm {
    /// 모양의 종류.
    #[must_use]
    pub fn kind(self) -> TargetKind {
        match self {
            Self::Network(_) => TargetKind::Network,
            Self::File => TargetKind::File,
        }
    }
}

/// 호스트 칸에 적을 수 있는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostForm {
    /// 서버의 이름이나 주소.
    Address,
    /// 서버의 이름이나 주소, 또는 `서버\인스턴스`(#181). 인스턴스를 적으면 드라이버가 포트를 찾으므로 포트 칸을 쓰지 않는다.
    AddressOrInstance,
}

/// 클라이언트 인증서로 연결할 수 있는 드라이버인지(#182).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientCertSupport {
    /// 받지 않는다. 화면은 인증서 칸을 그리지 않는다.
    Unsupported,
    /// 받는다.
    Supported,
}

/// 네트워크 서버 연결 폼의 처음 값.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkDefaults {
    /// 포트.
    pub port: u16,
    /// 사용자 이름.
    pub user: &'static str,
    /// DB 이름. 빈 값이면 기본 DB 없이 연결한다.
    pub database: &'static str,
    /// 이 OS에서 받는 로그인 방법(#181). 첫 값이 새 연결의 처음 값이다. 하나면 화면은 고르는 상자를 그리지 않는다.
    pub logins: &'static [LoginMethod],
    /// 호스트 칸에 적을 수 있는 것.
    pub host: HostForm,
    /// 클라이언트 인증서를 받는지.
    pub client_cert: ClientCertSupport,
}

/// 서버와 주고받는 내용이 암호화되는지. 설정한 모드가 아니라 실제로 맺은 연결의 값이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    /// 암호화하지 않는다.
    Plain,
    /// TLS로 암호화한다.
    Tls,
    /// 네트워크를 거치지 않는다(파일 DB). 암호화 표시가 필요 없다.
    Local,
}

/// 서버와의 연결 하나.
#[async_trait::async_trait]
pub trait Connection: Send {
    /// 이 연결이 실제로 암호화됐는지. "가능하면" 모드는 서버에 따라 평문이 될 수 있어서 화면에 보인다.
    fn transport(&self) -> Transport;

    /// 서버의 제품과 버전(#171). 서버에 맞는 백업 도구를 고를 때 쓴다. 알려 주지 않는 드라이버면 없다.
    fn server_version(&self) -> Option<ProductVersion> {
        None
    }

    /// 실행 중인 쿼리를 다른 작업에서 멈출 때 쓰는 핸들. 실행하기 전에 받아 둔다.
    ///
    /// 결과 스트림이 연결을 빌리고 있는 동안에도 부를 수 있도록 연결과 따로 둔다.
    fn cancel_handle(&self) -> Arc<dyn CancelHandle>;

    /// 이 연결의 트랜잭션 상태를 읽는 칸. 연결할 때 만들고 연결이 있는 동안 같은 칸이다.
    ///
    /// 취소 핸들처럼 연결과 따로 둔다. 화면이 다른 스레드에서, 결과 스트림이 연결을 빌리는 동안에도 읽는다.
    ///
    /// 드라이버는 [`Connection::execute`]와 [`ResultStream::next_chunk`]가 돌아오기 전에 칸을 그 응답까지의
    /// 상태로 맞춘다. 에러를 돌려줄 때도 그렇다. 다만 다 받지 않은 결과를 버린 뒤 드라이버가 뒤에서 남은 응답을
    /// 받으면, 그 응답의 상태는 나중에 맞춰질 수 있다.
    fn transaction_watch(&self) -> Arc<TransactionWatch>;

    /// 이 연결이 지금 쓰는 DB의 이름을 읽는 칸(#161). 연결할 때 만들고 연결이 있는 동안 같은 칸이다. DB를 바꾸는 문장(SQL
    /// Server의 `USE`)이 있으면 드라이버가 따라 바꾼다. 그럴 수 없는 드라이버는 칸을 주지 않는다. 틀린 이름을 보이느니
    /// 보이지 않는다. 기본값은 주지 않음이다.
    fn database_watch(&self) -> Option<Arc<DatabaseWatch>> {
        None
    }

    /// 실행하는 동안 서버가 보낸 메시지를 담는 칸(#155). 연결할 때 만들고 연결이 있는 동안 같은 칸이다.
    ///
    /// 드라이버는 메시지를 받은 대로 넣는다. [`Connection::execute`]와 [`ResultStream`]의 호출은 그 응답까지의 메시지를 넣은
    /// 뒤에 돌아온다. 기본은 `None`이다(메시지를 보내지 않는 DB).
    fn message_log(&self) -> Option<Arc<MessageLog>> {
        None
    }

    /// 방금 끝난 문장의 경고를 서버에 물어 [`Connection::message_log`]에 넣는다(#155). 경고의 수만 알려 주는 DB(MySQL)가
    /// 구현한다. 물을 것이 없으면 왕복하지 않는다. 기본은 아무 일도 하지 않는다.
    ///
    /// `next`는 이어서 보낼 문장이다. 묻는 일이 그 문장이 읽을 값(MySQL `ROW_COUNT()`)을 바꾸면 묻지 않는다.
    ///
    /// # Errors
    ///
    /// 묻지 못하면 그 에러. 문장은 이미 끝났으므로 부르는 쪽은 결과를 실패로 보지 않는다.
    async fn fetch_warnings(&mut self, next: Option<&str>) -> Result<(), QueryError> {
        let _ = next;
        Ok(())
    }

    /// 지금 커밋 방식. 연결할 때 [`ConnectionConfig::commit`]으로 시작한다.
    fn commit_mode(&self) -> CommitMode;

    /// 커밋 방식을 바꾼다(#63). 열린 결과가 연결을 빌리는 동안에는 부를 수 없다. 열린 트랜잭션은 그대로 둔다
    /// (MySQL 서버는 자동 커밋으로 바꾸며 열린 트랜잭션을 커밋한다. 화면은 트랜잭션이 열려 있으면 자동으로
    /// 바꾸지 않는다).
    ///
    /// # Errors
    ///
    /// 서버에 알리지 못하면(MySQL `SET autocommit`) 그 에러. 그때 커밋 방식은 그대로다.
    async fn set_commit_mode(&mut self, mode: CommitMode) -> Result<(), QueryError>;

    /// 연결을 버리기 직전에 서버에 끝 인사를 한다(MySQL `COM_QUIT`, #75). 서버가 연결을 비정상 끊김으로 세지 않게
    /// 한다. 기본 구현은 아무것도 하지 않는다(PostgreSQL 드라이버는 연결을 버리면 스스로 인사한다).
    ///
    /// 열린 결과가 남았으면 서버가 아직 보내는 중이라 인사하지 않아도 된다. 실패해도 알리지 않는다. 부르는 쪽은 짧은
    /// 한도로 기다린 뒤 연결을 버린다.
    async fn close(&mut self) {}

    /// 문장 하나를 실행한다.
    ///
    /// 열이 있는 결과는 [`Execution::Rows`]로 돌려주고, 행은 [`ResultStream::next_chunk`]로 당겨
    /// 받는다. 열이 없는 문장(UPDATE, CREATE 등)은 끝까지 실행한 뒤 [`Execution::Command`]로
    /// 돌려준다. 결과 스트림이 연결을 빌리므로 한 연결에는 결과가 하나만 열린다.
    ///
    /// 열이 있는 결과라도 서버가 첫 응답을 보낼 때까지 이 호출이 기다릴 수 있다. PostgreSQL 서버는
    /// 출력 버퍼(약 8KB)가 차거나 문장이 끝날 때 응답을 보내므로, 작은 행을 천천히 내는 쿼리는 첫
    /// 행이 일찍 만들어져도 문장이 끝날 때까지 이 호출에서 기다린다. 어느 쪽이든
    /// [`CancelHandle::cancel`]로 멈출 수 있다.
    ///
    /// # Errors
    ///
    /// 취소되면 [`QueryError::Cancelled`], 서버 에러는 [`QueryError::Server`], 연결이 끊기면
    /// [`QueryError::ConnectionLost`], 드라이버가 처리하지 못한 응답이면 [`QueryError::Unexpected`].
    async fn execute(&mut self, sql: &str) -> Result<Execution<'_>, QueryError>;

    /// 문장 하나의 실행 계획을 묻는다(#163). 답은 보통 결과처럼 행으로 온다. 화면은 그 행을
    /// [`QueryPlan::read`](crate::QueryPlan::read)로 읽고, 읽지 못하면 행을 그대로 보인다. 행은 서버가 준 그대로다.
    ///
    /// [`PlanMode::Estimate`]는 문장을 실행하지 않는다. 쓰기 문장이어도 데이터가 그대로여야 한다. 다만 서버가 계획을 짜면서
    /// 문장 안의 함수를 부를 수 있다(MySQL의 `FROM` 안 서브쿼리 등).
    /// [`PlanMode::Measure`]는 문장을 실제로 실행하고 그 결과는 버린다. 부르는 쪽이 읽기 문장만 보낸다
    /// ([`plan_gap`](crate::plan_gap)). 재지 못하는 DB는 어림한 계획을 준다.
    ///
    /// 계획을 얻으려고 세션 설정을 바꾸는 드라이버는 실패하거나 취소돼도 다음 문장 앞에서 되돌린다.
    ///
    /// # Errors
    ///
    /// [`Connection::execute`]와 같다. 에러 위치([`ServerError::position`](crate::ServerError::position))는 `sql`의 위치다.
    async fn explain(&mut self, sql: &str, mode: PlanMode) -> Result<Execution<'_>, QueryError>;

    /// 스키마 목록. 이름순이고, 시스템 스키마는 드라이버가 뺀다(무엇이 시스템 스키마인지는 DB마다 다르다).
    ///
    /// 화면은 메타데이터를 트리 전용 연결에서만 부른다. 결과 스트림이 연결을 빌리므로 결과가 열린
    /// 연결에서는 부를 수 없다. [`CancelHandle::cancel`]로 멈출 수 있다.
    ///
    /// # Errors
    ///
    /// [`Connection::execute`]와 같다. 취소되면 [`QueryError::Cancelled`].
    async fn schemas(&mut self) -> Result<Vec<SchemaInfo>, QueryError>;

    /// 이 연결에서 보이지 않는 다른 DB가 서버에 있을 수 있는지(#161). 연결을 맺은 뒤 바뀌지 않는다. 기본값은 없음이다.
    fn other_databases(&self) -> OtherDatabases {
        OtherDatabases::None
    }

    /// 이 연결 설정에서 DB 이름만 바꿔 연결할 수 있는 서버의 다른 DB(#161). 이름순이다. 지금 쓰는 DB, 시스템 DB, 이 계정이
    /// 들어갈 수 없는 DB는 드라이버가 뺀다. [`Connection::other_databases`]가 [`OtherDatabases::Listed`]일 때만 부른다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다.
    async fn databases(&mut self) -> Result<Vec<DatabaseInfo>, QueryError> {
        Ok(Vec::new())
    }

    /// 스키마 안의 관계(테이블, 파티션 테이블의 부모, 뷰, 구체화 뷰, 외부 테이블). 이름순이다. 파티션은
    /// 수천 개가 될 수 있어 넣지 않는다. 없는 스키마는 빈 목록이다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다.
    async fn relations(&mut self, schema: &str) -> Result<Vec<RelationInfo>, QueryError>;

    /// 관계의 열. 테이블에 정의된 순서다. 지운 열과 시스템 열은 넣지 않는다. 없는 스키마나 관계는 빈
    /// 목록이다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다.
    async fn columns(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Vec<ColumnMeta>, QueryError>;

    /// 스키마 없이 쓴 이름을 서버가 찾는 스키마. 찾는 순서대로다. 없는 스키마와 늘 먼저 찾는 시스템
    /// 스키마(PostgreSQL 서버는 `pg_catalog`)는 넣지 않는다. 자동완성이 짧은 이름으로 낼 관계를 정할 때 쓴다.
    ///
    /// 이 연결의 설정이다. 다른 연결에서 바꾼 설정(에디터 연결의 `SET search_path`)은 보이지 않는다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다.
    async fn search_path(&mut self) -> Result<Vec<SchemaInfo>, QueryError>;

    /// `parent` 아래에 트리가 보일 객체 묶음과 그 순서. 이 DB에 없는 종류는 넣지 않는다(SQLite에는 함수가
    /// 없다 등). 화면은 여기 없는 묶음을 [`Connection::objects`]로 부르지 않는다.
    ///
    /// 연결을 맺은 뒤 바뀌지 않는다. 서버 종류에 따라 다를 수 있다(MariaDB에만 시퀀스가 있다).
    fn object_groups(&self, parent: GroupParent) -> &'static [ObjectGroup];

    /// `scope` 안의 `group` 객체. 이름순이고 이름이 없는 것은 뒤다. 없는 스키마나 관계, 그 자리에 없는
    /// 묶음은 빈 목록이다. 정보([`ObjectInfo::detail`])는 늘 `group`의 것이다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다.
    async fn objects(
        &mut self,
        scope: ObjectScope<'_>,
        group: ObjectGroup,
    ) -> Result<Vec<ObjectInfo>, QueryError>;

    /// `schema`의 `relation`을 참조하는 외래 키(#158). 스키마, 관계 이름순이다. 자기 자신을 가리키는 외래 키도 든다. 없는
    /// 관계는 빈 목록이다. 관계가 가진 외래 키는 [`Connection::objects`]의 제약에 있다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다.
    async fn referencing_keys(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Vec<ReferencingKey>, QueryError>;

    /// `query.text`가 든 이름을 서버의 카탈로그에서 찾는다(#168). 테이블과 뷰, 그 열, 함수와 프로시저다. 범위는 트리와
    /// 같다: [`Connection::schemas`]의 스키마와 [`Connection::relations`]의 관계만 본다. 돌려주기 전에
    /// [`rank_names`](crate::rank_names)를 부른다.
    ///
    /// 열이 수십만 개일 수 있어 서버가 거르고 `query.limit`개까지만 보내게 한다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다.
    async fn find_names(&mut self, query: NameQuery<'_>) -> Result<Vec<FoundName>, QueryError>;

    /// `group` 객체의 이름이 스키마 안에서 하나인지 관계 안에서 하나인지. 화면이 이름을 넣을 때 스키마를
    /// 붙일지 정한다([`scoped_name`](crate::scoped_name)). 연결을 맺은 뒤 바뀌지 않는다.
    fn name_scope(&self, group: ObjectGroup) -> NameScope;

    /// `target`의 DDL([`Ddl::from_statements`]). 이름 표기는 DB가
    /// 준 글을 따르고(MySQL `SHOW CREATE`의 백틱, SQLite `sqlite_schema`의 글), 드라이버가 짓는 이름은 그 DB에서 다시 실행할
    /// 수 있게 감싼다. 없는 대상은 [`Ddl::Missing`]이고, 글을 보일 수 없으면 [`Ddl::Unavailable`]이다. 화면은 트리
    /// 연결에서만 부르고, 읽기만 한다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다.
    async fn ddl(&mut self, target: DdlTarget<'_>) -> Result<Ddl, QueryError>;

    /// 관계 하나의 정보(열의 기본값과 주석, 행 수 어림, 크기, 저장 방식, 주석). 없는 관계는 `None`이다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다.
    async fn relation_details(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<Option<RelationDetails>, QueryError>;

    /// 화면에서 고칠 테이블의 지금 구조(#172). 테이블이 아니거나 없으면 `None`이다.
    ///
    /// 타입은 다시 적어도 같은 열이 되는 글이다. DB의 기본과 다른 정렬 규칙과 문자 집합을 붙인다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다.
    async fn table_shape(
        &mut self,
        schema: &str,
        table: &str,
    ) -> Result<Option<TableShape>, QueryError>;

    /// 스키마의 테이블과 그 열, 거기에 걸린 외래 키 전체(#173). 뷰는 넣지 않는다. 없는 스키마는 비어 있다.
    ///
    /// 테이블이 수백 개여도 서버에 몇 번만 묻는다. 테이블마다 [`Connection::columns`]를 부르는 것과 결과가 같다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다.
    async fn schema_map(&mut self, schema: &str) -> Result<SchemaMap, QueryError>;

    /// 구조 비교(#174)에 쓸 스키마의 구조. 뷰도 담는다. `relation`을 주면 그 관계 하나만 읽는다. 없는 스키마나 관계는 비어 있다.
    ///
    /// 테이블이 수백 개여도 서버에 몇 번만 묻는다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다.
    async fn schema_outline(
        &mut self,
        schema: &str,
        relation: Option<&str>,
    ) -> Result<SchemaOutline, QueryError>;

    /// 이 연결로 서버의 다른 세션에 할 수 있는 일(#175). 연결을 맺은 뒤 바뀌지 않는다. 기본값은 없음이고, 그러면 화면은 세션 메뉴를
    /// 보이지 않고 [`Connection::activity`]와 [`Connection::stop_session`]을 부르지 않는다.
    fn session_tools(&self) -> SessionTools {
        SessionTools::None
    }

    /// 지금 서버의 세션과 막고 막힌 락(#175). 볼 권한이 모자라면 볼 수 있는 것만 담고 그렇다고 적는다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다.
    async fn activity(&mut self) -> Result<Activity, QueryError> {
        Ok(Activity::default())
    }

    /// 다른 세션의 쿼리를 취소하거나 세션을 끊는다(#175). 번호와 연결한 때가 모두 `key`와 같을 때만 한다.
    ///
    /// 서버에 알리고 돌아온다. 되돌릴 일이 많은 세션은 그 뒤에도 한동안 남는다. [`Connection::session_tools`]가
    /// [`SessionTools::End`]면 [`SessionStop::Cancel`]을, [`SessionTools::Cancel`]이면 [`SessionStop::End`]를 부르지 않는다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다. 권한이 없으면 서버의 에러다.
    async fn stop_session(
        &mut self,
        key: &SessionKey,
        stop: SessionStop,
    ) -> Result<StopOutcome, QueryError> {
        let _ = (key, stop);
        Ok(StopOutcome::Gone)
    }

    /// 서버 상태로 그릴 그래프(#176). 연결을 맺은 뒤 바뀌지 않는다. 기본값은 없음이고, 그러면 화면은 메뉴를 보이지 않고
    /// [`Connection::status_sample`]을 부르지 않는다.
    fn status_graphs(&self) -> Vec<StatusGraph> {
        Vec::new()
    }

    /// 지금의 서버 상태(#176). 값은 [`Connection::status_graphs`]의 선의 순서다. 되풀이해 부르므로 서버에 부담이 적은 조회만
    /// 한다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다.
    async fn status_sample(&mut self) -> Result<StatusSample, QueryError> {
        Ok(StatusSample {
            taken: Instant::now(),
            values: Vec::new(),
        })
    }

    /// 이 서버에서 되는 유지보수 작업(#177). 메뉴에 보일 순서다. 연결을 맺은 뒤 바뀌지 않는다. 기본값은 없음이다.
    fn maintenance(&self) -> Vec<MaintenanceTool> {
        Vec::new()
    }

    /// 결과 열마다 출처의 이름(#70). `columns`와 같은 순서이고, 출처가 없거나 찾지 못한 열(그사이 지운 테이블 등)은
    /// `None`이다. 이름이 아닌 출처([`ColumnOrigin::Numbered`], [`ColumnOrigin::Described`])를 주는 드라이버가 구현한다. 기본
    /// 구현은 이름 출처를 그대로 돌려주고 나머지는 `None`으로 둔다.
    ///
    /// 화면은 편집을 시작할 때 트리 연결에서 부른다. 번호는 같은 DB의 어느 연결에서나 같다.
    ///
    /// # Errors
    ///
    /// [`Connection::schemas`]와 같다.
    async fn column_origins(
        &mut self,
        columns: &[ColumnInfo],
    ) -> Result<Vec<Option<OriginName>>, QueryError> {
        Ok(columns
            .iter()
            .map(|column| column.origin.as_ref().and_then(ColumnOrigin::name).cloned())
            .collect())
    }
}

/// 문장을 실행한 결과.
pub enum Execution<'c> {
    /// 열이 있는 결과. 묶음 단위로 당겨 받는다.
    Rows(Box<dyn ResultStream + 'c>),
    /// 열이 없는 결과. 끝까지 실행했다.
    Command {
        /// 영향받은 행 수. 드라이버가 알 수 없으면 `None`.
        rows_affected: Option<u64>,
        /// 어떻게 끝났는지. 에러가 아닌데 보낸 것과 다르게 끝나면 드라이버가 여기로 알린다.
        outcome: CommandOutcome,
    },
}

/// 열 없는 문장이 어떻게 끝났는지. 기본값을 두지 않아 드라이버가 갈래를 직접 고르게 한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandOutcome {
    /// 보낸 대로 끝났다.
    Done,
    /// 커밋 문장([`crate::is_commit`])을 보냈지만 서버가 트랜잭션을 롤백했다. 에러가 아니다.
    ///
    /// PostgreSQL 서버는 실패한 트랜잭션의 `COMMIT`을 에러 없이 롤백으로 끝낸다. 사용자는 커밋됐다고 볼 수
    /// 있어서 화면이 따로 알린다.
    CommitRolledBack,
    /// 커밋 문장을 보냈지만 트랜잭션이 아직 열려 있다. 에러가 아니다.
    ///
    /// SQL Server의 `BEGIN TRAN`은 겹쳐 쓸 수 있고(수동 커밋이면 하나만 써도 겹친다) `COMMIT`은 안쪽 하나만 닫는다. 바깥까지
    /// 닫아야 저장되므로, 커밋됐다고 보지 않게 화면이 따로 알린다.
    CommitLeftOpen,
}

impl fmt::Debug for Execution<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rows(stream) => f
                .debug_tuple("Rows")
                .field(
                    &stream
                        .columns()
                        .iter()
                        .map(|c| &*c.name)
                        .collect::<Vec<_>>(),
                )
                .finish(),
            Self::Command {
                rows_affected,
                outcome,
            } => f
                .debug_struct("Command")
                .field("rows_affected", rows_affected)
                .field("outcome", outcome)
                .finish(),
        }
    }
}

/// 묶음 하나의 한도. 행 수와 값 바이트 가운데 먼저 닿는 쪽에서 자른다.
///
/// 행 수로만 자르면 큰 값(긴 문자열, JSON, 바이트열)이 많은 결과는 묶음 하나가 아주 커진다. 바이트 한도는
/// 그런 결과에서 묶음 하나가 쓰는 메모리와 첫 화면까지의 시간을 막는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkLimit {
    /// 최대 행 수. 0이면 1로 본다.
    pub rows: usize,
    /// 값 바이트의 합이 이만큼 이상이 되면 그 행까지 넣고 멈춘다. 서버가 보낸 값의 크기로 센다(NULL은 0).
    pub bytes: usize,
}

/// 열이 있는 결과의 행을 묶음 단위로 받는 스트림.
#[async_trait::async_trait]
pub trait ResultStream: Send {
    /// 결과의 열 정보.
    fn columns(&self) -> &Arc<[ColumnInfo]>;

    /// 다음 묶음을 받는다. `limit`의 행 수가 모이거나, 값 바이트의 합이 `limit.bytes` 이상이 되거나,
    /// 결과가 끝나면 돌려준다. 묶음은 적어도 1행이다(행 하나가 바이트 한도보다 커도 넣는다).
    ///
    /// 결과가 끝났으면 `Ok(None)`이다. 에러를 한 번 돌려준 뒤와 끝난 뒤에는 계속 `Ok(None)`이다.
    /// 요청보다 적게 온 묶음이 결과의 끝을 뜻하지 않는다(바이트 한도에서 잘렸을 수 있다). 끝은
    /// [`ResultStream::finished`]로 안다.
    ///
    /// **어느 `await`에서 버려도 된다.** 세션은 다른 명령을 기다리며 이 future를 버린다(`select!`). 버린
    /// 묶음의 행은 잃어도 되지만 연결이 어긋나면 안 된다. 같은 스트림의 다음 호출이나 스트림을 버린 뒤의
    /// 다음 명령이 남은 것을 제대로 이어 받아야 한다(#27).
    ///
    /// # Errors
    ///
    /// [`Connection::execute`]와 같다. 결과를 받는 도중에 난 에러도 여기서 돌려준다.
    async fn next_chunk(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError>;

    /// 결과의 끝을 이미 읽었으면 `true`. 그 뒤 [`ResultStream::next_chunk`]는 `Ok(None)`이다. 에러를
    /// 돌려준 뒤에도 `true`다.
    fn finished(&self) -> bool;

    /// 같은 문장의 다음 결과로 넘어간다(#76). 문장 하나가 결과를 여러 개 내는 DB가 있다(MySQL `CALL`, SQL Server 배치).
    /// `true`면 [`ResultStream::columns`]와 [`ResultStream::next_chunk`]가 다음 결과의 것이다. 열이 없는 문장의 완료는
    /// 건너뛴다. 결과가 더 없으면 문장 전체가 끝난 것이고 `false`다. 에러를 한 번 돌려준 뒤와 끝난 뒤에는 계속
    /// `false`다.
    ///
    /// 지금 결과의 행을 다 받은 뒤(`next_chunk`가 `None`이거나 [`ResultStream::finished`])에 부른다.
    ///
    /// [`ResultStream::next_chunk`]처럼 어느 `await`에서 버려도 된다. 다시 부르면 이어 간다.
    ///
    /// 기본은 `false`다(문장 하나에 결과가 하나뿐인 DB).
    ///
    /// # Errors
    ///
    /// [`Connection::execute`]와 같다. 앞 결과를 다 받은 뒤 문장의 나머지에서 난 에러도 여기서 돌려준다.
    async fn next_result(&mut self) -> Result<bool, QueryError> {
        Ok(false)
    }

    /// 남은 행을 드라이버가 모두 받아 두었으면 `true`(#75, 28-8). 서버(DB 엔진)는 이 결과를 위해 더 하는 일이 없고
    /// 잠금도 쥐지 않으므로, 세션은 이 결과를 오래 열어 두어도 닫지 않는다. 마지막 [`ResultStream::next_chunk`]를
    /// 부를 때의 값이다. 기본은 `false`다(남은 행을 서버가 보내는 중이거나 보내려고 기다린다).
    fn fully_read(&self) -> bool {
        false
    }
}

/// 실행 중인 쿼리를 멈추는 핸들.
#[async_trait::async_trait]
pub trait CancelHandle: Send + Sync {
    /// 취소 요청 표시를 지운다. 세션이 문장을 시작하기 직전에 부른다.
    ///
    /// 드라이버는 이 표시로 서버의 "쿼리 취소" 에러가 사용자 취소([`QueryError::Cancelled`])인지
    /// 시간 초과 같은 서버 에러인지 가린다. [`Connection::execute`]는 표시를 지우지 않는다. 실행을
    /// 시작한 뒤에 지우면 그사이 온 취소 요청이 지워질 수 있기 때문이다.
    ///
    /// 표시가 있으면 [`Connection::execute`]는 새 문장을 서버에 보내지 않고 [`QueryError::Cancelled`]를 돌려준다.
    /// 앞 결과를 버리는 동안 누른 취소는 앞 문장에 닿으므로, 보내면 그 취소를 잃는다(#75, 27-12).
    fn reset(&self);

    /// 서버에 취소를 요청한다.
    ///
    /// 실행 중인 쿼리가 없으면 아무 일도 하지 않는다. 다만 [`CancelHandle::reset`] 뒤 아직 보내지 않은 문장은 보내지
    /// 않는다(표시, [`CancelHandle::reset`]). 서버가 실제로 멈췄는지는 알려 주지 않는다. 멈춘 쿼리를 기다리던 호출이
    /// [`QueryError::Cancelled`]를 돌려준다.
    ///
    /// **서버가 요청을 처리한 뒤에 돌아온다.** 보내기만 하고 돌아오면 안 된다. 세션은 이것이 돌아온 뒤에
    /// 다음 문장을 보내서, 늦게 닿은 취소가 다음 문장을 멈추지 않게 한다. 취소가 연결(백엔드)을 가리키는
    /// DB(PostgreSQL의 `CancelRequest`, `MySQL`의 `KILL QUERY`)에서 이 순서가 중요하다.
    ///
    /// 취소를 **같은 연결로** 보내는 프로토콜(SQL Server의 Attention)은 보낸 뒤 바로 돌아와도 된다. 순서를 연결이
    /// 정하므로, 드라이버가 취소의 확인을 읽은 뒤에만 다음 문장을 보내면 같은 약속이 지켜진다.
    ///
    /// # Errors
    ///
    /// 취소 요청을 보내지 못하면 [`CancelError::Unreachable`].
    async fn cancel(&self) -> Result<(), CancelError>;
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::pin::pin;
    use std::sync::Arc;
    use std::task::{Context, Poll, Waker};

    use super::{CancelHandle, Connection, Driver, Execution, TargetForm};
    use crate::connection::ConnectionConfig;
    use crate::error::{ConnectError, CreateFileError};
    use crate::sql_check::SqlDialect;

    fn assert_send<T: Send>() {}
    fn assert_send_sync<T: Send + Sync>() {}

    /// dyn으로 쓸 수 있는지와 작업 사이에 넘길 수 있는지를 컴파일러가 확인한다.
    #[test]
    fn trait_objects_are_send() {
        assert_send_sync::<Box<dyn Driver>>();
        assert_send::<Box<dyn Connection>>();
        assert_send::<Execution<'static>>();
        assert_send_sync::<Arc<dyn CancelHandle>>();
    }

    /// 필수 함수만 구현한 드라이버.
    struct Minimal;

    #[async_trait::async_trait]
    impl Driver for Minimal {
        fn id(&self) -> &'static str {
            "minimal"
        }
        fn name(&self) -> &'static str {
            "Minimal"
        }
        fn target_form(&self) -> TargetForm {
            TargetForm::File
        }
        fn dialect(&self) -> SqlDialect {
            SqlDialect::Sqlite
        }
        async fn connect(
            &self,
            _config: &ConnectionConfig,
        ) -> Result<Box<dyn Connection>, ConnectError> {
            Err(ConnectError::UnsupportedTarget)
        }
    }

    #[test]
    fn default_create_file_is_unsupported() {
        let driver = Minimal;
        let created = driver.create_file(Path::new("new.db"));
        let Poll::Ready(created) = pin!(created).poll(&mut Context::from_waker(Waker::noop()))
        else {
            panic!("기본 구현은 기다리지 않는다");
        };

        assert!(matches!(created, Err(CreateFileError::Unsupported)));
    }
}
