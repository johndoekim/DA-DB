# Task #8 수행계획서: Driver trait과 PostgreSQL 드라이버 (스트리밍, 쿼리 취소)

| 항목 | 값 |
|---|---|
| 이슈 | #8 |
| 브랜치 | `task/8-pg-driver-cancel` |
| 마일스톤 | P0 스파이크 |
| 작성일 | 2026-11-21 |
| 승인 | 2026-11-21 (G1) |

## 1. 목적

실행 중인 쿼리를 서버에서 실제로 멈출 수 있는지 확인한다. "쿼리 취소는 누르는 즉시 UI에 반영"은 성능 목표이고([CLAUDE.md](../../CLAUDE.md) 3절), 모든 쿼리를 취소할 수 있어야 한다는 것은 아키텍처 원칙이다(5절). 로드맵에서 P0-3이 확인하는 위험이다([로드맵](../tech/roadmap.md) P0-3).

함께 core의 Driver·Connection trait과 에러 타입의 첫 모양을 정한다. P0-4(#9)의 화면이 이 trait으로 드라이버를 부르고, Phase 1의 MySQL·SQLite 드라이버도 이 trait을 구현한다.

## 2. 범위

**포함**
- **core 계약** (3.2~3.4절)
  - 연결 설정(`ConnectionConfig`)
  - 상황별 에러 enum(`ConnectError`, `QueryError`, `CancelError`)
  - `Driver`·`Connection` trait, 결과 스트림, 취소 핸들
  - 열이 없는 결과(UPDATE, CREATE 등)
  - 열의 값 종류(`ColumnKind`)
  - 단위 테스트
- **app 열 표시**: 결과 표의 열 너비와 오른쪽 정렬을 PostgreSQL 타입 이름 대신 `ColumnKind`로 정한다(3.6절). 화면 연결은 하지 않는다.
- **PostgreSQL 드라이버** (3.5~3.6절)
  - `tokio-postgres`로 연결과 실행
  - 묶음 단위 결과 스트리밍
  - 서버 측 쿼리 취소
  - 에러 변환
  - 바이너리 값을 `Value`로 바꾸는 순수 함수와 단위 테스트
- **testcontainers 통합 테스트** (3.7절): 10만 행 묶음 수신, `pg_sleep(60)` 취소, 스트리밍 확인 등.
- **측정 기록** (7절): 취소 후 서버 상태가 바뀔 때까지 걸린 시간, 10만 행 수신 시간, app 실행 파일 크기 전후.
- **문서**
  - [아키텍처](../tech/architecture.md): trait, 에러, `Value::Other` 정의, `ColumnKind`
  - [기술 스택](../tech/tech_stack.md): PostgreSQL 크레이트 교체
  - [로드맵](../tech/roadmap.md) P0-3 행
  - [Rust 코딩 지침](../manual/rust_style.md): 3절 에러 예시, 5절 `tests/`의 `unwrap` 처리, 8절 드라이버 크레이트의 `#[must_use]`

[#7 최종 보고서](../report/task_7_report.md) 4절 "#8, #9 전에 정할 것" 가운데 두 가지를 이번에 처리한다. 열이 0개인 결과와 `ColumnInfo`의 DB와 무관한 타입 분류다. 나머지(측정 스크립트의 틈, 한글 조합 중 Ctrl+Enter)는 화면을 다루는 #9에서 한다.

**범위 밖**
- 화면과 드라이버 연결, tokio 런타임과 GPUI 연결, app이 드라이버를 고르는 방법(드라이버 등록, Cargo feature): P0-4(#9)에서 한다.
- TLS 연결: 이번에는 암호화하지 않은 연결만 다룬다(테스트는 로컬 컨테이너). 작업지시자가 쓰는 DB에 TLS가 필요하면 #9에서 넣고, 아니면 Phase 1에서 넣는다. 어느 TLS 크레이트를 쓸지는 실행 파일 크기를 재고 정한다.
- 연결 정보 저장(키체인), SSH 터널, MySQL·SQLite 드라이버: Phase 1에서 한다.
- 스키마·테이블 목록 조회(초안의 `list_schemas`, `list_tables`): Phase 1 스키마 트리에서 trait에 더한다. 구현이 없는 메서드를 미리 두지 않는다([Rust 코딩 지침](../manual/rust_style.md) 2절).
- 한 번에 여러 문장 실행, `COPY`, 트랜잭션 관리 화면: Phase 1에서 한다. 이번에는 `execute` 한 번에 문장 하나다(3.5절).
- interval, 배열, timetz, inet, money, 범위·복합 타입의 표시: 이번에는 타입 이름만 보여 준다(3.6절). Phase 1의 "PostgreSQL로 매일 쓸 수 있게" 작업에서 넓힌다.
- 다 받지 않은 결과를 오래 열어 둘 때의 정책(5절 위험 요소): Phase 1에서 정한다.
- 로깅 크레이트: 로그가 필요해지는 작업에서 정한다. 이번에는 로그를 남기지 않는다.

## 3. 정한 내용

3.1절은 작업지시자가 정했다(2026-11-21, B안 추천에 "너가 하는대로 쭉 진행"). 3.2~3.8절은 AI가 제안한 것으로, 이 계획서 승인(G1)으로 확정한다. 검토한 안은 4절에 있다. 타입과 메서드 이름은 구현하면서 다듬고, 바뀌면 단계 보고서에 적는다.

### 3.1 PostgreSQL 크레이트: `sqlx`에서 `tokio-postgres`로

계획하면서 확인한 것(2026-11-21)
- **`sqlx`(최신 v0.9.1)에는 서버에 취소 요청(CancelRequest)을 보내는 기능이 없다.** 연결할 때 받은 백엔드 pid와 secret key를 필드에 두기만 하고 `#[allow(dead_code)]`로 쓰지 않는다(`sqlx-postgres/src/connection/mod.rs`). `sqlx`로 서버 쿼리를 멈추려면 새 연결로 다시 로그인해 `pg_cancel_backend(pid)`를 불러야 한다. 쿼리 future를 중간에 버리면 연결이나 트랜잭션 상태가 꼬이는 버그도 열려 있다(transact-rs/sqlx #4530, #4445).
- **`tokio-postgres`(0.7.18)에는 `CancelToken`이 있다.** 새 TCP 연결로 pid와 secret key만 보내고 로그인하지 않는다. `Clone`이고 다른 작업으로 넘길 수 있다.
- **`tokio-postgres`의 결과 스트림(`RowStream`)은 받는 쪽이 가져간 만큼만 읽는다.** 연결 작업이 응답 채널의 `poll_ready`를 기다린 뒤 다음 메시지를 넘긴다(`connection.rs`). 그래서 묶음 단위로 당겨 받을 수 있다.

이슈 본문의 조건("`sqlx`로 서버 측 취소가 안 되면 바꾼다")에 따라 `tokio-postgres`로 바꾼다. `sqlx`로도 우회해서 멈출 수는 있지만, 취소할 때마다 다시 로그인해야 한다. SSH 터널이나 원격 DB에서는 그만큼 취소가 늦어진다. DB 사이의 차이는 우리 Driver trait이 감추므로 `sqlx`를 세 DB에 함께 써서 얻는 이득은 작다. MySQL·SQLite의 크레이트는 Phase 1에서 같은 기준(관리 상태, 서버 측 취소)으로 다시 고른다.

### 3.2 core 계약

```rust
#[async_trait]
pub trait Driver: Send + Sync {
    fn id(&self) -> &'static str;
    async fn connect(&self, config: &ConnectionConfig) -> Result<Box<dyn Connection>, ConnectError>;
}

#[async_trait]
pub trait Connection: Send {
    /// 다른 작업에서 실행 중인 쿼리를 멈출 때 쓴다. 실행하기 전에 받아 둔다.
    fn cancel_handle(&self) -> Arc<dyn CancelHandle>;
    /// 문장 하나를 실행한다. 결과 스트림이 연결을 빌리므로 한 연결에 결과는 하나만 열린다.
    async fn execute(&mut self, sql: &str) -> Result<Execution<'_>, QueryError>;
}

pub enum Execution<'c> {
    /// 열이 있는 결과. 묶음 단위로 당겨 받는다.
    Rows(Box<dyn ResultStream + Send + 'c>),
    /// 열이 없는 결과(UPDATE, CREATE 등). 끝까지 실행한 뒤 돌려준다.
    Command { rows_affected: Option<u64> },
}

#[async_trait]
pub trait ResultStream {
    fn columns(&self) -> &Arc<[ColumnInfo]>;
    /// 최대 `max_rows`행을 받는다. 결과가 끝났으면 `None`.
    async fn next_chunk(&mut self, max_rows: usize) -> Result<Option<ResultChunk>, QueryError>;
}

#[async_trait]
pub trait CancelHandle: Send + Sync {
    async fn cancel(&self) -> Result<(), CancelError>;
}
```

- **취소 핸들을 연결과 따로 둔다.** 결과 스트림이 연결을 `&mut`로 빌리고 있는 동안에도 다른 작업(P0-4에서는 UI가 보낸 취소 메시지)이 부를 수 있어야 하기 때문이다. 초안의 `Connection::cancel(&self)`로는 부를 수 없다. `cancel_handle`은 필수 메서드라 CLAUDE.md 5절("드라이버 trait에 `cancel`을 필수로 넣는다")을 지킨다.
- **결과 스트림은 연결을 빌린다.** 다 받지 않은 결과가 있는 연결에서 다음 쿼리를 실행하는 실수를 컴파일러가 막는다. 막지 않으면 다음 쿼리가 앞 결과 뒤에 줄을 서서, 앞 결과를 다 읽을 때까지 끝나지 않는다.
- **묶음 크기는 부르는 쪽이 정한다.** 다음 묶음을 언제 얼마나 받을지는 스크롤을 아는 화면이 정한다(CLAUDE.md 5절 "사용자가 스크롤하면 다음 묶음을 요청한다"). P0-4는 #7과 같은 1,000행으로 시작한다. 드라이버는 `max_rows`행이 모이거나 결과가 끝나면 돌려준다. 결과가 천천히 나오는 쿼리에서 첫 화면이 늦어진다면 "받아 둔 행만 먼저 돌려주기"를 #9에서 검토한다.
- **열이 없는 결과는 `ResultChunk`를 만들지 않는다.** `ResultChunk`는 열 0개를 받지 않는다(#7). 열이 없으면 `Command`로 영향받은 행 수만 돌려준다.
- dyn으로 쓰는 비동기 trait에는 `async-trait`을 쓴다(4.4절).

### 3.3 에러

[Rust 코딩 지침](../manual/rust_style.md) 3절에 따라 상황별 공개 enum으로 나눈다. 갈래는 app이 다르게 반응해야 하는 상황 단위로 둔다.

| enum | 갈래 | app의 반응(#9) |
|---|---|---|
| `ConnectError` | 서버에 닿지 못함(주소, 포트, 시간 초과). 원인은 `BoxError` | 주소를 확인하라고 알린다 |
| | 서버가 거절함(인증 실패, DB 없음, 연결 수 초과). SQLSTATE와 서버 메시지 | 서버 메시지를 보여 준다 |
| `QueryError` | `Cancelled`: 사용자가 요청한 취소 | 취소 상태로 바꾼다 |
| | 서버 에러: SQLSTATE, 메시지, SQL 안의 위치(있으면) | 메시지를 보여 주고 위치를 에디터에 표시한다 |
| | 연결 끊김. 원인은 `BoxError` | 다시 연결을 제안한다 |
| | 드라이버가 처리하지 못한 응답(예: `COPY`). 원인은 `BoxError` | 메시지를 보여 준다 |
| `CancelError` | 취소 요청을 보내지 못함. 원인은 `BoxError` | 취소하지 못했다고 알린다 |

- **사용자가 요청한 취소만 `Cancelled`다.** PostgreSQL은 사용자 취소와 `statement_timeout`에 같은 SQLSTATE(57014)를 준다. 취소 핸들이 "취소를 요청했다"는 표시를 남기고, 드라이버는 이 표시가 있을 때만 `Cancelled`로 바꾼다. 나머지는 서버 에러다.
- 문법 오류는 따로 두지 않고 서버 에러에 넣는다. 문법 오류도 SQLSTATE 한 종류(42601)일 뿐이고, app의 반응(메시지와 위치 표시)도 같다. [Rust 코딩 지침](../manual/rust_style.md) 3절의 예시(`Syntax`)를 이에 맞게 고친다.
- 드라이버 에러를 core 에러로 바꾸는 함수는 드라이버 안에 하나씩 둔다(고아 규칙, 지침 3절).

### 3.4 연결 설정과 비밀값

- `ConnectionConfig`: 호스트, 포트, 사용자, 비밀번호, DB 이름. Phase 1에서 SQLite(파일 경로)를 더할 때 모양을 넓힌다. 지금은 쓰는 DB가 하나라 미리 일반화하지 않는다.
- 비밀번호는 newtype으로 감싸고 `Debug`에서 가린다. 연결 설정을 로그나 에러에 찍어도 비밀번호가 나오지 않게 하기 위해서다(CLAUDE.md 7절). 테스트로 확인한다.
- 에러 메시지에 비밀번호와 연결 문자열이 들어가지 않는지 통합 테스트로 확인한다. 잘못된 비밀번호로 연결해 나온 에러의 `Display`와 `Debug`에 그 비밀번호가 없어야 한다.

### 3.5 PostgreSQL 드라이버 동작

- **연결**: `tokio-postgres`로 연결하고, 소켓을 맡는 연결 작업을 tokio에 띄운다. 그래서 드라이버는 tokio 런타임 안에서 불러야 한다. 런타임을 만드는 일은 #9에서 한다. 연결 시간 제한을 둔다. 두지 않으면 닿지 않는 주소에서 OS 기본값(Windows에서 약 21초)까지 기다린다.
- **실행**: 문장을 prepare해 열 정보를 얻은 뒤 실행한다.
  - 열이 없으면 끝까지 실행하고 영향받은 행 수와 함께 `Command`를 돌려준다.
  - 열이 있으면 결과 스트림을 돌려준다. `pg_sleep(60)`처럼 오래 걸리는 쿼리는 `next_chunk`에서 기다린다.
  - 왕복 한 번으로 실행하는 `query_typed_raw`는 쓰지 않는다. 결과를 받는 도중에 사용자 정의 타입을 조회하는 쿼리를 보내므로, 결과를 아직 읽지 않은 상태에서 멈출 수 있어 보인다(소스로 본 것이라 확인하지 않았다). 왕복을 줄이는 일은 Phase 1에서 확인하고 정한다.
- **묶음 받기**: `RowStream`에서 행을 꺼내 `Value`로 바꾸고 `Vec::with_capacity(행 수 × 열 수)` 하나에 담는다. 받는 쪽이 멈추면 소켓 읽기도 멈추므로, 메모리에는 지금 묶음과 소켓·채널에 걸린 몫만 있다.
- **취소**: 취소 핸들이 `CancelToken`으로 취소 요청을 보낸다. 서버가 쿼리를 멈추면 기다리던 `next_chunk`(또는 `execute`)가 `Cancelled`를 돌려준다. 연결은 그대로 쓸 수 있다.
- **연결 끊김**: 연결 작업이 끝나면 이후 호출은 연결 끊김 에러를 돌려준다.
- **한 번에 문장 하나**: prepare는 문장 하나만 받는다. 여러 문장을 넣으면 서버 에러가 난다.
- **중간에 버린 결과**: 결과 스트림을 다 읽지 않고 버리면 `tokio-postgres`가 남은 행을 받아서 버린다. 그동안 같은 연결의 다음 쿼리는 기다린다. 이번에는 이 동작을 테스트로 확인하고 문서에 적는다. 버릴 때 자동으로 취소할지는 #9에서 화면 흐름과 함께 정한다.

### 3.6 값 변환과 열 종류

`tokio-postgres`는 결과를 바이너리 형식으로 받는다. 타입마다 바이너리를 `Value`로 바꾸는 순수 함수를 두고, DB 없이 단위 테스트한다([Rust 코딩 지침](../manual/rust_style.md) 1절 타입 매핑). 결과 묶음 변환은 핫패스라 셀마다 불필요한 할당을 만들지 않는다(지침 2절).

| PostgreSQL 타입 | `Value` | 비고 |
|---|---|---|
| `bool` | `Bool` | |
| `int2`, `int4`, `int8`, `oid` | `Int` | |
| `float4`, `float8` | `Float` | `float4`는 `f32`의 가장 짧은 십진 표기를 지킨다. 그대로 넓히면 `0.1`이 `0.10000000149011612`로 보인다 |
| `numeric` | `Decimal` | 10000진수 자리 배열을 십진 문자열로 바꾼다. `NaN`, `Infinity`, `-Infinity` 포함 |
| `text`, `varchar`, `bpchar`, `name`, `"char"`, `xml`, enum | `Text` | enum은 바이너리 형식이 라벨 문자열이다 |
| `json`, `jsonb` | `Json` | `jsonb`는 앞의 버전 바이트를 뺀다 |
| `bytea` | `Bytes` | |
| `uuid` | `Uuid` | |
| `date` | `Date` | 2000-01-01 기준 일 수를 1970-01-01 기준으로 바꾼다. `infinity`, `-infinity`는 `Other` |
| `time` | `Time` | |
| `timestamp`, `timestamptz` | `Timestamp`, `TimestampTz` | 2000-01-01 기준 마이크로초를 epoch 기준으로 바꾼다. `infinity`는 `Other` |
| `void` | 빈 `Text` | `pg_sleep` 결과. psql도 빈칸으로 보여 준다 |
| 도메인 | 바탕 타입을 따른다 | |
| 그 밖(interval, timetz, 배열, inet, money, 범위·복합 타입 등) | `Other` | 타입 이름만 보여 준다(예: `(interval)`). Phase 1에서 넓힌다 |

- **`Value::Other`의 뜻을 고친다.** 지금 [아키텍처](../tech/architecture.md)는 "DB가 준 문자열 그대로"라고 적었다. 바이너리 형식에서는 해석하지 않는 타입의 문자열을 얻을 수 없다. "드라이버가 만든 표시 문자열"로 고친다.
- **`ColumnKind`**: 열의 값이 어느 `Value` 변형으로 오는지 나타내는 enum을 core의 `ColumnInfo`에 더한다. 드라이버가 정한다. app은 지금 PostgreSQL 타입 이름(`"int8"` 등)으로 열 너비와 오른쪽 정렬을 정한다([result_panel.rs](../../crates/app/src/result_panel.rs)). 이것을 `ColumnKind`로 바꾼다. 그래야 MySQL을 더할 때 app을 고치지 않는다(CLAUDE.md 5절). DB 타입 이름은 그대로 둔다(머리글 표시용).

### 3.7 통합 테스트

`crates/drivers/postgres/tests/`에 둔다. testcontainers로 PostgreSQL 컨테이너를 띄운다. 이미지 태그는 메이저 버전으로 고정한다.

| 테스트 | 통과 조건 |
|---|---|
| 연결 | 맞는 설정으로 연결된다. 잘못된 비밀번호는 "서버가 거절함"이고, 에러의 `Display`·`Debug`에 그 비밀번호가 없다 |
| 닿지 않는 주소 | "서버에 닿지 못함"을 연결 시간 제한 안에 돌려준다 |
| 쿼리 취소 (행 결과) | `SELECT pg_sleep(60)`을 실행하고 기다리는 중에 취소한다. 1초 안에 그 백엔드 pid의 `pg_stat_activity.state`가 `active`에서 벗어난다. 기다리던 호출은 `Cancelled`다. 같은 연결에서 `SELECT pg_backend_pid()`가 같은 pid를 돌려준다(연결 유지). 여러 번 반복하고 최댓값을 기록한다 |
| 쿼리 취소 (열 없는 문장) | `DO` 블록 안의 `pg_sleep(60)`을 실행하는 중에 취소하면 `execute`가 `Cancelled`이고 연결이 유지된다 |
| 쉬는 연결 취소 | 실행 중인 쿼리가 없을 때 취소해도 에러가 없고, 다음 쿼리가 정상이다 |
| 시간 초과와 구분 | `statement_timeout`으로 멈춘 쿼리는 `Cancelled`가 아니라 서버 에러(57014)다 |
| 10만 행 | 10만 행 × 20열(여러 타입)을 1,000행씩 받는다. 행 수, 묶음 크기, 행 번호로 정해지는 값을 확인한다 |
| 스트리밍 | 1천만 행 쿼리에서 첫 묶음을 받은 뒤에도 그 백엔드가 `active`다. 결과를 다 받아 오지 않았다는 뜻이다. 확인한 뒤 취소한다 |
| 타입 왕복 | 3.6절의 타입마다 경계값(NULL, 빈 값, 음수, `NaN`, `infinity`, 기원전 날짜, 큰 `numeric`)을 SELECT해 기대한 `Value`와 비교한다 |
| 열 없는 결과 | `CREATE TABLE`, `INSERT`, `UPDATE`가 `Command`와 영향받은 행 수를 돌려준다 |
| 서버 에러 | 문법 오류가 SQLSTATE 42601과 위치를 돌려준다. 여러 문장은 서버 에러다 |
| 중간에 버린 결과 | 10만 행 결과를 한 묶음만 받고 버린 뒤 같은 연결에서 다음 쿼리가 성공한다 |
| 연결 끊김 | 관찰용 연결에서 `pg_terminate_backend`로 끊으면 다음 호출이 연결 끊김 에러다 |

- 서버 상태는 테스트가 따로 연 관찰용 연결로 `pg_stat_activity`를 본다.
- **Docker가 필요하다.** 통합 테스트는 `cargo test --workspace`에서 기본으로 돈다. `#[ignore]`로 빼면 돌리지 않게 되어 취소 확인이 묻힌다. Docker가 없으면 원인을 알 수 있는 메시지로 실패한다.
- 컨테이너는 테스트 파일마다 하나 띄워 같이 쓴다. 테스트마다 띄우면 수 초씩 더 걸린다.
- `tests/`의 도우미 함수에서 `unwrap_used` lint가 걸리면 처리 방법을 이번에 정해 [Rust 코딩 지침](../manual/rust_style.md) 5절에 적는다(지침이 처음 겪는 작업에 맡긴 일이다).

### 3.8 의존성

| 크레이트 | 쓰는 곳 | 이유 |
|---|---|---|
| `async-trait` | core, 드라이버 | dyn으로 쓰는 비동기 trait. 컴파일할 때만 쓰는 매크로다 |
| `tokio-postgres` | 드라이버 | 3.1절 |
| `tokio` | 드라이버(`rt`), 테스트(`macros`, `rt-multi-thread`) | 연결 작업을 띄운다 |
| `futures-util` | 드라이버 | `RowStream`에서 행을 꺼낸다. `tokio-postgres`가 이미 쓴다 |
| `testcontainers`, `testcontainers-modules`(postgres) | 드라이버 dev-dependency | 3.7절 |

버전은 구현계획서에서 정확히 적는다. 드라이버 의존성은 이번에 app에 들어가지 않는다(2절 범위 밖, #9).

## 4. 검토한 방식

### 4.1 PostgreSQL 크레이트

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | `sqlx` 유지, 새 연결에서 `pg_cancel_backend(pid)` | 기술 스택을 바꾸지 않는다. Phase 1의 MySQL·SQLite와 크레이트를 같이 쓴다 | 취소할 때마다 다시 로그인한다. 원격·SSH 터널에서 늦다. future를 버릴 때 상태가 꼬이는 버그가 열려 있다 | |
| B | `tokio-postgres`, `CancelToken` | 취소가 프로토콜 그대로이고 로그인이 필요 없다. 받는 쪽 속도에 맞춰 읽는다 | 바이너리 값 해석을 우리가 맡는다. `sqlx`를 다른 DB와 함께 쓰는 이점이 없다 | **채택** (작업지시자, 2026-11-21) |
| C | `postgres-protocol`로 연결 처리를 직접 짠다 | 모든 동작을 우리가 정한다 | 인증, 연결 작업, 타입 조회까지 다시 만들어야 한다. 스파이크에 과하다 | |

### 4.2 결과를 묶음 단위로 받는 방식

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | 쿼리 하나를 열어 두고 받는 쪽이 읽는 만큼만 소켓에서 읽는다 | 사용자 SQL을 그대로 실행한다. 트랜잭션이 필요 없다. 어떤 문장이든 같다 | 다 받기 전까지 그 연결은 다른 쿼리를 못 한다. 서버 백엔드가 `active`로 남는다(5절) | **채택** |
| B | 트랜잭션 안에서 포털을 만들고 `max_rows`씩 실행한다 | 묶음 사이에 서버가 쉰다 | 사용자 SQL을 트랜잭션으로 감싼다. 묶음 사이 상태가 `idle in transaction`이라 잠금을 쥔다. 사용자가 연 트랜잭션과 섞인다 | |
| C | `DECLARE CURSOR`와 `FETCH`로 감싼다 | B와 같다 | SELECT에만 쓸 수 있다. SQL을 감싸므로 사용자가 쓴 문장과 달라진다 | |

A는 Driver trait을 바꾸지 않고 B로 바꿀 수 있다(`next_chunk`는 같다). Phase 1에서 운영 DB 사용을 보고 다시 본다.

### 4.3 취소를 부르는 방법

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | 연결과 따로 떼어 낸 취소 핸들(`Arc<dyn CancelHandle>`) | 결과를 받는 중에도 다른 작업에서 부를 수 있다. 연결을 잠그지 않는다 | trait이 하나 늘어난다 | **채택** |
| B | 초안대로 `Connection::cancel(&self)` | trait이 단순하다 | 결과 스트림이 연결을 `&mut`로 빌리는 동안 부를 수 없다. 피하려면 연결 안에 잠금이 필요하다 | |
| C | 결과 스트림의 메서드 | 취소 대상이 분명하다 | 열 없는 문장(`execute`가 끝나기 전)을 취소할 수 없다 | |

### 4.4 dyn으로 쓰는 비동기 trait

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | `async-trait` | 읽기 쉽다. 널리 쓴다. 실행 파일에 더해지는 것은 future 상자 할당뿐이다 | 의존성이 하나 늘고(매크로), 호출마다 할당 한 번 | **채택** |
| B | 메서드가 직접 `Pin<Box<dyn Future>>`를 돌려준다 | 의존성이 없다 | 구현하는 쪽 코드가 길어진다. 하는 일은 A와 같다 | |
| C | dyn 대신 드라이버 enum | 할당이 없다 | 드라이버를 더할 때마다 core를 고친다. "새 DB를 더할 때 app을 고치지 않는다"(CLAUDE.md 5절)와 어긋난다 | |

호출마다 할당 한 번은 묶음(1,000행)마다 한 번이라 무시할 수 있다.

### 4.5 값 형식

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | 바이너리(확장 프로토콜, `tokio-postgres` 기본) | 숫자·날짜를 문자열 파싱 없이 바꾼다. 세션 설정(`DateStyle`, `TimeZone`)에 영향받지 않는다 | 해석하지 않는 타입은 문자열을 얻을 수 없다(3.6절 `Other`) | **채택** |
| B | 텍스트(단순 질의 프로토콜) | 모든 타입을 DB가 만든 문자열로 받는다. 여러 문장도 실행한다 | `tokio-postgres`의 단순 질의는 열 타입을 알려 주지 않아 prepare를 따로 해야 한다. 날짜·시각 파싱이 세션 설정에 따라 달라진다 | |

## 5. 위험 요소

- **Windows에서 testcontainers가 Docker에 닿지 못할 수 있다.** Docker Desktop은 named pipe를 쓴다. 안 되면 `DOCKER_HOST`를 지정하는 방법을 [Rust 코딩 지침](../manual/rust_style.md) 5절이나 문제 기록에 남긴다. 처음 이미지를 받을 때 테스트가 오래 걸린다.
- **취소 요청은 원래 경합한다.** PostgreSQL은 취소가 성공했는지 알려 주지 않는다. 쿼리가 막 끝난 뒤 도착하면 아무 일도 없고, 그사이 다음 쿼리가 시작됐다면 다음 쿼리가 멈출 수 있다. 이번에는 문서에 적고 "쉬는 연결 취소" 테스트로 해가 없는지만 본다. #9에서는 실행 중일 때만 취소 버튼을 켠다.
- **다 받지 않은 결과는 서버에서 쿼리가 계속 열려 있다(4.2절 A).** 사용자가 1천만 행 결과의 앞부분만 보고 두면, 그 백엔드는 `active`로 남아 스냅샷과 잠금을 쥔다. 운영 DB에서는 VACUUM을 막을 수 있다. Phase 0 판정에는 영향이 없다. Phase 1에서 정한다(일정 행 수에서 멈추기, 포털 방식 등).
- **해석하지 않는 타입이 타입 이름으로만 보인다.** interval과 배열은 자주 쓰는 타입이라 #9에서 실제로 쓰면 불편할 수 있다. Phase 1에서 넓히고, 그전에 필요하면 작업지시자에게 묻는다.
- **바이너리 변환에서 경계값이 틀리기 쉽다.** `numeric`의 자리 맞춤, 기원전 날짜, `infinity`, 2000년 기준 변환에서 넘침이 생길 수 있다. 순수 함수 단위 테스트와 실제 서버 왕복 테스트로 같은 값을 두 번 확인한다.
- **`tokio-postgres`는 사실상 관리자 한 명이 관리한다.** 마지막 릴리스는 2026-06-12다. Driver trait 뒤에 있으므로 바꿔도 app은 바뀌지 않는다.
- **PostgreSQL 18의 새 프로토콜(3.2)은 더 긴 취소 키를 쓴다.** `tokio-postgres`는 3.0으로 연결하고 서버는 3.0을 계속 받는다. 컨테이너를 18로 띄워 확인한다.

## 6. 단계 개요

1. **core 계약**: 연결 설정과 비밀번호 가림, 에러 enum, Driver·Connection·결과 스트림·취소 핸들 trait, 열 없는 결과, `ColumnKind`. 단위 테스트. app 열 너비·정렬을 `ColumnKind`로 바꾼다. [아키텍처](../tech/architecture.md)와 지침 3절 예시 갱신.
2. **PostgreSQL 연결과 취소**: 연결, 실행, 기본 묶음 받기, 에러 변환, 취소 핸들. testcontainers 도입. 통합 테스트: 연결과 거절, 닿지 않는 주소, 두 가지 취소, 쉬는 연결 취소, 시간 초과 구분, 서버 에러, 열 없는 결과, 연결 끊김. 이 단계의 값 변환은 테스트에 필요한 타입(정수, 문자열, `void`)만 한다.
3. **값 변환**: 3.6절의 바이너리 → `Value` 순수 함수와 단위 테스트, 도메인·enum, 그 밖 타입의 표시, `ColumnKind` 매핑. 타입 왕복 통합 테스트.
4. **스트리밍 확인과 측정**: 10만 행, 스트리밍(서버 `active` 유지), 중간에 버린 결과 테스트. 취소 시간과 10만 행 수신 시간 반복 측정.
5. **문서와 마무리**: [기술 스택](../tech/tech_stack.md), [로드맵](../tech/roadmap.md) P0-3 행, 지침 5절·8절, 아키텍처 최종 반영. app 실행 파일 크기 전후, 새로 들어온 크레이트 목록 기록.

## 7. 성능 영향

| 지표 | 영향 | 측정 |
|---|---|---|
| 콜드 스타트 | 없다. 드라이버는 이번에 app에 들어가지 않는다. core에 더하는 trait은 app이 아직 부르지 않는다 | app 실행 파일 크기만 전후로 비교한다. 크게 달라지면 콜드 스타트를 다시 잰다 |
| 대기 메모리 | 없다(위와 같다) | 위와 같다 |
| 10만 행 스크롤 | 없다. 열 너비를 정하는 기준만 타입 이름에서 enum으로 바뀐다(열마다 한 번, 그릴 때가 아니라 열 정보를 만들 때) | 다시 재지 않는다 |
| 쿼리 취소 | 서버 쪽을 이번에 처음 잰다. 취소를 부른 뒤 `pg_stat_activity.state`가 바뀔 때까지의 시간(목표 1초 안, 로드맵 합격 기준) | 통합 테스트에서 반복해 최댓값과 중앙값을 기록한다. UI 반영(다음 프레임)은 #9에서 잰다 |
| 10만 행 수신 시간 | 참고값(목표 없음). 로컬 컨테이너라 네트워크 비용이 거의 없는 값이다 | release 빌드 테스트에서 반복 기록 |

- 드라이버가 app에 들어가는 #9에서 실행 파일 크기, 콜드 스타트, 대기 메모리를 다시 잰다. 그때 mimalloc도 다시 잰다(지침 9절: "할당 패턴이 크게 바뀌면 다시 잰다").
- 이번에는 새로 들어오는 크레이트 목록과 수를 기록해 #9 측정의 근거로 둔다.
