---
kind: canonical
status: active
canonical: mydocs/tech/architecture.md
last_verified: 2026-12-04
---

# 아키텍처

core 타입이나 Driver trait을 고칠 때 이 문서를 본다. 아키텍처 원칙(UI 스레드에서 DB I/O 금지, 결과 스트리밍 등)은 매 세션 필요하므로 [CLAUDE.md 5절](../../CLAUDE.md)에만 둔다. 기술 스택은 [기술 스택](tech_stack.md)에 있다.

## 크레이트 구조

```
crates/
  app/          # dadb-app. GPUI 앱. 화면만 담당. core, config, ssh, dadb-drivers만 의존하고 드라이버 크레이트는 직접 의존하지 않는다
  core/         # dadb-core. 도메인 타입(ConnectionConfig, Value, ResultChunk 등)과 Driver trait, Tunnel trait
  config/       # dadb-config. 연결 목록 파일(connections.toml)과 OS 키체인, SSH 호스트 키 파일(known_hosts), 연결 입력값 검증, 에디터 작업 공간(editor/, #50)
  ssh/          # dadb-ssh. SSH 터널(#29). 드라이버는 이 크레이트를 모르고 core의 Tunnel만 안다
  drivers/
    registry/   # dadb-drivers. 켜진 드라이버 목록. 드라이버를 Cargo feature로 켜고 끈다(기본: postgres, mysql, sqlite)
    net/        # dadb-driver-net. 네트워크 드라이버가 함께 쓰는 연결 맺기(TCP, SSH 터널)와 TLS 설정·인증서 실패 분류(#27, #29)
    postgres/   # dadb-driver-postgres
    mysql/      # dadb-driver-mysql. MySQL과 MariaDB(#27)
    sqlite/     # dadb-driver-sqlite. SQLite 파일(#28)
    ...         # DB별 구현(dadb-driver-*)
```

DB를 더할 때는 드라이버 크레이트를 만들고 `dadb-drivers`의 기능과 목록에 한 줄씩 더한다. app은 고치지 않는다(CLAUDE.md 5절). #28(SQLite)에서 app과 config를 한 줄도 고치지 않고 파일 DB가 붙는 것을 확인했다(core에는 방언, SQLSTATE 없는 에러 표시, 정수·실수 정렬을 더했다). 목록 순서가 새 연결 대화상자의 DB 칸 순서이고, 첫 드라이버가 처음 값이자 측정 모드 연결(`DADB_PROBE_CONNECT`)의 드라이버다.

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
    async fn connect(&self, config: &ConnectionConfig) -> Result<Box<dyn Connection>, ConnectError>;
}

#[async_trait::async_trait]
pub trait Connection: Send {
    fn transport(&self) -> Transport;        // Plain 또는 Tls. 실제로 맺은 연결의 값(#19)
    fn cancel_handle(&self) -> Arc<dyn CancelHandle>;
    async fn execute(&mut self, sql: &str) -> Result<Execution<'_>, QueryError>;
    async fn schemas(&mut self) -> Result<Vec<SchemaInfo>, QueryError>;                    // 스키마 트리(#24)
    async fn relations(&mut self, schema: &str) -> Result<Vec<RelationInfo>, QueryError>;
    async fn columns(&mut self, schema: &str, relation: &str) -> Result<Vec<ColumnMeta>, QueryError>;
    async fn search_path(&mut self) -> Result<Vec<SchemaInfo>, QueryError>;                // 자동완성(#25)
}

pub enum Execution<'c> {
    Rows(Box<dyn ResultStream + 'c>),        // 열이 있는 결과
    Command { rows_affected: Option<u64> },  // 열이 없는 결과(UPDATE, CREATE 등)
}

pub struct ChunkLimit { pub rows: usize, pub bytes: usize }  // 묶음 하나의 한도(#22)

#[async_trait::async_trait]
pub trait ResultStream: Send {
    fn columns(&self) -> &Arc<[ColumnInfo]>;
    async fn next_chunk(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError>;
    fn finished(&self) -> bool;              // 결과의 끝을 이미 읽었는지(#22)
}

#[async_trait::async_trait]
pub trait CancelHandle: Send + Sync {
    fn reset(&self);                         // 취소 요청 표시를 지운다. 세션이 문장 시작 직전에 부른다(#22)
    async fn cancel(&self) -> Result<(), CancelError>;  // 서버가 처리한 뒤에 돌아온다(#22)
}
```

- **취소 핸들은 연결과 따로 있다.** 결과 스트림이 연결을 `&mut`로 빌리는 동안에도 다른 작업(화면이 보낸 취소)이 불러야 하기 때문이다. 실행하기 전에 받아 둔다.
- **결과 스트림은 연결을 빌린다.** 다 받지 않은 결과가 있는 연결에서는 다음 쿼리를 실행할 수 없다. 컴파일러가 막는다.
- **묶음 크기는 부르는 쪽이 정한다**(#22). `next_chunk`는 `limit.rows`행(0이면 1)이 모이거나, 값 바이트의 합이 `limit.bytes` 이상이 되거나, 결과가 끝나면 돌려준다. 묶음은 적어도 1행이다(행 하나가 바이트 한도보다 커도 넣는다). 바이트는 서버가 보낸 값의 크기로 센다(NULL은 0). 끝난 뒤와 에러를 돌려준 뒤에는 `None`이다.
  - **요청보다 적게 온 묶음이 끝을 뜻하지 않는다.** 바이트 한도에서 잘렸을 수 있다. 끝은 `finished()`로 안다.
- **열이 없는 문장**은 끝까지 실행한 뒤 `Command`로 영향받은 행 수만 돌려준다. 열 0개인 `ResultChunk`는 만들지 않는다.
- **오래 걸리는 쿼리는 `execute`에서도 기다릴 수 있다.** PostgreSQL 서버는 출력 버퍼(약 8KB)가 차거나 문장이 끝날 때 응답을 보낸다. 그래서 `SELECT pg_sleep(60)`은 `execute`가 60초를 기다리고, 작은 행을 천천히 내는 쿼리는 첫 행이 일찍 만들어져도 문장이 끝날 때 한꺼번에 온다. 클라이언트 쪽에서 "받아 둔 행을 먼저 보여 주기"로는 첫 화면을 앞당길 수 없다. 화면은 `execute`를 부른 때부터 실행 중으로 보여야 하고, 취소 핸들은 `execute`와 `next_chunk` 어느 쪽을 기다리든 쓸 수 있다.
- **결과를 다 받지 않고 버리면** PostgreSQL 드라이버는 남은 행을 받아서 버린다. 그동안 같은 연결의 다음 쿼리는 기다린다. 그래서 화면은 실행 중이거나 결과를 열고 있는 세션을 버리거나 다시 실행할 때 먼저 취소를 보낸다(#9, 아래 "app과 드라이버 연결").
- **취소 요청과 다음 문장의 순서**(#22). 서버는 취소가 성공했는지 알려 주지 않는다. PostgreSQL 취소는 쿼리가 아니라 백엔드(연결)를 가리켜서, 쿼리가 끝난 뒤 늦게 닿은 취소는 그사이 시작된 다음 쿼리를 멈춘다(서버 에러 57014). 쉬는 백엔드에 닿은 취소는 서버가 버린다. 그래서 두 가지를 약속한다.
  - `CancelHandle::cancel`은 **서버가 요청을 처리한 뒤에 돌아온다.** 세션은 나가 있는 취소가 모두 돌아온 뒤에 다음 문장을 보낸다(아래 "app과 드라이버 연결"의 `CancelGate`).
  - 드라이버는 취소 요청 표시(사용자 취소와 시간 초과를 가리는 표시)를 `execute`에서 지우지 않는다. 세션이 문장을 시작하기 직전에 `reset`으로 지운다. 실행을 시작한 뒤에 지우면 그사이 온 취소 표시가 지워진다.
  - MySQL(#27)의 `KILL QUERY`도 연결을 가리키므로 같은 약속을 지킨다. 다른 연결로 보내는 문장이라 응답이 오면 처리된 것이다. SQLite(#28)의 `sqlite3_interrupt`는 같은 프로세스 안에서 바로 걸리고, 실행 중인 문장이 없으면 아무 일도 하지 않는다(확인함). 드라이버는 취소를 문장 번호에 묶어, `reset` 뒤 아직 시작하지 않은 문장도 멈추고 다음 문장에는 걸리지 않게 한다(아래 "SQLite 드라이버의 연결과 실행").
- 드라이버 구현은 tokio 런타임 안에서 부른다.
- 드라이버는 한 번에 문장 하나를 실행한다. 여러 문장은 세션이 나눠 차례로 보낸다(#22, 아래).
- **메타데이터 조회**(#24): `schemas`, `relations`, `columns`. 화면은 트리 전용 연결에서만 부른다(아래 "app과 드라이버 연결"). 시스템 스키마는 드라이버가 빼고, 순서도 드라이버가 정한다(스키마·관계는 이름순, 열은 정의 순서). 없는 스키마나 관계는 빈 목록이다. 이름은 따옴표 없는 원래 이름이고, SQL에 넣을 때 core `quote_identifier`가 붙인다. 타입은 core `catalog.rs`의 `SchemaInfo`, `RelationInfo { name, kind: RelationKind }`, `ColumnMeta { name, type_name, nullability, key }`다.
- **`search_path`**(#25): 스키마 없이 쓴 이름을 서버가 찾는 스키마, 찾는 순서대로다(PostgreSQL 서버는 `current_schemas(false)`. `$user`를 풀고 없는 스키마와 암묵적 `pg_catalog`는 뺀다). 트리 연결에서만 부르고, 자동완성이 짧은 이름으로 낼 관계를 정할 때 쓴다. 이 연결의 설정이라 에디터 연결에서 `SET search_path`로 바꾼 것은 보이지 않는다.
  - PostgreSQL 드라이버는 시스템 카탈로그(`pg_namespace`, `pg_class`, `pg_attribute`, `pg_index`)를 직접 읽는다(`catalog.rs`). `information_schema`는 권한이 있는 객체만 보여 주고 느려서 쓰지 않는다. 파티션(`relispartition`, 10+)은 부모만 보인다. 타입 표기는 `format_type`(psql `\d`와 같다)이다. 정한 이유는 [Task #24 수행계획서](../plans/task_24.md) 3.2~3.3절, 4.4~4.5절에 있다.
  - MySQL 드라이버는 `information_schema`를 읽는다. MySQL의 DB(`CREATE DATABASE`)를 스키마로 보인다(아래 "MySQL 드라이버의 연결과 실행").
- **읽기 전용 약속**(#20): `config.access`가 `ReadOnly`면 드라이버는 DB가 쓰기를 거절하게 걸고, 걸렸는지 확인한 뒤에 연결을 돌려준다. 확인하지 못하면 `ConnectError::ReadOnlyNotApplied`로 실패한다. 아래 "안전 장치" 절.

**연결 설정**(#27에서 두 모양으로 넓혔다. [Task #27 수행계획서](../plans/task_27.md) 3.11절, 4.5절)

```rust
pub struct ConnectionConfig { pub target: Target, pub access: AccessMode }  // 접근 방식(#20)
pub enum Target {
    Network(NetworkTarget),  // host, port, user, password, database, tls, route
    File(FileTarget),        // path
}
pub enum Route { Direct, Tunnel(Arc<dyn Tunnel>), Unopened }  // DB까지 가는 길(#29, 아래 "SSH 터널")
pub enum TargetForm { Network(NetworkDefaults), File }   // 드라이버가 받는 모양
pub struct NetworkDefaults { pub port: u16, pub user: &'static str, pub database: &'static str }
```

- 비밀번호는 `NetworkTarget` 안에 있다. `Password` newtype이라 `Debug`로 찍어도 나오지 않는다(CLAUDE.md 7절). 파일 DB는 비밀번호를 받지 않는다.
- 드라이버는 자기 모양이 아닌 대상을 받으면 `ConnectError::UnsupportedTarget`으로 실패한다. app은 연결하기 전에 프로필 모양과 드라이버 모양을 맞춰 보므로 보통은 닿지 않는다(아래 "연결 저장"의 모양 불일치).
- 네트워크를 거치지 않는 연결(파일)의 `Connection::transport`는 `Transport::Local`이다. 상태 줄은 암호화 표시 없이 `연결됨: 이름`이다.
- `NetworkDefaults`는 새 연결 대화상자의 처음 값이다. PostgreSQL은 `5432`, `postgres`, `postgres`, MySQL/MariaDB는 `3306`, `root`, 빈 DB다.
- 파일 모양 드라이버는 SQLite다(#28). app의 화면 시험은 가짜 파일 드라이버로 한다.

**TLS**(#19, [Task #19 수행계획서](../plans/task_19.md) 3절): `TlsMode`는 libpq의 `sslmode`와 이름과 뜻이 같다. 네트워크가 없는 드라이버는 쓰지 않는다.

| `TlsMode` | 화면 이름 | 서버 인증서 | 서버가 TLS를 받지 않으면 |
|---|---|---|---|
| `Disable` | 끔 | – | 평문 |
| `Prefer` | 가능하면(새 연결 기본값) | 검증하지 않음 | 평문 |
| `Require` | 필수 | 검증하지 않음 | 실패 |
| `VerifyCa { ca_file }` | 인증서 검증(CA만) | CA 파일로 체인과 유효 기간. 호스트 이름은 보지 않음(IP 접속, 터널) | 실패 |
| `VerifyFull { ca_file: Option }` | 인증서 검증(전체) | CA, 유효 기간, 호스트 이름. CA 파일이 없으면 OS가 검증한다 | 실패 |

- CA 파일을 지정하면 그 파일의 인증서만 믿는다(OS 저장소는 쓰지 않는다). 드라이버가 연결할 때 tokio 작업 스레드에서 읽는다.
- PostgreSQL 드라이버는 `rustls`(`ring`)와 `tokio-postgres-rustls`를 쓰고, OS 검증은 `rustls-platform-verifier`가 한다. 공급자는 설정마다 넘기고 프로세스 기본값은 건드리지 않는다. 취소 요청도 연결과 같은 TLS 설정으로 보낸다.
- 모드에서 `rustls` 설정을 만드는 일과 인증서 실패를 `TlsFailure`로 나누는 일은 `dadb-driver-net`(`tls.rs`)에 있고 두 드라이버가 함께 쓴다(#27). MySQL 드라이버는 `tokio-rustls`로 연결 중간에 TLS로 바꾼다(아래 "MySQL 드라이버의 연결과 실행").
- `Connection::transport`는 "가능하면"이 실제로 암호화됐는지 알리려고 둔다. 드라이버는 핸드셰이크를 마쳤는지로 정하고, 연결할 때 쿼리를 더 보내지 않는다. 화면은 상태 줄에 `연결됨: 이름 · TLS` / `· 암호화 안 됨`으로 보인다.

**에러**: 상황별 enum으로 나눈다([Rust 코딩 지침](../manual/rust_style.md) 3절). 드라이버의 원인 에러는 `BoxError`로 담는다.

| enum | 갈래 | 뜻 |
|---|---|---|
| `ConnectError` | `Unreachable(BoxError)` | 서버에 닿지 못함(주소, 포트, 시간 초과) |
| | `Rejected(ServerError)` | 서버가 거절함(인증 실패, DB 없음, 연결 수 초과) |
| | `ReadOnlyNotApplied` | 읽기 전용을 요청했는데 DB에 걸지 못했거나 걸렸는지 확인하지 못함(#20) |
| | `Auth(AuthFailure)` | 클라이언트 쪽에서 인증을 마치지 못함(#21). 갈래: `UnsupportedMethod { supported }`(서버가 요구한 방식을 드라이버가 지원하지 않음. 화면은 지원 방식을 안내한다), `Other`(서버가 보낸 인증 응답이 맞지 않음 등). 서버가 비밀번호를 거절한 것은 `Rejected`다 |
| | `Tls(TlsFailure)` | TLS 연결이나 인증서 검증 실패. 갈래: `ServerRefused`(서버가 TLS를 받지 않음), `UnknownIssuer`, `NameMismatch { host, presented }`, `Expired`, `NotYetValid`, `Revoked`, `CaFile { path, reason }`, `Other`. 화면은 갈래마다 할 일을 안내한다 |
| | `UnsupportedTarget` | 드라이버가 받지 않는 모양의 연결 설정(네트워크 드라이버에 파일 대상 등)(#27). 화면은 연결을 새로 만들게 안내한다 |
| `QueryError` | `Cancelled` | 사용자가 요청한 취소. `statement_timeout`처럼 서버가 스스로 멈춘 것은 `Server`다 |
| | `Server(ServerError)` | 서버 에러. 문법 오류도 여기에 온다 |
| | `ConnectionLost(BoxError)` | 연결이 끊김. PostgreSQL 드라이버는 서버 에러의 severity가 FATAL·PANIC이면 이것으로 본다(서버가 세션을 끝낸다). severity를 보내지 않는 9.6 미만 서버만 SQLSTATE(08xxx, 57P01~57P03)로 본다. ERROR 수준의 08xxx(`dblink`가 다른 서버에 붙지 못함 등)는 `Server`다(#21) |
| | `ParametersUnsupported { count }` | `$1` 같은 매개변수가 든 SQL. 값을 넣을 방법이 없어 서버에서 실행하기 전에 막는다(#21) |
| | `Decode { column, source }` | 결과를 받는 도중 어느 열의 값을 해석하지 못함. 그 뒤의 행은 받지 않는다(#21) |
| | `ClientCopy(ClientCopy)` | 클라이언트와 데이터를 주고받는 `COPY … FROM STDIN`·`TO STDOUT`. 보내기 전에 막고 연결은 그대로다(#22). 서버 파일 COPY는 열 없는 문장으로 실행된다 |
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
  - `pg_stat_activity`에서 두 연결의 앱 이름은 같은 `DA-DB`다(드라이버는 트리 연결인지 모른다). 측정·확인 스크립트는 이것을 안다(`check_cancel.ps1`은 `pg_sleep`을 실행한 백엔드를 보고, `measure_memory.ps1`은 연결이 2개인지 센다).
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
  - 세션이 보내는 이벤트: `Statement`(몇 번째 문장을 보내는지), `Timing`(실행 시간), `Columns`, `Chunk`, `End`, `Command`, `Failed`, `Closed`, `IdleClosed`(#22), `Earlier`(앞 문장의 결과, #23)
  - 연결할 때 드라이버의 방언과 접근 방식을 받아 둔다(`Session::dialect`, `Session::access`). 실행 전 판별에 쓴다.
  - 명령과 이벤트에는 실행 번호(`RunId`)가 붙는다. 다시 실행했을 때 이전 실행의 늦은 이벤트를 화면이 버린다.
  - 묶음을 보낸 뒤 스트림이 끝을 이미 읽었으면(`finished()`) 바로 `End`를 보낸다. 그래서 작은 결과는 다음 요청 없이 바로 다 받음이 된다.
  - 실행 중이거나 결과를 열고 있는 세션을 버리면(다시 연결, 연결 끊김, 창 닫기) 먼저 취소를 보낸다. 줄 서 있던 실행은 보내지 않는다. 그 실행에는 이벤트가 더 오지 않으므로 결과 패널은 "취소됨"으로 끝낸다(연결 끊김이면 그 에러를 보인다).
  - 세션 작업이 끝났는데(패닉 포함) 화면이 그 세션을 쥐고 있으면 연결 실패로 보이고 다시 연결하게 한다(#22).
- **취소 순서**(`app/src/cancel_gate.rs`, #22): 화면은 실행 번호를 붙여 취소를 부른다. 그 실행이 지금 문장을 실행 중일 때만 서버에 보내고, 아직 시작하지 않았으면 보내지 않고 그 실행을 건너뛴다. 세션은 문장마다 `begin`으로 시작하는데, 나가 있는 취소가 모두 돌아올 때까지(최대 5초) 기다리고, 같은 잠금 안에서 드라이버의 취소 표시를 지운 뒤 "실행 중"을 기록한다. 그래서 다시 실행할 때 이전 실행에 보낸 취소가 새 쿼리를 멈추지 않는다.
- **여러 문장 실행**(#22): Ctrl+Enter는 선택 영역이 있으면 그 안의 문장들, 없으면 커서가 있는 문장을 실행한다(core `statements_to_run`, 아래 "안전 장치"). 세션은 한 실행 번호로 문장을 순서대로 보내고 첫 에러에서 멈춘다. 문장마다 따로 커밋된다. 실패나 취소는 몇 번째 문장에서 멈췄고 앞의 몇 개가 실행됐는지 상태 줄에 보인다(문장 사이에서 취소되면 다음 문장의 `Statement`를 보낸 뒤 취소로 끝낸다). 마지막 문장의 결과만 열어 두고, 앞 문장이 낸 행은 취소하지 않고 받아서 버린다. 서버 에러 위치는 그 문장의 시작 위치를 더해 에디터 위치로 바꾼다.
  - **앞 문장의 결과**(#23): 다음 문장을 같은 연결로 보내려면 앞 결과를 끝내야 한다. 그래서 앞 문장이 열 있는 결과를 내면 첫 묶음(1,000행 또는 4 MiB)과 그 뒤에 행이 더 있었는지를 `Earlier`로 보내고 나머지는 받아서 버린다. 탭 상한(`Execute`에 실어 보낸 수, 앞 결과 19개)을 넘은 앞 결과는 묶음을 보내지 않고 `EarlierResult::Dropped`로 알린 뒤 바로 받아서 버린다. 화면이 버릴 결과를 서버가 열어 둔 채 기다리지 않게 하기 위해서다. 화면은 이것으로 결과 탭을 만든다(아래 "결과 표").
- **오래 열린 결과**(#22): 더 받을 행이 남은 결과를 5분 동안 더 받지 않으면 세션이 한 묶음을 더 받아 본다. 끝이면 `End`로 끝낸다(행 수가 묶음 한도의 배수인 결과는 드라이버가 끝을 아직 읽지 않았을 뿐이다). 남은 행이 있으면 `IdleClosed`를 보내고 나머지를 받아서 버린다. 다 받지 않은 결과는 서버 쿼리가 스냅숏과 잠금을 쥔 채 남아 VACUUM과 DDL을 막기 때문이다. 취소하지 않는 것은 `BEGIN` 뒤라면 취소가 트랜잭션을 실패 상태로 만들어 커밋하지 않은 변경을 잃기 때문이다(앱은 아직 트랜잭션 상태를 모른다, #35). 버리는 동안 새로 실행하면 그때는 취소한다.
- **실행 시간**(#22): 세션이 첫 문장을 실제로 보낸 때부터(취소를 기다린 시간 제외) 마지막 문장의 첫 응답이나 실패까지를 재어 `Timing`으로 보낸다. 상태 줄은 끝난 문구 뒤에 ` · 35 ms`처럼 붙이고, 첫 응답을 기다리는 동안 1초마다 `실행 중… 3초`로 다시 그린다.
- **창을 닫을 때**(#22): 창 닫기 훅(`on_window_should_close`)이 닫기를 한 번 멈춘다. 실행 중이 아니면 바로 닫고, 실행 중인 쓰기가 있으면 실행 중인 쓰기 확인 창("취소하고 닫기")을 먼저 띄운다. 실행 중이면 취소가 서버에 닿을 때까지 최대 1초 기다린 뒤 코드로 창을 닫는다. 창 닫기가 아닌 길로 앱이 끝나면 앱 종료 훅에서 같은 취소를 기다린다(GPUI가 200 ms에서 끊는다).
- **실행 상태**(`app/src/query_state.rs`, 순수 함수)

  | 상태 | 뜻 |
  |---|---|
  | `Idle`, `NotConnected` | 실행한 적 없음, 연결 없이 실행하려 함 |
  | `Running` | `execute`를 보낸 때부터 첫 응답 전까지(오래 걸리는 쿼리는 여기서 기다린다) |
  | `Streaming { received, more, fetching }` | 받는 중. `fetching`이면 다음 묶음을 요청해 두었다 |
  | `Done`, `CommandDone` | 다 받음, 열 없는 문장 완료 |
  | `Cancelling`, `Cancelled` | 취소를 보냄(그 뒤에 온 행도 붙인다), 취소됨(받은 행은 남김) |
  | `Failed { message, position }` | 실패. 서버 에러 위치로 에디터 커서를 옮긴다 |
  | `ReadOnlyBlocked` | 읽기 전용 연결에서 읽기 전용을 푸는 문장이라 보내지 않았다(#20) |
  | `NothingToRun` | 커서나 선택 영역에 실행할 문장이 없었다. 실행 중인 실행이 있으면 바꾸지 않는다(#22) |
  | `IdleClosed { received }` | 더 받을 행이 남은 결과를 5분 동안 더 받지 않아 닫았다. 받은 행은 남는다(#22) |
  | `Exporting { received, written }` | 열린 결과를 CSV로 내보내며 남은 행을 이어 받는 중. 이어 받은 행은 표에 붙이지 않는다(#23, 아래 "결과 표") |
  | `ExportFinishing { received, written }` | 이어 받던 결과를 끝까지 받았고 쓰는 작업이 파일을 끝내기를 기다린다. 서버 쪽 실행은 끝나 취소 버튼이 없다(#23) |
  | `Exported { shown, written, sorted }`, `ExportFailed { message, received, rest }` | 이어 받아 끝까지 내보냄(표에는 `shown`행), 쓰지 못함(`rest`: 결과를 닫아 남은 행을 받아서 버림, 또는 이미 끝까지 받음)(#23) |

  - 지금 실행이 아닌 이벤트는 상태를 바꾸지 않는다.
  - 취소를 보냈어도 문장이 먼저 끝나 `Command`가 오면 `CommandDone`이다. 변경은 이미 반영됐다.
  - 취소를 보냈어도 결과가 먼저 끝나 `End`가 오면 `Done`이다. 정상 결과로 끝난다. 단 CSV로 이어 받아 파일로 간 행이 있으면 표에 그 행이 없으므로 `Cancelled`다(#23).
- **다음 묶음**: `DataTable`의 `load_more`를 쓴다. 묶음 한도는 1,000행 또는 4 MiB다(#22). 표 끝까지 남은 행이 마지막 묶음 행 수의 절반(1~500행) 아래면 다음 묶음을 요청한다. 긴 값이 많아 묶음이 작아진 결과에서 500행을 기준으로 두면 잇따라 요청해 바이트 한도가 막으려던 메모리를 결국 잡기 때문이다. 요청 중에는 다시 요청하지 않는다. 정렬한 동안과 CSV로 이어 받는 동안에는 표가 요청하지 않는다(#23).
- **취소 버튼**: 실행 중이거나 더 받을 결과가 열려 있을 때만 보인다. 실행 중인 쓰기 확인(다시 실행, 연결 바꾸기, 창 닫기)은 지금 실행 중인 문장 하나로 판단한다(#22).
  - 누르면 같은 처리 안에서 상태를 "취소 중"으로 바꿔 다음 프레임에 보인다.
  - 처음 누르면 취소를 보내고 결과를 닫는다. 취소 중에 다시 누를 수 있다.
- **연결 정보**: 창 왼쪽 연결 패널의 저장된 연결로 연결한다(아래 "연결 저장"). 비밀번호는 화면 문구(이름, 연결 대상, 상태, 에러)에 들어가지 않는다.
- **드라이버 목록**(`app/src/driver_choice.rs`, #27): `MainView`가 드라이버마다 `DriverChoice { id, name, form }`을 만들어 패널과 연결 대화상자에 넘긴다. `match_driver(drivers, profile)`가 저장된 연결을 열 드라이버를 찾는다(`Usable`, 이 빌드에 없는 `Missing`, 모양이 다른 `Mismatch`). 패널의 연결 버튼·행 두 번 누르기와 `MainView`의 연결 흐름이 같은 판단을 쓴다. app은 드라이버 이름으로 분기하지 않는다.

## 결과 표

#23에서 정했다. 정한 이유와 검토한 안은 [Task #23 수행계획서](../plans/task_23.md) 3~4절에 있다. 결과 표는 `app/src/result_panel.rs`의 `DataTable` delegate다. 받은 값은 `ResultRows`에 원래 타입으로 두고, 정렬과 열 옮기기는 값을 옮기지 않고 번호 배열만 바꾼다.

- **결과 탭**: 열 있는 결과를 낸 문장마다 탭 하나. 앞 문장의 탭은 첫 묶음까지만 든다(위 "앞 문장의 결과"). 마지막 문장의 결과만 열어 두고 스크롤로 이어 받는다.
  - 탭은 앞 결과 19개와 마지막 결과 하나로 20개까지다. 앞 탭은 묶음 하나(최대 4 MiB)를 들어 최악 80 MiB다. 넘친 앞 결과는 상태 줄에 센다.
  - 결과가 하나면 탭 줄을 그리지 않는다. 새 탭이 생기면 그 탭을 보이고, 새로 실행하면 탭을 모두 바꾼다.
  - 정렬, 열 순서, 선택, 복사, CSV는 탭마다 따로다. 상태 줄은 실행 전체, 탭 안내(`tab-status`)는 보이는 탭(앞 탭의 행 수, 받은 행만 정렬, 정렬 중)이다.
- **정렬**: 머리글의 정렬 아이콘을 누른다(GPUI Kit: 내림차순 → 오름차순 → 원래 순서). core `ResultRows::sorted_order`가 순서 배열(보이는 행 → 받은 행 번호, `Vec<u32>`)을 만든다. 비교는 core `compare_values`이고 안정 정렬이다(NULL이 가장 크다). 정수와 실수는 수로 비교한다. SQLite는 한 열(`DECIMAL` 등)에 둘을 섞어 저장하기 때문이다(#28). 그 밖에 종류가 다른 값은 종류 순서로 가른다.
  - 문자열은 유니코드 코드 포인트 순서다. DB의 정렬 규칙(collation, 예: ICU, `ko_KR`)과 다를 수 있다.
  - 백그라운드 실행기에서 정렬한다. 10만 행에서 한 프레임을 넘기 때문이다(release 중앙값: 정수 26 ms, 문자열 75 ms, numeric 177 ms). 그동안 앞 순서를 보이고 `정렬 중…`을 알린다. 늦게 끝난 앞 정렬은 번호로 버린다.
  - 더 받을 행이 남은 결과는 받은 행만 정렬하고, 정렬한 동안은 다음 묶음을 요청하지 않는다. 새 행이 정렬된 행 사이에 끼면 보던 자리가 흔들리기 때문이다. 원래 순서로 돌리면 이어 받는다. 정렬 전에 요청한 묶음이 뒤에 오면 붙이고 다시 정렬한다.
- **열 옮기기**: 머리글을 끈다. delegate가 열 순서(보이는 열 → 결과 열)를 들고 셀 글자 수 한도도 함께 옮긴다. 다시 실행하면 정렬과 열 순서가 풀린다.
- **셀 글자 수**: 열 너비 ÷ 6px(8~200글자)만큼만 만든다. 경계선을 끄는 동안에도 너비에 맞춘다.
- **복사**(Ctrl+C, 우클릭 메뉴): 셀 선택(셀, 행 머리, 머리글)으로 고른 셀·행·열 하나를 복사한다. 값은 자르지 않은 전체 값(`Value::write_plain`)이고, 칸은 core `write_field(TextTable::Tsv)`로 쓴다(탭·줄바꿈·`"`가 든 칸은 `"`로 감싼다). 행은 보이는 열 순서, 열은 보이는 행 순서(정렬 포함)다. 머리글과 함께 복사할 수도 있다.
- **CSV 내보내기**(`app/src/csv_export.rs`): UTF-8 BOM, 쉼표, CRLF, 첫 줄 열 이름, NULL은 빈 칸이다(core `write_field(TextTable::Csv)`, `CSV_BOM`). CSV 크레이트는 쓰지 않는다.
  - `{고른 이름}.part`에 쓰고 끝까지 쓴 뒤 고른 이름으로 바꾼다. 취소·실패·버림은 `.part`를 지운다.
  - 저장 창에서 고른 파일이 이미 있으면 쓰기 전에 백그라운드에서 쓰기로 열어 본다(`check_target`). 다른 프로그램(엑셀 등)이 열어 두었거나 읽기 전용이면 끝의 이름 바꾸기가 실패해 받아 쓴 것을 잃으므로, 행을 받기 전에 알리고 결과는 그대로 둔다.
  - 글자 만들기와 파일 쓰기는 백그라운드 쓰는 작업이 한다. UI 스레드는 `ResultRows`(묶음을 `Arc`로 나눠 가져 값을 복사하지 않는다)와 묶음을 넘기기만 한다.
  - 닫힌 결과(다 받음, 취소, 오래 닫힘, 앞 탭)는 받은 행을 보이는 순서로 쓴다.
  - 열린 결과는 받은 행을 받은 순서로 쓰고 남은 행을 이어 받아 파일에만 쓴다(`Exporting`). 묶음 하나를 다 쓴 뒤에 다음 묶음을 요청해, 메모리가 묶음 하나보다 늘지 않는다. 표에는 받아 둔 행만 남고, 그 결과에는 행을 더 붙이지 않는다. 정렬은 반영하지 않는다(전체를 정렬할 수 없어서 빠짐없이 쓰는 쪽을 택했다).
  - 쓰기 실패는 결과를 취소하지 않고 닫는다. 남은 행은 세션이 받아서 버린다(위 "오래 열린 결과"와 같은 이유). 취소, 다시 실행, 연결 끊김, 결과 받기 실패면 쓰기를 그만두고 `.part`를 남기지 않는다. 창을 닫으면 쓰는 작업을 기다리지 않고 `.part`를 바로 지운다.
  - 결과가 끝나면(`End`) 쓰는 작업에 끝을 알리고 `ExportFinishing`이 된다. 서버 쪽은 끝났으므로 취소할 것이 없다. 이때 다시 실행하면 파일은 끝까지 쓰고, 창을 닫으면 `.part`를 지운다.
- **결과 표의 Ctrl+Enter**: 에디터와 같은 길(에디터의 글과 커서·선택 영역, 같은 실행 전 확인)로 실행한다. 포커스는 옮기지 않는다.
- **접근성**: 셀 라벨은 화면에 그린 글자와 같다(NULL은 `NULL`). GPUI Kit은 보조 기술이 붙어 있을 때만 부른다. 표 이름은 `쿼리 결과`다.

## 스키마 트리

#24에서 정했다. 정한 이유와 검토한 안은 [Task #24 수행계획서](../plans/task_24.md) 3~4절에 있다. 왼쪽 패널의 연결된 행 아래에 스키마 → 관계 → 열을 펼친다. 조회는 트리 전용 연결이 한다(위 "app과 드라이버 연결"의 연결 둘, 트리 작업).

**트리 저장소**(`app/src/catalog_tree.rs`, 순수): 연결마다 하나다. 노드는 번호(`NodeId`)로 들고 이름은 `Box<str>`로 한 번만 든다. 화면의 펼침·선택은 여기 두지 않아, 자동완성(#25)이 화면을 거치지 않고 읽고 요청할 수 있다.
- 자식을 불러오는 자리(루트, 스키마, 관계)마다 상태가 있다: `NotLoaded`, `Loading`, `Loaded`, `Refreshing`(불러온 자식을 둔 채 다시 불러옴), `Stale`(접어 둔 채 위 자리를 새로고침함. 다음에 원하면 자식을 둔 채 다시 불러온다), `Failed(문구)`(새로고침이 실패했으면 불러온 자식이 남아 실패 행 뒤에 보인다).
- **관심 수**: `request`는 원하는 쪽을 하나 더하고 처음이면 불러오기를 시작한다. `withdraw`는 하나 빼고, 아무도 원하지 않게 된 첫 불러오기만 거둔다(트리 작업이 줄에서 빼거나 서버에 취소를 보낸다). 실패 행의 다시 시도는 관심 수를 늘리지 않는 `retry`다. 스키마 목록은 모델(`CatalogModel`)이 원하므로 화면이 접어도 거두지 않는다.
- **결과 넣기**: 받은 자식을 이름으로 맞춘다. 남은 이름은 같은 번호와 그 아래를 그대로 두고, 사라진 이름은 빼며, 새 이름은 `NotLoaded`로 더한다. 순서는 드라이버가 준 순서다. 기다리는 번호가 아닌 응답(거둔 조회, 새로고침 전의 조회, 사라진 노드의 조회)은 버린다.
- **끊김**: 결과가 `ConnectionLost`면 저장소가 끊긴 원인(드라이버의 원인 글자)을 든다. 불러온 노드는 남고, 그 뒤의 불러오기는 같은 원인으로 바로 실패한다. 에디터 연결은 그대로다. 다시 연결하면 모델을 새로 만든다.

**패널 행**(`app/src/panel_rows.rs`, 순수): 연결 행과 트리 행을 한 목록으로 만든다. 측정 모드 연결이면 그 행이 맨 앞이다. 연결된 행이 펼쳐져 있으면 그 뒤에 트리가 온다. 트리 연결을 열지 못했거나 끊겼으면 트리 맨 앞에 상태 행이 있다. 펼친 자리는 자식 행이나 `불러오는 중…`·실패·`(비어 있음)` 행을 둔다. 행은 번호만 들고 글자는 그릴 때 만든다(`display_label`, 셀 글자 규칙).
- 패널은 GPUI 가변 높이 가상 목록(`list`)으로 보이는 행만 그린다. 행이 바뀌면 바뀐 구간만 알리고, 재지 않은 행에 높이 힌트를 넣는다(GPUI 작업 시 주의). 관계 1만 개 스키마를 펼친 헤드리스 release 측정에서 행 목록 만들기는 0.12 ms, 휠 프레임(창 전체)은 중앙값 4.6~4.9 ms였다.
- **펼치기·접기**: 펼치면 그 노드와 그 아래에서 펼쳐 두었던 노드를 원하고, 접으면 같은 노드들을 더는 원하지 않는다(불러오는 중이면 거둔다). 아래의 펼침은 남겨 다시 펼치면 되살린다. 스키마 목록을 처음 불러왔을 때 스키마가 하나뿐이면 그것을 펼친다.
- **선택**: 행 키(연결, 노드, 자리표시)로 들어, 불러오기·새로고침 뒤에도 같은 노드에 남는다. 사라지면 가장 가까운 남은 조상으로 옮긴다. 연결·편집·삭제 버튼은 연결 행을 골랐을 때만 켜진다(트리 행을 고른 채 연결을 지우지 않게).
- **키**(목록에 포커스): ↑↓ Home End로 옮기고, →는 펼치기 또는 첫 자식, ←는 접기 또는 부모다. Enter는 연결 행이면 연결(이미 연결된 항목은 다시 연결하지 않는다), 스키마는 펼치기·접기, 관계·열은 이름 넣기, 실패 행은 다시 불러오기다.
- **마우스**: 화살표는 펼치기·접기. 스키마를 두 번 누르면 펼치기·접기, 관계·열을 두 번 누르면 이름 넣기다.

**트리 동작**: 글을 넣거나 복사하기만 하고 실행하지 않는다. 실행은 사용자가 Ctrl+Enter로 하고 실행 전 확인을 그대로 거친다.
- **이름 넣기**: 관계는 늘 `스키마.이름`(`public`도), 스키마·열은 이름이다. `search_path`가 다른 세션에서도 같은 대상을 가리키게 하려는 것이다. 에디터 커서 자리(선택 영역이 있으면 바꾼다)에 넣고 에디터로 포커스를 옮긴다. 한글 조합 중이면 먼저 확정한다.
- **따옴표**(core `quote_identifier`): 서버 `quote_ident()`와 같은 규칙이다. 키워드 목록(`ident/keywords.rs`)은 PostgreSQL 13~18의 `pg_get_keywords()`에서 비예약어가 아닌 단어의 합집합이다. 통합 테스트가 서버와 맞는지 본다.
- **`SELECT` 넣기**(core `preview_select`, `insert_after_statement`): `SELECT * FROM 스키마.이름 LIMIT 200;`을 커서가 있는 문장(Ctrl+Enter가 고르는 문장)의 끝 뒤에 새 줄로 넣는다. 그 문장이 `;`로 끝나지 않으면 앞에 `;`를 붙인다(빈 줄은 문장 구분이 아니다). 커서는 넣은 문장 끝이라 바로 Ctrl+Enter로 실행한다.
- **오른쪽 클릭 메뉴**: 관계는 이름 복사·`SELECT` 넣기·새로고침, 스키마는 이름 복사·새로고침, 열은 이름 복사, 연결 행은 연결·편집·삭제(연결된 행이면 새로고침)다.
- **새로고침**: 그 자리와, 그 아래에서 펼쳐 두고 불러온 자리를 다시 불러온다. 불러온 자식은 응답이 올 때까지 그대로 보인다. 접어 둔 채 불러온 자리(그 아래 포함)는 `Stale`로 두어 다시 펼칠 때 다시 불러온다. 실패해도(끊김 포함) 불러온 자식은 실패 행 뒤에 남는다(#24 최종 검토).

**패널 너비**: 오른쪽 경계를 끌어 200~640px로 바꾼다. 처음은 300px이고 저장하지 않는다.

## 자동완성

#25에서 정했다. 동작은 DBeaver 기본값을 따르고, 정한 이유와 검토한 안은 [Task #25 수행계획서](../plans/task_25.md) 3~4절에 있다. 메뉴는 GPUI Kit 에디터의 자동완성 메뉴다. 우리는 후보만 만든다.

**구성**
- **core `complete`**(순수): 커서 자리의 맥락(`completion_site`), 키워드 목록(`completion_keywords`, PostgreSQL 13~18 `pg_get_keywords()` 전부의 합집합), 별칭(`suggest_alias`), 거르기·정렬 규칙(`match_rank`, `rank_candidates`, `is_exact_match`).
- **app `completion_items.rs`**(순수): 맥락과 트리 저장소로 후보(`CompletionItem`)를 만든다. 아직 불러오지 않은 트리 자리는 `missing`으로 알린다.
- **app `completion.rs`**: GPUI Kit `CompletionProvider`. 연결의 트리 모델을 들고, 없는 이름을 요청하고, 불러오기가 끝나면 메뉴를 다시 채운다.
- **app `sql_editor.rs`**: 공급자를 달고, Ctrl+Space·Tab 동작, 한글 조합과 Ctrl+Enter에서 메뉴 닫기, 연결의 트리 모델 지켜보기.

**맥락**: 커서 앞의 마지막 `;`와 뒤의 첫 `;` 사이를 커서의 문장으로 본다. 문자열·주석·따옴표 식별자 안과 숫자를 치는 중이면 후보가 없다.
- **관계 자리**(`FROM`, `JOIN`, `FROM` 목록의 쉼표 뒤에는 별칭을 붙인다. `UPDATE`, `INTO`, `TABLE` 뒤에는 붙이지 않는다): 스키마 이름(`스키마.`로 넣는다)과 `search_path` 스키마의 관계. 앞 스키마의 같은 이름이 가리는 관계는 뺀다.
- **`이름.` 뒤**: 문장의 별칭 → 문장의 관계 이름 → 스키마 → `스키마.관계` 순서로 찾아, 관계의 열이나 스키마의 관계를 낸다.
- **그 밖**: 키워드, 문장 관계의 열, 문장의 별칭과 관계 이름. 같은 이름의 열이 문장의 관계 여럿에 있으면 그 열은 `별칭.열`로 넣는다.
- 문장의 관계는 괄호 깊이와 상관없이 모은다. 서브쿼리·CTE 범위는 가리지 않는 근사다. 이름은 서버가 읽는 이름으로 바꿔 트리 노드와 비교한다(따옴표 없는 이름은 소문자).

**보이고 넣기**
- 포함 일치(ASCII 대소문자 무시)로 거른다.
- 정렬은 앞글자 일치 → 이름이 키워드보다 앞 → 글자 순서다. 메뉴는 500행까지다.
- 넣을 글자는 `quote_identifier`를 거치고, 키워드는 대문자다. 뒤에 공백을 붙이되, 커서 바로 뒤가 공백·`)`·`,`·`;`이면 붙이지 않는다.
- 넣을 범위는 `text_edit`로 준다.

**띄우기**
- 영문 글자·숫자·`_`·`.`을 하나 칠 때 자동으로 띄운다. 한글로는 띄우지 않는다(한국어 IME가 조합을 확정하며 넘기는 Enter가 후보를 넣지 않게).
- Ctrl+Space(모든 OS)로 띄운다. 이미 있는 후보가 하나면 바로 넣는다.
- 자동으로 띄웠는데 친 단어가 후보와 똑같으면 띄우지 않는다. 그래서 `FROM`을 다 치고 누른 Enter는 줄을 바꾼다.
- `FROM`·`JOIN` 관계 이름 바로 뒤와 그 뒤의 `AS` 뒤(별칭 자리)에서는 저절로 띄우지 않는다. 별칭을 치고 누른 Enter가 후보를 넣지 않게 하려는 것이다(`FROM users u` + Enter → `users users`, 최종 검토에서 찾아 작업지시자가 정했다). Ctrl+Space로는 띄운다.
- Enter·Tab은 넣고, Esc는 닫는다. 메뉴가 열린 채 Ctrl+Enter를 누르면 닫고 실행한다. 한글 조합이 시작되면 닫는다.

**이름 불러오기**
- 트리 저장소를 화면과 상관없이 읽는다. 없는 자리는 같은 `request`로 원한다(관심은 자동완성 몫으로 센다).
- 메뉴는 기다리지 않는다. 지금 있는 후보로 보이고, 기다리던 자리가 오면 글과 커서가 그대로일 때 다시 채운다(`present_completion_items`, 선택이 첫 행으로 돌아간다).
- 새 요청이 오면 앞 요청의 관심을 거둔다. 아무도 원하지 않게 된 조회는 트리 작업이 거둔다.
- 닫혀 있던 메뉴는 요청한 지 1초 안에 이름이 왔을 때만 연다. 늦게 뜬 메뉴가 줄을 바꾸려던 Enter를 가로채지 않게 하려는 것이다. 이미 열린 메뉴는 늦어도 채운다.
- 실패한 자리는 다시 요청하지 않는다. 다시 시도는 트리의 실패 행으로 한다.
- 연결이 없거나 트리 연결을 열지 못했거나 끊겼으면 키워드만 낸다(`이름.` 뒤에는 후보가 없다).

**기본 스키마**: 트리 연결이 열리면 `search_path`(`Connection::search_path`)를 스키마 목록보다 먼저 읽고, 새로고침에서 다시 읽는다. 트리 연결의 설정이라 에디터 연결에서 `SET search_path`로 바꾼 것은 보이지 않는다.

**macOS**: Ctrl+Space는 macOS의 입력 소스 전환 기본 단축키와 겹친다. 이번에는 macOS를 확인하지 않았다.

**성능**: 키마다 UI 스레드에서 후보를 만든다. 관계 1만 개가 모두 맞는 경우 release에서 중앙값 1.4 ms였다(헤드리스 측정 `ten_thousand_relations_suggest_time`).

## 연결 저장

#18에서 정했다. 정한 이유와 검토한 안은 [Task #18 수행계획서](../plans/task_18.md) 3절과 4절에 있다.

**나누는 곳**

| 곳 | 맡는 것 |
|---|---|
| `dadb-config` | 연결 프로필 타입, 입력값 검증(`build_profile`), 키체인에 할 일 정하기(`secret_change`), 파일 읽기·쓰기, 키체인 읽기·쓰기·지우기. 막히는 호출을 그대로 내놓는다 |
| app `ConnectionStore` | 연결 목록(메모리), 상태(`Loading`, `Ready`, `Unreadable`). 파일·키체인 일은 `dadb-io` 스레드에 보낸다 |
| app `ConnectionPanel`, `connection_dialog` | 목록, 새 연결·편집·삭제, 비밀번호 묻기. 입력값 검증은 편집 대화상자에서만 한다. 대화상자는 DB 칸(새 연결은 고르고, 편집은 보이기만 한다)과 드라이버 모양대로의 칸을 그린다(#27, 아래) |

**파일**: OS 설정 폴더 아래 `DA-DB/connections.toml`(Windows `%APPDATA%\DA-DB\connections.toml`). 환경변수 `DADB_CONFIG_DIR`가 있으면 그 폴더를 쓴다(측정·확인 스크립트가 쓴다).

```toml
# DA-DB 연결 목록. 비밀번호는 이 파일에 없고 OS 키체인에 있다.
version = 5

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
tls_ca_file = 'C:\certs\ca.pem'  # 검증 모드에서만. verify-ca는 반드시, verify-full은 빼도 된다
access = "read-only"         # read-write, read-only(#20)
tag = "production"           # none, production(#20)

[connections.ssh]              # SSH 터널(#29). 있으면 터널로 연결하고 host, port는 SSH 서버에서 본 주소다
host = "bastion.example.com"
port = 22
user = "dev"
auth = "key"                   # password, key
key_file = 'C:\Users\me\.ssh\id_ed25519'  # auth = "key"에서만, 그때는 반드시
secret = "keychain"            # SSH 비밀번호나 키 암호를 두는 곳: keychain, ask

[[connections]]                # 파일 DB 항목(#27). 네트워크 칸 없이 path만 둔다
id = "1764000000000000001"
name = "로컬 파일"
driver = "sqlite"
path = 'C:\data\app.db'
access = "read-write"
tag = "none"
```

- **형식 2**(#19): `tls`는 반드시 있어야 한다(빠진 칸을 기본값으로 채우면 손으로 고친 파일이 조용히 평문이 된다). `tls_ca_file`은 검증 모드에서만 받는다(libpq는 `require`에 루트 인증서가 있으면 CA를 검증하는데, 이 앱에서 그 조합을 받으면 사용자는 검증된다고 믿지만 실제로는 검증하지 않는다). 형식 1 파일은 연결마다 `tls = "disable"`을 넣어 읽고 다음 저장 때 형식 2로 쓴다. 형식을 올리면서 연결 동작이 바뀌지 않게 하려는 것이다.
- **형식 3**(#20): `access`와 `tag`는 반드시 있어야 한다. 빠진 칸을 기본값으로 채우면 손으로 고친 파일이 조용히 쓰기 가능이 된다. 형식 2 파일은 연결마다 `access = "read-write"`, `tag = "none"`을 넣어 읽고(형식 1은 1 → 2 → 3), 다음 저장 때 형식 3으로 쓴다. 형식 2에 이 칸이 이미 있으면 읽지 않는다.
- **형식 4**(#27): 항목은 네트워크 항목(`host`, `port`, `user`, `database`, `password`, `tls`, `tls_ca_file`)이거나 파일 항목(`path`)이다. 둘을 섞은 항목과 네트워크 칸이 빠진 네트워크 항목은 읽지 않는다. 형식 3 파일은 모든 항목을 네트워크 항목으로 읽고 다음 저장 때 형식 4로 쓴다. 연결 행의 대상은 네트워크면 `사용자@호스트:포트/DB`(DB가 비면 `/DB`를 붙이지 않는다), 파일이면 경로다.
- **형식 5**(#29): 네트워크 항목에 `ssh` 표를 둘 수 있다. 파일 항목, 소켓 경로(`host = "/…"`)와 함께 쓴 항목, 형식 4 이하에 있는 `ssh`는 읽지 않는다. 터널을 무시하고 바로 연결하는 일을 막으려는 것이다. 형식 4 파일은 모두 터널 없이 읽고 다음 저장 때 형식 5로 쓴다.
- **호환 규칙**: 칸을 더할 때마다 `version`을 올린다. 이 앱보다 높은 `version`, 모르는 칸, 겹치는 id가 있는 파일은 읽지 않는다. 옛 빌드가 모르는 칸(예: 읽기 전용 `access`)을 무시하고 연결하거나, 다시 저장하며 그 칸을 지우는 일을 막으려는 것이다.
- **파일에 비밀번호가 들어가지 않게 막는다.** 편집 대화상자는 호스트에 `@`나 `://`가 있으면 받지 않는다(접속 주소를 붙여 넣으면 비밀번호가 평문으로 남는다). 사용자가 파일의 `password` 칸에 비밀번호를 직접 써도, 읽기 오류 문구에는 그 값이 나오지 않는다(문법 오류는 원문 대신 설명과 줄 번호만 보인다).
- **읽지 못한 파일은 덮어쓰지 않는다.** 그 실행에서는 목록을 비워 두고 고칠 수 없게 한다. 패널에 원인과 파일 경로를 보인다.
- **저장**: 같은 폴더의 `connections.toml.{프로세스 id}.tmp`에 다 쓴 뒤 이름을 바꾼다. 앱을 둘 띄워 함께 고치면 나중에 저장한 쪽이 이긴다.
- 측정 스크립트의 예시 파일(`scripts/fixtures/measure_connections.toml`)은 `dadb-config` 테스트가 지금 형식으로 읽는지 확인한다. 형식 버전을 올리면 이 파일도 고친다.

**키체인**: `keyring-core`와 OS별 저장소 크레이트를 직접 쓴다. 저장소를 주입받아 테스트는 메모리 키체인(`test-support` 기능)을 쓴다.
- 항목: 서비스 `DA-DB`, 사용자 `connection/{id}/{종류}`. 종류는 `password`(DB), `ssh-password`, `ssh-passphrase`(SSH 키 암호)다(`SecretKind`, #29). Windows 자격 증명 관리자에는 `connection/{id}/password.DA-DB`처럼 보인다. 쓰지 않게 된 종류(인증 방식을 바꿈, 터널을 끔, 연결을 지움)의 항목은 지운다(`secret_changes`).
- Windows는 보관 범위를 `Local`(이 PC에만)로 쓴다. macOS·Linux 저장소는 아직 없어서 그 OS에서는 "연결할 때 묻기"만 쓴다.
- 저장소는 처음 쓸 때 만든다(앱을 띄울 때 만들지 않는다).
- 키체인 에러는 비밀값 없는 `KeychainError`로 바꾼다. `keyring-core`의 `BadEncoding`처럼 읽은 바이트를 담은 에러는 그 바이트를 버린다.
- 빈 비밀번호도 비밀번호다. 편집에서 원래 키체인 방식인데 비밀번호 입력란을 비워 두면 바꾸지 않는다. 키체인 방식에서 "연결할 때 묻기"로 바꾸면 항목을 지운다.

**`dadb-io` 스레드**(`app/src/io_worker.rs`): 파일 읽기·쓰기와 키체인 호출을 받은 순서대로 하는 스레드 하나다. `MainView`가 한 번 띄워 연결 목록(`ConnectionStore`)과 에디터 작업 공간(`SqlWorkspace`, #50)에 나눠 준다. UI 스레드를 막지 않고, 연달아 저장해도 마지막 상태가 마지막에 쓰이며, 같은 키체인 항목을 두 스레드가 동시에 다루지 않는다(Windows 저장소는 그때 순서를 지키지 않는다). 목록은 메모리에서 바로 바꾸고, 저장이 실패하면 패널에 문구로 남긴다(다음 저장이 성공하면 지운다).

**연결 흐름**

```
목록에서 연결 ─▶ 드라이버 찾기 ──▶ 비밀값 얻기 ────────────────────▶ 지금 연결을 닫음 ─▶ session::connect
                 (없거나 모양이     keychain: 키체인에서 읽기(dadb-io)     (실행 중이면 취소)
                  다르면 멈춤)        └ 항목 없음, 읽기 실패 ─┐                ▲
                                    ask ──────────────────────┴▶ 비밀값 묻기 대화상자
                                    파일 대상: 얻지 않음 ──────────────────────┘ └ 취소 ─▶ 아무것도 바꾸지 않음
```

- **비밀값 여럿**(#29): 터널을 쓰는 연결은 DB 비밀번호와 SSH 비밀값(비밀번호나 키 암호)이 필요하다. 키체인에 둔 것을 한 번에 읽고, 없는 것과 "묻기"인 것만 대화상자 하나에서 묻는다.
- **모양 불일치**(#27): 손으로 고친 파일에서 프로필 모양이 드라이버 모양과 다르면 연결 버튼을 끄고 연결 행에 `연결 설정이 드라이버와 맞지 않는다: {driver}`를 보인다. 이 빌드에 없는 드라이버(`이 빌드에 없는 드라이버: {driver}`)와 같은 자리다. 연결 행 둘째 줄은 `{Driver::name} · {연결 대상}`이다.
- **DB 고르기**(#27): 새 연결 대화상자 맨 위의 DB 칸에서 드라이버를 고른다(처음 값은 목록의 첫 드라이버). 드라이버 모양대로 칸을 그린다. 네트워크는 호스트·포트·사용자·비밀번호·DB 이름·TLS·CA 파일, 파일은 경로와 찾아보기다. 운영 DB·읽기 전용은 두 모양에 같다. DB를 바꾸면 포트·사용자·DB 이름 칸 가운데 앞 드라이버의 기본값 그대로인 칸만 새 기본값으로 바꾸고, 사용자가 고친 값과 다른 모양에서 친 값은 대화상자를 닫을 때까지 남는다. 편집 대화상자의 DB 칸은 드라이버 이름만 보인다(바꿀 수 없다).

- 비밀번호를 얻은 뒤에 지금 연결을 닫는다. 그래서 묻기를 취소해도 지금 연결이 남는다. 연결 상태는 실제 연결을 시도할 때만 바뀐다. 입력값 검증 실패나 키체인 읽기 실패로는 바뀌지 않는다(#9 M-5).
- 비밀번호를 기다리는 동안 다른 연결을 누르면 앞 요청은 버린다.
- 이미 연결됐거나 연결 중인 항목을 두 번 클릭해도 다시 연결하지 않는다. 다시 연결하면 실행 중인 쿼리와 커밋하지 않은 트랜잭션이 확인 없이 사라지기 때문이다. 일부러 다시 연결할 때는 연결 버튼을 쓴다.
- 연결된 항목을 편집하면 목록과 파일만 바뀐다. 상태 줄의 이름은 연결할 때의 이름이다. 연결된 항목을 지우면 먼저 연결을 끊는다.
- 측정 모드 연결(`DADB_PROBE_CONNECT`, TLS 모드는 `DADB_PROBE_TLS`)은 목록과 키체인을 거치지 않는다.
- 대화상자에서 Enter는 저장(또는 연결)이다. 한국어 IME는 조합을 확정하면서 Enter도 넘기므로, 마지막 글자를 친 뒤 Enter를 누르면 그 글자까지 들어간 채 저장된다.

## 에디터 작업 공간

#50에서 정했다. 정한 이유와 검토한 안은 [Task #50 수행계획서](../plans/task_50.md) 3절과 4절에 있다. 에디터 내용을 설정 폴더에 보존해 다시 열면 되살리고, 사용자가 고른 SQL 파일을 열고 저장한다. 에디터는 하나지만 저장 형식은 P2 탭이 항목을 더하기만 하면 되게 둔다.

| 몫 | 하는 일 |
|---|---|
| `dadb-config` `workspace.rs` | 작업 공간 형식(`SavedWorkspace`, `SavedTab`), 읽기(`load_workspace`), 쓰기(`save_workspace`: 내용 파일 → 목록 파일, 각각 임시 파일 뒤 이름 바꾸기), 잠금(`lock_workspace`, `File::try_lock`). 막히는 호출을 그대로 내놓는다 |
| app `sql_file.rs` | 사용자 SQL 파일의 바이트 ↔ 글(UTF-8만, BOM·CRLF는 `FileFormat`으로 기억했다가 되돌린다, 5 MB 한도), 읽기·쓰기(임시 파일 뒤 이름 바꾸기). 순수 함수와 막히는 호출 |
| app `SqlWorkspace` | 보존 상태(`Restoring`, `Active`, `Off`), 탭이 연결된 파일(`TabFile`: 경로, 형식, 바뀜), 저장 시점, 열기·저장. 파일 일은 `dadb-io`에 보낸다 |
| app `MainView` | 에디터 위 줄(파일 이름, ●, 버튼), 창 제목, 단축키, 묻는 창과 닫기 확인 차례(`CloseStep`) |

**파일**(설정 폴더 아래 `editor/`)
- `workspace.toml`: 형식 버전(1)과 탭 목록. 탭마다 `id`, 연결된 파일 `file`(없으면 칸이 없다), 파일과 내용이 다른지 `modified`, 커서 바이트 위치 `cursor`. 모르는 칸이나 더 높은 버전이면 읽지 않고, 그 실행에서는 덮어쓰지 않는다(연결 목록과 같다).
- `tab-{id}.sql`: 탭의 내용(UTF-8). 앱이 망가져도 사람이 꺼낼 수 있다.
- `workspace.lock`: 먼저 뜬 앱이 잡는다. 뒤에 뜬 앱은 되살리지도 저장하지도 않고 에디터 위에 그 사실을 보인다.

**되살리기와 저장**
- 시작할 때 에디터를 잠그고 `dadb-io`에서 잠금 → 읽기를 한다. 탭이 파일에 연결되어 있고 바뀌지 않았으면 그 파일을 다시 읽는다. 끝나면 글과 커서를 넣고(`set_value`라 되돌리기로 사라지지 않는다) 풀어 포커스를 준다. 콜드 스타트 끝점은 이 뒤다.
- 2초 안에 끝나지 않거나, 읽지 못했거나, 잠금을 얻지 못하면 빈 에디터로 시작하고 그 실행에서는 저장하지 않는다. 보존한 내용을 빈 내용으로 덮어쓰지 않으려는 것이다.
- 입력이 1초 멈추면 저장한다. 창을 닫거나 앱이 끝날 때(`on_app_quit`, 200 ms)는 저장이 끝난 뒤 닫는다. 파일을 열거나 저장하면 바로 저장한다.

**파일 열기·저장과 묻기**
- 새로·열기·저장·다른 이름으로(Ctrl+N/O/S/Shift+S, macOS Cmd). 단축키는 `MainView` 키 문맥이라 대화상자 안에서는 듣지 않는다.
- 저장은 연 파일의 줄바꿈과 BOM을 지킨다. 새 파일은 Windows CRLF, 그 밖 LF다.
- 새로·열기 전에는 사라질 글이 있으면 묻는다(파일에 연결된 글은 바뀌었을 때, 연결되지 않은 글은 비어 있지 않을 때). 창을 닫을 때는 파일에 연결된 글이 바뀌었을 때만 묻는다. 연결되지 않은 글은 묻지 않고 보존한다. 닫을 때 [저장 안 함]을 고르면 다음 실행은 파일에 저장된 글로 연다.
- 닫기 확인은 `CloseStep` 차례로 거친다: 바뀐 파일 → 실행 중인 쓰기(#20) → 닫기. #35가 트랜잭션 확인을 더한다.
- **범위 밖**: 에디터 탭 여러 개와 탭마다 연결(P2), 최근 파일, 끌어다 놓아 열기, 다른 프로그램이 파일을 바꿨을 때 알리기, UTF-8이 아닌 파일.

## SSH 터널

#29에서 정했다. 정한 이유와 검토한 안은 [Task #29 수행계획서](../plans/task_29.md) 3절과 4절에 있다.

```
에디터 DB 연결 ─▶ SSH 채널(direct-tcpip) ─▶ SSH 세션 1(데이터) ─┐
트리 DB 연결, 두 연결의 취소 ─▶ SSH 채널 ─▶ SSH 세션 2(제어) ───┴▶ SSH 서버 ─▶ DB
```

- **드라이버가 보는 것**: core의 `Tunnel` trait과 바이트 스트림(`TunnelStream`)이다. `dadb-driver-net`의 `dial(target)`이 길(`Route`)에 따라 TCP나 터널로 연결하고, 같은 길로 취소 연결을 여는 `CancelRoute`를 함께 준다. 바로 갈 때의 취소는 본 연결이 붙은 주소로 간다(이름을 다시 찾지 않는다).
- **터널을 쓰는 연결은 터널 없이 연결하지 않는다.** 프로필이 만든 설정은 `Route::Unopened`로 시작하고, app이 터널을 열어 길을 바꾸지 않으면 드라이버가 거절한다. 호스트가 `/…`여도 이 PC의 소켓으로 가지 않는다.
- **로컬 포트를 열지 않는다.** 그래서 DB 호스트 이름으로 TLS를 검증한다("인증서 검증(전체)"가 된다). DB 호스트와 이름 찾기는 SSH 서버 기준이다.
- **SSH 세션이 둘인 까닭**: `russh`는 받은 데이터를 앱이 가져가기 전에 SSH 창을 다시 채운다. 다 받지 않은 결과를 열어 두면 채널 버퍼가 차고 그 세션 전체가 멈춰, 같은 세션의 트리 조회와 취소도 막힌다. 그래서 에디터 연결만 데이터 세션을 쓴다. 업스트림이 흐름 제어를 고치면 세션 하나로 줄일 수 있다([#730](https://github.com/warp-tech/russh/pull/730), [#840](https://github.com/warp-tech/russh/pull/840)).
- **멈춘 동안 살아 있기**(`ssh/src/receive.rs`, `stream.rs`): 채널마다 tokio 작업 하나가 1 MiB까지 받아 쌓고 멈춘다. 멈춘 동안 10초마다 256 KiB를 더 받으며 생존 신호를 보낸다. 완전히 멈추면 서버의 생존 확인(`ClientAliveInterval`)에 답하지 못해 끊긴다. 5분 멈춤에서 쌓이는 상한은 약 14 MiB다(계산값: 받는 작업 8.5, `russh` 채널 버퍼 3, 소켓에서 받아 둔 것 2).
- **시간만으로는 키를 다시 교환하지 않는다**(`rekey_time_limit`, 최종 검토). `russh`의 기본값은 1시간이고, 교환하는 동안 생존 신호가 나가지 않아 멈춘 때와 겹치면 서버가 끊는다. OpenSSH의 기본값도 시간 제한이 없다. 1 GiB마다 하는 교환과 서버가 시작하는 교환은 그대로다. 1 GiB를 받는 때와 멈춤이 겹치면 같은 일이 날 수 있다(드물어 한계로 둔다).
- **소켓은 두 방향 모두 막지 않는다**(`ssh/src/login.rs`의 `buffered`). `russh`는 소켓에 쓰는 동안 읽지 않고, 한 방향이 막히면 반대 방향도 붙잡는 중계가 있다([기록](../troubleshootings/docker_desktop_relay.md)). 세션이 끝나거나 로그인하다 버리면 1초 안팎에 소켓을 놓는다. 남으면 OpenSSH(`PerSourcePenalties`)가 로그인 시간 초과로 세어 이 PC의 주소를 막을 수 있다(최종 검토).
- **수명**: 에디터 연결, 트리 연결, 나가 있는 취소가 모두 없어지면 두 세션을 닫는다. 한쪽 세션이 끊기면 다른 쪽도 닫는다. 쉬는 중에 끊기면 다음 실행에서 알린다. 저절로 다시 잇지 않는다. SSH 생존 확인은 15초 × 3이다.
- **스트림을 버리면** 이미 쓴 것을 보내고(2초까지) 채널을 닫는다. 여는 도중에 버린 채널은 열린 뒤 닫는다. DB 서버에 연결이 남지 않는다.
- **로그인**: 세션마다 10초. 첫 로그인이 실패하면 두 번째는 하지 않아 실패가 한 번만 남는다. 비밀번호는 `none`으로 받는 방식을 물은 뒤 `password`, 없으면 `keyboard-interactive`(글자를 숨기는 질문 하나)로 한다. 개인 키는 OpenSSH, PEM, PKCS#8, `.ppk`이고 RSA는 SHA-2로만 서명한다. 로그인에 쓴 비밀값은 두 번째 로그인이 끝나면 버린다(처음 보는 서버를 확인하는 동안에는 다시 연결하려고 app이 든다). 대화상자에 친 값은 DB 비밀번호처럼 다음 대화상자를 열거나 창을 닫을 때까지 화면 상태에 남는다.
- **호스트 키**: `{설정 폴더}/known_hosts`와 `~/.ssh/known_hosts`를 읽고, 새 키는 앞의 파일에만 쓴다. 저장된 종류의 키를 먼저 요구하고, 저장된 키가 있는데 같은 것이 없으면 종류가 달라도 바뀐 것으로 보고 연결하지 않는다. 처음 보는 호스트는 지문을 보이고 묻는다. 확인을 끄는 설정은 없다. `@cert-authority`, `@revoked`, 와일드카드 줄은 보지 않는다(같은 키의 보통 줄이 함께 있으면 그 줄로 믿는다). SHA-1 `ssh-rsa` 서명은 받지 않는다.
- **에러**: `ConnectError::Ssh(SshFailure)`. 화면 문구는 `app/src/tunnel.rs`의 `ssh_failure_text`다. SSH 서버가 DB에 닿으려고 9초 넘게 기다리면(방화벽이 패킷을 버리는 경우) `dial`이 `TargetUnreachable`로 끝낸다. 드라이버의 연결 제한(10초)이 먼저 걸리면 어디서 막혔는지 알릴 수 없다.
- **범위 밖**: 점프 호스트, ssh-agent, 하드웨어 키, OTP, `~/.ssh/config`, 측정 모드 연결의 SSH.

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
- `client_copy(sql, dialect)`(#22): 클라이언트와 데이터를 주고받는 `COPY … FROM STDIN`·`TO STDOUT`을 찾는다. PostgreSQL 드라이버가 보내기 전에 막는 데 쓴다.
- `find_risks(sql, dialect)`는 `Risk { kind, statement, target }`을 문장 순서대로 돌려준다. `statement`는 그 문장의 바이트 범위, `target`은 쓴 그대로의 대상 이름이다.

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
- **방언**: `Driver::dialect()`가 알려 주고 화면은 넘기기만 한다. `SqlDialect::Postgres`, `SqlDialect::MySql`(MySQL과 MariaDB, #27), `SqlDialect::Sqlite`(#28)가 있다.
- **MySQL 방언**(#27, [수행계획서](../plans/task_27.md) 3.9절): MySQL 기본 `sql_mode`(백슬래시 이스케이프 켬, `ANSI_QUOTES` 끔)를 기준으로 한다. 낱말 나누기는 `core/src/sql_check/lexer/mysql.rs`다.
  - 문자열 `'…'`·`"…"`(백슬래시 이스케이프, 겹친 따옴표, `_utf8mb4'…'`·`X'…'`·`B'…'`·`N'…'` 접두어), 백틱 식별자, 주석 `#`·`-- `·`/* */`. 실행 주석(`/*! … */`, `/*!80000 … */`, MariaDB `/*M! … */`)은 서버가 실행하므로 안을 코드로 판별한다.
  - 저장 프로그램(`CREATE PROCEDURE|FUNCTION|TRIGGER|EVENT`의 `BEGIN … END`, MariaDB `BEGIN NOT ATOMIC`) 안의 `;`에서는 나누지 않는다. 문장을 시작하는 그냥 `BEGIN`은 트랜잭션 시작이다.
  - 위험 SQL 종류는 같고 `DoBlock`은 없다. 여러 테이블 `UPDATE`·`DELETE`도 같은 깊이의 `WHERE`로 본다. `ALTER TABLE … DROP PARTITION`은 `Drop`이다. `PREPARE 이름 FROM '…'`은 문자열 안을 판별하고 `FROM @변수`는 판별하지 못한다.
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
- **`SET`으로 걸지 않는 이유**(PostgreSQL): `SET`으로 건 값은 `RESET ALL`·`DISCARD ALL`로 풀린다. PgBouncer 트랜잭션 풀링에서는 다른 서버 연결로 넘어가지 않는다. 시작 매개변수로 건 값은 둘 다에서 남는다.
- **연결 풀러**: 시작 매개변수를 버리는 풀러(PgBouncer `ignore_startup_parameters = options`)를 거치면 확인에서 걸려 연결이 실패한다. 실패하는 쪽으로 둔 것은 의도다.
- **권한 경계가 아니다**: 실수를 막는 장치다. 다른 도구나 의도적인 우회는 막지 못한다. 진짜로 막으려면 DB 계정 권한을 쓴다.

**운영 표시**(`ConnectionTag`, `dadb-config`)
- 지금 값은 없음과 운영이다.
- 운영 연결은 두 곳에 보인다.
  - 목록: 이름 앞에 `운영`을 붙인다.
  - 작업 영역: 연결된 동안 에디터 위에 빨간 띠를 둔다. 문구는 `운영 · {이름} · 읽기 전용` 또는 `쓰기 가능`이다.
- 편집 대화상자에서 운영을 켜면 읽기 전용도 켜진다(끌 수 있다). 확인 규칙은 바꾸지 않는다.
- 목록의 읽기 전용 연결은 연결 대상 앞에 `읽기 전용 · `을 붙인다. 패널 폭에서 긴 연결 대상은 끝이 잘리기 때문이다.
- 상태 줄과 띠는 연결할 때의 값을 보이고, 목록은 저장된 값을 보인다. 둘이 다르면 패널에 "다시 연결하면 반영된다"를 보인다.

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
  - 묻는 경우: 다시 실행, 다른 연결로 연결, 다시 연결
  - 연결을 바꿀 때는 비밀번호를 묻기 전에 묻는다.
  - 연결된 항목 삭제: 이미 있는 삭제 확인 창에 한 줄을 더한다.
  - 창을 닫을 때는 아직 묻지 않는다(#22).
- **확인하는 동안 연결이 바뀌면 보내지 않는다.** 확인 창에는 확인할 때의 연결 이름이 보인다. 그사이 기다리던 연결 요청이 끝나 연결이 바뀌면 [실행]을 눌러도 보내지 않는다.
- **Enter로 실행하지 않는다.**
  - GPUI Kit 대화상자는 Enter를 `on_ok`로 보낸다. 그래서 두 창의 `on_ok`는 아무것도 하지 않고 창을 닫지 않는다.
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
| `Time(i64)` | 자정부터의 마이크로초, `24:00:00`까지 | `13:45:30.12`(끝의 0은 뺀다) |
| `Timestamp(i64)` | 시간대 없는 날짜·시각, epoch부터의 마이크로초 | `2026-11-21 02:02:53.123456` |
| `TimestampTz(i64)` | UTC 기준 epoch부터의 마이크로초 | PC 시간대로 바꿔 오프셋을 붙인다: `2026-11-21 11:02:53.123456+09`, `+05:30`, `+00:19:32`(아래 "시간대") |
| `TimeTz { time, offset_seconds }` | 하루 안의 시각과 값에 든 UTC 오프셋 | `12:00:00+09`. PC 시간대로 바꾸지 않는다 |
| `Interval { months, days, micros }` | 월, 일, 마이크로초를 따로 둔다(서로 바꾸지 않는다) | PostgreSQL 기본 형식(`IntervalStyle = postgres`): `1 year 2 mons 3 days 04:05:06.5`, `-1 days +02:00:00`, `infinity` |

외부 날짜 크레이트(chrono, time)를 쓰지 않는다. 드라이버가 자기 타입에서 바꿔 넣는다. PostgreSQL의 `infinity` 같은 특수 값은 `Other`로 넣는다.

**표시 문자열**: `Value::display_text(max_chars, zone)`가 셀에 보여 줄 문자열을 만든다. 결과 표는 화면에 그리는 셀에만 이 함수를 부른다.
- `NULL`, `true`/`false`, `NaN`, `Infinity`, `-Infinity`처럼 쓴다.
- 길이가 정해지지 않은 값(문자열, 소수, JSON, 바이트, 배열·범위·복합)은 `max_chars`글자에서 자르고 `…`를 붙인다. 배열·범위·복합은 그 글자 수에 닿으면 원소를 더 문자열로 바꾸지 않는다. 원소가 아주 많은 배열도 보이는 만큼만 바꾼다.
  - 최상위 문자열은 글자 묶음(grapheme cluster)으로 센다. 결합 문자와 NFD 한글이 글자 중간에서 잘리지 않는다(#23). 배열 등 안의 문자열은 글자(`char`)로 센다.
- 제어 문자와 줄 구분 문자(U+2028, U+2029)는 공백 하나로 바꾼다. 방향 제어 문자(U+202A~U+202E, U+2066~U+2069)는 그리지 않는다. 보이는 순서를 바꿔 다른 값처럼 보이게 할 수 있어서다(#23). 바이트는 `\x0102...` 형식이다.
- 복사와 CSV는 `Value::write_plain`을 쓴다. 자르지 않고 제어 문자를 바꾸지 않으며, NULL은 아무것도 쓰지 않는다. 그 밖은 `display_text`와 같은 꼴이다(#23).
- 배열·범위·복합은 PostgreSQL `array_out`·`range_out`·`multirange_out`·`record_out`과 같은 꼴이다. 원소 글자는 그 타입의 출력 함수를 따른다. 그래서 원소 불린은 `t`/`f`이고(최상위는 `true`/`false`), 따옴표·이스케이프 규칙도 서버와 같다(`{"a b",NULL}`, `(1,"x""y")`, `[1,5)`).

**시간대**(#21): `TimestampTz`는 `zone`(`UtcOffsetSource`: UTC 시각 → 그때의 UTC 오프셋)으로 바꿔 보인다. 배열·범위·복합 안의 값도 같다. core는 시간대 DB를 갖지 않는다.
- app은 PC(OS) 시간대를 넣는다. chrono `Local`로 조회한다. chrono는 GPUI Kit이 이미 같은 버전과 기능으로 링크한다.
- 한 시간 단위로 캐시한다. 서머타임 전환이 든 시간(정시가 아닌 전환 포함)은 캐시하지 않는다. 캐시는 결과마다 새로 만들어, PC 시간대를 바꾸면 다음 실행부터 반영된다.
- 세션의 `TimeZone`은 표시에 영향을 주지 않는다. 서버가 만든 문자열(`now()::text`)은 세션 기준이라 같은 결과에서 기준이 다를 수 있다. 오프셋이 붙어 있어 구분할 수 있다.
- Windows는 IANA보다 과거 서머타임 기록이 적다. 오래된 날짜(예: 한국의 1987~88년 서머타임)의 오프셋이 PostgreSQL과 다를 수 있다.
- 정한 이유와 검토한 안은 [Task #21 수행계획서](../plans/task_21.md) 3.2절, 4.1~4.2절에 있다.

**`ColumnInfo`**: 열 이름, DB 타입 이름, 값 종류(`ColumnKind`). `ColumnKind`는 그 열의 값이 주로 오는 `Value` 변형이고 드라이버가 정한다. 화면은 DB 타입 이름이 아니라 이것으로 열 너비와 정렬을 정한다. 그래서 DB를 더해도 화면을 고치지 않는다. NULL과 특수 값(예: `date`의 `infinity`)은 다른 변형으로 올 수 있다.

**`ResultChunk`**: 결과 행 몇백~천 개를 행 우선으로 펼친 `Vec<Value>` 하나와 열 수. 묶음마다 할당이 한 번이다. 열 수가 0이거나 값 개수가 열 수의 배수가 아니면 만들 수 없다(`ResultError`).

**`ResultRows`**: 열 정보와 받은 묶음을 모아 두고 행 번호로 셀을 찾는다(`cell(row, col)`). 묶음 크기는 달라도 된다. 결과 표는 이 저장소만 본다. 드라이버의 `ResultStream`이 넘긴 묶음을 여기에 붙인다.
- 묶음은 `Arc`로 들어 `clone`이 값을 복사하지 않는다. 받은 행을 정렬 작업과 CSV 쓰는 작업에 넘길 때 쓴다(#23).
- `sorted_order(col, direction)`이 정렬 순서를 만든다(위 "결과 표").

## PostgreSQL 드라이버의 연결과 실행

#22에서 정했다. 정한 이유와 확인은 [Task #22 수행계획서](../plans/task_22.md) 3.4~3.6절, 3.10절과 [7단계 보고서](../working/task_22_stage7.md) 2절에 있다.

- **TCP 연결은 드라이버가 직접 맺는다**(`net.rs`, `Config::connect_raw`). 호스트의 주소를 차례로 시도하고(tokio-postgres와 같다), tokio-postgres가 하던 소켓 설정(nodelay, keepalive)을 그대로 한다. 연결한 주소를 기억해 취소 요청을 같은 곳으로 보낸다. tokio-postgres는 연결한 주소를 공개하지 않는데, 호스트 이름을 다시 조회하면 다른 주소(예: `localhost`의 `::1`)로 먼저 가서 Windows에서 약 2초를 기다린다. Unix 소켓 경로(`/`로 시작하는 호스트)는 tokio-postgres가 맺는다.
- **취소 요청은 서버가 처리한 뒤에 돌아온다.** tokio-postgres의 `cancel_query`는 패킷을 쓰고 닫기만 하고 돌아와, 평문 연결에서 다음 쿼리가 늦게 닿은 취소에 멈췄다(실제 앱에서 20회 중 18회). 드라이버는 `cancel_query_raw`에 직접 맺은 스트림을 넘기고, 그 스트림의 `shutdown`이 서버가 연결을 닫을 때까지 읽어서 버리게 한다. PostgreSQL은 취소 요청을 받은 프로세스가 대상 백엔드에 신호를 보내고 끝나면서 연결을 닫는다. 쓰기를 먼저 닫지 않는다(중간의 포트 포워딩이 일찍 닫을 수 있다). 전체에 10초 제한을 둔다. 로컬 컨테이너에서 취소 요청은 중앙값 6~8 ms다.
- **`prepare` 뒤에 실행한다**(왕복 두 번). 한 번에 보내는 `query_typed_raw`는 쓰지 않는다(2026-11-25 확인).
  - 처음 보는 사용자 정의 타입의 열이 있으면, tokio-postgres가 같은 연결로 타입을 조회하는 응답이 이 결과 뒤에 줄을 서서 큰 결과에서 멈춘다(enum 열 2만 행에서 10초 넘게 멈춤, 10행은 바로 끝남).
  - 결과 스트림이 열 정보를 내주지 않아 행이 없는 결과는 열을 알 수 없다.
  - money 소수 자리 질의는 열 타입을 실행 전에 알아야 끼울 수 있다.
- **`COPY … FROM STDIN`·`TO STDOUT`은 보내기 전에 막는다**(`ClientCopy`). tokio-postgres의 일반 실행 경로는 COPY 응답을 받지 않아, `FROM STDIN`은 연결이 끊기고 `TO STDOUT`은 처리하지 못한 응답이 됐다.
- **묶음의 바이트**는 서버가 보낸 값의 바이트 길이 합이다. 행을 넣은 뒤 한도를 본다. 받는 시간은 바꾸기 전과 차이가 없다(번갈아 잰 중앙값 436.3 ms → 434.1 ms, 10만 행).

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
| `date`, `time`, `timestamp`, `timestamptz` | 같은 이름 | 같은 이름 | 2000-01-01 기준을 1970-01-01 기준으로 바꾼다. `infinity`, `-infinity`는 `Other` |
| `void` | 빈 `Text` | `Text` | `pg_sleep` 결과. psql도 빈칸으로 보여 준다 |
| `interval`, `timetz` | 같은 이름 | 같은 이름 | timetz 바이너리의 시간대는 UTC 서쪽이 +라 부호를 바꾼다(#21) |
| `inet`, `cidr` | `Inet` | `Inet` | 서버의 출력 함수(`inet_out`)와 같다. `::text` 변환(`network_show`)은 `/32`를 늘 붙여 다르다(#21) |
| `money` | `Decimal` | `Decimal` | 바이너리는 가장 작은 화폐 단위의 정수라, 실행할 때 `SELECT scale(1::money::numeric)`으로 서버 locale의 소수 자리를 묻는다(money가 든 열이 있을 때만, 결과 스트림을 열기 전). 통화 기호와 쉼표는 붙이지 않는다(#21) |
| 배열 | `Array` | `Array` | 원소 타입을 해석할 수 있을 때만. 차원 0~6, 길이 칸이 남은 바이트보다 크면 할당하기 전에 거절한다(#21) |
| 범위, 다중 범위 | `Range`, `Multirange` | 같은 이름 | 경계 타입을 해석할 수 있을 때만(#21) |
| 이름 있는 복합 타입(테이블 행 타입, `CREATE TYPE … AS`) | `Composite` | `Composite` | 필드 타입을 모두 해석할 수 있을 때만(#21) |
| 익명 `record`(`ROW(1, 'a')`) | `Composite` | `Composite` | 필드 타입을 값마다 오는 OID로 찾는다. 내장 타입이 아닌 필드나 money가 있으면 셀이 `(record)`다(#21) |
| 그 밖(macaddr, bit, tsvector, 기하 타입, pg_lsn 등) | `Other` | `Other` | `(macaddr)`처럼 타입 이름만 보여 준다. 안에 이런 타입이 든 배열·범위·복합도 바깥 타입 이름(`(_macaddr)`)이다 |

서버는 도메인 타입 열을 바탕 타입으로 알려 준다. 그래서 도메인 열의 DB 타입 이름은 바탕 타입 이름(예: `int4`)이다.

**한계**(#21)
- 세션의 `IntervalStyle`·`DateStyle`을 바꿔도 기본값(`postgres`, `ISO`) 형식으로 보인다.
- PostgreSQL `timestamp`의 상한(294276년) 근처(294247년 뒤)는 1970년 기준 마이크로초(`i64`)에 담기지 않아 `Decode` 에러가 된다.
- 배열 원소마다 `Value`(24바이트)를 하나씩 쓴다. 원소 100만 개 int4 배열은 받은 바이트(약 8 MB)보다 많은 약 24 MB를 쓴다. #22는 묶음 하나의 크기만 막았다(1,000행 또는 4 MiB). 결과 전체의 메모리 상한은 후속으로 제안한다.
- `client_encoding`이 UTF8이면 서버가 보내기 전에 바이트를 검사하므로 UTF-8이 아닌 문자열은 오지 않는다(`SQL_ASCII` DB도 서버가 22021 에러를 낸다).

## MySQL 드라이버의 연결과 실행

#27에서 정했다. 정한 이유와 검토한 안은 [Task #27 수행계획서](../plans/task_27.md) 3.4~3.10절과 4.1~4.4절에 있다. `dadb-driver-mysql` 하나가 MySQL과 MariaDB를 맡는다(`Driver::id` `mysql`, 이름 `MySQL/MariaDB`).

- **통신은 드라이버가 직접 한다.** 패킷 틀, 인증, 결과 읽기는 `mysql_common`(=0.38.2, 기본 기능 끔)의 패킷 타입과 인증 함수를 쓰고, 연결 흐름과 소켓은 드라이버가 tokio로 쓴다(`handshake.rs`, `packet.rs`, `connection.rs`). 결과를 `next_chunk`가 당길 때만 읽으려는 것이다(완성된 비동기 클라이언트는 결과를 끝까지 받거나 스트림을 연결에 묶어 둔다, 4.1절).
- **연결 순서**: TCP나 SSH 터널(`dadb-driver-net`의 `dial`) → 서버 인사 → 모드에 따라 TLS 요청 → 인증 → `SET NAMES utf8mb4` → `SET SESSION net_write_timeout = 600` → 읽기 전용 걸기. 전체 10초(`CONNECT_TIMEOUT`). 연결 속성 `program_name=DA-DB`를 보낸다(`performance_schema.session_connect_attrs`에서 이 앱의 연결을 알아볼 수 있다).
  - **`SET NAMES utf8mb4`**: 인사 응답의 문자셋 번호는 `mysql_common`이 정한 `utf8mb4_general_ci`다. MySQL 8+ 열의 기본 정렬 규칙(`utf8mb4_0900_ai_ci`)과 사용자 변수·문자열 상수를 비교하면 1267("Illegal mix of collations")로 실패해서, 서버의 utf8mb4 기본 규칙으로 바꾼다(mysql CLI와 같다, 최종 검토).
  - **`net_write_timeout`**: 서버는 클라이언트가 결과를 읽지 않으면 이 시간(기본 60초) 뒤 연결을 끊는다. app은 다 받지 않은 결과를 최대 5분 열어 두고, 보기만 하는 동안에는 다음 묶음을 당기지 않으므로 600초로 올린다(MySQL JDBC가 스트리밍할 때 쓰는 값). 사용자가 `SHOW VARIABLES`로 이 세션 값을 보면 600이다.
  - 쉬는 연결은 서버의 `wait_timeout`(기본 8시간) 뒤 끊긴다. 다음 실행이 `ConnectionLost`가 되고 화면은 다시 연결하게 한다.
- **능력 플래그**: `CLIENT_MULTI_STATEMENTS`와 `CLIENT_LOCAL_FILES`를 켜지 않는다(테스트로 고정). 서버는 한 번에 문장 하나만 실행하므로 core가 문장을 잘못 나눠도 확인을 거치지 않은 둘째 문장이 실행되지 않는다. 서버가 그래도 LOCAL INFILE 파일을 요청하면 파일을 읽지 않고 빈 응답을 보낸 뒤 에러로 끝낸다. 프로시저 결과를 받으려고 `CLIENT_MULTI_RESULTS`는 켠다.
- **TLS**: 모드의 뜻은 PostgreSQL과 같다(위 TLS 표). `Prefer`는 서버 인사에 TLS 능력이 있으면 TLS(검증 안 함), 없으면 평문이다. `Require` 이상에서 능력이 없으면 `TlsFailure::ServerRefused`다. `Connection::transport`는 실제로 TLS로 바꿨는지로 정한다.
- **인증**: `caching_sha2_password`(MySQL 8.0+ 기본)와 `mysql_native_password`(MariaDB 기본). 서버가 방식을 바꾸자고 하면(auth switch) 이 둘 사이에서 따르고, 그 밖은 `AuthFailure::UnsupportedMethod`다.
  - **평문 연결의 `caching_sha2_password` 전체 인증**: 서버 캐시에 없는 사용자는 비밀번호 자체를 보내야 한다. 평문이면 서버 공개키를 받아 RSA로 암호화해 보내는데, 공개키는 검증하지 않는다. 그래서 중간자가 TLS를 막고("가능하면" 모드) 자기 키를 내밀면 비밀번호를 얻는다. mysql CLI와 JDBC는 기본으로 거절하지만 이 앱은 받는다. "가능하면" 모드의 PostgreSQL도 서버가 평문 비밀번호를 요구하면 보내므로 위험 수준이 같고, 거절하면 TLS를 끈 서버에 처음 연결하는 사용자가 이유를 모른 채 막히기 때문이다(G1 확인). 막아야 하는 연결은 "필수" 이상을 쓴다.
  - 호스트가 `/`로 시작하면(유닉스 소켓) `ConnectError::Unreachable`이다.
- **실행**: 문장 하나를 `COM_QUERY`(텍스트 프로토콜)로 보낸다. 열 정의가 오면 `Rows`, OK 패킷이면 `Command { rows_affected }`다. 행은 `next_chunk`가 당길 때만 소켓에서 읽고, 묶음 한도는 PostgreSQL과 같다(바이트는 선 위로 온 값의 길이, NULL은 0).
  - 다 받지 않은 결과를 버리면 다음 명령 전에 남은 행을 받아서 버린다(PostgreSQL과 같다). 버리는 결과의 서버 에러는 그 결과를 끝낼 뿐이다.
  - 프로시저(`CALL`)는 열 있는 첫 결과를 돌려주고, 그 결과가 끝날 때 뒤의 결과를 받아서 버린다. 뒤 결과의 서버 에러(중복 키 등)는 알린다. 이미 읽은 행을 먼저 돌려주고 다음 `next_chunk`에서 에러를 돌려준다. 열 있는 결과가 없으면 마지막 OK의 행 수다.
  - **`next_chunk`를 어디서 버려도 어긋나지 않는다**(최종 검토). 세션은 다른 명령을 기다리며 읽기를 버린다(위 "Driver trait"). 패킷 읽기·쓰기는 멈춘 자리를 `Packets` 안에 두고 다음 호출이 잇는다(`packet.rs`). 서버가 아직 보낼 것(`Leftover`: 답 하나, 열 정의 N개, 행, 어긋남)은 패킷 하나를 읽을 때마다 바꿔, 다음 명령이 남은 것을 정확히 받아서 버린다. 응답이 프로토콜과 맞지 않으면 연결을 더 쓰지 않는다(`ConnectionLost`).
  - **믿지 않는 길이**: 결과의 열 수는 65,535까지, 이어 붙인 패킷은 1 GiB(서버 `max_allowed_packet` 최댓값)까지 받는다. 묶음 버퍼를 미리 잡는 크기도 값 13만 개 정도로 막는다. 엉뚱한 길이를 보내는 서버가 앱을 멈추거나 메모리를 다 쓰게 하지 않으려는 것이다.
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

- **취소**(`cancel.rs`): 연결할 때 서버 인사의 연결 번호를 기억한다. `cancel`은 같은 설정(TLS 포함)으로 새 연결을 맺어 `KILL QUERY {번호}`를 보내고 OK를 받으면 닫고 돌아온다. 서버가 KILL을 처리한 뒤 OK를 보내므로 "서버가 처리한 뒤에 돌아온다"는 약속(위 "Driver trait")을 지킨다. KILL이 서버 에러(대상 연결이 이미 없음 등)면 멈출 것이 없으므로 성공으로 본다.
  - **시간 제한은 전체 4초다**(`CANCEL_TIMEOUT`). 세션의 `CancelGate`가 나가 있는 취소를 최대 5초 기다리므로, 그 안에 끝나지 않은 KILL은 버리고 `CancelError::Unreachable`로 돌아온다. 늦게 닿은 KILL이 다음 문장을 멈추지 않는 것을 두 서버에서 20회씩 확인했다.
  - 로컬 컨테이너의 취소 왕복(새 연결 + KILL, 20회 중앙값): MySQL 9.7 평문 2.7 ms·TLS 4.5 ms, MariaDB 12.3 평문 2.7 ms·TLS 7.2 ms. 원격 서버에서는 연결을 맺는 왕복만큼 는다.
  - **비밀번호를 메모리에 든다**: 취소 핸들이 연결 설정을 들고 있어, 연결(에디터, 트리)이 열린 동안 비밀번호가 메모리에 남는다. PostgreSQL 연결은 맺은 뒤 설정을 버린다(위 "app과 드라이버 연결"). `Password` newtype이라 `Debug`·로그에 나오지 않고, 연결을 버리면 함께 버린다(G1 확인).
  - **한계**: 연결 수 한도(`max_connections`)에 닿으면 취소 연결을 맺지 못한다. 프록시(ProxySQL, MaxScale, RDS Proxy 등)를 거치면 연결 번호가 서버의 번호와 달라 취소가 닿지 않을 수 있다. 창을 닫을 때 app은 취소를 최대 1초, 앱 종료 훅은 약 200 ms 기다리므로, 그 안에 KILL이 닿지 않으면 실행 중이던 쓰기는 서버에서 끝까지 실행되어 커밋될 수 있다.
  - **MySQL의 `SELECT SLEEP(n)`**: KILL을 받으면 에러 없이 `1`을 돌려준다(MariaDB는 1317). 그래서 화면은 결과가 먼저 끝난 것으로 보고 "다 받음"을 보인다. 행마다 `SLEEP`을 부르는 쿼리나 실제 오래 걸리는 쿼리는 취소됨이다.
- **카탈로그**(`catalog.rs`): 모두 `information_schema`를 읽는다. 이름은 `CONVERT(X'…' USING utf8mb4) COLLATE utf8mb4_bin`으로 넣는다(`sql_mode`와 상관없고 대소문자만 다른 이름을 가른다).
  - `schemas`: DB 목록에서 시스템 DB(`mysql`, `information_schema`, `performance_schema`, `sys`)를 뺀 이름순. `relations`: 테이블(`BASE TABLE`, MariaDB `SYSTEM VERSIONED`)과 뷰(`VIEW`, `SYSTEM VIEW`), MariaDB `SEQUENCE`는 넣지 않는다. `columns`: 정의 순서, 타입은 `COLUMN_TYPE`, 키는 `COLUMN_KEY = 'PRI'`. `search_path`: `DATABASE()`가 있으면 그 하나, 없으면 빈 목록.
  - **권한 있는 객체만 보인다.** MySQL에는 PostgreSQL 시스템 카탈로그처럼 권한과 상관없이 읽을 곳이 없다.
  - MariaDB의 열 타입은 표시 폭을 붙인다(`int(10) unsigned`). 서버 문자열을 그대로 보인다.
  - 1만 테이블 DB의 관계 목록(5회 중앙값): MySQL 9.7 20.8 ms, MariaDB 12.3 63.9 ms. MariaDB의 첫 조회는 테이블 정의 캐시가 비어 944 ms였다. 조회는 트리 전용 연결에서 하므로 에디터는 막히지 않는다.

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
| `DATETIME`, `TIMESTAMP` | `Timestamp` | `Timestamp` | `TIMESTAMP`는 세션 `time_zone`으로 바꾼 값이고 오프셋 없이 보인다 |
| `TIME` | `Time`, 0~24시간 밖이면 `Other` | `Time` | MySQL `TIME`은 `-838:59:59`~`838:59:59`다 |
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
  - 없는 파일은 만들지 않고 거절한다(작업지시자 결정). 오타로 빈 DB가 생기지 않게 하려는 것이다. 앱에서 새 DB 파일을 만들 수는 없다.
  - 연결할 때 `PRAGMA schema_version`으로 파일을 실제로 읽는다. SQLite는 열기만 해서는 파일을 읽지 않아 DB가 아닌 파일도 열린다.
  - 열지 못한 에러는 `ConnectError::Rejected`다. `Unreachable`은 화면이 "서버에 연결하지 못했습니다"를 붙인다.
  - **외래 키를 켠다.** SQLite 기본값은 꺼짐이고 sqlite3 CLI도 같다. 끈 채 부모 행을 지우면 고아 행이 조용히 생겨서 PostgreSQL·MySQL과 같게 했다. `PRAGMA foreign_keys = OFF`로 끌 수 있다.
  - 확장 로드(`load_extension`)는 꺼져 있다.
- **실행**: 준비한 문장을 첫 행까지(열이 없으면 끝까지) 실행한 뒤 답한다. 둘째 문장이 든 SQL은 첫 문장도 실행하지 않고 거절한다. NUL 글자가 든 SQL도 거절한다(SQLite는 NUL 뒤를 조용히 버려 `WHERE`가 사라질 수 있다). 매개변수가 든 SQL은 `ParametersUnsupported`다. 행 수는 그 문장이 바꾼 행이고(트리거가 바꾼 행은 빼고), DDL은 0이다.
- **미리 읽기**(`ahead.rs`): SQLite 기본 저널 모드에서는 읽는 중인 문장이 공유 잠금을 쥐어 **다른 프로그램의 쓰기가 `database is locked`로 실패한다**(WAL 모드는 막지 않는다). 세션은 다 받지 않은 결과를 최대 5분 열어 두므로, 드라이버가 화면의 요청과 상관없이 이어 읽어 쌓아 둔다. 쌓은 값이 쓰는 메모리가 16 MiB(`READ_AHEAD_BYTES`)에 닿으면 멈추고, 끝까지 읽으면 문장을 닫아 잠금을 놓는다. 값 하나에 24바이트, 짧은 글자는 따로 32바이트가 든다. 숫자 둘과 짧은 글자 하나인 세 열이면 약 16만 행, 숫자 셋과 짧은 글자 셋인 여섯 열이면 약 7만 행까지 다 읽는다. 할당자로 잰 값도 작은 값 다섯 모양에서 모두 16 MiB다(최종 검토).
  - 16 MiB를 넘는 결과는 닫을 때까지(최대 5분, 그 뒤 세션이 남은 행을 받아서 버리는 동안까지) 잠금을 쥔다. 취소 버튼을 누르면 바로 놓는다.
  - 읽다가 난 에러는 묶음을 채우지 못했으면 그 행을 버리고 바로 돌려준다(다른 드라이버와 같다). 채운 묶음은 먼저 돌려준다. 행을 먼저 주면 화면은 다음 묶음을 요청할 때까지 실패를 모르고, 커밋하지 못한 `RETURNING` 쓰기가 성공으로 보인다(최종 검토).
  - 취소하면 쌓아 둔 행을 버리고 바로 `Cancelled`다. 읽다 만 문장은 닫기 전에 중단 에러로 끝낸다. 그냥 닫으면 SQLite가 성공으로 보고 `RETURNING` 쓰기를 커밋해, 화면은 "취소됨"인데 변경이 남는다(최종 검토). **끝까지 미리 읽은 `RETURNING` 쓰기는 이미 커밋된 뒤라** 취소해도 남는다. 화면은 그때도 "취소됨"이다.
  - 취소하지 않고 다 받지 않은 결과를 버리면 문장을 바로 닫는다. 남은 행을 받아서 버리지 않는다. `INSERT … RETURNING`은 첫 행을 내기 전에 변경을 마치므로 버려도 커밋된다.
- **잠금 기다리기**: 다른 연결(다른 프로그램, 트리 연결)의 잠금을 최대 5초(`BUSY_WAIT`) 기다리고 `database is locked (에러 5)`로 끝난다. SQLite의 기본 대기는 취소를 보지 않아, 10 ms마다 취소를 보는 처리기를 둔다. `PRAGMA busy_timeout`을 실행하면 그 처리기가 SQLite 기본 대기로 바뀌어 기다리는 동안 취소가 걸리지 않는다.
- **취소**(`cancel.rs`): 문장마다 번호를 붙이고 "이 번호까지 취소"를 남긴 뒤 `sqlite3_interrupt`를 부른다. 실행 중인 문장은 `progress_handler`(1만 명령마다)와 잠금 대기 처리기에서도 그 표시를 본다. 로컬 release 측정에서 취소부터 문장이 끝날 때까지 20회 중앙값 0.1 ms, 최대 0.35 ms다. 문장을 준비한 뒤 첫 실행 직전의 몇백 ns에 온 취소는 `SELECT count(*)`처럼 명령 하나로 오래 도는 문장을 멈추지 못할 수 있다(그때 온 interrupt를 SQLite가 지운다). 다시 누르면 멈춘다.
  - **트랜잭션 안의 쓰기를 취소하면 SQLite가 트랜잭션 전체를 되돌리고 끝낸다.** 그 뒤의 문장은 하나씩 바로 커밋된다. PostgreSQL은 `ROLLBACK`까지 다음 문장을 거절하므로 다르다. 앱은 아직 트랜잭션 상태를 모른다(#35). 조회를 취소하면 트랜잭션은 남는다.
- **UTF-8이 아닌 이름**(`names.rs`): SQLite는 이름이 UTF-8인지 검사하지 않아 옛 프로그램이 CP949로 쓴 이름이 든 DB가 있다. `rusqlite`의 안전한 함수는 그런 열 이름에서 패닉해 연결 스레드가 죽는다. 그래서 이 파일에서만 C 함수로 이름을 바이트로 읽고 깨진 글자는 `U+FFFD`로 보인다(드라이버에서 `unsafe`를 쓰는 유일한 곳). 트리의 이름도 같다. 그 이름으로 SQL을 쓸 수는 없다.
- **에러 대응**

  | SQLite | core |
  |---|---|
  | 열지 못함(14), DB 파일이 아님(26), 연결 중 잠김(5) | `ConnectError::Rejected` |
  | 실행 중 에러 | `QueryError::Server`. `native_code`에 확장 번호(2067 UNIQUE 등), 문법 오류는 글자 위치 |
  | 취소한 문장의 중단(9)이나 잠김(5) | `QueryError::Cancelled` |
  | 연결 스레드가 끝남 | `QueryError::ConnectionLost` |

- **카탈로그**(`catalog.rs`): 스키마는 붙인 DB에서 `temp`를 뺀 것이다. 트리 연결은 `ATTACH`하지 않으므로 늘 `main` 하나이고, 에디터 연결에서 `ATTACH`한 DB는 트리에 보이지 않는다. 관계는 테이블·가상 테이블(`Table`)과 뷰이고 `sqlite_` 내부 테이블과 그림자 테이블은 뺀다. 열은 숨은 열을 빼고 생성 열을 넣는다. `INTEGER PRIMARY KEY`는 NOT NULL로 보고, 그 밖의 기본 키 열은 SQLite가 NULL을 받으므로 선언대로다. 1만 테이블의 관계 목록은 31 ms다(release, 연결 뒤 첫 조회).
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
