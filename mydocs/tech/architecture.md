---
kind: canonical
status: active
canonical: mydocs/tech/architecture.md
last_verified: 2026-11-25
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
}

pub enum Execution<'c> {
    Rows(Box<dyn ResultStream + 'c>),        // 열이 있는 결과
    Command { rows_affected: Option<u64> },  // 열이 없는 결과(UPDATE, CREATE 등)
}

#[async_trait::async_trait]
pub trait ResultStream: Send {
    fn columns(&self) -> &Arc<[ColumnInfo]>;
    async fn next_chunk(&mut self, max_rows: usize) -> Result<Option<ResultChunk>, QueryError>;
}

#[async_trait::async_trait]
pub trait CancelHandle: Send + Sync {
    async fn cancel(&self) -> Result<(), CancelError>;
}
```

- **취소 핸들은 연결과 따로 있다.** 결과 스트림이 연결을 `&mut`로 빌리는 동안에도 다른 작업(화면이 보낸 취소)이 불러야 하기 때문이다. 실행하기 전에 받아 둔다.
- **결과 스트림은 연결을 빌린다.** 다 받지 않은 결과가 있는 연결에서는 다음 쿼리를 실행할 수 없다. 컴파일러가 막는다.
- **묶음 크기는 부르는 쪽이 정한다.** `next_chunk`는 `max_rows`행(0이면 1)이 모이거나 결과가 끝나면 돌려준다. 끝난 뒤와 에러를 돌려준 뒤에는 `None`이다.
- **열이 없는 문장**은 끝까지 실행한 뒤 `Command`로 영향받은 행 수만 돌려준다. 열 0개인 `ResultChunk`는 만들지 않는다.
- **오래 걸리는 쿼리는 `execute`에서도 기다릴 수 있다.** PostgreSQL 서버는 출력 버퍼(약 8KB)가 차거나 문장이 끝날 때 응답을 보낸다. 그래서 `SELECT pg_sleep(60)`은 `execute`가 60초를 기다리고, 작은 행을 천천히 내는 쿼리는 첫 행이 일찍 만들어져도 문장이 끝날 때 한꺼번에 온다. 클라이언트 쪽에서 "받아 둔 행을 먼저 보여 주기"로는 첫 화면을 앞당길 수 없다. 화면은 `execute`를 부른 때부터 실행 중으로 보여야 하고, 취소 핸들은 `execute`와 `next_chunk` 어느 쪽을 기다리든 쓸 수 있다.
- **결과를 다 받지 않고 버리면** PostgreSQL 드라이버는 남은 행을 받아서 버린다. 그동안 같은 연결의 다음 쿼리는 기다린다. 그래서 화면은 실행 중이거나 결과를 열고 있는 세션을 버리거나 다시 실행할 때 먼저 취소를 보낸다(#9, 아래 "app과 드라이버 연결").
- **취소 요청은 경합한다.** 서버는 취소가 성공했는지 알려 주지 않는다. 쿼리가 막 끝난 뒤 도착한 취소는 무시되고, 그사이 다음 쿼리가 시작됐다면 그 쿼리가 멈출 수 있다(서버 에러 57014). 화면은 다시 실행할 때 이전 실행에 취소를 보내고 곧바로 새 쿼리를 보낸다. 그래서 이전 결과를 서버가 이미 다 보낸 상태(예: 1,000행이 넘는 결과를 보다가 다시 실행)에서는 이 경합이 드물지 않다. 세션 안에서 취소가 끝난 뒤 다음 명령을 처리하도록 Phase 1에서 고친다([Phase 0 판정](phase0_verdict.md) P1-6).
- 드라이버 구현은 tokio 런타임 안에서 부른다.
- 한 번에 문장 하나를 실행한다. 여러 문장은 서버 에러다.
- 스키마·테이블 목록 조회는 Phase 1 스키마 트리에서 trait에 더한다.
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
| | `Unexpected(BoxError)` | 드라이버가 처리하지 못한 응답(예: `COPY`) |
| `CancelError` | `Unreachable(BoxError)` | 취소 요청을 보내지 못함 |

`ServerError`는 SQLSTATE, 메시지, 자세한 설명, 힌트, 에러가 난 곳(SQL 안의 글자 위치, 1부터)을 담는다.

## app과 드라이버 연결

#9에서 정했다. 정한 이유와 검토한 안은 [Task #9 수행계획서](../plans/task_9.md) 3.1~3.6절과 4절에 있다.

```
화면(GPUI 실행기)                                   tokio 런타임(작업 스레드 2, 첫 연결 때 만든다)
  ConnectionPanel ── 연결 요청 ──▶ MainView ── session::connect ──▶ Driver::connect
  SqlEditor ── Ctrl+Enter ──▶ MainView ── SessionHandle ── 명령 채널 ──▶ 세션 작업(연결 하나)
  ResultPanel ◀── 이벤트 채널(SessionEvent) ── MainView ◀────────────────  └ 열린 결과 하나
  취소 버튼 ── CancelHandle(세션을 거치지 않음) ───────────────────────────▶ 서버
```

- **tokio 런타임**(`app/src/runtime.rs`): 첫 연결 때 멀티 스레드 런타임(작업 스레드 2)을 만든다. 앱을 띄울 때 만들지 않아 콜드 스타트와 연결 전 메모리에 들지 않는다.
  - `spawn`은 GPUI 작업에서 기다릴 수 있는 `DbTask`를 돌려준다. 버리면 tokio 작업도 중단한다.
  - 취소 요청처럼 기다리지 않는 일은 `spawn_detached`로 띄운다.
- **세션**(`app/src/session.rs`): 연결 하나마다 tokio 작업 하나가 연결과 열린 결과를 든다. 결과 스트림이 연결을 빌리기 때문이다.
  - 화면이 보내는 명령: `Execute`(첫 1,000행까지 받음), `NextChunk`, `Close`
  - 세션이 보내는 이벤트: `Columns`, `Chunk`, `End`, `Command`, `Failed`, `Closed`
  - 연결할 때 드라이버의 방언과 접근 방식을 받아 둔다(`Session::dialect`, `Session::access`). 실행 전 판별에 쓴다.
  - 명령과 이벤트에는 실행 번호(`RunId`)가 붙는다. 다시 실행했을 때 이전 실행의 늦은 이벤트를 화면이 버린다.
  - 요청보다 적게 온 묶음 뒤에는 바로 `End`를 보낸다(`next_chunk` 약속상 결과의 끝이다). 그래서 작은 결과는 다음 요청 없이 바로 다 받음이 된다.
  - 실행 중이거나 결과를 열고 있는 세션을 버리면(다시 연결, 연결 끊김, 창 닫기) 먼저 취소를 보낸다. 그 실행에는 이벤트가 더 오지 않으므로 결과 패널은 "취소됨"으로 끝낸다(연결 끊김이면 그 에러를 보인다).
  - 창을 닫을 때의 취소는 보내기만 하고 기다리지 않는다(앱이 끝나지 못하는 일이 없게). 프로세스가 먼저 끝나면 취소가 서버에 닿지 않을 수 있다.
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

  - 지금 실행이 아닌 이벤트는 상태를 바꾸지 않는다.
  - 취소를 보냈어도 문장이 먼저 끝나 `Command`가 오면 `CommandDone`이다. 변경은 이미 반영됐다.
  - 취소를 보냈어도 결과가 먼저 끝나 `End`가 오면 `Done`이다. 정상 결과로 끝난다.
- **다음 묶음**: `DataTable`의 `load_more`를 쓴다. 표 끝까지 남은 행이 500행(묶음의 절반) 아래면 다음 1,000행을 요청한다. 요청 중에는 다시 요청하지 않는다.
- **취소 버튼**: 실행 중이거나 더 받을 결과가 열려 있을 때만 보인다.
  - 누르면 같은 처리 안에서 상태를 "취소 중"으로 바꿔 다음 프레임에 보인다.
  - 처음 누르면 취소를 보내고 결과를 닫는다. 취소 중에 다시 누를 수 있다.
- **연결 정보**: 창 왼쪽 연결 패널의 저장된 연결로 연결한다(아래 "연결 저장"). 비밀번호는 화면 문구(이름, 연결 대상, 상태, 에러)에 들어가지 않는다.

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
  - 1 MB SQL 판별에 약 11 ms(release)다.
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
- 제어 문자는 공백 하나로 바꾼다. 바이트는 `\x0102...` 형식이다.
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
- 배열 원소마다 `Value`(24바이트)를 하나씩 쓴다. 원소 100만 개 int4 배열은 받은 바이트(약 8 MB)보다 많은 약 24 MB를 쓴다. 결과 메모리의 상한은 #22(바이트 기준 묶음)에서 본다.
- `client_encoding`이 UTF8이면 서버가 보내기 전에 바이트를 검사하므로 UTF-8이 아닌 문자열은 오지 않는다(`SQL_ASCII` DB도 서버가 22021 에러를 낸다).
