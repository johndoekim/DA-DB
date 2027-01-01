---
kind: canonical
status: active
canonical: mydocs/tech/architecture.md
last_verified: 2026-12-26
---

# 아키텍처

core 타입이나 Driver trait을 고칠 때 이 문서를 본다. 아키텍처 원칙(UI 스레드에서 DB I/O 금지, 결과 스트리밍 등)은 매 세션 필요하므로 [CLAUDE.md 5절](../../CLAUDE.md)에만 둔다. 기술 스택은 [기술 스택](tech_stack.md)에 있다.

## 크레이트 구조

```
crates/
  app/          # dadb-app. GPUI 앱. 화면만 담당. core, config, ssh, dadb-drivers만 의존하고 드라이버 크레이트는 직접 의존하지 않는다
  core/         # dadb-core. 도메인 타입(ConnectionConfig, Value, ResultChunk 등)과 Driver trait, Tunnel trait
  config/       # dadb-config. 연결 목록 파일(connections.toml)과 OS 키체인, SSH 호스트 키 파일(known_hosts), 연결 입력값 검증, 에디터 작업 공간(editor/, #50), 앱 설정(settings.toml, #84), DBeaver 가져오기(dbeaver/, #74), 화면 배치(layout.toml, #85)
  ssh/          # dadb-ssh. SSH 터널(#29)과 SOCKS5 프록시(#184). 드라이버는 이 크레이트를 모르고 core의 Tunnel만 안다
  drivers/
    registry/   # dadb-drivers. 켜진 드라이버 목록. 드라이버를 Cargo feature로 켜고 끈다(기본: postgres, mysql, sqlite, sqlserver, clickhouse, duckdb)
    net/        # dadb-driver-net. 네트워크 드라이버가 함께 쓰는 연결 맺기(TCP, SSH 터널)와 TLS 설정·인증서 실패 분류(#27, #29)
    postgres/   # dadb-driver-postgres
    mysql/      # dadb-driver-mysql. MySQL과 MariaDB(#27)
    sqlite/     # dadb-driver-sqlite. SQLite 파일(#28)
    sqlserver/  # dadb-driver-sqlserver. SQL Server(#76)
    clickhouse/ # dadb-driver-clickhouse. ClickHouse(#185)
    duckdb/     # dadb-driver-duckdb. DuckDB 파일(#186). 엔진은 실행 파일 옆의 라이브러리를 부른다
    ...         # DB별 구현(dadb-driver-*)
```

DB를 더할 때는 드라이버 크레이트를 만들고 `dadb-drivers`의 기능과 목록에 한 줄씩 더한다. app은 고치지 않는다(CLAUDE.md 5절). #28(SQLite)에서 app과 config를 한 줄도 고치지 않고 파일 DB가 붙는 것을 확인했다(core에는 방언, SQLSTATE 없는 에러 표시, 정수·실수 정렬을 더했다). 목록 순서가 새 연결 대화상자의 DB 칸 순서이고, 첫 드라이버가 처음 값이자 측정 모드 연결(`DADB_PROBE_CONNECT`)의 드라이버다(`DADB_PROBE_DRIVER`에 드라이버 id를 넣으면 그것을 쓴다, #76).

패키지 이름에는 `dadb-` 접두어를 붙인다. `core`는 Rust 내장 크레이트 이름과 겹쳐 그대로 쓸 수 없어서 모든 크레이트를 같은 규칙으로 맞췄다([Task #6 수행계획서 3.4절](../plans/task_6.md#34-패키지-이름)).

## Driver trait

`dadb-core`의 trait이다(#8에서 정했다). 정한 이유와 검토한 안은 [Task #8 수행계획서](../plans/task_8.md) 3.2~3.4절과 4절에 있다.

```rust
#[async_trait::async_trait]
pub trait Driver: Send + Sync {
    fn id(&self) -> &'static str;            // 연결 목록 파일의 driver 칸
    fn name(&self) -> &'static str;          // 화면에 보이는 이름(DB 칸, 연결 행)(#27)
    fn target_form(&self) -> TargetForm;     // 받는 연결 설정의 모양과 새 연결 기본값(#27)
    fn dialect(&self) -> SqlDialect;         // 실행 전 판별에 쓰는 SQL 방언(#20)
    fn cancel_keeps_transaction(&self, sql: &str) -> bool { false }  // 트랜잭션 안에서 이 문장을 취소해도 트랜잭션이 남는가(#63, #122)
    async fn connect(&self, config: &ConnectionConfig) -> Result<Box<dyn Connection>, ConnectError>;
    async fn create_file(&self, path: &Path) -> Result<(), CreateFileError>;  // 빈 DB 파일 만들기. 기본값 Unsupported(#85)
    fn backup_tools(&self) -> Option<&dyn BackupTools> { None }  // DB의 기본 도구로 백업하고 복원하는 방법(#171)
}

#[async_trait::async_trait]
pub trait Connection: Send {
    fn transport(&self) -> Transport;        // Plain 또는 Tls. 실제로 맺은 연결의 값(#19)
    fn server_version(&self) -> Option<ProductVersion> { None }  // 서버가 알린 제품과 버전. 백업 도구를 고를 때 쓴다(#171)
    fn cancel_handle(&self) -> Arc<dyn CancelHandle>;
    fn transaction_watch(&self) -> Arc<TransactionWatch>;  // 트랜잭션 상태 칸(#35)
    fn message_log(&self) -> Option<Arc<MessageLog>> { None }  // 실행 중에 서버가 보낸 메시지의 칸(#155)
    async fn fetch_warnings(&mut self, next: Option<&str>) -> Result<(), QueryError> { Ok(()) }  // 방금 끝난 문장의 경고를 물어 칸에 넣는다(#155)
    fn commit_mode(&self) -> CommitMode;     // 지금 커밋 방식: Auto, Manual(#63)
    async fn set_commit_mode(&mut self, mode: CommitMode) -> Result<(), QueryError>;
    async fn execute(&mut self, sql: &str) -> Result<Execution<'_>, QueryError>;  // 취소 표시가 있으면 보내지 않는다(#75)
    async fn explain(&mut self, sql: &str, mode: PlanMode) -> Result<Execution<'_>, QueryError>;  // 실행 계획을 행으로 받는다(#163). 기본 구현 없음
    async fn close(&mut self) {}             // 버리기 직전의 끝 인사(MySQL COM_QUIT). 기본은 아무것도 하지 않는다(#75)
    async fn schemas(&mut self) -> Result<Vec<SchemaInfo>, QueryError>;                    // 스키마 트리(#24)
    fn other_databases(&self) -> OtherDatabases { OtherDatabases::None }                   // 서버에 이 연결로 보이지 않는 다른 DB가 있을 수 있는지(#161)
    async fn databases(&mut self) -> Result<Vec<DatabaseInfo>, QueryError>;                // 그 DB들. 기본 구현은 빈 목록(#161)
    fn database_watch(&self) -> Option<Arc<DatabaseWatch>> { None }                        // 지금 DB의 이름 칸(#161)
    async fn relations(&mut self, schema: &str) -> Result<Vec<RelationInfo>, QueryError>;
    async fn columns(&mut self, schema: &str, relation: &str) -> Result<Vec<ColumnMeta>, QueryError>;
    async fn search_path(&mut self) -> Result<Vec<SchemaInfo>, QueryError>;                // 자동완성(#25)
    fn object_groups(&self, parent: GroupParent) -> &'static [ObjectGroup];                // 트리 폴더(#68)
    async fn objects(&mut self, scope: ObjectScope<'_>, group: ObjectGroup) -> Result<Vec<ObjectInfo>, QueryError>;
    async fn referencing_keys(&mut self, schema: &str, relation: &str) -> Result<Vec<ReferencingKey>, QueryError>;  // 이 관계를 참조하는 외래 키(#158)
    async fn find_names(&mut self, query: NameQuery<'_>) -> Result<Vec<FoundName>, QueryError>;  // 이름에 이 글이 든 테이블, 열, 함수(#168)
    fn name_scope(&self, group: ObjectGroup) -> NameScope;                                 // 이름 범위: 스키마 안, 관계 안(#69)
    async fn ddl(&mut self, target: DdlTarget<'_>) -> Result<Ddl, QueryError>;             // DDL 보기(#69)
    async fn table_shape(&mut self, schema: &str, table: &str) -> Result<Option<TableShape>, QueryError>;  // 구조 바꾸기가 다시 적을 열(#172)
    async fn schema_map(&mut self, schema: &str) -> Result<SchemaMap, QueryError>;  // 스키마의 테이블, 열, 외래 키 전체(#173)
    async fn schema_outline(&mut self, schema: &str, relation: Option<&str>) -> Result<SchemaOutline, QueryError>;  // 견줄 구조(#174)
    fn session_tools(&self) -> SessionTools;                                    // 다른 세션에 할 수 있는 일(#175). 기본은 없음
    async fn activity(&mut self) -> Result<Activity, QueryError>;               // 서버의 세션과 락(#175)
    async fn stop_session(&mut self, key: &SessionKey, stop: SessionStop) -> Result<StopOutcome, QueryError>;
    fn status_graphs(&self) -> Vec<StatusGraph>;                                // 서버 상태로 그릴 것(#176). 기본은 없음
    async fn status_sample(&mut self) -> Result<StatusSample, QueryError>;      // 지금의 값
    fn maintenance(&self) -> Vec<MaintenanceTool>;                              // 되는 유지보수 작업(#177). 기본은 없음
    async fn relation_details(&mut self, schema: &str, relation: &str) -> Result<Option<RelationDetails>, QueryError>;
    async fn column_origins(&mut self, columns: &[ColumnInfo]) -> Result<Vec<Option<OriginName>>, QueryError>;  // 결과 열 출처의 이름(#70). 기본 구현 있음
}

pub enum Execution<'c> {
    Rows(Box<dyn ResultStream + 'c>),        // 열이 있는 결과
    Command { rows_affected: Option<u64>, outcome: CommandOutcome },  // 열이 없는 결과(UPDATE, CREATE 등)
}

pub enum CommandOutcome { Done, CommitRolledBack, CommitLeftOpen }  // 어떻게 끝났는지(#53, #76)

pub struct ChunkLimit { pub rows: usize, pub bytes: usize }  // 묶음 하나의 한도(#22)

#[async_trait::async_trait]
pub trait ResultStream: Send {
    fn columns(&self) -> &Arc<[ColumnInfo]>;
    async fn next_chunk(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError>;
    fn finished(&self) -> bool;              // 결과의 끝을 이미 읽었는지(#22)
    async fn next_result(&mut self) -> Result<bool, QueryError> { Ok(false) }  // 같은 문장의 다음 결과로 넘어간다(#76)
    fn fully_read(&self) -> bool { false }   // 남은 행을 드라이버가 모두 받아 두었는지(#75)
}

#[async_trait::async_trait]
pub trait CancelHandle: Send + Sync {
    fn reset(&self);                         // 취소 요청 표시를 지운다. 세션이 문장 시작 직전에 부른다(#22)
    async fn cancel(&self) -> Result<(), CancelError>;  // 서버가 처리한 뒤에 돌아온다(#22)
}
```

- **취소 핸들은 연결과 따로 있다.** 결과 스트림이 연결을 `&mut`로 빌리는 동안에도 다른 작업(화면이 보낸 취소)이 불러야 하기 때문이다. 실행하기 전에 받아 둔다.
- **빈 DB 파일 만들기**(#85, `create_file`): 파일 DB 드라이버만 구현한다(SQLite, DuckDB). 기본값 `CreateFileError::Unsupported`라 네트워크 드라이버는 고치지 않는다. 이미 있는 파일은 `Exists`로 거절하고 건드리지 않는다. 에러 글에 경로를 넣지 않는다. 파일 형식은 드라이버만 알아, 파일 DB를 더해도 app을 고치지 않는다(아래 "연결 패널 편의").
- **트랜잭션 상태 칸**(#35, `core/src/transaction.rs`): `TransactionStatus`는 `Idle`(트랜잭션 밖), `InTransaction`, `Failed`(PostgreSQL의 실패한 트랜잭션)다. `TransactionWatch`는 원자 값 하나인 칸이다. 연결할 때 만들고, 취소 핸들처럼 연결과 따로 있어 화면이 다른 스레드에서 언제든 읽는다.
  - 드라이버는 `execute`·`next_chunk`가 돌아오기 전에(에러를 돌려줄 때도) 칸을 그 응답까지의 상태로 맞춘다. 다 받지 않은 결과를 버린 뒤 드라이버가 뒤에서 남은 응답을 받으면, 그 응답의 상태는 나중에 맞춰질 수 있다.
  - 서버가 알려 준 값을 쓴다. 쿼리를 더 보내지 않는다. PostgreSQL은 `ReadyForQuery`의 상태 바이트, MySQL은 OK·EOF 패킷의 `SERVER_STATUS_IN_TRANS`, SQLite는 `sqlite3_get_autocommit`, SQL Server는 트랜잭션 시작·끝 알림(`ENVCHANGE`)이다(아래 드라이버 절).
- **커밋 방식**(#63, `CommitMode`): 연결 설정의 `commit`으로 시작하고, 연결한 채 `set_commit_mode`로 바꾼다. 트리 연결(`ConnectionPurpose::Catalog`)은 늘 자동이다. 읽기 전용 연결은 저장한 값과 상관없이 자동으로 연결한다(`ConnectionProfile::effective_commit`). 커밋할 쓰기가 없는데 수동이면 조회 한 번에 트랜잭션이 열려 잠금(PostgreSQL `AccessShareLock`, MySQL 메타데이터 잠금)과 스냅숏을 쥔 채 남아 운영 DB의 `ALTER TABLE`과 그 뒤 쿼리를 막기 때문이다(최종 검토).
  - 수동이면 트랜잭션 밖의 문장 앞에서 트랜잭션을 연다. 커밋하거나 롤백할 때까지 변경이 남는다.
    - PostgreSQL과 SQLite는 드라이버가 `BEGIN`을 먼저 보낸다. 트랜잭션 명령과 트랜잭션 블록에 둘 수 없는 문장 앞에는 보내지 않는다(core `begins_implicitly`, psql `AUTOCOMMIT off`와 같은 규칙). SQLite는 `VACUUM`, `ATTACH`, `DETACH`, `PRAGMA`도 뺀다. 트랜잭션 안에서 에러가 나거나(`ATTACH`, `PRAGMA journal_mode`) 아무 일도 하지 않기 때문이다(`PRAGMA foreign_keys`).
    - MySQL·MariaDB는 서버의 `autocommit`을 끈다. DDL은 그래도 저절로 커밋된다.
    - SQL Server는 `SET IMPLICIT_TRANSACTIONS ON`이다(#76). DDL도 트랜잭션 안이라 롤백된다.
  - **취소와 트랜잭션**(`Driver::cancel_keeps_transaction(sql)`): 트랜잭션 안에서 그 문장을 취소해도 트랜잭션이 남는지다. 문장마다 묻는다(#122). MySQL·SQL Server는 늘 참이고, SQLite는 읽기만 참이다(쓰기를 취소하면 엔진이 트랜잭션 전체를 되돌린다). PostgreSQL은 드라이버가 저장점으로 되돌릴 수 있는 읽기만 참이다(아래 "PostgreSQL 드라이버의 연결과 실행"). 기본값 거짓은 받아서 버리는 쪽이라 안전하다. 세션의 열린 결과 닫기 규칙이 쓴다(아래 "app과 드라이버 연결").
- **서버 메시지**(#155, `core/src/message.rs`): 에러가 아닌 서버의 글(PostgreSQL `NOTICE`, SQL Server `PRINT`, MySQL 경고)이다. 정한 이유와 검토한 안은 [Task #155 수행계획서](../plans/task_155.md) 3절에 있다.
  - `MessageLog`는 트랜잭션 상태 칸처럼 연결과 따로 있는 칸이다. 드라이버는 받은 대로 넣고, 세션이 꺼낸다. 듣는 쪽이 `listen`을 부르기 전에는 담지 않는다(트리 연결).
  - 칸과 화면이 같은 상한(`MessageTail`)을 쓴다. 마지막 1,000개, 합쳐서 256 KiB, 하나에 16 KiB다. 넘으면 오래된 것부터 지우고 센다. 메시지가 백만 개여도 메모리는 이 안에 있다.
  - 글에 테이블의 값이 들어 있을 수 있어 `Debug`는 길이만 보인다. 로그와 실행 기록에 남기지 않는다.
  - 경고의 수만 알려 주는 DB(MySQL)는 `fetch_warnings`에서 글을 묻는다. 세션이 문장이 끝난 뒤 취소 문 안에서 부른다. 실패해도 문장의 결과는 그대로다.
- **결과 스트림은 연결을 빌린다.** 다 받지 않은 결과가 있는 연결에서는 다음 쿼리를 실행할 수 없다. 컴파일러가 막는다.
- **묶음 크기는 부르는 쪽이 정한다**(#22). `next_chunk`는 `limit.rows`행(0이면 1)이 모이거나, 값 바이트의 합이 `limit.bytes` 이상이 되거나, 결과가 끝나면 돌려준다. 묶음은 적어도 1행이다(행 하나가 바이트 한도보다 커도 넣는다). 바이트는 서버가 보낸 값의 크기로 센다(NULL은 0). 끝난 뒤와 에러를 돌려준 뒤에는 `None`이다.
  - **요청보다 적게 온 묶음이 끝을 뜻하지 않는다.** 바이트 한도에서 잘렸을 수 있다. 끝은 `finished()`로 안다.
- **결과 집합 여럿**(#76, `next_result`): 문장 하나가 열 있는 결과를 여럿 낼 수 있다(SQL Server 배치, MySQL `CALL`). 지금 결과의 행을 다 받은 뒤 부르면 다음 결과를 연다. `true`면 `columns`와 `next_chunk`가 새 결과를 가리킨다. 첫 결과를 다 받기 전에는 다음 결과가 있는지 프로토콜이 알려 주지 않는다. 문장의 나머지에서 난 에러도 여기서 온다. 기본 구현은 "없음"이라 PostgreSQL·SQLite 드라이버에는 없다. 결과 목록을 한꺼번에 돌려주는 안은 다 받아야 목록이 되어 스트리밍 원칙에 어긋난다([Task #76 수행계획서](../plans/task_76.md) 3.4절).
- **열이 없는 문장**은 끝까지 실행한 뒤 `Command`로 영향받은 행 수와 결과 갈래를 돌려준다. 열 0개인 `ResultChunk`는 만들지 않는다.
  - **결과 갈래**(#53, `CommandOutcome`): 에러가 아닌데 보낸 것과 다르게 끝났으면 드라이버가 알린다. `CommitRolledBack`은 커밋 문장(core `is_commit`: `COMMIT`, PostgreSQL·SQLite 방언의 `END`)을 보냈지만 서버가 롤백했다는 뜻이다. PostgreSQL 서버는 실패한 트랜잭션의 `COMMIT`을 에러 없이 태그 `ROLLBACK`으로 끝낸다(아래 PostgreSQL 드라이버 절). MySQL·SQLite에는 그런 경우가 없어 늘 `Done`이다(아래 각 드라이버 절). `CommitLeftOpen`은 커밋 문장을 보냈지만 트랜잭션이 아직 열려 있다는 뜻이다(#76, SQL Server의 겹친 트랜잭션).
  - 갈래를 칸으로 둔 것은 "열 없는 문장이 끝났다"는 뜻을 그대로 두고 어떻게 끝났는지만 더하려는 것이다. 태그 문자열을 올리면 화면이 DB마다 태그를 풀어야 한다. 검토한 안은 [Task #53 수행계획서](../plans/task_53.md) 3.2절에 있다.
- **오래 걸리는 쿼리는 `execute`에서도 기다릴 수 있다.** PostgreSQL 서버는 출력 버퍼(약 8KB)가 차거나 문장이 끝날 때 응답을 보낸다. 그래서 `SELECT pg_sleep(60)`은 `execute`가 60초를 기다리고, 작은 행을 천천히 내는 쿼리는 첫 행이 일찍 만들어져도 문장이 끝날 때 한꺼번에 온다. 클라이언트 쪽에서 "받아 둔 행을 먼저 보여 주기"로는 첫 화면을 앞당길 수 없다. 화면은 `execute`를 부른 때부터 실행 중으로 보여야 하고, 취소 핸들은 `execute`와 `next_chunk` 어느 쪽을 기다리든 쓸 수 있다.
- **결과를 다 받지 않고 버리면** PostgreSQL 드라이버는 남은 행을 받아서 버린다. 그동안 같은 연결의 다음 쿼리는 기다린다(다음 `execute`가 끝을 기다린 뒤 보낸다, #75). 그래서 화면은 실행 중이거나 결과를 열고 있는 세션을 버리거나 다시 실행할 때 먼저 취소를 보낸다(#9, 아래 "app과 드라이버 연결").
- **취소 요청과 다음 문장의 순서**(#22). 서버는 취소가 성공했는지 알려 주지 않는다. PostgreSQL 취소는 쿼리가 아니라 백엔드(연결)를 가리켜서, 쿼리가 끝난 뒤 늦게 닿은 취소는 그사이 시작된 다음 쿼리를 멈춘다(서버 에러 57014). 쉬는 백엔드에 닿은 취소는 서버가 버린다. 그래서 두 가지를 약속한다.
  - `CancelHandle::cancel`은 **서버가 요청을 처리한 뒤에 돌아온다.** 세션은 나가 있는 취소가 모두 돌아온 뒤에 다음 문장을 보낸다(아래 "app과 드라이버 연결"의 `CancelGate`).
  - 드라이버는 취소 요청 표시(사용자 취소와 시간 초과를 가리는 표시)를 `execute`에서 지우지 않는다. 세션이 문장을 시작하기 직전에 `reset`으로 지운다. 실행을 시작한 뒤에 지우면 그사이 온 취소 표시가 지워진다.
  - **표시가 있으면 `execute`는 새 문장을 보내지 않고 `Cancelled`를 돌려준다**(#75, 27-12). `reset` 뒤의 표시는 이 문장의 취소다. 앞 결과를 버리는 동안 누른 취소는 앞 문장에 닿으므로, 보내면 그 취소를 잃고 다음 문장이 그대로 실행된다. MySQL은 앞 결과를 버린 뒤, PostgreSQL은 놓은 결과가 끝난 뒤(아래 "PostgreSQL 드라이버의 연결과 실행") 표시를 본다. SQLite는 문장 번호로 같은 일을 한다.
  - MySQL(#27)의 `KILL QUERY`도 연결을 가리키므로 같은 약속을 지킨다. 다른 연결로 보내는 문장이라 응답이 오면 처리된 것이다. SQLite(#28)의 `sqlite3_interrupt`는 같은 프로세스 안에서 바로 걸리고, 실행 중인 문장이 없으면 아무 일도 하지 않는다(확인함). 드라이버는 취소를 문장 번호에 묶어, `reset` 뒤 아직 시작하지 않은 문장도 멈추고 다음 문장에는 걸리지 않게 한다(아래 "SQLite 드라이버의 연결과 실행").
  - SQL Server(#76)는 같은 연결로 취소를 보낸다. 순서가 연결 안에서 정해지므로 보낸 뒤 바로 돌아오고, 드라이버가 확인 응답을 읽은 뒤에만 다음 문장을 보낸다(아래 "SQL Server 드라이버의 연결과 실행").
- 드라이버 구현은 tokio 런타임 안에서 부른다.
- 드라이버는 한 번에 문장 하나를 실행한다. 여러 문장은 세션이 나눠 차례로 보낸다(#22, 아래).
- **메타데이터 조회**(#24): `schemas`, `relations`, `columns`. 화면은 트리 전용 연결에서만 부른다(아래 "app과 드라이버 연결"). 시스템 스키마는 드라이버가 빼고, 순서도 드라이버가 정한다(스키마·관계는 이름순, 열은 정의 순서). 이름순이 대소문자를 무시하는 DB(MariaDB 서버의 `information_schema`)는 대소문자만 다른 이름을 바이트 순서로 한 번 더 늘어놓아, 읽을 때마다 순서가 같다(#69). 없는 스키마나 관계는 빈 목록이다. 이름은 따옴표 없는 원래 이름이고, SQL에 넣을 때 core `quote_identifier`가 붙인다. 타입은 core `catalog.rs`의 `SchemaInfo`, `RelationInfo { name, kind: RelationKind }`, `ColumnMeta { name, type_name, nullability, key }`다.
- **`search_path`**(#25): 스키마 없이 쓴 이름을 서버가 찾는 스키마, 찾는 순서대로다(PostgreSQL 서버는 `current_schemas(false)`. `$user`를 풀고 없는 스키마와 암묵적 `pg_catalog`는 뺀다). 트리 연결에서만 부르고, 자동완성이 짧은 이름으로 낼 관계를 정할 때 쓴다. 이 연결의 설정이라 에디터 연결에서 `SET search_path`로 바꾼 것은 보이지 않는다.
  - PostgreSQL 드라이버는 시스템 카탈로그(`pg_namespace`, `pg_class`, `pg_attribute`, `pg_index`, 객체 묶음(#68)은 더해 `pg_proc`, `pg_constraint`, `pg_trigger`)를 직접 읽는다(`catalog.rs`). `information_schema`는 권한이 있는 객체만 보여 주고 느려서 쓰지 않는다. 파티션(`relispartition`, 10+)은 부모만 보인다. 파티션 테이블을 가리키는 외래 키가 파티션마다 만든 자식 제약(`conparentid` ≠ 0, 11+)도 빼고 부모 제약 하나만 보인다. 타입 표기는 `format_type`(psql `\d`와 같다)이다. 정한 이유는 [Task #24 수행계획서](../plans/task_24.md) 3.2~3.3절, 4.4~4.5절에 있다.
  - MySQL 드라이버는 `information_schema`를 읽는다. MySQL의 DB(`CREATE DATABASE`)를 스키마로 보인다(아래 "MySQL 드라이버의 연결과 실행").
- **서버의 다른 DB**(#161, `core/src/database.rs`): 연결 하나가 DB 하나만 보는 PostgreSQL과 SQL Server만 `OtherDatabases::Listed`를 준다. MySQL은 스키마 목록이 이미 서버의 DB이고 SQLite는 파일 하나다.
  - `databases`는 열 수 있는 DB만 이름순으로 주고 지금 DB는 뺀다. PostgreSQL은 연결을 받고 템플릿이 아니고 `CONNECT` 권한이 있는 DB, SQL Server는 시스템 DB가 아니고 온라인이고 `HAS_DBACCESS`인 DB다. 이름은 연결 설정의 DB 칸에 그대로 넣는다.
  - `DatabaseWatch`는 지금 DB의 이름을 읽는 칸이다. 트랜잭션 상태 칸처럼 연결과 따로 있다. SQL Server 드라이버는 서버가 보내는 알림(`ENVCHANGE`)으로 바꿔 `USE`를 글로 짐작하지 않는다.
- **객체 묶음**(#68, [Task #68 수행계획서](../plans/task_68.md) 3절): 스키마와 관계 아래의 함수·프로시저·시퀀스·제약·인덱스·트리거다.
  - `object_groups(parent)`는 부모(`GroupParent`: 스키마, 또는 관계 종류) 아래에 보일 묶음(`ObjectGroup`)과 순서다. 그 DB에 없는 종류는 넣지 않는다. 연결을 맺은 뒤 바뀌지 않아(서버 종류에 따라 다를 수는 있다) 화면은 트리 연결을 맺을 때 부모 여섯 가지를 한 번 읽는다. 화면은 여기 없는 묶음을 조회하지 않는다.
  - `objects(scope, group)`은 스키마 안(`ObjectScope::Schema`)이나 관계 안(`ObjectScope::Relation`)의 객체다. 이름순이고 이름이 없는 것은 뒤다. 없는 자리는 빈 목록이다. `ObjectInfo { name: Option, detail: ObjectDetail }`의 내용은 묶음마다 다르다: 함수·프로시저(종류와 인자), 시퀀스, 인덱스(기본 키·고유·보통과 키 열, 식은 그 글), 제약(기본 키·고유·외래 키(대상)·검사·배제와 열), 트리거(때와 사건).
  - 이름은 DB가 준 원래 이름이다. DB가 이름을 알려 주지 않는 객체(SQLite 제약)는 `None`이다.

| 부모 | PostgreSQL | MySQL | MariaDB | SQLite |
|---|---|---|---|---|
| 스키마 | 함수, 프로시저, 시퀀스 | 함수, 프로시저 | 함수, 프로시저, 시퀀스 | 없음 |
| 테이블 | 제약, 인덱스, 트리거 | 제약, 인덱스, 트리거 | 제약, 인덱스, 트리거 | 제약, 인덱스, 트리거 |
| 파티션 테이블 | 제약, 인덱스, 트리거 | – | – | – |
| 뷰 | 트리거 | 없음 | 없음 | 트리거 |
| 구체화된 뷰 | 인덱스 | – | – | – |
| 외부 테이블 | 제약, 트리거 | – | – | – |

  - 조회 방법과 한계(SQLite 검사 제약과 제약 이름은 `pragma`가 알려 주지 않아 보이지 않는다, pgbouncer 등)는 아래 각 드라이버 절과 [Task #68 수행계획서](../plans/task_68.md) 3.3~3.5절에 있다.
- **결과 열의 출처**(#70): `ColumnInfo::origin`은 결과 열이 온 테이블 열이다. 드라이버는 프로토콜이 바로 주는 만큼 채운다. MySQL·SQLite 드라이버는 이름(`ColumnOrigin::Named`), PostgreSQL 드라이버는 테이블 OID와 열 번호(`Numbered`)다. `column_origins`가 번호를 이름으로 바꾼다(기본 구현은 이름 출처만 돌려준다). 화면은 편집을 시작할 때 트리 연결에서 부른다. 아래 "셀 편집".
- **DDL과 관계 정보**(#69): `ddl(대상)`은 관계나 객체 하나의 DDL 글(`Ddl::Text`), 없음(`Missing`), 보일 수 없음(`Unavailable(DdlGap)`: 권한 없음, 테이블 정의의 일부, 지원하지 않는 종류)이다. `relation_details`는 열의 기본값·주석과 행 수 어림, 크기, 저장 방식, 주석이다. `name_scope(묶음)`은 그 묶음의 이름이 스키마 안의 이름인지 관계 안의 이름인지다. 아래 "DDL 보기와 객체 정보".
- **읽기 전용 약속**(#20): `config.access`가 `ReadOnly`면 드라이버는 DB가 쓰기를 거절하게 걸고, 걸렸는지 확인한 뒤에 연결을 돌려준다. 확인하지 못하면 `ConnectError::ReadOnlyNotApplied`로 실패한다. 아래 "안전 장치" 절.

**연결 설정**(#27에서 두 모양으로 넓혔다. [Task #27 수행계획서](../plans/task_27.md) 3.11절, 4.5절)

```rust
pub struct ConnectionConfig { pub target: Target, pub access: AccessMode, pub commit: CommitMode }  // 접근 방식(#20), 커밋 방식(#63)
pub enum Target {
    Network(NetworkTarget),  // host, port, login, user, password, database, tls, route
    File(FileTarget),        // path
}
pub enum Route { Direct, Tunnel(Arc<dyn Tunnel>), Unopened }  // DB까지 가는 길(#29, 아래 "SSH 터널")
pub enum TargetForm { Network(NetworkDefaults), File }   // 드라이버가 받는 모양
pub struct NetworkDefaults { pub port: u16, pub user: &'static str, pub database: &'static str,
    pub logins: &'static [LoginMethod], pub host: HostForm }  // 받는 로그인 방법과 호스트 칸의 모양(#181)
```

- 비밀번호는 `NetworkTarget` 안에 있다. `Password` newtype이라 `Debug`로 찍어도 나오지 않는다(CLAUDE.md 7절). 파일 DB는 비밀번호를 받지 않는다.
- 드라이버는 자기 모양이 아닌 대상을 받으면 `ConnectError::UnsupportedTarget`으로 실패한다. app은 연결하기 전에 프로필 모양과 드라이버 모양을 맞춰 보므로 보통은 닿지 않는다(아래 "연결 저장"의 모양 불일치).
- 네트워크를 거치지 않는 연결(파일)의 `Connection::transport`는 `Transport::Local`이다. 상태 줄은 암호화 표시 없이 `연결됨: 이름`이다.
- `NetworkDefaults`는 새 연결 대화상자의 처음 값이다. PostgreSQL은 `5432`, `postgres`, `postgres`, MySQL/MariaDB는 `3306`, `root`, 빈 DB, SQL Server는 `1433`, `sa`, 빈 DB(그 로그인의 기본 DB)다. `logins`가 둘 이상이면 대화상자에 `인증` 상자가 나오고, `host`가 `AddressOrInstance`면 `서버\이름`을 쓸 때 포트 칸이 꺼진다. app은 어느 DB인지 보지 않는다.
- 파일 모양 드라이버는 SQLite(#28)와 DuckDB(#186)다. app의 화면 시험은 가짜 파일 드라이버로 한다.

**TLS**(#19, [Task #19 수행계획서](../plans/task_19.md) 3절): `TlsMode`는 libpq의 `sslmode`와 이름과 뜻이 같다. 네트워크가 없는 드라이버는 쓰지 않는다.

| `TlsMode` | 화면 이름 | 서버 인증서 | 서버가 TLS를 받지 않으면 |
|---|---|---|---|
| `Disable` | 끔 | – | 평문 |
| `Prefer` | 가능하면(새 연결 기본값) | 검증하지 않음 | 평문 |
| `Require` | 필수 | 검증하지 않음 | 실패 |
| `VerifyCa { ca_file }` | 인증서 검증(CA만) | CA 파일로 체인과 유효 기간. 호스트 이름은 보지 않음(IP 접속, 터널) | 실패 |
| `VerifyFull { ca_file: Option }` | 인증서 검증(전체) | CA, 유효 기간, 호스트 이름. CA 파일이 없으면 OS가 검증한다 | 실패 |

- **인증서를 검증하지 않는 두 모드도 핸드셰이크의 서명은 본다. 인증서를 읽을 수 없을 때만 건너뛴다**(#76, `NoVerification`, 모든 네트워크 드라이버). SQL Server가 스스로 만드는 인증서는 X.509 v1이라 `webpki`가 읽지 못하고, 읽지 못하면 서명을 확인할 수 없어 연결이 실패했다. 이 모드는 아무 인증서나 받으므로 가로채는 쪽은 자기 인증서로 서명하면 된다. 건너뛰어도 막던 것이 줄지 않는다.
- SQL Server의 `Disable`은 로그인 패킷만 암호화한다(아래 "SQL Server 드라이버의 연결과 실행").
- CA 파일을 지정하면 그 파일의 인증서만 믿는다(OS 저장소는 쓰지 않는다). 드라이버가 연결할 때 tokio 작업 스레드에서 읽는다.
- CA 묶음(#72 19-3): rustls가 받지 못하는 인증서는 건너뛰고 나머지로 검증한다(libpq처럼, `add_parsable_certificates`). 하나도 받지 못하면 CA 파일 오류이고 읽지 못한 수를 알린다. 일부만 건너뛴 것은 알리지 않는다. 건너뛴 것이 서버의 CA였다면 "발급 기관을 모른다"로 실패한다. 그 글에 건너뛴 수를 붙이려면 `TlsFailure`와 세 드라이버의 오류 바꾸기를 고쳐야 해 하지 않았다.
- CA 파일 경로의 규칙(절대 경로나 `~`)은 아래 "연결 목록 파일"의 경로 규칙이다.
- PostgreSQL 드라이버는 `rustls`(`ring`)와 `tokio-postgres-rustls`를 쓰고, OS 검증은 `rustls-platform-verifier`가 한다. 공급자는 설정마다 넘기고 프로세스 기본값은 건드리지 않는다. 취소 요청도 연결과 같은 TLS 설정으로 보낸다.
- 모드에서 `rustls` 설정을 만드는 일과 인증서 실패를 `TlsFailure`로 나누는 일은 `dadb-driver-net`(`tls.rs`)에 있고 두 드라이버가 함께 쓴다(#27). MySQL 드라이버는 `tokio-rustls`로 연결 중간에 TLS로 바꾼다(아래 "MySQL 드라이버의 연결과 실행").
- **클라이언트 인증서**(#182): `NetworkTarget::client_cert`(`ClientCert`: 인증서 파일, 키 파일, 키 암호)이고, 받는 드라이버는 `NetworkDefaults::client_cert`가 `Supported`다. PostgreSQL과 MySQL·MariaDB가 받는다. SQL Server는 TDS 7.4에 인증서 로그인이 없어 받지 않는다. TLS 1.3 서버는 우리가 로그인을 보낸 뒤에 인증서를 거절해, 까닭을 담은 경고보다 끊김이 먼저 닿을 수 있다. 드라이버는 인증서를 내밀었는지를 적어 두고(`CertificateOffer`), 내민 뒤 첫 응답 전에 끊기면 서버에 닿지 못한 것이 아니라 인증서를 확인하라고 알린다.
  - 파일은 `dadb-driver-net`의 `client_cert.rs`가 읽는다. 인증서는 PEM과 DER, 키는 PKCS#8, PKCS#1, SEC1의 PEM과 DER이다. 암호는 PKCS#8의 PBES2만 푼다. 옛 PEM 암호화(`Proc-Type: 4,ENCRYPTED`)와 PKCS#12는 읽지 않고, 옛 암호화면 바꾸는 방법을 안내한다. 암호를 푸는 계산이 길어 `spawn_blocking`에서 한다.
  - 인증서와 키가 짝이 아니면 서버에 닿기 전에 알린다. 서버의 거절은 TLS 경고로 온다. `TlsFailure::ClientCertRefused`의 갈래로 나눠 발급 기관, 기한, 폐기, 그 밖을 달리 안내한다.
  - 인증서는 서버가 요구할 때만 간다. TLS 모드가 `끔`이면 쓰지 않고, 연결 창은 그 조합을 저장하지 않는다. 취소 요청의 연결에도 같은 인증서를 쓴다.
  - TLS 세션을 다시 쓰지 않는다. 연결마다 인증서를 확인하게 하려는 것이다.
- `Connection::transport`는 "가능하면"이 실제로 암호화됐는지 알리려고 둔다. 드라이버는 핸드셰이크를 마쳤는지로 정하고, 연결할 때 쿼리를 더 보내지 않는다. 화면은 상태 줄에 `연결됨: 이름 · TLS` / `· 암호화 안 됨`으로 보인다.

**에러**: 상황별 enum으로 나눈다([Rust 코딩 지침](../manual/rust_style.md) 3절). 드라이버의 원인 에러는 `BoxError`로 담는다.

| enum | 갈래 | 뜻 |
|---|---|---|
| `ConnectError` | `Unreachable(BoxError)` | 서버에 닿지 못함(주소, 포트, 시간 초과) |
| | `Rejected(ServerError)` | 서버가 거절함(인증 실패, DB 없음, 연결 수 초과) |
| | `ReadOnlyNotApplied` | 읽기 전용을 요청했는데 DB에 걸지 못했거나 걸렸는지 확인하지 못함(#20) |
| | `Auth(AuthFailure)` | 클라이언트 쪽에서 인증을 마치지 못함(#21). 갈래: `UnsupportedMethod { supported }`(서버가 요구한 방식을 드라이버가 지원하지 않음. 화면은 지원 방식을 안내한다), `Other`(서버가 보낸 인증 응답이 맞지 않음 등). 서버가 비밀번호를 거절한 것은 `Rejected`다 |
| | `Tls(TlsFailure)` | TLS 연결이나 인증서 검증 실패. 갈래: `ServerRefused`(서버가 TLS를 받지 않음), `UnknownIssuer`, `NameMismatch { host, presented }`, `Expired`, `NotYetValid`, `Revoked`, `CaFile { path, reason }`, `ClientCertFile`·`ClientKeyFile`(클라이언트 인증서나 키를 쓰지 못함), `ClientCertRefused`(서버가 요구했거나 받지 않음. 경고 없이 끊긴 것은 `Closed`), `Other`. 화면은 갈래마다 할 일을 안내한다 |
| | `UnsupportedTarget` | 드라이버가 받지 않는 모양의 연결 설정(네트워크 드라이버에 파일 대상 등)(#27). 화면은 연결을 새로 만들게 안내한다 |
| `QueryError` | `Cancelled` | 사용자가 요청한 취소. `statement_timeout`처럼 서버가 스스로 멈춘 것은 `Server`다 |
| | `Server(ServerError)` | 서버 에러. 문법 오류도 여기에 온다 |
| | `ConnectionLost(BoxError)` | 연결이 끊김. PostgreSQL 드라이버는 서버 에러의 severity가 FATAL·PANIC이면 이것으로 본다(서버가 세션을 끝낸다). severity를 보내지 않는 9.6 미만 서버만 SQLSTATE(08xxx, 57P01~57P03)로 본다. ERROR 수준의 08xxx(`dblink`가 다른 서버에 붙지 못함 등)는 `Server`다(#21). 서버가 끊으며 보낸 메시지가 있으면 원인에 `ServerClosed { message }`를 담고, 화면은 `lost_reason()`으로 꺼내 `연결이 끊겼습니다(서버: …)`로 보인다(#75) |
| | `ParametersUnsupported { count }` | `$1` 같은 매개변수가 값 없이 온 SQL. 서버에서 실행하기 전에 막는다(#21). 에디터에서 실행하면 앱이 먼저 값을 묻는다(#165, 아래 "매개변수") |
| | `Decode { column, source }` | 결과를 받는 도중 어느 열의 값을 해석하지 못함. 그 뒤의 행은 받지 않는다(#21) |
| | `ClientCopy(ClientCopy)` | 보낼 수 없는 `COPY`(`FROM STDIN`, `binary` 형식이나 UTF8이 아닌 `ENCODING`의 `TO STDOUT`). 보내기 전에 막고 연결은 그대로다(#22, #82). text·csv 형식의 `TO STDOUT`은 결과로 받는다(아래 "PostgreSQL 드라이버의 연결과 실행"). 서버 파일 COPY는 열 없는 문장으로 실행된다 |
| | `Unexpected(BoxError)` | 드라이버가 처리하지 못한 응답 |
| `CancelError` | `Unreachable(BoxError)` | 취소 요청을 보내지 못함 |

`ServerError`는 SQLSTATE, 메시지, 자세한 설명, 힌트, 에러가 난 곳(SQL 안의 글자 위치, 1부터), DB 고유 에러 번호(`native_code: Option<i32>`, MySQL의 `1146` 등, #27)를 담는다. 화면 문구는 `{메시지} (SQLSTATE {sqlstate})`이고 번호가 있으면 `(SQLSTATE 42S02, 에러 1146)`처럼 붙인다. MySQL은 에러 위치를 주지 않는다. SQLite는 SQLSTATE가 없어 `sqlstate`가 빈 글자이고 `{메시지} (에러 1)`로 보인다. 번호도 없으면 메시지만이다(#28).

## app과 드라이버 연결

#9에서 정했다. 정한 이유와 검토한 안은 [Task #9 수행계획서](../plans/task_9.md) 3.1~3.6절과 4절에 있다.

```
화면(GPUI 실행기)                                   tokio 런타임(작업 스레드 2, 첫 연결 때 만든다)
  ConnectionPanel ── 연결 요청 ──▶ MainView ── session::open ──▶ Driver::connect × 2(에디터, 트리)
  SqlEditor ── Ctrl+Enter ──▶ MainView ── SessionHandle ── 명령 채널 ──▶ 세션 작업(에디터 연결)
  ResultPanel ◀── 이벤트 채널(SessionEvent) ── MainView ◀────────────────  └ 열린 결과 하나
  취소 버튼 ── CancelGate(명령 채널을 거치지 않음) ── CancelHandle ────────▶ 서버
  CatalogModel ── CatalogHandle ── 명령 채널 ──▶ 트리 작업(트리 연결, 요청을 하나씩)
               ◀── 이벤트 채널(CatalogEvent) ──┘
```

- **SSH 터널**(#29): 연결에 SSH 설정이 있으면 `session::open`이 터널을 먼저 연다. 에디터 연결과 두 번째 SSH 로그인을 함께 하고 둘 다 되어야 연결됨이다. 취소는 두 번째 로그인이 맺는 세션으로 가기 때문이다. 터널이 끊기면 세션과 트리 작업이 연결 끊김의 원인을 터널의 까닭(`Tunnel::lost`)으로 바꿔 보낸다(`app/src/tunnel.rs`의 `explain_lost`). 자세한 것은 아래 "SSH 터널" 절에 있다.
- **연결 둘**(#24): 연결할 때 에디터 연결과 스키마 트리 전용 연결을 맺는다(`session::open`). 에디터 연결은 실행 중인 쿼리나 다 받지 않은 결과(최대 5분)가 빌리고 있을 수 있어, 그동안에도 트리를 펼치려면 연결이 따로 있어야 한다. 정한 이유는 [Task #24 수행계획서](../plans/task_24.md) 3.4절, 4.1절에 있다.
  - **차례로 맺는다.** 에디터 연결을 맺으면 바로 연결됨이고(연결 시간은 #24 전과 같은 연결 하나), 트리 연결은 그 뒤 따로 맺는다(`Opened::catalog`, `CatalogConnect`). 맺는 동안 트리 자리는 `불러오는 중…`이다. 처음에는 둘을 동시에 맺었으나, 서버 연결 한도에 자리가 하나 남았을 때 에디터 연결이 거절될 수 있어 바꿨다. PostgreSQL의 역할 한도(`CONNECTION LIMIT`)는 맺는 중인 연결까지 세어, 한도 1에서 3회 중 1회는 에디터 연결이 졌다(#24 6단계, 작업지시자 결정).
  - 두 연결은 같은 설정(TLS, 읽기 전용, 시간 제한)이다. 비밀번호는 한 번만 받고 트리 연결을 맺은 뒤(에디터 연결이 실패하면 그때) 설정과 함께 버린다.
  - 에디터 연결이 실패하면 연결 실패다(트리 연결은 맺지 않는다). 트리 연결만 실패하면 연결됨이고 트리 자리에 원인을 보인다(`CatalogOpen::Failed`). 서버 연결 수 한도가 흔한 원인이다. 다시 시도는 다시 연결로 한다(비밀번호를 남기지 않기 때문이다).
  - 트리 연결을 맺는 동안 끊거나 다시 연결하면 맺기를 멈춘다(모델을 버리면 기다리던 작업이 tokio 작업을 중단한다).
  - 상태 줄(`연결됨: 이름 · TLS`)은 에디터 연결을 따른다. 트리 연결은 에디터 연결과 수명이 같다(끊기, 다시 연결, 창 닫기). 창을 닫을 때 트리 조회는 기다리지 않는다.
  - 서버의 연결 목록에서 두 연결은 앱 이름으로 가린다(#62, 24-6): 에디터 연결은 `DA-DB`, 트리 연결은 `DA-DB tree`다. 연결 설정의 용도(`ConnectionConfig::purpose`, `ConnectionPurpose`)를 `session::open`이 트리 연결에 `Catalog`로 주고, 드라이버가 PostgreSQL `application_name`, MySQL 연결 속성 `program_name`에 넣는다. SQLite는 알릴 곳이 없다. MySQL의 취소 연결(`KILL QUERY`)은 `DA-DB`다. 측정·확인 스크립트는 이것을 안다(`check_cancel.ps1`은 `pg_sleep`을 실행한 백엔드를 보고, `measure_memory.ps1`은 두 이름의 연결이 대상마다 2개인지 센다).
  - **커밋하지 않은 DDL은 트리에 보이지 않는다.** 연결이 다르기 때문이다. 커밋한 뒤 새로고침하면 보인다.
- **트리 작업**(`app/src/catalog_session.rs`, #24): 트리 연결 하나를 든 tokio 작업이다. 요청(스키마, 관계, 열 목록)을 받은 순서대로 하나씩 처리한다.
  - 요청마다 번호(`LoadId`, 늘기만 한다)를 붙이고 `CancelGate::begin`으로 시작한다. 늦게 닿은 취소가 다음 조회를 멈추지 않게 하려는 것이다(아래 "취소 순서").
  - 조회를 기다리는 동안에도 명령을 받는다. 실행 중인 요청을 거두면 서버에 취소를 보내고, 줄 서 있는 요청을 거두면 줄에서 뺀다. 거둔 요청은 결과를 보내지 않는다.
  - 화면 쪽의 `CatalogModel`(`app/src/catalog_model.rs`)이 결과를 트리 저장소(`catalog_tree.rs`, 아래 "스키마 트리")에 넣는다. 모델은 연결마다 새로 만들어, 다시 연결하면 옛 연결의 늦은 결과가 새 모델에 붙지 않는다.

- **tokio 런타임**(`app/src/runtime.rs`): 첫 연결 때 멀티 스레드 런타임(작업 스레드 2)을 만든다. 앱을 띄울 때 만들지 않아 콜드 스타트와 연결 전 메모리에 들지 않는다.
  - `spawn`은 GPUI 작업에서 기다릴 수 있는 `DbTask`를 돌려준다. 버리면 tokio 작업도 중단한다.
  - 취소 요청처럼 기다리지 않는 일은 `spawn_detached`로 띄운다.
- **세션**(`app/src/session.rs`): 연결 하나마다 tokio 작업 하나가 연결과 열린 결과를 든다. 결과 스트림이 연결을 빌리기 때문이다.
  - 화면이 보내는 명령: `Execute`(문장 목록, 첫 묶음 한도, 탭을 줄 앞 결과의 최대 수(#23)), `NextChunk`(묶음 한도), `Close`
  - 세션이 보내는 이벤트: `Statement`(몇 번째 문장을 보내는지, 보내기 직전의 트랜잭션 상태 #63), `Timing`(실행 시간), `Columns`, `Chunk`, `End`, `Command`, `Failed`, `Closed`, `IdleClosed { how }`(#22, 닫은 방법 #63), `Earlier`(앞 문장의 결과, #23), `Queued`(앞 결과를 받아서 버린 뒤 실행한다, #63), `CommitModeSet`·`Finished`(커밋 방식 바꾸기와 커밋·롤백의 답, #63), `CancelNotice { report }`(느리거나 실패한 취소 요청, #75), `Messages { messages }`(서버 메시지, #155). `Chunk`에는 드라이버가 남은 행을 모두 받아 두었는지(`fully_read`, #75)가 실린다
  - 연결할 때 드라이버의 방언과 접근 방식을 받아 둔다(`Session::dialect`, `Session::access`). 실행 전 판별에 쓴다. 트랜잭션 상태 칸도 받아 둔다(`Session::transaction`, #35). 연결을 버리기 전의 확인과 상태 줄이 읽는다. 연결할 때의 커밋 방식(`Session::commit_mode`)도 받아 둔다(#63). 취소해도 트랜잭션이 남는지는 드라이버를 들고 있다가 문장마다 묻는다(`Session::cancel_keeps_transaction`, #122).
  - 명령과 이벤트에는 실행 번호(`RunId`)가 붙는다. 다시 실행했을 때 이전 실행의 늦은 이벤트를 화면이 버린다.
  - 묶음을 보낸 뒤 스트림이 끝을 이미 읽었으면(`finished()`) 바로 `End`를 보낸다. 그래서 작은 결과는 다음 요청 없이 바로 다 받음이 된다.
  - 실행 중이거나 결과를 열고 있는 세션을 버리면(다시 연결, 연결 끊김, 창 닫기) 먼저 취소를 보낸다. 줄 서 있던 실행은 보내지 않는다.
  - 그 실행에는 이벤트가 더 오지 않으므로 결과 패널은 "취소됨"으로 끝낸다(연결 끊김이면 그 에러를 보인다). 다만 탭이 새 연결을 쓰기 시작할 때(그 연결을 다시 맺음, 탭을 다른 연결로 옮김, #62)는 세션을 버리기 전에 그 탭의 결과 패널을 비우고 끊은 실행을 알림 줄에 남긴다(아래 "결과 표"의 "연결을 바꿀 때", #36).
  - 세션 작업이 끝났는데(패닉 포함) 화면이 그 세션을 쥐고 있으면 연결 실패로 보이고 다시 연결하게 한다(#22).
  - **끝 인사**(#75, 27-10): 세션·트리 작업과 연결 시험은 연결을 버리기 전에 `Connection::close`를 부른다(`close_quietly`). 1초(`CLOSE_WAIT`)가 지나면 그만두고 버린다. 세션 본문을 `serve_session`·`serve`로 나눠 어떤 길로 끝나도(명령 채널 닫힘, 연결 끊김, 에러) 한 번 부른다. 세션 작업이 패닉하면 부르지 않는다.
- **취소 순서**(`app/src/cancel_gate.rs`, #22): 화면은 실행 번호를 붙여 취소를 부른다. 그 실행이 지금 문장을 실행 중일 때만 서버에 보내고, 아직 시작하지 않았으면 보내지 않고 그 실행을 건너뛴다. 세션은 문장마다 `begin`으로 시작하는데, 나가 있는 취소가 모두 돌아올 때까지(최대 5초) 기다리고, 같은 잠금 안에서 드라이버의 취소 표시를 지운 뒤 "실행 중"을 기록한다. 그래서 다시 실행할 때 이전 실행에 보낸 취소가 새 쿼리를 멈추지 않는다.
  - 기다리는 동안 그 실행을 취소하거나 세션을 버리면 `begin`은 바로 `Cancelled`·`Closed`로 끝난다(#75, 22-2). 서버에 닿지 않는 취소가 나가 있어도 5초를 채우지 않는다.
  - **느리거나 실패한 취소 요청**(#75, 22-14): 요청마다 걸린 시간과 결과를 잰다. 실패하거나 3초(`SLOW_CANCEL`)를 넘으면 `CancelReport::{Slow, Failed}`를 세션 이벤트 `CancelNotice`로 보낸다. 취소 문은 이벤트 채널의 약한 송신자만 든다(채널이 닫히는 것이 세션이 끝났다는 알림이다). 화면은 그 실행(셀 편집 저장 포함)을 시작한 결과 패널이 그 뒤 다른 실행을 하지 않았으면 알림 줄에 더한다(`취소 요청이 4.2초 걸렸다`, `취소 요청이 실패했다: 취소 요청이 시간 안에 끝나지 않았다`). 실패의 글은 드라이버 에러(`CancelError`)의 원인 글이다. 실행이 끝난 뒤에도 올 수 있고, 실행 상태는 바꾸지 않는다.
- **여러 문장 실행**(#22): Ctrl+Enter는 선택 영역이 있으면 그 안의 문장들, 없으면 커서가 있는 문장을 실행한다(core `statements_to_run`, 아래 "안전 장치"). 세션은 한 실행 번호로 문장을 순서대로 보내고 첫 에러에서 멈춘다. 문장마다 따로 커밋된다. 실패나 취소는 몇 번째 문장에서 멈췄고 앞의 몇 개가 실행됐는지 상태 줄에 보인다(문장 사이에서 취소되면 다음 문장의 `Statement`를 보낸 뒤 취소로 끝낸다). 마지막 문장의 결과만 열어 두고, 앞 문장이 낸 행은 취소하지 않고 받아서 버린다. 서버 에러 위치는 그 문장의 시작 위치를 더해 에디터 위치로 바꾼다.
  - **롤백으로 끝난 커밋에서도 멈춘다**(#53). 마지막이 아닌 문장이 `CommitRolledBack`이면 에러가 아니어도 `Timing`과 `Command`를 보내고 멈춘다. 커밋된 줄 알고 쓴 뒤 문장(작업용 테이블 지우기 등)이 트랜잭션 밖에서 실행되지 않게 하려는 것이다. 상태 줄은 `문장 1/2에서 멈춤: 커밋하지 못하고 롤백했다(트랜잭션이 실패 상태였다)`다. 실행 안에서는 에러가 나면 이미 멈추므로, 실행 전부터 실패 상태였을 때만 해당한다.
  - **서버 메시지**(#155, `session/messages.rs`의 `MessageRelay`): 두 때에 칸을 비워 `Messages`로 보낸다. 다른 이벤트를 보내기 바로 앞(그래서 메시지는 그 문장의 끝보다 먼저 닿는다)과, 메시지가 온 뒤 100 ms마다(오래 걸리는 문장의 진행 상황)다. 메시지가 쏟아져도 화면은 1초에 열 번쯤만 받는다. MySQL 경고만 문장이 끝난 뒤에 온다. 화면은 그 실행(셀 편집 저장 포함)을 시작한 결과 패널에 주고, 그 뒤 다른 실행을 시작했으면 버린다. `커밋`·`롤백` 단추로 끝낼 때 온 메시지는 보일 패널이 없어 버린다.
  - **앞 문장의 결과**(#23): 다음 문장을 같은 연결로 보내려면 앞 결과를 끝내야 한다. 그래서 앞 문장이 열 있는 결과를 내면 첫 묶음(1,000행 또는 4 MiB)과 그 뒤에 행이 더 있었는지를 `Earlier`로 보내고 나머지는 받아서 버린다. 탭 상한(`Execute`에 실어 보낸 수, 앞 결과 19개)을 넘은 앞 결과는 묶음을 보내지 않고 `EarlierResult::Dropped`로 알린 뒤 바로 받아서 버린다. 화면이 버릴 결과를 서버가 열어 둔 채 기다리지 않게 하기 위해서다. 화면은 이것으로 결과 탭을 만든다(아래 "결과 표").
  - **문장 하나의 결과 여럿**(#76): 마지막 문장은 결과를 다 받으면 `next_result`로 다음 결과를 연다. 바로 열리지 않으면 `ResultEnd`를 먼저 보내 화면이 기다리는 중임을 보인다(`3행 받음. 문장의 나머지를 실행 중…`, 취소할 수 있다). 마지막이 아닌 문장은 결과마다 `Earlier`를 보낸다(`part`가 그 문장의 몇 번째 결과인지다). 결과를 닫거나 받아서 버릴 때도 문장의 나머지를 끝까지 돌린다. 뒤에 쓰기가 있을 수 있다.
    - 다음 결과를 기다리는 동안에도 명령(닫기, 새 실행)을 듣는다. 탭을 닫으면 문장의 나머지를 받아서 버린다.
    - 탭이 다 찬 뒤 바로 이어지는 결과(반복문의 `SELECT`)는 열지 않고 건너뛰며, `EarlierResult::Dropped { count }`로 수만 알린다. 1,000개마다 쉬어 취소를 듣는다.
- **오래 열린 결과**(#22): 더 받을 행이 남은 결과를 5분 동안 더 받지 않으면 세션이 한 묶음을 더 받아 본다. 끝이면 `End`로 끝낸다(행 수가 묶음 한도의 배수인 결과는 드라이버가 끝을 아직 읽지 않았을 뿐이다). 남은 행이 있으면 `IdleClosed { how }`를 보내고 아래 닫기 규칙으로 결과를 끝낸다. 다 받지 않은 결과는 서버 쿼리가 스냅숏과 잠금을 쥔 채 남아 VACUUM과 DDL을 막기 때문이다. 상태 줄은 닫은 방법을 알린다(취소했는지, 쓰기나 트랜잭션을 잃지 않게 받아서 버리는지).
  - 드라이버가 남은 행을 모두 받아 둔 결과(`ResultStream::fully_read`, SQLite 미리 읽기가 끝까지 읽음)는 그런 것을 쥐지 않으므로 닫지 않는다. 상태 줄도 `1,000행 받음(더 있음)`이다(5분 글이 없다, #75 28-8).
- **열린 결과 닫기 규칙**(#54에서 오래 열린 결과에 두었고 #63에서 넓혔다, `run_guard::close_rule`). 세션이 사용자가 누르지 않은 일로 열린 결과를 닫는 곳은 모두 이 규칙을 따른다: 오래 열린 결과, 닫기 명령(다시 실행, 같은 연결의 다른 탭 실행, 탭 닫기, 탭을 다른 연결로 옮기기, 내보내기 실패), 결과가 열린 채 온 실행·커밋 방식 바꾸기·커밋·롤백. 사용자가 누른 취소와 연결을 버리는 일(다시 연결, 끊기, 창 닫기)은 지금처럼 취소한다(잃는 작업 확인을 거친다).
  - 세션 작업은 그 순간의 트랜잭션 상태 칸(결과를 받는 동안에는 문장 앞의 상태)과 문장, 드라이버 능력을 본다.
  - **쓰기 결과**(읽기 문장이 아닌 것, `is_read_only_sql`)는 취소하지 않고 남은 행을 받아서 버린다. 연결이 읽기 전용이면 쓰기로 보지 않는다.
  - **트랜잭션 밖의 읽기**는 취소한다.
  - **트랜잭션 안(실패 포함)의 읽기**는 드라이버가 그 문장을 취소해도 트랜잭션이 남는다고 하면 취소하고, 아니면 받아서 버린다. 받아서 버리는 것은 PostgreSQL에서 행을 잠그거나(`FOR UPDATE`) 모르는 함수를 부르는 읽기다(#122).
  - 화면이 이미 취소한 실행이면 세션은 취소를 다시 보내지 않는다(`CancelGate::cancel_once`는 그 문장에 실제로 보냈는지 본다).
  - 읽기 전용 연결도 PostgreSQL 트랜잭션 안의 그런 읽기는 받아서 버린다. 취소하면 트랜잭션이 실패해 다음 문장까지 거절되기 때문이다(수행계획서 4절은 "늘 취소"였다).
  - **받아서 버리는 동안 온 실행·커밋 방식 바꾸기·커밋·롤백은 다 버린 뒤에 한다.** 실행이면 `Queued`를 보내 화면이 기다리는 까닭을 알린다("앞 결과의 남은 행을 받아서 버린 뒤 실행한다…"). 받아서 버리는 동안의 SQL은 `Session::draining`으로 읽는다. 연결을 버리는 일은 이것도 취소하므로 잃는 작업 확인에 넣는다(22-1).
  - 버리기를 기다리지 않는 두 경우(최종 검토): 줄 선 실행을 사용자가 취소하면 그 실행은 바로 취소로 끝나고 버리기는 이어 간다(`CancelGate::wait_cancelled`). 트랜잭션 안에서 롤백이 오면 버리던 결과를 취소한다(어차피 버릴 트랜잭션이다). 큰 결과를 버리는 동안 멈추려면 줄 선 실행을 취소한 뒤 롤백한다. PostgreSQL의 흔한 읽기는 #122부터 버리지 않고 취소한다.
  - **취소하지 않는 까닭**: 트랜잭션 안에서 저장점 없이 취소하면 PostgreSQL 서버는 트랜잭션을 실패 상태로 만들어, 사용자가 누르지 않은 일로 커밋하지 않은 변경을 잃는다. 트랜잭션 밖이어도 쓰기 결과(`DELETE … RETURNING`, `CALL`)는 문장이 끝나야 커밋되고, 받는 도중에 취소하면 SQLite 엔진과 MariaDB 서버는 그 쓰기를 되돌린다(드라이버 테스트로 확인). PostgreSQL 서버는 모아 둔 `RETURNING` 행을 보내는 동안 취소를 받지 않고 끝까지 보낸다.
  - 취소한 결과도 취소 에러가 올 때까지 이어 읽는다. 결과를 그냥 버리면 서버가 보내다 막힌 채 남을 수 있고(MySQL 드라이버는 버린 결과를 다음 명령 때에야 읽는다), 취소가 닿지 않으면 끝까지 받는다.
  - **판별의 한계**: 쓰는 함수를 부르는 `SELECT f()`는 읽기로 보여 취소된다(실행 중인 쓰기 확인과 같은 한계, 아래 "안전 장치"). 트랜잭션 밖이면 그 함수의 쓰기가 되돌려질 수 있다. 읽기 전용 연결에서는 쓸 수 없어 해당하지 않는다. 다만 읽기 전용 연결도 임시 테이블에는 쓸 수 있다. 연결을 닫으면 사라지는 값이라 잃을 작업으로 보지 않고, 그런 쓰기 결과(`DELETE FROM 임시 … RETURNING`)도 취소한다.
  - 상태 칸이 틀리면 트랜잭션을 깨뜨리므로, PostgreSQL 관찰기는 경계를 잃으면 칸을 "트랜잭션 안"으로 둔다(아래 "PostgreSQL 드라이버의 연결과 실행"). MySQL과 SQLite는 트랜잭션 안의 읽기를 취소해도 문장만 멈춰, 칸이 틀려도 잃는 것이 없다.
- **실행 시간**(#22): 세션이 첫 문장을 실제로 보낸 때부터(취소를 기다린 시간 제외) 마지막 문장의 첫 응답이나 실패(또는 멈춤)까지를 재어 `Timing`으로 보낸다. 상태 줄은 끝난 문구 뒤에 ` · 35 ms`처럼 붙이고, 첫 응답을 기다리는 동안 1초마다 `실행 중… 3초`로 다시 그린다.
- **창을 닫을 때**(#22): 창 닫기 훅(`on_window_should_close`)이 닫기를 한 번 멈춘다. 실행 중이 아니고 잃는 작업도 없으면 바로 닫는다. 실행 중인 쓰기나 커밋하지 않은 트랜잭션이 있으면 잃는 작업 확인 창("취소하고 닫기"·"롤백하고 닫기", #35)을 먼저 띄운다(아래 "안전 장치"). 실행 중이면 취소가 서버에 닿을 때까지 최대 1초 기다린 뒤 코드로 창을 닫는다. 창 닫기가 아닌 길로 앱이 끝나면 앱 종료 훅에서 같은 취소를 기다린다(GPUI가 200 ms에서 끊는다). 물을 것이 있는데 다른 대화상자가 떠 있으면 닫지 않고 그 창을 먼저 닫으라고 알린다. 파일을 저장할지 탭마다 물을 때는 그 탭을 먼저 고른다(#124).
- **실행 상태**(`app/src/query_state.rs`, 순수 함수)

  | 상태 | 뜻 |
  |---|---|
  | `Idle`, `NotConnected` | 실행한 적 없음, 연결 없이 실행하려 함 |
  | `Running` | `execute`를 보낸 때부터 첫 응답 전까지(오래 걸리는 쿼리는 여기서 기다린다) |
  | `Streaming { received, more, fetching, fully_read }` | 받는 중. `fetching`이면 다음 묶음을 요청해 두었다. `fully_read`면 쉬어도 닫지 않는다(#75) |
  | `Done`, `CommandDone { rows_affected, outcome }` | 다 받음, 열 없는 문장 완료. `outcome`이 `CommitRolledBack`이면 상태 줄이 `커밋하지 못하고 롤백했다(트랜잭션이 실패 상태였다)`다(#53). `CommitLeftOpen`이면 `아직 커밋되지 않았다(겹쳐 연 트랜잭션의 안쪽만 닫혔다). 한 번 더 커밋한다`다(#76) |
  | `Cancelling`, `Cancelled` | 취소를 보냄(그 뒤에 온 행도 붙인다), 취소됨(받은 행은 남김) |
  | `Failed { message, position }` | 실패. 서버 에러 위치로 에디터 커서를 옮긴다 |
  | `ReadOnlyBlocked` | 읽기 전용 연결에서 읽기 전용을 푸는 문장이라 보내지 않았다(#20) |
  | `NothingToRun` | 커서나 선택 영역에 실행할 문장이 없었다. 실행 중인 실행이 있으면 바꾸지 않는다(#22) |
  | `IdleClosed { received, how }` | 더 받을 행이 남은 결과를 5분 동안 더 받지 않아 닫았다. 받은 행은 남는다(#22). `how`는 닫은 방법이다(취소, 받아서 버림, #63) |
  | `Closed { received }` | 같은 연결의 다른 탭이 실행하거나 커밋하려고 더 받을 행이 남은 결과를 닫았다. 받은 행은 남는다(#63) |
  | `Exporting { received, written, format }` | 열린 결과를 `format`(#83) 파일로 내보내며 남은 행을 이어 받는 중. 이어 받은 행은 표에 붙이지 않는다(#23, 아래 "결과 표"). 다시 실행해 내보내기도 이 상태다(#83) |
  | `ExportFinishing { received, written, format }` | 이어 받던 결과를 끝까지 받았고 쓰는 작업이 파일을 끝내기를 기다린다. 서버 쪽 실행은 끝나 취소 버튼이 없다(#23) |
  | `Exported { shown, written, file }`, `ExportFailed { message, received, rest, format }` | 이어 받아 끝까지 내보냄(표에는 `shown`행. `file`은 형식, 다시 실행했는지, 정렬·거르기 반영, 쓰면서 바꾼 것이다, #83), 쓰지 못함(`rest`: 결과를 닫기 규칙으로 닫음(#63), 또는 이미 끝까지 받음)(#23) |

  - 지금 실행이 아닌 이벤트는 상태를 바꾸지 않는다.
  - 취소를 보냈어도 문장이 먼저 끝나 `Command`가 오면 `CommandDone`이다. 변경은 이미 반영됐다(롤백으로 끝난 커밋 문장이면 반영된 것이 없고, 상태 줄이 그렇게 알린다).
  - 취소를 보냈어도 결과가 먼저 끝나 `End`가 오면 `Done`이다. 정상 결과로 끝난다. 단 이어 받아 파일로 간 행이 있으면 표에 그 행이 없으므로 `Cancelled`다(#23).
- **다음 묶음**: `DataTable`의 `load_more`를 쓴다. 묶음 한도는 1,000행 또는 4 MiB다(#22). 표 끝까지 남은 행이 마지막 묶음 행 수의 절반(1~500행) 아래면 다음 묶음을 요청한다. 긴 값이 많아 묶음이 작아진 결과에서 500행을 기준으로 두면 잇따라 요청해 바이트 한도가 막으려던 메모리를 결국 잡기 때문이다. 요청 중에는 다시 요청하지 않는다. 정렬한 동안과 파일로 이어 받는 동안에는 표가 요청하지 않는다(#23).
- **취소 버튼**: 실행 중이거나 더 받을 결과가 열려 있을 때만 보인다. 실행 중인 쓰기 확인은 지금 실행 중인 문장 하나로 판단한다(#22). 다시 실행과 탭 닫기·옮기기는 실행 중(첫 응답 대기, 취소 중, 파일로 이어 받는 중)인 문장만 본다. 더 받을 행이 남은 쓰기 결과는 닫기 규칙이 취소하지 않기 때문이다. 그 문장을 취소하면 트랜잭션이 실패하는 경우(PostgreSQL 트랜잭션 안, 읽기 포함)도 묻는다(`run_guard::cancel_loses_transaction`, #63 최종 검토). 연결을 버리는 일(다시 연결, 끊기, 창 닫기)은 열린 결과와 받아서 버리는 중인 결과도 본다(#63).
  - 누르면 같은 처리 안에서 상태를 "취소 중"으로 바꿔 다음 프레임에 보인다.
  - 처음 누르면 취소를 보내고 결과를 닫는다. 취소 중에 다시 누를 수 있다.
- **연결 정보**: 창 왼쪽 연결 패널의 저장된 연결로 연결한다(아래 "연결 저장"). 비밀번호는 화면 문구(이름, 연결 대상, 상태, 에러)에 들어가지 않는다.
- **드라이버 목록**(`app/src/driver_choice.rs`, #27): `MainView`가 드라이버마다 `DriverChoice { id, name, form }`을 만들어 패널과 연결 대화상자에 넘긴다. `match_driver(drivers, profile)`가 저장된 연결을 열 드라이버를 찾는다(`Usable`, 이 빌드에 없는 `Missing`, 모양이 다른 `Mismatch`). 패널의 연결 버튼·행 두 번 누르기와 `MainView`의 연결 흐름이 같은 판단을 쓴다. app은 드라이버 이름으로 분기하지 않는다.

## 연결 여러 개

#62에서 정했다. 정한 이유와 검토한 안은 [Task #62 수행계획서](../plans/task_62.md) 3절에 있다. 연결을 여러 개 함께 열고, 에디터 탭마다 쓸 연결을 고른다.

| 몫 | 하는 일 |
|---|---|
| app `live.rs` | 연결 키 `LiveKey`(`Saved(ConnectionId)`, 그 서버의 다른 DB `Database(ConnectionId, DatabaseKey)`(#161), 측정 모드 `Probe(n)`), 열린 연결 하나 `LiveConnection`(이름·표시, 연결 번호 `generation`, 세션, 트리 모델, 연결·이벤트 작업, 마지막 실행 `LastRun`), 순수 함수(`connect_plan`, `tab_counts`) |
| app `MainView` | 연결 목록, 연결마다의 연결 요청(`pending`), 실행 번호. 연결·다시 연결·끊기·삭제, 탭 붙이기, 고른 탭을 따르는 표시 |
| app `SqlWorkspace`, `SqlTab` | 탭마다 쓰는 연결(`SqlTab::connection`, 저장하지 않는다), 연결마다의 자동완성 트리 |
| app `ConnectionPanel`, `panel_rows` | 열린 연결마다 상태·트리·펼친 자리·쓰는 탭 수, 끊기 버튼, 아래 상태 줄(고른 탭의 연결) |

**연결과 탭**
- 같은 저장 연결은 하나만 연다. 연결 행은 연결 중·연결됨·실패·끊김(연결 끊김, 세션 종료)일 때 있고, 끊기·삭제로 빠진다.
- **연결 버튼·두 번 누르기**(`connect_plan`): 고른 탭이 그 연결을 쓰게 한다. 다른 탭이 쓰는 열린 연결(연결됨, 연결 중)이면 다시 연결하지 않고 탭만 붙인다. 고른 탭이 이미 쓰는 연결이면 일부러 다시 연결하는 것이다(연결 버튼만, 두 번 누르기는 하지 않는다).
- 묻는 것: 다시 연결이면 그 연결의 잃는 작업(실행 중인 쓰기, 커밋하지 않은 트랜잭션). 탭을 다른 연결로 옮기면 그 탭이 든 실행 중인 쓰기만 묻는다(떠나는 연결은 열린 채라 트랜잭션은 남는다).
- **탭을 옮기면**(연결, 에디터 위 줄의 연결 선택 상자) 그 탭의 결과 패널을 비운다. 이전 연결의 실행에 취소를 보내고 알림 줄에 이전 연결 이름으로 남긴다(`ResultPanel::switch_connection`). 그래서 탭의 결과 패널이 든 실행은 늘 그 탭의 연결 것이다.
- 새 탭(새로, 새 탭에 연 파일, 마지막 탭을 닫으면 남기는 빈 탭)은 고른 탭(닫은 탭)의 연결을 쓴다. 앱을 다시 열면 탭은 쓰던 저장 연결을 가리키기만 하고 연결하지 않는다(#123. 운영 DB에 저절로 붙는 것을 피한다). 선택 상자에 `이름 (연결 안 됨)`과 `"이름"에 연결`이 보이고, 그대로 실행하면 그 연결에 연결되어 있지 않다고 알린다. 한 탭에서 연결하면 같은 연결을 가리키던 탭이 모두 쓴다. 가리키는 연결을 목록에서 찾지 못하면(목록을 읽지 못한 실행 등) `연결 없음`으로 보이고, 작업 공간의 값은 그대로 둔다.
- **끊기**(버튼, 연결 행 메뉴): 그 연결의 잃는 작업을 묻고(`취소하고 끊기`·`롤백하고 끊기`) 뺀다. 그 연결을 쓰던 탭은 "연결 없음"이 되고 결과 패널은 세션을 놓는다. 다시 열어도 되살리지 않는다(#123). 삭제도 그 연결만 뺀다. 열지 않은 연결을 지워도 그 연결을 가리키던 탭은 "연결 없음"이 된다.
- **연결 끊김·세션 종료**: 그 연결의 세션만 버리고 행과 탭은 남는다. 다시 연결하면 그 탭들이 그대로 쓴다.

**서버의 다른 DB**(#161, [Task #161 수행계획서](../plans/task_161.md) 3절)
- 다른 DB는 저장된 연결의 설정에서 DB 이름만 바꾼(`ConnectionProfile::with_database`) 따로 연 연결이다. 에디터 연결과 트리 연결이 둘 다 있어 탭, 트랜잭션, 취소, 읽기 전용, 운영 표시가 다른 연결과 같은 코드로 돈다. DB 하나를 열면 서버 연결이 둘 는다. 앱의 메모리는 DB마다 0.2 MB쯤이고 불러온 트리만큼 더 든다.
- 저장된 연결의 트리 맨 앞에 접힌 `다른 데이터베이스` 폴더가 있다(`NodeKind::Databases`). 펼칠 때 목록을 읽는다(`LoadTarget::Databases`). 이름(`NodeKind::Database`)을 두 번 누르거나 Enter, 메뉴의 `연결`, 아래 단추로 열면 고른 탭이 그 DB를 쓴다. 연 DB의 트리에는 이 폴더를 두지 않는다(`DatabaseFolder::Hidden`).
- 연 DB는 그 연결 행 바로 아래에 제 트리를 단 행이다(`PanelRow::Database`). 저장된 연결이 닫혀 있어도 보인다. 연결 행을 접으면 `DB N개 열림`이 연결 행에 보이고, 접은 연결 폴더의 `열림 N`과 운영 표시에도 든다.
- 이름은 `연결 이름 / DB`이고, 연결 설정이 아니라 드라이버가 본 지금 DB(`DatabaseWatch`)다. `USE`를 실행하면 선택 상자, 상태 줄, 운영 띠, 실행 기록의 이름이 바뀐다. 트리는 연결한 DB의 것 그대로다. 지금 DB를 알려 주지 않는 드라이버(MySQL, SQLite)는 연결 이름만 보인다.
- 끊기: 연 DB의 행은 그 DB만 끊는다. 저장된 연결을 끊거나 지우면 거기서 연 DB도 끊고, 잃는 작업은 한 창에서 묻는다. 저절로 끊지는 않는다.
- 비밀번호는 들고 있지 않아, `연결할 때 묻기`로 둔 연결은 DB를 열 때마다 묻는다.
- PgBouncer를 거친 연결은 목록에 있는 DB라도 풀러 설정에 없으면 열리지 않는다. 서버의 오류를 그대로 보인다.

**실행**
- 탭이 쓰는 연결로 확인(읽기 전용, 위험 SQL, 실행 중인 쓰기)하고 보낸다. 위험 SQL 확인 창의 이름과 운영 표시도 그 연결이다. 창이 떠 있는 동안 탭의 연결이 바뀌었거나 그 연결을 다시 맺었으면(`generation`) 보내지 않는다.
- 연결 하나를 탭들이 나눠 쓰는 규칙(#61, 아래 "에디터 작업 공간")은 연결마다다. 다른 연결의 탭은 따로 돈다. 마지막 실행(`LastRun`)도 연결마다다.
- **실행 번호는 모든 연결에 걸쳐 늘기만 한다**(`MainView::runs`). 연결마다 따로 늘면 늦게 온 이벤트가 다른 연결의 탭에 붙을 수 있다. 세션 이벤트는 그 실행 번호를 든 결과 패널로 간다.

**고른 탭을 따르는 것**: 아래 상태 줄(연결 이름, TLS, 터널, 읽기 전용, 트랜잭션)과 다시 연결 안내, 운영 띠, 자동완성 트리, 트리의 `SQL 넣기`의 문장 경계(방언).

**연결 행의 표시**(연결마다): 쓰는 탭 수(`탭 N`), 열린 트랜잭션(`트랜잭션 안`, `실패한 트랜잭션`, 운영 표시와 같은 색), 연결 실패와 그 까닭(대상 아래 줄). 아래 상태 줄은 고른 탭의 연결만 보이므로, 탭이 보지 않는 연결이 트랜잭션(잠금)을 쥐고 있거나 실패했으면 행에서 보인다(#62 최종 검토). 탭을 다른 연결로 옮겨도 떠나는 연결의 트랜잭션은 남으므로 묻지 않는다.

**연결 요청**(18-13): 비밀값 읽기와 호스트 키 저장을 연결마다 기다린다. 같은 연결을 다시 누르면 그 연결의 앞 요청만 버리고, 끊기·삭제는 그 연결의 요청만 버린다. 다른 연결의 요청은 그대로라, 두 연결을 잇달아 누르면 둘 다 연결되고 고른 탭은 나중에 누른 연결을 쓴다.

**늦은 묻는 창**(18-14, 29-5): 비밀번호 묻기 창이나 호스트 키 창을 띄울 때 다른 대화상자가 떠 있으면 그 위에 띄우지 않는다. 그 연결을 실패("다른 창이 떠 있어 … 묻지 못했다. 그 창을 닫고 다시 연결한다")로 두고 요청한 탭이 그 연결을 써서 아래 상태 줄에 보인다. 그 연결이 열려 있으면(다시 연결 요청) 세션은 그대로 두고 탭의 알림 줄에 남긴다.

**창 닫기**: 모든 연결의 실행 중인 쿼리에 취소를 보내고 기다린다. 잃는 작업은 한 창에서 연결 이름과 함께 묻는다(`open_losing_works_confirm`).

**이름이 같은 연결**(#124): 연결 목록이나 열린 연결에 이름이 같은 연결이 더 있으면 `이름 (사용자@호스트:포트/DB)`로 부른다(`MainView::told_apart`). 연결 선택 상자, 창 닫기 확인, 연결되어 있지 않다는 안내가 쓴다. 겹치지 않으면 이름만 보인다. 대상이 파일 경로면 길어서, 선택 상자는 최대 320px(창이 좁으면 104px까지)로 두고 상자와 메뉴의 글은 가운데를 줄인다. 가르는 데 쓰는 이름이 끝에 있기 때문이다. 툴팁과 접근성 이름에는 전체를 준다.

**측정 모드 연결**: `DADB_PROBE_CONNECT`에 `;`로 여러 대상을 주면 대상마다 연결한다(비밀번호는 같다). 첫 연결은 처음 탭이 쓰고 측정 쿼리를 실행한다. 나머지는 열기만 한다(연결 수에 따른 대기 메모리).

**결과 메모리 상한**(22-10, `app/src/result_budget.rs`)
- 모든 결과 패널이 받은 묶음의 대략 크기(`ResultChunk::approx_bytes`: 값 자리와 문자열·바이트열 길이)를 앱에 하나인 셈(`ResultBudget`, GPUI 전역)에 더한다. 결과를 비우거나(새 실행, 탭 옮기기) 탭을 닫으면 뺀다(`BudgetShare`).
- 한도(`RESULT_BUDGET_BYTES`, 1 GiB)에 닿으면 다음 묶음을 요청하지 않고 상태 줄에 알린다. 그동안 표의 `has_more`가 거짓이다(참이면 표가 그릴 때마다 `load_more`를 다시 부른다). 다른 탭을 닫거나 다른 탭에서 다시 실행해 한도 아래로 내려가면 다음에 그릴 때 이어 받는다. 결과를 닫기(취소)만 하면 받은 행이 남아 줄지 않는다.
- 마지막 문장의 결과 표와 고정 탭(#82)을 센다. 앞 문장 탭은 세지 않는다. 탭은 첫 묶음 하나씩이라 결과 패널 하나에 많아야 19개 × 4 MB(`EARLIER_TABS`, `CHUNK_BYTES`)다. 그래서 한도는 "앱 전체에서 마지막 문장 결과와 고정 탭의 합"이다. 파일로 이어 받는 행은 표에 붙이지 않아 세지 않는다.
- 고정 탭은 따로 상한(`PINNED_BUDGET_BYTES`, 256 MiB)이 있다. 고정할 때 그 결과의 묶음 크기 합(`ResultRows::approx_bytes`)을 앱 전체 셈과 고정 셈에 함께 더하고(`ResultBudget::pin` → `PinnedShare`), 고정 셈이 상한을 넘으면 고정하지 않고 알린다. 고정 몫은 풀거나 그 결과 패널이 없어질 때 뺀다. 고정하는 순간에는 마지막 결과와 고정 탭이 같은 묶음을 함께 들어 두 번 세지만, 다시 실행하면 마지막 결과의 몫이 빠진다.

## 수동 커밋

#63에서 정했다. 정한 이유와 검토한 안은 [Task #63 수행계획서](../plans/task_63.md) 3절과 4절에 있다. 연결마다 자동 커밋과 수동 커밋을 고르고, 수동이면 커밋·롤백 단추로 트랜잭션을 끝낸다.

- **고르는 곳**: 연결 대화상자의 "수동 커밋" 칸(연결 목록 형식 6의 `commit`). 새 연결은 꺼져 있고, 운영 표시를 켜면 같이 켜진다. 연결한 채 에디터 위 줄의 커밋 방식 단추로 바꿀 수 있다(저장하지 않는다. 다시 연결하면 저장한 값이다).
- **읽기 전용 연결은 늘 자동 커밋이다**(최종 검토). 대화상자에서 읽기 전용을 켜면 "수동 커밋" 칸을 끄고(값은 남는다) 까닭을 보인다. 커밋 방식 단추도 꺼진다. 운영 연결의 기본값(읽기 전용, 수동 커밋)은 읽기 전용을 끄면 수동 커밋으로 연결한다.
- **에디터 위 줄**(고른 탭이 연결된 연결을 쓸 때)

  | 단추 | 하는 일 | 켜지는 때 |
  |---|---|---|
  | `자동 커밋`·`수동 커밋` | 커밋 방식을 바꾼다 | 트랜잭션 밖이고 연결이 일하지 않을 때 |
  | `커밋`(Ctrl+Shift+C) | 커밋한다 | 트랜잭션이 열려 있고(실패 포함) 연결이 일하지 않을 때 |
  | `롤백`(Ctrl+Shift+R) | 롤백한다 | 커밋과 같다 |

  - 연결이 일하는 때: 그 연결의 탭이 실행 중이거나(첫 응답 대기, 취소 중, 파일로 이어 받는 중) 앞 커밋·롤백·커밋 방식 바꾸기의 답을 기다린다(`TransactionBar::of`, 순수 함수).
  - 열린 트랜잭션에서는 자동으로 바꾸지 못한다. MySQL 서버는 `autocommit`을 켤 때 열린 트랜잭션을 커밋해 버린다. 화면의 칸이 늦을 수 있어 세션도 다시 보고 거절한다(`SetModeError::TransactionOpen`).
  - 단축키는 `MainView` 키 문맥이라 대화상자 안에서는 듣지 않는다. macOS는 Cmd다.
- **커밋·롤백**: 세션 명령 `Finish(Commit | Rollback)`. 다른 문장처럼 취소 순서 문을 거치되 뒤 실행의 취소에는 걸리지 않는다(`CancelGate::begin_command`). 트랜잭션 밖이면 보내지 않는다(SQLite는 트랜잭션 없는 `COMMIT`을 에러로 낸다).
  - 누르기 전에 그 연결의 열린 결과를 끝낸다. 커밋은 닫기 규칙으로 닫고(PostgreSQL 트랜잭션 안의 결과를 취소하면 커밋이 롤백된다), 롤백은 버릴 트랜잭션이라 취소한다.
  - 답(`Finished`)은 누른 탭의 알림 줄에 보인다: "커밋했다", "롤백했다", 실패한 트랜잭션의 커밋이면 "커밋하지 못하고 롤백했다(트랜잭션이 실패 상태였다)", 에러면 그 문구. 기다리는 동안 그 탭이 다른 연결로 옮겼으면 보이지 않는다.
- **커밋 방식 바꾸기**: 세션 명령 `SetCommitMode`. 취소 순서 문을 거친다(닫힌 세션이면 하지 않는다). 답(`CommitModeSet`)이 성공이면 연결 상태(`ConnectionStatus::Connected::commit`)를 바꾸고 알린다. 상태 줄과 단추가 이 값을 본다.
- **취소로 롤백된 트랜잭션**(28-1): 취소로 끝난 문장 앞에 트랜잭션이 열려 있었는데 끝난 뒤 트랜잭션이 없으면 그 탭 알림 줄에 "취소로 트랜잭션이 롤백됐다. 앞의 변경도 되돌려졌다"를 보인다. SQLite 엔진은 트랜잭션 안의 쓰기를 끊으면 트랜잭션 전체를 되돌린다. 문장 앞의 상태는 세션이 `Statement` 이벤트에 실어 보낸다(`LastRun::before_statement`). 화면의 칸은 취소 에러 앞의 `Timing`에서 이미 맞춰지고, 여러 문장 실행에서는 한 문장씩 늦기 때문이다(앞 문장이 커밋한 뒤 취소된 문장을 "롤백됐다"로 잘못 알리지 않는다, 최종 검토).
- **열린 결과 닫기 규칙**은 위 "app과 드라이버 연결"에 있다.

## 실행 기록

#64에서 정했다. 정한 이유와 검토한 안은 [Task #64 수행계획서](../plans/task_64.md) 3절에 있다. 실행한 SQL을 문장마다 연결 이름, 시각, 결과와 함께 설정 폴더에 남기고, 기록 창에서 찾아 에디터에 넣는다.

**나누는 곳**

| 곳 | 맡는 것 |
|---|---|
| core `mask_secrets` | 비밀값 가리기(순수 함수, 아래) |
| `dadb-config` `history` | 기록 파일 형식, 덧붙이기·줄이기(`HistoryLog`), 읽기, 지우기, 기록 설정 |
| app `history_recorder` | 세션 이벤트로 문장마다 결과를 정하는 상태 기계(순수 코드) |
| app `history_writer` | `dadb-io` 스레드에 덧붙이기·읽기·켜고 끄기·지우기를 넣는다. 덧붙일 기록은 모아 일 하나로 쓴다. 켜짐은 처음 덧붙일 때 설정을 읽어 기억한다 |
| app `history_view` | 기록 창. 걸러내기·문구는 순수 함수 |

**파일**: 설정 폴더 아래 `history/history.jsonl`. 문장마다 JSON 한 줄을 덧붙인다.

```json
{"v":1,"at":1796778300000,"connection":"운영 PG","id":"1764000000000000000","sql":"UPDATE orders SET status = '완료' WHERE id = 1042","result":"command","rows":1,"ms":9}
```

- 칸: `v`(형식 1), `at`(문장을 보낸 시각, 유닉스 밀리초), `connection`(그때의 연결 이름), `id`(저장된 연결, 측정 연결은 없음), `sql`(가린 글), `truncated`, `result`(`command`·`rolledback`·`rows`·`failed`·`cancelled`), `rows`(영향받은 행이나 받은 행), `more`(받지 않은 행이 남음), `error`(앞 500자), `ms`(실행의 첫 문장을 보낸 때부터 이 문장의 첫 응답이나 실패까지. 실행이 끝난 문장에만 있다). 기본값인 칸은 쓰지 않는다.
- `rolledback`은 커밋 문장(커밋 단추 포함)을 보냈지만 서버가 트랜잭션을 롤백한 것이다(실패한 트랜잭션, #53). 커밋됐다고 보지 않게 `command`와 나눈다.
- **호환 규칙**: 이 빌드보다 높은 `v`, 모르는 칸, 깨진 줄, 결과와 맞지 않는 칸은 그 줄만 건너뛴다. 연결 목록과 달리 파일 전체를 거절하지 않는다. 기록은 잃어도 되는 값이고, 옛 빌드가 새 줄 때문에 기록 전체를 못 보면 안 되기 때문이다.
- **보존 한도**: 1만 개 또는 10 MiB를 넘으면 최근 8천 개로 줄여 다시 쓴다(임시 파일에 쓰고 이름 바꾸기). 줄이기는 원래 줄을 그대로 옮겨, 이 빌드가 모르는 줄(더 높은 `v`)도 남긴다. 처음 덧붙일 때 줄 수를 한 번 세고 그 뒤로는 더한다. 센 값은 쓰기 전에 저장하고, 줄이기가 실패하면 1천 줄을 더 덧붙인 뒤 다시 줄인다(계속 실패해도 덧붙일 때마다 파일 전체를 읽지 않는다). 마지막 줄이 끊겨 있으면(쓰다 죽음) 줄바꿈을 먼저 넣어 다음 기록이 함께 깨지지 않게 한다. 문장 글은 64 KiB까지 남기고 넘으면 앞부분만 남긴다(`truncated`).
- **설정**: `history/settings.toml`(`version = 1`, `enabled`). 없으면 켜짐이다. 끄기는 개인정보를 지키려는 설정이라 실패하면 꺼진 쪽으로 둔다. 읽지 못한 파일은 꺼짐으로 보고, 더 높은 버전은 `enabled`만 읽는다(없으면 꺼짐). 둘 다 고쳐 쓰지 않는다. #84의 앱 설정 파일(`settings.toml`)로 옮기지 않았다. 실패 규칙이 다르다(아래 [앱 설정](#앱-설정)).
- 앱을 둘 띄워 함께 기록하면 줄 단위로 섞인다(한 번에 쓴다). 줄이는 동안 다른 앱이 덧붙인 줄은 잃을 수 있다.
- **읽는 때**: 기록 파일과 설정은 앱을 띄울 때 읽지 않는다. 설정은 처음 덧붙일 때, 기록은 창을 열 때 `dadb-io` 스레드가 읽는다. 창을 닫으면 읽은 기록을 버린다(`MainView`는 창 본문을 약한 참조로만 든다).

**기록하는 때**(`HistoryRecorder`, 실행마다 상태 하나)

- 문장의 결과가 정해지면 그 문장의 기록을 하나 만든다.
  - 마지막이 아닌 문장: 다음 문장의 `Statement`(성공. 열 없는 문장은 행 수 모름, 열 있는 문장은 `Earlier`로 받은 첫 묶음의 행 수와 더 있었는지), `Command`(롤백으로 끝난 커밋), `Failed`. 앞 결과의 남은 행을 받아 버리다 실패해도 그 문장의 실패로 남는다.
  - 마지막 문장: `Command`(영향받은 행), `End`(받은 행), `Closed`·`IdleClosed`(받은 행, 더 있음), `Failed`(실패 문구나 취소)
  - 커밋·롤백 단추(#63): 누른 때 시작해 `Finished`로 정한다.
- 상태는 연결과 실행 번호로 찾는다. 세션은 실행마다 끝 이벤트를 늘 보내므로, 같은 연결에서 새 실행이 시작돼도 앞 실행은 자기 이벤트로 끝난다(커밋 단추 앞에 받아서 버린 결과 등). 끝 이벤트를 잃어도 쌓이지 않게 연결마다 4개까지 들고, 넘으면 가장 오래된 실행을 받은 만큼으로 끝낸다.
- 세션을 버리면(끊기, 다시 연결, 연결 끊김, 창 닫기, 앱 끝내기) 그 연결의 결과가 정해지지 않은 문장을 받은 만큼으로 끝낸다. 결과를 받던 문장은 "받은 행, 더 있음", 첫 응답 전인 문장은 취소다. 창을 닫을 때는 이 기록을 작업 공간 저장 장벽보다 먼저 `dadb-io`에 넣고, 이런 문장이 있으면 바로 닫지 않고 쓰기를 기다려 닫는다.
- 실행되지 않은 문장(앞 문장에서 멈춤, 줄 서 있다 취소된 실행)은 남기지 않는다. 문장 사이에서 취소되면 세션이 다음 문장의 `Statement` 뒤에 취소를 보내므로 그 문장은 "취소"로 남는다.
- 사용자가 결과를 받는 중에 누른 취소는 세션이 결과를 닫아 "받은 행, 더 있음"으로 남는다.
- **큰 스크립트**: 실행 하나에서 글을 남기는 문장은 앞 1천 개다. 그 뒤 문장에서 실행이 끝나면 "문장 N개 중 M번째에서 끝났다"는 요약 한 줄(SQL 주석)을 그 결과와 함께 남긴다. 글은 실행을 시작할 때 가리고 잘라 두어, 실행 동안 원문 사본을 더 들지 않는다. 쓰는 쪽은 덧붙일 기록을 모아 일 하나로 쓰므로 문장이 많아도 `dadb-io` 줄(연결 목록, 키체인, 작업 공간 저장)을 밀어내지 않는다. 모으는 동안 기록 창 읽기·켜고 끄기·지우기를 누르면 그때까지 모은 기록을 그 일이 먼저 다룬다(누른 순서대로).

**비밀값 가리기**(core `mask_secrets`, CLAUDE.md 7절)

- 비밀번호 낱말이 있는 문장은 모든 문자열 값을 `'***'`로 바꾼다. 낱말은 `PASSWORD`, `…_PASSWORD`, MySQL `IDENTIFIED`, SQLite `PRAGMA key`·`rekey`·`hexkey`·`hexrekey`, `ATTACH … KEY`다. SQLite 키 문장은 큰따옴표 값(SQLCipher 원시 키 `"x'…'"`)도 바꾼다.
- SQL Server는 프로시저에 넘기는 값을 이름으로만 알 수 있다. 낱말, 따옴표 이름, 변수에 `password`·`passwd`·`pwd`·`secret`이 들었거나 비밀번호를 받는 시스템 프로시저·함수(`sp_addlogin`, `ENCRYPTBYPASSPHRASE` 등 7개)가 있으면 글자열과 `0x…` 값을 모두 바꾼다(#76).
- 그 밖의 문장은 다음 값만 바꾼다.
  - 연결 문자열처럼 보이는 값: `password=`·`pwd=`(사이 공백 허용)가 들었거나 `scheme://user:secret@host` 꼴
  - 안에 든 SQL이 비밀번호 값을 넘기는 값: `password`나 `identified by` 바로 뒤에 따옴표가 오는 문자열(`dblink_exec(…, 'ALTER ROLE r PASSWORD ''x''')`). 통째로 바꾼다.
  - PostgreSQL 달러 따옴표 본문(`DO $$ … $$`, 함수 본문)은 본문을 같은 규칙으로 가린다. 마이그레이션의 `DO $$ BEGIN CREATE ROLE … PASSWORD '…'; … $$`가 흔하다.
- 낱말 나누기의 단어 토큰만 보므로 주석·따옴표 식별자 안의 낱말은 보지 않는다. 문장 꼴은 남아 다시 쓸 수 있다. 비밀값이 들 수 있는 조각(`password`, `identified`, `key`, `pwd`, `://`)이 하나도 없는 글은 낱말을 나누지 않는다(큰 SQL의 빠른 길).
- 값을 가린 문장은 실패 문구를 남기지 않고 "비밀값을 가린 문장이라 실패 문구는 남기지 않았다"와 SQLSTATE·에러 번호만 남긴다. 서버 문구가 SQL을 되풀이하기 때문이다(MySQL 1064의 `near '…'`). 글을 남기지 않은 문장(큰 스크립트의 요약 줄)도 같다.
- `'***'`는 그대로 실행되는 값이라 가린 문장을 다시 실행하면 뜻이 달라진다(`WHERE role <> '***'`). 기록 창은 가린 값이 든 문장을 고르면 미리 보기 아래에, 에디터에 넣으면 그 탭의 알림 줄에 원래 값으로 고치라고 보인다.
- **한계**: 낱말 없이 값만 넘기는 비밀(`SELECT set_secret('…')`), 주석 안의 비밀번호, 따옴표 없는 값(SQLite `PRAGMA key = word`)은 가리지 않는다. `password` 열을 읽는 문장은 값을 지나치게 가린다(안전한 쪽). 기록 창에 "비밀번호 낱말이 있는 문장의 값은 가려서 남긴다"를 보인다.

**기록 창**(에디터 위 줄 `기록` 단추, Ctrl+Shift+H, macOS Cmd+Shift+H)

- 위 줄: 검색칸(SQL에 든 글, ASCII 대소문자 무시, 접근성 이름 "기록 검색"), 연결 고르기, 기간(전체, 오늘(PC 시간대 0시부터), 7일, 30일)
- 목록(`uniform_list`, 보이는 줄만 그린다): 시각, 연결, 결과, SQL 첫 줄. 문장을 보낸 시각이 최근인 것부터다(파일은 결과가 정해진 순서라 오래 열어 둔 결과가 뒤에 있다). 누르면 고르고, 두 번 누르거나 Enter·"에디터에 넣기"면 고른 탭 에디터의 커서가 있는 문장 뒤에 새 줄로 넣는다(`insert_statement`). 실행은 사용자가 한다.
- 열기 전에 에디터에 포커스를 준다. GPUI Kit 대화상자는 닫힌 뒤(애니메이션 뒤) 열 때 포커스가 있던 곳으로 돌려주므로, 단추로 열어도 넣은 뒤 바로 Ctrl+Enter로 실행할 수 있다.
- 아래: 고른 기록의 SQL 전체(스크롤, 잘린 기록이면 알림), `기록 끄기`·`기록 켜기`, `모두 지우기`(창 아래 줄에서 한 번 더 확인), `닫기`.

## 결과 표

#23에서 정했다. 정한 이유와 검토한 안은 [Task #23 수행계획서](../plans/task_23.md) 3~4절에 있다. 결과 표는 `app/src/result_panel.rs`의 `DataTable` delegate다. 받은 값은 `ResultRows`에 원래 타입으로 두고, 정렬·거르기·열 옮기기는 값을 옮기지 않고 번호 배열만 바꾼다.

- **결과 탭**: 열 있는 결과마다 탭 하나. 앞 문장의 탭은 첫 묶음까지만 든다(위 "앞 문장의 결과"). 마지막 문장의 결과만 열어 두고 스크롤로 이어 받는다.
  - 탭은 앞 결과 19개와 마지막 결과 하나로 20개까지다. 앞 탭은 묶음 하나(최대 4 MiB)를 들어 최악 80 MiB다. 넘친 앞 결과는 상태 줄에 센다.
  - 결과가 하나면 탭 줄을 그리지 않는다(고정 탭이 있으면 그린다). 새 탭이 생기면 그 탭을 보이고, 새로 실행하면 고정 탭 말고는 모두 바꾼다. 탭 줄 순서는 고정 탭, 앞 문장 탭, 마지막 결과, 메시지다.
  - **메시지 탭**(#155, `result_panel/messages.rs`): 지금 실행에서 서버가 보낸 글을 `메시지 (n)` 탭에 온 순서로 보인다. 메시지가 없으면 탭도 없다. 결과 표가 있으면 표를 보이고, 없으면(`DO`, `PRINT`, `VACUUM VERBOSE`) 빈 표 대신 메시지를 바로 보인다. 글은 읽기 전용 에디터라 긁어 복사하고 `Ctrl+F`로 찾는다. 끝을 보고 있었으면 새 글을 따라가고, 위로 올려 읽고 있었으면 그 자리에 머문다. 에디터에는 보일 때만 글을 넣는다. 메시지를 보는 동안 표의 단추(필터, 내보내기, 고정)와 단축키, 값 패널은 없다.
  - **문장 하나의 결과 여럿**(#76): 결과가 둘 이상인 문장의 탭 이름은 `2-1`, `2-2`다. 다음 결과가 열리면 지금 표를 통째로 앞 결과 탭으로 옮긴다(스크롤 자리, 열 너비, 정렬, 거르기가 남는다). 사용자가 스크롤해 더 받다가 다음 결과에 닿으면 보던 탭에 머문다. 뒤 결과에는 서버 정렬, 편집, `다시 실행해 모든 행` 내보내기가 없다(다시 실행하면 첫 결과를 가리킨다). 열린 결과를 내보내면 그 결과까지만 받고 문장을 닫는다.
  - 정렬, 거르기, 열 순서, 선택, 복사, 내보내기는 탭마다 따로다. 상태 줄은 실행 전체, 탭 안내(`tab-status`)는 보이는 탭(앞 탭의 행 수, 받은 행만 정렬, 정렬 중, 거르는 중, `N행 중 M행이 맞는다`, 더 받을 행이 남았으면 `받은 N행 중 M행이 맞는다. 거르기를 풀면 이어 받는다`, 정렬도 했으면 `정렬과 거르기를 풀면`)이다.
- **정렬**: 머리글의 정렬 아이콘을 누른다(GPUI Kit: 내림차순 → 오름차순 → 원래 순서). core `ResultRows::sorted_order`가 순서 배열(보이는 행 → 받은 행 번호, `Vec<u32>`)을 만든다. 비교는 core `compare_values`이고 안정 정렬이다(NULL이 가장 크다). 정수와 실수는 수로 비교한다. SQLite는 한 열(`DECIMAL` 등)에 둘을 섞어 저장하기 때문이다(#28). 그 밖에 종류가 다른 값은 종류 순서로 가른다.
  - 문자열은 유니코드 코드 포인트 순서다. DB의 정렬 규칙(collation, 예: ICU, `ko_KR`)과 다를 수 있다.
  - 백그라운드 실행기에서 정렬한다. 10만 행에서 한 프레임을 넘기 때문이다(release 중앙값: 정수 26 ms, 문자열 75 ms, numeric 177 ms). 그동안 앞 순서를 보이고 `정렬 중…`을 알린다. 늦게 끝난 앞 정렬은 번호로 버린다.
  - 더 받을 행이 남은 결과는 받은 행만 정렬하고, 정렬한 동안은 다음 묶음을 요청하지 않는다. 새 행이 정렬된 행 사이에 끼면 보던 자리가 흔들리기 때문이다. 원래 순서로 돌리면 이어 받는다. 정렬 전에 요청한 묶음이 뒤에 오면 붙이고 다시 정렬한다.
  - **서버에서 정렬·필터**(#82, #159, `app/src/result_panel/server.rs`): 받은 행을 정렬했거나 거르면 탭 안내 옆에 단추 하나가 있다. 건 것에 따라 `서버에서 정렬`, `서버에서 필터`, `서버에서 정렬·필터`다. 누르면 core `server_view_sql`로 원래 문장을 감싼 글(`… WHERE 조건 ORDER BY 열번호 방향`)을 실행해 DB가 모든 행에 건다. 화면에 건 정렬과 필터를 함께 보내므로 하나만 보내 다른 하나가 풀리는 일이 없다. 열 순서와 NULL 위치, 글자 정렬 규칙(collation)이 DB와 같다. 그래서 받은 행을 DB의 collation으로 정렬하는 기능(ICU, 실행 파일 약 +1.2 MB)은 넣지 않았다([Task #82 수행계획서](../plans/task_82.md) 3.5절).
    - 단추는 보이는 탭이 마지막 결과이고, 실행 중(첫 응답 대기, 취소 중, 파일로 이어 받는 중)이 아니고, `can_query_on_server`가 감쌀 수 있다고 할 때만 있다. 감쌀 수 있는지는 결과마다 한 번만 판단한다(표는 스크롤할 때마다 다시 그린다). 열은 결과 열 번호라 열을 옮겨도 같다. 감쌀 수는 있는데 조건을 옮길 수 없으면(`ServerViewGap`) 누를 때 실행하지 않고 까닭을 알린다.
    - 서버에 건 것은 `ServerRun`(원래 문장, 열, `ServerView`, 견주는 규칙) 하나가 든다. 실행, 다시 걸기, 다시 실행해 내보내기가 이 값을 함께 쓴다. 서버에 건 조건은 거르기 줄 자리에 `서버 · 이름 조건 값` 칩으로 보이고, `×`를 누르면 그 조건 없이 다시 실행한다. 남은 것이 없으면 원래 문장 그대로다. 받은 결과에 더 걸어 다시 보내면 감싼 글이 아니라 원래 문장에 앞 조건과 함께 건다. 실행이 실패해도 칩은 남아 조건을 뺄 수 있다.
    - 실행은 `ServerRunRequested` → `WorkspaceEvent::ServerRun` → `MainView::run_on_server`가 감싼 글 전체를 고른 것으로 `request_run`에 보낸다. 읽기 전용 판정, 다른 탭 실행 중 알림, 잃는 작업 확인, 위험한 SQL 확인을 에디터 실행과 같게 거친다. 에디터 글은 그대로이고, 감싼 글이 실패해도 에러 위치로 커서를 옮기지 않는다(`RunOrigin::Server`). 결과 탭 이름은 원래 문장으로 짓는다(감싼 머리가 이름 글자를 다 차지한다). 실행 기록에는 서버에 보낸 감싼 글이 남는다. 네 DB가 감싼 글(`SELECT`, `VALUES`, MySQL `TABLE`·`VALUES ROW`, `WITH`)을 받는 것은 드라이버 통합 테스트(`server_sort_sql_runs*`, SQL Server는 `server_sorts_and_filters`)가 본다.
    - 탭 안내에 `서버에서 필터하고 정렬했습니다(id 내림차순)`처럼 서버가 건 것을 보인다. 받은 행을 다시 정렬하면 정렬은 말하지 않고 필터만 남긴다. 앱 안의 거르기와 다른 행이 걸릴 수 있으면(`ServerMatching::DatabaseRules`) `글자와 날짜는 DB 규칙으로 비교합니다`를 붙인다. 고정 탭도 이 안내를 든다. 칩은 다시 실행할 수 있는 마지막 결과에만 있다.
- **고른 셀의 통계**(#160, 셈은 core `stats.rs`, 화면은 `app/src/result_panel/stats.rs`): 셀 둘 이상을 범위로 고르거나 열을 고르면 셀 수, 합계, 평균, 최소, 최대를 상태 글과 같은 줄에 보인다. 누르면 쉼표를 뺀 값을 복사한다. 정한 이유와 검토한 안은 [Task #160 수행계획서](../plans/task_160.md)에 있다.
  - 수(`Int`, `Float`, `Decimal`)만 셈한다. 글자로 온 수, 불린, NULL은 셀 수에만 든다. 셈한 수가 셀 수와 다르면 `셀 12개 · 숫자 4개`로 함께 보인다. 수가 없고 모두 같은 종류의 날짜나 시각이면 최소와 최대만 보인다.
  - 수는 십진수 그대로 더한다(`ExactSum`: 9자리씩 나눈 `i64` 칸에 올림을 미루고 더한다). `f64`로 더하면 큰 정수와 소수가 틀린다. 실수가 섞이면 보이는 값(`0.1`)을 더한 뒤 한 번만 어림한다.
  - 보이는 값으로 셈한다. 저장하지 않은 편집은 넣고 저장하지 않은 새 행은 뺀다. 복사와 같은 셀 묶음(`CellBlock`)을 읽는다.
  - 그릴 때마다 고른 것, 받은 행 수, 보이는 순서, 편집이 바뀌었는지만 견준다(`ResultPanel::sync_stats`). 2,000셀까지는 그 자리에서, 넘으면 백그라운드에서 셈하고, 고른 것이 바뀌면 8,192셀마다 쉬는 자리에서 멈춘다.
- **전체 행 수**(#160, `app/src/result_panel/total.rs`, `app/src/main_view/total.rs`): 다 받지 않은 결과이고 문장을 감쌀 수 있으면(`can_query_on_server`) `전체 행 수` 단추가 있다. 누르면 `server_count_sql`의 글을 **트리 연결**에서 실행한다(`LoadTarget::RowCount`). 보던 결과는 열린 채라 이어서 받을 수 있다. 세는 동안 트리와 자동완성은 기다린다. `세기 취소`, 새 실행, 연결 바꿈, 탭 닫기가 서버의 조회를 취소한다.
  - 트리 연결에는 에디터 연결의 세션 설정과 임시 테이블이 없다. 연결한 뒤 그것을 바꾸는 문장(`changes_session`)을 실행했으면 세지 않고 이유를 알린다(`LiveConnection::settings`). 다시 연결하면 풀린다. 문장이 실패했어도 바뀐 것으로 본다.
  - 센 범위를 함께 보인다(`CountScope`). 트랜잭션이 열려 있으면 `(커밋하지 않은 변경 제외)`, SQL Server는 늘 `(커밋하지 않은 행 포함)`이다. SQL Server의 트리 연결은 잠금을 기다리지 않으려고 `READ UNCOMMITTED`로 읽는다.
- **거르기**(#67, 조건은 core `filter.rs`, 거르기 줄은 `app/src/result_filter.rs`): 받은 행 중 조건을 모두 맞는 행만 보인다. 정한 이유와 검토한 안은 [Task #67 수행계획서](../plans/task_67.md)에 있다.
  - 조건은 열 하나, 종류 하나(`=`, `≠`, `포함`, `포함 안 함`, `<`, `≤`, `>`, `≥`, `NULL`, `NULL 아님`), 값이다. 여러 조건은 모두 맞아야 한다. core `RowFilter`가 만들 때 값을 한 번 읽어 둔다(수, 소문자). 값이 필요한 조건에 빈 값을 넣거나, 수 열을 크기로 견주는데 수가 아닌 값을 넣으면 만들지 않고 까닭을 줄에 보인다(`FilterError`). core는 `=`·`≠`에 빈 글자를 받는다. 빈 글자 셀의 `이 값으로 거르기`·`이 값 빼고`가 쓴다. 줄에서는 빈 값을 실수로 보고 받지 않는다. 칩은 빈 글자를 `""`로 보인다.
  - 판정은 셀에 보이는 글자(`Value::write_plain`, 복사·CSV와 같은 글자)로 한다. 수끼리는 수로 견주고(`1`과 `1.00`이 같다), 그 밖은 코드 포인트 순서다. 날짜·시각은 글자 순서라 앞부분만 넣어도 된다(`≥ 2024-01`). `=`는 대소문자를 가리고 `포함`은 가리지 않는다. NULL은 `NULL` 조건에만 맞는다(SQL처럼 `≠`, `포함 안 함`에도 빠진다).
  - 정렬과 한 작업(`ViewJob`)으로 백그라운드 실행기에서 한다. 정렬 순서를 만든 뒤 거르는데, 받은 순서로 맞는지를 먼저 구하고 순서에 적용한다. 정렬 순서를 따라 값을 읽으면 메모리 접근이 흩어져 세 배쯤 느렸다. 그동안 앞 순서를 보이고 `거르는 중…`을 알린다. 10만 행 release 중앙값은 1~16 ms다(긴 글자 `포함`이 가장 길다, [Task #67 5단계 보고서](../working/task_67_stage5.md)).
  - 보이는 행은 `RowView`(받은 순서, 정렬, 거름)가 든다. 더 받을 행이 남은 결과는 받은 행만 거르고, 거른 동안은 다음 묶음을 요청하지 않는다(정렬과 같은 까닭). 풀면 이어 받는다. 거르기 전에 요청한 묶음이 뒤에 오면 붙이고 다시 거른다.
  - 여는 곳: 상태 줄의 `거르기` 단추, 결과 패널 안의 Ctrl+F(macOS Cmd+F, SQL 에디터에서는 에디터 찾기다), 셀 우클릭 메뉴의 `이 값으로 거르기`·`이 값 빼고`(NULL 셀이면 `NULL만`·`NULL 빼고`)와 `거르기 풀기`.
  - 줄: 열 고르기(찾기 가능, 보이는 열 순서), 조건 고르기, 값 칸(`거르기 값`, 한글 입력 확인 대상), `더하기`. 건 조건은 칩(`이름 조건 값`, 값은 30글자까지)으로 보이고 `×`로 하나씩, `닫기`로 모두 푼다. 새로 실행하면 풀린다.
  - 결과 패널은 표가 스크롤할 때마다 다시 그려지므로, 열 고르기 목록은 (표, 결과 번호, 열 옮긴 수)가 바뀔 때만 다시 만든다. 줄은 만든 목록이 이름까지 같으면 다시 채우지 않는다(열 번호와 종류가 같아도 다른 쿼리면 이름이 다르다).
  - 복사, 값 패널, Ctrl+End·Ctrl+Home(맨 끝·맨 앞 행, macOS Cmd+↓·Cmd+↑)은 보이는 행을 따른다. GPUI Kit의 End·Home은 그 행의 끝·처음 열로 간다. 열린 결과에서 Ctrl+End는 다음 묶음도 요청한다.
- **열 옮기기**: 머리글을 끈다. delegate가 열 순서(보이는 열 → 결과 열)를 들고 셀 글자 수 한도도 함께 옮긴다. 다시 실행하면 정렬과 열 순서가 풀린다.
- **열 숨기기**(#166, `app/src/column_layout.rs`, `app/src/result_panel/hidden.rs`): 메뉴의 `열 숨기기`나 Alt+Shift+H로 고른 셀·범위·열의 열을 숨긴다. `모두 NULL인 열 숨기기`는 받은 행만 백그라운드에서 본다. 숨긴 열이 있으면 도구 줄에 `숨긴 열 N개` 단추가 생기고, 거기서 하나씩 또는 모두 다시 보인다.
  - `ColumnLayout`이 모든 열의 순서와 보이는 열을 함께 든다. 숨긴 열은 자리를 지켜 다시 보이면 그 자리로 온다. 보이는 열은 늘 하나 이상이다.
  - 보이는 열의 목록(`layout.shown()`)만 쓰는 곳은 숨긴 열이 저절로 빠진다: 그리기, 복사, 통계, 내보내기, 레코드 보기, 붙여넣기. 결과 열 번호로 하는 일은 숨겨도 그대로다: 정렬, 필터, 저장하지 않은 변경, 키 찾기(`UPDATE 문` 복사와 저장), 행 복제. 새 코드는 둘 중 무엇인지 정하고 쓴다.
  - 열 너비는 delegate가 결과 열마다 기억한다(`widths`). 표는 열 정의를 다시 만들 때(`refresh`) 너비를 처음 값으로 돌리기 때문이다.
  - 고정 탭과 서버에서 다시 정렬·필터한 결과(열 이름이 같을 때, `KeptLayout`)는 순서, 숨김, 너비를 이어받는다. 새로 실행하면 처음으로 돌아간다.
- **셀 글자 수**: 열 너비 ÷ 6px(8~200글자)만큼만 만든다. 경계선을 끄는 동안에도 너비에 맞춘다.
- **복사**(Ctrl+C, 우클릭 메뉴): 셀 선택(셀, 행 머리, 머리글)으로 고른 셀·행·열 하나를 복사한다. 값은 자르지 않은 전체 값(`Value::write_plain`)이고, 칸은 core `write_field(TextTable::Tsv)`로 쓴다(탭·줄바꿈·`"`가 든 칸은 `"`로 감싼다). 행은 보이는 열 순서, 열은 보이는 행 순서(정렬·거르기 포함)다. 머리글과 함께 복사할 수도 있다. 열 복사와 범위 복사는 글자를 백그라운드에서 만들고 그동안 `복사하는 중…`을 알린다(#67, #82). 그사이 다른 것을 복사하면 앞 복사는 버린다.
- **범위 선택**(#82, 판정은 `app/src/cell_range.rs`): 셀을 고른 뒤 Shift+클릭, Shift+방향키, Ctrl+Shift+Home·End(macOS Cmd+Shift+↑·↓, 맨 앞·맨 끝 행)로 처음 고른 셀(붙잡은 셀)과 지금 셀 사이의 사각형을 고른다. GPUI Kit 표는 셀 하나만 고르므로 delegate가 붙잡은 셀과 범위(`RangeSelection`)를 들고, 지금 셀은 표의 선택이다.
  - 범위 안의 셀은 지금 셀을 빼고 `table_active` 덮개를 얹어 그린다(지금 셀은 GPUI Kit이 배경과 테두리로 그린다).
  - 복사(Ctrl+C, 우클릭 메뉴, 머리글과 함께)는 범위를 보이는 행·열 순서로 TSV로 쓴다(`범위를 복사했다(4행 × 3열)`). 열 복사도 "보이는 행 전체 × 열 하나" 범위로 같은 코드(`BlockCopy`)가 만든다.
  - Shift 없이 셀을 고르거나 행·열을 고르면 범위를 푼다. 정렬, 거르기, 열 옮기기, 새 실행도 보이는 셀이 바뀌므로 푼다. 정렬·거르기 작업은 시작할 때와, 도는 동안(앞 순서가 보임) 고른 범위가 남지 않게 끝낼 때 모두 푼다. 범위 안을 우클릭하면 범위를 두고 메뉴를 연다.
  - Ctrl+Shift+End로 마지막 행까지 넓히면 표가 그 셀로 스크롤하므로 열린 결과는 다음 묶음을 받는다.
- **고정 탭**(#82): 상태 줄의 `고정`은 보이는 결과(마지막 결과나 앞 문장 탭)를 다시 실행해도 남는 탭으로 만든다. 정한 이유와 검토한 안은 [Task #82 수행계획서](../plans/task_82.md) 3.6절에 있다.
  - 새 표가 받은 행을 나눠 갖고(묶음 `Arc`, 값을 복사하지 않는다) 열 순서와 정렬·거르기를 이어받는다. 고정 탭은 닫힌 결과라 더 받지 않는다. 마지막 결과를 다 받기 전에 고정했으면 탭 안내에 `받은 N행만`이라고 보인다.
  - 이름은 `고정 n: 글 머리`, 탭 안내는 고정한 때의 연결 이름과 행·열 수(`고정한 결과(연결) · 10행 × 20열`)다. 한 결과 패널(에디터 탭)에 5개(`PINNED_TABS`)까지이고, 메모리 상한은 위 "결과 메모리 상한"이다.
  - 고정 탭을 보이면 `고정 풀기`가 있다. 풀면 마지막 결과를 보이고 남은 탭의 번호를 다시 매긴다. 다시 실행과 연결 바꾸기는 고정 탭을 두고, 에디터 탭을 닫으면 함께 버린다.
  - 정렬·거르기·복사·범위·값 패널·내보내기는 앞 문장 탭과 같은 길이다. 10만 행 × 20열 결과를 고정하고 다시 실행하면 그 결과의 메모리(약 64 MB)가 남고, 풀면 고정하지 않은 것과 같아진다([6단계 보고서](../working/task_82_stage6.md)).
- **내보내기**(#23 CSV, #83 형식과 다시 실행, `app/src/export.rs`·`app/src/export/`, 창은 `app/src/export_dialog.rs`): #83에서 정한 이유와 검토한 안은 [Task #83 수행계획서](../plans/task_83.md) 3절에 있다. 상태 줄의 `내보내기` 단추와 셀 메뉴의 `내보내기…`가 내보내기 창을 띄운다.
  - 창: 형식, 형식별 선택지, 범위를 고르고 `저장 위치 고르기…`를 누르면 OS 저장 창이 뜬다(기본 이름 `result_{YYYYMMDD}_{HHMMSS}.{확장자}`). 고른 형식, 구분자, 인코딩은 모든 결과와 다음 실행의 처음 값이 되고, 단추를 누를 때 바뀐 값이 있으면 `settings.toml`에 남긴다(#123, 아래 "앱 설정"). 테이블 이름은 결과 패널이 앱을 끌 때까지 기억한다. 범위는 기억하지 않고 늘 `지금 결과`로 연다. 무거운 문장을 모르고 다시 실행하지 않게 하려는 것이다. 창의 Enter는 아무것도 하지 않는다. 테이블 이름 칸에서 한글 조합을 확정하는 Enter로 저장 창이 뜨지 않게 하려는 것이다. 창이 떠 있는 동안 결과가 바뀌면 저장 창을 띄우지 않고 알린다.
  - 값 글자는 core 순수 함수(`write_field`, `write_json_value`, `write_sql_literal`, `write_xlsx_cell`)가 만들고, 앱은 파일·인코딩·압축만 한다. 쓰는 작업은 줄(XLSX는 행) 하나 분량의 버퍼를 되쓴다. 형식(`ExportFormat`)은 넷이다.
    - CSV: 구분자(쉼표, 세미콜론, 탭, 세로 막대)와 인코딩(UTF-8 BOM, UTF-8, CP949)을 고른다. 기본은 쉼표와 UTF-8 BOM이다. CRLF, 첫 줄 열 이름, NULL은 빈 칸이다(core `write_field(TextTable::Csv(구분자))`). CP949로 바꿀 수 없는 글자는 `?`로 쓰고 그 수를 알린다(`encoding_rs`). CSV 크레이트는 쓰지 않는다.
    - JSON: 행마다 객체 하나인 배열이고 줄마다 행 하나, UTF-8(BOM 없음)이다. 정수·실수·소수는 수(NaN·무한대는 글자), 불린은 `true`/`false`, NULL은 `null`, JSON 열은 받은 글자 그대로, 그 밖은 `write_plain` 글자다. 겹치는 열 이름은 뒤의 것에 `_2`, `_3`을 붙인다(`json_keys`).
    - SQL `INSERT`: 행마다 `INSERT INTO <테이블> (<열>) VALUES (<값>);`이다. 열 이름은 `quote_identifier`로, 값은 결과를 낸 연결의 방언으로 쓴다(고정 탭은 고정할 때의 방언). MySQL·MariaDB는 기본 `sql_mode`(백슬래시 이스케이프 켜짐) 기준이라 `NO_BACKSLASH_ESCAPES` 서버에 넣으면 백슬래시가 둘이 된다. MySQL 서버의 0000년 날짜·시각은 `'0000-…'`로 쓴다(드라이버가 천문 연도 0년으로 읽어 `0001-01-01 BC`로 보이는데, MySQL 서버는 그 글자를 0001년으로 읽는다. #70 최종 검토에서 고쳤다). SQLite에는 글자 안의 NUL을 `' || char(0) || '`로 잇고(SQLite는 따옴표 글자 안의 NUL에서 문장을 끊어 읽는다), 소수점 없는 실수에 `.0`을 붙인다(타입 없는 열에 넣으면 정수가 된다). SQL Server에는 글자를 `N'…'`로 쓰고, `\` 바로 뒤에 줄바꿈이 있는 글자는 `CAST(0x… AS nvarchar(max))`로 쓴다(서버가 글자열 안의 그 둘을 지운다. #76). 테이블 이름 칸의 처음 값은 결과를 낸 문장이 관계 하나를 읽으면 그 이름(`source_relation`, 아래 "위험한 SQL 판별"), 아니면 지난번에 넣은 이름이다. 넣은 글자는 앞뒤 공백만 빼고 그대로 쓴다(따옴표·스키마는 사용자 몫). 드라이버가 해석하지 않는 타입(`macaddr` 등)은 화면처럼 타입 이름 글자라 넣는 문장이 서버 에러로 실패한다.
    - XLSX: 새 의존성 없이 직접 쓴다. `export/zip.rs`는 크기를 미리 모르는 항목을 `flate2`로 압축하며 뒤에 데이터 서술자를 붙이는 ZIP이다(`ZIP64`는 쓰지 않아 4 GiB를 넘으면 실패). `export/xlsx.rs`가 시트를 행마다 쓴다. 글자 칸은 공유 문자열표 없이 칸 안에 넣는다(`inlineStr`). 첫 행은 굵은 열 이름이고 고정한다. 수·불린·날짜·시각은 엑셀 값이고(날짜는 일련번호와 표시 형식, 1900-03-01 앞과 9999-12-31 23:59:59.5부터는 글자. 엑셀이 초로 반올림해 10000년이 되면 `####`로 보인다), 15자리를 넘는 정수·소수는 자릿수를 잃지 않게 글자로 쓴다. `timestamptz`는 화면처럼 PC 시간대다. 시트당 1,048,576행을 넘으면 다음 시트(`결과 2`, 열 이름 행 다시)를 열고, 32,767자를 넘는 칸은 잘라 그 수를 알리고, 16,384열을 넘으면 실패다. `[Content_Types].xml`은 `.xml`의 기본 형식을 워크시트로 두어 맨 앞에 쓰고, 통합 문서와 그 관계 파일은 시트 수를 안 뒤 맨 끝에 쓴다. 실행 파일은 약 +0.2 MB 커졌다([Task #83 5단계 보고서](../working/task_83_stage5.md)).
    - 알림은 `CSV로 N행을 내보냈다`의 형식 이름을 바꾸고(`JSON으로`, `SQL INSERT로`, `XLSX로`), 바꾼 글자, 자른 칸, 나눈 시트 수를 덧붙인다(`WriteNotes`).
  - 범위 `지금 결과`는 아래처럼 보이는 탭(앞 문장 탭, 고정 탭 포함)을 쓴다. 열은 보이는 열 순서이고, 모든 형식에 같다.
  - `{고른 이름}.{프로세스}-{번호}.part`에 쓰고 끝까지 쓴 뒤 고른 이름으로 바꾼다. 이름이 내보낼 때마다 달라, 같은 이름으로 두 번 내보내도(다른 탭, 앱 둘) 서로의 파일을 건드리지 않는다(#67). 취소·실패·버림은 `.part`를 지운다.
  - 저장 창에서 고른 파일이 이미 있으면 쓰기 전에 백그라운드에서 쓰기로 열어 본다(`check_target`). 다른 프로그램(엑셀 등)이 열어 두었거나 읽기 전용이면 끝의 이름 바꾸기가 실패해 받아 쓴 것을 잃으므로, 행을 받기 전에 알리고 결과는 그대로 둔다.
  - 글자 만들기와 파일 쓰기는 백그라운드 쓰는 작업이 한다. UI 스레드는 `ResultRows`(묶음을 `Arc`로 나눠 가져 값을 복사하지 않는다)와 묶음을 넘기기만 한다.
  - 닫힌 결과(다 받음, 취소, 오래 닫힘, 앞 탭)는 받은 행을 보이는 순서(정렬, 거르기)로 쓴다. 정렬·거르기 작업이 아직 돌면 보이는 순서가 없어 내보내지 않고 `정렬·거르기가 끝난 뒤에 다시 내보낸다`를 알린다.
  - 열린 결과는 받은 행을 받은 순서로 쓰고 남은 행을 이어 받아 파일에만 쓴다(`Exporting`). 묶음 하나를 다 쓴 뒤에 다음 묶음을 요청해, 메모리가 묶음 하나보다 늘지 않는다. 표에는 받아 둔 행만 남고, 그 결과에는 행을 더 붙이지 않는다. 정렬은 반영하지 않는다(전체를 정렬할 수 없어서 빠짐없이 쓰는 쪽을 택했다). 거른 결과면 쓰는 작업이 받아 둔 행과 이어 받는 묶음 모두 조건에 맞는 행만 쓴다(#67). 알림 끝에 ` · 거르기에 맞는 행만 썼다`, ` · 정렬은 반영하지 않았다`를 붙인다.
  - 쓰기 실패는 결과를 닫는다. 취소할지는 세션의 열린 결과 닫기 규칙이 정한다(위 "app과 드라이버 연결", #63). 취소, 다시 실행, 연결 끊김, 결과 받기 실패면 쓰기를 그만두고 `.part`를 남기지 않는다. 창을 닫으면 쓰는 중인 `.part`를 모두(닫힌 결과를 쓰는 것, 끝내는 중인 것, 닫은 탭에서 쓰던 것 포함) 쓰는 작업을 기다리지 않고 바로 지운다(#67). 탭을 닫으면 이어 받던 것만 지운다. 닫힌 결과를 쓰는 작업과 끝내는 중인 것은 받아 둔 행이라 탭이 없어도 끝까지 쓴다. 그 `.part` 경로는 화면(`MainView`)이 들고 있다가 창을 닫을 때 지운다.
  - 결과가 끝나면(`End`) 쓰는 작업에 끝을 알리고 `ExportFinishing`이 된다. 서버 쪽은 끝났으므로 취소할 것이 없다. 이때 다시 실행하거나 연결을 바꾸면(실행할 문장이 없거나, 연결이 없거나, 읽기 전용이 막은 실행도) 파일은 끝까지 쓰고, 끝나면 `앞 결과를 CSV로 N행 내보냈다`(실패면 그 까닭)를 알림에 더한다(#67). 창을 닫으면 `.part`를 지운다.
  - 범위 `다시 실행해 모든 행`(#83): 마지막 문장의 결과 탭이 지금 실행의 것이고 그 문장이 읽기(`is_read_only_sql`)일 때만 고를 수 있다. 저장 위치를 고르면 그 문장(서버에서 정렬하거나 필터한 결과면 감싼 문장)을 에디터 실행과 같은 길(`MainView::request_run`, `RunOrigin::Export`)로 다시 실행한다. 연결 확인, 실행 확인, 다른 탭 실행 중 확인, 실행 기록이 에디터 실행과 같다. 다시 실행한 뒤에도 다음 서버 정렬·필터와 내보내기의 바탕은 원래 문장이다.
    - 열 정보가 오면 열 이름이 고를 때와 같은지 보고 곧바로 이어 받기 내보내기(`Exporting`)로 넘긴다. 행을 표에 붙이지 않아 표에는 열만 보이고, 메모리는 묶음 하나보다 늘지 않는다. 거르기 조건은 쓰는 작업이 적용하고 표의 정렬은 반영하지 않는다(알림에 적는다). 알림은 `다시 실행해 CSV로 N행을 내보냈다`다.
    - 열 이름이 다르면(창을 연 뒤 테이블이 바뀜) 열 번호에 걸린 열 순서와 거르기가 다른 열에 걸리므로 쓰지 않고 결과를 표에 받는다. 다시 실행이 실패하거나 결과 없이 끝나면 파일을 만들지 않고 알린다. 열만 있고 0행이면 열 이름만 든 파일을 쓴다.
    - 취소, 실패, `.part` 지우기는 이어 받기 내보내기와 같다. 10만 행을 다시 실행해 내보낸 뒤 메모리는 지금 결과를 내보낸 뒤와 비슷했다([Task #83 5단계 보고서](../working/task_83_stage5.md)).
- **연결을 바꿀 때**(#36, `ResultPanel::clear_for_new_connection`): 새 연결을 시작하면(다른 연결, 같은 연결로 다시 연결) 결과 패널을 결과 없음 상태로 비운다. 이전 연결의 결과와 상태 줄이 새 연결의 일로 보이지 않게 하려는 것이다. 받아 둔 행과 앞 탭의 메모리도 놓아 준다.
  - 연결을 시작할 때 비우므로 연결에 실패해도 비어 있다. 비밀번호 묻기나 잃는 작업 확인에서 돌아가면 연결하지 않으므로 그대로다.
  - 연결 끊김, 세션 종료, 쓰고 있는 연결 삭제는 비우지 않는다. 결과와 에러는 그 연결의 일이고 다른 연결과 나란히 보이지 않는다. 다음 연결 때 비운다.
  - 취소 버튼이 보이던 실행을 끊었으면 알림 줄에 이전 연결 이름과 함께 남긴다(`이전 연결(운영 RW)의 실행을 문장 3/5에서 취소했다(앞 2개는 실행됨)`). 여러 문장이면 앞 문장은 이미 커밋됐으므로, 스크립트를 처음부터 다시 돌리지 않게 하려는 것이다. 남은 행을 이어 받으며 쓰던 파일도 그만두고 함께 알린다. 문구는 순수 함수 `connection_switched_text`가 정한다.
  - 비우기는 세션을 버리기 전에 한다. 버린 뒤에는 끊은 실행도 "취소됨"이 되어, 사용자가 이미 취소한 실행과 가릴 수 없다. 취소는 세션이 버려지며 보내므로 패널은 보내지 않는다.
  - 이미 비어 있으면(실행 상태 `Idle`) 아무것도 하지 않는다. 처음 보는 SSH 서버를 믿은 뒤나 실패한 뒤 다시 연결하면 연결을 한 번 더 시작하는데, 그때 앞서 남긴 알림이 지워지지 않게 하려는 것이다.
- **결과 표의 Ctrl+Enter**: 에디터와 같은 길(에디터의 글과 커서·선택 영역, 같은 실행 전 확인)로 실행한다. 포커스는 옮기지 않는다.
- **값 패널과 레코드 보기**(#66, `app/src/value_panel.rs`): 정한 이유와 검토한 안은 [Task #66 수행계획서](../plans/task_66.md) 3절에 있다. 결과 표 오른쪽에 여닫는 패널이고, `값` 탭은 고른 셀의 전체 값, `행` 탭은 고른 행을 세로 목록으로 보인다.
  - 여닫기: F7은 `값` 탭, Shift+F7은 `행` 탭으로 열고, 그 탭이 보이면 닫는다. 패널의 `닫기` 단추로도 닫는다. `MainView` 키 문맥이라 창 어디에 포커스가 있어도 듣는다. 열림과 탭은 앱 전체에 하나(`ValuePanelState`, `Global`)이고, 편집 탭을 바꿔도 열린 채 그 탭의 결과를 따른다.
  - 자리: `ResultPanel`이 처음 열 때 패널 뷰를 만들어 표와 `h_resizable`로 나눈다(처음 360 px, 240~900 px). 너비와 열림, 보이던 탭은 앱 전체에 하나이고 `layout.toml`에 남긴다(#123, 아래 "연결 패널 편의"). 연 채로 끄면 다음에도 열린 채로 시작한다.
  - 따라가는 것: 그릴 때 표의 선택으로 보일 대상을 정하고, 앞과 같으면(표, 결과 번호, 받은 행, 결과 열, 열 옮김 횟수) 패널에 알리지 않는다. 견주기는 번호만 쓰고 행이나 열 순서를 복사하지 않는다. 바뀌었으면 프레임을 마친 뒤(`cx.defer`) 패널에 보낸다. 그리는 중에 캐시한 패널에 알리면 다음 프레임이 생기지 않아 앞 것이 남기 때문이다(#66 최종 검토, [GPUI 가이드](../manual/gpui_guide.md)). `값` 탭은 셀 선택만, `행` 탭은 셀이나 행 선택을 따른다. 정렬과 열 옮기기 뒤에도 보이는 셀을 받은 행·결과 열로 바꿔 찾는다. 새로 실행하거나 연결을 바꾸면 표 선택을 풀어 패널이 빈다.
  - 값 글자: core `ValueView::of`(`value/view.rs`)가 순수 함수로 만든다. 글자는 앞 1 MiB, 바이트열은 앞 64 KiB만 만들고 잘랐다고 알린다(`VIEW_LIMITS`). JSON(`Value::Json`이나 글자 중 JSON 문법에 맞는 객체·배열)과 XML(`xml` 타입이나 `<`로 시작해 읽히는 글자)은 글자를 한 번 훑어 들여 쓴다. 트리를 만들지 않아 키 순서와 수 표기가 원래대로다. 문법이 틀리거나 맨 위가 스칼라인 JSON은 원문이다. 들여쓰기는 32단계에서 더 깊어지지 않고, 정리한 글이 원문의 8배+4 KiB를 넘으면 원문을 보인다. 바이트열은 16진 덤프(주소, 16바이트, 글자 칸)다. NULL은 에디터 없이 `NULL`, 길이 0은 `빈 문자열(길이 0)`로 가른다. 머리 줄은 열 이름, DB 타입, 크기(글자 수나 바이트 수)다.
  - 만들기는 백그라운드 실행기에서 한다. 새 셀을 고르면 앞 작업(`Task`)을 버려 늦게 끝난 값이 보이지 않는다.
  - 보이는 요소는 GPUI Kit 에디터를 읽기 전용으로 쓴다(일부 골라 복사, 찾기). 줄 바꿈(soft wrap)은 16진이 아니고 64 KiB 이하인 글자에만 켠다. 1 MiB 한 줄 글자에 켜면 여는 데 214 ms, 끄면 38 ms였다(release, 화면 없는 테스트). `정리`·`원문`은 정리할 수 있는 값에만 보인다.
  - 한 줄이 128 KiB(`VIEW_LIMITS.line_bytes`)를 넘으면 그 줄의 앞 128 KiB까지만 에디터에 넣고 알린다. 에디터는 그린 줄의 글자 모양을 들고 있어(글자당 약 46바이트) 1 MiB 한 줄이 약 48 MB였기 때문이다(#66 4단계 보고서). 보일 글자가 없으면(NULL, 빈 값, 안내) 에디터를 버리고, 패널을 닫거나 편집 탭을 옮기면 가려진 패널의 값과 에디터를 놓는다. 다시 열거나 돌아오면 선택으로 다시 만든다. 실제 앱에서 1 MiB 넘는 한 줄 글자를 보이는 동안 약 +8 MB, 64 KiB 바이트열(16진)은 약 +12 MB이고, 닫거나 `행` 탭으로 가면 약 +2 MB만 남는다([Task #66 최종 보고서](../report/task_66_report.md)).
  - 새로 고른 값을 만드는 동안 앞 값이 없으면 안내 대신 빈 칸을 보인다.
  - `행` 탭: 열 이름·타입과 값을 보이는 열 순서로 한 줄씩 보인다. 값은 셀과 같은 `display_text`(200글자)이고 보이는 줄만 만든다(`uniform_list`). 줄을 누르면 그 셀을 고르고 `값` 탭으로 간다. `이전 행`·`다음 행` 단추와 Alt+↑·Alt+↓(패널이 열려 있을 때)는 표의 선택과 스크롤을 함께 옮긴다.
  - 스크롤: 패널은 캐시한 뷰(`reuse_unchanged`)로 그려 표를 스크롤하는 동안 다시 그리지 않는다(화면 테스트 `table_scroll_does_not_redraw_panel`). 캐시한 뷰는 `Global`의 바뀜을 알지 못하므로 패널이 `ValuePanelState`를 스스로 관찰한다. 패널을 다시 그리는 비용은 `행` 탭 약 0.7 ms다([Task #66 최종 보고서](../report/task_66_report.md)).
- **접근성**: 셀 라벨은 화면에 그린 글자와 같다(NULL은 `NULL`). GPUI Kit은 보조 기술이 붙어 있을 때만 부른다. 표 이름은 `쿼리 결과`다.

## 셀 편집

#70에서 core와 드라이버의 바탕을, #71에서 화면과 저장을, #104에서 행 추가를 만들었다. 정한 이유와 검토한 안은 [Task #70 수행계획서](../plans/task_70.md), [Task #71 수행계획서](../plans/task_71.md), [Task #104 수행계획서](../plans/task_104.md)의 3절에 있다.

고칠 대상을 정하는 차례(드라이버 통합 테스트 `tests/edit.rs`의 `edit_target_of`와 앱 트리 연결의 `fetch_edit_target`이 그대로 밟는다):

1. 결과 열 정보(`ColumnInfo::origin`)를 트리 연결의 `Connection::column_origins`에 넘겨 출처 이름(`OriginName { database, schema, relation, column }`, `database`는 SQL Server만)을 받는다.
2. core `edit_relation(문장, 방언, 출처)`가 고칠 테이블(`EditRelation`)을 정한다.
3. 그 테이블의 `columns`와 `objects(…, Constraints)`로 core `row_keys`가 키 후보를 만든다.
4. core `edit_target(테이블, 출처, 키, 방언)`이 고칠 대상(`EditTarget`)을 정한다. 고칠 수 없으면 셋 모두 까닭(`NotEditable`, 화면에 보일 글)을 준다.
5. `EditTarget::update_sql`·`delete_sql`·`insert_sql`이 문장을 만든다.

- **출처**(`core/src/result.rs`): 드라이버는 실행할 때 프로토콜이 바로 주는 만큼만 채운다. 식·집계·상수 열은 출처가 없다(세 DB 모두 확인). 결과 열 자리의 서브쿼리 열은 PostgreSQL·MySQL·MariaDB 서버가 출처를 주지 않고, SQLite 엔진은 서브쿼리 안의 테이블 열을 준다.
  - PostgreSQL 드라이버는 `RowDescription`의 테이블 OID와 열 번호(`ColumnOrigin::Numbered`)를 채운다. 이름은 `column_origins`가 카탈로그를 한 번 조회해 찾는다. 실행할 때 찾으면 테이블을 읽는 모든 조회에 첫 행 전 왕복이 하나 늘고, OID 캐시는 다른 세션이 이름을 바꾸면 다른 테이블을 가리킨다. 물을 때 찾으므로 그사이 이름을 바꾼 테이블은 새 이름, 지운 테이블은 출처 없음이다. 상속 자식이 있는 테이블(`relkind = 'r'`, `relhassubclass`)의 열도 출처 없음이다. 그 테이블을 읽으면 자식 행도 나오고, 부모의 키는 자식 행을 가리지 못해 `UPDATE`·`DELETE`가 자식의 같은 키 행까지 바꾼다(#70 최종 검토). 선언적 파티션의 부모는 키가 파티션 전체에 걸려 이름을 찾는다.
  - MySQL 드라이버는 열 정의의 `schema`·`org_table`·`org_name`, SQLite 드라이버는 `sqlite3_column_database_name`·`_table_name`·`_origin_name`으로 이름(`Named`)을 채운다. UTF-8이 아닌 이름은 버린다(깨진 글자로 SQL을 만들면 다른 대상을 가리킬 수 있다).
  - SQL Server는 결과에 출처를 싣지 않는다. 드라이버는 어느 문장의 몇 번째 열인지만 적어 두고(`ColumnOrigin::Described`), 편집할 때 트리 연결이 `sys.dm_exec_describe_first_result_set`으로 묻는다(#77). 첫 결과의 열에만 적는다. 실행한 DB가 트리 연결의 DB와 다르면(`USE`) 출처가 없다. 다른 DB의 같은 이름 테이블을 고치지 않으려는 것이다. 실행한 DB는 서버가 `ENVCHANGE`로 알린다. 아래도 출처가 없다.
    - 값을 가린 열(`MASKED`)인데 로그인에 `UNMASK` 권한이 없을 때. 가린 값은 여러 행이 같아 키로 쓰면 다른 행을 고친다.
    - 로그인의 기본 스키마에 테이블과 이름이 같은 뷰가 있고 스키마 없이 조회했을 때. 서버는 뷰를 지나 아래 테이블을 출처로 준다.
    - 시스템 버전 테이블의 지난 행(`FOR SYSTEM_TIME`). core의 `source_relation`이 거른다.
    - 출처에는 DB도 넣는다(`OriginName::database`). 결과를 받은 뒤 에디터가 `USE`로 DB를 바꿨을 수 있어, 저장 문장은 `DB.스키마.테이블`로 쓴다.
  - 뷰: PostgreSQL·MySQL·MariaDB 서버는 뷰 자체를 출처로 준다(뷰에는 키가 없어 고칠 수 없다). SQLite 엔진은 뷰를 지나 아래 테이블을 준다(문장의 이름과 달라 고칠 수 없다).
- **고칠 수 있는 결과**(`core/src/edit.rs`): 문장이 테이블 하나만 읽고(`source_relation`: `SELECT … FROM <이름> [별칭] [WHERE …]`, `TABLE <이름>`), 출처가 있는 결과 열이 하나 이상이며 모두 같은 테이블이고, 그 테이블이 문장에 적은 이름(적었으면 스키마도, 비교는 `same_name`)과 같아야 한다. 결과 열 자리(맨 바깥 `FROM` 앞)에 서브쿼리가 있어도 고칠 수 없다(`source_relation_name`). SQLite 엔진은 `(SELECT name FROM t x WHERE x.id = t.id + 1)` 열에도 `t.name`을 출처로 주는데, 그 값은 다른 행의 것이다(#70 최종 검토).
  - 테이블 하나로 묶은 까닭: 출처는 별칭을 가리지 못한다. 자기 조인(`SELECT a.id, b.name FROM t a JOIN t b …`)에서 `b.name`을 `a.id`로 고치면 다른 행이 바뀐다. 테이블이 하나면 결과 행 하나가 테이블 행 하나에 대응한다(키가 결과에 있으므로 `GROUP BY`·`DISTINCT`가 있어도). 그래서 조인 결과는 고칠 수 없다.
  - 출처가 없는 열은 읽기 전용이다. 같은 테이블 열이 두 번 나오면 둘 다 그 열이다.
- **키**(`row_keys`): 기본 키(열 순서)가 먼저이고, 다음은 열이 모두 NOT NULL 테이블 열인 고유 제약이다. 결과에 열이 모두 있는 첫 키를 쓴다. 고유 인덱스는 쓰지 않는다. 부분 인덱스(`WHERE …`)는 일부 행에서만 고유하고 트리 정보에 부분 여부가 없다.
  - MySQL 서버는 `KEY_COLUMN_USAGE`에 함수 키 부분(`UNIQUE (a, (lower(b)))`)을 넣지 않아, 드라이버가 기본 키·고유 제약의 열을 같은 이름의 인덱스(`STATISTICS`)에서 읽는다(아래 "MySQL 드라이버의 연결과 실행"). 식 글자는 테이블 열이 아니어서 키에서 빠진다. 열 칸이 빈 키 부분(식 글자를 읽지 못한 서버)이 있는 기본 키·고유 제약은 드라이버가 내지 않는다. 열이 모자란 키는 행 하나를 가리키지 못한다.
  - PostgreSQL 드라이버는 기본 키 열(`ColumnKey::Primary`)을 제약의 열(`conkey`)로 본다. 인덱스의 열(`indkey`)로 보던 #68의 조회는 `INCLUDE` 열도 기본 키로 보였다(#70 최종 검토에서 고쳤다).
  - `EditTarget`은 `edit_target`으로만 만든다. 빈 키는 건너뛴다. 그래서 바꾸는 SQL에는 늘 `WHERE`가 있다.
- **바꾸는 SQL**(`core/src/edit/sql.rs`): 테이블은 `스키마.테이블`(`qualified_name`), `WHERE`는 키 열마다 `= 원래 값`을 `AND`로 잇는다. 키를 바꿔도 `WHERE`는 원래 값이다. 끝에 `;`는 없다.
  - 값은 #83의 SQL 리터럴과 같되, 서버 설정에 따라 뜻이 바뀌는 백슬래시를 피한다(`Escapes::ModeIndependent`). PostgreSQL에는 `\`가 든 글자와 바이트열을 `E'…'`로(`standard_conforming_strings`가 꺼져도 같다), MySQL에는 `\`나 NUL이 든 글자를 `_utf8mb4 X'…'`로(`NO_BACKSLASH_ESCAPES`가 켜져도 같다) 쓴다. 드라이버 통합 테스트가 두 설정에서 만든 문장을 실행해 다시 읽은 값을 견준다.
  - T-SQL(#77)은 ASCII 글자만 있는 키를 `N` 없이 쓴다. `varchar` 열을 `N'…'`과 견주면 서버가 열을 바꿔 인덱스를 쓰지 못한다. 실수 키는 따옴표로 감싸 열의 타입으로 바꾸게 한다(`real` 열과 `float` 리터럴은 같은 값이 아니다). 날짜·시각은 `LANGUAGE`·`DATEFORMAT`과 상관없는 모양으로 쓴다.
  - SQLite 방언의 글자 키 값에는 `COLLATE BINARY`를 붙인다. SQLite 엔진은 고유 제약에 열과 다른 정렬을 줄 수 있어(`code TEXT COLLATE NOCASE, UNIQUE (code COLLATE BINARY)`), 열의 정렬로 견주면 `'abc'`와 `'ABC'`가 같이 걸린다(#70 최종 검토). 바이트가 같은 글자는 어떤 정렬에서도 같으므로 가리키는 행이 늘지 않는다. 열 정렬의 인덱스밖에 없으면 그 인덱스를 쓰지 못한다.
  - MySQL 서버의 0000년 날짜·시각은 `'0000-…'`로 쓴다(위 "결과 표"의 SQL `INSERT`와 같다). 고치기 전에는 MariaDB 서버가 0001년 행을 고쳤다.
  - 키 값이 NULL이면 만들지 않는다(`EditSqlError::NullKey`, SQLite 엔진은 기본 키 열에 NULL을 받는다). 바꿀 값이 없는 `UPDATE`, 고칠 수 없는 열, 한 열에 두 값, 열 수가 다른 행도 에러다. 값이 없는 `INSERT`는 기본값 행이다(PostgreSQL·SQLite `DEFAULT VALUES`, MySQL `() VALUES ()`).

**화면과 저장**(#71, `app/src/result_panel/edit.rs`, `app/src/cell_edit.rs`, `app/src/session.rs`, `app/src/value_panel.rs`)

- **판별 시점**: 처음 고치려 할 때(두 번 누르기, F2, 메뉴의 `고치기`·`NULL로 바꾸기`·`행 지우기`, 값 패널의 `고치기`) 지금 결과의 문장과 열 정보를 그 탭 연결의 트리 연결에 보낸다(`LoadTarget::EditTarget`). 실행할 때 판별하지 않아 고치지 않는 조회에는 왕복이 늘지 않는다. 답이 오면 하려던 일을 이어서 한다.
  - 읽기 전용 연결, 연결 없음, 트리 연결 없음·닫힘·실패는 까닭을 알림 줄에 보인다.
  - 서버에서 정렬·필터(#82, #159)해 다시 받은 결과는 감싸기 전 문장으로 판별한다.
  - 고치는 결과는 지금 결과 탭뿐이다. 고정 탭과 앞 문장 결과 탭은 판별할 기준 문장과 세션이 없다.
- **변경 목록**(`EditBuffer`, 순수): 받은 행 번호와 테이블 열을 키로 고친 값을 쌓고, 지울 행을 따로 든다. 받은 값과 같게 고치면 그 변경을 뺀다. 같은 테이블 열이 결과에 두 번 나오면 두 칸이 한 변경을 나눠 본다. 한 번에 1,000건(`SAVE_LIMIT`)까지다.
  - 거른·정렬한 표에서는 보이는 행 → 받은 행 번호(`RowView::received`)로 찾는다.
  - 칸 그리기는 목록이 비었으면 찾지 않는다. 고친 칸은 경고색, 지울 행은 위험색과 취소선이다. 복사와 접근성 이름은 고친 값, 정렬·거르기·내보내기는 받은 값이다.
- **값 읽기**(core `edit_value`): 칸 입력란과 값 패널이 같은 길이다.
  - 읽을 종류는 셀의 지금 값의 종류이고, NULL이면 열의 종류다(`edit_kind`). SQLite 열 종류는 첫 행으로 짐작해 한 열에 종류가 섞이기 때문이다. SQLite 방언은 그 종류로 읽지 못한 글을 글자 값으로 둔다.
  - 글자 열은 글 그대로다. 다른 열은 앞뒤 공백을 떼고 빈 글은 거절한다(NULL은 메뉴로 넣는다).
  - 간격·주소·배열·범위·복합처럼 앱이 읽지 않는 타입은 글을 그대로 보내 서버가 열 타입으로 바꾼다.
- **고치는 곳**
  - 칸 안의 한 줄 입력란(접근성 이름 `셀 값 편집`): 한 줄이고 4 KiB 이하인 값. Enter·위·아래·다른 칸 고르기·포커스 잃음은 적용, Esc는 취소다. NULL 칸은 빈 글로 열려 그대로 적용하면 NULL이 남는다. 빈 글자로 바꾸려면 값 패널에서 글을 쓰고 지운 뒤 적용한다.
  - 값 패널(`셀 값`): 여러 줄·긴 값. 보이는 글이 값 전체이고 그 글로 값을 다시 읽을 수 있을 때만 고친다(잘린 값, 16진 바이트, JSON이 아닌 정리한 글은 아니다). `적용`이 같은 변경 목록에 넣는다. 적용하지 않은 글은 셀을 옮기거나 탭을 바꾸거나 패널을 닫으면 버리고 알린다. Ctrl+S·`저장`은 칸 입력란과 패널 글을 먼저 적용한다.
- **저장**: `저장`(결과 표에 포커스가 있을 때 Ctrl+S) → 확인 창(만든 SQL을 늘 보인다, 운영 연결 표시, Enter로는 저장하지 않는다) → 에디터 연결의 세션이 감싸 보낸다(`save_wrap`).
  - 트랜잭션 밖이면 `BEGIN` … `COMMIT`(수동 커밋이면 `COMMIT` 없이 열어 둔다), 트랜잭션 안이면 `SAVEPOINT dadb_edit` … `RELEASE SAVEPOINT dadb_edit`, 실패한 트랜잭션이면 거절한다.
  - **바꾸기 전에 지금 값을 견준다**(#121, `RowCheck`, core `EditTarget::current_sql`·`sameness`). 바꾸거나 지울 행을 하나씩 다시 읽어 받은 값과 견주고, 다른 행이 하나라도 있으면 바꾸는 문장을 보내지 않고 되돌린 뒤 묻는다(`conflict_dialog.rs`: `취소`, `지금 값으로`, `덮어쓰기`). 하나를 찾고 멈추지 않고 모두 모은다.
    - 고칠 행은 고친 칸만 본다. `UPDATE`가 그 칸만 바꾸므로 같은 행의 다른 칸에서 남이 바꾼 값은 남는다. 지울 행은 받은 테이블 열을 모두 본다.
    - SQL의 `=`가 아니라 같은 드라이버가 읽은 `Value`끼리 견준다. 비교가 없는 타입(`json`), 대소문자를 가리지 않는 정렬, 글로 쓰면 달라지는 실수에도 맞는다. NaN끼리는 같고, 소수는 끝자리 0을 빼고 견준다.
    - 읽은 행은 저장이 끝날 때까지 다른 세션이 바꾸지 못한다: PostgreSQL `FOR NO KEY UPDATE`, MySQL 방언 `FOR UPDATE`, SQL Server `WITH (REPEATABLEREAD)`. SQLite는 읽은 뒤 다른 쪽이 쓰면 우리 쓰기가 실패한다. PostgreSQL에서 지울 행은 잠그지 않는다(`DELETE` 권한만 있는 사용자도 저장할 수 있게).
    - `덮어쓰기`는 창에 보인 지금 값을 받은 값으로 삼아 바로 다시 저장한다. 그사이 또 바뀌었으면 다시 묻는다. 찾지 못한 행의 변경은 버린다. 이번 저장만 되돌렸을 때(`RolledBack`, `ToSavepoint`) 묻고, 앞서 연 트랜잭션까지 되돌려졌으면 그 알림만 보인다.
    - 실행 기록에는 바꾸는 문장만 남는다. 로그에는 `conflict`로만 남고 값은 남지 않는다.
  - 문장마다 영향받은 행이 1이어야 한다. 아니면(그사이 행이 지워짐, 키 글이 서버 값과 정확히 같지 않음 등) 되돌린다(#70 최종 검토의 권고). 판별이 막지 못하는 아래 한계도 이것으로 막는다.
  - 되돌리기는 취소된 저장이어도 보내고, 보내는 동안 온 취소는 서버에 보내지 않는다(`CancelGate::begin_shielded`). 취소한 저장도 되돌려야 하고, `ROLLBACK TO SAVEPOINT`가 서버에서 취소되면 앞서 열린 트랜잭션 전체를 롤백하게 되기 때문이다(#71 최종 검토). 실패 뒤에는 트랜잭션 상태를 다시 읽는다. 서버가 트랜잭션 전체를 이미 되돌렸을 수 있다(SQLite 중단, MySQL 교착, PostgreSQL 지연 제약). `ROLLBACK TO`가 실패하면 전체를 되돌린다.
  - 저장점을 여는 문장이 실패해(PostgreSQL에서 취소 등) 앞서 열린 트랜잭션이 실패 상태가 되면 그렇다고 알린다. 커밋을 보낸 뒤 연결이 끊기면 커밋했는지 알 수 없다고 알린다(다시 연결해 실행하면 DB의 값이 보인다).
  - 키를 바꾼 행의 새 키가 함께 저장할 다른 행(바꾸거나 지울 행)의 원래 키와 같으면 저장하지 않는다(`EditBuffer::moves_key_onto_touched_row`). 문장은 원래 키로 행을 가리키는데, 그 다른 행이 그사이 지워졌으면(다른 세션, 같은 저장 앞 `DELETE`의 `ON DELETE CASCADE`) 그 행의 문장이 키를 바꾼 행을 가리키고 영향받은 행이 1이라 확인을 지난다(#71 최종 검토). 값은 그대로 견주므로 대소문자를 가리지 않는 정렬로만 같은 키는 막지 못한다.
  - 저장하는 동안 그 연결은 바쁘다. 같은 연결의 다른 실행, 커밋·롤백 단추는 거절하고, 창 닫기·탭 닫기·다시 연결은 저장을 취소한다. 변경 줄의 `취소`는 세션에 취소를 보내고 세션이 되돌린다.
  - 저장 전 열린 결과는 닫기 규칙으로 닫는다. 실행 기록에는 저장 문장들을 한 기록으로 남긴다.
- **저장 뒤 반영**: 고친 칸은 서버에서 다시 읽지 않는다(새 행은 아래 "행 추가"). 보낸 값을 받은 행에 넣고(`ResultRows::with_saved_edits`, 바뀐 묶음만 새로 만든다), 지운 행을 보기에서 뺀다(`RowView::without_rows`, 다시 정렬하지 않는다). 수동 커밋이나 열린 트랜잭션 안에서 저장한 뒤 그 트랜잭션을 롤백하면 표가 DB와 다를 수 있다고 알린다.
- **잃는 작업**: 저장하지 않은 변경은 다시 실행, 탭 닫기, 연결 바꾸기·끊기·지우기, 창 닫기 전에 묻는다. 연결이 끊겨도 변경은 남아 보이고 다시 연결·끊기·닫기 전에 묻는다. 다시 연결하면 결과를 비우므로 그 변경을 저장할 수는 없다. 값 패널에서 적용하지 않은 글과 칸 입력란의 글은 묻지 않는다(셀을 옮기거나 패널을 닫으면 버렸다고 알린다).

**행 추가**(#104, `core/src/edit/sql.rs`, `app/src/cell_edit.rs`, `app/src/result_panel/edit.rs`)

- **표의 새 행**: `행 추가`(도구 막대 단추, 표 메뉴, Alt+Insert)는 보이는 받은 행 뒤에 새 행을 더하고, 그 행의 첫 고칠 수 있는 칸에 입력란(접근성 이름 `새 행 값 편집`)을 연다. 새 행 하나가 변경 한 건이다.
  - 값을 주지 않은 칸은 흐린 `기본값`이고 `INSERT`에서 빠져 DB 기본값이 된다. NULL과 글자 열의 빈 글(`''`, #124)은 메뉴로 준다. 비어 있는 입력란은 기본값이라 빈 글은 메뉴로만 구분할 수 있다. 새 행의 `행 지우기`는 지울 표시 없이 바로 뺀다.
  - 새 행이 있는 동안 열린 결과는 더 받지 않는다(`has_more`). 받으면 새 행이 표 끝에서 밀려난다. 새 행을 빼면 다시 받는다. 다음 묶음을 요청해 둔 동안(취소 중 포함)에는 행을 더하지 않는다. 그 묶음이 새 행 앞에 붙어 고른 칸이 받은 행을 가리키기 때문이다(`QueryState::chunk_pending`, #104 최종 검토).
  - 정렬·거르기·복사·내보내기·값 패널·레코드 보기는 받은 행만 본다. 새 행은 정렬·거르기와 상관없이 맨 뒤다. Shift+방향키 범위는 새 행까지 넓어진다(함께 지우기).
- **문장**: 받은 행의 `UPDATE`·`DELETE` 뒤에 새 행을 만든 차례로 `INSERT`한다. 지운 행의 키로 새 행을 넣을 수 있고, 앞 문장의 `WHERE`가 새 행을 가리키지 않는다.
- **다시 읽기**: 서버가 정한 값(자동 번호, 기본값)을 보이려고 넣은 행을 다시 읽는다. 읽는 열은 테이블 열에서 온 결과 열이고, 같은 테이블 열은 하나다(`EditTarget::reread_columns`).
  - PostgreSQL·SQLite 방언: `INSERT … RETURNING`. 행 하나를 돌려주지 않으면 되돌린다.
  - MySQL 방언: `INSERT` 바로 뒤 `SELECT`. 키 열을 모두 NULL 아닌 값으로 줬으면 그 키로, 키가 자동 번호 열 하나이고 주지 않았으면 `LAST_INSERT_ID()`로 읽는다. 그 밖(서버가 정한 키를 알 수 없음)은 읽지 않는다. 자동 번호인지는 판별할 때 트리 연결의 `relation_details`로 본다(`EditTarget::with_column_sources`). MySQL 방언에서만 읽고, 읽지 못하면 자동 번호를 모르는 것으로 둔다(PostgreSQL의 상세 조회는 테이블 크기를 재느라 테이블 잠금을 기다린다, #104 최종 검토). `SELECT`가 행 하나를 내지 않아도 저장은 성공이다.
  - SQL Server 방언(#77): MySQL처럼 뒤이은 `SELECT`로 읽고, 자동 번호는 `SCOPE_IDENTITY()`로 찾는다. `OUTPUT INSERTED`는 트리거가 있는 테이블에서 `INSERT`를 실패시켜(에러 334) 쓰지 않는다. `INSTEAD OF` 트리거가 대신 넣은 행은 번호를 알 수 없어 읽지 못한다.
  - 다시 읽은 행은 묶음 하나로 받은 행 끝에 붙인다. 거른 보기에서도 맨 뒤에 보인다(`RowView::with_appended`). 같은 테이블 열의 칸은 같은 값, 식 열은 NULL이다. 읽지 못한 새 행은 표에 넣지 않는다. 둘 다 저장 글 뒤에 알린다(다시 실행하면 보인다). 새 행이 든 저장 뒤에는 보이는 번호가 바뀌므로 고른 것을 푼다.
  - `RETURNING`이 행 하나를 돌려주지 않으면(트리거·규칙) 저장 전체를 되돌리고 `SaveFailure::NotReturned`로 알린다.
  - 세션은 저장 문장마다 답을 보는 방법(`SaveCheck::{OneRow, ReturnsRow, Reread}`)을 받고, 다시 읽은 행을 `Saved::rows`로 돌려준다.

**행 복제와 여러 셀 채우기**(#157, `core/src/paste.rs`, `app/src/result_panel/edit/fill.rs`)

- 행 복제, 붙여넣기, 여러 셀 `NULL로 바꾸기`는 바꿀 것을 다 만들어 보고(`Filling`) 걸리는 것이 없을 때만 변경 목록에 넣는다. 읽지 못한 값, 테이블 열이 아닌 열, 지울 행, 1,000건 한도에 걸리면 아무것도 바꾸지 않고 첫 자리와 까닭을 알린다. 저장, 확인 창, 되돌리기는 셀 편집과 같다.
- **행 복제**(메뉴, Ctrl+Alt+Insert): 고른 행(범위면 걸친 행)의 보이는 값으로 새 행을 만든다. 한 열로 된 키와 서버가 정하는 열은 비우고(기본값), 여러 열로 된 키는 옮긴다(`EditTarget::duplicates`). 값 대신 타입 이름만 받은 칸은 비우고 알린다.
  - 서버가 정하는 열(`ColumnMeta.fill`)은 자동 번호, 계산 열, 행 버전(`rowversion`)과 기간 열이다. 트리의 열 조회가 함께 읽는다. 기본값 식만 있는 열(PostgreSQL `serial`도)은 값을 줄 수 있으므로 옮긴다.
- **붙여넣기**(메뉴, 표에 포커스가 있을 때 Ctrl+V): 탭과 줄바꿈으로 나눈 글을 고른 칸부터 보이는 행과 열의 차례로 넣는다. 칸의 글은 입력란에 친 글과 같은 규칙(`edit_value`)으로 읽는다. 고른 범위가 복사한 표의 배수면 되풀이해 채운다.
  - 새 행에서 시작하면 모자란 만큼 새 행을 더한다. 받은 행에서 시작해 넘치면 거절한다. 아직 받지 않은 행을 새 행으로 겹쳐 넣지 않기 위해서다.
  - 빈 칸은 새 행에서는 기본값, 받은 행에서는 글자 열이면 빈 글, 다른 열이면 NULL이다. 이미 NULL이던 칸은 NULL로 둔다. 클립보드의 글로는 NULL과 빈 글을 나눌 수 없다.
  - 고칠 대상을 묻는 동안 정렬이나 필터가 바뀔 수 있어, 누른 때의 자리를 받은 행과 결과 열로 들고 있는다.
- `NaN`은 자기 자신과 `==`가 아니지만, 원래 값과 견줄 때는 같은 값으로 본다. 그대로 다시 넣은 칸이 바뀐 칸으로 남지 않는다.

**연결된 행 열기**(#158, `core/src/links.rs`, `app/src/result_panel/linked.rs`, `app/src/main_view/linked.rs`, `app/src/linked_rows.rs`, 고르는 목록 `app/src/pick_list.rs`)

- 셀 메뉴의 `연결된 행 열기…`나 F4를 누르면 그 셀이 온 테이블의 외래 키를 양쪽(가리키는 행, 참조하는 행)으로 찾아 목록 창에 보인다. 고르면 `SELECT * FROM 스키마.이름 WHERE 열 = 값;`을 데이터 보기(#154)와 같은 길로 새 탭에서 실행한다. 결과를 받을 때는 아무것도 묻지 않는다.
- 차례(트리 연결의 `LoadTarget::Links`): `column_origins`로 셀의 테이블을 정하고, 그 테이블의 제약과 `Connection::referencing_keys`를 읽어 `relation_links`가 목록 하나로 만든다. 고른 셀의 열이 든 외래 키가 맨 앞이다. SQLite가 대상 열을 적지 않은 외래 키는 대상의 기본 키로 채운다.
- 값은 화면에 보이는 값이다(저장하지 않은 편집 포함). 외래 키의 열이 결과에 없거나, 여러 번 나오는데 값이 다르거나, NULL이거나, 값 대신 타입 이름만 받았으면 열지 않고 까닭을 줄에 보인다(`LinkGap`). 여러 번 나오는 열이 고른 셀이면 그 셀을 쓴다.
- 조건은 셀 편집의 `WHERE`와 같은 함수(`write_key`)로 쓴다. 다만 SQLite의 글자 값에 `COLLATE BINARY`를 붙이지 않는다. 외래 키는 열의 정렬로 견주기 때문이다(`KeyMatch::Column`).
- 연결된 행으로 연 탭은 연 탭을 기억하고(`SqlTab::opened_from`), 고른 채로 닫으면 그 탭으로 돌아간다. 작업 공간 파일에는 남기지 않는다.
- 고정한 결과에서는 열지 않는다. 다른 연결에서 받은 결과일 수 있다. 답이 오기 전에 다른 탭으로 갔으면 창을 띄우지 않는다.
- PostgreSQL에서 상속 자식이 있는 테이블은 열의 출처가 없어(위 "셀 편집") 찾지 못한다. 파티션의 외래 키는 부모 것 하나로 보인다.

**한계**

  - 서버가 저장한 값을 바꿔 둘 수 있다(고정 길이 글자의 공백 채우기, 숫자 반올림, 시각 정밀도, 트리거, 열 기본값). 표에는 보낸 값이 보이고, 다시 실행하면 서버 값이 보인다.
  - 저장 전 견주기(#121)가 보지 못하는 것: 드라이버가 타입 이름만 보이는 칸(PostgreSQL의 `(tsquery)` 등, 저장 확인 창이 칸 수를 알린다), 지울 행의 결과에 없는 열, PostgreSQL에서 지울 행을 읽고 지우는 사이의 짧은 틈. 서버가 바꿔 둔 값(위 줄)은 다시 고쳐 저장할 때 다른 곳에서 바뀐 것으로 나온다. 앞서 여기서 저장한 칸이면 창이 그렇게 알린다.
  - MariaDB(11.6부터의 기본 설정 `innodb_snapshot_isolation`)는 열린 트랜잭션에서 이미 본 행이 그사이 바뀌었으면 견주려는 읽기를 거절하고(1020) 트랜잭션 전체를 되돌린다. 묻는 창 대신 그 실패를 알린다. 자동 커밋의 저장은 새 트랜잭션이라 해당하지 않는다.
  - SQLite 엔진에서 형이 없는 열(선언한 타입이 없음)은 읽지 못한 글을 글자 값으로 둔다. 정수 칸에 `2.5`를 쓰면 실수가 아니라 글자 `'2.5'`로, 바이트 칸에 `\x` 없이 쓰면 글자로 저장된다. 선언한 타입이 있는 열은 엔진이 열의 형으로 바꾼다.
  - SQLite 기본 키·고유 제약에 `ON CONFLICT REPLACE`가 있으면 키를 다른 행의 키로 바꿀 때 엔진이 그 행을 말없이 지우고, 영향받은 행은 1이다.
  - MySQL 드라이버는 `CLIENT_FOUND_ROWS`를 켜(#71) 같은 값으로 바꾼 `UPDATE`도 영향받은 행이 1이다(아래 "MySQL 드라이버의 연결과 실행").
  - 계산 열과 `GENERATED ALWAYS AS IDENTITY` 열은 미리 막지 않는다. 서버가 거절한다(`relation_details`로 미리 막을 수 있다).
  - 실수·시각 키는 글자로 쓴 값이 서버에서 정확히 같지 않으면 영향받은 행이 0이다. 키가 고유해 다른 행을 고치지는 않는다.
  - SQLite 트리 연결은 `temp`를 보지 못해 임시 테이블은 키를 찾지 못한다(`NoKey`). `temp` 스키마의 뷰가 같은 이름의 `main` 테이블을 가리면(`CREATE TEMP VIEW t AS SELECT … FROM main.t …`) 엔진이 뷰를 지나 `main.t`를 출처로 주고 이름도 같아 판별이 통과한다. 그 뷰가 자기 조인이면 다른 행을 가리킨다. 만들기 드문 모양이라 한계로 둔다. 저장할 때 에디터 연결에서 그 이름이 테이블인지(`pragma_table_list`) 볼 수 있다.
  - MySQL 세션의 임시 테이블(`CREATE TEMPORARY TABLE`)이 같은 이름의 테이블을 가리면, 출처는 그 이름이지만 트리 연결의 카탈로그는 원래 테이블의 키를 준다.
  - SQL Server의 `varchar` 열에 그 열의 코드 페이지에 없는 글자를 저장하면 서버가 에러 없이 `?`로 바꾼다. 화면은 다시 조회하기 전까지 친 값을 보인다(#77, 남은 한계).
  - SQL Server의 아주 크거나 작은 `float` 키(10⁻³~10⁸ 밖)는 서버가 글자를 실수로 바꿀 때 드물게 마지막 자리가 달라 행을 찾지 못한다. 영향받은 행이 0이라 저장이 되돌려진다(#77).
  - MySQL `TIMESTAMP` 키는 세션 시간대에 서머타임이 있으면 겹치는 한 시간의 글자가 다른 순간을 가리킬 수 있다.
  - PostgreSQL 에디터 연결에서 커밋하지 않은 DDL(열 이름 바꾸기 등)은 트리 연결에 보이지 않아, 열 번호와 이름이 어긋날 수 있다.
  - 새 행(#104): 값 패널은 받은 행만 고친다.
  - 새 행, PostgreSQL: `RETURNING`이 읽는 행은 SELECT 정책(행 수준 보안)도 지나야 해, 정책 밖의 행을 넣으면 저장 전체가 실패한다. `RETURNING` 없는 `DO INSTEAD` 규칙이 걸린 테이블도 실패한다.
  - 새 행, MySQL: 자동 번호 키에 `0`을 주면(기본 `sql_mode`) 서버가 새 번호를 정하지만 다시 읽기는 `WHERE 키 = 0`이라 읽지 못한 행으로 알린다. `BEFORE INSERT` 트리거가 자동 번호 키를 직접 정하면 `LAST_INSERT_ID()`가 그 행을 가리키지 않아, 같은 세션이 앞서 넣은 다른 행이 보일 수 있다.

## 스키마 트리

#24에서 정했다. 정한 이유와 검토한 안은 [Task #24 수행계획서](../plans/task_24.md) 3~4절에 있다. 왼쪽 패널의 연결된 행 아래에 스키마 → 관계 → 열을 펼친다. 조회는 트리 전용 연결이 한다(위 "app과 드라이버 연결"의 연결 둘, 트리 작업).

#68에서 객체 폴더를 더했다([Task #68 수행계획서](../plans/task_68.md) 3.1절). 스키마 아래에는 함수·프로시저·시퀀스 폴더가 관계 앞에, 관계 아래에는 제약·인덱스·트리거 폴더가 열 뒤에 온다. 어떤 폴더가 있는지는 드라이버의 묶음 표(위 "Driver trait"의 객체 묶음)를 따른다. 트리 작업이 연결을 맺을 때 부모 여섯 가지의 묶음 표(`GroupTable`)를 한 번 읽고, 모델이 트리 연결을 열 때 저장소에 넣는다. 폴더는 펼칠 때만 그 자리의 객체를 불러온다.

**트리 저장소**(`app/src/catalog_tree.rs`, 순수): 연결마다 하나다. 노드는 번호(`NodeId`)로 들고 이름은 `Box<str>`로 한 번만 든다. 화면의 펼침·선택은 여기 두지 않아, 자동완성(#25)이 화면을 거치지 않고 읽고 요청할 수 있다.
- 노드 종류(`NodeKind`)는 스키마, 관계, 열, 폴더(`Group(묶음)`, 이름은 비어 있다), 객체(`Object { detail, naming }`)다. 객체 내용은 `Box`에 두어 노드 크기를 늘리지 않는다(관계 1만 개 스키마의 노드). 이름 없는 객체(`Naming::Unnamed`, SQLite 제약)는 이름이 빈 글이다.
- 자식을 불러오는 자리(루트, 스키마, 관계, 폴더)마다 상태가 있다: `NotLoaded`, `Loading`, `Loaded`, `Refreshing`(불러온 자식을 둔 채 다시 불러옴), `Stale`(접어 둔 채 위 자리를 새로고침함. 다음에 원하면 자식을 둔 채 다시 불러온다), `Failed(문구)`(새로고침이 실패했으면 불러온 자식이 남아 실패 행 뒤에 보인다).
- **관심 수**: `request`는 원하는 쪽을 하나 더하고 처음이면 불러오기를 시작한다. `withdraw`는 하나 빼고, 아무도 원하지 않게 된 첫 불러오기만 거둔다(트리 작업이 줄에서 빼거나 서버에 취소를 보낸다). 실패 행의 다시 시도는 관심 수를 늘리지 않는 `retry`다. 스키마 목록은 모델(`CatalogModel`)이 원하므로 화면이 접어도 거두지 않는다.
- **결과 넣기**: 받은 자식을 열쇠로 맞춘다. 남은 것은 같은 번호와 그 아래를 그대로 두고, 사라진 것은 빼며(번호를 다시 쓰지 않으려 칸은 남기고 이름을 놓는다), 새 것은 `NotLoaded`로 더한다. 순서는 드라이버가 준 순서다. 기다리는 번호가 아닌 응답(거둔 조회, 새로고침 전의 조회, 사라진 노드의 조회)은 버린다.
  - 열쇠(`MatchKey`, #68): 스키마·관계·열은 이름, 폴더는 묶음, 이름 있는 객체는 이름과 함수 인자(같은 이름으로 겹쳐 정의한 함수), 이름 없는 객체는 내용이다. 열쇠까지 같은 것이 여럿이면(내용까지 같은 이름 없는 제약) 나온 차례끼리 맞춘다.
- **끊김**: 결과가 `ConnectionLost`면 저장소가 끊긴 원인(드라이버의 원인 글자)과 끊긴 그 조회의 실패 문구를 든다. 불러온 노드는 남고, 그 뒤의 불러오기와 다시 시도는 그 문구로 바로 실패한다(#68 전에는 두 번째부터 드라이버 원문으로 바뀌었다). 에디터 연결은 그대로다. 다시 연결하면 모델을 새로 만든다.

**패널 행**(`app/src/panel_rows.rs`, 순수): 연결 폴더 행, 연결 행, 트리 행을 한 목록으로 만든다. 측정 모드 연결 행이 번호 순서로 맨 앞이다. 그다음은 연결 폴더(#73, 위 "연결 저장")와 연결이고 폴더 깊이만큼 들여쓴다(`Layout`: 폴더마다 위 폴더와 펼침, 연결마다 든 폴더). 접은 폴더 안의 행은 모두 숨긴다. 열린 연결마다 트리가 있어(#62, 아래 "연결 여러 개") 그 연결 행이 펼쳐져 있으면 그 뒤에 그 트리가 온다. 트리 행은 몇 번째 트리인지 든다. 트리 연결을 열지 못했거나 끊겼으면 트리 맨 앞에 상태 행이 있다. 펼친 자리는 자식 행이나 `불러오는 중…`·실패·`(비어 있음)` 행을 둔다. 행은 번호만 들고 글자는 그릴 때 만든다(`display_label`, 셀 글자 규칙).
- 패널은 GPUI 가변 높이 가상 목록(`list`)으로 보이는 행만 그린다. 행이 바뀌면 바뀐 구간만 알리고, 재지 않은 행에 높이 힌트를 넣는다(GPUI 작업 시 주의). 관계 1만 개 스키마를 펼친 헤드리스 release 측정에서 행 목록 만들기는 0.12 ms, 휠 프레임(창 전체)은 중앙값 4.6~4.9 ms였다. 실제 앱에서 같은 스키마를 펼친 트리를 한 프레임에 한 행씩 내린 측정(#68, `T2`, 자식 세션 2560×1440)은 작업 중앙값 9.9~10.2 ms, 놓친 갱신 0이었다(같은 조건의 결과 표 휠 S2와 비슷하다).
- **펼치기·접기**: 펼치면 그 노드와 그 아래에서 펼쳐 두었던 노드를 원하고, 접으면 같은 노드들을 더는 원하지 않는다(불러오는 중이면 거둔다). 아래의 펼침은 남겨 다시 펼치면 되살린다. 스키마 목록을 처음 불러왔을 때 스키마가 하나뿐이면 그것을 펼친다.
- **선택**: 행 키(연결, 노드, 자리표시)로 들어, 불러오기·새로고침 뒤에도 같은 노드에 남는다. 사라지면 가장 가까운 남은 조상으로 옮긴다. 폴더를 접어 숨으면 가장 가까운 보이는 위 폴더로 옮긴다. 연결 버튼은 연결 행을 골랐을 때만, 편집·삭제는 연결 행이나 폴더 행을 골랐을 때만 켜진다(트리 행을 고른 채 연결을 지우지 않게). 폴더 행에서는 편집·삭제가 폴더의 이름 바꾸기·지우기다(#73).
- **행의 글**: 이름 오른쪽에 흐린 글을 둔다. 관계는 종류, 열은 타입·NOT NULL·PK다. 객체는 함수 `(인자)`(집계·윈도는 `· 집계`·`· 윈도`), 인덱스 `기본 키 (열)`·`고유 (열)`·`(열)`, 제약 `외래 키 (열) → 스키마.관계`·`검사` 등, 트리거 `BEFORE INSERT, UPDATE`다(`panel_rows.rs`의 `object_detail_text`). 이름 없는 객체는 이 글을 이름 자리에 보인다. 넘치는 글은 말줄임표로 끝난다. 흐린 글이 먼저 줄고, 이름은 행의 70%를 넘을 때만 준다(#68 5단계).
- **키**(목록에 포커스): ↑↓ Home End로 옮기고, →는 펼치기 또는 첫 자식, ←는 접기 또는 부모다(연결 폴더도 같다. 폴더 안 연결의 ←는 그 폴더로 간다). Enter는 연결 폴더 행이면 펼치기·접기, 연결 행이면 연결(고른 탭이 이미 쓰는 열린 연결은 다시 연결하지 않고, 다른 탭이 쓰는 열린 연결이면 고른 탭만 붙인다), 스키마·폴더는 펼치기·접기, 관계는 데이터 보기(#154), 열·객체는 이름 넣기, 실패 행은 다시 불러오기다. Shift+Enter는 관계도 이름만 넣는다.
- **마우스**: 화살표는 펼치기·접기. 연결 폴더·스키마·폴더를 두 번 누르면 펼치기·접기, 관계를 두 번 누르면 데이터 보기, 다른 DB의 이름을 두 번 누르면 연결(#161), 열·객체를 두 번 누르면 이름 넣기다.
- **찾기**(#85): 패널 목록 위 `이름 찾기` 칸에 글이 있으면 `search_rows`가 맞는 행과 그 조상만 만든다. 그동안 키와 마우스는 접지 않는다(아래 "연결 패널 편의").

**트리 동작**: 데이터 보기만 실행한다. 나머지는 글을 넣거나 복사하거나 보이기만 하고, 실행은 사용자가 Ctrl+Enter로 한다.
- **데이터 보기**(#154, core `table_select`, `MainView::open_data`): 새 편집 탭을 열고 `SELECT * FROM 스키마.이름;`을 에디터 실행과 같은 길(`request_run`, 실행 전 확인 모두)로 실행한다. 연결은 고른 탭이 아니라 그 트리의 연결이다. 행 수를 자르지 않는다. 결과를 묶음 단위로 받고, 더 받지 않는 결과는 5분 뒤나 같은 연결의 다음 실행 때 닫는다. PostgreSQL의 100만 행 테이블에서 첫 묶음 2.0 ms(200행 문장 1.1 ms), 받은 양 약 0.15 MB였다. 커서는 `;` 앞이라 바로 `WHERE`를 이어 쓴다.
  - 탭 이름은 테이블 이름이다(`TabFile::table`). 스키마는 붙이지 않는다. 글을 고쳐도 이름은 그대로고, 파일로 저장하면 파일 이름이 된다.
  - 같은 연결에서 같은 문장으로 연 뒤 고치지 않은 탭이 있으면 그 탭을 고른다. 결과가 있으면 다시 실행하지 않는다(보던 자리와 저장하지 않은 셀 편집을 지킨다). 결과가 없으면(앱을 다시 열었거나 앞 실행이 실패함) 실행한다.
  - 고치지 않은 테이블 탭은 묻지 않고 닫는다. 다시 열면 같은 글이다.
- **이름 넣기**: 관계와 스키마 안의 이름인 객체는 늘 `스키마.이름`(`public`도, 함수 인자는 넣지 않는다), 스키마·열과 관계 안의 이름인 객체는 이름이다. 객체의 이름 범위는 드라이버의 `name_scope`를 따른다(#69. 함수·프로시저·시퀀스는 모든 DB에서, 인덱스는 PostgreSQL·SQLite에서, 트리거는 MySQL·MariaDB·SQLite에서 스키마 안의 이름이다. 제약은 늘 관계 안의 이름이다). #68에서는 제약·인덱스·트리거를 모두 이름만 넣었다. `search_path`가 다른 세션에서도 같은 대상을 가리키게 하려는 것이다. 이름 복사도 같은 글이다. 폴더와 이름 없는 객체는 넣을 이름이 없어 아무것도 하지 않는다. 에디터 커서 자리(선택 영역이 있으면 바꾼다)에 넣고 에디터로 포커스를 옮긴다. 한글 조합 중이면 먼저 확정한다.
- **따옴표**(core `quote_identifier`): 서버 `quote_ident()`와 같은 규칙이다. 키워드 목록(`ident/keywords.rs`)은 PostgreSQL 13~18의 `pg_get_keywords()`에서 비예약어가 아닌 단어의 합집합이다. 통합 테스트가 서버와 맞는지 본다.
- **`SQL 넣기`**(core `preview_select`, `statement_template`, `insert_after_statement`): 하위 메뉴의 `SELECT`는 `SELECT * FROM 스키마.이름 LIMIT 200;`을, `INSERT`·`UPDATE`·`DELETE`(#164, 아래 "SQL 만들기")는 값 자리가 `:열이름`인 문장을 커서가 있는 문장(Ctrl+Enter가 고르는 문장)의 끝 뒤에 새 줄로 넣는다. 그 문장이 `;`로 끝나지 않으면 앞에 `;`를 붙인다(빈 줄은 문장 구분이 아니다). 커서는 넣은 문장 끝이라 바로 Ctrl+Enter로 실행한다.
- **오른쪽 클릭 메뉴**: 관계는 데이터 보기·이름 복사·이름 넣기·`SQL 넣기`(구체화 뷰는 `SELECT`만)·정보 보기·DDL 보기·새로고침, 스키마는 이름 복사·새로고침, 열은 이름 복사, 객체는 이름 복사·DDL 보기(이름 없는 객체의 이름 복사는 꺼 둔 채로 보인다), 폴더는 새로고침, 연결 행은 연결·편집·삭제(열린 연결이면 끊기, 트리가 있으면 새로고침)다. 정보 보기·DDL 보기(#69)는 아래 "DDL 보기와 객체 정보"의 객체 패널을 연다. 트리에서 Alt+Enter도 연다(관계는 `열` 탭, 객체는 `DDL` 탭).
  - 꺼 둔 메뉴 항목은 GPUI Kit(1.1.0까지)이 접근성 정보에 꺼짐을 싣지 않아, 화면 읽기 프로그램에는 켜진 항목처럼 읽힌다(#68 최종 보고서의 남은 일).
- **새로고침**: 그 자리와, 그 아래에서 펼쳐 두고 불러온 자리를 다시 불러온다. 불러온 자식은 응답이 올 때까지 그대로 보인다. 접어 둔 채 불러온 자리(그 아래 포함)는 `Stale`로 두어 다시 펼칠 때 다시 불러온다. 실패해도(끊김 포함) 불러온 자식은 실패 행 뒤에 남는다(#24 최종 검토).

**패널 너비**: 오른쪽 경계를 끌어 200~640px로 바꾼다. 처음은 300px다. #85부터 너비와 접힘을 `layout.toml`에 남긴다(아래 "연결 패널 편의").

## DDL 보기와 객체 정보

#69에서 정했다. 정한 이유와 검토한 안은 [Task #69 수행계획서](../plans/task_69.md) 3절에 있다. 트리에서 고른 관계·객체의 DDL과 관계의 열·제약·인덱스·트리거·크기를 작업 영역 오른쪽의 객체 패널에 보인다. 글을 복사하거나 새 편집 탭에 열 뿐이고 실행하지 않는다.

**DDL을 얻는 곳**: DB의 DDL 기능을 쓰고, 없으면 드라이버가 카탈로그로 짓는다. 문장마다 `;`로 끝나고 문장 사이는 빈 줄 하나다(core `Ddl::from_statements`. 문장이 줄 주석으로 끝나면 `;`를 다음 줄에 붙여 주석에 묻히지 않게 한다). 그래서 새 탭에 열면 에디터의 문장 나누기(#22)가 그대로 나눈다. 조회는 모두 트리 연결에서 한다.

SQL Server는 아래 "SQL Server 드라이버의 카탈로그와 DDL"에 따로 적는다.

| 대상 | PostgreSQL | MySQL·MariaDB | SQLite |
|---|---|---|---|
| 테이블, 파티션 테이블, 외부 테이블 | 카탈로그로 짓는다(아래) | `SHOW CREATE TABLE`과 그 테이블의 트리거 | `sqlite_schema`의 글과 그 테이블의 인덱스(이름순)·트리거(만든 순서) |
| 뷰, 구체화된 뷰 | `pg_get_viewdef` 앞뒤와 인덱스·트리거 | `SHOW CREATE VIEW` | `sqlite_schema`의 글과 트리거 |
| 함수, 프로시저 | `pg_get_functiondef`(집계 함수는 지원하지 않음) | `SHOW CREATE FUNCTION`·`PROCEDURE`(남의 루틴은 권한 없음) | – |
| 시퀀스 | `pg_sequence`로 짓는다(identity 열의 것은 테이블 정의의 일부) | MariaDB `SHOW CREATE SEQUENCE` | – |
| 인덱스 | `pg_get_indexdef`(제약이 만든 것은 그 제약) | `SHOW CREATE TABLE`의 그 줄로 `ALTER TABLE … ADD …` | `sqlite_schema`의 글(테이블 정의가 만든 것은 테이블 정의의 일부) |
| 제약 | `ALTER TABLE … ADD CONSTRAINT` + `pg_get_constraintdef` | 인덱스와 같다(줄이 없는 MariaDB 열 검사 제약은 테이블 정의의 일부) | 테이블 정의의 일부 |
| 트리거 | `pg_get_triggerdef` | `SHOW CREATE TRIGGER` | `sqlite_schema`의 글 |

- **PostgreSQL 테이블**(`drivers/postgres/src/ddl.rs`): `CREATE [UNLOGGED | FOREIGN] TABLE`에 열(`format_type`, 기본과 다른 `COLLATE`, identity(기본과 다른 시퀀스 값과 이름은 괄호 안 `START WITH`·`SEQUENCE NAME` 등), 생성 열, `DEFAULT`, `NOT NULL`. 물려받기만 한 열은 뺀다)과 테이블 제약(기본 키, 고유, 배제, 검사, 외래 키 순. `NOT VALID`는 뒤의 `ALTER TABLE`), `INHERITS`, `PARTITION BY`, 기본이 아닌 `USING`, `WITH (저장 옵션)`, 외부 테이블의 `SERVER`·`OPTIONS`를 쓴다. 그 뒤에 주석, 파티션(`pg_partition_tree`의 깊이 순과 경계, 파티션마다 `UNLOGGED`·기본이 아닌 `USING`·`WITH`), 제약이 만들지 않은 인덱스, 내부가 아닌 트리거를 붙인다. 파티션 테이블의 인덱스는 `pg_get_indexdef`가 쓰는 `ON ONLY`를 `ON`으로 바꾼다. 그대로 실행하면 파티션에 인덱스가 생기지 않는다.
  - 서버 함수가 쓰는 이름(외래 키 대상, 뷰 본문, 타입, 식)은 트리 연결의 `search_path`에서 보이면 스키마가 없다(psql `\d+`와 같다). 드라이버가 짓는 이름(테이블, 인덱스, 시퀀스, 주석 대상)은 늘 스키마가 붙는다.
  - 카탈로그와 `pg_get_*def`는 권한 없이 읽혀 권한 없음은 나지 않는다.
- **MySQL·MariaDB**(`drivers/mysql/src/ddl.rs`): 있는지는 `information_schema`에서 이름을 바이트로 견줘 먼저 본다(대소문자만 다른 테이블을 가른다). 앞의 `DEFINER=…`는 뺀다(다른 서버나 사용자에게 옮겨 실행할 때 걸린다). 인덱스·제약의 줄 찾기는 순수 함수다(백틱 이름과, `ANSI_QUOTES`일 때의 큰따옴표 이름을 모두 읽는다). 서버의 권한 에러는 권한 없음, 없음 에러는 없음이다.
- **MySQL·MariaDB와 SQLite의 이름**: DDL에 스키마를 붙이지 않는다(`mysqldump`, SQLite `.schema`와 같다). 지금 DB(붙인 SQLite DB는 `main`)에서 실행하는 글이다.
- **넣지 않는 것**: 소유자, 권한(`GRANT`), 행 보안 정책, 규칙, 확장 통계, 발행. PostgreSQL은 더해 테이블스페이스, 파티션에만 있는 인덱스·제약·트리거, `serial` 열의 시퀀스(시퀀스 DDL로 본다), 18의 NOT NULL 제약 이름, 꺼 둔 트리거, `REPLICA IDENTITY`, `CLUSTER ON`. 패널의 `DDL` 탭에 `소유자·권한·정책은 넣지 않는다`를 한 줄로 알린다.
- **되돌려 확인**: 드라이버 통합 테스트는 DDL을 읽고 지운 뒤 그 글을 실행해, 다시 읽은 DDL과 트리(열, 묶음의 객체)를 처음과 견준다. PostgreSQL은 서버 함수로 적은 스키마 목록(열 속성, 저장 옵션, 파티션 경계, 인덱스 정의, 시퀀스 값, 주석)까지 견준다.

**관계 정보**(`relation_details`): 열(`ColumnMeta`에 값의 출처와 주석. 출처는 기본값, identity·자동 번호, 생성 열), 행 수 어림, 크기(테이블, 인덱스, 전체), 저장 방식, 주석이다. 트리의 `ColumnMeta`를 넓히지 않고 따로 읽어 트리 메모리를 늘리지 않는다.

| | PostgreSQL | MySQL·MariaDB | SQLite |
|---|---|---|---|
| 행 수 어림 | `reltuples`(`ANALYZE` 전은 없음, 파티션 테이블은 파티션 합) | `TABLE_ROWS` | `sqlite_stat1`이 있을 때만 |
| 크기 | `pg_table_size`·`pg_indexes_size`·`pg_total_relation_size` | `DATA_LENGTH`·`INDEX_LENGTH` | 없음(`dbstat`·`count(*)`는 파일 전체를 읽어 트리 연결을 막는다) |
| 저장 방식 | 접근 방법(`heap`) | 엔진 | 없음 |

**이름 범위**(`name_scope`): 이름 넣기·복사와 패널 머리 줄이 쓴다(위 "스키마 트리"). 트리 작업이 연결을 맺을 때 묶음 표와 함께 한 번 읽는다(`GroupTable`).

| 묶음 | PostgreSQL | MySQL·MariaDB | SQLite |
|---|---|---|---|
| 함수, 프로시저, 시퀀스 | 스키마 | 스키마 | – |
| 인덱스 | 스키마 | 관계 | 스키마 |
| 제약 | 관계 | 관계 | 관계(이름 없음) |
| 트리거 | 관계 | 스키마 | 스키마 |

**요청**: 패널 요청도 트리 작업(`catalog_session.rs`)의 요청이다. `LoadTarget::Ddl(대상)`과 `LoadTarget::Details`(한 요청 안에서 `relation_details`와 그 관계 종류의 묶음마다 `objects`)이고, 트리 요청과 같은 차례로 늘기만 하는 번호를 받는다(취소 게이트의 불변식). 그동안 그 연결의 트리 펼치기는 기다린다. 테이블 1만 개 스키마 안 열 200개 테이블의 정보 탭 요청과 DDL은 각각 약 17~18 ms였다(PostgreSQL 로컬 컨테이너, `catalog_timing`). 모델(`CatalogModel`)은 결과를 들고 있다가 `Inspected(번호)` 이벤트를 내고, 패널이 꺼낸다(큰 DDL 글을 이벤트에 실어 복사하지 않는다). 패널 요청이 연결 끊김으로 실패하면 트리도 끊긴 것으로 둔다.

**객체 패널**(`app/src/object_panel.rs`)
- 자리: `MainView`가 처음 열 때 만들어 작업 영역 안의 나눔(`work-split`)의 오른쪽 칸에 둔다(처음 420 px, 300~900 px, `flex_none`). 연결 패널과 같은 나눔(`main-split`)에 셋째 칸으로 두면, GPUI Kit의 나눔이 칸 수가 바뀔 때 모든 칸을 비율대로 다시 나눠 연결 패널이 줄었다. `work-split`은 패널이 닫혀 있어도 작업 영역 한 칸으로 늘 그려, 여닫을 때 작업 영역 요소의 자리가 바뀌지 않는다. 너비는 `layout.toml`에 남긴다(#123). 열림은 남기지 않는다. 볼 객체가 연결한 뒤에야 있다.
- 캐시한 뷰로 그리고, 모델을 약하게 든다. 연결을 끊거나 다시 연결하면 읽어 둔 글은 남고 `새로고침`이 꺼진다. 그때 기다리던 요청은 `연결이 닫혀 새로고침할 수 없다`로 실패한다. 닫거나 다른 객체를 열면 앞 요청을 거둔다(줄에서 빼거나 서버에 취소). 트리 선택을 따라 바뀌지 않는다. 화살표로 지나갈 때마다 조회하지 않으려는 것이다.
- 머리 줄: 종류와 이름(`테이블 public.users`, 함수는 인자 포함), 객체는 둘째 줄에 자리(`public.users`). `새로고침`(보이는 탭만), `닫기`
- 탭: 관계는 `열`, 그 관계 종류의 묶음 탭(DB의 묶음 표에 있는 것), `DDL`이고, 다른 객체는 `DDL`뿐이라 탭 줄이 없다. 처음 볼 때 불러온다. `열` 탭은 머리 줄(`행 약 1,234 · 크기 96.0 KiB (테이블 64.0 KiB, 인덱스 32.0 KiB) · heap`, 모르면 `–`), 관계 주석, 열마다 이름·타입·출처·주석이다. 목록은 보이는 줄만 그린다(`uniform_list`). 이름 없는 객체는 설명을 줄 너비 전체에 보인다.
- `DDL` 탭: 읽기 전용 GPUI Kit 에디터(SQL 색, 줄 번호, 찾기). 앞 256 KiB만, 한 줄은 128 KiB까지 넣고 알린다. 에디터가 여러 줄 글 1바이트에 약 100바이트를 들기 때문이다(약 450 KiB DDL을 연 채 +48 MB, 구문 색이 그중 13~20 MB, 줄 바꿈·접기는 몇 MB. 닫으면 거의 돌려준다. #69 6단계 보고서). 1 MiB였던 한도를 줄여 패널을 연 채로도 150 MB 안에 둔다. `복사`와 `새 탭에 열기`는 전체 글을 쓴다. 새 탭은 그 객체의 연결이 열려 있으면 그 연결을, 닫혔으면 연결 없이 열고 실행하지 않는다. DDL이 없으면 까닭(사라짐, 권한 없음, 테이블 정의의 일부, 지원하지 않는 종류)을 보인다.

## 줄 주석

`Ctrl+/`(macOS `Cmd+/`)가 고른 줄이나 커서가 있는 줄을 `-- ` 주석으로 바꾸고 되돌린다(#156). GPUI Kit 에디터에는 없는 기능이다. 검토한 안은 [Task #156 수행계획서](../plans/task_156.md) 3절에 있다.

- 판단은 core `toggle_line_comments`(순수)가 한다. 글과 고른 곳들을 받아 바꿀 구간 하나, 넣을 글, 바꾼 뒤의 고른 곳을 돌려준다. 줄만 보고 정하며, 여러 줄에 걸친 문자열이나 블록 주석 안인지는 보지 않는다.
- 글이 있는 줄이 모두 주석이면 떼고, 하나라도 아니면 모두 붙인다. 섞인 줄에서 줄마다 뒤집으면 막아 둔 문장이 살아나 실행될 수 있다.
- app `sql_editor.rs`는 조합 중인 한글을 확정하고 자동완성 메뉴를 닫은 뒤, 되돌리기 묶음 하나로 바꾸고 고른 곳을 옮긴다. 에디터가 잠겨 있으면(이전 글을 되살리는 동안) 하지 않는다.
- 블록 주석은 넣지 않았다. 안에 `/* */`가 있을 때 읽는 법이 DB마다 다르다.

## SQL 정리

`Ctrl+Shift+F`가 고른 문장들이나 커서가 있는 문장의 줄을 나누고 들여쓴다(#162). 에디터의 오른쪽 단추 메뉴에도 있다. 검토한 안과 줄을 나누는 규칙은 [Task #162 수행계획서](../plans/task_162.md) 3절에 있다.

- 판단은 core `format_sql`(순수)이 한다. 실행할 문장을 고르는 토큰 나누기(`sql_check`)를 그대로 쓴다. `format/atoms.rs`가 낱말과 주석을 늘어놓고, `layout.rs`가 절·목록·괄호·`CASE`를 문서 조각으로 만들고, `print.rs`가 한 줄 80자에 맞춰 쓴다.
- **공백과 줄바꿈만 바꾼다.** 키워드 대소문자 설정이 `대문자`나 `소문자`면 예약어의 대소문자도 맞춘다. 정리한 글을 다시 나눠 토큰과 주석의 글자·차례, 문장 나눔이 처음과 다르면 바꾸지 않는다(`FormatGap::Unsafe`). 규칙이 틀려도 뜻이 바뀐 SQL이 에디터에 들어가지 않는다.
- 연결이 없으면 방언을 모른다. 네 방언에서 모두 같게 읽히는 글만 정리한다.
- 공백이 뜻을 바꾸는 자리는 쓴 대로 둔다: 비교와 `||`가 아닌 연산자의 앞뒤, 이름과 `(` 사이(MySQL `COUNT (*)`), 이어진 문자열 사이의 줄바꿈(PostgreSQL).
- 정리하는 문장은 `SELECT`·`WITH`·`VALUES`·`INSERT`·`REPLACE`·`UPDATE`·`DELETE`·`MERGE`와 그 앞의 `EXPLAIN`, `CREATE VIEW`, `CREATE TABLE`이다. 나머지는 그대로 두고 까닭을 알린다.
- 드라이버 시험 `formatted_sql_gives_the_same_rows`가 처음 글과 정리한 글을 서버에 보내 결과를 견준다. 견본은 `crates/core/tests/common/format_samples.rs`에 있다.
- app `sql_editor.rs`가 바꾸는 순서는 줄 주석과 같다. 바꿀 것이 없으면 에디터를 건드리지 않아 저장한 탭에 ●가 붙지 않는다.

## SQL 만들기

연결 트리의 `SQL 넣기`가 테이블의 `INSERT`·`UPDATE`·`DELETE` 틀을 에디터에 넣고, 결과 표의 `다른 형식으로 복사`가 고른 셀과 행을 JSON, Markdown 표, `IN` 목록, `INSERT`·`UPDATE`·`DELETE`·`SELECT` 문으로 클립보드에 넣는다(#164). 실행하지 않는다. 검토한 안과 형식마다 무엇을 쓰는지는 [Task #164 수행계획서](../plans/task_164.md) 2~3절에 있다.

- **틀**(core `make_sql.rs`의 `statement_template`): 값 자리는 `:열이름`이다. 채우지 않고 실행하면 네 방언에서 모두 오류다. `INSERT`에는 값을 줄 수 없는 열(자동 번호, 계산 열)을 넣지 않는다. 조건은 기본 키이고, 기본 키가 없으면 비운 `WHERE`로 끝낸다. 줄은 `SQL 정리`의 규칙으로 나눈다.
- **`UPDATE`·`DELETE`·`SELECT` 문**(core `EditTarget`): 셀 편집(위 "셀 편집")의 판별과 문장 만들기를 그대로 쓴다. 저장하지 않은 변경은 보이는 값으로, `WHERE`의 키는 받은 값으로 쓴다. 키를 모르면 만들지 않고 까닭을 알린다. `SELECT`는 키가 한 열이면 `IN`, 여러 열이면 `OR`로 잇는다.
- **트리 연결에 묻기**: 틀에는 열이, 키가 필요한 문장에는 편집 대상이 있어야 한다. 요청 하나의 답을 기다리는 일은 app `inquiry.rs`의 `Inquiry`가 하고, 연결된 행 열기(#159)와 함께 쓴다. 열이 늦게 와도 누른 때의 탭에 넣고, 그 탭이 닫혔으면 버린다. 셀 편집이 이미 알아 둔 대상이 있으면 묻지 않는다. 여기서 물은 답은 그 복사에만 쓴다. 읽기 전용 연결에서도 만들 수 있어, 답을 셀 편집에 넘기면 편집이 열린다.
- **글 만들기**(app `result_panel/copy_as.rs`): 셀과 행 묶음(`CellBlock`)을 백그라운드로 넘겨 만든다. JSON과 `INSERT`는 내보내기의 쓰는 코드를 쓴다. 기다리는 동안 다시 실행하거나 다른 것을 복사하면 앞의 복사는 버린다. 새 행(#104)은 넣지 않는다.
- **오른쪽 단추와 선택**: 고른 범위, 행, 열 안에서 누르면 고른 것을 두고 메뉴를 연다. 밖이면 누른 셀을 고른다. 행 머리나 마지막 열 오른쪽의 빈 곳이면 그 행을 고른다.
- 드라이버 시험 `made_sql_hits_its_rows`가 틀에 값을 채운 문장과 `select_rows_sql`, `IN` 목록을 서버에 보내 맞는 행에 듣는지 본다. 견본은 `crates/core/tests/common/make_sql.rs`에 있다.

## 매개변수

SQL에 `:이름`, PostgreSQL `$1`, 그 밖의 DB의 `?`가 있으면 실행하기 전에 `매개변수 값` 창에서 값을 묻는다(#165). 검토한 안과 자리로 보지 않는 것은 [Task #165 수행계획서](../plans/task_165.md) 2~3절에 있다.

- **값은 SQL 글에 리터럴로 끼운다.** 서버 매개변수로 보내지 않는다. 실행 계획, 서버에서 정렬·필터, 다시 실행해 내보내기, 행 수 세기, 셀 편집이 모두 문장 글로 움직이고, 테이블 이름이나 목록도 넣을 수 있다. 따옴표는 셀 편집과 같은 코드(`write_literal`)가 쓴다.
- **core `parameters.rs`**(순수): `find_parameters`가 실행할 문장들에서 자리를 찾고, `ParameterValue::to_sql`이 친 글을 방식대로 SQL로 바꾸고, `Parameters::bind`가 끼운다. 끼운 글을 다시 낱말로 나눠, 자리 말고 달라진 것이 있으면 거절한다. `:이름`은 토크나이저가 한 토큰으로 읽어 이름이 예약어여도 문장 나누기, 위험 판별, 자동완성, SQL 정리가 흔들리지 않는다.
- **app `run_text.rs`의 `RunText`**: 에디터 글과 문장 범위, 끼운 글을 함께 든다. 서버에는 끼운 문장을 보내고, 서버가 센 오류 위치는 에디터 글의 위치로 되돌린다. 넣은 값 안의 오류면 매개변수의 처음이다.
- **확인**: 값을 넣은 뒤 연결, 저장 중, 읽기 전용, 위험한 SQL을 처음부터 다시 본다(`check_and_run`). 값으로 확인을 지나칠 수 없다.
- **기억**: 마지막 값과 방식을 창(MainView)이 메모리에 둔다. 이름은 모든 문장에서, 번호는 같은 글의 문장에서만 다시 채운다. 이름이 비밀번호를 뜻하면(`Parameter::is_secret`) 기억하지 않는다.
- **실행 기록**: 끼운 SQL을 남긴다. 비밀번호 이름의 자리는 이름 그대로 남기고 그 문장의 오류 글은 남기지 않는다. 그 결과를 서버에서 정렬하거나 다시 내보내는 실행도 같다(`ServerRun::recorded`).
- 한 번에 100개까지 묻는다. 매개변수가 아닌 것을 물었으면 방식을 `SQL 그대로`로 두고 그 글을 그대로 친다.

## CSV 가져오기

테이블 메뉴의 `CSV 가져오기…`가 고른 파일을 그 테이블에 넣는다(#169). 검토한 안, 칸을 값으로 읽는 규칙, 빈 칸 규칙은 [Task #169 수행계획서](../plans/task_169.md) 3절에 있다.

- **core `import`**(순수): `CsvReader`가 조각으로 받은 글을 줄로 끊고, `guess_separator`·`guess_header`·`match_fields`가 구분자, 머리글, 열 잇기를 짐작한다. `ImportWriter`가 칸을 열의 값으로 읽어 여러 행 `INSERT` 묶음(1,000행이나 1 MB까지)을 만든다. SQL Server는 한 문장에 값 1,000개까지만 담는다(열이 다섯이면 200행). 값이 그보다 많으면 서버가 문장을 준비하는 시간이 행마다 다섯 배쯤 늘었다. 묶음은 행마다의 자리와 줄 번호를 들고 있어 일부만 다시 쓸 수 있다. 줄 하나는 64 MB까지다. 닫는 따옴표가 없는 파일이 메모리를 채우지 않게 한다.
- **값은 앱이 먼저 읽는다**(`import/value.rs`). 서버의 설정에 따라 틀린 값이 조용히 0으로 들어가지 않는다. 앱이 모르는 종류(배열, enum 등)만 글로 보내 서버가 읽는다. 엄격하지 않은 MySQL은 열보다 긴 글을 잘라 넣으므로 넣는 동안만 `STRICT_ALL_TABLES`를 켠다(`ImportPlan::before`와 `after`). 소수 자리가 열보다 많은 값은 어느 DB든 서버가 반올림한다.
- **app `csv_file.rs`**: 스레드 하나가 파일을 64 KB씩 읽어 인코딩을 풀고 묶음을 채널(`import_feed.rs`, 둘까지)에 넣는다. 서버가 느리면 읽기도 기다려 파일이 커도 메모리가 늘지 않는다. 끝은 `FileStep::End`로 알린다. 그것 없이 채널이 닫히면 읽던 스레드가 죽은 것이라 커밋하지 않고 되돌린다. 미리 본 뒤에 파일의 크기나 수정 시각이 바뀌었으면 넣지 않는다.
- **app `session/import.rs`**: 에디터 연결에서 셀 편집 저장(위 "셀 편집")과 같은 방법으로 감싼다. 자동 커밋이면 트랜잭션을 열고 끝에 커밋한다. 수동 커밋이면 열어 두고, 이미 열린 트랜잭션이면 저장점 안에서 넣는다. 실패하거나 취소하면 모두 되돌린다.
- **틀린 줄 찾기**: 서버는 묶음의 어느 행이 틀렸는지 알려 주지 않는다. 묶음을 반씩 나눠 다시 넣어 첫 행을 찾고, 그 뒤 모두 되돌린다. PostgreSQL은 문장마다 저장점(`StatementGuard`)을 둔다. 서버가 트랜잭션까지 버렸으면 더 넣어 보지 않고 줄의 범위로 알린다. 이어서 넣으면 바로 커밋되기 때문이다.
- **값의 범위**(`import/limit.rs`의 `ValueLimit`, #185): ClickHouse의 `INSERT … VALUES`는 열에 담을 수 없는 수와 날짜를 거절하지 않고 바꿔 넣는다(`UInt8`에 300 → 44). 그래서 이 방언만 앱이 열의 타입 이름으로 범위를 정하고 벗어난 값을 줄 번호와 함께 막는다. 다른 방언은 서버가 거절하므로 보지 않는다. NULL을 받지 않는 열에 NULL을 넣어도 기본값이 들어가므로 시작하기 전에 알린다(`TargetNull::BecomesDefault`). 배열 안의 값과 `Decimal`의 넘는 소수 자리는 막지 않는다.
- **자동 번호 열**에 파일의 번호를 넣으면 PostgreSQL은 `OVERRIDING SYSTEM VALUE`, SQL Server는 `SET IDENTITY_INSERT`를 쓴다. PostgreSQL의 시퀀스는 따라 오르지 않는다.
- **app `csv_import.rs`**: 창의 내용(`CsvImportForm`). 테이블의 열은 트리 연결에 묻는다(`LoadTarget::ImportTarget`). 관계 정보에는 값 종류가 없어 행 없는 `SELECT`를 함께 실행한다. 고른 것이 바뀌면 앞의 세 줄을 다시 읽어 보이고, 읽지 못하는 값은 빨갛게 보인다.
- **app `main_view/csv_import.rs`**: 넣는 동안 그 연결은 셀 편집을 저장할 때처럼 바쁘다(`LiveConnection::transfer`). 다른 실행, 저장, 커밋·롤백을 받지 않는다. 시작할 때 더 받을 행이 남은 결과를 닫는다. 에디터가 `USE`로 트리와 다른 DB를 쓰고 있으면 시작하지 않는다. 창에서 고른 테이블은 트리의 DB에 있기 때문이다. 넣는 동안 Esc와 닫기는 취소만 하고, 창은 되돌린 뒤에 닫을 수 있다.
- **되돌리지 못하는 경우**: MySQL의 `MyISAM`이나 ClickHouse의 엔진처럼 트랜잭션이 없으면 시작하기 전에 알리고(`UndoSupport`), 실패하면 넣은 행이 남았다고 알린다. 커밋을 보낸 뒤 연결이 끊기면 저장됐는지 알 수 없다고 알린다.
- **실행 기록**에는 `INSERT INTO 테이블 (열) VALUES (…)`와 행 수만 남긴다. 값과 파일 이름은 남기지 않는다.
- 드라이버 시험 `tests/import.rs`가 여러 꼴로 쓴 값, 내보낸 파일을 다시 넣기, 틀린 행 찾기, 가장 큰 묶음, 자동 번호 열을 실제 서버에서 본다. 견본은 `crates/core/tests/common/import.rs`에 있다.

## 다른 연결로 복사

테이블 메뉴와 결과 표 메뉴의 `다른 연결로 복사…`가 한 연결에서 읽은 행을 다른 연결의 테이블에 넣는다(#170). 검토한 안과 값을 바꾸는 규칙은 [Task #170 수행계획서](../plans/task_170.md) 3절에 있다. 받는 쪽은 위 "CSV 가져오기"와 같은 길이고, 파일 대신 다른 세션이 채널에 묶음을 넣는다.

- **core `import/convert.rs`**(순수): `kind_fit`이 두 열의 종류만 보고 그대로, 변환해서, 옮길 수 없음을 가른다. 창이 시작하기 전에 보인다. `copy_value`가 값 하나를 받는 열의 종류로 바꾼다. 값이 달라지면 바꾸지 않고 오류를 낸다(`3.5`를 정수 열에, 실수로 정확히 나타낼 수 없는 정수를 실수 열에). 소수 자리와 소수 초만 서버와 같은 규칙으로 반올림된다.
- **core `import/copy.rs`**: `CopyField`가 보내는 열과 읽는 방법을 든다. 앱이 해석하지 않는 PostgreSQL 타입은 테이블에서 읽을 때 `::text`로 바꾼다. 쿼리 결과면 바꿀 수 없어 옮길 수 없다고 알린다. `copy_select`가 이은 열만 읽는 문장을 만든다.
- **MySQL의 `TIMESTAMP`**는 시점을 담고 세션의 시간대로 보인다. 보이는 글을 옮기면 두 서버의 시간대가 다를 때 시점이 달라진다. 받는 열도 시점을 담으면 `UNIX_TIMESTAMP`로 읽고 `FROM_UNIXTIME`으로 넣는다. 쿼리 결과를 복사할 때는 문장을 바꾸지 않으므로 보이는 시각이 간다.
- **ClickHouse의 `String`**은 글자가 아니라 바이트를 담는다. 바이너리 열과 서로 그대로 옮긴다(`TextInBinary`). UTF-8이면 드라이버가 글자로 주므로 바이너리 열에는 그 글의 바이트를 넣는다. 다른 DB의 글자 열과 바이너리 열은 옮길 수 없다고 알린다.
- **app `session/read_out.rs`**: 보내는 세션이 문장을 실행해 받은 행을 받는 DB의 `INSERT` 묶음으로 바꾸고 채널에 넣는다. 받는 쪽이 느리면 읽기도 기다려 메모리는 묶음 몇 개를 넘지 않는다. 결과의 열이 창에서 고를 때와 다르면 넘기지 않는다. 문장이 끝까지 성공했을 때만 끝을 알린다. 취소하거나 연결을 버리면 서버의 답을 기다리지 않고 받는 쪽에 알려 바로 되돌린다.
- **app `transfer.rs`**: CSV 가져오기 창과 함께 쓰는 것. 두 창은 `TransferForm`을 구현하고, 열 잇기 표와 진행, 결과의 글, 닫기 규칙을 나눠 쓴다. `Asked`는 트리 연결에 물은 것 하나의 상태다.
- **app `copy_dialog.rs`**: 창의 내용(`CopyForm`). 받을 연결, 스키마, 테이블을 차례로 고른다. 목록은 받는 쪽의 트리 연결에 묻고, 앞의 것을 바꾸면 뒤의 조회를 거둔다. 이름이 같으면 저절로 고르고 잇는다. 받을 수 있는 연결이 여럿이면 저절로 고르지 않는다.
- **app `main_view/copy.rs`**: 두 연결을 모두 검사하고 같은 실행 번호로 두 세션을 시작한다. 보내는 연결에 열린 트랜잭션이 있으면 시작하지 않는다. 읽기가 실패하거나 취소되면 PostgreSQL이 트랜잭션을 실패로 돌려 사용자의 변경을 잃기 때문이다. 두 연결은 저마다 끝날 때까지 바쁘다. 다 읽은 보내는 연결은 넣기가 끝나기 전에 풀린다. 창의 결과는 받는 세션이 알린다.
- **실행 기록**은 연결마다 하나씩 남는다. 보내는 쪽은 읽은 문장과 행 수, 받는 쪽은 `INSERT INTO 테이블 (열) VALUES (…)`와 행 수다. 비밀번호 이름의 매개변수가 든 쿼리는 값을 뺀 글로 남긴다.
- 드라이버 시험 `crates/drivers/registry/tests/copy.rs`가 일곱 DB의 모든 짝을 실제로 옮겨 견준다. MySQL과 MariaDB의 세션 시간대를 다르게 두고 시점이 같은지도 본다.

## 백업과 복원

트리 메뉴의 `백업…`과 `복원…`이 DB의 기본 도구(`pg_dump`, `mysqldump` 등)를 불러 파일로 백업하고 복원한다(#171). 앱이 DDL과 `INSERT`를 만들지 않는다. 검토한 안은 [Task #171 수행계획서](../plans/task_171.md) 3절에 있다.

- **core `backup.rs`**: `BackupTools`는 도구가 있는 드라이버만 구현한다(PostgreSQL, MySQL·MariaDB). 프로그램 이름과 흔한 설치 폴더, 버전 읽기, 파일 형식 알아보기, 선택 항목, 인자와 환경 변수, 결과 판정을 드라이버가 정하고 앱은 어느 DB인지 모른다. `best_tool`이 서버의 버전(`Connection::server_version`)에 맞는 도구를 고른다. 주 버전이 같은 것, 가장 가까운 상위 버전, 하위 버전, 다른 제품 순서다.
- **복원하는 단위**(`BackupUnit`)는 PostgreSQL이 DB, MySQL이 스키마다. 메뉴는 그 행에 나온다. 스키마(PostgreSQL)와 테이블 행에는 백업만 있다.
- **비밀번호**는 도구 프로세스의 환경 변수로만 넘긴다. 명령줄과 파일에 쓰지 않는다. 앱은 연결한 뒤 비밀번호를 들고 있지 않으므로 키체인에서 다시 읽거나 다시 묻는다(`prepare_request`). 이 PC에 있던 `PG…`, `MYSQL…` 변수와 설정 파일은 쓰지 않게 한다.
- **글자**: Windows의 도구는 인자와 환경 변수를 시스템 코드 페이지로 읽는다. 한국어 Windows에서 한글 이름은 CP949로 바뀌어 서버에 깨진 채로 간다. 컨테이너 안의 도구로 하는 시험에는 나타나지 않는다. PostgreSQL은 사용자와 DB 이름을 연결 주소의 퍼센트 번호로, 스키마와 테이블 이름을 무늬의 유니코드 번호(`(\xac00)`)로 적어 명령줄이 늘 영문이다. MySQL의 `mysqldump`에는 그런 길이 없어 시작하기 전에 거절한다(`ToolRefusal::NameCharacters`). MariaDB의 도구는 10.8부터 UTF-8로 읽는다. 한글이 든 비밀번호도 같은 규칙으로 거절한다.
- **파일의 경로**는 도구에 넘기지 않는다. 백업은 고른 폴더 안에 임시 폴더를 만들어 그 안에서 도구를 돌리고, 다 되면 고른 이름으로 바꾼다. 복원은 표준 입력으로 준다. `psql`은 Windows에서 표준 입력의 Ctrl-Z(0x1A)를 파일의 끝으로 보고 나머지를 버린 채 성공으로 끝나므로, 앱이 만든 이름 있는 파이프로 준다(`ToolInput::Named`). 파이프는 지금 사용자만 열 수 있다.
- **app `backup/`**: `find`(도구 찾기, 창을 열 때만), `run`(프로세스, 진행, 취소, 결과), `feed`(복원할 파일 주기), `port`(SSH 터널이나 프록시로 잇는 `127.0.0.1`의 빈 포트. `ssh -L`과 같다). 터널은 도구만 쓸 것을 새로 연다.
- **TLS**는 연결 설정대로 넘긴다. 터널을 거치면서 호스트 이름까지 확인하는 연결은 PostgreSQL만 된다(`PGHOSTADDR`). 다른 도구에서는 확인을 약하게 하지 않고 거절한다. 클라이언트 인증서는 경로로 넘긴다(#182). 키에 암호가 있으면 시작하기 전에 거절한다(`ToolRefusal::EncryptedClientKey`). 도구는 키 암호를 터미널이나 명령줄로만 받는데, 명령줄은 이 PC의 다른 프로그램이 볼 수 있다.
- **app `backup_dialog.rs`와 `main_view/backup.rs`**: 한 번에 하나만 돌린다. 창을 숨겨도 계속되고 화면 아래 줄에 진행이 보인다. 도구의 연결은 따로라 에디터와 트리를 막지 않는다. 앱을 닫을 때 도는 것이 있으면 묻고, 닫으면 도구를 멈추고 만들던 파일을 지운다. 복원이 끝나면 트리를 다시 읽는다. 연결한 뒤 서버 주소를 고친 연결은 다시 연결하게 한다. 트리와 다른 서버를 백업하게 되기 때문이다.
- **되돌리기**: PostgreSQL은 한 트랜잭션으로 복원해 실패하거나 취소하면 모두 되돌린다. `실패한 문장을 건너뛰고 계속하기`를 켜면 되돌리지 않는다. MySQL은 서버가 테이블을 만들 때마다 커밋해 되돌릴 수 없다.
- **진단 기록**에는 일의 종류, 결과, 걸린 시간만 남긴다. 명령줄, 파일 이름, 도구의 글은 화면에만 보인다.
- **시험**: 드라이버의 `tests/backup.rs`가 컨테이너 안의 실제 도구로 백업하고 빈 DB에 복원해 견준다. 앱의 화면 시험은 시험 실행 파일을 가짜 도구로 쓴다. Windows의 실제 도구로는 `main_view/tests/backup/real_tools.rs`를 손으로 돌린다. 도구의 인자나 파일을 주는 길을 고쳤으면 꼭 돌린다.

## 화면에서 테이블 만들기와 고치기

트리 메뉴의 `테이블 만들기…`, `구조 바꾸기…`, `이름 바꾸기…`, `삭제…`가 SQL을 만들어 보이고, 단추를 눌러야 실행한다(#172). 검토한 안은 [Task #172 수행계획서](../plans/task_172.md) 3절에 있다.

- **core `table_design`**(순수): 드라이버가 읽은 구조(`TableShape`)로 `TableDesign`을 만들고, 화면은 그 사본(`TableDraft`)을 고친다. `create_table_sql`과 `alter_table_sql`이 둘을 견줘 방언마다 문장을 만든다. 바꾸지 않은 열은 문장에 나오지 않는다. 사용자가 쓴 타입, 기본값, 조건은 토큰으로 나눠 보고, 괄호나 따옴표가 어긋나거나 `;`, 주석, 괄호 밖의 `,`가 있으면 거절한다. `supports`가 그 DB에서 할 수 있는 일을 알려 화면이 칸을 끈다.
- **드라이버 `table_shape`**: 열을 서버에 다시 적을 수 있는 글로 준다. MySQL은 열 하나를 고치려면 정의 전체를 다시 적어야 해서 `SHOW CREATE TABLE`의 글을 나눠 쓴다(`shown_columns`). 앱이 모르는 속성도 그대로 옮긴다. 다시 적으면 잃는 것이 있는 열은 이름만 바꾸게 한다(`EditScope::NameOnly`).
- **MySQL과 MariaDB의 이름 바꾸기는 다른 변경과 나눈다.** MariaDB(10.6, 11.8, 12.3)는 열의 타입과 테이블의 이름을 한 `ALTER TABLE`에서 바꾸면 그 테이블의 외래 키를 오류 없이 잃는다. MySQL은 외래 키에 든 열의 이름을, 테이블을 다시 만드는 변경과 함께 바꾸지 못한다. 합치지 않는다.
- **실행**(`session/alter.rs`): 먼저 테이블의 구조를 다시 읽어 창을 열 때와 다르면 시작하지 않는다. DDL을 되돌릴 수 있는 DB는 한 트랜잭션으로 실행하고, 이미 열린 트랜잭션이면 저장점을 둔다. MySQL은 문장마다 저장되므로 열린 트랜잭션이 있으면 시작하지 않는다(서버가 그것을 커밋한다). 실패하면 남은 것(`AlterLeft`)을 알린다. MySQL에서는 엄격 모드를 켜고 실행해, 새 타입에 맞지 않는 값을 잘라 넣지 않고 실패하게 한다(`StrictMode`). 끝나면 설정을 되돌린다.
- **창**: `alter_dialog`가 확인, 실행, 취소, 결과 알림을 맡는다. `object_dialog`(이름 바꾸기, 삭제)와 `table_dialog`(만들기, 구조 바꾸기)가 `AlterForm`으로 그 길을 쓴다. Enter로는 실행되지 않는다. 읽기 전용 연결에서는 메뉴가 꺼진다. 새 탭에 SQL만 열 수도 있다.
- **트리**: 구조를 바꾸면 그 연결의 트리를 새로 읽는다. 트랜잭션에 남은 변경은 트리의 연결에 보이지 않으므로 그 트랜잭션이 끝난 뒤에 읽는다(`TreeState::Behind`).
- **시험**: 드라이버의 `tests/table_design.rs`가 공통 본문(`crates/core/tests/common/table_design.rs`)을 실제 서버에서 돌린다. 문장이 실행되는지만 보지 않고, 다시 읽은 구조에 외래 키와 바꾸지 않은 속성이 남았는지 본다. 문장의 모양을 고쳤으면 꼭 돌린다.

## ER 다이어그램

트리의 스키마와 테이블 메뉴에 있는 `다이어그램 보기`가 테이블 상자와 외래 키 선을 그린다(#173). 검토한 안은 [Task #173 수행계획서](../plans/task_173.md) 3절에 있다.

- **드라이버 `schema_map`**: 스키마의 테이블, 열, 외래 키를 한꺼번에 읽는다. 테이블이 몇 개든 서버에 묻는 횟수는 같다(SQLite는 파일이라 테이블마다 읽는다). 결과는 테이블마다 `columns`와 제약을 읽은 것과 같아야 하고, 드라이버의 `tests/schema_map.rs`가 실제 서버에서 견준다. 조회문을 고쳤으면 꼭 돌린다.
- **core `diagram`**(순수): 보일 테이블을 고르고(`DiagramScope`, `ShownColumns`) 상자의 크기와 자리, 선이 지나는 점을 정한다. 가리켜지는 테이블이 왼쪽이다. 같은 구조면 늘 같은 배치다. 글자의 너비는 글꼴을 모른 채 어림한다. SVG도 여기서 쓴다. 화면과 파일이 같은 자리와 선을 쓴다.
- **app `diagram_view`**: 구조는 한 번만 묻고, 보일 테이블이나 열을 바꾸면 받아 둔 것으로 다시 배치한다. 배치는 백그라운드에서 한다. `paint`가 테이블마다 요소를 만들지 않고 화면에 드는 상자, 선, 글만 직접 그린다. 배율이 50%보다 작으면 열을 그리지 않는다. 배율은 정해진 단계만 있다. 글자 크기마다 글자 그림을 메모리에 두기 때문이다.
- **화면 읽기**: 직접 그린 글은 읽을 수 없어, 화면 읽기가 켜진 동안에만 테이블마다 이름과 이어진 수를 담은 보이지 않는 상자를 겹친다. 화면 시험도 이것으로 테이블을 찾는다.
- **탭**: 도구 탭에 보인다([도구 탭](#도구-탭)).
- **연결을 끊으면** 그림은 남고, 새로고침과 테이블 열기만 꺼진다. 불러오는 중에 닫으면 서버에 취소를 보낸다.

## 구조 비교

트리의 스키마, 테이블, 뷰 메뉴에 있는 `구조 비교…`가 두 스키마나 두 관계의 다른 곳을 보인다(#174). 검토한 안은 [Task #174 수행계획서](../plans/task_174.md) 3절에 있다.

- **드라이버 `schema_outline`**: 스키마의 관계, 열, 제약, 인덱스, 뷰의 본문을 한꺼번에 읽는다. 조회 수는 테이블 수와 상관없다(SQLite는 테이블마다 읽되 저장된 `CREATE` 글은 한 번만 읽는다). 제약과 인덱스는 이름을 뺀 SQL 글로 담는다. 자기 스키마의 이름은 글에서 뺀다(core `without_home`). PostgreSQL은 `search_path`를 비운 트랜잭션에서 읽어 모든 이름에 스키마가 붙게 한 뒤 뺀다.
- **읽지 못한 것**: 정의를 볼 권한이 없는 것은 `unread`에 이름을 담는다. 뷰는 본문이 `None`이다. 비교는 이것을 같다고 하지 않고 "비교하지 못함"으로 보인다.
- **core `compare`**(순수): 관계와 열은 이름으로 짝짓는다. 똑같은 이름이 먼저이고 남은 것은 대소문자만 다른 것끼리다. 제약과 인덱스는 이름과 정의가 같은 것, 이름이 같은 것, 정의가 같은 것, 같은 열의 외래 키와 기본 키의 차례로 짝짓는다. 이름만 다른 제약과 인덱스는 화면이 처음에 숨긴다. 값은 화면 언어와 상관없는 SQL 표기라 언어를 바꿔도 다시 견주지 않는다.
- **app `compare_view`**: 두 쪽의 구조를 저마다의 트리 연결에 묻고 백그라운드에서 견준다. 구조는 버리고 다른 곳만 남긴다. 연결을 끊어도 결과는 남는다. 비교는 단추를 눌러야 시작한다. 운영 DB의 카탈로그를 읽는 일이라 메뉴를 고른 것만으로 시작하지 않는다.
- **시험**: 드라이버의 `tests/schema_outline.rs`가 실제 서버에서 같은 문장으로 만든 두 스키마가 같은지, 속성을 하나씩 바꾸면 그 줄만 달라지는지 본다. 속성을 더 읽게 하거나 조회문을 고쳤으면 사례를 더하고 꼭 돌린다. 여기 없는 속성은 달라도 같다고 나올 수 있다.

## 세션과 락

연결 메뉴의 `세션과 락`이 서버의 세션, 실행 중인 SQL, 막고 막힌 락을 보이고 다른 세션을 멈춘다(#175). 검토한 안은 [Task #175 수행계획서](../plans/task_175.md) 3절에 있다.

- **드라이버 `activity`**: 세션과 락 대기를 읽는다. 볼 권한이 없으면 실패하지 않고 볼 수 있는 것만 주며, 무엇을 못 보았는지 `hidden`과 `locks`로 알린다. PostgreSQL은 `pg_blocking_pids`가 서버의 락 표를 잠깐 잠그므로 락을 기다리는 세션에만 부른다. MySQL 8.0부터는 `performance_schema`, MariaDB와 MySQL 5.7은 `information_schema`에서 락을 읽는다.
- **드라이버 `stop_session`**: PostgreSQL과 SQL Server는 세션 번호를 다시 쓴다. 번호와 연결한 시각(`SessionKey`)이 모두 맞는 세션만 멈추고, 맞지 않으면 `StopOutcome::Gone`이다. 견주기와 멈추기를 한 번에 보낸다. 나누면 그사이에 번호의 주인이 바뀔 수 있다.
- **할 수 있는 일**(`SessionTools`): 연결이 세션을 끊을 수 있는지, 쿼리만 취소할 수 있는지, 둘 다인지 알린다. ClickHouse는 쉬는 세션이 없고 실행 중인 쿼리만 있어 `Cancel`이다(#185).
- **app `sessions_view`**: 트리 연결에 묻는다. 자동 새로고침은 탭과 창이 보이는 동안에만 하고, 앞의 답이 온 뒤에 다음 시간을 센다. 고른 세션은 `SessionKey`로 따라가므로 순서가 바뀌거나 번호의 주인이 바뀌어도 다른 세션으로 옮겨 가지 않는다. 읽기 전용 연결에서는 보기만 한다.
- **다른 사용자의 SQL**에는 비밀번호가 들어 있을 수 있다. 화면에만 보이고, `ServerSession`의 `Debug`는 SQL을 가린다. 로그나 파일에 남기는 코드를 더하지 않는다.
- **시험**: 드라이버의 `tests/activity.rs`가 공통 본문(`crates/core/tests/common/activity.rs`)으로 실제 서버에서 락 대기를 만들어 누가 누구를 막는지 보고, 멈춘다.

## 서버 상태

연결 메뉴의 `서버 상태`가 세션 수, 초당 트랜잭션이나 쿼리, 입출력을 시간 그래프로 보인다(#176). 검토한 안은 [Task #176 수행계획서](../plans/task_176.md) 3절에 있다.

- **드라이버가 정한다**: `status_graphs`가 그래프의 제목, 단위, 선을 주고 `status_sample`이 선의 순서로 값을 준다. app은 받은 대로 그리므로, 다른 DB에 더하거나 그래프를 바꿀 때 app을 고치지 않는다. 되풀이해 부르므로 가벼운 조회만 한다. 선은 색으로 가려지게 그래프마다 셋까지다.
- **합계와 초당 값**: 서버가 켜진 뒤의 합계(`StatusSource::Total`)는 core의 `status_values`가 두 표본의 차이를 지난 시간으로 나눈다. 합계가 줄었으면(서버가 다시 켜졌다) 그 구간은 비운다. 알 수 없는 값은 0이 아니라 `None`이다.
- **app `server_status_view`**: 탭이 열려 있는 동안 트리 연결로 읽는다. 세션과 락과 달리 다른 탭을 보는 동안에도 읽는다. 쿼리를 실행하고 돌아왔을 때 그사이가 비면 쓸모가 없다. 창을 최소화하면 쉬고, 쉰 앞뒤는 선으로 잇지 않는다. 표본은 최근 10분만 둔다.
- **그래프 `chart`**: GPUI Kit의 꺾은선 차트는 선이 하나이고 가로축이 표본의 순서라, 같은 틀(`Plot`)로 선 여럿과 시간 축을 그린다. 선의 색은 `theme::chart_colors`다. 테마의 차트 색은 모두 파랑이라 쓰지 않는다.
- **시험**: 드라이버의 `tests/server_status.rs`가 실제 서버에서 정해진 만큼 넣고 고치고 지운 뒤 값이 그만큼 느는지 본다. 읽는 변수나 조회를 바꿨으면 꼭 돌린다.

## 유지보수

트리의 스키마, 테이블, 구체화 뷰, 인덱스, 트리거 메뉴에 `유지보수`가 있다(#177). 검토한 안은 [Task #177 수행계획서](../plans/task_177.md) 3절에 있다.

- **드라이버가 정한다**: `maintenance`가 작업(`MaintenanceTool`)의 이름, 설명, 고를 것, SQL을 만드는 함수를 준다. 함수가 `None`을 주는 대상에는 메뉴가 나오지 않는다. 작업을 더하거나 다른 DB에 더할 때 app을 고치지 않는다.
- **core가 아닌 이유**: 이름 바꾸기와 삭제(#172)는 `SqlDialect`만으로 SQL을 만들지만, 유지보수는 서버의 버전에 따라 되는 일이 다르다.
- **app `maintenance_dialog`**: 무슨 일이 일어나는지, 무엇이 막히는지, 실행할 SQL을 보인다. 단추를 눌러야 실행한다. 행을 지우는 작업(`MaintenanceEffect::DeletesRows`)은 위험 색이고, 되돌릴 수 없으면 알린다.
- **실행**: 새 SQL 탭에서 한다. 취소, 결과 행(`CHECK TABLE`), 메시지(`VACUUM VERBOSE`), 실행 기록이 직접 실행할 때와 같다. 창에서 확인했으므로 위험한 SQL인지 다시 묻지 않는다. 트랜잭션이 열려 있으면 시작하지 않는다.
- **시험**: 드라이버의 `tests/maintenance.rs`가 작업과 고를 것의 모든 조합을 실제 서버에서 실행한다(공통 본문은 `crates/core/tests/common/maintenance.rs`). 작업을 더하면 자동으로 들어간다.

## 도구 탭

다이어그램, 구조 비교, 세션과 락, 서버 상태는 편집 탭들의 오른쪽에 있는 도구 탭에 보인다(`main_view/tool_tabs.rs`).

- 종류(`ToolKind`)마다 탭 하나다. 다시 열면 그 탭의 내용이 바뀐다. 파일에 남기지 않는다.
- 보이는 동안 실행, 저장, 커밋 같은 에디터의 동작을 받지 않는다(`with_editor_actions`). 에디터의 동작을 더할 때는 여기에 넣는다. 편집 탭이 앞으로 나오면 물러난다.
- 도구를 더하려면 `ToolKind`와 `ToolView`에 갈래를 더하고, 화면이 탭 이름(`label`), 쓰는 연결(`lives`), 조회 거두기(`withdraw`)를 준다.

## 실행 계획

`Ctrl+Shift+E`가 커서가 있는 문장이나 고른 문장 하나의 예상 계획을 단계별 표로 보인다(#163). `실행` 단추 옆 메뉴의 `실제로 실행해 계획 보기`는 조회 문장을 정말로 실행해 실제 행 수와 시간을 잰다. 검토한 안과 DB마다 보내는 문장은 [Task #163 수행계획서](../plans/task_163.md) 3절에 있다.

- **드라이버**: `Connection::explain`이 계획을 보통 결과처럼 행으로 돌려준다. 취소, 걸린 시간, 오류 위치가 평소 실행과 같다. 오류 위치는 앞에 붙인 `EXPLAIN …`을 뺀 사용자의 SQL에서 센다. SQL Server는 `SET SHOWPLAN_ALL ON`이나 `SET STATISTICS PROFILE ON`을 켠 것을 기억하고, 다음에 무엇을 보내든 먼저 끈다. PostgreSQL은 열린 트랜잭션에서 계획을 묻다 난 오류를 저장점으로 되돌린다.
- **core `plan`**(순수): `plan_gap`이 물을 수 없는 까닭(문장이 여럿, 이미 `EXPLAIN`, 계획이 없는 문장, 쓰기 문장을 실제로 실행, SQLite의 실제 실행)을 정한다. `QueryPlan::read`가 행을 단계로 읽는다. 모르는 단계와 값은 서버의 이름 그대로 남기고, 읽지 못하는 모양이면 `None`이다. 단계는 10,000개까지다.
- **비중**은 단계 자신이 쓴 몫이다. 단계의 합계에서 아래 단계의 합계를 뺀다. 시간이 있으면 시간, 없으면 비용으로 센다(SQL Server는 실제로 실행해도 시간을 주지 않는다). 무엇으로 셌는지 탭 안내에 보인다.
- **세션**: `SessionHandle::explain`이 `Command::Execute`에 방식을 실어 보낸다. 예상 계획을 묻는 중인 문장은 취소하거나 닫을 때 읽기로 본다(`ESTIMATE_AS_READ`). 서버가 실행하지 않아 쓰기 문장의 계획도 취소해서 잃을 것이 없다.
- **app `main_view/plan.rs`**: 물을 수 없으면 보내지 않고 알린다. 나머지는 `request_run`을 거친다(`RunOrigin::Plan`). 예상 계획은 위험한 SQL 확인을 하지 않는다. 읽기 전용을 푸는 문장은 예상 계획도 막는다. 계획을 짜며 함수를 부르는 서버가 있다. 실행 기록에는 남기지 않는다.
- **app `result_panel/plan.rs`, `plan_view.rs`**: 결과를 끝까지 받아 백그라운드에서 읽고 `실행 계획` 탭에 표로 보인다. 처음에는 비중이 가장 큰 단계를 고르고, 고른 단계의 조건과 나머지 값은 표 오른쪽에 보인다. 서버가 주지 않은 값의 열은 두지 않는다. 받은 결과는 `원본 계획` 탭에 그대로 있어 복사하고 내보낼 수 있다. 읽지 못하면 계획 탭 없이 원본만 보이고 알린다.
- 계획은 보던 결과를 바꾼다. 남기려면 결과를 고정한다.

## 자동완성

#25에서 정했고 #65에서 다듬고 #84에서 함수·타입 후보와 설정을 더했다. 동작은 DBeaver 기본값을 따르고, 정한 이유와 검토한 안은 [Task #25 수행계획서](../plans/task_25.md) 3~4절, [Task #84 수행계획서](../plans/task_84.md) 3절에 있다. 메뉴는 GPUI Kit 에디터의 자동완성 메뉴다. 우리는 후보만 만든다.

**구성**
- **core `complete`**(순수): 커서 자리의 맥락(`completion_site`), 쿼리 블록과 보이는 관계(`scope`, #65), 커서 문장 찾기(`StatementIndex`, #65), 키워드 목록(`completion_keywords`, PostgreSQL 13~18 `pg_get_keywords()` 전부의 합집합), 내장 함수·타입 목록(`builtin_functions`, `builtin_types`, #84), 별칭(`suggest_alias`), 키워드 대소문자(`KeywordCase`, #65, 설정 모드 `KeywordCaseMode`, #84), 거르기·정렬 규칙(`match_rank`, `rank_candidates`, `is_exact_match`).
- **app `completion_items.rs`**(순수): 맥락, 트리 저장소, 자동완성 설정(`CompletionSettings`, #84)으로 후보(`CompletionItem`)를 만든다. 아직 불러오지 않은 트리 자리는 `missing`으로 알린다.
- **app `completion.rs`**: GPUI Kit `CompletionProvider`. 연결의 트리 모델을 들고, 없는 이름을 요청하고, 불러오기가 끝나면 메뉴를 다시 채운다. 설정은 부를 때마다 앱 설정(`AppSettings`, 아래 [앱 설정](#앱-설정))에서 읽는다.
- **app `sql_editor.rs`**: 공급자를 달고, Ctrl+Space·Tab 동작, 한글 조합과 Ctrl+Enter에서 메뉴 닫기, 연결의 트리 모델 지켜보기.

**맥락**: 커서 앞의 마지막 `;`와 뒤의 첫 `;` 사이를 커서의 문장으로 본다. T-SQL은 `;`를 대개 쓰지 않아 문장을 시작하는 예약어에서도 가른다(#77, `tsql::statement_starts`). 실행할 문장을 고르는 규칙과 달리 빈 줄이 없어도, 블록과 프로시저 본문 안에서도 가른다. `WITH x AS (…)`와 본문, `INSERT … SELECT`는 한 문장이다. 커서가 닿은 낱말은 아직 치는 중이라 예약어와 글자가 같아도 가르지 않는다(`WHERE use` 다음은 `user_id`일 수 있다). 문자열·주석·따옴표 식별자 안과 숫자를 치는 중이면 후보가 없다. PostgreSQL 블록 주석은 중첩되어, 안쪽만 닫힌 주석 끝(`/* a /* b */`)은 아직 주석 안이다(#65).
- **관계 자리**(`FROM`, `JOIN`, `FROM` 목록의 쉼표 뒤에는 별칭을 붙인다(설정에서 끌 수 있다, #84). `UPDATE`, `INTO`, `TABLE` 뒤에는 붙이지 않는다): 스키마 이름(`스키마.`로 넣는다)과 `search_path` 스키마의 관계. 앞 스키마의 같은 이름이 가리는 관계는 뺀다.
  - `FROM`은 같은 괄호 깊이에 쿼리(`SELECT`, `DELETE`, 문장 `UPDATE`)가 있을 때만 관계 자리다. 그래서 함수 괄호 안(`extract(year FROM`, `trim(… FROM`, `substring(s FROM`)은 아니다. `IS [NOT] DISTINCT FROM`도 아니다(#65).
  - `FOR [NO KEY] UPDATE`, `DO UPDATE`, `ON UPDATE`, MERGE `THEN UPDATE`, 트리거 `BEFORE`·`AFTER`·`OR UPDATE`, `GRANT UPDATE`의 `UPDATE`는 관계 자리가 아니다. `SELECT DISTINCT FROM`(목록을 나중에 채움)은 관계 자리다. 관계 자리가 아닌 `FROM`·`UPDATE`와 `DISTINCT ON`의 `ON`은 절을 바꾸지 않는다(그 뒤 쉼표를 `FROM` 목록으로 읽지 않는다, #65).
- **`이름.` 뒤**: 문장의 별칭 → 문장의 관계 이름 → 스키마 → `스키마.관계` 순서로 찾아, 관계의 열이나 스키마의 관계를 낸다.
- **`SELECT`·`RETURNING` 목록의 `*`·`[스키마.]이름.*` 바로 뒤**(#65, `DISTINCT ON (…)` 뒤 포함): Ctrl+Space로 "열 N개로 펼치기" 후보 하나를 낸다(아래 보이고 넣기).
- **타입 자리**(#84, `Place::Type(TypeSlot)`): 값을 바꾸는 자리(`Conversion`: `::` 바로 뒤(PostgreSQL), `CAST(… AS` 뒤, `ALTER [COLUMN] 이름 [SET DATA] TYPE` 뒤)와 열 정의(`Column`: `CREATE [낱말…] TABLE [IF NOT EXISTS] [스키마.]이름 (` 요소의 첫 낱말 뒤, `ALTER TABLE … ADD [COLUMN] [IF NOT EXISTS] 이름` 뒤). 그 자리에서 서버가 받는 내장 타입만 낸다. SQLite 열 정의는 타입을 빼도 되어 열 제약 키워드도 낸다(`type_may_be_omitted`).
  - 열 정의가 아닌 요소: 테이블 제약 낱말(`PRIMARY`, `UNIQUE`, `CONSTRAINT`, `FOREIGN`, `CHECK`)과 방언마다의 낱말(PostgreSQL `EXCLUDE`·`LIKE`, MySQL·MariaDB `INDEX`·`KEY`·`FULLTEXT`·`SPATIAL`·`LIKE`·`PERIOD`·`PARTITION`·`SYSTEM`)로 시작하는 요소. PostgreSQL·SQLite에서 `key`·`index`는 열 이름이다.
  - 괄호 없는 `CREATE TABLE … AS`, `CREATE INDEX … ON t (`, `REFERENCES t (`, 열을 고치는 `ALTER [COLUMN] 이름 ADD`(`ADD GENERATED`)는 타입 자리가 아니다. 함수 인자·반환 타입과 변수 선언은 보지 않는다(T-SQL은 아래).
- **T-SQL에서 더 알아보는 자리**(#77): 타입은 `CONVERT(`, `TRY_CAST`·`PARSE`의 `AS` 뒤, `DECLARE @a`와 프로시저·함수의 매개변수, `ALTER COLUMN 이름`, `TABLE (` 안이다. `*`는 `TOP (…)` 뒤도 편다. 관계는 `MERGE [INTO] t USING s`, `INTO`·`FROM` 없는 `INSERT t`·`DELETE t`, `APPLY (…) 별칭`(바깥을 본다)도 읽는다. 앞의 `TOP (…)`(`DELETE TOP (10) t`)과 별칭 앞의 힌트(`MERGE t WITH (HOLDLOCK) AS x`)는 건너뛰고, `DB.스키마.이름`은 뒤의 둘로 본다. `UPDATE x … FROM t x`의 첫 `x`는 별칭이라 관계로 세지 않는다. `@변수`와 `#임시`를 치는 동안에는 첫 글자까지 친 단어로 보아 비슷한 이름의 테이블을 내지 않는다.
- **그 밖**: 키워드, 보이는 관계의 열, 보이는 별칭과 관계 이름, 내장 함수와 `search_path` 스키마의 사용자 함수(#84). 같은 이름의 열이 관계 여럿에 있으면 그 열은 `별칭.열`로 넣는다. 같은 관계를 별칭 없이 다시 쓰면(바깥 쿼리와 서브쿼리의 `FROM t`) 열은 한 번만 낸다. `스키마.` 뒤에는 그 스키마의 관계와 사용자 함수를 낸다. 관계 자리, 별칭 자리, `별칭.` 뒤에는 함수를 내지 않는다.
- **보이는 관계**(#65, `scope`): 괄호로 쿼리 블록을 나눈다. `SELECT`·`WITH`·`VALUES`·`INSERT`·`UPDATE`·`DELETE`로 시작하는 괄호가 블록이고, 함수 인자·조인 묶음·열 목록 괄호는 감싼 블록에 든다. `UNION`·`INTERSECT`·`EXCEPT`는 같은 깊이에서 새 블록을 연다.
  - 커서 블록과, 그 블록이 바깥을 보면 바깥 블록의 관계가 보인다(가까운 블록부터). 식 안의 서브쿼리(`IN (…)`, `EXISTS (…)`)와 `LATERAL (…)`은 바깥을 보고, CTE 본문과 파생 테이블은 보지 않는다. 안쪽 서브쿼리와 다른 `UNION` 가지의 관계는 보이지 않는다.
  - CTE(`WITH 이름 [(열…)] AS (…)`)와 파생 테이블(`FROM (…) 별칭 [(열…)]`)은 트리에서 찾지 않는 관계다. 같은 이름의 테이블을 가린다. 열은 열 목록이 있으면 그것이고, 아니면 첫 `SELECT` 목록의 항목마다 `AS` 별칭, 별칭, 열 참조의 마지막 이름이다. 서버가 내는 순서로 들고, `*`·`t.*`는 그 자리에 그 관계의 트리 열이 온다. 설명은 "CTE"·"서브쿼리"다.
  - 별칭 없는 식(`count(*)`), 연산자나 예약어 뒤의 이름(`a + b`, `a AND b`, `COLLATE "C"`), 읽지 못한 `*`가 있으면 "모르는 열이 있다"(`Completeness::Partial`)로 둔다. 아는 열은 후보로 내지만 `*` 펼치기에는 쓰지 않는다.
  - 관계에는 역할(`RelationRole`)이 있다. `INSERT INTO`, `SELECT … INTO`, `CREATE TABLE … AS`의 관계는 쓰는 대상이다.
  - 같은 `SELECT` 목록의 `*` 펼치기는 블록마다 한 번만 계산한다. 중첩된 파생 테이블이 거듭 다시 계산하지 않는다.
- 이름은 서버가 읽는 이름으로 바꿔 트리 노드와 비교한다(따옴표 없는 이름은 소문자). 맥락은 문법을 다 알지 못하는 근사다.

**보이고 넣기**
- 포함 일치(ASCII 대소문자 무시)로 거른다.
- 정렬은 앞글자 일치 → 이름이 키워드보다 앞 → 글자 순서다. 메뉴는 500행까지다.
- 넣을 글자는 `quote_identifier`를 거친다. 뒤에 공백을 붙이되, 커서 바로 뒤가 공백·`)`·`,`·`;`·`.`·`(`·단어 글자(단어 중간)이면 붙이지 않는다(#65). 공백 붙이기는 설정에서 끌 수 있다(#84).
- **키워드 대소문자**(#65): 친 단어에 대문자가 있으면 대문자다. 아니면 커서 앞의 가장 가까운 절·연산자 키워드(`SELECT`, `FROM`, `AND`, `ORDER` 등)를 따른다. 리터럴·타입·함수 키워드(`true`, `null`, `int`, `cast`)와 `name` 같은 비예약 키워드는 보지 않는다. 그런 키워드가 없으면(문장 맨 앞) 친 단어가 소문자일 때 소문자다. 기본은 대문자다. 설정에서 대문자·소문자로 고정할 수 있다(#84). 내장 함수·타입 이름도 이 규칙을 따른다.
- **함수·타입**(#84)
  - 내장 함수·타입은 DB마다 고른 고정 목록이다(PostgreSQL 함수 198개·타입 52개, MySQL·MariaDB 함수 162개·열 타입 35개·`CAST` 타입 11개, SQLite 75개·11개, SQL Server 191개·30개). 서버 카탈로그를 읽지 않는다. PostgreSQL은 내부 함수까지 3,000개가 넘어 메뉴가 흐려지고, MySQL에는 내장 함수 목록 테이블이 없다. 새 버전의 함수는 손으로 더한다.
  - 타입은 자리마다 다르다. PostgreSQL `SERIAL`·`BIGSERIAL`·`SMALLSERIAL`은 열 정의에만 낸다(`::`·`CAST`는 받지 않는다). MySQL·MariaDB `CAST`는 몇 가지 타입(`SIGNED`, `CHAR`, `DECIMAL` 등)만 받고, `SIGNED`·`UNSIGNED`는 열 타입이 아니다.
  - 목록의 이름이 그 자리에서 서버에 있는지는 드라이버 통합 테스트가 확인한다. PostgreSQL은 `pg_proc`, 임시 테이블 열, `NULL::타입`이고 13에서도 한 번 확인했다. MySQL·MariaDB 네 서버는 `SELECT 이름()`의 에러 번호(없으면 1305), 임시 테이블 열, `CAST(1 AS 타입)`이다. SQLite는 `pragma_function_list`다. SQL Server는 2017부터 있는 이름만 두고 네 버전에서 `SELECT 이름()`의 에러(없으면 195), 임시 테이블 열, `CAST`·`TRY_CONVERT`·`DECLARE`로 본다.
  - 내장 함수·타입은 키워드와 같은 묶음이라 이름 뒤에 줄 서고, 키워드로도 쓰는 같은 이름이면(`LEFT`, `REPLACE`) 키워드가 앞이다. 함수로만 쓰는 키워드(PostgreSQL `COALESCE`·`EXTRACT`, MySQL 창 함수 이름 등, `is_function_keyword`)는 함수를 내는 자리에서 함수 후보 하나로 둔다. 그래서 Ctrl+Space가 바로 `COALESCE(`를 넣는다. 설명은 `함수`·`집계 함수`·`창 함수`·`타입`이다.
  - 사용자 함수는 트리의 `함수` 폴더(#68)에서 프로시저가 아닌 것을 낸다. 폴더를 아직 불러오지 않았으면 관계처럼 `missing`으로 원한다. 겹쳐 정의한 같은 이름은 한 후보로 모은다(스키마가 달라도. 서버가 모든 `search_path` 스키마에서 인자로 골라 부른다). 설명은 인자 표기(`(integer)`, 겹치면 `(integer) 외 1개`)다. SQLite에는 함수 폴더가 없다.
  - 함수는 `이름(`으로 넣는다(사용자 함수는 `quote_identifier`). 커서 바로 뒤가 `(`이거나 단어 중간이면 괄호를 붙이지 않는다. 괄호를 닫는 것은 사용자 몫이다. 타입은 이름과 공백 규칙대로 넣는다. 여러 낱말 타입(`TIMESTAMP WITH TIME ZONE`, `DOUBLE PRECISION`)도 한 후보다.
- **`*` 펼치기**(#65): Ctrl+Space에서만 낸다. 넣으면 `*`나 `이름.*`를 열 목록으로 바꾼다. 관계가 여럿이면 `별칭.열`, `이름.*`면 쓴 그대로의 `이름.`을 붙인다.
  - 한정자 없는 `*`는 커서 블록의 읽는 관계만 펼친다. 쓰는 대상(`INSERT INTO t`)은 넣지 않는다.
  - 열을 아직 불러오지 않았으면 기다렸다 채운다.
  - 서버의 `*`와 같은 목록을 만들 수 없으면 틀린 목록을 넣지 않게 내지 않는다. 트리에서 찾지 못한 관계, 모르는 열이 있는 CTE·파생 테이블, 읽지 못한 `FROM` 항목(함수, 별칭 없는 서브쿼리), `NATURAL`·`USING` 조인이 그런 경우다.
- 넣을 범위는 `text_edit`로 준다.

**띄우기**
- 영문 글자·숫자·`_`·`.`을 하나 칠 때 자동으로 띄운다. 한글로는 띄우지 않는다(한국어 IME가 조합을 확정하며 넘기는 Enter가 후보를 넣지 않게). 설정에서 끄면(#84) Ctrl+Space만 메뉴를 연다. 그렇게 연 메뉴는 치는 대로 다시 거른다. GPUI Kit은 편집마다 메뉴를 닫고 요청한 메뉴 작업도 버린 뒤 띄울지 묻는다. 그래서 공급자가 편집 앞의 메뉴가 열려 있었는지를 기억하고, 글자로 요청한 메뉴가 열리기 전에 친 다음 글자도 열린 것으로 본다.
- Ctrl+Space(모든 OS)로 띄운다. 이미 있는 후보가 하나이고 기다리는 자리가 없으면 바로 넣는다(설정에서 끄면 메뉴를 보인다, #84).
- 자동으로 띄웠는데 친 단어가 후보와 똑같으면 띄우지 않는다. 그래서 `FROM`을 다 치고 누른 Enter는 줄을 바꾼다.
- `FROM`·`JOIN` 관계 이름 바로 뒤와 그 뒤의 `AS` 뒤(별칭 자리)에서는 저절로 띄우지 않는다. 별칭을 치고 누른 Enter가 후보를 넣지 않게 하려는 것이다(`FROM users u` + Enter → `users users`, 최종 검토에서 찾아 작업지시자가 정했다). `SELECT`·`RETURNING` 목록의 `AS` 뒤(열 별칭 자리)도 같다(#65). `CAST(… AS 타입)`은 아니다. Ctrl+Space로는 띄운다.
- Enter·Tab은 넣고, Esc는 닫는다. 메뉴가 열린 채 Ctrl+Enter를 누르면 닫고 실행한다. 한글 조합이 시작되면 닫는다.

**이름 불러오기**
- 트리 저장소를 화면과 상관없이 읽는다. 없는 자리는 같은 `request`로 원한다(관심은 자동완성 몫으로 센다).
- 메뉴는 기다리지 않는다. 지금 있는 후보로 보이고, 기다리던 자리가 오면 글과 커서가 그대로일 때 다시 채운다(`present_completion_items`, 선택이 첫 행으로 돌아간다). 끝난 자리가 모두 실패면 새 이름이 없어 다시 채우지 않는다(#65).
- 새 요청이 오면 앞 요청의 관심을 거둔다. 아무도 원하지 않게 된 조회는 트리 작업이 거둔다.
- 닫혀 있던 메뉴는 요청한 지 1초 안에 이름이 왔을 때만 연다. 늦게 뜬 메뉴가 줄을 바꾸려던 Enter를 가로채지 않게 하려는 것이다. 이미 열린 메뉴는 늦어도 채운다.
- 실패한 자리는 다시 요청하지 않는다. 다시 시도는 트리의 실패 행으로 한다.
- 연결이 없거나 트리 연결을 열지 못했거나 끊겼으면 키워드만 낸다(`이름.` 뒤에는 후보가 없다).

**SQL 템플릿**(#178): 짧은 이름을 치고 고르면 SQL 조각이 들어가고 Tab으로 채운다. 검토한 안은 [Task #178 수행계획서](../plans/task_178.md) 3절에 있다.
- **core `snippet`**(순수): 템플릿(`Snippet`), 채울 자리(`${이름}`, 끝은 `${cursor}`)를 펼친 글과 자리(`expand_snippet`), 이름 규칙, 기본 템플릿(`builtin_snippets`). 기본 이름은 어느 DB에서도 키워드의 앞부분이 아니어야 한다(시험이 본다).
- **후보**: 식이나 키워드를 치는 자리에서만, 이름이 친 글자로 시작할 때만 낸다. 다 친 이름은 맨 앞이다. 위의 "친 단어가 후보와 똑같으면 띄우지 않는다"에서 템플릿은 빼고 센다.
- **넣은 것 알아보기**: GPUI Kit은 후보를 넣고 알려 주지 않는다. `completion.rs`가 마지막 후보의 템플릿을 들고 있다가, 바뀐 글이 그 템플릿을 넣은 모습과 똑같으면 첫 자리를 고른다.
- **app `snippet_fill.rs`**(순수): 자리를 따라간다. 글이 바뀔 때마다 지금 자리의 앞뒤가 그대로인지 보고 아니면 그만둔다. 이름이 같은 자리는 첫 자리를 떠날 때 함께 바꾼다. Tab은 메뉴, 템플릿, 들여쓰기 차례로 쓴다.

**기본 스키마**: 트리 연결이 열리면 `search_path`(`Connection::search_path`)를 스키마 목록보다 먼저 읽고, 새로고침에서 다시 읽는다. 트리 연결의 설정이라 에디터 연결에서 `SET search_path`로 바꾼 것은 보이지 않는다.

**macOS**: Ctrl+Space는 macOS의 입력 소스 전환 기본 단축키와 겹친다. 이번에는 macOS를 확인하지 않았다.

**성능**: 키마다 UI 스레드에서 후보를 만든다. 관계 1만 개가 모두 맞는 경우 release에서 중앙값 1.4 ms였다(헤드리스 측정 `ten_thousand_relations_suggest_time`, #65 범위 판정 뒤에도 같다).
- **커서 문장만 나누기**(#65, `StatementIndex`): 커서의 문장을 찾으려면 문자열·주석 안의 `;`를 가려야 해서 처음부터 낱말을 나눠야 한다. 문장 시작 자리(`;` 바로 뒤, T-SQL은 문장을 시작하는 예약어도)를 64 KiB마다 검사점으로 기억해 두고, 커서 앞의 가장 가까운 검사점부터 커서 문장 끝까지만 나눈다. 검사점은 그 자리가 문장의 시작인지 정하느라 본 글의 끝도 든다. 거기까지 그대로일 때만 남긴다(#77).
  - 에디터는 지난 글(`Rope`)과 검사점을 든다. 키마다 지난 글과 같은 앞부분(`same_prefix`, 같은 조각은 주소로 넘어간다) 안의 검사점만 남긴다.
  - 1 MB·10 MB 스크립트의 맨 끝 문장에서 키 한 번은 중앙값 1.3 ms 안팎으로 글 크기와 상관없다. 고치기 전은 1 MB 9 ms, 10 MB 89 ms였다(`big_script_suggest_time`). 파일을 연 뒤나 맨 앞을 고친 뒤 처음 한 번은 글을 끝까지 나눈다.

## 정의로 이동

#167에서 정했다. 정한 이유와 검토한 안은 [Task #167 수행계획서](../plans/task_167.md) 3절에 있다. 에디터의 이름에서 F4, Ctrl+클릭, 오른쪽 단추 메뉴의 `정의로 이동`으로 테이블·뷰는 객체 패널의 `열` 탭을, 함수·프로시저는 `DDL` 탭을 연다.

- **core `complete/name.rs`**(순수): `name_at(sql, cursor, dialect)`이 커서가 닿은 이름과 그 이름이 가리키는 것(`NameTarget`)을 준다. 별칭, `별칭.열`, 따옴표 이름, `WITH`와 파생 테이블의 이름은 자동완성의 `scope`로 푼다. 뒤에 `(`가 오면 함수를, 아니면 테이블을 먼저 찾는다(`ExpectedObject`). 문장은 `StatementIndex`를 함께 써서 커서의 것만 나눈다.
- **app `definition.rs`**(순수): `find_definition`이 트리에서 노드를 찾는다. 테이블은 `search_path`에서 처음 찾은 것이고 함수는 모든 `search_path` 스키마에서 모은다. 틀린 것을 여는 것이 찾지 못한 것보다 나쁘므로, 앞 스키마의 목록을 다 보기 전에는 뒤 스키마의 것을 답하지 않는다.
- **app `main_view/definition.rs`**: 모르는 목록은 자동완성처럼 `request`로 원하고 트리가 바뀌면 다시 찾는다. 기다리는 이름은 하나다. 그새 다른 탭으로 갔으면 열지 않는다. 실패한 목록은 누를 때마다 한 번 다시 읽는다. 찾지 못하면 이유를 알린다.
- 같은 이름의 함수가 여럿이면 고르는 목록(`pick_list.rs`)을 띄운다. 연결된 행 열기(#158)와 같은 목록이다.
- 트리는 연결한 DB의 것이다(`LiveConnection::catalog_database`). SQL에 쓴 DB나 `USE`로 바꾼 지금 DB가 그와 다르면 열지 않고 알린다.
- Ctrl을 누르고 가리키면 밑줄이 생긴다(GPUI Kit `DefinitionProvider`, `DefinitionLinks`). 트리에 있거나 아직 불러오지 않아 모르는 이름만이고, 가리키는 것만으로는 불러오지 않는다.
- 에디터의 F4와 결과 표의 F4(연결된 행 열기)는 키 문맥으로 갈린다.

**한계**
- 테이블 없이 열 이름만 쓴 자리, 시퀀스·인덱스·트리거, 트리에 없는 시스템 스키마(`pg_catalog`)는 찾지 않는다.
- 에디터에서 `SET search_path`를 바꿔도 트리 연결의 `search_path`로 찾는다. 자동완성도 같다. 연 패널에 스키마가 보인다.
- 문장 하나가 몇 MB면 이름을 읽는 데 수십 ms가 든다(2.4 MB `INSERT`에서 44 ms). 문장이 작으면 10 MB 스크립트에서도 처음 한 번만 0.2초, 그 뒤는 2 ms 안팎이다.

## 서버에서 찾기

#168에서 정했다. 정한 이유와 검토한 안은 [Task #168 수행계획서](../plans/task_168.md) 3절에 있다. `Ctrl+P`나 연결 메뉴로 여는 창 하나에 `이름`과 `데이터` 탭이 있다. 둘 다 트리 연결로 묻고(`Inquiry`), Enter를 눌러야 묻고, 창을 닫으면 취소한다. 마지막 창의 본문(`MainView::server_search`)을 남겨 같은 연결에서 다시 열면 앞의 결과가 보인다.

**이름**(`core/src/find_name.rs`, `app/src/server_search/names.rs`)

- `Connection::find_names(NameQuery)`가 이름에 그 글이 든 테이블, 뷰, 열, 함수, 프로시저를 준다. 기본 구현이 없어 드라이버가 빠뜨리지 못한다. 범위는 트리와 같고(시스템 스키마와 파티션은 뺀다), 대소문자를 가리지 않고, `%`와 `_`는 글자 그대로다.
- 순서는 `rank_names`가 정한다: 정확히 같은 이름, 앞이 같은 이름, 가운데 든 이름. 드라이버는 같은 순서로 상한까지만 가져온다. 화면은 500개까지 보이고 하나 더 물어 더 있는지 안다.
- MySQL은 이름 칸마다 정렬 규칙이 달라 `utf8mb4_general_ci`로 바꿔 견준다. SQLite는 앱 안에서 스키마를 읽으며 견준다.

**데이터**(`core/src/find_value.rs`, `app/src/server_search/data.rs`, `run.rs`)

- 스키마 하나에서 고른 테이블을 하나씩 차례로 찾는다(`LoadTarget::Value`). 테이블마다 글을 둘 보낸다. `SELECT * … WHERE 1 = 0`으로 열을 알아내고, 맞는 행을 100개까지 모아 열마다 몇 행이 맞았는지 세는 글로 한 행을 받는다. 값은 앱으로 오지 않는다.
- 조건은 서버에서 거르는 필터(#159)와 같은 함수(`sql_check/server_view.rs`의 `condition_on`)로 쓴다. 글자로 바꿀 수 있는 열은 `포함`, 숫자 열은 입력이 숫자일 때 `=`다. 날짜, 시각, 참·거짓, 바이너리와 MySQL의 도형은 보지 않는다. SQLite는 날짜와 `DECIMAL`을 글자로 저장하므로 글자 열로 본다.
- 행을 여는 문장은 맞은 열만 건다. 100행에서 멈췄으면 찾아본 열을 모두 건다.
- 테이블 하나가 30초를 넘기면 취소하고 다음으로 간다. 하나만 골랐으면 끝까지 기다린다. 실패한 테이블은 이유를 보이고 다음으로 간다. 트리 연결을 잃으면 멈춘다.

**한계**
- 데이터는 여러 스키마를 한 번에 찾지 않는다. 테이블을 처음부터 끝까지 읽으므로 큰 테이블에서는 오래 걸린다(걸린 시간은 [최종 보고서](../report/task_168_report.md) 3절).
- 인덱스, 제약, 트리거, 시퀀스의 이름은 찾지 않는다.

## 연결 저장

#18에서 정했다. 정한 이유와 검토한 안은 [Task #18 수행계획서](../plans/task_18.md) 3절과 4절에 있다.

**나누는 곳**

| 곳 | 맡는 것 |
|---|---|
| `dadb-config` | 연결 프로필 타입, 입력값 검증(`build_profile`), 키체인에 할 일 정하기(`secret_change`), 파일 읽기·쓰기, 키체인 읽기·쓰기·지우기, DBeaver 파일 읽기와 바꾸기(#74). 막히는 호출을 그대로 내놓는다 |
| app `ConnectionStore` | 연결 목록과 폴더(메모리, `ConnectionList`), 상태(`Loading`, `Ready`, `Unreadable`). 파일·키체인 일은 `dadb-io` 스레드에 보낸다 |
| app `ConnectionPanel`, `connection_dialog`, `import_dialog` | 목록, 새 연결·편집·삭제, 비밀번호 묻기, DBeaver 가져오기(#74). 입력값 검증은 편집 대화상자에서만 한다. 대화상자는 DB 칸(새 연결은 고르고, 편집은 보이기만 한다)과 드라이버 모양대로의 칸을 그린다(#27, 아래) |

**파일**: OS 설정 폴더 아래 `DA-DB/connections.toml`(Windows `%APPDATA%\DA-DB\connections.toml`). 환경변수 `DADB_CONFIG_DIR`가 있으면 그 폴더를 쓴다(측정·확인 스크립트가 쓴다). OS 설정 폴더는 `main`의 처음에 `dadb-config-dir` 스레드에서 찾고 창을 열 때 받는다(Windows 셸 API의 첫 호출이 3~5 ms라 UI 스레드에서 부르지 않는다, #72 18-20). 스레드를 띄우지 못하면 그 자리에서 찾는다.

```toml
# DA-DB 연결 목록. 비밀번호는 이 파일에 없고 OS 키체인에 있다.
version = 7

[[folders]]                  # 연결 폴더(#73). 연결 표보다 앞에 쓴다
id = "1765000000000000000"   # 바뀌지 않는 id(만든 시각의 나노초)
name = "운영"

[[folders]]
id = "1765000000000000001"
name = "서울"
parent = "1765000000000000000"  # 위 폴더. 없으면 맨 위

[[connections]]
id = "1764000000000000000"   # 바뀌지 않는 id(만든 시각의 나노초). 키체인 항목 이름에 쓴다
name = "로컬 PG"
driver = "postgres"          # Driver::id. 연결할 때 이 id로 드라이버를 찾는다
host = "localhost"
port = 5432
user = "postgres"
database = "postgres"
password = "keychain"        # 또는 "ask"(연결할 때 묻기). 비밀번호 자체는 없다
tls = "verify-full"          # disable, prefer, require, verify-ca, verify-full(#19)
tls_ca_file = 'C:\certs\ca.pem'  # 검증 모드에서만. verify-ca는 반드시, verify-full은 빼도 된다. 절대 경로나 ~(#72)
access = "read-only"         # read-write, read-only(#20)
tag = "production"           # none, production(#20)
commit = "manual"            # auto, manual(#63)
folder = "1765000000000000001"  # 든 폴더(#73). 없으면 맨 위

[connections.ssh]              # SSH 터널(#29). 있으면 터널로 연결하고 host, port는 SSH 서버에서 본 주소다
host = "bastion.example.com"
port = 22
user = "dev"
auth = "key"                   # password, key, agent(#183)
key_file = '~/.ssh/id_ed25519' # auth = "key"에서만, 그때는 반드시. 절대 경로나 ~(#72)
secret = "keychain"            # SSH 비밀번호나 키 암호를 두는 곳: keychain, ask. auth = "agent"에는 쓰지 않는다

[[connections.ssh.jumps]]      # SSH 서버에 닿기 전에 거칠 점프 서버(#183). 적힌 순서대로 거친다
slot = 1                       # 바뀌지 않는 번호(1~5). 키체인 항목 이름에 쓴다
host = "jump.example.com"
port = 22
user = "ops"
auth = "agent"

[connections.proxy]            # SOCKS5 프록시(#184). 있으면 프록시로 연결한다. ssh도 있으면 SSH 서버까지 가는 길에 쓴다
host = "proxy.example.com"
port = 1080
user = "socks"                 # 로그인하지 않으면 user와 secret을 모두 쓰지 않는다
secret = "keychain"            # 프록시 비밀번호를 두는 곳: keychain, ask

[[connections]]                # 파일 DB 항목(#27). 네트워크 칸 없이 path만 둔다
id = "1764000000000000001"
name = "로컬 파일"
driver = "sqlite"
path = 'C:\data\app.db'
access = "read-write"
tag = "none"
commit = "auto"
```

- **형식 2**(#19): `tls`는 반드시 있어야 한다(빠진 칸을 기본값으로 채우면 손으로 고친 파일이 조용히 평문이 된다). `tls_ca_file`은 검증 모드에서만 받는다(libpq는 `require`에 루트 인증서가 있으면 CA를 검증하는데, 이 앱에서 그 조합을 받으면 사용자는 검증된다고 믿지만 실제로는 검증하지 않는다). 형식 1 파일은 연결마다 `tls = "disable"`을 넣어 읽고 다음 저장 때 형식 2로 쓴다. 형식을 올리면서 연결 동작이 바뀌지 않게 하려는 것이다.
- **형식 3**(#20): `access`와 `tag`는 반드시 있어야 한다. 빠진 칸을 기본값으로 채우면 손으로 고친 파일이 조용히 쓰기 가능이 된다. 형식 2 파일은 연결마다 `access = "read-write"`, `tag = "none"`을 넣어 읽고(형식 1은 1 → 2 → 3), 다음 저장 때 형식 3으로 쓴다. 형식 2에 이 칸이 이미 있으면 읽지 않는다.
- **형식 4**(#27): 항목은 네트워크 항목(`host`, `port`, `user`, `database`, `password`, `tls`, `tls_ca_file`)이거나 파일 항목(`path`)이다. 둘을 섞은 항목과 네트워크 칸이 빠진 네트워크 항목은 읽지 않는다. 형식 3 파일은 모든 항목을 네트워크 항목으로 읽고 다음 저장 때 형식 4로 쓴다. 연결 행의 대상은 네트워크면 `사용자@호스트:포트/DB`(DB가 비면 `/DB`를 붙이지 않는다), 파일이면 경로다.
- **형식 5**(#29): 네트워크 항목에 `ssh` 표를 둘 수 있다. 파일 항목, 소켓 경로(`host = "/…"`)와 함께 쓴 항목, 형식 4 이하에 있는 `ssh`는 읽지 않는다. 터널을 무시하고 바로 연결하는 일을 막으려는 것이다. 형식 4 파일은 모두 터널 없이 읽고 다음 저장 때 형식 5로 쓴다.
- **형식 6**(#63): `commit`(커밋 방식)은 반드시 있어야 한다. 형식 5 이하 파일은 연결마다 `commit = "auto"`를 넣어 읽고(지금까지의 동작) 다음 저장 때 형식 6으로 쓴다.
- **형식 7**(#73): 폴더 표 배열 `[[folders]]`(`id`, `name`, `parent`)와 연결의 `folder` 칸. 폴더가 없으면 `[[folders]]`를 쓰지 않는다. 형식 6 이하 파일은 모두 맨 위로 읽고 다음 저장 때 형식 7로 쓴다. 형식 6 이하에 폴더 표나 `folder` 칸이 있으면 읽지 않는다. 겹치는 폴더 id, 없는 위 폴더, 위 폴더를 따라가도 맨 위에 닿지 않는 폴더(순환), 없는 폴더를 가리키는 연결도 읽지 않는다(글은 몇 번째 폴더·연결인지만 담는다). 이름이 겹치는 폴더는 읽는다(손으로 고친 파일을 버리지 않는다. 겹침은 화면에서 만들 때만 막는다).
- **형식 8**(#181): 네트워크 항목에 `login = "windows"`를 둘 수 있다. 이때 `user`와 `password`는 쓰지 않고, 있으면 읽지 않는다. SQL 로그인은 칸을 쓰지 않는다(빠진 칸의 뜻이 지금까지와 같다). 형식 7 이하에 `login`이 있으면 읽지 않는다. 명명된 인스턴스는 칸을 따로 두지 않고 `host`에 `서버\이름` 그대로 쓴다.
- **형식 9**(#182): 네트워크 항목에 `[connections.client_cert]` 표(`cert_file`, `key_file`, `secret`)를 둘 수 있다. `secret`은 키 암호를 두는 곳(`"keychain"`, `"ask"`)이다. 형식 8 이하에 이 표가 있거나 `tls = "disable"`이면 읽지 않는다.
- **형식 10**(#183): `[connections.ssh]`의 `auth`에 `"agent"`를, 그 아래에 점프 서버의 배열 `[[connections.ssh.jumps]]`를 둘 수 있다. 점프 서버의 칸은 SSH 서버와 같고 `slot`(1~5)이 더 있다. 형식 9 이하에 둘 가운데 하나가 있거나, `slot`이 겹치거나, `auth = "agent"`에 `secret`이 있으면 읽지 않는다. 점프 서버를 무시하고 바로 연결하는 일을 막으려는 것이다.
- **형식 11**(#184): 네트워크 항목에 `[connections.proxy]` 표(`host`, `port`, `user`, `secret`)를 둘 수 있다. `user`와 `secret`은 함께 있거나 함께 없다. 형식 10 이하에 이 표가 있거나, 소켓 경로(`host = "/…"`)나 인스턴스 이름(`서버\이름`)과 함께 쓰면 읽지 않는다. 프록시를 무시하고 바로 연결하는 일을 막으려는 것이다.
- **호환 규칙**: 칸을 더할 때마다 `version`을 올린다. 이 앱보다 높은 `version`, 모르는 칸, 겹치는 id가 있는 파일은 읽지 않는다. 옛 빌드가 모르는 칸(예: 읽기 전용 `access`)을 무시하고 연결하거나, 다시 저장하며 그 칸을 지우는 일을 막으려는 것이다.
- **파일에 비밀번호가 들어가지 않게 막는다.** 편집 대화상자는 호스트에 `@`나 `://`가 있으면 받지 않는다(접속 주소를 붙여 넣으면 비밀번호가 평문으로 남는다). 사용자가 파일의 `password` 칸에 비밀번호를 직접 써도, 읽기 오류 문구에는 그 값이 나오지 않는다(문법 오류는 원문 대신 설명과 줄 번호만 보인다).
- **읽지 못한 파일은 덮어쓰지 않는다.** 그 실행에서는 목록을 비워 두고 고칠 수 없게 한다. 패널에 원인과 파일 경로를 보인다.
- **저장**: 같은 폴더의 `connections.toml.{프로세스 id}.tmp`에 다 쓴 뒤 이름을 바꾼다.
- **다른 곳에서 바뀐 파일은 덮어쓰지 않는다**(#72 18-23, `StoredConnections`). 이 실행이 마지막으로 읽거나 쓴 내용을 기억하고, 저장하기 전에 파일을 다시 읽어 견준다. 다르면(다른 앱이나 사람이 고쳤다) 쓰지 않고 패널에 `다른 곳에서 연결 파일이 바뀌어 이 변경을 저장하지 않았다. 앱을 다시 열면 바뀐 파일을 읽는다(이 창의 변경은 잃는다)`를 보인다. 같은 내용으로 다시 쓴 것은 막지 않는다. 줄바꿈만 바꾸는 편집기로 고친 것은 바뀐 것으로 본다. 앱을 둘 띄워 함께 고치면 먼저 저장한 쪽만 저장된다.
- **경로**(#72 19-2, 19-4, 29-6, `config/src/path.rs`): CA 파일(`tls_ca_file`), SSH 키 파일(`key_file`), 클라이언트 인증서와 그 키(#182), 파일 DB(`path`)는 앞뒤 공백과 같은 따옴표(`"`, `'`) 한 쌍을 떼어 읽고 저장한다(폼과 파일 읽기가 같은 `clean_path`). 빈 `tls_ca_file`은 없는 것으로 읽는다(`verify-full`이면 OS 저장소로 검증한다). 빈 `key_file`은 그대로 읽어 연결할 때 그 연결만 거절한다(없는 것으로 보면 키 방식에서 파일 전체를 읽지 못한다).
  - 앞의 `~`(`~`, `~/…`, `~\…`)는 저장한 글 그대로 두고 연결할 때 사용자 폴더(`std::env::home_dir`)로 바꾼다(`ConnectionProfile::with_home`). 설정 폴더를 다른 PC와 맞춰 쓰는 사람의 `~`가 남는다. `~user/…`는 풀지 않는다.
  - CA 파일, 키 파일, 클라이언트 인증서는 `~`를 바꾼 뒤에도 상대 경로면 쓰지 않는다. 앱을 띄운 폴더에 따라 다른 파일을 읽기 때문이다. 폼은 받지 않고(`CA 파일은 절대 경로로 쓴다(~로 시작해도 된다)`), 손으로 고친 파일의 상대 경로는 읽기는 하되 연결하기 전에 까닭을 알리고 멈춘다(연결 행, 이미 열린 연결을 다시 잇는 것이면 탭 알림. 키체인을 읽거나 SSH에 로그인하기 전). 파일 DB는 상대 경로도 받는다(`~`만 푼다).
- 측정 스크립트의 예시 파일(`scripts/fixtures/measure_connections.toml`)은 `dadb-config` 테스트가 지금 형식으로 읽는지 확인한다. 형식 버전을 올리면 이 파일도 고친다.

**연결 폴더**(#73, `config/src/folder.rs`): 정한 이유와 검토한 안은 [Task #73 수행계획서](../plans/task_73.md) 3절에 있다.
- 폴더 안에 폴더를 둘 수 있다. 연결은 한 폴더에만 들거나 맨 위에 있다. 폴더는 비어 있어도 남는다.
- **배치는 `ConnectionList`가 든다**(연결 목록, 폴더 목록, 연결 id → 폴더 id). `ConnectionProfile`에 넣지 않은 것은 연결하는 길(드라이버, 세션, 측정 모드)이 폴더를 몰라도 되게 하려는 것이다. 편집 대화상자로 연결을 고쳐 저장해도 폴더는 그대로다(`upsert`는 있는 연결의 배치를 바꾸지 않는다).
- 폴더 조작(`add_folder`, `rename_folder`, `remove_folder`, `move_item`)과 검사는 `dadb-config`의 순수 함수다. 이름은 앞뒤 빈칸을 떼고, 빈 이름과 같은 위 폴더 안의 같은 이름(대소문자는 가린다)을 거절한다. 폴더를 자기나 자기 아래로 옮기지 못한다. 폴더를 지우면 바로 아래 폴더와 연결을 그 위 폴더(없으면 맨 위)로 옮긴다. 연결은 지우지 않는다.
- 앱 저장소(`ConnectionStore`)는 이 함수를 부른 뒤 키체인 일 없이 파일만 쓴다. 목록을 읽지 못한 실행에서는 거절한다(`연결 목록을 고칠 수 없다(파일을 읽지 못했다)`).
- **패널**: 폴더 먼저, 연결 나중이고 같은 종류는 파일 순서다. 깊이만큼 들여쓰고, 연결의 트리는 그 연결 깊이 아래로 들여쓴다. 접은 폴더는 `layout.toml`에 남긴다(#123, 처음엔 모두 펼침. 아래 "연결 패널 편의"). 접어도 안의 연결은 끊지 않고 그 트리 펼침도 남는다. 접은 폴더 안에 열린 연결이 있으면 폴더 행에 `열림 N`을 보이고, 그 가운데 운영 태그 연결이 있으면 빨간 `운영` 표시를 함께 붙인다(7절 "항상 눈에 띄게"). 목록을 고치지 않은 조작(같은 이름으로 이름 바꾸기 등)은 파일을 쓰지 않는다. 고른 행이 접은 폴더 안으로 숨으면 가장 가까운 보이는 위 폴더를 고른다.
- 새 연결과 새 폴더는 고른 행의 자리에 만든다: 폴더 행이면 그 안, 연결 행이나 그 트리 행이면 그 연결이 든 폴더, 그 밖은 맨 위. 옮기기는 연결·폴더 행 메뉴의 `폴더로 옮기기` 하위 메뉴다(맨 위와 폴더 경로 `운영 / 서울`. 지금 자리는 체크 표시로, 같은 이름의 폴더가 이미 있는 곳은 `(같은 이름이 있다)`를 붙여 둘 다 누를 수 없다. `move_targets`의 `TargetState`). 만들거나 옮긴 뒤 그 폴더와 위 폴더를 펼친다.

**DBeaver 가져오기**(#74, `config/src/dbeaver.rs`와 그 아래, `app/src/import_dialog.rs`): 정한 이유와 검토한 안은 [Task #74 수행계획서](../plans/task_74.md) 3절에 있다. 파일 형식은 DBeaver 문서와 소스(`DataSourceSerializerModern`)에서 확인했고 DBeaver 25.3.2의 실제 작업 공간으로 맞춰 봤다.
- **읽는 파일**: 프로젝트의 `.dbeaver` 폴더(기본 `DBeaverData/workspace6/General/.dbeaver`. `DBeaverData`는 Windows `%APPDATA%`, Linux `$XDG_DATA_HOME`, macOS `~/Library` 아래)의 `data-sources.json`과 추가 저장소 `data-sources-<이름>.json`, 저장소마다 비밀번호 파일 `credentials-config.json`·`credentials-config-<이름>.json`이다. 사용자가 `DBeaverData`, 작업 공간, 프로젝트, `.dbeaver` 어느 것을 골라도 찾는다. 기본 위치는 앱을 시작할 때가 아니라 대화상자를 열 때 `dadb-io` 스레드에서 찾고(환경변수 `DADB_DBEAVER_DIR`가 있으면 그 폴더. 화면 캡처가 쓴다), 파일도 그 스레드에서 읽는다. 다른 저장소(백업 사본 등)에 이미 읽은 연결과 같은 id가 있으면 처음 것만 남기고 알린다(DBeaver 앱도 연결을 id로 하나만 둔다).
- **비밀번호 파일**: AES-128-CBC(PKCS#7 채우기), DBeaver 소스의 고정 키, 파일 앞 16바이트가 IV다. 푼 바이트는 `Zeroizing`에, 비밀번호는 `Password`에 두고, 다 읽은 JSON 값(비밀번호 파일, 옛 판의 평문 비밀번호를 담을 수 있는 연결 파일, SSH 키 글을 담을 수 있는 처리기 속성)은 글을 0으로 덮는다. 비밀번호나 키 글을 담는 형에는 `Debug`가 없고, 오류 글은 고정 문구(파일 모양, 풀기, JSON)다(`serde_json` 오류 글은 값을 담을 수 있다). 파일이 없거나 풀지 못하면 그 저장소는 비밀번호 없이 읽고 대화상자 위에 알린다.
- **바꾸기**(`plan_import`, 순수): DB는 대응 표(PostgreSQL·MySQL·SQLite·SQL Server·ClickHouse)로 드라이버 id에 맞춘다. 표에 없거나 이 빌드에 없는 드라이버는 막는다. 프로필은 연결 대화상자와 같은 `build_profile`로 만들고, 검증 실패 글이 막힌 까닭이 된다. 연결 유형은 파일의 `connection-types` 정의를 따른다. DBeaver 앱은 기본 유형(`dev`, `test`, `prod`)도 사용자가 바꾼 값 그대로 적기 때문이다. 정의가 없는 기본 유형만 DBeaver의 처음 값을 쓴다. 실행 확인이나 데이터 변경 확인이 켜진 유형, id·이름에 `prod`·`운영`이 든 유형, 정의를 찾지 못한 사용자 유형은 운영 태그다(7절 "운영 DB를 눈에 띄게"를 놓치지 않는 쪽으로 둔다). 커밋은 `bootstrap.autocommit`, 없으면 유형의 자동 커밋이다. 읽기 전용은 그대로다. SSH는 비밀번호·키 파일·에이전트 방식과 켜진 점프 서버(`jumpServer{i}`, 다섯까지)를 비밀값과 함께 옮긴다(#183). DBeaver 안에 저장한 키, 설정이 빠졌거나 다섯을 넘는 점프 서버, 원격 주소 지정, 네트워크 프로필(`config-profile`, 설정이 연결 파일에 없다)은 막는다. SSH가 아닌 켜진 처리기는 이름에 `ssl`이 들면 TLS 처리기다. PostgreSQL의 `sslMode`(libpq 이름)는 그대로 옮긴다. MySQL은 `ssl.verify.server`(없으면 켜짐)이면 `인증서 검증(CA만)`, 아니면 `필수`다. CA 파일, 클라이언트 인증서, 키는 경로로 적힌 것만 옮긴다(#182, `plan/tls.rs`). 키 저장소, DBeaver 안에 저장한 내용, 상대 경로는 옮기지 못했다고 알린다. CA 파일이 없는 `인증서 검증(CA만)`은 `인증서 검증(전체)`(OS 인증서 저장소)로 둔다. 검증하던 연결을 검증 없이 옮기지 않으려는 것이다. 프록시 처리기(`socks_proxy`)는 주소와 계정을 옮긴다(#184, `plan/proxy.rs`). DBeaver는 SOCKS4와 5를 가려 적지 않아 5로 옮긴다. 그 밖의 켜진 처리기는 막는다. 비밀번호는 `save-password`이고 값이 있고 키체인을 쓸 수 있을 때만 키체인, 아니면 "연결할 때 묻기"다. 옮기지 않은 설정(드라이버 속성, 시작 설정, 인증 방식)은 행 알림으로 보인다.
- **더하기**(`apply_import`): 고른 연결만 더한다. 폴더는 DBeaver 경로대로 맨 위부터 찾고 없으면 만든다(같은 위 폴더의 같은 이름은 다시 쓴다). 같은 이름의 연결이 있는 행은 처음에 고르지 않고, 고르면 `이름 (2)`부터 빈 번호를 붙인다. DBeaver 안에서 이름이 겹치는 행끼리는 골라 둔 채 함께 고르면 번호가 붙는다고 알린다. 파일에 한 번 쓰고 연결마다 키체인 일을 한다(파일 저장이 실패하면 아래 "파일 저장이 실패한 변경의 키체인 일"과 같다).
- **화면**: 패널 머리글 `⋯` 메뉴의 `DBeaver에서 가져오기…`와 빈 목록의 `DBeaver에서 가져오기` 버튼(목록을 고칠 수 없으면 꺼지거나 없다). 대화상자는 행마다 고르기 칸, 이름, `운영`·`읽기 전용` 표시, `DB · 폴더 / 경로`, 알림이나 막힌 까닭을 보인다. `다른 폴더…`로 다른 작업 공간을 읽는다. 가져오면 알림을 띄우고 가져온 연결이 든 폴더를 펼친다. 읽은 목록(비밀번호 포함)은 대화상자 폼만 들어 닫으면 버려진다.

**키체인**: `keyring-core`와 OS별 저장소 크레이트를 직접 쓴다. 저장소를 주입받아 테스트는 메모리 키체인(`test-support` 기능)을 쓴다.
- 항목: 서비스 `DA-DB`, 사용자 `connection/{id}/{종류}`. 종류는 `password`(DB), `ssh-password`, `ssh-passphrase`(SSH 키 암호), `client-key-passphrase`(클라이언트 인증서의 키 암호, #182), `proxy-password`(#184), 점프 서버마다 `jump-{번호}-password`와 `jump-{번호}-passphrase`(#183)다(`SecretKind`, #29). 번호는 연결 파일의 `slot`이라 순서를 바꿔도 항목을 옮기지 않는다. 지운 번호를 새 점프 서버가 다시 쓰면 비밀값 칸이 비어 있어도 옛 값을 지운다(`TypedJump::added`). 옛 서버의 비밀번호를 새 서버에 보내지 않으려는 것이다. 연결 하나의 비밀값은 `Secrets`에 모아 `ConnectionProfile::config`와 `tunnel_config`에 넘긴다. Windows 자격 증명 관리자에는 `connection/{id}/password.DA-DB`처럼 보인다. 쓰지 않게 된 종류(인증 방식을 바꿈, 터널이나 인증서나 프록시를 끔, 연결을 지움)의 항목은 지운다(`secret_changes`).
- Windows는 보관 범위를 `Local`(이 PC에만)로 쓴다. macOS·Linux 저장소는 아직 없어서 그 OS에서는 "연결할 때 묻기"만 쓴다.
- 저장소는 처음 쓸 때 만든다(앱을 띄울 때 만들지 않는다).
- 키체인 에러는 비밀값 없는 `KeychainError`로 바꾼다. `keyring-core`의 `BadEncoding`처럼 읽은 바이트를 담은 에러는 그 바이트를 버린다.
- 빈 비밀번호도 비밀번호다. 편집에서 원래 키체인 방식인데 비밀번호 입력란을 비워 두면 바꾸지 않는다. 저장된 비밀번호를 빈 값으로 바꾸려면 "빈 비밀번호로 바꾸기" 확인란을 켠다(키체인에 저장된 연결을 편집할 때만 보이고, 켜면 비밀번호 칸을 비우고 막는다, #72 18-24). 키체인 방식에서 "연결할 때 묻기"로 바꾸면 항목을 지운다.
- SSH 비밀번호와 키 암호는 입력란이 따로다(#72 29-7). 지금 인증 방식의 칸만 보이고 저장한다. 비밀번호를 친 뒤 키 방식으로 바꿔도 그 값이 키 암호가 되지 않는다.
- **파일 저장이 실패한 변경의 키체인 일**(#72 18-10): 하지 않고 `dadb-io` 쪽 공유 상태(`DiskState.pending`)에 남긴다. 파일에 없는 변경의 비밀번호를 먼저 쓰거나 파일에 남은 연결의 비밀번호를 먼저 지우지 않으려는 것이다. 다음 저장이 성공하면 남긴 일을 먼저, 새 일을 뒤에 한다. 다시 해도 실패한 일은 버리고 알린다. 남긴 일은 메모리에만 있어 앱을 닫으면 사라진다(그 변경의 파일 저장도 사라진 것과 같다). 그동안 연결하면 키체인보다 남긴 일을 먼저 본다(`Set`이면 그 값, `Delete`면 없음). 화면의 목록과 같은 비밀번호로 연결하려는 것이다.
- **키체인 쓰기 실패**(#72 18-11): 새 비밀값을 쓰지 못하면 옛 항목을 지워 "연결할 때 묻는다"가 맞게 한다. 지우기도 실패하면 `옛 {비밀번호}도 지우지 못했다 … 연결하면 옛 {비밀번호}를 쓴다`로 알린다.
- **메모리의 비밀값**(#72 18-29, 18-15, 29-4): `Password`는 버려질 때 내용을 0으로 덮는다(`zeroize`). 사본(`Clone`)도 각자 덮는다. 이 값 밖의 사본(만들 때 넘긴 `String`의 원래 버퍼, 입력란의 글, 드라이버·`russh`가 만든 사본)은 덮지 못한다. `MainView`는 편집 폼과 묻는 폼을 약한 참조로만 들어, 대화상자를 닫으면(나가는 애니메이션 뒤) 폼과 입력란이 버려진다.

**`dadb-io` 스레드**(`app/src/io_worker.rs`): 파일 읽기·쓰기와 키체인 호출을 받은 순서대로 하는 스레드 하나다. `MainView`가 한 번 띄워 연결 목록(`ConnectionStore`)과 에디터 작업 공간(`SqlWorkspace`, #50)에 나눠 준다. 사용자가 고른 SQL 파일은 네트워크 드라이브처럼 오래 막힐 수 있어 따로 `dadb-files` 스레드에서 읽고 쓴다(#50 최종 검토). 그동안 연결(키체인 읽기)과 보존이 기다리지 않는다. UI 스레드를 막지 않고, 연달아 저장해도 마지막 상태가 마지막에 쓰이며, 같은 키체인 항목을 두 스레드가 동시에 다루지 않는다(Windows 저장소는 그때 순서를 지키지 않는다). 목록은 메모리에서 바로 바꾸고, 저장이 실패하면 패널에 문구로 남긴다(다음 저장이 성공하면 지운다).

**연결 흐름**

```
목록에서 연결 ─▶ 드라이버 찾기 ──▶ 비밀값 얻기 ────────────────────▶ 지금 연결을 닫음 ─▶ session::connect
                 (없거나 모양이     keychain: 키체인에서 읽기(dadb-io)     (실행 중이면 취소)
                  다르면 멈춤)        └ 항목 없음, 읽기 실패 ─┐                ▲
                                    ask ──────────────────────┴▶ 비밀값 묻기 대화상자
                                    파일 대상: 얻지 않음 ──────────────────────┘ └ 취소 ─▶ 아무것도 바꾸지 않음
```

- **비밀값 여럿**(#29): 터널을 쓰는 연결은 DB 비밀번호와 SSH 비밀값(비밀번호나 키 암호)이 필요하다. 프록시와 클라이언트 인증서도 비밀값이 있을 수 있다. 키체인에 둔 것을 한 번에 읽고, 없는 것과 "묻기"인 것만 대화상자 하나에서 묻는다. 점프 서버의 것은 칸 아래에 그 서버의 주소를 보인다(#183).
- **모양 불일치**(#27): 손으로 고친 파일에서 프로필 모양이 드라이버 모양과 다르면 연결 버튼을 끄고 연결 행에 `연결 설정이 드라이버와 맞지 않는다: {driver}`를 보인다. 이 빌드에 없는 드라이버(`이 빌드에 없는 드라이버: {driver}`)와 같은 자리다. 연결 행 둘째 줄은 `{Driver::name} · {연결 대상}`이다.
- **DB 고르기**(#27): 새 연결 대화상자 맨 위의 DB 칸에서 드라이버를 고른다(처음 값은 목록의 첫 드라이버). 드라이버 모양대로 칸을 그린다. 네트워크는 호스트·포트·사용자·비밀번호·DB 이름·TLS·CA 파일, 파일은 경로와 찾아보기다. 운영 DB·읽기 전용은 두 모양에 같다. DB를 바꾸면 포트·사용자·DB 이름 칸 가운데 앞 드라이버의 기본값 그대로인 칸만 새 기본값으로 바꾸고, 사용자가 고친 값과 다른 모양에서 친 값은 대화상자를 닫을 때까지 남는다. 편집 대화상자의 DB 칸은 드라이버 이름만 보인다(바꿀 수 없다). `클라이언트 인증서` 탭(#182)은 인증서를 받는 드라이버에만 있다. 받지 않는 드라이버로 바꾸면 저장하지 않지만 친 값은 남는다.

- 비밀번호를 얻은 뒤에 지금 연결을 닫는다. 그래서 묻기를 취소해도 지금 연결이 남는다. 연결 상태는 실제 연결을 시도할 때만 바뀐다. 입력값 검증 실패나 키체인 읽기 실패로는 바뀌지 않는다(#9 M-5).
- 비밀번호를 기다리는 동안 같은 연결을 다시 누르면 앞 요청은 버린다. 다른 연결의 요청은 버리지 않는다(#62, 18-13).
- 고른 탭이 쓰는 열린 연결을 두 번 클릭해도 다시 연결하지 않는다. 다시 연결하면 실행 중인 쿼리와 커밋하지 않은 트랜잭션이 확인 없이 사라지기 때문이다. 일부러 다시 연결할 때는 연결 버튼을 쓴다. 다른 탭이 쓰는 열린 연결이면 고른 탭만 붙인다(#62).
- 연결된 항목을 편집하면 목록과 파일만 바뀐다. 상태 줄의 이름은 연결할 때의 이름이다. 열린 항목을 지우면 먼저 그 연결을 끊는다.
- 측정 모드 연결(`DADB_PROBE_CONNECT`, TLS 모드는 `DADB_PROBE_TLS`)은 목록과 키체인을 거치지 않는다. `;`로 여러 대상을 준다(#62).
- 대화상자에서 Enter는 저장(또는 연결)이다. 한국어 IME는 조합을 확정하면서 Enter도 넘기므로, 마지막 글자를 친 뒤 Enter를 누르면 그 글자까지 들어간 채 저장된다.
- 연결 편집 대화상자와 비밀값 묻는 창은 바깥을 눌러도 닫히지 않는다(`overlay_closable(false)`, #72 18-16). 친 값이 사라지지 않게 하려는 것이다. Esc와 취소·닫기 단추는 닫는다.
- 연결 행의 파일 DB 대상(경로)은 가운데를 줄인다(#72 28-7). 끝의 파일 이름이 보인다. 네트워크 대상은 끝을 줄인다.

## 연결 패널 편의

#85에서 정했다. 정한 이유와 검토한 안은 [Task #85 수행계획서](../plans/task_85.md) 3절에 있다. 연결 패널을 접고, 너비와 접힘을 남기고, 연결을 복제하고, 저장하기 전에 연결해 보고, 새 SQLite 파일을 만들고, 트리에서 이름을 찾는다.

**화면 배치 파일**(`dadb-config` `layout.rs`, app `panel_layout.rs`): 설정 폴더 바로 아래 `layout.toml`이다. 사용자가 고른 설정(`settings.toml`, 아래 "앱 설정")과 저절로 바뀌는 화면 상태를 섞지 않으려고 파일을 나눴다. #123에서 값 패널, 객체 패널, 접은 폴더를 더했다(형식 2). 다음 화면 상태도 이 파일에 칸을 더한다.

```toml
version = 2
collapsed_folders = ["3"]  # 접은 연결 폴더의 id. 없으면 모두 펼침

[connection_panel]
width = 420        # px. 없으면 처음 값(300)
collapsed = false  # 접혔는지

[value_panel]
width = 480        # px. 없으면 처음 값(360)
open = "value"     # 보이는 탭(value, record). 닫았으면 없다

[object_panel]
width = 500        # px. 없으면 처음 값(420)
```

- **호환 규칙**은 설정 파일과 같다(같은 `SettingsProblem`을 쓴다). 더 높은 버전, 모르는 칸, 깨진 파일, 읽지 못한 파일은 처음 값으로 쓰고 그 실행에서 덮어쓰지 않는다. 시작할 때 그런 파일이었으면 그 실행에서는 아예 쓰지 않는다(`LayoutStore::open`, 최종 검토: 쓰기 전에 다시 읽기만 하면 잠깐 읽지 못했거나 실행 중에 고친 파일의 너비를 처음 값으로 덮는다). 형식 1은 그대로 읽는다(새 칸은 처음 값). 너비는 앱이 패널마다의 범위로 자른다(연결 200~640px, 값 240~900px, 객체 300~900px).
- **읽는 때**: 설정 폴더를 찾는 시작 스레드(`dadb-config-dir`)가 폴더를 찾자마자 보내고, 이어서 파일을 읽어 보낸다. 창을 열기 전에 합쳐, 첫 화면부터 저장된 너비로 그리려는 것이다(창을 연 뒤 `dadb-io`에서 읽으면 패널이 첫 화면 뒤에 튄다). 파일은 200 ms(`LAYOUT_WAIT`)까지만 기다린다. 넘으면 처음 값으로 그리고 읽지 못한 파일로 보아 그 실행에서는 쓰지 않는다. 설정 폴더가 느리거나 끊긴 네트워크 폴더(로밍 프로필)여도 창을 늦게 열지 않으려는 것이다(최종 검토). `DADB_CONFIG_DIR`로 받은 폴더도 같다. 스레드를 띄우지 못하면 그 자리에서 찾고 읽는다.
- **쓰는 때**: 끌기를 끝낼 때(GPUI Kit `ResizableState`의 `Resized` 이벤트, 너비가 바뀌었을 때만), 패널과 폴더를 접고 펼 때, 값 패널을 여닫거나 탭을 바꿀 때 `dadb-io`에서 쓴다. 없어진 폴더는 연결 목록을 다 읽은 뒤에만 거른다. 읽기 전의 빈 목록 때문에 접은 폴더를 잊지 않으려는 것이다. 쓰기 바로 전에 파일을 다시 읽어, 그사이 더 새 앱이 쓴 파일이면 두고 쓰지 않는다. 쓰기 실패는 알리지 않는다. 화면 상태라 다음에 바꿀 때 다시 쓴다.

**접기**: 머리글 맨 앞의 접기 단추와 Ctrl+B(macOS Cmd+B)로 접고 편다. 접으면 연결 패널을 숨기고(`visible(false)`), 오른쪽 패널 안 왼쪽에 폭 32px의 띠와 펴기 단추를 둔다. 열린 연결, 트리 펼침, 선택은 그대로다. 에디터 도구 막대의 연결 고르기도 그대로 쓴다.
- 띠를 나누기 밖에 두면 나누기의 폭이 32px 바뀌어, GPUI Kit이 두 패널의 너비를 비율로 다시 나눈다(450px가 339px이 됐다). 그래서 띠는 오른쪽 패널 안에 있다.
- 숨은 패널의 경계 손잡이는 오른쪽 패널 왼쪽 끝에 남는다. 접은 동안 끌어도 너비를 남기지 않는다.
- 접을 때 패널 안에 있던 포커스는 창의 `on_focus_lost`(#50)가 에디터로 돌려준다.

**복제**(연결 행 메뉴의 `복제`, `ConnectionStore::duplicate`): 대화상자 없이 바로 만든다.
- 이름은 `ConnectionList::copy_name`이 정한다. 끝의 ` (번호)`를 떼고 `이름 (2)`부터 빈 첫 번호를 붙인다(`A (2)`를 복제해도 `A (3)`이다). 원본 폴더의 끝에 두고, 그 폴더를 펼쳐 새 행을 고르고 보이게 스크롤한다.
- 대상, 드라이버, 읽기 전용, 운영 표시, 커밋 방식, SSH 설정을 그대로 옮긴다. 운영 연결을 복제했는데 표시가 빠지면 위험하다.
- 원본이 키체인에 둔 비밀값(DB 비밀번호, SSH 비밀번호, SSH 키 암호)을 `dadb-io`에서 읽어 새 id로 쓴다. 새 연결 저장과 같이 파일을 쓴 뒤 키체인에 쓴다. 없는 항목은 건너뛰고, 읽지 못한 종류는 빼고 만든 뒤 알린다(`SSH 비밀번호를 키체인에서 읽지 못해 복제본에 옮기지 못했다. 편집에서 다시 넣는다`). 알림에 값은 넣지 않는다.

**연결 테스트**(연결 대화상자의 `연결 테스트`, `connection_dialog/connection_test.rs`): 지금 입력으로 연결 하나를 맺고 바로 닫는다(`session::try_connect`). 세션, 트리 연결, 패널의 연결 상태를 건드리지 않는다.
- 저장과 같은 검증(`build_profile`)을 거친다. 비밀값은 저장할 때의 키체인 일과 같은 뜻으로 고른다. 친 값은 그대로 쓰고, 편집에서 비워 둔 키체인 칸은 저장된 값(`dadb-io`에서 읽는다), `빈 비밀번호로 바꾸기`는 빈 값이다. "연결할 때 묻기"인 값은 대화상자 안에 테스트에만 쓰는 칸을 열어 받는다(#124). 칸을 여는 첫 누름은 서버에 연결하지 않는다(비밀번호 없이 시도하면 서버에 로그인 실패가 남는다). 이 값은 저장하지 않고 폼과 함께 버리며, 칸의 Enter는 저장이 아니라 테스트다. 대화상자 위에 묻는 창을 또 띄우지 않는다.
- SSH 터널은 로그인한 뒤 에디터 길로만 연결한다(취소에 쓰는 두 번째 로그인은 기다리지 않는다). 처음 보는 호스트 키는 믿지 않고 `known_hosts`에 쓰지 않는다. 지문을 보이고, 저장한 뒤 연결하면 확인할 수 있다고 알린다. 믿을지는 호스트 키 확인 창 한 곳에서만 정한다.
- 결과 글은 성공이면 `연결했다`, 실패면 연결할 때와 같은 `connect_error_text`다. 비밀값은 결과 글과 로그에 넣지 않는다.
- 테스트하는 동안 단추는 `테스트 중…`이고 누를 수 없다. 테스트한 입력(드라이버, `ProfileInput`, 친 비밀값의 해시)을 결과와 함께 들고, 그릴 때 입력이 달라졌으면 결과와 진행 중인 작업을 버린다. 대화상자 바닥 줄은 같은 프레임에 폼보다 먼저 그려지므로 단추도 입력이 그대로인지 본다(최종 검토). 대화상자를 닫아도 버린다.
- 묻기 방식이거나 키체인에 항목이 없는 비밀값은 빈 값으로 한 번 연결해 본다. 누를 때마다 서버에는 로그인 실패가 하나 남는다(잠금 정책이 있는 서버는 여러 번 누르면 잠글 수 있다). 묻기 방식이면 실패 글에 그 까닭을 덧붙인다.

**새 파일**(SQLite 폼의 `새 파일…`): 저장 창(처음 이름 `새 DB.sqlite`)에서 고르면 드라이버 런타임에서 `Driver::create_file`을 부르고, 만들면 경로 칸에 넣는다.
- 이미 있는 파일은 OS 저장 창에서 바꾸겠다고 해도 덮어쓰지 않고 거절한다(`이미 있는 파일이라 만들지 않았다. 그 파일을 쓰려면 찾아보기로 고른다`). DB를 잃지 않으려는 것이다.
- 만든 파일은 대화상자를 취소해도 남는다(사용자가 만든 파일이다). 그래서 결과 줄에 `빈 DB 파일을 만들었다: {경로}`로 경로를 알린다.
- 프로필에 "없으면 만든다" 칸을 두지 않았다. 연결 경로마다 만들기가 끼면 "없는 파일은 거절"(아래 SQLite 드라이버 절)이 흐려진다. 앱이 0바이트 파일을 만들지도 않는다. 파일 형식은 드라이버만 안다.
- 저장 창이 떠 있거나 만드는 동안 단추를 끈다.

**이름 찾기**(패널 목록 위의 `이름 찾기` 칸, `panel_rows::search_rows`): 글을 넣으면 연결 폴더, 연결, 불러온 트리 노드 가운데 이름에 그 글이 든 행과 그 조상만 보인다. 앞뒤 공백을 떼고 대소문자를 가리지 않는다(`SearchQuery`).
- 불러온 노드만 찾는다. 접혀 있어도 불러온 노드는 찾고, 찾는 동안만 조상을 펼쳐 보인다. 펼침 상태는 바꾸지 않아, 찾기 글을 지우면 원래 펼침으로 돌아간다. 불러오지 않은 노드는 서버에 묻지 않으므로 찾지 못한다(서버 찾기는 후속 제안). 맞는 행이 없으면 `이름이 맞는 항목이 없다. 펼친 적 없는 노드는 찾지 않는다`를 보인다.
- 이름이 없는 행(객체 폴더, 이름 없는 객체, `불러오는 중…`·실패·상태 행)은 맞지 않고, 맞는 행의 조상일 때만 남는다.
- **키**: 찾는 동안 펼치기·접기 화살표를 감추고 접지 않는다. →는 다음 행이 더 깊으면 그 행으로, ←는 부모로 간다. 폴더·스키마의 Enter와 두 번 누르기도 펼치거나 접지 않는다. 찾기 칸에서 Enter와 ↓는 첫 맞는 행을 고르고 목록으로 포커스를 옮긴다. Esc는 찾기 글을 지운다.
- **선택**: 걸러져 보이지 않게 된 행도 고른 채로 둔다. 찾기 글을 지우면 그 행이 다시 보인다. 보이지 않는 동안에는 고르지 않은 것으로 보아 아래 단추(연결·끊기·편집·삭제)를 끄고, 새 연결·새 폴더는 맨 위에 만들고, Alt+Enter는 아무것도 열지 않는다(`acting`, 최종 검토: 보이지 않는 운영 연결을 끊거나 연결하지 않게).
- **한글**: 조합 중인 글로는 거르지 않는다. GPUI Kit 입력란은 조합을 확정할 때만 `Change`를 보낸다.
- 이름은 행에 복제하지 않고 저장소와 트리에서 빌려 비교한다. 거르기는 찾기 글이나 목록이 바뀔 때만 하고 프레임마다 하지 않는다. 관계 1만 개·열 5만 개를 불러온 트리에서 한 번 거르는 시간은 release 중앙값 3.6 ms, 최대 7.6 ms였다(`search_ten_thousand_relations_time`).

## 에디터 작업 공간

#50에서 정했고 #61에서 탭 여러 개로, #81에서 파일 편의(인코딩, 최근 파일, 끌어다 놓기, 전체 실행, 다른 프로그램의 변경)로 넓혔다. #118에서 저장하기 전에 다른 프로그램의 변경을 확인하게 했다. 정한 이유와 검토한 안은 [Task #50 수행계획서](../plans/task_50.md) 3절과 4절, [Task #61 수행계획서](../plans/task_61.md) 3절, [Task #81 수행계획서](../plans/task_81.md) 3절, [Task #118 수행계획서](../plans/task_118.md) 3절에 있다. 에디터 탭들을 설정 폴더에 보존해 다시 열면 되살리고, 사용자가 고른 SQL 파일을 열고 저장한다.

| 몫 | 하는 일 |
|---|---|
| `dadb-config` `workspace.rs` | 작업 공간 형식(`SavedWorkspace`, `SavedTab`), 읽기(`load_workspace`), 쓰기(`save_workspace`: 준 내용 파일 → 목록 파일 → 지울 내용 파일, 각각 임시 파일 뒤 이름 바꾸기), 폴더 치우기(`clean_workspace_dir`), 잠금(`lock_workspace`, `File::try_lock`). 막히는 호출을 그대로 내놓는다 |
| `dadb-config` `recent.rs` | 최근 파일 목록(#81): 형식(`recent.toml`), 고치기(`RecentFiles::touch`·`remove`, 10개), 읽기·쓰기 |
| app `sql_file.rs` | 사용자 SQL 파일의 바이트 ↔ 글(UTF-8, UTF-16(BOM), CP949(#81). BOM·CRLF·인코딩은 `FileFormat`으로 기억했다가 되돌린다, 섞인 줄바꿈 판별, 5 MB 한도), 읽기·쓰기(임시 파일 뒤 바꾸기. Windows는 `ReplaceFileW`), 수정 시각과 크기(`FileStamp`, #81). 순수 함수와 막히는 호출 |
| app `sql_tab.rs` | 탭 하나(`SqlTab`): 화면 키 `TabKey`, 내용 번호 `TabId`, 이름 번호, 몸체(`Waiting`: 글과 커서만 / `Open`: 에디터와 결과 패널), 연결된 파일(`TabFile`), 알림. 이름 순수 함수 |
| app `SqlWorkspace` | 탭 목록과 고른 탭, 보존 상태(`Restoring`, `Active`, `Off`), 저장 시점, 탭 만들기·닫기·옮기기·고르기, 열기·저장, 최근 파일 목록(#81). 다른 프로그램의 변경 보기는 하위 모듈 `external.rs`(#81). 작업 공간 일은 `dadb-io`, 사용자 파일 일은 `dadb-files`에 보낸다. 에디터·결과 표의 Ctrl+Enter를 `WorkspaceEvent::Run(TabKey)`로 보낸다 |
| app `MainView` | 탭 줄과 에디터 위 줄(두 줄은 `main_view/header.rs`의 뷰에 두고 보일 것이 바뀐 프레임에만 새로 그린다, #30. 파일 이름, ●, 인코딩(#81), 알림, `다시 읽기`(#81), 탭의 연결 선택 상자(#62), 커밋 방식 단추와 커밋·롤백 버튼(#63), 기록 단추(#64), 버튼과 `최근` 메뉴(#81)), 창 제목, 단축키, 끌어다 놓은 파일 열기(#81), 실행을 탭의 연결에 잇기, 묻는 창과 닫기 확인 차례(`CloseStep`) |

**파일**(설정 폴더 아래 `editor/`)
- `workspace.toml`: 형식 버전(6), 고른 탭 `active`, 탭 목록(화면 순서). 탭마다 `id`(내용 파일 번호), 연결된 파일 `file`(없으면 칸이 없다), 파일과 내용이 다른지 `modified`, 커서 바이트 위치 `cursor`, 파일 없는 탭의 이름 번호 `number`(`새 SQL {n}`), 마지막으로 읽거나 쓴 때의 파일 수정 시각 `file_time`(UNIX 시각부터 센 나노초)과 크기 `file_len`(바이트, #118), 쓰던 저장 연결의 id `connection`(#123. 측정 모드 연결은 남기지 않는다), 그 연결에서 연 다른 DB를 쓰면 그 이름 `database`(#161), 트리에서 연 테이블의 이름 `table`(#154. 이때 `modified`는 앱이 넣은 문장과 다른지다). 시각을 정수로 둔 것은 TOML의 날짜를 나노초까지 지키지 않는 도구가 있기 때문이다. 형식 1(#50, `active`·`number` 없음)과 형식 2(#61, `file_time`·`file_len` 없음), 형식 3(#118, `connection` 없음), 형식 4(#123, `table` 없음), 형식 5(#154, `database` 없음)는 읽고, 다음 저장 때 형식 6으로 쓴다(번호를 줄 탭이 있으면 되살리자마자 쓴다). 옛 형식에 새 칸이 있거나, 모르는 칸이나 더 높은 버전이면 읽지 않고 그 실행에서는 덮어쓰지 않는다(연결 목록과 같다). 형식 6을 쓴 뒤에는 옛 빌드가 "더 새 버전"으로 보고 보존하지 않는다.
- `tab-{id}.sql`: 탭의 내용(UTF-8). 앱이 망가져도 사람이 꺼낼 수 있다. **번호는 늘기만 한다.** 새 내용(새 탭, 빈 탭에 연 파일)은 늘 새 번호의 파일에 쓰고, 닫거나 바꾼 탭의 옛 파일은 목록을 쓴 뒤 지운다. 내용과 목록을 쓰는 사이에 앱이 죽어도 옛 목록이 새 내용을 가리키지 않는다.
- `recent.toml`(#81): 형식 버전(1)과 최근 연 파일 경로(최근 것부터 10개). 열거나 저장할 때 맨 앞에 넣고 `dadb-io`에서 쓴다. 되살리기 일에서 작업 공간과 함께 읽는다. 더 높은 버전, 모르는 칸, 깨진 파일이거나 작업 공간을 잡지 못한 실행(다른 창이 쓰는 중, 읽지 못함)은 목록을 보이기만 하고 쓰지 않는다. 같은 파일 판정(`same_path`, Windows는 ASCII 대소문자를 가리지 않는다)은 이미 열린 탭을 찾을 때도 쓴다. 고른 파일이 없으면 열지 못한다고 알리고 목록에서 뺀다. 작업 공간 목록과 따로 둔 것은 쓰는 때가 다르고, 잃어도 되는 값이기 때문이다.
- `workspace.lock`: 먼저 뜬 앱이 잡는다. 뒤에 뜬 앱은 되살리지도 저장하지도 않고 에디터 위에 그 사실을 보인다.
- 잠금을 잡고 목록을 읽은 뒤 쓰다가 남은 `*.tmp`와 목록에 없는 `tab-{id}.sql`을 지운다.

**되살리기와 저장**
- 시작할 때 빈 탭 하나를 잠그고 `dadb-io`에서 잠금 → 작업 공간 읽기를 한다. 고른 탭이 파일에 연결되어 있으면 그 파일만 `dadb-files`에서 다시 읽는다(깨끗하면 파일의 글, 바뀌었으면 줄바꿈과 BOM만 얻는다). 다 읽으면 고른 탭의 글과 커서를 처음 탭에 넣고(`set_value`라 되돌리기로 사라지지 않는다) 풀어 포커스를 준다. 콜드 스타트 끝점은 이 뒤다.
- **고르지 않은 탭은 에디터를 만들지 않는다.** 글과 커서만 들다가 처음 고를 때 에디터와 결과 패널을 만든다. 탭 10개를 되살려도 에디터는 하나다(#61: 대기 메모리 106.2 → 109.3 MB, 10개를 모두 열면 112 MB). 고르지 않은 파일 탭은 그 파일도 처음 고를 때 다시 읽는다(그동안 그 탭 에디터를 잠그고, 한도는 2초). 보이지 않는 탭의 느린 파일이 시작을 늦추거나, 한도에 걸려 손대지 않은 탭을 바뀐 것으로 굳히지 않게 하려는 것이다. 이번 실행에서 아직 읽지도 쓰지도 못한 파일 탭(창 닫기에서 [저장]한 고르지 않은 탭, 다시 읽기에 실패한 탭)을 저장하면 쓰기 전에 그 파일에서 줄바꿈, BOM, 인코딩을 얻는다(#81 최종 검토: 모르는 채로 쓰면 CP949 파일이 UTF-8로 바뀐다).
- 깨끗한 파일 탭을 다시 읽어 글이 보존한 글과 다르면(다른 프로그램이 고침) 보존한 글도 새로 쓴다.
- 되살리기가 끝나기 전에는 탭을 만들거나 닫거나 옮기지 못한다. 그사이 닫은 탭의 내용 번호가 되살린 목록의 번호와 겹쳐 그 내용 파일을 지울 수 있기 때문이다(#61 최종 검토).
- 작업 공간을 2초 안에 읽지 못했거나, 읽지 못했거나, 잠금을 얻지 못하면 빈 에디터로 시작하고 그 실행에서는 저장하지 않는다. 보존한 내용을 빈 내용으로 덮어쓰지 않으려는 것이다. 읽지 못했으면 알림에 목록 파일 경로와 할 일이 보인다.
- 작업 공간은 읽었는데 연결된 파일을 못 읽거나 2초 안에 못 읽으면 그 탭은 보존한 글을 바뀐 것(●)으로 열고 이유를 그 탭 위 줄에 보인다. 보존은 켠다.
- 입력이 1초 멈추면 저장한다. 저장은 목록과 글이 바뀐 탭의 내용만 쓴다. 탭 고르기·옮기기는 1초 뒤, 새 탭·닫기·열기·저장과 탭의 연결 바꾸기(#123)는 바로 쓴다. 저장이 실패하면 알림을 보이고 5초 뒤(`SAVE_RETRY`) 다시 쓴다. 창을 닫을 때는 저장이 끝나기를 최대 3초(`FLUSH_WAIT`) 기다린 뒤 닫는다. 보존하지 않는 실행이어도 같은 `dadb-io`의 앞선 일(연결 목록, 키체인)을 기다린다.
- 앱이 끝날 때(`on_app_quit`)는 GPUI가 200 ms까지만 기다린다. 이때 돌려주는 future는 메인 스레드 작업이 아니라 작업 스레드가 끝낸다. Windows 로그오프도 이 길로 온다(GPUI가 `WM_ENDSESSION`에서 종료 콜백을 부른다). #61에서 글을 친 직후(저장 지연 1초 전) 자식 세션을 로그아웃해 그 글이 남는 것을 확인했다.

**탭**(#61)
- 탭 줄: 이름(파일 이름, 바뀐 파일은 ●, 파일 없으면 `새 SQL {n}`. n은 열 때 다른 탭이 쓰지 않는 가장 작은 수), 닫기 단추, 끝에 + 단추. 누르면 고르고, 끌어 다른 탭 위에 놓으면 그 자리로 옮긴다. 탭 이름은 고칠 수 없다.
- 단축키(`MainView` 키 문맥이라 대화상자 안에서는 듣지 않는다): Ctrl+N·Ctrl+T 새 탭, Ctrl+O 열기, Ctrl+S·Ctrl+Shift+S 저장, Ctrl+W 탭 닫기, Ctrl+Tab·Ctrl+PageDown 다음 탭, Ctrl+Shift+Tab·Ctrl+PageUp 앞 탭(끝에서 돈다), Ctrl+Shift+PageDown·PageUp 탭 옮기기, Ctrl+Shift+C 커밋, Ctrl+Shift+R 롤백(#63, 위 "수동 커밋"), Ctrl+Shift+H 실행 기록(#64, 위 "실행 기록"), Alt+X 글 전체 실행(#81, 선택·커서와 상관없이 고른 탭 에디터의 모든 문장. 실행 전 확인은 Ctrl+Enter와 같다), Ctrl+Shift+E 실행 계획(#163, 위 "실행 계획"). macOS는 Ctrl 대신 Cmd이고 탭 이동은 Ctrl이다.
- 새로는 새 탭을 연다. 열기는 새 탭에 연다(고른 탭이 빈 `새 SQL`이면 그 탭, 이미 열린 파일이면 그 탭을 고른다). 지금 글을 버리지 않으므로 묻지 않는다. 저장 창에서 다른 탭이 연 파일을 고르면 쓰지 않고 알린다(#124). 한 파일을 두 탭이 가리키면 서로의 글을 덮어쓴다.
- 탭마다 에디터, 결과 패널(결과 탭 포함), 연결된 파일, 쓰는 연결(#62)이 따로다. 마지막 실행(`LastRun`, 연결마다)은 실행한 탭을 들고, 세션 이벤트는 그 실행을 들고 있는 탭의 결과 패널로 간다. 그 탭이 닫혔으면 버린다. 서버 에러 위치로는 실행한 탭의 에디터 커서를 옮긴다.

**연결 하나를 탭들이 나눠 쓴다**(#61, 연결마다 따로다 #62)
- 같은 연결을 쓰는 다른 탭이 연결에서 일하는 중(`QueryState::is_busy`: 첫 응답 대기, 취소 중, 파일로 이어 받기)이면 실행하지 않고 그 탭 이름과 함께 알린다. 사용자가 누르지 않은 다른 탭의 쿼리를 멈추지 않는다.
- 같은 연결을 쓰는 다른 탭이 더 받을 행이 남은 결과를 열어 두기만 했으면 그 결과를 닫고(취소, 받은 행은 남는다) 실행한다. 같은 탭에서 다시 실행할 때와 같다. 닫힌 탭의 알림 줄에 이유가 보인다.
- 결과 전체 메모리 상한(22-10)은 앱 전체에 건다(위 "연결 여러 개"의 결과 메모리 상한).

**파일 열기·저장과 묻기**
- 저장은 연 파일의 줄바꿈과 BOM을 지킨다. 새 파일은 Windows CRLF, 그 밖 LF다. 줄바꿈이 섞였거나 CR만 쓰는 파일은 열 때 그 탭 위 줄에 "저장하면 한 가지로 맞춘다"를 보인다.
- 쓰기는 같은 폴더의 임시 파일에 다 쓴 뒤 바꾼다. Windows에서 있던 파일은 `ReplaceFileW`로 바꿔 접근 권한(DACL), 대체 스트림, 특성, 만든 시각을 지킨다(실패하면 이름 바꾸기). 심볼릭 링크는 링크를 두고 가리키는 파일을 바꾼다. 하드 링크는 끊긴다.
- 탭을 닫을 때 사라질 글이 있으면 묻는다(파일에 연결된 글은 바뀌었을 때, 연결되지 않은 글은 비어 있지 않을 때). [저장]은 저장이 끝나면 닫는다. 그 탭이 실행 중인 쓰기를 들고 있으면 잃는 작업 확인(`취소하고 탭 닫기`)을 거친다. 연결은 그대로라 트랜잭션은 묻지 않는다. 마지막 탭을 닫으면 빈 탭 하나가 남는다.
- 창을 닫을 때는 파일에 연결된 글이 바뀐 탭마다 차례로 하나씩 묻는다. 연결되지 않은 글은 묻지 않고 보존한다. 다만 보존하지 않는 실행(`Off`)이거나 마지막 보존 저장이 실패했으면 글이 남지 않으므로 탭 닫기와 같이 묻는다. [저장 안 함]을 고른 탭은 다음 실행에 파일에 저장된 글로 연다.
- 닫기 확인은 `CloseStep` 차례로 거친다: 바뀐 파일(탭마다) → 잃는 작업(실행 중인 쓰기 #20, 커밋하지 않은 트랜잭션 #35) → 닫기. 묻는 창이 떠 있는 동안 닫기를 다시 눌러도 창을 더 띄우지 않는다.
- 포커스가 아무 데도 없게 되면(포커스가 있던 결과 탭이 바뀌는 등) 고른 탭의 에디터로 돌려준다. 그래야 창 전체 단축키가 듣는다.
- 창에 끌어다 놓은 파일은 차례로 연다(#81, 열기와 같다). 폴더는 파일 스레드에서 가려 "폴더는 열 수 없다"를 알린다.

**인코딩**(#81)
- 판정 순서: UTF-8 BOM → UTF-16 BOM(LE·BE) → BOM 없는 UTF-8 → CP949(`encoding_rs`의 EUC-KR, 곧 windows-949). 어느 것으로도 풀리지 않으면 열지 않는다. BOM 없는 UTF-16은 판정하지 않는다.
- UTF-8이 아니면 에디터 위 줄 파일 이름 옆에 인코딩(`CP949`, `UTF-16 LE`·`BE`)을 보이고, 열 때 "저장도 그 인코딩으로 한다"를 알린다. 저장은 연 인코딩으로 하고, 그 인코딩으로 쓸 수 없는 글자가 있으면 쓰지 않고 그 글자를 알린다. 다른 이름으로 저장해도 같은 인코딩이라, 알림은 그 글자를 지우거나 새 탭에 붙여 넣어 UTF-8로 저장하라고 안내한다(인코딩을 고르는 기능은 없다).
- `encoding_rs`는 실행 파일을 약 241 KB 늘렸다(한도 500 KB, 넘으면 Windows API로 바꾸기로 했었다).

**다른 프로그램의 변경**(#81, #118)
- 열기·저장 때 파일의 수정 시각과 크기(`FileStamp`)를 탭에 둔다. 창이 다시 활성화될 때(모든 파일 탭)와 탭을 고를 때(그 탭) `dadb-files`에서 지금 값을 읽어 비교한다. **감시 스레드는 두지 않는다**(대기 메모리와 스레드를 늘리지 않게). 창을 띄워 둔 채 바뀌면 돌아올 때 안다.
- 고친 내용이 없는 탭은 다시 읽어 바꾸고 "다른 프로그램이 바꾼 파일을 다시 읽었다"를 알린다(글이 같으면 조용히 값만 고친다). 고친 내용이 있는 탭은 글을 두고 알리며 `다시 읽기` 단추를 보인다. 누르면 고친 내용을 버리고 읽는다. 저장하면 먼저 묻는다(아래). 파일이 없어졌으면 알리고 바뀐 것(●)으로 둔다.
- 없는 경로(`NotFound`)는 없어진 것으로 본다. Windows는 빠진 USB 드라이브나 끊긴 공유도 없는 경로로 알릴 수 있어, 기억한 값은 지키고 한 번만 알린다. 파일이 다른 글로 돌아오면 고친 탭처럼 알린다. 그 밖의 이유로 보지 못하면(권한, 시간 초과) 그대로로 본다.
- 결과가 왔을 때 탭이 다른 파일이 됐거나 그사이 저장해 기억한 값이 바뀌었으면 버린다. 판정은 결과가 온 때의 "고친 내용이 있는지"로 다시 해서, 보는 사이에 친 글은 버리지 않는다. 에디터가 아직 없는 되살린 탭은 처음 고를 때 다시 읽으므로 보지 않는다.
- 한 탭은 한 번에 하나만 본다(`checking`). 막힌 네트워크 경로를 보는 일이 창을 오갈 때마다 `dadb-files`에 쌓여 그 뒤의 열기·저장을 더 늦추지 않게 하려는 것이다(#81 최종 검토). 그래도 막힌 경로를 보는 동안에는 그 뒤의 열기·저장이 기다린다(파일 스레드가 하나다).
- **저장하기 바로 전에 확인한다**(#118): 창이 앞에 있는 동안(다른 모니터의 편집기, 백그라운드의 `git pull`) 바뀐 파일은 위의 비교로 알 수 없다. 그래서 쓰는 일(`write_file`)이 같은 파일 스레드 일 안에서 지금 값을 읽어 탭이 기억한 값과 다르면 쓰지 않고(`SaveOutcome::ChangedOnDisk`) 묻는다. 저장, 탭 닫기와 창 닫기의 [저장]이 모두 거친다. 단추는 `취소`, `다시 읽기`(고친 내용을 버리고 하던 닫기를 멈춘다), `다른 이름으로`, `덮어쓰기`다. 묻는 사이 또 바뀌었으면 `덮어쓰기`도 쓰지 않고 다시 묻는다. 없어진 파일은 묻지 않고 다시 만들고, 볼 수 없는 파일은 쓰기를 시도해 그 이유를 알린다.
- **기억한 값은 읽거나 쓸 때만 바꾼다**(#118). 바뀐 것을 알릴 때 본 값은 `ExternalChange::Waiting`에 따로 두어 같은 변경을 되풀이해 알리지 않는다. 알림을 보지 못하고 저장해도 묻게 하려는 것이다. 저장을 잇달아 하면 앞 저장이 쓴 값이 탭에 닿기 전에 뒤 저장이 파일을 보므로, 파일 스레드가 마지막으로 쓴 값(`SqlTab::last_write`)도 우리 것으로 본다.
- 기억한 값은 작업 공간에 남긴다(#118). 고친 탭을 보존한 채 앱이 비정상으로 끝난 사이(로그오프, 강제 종료) 파일이 바뀌었으면 되살릴 때 알리고, 저장할 때 묻는다. 파일의 글이 보존한 글과 같으면 알리지 않는다(파일을 쓴 뒤 목록을 쓰기 전에 앱이 죽은 경우).
- **알려진 한계**: 수정 시각과 크기가 모두 같은 변경은 모른다. 확인과 쓰기 사이의 아주 짧은 틈에 바뀐 파일도 막지 못한다. 앞의 것은 저장할 때마다 파일을 다 읽어야, 뒤의 것은 다른 프로그램도 지키는 잠금이 있어야 막을 수 있다. 1970년 앞이나 2262년 뒤의 시각은 남기지 않아 다시 연 뒤에는 크기만 견준다.
- 에디터 위 줄의 알림은 길면 끝을 줄인다(단추를 밀어내지 않는다). 다 읽으려면 올려 둔다.

## 앱 설정

#84에서 정했다. 정한 이유와 검토한 안은 [Task #84 수행계획서](../plans/task_84.md) 3.3~3.5절에 있다. 설정 화면의 묶음은 `자동완성`과 `정보`(#116)이고, 다른 설정은 묶음을 더해 붙는다. 내보내기 창에서 고른 값(#123)도 이 파일에 둔다.

| 몫 | 하는 일 |
|---|---|
| `dadb-config` `settings.rs` | 설정 타입(`Settings`, `CompletionSettings`, `ExportSettings`, `UpdateSettings`), 읽기(`read_settings`: 값과 쓰지 않는 까닭 `SettingsProblem`), 쓰기(`write_settings`: 임시 파일 뒤 이름 바꾸기). 막히는 호출을 그대로 내놓는다 |
| app `settings.rs` | 앱 전역 값 `AppSettings`(설정과 파일 상태 `SettingsFile`), 읽기·저장 일을 `dadb-io`에 보내기(`load_settings`, `save_settings`) |
| app `settings_dialog.rs` | 설정 대화상자: 왼쪽 묶음 목록(`SettingsSection`: `일반`, `화면`(#189, `settings_dialog/display.rs`), `자동완성`, `SQL 템플릿`(#178, `settings_dialog/snippets.rs`), `단축키`(#188, `settings_dialog/shortcuts.rs`), `정보`), 오른쪽 그 묶음의 항목, [취소]·[저장] |
| app `shortcuts.rs` | 바꿀 수 있는 명령의 표와 키 묶기(아래 "단축키") |
| app `fonts.rs` | 에디터와 결과 표에 쓸 글꼴과 크기, 이 PC의 글꼴 목록(아래 "화면의 모양") |
| app `MainView` | 에디터 위 줄의 `설정` 단추와 Ctrl+,(macOS Cmd+,), 저장 결과에 따라 대화상자 닫기·알리기 |

**파일**: 설정 폴더 바로 아래 `settings.toml`. 형식 버전(8)과 묶음마다 표 하나(`[ui]`, `[completion]`, `[export]`, `[update]`, `[tool_folders]`, `[shortcuts]`, `[display]`), 템플릿마다 `[[snippets]]`다. 형식 1에는 `[export]`가, 형식 2까지는 `[update]`가, 형식 3까지는 `[ui]`가, 형식 4까지는 `[tool_folders]`가, 형식 5까지는 `[[snippets]]`가, 형식 6까지는 `[shortcuts]`가, 형식 7까지는 `[display]`가 없고 그대로 읽는다.

```toml
version = 8

[ui]
language = "system"    # system, ko, en(#152). 바꾸면 다음에 켤 때 적용된다

[completion]
auto_popup = true      # 글자를 칠 때 저절로 띄우기
single_insert = true   # 후보가 하나면 Ctrl+Space로 바로 넣기
keyword_case = "auto"  # auto, upper, lower
table_alias = true     # FROM·JOIN 관계에 별칭 붙이기
space_after = true     # 넣은 뒤 공백 붙이기
functions = true       # 함수·타입 후보

[export]               # 내보내기 창의 처음 값(#123). 창에서 고른 값이 저절로 남는다
format = "csv"         # csv, json, sql, xlsx
separator = "comma"    # comma, semicolon, tab, pipe
encoding = "utf-8-bom" # utf-8-bom, utf-8, cp949

[update]
check = true           # 켤 때 새 버전 확인(#116). 배포 위치가 없는 빌드에서는 쓰지 않는다

[tool_folders]         # 백업 도구를 먼저 찾을 폴더(#171). 드라이버마다 하나. 백업 창에서 고르면 남는다
postgres = 'C:\Program Files\PostgreSQL\16\bin'

[shortcuts]            # 바꾼 단축키(#188). 바꾼 명령만 적는다. 빈 목록은 키를 지운 것이다
"sql.run_all" = ["ctrl-shift-x"]

[display]              # 화면의 모양(#189)
theme = "system"       # system, light, dark
date = "yyyy-mm-dd"    # yyyy-mm-dd, yyyy.mm.dd, yyyy/mm/dd, dd/mm/yyyy, mm/dd/yyyy
digits = "none"        # none, comma(1,234,567), space
editor_font = "D2Coding"  # 글꼴과 크기는 고른 것만 적는다. 크기는 8~32
editor_size = 15
results_size = 16

[[snippets]]           # SQL 템플릿(#178). 기본 템플릿을 고치지 않았으면 적지 않는다. 고치면 목록 전체를 적는다
name = "sf"
about = "모든 열 조회"
body = "SELECT * FROM ${테이블};"
```

- 기본값은 설정이 생기기 전의 동작이다. 파일이 없거나 칸이 없으면 기본값이다.
- **호환 규칙**은 연결 목록과 같다. 칸을 더하면 버전을 올린다. 더 높은 버전, 모르는 칸·값, 깨진 파일, 읽지 못한 파일은 기본값으로 쓰고 그 실행에서 덮어쓰지 않는다. 옛 빌드가 모르는 칸을 지우며 다시 저장하지 않게 하려는 것이다. 설정 화면이 그 까닭을 알리고, 바꾼 값은 그 실행에만 쓴다. 한 번 그런 파일이었으면 실행 중에 파일이 고쳐져도 그 실행에서는 쓰지 않는다(#118). 화면의 값은 파일을 읽지 못해 쓴 기본값에서 나온 것이라 고쳐진 파일의 값을 덮기 때문이다. `layout.toml`과 같은 규칙이다.
- **화면의 언어**(#152): 화면 글은 코드에 한국어와 영어를 나란히 적는다(`dadb-core` `lang.rs`의 `tr!`, `tr_format!`, `Text`). 한쪽을 빠뜨리면 컴파일되지 않고, 두 매크로를 쓰지 않은 한국어 글은 `crates/core/tests/translations.rs`가 찾는다. 쓰는 법은 [화면 문구 쓰기](../manual/ui_copy.md) 5절에 있다.
  - 언어는 창을 열기 전에 한 번 정하고 켜져 있는 동안 바꾸지 않는다. 확인용 환경변수(`DADB_PROBE_LANGUAGE`), 설정, OS 표시 언어 순서로 본다. OS가 한국어가 아니면 영어다.
  - 설정은 시작 스레드가 화면 배치와 함께 읽는다. 창을 여는 스레드에서 파일을 읽지 않는다.
  - 드라이버와 설정 크레이트도 같은 매크로로 글을 만든다. 서버와 OS가 준 오류 글, 로그, 크래시 기록은 옮기지 않는다.
- 실행 기록의 설정(`history/settings.toml`)은 옮기지 않았다. 실패하면 꺼진 쪽으로 두는 규칙(개인정보)이 이 파일(기본값)과 달라서다.

**읽기와 저장**
- 앱이 뜰 때 `dadb-io`에서 읽는다(작업 공간 되살리기 일 뒤에 줄 선다). 읽기 전에는 기본값이고, 기본값이 지금 동작이라 그 사이의 차이는 보이지 않는다. 설정 폴더를 쓸 수 없으면 읽지도 쓰지도 않고, 설정 화면이 그렇다고 알린다.
- [저장]은 먼저 앱 전역 값을 바꿔 열린 모든 에디터에 바로 쓰고, `dadb-io`에서 파일을 다시 읽어 쓸 수 있는 파일일 때만 쓴다(그 사이 더 새 앱이 쓴 파일을 덮지 않는다). 대화상자를 연 뒤 파일이 그렇게 바뀌었으면 닫지 않고 그 사실을 알린다. 쓰기에 실패하면 대화상자를 닫지 않고 그 까닭을 보이며, [저장]으로 다시 쓸 수 있다.
- 처음 읽기가 끝나기 전에 대화상자를 열면 "읽는 중"을 보이고 [저장]을 막는다. 다 읽으면 읽은 값으로 바꾼다. 기본값을 저장해 파일의 값을 덮지 않게 하려는 것이다(최종 검토).
- 읽기가 늦게 끝나도 그 전에 사용자가 저장한 값을 되돌리지 않는다(파일 상태만 바꾼다).
- 설정 화면의 [저장]은 내보내기 값을, 내보내기 창은 자동완성 값을 건드리지 않는다. 처음 읽기가 끝나기 전에 고른 내보내기 값은 남기지 않는다. 파일의 다른 설정을 처음 값으로 덮지 않으려는 것이다(#123).
- 자동완성은 부를 때마다 앱 전역 값을 읽는다. 값은 몇 바이트의 `Copy` 값이다.

**단축키**(#188, `shortcuts.rs`, `shortcuts/keys.rs`)
- 명령 38개를 표(`SPECS`) 하나에 적는다. 파일에 적는 이름, 화면 이름, 기본 키, 듣는 자리(창 전체, 에디터, 결과 표), GPUI 액션이다. 도움말과 안내 글의 키도 이 표에서 읽는다(`with_key`). 새 단축키는 여기에 한 줄을 더한다.
- 고정한 키는 화면마다 묶는다. 화살표, Enter, Esc, Tab, 복사와 붙여넣기, 결과 표의 첫 행과 마지막 행, 트리의 Alt+Enter다. 바꾸면 목록과 창을 다루지 못하게 되거나 다른 앱과 어긋난다.
- 여기서 묶는 키에는 표시(`KeyBindingMetaIndex`)를 단다. 설정이 바뀌면 키맵에서 표시가 있는 것만 빼고 다시 넣는다. GPUI Kit의 키와 고정한 키는 그대로다.
- 실행 키는 에디터에서 GPUI Kit의 제출 액션(`Enter { secondary: true }`)에 묶는다. 한글 조합을 확정한 뒤 실행하는 길이 하나로 남는다. `Ctrl+Enter`를 뺐으면 그 키를 `NoAction`으로 막는다.
- 받지 않는 키: 글자를 넣거나 커서를 옮기는 키, 한글 입력기의 Shift+Space, OS의 키(Alt+F4 등), 앱과 GPUI Kit이 고정해 쓰는 키. 마지막 것은 목록을 따로 두지 않고 키맵에서 표시가 없는 키를 찾아 가린다.
- 같은 자리에서 듣는 두 명령은 한 키를 함께 쓸 수 없어 먼저 쓰던 명령에서 뺀다. 창 전체와 안쪽 자리(에디터, 결과 표)는 함께 쓸 수 있고 안쪽이 먼저다. `Ctrl+S`(파일 저장, 변경 저장)가 그렇다.
- 모르는 명령 이름은 그대로 두고, 읽을 수 없는 키만 있으면 기본 키를 쓴다. 파일을 손으로 고치다 틀려도 명령을 못 쓰게 되지 않는다.

**화면의 모양**(#189, `fonts.rs`, core `value/style.rs`, `theme.rs`)
- 날짜와 숫자의 형식(`DisplayFormat`)은 보이는 글을 만드는 `Value::display_with`에만 넘긴다. 결과 표와 값 패널의 `행` 탭이 쓴다. 복사, 편집, 내보내기, 만든 SQL은 형식을 모르는 길(`write_plain`, 편집 글)을 그대로 쓴다. 바꾼 형식의 글은 DB가 읽지 못하거나 다른 날로 읽을 수 있어서다. 저장 충돌 창도 값을 글자마다 견주는 곳이라 바꾸지 않는다.
- 문자열과 JSON, 배열과 복합 값 안의 날짜와 숫자는 바꾸지 않는다. 소수점, 초 아래 자리, 시간대 오프셋은 어느 형식에서도 숨기거나 바꾸지 않는다.
- 결과 표의 글자 크기를 바꾸면 줄 높이, 열 너비, 셀에 만들 글자 수, 빨리 넘길 때 그리는 막대가 함께 바뀐다(`TextScale`). 열 너비에서 여백과 정렬 표시의 자리(32px)는 글자 크기와 상관없이 같다. 보이는 탭의 표만 맞추고, 가려진 탭은 보일 때 맞춘다.
- 고른 글꼴은 이 PC에 있을 때만 쓴다. Windows의 GPUI는 글꼴을 찾지 못하면 시스템 글꼴 목록을 새로 읽어 약 120 ms 걸린다(#129). 그래서 목록은 글꼴을 골라 둔 때나 설정의 `화면`을 연 때만 백그라운드에서 한 번 읽고, 다 읽기 전에는 기본 글꼴로 그린다.
- 테마는 확인용 환경변수, 설정, OS의 밝게·어둡게 순서로 정한다. 첫 화면부터 맞게 그리려고 언어와 함께 시작 스레드가 읽는다.
- 글자 크기 단축키는 포커스가 있는 쪽(에디터, 결과 표)만 바꾸고 바로 설정 파일에 남긴다. 설정 파일을 다 읽기 전에는 바꾸지 않는다.

**설정 화면**: 켜고 끄기(`Checkbox`)와 고르기(`Select`)가 많고, 글을 치는 칸은 `SQL 템플릿`과 `단축키`의 찾기 칸, 글꼴을 고르는 상자의 찾기 칸뿐이다. 대화상자를 여는 동안 다른 대화상자가 떠 있으면 열지 않는다. 묶음을 더하려면 `SettingsSection`에 한 줄과 오른쪽 내용 하나를 더한다.

## 저장한 작업

되풀이하는 스크립트, 내보내기, CSV 가져오기, 백업에 이름을 붙여 저장하고 다시 실행한다(#179). 검토한 안은 [Task #179 수행계획서](../plans/task_179.md) 3절에 있다.

| 곳 | 맡는 것 |
|---|---|
| `dadb-config` `tasks.rs` | 작업 타입(`SavedTask`, `TaskJob`)과 설정 폴더의 `tasks.toml`. 고칠 때마다 다시 읽어 그 작업만 바꾼다(`change_tasks`) |
| app `task_dialog.rs`, `task_list.rs` | 저장하는 창과 목록 창 |
| app `output_file.rs` | 만들 파일을 고르는 칸과, 실행할 때 그 경로를 정하는 일(`target_path`) |
| app `main_view/tasks.rs` | 저장하고, 연결한 뒤 실행한다 |

- **파일은 목록을 열거나 저장할 때만 읽는다.** 켤 때는 읽지 않는다. 더 새 형식이거나 깨진 파일은 쓰지 않고 이유를 보인다. 연결 목록과 같은 규칙이다.
- **실행은 이미 있는 길로만 한다.** 스크립트와 내보내기는 새 탭에서 `request_run`으로 보낸다. 그래서 읽기 전용, 위험한 SQL 확인, 매개변수 묻기가 에디터에서 실행할 때와 같다. 내보내기는 결과를 표에 받지 않고 파일에 쓴다(`RunOrigin::File`).
- **CSV 가져오기와 백업은 저장한 것을 채운 창을 연다.** 넣을 곳, 앞의 몇 줄, 찾은 도구를 지금 상태로 보고 시작한다. CSV의 칸은 저장할 때의 머리글로 찾는다. 파일의 칸 차례가 바뀌어도 같은 값을 넣고, 없어진 칸은 차례로 대신 잇지 않고 알린다.
- **연결되어 있지 않으면 연결 요청에 작업을 담는다**(`ConnectRequest::task`). 화면에 "기다리는 작업"을 두지 않으므로, 비밀번호 창에서 취소한 작업이 나중에 연결할 때 실행되지 않는다.
- **연결은 번호로 찾는다.** 이름을 바꿔도 이어지고, 연결을 지우면 실행만 막는다. 저장할 때의 이름을 함께 적어 목록에 보인다.
- **비밀값은 적지 않는다.** 파일이 평문이라, 비밀번호로 보이는 값이 든 SQL은 저장하지 않는다. 알아보는 일은 실행 기록이 쓰는 `mask_secrets`가 한다.

## 버전과 새 버전 확인

#116에서 정했다. 정한 이유와 검토한 안은 [Task #116 수행계획서](../plans/task_116.md) 3절에 있다.

| 곳 | 맡는 것 |
|---|---|
| app `build_info.rs` | 버전(`Cargo.toml`), 빌드한 커밋(`DADB_BUILD_COMMIT`, 없으면 `개발 빌드`). 설정 창의 `정보`, 로그의 시작 줄, 크래시 기록이 쓴다 |
| app `update.rs` | 배포 위치 `Source`(빌드할 때 넣는 `DADB_REPOSITORY`), 릴리스 목록에서 새 버전 고르기(`newest`, 순수 함수) |
| app `update/version.rs` | 유의적 버전의 읽기와 비교. 크레이트를 더하지 않는다 |
| app `update/http.rs` | GET 하나. Windows의 `WinHTTP`라 시스템의 프록시와 인증서를 그대로 쓴다. 200이 아니거나, 본문이 4 MiB를 넘거나 20초 안에 다 오지 않으면 에러다. Windows가 아니면 에러를 돌려준다 |
| app `main_view/update_note.rs` | 창이 뜨고 10초 뒤 한 번 확인하고 알린다 |

- **배포 위치가 없는 빌드는 바깥에 접속하지 않는다.** 확인, 알림, `정보`의 켜고 끄기와 링크가 모두 없다. 지금 만드는 빌드가 모두 그렇다.
- 보내는 것은 앱 이름과 버전(User-Agent)뿐이다. 여는 주소는 빌드할 때 넣은 값으로만 만들고, 응답에 든 주소는 쓰지 않는다. 내려받기와 설치는 사용자가 한다.
- 시험판(`-`가 든 버전)을 쓰면 시험판까지, 정식 판을 쓰면 정식 판만 알린다.
- 확인은 스레드 `dadb-update`를 따로 띄워 하고 끝나면 없앤다. 회사 망에서 응답이 늦어도 설정과 파일을 맡은 `dadb-io`가 기다리지 않는다.
- 확인하지 못하면 화면에 보이지 않고 로그에만 남긴다. 설정 파일을 읽지 못했거나 설정 폴더가 없어 껐는지 알 수 없을 때는 확인하지 않는다.
- **확인하는 방법**: `DADB_REPOSITORY`와 `DADB_UPDATE_API`(예: `http://127.0.0.1:8099`)를 넣고 빌드하면 로컬 서버를 GitHub 대신 읽는다. 배포본에는 `DADB_UPDATE_API`를 넣지 않는다.

## 로그와 크래시 기록

#115에서 정했다. 정한 이유와 검토한 안은 [Task #115 수행계획서](../plans/task_115.md) 3절에 있다. app의 `diagnostics` 모듈에 모여 있고, core와 드라이버는 로그를 모른다.

**남기지 않는 것**: 비밀번호·토큰, SQL, 결과 값, 서버가 준 글, 연결의 이름·주소·사용자, 파일의 이름과 경로. 가려내지 않고 **넣을 길을 막는다**.
- 로그는 `Event`(enum)만 받는다. `Copy`라 `String`을 담을 수 없다. 칸은 숫자, 시간, 종류, 코드에 적힌 글뿐이다. 사건을 더할 때도 이 규칙을 지킨다.
- 에러는 `ErrorKind`로 바꿔 남긴다. 우리가 나눈 갈래, SQLSTATE(영문자와 숫자 다섯 자만), DB의 에러 번호, OS의 에러 번호다.
- 라이브러리가 `log`로 남기는 경고는 글을 버리고 모듈과 줄만 남긴다. 같은 자리는 10번까지다.
- 패닉 메시지는 `redact.rs`가 아는 틀(표준 라이브러리, GPUI)에 맞는 부분만 남긴다. 모르는 메시지는 통째로 뺀다.

| 파일(설정 폴더의 `logs/`) | 내용 | 한도 |
|---|---|---|
| `dadb.log`, `dadb.1.log` | 앱의 시작과 끝, 연결, 실행, 저장 실패, 라이브러리의 경고. 한 줄에 하나 | 파일마다 1 MB와 15일. 넘으면 `dadb.1.log`로 옮기고 새로 쓴다 |
| `crash-{시각}-{프로세스}.txt` | 패닉 하나. 버전과 커밋, OS, 스레드, 소스의 자리, 가린 메시지, 바로 앞의 로그 50줄, 호출 스택 | 10개와 30일. 한 번 실행에서 10개까지 |

- **쓰는 길**: `diagnostics::record`는 줄(1천 개)에 넣기만 하고 기다리지 않는다. 스레드 `dadb-log`가 파일에 쓴다. 줄이 차면 버리고 버린 수를 남긴다. 파일은 창이 뜬 뒤에 연다. **셀 그리기와 스크롤에서는 부르지 않는다.** 결과 묶음이 올 때는 행 수만 세고, 실행의 시작과 끝에만 남긴다.
- **크래시 기록**은 패닉이 난 스레드가 바로 쓴다. 처리기는 오래 잡히는 잠금을 쓰지 않고 실패를 무시한다. 처리하다 다시 패닉하면 앱이 바로 죽기 때문이다. Windows의 창 콜백에서 난 패닉은 둘째 패닉이 뒤따르므로, 같은 스레드에서 5초 안에 다시 난 것은 남기지 않는다.
- **알림**: 새 기록의 이름은 `….new.txt`다. 다음 실행이 `dadb-io`에서 `.new`를 떼며 `폴더 열기` 단추와 함께 알린다. 이름을 바꾼 쪽만 알려 앱 둘이 떠도 한 번이다.
- **호출 스택의 함수 이름**은 심볼 파일(`dadb_app.pdb`)이 옆에 있을 때만 나온다. 배포본에는 주소만 남고, 가까운 공개 함수의 엉뚱한 이름(`tree_sitter_json`)이 붙기도 한다. 그래서 실행 파일이 놓인 주소를 함께 적는다. 릴리스마다 심볼 파일을 남겨 두면 이름을 찾을 수 있다.
- **알려진 한계**: 패닉이 아닌 죽음(접근 위반, 스택 넘침, 메모리 부족)은 기록이 없다. 로그에 `app stopped` 없이 다음 `app started`가 오면 그렇게 끝났거나 강제로 끝낸 것이다.
- **확인**: `DADB_PROBE_PANIC=ui`(화면을 그리는 스레드) 또는 `other`(다른 스레드)로 띄우면 창이 뜨고 2초 뒤 일부러 패닉한다. `DADB_CONFIG_DIR`로 임시 설정 폴더를 함께 준다.

## SSH 터널

#29에서 정했다. 정한 이유와 검토한 안은 [Task #29 수행계획서](../plans/task_29.md) 3절과 4절에 있다.

```
에디터 DB 연결 ─▶ SSH 채널(direct-tcpip) ─▶ SSH 세션 1(데이터) ─┐
트리 DB 연결, 두 연결의 취소 ─▶ SSH 채널 ─▶ SSH 세션 2(제어) ───┴▶ SSH 서버 ─▶ DB
```

점프 서버를 두면(#183) 두 세션이 저마다 점프 서버를 차례로 거쳐 SSH 서버에 닿는다.

- **드라이버가 보는 것**: core의 `Tunnel` trait과 바이트 스트림(`TunnelStream`)이다. `dadb-driver-net`의 `dial(target)`이 길(`Route`)에 따라 TCP나 터널로 연결하고, 같은 길로 취소 연결을 여는 `CancelRoute`를 함께 준다. 바로 갈 때의 취소는 본 연결이 붙은 주소로 간다(이름을 다시 찾지 않는다).
- **터널을 쓰는 연결은 터널 없이 연결하지 않는다.** 프로필이 만든 설정은 `Route::Unopened`로 시작하고, app이 터널을 열어 길을 바꾸지 않으면 드라이버가 거절한다. 호스트가 `/…`여도 이 PC의 소켓으로 가지 않는다.
- **로컬 포트를 열지 않는다.** 그래서 DB 호스트 이름으로 TLS를 검증한다("인증서 검증(전체)"가 된다). DB 호스트와 이름 찾기는 SSH 서버 기준이다.
- **SSH 세션이 둘인 까닭**: `russh`는 받은 데이터를 앱이 가져가기 전에 SSH 창을 다시 채운다. 다 받지 않은 결과를 열어 두면 채널 버퍼가 차고 그 세션 전체가 멈춰, 같은 세션의 트리 조회와 취소도 막힌다. 그래서 에디터 연결만 데이터 세션을 쓴다. 업스트림이 흐름 제어를 고치면 세션 하나로 줄일 수 있다([#730](https://github.com/warp-tech/russh/pull/730), [#840](https://github.com/warp-tech/russh/pull/840)).
- **멈춘 동안 살아 있기**(`ssh/src/receive.rs`, `stream.rs`): 채널마다 tokio 작업 하나가 1 MiB까지 받아 쌓고 멈춘다. 멈춘 동안 10초마다 256 KiB를 더 받으며 생존 신호를 보낸다. 완전히 멈추면 서버의 생존 확인(`ClientAliveInterval`)에 답하지 못해 끊긴다. 5분 멈춤에서 쌓이는 상한은 약 14 MiB다(계산값: 받는 작업 8.5, `russh` 채널 버퍼 3, 소켓에서 받아 둔 것 2).
- **시간만으로는 키를 다시 교환하지 않는다**(`rekey_time_limit`, 최종 검토). `russh`의 기본값은 1시간이고, 교환하는 동안 생존 신호가 나가지 않아 멈춘 때와 겹치면 서버가 끊는다. OpenSSH의 기본값도 시간 제한이 없다. 1 GiB마다 하는 교환과 서버가 시작하는 교환은 그대로다. 1 GiB를 받는 때와 멈춤이 겹치면 같은 일이 날 수 있다(드물어 한계로 둔다).
- **소켓은 두 방향 모두 막지 않는다**(`ssh/src/login.rs`의 `buffered`). `russh`는 소켓에 쓰는 동안 읽지 않고, 한 방향이 막히면 반대 방향도 붙잡는 중계가 있다([기록](../troubleshootings/docker_desktop_relay.md)). 세션이 끝나거나 로그인하다 버리면 1초 안팎에 소켓을 놓는다. 남으면 OpenSSH(`PerSourcePenalties`)가 로그인 시간 초과로 세어 이 PC의 주소를 막을 수 있다(최종 검토).
- **수명**: 에디터 연결, 트리 연결, 나가 있는 취소가 모두 없어지면 두 세션을 닫는다. 한쪽 세션이 끊기면 다른 쪽도 닫는다. 쉬는 중에 끊기면 다음 실행에서 알린다. 저절로 다시 잇지 않는다. SSH 생존 확인은 15초 × 3이다.
- **스트림을 버리면** 이미 쓴 것을 보내고(2초까지) 채널을 닫는다. 여는 도중에 버린 채널은 열린 뒤 닫는다. DB 서버에 연결이 남지 않는다.
- **여는 작업은 터널을 약하게 든다**(#72 29-2, `open_stream`). 채널이 열리면 그때 올려 스트림을 만들고, 기다리는 쪽이 없고 터널을 쓰는 곳도 모두 없어졌으면 끝낸다. 강하게 들면 여는 도중에 버린 작업 둘이 서로를 터널을 쓰는 곳으로 세어, SSH 서버가 답할 때까지 세션이 남았다.
- **로그인**: 세션마다 10초. 첫 로그인이 실패하면 두 번째는 하지 않아 실패가 한 번만 남는다. 비밀번호는 `none`으로 받는 방식을 물은 뒤 `password`, 없으면 `keyboard-interactive`(글자를 숨기는 질문 하나)로 한다. 개인 키는 OpenSSH, PEM, PKCS#8, `.ppk`이고 RSA는 SHA-2로만 서명한다. 로그인에 쓴 비밀값은 두 번째 로그인이 끝나면 버린다(처음 보는 서버를 확인하는 동안에는 다시 연결하려고 app이 든다). 대화상자에 친 값은 대화상자를 닫으면 폼과 함께 버려진다(#72, 위 "메모리의 비밀값").
- **로그인 상태**(#72 29-3, `LoginState`): 세션마다 원자 값 하나(`대기`, `로그인`, `끝남`)를 둔다. 로그인 작업은 인증 뒤 `대기 → 로그인`, 끊김 알림(`disconnected`, 처리기 `Drop`)은 `대기 → 끝남`을 `compare_exchange`로 바꾸고, 먼저 바꾼 쪽이 결과를 정한다. 끊김이 먼저면 로그인 실패(`SshFailure::Other`, `인증 직후 SSH 서버가 연결을 끊었다`. 서버에는 닿았으므로 "호스트와 포트를 확인한다"가 붙는 `Unreachable`이 아니다), 나중이면 터널 끊김이다. `russh`는 인증 성공을 알린 뒤 같은 차례에 끊김도 처리할 수 있어 둘의 차례에 기대지 않는다. 전에는 인증 직후 끊긴 세션을 아무도 알리지 않아, 제어 세션이면 취소할 수 없는 연결이 됐다.
- **호스트 키**: `{설정 폴더}/known_hosts`와 `~/.ssh/known_hosts`를 읽고, 새 키는 앞의 파일에만 쓴다. 저장된 종류의 키를 먼저 요구하고, 저장된 키가 있는데 같은 것이 없으면 종류가 달라도 바뀐 것으로 보고 연결하지 않는다. 처음 보는 호스트는 지문을 보이고 묻는다. 확인을 끄는 설정은 없다. `@cert-authority`와 와일드카드 줄은 보지 않는다. SHA-1 `ssh-rsa` 서명은 받지 않는다.
  - `@revoked`(#72 29-1): 그 줄의 키는 호스트 패턴과 상관없이 철회된 키로 본다. 서버가 그 키를 내밀면 묻지 않고 거절한다(`SshFailure::RevokedHostKey`). 같은 키의 보통 줄이 있어도 그렇다. `OpenSSH`는 패턴이 맞는 `@revoked` 줄만 보지만(`@revoked *`로 모두에 건다), 철회된 키는 어느 호스트에서든 믿을 수 없다.
  - 철회된 키의 종류는 먼저 요구하지 않는다. 그 키의 보통 줄은 저장된 키로 세어, 철회된 키만 저장된 호스트가 다른 키를 내밀면 바뀐 키로 보고 연결하지 않는다(`OpenSSH`와 같다). 처음 보는 키로 물으면 키가 털린 호스트에서 중간자가 확인 창을 띄울 수 있다(#72 최종 검토).
- **에러**: `ConnectError::Ssh(SshFailure)`. 화면 문구는 `app/src/tunnel.rs`의 `ssh_failure_text`다. SSH 서버가 DB에 닿으려고 9초 넘게 기다리면(방화벽이 패킷을 버리는 경우) `dial`이 `TargetUnreachable`로 끝낸다. 드라이버의 연결 제한(10초)이 먼저 걸리면 어디서 막혔는지 알릴 수 없다.
- **SSH 에이전트**(#183, `ssh/src/agent.rs`): Windows에서는 OpenSSH 에이전트의 파이프와 Pageant를 차례로 보고, 그 밖에서는 `SSH_AUTH_SOCK`의 소켓을 쓴다. 연결할 때만 찾는다. 키를 하나씩 내밀어 서버가 받겠다고 한 것에만 서명을 청한다. 서버는 거절한 키를 세다가 끊으므로(`MaxAuthTries`) 첫 로그인에서 통한 키를 두 번째 로그인에서 먼저 내민다. 확인 창이나 보안 키는 사람을 기다리므로 에이전트로 인증하는 동안의 제한은 60초다(`AGENT_TIMEOUT`). 에이전트 전달은 하지 않는다. 서명은 모두 이 PC에서 한다. 에이전트에 있는 SSH 인증서는 내밀지 않는다.
- **점프 서버**(#183, `ssh/src/login.rs`의 `Login`): 다섯까지 거친다. 앞 서버의 포워딩 채널을 다음 서버의 소켓으로 쓴다. 데이터 세션과 제어 세션은 저마다 이 길을 처음부터 따로 만든다. 점프 서버의 세션을 나눠 쓰면 데이터가 막힐 때 그 세션이 함께 막혀 취소가 나가지 못한다. 그래서 점프 서버에도 로그인이 둘이다. 채널을 쓰는 동안 점프 서버의 세션을 들고 있다가 함께 놓는다.
  - 서버마다 호스트 키를 따로 확인한다. 처음 보는 서버가 둘이면 거치는 순서대로 하나씩 묻고, 비밀값은 다시 묻지 않는다. 확인하지 않은 점프 서버 너머로는 아무것도 보내지 않는다.
  - 점프 서버에서 난 실패는 그 주소와 함께 `SshFailure::AtJump`에 담는다. 호스트 키의 실패는 이미 주소를 담아 감싸지 않는다.
- **범위 밖**: 보안 키 파일(`sk-` 키는 에이전트로만), OTP, `~/.ssh/config`, 에이전트에 있는 SSH 인증서와 목적지를 제한한 키, 측정 모드 연결의 SSH.

### SOCKS5 프록시

#184에서 정했다. 정한 이유와 검토한 안은 [Task #184 수행계획서](../plans/task_184.md)에 있다.

- **프록시도 `Tunnel`이다**(`ssh/src/proxy.rs`). 드라이버, 백업 도구에 내주는 포트, 취소 연결은 SSH 터널에서 쓰던 길을 그대로 쓴다. 프로필이 만든 설정은 여기서도 `Route::Unopened`로 시작해, 프록시를 빠뜨리고 바로 연결하지 않는다. SSH와 달리 세션이 없어 DB 연결마다 프록시에 새로 연결한다.
- **SSH와 함께 쓰면** 이 PC → 프록시 → (점프 서버 →) SSH 서버 → DB다. `SshConfig::proxy`로 넘기고, SSH의 두 세션이 저마다 프록시로 첫 서버에 닿는다.
- **이름은 프록시가 찾는다.** DB나 SSH 서버의 호스트 이름을 이 PC에서 찾지 않고 그대로 보낸다. IP 주소로 적은 것은 주소로 보낸다. TLS와 SSH 호스트 키는 프록시가 아니라 원래 호스트 이름으로 확인한다.
- **인사는 직접 만든다**(`ssh/src/socks.rs`, 새 크레이트 없음). 로그인하지 않는 방식과 사용자·비밀번호 방식(RFC 1929)만 내민다. 계정이 있을 때만 뒤의 것을 내밀고, 프록시가 내밀지 않은 방식을 고르면 끊는다. 비밀번호는 암호화되지 않는다(연결 창에 알린다).
- **시간**: 프록시에 연결해 답을 받을 때까지 8초다. 드라이버의 제한(10초)보다 짧아 어디서 막혔는지 알릴 수 있다.
- **에러**: `ProxyFailure`가 닿지 못함, SOCKS5가 아님, 로그인이 필요함, 로그인 거절, 프록시가 목적지에 닿지 못한 이유를 가린다. `ssh -D`는 목적지에 닿지 못하면 답 없이 끊으므로, 연결을 청한 뒤의 끊김은 이유를 모르는 거절로 알린다.
- **범위 밖**: SOCKS4, HTTP 프록시, GSSAPI 로그인, 앱 전체에 거는 프록시. 명명된 인스턴스는 포트를 UDP로 찾으므로 프록시와 함께 쓸 수 없다.

## 안전 장치

#20에서 정했다. 정한 이유와 검토한 안은 [Task #20 수행계획서](../plans/task_20.md) 3절과 4절에 있다. 판별은 core의 순수 함수가 하고, 화면은 그 결과로 할 일을 정한다.

**위험한 SQL 판별**(`dadb_core::sql_check`)
- 직접 짠 토크나이저로 주석, 문자열(`'…'`, `E'…'`), 따옴표 식별자, 달러 따옴표를 한 덩어리로 묶고 최상위 `;`로 문장을 나눈다.
  - 그 안의 단어는 키워드로 보지 않는다.
  - 닫히지 않은 문자열·주석은 입력 끝까지로 본다. 줄 주석은 줄바꿈(LF나 CR)에서 끝난다.
  - `BEGIN ATOMIC … END` 함수 본문(PostgreSQL 14+) 안의 `;`에서는 나누지 않는다. 본문 안의 `CASE … END`도 센다(#22). 그래서 본문의 `UPDATE` 같은 문장은 따로 판별하지 않는다(함수를 만들 뿐 실행하지 않는다).
  - 빈 줄은 문장 구분이 아니다(#22).
  - 1 MB SQL 판별에 약 11~14 ms(release)다.
- **실행할 문장 고르기**(#22): `split_statements`가 위 나누기로 문장 범위를 돌려주고, `statements_to_run(sql, selection, dialect)`가 실행할 문장들을 고른다.
  - 선택이 있으면 선택한 글자만 나눈다(문장 중간부터 골라도 고른 그대로).
  - 선택이 없으면 커서가 있는 문장 하나다. 문장 영역(첫 토큰부터 끝 `;`까지) 안이면 그 문장이고, 두 영역에 걸치면 앞 문장이다. 문장 사이나 마지막 문장 뒤면 바로 앞 문장, 첫 문장 앞이면 첫 문장이다.
  - 화면은 아래 판별을 **보낼 문장에만** 한다. 에디터의 다른 문장에 위험한 SQL이 있어도 묻지 않는다.
- `client_copy(sql, dialect)`(#22): 클라이언트와 데이터를 주고받는 `COPY … FROM STDIN`·`TO STDOUT`을 찾는다(`binary` 형식의 `TO STDOUT`은 `BinaryToStdout`, UTF8이 아닌 `ENCODING`은 `OtherEncodingToStdout`, #82). PostgreSQL 드라이버가 `FROM STDIN`과 글자로 풀 수 없는 `TO STDOUT`을 보내기 전에 막고, `TO STDOUT`을 결과로 받을지 정하는 데 쓴다.
- `copy_layout(sql)`·`copy_source_query(sql)`(#82, `sql_check/copy.rs`): 처음 찾은 `COPY … TO STDOUT`의 출력 모양(`CopyLayout`: text·csv 선택지, 읽지 못한 선택지면 줄 통째, `binary`, UTF8이 아닌 `ENCODING`. 서버는 그 인코딩으로 바꿔 보낸다)과 같은 열을 내는 조회(`COPY (쿼리)`는 그 쿼리, `COPY t (a, b)`는 `SELECT a, b FROM t`). 새 문법 `WITH ( … )`과 옛 문법(`CSV`, `HEADER`, `DELIMITER 'c'` 등)을 읽는다. 줄 풀기는 `decode_copy_line`(`copy_out.rs`)이다. `COPY t TO STDOUT`과 `COPY (읽기 쿼리) TO STDOUT`은 읽기 문장이다(읽기 전용 연결에서 실행된다).
- `server_view_sql(sql, dialect, columns, view, zone)`(#82, #159, `sql_check/server_view.rs`): 결과를 서버에서 다시 정렬하고 거를 글(`ServerSql`). 문장 하나인 `SELECT`·`VALUES`·`TABLE`과 이들을 본문으로 하는 `WITH`만 `SELECT * FROM (\n문장\n) AS dadb_result WHERE … ORDER BY 열번호 ASC|DESC`로 감싼다(`can_query_on_server`). 줄을 바꿔 감싸 끝 줄 주석이 `)`를 삼키지 않는다. 건 것이 없으면 문장 그대로다.
  - 감싸지 않는 문장: `SELECT … INTO`, 괄호 안의 쓰기, 행을 잠그는 `FOR UPDATE`·`FOR SHARE` 등(MySQL `LOCK IN SHARE MODE` 포함), `EXPLAIN`·`SHOW`·`PRAGMA`·`COPY`, 문장 여럿, MySQL에서 이름이 겹치는 열(서버가 거절한다). SQL Server는 `SELECT`만 감싸고, 이름이 없거나 겹치는 열과 감싼 조회 안에 쓸 수 없는 절(`TOP`·`OFFSET` 없는 `ORDER BY`, `FOR XML`·`FOR JSON`, `OPTION`, `WITH`)이 있으면 감싸지 않는다.
  - 조건의 열은 `dadb_result."이름"`으로 가리킨다. SQLite는 별칭이 없고 이름이 맞지 않는 큰따옴표를 글자로 읽어 에러 없이 틀린 결과를 준다. 이름이 겹치는 열의 조건은 옮기지 않는다.
  - `=`·`≠`와 크기 조건은 열의 타입으로, `포함`은 화면 글자에 가깝게 바꾼 글자로 견준다. 열 종류마다의 규칙은 [Task #159 수행계획서](../plans/task_159.md) 3.2절에 있다. 앱 안의 거르기(`RowFilter`)와 다른 행이 걸릴 수 있으면 `ServerMatching::DatabaseRules`다. 네 드라이버의 `server_filter_matches_app_filter`(SQL Server는 `server_sorts_and_filters`)가 열 종류와 조건마다 두 결과를 견준다(`crates/core/tests/common/server_filter.rs`).
  - 시간대가 있는 열은 날짜로 견주는 조건만 옮긴다. 서버가 만드는 글자는 세션의 시간대를 따라 화면 글자(PC의 시간대)와 다르다. 날짜는 PC의 시간대로 읽어 UTC 차이를 붙여 보낸다.
  - 서버가 그대로는 견주지 못하는 열은 바꿔서 견준다(#168에서 찾았다). PostgreSQL의 enum·`citext`·`"char"`는 `text`로, `money`는 `numeric`으로, `oid`는 `bigint`로 바꾼다. MySQL·MariaDB에서 영문이 아닌 글을 `포함`으로 찾으면 열을 `utf8mb4`로 바꾼다. `latin1` 열은 한글과 견줄 수 없어 서버가 거절한다.
- `server_count_sql(sql, dialect, columns, filters, zone)`(#160): 같은 문장을 감싸 행 수를 세는 글(`SELECT COUNT(*) FROM (…) AS dadb_result WHERE …`)이다. SQL Server는 21억 행을 넘을 수 있어 `COUNT_BIG(*)`이다.
- `changes_session(sql, dialect)`(#160, `sql_check/session_state.rs`): 다른 연결에서는 보이지 않는 세션 상태를 바꾸는 문장이 있는지. 임시 테이블, `SET`·`USE`·`RESET`, `set_config(…)`, `ATTACH` 등이다. 트랜잭션의 설정과 지역 변수는 뺀다. 프로시저나 함수 안에서 바꾸는 것은 알 수 없다.
- `source_relation(statement, dialect)`(#83, `sql_check/source.rs`): 문장 하나가 관계 하나만 읽으면(`SELECT … FROM <이름> [[AS] 별칭] [WHERE …]`, `TABLE <이름>`) 그 이름 글자를 쓴 그대로(따옴표·스키마 포함) 돌려준다. 조인, 쉼표, 서브쿼리, 함수, `UNION`, `WITH`, `VALUES`, `FROM` 없는 `SELECT`, 여러 문장이면 `None`이다. SQL `INSERT` 내보내기의 테이블 이름 처음 값이다.
- `find_risks(sql, dialect)`는 `Risk { kind, statement, at, target }`을 문장 순서대로 돌려준다. `statement`는 그 문장의 바이트 범위, `at`은 위험한 키워드(`UPDATE`·`DELETE`·`DROP`·`TRUNCATE`·`DO`, 열 지우기와 파티션은 `ALTER TABLE` 안의 `DROP`·`TRUNCATE`, MySQL `PREPARE … FROM '…'`은 문자열 안)의 바이트 위치(#75), `target`은 쓴 그대로의 대상 이름이다.

  | `RiskKind` | 잡는 경우 |
  |---|---|
  | `UpdateWithoutWhere`, `DeleteWithoutWhere` | 같은 깊이에 `WHERE`가 없는 `UPDATE`·`DELETE`. 서브쿼리 안의 `WHERE`는 세지 않는다 |
  | `Drop`, `Truncate` | 문장을 시작하는 `DROP`(모든 객체), `TRUNCATE` |
  | `DropColumn` | `ALTER TABLE … DROP [COLUMN]`. `DROP CONSTRAINT`, `DROP DEFAULT`·`NOT NULL`·`IDENTITY`·`EXPRESSION`은 아니다 |
  | `DoBlock` | 본문에 `UPDATE`·`DELETE`·`DROP`·`TRUNCATE` 단어가 있는 `DO` 블록. 본문 안의 문자열·달러 따옴표(동적 SQL `EXECUTE '…'`)까지 본다 |

  - 규칙을 적용하는 시작점은 다섯 곳이다.
    - 문장의 처음
    - `WITH` 뒤 본문 문장
    - `UPDATE`·`DELETE`·`WITH`로 시작하는 괄호 묶음(CTE 본문, `COPY (…)`)
    - `PREPARE … AS` 뒤
    - 실행하는 `EXPLAIN ANALYZE`(영국식 `ANALYSE` 포함) 뒤
- `is_read_only_sql`: 모든 문장이 읽기 문장인지. 읽기 문장은 `INTO` 없는 `SELECT`, `VALUES`, `TABLE`, `SHOW`, 실행하지 않는 `EXPLAIN`, 이들을 본문으로 하는 `WITH`다. 실행 중인 문장이 쓰기인지 볼 때 쓴다.
- `lifts_read_only`: 읽기 전용을 푸는 문장인지. 두 경우를 본다.
  - `SHOW`가 아닌 문장에 `transaction_read_only`가 들어 있다. 문자열 안도 본다.
  - `READ WRITE`가 이어서 나온다.
- **한계**
  - 함수·프로시저 호출 안의 쓰기와 트리거·룰의 쓰기는 잡지 못한다.
  - `MERGE`는 잡지 않는다. 늘 `ON` 조건이 있어 "WHERE 없는" 문장이 아니다.
  - 판별은 PostgreSQL 기본값 `standard_conforming_strings = on`을 기준으로 한다.
  - 그래서 운영 DB는 읽기 전용 연결로 막는다.
- **방언**: `Driver::dialect()`가 알려 주고 화면은 넘기기만 한다. `SqlDialect::Postgres`, `SqlDialect::MySql`(MySQL과 MariaDB, #27), `SqlDialect::Sqlite`(#28), `SqlDialect::SqlServer`(#76), `SqlDialect::ClickHouse`(#185)가 있다.
- **MySQL 방언**(#27, [수행계획서](../plans/task_27.md) 3.9절): MySQL 기본 `sql_mode`(백슬래시 이스케이프 켬, `ANSI_QUOTES` 끔)를 기준으로 한다. 낱말 나누기는 `core/src/sql_check/lexer/mysql.rs`다.
  - 문자열 `'…'`·`"…"`(백슬래시 이스케이프, 겹친 따옴표, `_utf8mb4'…'`·`X'…'`·`B'…'`·`N'…'` 접두어), 백틱 식별자, 주석 `#`·`-- `·`/* */`. 실행 주석(`/*! … */`, `/*!80000 … */`, MariaDB `/*M! … */`)은 서버가 실행하므로 안을 코드로 판별한다.
  - 저장 프로그램(`CREATE PROCEDURE|FUNCTION|TRIGGER|EVENT`의 `BEGIN … END`, MariaDB `BEGIN NOT ATOMIC`) 안의 `;`에서는 나누지 않는다. 문장을 시작하는 그냥 `BEGIN`은 트랜잭션 시작이다.
    - 본문 모드는 `CREATE`·`ALTER` 바로 다음 객체 종류가 그 넷일 때만 켠다(`creates_program`, #75). 사이의 `OR REPLACE`, `AGGREGATE`, `DEFINER = 사용자`(`'u'@'h'`, `u@h`, `CURRENT_USER()`)와 실행 주석 표시는 건너뛴다. 그래서 `CREATE TABLE event (begin INT, …)` 뒤의 문장도 나눈다.
    - 본문을 여는 `BEGIN`은 괄호 밖이어야 하고(`PROCEDURE p(begin INT)`), `.` 뒤의 이름(`NEW.end`)은 블록 단어로 세지 않는다.
  - 위험 SQL 종류는 같고 `DoBlock`은 없다. 여러 테이블 `UPDATE`·`DELETE`도 같은 깊이의 `WHERE`로 본다. `ALTER TABLE … DROP PARTITION`은 `Drop`, `TRUNCATE PARTITION`은 `Truncate`다(#75). 다른 파티션 작업(`ANALYZE PARTITION` 등)은 묻지 않는다. `PREPARE 이름 FROM '…'`은 문자열 안을 판별하고 `FROM @변수`는 판별하지 못한다.
  - `DESCRIBE`·`DESC`는 MySQL에서 `EXPLAIN`과 같은 낱말이라 같이 본다. `DESC t`는 읽기 문장이고, `DESC ANALYZE DELETE …`는 뒤 문장을 실행하므로 판별한다(최종 검토). 읽기 전용을 푸는 문장에 `tx_read_only`가 더해진다.
  - 잘못 나눠도 서버가 문법 오류로 거절할 뿐이다. 드라이버가 다중 문장을 켜지 않기 때문이다(아래 "MySQL 드라이버의 연결과 실행").
  - 따옴표(`quote_identifier`)는 `[A-Za-z_][A-Za-z0-9_$]*`이고 예약어가 아니면 그대로, 아니면 백틱이다. 대문자도 그대로 둔다. 예약어는 MySQL 8.4·9.7과 MariaDB 11.8·12.3 예약어의 합집합(`core/src/ident/keywords.rs`), 자동완성 키워드는 네 서버 `information_schema.KEYWORDS`의 합집합이다. 통합 테스트가 네 서버에서 확인한다.
  - 자동완성의 이름 비교(`same_name`)는 ASCII 대소문자를 가리지 않는다. 미리 보기 SQL은 ``SELECT * FROM `db`.`t` LIMIT 200;``이다.

- **SQLite 방언**(#28, [수행계획서](../plans/task_28.md) 3.8절): SQLite 3.54.1의 토크나이저와 문법을 따른다. 낱말 나누기는 `core/src/sql_check/lexer/sqlite.rs`다.
  - 문자열 `'…'`(백슬래시 이스케이프 없음)·`X'…'`, 식별자 `"…"`·`` `…` ``·`[…]`, 주석 `--`(`\n`까지)·`/* */`(중첩 없음). 파일 앞의 BOM은 공백이다.
  - `CREATE [TEMP|TEMPORARY] TRIGGER`의 `BEGIN … END` 안의 `;`에서는 나누지 않는다. 본문은 `;` 바로 뒤의 `END`에서 닫힌다.
  - 위험 SQL 종류는 같고 `DoBlock`과 `Truncate`는 문법에 없다. `EXPLAIN`·`EXPLAIN QUERY PLAN`은 실행하지 않는다. 값 없이 쓴 `PRAGMA`와 `table_info(…)` 같은 조회용 `PRAGMA`는 읽기 문장이고, 값을 넣는 `PRAGMA`와 `optimize`·`wal_checkpoint` 등은 쓰기다.
  - `lifts_read_only`는 늘 거짓이다(아래 읽기 전용 연결).
  - 잘못 나눠도 드라이버가 둘째 문장이 든 SQL을 실행하지 않고 거절한다(아래 "SQLite 드라이버의 연결과 실행").
  - 따옴표는 `"…"`이고 그대로 두는 글자는 MySQL과 같다. 예약어 73개와 자동완성 키워드 147개는 내장한 SQLite에서 뽑았고 드라이버 테스트가 맞는지 본다. 이름 비교는 ASCII 대소문자를 가리지 않는다.

- **SQL Server 방언**(#76, [수행계획서](../plans/task_76.md) 3.2~3.3절): 낱말 나누기는 `core/src/sql_check/lexer/sqlserver.rs`, 문장 나누기와 판별은 `core/src/sql_check/tsql.rs`다.
  - 문자열 `'…'`·`N'…'`(백슬래시 이스케이프 없음), 식별자 `[…]`(안의 `]]`)·`"…"`, 주석 `--`·`/* */`(겹친다), `@변수`, `#임시`. 줄 전체가 `GO [숫자]`면 구분 줄이다(문자열과 주석 안은 아니다). 이 줄은 서버에 보내지 않는다.
  - **문장 나누기**: T-SQL은 `;`를 쓰지 않아도 되고 변수는 배치 안에서만 산다. 그래서 나누면 뜻이 달라지는 곳을 묶는다.
    - `GO` 줄, `;`, "빈 줄 + 문장을 시작하는 예약어"에서 나눈다. `IF…ELSE`·`BEGIN…END`·`TRY…CATCH`는 한 덩어리이고, `CREATE`·`ALTER` `PROCEDURE`·`FUNCTION`·`TRIGGER`·`VIEW`는 배치 끝까지다.
    - 변수와 커서를 선언한 문장부터 그 이름을 마지막으로 쓰는 문장까지 한 문장이다. `RETURN`이 있으면 배치 끝까지, `GOTO`가 있으면 배치 전체다. `MERGE`는 끝의 `;`까지 보낸다(없으면 서버가 10713으로 거절한다).
    - `GO 숫자`는 고른 영역에서 실행하면 그만큼 되풀이한다(상한 10,000번).
  - 위험 SQL 종류는 같고 `DoBlock`은 없다. `;` 없이 이어 쓴 문장도 하나씩 본다(`DELETE FROM t`가 다음 문장의 `WHERE`를 빌려 오지 않는다). `EXEC ('…')`와 `sp_executesql N'…'`은 문자열 안도 본다.
  - **낱말의 경계는 서버와 같아야 한다.** `1ROLLBACK`은 서버에서 `1`과 `ROLLBACK`이고, U+00A0이나 U+3000도 공백이다. 다르게 나누면 위험한 문장을 놓친다. 그래서 자리 18곳에 유니코드 글자를 하나씩 넣어 서버에 물어보고, 서버가 `ROLLBACK`을 실행한 글을 core도 모두 막는지 통합 테스트로 본다(`separators_match_the_server`).
  - `lifts_read_only`는 읽기 전용 머리글(아래)에서 빠져나갈 수 있는 문장에서 참이다.
    - `ROLLBACK`, `SET NOEXEC`·`SET FMTONLY`(다음 배치의 머리글이 실행되지 않게 한다).
    - 허용 목록(조회만 하는 시스템 프로시저)에 없는 프로시저. `EXEC` 없이 부르는 것도 본다. 스키마가 `sys`·`dbo`이거나 없을 때만 시스템 프로시저로 본다.
    - 읽을 수 없는 SQL을 실행하는 `EXEC`·`sp_executesql`: 변수에 든 글, 서버가 다르게 읽는 글자열(`\` 뒤의 줄바꿈을 지운다. `N` 없는 글자열의 ASCII 밖 글자를 바꾼다).
    - 다른 서버로 보내는 글: 네 부분 이름(`서버.DB.스키마.이름`)의 `EXEC`, `EXEC … AT`, 조회로 읽히지 않는 글을 넘긴 `OPENQUERY`·`OPENROWSET`.
  - 따옴표는 `[…]`이고, 보통 글자이면서 예약어가 아닌 이름은 그대로 둔다. 미리 보기 SQL은 `SELECT TOP (200) * FROM dbo.[Order];`다.
  - `CREATE`·`ALTER` `PROCEDURE`·`FUNCTION`·`TRIGGER`·`VIEW`는 앞뒤의 주석까지 보낸다(#77). 서버가 만든 글을 통째로 저장하므로, 첫 낱말부터 보내면 위에 적은 머리말이 저장할 때마다 사라진다. 커서가 그 본문 안일 때 문장을 넣으면 앞에 `GO` 줄을 붙인다.
- **ClickHouse 방언**(#185, [수행계획서](../plans/task_185.md)): 낱말 나누기는 `core/src/sql_check/lexer/clickhouse.rs`다. 26.12에서 확인했다.
  - 문자열 `'…'`(백슬래시 이스케이프, `''`)·`x'…'`·`b'…'`·`$태그$…$태그$`, 식별자 `` `…` ``·`"…"`(백슬래시 이스케이프), 주석 `--`·`//`·`# `·`#!`·`/* */`(겹친다). `{이름:타입}`은 서버의 매개변수라 건드리지 않고 `:이름`만 앱의 매개변수다. `?`는 연산자다.
  - `ALTER TABLE … DELETE`와 `UPDATE`를 `DELETE`와 `UPDATE`로 본다. 문법이 `WHERE`를 반드시 쓰게 해 `WHERE 1`처럼 늘 참인 조건도 `WHERE` 없는 것으로 본다.
  - `WITH … SELECT`와 `FROM t SELECT …`는 읽기 문장이다.
  - 함수와 타입 이름은 대소문자를 가린다. 자동완성과 정리가 이름의 대소문자를 바꾸지 않는다.
  - **트랜잭션이 없다**(`has_transactions`가 거짓). 화면은 DB의 이름을 보지 않고 이 값으로 수동 커밋과 셀 편집을 뺀다. 테이블을 만들고 고치는 화면은 `DesignFeature::Tables`로 뺀다.
- **MySQL `DELIMITER`**(#76, 27-7): 줄 처음의 `DELIMITER 글자`를 구분 줄로 알아듣고 서버에 보내지 않는다. 그 뒤로는 그 글자에서 나눈다.

**읽기 전용 연결**(`ConnectionConfig.access`)
- 드라이버는 DB가 쓰기를 거절하게 걸고, 걸렸는지 확인하지 못하면 `ConnectError::ReadOnlyNotApplied`로 실패한다. 쓰기가 되는 연결을 조용히 돌려주지 않는다.
- **PostgreSQL**
  - 시작 매개변수 `options=-c default_transaction_read_only=on`을 넘긴다.
  - 연결 직후 `SHOW transaction_read_only`가 `on`인지 본다. 연결 시간 제한 안에서 한다.
  - 쓰기는 서버가 `25006`으로 거절한다. 화면은 서버 문구를 그대로 보인다.
- **MySQL/MariaDB**(#27)
  - 인증한 뒤 `SET SESSION TRANSACTION READ ONLY`를 보내고 `SELECT @@SESSION.transaction_read_only`가 1인지 본다(MariaDB 11.1 앞은 이 변수가 없어 1193이면 `tx_read_only`로 본다. MySQL은 8.0.3부터 반대로 그 이름이 없다). MySQL에는 시작 매개변수처럼 연결과 함께 거는 길이 없어 `SET`으로 건다. 그래서 `SET TRANSACTION READ WRITE` 같은 문장으로 풀 수 있고, core `lifts_read_only`가 보내기 전에 막는다.
  - 쓰기는 서버가 1792(SQLSTATE `25006`)로 거절한다. 네 버전(MySQL 8.4·9.7, MariaDB 11.8·12.3)에서 `INSERT`·`UPDATE`·`DELETE`·`REPLACE`, `CREATE`·`ALTER`·`DROP TABLE`, `TRUNCATE`, `CREATE`·`DROP DATABASE`, `CREATE TEMPORARY TABLE`, `CREATE USER`·`GRANT`가 거절되는 것을 확인했다.
  - **한계**: 서버 관리 문장 `SET GLOBAL`·`SET PERSIST`·`FLUSH`는 막지 않는다. MariaDB는 `SELECT … INTO OUTFILE`로 서버에 파일을 쓸 수 있다(MySQL은 기본 `secure_file_priv`가 막는다). 저장 프로그램 안에서 푸는 것은 막지 못한다. 새 연결의 기본 사용자가 `root`라 권한이 넓다.
- **SQLite**(#28)
  - 파일을 읽기 전용으로 열고(`SQLITE_OPEN_READ_ONLY`) `sqlite3_db_readonly`로 확인한다. SQL로 풀 수 없다. DML, DDL, `PRAGMA user_version`·`journal_mode` 바꾸기, `VACUUM`, `ANALYZE`와 `ATTACH`한 DB의 쓰기가 에러 8로 거절되는 것을 테스트로 고정했다.
  - **한계**: 임시 테이블 쓰기는 된다(DB 파일은 그대로다). `VACUUM INTO '경로'`는 새 파일을 만든다. WAL 모드 DB는 읽기 전용으로 열어도 옆에 `-wal`·`-shm` 파일이 생기고 닫은 뒤에도 남을 수 있다.
- **SQL Server**(#76, `read_only.rs`)
  - 세션 단위로 쓰기를 거절하게 하는 설정이 없다(`ApplicationIntent=ReadOnly`는 가용성 그룹의 길 안내일 뿐이다). 그래서 배치마다 앞에 머리글을 붙여 트랜잭션을 **커밋할 수 없는 상태**(`XACT_STATE() = -1`)로 만든다. 머리글은 먼저 `NOEXEC`와 `FMTONLY`를 끈다. 그 상태에서는 서버가 로그에 쓰는 모든 일을 3930으로 거절하고 읽기는 그대로 한다. 머리글은 사용자의 첫 줄과 같은 줄이라 서버가 알리는 줄 번호가 맞는다.
  - 연결할 때 머리글이 듣는지(`SELECT XACT_STATE()`가 -1) 보고, 아니면 `ReadOnlyNotApplied`다.
  - 빠져나가는 길은 셋이다: `ROLLBACK`(프로시저와 글자열 안의 것도), 머리글을 건너뛰게 하는 `NOEXEC`·`FMTONLY`, 다른 서버로 보내는 글. 위 `lifts_read_only`로 막는다. 화면이 놓치면 바로 써지므로 **드라이버도 보내기 전에 같은 검사를 한다.** 그래서 사용자가 만든 프로시저는 조회용이어도 읽기 전용 연결에서 부를 수 없다.
  - 쓰기와 우회 47가지(DML, DDL, `SELECT INTO`, 프로시저, 변수에 든 SQL, 연결된 서버 등)가 모두 막히고 데이터가 그대로인 것을 2017·2022·2025에서 테스트로 고정했다.
  - **한계**: `BEGIN TRAN`·`COMMIT`도 거절된다(이미 커밋할 수 없는 트랜잭션 안이다). `SET SHOWPLAN_…`을 켤 수 없다(배치에 혼자 있어야 한다). `CHECKPOINT`, `RAISERROR … WITH LOG`, `DBCC FREEPROCCACHE`는 실행된다(데이터는 바꾸지 않는다). `SELECT NEXT VALUE FOR`는 시퀀스의 번호를 쓴다(롤백해도 돌아오지 않는다). 에러에는 읽기 전용이라 거절됐다는 힌트를 붙인다.
- **`SET`으로 걸지 않는 이유**(PostgreSQL): `SET`으로 건 값은 `RESET ALL`·`DISCARD ALL`로 풀린다. PgBouncer 트랜잭션 풀링에서는 다른 서버 연결로 넘어가지 않는다. 시작 매개변수로 건 값은 둘 다에서 남는다.
- **연결 풀러**: 시작 매개변수를 버리는 풀러(PgBouncer `ignore_startup_parameters = options`)를 거치면 확인에서 걸려 연결이 실패한다. 실패하는 쪽으로 둔 것은 의도다.
- **권한 경계가 아니다**: 실수를 막는 장치다. 다른 도구나 의도적인 우회는 막지 못한다. 진짜로 막으려면 DB 계정 권한을 쓴다.

**운영 표시**(`ConnectionTag`, `dadb-config`)
- 지금 값은 없음과 운영이다.
- 운영 연결은 두 곳에 보인다.
  - 목록: 이름 앞에 `운영`을 붙인다.
  - 작업 영역: 고른 탭의 연결이 운영 연결에 연결된 동안 에디터 위에 빨간 띠를 둔다. 문구는 `운영 · {이름} · 읽기 전용` 또는 `쓰기 가능`이다. 다른 탭을 고르면 바로 따른다(#62).
- 편집 대화상자에서 운영을 켜면 읽기 전용과 수동 커밋도 켜진다(끌 수 있다, 수동 커밋은 #63). 확인 규칙은 바꾸지 않는다.
- 목록의 읽기 전용 연결은 연결 대상 앞에 `읽기 전용 · `을 붙인다. 패널 폭에서 긴 연결 대상은 끝이 잘리기 때문이다.
- 상태 줄과 띠는 고른 탭의 연결에서 연결할 때의 값을 보이고, 목록은 저장된 값을 보인다. 둘이 다르면 패널에 "다시 연결하면 반영된다"를 보인다.
- **색**(#60): 태그·띠·위험 SQL 확인 창의 태그는 테마의 `danger`로 칠한다. 앱은 OS의 밝게·어둡게를 따르는데, 기본 어두운 테마의 `danger_foreground`는 그 바탕에서 대비가 약 1.75:1이라 글자색은 `theme::danger_text`가 고른다(대비 4.5:1 미만이면 테마의 바탕색·글자색 가운데 대비가 큰 쪽). 두 테마 모두 거의 검은 글자다(밝게 5.26:1, 어둡게 7.16:1). 위험 단추(`Button::danger`)는 옅은 빨강 바탕에 빨강 글자라 밝은 테마에서 약 2.9:1이었다. 테마를 정할 때마다 `theme::fix_danger_button`이 보통·올림·누름 바탕 모두에서 4.5:1이 될 때까지만 글자색을 옮긴다(#124).

**실행 전 확인**(app `run_guard.rs`, `confirm_dialog.rs`)

```
Ctrl+Enter ─▶ check_run(SQL, 방언, 접근 방식, 실행 중인 SQL)
               ├ Go ──────────────────────────────▶ 보낸다
               ├ Blocked(읽기 전용을 푸는 문장) ────▶ 보내지 않고 상태 줄에 알린다
               └ Ask ─▶ 실행 중인 쓰기 확인 ─▶ 위험한 SQL 확인 ─▶ 보낸다(이전 실행은 이때 취소)
                          └ 계속 기다림: 멈춤      └ 취소·Esc: 멈춤(이전 실행은 그대로)
```

- 읽기 전용 연결은 확인 창을 띄우지 않는다. DB가 거절한다.
- **실행 중인 쓰기**
  - 언제: 취소 버튼이 보이는 동안 그 SQL이 읽기 문장이 아니면 묻는다.
  - 묻는 경우: 다시 실행, 탭을 다른 연결로 옮김(연결, 연결 선택 상자, #62), 다시 연결, 끊기, 연결된 항목 삭제, 탭 닫기, 창 닫기
- **커밋하지 않은 트랜잭션**(#35)
  - 언제: 연결의 트랜잭션 상태 칸이 `InTransaction`이나 `Failed`일 때. 실패한 트랜잭션도 묻는다. `ROLLBACK TO SAVEPOINT`로 앞의 변경을 되살릴 수 있기 때문이다. 쓰기를 했는지는 보지 않아, 읽기만 한 트랜잭션에서도 묻는다.
  - 묻는 경우: 다시 연결, 끊기, 연결된 항목 삭제, 창 닫기. 다시 실행, 탭 닫기, 탭을 다른 연결로 옮기기는 그 연결이 그대로라 묻지 않는다(#62부터. 트랜잭션은 연결 행에 보인다). 다만 그때 실행 중인 문장을 취소하면 트랜잭션이 실패하는 경우(PostgreSQL 트랜잭션 안, 읽기 포함)는 묻는다(#63 최종 검토).
  - 실행 중이면 그 문장 앞의 상태다. 예를 들어 실행 중인 `COMMIT`이 끝나기 전에는 트랜잭션 안으로 보고 묻는다.
- **잃는 작업 확인 창**(`run_guard::losing_work`, `confirm_dialog::open_losing_work_confirm`): 위 둘을 한 창에 한 줄씩 적는다. 둘 다 해당해도 창은 한 번 뜬다.
  - 트랜잭션이 있으면 제목 `커밋하지 않은 트랜잭션`, 버튼 [돌아가기]·[롤백하고 연결]·[롤백하고 닫기]다. 실행 중인 쓰기만이면 지금처럼 [계속 기다림]·[취소하고 …]다.
  - 연결을 바꿀 때는 비밀번호를 묻기 전에 묻는다.
  - 연결된 항목 삭제는 이미 있는 삭제 확인 창에 줄을 더한다. 잃는 것이 있으면 그 창도 Enter로 지우지 않는다.
- **상태 줄**: 수동 커밋이면 `· 수동 커밋`(#63), 트랜잭션이 열려 있으면 `· 트랜잭션 안`, 실패했으면 `· 실패한 트랜잭션(ROLLBACK 필요)`을 끝에 붙인다. 세션 이벤트를 받을 때마다 칸을 읽어 맞춘다.
- **미리 보기**(#75, 20-8): 위험한 SQL 확인 창은 문장의 앞 3줄을 보인다. 위험한 키워드(`Risk::at`)가 그 밖에 있으면(긴 `WITH` 뒤의 `DELETE` 등) 첫 줄, `…`, 그 키워드 줄을 보이고, 뒤에 줄이 더 있으면 `…`를 붙인다(`run_guard::risk_preview`).
- **확인하는 동안 연결이 바뀌면 보내지 않는다.** 확인 창에는 확인할 때의 연결 이름이 보인다. 그사이 기다리던 연결 요청이 끝나 연결이 바뀌면 [실행]을 눌러도 보내지 않는다.
- **Enter로 실행하지 않는다.**
  - GPUI Kit 대화상자는 Enter를 `on_ok`로 보낸다. 그래서 위험한 SQL 창과 잃는 작업 창의 `on_ok`는 아무것도 하지 않고 창을 닫지 않는다.
  - 실행·취소는 버튼으로만 한다.
  - 창이 포커스를 쥐므로 Ctrl+Enter도 에디터에 닿지 않는다.
- **측정 모드**: 측정 모드 연결은 읽기·쓰기이고 표시가 없다. `MainView::run`은 확인 없이 보내는 길로 남아 측정 모드가 쓴다.

## 결과 타입

`dadb-core`의 결과 타입이다(#7에서 정했다). 드라이버는 이 타입으로 결과를 넘기고, 결과 표는 이 타입을 그린다. 정한 이유와 검토한 안은 [Task #7 수행계획서](../plans/task_7.md) 3.2~3.5절에 있다.

**`Value`**: 셀 하나의 값. 셀이 많으므로 한 값을 24바이트 이하로 둔다(테스트로 고정). 만든 뒤 바뀌지 않으므로 문자열과 바이트는 `Box<str>`, `Box<[u8]>`로 든다.

| 변형 | 담는 것 |
|---|---|
| `Null`, `Bool(bool)`, `Int(i64)`, `Float(f64)` | 기본 값. `i64`에 안 들어가는 정수(MySQL 부호 없는 64비트 등)는 `Decimal`로 넣는다 |
| `Decimal(Box<str>)` | 정밀도를 지키려고 문자열로 둔다. DB의 출력 형식과 같은 문자열이다(PostgreSQL 드라이버는 바이너리에서 만든다) |
| `Text(Box<str>)`, `Json(Box<str>)`, `Bytes(Box<[u8]>)`, `Uuid([u8; 16])` | 문자열, JSON 문서, 바이트열, UUID |
| `Date`, `Time`, `Timestamp`, `TimestampTz`, `TimeTz`, `Interval` | 직접 정의한 newtype. 아래 표 |
| `Inet(Inet)` | IPv4·IPv6 주소, 접두사 길이, `inet`/`cidr` 구분(#21) |
| `Array(Box<Array>)` | 차원(하한, 길이)과 원소 `Value`들(행 우선)(#21) |
| `Range(Box<Range>)`, `Multirange(Box<[Range]>)` | `Empty`이거나 하한·상한(`Unbounded`, `Inclusive(Value)`, `Exclusive(Value)`)(#21) |
| `Composite(Box<[Value]>)` | 복합 타입(행) 값. 필드 순서대로 담는다(#21) |
| `Other(Box<str>)` | 따로 다루지 않는 타입의 표시 문자열. 드라이버가 만든다. 바이너리로 받는 드라이버는 DB가 만든 문자열을 얻을 수 없어서, PostgreSQL 드라이버는 `(macaddr)`처럼 타입 이름을 넣는다. 다루는 타입이 늘 때 변형을 더한다 |

| 날짜·시간 타입 | 표현 | 표시 형식 |
|---|---|---|
| `Date(i32)` | 1970-01-01부터의 일 수. 천문 연도(0년 = 기원전 1년) | `2026-11-21`, 기원전은 `0044-03-15 BC` |
| `Time(i64)` | 자정부터의 100나노초 눈금, `24:00:00`까지(#76) | `13:45:30.12`(끝의 0은 뺀다) |
| `Timestamp { micros, nanos }` | 시간대 없는 날짜·시각, epoch부터의 마이크로초와 그 아래 나노초 자리. 나노초로만 세면 먼 연도가 `i64`를 넘는다(#76, #185) | `2026-11-21 02:02:53.123456`, 그 아래 자리가 있으면 `.1234567`, `.123456789` |
| `TimestampTz { micros, nanos, offset_minutes }` | UTC 기준 epoch부터의 시각과, DB가 값마다 저장하는 오프셋(SQL Server `datetimeoffset`, #76) | 값에 오프셋이 있으면 그 오프셋으로, 없으면 PC 시간대로 바꿔 붙인다: `2026-11-21 11:02:53.123456+09`, `+05:30`, `+00:19:32`(아래 "시간대") |
| `TimeTz { time, offset_seconds }` | 하루 안의 시각과 값에 든 UTC 오프셋 | `12:00:00+09`. PC 시간대로 바꾸지 않는다 |
| `Interval { months, days, micros }` | 월, 일, 마이크로초를 따로 둔다(서로 바꾸지 않는다) | PostgreSQL 기본 형식(`IntervalStyle = postgres`): `1 year 2 mons 3 days 04:05:06.5`, `-1 days +02:00:00`, `infinity` |

외부 날짜 크레이트(chrono, time)를 쓰지 않는다. 드라이버가 자기 타입에서 바꿔 넣는다. PostgreSQL의 `infinity` 같은 특수 값은 `Other`로 넣는다.

**표시 문자열**: `Value::display_text(max_chars, zone)`가 셀에 보여 줄 문자열을 만든다. 결과 표는 화면에 그리는 셀에만 이 함수를 부른다.
- `NULL`, `true`/`false`, `NaN`, `Infinity`, `-Infinity`처럼 쓴다.
- 길이가 정해지지 않은 값(문자열, 소수, JSON, 바이트, 배열·범위·복합)은 `max_chars`글자에서 자르고 `…`를 붙인다. 배열·범위·복합은 그 글자 수에 닿으면 원소를 더 문자열로 바꾸지 않는다. 원소가 아주 많은 배열도 보이는 만큼만 바꾼다.
  - 최상위 문자열은 글자 묶음(grapheme cluster)으로 센다. 결합 문자와 NFD 한글이 글자 중간에서 잘리지 않는다(#23). 배열 등 안의 문자열은 글자(`char`)로 센다.
- 제어 문자와 줄 구분 문자(U+2028, U+2029)는 공백 하나로 바꾼다. 방향 제어 문자(U+202A~U+202E, U+2066~U+2069)는 그리지 않는다. 보이는 순서를 바꿔 다른 값처럼 보이게 할 수 있어서다(#23). 바이트는 `\x0102...` 형식이다.
- 복사와 CSV는 `Value::write_plain`을 쓴다. 자르지 않고 제어 문자를 바꾸지 않으며, NULL은 아무것도 쓰지 않는다. 그 밖은 `display_text`와 같은 꼴이다(#23). JSON·SQL `INSERT`·XLSX(#83, `export/json.rs`·`sql.rs`·`xlsx.rs`)는 수·불린·NULL과 형식이 따로 다루는 값(JSON 열, 바이트열, 엑셀 날짜)만 형식에 맞게 쓰고, 그 밖은 이 글자다.
- 배열·범위·복합은 PostgreSQL `array_out`·`range_out`·`multirange_out`·`record_out`과 같은 꼴이다. 원소 글자는 그 타입의 출력 함수를 따른다. 그래서 원소 불린은 `t`/`f`이고(최상위는 `true`/`false`), 따옴표·이스케이프 규칙도 서버와 같다(`{"a b",NULL}`, `(1,"x""y")`, `[1,5)`).

**시간대**(#21): `TimestampTz`는 `zone`(`UtcOffsetSource`: UTC 시각 → 그때의 UTC 오프셋)으로 바꿔 보인다. 배열·범위·복합 안의 값도 같다. core는 시간대 DB를 갖지 않는다.
- app은 PC(OS) 시간대를 넣는다. chrono `Local`로 조회한다. GPUI Kit 1.0부터는 GPUI가 chrono를 쓰지 않아 앱만 쓴다(#129).
- 한 시간 단위로 캐시한다. 서머타임 전환이 든 시간(정시가 아닌 전환 포함)은 캐시하지 않는다. 캐시는 결과마다 새로 만들어, PC 시간대를 바꾸면 다음 실행부터 반영된다.
- 세션의 `TimeZone`은 표시에 영향을 주지 않는다. 서버가 만든 문자열(`now()::text`)은 세션 기준이라 같은 결과에서 기준이 다를 수 있다. 오프셋이 붙어 있어 구분할 수 있다.
- Windows는 IANA보다 과거 서머타임 기록이 적다. 오래된 날짜(예: 한국의 1987~88년 서머타임)의 오프셋이 PostgreSQL과 다를 수 있다.
- 정한 이유와 검토한 안은 [Task #21 수행계획서](../plans/task_21.md) 3.2절, 4.1~4.2절에 있다.

**`ColumnInfo`**: 열 이름, DB 타입 이름, 값 종류(`ColumnKind`), 출처(`origin`, #70). `ColumnKind`는 그 열의 값이 주로 오는 `Value` 변형이고 드라이버가 정한다. 화면은 DB 타입 이름이 아니라 이것으로 열 너비와 정렬을 정한다. 그래서 DB를 더해도 화면을 고치지 않는다. NULL과 특수 값(예: `date`의 `infinity`)은 다른 변형으로 올 수 있다. 출처는 아래 "셀 편집"이다. 결과마다 `Arc<[ColumnInfo]>` 하나로 들고 행이나 프레임마다 복사하지 않아, 출처로 커진 크기(열마다 수십 바이트)는 스크롤에 영향이 없다.

**`ResultChunk`**: 결과 행 몇백~천 개를 행 우선으로 펼친 `Vec<Value>` 하나와 열 수. 묶음마다 할당이 한 번이다. 열 수가 0이거나 값 개수가 열 수의 배수가 아니면 만들 수 없다(`ResultError`).

**`ResultRows`**: 열 정보와 받은 묶음을 모아 두고 행 번호로 셀을 찾는다(`cell(row, col)`). 묶음 크기는 달라도 된다. 결과 표는 이 저장소만 본다. 드라이버의 `ResultStream`이 넘긴 묶음을 여기에 붙인다.
- 묶음은 `Arc`로 들어 `clone`이 값을 복사하지 않는다. 받은 행을 정렬 작업과 내보내기 쓰는 작업에 넘길 때 쓴다(#23).
- `sorted_order(col, direction)`이 정렬 순서를 만든다(위 "결과 표").

## PostgreSQL 드라이버의 연결과 실행

#22에서 정했다. 정한 이유와 확인은 [Task #22 수행계획서](../plans/task_22.md) 3.4~3.6절, 3.10절과 [7단계 보고서](../working/task_22_stage7.md) 2절에 있다.

- **TCP 연결은 드라이버가 직접 맺는다**(`net.rs`, `Config::connect_raw`). 호스트의 주소를 차례로 시도한다. TCP 연결이 실패할 때만 다음 주소로 간다(tokio-postgres는 주소마다 TLS와 인증까지 해 보고 넘어간다, #75). 소켓에는 nodelay와 keepalive(OS 기본 간격, 주요 OS 모두 2시간)를 건다. 연결한 주소를 기억해 취소 요청을 같은 곳으로 보낸다. tokio-postgres는 연결한 주소를 공개하지 않는데, 호스트 이름을 다시 조회하면 다른 주소(예: `localhost`의 `::1`)로 먼저 가서 Windows에서 약 2초를 기다린다. Unix 소켓(`/`로 시작하는 호스트, Linux·macOS)도 드라이버가 `{호스트}/.s.PGSQL.{포트}`를 맺고, 취소 요청도 그 소켓으로 보내 서버가 처리한 뒤에 돌아온다(#35). 모든 길을 드라이버가 맺으므로 tokio-postgres의 `connect_timeout`은 쓰지 않고, 연결 전체에 10초 제한을 둔다.
- **트랜잭션 상태는 소켓에서 엿본다**(#35, `ready.rs`). tokio-postgres(0.7.18)는 서버가 응답마다 보내는 `ReadyForQuery`의 상태 바이트(`I`·`T`·`E`)를 받고 버린다. 그래서 드라이버가 맺은 스트림을 감싸 읽은 바이트에서 메시지 경계를 따라가며 그 바이트만 본다.
  - 본문은 길이만큼 건너뛰어 메시지 머리만 본다. 10만 행을 받는 시간은 바꾸기 전과 같다(5단계 보고서).
  - 평문 연결은 소켓 층에서, TLS 연결은 복호화된 층(`TrackedTlsConnect`가 감싼다)에서 본다. 소켓 층은 `SSLRequest`의 답이 `S`면 보기를 멈춘다. 바로 TLS로 시작하는 협상(`sslnegotiation=direct`)은 쓰지 않는다(단위 테스트로 고정).
  - tokio-postgres는 받은 메시지를 처리하기 전에 소켓에서 읽으므로, 결과가 끝나 호출이 돌아올 때 상태는 이미 기록되어 있다.
  - **에러는 예외다.** 서버는 에러 응답을 바로 내보내고 `ReadyForQuery`는 그 뒤에 보낸다. 그래서 서버 에러(취소 포함)를 돌려주기 전에 그 요청의 `ReadyForQuery`를 최대 1초 기다린다.
    - 기다리는 것은 "마지막 에러 응답 뒤의 `ReadyForQuery`"다. 관찰기는 에러 응답의 머리도 세고, `ReadyForQuery`를 받으면 그때까지 센 에러에 답이 왔다고 적는다.
    - 요청 뒤 처음 온 `ReadyForQuery`를 기다리면 틀린다. 버린 결과의 남은 응답이나, `prepare`가 읽지 않고 남긴 응답(tokio-postgres의 `prepare`는 `RowDescription`까지만 읽는다)의 `ReadyForQuery`가 그 사이에 닿기 때문이다(최종 검토에서 찾음).
    - 서버는 에러 뒤 `Sync`까지 받은 것을 버리고 `ReadyForQuery`를 보낸다. 그래서 에러 응답 다음의 `ReadyForQuery`가 그 요청의 답이다.
    - 로컬에서는 둘이 한 번에 읽혀 기다리지 않는다. 테스트는 에러 뒤의 상태를 늦게 넘기는 프록시로 이 경우를 만든다.
  - 메시지가 될 수 없는 길이를 보면 더 보지 않고 기다리지도 않는다. 앞으로의 상태를 알 수 없으므로 칸은 "트랜잭션 안"으로 둔다(#54). 연결을 버리기 전에 묻고, 오래 열린 결과를 취소하지 않고 받아서 버리는 쪽이다. 지금까지 본 일은 없다.
- **수동 커밋**(#63): 수동이면 `execute`가 트랜잭션 밖(`I`)이거나 상태를 모를 때(경계를 잃음) `BEGIN`을 먼저 보낸다(`begins_implicitly`인 문장만). 실패한 트랜잭션에서는 보내지 않는다. 바꾸기는 칸만 바꾼다(서버에 보낼 것이 없다).
  - **행 수가 없는 명령**(53-1): 관찰기가 64바이트 이하의 `CommandComplete` 본문을 읽어, 행 수를 싣지 않는 태그(`COMMIT`, `BEGIN`, `CREATE TABLE`, `SET` 등)를 응답 주기마다 적는다. 그 주기의 명령은 `rows_affected: None`이다. 행 수를 싣는 태그는 `INSERT`, `UPDATE`, `DELETE`, `SELECT`, `MERGE`, `COPY`, `FETCH`, `MOVE`다.
  - **읽기 끝**(35-3): 관찰기가 읽기 끝(0바이트)이나 소켓 에러를 보면 기다림을 깨우고 앞으로 기다리지 않는다.
- **트랜잭션 안의 읽기 앞에 저장점을 둔다**(#122, `read_point.rs`). 서버는 트랜잭션 안의 문장이 취소되면 트랜잭션 전체를 실패시킨다. 그래서 취소하지 못하고 큰 결과의 남은 행을 끝까지 받아서 버렸고, 사용자가 누른 취소는 트랜잭션을 잃었다. 이제 읽기 앞에 `SAVEPOINT dadb_read`를 두고, 취소되면 `ROLLBACK TO SAVEPOINT`로 그 읽기만 되돌린다.
  - **대상**: 되돌려도 잃을 것이 없는 읽기뿐이다(core `is_undoable_read`). 읽기 문장이고, 행을 잠그지 않고, 부르는 함수가 모두 아는 내장 함수(자동완성 목록에서 `set_config`, `pg_cancel_backend`, `pg_terminate_backend`를 뺀 것)여야 한다. 사용자 함수가 쓴 것이나 잡은 잠금은 되돌리면 조용히 사라지므로, 모르면 저장점을 두지 않는다. 뷰, 연산자, 형 변환 뒤의 함수와 내장 함수와 이름이 같은 사용자 함수(`log(text)`)는 SQL만 보고 알 수 없다. 그런 읽기가 쓴 것은 그 읽기를 취소하면 함께 되돌아간다.
  - **보내는 때**: `BEGIN`(수동 커밋), `SAVEPOINT`, `RELEASE`를 문장 앞에서 한 번에, 준비(`prepare`)와 이어 보내 왕복을 늘리지 않는다. 저장점은 읽기마다 새로 두고, 다음 문장 앞에서 먼저 푼다. 그래서 저장점은 늘 가장 안쪽에 있어 사용자의 저장점과 섞이지 않고, 쓰기와 `SET TRANSACTION`, 이미 끝난 읽기는 저장점 밖에 남는다. 트랜잭션 밖의 문장에는 아무것도 보내지 않는다.
  - **되돌리는 때**: 취소 에러를 돌려주기 전이다(`end_read`). 늦게 닿은 취소에 걸리면 세 번까지 한다. 취소 뒤의 상태가 1초(`SETTLE_LIMIT`) 안에 오지 않으면 취소는 먼저 돌려주고, 다음 문장 앞에서 그 상태를 끝까지 기다려 되돌린다. 세션이 되돌리는 도중에 `next_chunk`를 버려도 에러가 결과 스트림에 남아 다음 호출이 이어서 끝맺는다(`end_failed`). 다 받지 않았거나 끝맺지 못하고 놓은 결과는 다음 문장 앞에서, 실패한 까닭을 가리지 않고 되돌린다(`before_send`). 사용자가 보지 못한 에러로 커밋을 막지 않는다. 사용자가 본 에러(0으로 나누기 등)는 PostgreSQL 그대로 트랜잭션을 실패로 둔다.
  - **한계**: 취소 요청이 5초(세션의 `CANCEL_WAIT`) 넘게 늦으면 다음 문장에 걸릴 수 있다. 그 문장이 쓰기면 에러가 보이고 트랜잭션이 실패한다. 관찰기가 메시지 경계를 잃은 연결은 저장점으로 되돌리지 못한다(서버가 규약을 지키면 생기지 않는다).
  - **상태 칸**: 되돌릴 수 있는 읽기가 도는 동안 관찰기는 실패를 칸에 바로 쓰지 않고 붙잡는다(`ReadyLog::hold_failure`). 되돌리는 왕복 하나 동안 화면이 실패로 깜박이지 않는다. 드라이버는 서버가 알린 상태(`server_status`)를 본다.
  - 검토한 안(포털, SQL 커서)은 [Task #122 수행계획서](../plans/task_122.md) 3절에 있다.
- **실패한 트랜잭션의 COMMIT은 태그로 안다**(#53, `ready.rs`). 서버는 실패 상태의 `COMMIT`·`END`를 에러 없이 롤백하고 `CommandComplete` 태그 `ROLLBACK`을 보낸다. tokio-postgres는 태그에서 영향받은 행 수만 꺼내므로(숫자가 아니면 0) 성공한 COMMIT과 구별되지 않는다.
  - 관찰기는 길이가 `ROLLBACK\0`과 같은 `CommandComplete`만 본문을 견주고, 응답 주기(`ReadyForQuery`까지)마다 그 태그가 있었는지 적는다. 태그 없는 주기는 앞 주기의 값을 지운다. 경계를 잃은 연결은 "없음"이다.
  - 드라이버는 열 없는 결과를 `ReadyForQuery`까지 받은 뒤 마지막 주기를 본다. 서버는 응답을 요청 순서대로 보내므로 앞 주기(버린 결과의 남은 응답, prepare)는 이미 끝났고, 마지막 주기가 이 문장의 실행 주기다. 태그가 `ROLLBACK`이고 문장이 커밋 문장이면 `CommitRolledBack`이다. `ROLLBACK`·`ABORT`·`ROLLBACK TO SAVEPOINT`, 실패 상태의 `PREPARE TRANSACTION`도 같은 태그를 내지만 커밋 문장이 아니라 `Done`이다.
  - 문장 앞뒤의 상태 칸으로는 알 수 없다. 결과를 연 채 다시 실행하면 세션이 열린 결과를 버리고 취소한 직후 COMMIT을 보내는데, 취소로 실패 상태가 됐다는 응답이 아직 닿지 않아 칸이 "트랜잭션 안"일 수 있다. 테스트는 늦게 넘기는 프록시로 이 경우를 본다(`commit_after_cancelled_result_is_rolled_back`).
  - 받는 시간은 `main`과 차이가 편차 범위다(번갈아 6번씩 잰 중앙값 377.1 ms → 382.1 ms, 회마다 앞서는 쪽이 바뀜, 10만 행).
- **취소 요청은 서버가 처리한 뒤에 돌아온다.** tokio-postgres의 `cancel_query`는 패킷을 쓰고 닫기만 하고 돌아와, 평문 연결에서 다음 쿼리가 늦게 닿은 취소에 멈췄다(실제 앱에서 20회 중 18회). 드라이버는 `cancel_query_raw`에 직접 맺은 스트림을 넘기고, 그 스트림의 `shutdown`이 서버가 연결을 닫을 때까지 읽어서 버리게 한다. PostgreSQL은 취소 요청을 받은 프로세스가 대상 백엔드에 신호를 보내고 끝나면서 연결을 닫는다. 쓰기를 먼저 닫지 않는다(중간의 포트 포워딩이 일찍 닫을 수 있다). 전체에 10초 제한을 둔다. 로컬 컨테이너에서 취소 요청은 중앙값 6~8 ms다.
  - 받기를 멈춰 서버가 보내다 기다리는 큰 결과(`ClientWrite`)도, 취소한 뒤 이어 읽으면 남은 행을 다 받기 전에 취소로 끝나고 상태는 그대로다(`large_result_is_not_read_ahead`).
  - `RETURNING` 행은 다르다. 서버는 문장을 끝까지 실행해 행을 모아 둔 뒤 보내고, 보내는 동안에는 취소를 받지 않는다. 결과는 끝까지 오고 문장은 커밋된다(#54, `returning_rows_ignore_cancel_while_sending`).
- **놓은 결과가 끝난 뒤에 보낸다**(#75, 27-12). tokio-postgres는 끝까지 읽지 않고 놓은 결과의 남은 응답을 연결 작업이 버리게 두고 새 요청은 곧바로 보낸다. 그래서 결과 스트림(`PgResultStream`, `PgCopyStream`)이 끝까지 읽기 전에 버려지면 `ReadyLog::abandon`에 적고, 다음 `execute`는 빈 단순 질의(`""`) 하나의 답을 기다린 뒤 취소 표시를 본다. 서버는 요청 순서대로 답하므로 그 답이 오면 앞 결과는 끝났다. 놓은 결과가 없으면 왕복이 늘지 않는다.
  - 값 해석 실패처럼 클라이언트에서 난 에러로 끝난 결과도 놓은 결과로 적는다(`note_read_error`). 서버는 남은 행을 아직 보낸다. 서버 에러·취소·끊김으로 끝난 결과는 서버에서도 끝났다.
  - 문장 앞의 왕복(`BEGIN`, prepare, money 소수 자리, `COPY`의 열 이름 준비) 뒤 보내기 직전에 표시를 다시 본다(`refuse_if_requested`). 그 사이 백엔드는 쉬고, 서버는 쉬는 백엔드에 닿은 취소를 무시한다.
  - 놓은 스트림을 연결에 남겨 다음 호출이 읽게 하는 길은 쓰지 않는다. tokio-postgres는 응답 채널에 한 칸만 두어, 아무도 읽지 않는 스트림이 남으면 연결 작업이 멈추고 메타데이터 조회 같은 다른 호출도 함께 멈춘다.
- **끊긴 까닭**(#75, 21-10): 실행 중에 FATAL·PANIC을 받으면 그 메시지를 `ServerClosed`에 담는다. 쉬는 연결을 서버가 끊으면(관리자 종료, `idle_session_timeout`) tokio-postgres는 그 에러를 연결 작업의 결과로만 알리고 다음 호출은 까닭 없는 `closed`를 받는다. 그래서 연결 작업을 띄울 때 결과의 서버 메시지를 `Heard`에 남기고, 에러를 바꿀 때(`query_error`, 취소 핸들이 든다) 함께 본다.
- **서버 메시지**(#155): 연결 작업이 `Connection::poll_message`로 비동기 메시지를 꺼내 `Notice`를 메시지 칸에 넣는다(`error.rs`의 `Heard`가 끊긴 까닭과 함께 든다). 이름표는 서버의 등급(`NOTICE`, `WARNING`)이고 `DETAIL`·`HINT`를 다음 줄에 붙인다. 응답은 온 순서대로 읽으므로 문장이 끝난 때에는 그 문장의 메시지가 모두 칸에 있다. 받을 등급은 사용자가 `SET client_min_messages`로 정한다.
- **읽기 전용 확인 중 끊김**(#75, 20-7): `SHOW transaction_read_only`가 연결 끊김(입출력, `closed`, FATAL)으로 실패하면 연결 실패(`Unreachable`, 서버 에러면 `Rejected`)다. `ReadOnlyNotApplied`(연결 풀러 안내)는 서버가 답했는데 `on`이 아니거나, 끊김이 아닌 에러로 답했을 때(연결 풀러가 `SHOW`를 거절하는 등)다.
- **`prepare` 뒤에 실행한다**(왕복 두 번). 한 번에 보내는 `query_typed_raw`는 쓰지 않는다(2026-11-25 확인).
  - 처음 보는 사용자 정의 타입의 열이 있으면, tokio-postgres가 같은 연결로 타입을 조회하는 응답이 이 결과 뒤에 줄을 서서 큰 결과에서 멈춘다(enum 열 2만 행에서 10초 넘게 멈춤, 10행은 바로 끝남).
  - 결과 스트림이 열 정보를 내주지 않아 행이 없는 결과는 열을 알 수 없다.
  - money 소수 자리 질의는 열 타입을 실행 전에 알아야 끼울 수 있다.
- **트리 조회는 이름 없는 문장으로 보낸다**(#68, `catalog.rs`, `query_typed`, 왕복 한 번). `client.query(&str, …)`는 이름 있는 준비 문장(`s0`, `s1`, …)을 만들고 다음 왕복에서 실행한다. 준비 문장을 따라가지 않는 pgbouncer(transaction 모드에서 1.21 앞이거나 `max_prepared_statements = 0`)는 두 왕복을 다른 서버 연결로 보낼 수 있어, 트리가 `prepared statement "s38" does not exist`로 실패했다([2단계 보고서](../working/task_68_stage2.md)). 매개변수 타입은 `text`(프로시저인지만 `bool`)다. 통합 테스트(`tests/pgbouncer.rs`)가 pgbouncer 앞에서 트리 조회를 세 바퀴 돈다.
- **서버에 이름 있는 준비 문장을 만들지 않는다**(#117, `unnamed.rs`). 에디터 실행은 위처럼 `prepare`와 실행이 두 왕복이라, 준비 문장을 따라가지 않는 pgbouncer 앞에서 모두 실패했다. 같은 풀러를 쓰는 다른 프로그램이 같은 이름으로 만든 문장을 실행할 위험도 있었다. 그래서 관찰기와 소켓(또는 복호화된 TLS 스트림) 사이의 층 `Unnamed`가 나가는 메시지를 바꾼다.
  - `Parse`·`Describe`·`Close`의 이름을 없애고 SQL을 기억한다. `Bind`에는 앞에 `Parse`·`Describe`를 다시 끼운다. 풀러는 `Sync`까지를 한 서버 연결로 보내므로 앞 왕복이 어디로 갔든 상관없다. 왕복 수는 그대로다.
  - 끼운 준비의 응답은 받는 쪽에서 뺀다. `tokio-postgres`가 보는 응답은 바꾸기 전과 같아, 열 타입과 출처, 매개변수 막기, money, 사용자 타입 조회, `COPY`의 열 이름이 모두 그대로 된다. 뺄 것이 없을 때는 받는 쪽 버퍼에 바로 읽는다. 행이 오는 동안은 늘 그렇다.
  - 풀러 뒤가 아니어도 늘 바꾼다. 풀러 뒤인지 알아볼 길이 없고, 길이 하나라야 모든 시험이 이 길을 지난다.
  - 준비와 실행 사이에 다른 세션이 표의 열을 바꾸면 이름 있는 문장은 서버가 막아 주었다(`cached plan must not change result type`). 이제는 새 열로 실행되므로, 끼운 `Describe`의 열을 처음과 견주어 다르면 `execute`가 에러로 끝낸다. 문장은 이미 서버로 갔으므로 에러 글에 실행됐을 수 있다고 적는다.
  - 검토한 안(`query_typed_raw`, `BEGIN`으로 감싸기, `tokio-postgres` 사본, 실패하면 다시 하기)은 [Task #117 수행계획서](../plans/task_117.md) 3절에 있다.
- **`COPY … FROM STDIN`과 글자로 풀 수 없는 `TO STDOUT`(`binary` 형식, UTF8이 아닌 `ENCODING`)은 보내기 전에 막는다**(`ClientCopy`). tokio-postgres의 일반 실행 경로는 COPY 응답을 받지 않아 `FROM STDIN`은 연결이 끊긴다. SJIS 같은 인코딩은 글자 가운데 바이트가 `\`, `|`일 수 있어 칸도 잘못 나눈다.
- **text·csv 형식의 `COPY … TO STDOUT`은 결과로 받는다**(#82, `copy_out.rs`). 정한 이유와 검토한 안은 [Task #82 수행계획서](../plans/task_82.md) 3.1절에 있다.
  - `Client::copy_out`으로 실행하고 `CopyData` 하나를 줄 하나로 받는다. 첫 줄까지 읽어 열을 정한 뒤 묶음(`PgCopyStream::next_chunk`)으로 낸다. 행 수·바이트 한도와 취소, 에러 뒤 `ReadyForQuery` 기다리기는 일반 결과와 같다. 수동 커밋이면 먼저 `BEGIN`을 보낸다.
  - 열 이름: `HEADER`면 첫 줄이다. 아니면 `copy_source_query`의 조회를 준비(`prepare`)해 이름을 얻는다. 준비가 실패하면 그 에러를 알린다(같은 까닭으로 `COPY`도 실패하고, 트랜잭션 안이면 실패한 준비가 트랜잭션을 깨서 `COPY`의 에러가 가려진다). 준비한 조회의 열 수가 첫 줄의 칸 수와 다르면(`COPY 표`는 생성 열을 빼지만 `SELECT *`는 넣는다) 이름을 버린다. 이름을 모르면 `1`, `2`, …, 선택지를 읽지 못하면 줄 통째를 열 하나(`COPY`)로 보인다.
  - 열 타입은 `text`(`ColumnKind::Text`)다. 값은 서버가 글자로 보낸 그대로라 받은 행 정렬·거르기도 글자로 한다. 머리글에 원래 타입을 보이면 수처럼 정렬될 것으로 오해하게 된다.
  - 실제 앱에서 10만 행 `COPY`의 첫 묶음은 18 ms였다. 행마다 서버가 자는 `COPY`를 도중에 취소하면 `취소됨`으로 끝나고 같은 연결이 그대로 쓰인다([6단계 보고서](../working/task_82_stage6.md)).
- **묶음의 바이트**는 서버가 보낸 값의 바이트 길이 합이다. 행을 넣은 뒤 한도를 본다. 받는 시간은 바꾸기 전과 차이가 없다(번갈아 잰 중앙값 436.3 ms → 434.1 ms, 10만 행).
- **결과 열의 출처**(#70): 실행할 때 `RowDescription`의 테이블 OID와 열 번호를 `ColumnOrigin::Numbered`로 둔다. 이름은 `column_origins`가 `unnest(OID 배열, 열 번호 배열)`을 `pg_class`·`pg_namespace`·`pg_attribute`에 이어 한 번에 찾는다(지운 열과 시스템 열은 빼고). 번호가 없으면 조회하지 않는다.

## PostgreSQL 드라이버의 타입 대응

`dadb-driver-postgres`는 `tokio-postgres`로 결과를 바이너리 형식으로 받아 `Value`로 바꾼다(#8). `tokio-postgres`는 모든 열을 바이너리로 요청하고 일부 열만 서버 문자열로 받을 방법이 없어, 타입마다 바이너리 해석을 직접 둔다. 바꾸는 함수는 I/O가 없는 순수 함수이고, 실제 서버의 `::text` 출력(inet은 출력 함수)과 표시 문자열이 같은지 통합 테스트로 확인한다.

| PostgreSQL 타입 | `Value` | `ColumnKind` | 비고 |
|---|---|---|---|
| `bool` | `Bool` | `Bool` | |
| `int2`, `int4`, `int8`, `oid` | `Int` | `Int` | |
| `float4`, `float8` | `Float` | `Float` | `float4`는 가장 짧은 십진 표기를 지킨다(`0.1`이 `0.10000000149011612`로 보이지 않게) |
| `numeric` | `Decimal` | `Decimal` | PostgreSQL 출력과 같은 문자열. `NaN`, `Infinity`, `-Infinity` 포함 |
| `text`, `varchar`, `bpchar`, `name`, `xml`, `unknown`, `citext`, enum | `Text` | `Text` | `bpchar`는 뒤 공백을 그대로 둔다 |
| `"char"` | `Text` | `Text` | 1바이트. 상위 비트 값은 PostgreSQL 15+처럼 8진수(`\200`)로 보인다(#21) |
| `json`, `jsonb` | `Json` | `Json` | `jsonb`는 앞의 버전 바이트를 뺀다 |
| `bytea` | `Bytes` | `Bytes` | |
| `uuid` | `Uuid` | `Uuid` | |
| `date`, `time`, `timestamp`, `timestamptz` | 같은 이름 | 같은 이름 | 2000-01-01 기준을 1970-01-01 기준으로 바꾼다. `infinity`, `-infinity`는 `Other`. 1970년 기준 `i64`에 담기지 않는 시각(294247년 뒤)은 `날짜 시각` 글의 `Other`다. `timestamptz`는 UTC로 보이고 `+00`을 붙인다(#75) |
| `void` | 빈 `Text` | `Text` | `pg_sleep` 결과. psql도 빈칸으로 보여 준다 |
| `interval`, `timetz` | 같은 이름 | 같은 이름 | timetz 바이너리의 시간대는 UTC 서쪽이 +라 부호를 바꾼다(#21) |
| `inet`, `cidr` | `Inet` | `Inet` | 서버의 출력 함수(`inet_out`)와 같다. `::text` 변환(`network_show`)은 `/32`를 늘 붙여 다르다(#21) |
| `money` | `Decimal` | `Decimal` | 바이너리는 가장 작은 화폐 단위의 정수라, 실행할 때 `SELECT scale(1::money::numeric)`으로 서버 locale의 소수 자리를 묻는다(money가 든 열이 있을 때만, 결과 스트림을 열기 전, 단순 질의로 왕복 한 번 #75). 통화 기호와 쉼표는 붙이지 않는다(#21) |
| 배열 | `Array` | `Array` | 원소 타입을 해석할 수 있을 때만. 차원 0~6, 길이 칸이 남은 바이트보다 크면 할당하기 전에 거절한다(#21). 길이 0인 차원이 있으면 차원 0개의 빈 배열이다(PostgreSQL이 빈 배열을 보내는 모양과 같다, #75) |
| 범위, 다중 범위 | `Range`, `Multirange` | 같은 이름 | 경계 타입을 해석할 수 있을 때만(#21) |
| 이름 있는 복합 타입(테이블 행 타입, `CREATE TYPE … AS`) | `Composite` | `Composite` | 필드 타입을 모두 해석할 수 있을 때만(#21) |
| 익명 `record`(`ROW(1, 'a')`) | `Composite` | `Composite` | 필드 타입을 값마다 오는 OID로 찾는다. 내장 타입이 아닌 필드나 money가 있으면 셀이 `(record)`다(#21) |
| `macaddr`, `macaddr8`, `bit`, `varbit`, `pg_lsn`, `point`, `line`, `lseg`, `box`, `path`, `polygon`, `circle`, `tsvector` | `Other` | `Other` | 이진 형식을 읽어 서버 출력 함수(`*_out`)와 같은 글로 둔다(`decode/other.rs`, #75). 실수는 `float8` 출력과 같다. 길이 칸을 믿고 미리 메모리를 잡지 않는다. 배열·복합 안에서도 읽는다 |
| 그 밖(`tsquery`, `txid_snapshot`, `int2vector`, 범위·다중 범위 타입 이름 등) | `Other` | `Other` | `(tsquery)`처럼 타입 이름만 보여 준다. 안에 이런 타입이 든 배열·범위·복합도 바깥 타입 이름(`(_tsquery)`)이다 |

서버는 도메인 타입 열을 바탕 타입으로 알려 준다. 그래서 도메인 열의 DB 타입 이름은 바탕 타입 이름(예: `int4`)이다.

**한계**(#21)
- 세션의 `IntervalStyle`·`DateStyle`을 바꿔도 기본값(`postgres`, `ISO`) 형식으로 보인다.
- PostgreSQL `timestamp`의 상한(294276년) 근처(294247년 뒤)는 1970년 기준 마이크로초(`i64`)에 담기지 않아 글(`Other`)로 둔다(#75). 그 칸은 시각으로 정렬·편집하지 않고 글로 다룬다.
- 배열·범위·다중 범위·복합·`record`가 32겹(`MAX_NESTING`)을 넘게 겹치면 그 결과는 `Decode` 에러다(#75). 다중 범위는 안의 범위까지 두 겹으로 센다. 악의적인 서버만 만든다. 값 표시와 해제의 재귀도 이 한도로 묶인다.
- 배열 원소마다 `Value`(24바이트)를 하나씩 쓴다. 원소 100만 개 int4 배열은 받은 바이트(약 8 MB)보다 많은 약 24 MB를 쓴다. #22는 묶음 하나의 크기만 막았다(1,000행 또는 4 MiB). 결과 전체의 메모리 상한은 후속으로 제안한다.
- `client_encoding`이 UTF8이면 서버가 보내기 전에 바이트를 검사하므로 UTF-8이 아닌 문자열은 오지 않는다(`SQL_ASCII` DB도 서버가 22021 에러를 낸다).

## MySQL 드라이버의 연결과 실행

#27에서 정했다. 정한 이유와 검토한 안은 [Task #27 수행계획서](../plans/task_27.md) 3.4~3.10절과 4.1~4.4절에 있다. `dadb-driver-mysql` 하나가 MySQL과 MariaDB를 맡는다(`Driver::id` `mysql`, 이름 `MySQL/MariaDB`).

- **통신은 드라이버가 직접 한다.** 패킷 틀, 인증, 결과 읽기는 `mysql_common`(=0.38.2, 기본 기능 끔)의 패킷 타입과 인증 함수를 쓰고, 연결 흐름과 소켓은 드라이버가 tokio로 쓴다(`handshake.rs`, `packet.rs`, `connection.rs`). 결과를 `next_chunk`가 당길 때만 읽으려는 것이다(완성된 비동기 클라이언트는 결과를 끝까지 받거나 스트림을 연결에 묶어 둔다, 4.1절).
- **연결 순서**: TCP나 SSH 터널(`dadb-driver-net`의 `dial`) → 서버 인사 → 모드에 따라 TLS 요청 → 인증 → `SET NAMES utf8mb4` → `SET SESSION net_write_timeout = 600` → 읽기 전용 걸기. 전체 10초(`CONNECT_TIMEOUT`). 연결 속성 `program_name=DA-DB`를 보낸다(`performance_schema.session_connect_attrs`에서 이 앱의 연결을 알아볼 수 있다).
  - **`SET NAMES utf8mb4`**: 인사 응답의 문자셋 번호는 `mysql_common`이 정한 `utf8mb4_general_ci`다. MySQL 8+ 열의 기본 정렬 규칙(`utf8mb4_0900_ai_ci`)과 사용자 변수·문자열 상수를 비교하면 1267("Illegal mix of collations")로 실패해서, 서버의 utf8mb4 기본 규칙으로 바꾼다(mysql CLI와 같다, 최종 검토).
  - **`net_write_timeout`**: 서버는 클라이언트가 결과를 읽지 않으면 이 시간(기본 60초) 뒤 연결을 끊는다. app은 다 받지 않은 결과를 최대 5분 열어 두고, 보기만 하는 동안에는 다음 묶음을 당기지 않으므로 600초로 올린다(MySQL JDBC가 스트리밍할 때 쓰는 값). 사용자가 `SHOW VARIABLES`로 이 세션 값을 보면 600이다.
  - 쉬는 연결은 서버의 `wait_timeout`(기본 8시간) 뒤 끊긴다. 다음 실행이 `ConnectionLost`가 되고 화면은 다시 연결하게 한다.
  - 읽기 전용을 거는 문장이나 확인 쿼리가 `ConnectionLost`면 연결 실패(`Unreachable`)다. 그 밖의 실패만 `ReadOnlyNotApplied`다(#75, 20-7).
- **경고**(#155): OK·EOF 패킷은 경고의 수만 싣는다. 0보다 크면 `fetch_warnings`가 `SHOW WARNINGS`를 보내 글을 받는다(이름표는 `Warning 1265`처럼 등급과 번호). 경고가 없는 문장 뒤에는 왕복이 늘지 않는다. 결과가 여럿이면(`CALL`) 마지막 응답의 수를 본다. 다 읽지 않은 결과가 남았으면 묻지 않는다. 글의 수는 서버의 `max_error_count`(MySQL 1,024개, MariaDB 64개)까지다.
  - `SHOW WARNINGS`는 `ROW_COUNT()`를 -1로 바꾼다(`FOUND_ROWS()`, `LAST_INSERT_ID()`, `@@warning_count`는 그대로다. MySQL 9.7과 MariaDB 12.3에서 확인했다). 그래서 함께 실행한 다음 문장에 `ROW_COUNT`가 있으면 묻지 않는다. 따로 실행하면 막지 못한다(`mysql --show-warnings`도 같다).
- **끝 인사**(#75, 27-10): `close`는 다 읽지 않은 결과가 없을 때(`Leftover::Nothing`)만 `COM_QUIT`을 쓰고 답을 기다리지 않는다. 결과가 남았으면 보내다 만 패킷 뒤에 섞일 수 있어 그냥 끊는다. 서버는 인사 없이 끊긴 연결을 `Aborted_clients`로 센다.
- **능력 플래그**: `CLIENT_MULTI_STATEMENTS`와 `CLIENT_LOCAL_FILES`를 켜지 않는다(테스트로 고정). 서버는 한 번에 문장 하나만 실행하므로 core가 문장을 잘못 나눠도 확인을 거치지 않은 둘째 문장이 실행되지 않는다. 서버가 그래도 LOCAL INFILE 파일을 요청하면 파일을 읽지 않고 빈 응답을 보낸 뒤 에러로 끝낸다. 프로시저 결과를 받으려고 `CLIENT_MULTI_RESULTS`는 켠다. `CLIENT_FOUND_ROWS`도 켠다(#71). 서버가 `UPDATE`의 영향받은 행을 바뀐 행이 아니라 맞은 행으로 세어, 같은 값으로 고친 행도 1이다. 셀 편집 저장이 "키가 가리킨 행이 있었다"를 PostgreSQL·SQLite와 같은 뜻으로 확인한다. 에디터에서 실행한 `UPDATE`의 `N행`도 맞은 행 수다. `INSERT … ON DUPLICATE KEY UPDATE`는 바꾼 것 없이 끝나면 0이 아니라 1이다.
- **TLS**: 모드의 뜻은 PostgreSQL과 같다(위 TLS 표). `Prefer`는 서버 인사에 TLS 능력이 있으면 TLS(검증 안 함), 없으면 평문이다. `Require` 이상에서 능력이 없으면 `TlsFailure::ServerRefused`다. `Connection::transport`는 실제로 TLS로 바꿨는지로 정한다.
- **인증**: `caching_sha2_password`(MySQL 8.0+ 기본)와 `mysql_native_password`(MariaDB 기본). 서버가 방식을 바꾸자고 하면(auth switch) 이 둘 사이에서 따르고, 그 밖은 `AuthFailure::UnsupportedMethod`다.
  - **평문 연결의 `caching_sha2_password` 전체 인증**: 서버 캐시에 없는 사용자는 비밀번호 자체를 보내야 한다. 평문이면 서버 공개키를 받아 RSA로 암호화해 보내는데, 공개키는 검증하지 않는다. 그래서 중간자가 TLS를 막고("가능하면" 모드) 자기 키를 내밀면 비밀번호를 얻는다. mysql CLI와 JDBC는 기본으로 거절하지만 이 앱은 받는다. "가능하면" 모드의 PostgreSQL도 서버가 평문 비밀번호를 요구하면 보내므로 위험 수준이 같고, 거절하면 TLS를 끈 서버에 처음 연결하는 사용자가 이유를 모른 채 막히기 때문이다(G1 확인). 막아야 하는 연결은 "필수" 이상을 쓴다.
  - 호스트가 `/`로 시작하면(유닉스 소켓) `ConnectError::Unreachable`이다.
- **트랜잭션 상태**(#35): OK·EOF 패킷의 상태 플래그 `SERVER_STATUS_IN_TRANS`를 따른다. 플래그를 읽는 곳(결과의 끝, 버리는 결과, 연결할 때의 명령)마다 칸을 바꾼다. ERR 패킷에는 상태가 없어 이전 값을 둔다. 그래서 서버가 트랜잭션을 되돌리는 에러(교착 1213 등) 뒤에도 다음 응답까지 "트랜잭션 안"으로 남는다(묻는 쪽으로 틀린다). `autocommit = 0`이어도 테이블을 읽지 않는 문장(`SELECT 1`)은 트랜잭션을 열지 않는다(테스트로 확인). 실패한 트랜잭션 상태는 없다.
  - **수동 커밋**(#63): 연결할 때와 바꿀 때 `autocommit`을 건다. 연결할 때는 서버 쪽 기본값(전역값, `init_connect`)이 0일 수 있어 자동이어도 늘 보내고(트리 연결은 늘 1), 왕복을 늘리지 않게 `SET SESSION net_write_timeout = …, autocommit = 0|1` 한 문장에 넣는다. 트랜잭션 안의 읽기를 취소해도 트랜잭션은 남는다(`cancel_keeps_transaction`).
  - **COMMIT은 늘 `Done`이다**(#53). 문장 에러는 그 문장만 되돌리고 뒤의 COMMIT은 앞의 변경을 커밋한다. 교착은 그 에러가 나는 때에 희생된 트랜잭션 전체를 되돌리고, 뒤의 COMMIT은 되돌릴 것 없이 OK다. 사용자는 교착 에러로 안다. 네 서버 판에서 테스트로 확인했다.
- **실행**: 문장 하나를 `COM_QUERY`(텍스트 프로토콜)로 보낸다. 열 정의가 오면 `Rows`, OK 패킷이면 `Command { rows_affected, outcome: Done }`이다. 행은 `next_chunk`가 당길 때만 소켓에서 읽고, 묶음 한도는 PostgreSQL과 같다(바이트는 선 위로 온 값의 길이, NULL은 0).
  - 다 받지 않은 결과를 버리면 다음 명령 전에 남은 행을 받아서 버린다(PostgreSQL과 같다). 버리는 결과의 서버 에러는 그 결과를 끝낼 뿐이다.
  - 프로시저(`CALL`)의 열 있는 결과는 모두 돌려준다(#76, 27-8, 위 "Driver trait"의 결과 집합 여럿). 첫 결과의 행을 다 받은 뒤 `next_result`가 다음 결과를 연다. 뒤에서 난 서버 에러(중복 키 등)도 거기서 온다. 열 있는 결과가 없으면 마지막 OK의 행 수다.
  - **`next_chunk`를 어디서 버려도 어긋나지 않는다**(최종 검토). 세션은 다른 명령을 기다리며 읽기를 버린다(위 "Driver trait"). 패킷 읽기·쓰기는 멈춘 자리를 `Packets` 안에 두고 다음 호출이 잇는다(`packet.rs`). 서버가 아직 보낼 것(`Leftover`: 답 하나, 열 정의 N개, 행, 어긋남)은 패킷 하나를 읽을 때마다 바꿔, 다음 명령이 남은 것을 정확히 받아서 버린다. 응답이 프로토콜과 맞지 않으면 연결을 더 쓰지 않는다(`ConnectionLost`).
  - **믿지 않는 길이**: 결과의 열 수는 65,535까지, 이어 붙인 패킷은 1 GiB(서버 `max_allowed_packet` 최댓값)까지 받는다. 묶음 버퍼를 미리 잡는 크기도 값 13만 개 정도로 막는다. 엉뚱한 길이를 보내는 서버가 앱을 멈추거나 메모리를 다 쓰게 하지 않으려는 것이다.
  - **버퍼를 쥐지 않는다**(#75, 27-15): 읽기 버퍼는 패킷 하나를 읽기 시작할 때 1 MiB(`KEEP_CAPACITY`, 쓰기 버퍼와 같은 한도)보다 크면 그만큼으로 줄인다. 큰 값 하나를 받은 뒤 연결이 그 크기를 계속 쥐지 않는다. 1 MiB보다 큰 패킷이 이어지면 패킷마다 다시 늘린다. 그런 행은 드물고, 다시 늘리는 비용은 그 패킷을 받는 데 비해 작다.
  - **앞 결과를 버리는 동안의 취소**(#75, 27-12): `execute`는 앞 결과를 버린 뒤 취소 표시를 보고, 있으면 새 문장을 쓰지 않고 `Cancelled`다(위 "Driver trait").
  - 서버는 행을 만들면서 보내므로 첫 행이 PostgreSQL보다 일찍 온다. 로컬 컨테이너에서 정수 열 하나 10만 행을 받는 시간은 MySQL 9.7 10.8 ms, MariaDB 12.3 14.6 ms(release)다.
- **에러 대응**

  | MySQL | core |
  |---|---|
  | 닿지 못함(주소, 포트, 시간 초과) | `ConnectError::Unreachable` |
  | 연결할 때 서버가 보낸 에러 패킷(인증 실패 1045, DB 없음 1049, 연결 수 초과 1040 등) | `ConnectError::Rejected` |
  | 실행 중 에러 패킷 | `QueryError::Server`. `native_code`에 번호. 위치는 없다 |
  | 서버가 연결을 끊음(소켓 닫힘, 종료·끊김 에러 1053·1927·4031 등) | `QueryError::ConnectionLost` |
  | 취소 표시가 있고 1317(`ER_QUERY_INTERRUPTED`) | `QueryError::Cancelled`. 표시가 없으면(`max_execution_time`의 3024 등) `Server` |
  | 값 해석 실패 | `QueryError::Decode { column, source }`. 그 뒤 행은 다음 명령 전에 버린다 |

- **취소**(`cancel.rs`): 연결할 때 서버 인사의 연결 번호를 기억한다. `cancel`은 같은 설정(TLS 포함, DB는 비움)으로 새 연결을 맺어 `KILL QUERY {번호}`를 보내고 OK를 받으면 `COM_QUIT`을 쓰고 닫고 돌아온다. `KILL`에는 DB가 필요 없어, 프로필의 DB를 지웠거나 그 권한을 잃어도 취소가 된다(#75, 27-11). 서버가 KILL을 처리한 뒤 OK를 보내므로 "서버가 처리한 뒤에 돌아온다"는 약속(위 "Driver trait")을 지킨다. KILL이 서버 에러(대상 연결이 이미 없음 등)면 멈출 것이 없으므로 성공으로 본다.
  - **`KILL QUERY`는 그 문장만 멈춘다**(#54, `open_result_cancel`). 트랜잭션 안에서 읽기 결과를 취소해도 트랜잭션과 앞의 변경은 남고 COMMIT하면 커밋된다. 받기를 멈춘 큰 결과도 취소한 뒤 이어 읽으면 남은 행을 다 받기 전에 취소로 끝난다. MariaDB 서버의 `DELETE … RETURNING`은 지우면서 행을 보내, 받는 도중에 취소하면 트랜잭션 밖이어도 그 문장이 되돌려진다.
  - **시간 제한은 전체 4초다**(`CANCEL_TIMEOUT`). 세션의 `CancelGate`가 나가 있는 취소를 최대 5초 기다리므로, 그 안에 끝나지 않은 KILL은 버리고 `CancelError::Unreachable`로 돌아온다. 늦게 닿은 KILL이 다음 문장을 멈추지 않는 것을 두 서버에서 20회씩 확인했다.
  - 로컬 컨테이너의 취소 왕복(새 연결 + KILL, 20회 중앙값): MySQL 9.7 평문 2.7 ms·TLS 4.5 ms, MariaDB 12.3 평문 2.7 ms·TLS 7.2 ms. 원격 서버에서는 연결을 맺는 왕복만큼 는다.
  - **비밀번호를 메모리에 든다**: 취소 핸들이 연결 설정을 들고 있어, 연결(에디터, 트리)이 열린 동안 비밀번호가 메모리에 남는다. PostgreSQL 연결은 맺은 뒤 설정을 버린다(위 "app과 드라이버 연결"). `Password` newtype이라 `Debug`·로그에 나오지 않고, 연결을 버리면 함께 버린다(G1 확인).
  - **한계**: 연결 수 한도(`max_connections`)에 닿으면 취소 연결을 맺지 못한다. 프록시(ProxySQL, MaxScale, RDS Proxy 등)를 거치면 연결 번호가 서버의 번호와 달라 취소가 닿지 않을 수 있다. 창을 닫을 때 app은 취소를 최대 1초, 앱 종료 훅은 약 200 ms 기다리므로, 그 안에 KILL이 닿지 않으면 실행 중이던 쓰기는 서버에서 끝까지 실행되어 커밋될 수 있다.
  - **MySQL의 `SELECT SLEEP(n)`**: KILL을 받으면 에러 없이 `1`을 돌려준다(MariaDB는 1317). 그래서 화면은 결과가 먼저 끝난 것으로 보고 "다 받음"을 보인다. 행마다 `SLEEP`을 부르는 쿼리나 실제 오래 걸리는 쿼리는 취소됨이다.
- **카탈로그**(`catalog.rs`): 모두 `information_schema`를 읽는다. 이름은 `CONVERT(X'…' USING utf8mb4) COLLATE utf8mb4_bin`으로 넣는다(`sql_mode`와 상관없고 대소문자만 다른 이름을 가른다).
  - 표 둘을 이을 때(함수와 매개변수, 제약과 그 열) 스키마·테이블 열끼리 잇지 않고 둘 다 이 리터럴과 비교한다. MariaDB의 `information_schema` 열은 대소문자를 무시하는 정렬이라, 열끼리 이으면 대소문자만 다른 DB나 테이블의 것이 섞였다(#68 최종 검토). 외래 키의 열은 제약의 열(`KEY_COLUMN_USAGE`)에서 대상 테이블이 있는 줄만 잇는다(그 표에는 제약 종류가 없다). 기본 키·고유 제약의 열은 같은 이름의 인덱스(`STATISTICS`, 순서는 `SEQ_IN_INDEX`)에서 읽는다(#70). MySQL 서버는 `KEY_COLUMN_USAGE`에 함수 키 부분을 넣지 않아 열이 모자랐다. 함수 키 부분은 식 글자(`EXPRESSION`, MySQL만)를 열 이름 자리에 둔다. 외래 키와 그 고유 인덱스, MySQL의 검사 제약과 인덱스는 이름이 같을 수 있다.
  - `schemas`: DB 목록에서 시스템 DB(`mysql`, `information_schema`, `performance_schema`, `sys`)를 뺀 이름순. `relations`: 테이블(`BASE TABLE`, MariaDB `SYSTEM VERSIONED`)과 뷰(`VIEW`, `SYSTEM VIEW`), MariaDB `SEQUENCE`는 넣지 않는다. `columns`: 정의 순서, 타입은 `COLUMN_TYPE`, 키는 `COLUMN_KEY = 'PRI'`. `search_path`: `DATABASE()`가 있으면 그 하나, 없으면 빈 목록.
  - **권한 있는 객체만 보인다.** MySQL에는 PostgreSQL 시스템 카탈로그처럼 권한과 상관없이 읽을 곳이 없다.
  - MariaDB의 열 타입은 표시 폭을 붙인다(`int(10) unsigned`). 서버 문자열을 그대로 보인다.
  - 1만 테이블 DB의 관계 목록(5회 중앙값): MySQL 9.7 20.8 ms, MariaDB 12.3 63.9 ms. MariaDB의 첫 조회는 테이블 정의 캐시가 비어 944 ms였다. 조회는 트리 전용 연결에서 하므로 에디터는 막히지 않는다.
- **결과 열의 출처**(#70): 열 정의의 `schema`·`org_table`·`org_name`이 모두 있고 UTF-8이면 `ColumnOrigin::Named`로 둔다. 식 열은 셋이 비어 온다. 뷰 열은 뷰 이름을 준다.

## MySQL 드라이버의 타입 대응

텍스트 프로토콜은 값을 서버가 만든 문자열로 보낸다. 열 정의의 타입·플래그·문자셋을 보고 `Value`로 바꾼다(`decode.rs`, I/O 없는 순수 함수). 표시 문자열이 서버 문자열과 같은지 네 서버에서 통합 테스트로 확인한다(아래 "표시가 다른 경우"는 그 규칙대로인지 본다).

| MySQL 타입 | `Value` | `ColumnKind` | 비고 |
|---|---|---|---|
| `TINYINT`~`BIGINT`, `YEAR` | `Int` | `Int` | `TINYINT(1)`도 `Int`다. mysql CLI처럼 `0`/`1`로 보인다 |
| `BIGINT UNSIGNED` | `Int`, 넘치면 `Decimal` | `Int` | `i64`에 안 들어가는 값만 `Decimal` |
| `DECIMAL` | `Decimal` | `Decimal` | 서버 문자열 그대로 |
| `FLOAT`, `DOUBLE` | `Float` | `Float` | |
| `CHAR`, `VARCHAR`, `TEXT` 계열, `ENUM`, `SET` | `Text` | `Text` | |
| `BINARY`, `VARBINARY`, `BLOB` 계열(문자셋 `binary`), `BIT` | `Bytes` | `Bytes` | |
| `JSON`(MySQL) | `Json` | `Json` | MariaDB의 `JSON`은 `LONGTEXT`라 `Text`다 |
| `DATE` | `Date` | `Date` | `0000-00-00`처럼 0이 든 날짜는 서버 문자열로 `Other` |
| `DATETIME`, `TIMESTAMP` | `Timestamp` | `Timestamp` | `TIMESTAMP`는 세션 `time_zone`으로 바꾼 값이고 오프셋 없이 보인다. 시각 계산이 `i64`를 넘는 값은 서버 글의 `Other`다(#75) |
| `TIME` | `Time`, 0~24시간 밖이면 `Other` | `Time` | MySQL `TIME`은 `-838:59:59`~`838:59:59`다. 시각 계산이 `i64`를 넘는 값(서버가 보낼 수 없는 값)도 서버 글의 `Other`다(#75) |
| `GEOMETRY` 계열, `VECTOR` 등 | `Other` | `Other` | `(geometry)`처럼 타입 이름 |

- 열의 DB 타입 이름은 `information_schema.COLUMNS.DATA_TYPE`과 같은 소문자 이름에 `unsigned`를 붙인다(`int unsigned`, `varchar`).
- **표시가 서버 문자열과 다른 경우**: 값은 타입대로 넣고 표시는 core 규칙을 따른다. 정렬과 `ColumnKind`가 DB마다 같게 동작하게 하려는 것이다.
  - 소수 초는 끝의 0을 지운다(`DATETIME(3)`의 `.500`은 `.5`, `.000`은 없음). MySQL은 열의 자릿수만큼 채운다.
  - `ZEROFILL` 정수(`00042`는 `42`), `YEAR`의 `0000`(`0`), `FLOAT`·`DOUBLE`의 지수 표기.

## SQLite 드라이버의 연결과 실행

#28에서 정했다. 정한 이유와 검토한 안은 [Task #28 수행계획서](../plans/task_28.md) 3~4절에 있다. `dadb-driver-sqlite`(`Driver::id` `sqlite`)가 `rusqlite`(=0.43.0, SQLite 3.54.1 내장)로 파일을 연다.

- **연결 하나가 OS 스레드 하나다**(`dadb-sqlite`, `worker.rs`). SQLite는 동기 라이브러리이고 열린 결과가 연결을 빌려서, 연결과 열린 결과를 한 스레드에 두고 채널로 요청을 주고받는다. tokio 작업 스레드는 막지 않는다. 앱의 연결 하나는 에디터와 트리로 스레드 둘이다.
  - 연결을 버리면 실행 중인 문장을 멈추고 파일을 닫는다. 커밋하지 않은 트랜잭션은 되돌린다.
  - **스택은 8 MiB다.** SQLite는 `LIKE`·`GLOB` 패턴의 `%`·`*`마다 재귀해, 허용하는 가장 긴 패턴(50,000바이트)에서 Rust 스레드 기본값(2 MiB)을 넘기고 앱 전체가 죽는다(재현함, 4 MiB에서는 넘치지 않는다). 쓰지 않은 스택은 메모리를 쓰지 않는다.
- **열기**(`open.rs`)
  - 절대 경로로 바꿔 열어 `:memory:`와 `file:…`도 파일 이름으로 읽는다. 메모리 DB는 연결마다 따로라 에디터와 트리가 다른 DB를 보게 된다.
  - 없는 파일은 만들지 않고 거절한다(작업지시자 결정). 오타로 빈 DB가 생기지 않게 하려는 것이다. 새 DB 파일은 연결 대화상자의 `새 파일…`로만 만든다(#85, 아래 "새 파일").
- **새 파일**(`create.rs`, #85): `create_new`로 빈 파일을 만든다. 이미 있으면 OS가 거절해(확인과 만들기 사이에 다른 프로그램이 만든 파일도) `Exists`다. 엔진으로 열어 `PRAGMA user_version = 0`을 써서 첫 페이지(DB 머리)를 쓴다. 0바이트 파일은 다른 도구가 DB로 알아보지 못한다. 머리를 쓰지 못하면 방금 만든 파일을 지운다. 연결처럼 따로 OS 스레드(`dadb-sqlite-create`)에서 하고, 연결과 같은 10초에 포기한다.
  - 연결할 때 `PRAGMA schema_version`으로 파일을 실제로 읽는다. SQLite는 열기만 해서는 파일을 읽지 않아 DB가 아닌 파일도 열린다.
  - 열지 못한 에러는 `ConnectError::Rejected`다. `Unreachable`은 화면이 "서버에 연결하지 못했습니다"를 붙인다.
  - **외래 키를 켠다.** SQLite 기본값은 꺼짐이고 sqlite3 CLI도 같다. 끈 채 부모 행을 지우면 고아 행이 조용히 생겨서 PostgreSQL·MySQL과 같게 했다. `PRAGMA foreign_keys = OFF`로 끌 수 있다.
  - 확장 로드(`load_extension`)는 꺼져 있다.
- **실행**: 준비한 문장을 첫 행까지(열이 없으면 끝까지) 실행한 뒤 답한다. 둘째 문장이 든 SQL은 첫 문장도 실행하지 않고 거절한다. NUL 글자가 든 SQL도 거절한다(SQLite는 NUL 뒤를 조용히 버려 `WHERE`가 사라질 수 있다). 매개변수가 든 SQL은 `ParametersUnsupported`다. 행 수는 그 문장이 바꾼 행이고(트리거가 바꾼 행은 빼고), DDL은 0이다.
- **미리 읽기**(`ahead.rs`): SQLite 기본 저널 모드에서는 읽는 중인 문장이 공유 잠금을 쥐어 **다른 프로그램의 쓰기가 `database is locked`로 실패한다**(WAL 모드는 막지 않는다). 세션은 다 받지 않은 결과를 최대 5분 열어 두므로, 드라이버가 화면의 요청과 상관없이 이어 읽어 쌓아 둔다. 쌓은 값이 쓰는 메모리가 16 MiB(`READ_AHEAD_BYTES`)에 닿으면 멈추고, 끝까지 읽으면 문장을 닫아 잠금을 놓는다. 값 하나에 24바이트, 짧은 글자는 따로 32바이트가 든다. 숫자 둘과 짧은 글자 하나인 세 열이면 약 16만 행, 숫자 셋과 짧은 글자 셋인 여섯 열이면 약 7만 행까지 다 읽는다. 할당자로 잰 값도 작은 값 다섯 모양에서 모두 16 MiB다(최종 검토).
  - 16 MiB를 넘는 결과는 닫을 때까지(최대 5분, 그 뒤 세션이 남은 행을 받아서 버리는 동안까지) 잠금을 쥔다. 취소 버튼을 누르면 바로 놓는다.
  - 끝까지 읽은 뒤의 묶음은 `fully_read()`다(#75, 28-8). 세션은 그 결과를 5분이 지나도 닫지 않는다(잠금도 서버 쪽 일도 없다).
  - 읽다가 난 에러는 묶음을 채우지 못했으면 그 행을 버리고 바로 돌려준다(다른 드라이버와 같다). 채운 묶음은 먼저 돌려준다. 행을 먼저 주면 화면은 다음 묶음을 요청할 때까지 실패를 모르고, 커밋하지 못한 `RETURNING` 쓰기가 성공으로 보인다(최종 검토).
  - 취소하면 쌓아 둔 행을 버리고 바로 `Cancelled`다. 읽다 만 문장은 닫기 전에 중단 에러로 끝낸다. 그냥 닫으면 SQLite가 성공으로 보고 `RETURNING` 쓰기를 커밋해, 화면은 "취소됨"인데 변경이 남는다(최종 검토). **끝까지 미리 읽은 `RETURNING` 쓰기는 이미 커밋된 뒤라** 취소해도 남는다. 화면은 그때도 "취소됨"이다.
  - 취소하지 않고 다 받지 않은 결과를 버리면 문장을 바로 닫는다. 남은 행을 받아서 버리지 않는다. `INSERT … RETURNING`은 첫 행을 내기 전에 변경을 마치므로 버려도 커밋된다.
- **잠금 기다리기**: 다른 연결(다른 프로그램, 트리 연결)의 잠금을 최대 5초(`BUSY_WAIT`) 기다리고 `database is locked (에러 5)`로 끝난다. SQLite의 기본 대기는 취소를 보지 않아, 10 ms마다 취소를 보는 처리기를 둔다. `PRAGMA busy_timeout`을 실행하면 그 처리기가 SQLite 기본 대기로 바뀌어 기다리는 동안 취소가 걸리지 않는다.
- **취소**(`cancel.rs`): 문장마다 번호를 붙이고 "이 번호까지 취소"를 남긴 뒤 `sqlite3_interrupt`를 부른다. 실행 중인 문장은 `progress_handler`(1만 명령마다)와 잠금 대기 처리기에서도 그 표시를 본다. 로컬 release 측정에서 취소부터 문장이 끝날 때까지 20회 중앙값 0.1 ms, 최대 0.35 ms다. 문장을 준비한 뒤 첫 실행 직전의 몇백 ns에 온 취소는 `SELECT count(*)`처럼 명령 하나로 오래 도는 문장을 멈추지 못할 수 있다(그때 온 interrupt를 SQLite가 지운다). 다시 누르면 멈춘다.
  - **트랜잭션 안의 쓰기를 취소하면 SQLite가 트랜잭션 전체를 되돌리고 끝낸다.** 그 뒤의 문장은 하나씩 바로 커밋된다. PostgreSQL은 `ROLLBACK`까지 다음 문장을 거절하므로 다르다. 조회를 취소하면 트랜잭션은 남는다.
- **트랜잭션 상태**(#35): 연결 스레드가 문장의 답을 보내기 직전마다 `is_autocommit()`(`sqlite3_get_autocommit`)으로 칸을 맞춘다. 자동 커밋이 아니면 트랜잭션 안이다. 위처럼 엔진이 트랜잭션을 스스로 되돌리면 트랜잭션 밖으로 돌아온다(테스트로 확인). 실패한 트랜잭션 상태는 없다.
  - **수동 커밋**(#63): 연결 스레드가 엔진의 `is_autocommit()`을 보고 `BEGIN`을 실행한다. 화면 쪽 칸은 앞서 닫은 결과(취소로 트랜잭션이 되돌려졌을 수 있다)를 아직 반영하지 않았을 수 있어 엔진 상태로 정한다. 열린 결과를 닫을 때마다(취소로 닫음 포함) 칸을 맞춘다(35-4). 트랜잭션 안의 읽기를 취소해도 트랜잭션은 남는다(`cancel_keeps_transaction`). 쓰기를 취소하면 위처럼 트랜잭션 전체가 되돌려지고, 화면이 알린다(28-1, 위 "수동 커밋").
  - **COMMIT은 늘 `Done`이다**(#53). 문장 에러는 그 문장만 되돌린다. 트랜잭션 전체를 되돌리는 에러(`INSERT OR ROLLBACK`의 충돌 등) 뒤의 COMMIT은 "트랜잭션이 없다"는 에러가 된다(테스트로 확인).
- **UTF-8이 아닌 이름**(`names.rs`): SQLite는 이름이 UTF-8인지 검사하지 않아 옛 프로그램이 CP949로 쓴 이름이 든 DB가 있다. `rusqlite`의 안전한 함수는 그런 열 이름에서 패닉해 연결 스레드가 죽는다. 그래서 이 파일에서만 C 함수로 이름을 바이트로 읽고 깨진 글자는 `U+FFFD`로 보인다(드라이버에서 `unsafe`를 쓰는 유일한 곳). 트리의 이름도 같다. 그 이름으로 SQL을 쓸 수는 없다.
- **에러 대응**

  | SQLite | core |
  |---|---|
  | 열지 못함(14), DB 파일이 아님(26), 연결 중 잠김(5) | `ConnectError::Rejected` |
  | 실행 중 에러 | `QueryError::Server`. `native_code`에 확장 번호(2067 UNIQUE 등), 문법 오류는 글자 위치 |
  | 취소한 문장의 중단(9)이나 잠김(5) | `QueryError::Cancelled` |
  | 연결 스레드가 끝남 | `QueryError::ConnectionLost` |

- **카탈로그**(`catalog.rs`): 스키마는 붙인 DB에서 `temp`를 뺀 것이다. 트리 연결은 `ATTACH`하지 않으므로 늘 `main` 하나이고, 에디터 연결에서 `ATTACH`한 DB는 트리에 보이지 않는다. 관계는 테이블·가상 테이블(`Table`)과 뷰이고 `sqlite_` 내부 테이블과 그림자 테이블은 뺀다. 열은 숨은 열을 빼고 생성 열을 넣는다. `INTEGER PRIMARY KEY`는 NOT NULL로 보고, 그 밖의 기본 키 열은 SQLite가 NULL을 받으므로 선언대로다. 1만 테이블의 관계 목록은 31 ms다(release, 연결 뒤 첫 조회).
- **결과 열의 출처**(#70): `sqlite3_column_database_name`·`_table_name`·`_origin_name`으로 채운다. 이 함수는 `SQLITE_ENABLE_COLUMN_METADATA`로 빌드해야 있는데, rusqlite가 함께 빌드하는 SQLite(`libsqlite3-sys`의 `bundled`)는 늘 켠다. rowid 별칭 열과 `rowid`도 출처가 있다. 임시 테이블은 `temp`, 붙인 DB는 그 이름이다.
- **테스트**는 임시 폴더의 파일로 하고 Docker가 필요 없다. 10만 행을 받는 시간은 정수 열 하나 17 ms, 여섯 열 56 ms다(release).

## SQLite 드라이버의 타입 대응

SQLite는 값마다 타입이 있고 열의 선언 타입은 권장일 뿐이다. 값은 저장된 타입 그대로 바꾼다(`value.rs`).

| SQLite 값 | `Value` | 비고 |
|---|---|---|
| NULL | `Null` | |
| INTEGER | `Int` | `BOOLEAN` 열도 `0`/`1`로 보인다 |
| REAL | `Float` | 표시가 sqlite3 CLI와 다르다: `1.0`은 `1`, `Inf`는 `Infinity`, 지수 표기 |
| TEXT | `Text` | UTF-8이 아니면 `Bytes`. 날짜·시각·JSON도 저장한 글자 그대로다 |
| BLOB | `Bytes` | |

- **`ColumnKind`**: 선언 타입이 정수·실수·글자·BLOB 친화도면 그것, 아니면(`DECIMAL`, `DATE`, 계산식) 첫 행의 값, 그것도 없으면 `Text`다. 열 너비와 정렬(맞춤)에만 쓰므로 다른 타입의 값이 섞여도 된다.
- **DB 타입 이름**: 선언 타입 그대로, 없으면 첫 행 값의 타입 이름(`integer`, `real`, `text`, `blob`), 그것도 없으면 빈 글자다.

## SQL Server 드라이버의 연결과 실행

#76에서 정했다. 정한 이유와 검토한 안은 [Task #76 수행계획서](../plans/task_76.md) 3~4절에 있다. `dadb-driver-sqlserver`(`Driver::id` `sqlserver`)가 SQL Server 2017·2019·2022·2025에 연결한다. 트리와 DDL은 아래 "SQL Server 드라이버의 카탈로그와 DDL"에, 셀 편집과 자동완성은 위의 각 절에 있다.

- **통신은 드라이버가 직접 한다.** TDS 7.4를 tokio로 쓴다. 있는 크레이트(`tiberius-ng`, `tiberius`, `mssql-tds`)로는 배치 실행, 행 수, 트랜잭션 상태, 결과 여럿, SSH 터널, 인증서 실패의 갈래 가운데 하나 이상을 지킬 수 없다(수행계획서 3.1절). 새 외부 의존성은 없다.
- **연결 순서**: TCP나 SSH 터널(`dial`) → PRELOGIN → TLS(PRELOGIN 패킷 안에서 맺는다) → 로그인 → 읽기 전용 확인 → 커밋 방식. 전체 10초다. 서버에는 앱 이름(`DA-DB`, 트리는 `DA-DB tree`)만 알리고 PC 이름은 보내지 않는다.
  - TDS 8.0(`Encrypt=Strict`), Microsoft Entra ID 로그인, 다른 서버로의 안내(`ROUTING`)는 지원하지 않는다.
  - **Windows 계정**(#181): 지금 Windows에 로그인한 계정으로 로그인한다. Windows의 SSPI(`Negotiate`)가 만든 토큰을 로그인 메시지에 넣고, 서버의 답을 다시 SSPI에 넘겨 끝날 때까지 주고받는다(`windows_login.rs`). SSPI를 부르는 `unsafe`는 `sspi.rs`에만 둔다. SSPI는 도메인 컨트롤러를 기다릴 수 있어 `spawn_blocking`으로 부른다. SPN은 `MSSQLSvc/{전체 이름}:{포트}`이고, 도메인에서는 Kerberos, 아니면 NTLM을 Windows가 고른다. 내 자격을 서버가 다른 서버에 쓰게 하는 위임은 청하지 않는다. 토큰은 쓴 뒤 지운다(`Zeroizing`). 서버의 마지막 토큰에는 답하지 않고, 로그인의 결과는 그다음 메시지로 온다. 토큰이 길어 로그인 메시지의 패킷이 여럿이면 하나씩 보낸다. 서버는 로그인하는 동안 TLS 기록 하나에 패킷이 둘 들어 있으면 연결을 끊는다. 로그인 방법은 `NetworkTarget::login`(`LoginMethod`)이고, 드라이버가 받는 방법은 `NetworkDefaults::logins`가 알린다. Windows가 아닌 곳에서는 SQL 로그인만 알린다. 받지 않는 방법이면 서버에 닿기 전에 거절한다.
  - **명명된 인스턴스**(#181): 호스트가 `서버\이름`이면 그 서버의 SQL Server Browser(UDP 1434)에 포트를 묻고 연결한다(`browser.rs`). 1초씩 세 번 묻는다. SSH 터널과 프록시로는 UDP를 보내지 않아 묻지 않고, 포트를 입력하라고 알린다. 받는지는 `NetworkDefaults::host`(`HostForm`)가 알린다.
- **TLS**: 모드에서 만든 `rustls` 설정은 다른 드라이버와 같다(`dadb-driver-net`).

  | `TlsMode` | 뜻 |
  |---|---|
  | `Disable` | **로그인의 첫 패킷만** 암호화하고 그 뒤는 평문이다. 비밀번호는 늘 첫 패킷에 들어간다. 긴 Windows 토큰은 나머지가 평문으로 가지만 비밀번호가 아니다(실제 서버는 나머지까지 암호화하면 연결을 끊는다). TDS의 비밀번호는 되돌릴 수 있는 뒤섞기라 평문이나 다름없어서다(Microsoft 클라이언트도 그렇게 한다). 서버가 암호화를 강제하면 전부 암호화하고 `Transport::Tls`다 |
  | `Prefer` | 전부 암호화. 서버가 TLS를 모르면 평문 |
  | `Require`, `VerifyCa`, `VerifyFull` | 전부 암호화. 서버가 TLS를 모르면 실패 |

- **실행**: core가 나눈 문장 하나가 배치 하나다(SQL 배치 메시지. `sp_executesql`로 감싸지 않아 `#임시`·`USE`·`SET`이 세션에 남는다). 행은 `next_chunk`가 당길 때만 소켓에서 읽는다.
  - 배치 안에서는 서버의 규칙을 따른다. `XACT_ABORT`가 꺼져 있으면 에러 뒤의 문장도 실행된다. 그래서 에러를 모아 두고 응답을 끝까지 읽은 뒤 돌려준다.
  - 영향받은 행 수는 배치의 문장들이 알린 수의 합이다. 조회가 센 행은 뺀다(`DECLARE @a int = 1`도 서버는 조회 1행으로 센다). 프로시저 안의 수는 배치의 문장이 하나도 알리지 않았을 때만 쓴다.
  - 에러 메시지 없이 실패 표시만 오는 문장이 있다(트랜잭션 안의 `SHUTDOWN`). 마지막 알림을 에러로 보인다.
  - 서버가 쓰는 숨긴 열(`FETCH`의 `ROWSTAT`)은 `COLINFO` 토큰이 알린다. 열과 값에서 뺀다.
  - **어디서 버려도 어긋나지 않는다.** 패킷, 토큰, 행을 읽다 멈춘 자리를 연결이 들고 있어 다음 호출이 잇는다(MySQL 드라이버와 같은 약속). 가짜 서버로 응답의 모든 바이트에서 멈춰 보는 단위 테스트가 있다. 프로토콜과 맞지 않는 응답이면 연결을 더 쓰지 않는다.
  - `FOR JSON`·`FOR XML`의 긴 결과는 서버가 여러 행으로 나눠 보낸다. 나뉜 그대로 보인다.
  - **서버 메시지**(#155): 심각도 10 이하의 알림(`INFO` 토큰)을 메시지 칸에 넣는다. `PRINT`(0번)와 `RAISERROR('글', …)`(50000번)은 글만, 나머지는 `Msg 번호:`를 앞에 붙인다. DB와 언어를 바꿨다는 알림(5701, 5703)은 `USE`마다 오므로 넣지 않는다.
  - **한계**: `EXEC ('여러 줄')` 안의 에러는 서버가 그 글자열 안의 줄 번호만 알린다. 에디터 커서는 바깥 SQL의 같은 줄로 간다.
- **보내기**(`packet.rs`, #217): 패킷을 하나씩 쓰고, 앞 패킷을 내보낸 뒤에 다음 패킷을 쓴다. 암호화한 연결에서 SQL Server는 TLS 기록 하나에 패킷이 정확히 하나가 아니면 연결을 끊는다. 이어 붙여 쓰면 `rustls`가 여러 패킷을 한 기록에 넣는다.
- **취소**(`cancel.rs`): 같은 연결로 Attention 패킷을 보낸다. 연결을 따로 맺지 않으므로 비밀번호를 들고 있지 않고, 연결 수 한도와 상관없다. 소켓의 쓰기 쪽을 연결과 취소 핸들이 잠금 하나로 나눠 쓰고, 그 안에 "응답을 기다리는 요청이 있는지"와 "Attention을 보냈는지"를 함께 둔다. 보냈으면 확인(`DONE_ATTN`)을 읽은 뒤에만 다음 문장을 보내, 늦은 취소가 다음 문장을 멈추는 일이 없다.
  - **문장을 보낸 지 0.1초가 지나기 전에는 보내지 않는다**(`SETTLE`). SQL Server 2025는 문장과 거의 동시에(약 0.3 ms 안) 닿은 취소를 문장이 끝난 뒤에야 본다. 사람이 누르는 취소는 대개 이보다 늦어 기다리지 않는다.
  - 취소를 눌렀는데 그 문장이 에러로 끝나면 취소로 보인다. 서버가 둘을 구별할 표시를 보내지 않는다.
  - 값 하나가 수백 MB면 서버가 그 값을 다 보낸 뒤에야 멈출 수 있다.
  - 트랜잭션 안에서 취소해도 그 문장만 멈추고 트랜잭션이 남는다(`cancel_keeps_transaction`). 사용자가 `XACT_ABORT`를 켰으면 서버가 롤백한다.
- **트랜잭션 상태**: 서버가 트랜잭션의 시작·커밋·롤백을 `ENVCHANGE`로 알린다. 그 번호를 요청마다 붙인다. 수동 커밋은 `SET IMPLICIT_TRANSACTIONS ON`이고, 연결할 때 늘 켜거나 꺼서 서버 기본값(`user options`)을 덮는다. 읽기 전용 연결의 머리글 트랜잭션은 상태 칸에 넣지 않는다.
  - `BEGIN TRAN`은 겹쳐 쓸 수 있고 `COMMIT`은 안쪽 하나만 닫는다. 수동 커밋에서는 `BEGIN TRAN` 하나만 써도 겹친다. 커밋 문장 뒤에도 트랜잭션이 열려 있으면 `CommandOutcome::CommitLeftOpen`으로 알린다. 여러 문장 실행은 멈추지 않는다(다음 `COMMIT`이 바깥을 닫는 스크립트가 보통이다).
- **에러 대응**

  | SQL Server | core |
  |---|---|
  | 닿지 못함, 시간 초과, SQL Server가 아닌 서버 | `ConnectError::Unreachable` |
  | 로그인할 때의 에러(비밀번호 18456, 없는 DB 4060 등) | `ConnectError::Rejected` |
  | 실행 중 에러(심각도 11 이상) | `QueryError::Server`. `native_code`에 번호, 위치는 줄 번호에서 만든다. 프로시저 안의 에러면 프로시저 이름과 줄을 자세한 설명에 적는다 |
  | 연결이 끊김(`KILL`, 서버 종료) | `QueryError::ConnectionLost` |
  | 취소를 보낸 뒤 실패로 끝남 | `QueryError::Cancelled` |

## SQL Server 드라이버의 타입 대응

값은 바이너리로 온다(`decode.rs`, I/O 없는 순수 함수). 타입마다 경계값을 세 버전(2017·2022·2025)의 서버 글자와 견주어 확인한다(`tests/types.rs`).

| SQL Server 타입 | `Value` | 비고 |
|---|---|---|
| `bit` | `Bool` | |
| `tinyint`~`bigint` | `Int` | |
| `decimal`, `numeric`, `money`, `smallmoney` | `Decimal` | |
| `real`, `float` | `Float` | |
| `char`, `varchar`, `text` | `Text` | 열의 정렬 규칙이 정한 코드 페이지로 푼다(`collation.rs`, `encoding_rs`) |
| `nchar`, `nvarchar`, `ntext`, `xml` | `Text` | UTF-16 |
| `binary`, `varbinary`, `image`, `rowversion` | `Bytes` | `rowversion`의 타입 이름은 `binary`로 온다 |
| `uniqueidentifier` | `Uuid` | |
| `date`, `time`, `datetime`, `smalldatetime`, `datetime2` | `Date`, `Time`, `Timestamp` | 일곱째 자리까지. `datetime`은 1/300초 눈금을 서버처럼 밀리초로 반올림한다 |
| `datetimeoffset` | `TimestampTz` | 값에 든 오프셋으로 보인다 |
| `sql_variant` | 안의 타입대로 | |
| `geometry`, `geography`, `hierarchyid`, CLR 타입 | `Bytes` | 글로 보려면 `.ToString()`을 쓴다 |

- UTF-8 정렬의 `varchar`, `json`(2025), `vector`(2025)는 머리글의 타입이 `nvarchar`로 보인다. 클라이언트가 안다고 알려야 제 타입으로 온다. 알리지 않으면 서버가 `nvarchar`로 바꿔 보내며 값은 그대로다.
- **정렬 규칙**: 2022의 정렬 규칙 5,508개를 언어와 코드 페이지로 묶은 226개에서 글자 약 3천 자를 서버가 스스로 바꾼 글자와 견주었다. 다른 것은 두 글자(코드 페이지 874와 950에 하나씩, 쓰이지 않는 바이트와 글상자 문자)뿐이다.

## SQL Server 드라이버의 카탈로그와 DDL

#77에서 정했다. 정한 이유와 검토한 안은 [Task #77 수행계획서](../plans/task_77.md) 3절에 있다. 2017·2019·2022·2025에서 확인한다.

- **트리 조회**(`catalog.rs`): `sys` 카탈로그 뷰를 읽는다. 볼 수 있는 객체만 나오고 특별한 권한이 필요 없다. 새 버전에만 있는 칸은 옛 버전에서 빈 값으로 읽게 해 조회를 하나로 둔다. 이름은 DB의 정렬 규칙으로 견준다.
  - 트리 연결은 `READ UNCOMMITTED`와 `LOCK_TIMEOUT 10000`으로 둔다. 다른 세션이 `CREATE TABLE`을 하고 커밋하지 않으면 기본 격리 수준에서는 그 DB의 객체 목록이 멈춘다. 대가로 나중에 롤백될 테이블이 잠깐 보일 수 있다. 이름을 번호로 바꾸는 `OBJECT_ID()`는 이 설정과 상관없이 잠금을 기다려 트리에서는 쓰지 않는다(편집할 테이블을 가릴 때만 쓴다).
  - 사용자가 만든 타입(`CREATE TYPE`)은 그 타입의 권한이 있어야 보인다. 테이블을 읽고 쓰기만 하는 로그인에게는 바탕 타입(`varchar(10)`)으로, 바탕이 없는 테이블·CLR 타입은 `(볼 권한이 없는 타입)`으로 보인다.
  - DB의 정렬이 서버와 달라도 된다(한글 윈도에서 만든 `Korean_Wansung_CI_AS` DB 등). 정렬 이름끼리 견줄 때는 한쪽 정렬을 정해 준다.
  - 기본값 제약은 `제약` 묶음에 넣지 않는다. 열마다 하나씩 생긴다.
  - 이름 범위(`name_scope`): 함수·프로시저·시퀀스·트리거는 스키마, 인덱스와 제약은 관계다.
  - 테이블 1만 개에서 목록 36 ms, 열 29 ms다(중앙값, 로컬 컨테이너).
- **DDL**(`ddl.rs`, 글을 잇는 순수 함수는 `script.rs`): 서버에 `SHOW CREATE TABLE` 같은 것이 없다.

  | 대상 | 얻는 곳 |
  |---|---|
  | 테이블, 인덱스, 제약, 시퀀스 | 카탈로그로 짓는다. 열의 성질(`IDENTITY`, 계산 열, `SPARSE`, 가림, 정렬 규칙), 제약·인덱스의 설정, 열 저장 인덱스, 압축, 꺼 둔 제약·인덱스·트리거, 주석(`MS_Description`)까지 |
  | 뷰, 함수, 프로시저, 트리거 | 서버가 저장한 글(`sys.sql_modules`). 만들 때 `QUOTED_IDENTIFIER`나 `ANSI_NULLS`가 꺼져 있었으면 그 설정을 앞뒤에 붙인다 |

  - 문장은 `GO` 줄로 나눈다. 뒤에 `;`를 붙이면 줄 주석으로 끝나는 글에서 주석 안으로 들어간다.
  - **글로 다 옮기지 못하면 알린다.** 시스템 버전 관리, 파티션 구성표, 메모리 최적화, 변경 추적, `LOCK_ESCALATION`, `ANSI_PADDING`을 끄고 만든 열, XML·공간 인덱스, 암호화된 트리거, 볼 권한이 없는 식과 타입 등이 있으면 `-- 이 글에 없는 것: …`을 넣는다. 암호화해 만든 객체는 `DdlGap::Encrypted`다. 권한(`GRANT`), 통계, 전체 텍스트 인덱스, 다른 확장 속성, 번호를 붙인 프로시저(`p;2`)의 둘째부터는 넣지도 알리지도 않는다.
  - 글자 리터럴은 `\` 바로 뒤의 줄바꿈을 두 번 쓴다(`\\⏎⏎`). 서버가 리터럴 안의 `\`와 줄바꿈 한 쌍을 지운다.
  - 이름을 바꾼 객체(`sp_rename`, 스키마 옮기기)는 서버가 옛 이름의 글을 그대로 준다. core `rename_module`이 머리의 이름(트리거는 걸린 테이블도)을 지금 이름으로 고친다. 본문이 쓰는 옛 이름은 고치지 않는다.
  - **되돌려 확인**(`tests/ddl.rs`): 객체를 만들고 DDL을 읽은 뒤, 지우고 그 글을 에디터가 나누는 대로 실행해 카탈로그 뷰 14개의 모든 칸을 앞뒤로 견준다. 드라이버가 읽지 않는 칸도 보므로 모르는 속성이 빠져도 드러난다.
- **관계 정보**: 행 수와 크기는 `sys.partitions`·`sys.allocation_units`에서 읽는다(특별한 권한이 필요 없다). 저장 방식은 `CLUSTERED`·`HEAP`·`CLUSTERED COLUMNSTORE`다.
- **남은 한계**: 에디터가 `EXECUTE AS USER`로 사용자를 바꾸면 트리 연결은 그 사용자의 기본 스키마와 권한을 모른다.
- **로그인 표시** `fUseDB`를 켠다. 켜지 않으면 서버가 DB가 바뀐 것을 알리지 않는다. DB와 언어가 바뀌었다는 안내(5701, 5703)는 메시지로 모으지 않는다.

## ClickHouse 드라이버

#185에서 정했다. 정한 이유와 검토한 안은 [Task #185 수행계획서](../plans/task_185.md)에 있다. 26.12와 25.8(LTS)에서 확인한다.

- **HTTP를 직접 말한다**(`http.rs`, `exchange.rs`, `client.rs`): 포트는 8123, TLS는 8443이다. 결과는 `RowBinaryWithNamesAndTypes`로 받아 타입 이름을 읽고(`types.rs`) 값으로 바꾼다(`decode.rs`). `readonly`와 `session_id` 같은 설정은 요청마다 매개변수로 붙인다. 비밀번호는 요청 머리에만 있다.
- **TLS `선호`**: 평문과 TLS의 포트가 따로라 물어볼 수 없다. TLS로 먼저 말하고 서버가 알아듣지 못하면 평문으로 다시 연결한다. 25.8의 평문 포트는 TLS의 무작위 바이트를 덜 온 HTTP 요청으로 읽고 답하지 않을 때가 있어(약 2%), 2초 동안 답이 없으면 처음 연결을 둔 채 하나 더 열어 먼저 온 답을 쓴다(#242).
- **소켓은 뒤에서 도는 작업이 읽는다**(`exchange.rs`). 앱이 당기지 않으면 1 MB까지만 받아 둔다. 서버는 30초(`http_send_timeout`) 동안 보내지 못하면 연결을 끊으므로, 쉬는 동안에도 5초마다 768 KiB를 받는다. 서버는 소켓의 보내기 버퍼가 3분의 1쯤 비어야 다시 보내고, SSH 터널에서는 창이 1 MiB씩 열려 앱이 2.15 MiB까지 받아야 할 때가 있었다. 10초마다 1 MiB는 그래서 가끔 끊겼다([Task #246 수행계획서](../plans/task_246.md)). 상한은 64 MiB이고, 앱이 결과를 열어 두는 5분 동안은 50 MiB쯤이다.
- **결과 중간의 오류**: 상태 200으로 시작한 뒤 난 오류는 본문 끝에 온다. 서버가 머리에 알린 꼬리표(`X-ClickHouse-Exception-Tag`)로 가려 그 앞의 행을 주고 오류를 알린다.
- **세션**(`session.rs`): 에디터 연결만 `session_id`를 쓴다. `SET`, `USE`, 임시 테이블이 남는다. 세션은 서버가 받는 가장 긴 시간(기본 1시간)으로 청하고, 쉬는 동안 지키는 요청은 보내지 않는다. 쓰지 않으면 재우고 요청이 오면 깨워 요금을 매기는 클라우드가 있어서다. 사라진 세션은 조용히 새로 만들지 않고 끊긴 것으로 알린다(`session_check`). 새 세션에서는 `USE`로 고른 데이터베이스가 아닌 곳에 쓸 수 있다.
- **취소**(`cancel.rs`): 문장마다 붙인 `query_id`를 다른 연결에서 `KILL QUERY … ASYNC`로 멈춘다. 이름이 문장 하나만 가리켜 늦은 취소가 다음 문장을 멈추지 않는다.
  - 25.8은 `system.processes`를 읽을 권한이 없으면 자기 문장도 `KILL`하지 못한다. 그때는 같은 이름의 새 문장에 `replace_running_query`를 붙여 밀어낸다.
  - 결과를 보내다 막힌 문장은 `KILL`을 받아도 막힌 것이 풀려야 멈춘다. 0.1초 안에 답이 없으면 결과를 받던 소켓을 닫아 풀어 준다(`HangUp`). 남은 것을 받아서 풀면 서버가 묶음 하나(수십 MB일 수 있다)를 다 보낸 뒤에야 멈춰, SSH 터널로는 1.5초, 느린 회선이면 그보다 오래 걸린다.
  - 소켓을 닫는 것만으로는 취소가 아니다. 서버는 계산을 끝까지 하고 그동안 세션을 잠근다. 그래서 다 받지 않고 버린 결과도 서버에 멈추라고 한다(`Running`의 `Drop`).
- **읽기 전용**: 요청마다 `readonly`를 붙이고 걸렸는지 확인한다. 걸 수 없으면 연결하지 않는다.
- **실행 중인 쿼리**(`activity.rs`): `system.processes`를 읽는다. 볼 권한이 없으면 서버의 오류를 보인다.
- **카탈로그**(`catalog.rs`, `definition.rs`, `ddl.rs`): 데이터베이스가 스키마다. `system.*`은 볼 수 있는 것만 준다. 제약과 인덱스는 서버가 저장한 `CREATE` 글에서 읽는다. 딕셔너리는 외부 테이블로 보인다. DDL은 서버의 글(`create_table_query`)이다. 뷰의 열 일부만 볼 수 있는 사용자에게 26.12는 이 글을 비운다.
- **시점은 함수로 쓴다**: 글자로 쓰면 열이나 서버의 시간대로 읽는다. 초 단위이고 1970~2106년이면 `toDateTime('…', 'UTC')`, 그 밖은 `toDateTime64('…', 자릿수, 'UTC')`다. 25.8은 `DateTime` 열에 `toDateTime64`를 받지 않고, 소수 초가 붙은 `toDateTime`은 오류 없이 1970년으로 읽는다. 25.8은 UTC로 1900년보다 앞인 시점도 다른 날로 넣는다.

| ClickHouse 타입 | `Value` |
|---|---|
| `Bool`, `Int8`~`Int64`, `UInt8`~`UInt64` | `Bool`, `Int`(`i64`를 넘는 `UInt64`는 `Decimal`) |
| `Int128`·`Int256`·`UInt128`·`UInt256`, `Decimal` | `Decimal` |
| `Float32`, `Float64`, `BFloat16` | `Float` |
| `String`, `FixedString`, `Enum` | `Text`. UTF-8이 아니면 `Bytes`다 |
| `Date`, `Date32`, `Time`, `Time64` | `Date`, `Time`. 하루를 넘는 시각은 `Other` |
| `DateTime`, `DateTime64` | `TimestampTz`. 열의 시간대와 상관없이 PC 시간대로 보인다 |
| `UUID`, `IPv4`, `IPv6`, `JSON` | `Uuid`, `Inet`, `Json` |
| `Array`, `Map`, `Tuple`, 도형 | 서버가 쓰는 글자의 `Other` |
| `Variant`, `Dynamic` | 값마다 든 타입의 것 |
| `AggregateFunction` 등 | 읽지 않는다. 열 이름과 바꿔 조회하는 방법을 알린다 |

## DuckDB 드라이버

#186에서 정했다. 정한 이유와 검토한 안은 [Task #186 수행계획서](../plans/task_186.md)에 있다. 엔진은 v2.0.1 하나로 고정한다.

- **엔진은 실행 파일에 넣지 않는다**(`library.rs`, `engine.rs`): 공식 라이브러리(`duckdb.dll`, 62 MB)를 실행 파일 옆에 두고 DuckDB에 처음 연결할 때 부른다. 쓰지 않는 사람의 시작 시간과 메모리는 그대로다. 절대 경로로만 부른다. 이름으로 찾으면 작업 폴더나 `PATH`에 남이 둔 파일이 앱 안에서 실행된다. 개발 빌드는 `scripts/fetch_duckdb.ps1`이 받아 둔 `target/duckdb/`도 본다. 버전이 다르면 쓰지 않는다. 없어질 예정인 함수를 쓰고, 선언을 그 버전의 헤더에서 옮겼기 때문이다.
- **연결마다 스레드 하나**(`worker.rs`): 엔진은 동기 라이브러리다. 결과가 열려 있는 동안 같은 연결의 다른 문장을 받지 않으므로, 다음 요청이 오면 결과를 먼저 닫는다. `unsafe`는 `ffi.rs`, `engine.rs`, `kind.rs`, `vector.rs`, `exit.rs`에만 있다.
- **프로세스가 끝날 때**(`exit.rs`, #234): C 런타임이 엔진의 정적 객체를 부수는 동안 연결 스레드가 엔진 안에 있으면 죽는다. Linux에서는 본 스레드가 끝나면서 도는 문장을 멈추고 스레드가 모두 나오기를 2초까지 기다린다. `atexit`이 아니라 본 스레드의 지역 객체로 건다. 엔진은 정적 객체의 일부를 문장을 처음 실행할 때 만들고, `atexit`은 늦게 건 것부터 부른다. Windows는 다른 스레드를 먼저 멈춰서 기다리지 않는다. macOS는 #190에서 정한다.
- **같은 파일의 연결들은 인스턴스 하나를 나눠 쓴다**: 엔진의 인스턴스 캐시로 연다. 읽기 전용은 인스턴스의 설정이라 읽기·쓰기와 함께 열 수 없다. 방금 끊은 연결이 파일을 놓기를 1초까지 기다린다(`open.rs`).
- **여는 설정**: 확장을 저절로 내려받지 않는다(`autoinstall_known_extensions=false`). `https://` 파일을 읽는 문장 하나가 바깥으로 연결을 만들기 때문이다. 오류는 JSON으로 받아(`errors_as_json`) 난 자리를 안다.
- **취소**(`cancel.rs`): `duckdb_interrupt`는 도는 문장만 멈추고 쉬는 연결에는 아무 일도 하지 않아, 늦은 취소가 다음 문장에 걸리지 않는다. 시작하기 전의 취소는 표시로 남겨 문장을 시작한 뒤에 한 번 더 본다.
- **트랜잭션**: 상태를 물을 곳이 없어 문장의 종류와 결과로 안다. 트랜잭션 안의 오류는 구문 오류와 취소를 포함해 모두 트랜잭션을 못 쓰게 한다. 그 뒤의 `COMMIT`은 엔진이 성공이라고 답하면서 되돌리므로 `CommitRolledBack`으로 알린다. 저장점이 없어 열린 트랜잭션에서는 셀을 저장하지 않는다(`SqlDialect::has_savepoints`).
- **결과 열의 출처**(`names.rs`): 엔진이 알려 주지 않는다. 테이블 하나만 읽는 문장이면 실행하기 전에 `json_serialize_sql`로 구문 나무를 받아 고른 것이 열 그대로인지 본다. 이름이 임시 테이블이나 붙인 DB와 겹치거나 `USE`로 DB를 바꿨으면 출처를 주지 않는다.
- **카탈로그**(`catalog.rs`, `ddl.rs`, `outline.rs`): 표 함수(`duckdb_tables()` 등)를 읽고 늘 지금 DB로 거른다. 외래 키가 가리키는 테이블은 만들 때 적은 글자로 와서 실제 이름으로 맞춘다. 제약에 붙인 이름은 엔진이 저장하지 않는다.

| DuckDB 타입 | `Value` |
|---|---|
| `BOOLEAN`, `TINYINT`~`BIGINT`, `UTINYINT`~`UINTEGER` | `Bool`, `Int` |
| `UBIGINT`, `HUGEINT`, `UHUGEINT`, `BIGNUM`, `DECIMAL` | `Decimal` |
| `FLOAT`, `DOUBLE` | `Float` |
| `VARCHAR`, `ENUM` | `Text`. UTF-8이 아니면 `Bytes`다 |
| `BLOB`, `UUID`, `JSON` | `Bytes`, `Uuid`, `Json` |
| `DATE`, `TIME`, `TIMESTAMP`(초~나노초) | `Date`, `Time`, `Timestamp`. `infinity`는 `Other` |
| `TIMESTAMPTZ`, `TIMETZ` | `TimestampTz`(PC 시간대로 보인다), `TimeTz` |
| `INTERVAL`, `BIT` | `Interval`, `Other` |
| 목록, 배열, 구조체, 맵, 공용체 | 엔진이 `VARCHAR`로 바꾼 것과 같은 글자의 `Other`(`text.rs`). 다시 그 타입으로 읽힌다 |
