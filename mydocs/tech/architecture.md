---
kind: canonical
status: active
canonical: mydocs/tech/architecture.md
last_verified: 2026-11-30
---

# 아키텍처

core 타입이나 Driver trait을 고칠 때 이 문서를 본다. 아키텍처 원칙(UI 스레드에서 DB I/O 금지, 결과 스트리밍 등)은 매 세션 필요하므로 [CLAUDE.md 5절](../../CLAUDE.md)에만 둔다. 기술 스택은 [기술 스택](tech_stack.md)에 있다.

## 크레이트 구조

```
crates/
  app/          # dadb-app. GPUI 앱. 화면만 담당. core, config, dadb-drivers만 의존하고 드라이버 크레이트는 직접 의존하지 않는다
  core/         # dadb-core. 도메인 타입(ConnectionConfig, Value, ResultChunk 등)과 Driver trait
  config/       # dadb-config. 연결 목록 파일(connections.toml)과 OS 키체인, 연결 입력값 검증
  drivers/
    registry/   # dadb-drivers. 켜진 드라이버 목록. 드라이버를 Cargo feature로 켜고 끈다
    postgres/   # dadb-driver-postgres
    mysql/
    sqlite/
    ...         # DB별 구현(dadb-driver-*)
```

DB를 더할 때는 드라이버 크레이트를 만들고 `dadb-drivers`의 기능과 목록에 한 줄씩 더한다. app은 고치지 않는다(CLAUDE.md 5절).

패키지 이름에는 `dadb-` 접두어를 붙인다. `core`는 Rust 내장 크레이트 이름과 겹쳐 그대로 쓸 수 없어서 모든 크레이트를 같은 규칙으로 맞췄다([Task #6 수행계획서 3.4절](../plans/task_6.md#34-패키지-이름)).

## Driver trait

`dadb-core`의 trait이다(#8에서 정했다). 정한 이유와 검토한 안은 [Task #8 수행계획서](../plans/task_8.md) 3.2~3.4절과 4절에 있다.

```rust
#[async_trait::async_trait]
pub trait Driver: Send + Sync {
    fn id(&self) -> &'static str;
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
  - MySQL(#27)의 `KILL QUERY`도 연결을 가리키므로 같은 약속을 지킨다. 다른 연결로 보내는 문장이라 응답이 오면 처리된 것이다. SQLite(#28)의 interrupt는 같은 프로세스 안에서 바로 걸리지만, 실행 중인 문장이 없을 때의 동작을 그때 확인한다.
- 드라이버 구현은 tokio 런타임 안에서 부른다.
- 드라이버는 한 번에 문장 하나를 실행한다. 여러 문장은 세션이 나눠 차례로 보낸다(#22, 아래).
- **메타데이터 조회**(#24): `schemas`, `relations`, `columns`. 화면은 트리 전용 연결에서만 부른다(아래 "app과 드라이버 연결"). 시스템 스키마는 드라이버가 빼고, 순서도 드라이버가 정한다(스키마·관계는 이름순, 열은 정의 순서). 없는 스키마나 관계는 빈 목록이다. 이름은 따옴표 없는 원래 이름이고, SQL에 넣을 때 core `quote_identifier`가 붙인다. 타입은 core `catalog.rs`의 `SchemaInfo`, `RelationInfo { name, kind: RelationKind }`, `ColumnMeta { name, type_name, nullability, key }`다.
- **`search_path`**(#25): 스키마 없이 쓴 이름을 서버가 찾는 스키마, 찾는 순서대로다(PostgreSQL 서버는 `current_schemas(false)`. `$user`를 풀고 없는 스키마와 암묵적 `pg_catalog`는 뺀다). 트리 연결에서만 부르고, 자동완성이 짧은 이름으로 낼 관계를 정할 때 쓴다. 이 연결의 설정이라 에디터 연결에서 `SET search_path`로 바꾼 것은 보이지 않는다.
  - PostgreSQL 드라이버는 시스템 카탈로그(`pg_namespace`, `pg_class`, `pg_attribute`, `pg_index`)를 직접 읽는다(`catalog.rs`). `information_schema`는 권한이 있는 객체만 보여 주고 느려서 쓰지 않는다. 파티션(`relispartition`, 10+)은 부모만 보인다. 타입 표기는 `format_type`(psql `\d`와 같다)이다. 정한 이유는 [Task #24 수행계획서](../plans/task_24.md) 3.2~3.3절, 4.4~4.5절에 있다.
- **읽기 전용 약속**(#20): `config.access`가 `ReadOnly`면 드라이버는 DB가 쓰기를 거절하게 걸고, 걸렸는지 확인한 뒤에 연결을 돌려준다. 확인하지 못하면 `ConnectError::ReadOnlyNotApplied`로 실패한다. 아래 "안전 장치" 절.

**연결 설정**: `ConnectionConfig`는 호스트, 포트, 사용자, 비밀번호, DB 이름, TLS 모드, 접근 방식(`AccessMode::{ReadWrite, ReadOnly}`, #20)을 담는다. 비밀번호는 `Password` newtype이라 `Debug`로 찍어도 나오지 않는다(CLAUDE.md 7절). SQLite(파일 경로)를 더할 때 모양을 넓힌다.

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
- `Connection::transport`는 "가능하면"이 실제로 암호화됐는지 알리려고 둔다. 드라이버는 핸드셰이크를 마쳤는지로 정하고, 연결할 때 쿼리를 더 보내지 않는다. 화면은 상태 줄에 `연결됨: 이름 · TLS` / `· 암호화 안 됨`으로 보인다.

**에러**: 상황별 enum으로 나눈다([Rust 코딩 지침](../manual/rust_style.md) 3절). 드라이버의 원인 에러는 `BoxError`로 담는다.

| enum | 갈래 | 뜻 |
|---|---|---|
| `ConnectError` | `Unreachable(BoxError)` | 서버에 닿지 못함(주소, 포트, 시간 초과) |
| | `Rejected(ServerError)` | 서버가 거절함(인증 실패, DB 없음, 연결 수 초과) |
| | `ReadOnlyNotApplied` | 읽기 전용을 요청했는데 DB에 걸지 못했거나 걸렸는지 확인하지 못함(#20) |
| | `Auth(AuthFailure)` | 클라이언트 쪽에서 인증을 마치지 못함(#21). 갈래: `UnsupportedMethod { supported }`(서버가 요구한 방식을 드라이버가 지원하지 않음. 화면은 지원 방식을 안내한다), `Other`(서버가 보낸 인증 응답이 맞지 않음 등). 서버가 비밀번호를 거절한 것은 `Rejected`다 |
| | `Tls(TlsFailure)` | TLS 연결이나 인증서 검증 실패. 갈래: `ServerRefused`(서버가 TLS를 받지 않음), `UnknownIssuer`, `NameMismatch { host, presented }`, `Expired`, `NotYetValid`, `Revoked`, `CaFile { path, reason }`, `Other`. 화면은 갈래마다 할 일을 안내한다 |
| `QueryError` | `Cancelled` | 사용자가 요청한 취소. `statement_timeout`처럼 서버가 스스로 멈춘 것은 `Server`다 |
| | `Server(ServerError)` | 서버 에러. 문법 오류도 여기에 온다 |
| | `ConnectionLost(BoxError)` | 연결이 끊김. PostgreSQL 드라이버는 서버 에러의 severity가 FATAL·PANIC이면 이것으로 본다(서버가 세션을 끝낸다). severity를 보내지 않는 9.6 미만 서버만 SQLSTATE(08xxx, 57P01~57P03)로 본다. ERROR 수준의 08xxx(`dblink`가 다른 서버에 붙지 못함 등)는 `Server`다(#21) |
| | `ParametersUnsupported { count }` | `$1` 같은 매개변수가 든 SQL. 값을 넣을 방법이 없어 서버에서 실행하기 전에 막는다(#21) |
| | `Decode { column, source }` | 결과를 받는 도중 어느 열의 값을 해석하지 못함. 그 뒤의 행은 받지 않는다(#21) |
| | `ClientCopy(ClientCopy)` | 클라이언트와 데이터를 주고받는 `COPY … FROM STDIN`·`TO STDOUT`. 보내기 전에 막고 연결은 그대로다(#22). 서버 파일 COPY는 열 없는 문장으로 실행된다 |
| | `Unexpected(BoxError)` | 드라이버가 처리하지 못한 응답 |
| `CancelError` | `Unreachable(BoxError)` | 취소 요청을 보내지 못함 |

`ServerError`는 SQLSTATE, 메시지, 자세한 설명, 힌트, 에러가 난 곳(SQL 안의 글자 위치, 1부터)을 담는다.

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

## 결과 표

#23에서 정했다. 정한 이유와 검토한 안은 [Task #23 수행계획서](../plans/task_23.md) 3~4절에 있다. 결과 표는 `app/src/result_panel.rs`의 `DataTable` delegate다. 받은 값은 `ResultRows`에 원래 타입으로 두고, 정렬과 열 옮기기는 값을 옮기지 않고 번호 배열만 바꾼다.

- **결과 탭**: 열 있는 결과를 낸 문장마다 탭 하나. 앞 문장의 탭은 첫 묶음까지만 든다(위 "앞 문장의 결과"). 마지막 문장의 결과만 열어 두고 스크롤로 이어 받는다.
  - 탭은 앞 결과 19개와 마지막 결과 하나로 20개까지다. 앞 탭은 묶음 하나(최대 4 MiB)를 들어 최악 80 MiB다. 넘친 앞 결과는 상태 줄에 센다.
  - 결과가 하나면 탭 줄을 그리지 않는다. 새 탭이 생기면 그 탭을 보이고, 새로 실행하면 탭을 모두 바꾼다.
  - 정렬, 열 순서, 선택, 복사, CSV는 탭마다 따로다. 상태 줄은 실행 전체, 탭 안내(`tab-status`)는 보이는 탭(앞 탭의 행 수, 받은 행만 정렬, 정렬 중)이다.
- **정렬**: 머리글의 정렬 아이콘을 누른다(GPUI Kit: 내림차순 → 오름차순 → 원래 순서). core `ResultRows::sorted_order`가 순서 배열(보이는 행 → 받은 행 번호, `Vec<u32>`)을 만든다. 비교는 core `compare_values`이고 안정 정렬이다(NULL이 가장 크다).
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

## 연결 저장

#18에서 정했다. 정한 이유와 검토한 안은 [Task #18 수행계획서](../plans/task_18.md) 3절과 4절에 있다.

**나누는 곳**

| 곳 | 맡는 것 |
|---|---|
| `dadb-config` | 연결 프로필 타입, 입력값 검증(`build_profile`), 키체인에 할 일 정하기(`secret_change`), 파일 읽기·쓰기, 키체인 읽기·쓰기·지우기. 막히는 호출을 그대로 내놓는다 |
| app `ConnectionStore` | 연결 목록(메모리), 상태(`Loading`, `Ready`, `Unreadable`). 파일·키체인 일은 `dadb-io` 스레드에 보낸다 |
| app `ConnectionPanel`, `connection_dialog` | 목록, 새 연결·편집·삭제, 비밀번호 묻기. 입력값 검증은 편집 대화상자에서만 한다 |

**파일**: OS 설정 폴더 아래 `DA-DB/connections.toml`(Windows `%APPDATA%\DA-DB\connections.toml`). 환경변수 `DADB_CONFIG_DIR`가 있으면 그 폴더를 쓴다(측정·확인 스크립트가 쓴다).

```toml
# DA-DB 연결 목록. 비밀번호는 이 파일에 없고 OS 키체인에 있다.
version = 3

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
```

- **형식 2**(#19): `tls`는 반드시 있어야 한다(빠진 칸을 기본값으로 채우면 손으로 고친 파일이 조용히 평문이 된다). `tls_ca_file`은 검증 모드에서만 받는다(libpq는 `require`에 루트 인증서가 있으면 CA를 검증하는데, 이 앱에서 그 조합을 받으면 사용자는 검증된다고 믿지만 실제로는 검증하지 않는다). 형식 1 파일은 연결마다 `tls = "disable"`을 넣어 읽고 다음 저장 때 형식 2로 쓴다. 형식을 올리면서 연결 동작이 바뀌지 않게 하려는 것이다.
- **형식 3**(#20): `access`와 `tag`는 반드시 있어야 한다. 빠진 칸을 기본값으로 채우면 손으로 고친 파일이 조용히 쓰기 가능이 된다. 형식 2 파일은 연결마다 `access = "read-write"`, `tag = "none"`을 넣어 읽고(형식 1은 1 → 2 → 3), 다음 저장 때 형식 3으로 쓴다. 형식 2에 이 칸이 이미 있으면 읽지 않는다.
- **호환 규칙**: 칸을 더할 때마다 `version`을 올린다. 이 앱보다 높은 `version`, 모르는 칸, 겹치는 id가 있는 파일은 읽지 않는다. 옛 빌드가 모르는 칸(예: 읽기 전용 `access`)을 무시하고 연결하거나, 다시 저장하며 그 칸을 지우는 일을 막으려는 것이다.
- **파일에 비밀번호가 들어가지 않게 막는다.** 편집 대화상자는 호스트에 `@`나 `://`가 있으면 받지 않는다(접속 주소를 붙여 넣으면 비밀번호가 평문으로 남는다). 사용자가 파일의 `password` 칸에 비밀번호를 직접 써도, 읽기 오류 문구에는 그 값이 나오지 않는다(문법 오류는 원문 대신 설명과 줄 번호만 보인다).
- **읽지 못한 파일은 덮어쓰지 않는다.** 그 실행에서는 목록을 비워 두고 고칠 수 없게 한다. 패널에 원인과 파일 경로를 보인다.
- **저장**: 같은 폴더의 `connections.toml.{프로세스 id}.tmp`에 다 쓴 뒤 이름을 바꾼다. 앱을 둘 띄워 함께 고치면 나중에 저장한 쪽이 이긴다.
- 측정 스크립트의 예시 파일(`scripts/fixtures/measure_connections.toml`)은 `dadb-config` 테스트가 지금 형식으로 읽는지 확인한다. 형식 버전을 올리면 이 파일도 고친다.

**키체인**: `keyring-core`와 OS별 저장소 크레이트를 직접 쓴다. 저장소를 주입받아 테스트는 메모리 키체인(`test-support` 기능)을 쓴다.
- 항목: 서비스 `DA-DB`, 사용자 `connection/{id}/password`. Windows 자격 증명 관리자에는 `connection/{id}/password.DA-DB`로 보인다. 다른 비밀값(SSH 등)도 `connection/{id}/...`로 같은 규칙을 따른다.
- Windows는 보관 범위를 `Local`(이 PC에만)로 쓴다. macOS·Linux 저장소는 아직 없어서 그 OS에서는 "연결할 때 묻기"만 쓴다.
- 저장소는 처음 쓸 때 만든다(앱을 띄울 때 만들지 않는다).
- 키체인 에러는 비밀값 없는 `KeychainError`로 바꾼다. `keyring-core`의 `BadEncoding`처럼 읽은 바이트를 담은 에러는 그 바이트를 버린다.
- 빈 비밀번호도 비밀번호다. 편집에서 원래 키체인 방식인데 비밀번호 입력란을 비워 두면 바꾸지 않는다. 키체인 방식에서 "연결할 때 묻기"로 바꾸면 항목을 지운다.

**`dadb-io` 스레드**(`app/src/io_worker.rs`): 파일 읽기·쓰기와 키체인 호출을 받은 순서대로 하는 스레드 하나다. UI 스레드를 막지 않고, 연달아 저장해도 마지막 상태가 마지막에 쓰이며, 같은 키체인 항목을 두 스레드가 동시에 다루지 않는다(Windows 저장소는 그때 순서를 지키지 않는다). 목록은 메모리에서 바로 바꾸고, 저장이 실패하면 패널에 문구로 남긴다(다음 저장이 성공하면 지운다).

**연결 흐름**

```
목록에서 연결 ─▶ 드라이버 찾기 ─▶ 비밀번호 얻기 ──────────────────▶ 지금 연결을 닫음 ─▶ session::connect
                 (없으면 멈춤)     keychain: 키체인에서 읽기(dadb-io)     (실행 중이면 취소)
                                     └ 항목 없음, 읽기 실패 ─┐
                                   ask ──────────────────────┴▶ 비밀번호 묻기 대화상자
                                                                  └ 취소 ─▶ 아무것도 바꾸지 않음(지금 연결 유지)
```

- 비밀번호를 얻은 뒤에 지금 연결을 닫는다. 그래서 묻기를 취소해도 지금 연결이 남는다. 연결 상태는 실제 연결을 시도할 때만 바뀐다. 입력값 검증 실패나 키체인 읽기 실패로는 바뀌지 않는다(#9 M-5).
- 비밀번호를 기다리는 동안 다른 연결을 누르면 앞 요청은 버린다.
- 이미 연결됐거나 연결 중인 항목을 두 번 클릭해도 다시 연결하지 않는다. 다시 연결하면 실행 중인 쿼리와 커밋하지 않은 트랜잭션이 확인 없이 사라지기 때문이다. 일부러 다시 연결할 때는 연결 버튼을 쓴다.
- 연결된 항목을 편집하면 목록과 파일만 바뀐다. 상태 줄의 이름은 연결할 때의 이름이다. 연결된 항목을 지우면 먼저 연결을 끊는다.
- 측정 모드 연결(`DADB_PROBE_CONNECT`, TLS 모드는 `DADB_PROBE_TLS`)은 목록과 키체인을 거치지 않는다.
- 대화상자에서 Enter는 저장(또는 연결)이다. 한국어 IME는 조합을 확정하면서 Enter도 넘기므로, 마지막 글자를 친 뒤 Enter를 누르면 그 글자까지 들어간 채 저장된다.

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
- **방언**: `Driver::dialect()`가 알려 주고 화면은 넘기기만 한다. 지금은 `SqlDialect::Postgres` 하나다. MySQL·SQLite(#27, #28)는 방언 규칙(백틱, `#` 주석 등)을 더한다.

**읽기 전용 연결**(`ConnectionConfig.access`)
- 드라이버는 DB가 쓰기를 거절하게 걸고, 걸렸는지 확인하지 못하면 `ConnectError::ReadOnlyNotApplied`로 실패한다. 쓰기가 되는 연결을 조용히 돌려주지 않는다.
- **PostgreSQL**
  - 시작 매개변수 `options=-c default_transaction_read_only=on`을 넘긴다.
  - 연결 직후 `SHOW transaction_read_only`가 `on`인지 본다. 연결 시간 제한 안에서 한다.
  - 쓰기는 서버가 `25006`으로 거절한다. 화면은 서버 문구를 그대로 보인다.
- **`SET`으로 걸지 않는 이유**: `SET`으로 건 값은 `RESET ALL`·`DISCARD ALL`로 풀린다. PgBouncer 트랜잭션 풀링에서는 다른 서버 연결로 넘어가지 않는다. 시작 매개변수로 건 값은 둘 다에서 남는다.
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
