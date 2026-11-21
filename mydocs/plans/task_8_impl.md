# Task #8 구현계획서: Driver trait과 PostgreSQL 드라이버 (스트리밍, 쿼리 취소)

| 항목 | 값 |
|---|---|
| 이슈 | #8 |
| 브랜치 | `task/8-pg-driver-cancel` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_8.md](task_8.md) |
| 작성일 | 2026-11-21 |
| 승인 | 2026-11-21 (G2, 실행 방식: 이 세션에서 직접 실행. 작업지시자 지시 "쭉 진행"은 PR 생성까지라 남은 G3와 G4에서 멈추지 않고, G5 머지 앞에서 멈춘다) |

> **실행하는 에이전트에게:** superpowers:executing-plans로 단계별로 실행한다. 체크박스(`- [ ]`)로 진행을 표시한다. 작업지시자가 "쭉 진행"을 지시했고(2026-11-21), 그 범위가 "머지 PR 전까지"라고 밝혔다. 그래서 남은 G3와 G4(최종 보고서, push, PR 생성)에서 멈추지 않고 이어 가고, **G5 머지 승인에서만 멈춘다.** 작업 절차 1절은 이 지시를 G3에만 적용한다고 적었지만, 이번 작업은 작업지시자의 명시적 지시를 따른다. 단계 보고서와 최종 보고서의 `승인` 칸에 그 지시를 적는다. 범위나 규칙을 바꿔야 하거나 취소 판정을 통과하지 못하면 멈춘다.

**목표:** core에 Driver·Connection trait과 상황별 에러를 만들고, `tokio-postgres` 드라이버로 결과를 묶음 단위로 받고 실행 중인 쿼리를 서버에서 멈추는 것을 testcontainers 통합 테스트로 확인한다.

**구성**
- 1단계: core 계약(DB 없이 컴파일·단위 테스트)과 app 열 표시
- 2단계: 드라이버의 연결·실행·취소와 그 통합 테스트. 이 작업의 핵심 위험을 먼저 확인한다
- 3단계: 바이너리 값 변환(순수 함수)과 타입 왕복 테스트
- 4단계: 대용량 스트리밍 확인과 측정
- 5단계: 문서와 마무리 측정

**도구:** Rust 1.96(stable, MSVC), Docker 29(Linux 엔진), PowerShell 7, git, gh

## 공통 제약

- Rust stable, edition 2024. `gpui-kit = "=0.10.0"`을 올리지 않는다.
- **새 의존성** (워크스페이스 루트 `[workspace.dependencies]`에 등록하고 각 크레이트에서 `workspace = true`로 쓴다)

  | 크레이트 | 요구 버전 | 계획 시점 최신 | 쓰는 곳 |
  |---|---|---|---|
  | `async-trait` | `"0.1"` | 0.1.92 | core, 드라이버 |
  | `tokio-postgres` | `"0.7"`(기본 기능 `runtime`) | 0.7.18 | 드라이버 |
  | `tokio` | `"1"` | 1.54.1 | 드라이버(`rt`), 드라이버 dev(`macros`, `rt-multi-thread`, `time`) |
  | `futures-util` | `"0.3"` | 0.3.34 | 드라이버(`StreamExt`) |
  | `testcontainers-modules` | `"0.15"`, 기능 `postgres` | 0.15.0(testcontainers 0.27을 다시 내보냄) | 드라이버 dev |

  이 밖의 크레이트(`chrono`, `rust_decimal`, `uuid`, `serde_json`, TLS 크레이트, 로깅 크레이트)는 넣지 않는다. `tokio-postgres`의 `with-*` 기능도 켜지 않는다. app의 의존성은 바뀌지 않는다.
- **고정값**

  | 항목 | 값 |
  |---|---|
  | 드라이버 id | `"postgres"` |
  | 연결 시간 제한 | `CONNECT_TIMEOUT = Duration::from_secs(10)` |
  | 서버에 알리는 앱 이름 | `APPLICATION_NAME = "DA-DB"` (`pg_stat_activity.application_name`에서 보인다) |
  | 해석하지 않는 타입의 표시 | `Value::Other(format!("({type_name})"))`, 예: `(interval)`, `(_int4)` |
  | PostgreSQL 기준일 보정 | 일 수 `+ 10_957`, 마이크로초 `+ 946_684_800_000_000` (2000-01-01 → 1970-01-01) |
  | 테스트 이미지 | `postgres:18-alpine` (`Postgres::default().with_tag("18-alpine")`) |
  | 테스트 묶음 크기 | `CHUNK_ROWS = 1_000` |
  | 취소 판정 | 취소를 부른 뒤 `pg_stat_activity.state`가 `active`가 아니게 될 때까지 1초 미만. 10ms마다 확인 |
  | 취소 반복 | `CANCEL_REPEATS = 10` |
- lint: 워크스페이스 lint 그대로. 테스트 밖에서 `unwrap()` 금지. lint 예외는 `#[expect(lint, reason = "...")]`. 바이너리 변환의 정수 변환은 `from`/`try_from`/`from_be_bytes`로 하고 `as`로 자르지 않는다. core 공개 항목에는 문서 주석을 달고, `Result`를 돌려주는 공개 trait 메서드와 함수에는 `# Errors` 절을 쓴다(지침 8절).
- 비밀번호는 `Debug`, 에러 메시지, 테스트 출력에 나오지 않는다(CLAUDE.md 7절). 로그를 남기지 않는다(`println!`은 테스트 안에서만).
- **`cargo test --workspace`는 Docker가 켜져 있어야 통과한다.** 통합 테스트를 `#[ignore]`로 빼지 않는다. 측정만 하는 테스트 하나만 `#[ignore = "측정용"]`으로 둔다(4단계).
- 통합 테스트는 `#[tokio::test(flavor = "multi_thread")]`로 쓰고 테스트마다 컨테이너를 하나 띄운다(아래 "수행계획서와 달라지는 점").
- `tests/`의 도우미 함수에서는 `unwrap()` 대신 이유를 적은 `expect("...")`를 쓴다. `#[test]` 밖의 도우미에는 `allow-unwrap-in-tests`가 적용되지 않기 때문이다. 이 결정은 5단계에서 [Rust 코딩 지침](../manual/rust_style.md) 5절에 적는다.
- 단계마다 커밋 전에 `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`를 통과한다.
- 문서를 고친 단계는 [Task #1 구현계획서](task_1_impl.md#공통-확인-명령)의 C1~C4를 실행한다. C1의 템플릿 자리표시자 5건은 판정에서 뺀다(#5~#7과 같은 기준).
- 커밋 메시지: `Task #8: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 그 단계의 변경과 같은 커밋에 넣는다.
- 문서는 한국어, UTF-8(BOM 없음).

**수행계획서와 달라지는 점**
- 3.7절은 "컨테이너는 테스트 파일마다 하나 띄워 같이 쓴다"였다. 테스트마다 하나 띄우는 것으로 바꾼다. 여러 테스트가 같이 쓰려면 컨테이너를 `static`에 두어야 하는데, `static`은 프로세스가 끝나도 drop되지 않아 컨테이너가 지워지지 않고 남는다. 테스트는 병렬로 돌아서 전체 시간은 컨테이너 하나 띄우는 시간 정도가 된다. 2단계 보고서에 걸린 시간을 적는다.
- 3.2절 스케치의 `ResultStream + Send`는 `ResultStream: Send`(상위 trait)로 둔다. 하는 일은 같다.

## 검토 시 주의할 점

테스트로 직접 잡히지 않거나 수행계획서에 적지 않았지만 사용자가 겪기 쉬운 경우들이다. 각 항목에 확인하는 테스트를 붙였다.

1. **트랜잭션 안에서 취소한 경우.** 사용자가 `BEGIN` 뒤에 긴 쿼리를 취소하면 그 트랜잭션은 깨지고, 다음 쿼리는 `25P02`로 실패한다. 연결이 망가진 것이 아니라 서버 에러로 보여야 하고, `ROLLBACK`으로 다시 쓸 수 있어야 한다. → 2단계 `cancel_inside_transaction_aborts_it`
2. **열이 없거나 행이 없는 결과.** `SELECT FROM t`(열 0개, 행 있음)는 `Command`로, `SELECT 1 WHERE false`(열 있음, 행 0개)는 열 정보가 있는 빈 결과로 와야 한다. 둘 다 `ResultChunk` 에러를 내면 안 된다. → 2단계 `zero_column_select_is_a_command`, `empty_result_has_columns_and_no_chunks`
3. **`next_chunk`를 경계에서 부르는 경우.** `max_rows = 0`, 끝난 뒤 다시 부르기, 결과 중간에 에러가 난 뒤 다시 부르기. 멈추거나 패닉하지 않고 정해진 값을 돌려줘야 한다. → 2단계 `next_chunk_edge_cases`
4. **연결이 이미 없는데 취소하는 경우.** 사용자가 탭을 닫은 직후 취소 버튼을 누르는 경우다. 취소 요청이 멈추지 않고 끝나야 한다. → 2단계 `cancel_after_connection_dropped_returns`
5. **아주 큰 값.** 몇 MB짜리 `text`나 `bytea`가 잘리거나 깨지지 않아야 한다. 묶음은 행 수로만 자르므로 큰 값이 많으면 묶음 하나가 커진다. 이번에는 값이 온전한지만 보고, 바이트 기준 묶음은 남은 일로 적는다. → 4단계 `large_values_arrive_intact`

---

## 1단계: core 계약과 app 열 표시

**파일**
- 생성: `crates/core/src/connection.rs`, `crates/core/src/error.rs`, `crates/core/src/driver.rs`
- 수정: `crates/core/src/lib.rs`, `crates/core/src/result.rs`(`ColumnKind`, `ColumnInfo`), `crates/core/Cargo.toml`, 워크스페이스 `Cargo.toml`, `Cargo.lock`
- 수정: `crates/app/src/result_panel.rs`(열 너비·정렬), `crates/app/src/fake_result.rs`(열 정의)
- 수정: `mydocs/tech/architecture.md`, `mydocs/manual/rust_style.md`(3절 예시), `mydocs/README.md`(문서 목록 날짜)
- 생성: `mydocs/working/task_8_stage1.md`

**다른 단계와 주고받는 것** (만드는 것, 모두 `dadb_core`에서 다시 내보낸다)
- `connection.rs`
  - `#[derive(Clone)] pub struct Password(Box<str>)`: `Password::new(impl Into<Box<str>>) -> Self`, `expose(&self) -> &str`. `Debug`는 `Password(****)`만 쓴다.
  - `#[derive(Debug, Clone)] pub struct ConnectionConfig { pub host: String, pub port: u16, pub user: String, pub password: Password, pub database: String }`
- `error.rs`
  - `pub type BoxError = Box<dyn std::error::Error + Send + Sync + 'static>;`
  - `#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)] #[error("{message} (SQLSTATE {sqlstate})")] pub struct ServerError { pub sqlstate: Box<str>, pub message: Box<str>, pub detail: Option<Box<str>>, pub hint: Option<Box<str>>, pub position: Option<u32> }`. `position`은 SQL 안의 글자 위치(1부터, 바이트가 아니라 글자)다.
  - `pub enum ConnectError`
    - `#[error("서버에 연결하지 못했습니다")] Unreachable(#[source] BoxError)`
    - `#[error("서버가 연결을 거절했습니다: {0}")] Rejected(ServerError)`
  - `pub enum QueryError`
    - `#[error("쿼리가 취소되었습니다")] Cancelled`
    - `#[error(transparent)] Server(ServerError)`
    - `#[error("연결이 끊겼습니다")] ConnectionLost(#[source] BoxError)`
    - `#[error("드라이버가 예상하지 못한 응답입니다")] Unexpected(#[source] BoxError)`
  - `pub enum CancelError { #[error("취소 요청을 보내지 못했습니다")] Unreachable(#[source] BoxError) }`
  - 세 enum 모두 `#[derive(Debug, thiserror::Error)]`
- `driver.rs`: 수행계획서 3.2절 그대로. 모두 `#[async_trait::async_trait]`.
  - `pub trait Driver: Send + Sync { fn id(&self) -> &'static str; async fn connect(&self, config: &ConnectionConfig) -> Result<Box<dyn Connection>, ConnectError>; }`
  - `pub trait Connection: Send { fn cancel_handle(&self) -> Arc<dyn CancelHandle>; async fn execute(&mut self, sql: &str) -> Result<Execution<'_>, QueryError>; }`
  - `pub enum Execution<'c> { Rows(Box<dyn ResultStream + 'c>), Command { rows_affected: Option<u64> } }`. `Debug`는 직접 구현한다(`Rows`는 열 이름 목록, `Command`는 행 수). 테스트에서 `unwrap_err()`를 쓰기 위해서다.
  - `pub trait ResultStream: Send { fn columns(&self) -> &Arc<[ColumnInfo]>; async fn next_chunk(&mut self, max_rows: usize) -> Result<Option<ResultChunk>, QueryError>; }`
  - `pub trait CancelHandle: Send + Sync { async fn cancel(&self) -> Result<(), CancelError>; }`
  - 문서 주석에 적을 계약
    - `execute`: 문장 하나. 열이 없으면 끝까지 실행한 뒤 `Command`. 실행 중에는 `CancelHandle::cancel`로 멈춘다.
    - `next_chunk`: 최대 `max_rows`행(0이면 1로 본다). `max_rows`행이 모이거나 결과가 끝나면 돌려준다. 끝났으면 `Ok(None)`. 에러를 한 번 돌려준 뒤와 끝난 뒤에는 계속 `Ok(None)`.
    - `cancel`: 실행 중인 쿼리가 없으면 아무 일도 하지 않는다. 서버가 실제로 멈췄는지는 알려 주지 않는다. 멈춘 쿼리를 기다리던 호출이 `QueryError::Cancelled`를 돌려준다.
    - 드라이버 구현은 tokio 런타임 안에서 부를 수 있다(PostgreSQL 드라이버는 그래야 한다).
- `result.rs`
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum ColumnKind { Bool, Int, Float, Decimal, Text, Json, Bytes, Uuid, Date, Time, Timestamp, TimestampTz, Other }`: 그 열의 값이 주로 오는 `Value` 변형. NULL과 특수 값(예: `date`의 `infinity`는 `Other`)은 다른 변형으로 올 수 있다고 문서에 적는다.
  - `ColumnInfo`에 `pub kind: ColumnKind` 필드를 더하고 `ColumnInfo::new(name, db_type, kind: ColumnKind)`로 바꾼다.

- [ ] **0. 기준값**: 바꾸기 전 `cargo build --release -p dadb-app` 후 `(Get-Item target/release/dadb-app.exe).Length`를 단계 보고서에 적는다(5단계 비교용).
- [ ] **1. 실패하는 테스트 작성** (`connection.rs`, `error.rs`, `driver.rs`의 `#[cfg(test)] mod tests`)
  - `password_is_hidden_in_debug`: 비밀번호 `"s3cr3t-pw"`인 `ConnectionConfig`의 `format!("{config:?}")`에 `"s3cr3t-pw"`가 없고 `"localhost"`는 있다
  - `password_exposes_its_text`: `Password::new("s3cr3t-pw").expose() == "s3cr3t-pw"`
  - `server_error_displays_message_and_sqlstate`: `ServerError { sqlstate: "42601", message: "syntax error at or near \"SELEC\"", .. }.to_string() == "syntax error at or near \"SELEC\" (SQLSTATE 42601)"`
  - `rejected_connect_error_shows_server_message`: `ConnectError::Rejected(28P01 에러).to_string()`이 `"서버가 연결을 거절했습니다: "`로 시작하고 `"(SQLSTATE 28P01)"`로 끝난다
  - `query_server_error_is_transparent`: `QueryError::Server(e).to_string() == e.to_string()`
  - `trait_objects_are_send`: `fn assert_send<T: Send>() {}`, `fn assert_send_sync<T: Send + Sync>() {}`로 `Box<dyn Driver>`(Send+Sync), `Box<dyn Connection>`, `Execution<'static>`, `Arc<dyn CancelHandle>`(Send+Sync)를 확인한다. dyn 호환성과 Send를 컴파일러가 확인한다
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core` → 타입이 없어 컴파일 실패
- [ ] **3. 구현**: 위 인터페이스대로. `async-trait`, `thiserror`를 core `Cargo.toml`에 넣는다.
- [ ] **4. 기존 사용처 고치기**
  - `result.rs` 테스트의 `ColumnInfo::new` 호출에 `ColumnKind::Int`
  - `fake_result.rs`: `COLUMNS`를 `[(&str, &str, ColumnKind); 20]`로 바꾼다. `wait`(interval)는 `Other`, `payload`(jsonb)는 `Json`, 나머지는 타입대로
  - `result_panel.rs`: `column_width(kind: ColumnKind) -> f32`, `is_numeric(kind: ColumnKind) -> bool`

    | 종류 | 너비 |
    |---|---|
    | `Bool` | 90 |
    | `Int`, `Float`, `Decimal`, `Date`, `Time` | 130 |
    | `Timestamp`, `TimestampTz` | 240 |
    | `Uuid` | 300 |
    | `Text`, `Json`, `Bytes`, `Other` | 200 |

    오른쪽 정렬은 `Int`, `Float`, `Decimal`. `match`에 `_` 갈래를 쓰지 않는다(종류가 늘면 컴파일 에러가 나게). `int4`(예전 90)가 130이 되고 `interval`(예전 130)이 200이 되는 것은 단계 보고서에 적는다.
- [ ] **5. 테스트 통과 확인**: `cargo test --workspace` → 새 테스트와 기존 app 테스트(`cell_text_fits_column_width` 등, 글 열 너비 200 유지) 모두 통과
- [ ] **6. 문서**
  - `architecture.md`: "Driver trait 초안" 절을 "Driver trait" 절로 바꾼다. 확정한 trait, 취소 핸들을 따로 둔 이유와 결과 스트림이 연결을 빌리는 이유(수행계획서 3.2절 요약 링크), 에러 표(수행계획서 3.3절), `ConnectionConfig`와 비밀번호 가림. "결과 타입" 절에 `ColumnKind`를 더하고 "스트리밍 단위(`ResultStream`)는 P0-3(#8)에서 ... 정한다" 문장을 지운다.
  - `rust_style.md` 3절: `QueryError` 예시를 위 enum으로 바꾸고(`Syntax` → `Server(ServerError)`), app `match` 예시도 맞춘다. "Driver trait 초안은 모든 메서드가 `DriverError` 하나를 돌려준다 ... #8에서 나눈다" 문단을 "나눈 결과는 [아키텍처](../tech/architecture.md)에 있다"로 바꾼다.
  - 두 문서의 `last_verified`와 `mydocs/README.md` 문서 목록의 날짜를 맞춘다.
- [ ] **7. 공통 확인**: cargo 명령 세 가지, C1~C4
- [ ] **8. 단계 보고서**: `mydocs/working/task_8_stage1.md`(기준 실행 파일 크기, 열 너비 변화 포함)
- [ ] **9. 커밋**: `Task #8: 1단계 - core 계약과 app 열 종류`
- [ ] **10. G3**: "쭉 진행" 지시에 따라 멈추지 않고 2단계로 간다.

---

## 2단계: PostgreSQL 연결·실행·취소

**파일**
- 수정: `crates/drivers/postgres/Cargo.toml`, `crates/drivers/postgres/src/lib.rs`, 워크스페이스 `Cargo.toml`, `Cargo.lock`
- 생성: `crates/drivers/postgres/src/connection.rs`, `src/cancel.rs`, `src/error.rs`, `src/decode.rs`
- 생성: `crates/drivers/postgres/tests/common/mod.rs`, `tests/connect.rs`, `tests/cancel.rs`, `tests/query.rs`
- 생성: `mydocs/working/task_8_stage2.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 1단계의 trait, 에러, `ConnectionConfig`, `ColumnInfo`, `ColumnKind`, `ResultChunk`, `Value`
- 만드는 것
  - `lib.rs`: `#[derive(Debug, Default, Clone, Copy)] pub struct PostgresDriver;`, `impl Driver for PostgresDriver`. 상수 `CONNECT_TIMEOUT`, `APPLICATION_NAME`(공통 제약 값)
    - `connect`: `tokio_postgres::Config`에 설정 다섯 개와 두 상수를 넣고 `connect(NoTls)`. 연결 작업은 `tokio::spawn`으로 띄우고 결과는 버린다(로그 없음). 클라이언트와 `Arc<PgCancelHandle>`로 `PgConnection`을 만든다.
  - `cancel.rs`: `pub(crate) struct PgCancelHandle { token: tokio_postgres::CancelToken, requested: AtomicBool }`
    - `cancel`: `requested`를 `true`로 둔 뒤 `token.cancel_query(NoTls)`. 실패하면 `CancelError::Unreachable`
    - `pub(crate) fn reset(&self)`, `pub(crate) fn was_requested(&self) -> bool`
  - `connection.rs`
    - `pub(crate) struct PgConnection { client: tokio_postgres::Client, cancel: Arc<PgCancelHandle> }`, `impl Connection`
    - `execute`: `cancel.reset()` → `client.prepare(sql)` → 열마다 `decoder_for(type)`로 `Decoder`와 `ColumnInfo`(이름, `type.name()`, `decoder.kind()`)를 만든다 → `client.query_raw(&statement, std::iter::empty::<&(dyn ToSql + Sync)>())`
      - 열이 없으면 스트림을 끝까지 읽고 `Command { rows_affected: stream.rows_affected() }`
      - 열이 있으면 `Rows(Box::new(PgResultStream { .. }))`
    - `pub(crate) struct PgResultStream<'c> { rows: Pin<Box<RowStream>>, columns: Arc<[ColumnInfo]>, decoders: Box<[Decoder]>, cancel: Arc<PgCancelHandle>, state: StreamState, _connection: PhantomData<&'c mut ()> }`, `enum StreamState { Open, Finished }`
    - `next_chunk`: `Finished`면 `Ok(None)`. 아니면 `Vec::with_capacity(max_rows.max(1) * width)`에 행을 모은다. 행마다 열마다 `row.try_get::<_, RawValue>(i)`로 바이트를 꺼내 `decode`한다. 끝나면 `Finished`로 바꾸고, 모은 행이 없으면 `Ok(None)`. 묶음을 다 채우지 못했으면 `shrink_to_fit()` 뒤 `ResultChunk::new`. 에러는 그때까지 모은 행을 버리고 바로 돌려주고 `Finished`로 바꾼다.
    - `struct RawValue<'a>(Option<&'a [u8]>)`: 모든 타입을 받는 `FromSql`(`accepts`는 항상 `true`, `from_sql_null`은 `None`)
  - `error.rs`
    - `pub(crate) fn server_error(db: &tokio_postgres::error::DbError) -> ServerError`: `ErrorPosition::Original(n)`만 `position`에 넣는다(내부 쿼리 위치는 `None`)
    - `pub(crate) fn connect_error(err: tokio_postgres::Error) -> ConnectError`: DB 에러면 `Rejected`, 아니면 `Unreachable`
    - `pub(crate) fn query_error(err: tokio_postgres::Error, cancel_requested: bool) -> QueryError`. 판정 순서
      1. DB 에러이고 SQLSTATE가 `57014`이며 `cancel_requested`면 `Cancelled`
      2. DB 에러이고 SQLSTATE가 `08`로 시작하거나 `57P01`·`57P02`·`57P03`이면 `ConnectionLost`
      3. 그 밖의 DB 에러는 `Server`
      4. `err.is_closed()`이거나 원인 사슬에 `std::io::Error`가 있으면 `ConnectionLost`
      5. 나머지는 `Unexpected`
    - `pub(crate) fn cancel_error(err: tokio_postgres::Error) -> CancelError`
  - `decode.rs` (3단계가 채운다)
    - `pub(crate) enum Decoder { Bool, Int2, Int4, Int8, Oid, Float4, Float8, Numeric, Text, Json, Jsonb, Bytea, Uuid, Date, Time, Timestamp, TimestampTz, Void, Unsupported(Box<str>) }`. `Unsupported`는 `"(타입이름)"` 문자열을 미리 만들어 둔다.
    - `pub(crate) fn decoder_for(ty: &Type) -> Decoder`
    - `impl Decoder { pub(crate) fn kind(&self) -> ColumnKind; pub(crate) fn decode(&self, raw: Option<&[u8]>) -> Result<Value, DecodeError> }`. `None`이면 어느 디코더든 `Value::Null`
    - `#[derive(Debug, thiserror::Error)] pub(crate) enum DecodeError { BadLength { type_name: &'static str, len: usize }, InvalidUtf8, UnknownJsonbVersion(u8), BadNumeric, OutOfRange(&'static str) }`. `query_error`를 거치지 않고 `QueryError::Unexpected`로 감싼다.
    - 이 단계에서 구현하는 것: `Bool`, `Int2`, `Int4`, `Int8`, `Oid`, `Text`(`text`, `varchar`, `bpchar`, `name`), `Void`(빈 `Text`), `Unsupported`. 나머지 변형은 `decoder_for`가 아직 고르지 않고 `Unsupported`로 보낸다.
  - `tests/common/mod.rs` (`#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]`로 `mod common;`)
    - `pub const CHUNK_ROWS: usize = 1_000;`
    - `pub async fn start_postgres() -> (ContainerAsync<Postgres>, ConnectionConfig)`: `postgres:18-alpine`. 시작에 실패하면 `expect("Docker가 켜져 있어야 한다: Docker Desktop을 켜고 다시 실행한다")`
    - `pub async fn connect(config: &ConnectionConfig) -> Box<dyn Connection>`
    - `pub async fn observer(config: &ConnectionConfig) -> tokio_postgres::Client`: 관찰용 연결
    - `pub async fn backend_pid(conn: &mut dyn Connection) -> i64`: `SELECT pg_backend_pid()`
    - `pub struct Activity { pub state: Option<String>, pub wait_event: Option<String> }`
    - `pub async fn backend_activity(observer: &tokio_postgres::Client, pid: i64) -> Option<Activity>`: `pg_stat_activity`의 그 pid 행. 없으면 `None`
    - `pub async fn wait_until(observer: &tokio_postgres::Client, pid: i64, done: impl Fn(Option<&Activity>) -> bool, limit: Duration) -> Option<Duration>`: 10ms마다 확인. 걸린 시간을 돌려주고, `limit`을 넘으면 `None`
    - `pub async fn all_rows(conn: &mut dyn Connection, sql: &str) -> Vec<Vec<Value>>`, `pub async fn command(conn: &mut dyn Connection, sql: &str) -> Option<u64>`
    - `pub async fn cancel_during<F: Future>(work: F, cancel: &dyn CancelHandle, observer: &tokio_postgres::Client, pid: i64) -> (F::Output, Duration)`: `work`와 취소하는 future를 `tokio::join!`으로 함께 돌린다. 결과 스트림이 연결을 빌리므로 `tokio::spawn`이 아니라 같은 작업 안에서 돌린다. 취소하는 future의 순서
      1. `wait_event == "PgSleep"`이 될 때까지 기다린다(5초 넘으면 패닉). `state == "active"`만 보면 prepare 중에 취소를 보낼 수 있다. prepare와 실행 사이에 백엔드가 잠깐 쉬므로 그 취소는 무시된다.
      2. 시각을 잡고 `cancel.cancel()`
      3. `state`가 `"active"`가 아니게 될 때까지 기다린다(5초 넘으면 패닉). 2번부터 걸린 시간을 돌려준다.

- [ ] **1. 실패하는 테스트 작성**
  - `tests/connect.rs`
    - `connects_and_runs_a_query`: `PostgresDriver.id() == "postgres"`. `SELECT 1::int4` → `[[Int(1)]]`
    - `wrong_password_is_rejected_without_leaking_it`: 비밀번호 `"wrong-pw-7f3a"` → `Err(ConnectError::Rejected(e))`, `e.sqlstate == "28P01"`. 에러의 `to_string()`과 `format!("{err:?}")`에 `"wrong-pw-7f3a"`가 없다
    - `missing_database_is_rejected`: DB 이름 `"no_such_db"` → `Rejected`, `sqlstate == "3D000"`
    - `closed_port_is_unreachable`: `TcpListener::bind("127.0.0.1:0")`으로 포트를 얻고 닫은 뒤 연결 → `Err(ConnectError::Unreachable(_))`, 걸린 시간 `< CONNECT_TIMEOUT`
  - `tests/cancel.rs`
    - `cancel_stops_running_query_and_keeps_connection`: `CANCEL_REPEATS`번 반복. 매번 `SELECT pg_sleep(60)` → `Rows`. `cancel_during(stream.next_chunk(CHUNK_ROWS), ..)` → `Err(QueryError::Cancelled)`, 걸린 시간 `< 1s`. 반복이 끝나면 `backend_pid`가 처음과 같다. 걸린 시간의 최댓값과 중앙값을 `println!`으로 낸다
    - `cancel_stops_running_command`: `cancel_during(conn.execute("DO $$ BEGIN PERFORM pg_sleep(60); END $$"), ..)` → `Err(Cancelled)`, `< 1s`, pid 유지
    - `cancel_on_idle_connection_is_harmless`: 아무것도 실행하지 않을 때 `cancel()` → `Ok(())`. 200ms 기다린 뒤 `SELECT 1::int4` → `[[Int(1)]]`. 기다리는 이유: 늦게 도착한 취소가 다음 쿼리를 멈추는 경합(수행계획서 5절)은 이 테스트가 확인하는 것이 아니다
    - `statement_timeout_is_not_reported_as_cancel`: `SET statement_timeout = '100ms'` → `Command`. `SELECT pg_sleep(5)`의 `next_chunk` → `Err(QueryError::Server(e))`, `e.sqlstate == "57014"`
    - `cancel_inside_transaction_aborts_it`(검토 1): `BEGIN` → `Command`. `pg_sleep(60)` 취소 → `Cancelled`. `SELECT 1::int4` → `Err(Server(e))`, `e.sqlstate == "25P02"`. `ROLLBACK` → `Command`. `SELECT 1::int4` → `[[Int(1)]]`
    - `cancel_after_connection_dropped_returns`(검토 4): 취소 핸들을 받고 연결을 drop. `tokio::time::timeout(5s, handle.cancel())`가 시간 안에 끝난다(`Ok`든 `Err(CancelError::Unreachable)`든 된다)
  - `tests/query.rs`
    - `syntax_error_reports_sqlstate_and_position`: `SELEC 1` → `Err(Server(e))`, `sqlstate == "42601"`, `position == Some(1)`
    - `multiple_statements_are_a_server_error`: `SELECT 1; SELECT 2` → `Err(Server(e))`, `sqlstate == "42601"`
    - `commands_report_rows_affected`: `CREATE TEMP TABLE t (x int4)` → `Some(0)`, `INSERT INTO t SELECT generate_series(1, 3)` → `Some(3)`, `UPDATE t SET x = x + 1 WHERE x > 1` → `Some(2)`
    - `zero_column_select_is_a_command`(검토 2): `SELECT FROM generate_series(1, 3)` → `Command { rows_affected: Some(3) }`
    - `empty_result_has_columns_and_no_chunks`(검토 2): `SELECT 1::int4 AS a WHERE false` → `Rows`, 열 하나(`a`, `int4`, `Int`), 첫 `next_chunk` → `Ok(None)`
    - `next_chunk_edge_cases`(검토 3)
      - `SELECT generate_series(1, 3)::int4`에서 `next_chunk(0)` → 1행
      - 남은 행을 다 받은 뒤 `next_chunk` 두 번 → 둘 다 `Ok(None)`
      - `SELECT 1 / (g - 2) FROM generate_series(1, 3) g` → `next_chunk(CHUNK_ROWS)`가 `Err(Server(e))`(`sqlstate == "22012"`), 다시 부르면 `Ok(None)`
    - `columns_report_name_type_and_kind`: `SELECT 1::int8 AS a, 'x'::text AS b, '1 day'::interval AS c` → 열 `("a", "int8", Int)`, `("b", "text", Text)`, `("c", "interval", Other)`, 값 `[Int(1), Text("x"), Other("(interval)")]`
    - `connection_loss_is_reported`: 관찰용 연결에서 `SELECT pg_terminate_backend($pid)`. `wait_until(.., |a| a.is_none(), 5s)`로 그 pid가 사라진 것을 본 뒤 `execute("SELECT 1")` → `Err(QueryError::ConnectionLost(_))`
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-postgres` → 드라이버 타입이 없어 컴파일 실패
- [ ] **3. 구현**: 위 인터페이스대로. 드라이버 `Cargo.toml`: `dadb-core`(path), `async-trait`, `thiserror`, `tokio-postgres`, `tokio`(`rt`), `futures-util`. dev: `tokio`(`macros`, `rt-multi-thread`, `time`), `testcontainers-modules`(`postgres`).
- [ ] **4. 테스트 통과 확인**: Docker를 켠 상태에서 `cargo test -p dadb-driver-postgres` → 모두 통과. 처음 이미지를 받는 시간은 빼고, 통합 테스트 전체 시간을 단계 보고서에 적는다. testcontainers가 Docker에 닿지 못하면(수행계획서 5절) `DOCKER_HOST`로 해결하고, 원인과 해결을 `mydocs/troubleshootings/`에 남긴다(front matter, 문서 목록 등록)
- [ ] **5. 공통 확인**: cargo 명령 세 가지
- [ ] **6. 단계 보고서**: `mydocs/working/task_8_stage2.md`. 취소 시간(10회 최댓값·중앙값, debug 빌드), 테스트 시간, `query_typed_raw`를 쓰지 않은 것 확인
- [ ] **7. 커밋**: `Task #8: 2단계 - PostgreSQL 연결, 실행, 취소`
- [ ] **8. G3**: 멈추지 않고 3단계로 간다. 다만 취소 판정(1초)을 통과하지 못하면 멈추고 보고한다(로드맵 "통과하지 못했을 때").

---

## 3단계: 바이너리 값 변환

**파일**
- 수정: `crates/drivers/postgres/src/decode.rs`
- 생성: `crates/drivers/postgres/tests/types.rs`
- 수정: `mydocs/tech/architecture.md`(`Value::Other` 정의, 드라이버의 타입 대응 표)
- 생성: `mydocs/working/task_8_stage3.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 2단계의 `Decoder`, `decoder_for`, `Decoder::decode`, `Decoder::kind`, `DecodeError`. 시그니처는 바꾸지 않는다.
- `decoder_for`가 고르는 것 (수행계획서 3.6절 표)

  | PostgreSQL 타입 | `Decoder` | `kind()` |
  |---|---|---|
  | `bool` | `Bool` | `Bool` |
  | `int2`, `int4`, `int8`, `oid` | `Int2`, `Int4`, `Int8`, `Oid` | `Int` |
  | `float4`, `float8` | `Float4`, `Float8` | `Float` |
  | `numeric` | `Numeric` | `Decimal` |
  | `text`, `varchar`, `bpchar`, `name`, `"char"`, `xml`, `unknown`, 이름이 `citext`인 타입, enum(`Kind::Enum`) | `Text` | `Text` |
  | `json` / `jsonb` | `Json` / `Jsonb` | `Json` |
  | `bytea` | `Bytea` | `Bytes` |
  | `uuid` | `Uuid` | `Uuid` |
  | `date`, `time`, `timestamp`, `timestamptz` | 같은 이름 | 같은 이름 |
  | `void` | `Void` | `Text` |
  | 도메인(`Kind::Domain(base)`) | `decoder_for(base)` | 바탕 타입 |
  | 그 밖 | `Unsupported("(이름)")` | `Other` |

- 변환 규칙
  - 정수·실수는 빅엔디언. 길이가 다르면 `BadLength`
  - `Float4`: `f32`를 `{}`로 할당 없이 스택 버퍼(예: `[u8; 32]`에 `fmt::Write`)에 쓰고 `f64`로 파싱한다. `0.1f32`가 `Float(0.1)`이 되게 하기 위해서다. `NaN`, `±inf`는 그대로 넓힌다
  - `Numeric`: 머리(`ndigits: i16`, `weight: i16`, `sign: u16`, `dscale: u16`) 뒤에 10000진수 자리 `ndigits`개. 값은 `Σ digit[i] × 10000^(weight − i)`. 소수점 아래는 정확히 `dscale`자리로 쓴다(PostgreSQL 출력과 같다). `sign`이 `0x0000` 양수, `0x4000` 음수, `0xC000` `NaN`, `0xD000` `Infinity`, `0xF000` `-Infinity`. 그 밖의 값이나 길이가 맞지 않으면 `BadNumeric`
  - `Text`, `Json`: UTF-8 검사 후 `Box<str>`. 실패하면 `InvalidUtf8`. 연결의 `client_encoding`은 `tokio-postgres`가 UTF8로 둔다
  - `Jsonb`: 첫 바이트가 1이 아니면 `UnknownJsonbVersion`. 나머지는 `Json`과 같다
  - `Date`: `i32::MAX`는 `Other("infinity")`, `i32::MIN`은 `Other("-infinity")`, 나머지는 `Date::from_days(d.checked_add(10_957)?)`
  - `Timestamp`, `TimestampTz`: `i64::MAX`/`i64::MIN`은 `Other("infinity")`/`Other("-infinity")`, 나머지는 `checked_add(946_684_800_000_000)`
  - `Time`: 8바이트 `i64` → `Time::from_micros`
  - 위 세 가지에서 더하기가 넘치거나 `Time` 범위(`0..=86_400_000_000`) 밖이면 `OutOfRange`. 서버가 주지 않는 값이라 에러로 둔다
  - `Uuid`: 16바이트. `Bytea`: 그대로 `Box<[u8]>`
  - `Unsupported`: 미리 만든 문자열을 복사해 `Other`

- [ ] **1. 실패하는 단위 테스트 작성** (`decode.rs`)
  - `numeric_binary_becomes_decimal_text`: 머리와 자리를 직접 만든 바이트로
    - `ndigits 0, weight 0, sign 0, dscale 0` → `Decimal("0")`
    - `ndigits 0, dscale 2` → `"0.00"`
    - `[1, 2345, 6789]`, `weight 1`, `dscale 4` → `"12345.6789"`
    - `[10]`, `weight -1`, `sign 0x4000`, `dscale 3` → `"-0.001"`
    - `[1]`, `weight 5`, `dscale 0` → `"1"` 뒤에 0이 20개
    - `[1]`, `weight -1`, `dscale 4` → `"0.0001"`
  - `numeric_special_values`: `sign 0xC000` → `"NaN"`, `0xD000` → `"Infinity"`, `0xF000` → `"-Infinity"`, `0x1234` → `Err(BadNumeric)`
  - `date_shifts_epoch_and_keeps_infinity`: `0` → `Date::from_ymd(2000, 1, 1)`, `-10_957` → `Date::from_days(0)`, `i32::MAX` → `Other("infinity")`, `i32::MIN` → `Other("-infinity")`
  - `timestamp_shifts_epoch_and_keeps_infinity`: `0` → `Timestamp::from_micros(946_684_800_000_000)`, `i64::MAX` → `Other("infinity")`. `TimestampTz`도 같다
  - `float4_keeps_shortest_decimal`: `0.1f32.to_be_bytes()` → `Float(0.1)`, `f32::NAN` → `Float`이고 `is_nan()`
  - `jsonb_drops_version_byte`: `[1, b'{', b'}']` → `Json("{}")`, `[2, b'{', b'}']` → `Err(UnknownJsonbVersion(2))`
  - `uuid_and_bytea_are_copied`: 16바이트 → `Uuid`, 빈 `bytea` → `Bytes([])`
  - `domain_and_enum_use_their_base`: `Type::new("posint", 99_999, Kind::Domain(Type::INT4), "public")` → `kind() == Int`, `Int(5)`. `Kind::Enum` → `kind() == Text`, 라벨 바이트 → `Text`
  - `unknown_type_shows_its_name`: `Type::INTERVAL` → `kind() == Other`, 아무 바이트 → `Other("(interval)")`
  - `null_is_null_for_every_decoder`: 모든 `Decoder` 변형에서 `decode(None) == Ok(Null)`
  - `wrong_length_and_bad_text_are_errors`: `Int4`에 3바이트 → `Err(BadLength { .. })`, `Text`에 `[0xff]` → `Err(InvalidUtf8)`
- [ ] **2. 실패하는 통합 테스트 작성** (`tests/types.rs`). 연결 직후 `SET TimeZone = 'UTC'`
  - `values_display_like_postgres_text`: 식마다 `SELECT {식} AS v, ({식})::text AS t`를 실행해 `v.display_text(200) == t`. 식 목록
    - `true`, `false`, `(-32768)::int2`, `2147483647::int4`, `(-9223372036854775808)::int8`, `4294967295::oid`
    - `0.1::float4`, `1.5::float8`, `'NaN'::float8`, `'-Infinity'::float8`
    - `numeric` `'0'`, `'0.00'`, `'-0.001'`, `'12345.6789'`, `'100000000000000000000'`, `'0.0001'`, `'-123456789.123456789'`, `'1e-20'`, `'NaN'`, `'Infinity'`, `'-Infinity'`
    - `'안녕'::text`, `''::text`, `'abc'::varchar(5)`, `'name'::name`
    - `'\x01ab'::bytea`, `''::bytea`, `'00010203-0405-0607-0809-0a0b0c0d0e0f'::uuid`
    - `'{"a": 1}'::json`, `'{"b":[1,2]}'::jsonb`
    - `date` `'2026-11-21'`, `'1970-01-01'`, `'1999-12-31'`, `'0044-03-15 BC'`, `'infinity'`, `'-infinity'`
    - `time` `'00:00:00'`, `'13:45:30.12'`, `'24:00:00'`
    - `timestamp` `'2026-11-21 02:02:53.123456'`, `'1969-12-31 23:59:59.5'`, `'0044-03-15 12:00:00 BC'`, `'infinity'`
    - `'2026-11-21 02:02:53.123456+00'::timestamptz`
    - `pg_sleep(0)`(void → 빈 문자열)
  - `values_without_text_equality_decode_as_expected`
    - `'ab'::char(4)` → `Text("ab  ")`(`::text` 변환은 뒤 공백을 지우므로 위 목록에서 뺐다)
    - `CREATE TYPE mood AS ENUM ('happy')`, `'happy'::mood` → `Text("happy")`, 열 `kind == Text`
    - `CREATE DOMAIN posint AS int4 CHECK (VALUE > 0)`, `5::posint` → `Int(5)`, 열 `kind == Int`, `db_type == "posint"`
    - `'1 day'::interval` → `Other("(interval)")`, `ARRAY[1, 2]` → `Other("(_int4)")`, `'12:00+09'::timetz` → `Other("(timetz)")`, `'127.0.0.1'::inet` → `Other("(inet)")`
    - `NULL::int4`, `NULL::text` → `Null`
- [ ] **3. 테스트 실패 확인**: `cargo test -p dadb-driver-postgres` → 새 테스트 실패(아직 `Unsupported`로 감)
- [ ] **4. 구현**: 위 표와 규칙대로 `decoder_for`와 `Decoder::decode`
- [ ] **5. 테스트 통과 확인**: `cargo test -p dadb-driver-postgres` → 모두 통과
- [ ] **6. 문서**: `architecture.md` 결과 타입 절의 `Other` 설명을 "드라이버가 만든 표시 문자열. PostgreSQL 드라이버는 해석하지 않는 타입을 `(interval)`처럼 타입 이름으로 넣는다"로 고치고, PostgreSQL 타입 → `Value` 대응 표를 더한다(위 표에서 `Decoder` 열을 뺀 것). `last_verified`와 문서 목록 날짜
- [ ] **7. 공통 확인**: cargo 명령 세 가지, C1~C4
- [ ] **8. 단계 보고서**: `mydocs/working/task_8_stage3.md`
- [ ] **9. 커밋**: `Task #8: 3단계 - 바이너리 값 변환`
- [ ] **10. G3**: 멈추지 않고 4단계로 간다.

---

## 4단계: 스트리밍 확인과 측정

**파일**
- 생성: `crates/drivers/postgres/tests/streaming.rs`
- 생성: `mydocs/working/task_8_stage4.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 2단계의 `tests/common` 도우미, 3단계의 값 변환, core의 `ResultRows`
- 만드는 것(`streaming.rs` 안): 10만 행 쿼리 `HUNDRED_K_SQL`과 그 기대값 `fn expected_row(g: i64) -> Vec<Value>`

**10만 행 쿼리** (`FROM generate_series(1, 100000) AS g`, 20열)

| # | 식 | 기대 `Value` |
|---|---|---|
| 0 | `g::int8` | `Int(g)` |
| 1 | `g::int4` | `Int(g)` |
| 2 | `(g % 32767)::int2` | `Int(g % 32767)` |
| 3 | `g % 2 = 0` | `Bool(g % 2 == 0)` |
| 4 | `g * 0.5::float8` | `Float(g × 0.5)` |
| 5 | `g::float4 / 4` | `Float(g / 4)` |
| 6 | `g::numeric * 0.01` | `Decimal`: `g / 100`을 소수 둘째 자리까지(예: g=1 → `"0.01"`, g=12345 → `"123.45"`) |
| 7 | `'row ' \|\| g` | `Text("row {g}")` |
| 8 | `repeat('가', (g % 5)::int4)` | `Text`: `'가'`가 `g % 5`개(0개면 빈 문자열) |
| 9 | `NULLIF(g % 3, 0)::int4` | `g % 3 == 0`이면 `Null`, 아니면 `Int(g % 3)` |
| 10 | `DATE '2000-01-01' + (g % 10000)::int4` | `Date::from_days(10_957 + g % 10000)` |
| 11 | `TIME '00:00' + (g % 86400) * INTERVAL '1 second'` | `Time::from_micros((g % 86400) × 1_000_000)` |
| 12 | `TIMESTAMP '2020-01-01' + g * INTERVAL '1 minute'` | `Timestamp::from_micros(1_577_836_800_000_000 + g × 60_000_000)` |
| 13 | `TIMESTAMPTZ '2020-01-01 00:00:00+00' + g * INTERVAL '1 second'` | `TimestampTz::from_micros(1_577_836_800_000_000 + g × 1_000_000)` |
| 14 | `md5(g::text)::uuid` | `Uuid`(변형만 확인) |
| 15 | `json_build_object('g', g)` | `Json("{\"g\" : {g}}")` |
| 16 | `jsonb_build_object('g', g)` | `Json("{\"g\": {g}}")` |
| 17 | `int4send(g::int4)` | `Bytes(g의 빅엔디언 4바이트)` |
| 18 | `g * INTERVAL '1 second'` | `Other("(interval)")` |
| 19 | `ARRAY[g, g + 1]` | `Other("(_int4)")` |

`g`는 `int4`다. 6열 `Decimal`의 기대 문자열은 `format!("{}.{:02}", g / 100, g % 100)`이다.

- [ ] **1. 실패하는 테스트 작성** (`tests/streaming.rs`)
  - `hundred_thousand_rows_arrive_in_chunks`: `HUNDRED_K_SQL`을 `next_chunk(CHUNK_ROWS)`로 끝까지 받아 `ResultRows`에 붙인다. 묶음 100개, 모두 1,000행·20열, 총 100,000행. `g ∈ {1, 1000, 1001, 50_000, 100_000}` 행의 20열이 `expected_row(g)`와 같다(14열은 `Uuid` 변형만)
  - `large_result_is_not_read_ahead`: `SELECT g, repeat('x', 100) FROM (SELECT generate_series(1, 10000000) AS g) s`(FROM 절 집합 함수는 먼저 다 만들어 두므로 목록 안에 둔다). 첫 `next_chunk(CHUNK_ROWS)` → 1,000행. 그때 `backend_activity`의 `state`가 `"active"`다(서버가 남은 행을 보내려고 기다리는 중). 취소한 뒤 `next_chunk`를 `Err(Cancelled)`가 나올 때까지 부른다(최대 100,000번). 받은 행 수가 10,000,000보다 작다. 그 뒤 `SELECT 1::int4` → `[[Int(1)]]`
  - `dropped_stream_leaves_connection_usable`: `HUNDRED_K_SQL`에서 한 묶음만 받고 스트림을 drop. `timeout(30s, SELECT 1::int4)` → `[[Int(1)]]`
  - `large_values_arrive_intact`(검토 5): `SELECT repeat('가', 1000000) FROM generate_series(1, 5)` → 5행, 각 `Text`의 `chars().count() == 1_000_000`. `SELECT decode(repeat('ab', 2000000), 'hex')` → `Bytes` 길이 2,000,000, 모든 바이트 `0xab`
  - `measure_receive_time`(`#[ignore = "측정용. release 빌드에서 --ignored로 돌린다"]`): `HUNDRED_K_SQL` 수신을 5번 재서 각 ms를 `println!`
- [ ] **2. 테스트 실패 또는 통과 확인**: `cargo test -p dadb-driver-postgres --test streaming`. 2·3단계에서 이미 구현했으므로 통과할 수 있다. 통과하면 테스트가 실제로 검증하는지 한 번 확인한다. 예를 들어 `next_chunk`가 `max_rows`를 무시하게 잠시 바꾸면 `hundred_thousand_rows_arrive_in_chunks`가 실패해야 한다. 확인한 뒤 되돌리고 보고서에 적는다
- [ ] **3. 고칠 것이 있으면 구현**: 실패한 테스트가 가리키는 곳만 고친다
- [ ] **4. 측정** (release)
  - 취소: `cargo test --release -p dadb-driver-postgres --test cancel -- --nocapture` → 10회 최댓값·중앙값
  - 수신: `cargo test --release -p dadb-driver-postgres --test streaming measure_receive_time -- --ignored --nocapture` → 5회 값과 중앙값
- [ ] **5. 공통 확인**: cargo 명령 세 가지
- [ ] **6. 단계 보고서**: `mydocs/working/task_8_stage4.md`. 측정 표, 스트리밍 확인 결과, 큰 값 묶음(검토 5)을 남은 일로
- [ ] **7. 커밋**: `Task #8: 4단계 - 스트리밍 확인과 측정`
- [ ] **8. G3**: 멈추지 않고 5단계로 간다.

---

## 5단계: 문서와 마무리

**파일**
- 수정: `mydocs/tech/tech_stack.md`, `mydocs/tech/roadmap.md`, `mydocs/tech/architecture.md`, `mydocs/manual/rust_style.md`, `CLAUDE.md`(9절), `mydocs/README.md`
- 생성: `mydocs/working/task_8_stage5.md`

- [ ] **1. 기술 스택**: PostgreSQL을 따로 한 행으로 뺀다. `tokio-postgres`, 고른 이유 한 줄(서버 측 취소 요청, 받는 만큼 읽기), [Task #8 수행계획서](../plans/task_8.md) 3.1절 링크. MySQL/MariaDB·SQLite 행은 "`sqlx` 후보, Phase 1에서 관리 상태와 서버 측 취소를 확인한다"로 고친다. 통합 테스트 행(`testcontainers-modules`, Docker 필요)을 더한다.
- [ ] **2. 로드맵**: P0-3 행의 "`sqlx`로 서버 측 취소가 안 되면 ... 바꾼다"를 결과("`sqlx`에 서버 측 취소 요청이 없어 `tokio-postgres`로 바꿨다")로 고친다.
- [ ] **3. 아키텍처**: 1·3단계 반영분을 다시 읽고 실제 코드와 맞춘다. 다 받지 않은 결과를 버렸을 때의 동작(수행계획서 3.5절)과 취소 경합(5절)을 한 줄씩 적는다.
- [ ] **4. Rust 코딩 지침**
  - 5절: `tests/` 도우미의 `expect` 규칙, 통합 테스트는 Docker가 필요하고 `#[ignore]`로 빼지 않는다는 것, 측정용 테스트만 `#[ignore = "측정용"]`
  - 8절: 드라이버 크레이트에서 `must_use_candidate`가 걸린 수와 처리(#7에서 넘어온 "드라이버 크레이트(#8)에서 다시 본다")
- [ ] **5. CLAUDE.md 9절**: `cargo test --workspace` 줄에 `# 드라이버 통합 테스트는 Docker가 켜져 있어야 한다`를 붙인다.
- [ ] **6. 측정**: `cargo build --release -p dadb-app` 후 실행 파일 크기를 1단계 기준값과 비교한다. `git diff main -- Cargo.lock`에서 새로 생긴 패키지 이름과 수를 센다(드라이버가 들여온 것과 dev 전용을 나눠서).
- [ ] **7. 공통 확인**: cargo 명령 세 가지, C1~C4. 고친 문서의 `last_verified`와 문서 목록 날짜
- [ ] **8. 단계 보고서**: `mydocs/working/task_8_stage5.md`
- [ ] **9. 커밋**: `Task #8: 5단계 - 문서와 마무리`
- [ ] **10. G3**: 멈추지 않고 마무리로 간다.

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 새 검토자(가장 좋은 모델)가 브랜치 전체를 본다(#6, #7과 같은 방식). 중요 이상은 고치고, 사소한 것은 최종 보고서 남은 일에 적는다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_8_report.md`
  - 판정: 취소(1초 기준, release 최댓값), 스트리밍 확인, 10만 행 수신
  - 크레이트 교체 근거, 계획 대비 변경, 최종 검토 결과
  - 남은 일: #9로 넘길 것(런타임 연결, 드라이버 등록, 버린 결과의 자동 취소, 받아 둔 행 먼저 돌려주기, TLS 필요 여부), Phase 1로 넘길 것(해석하지 않는 타입, 바이트 기준 묶음, 오래 열린 결과 정책, 여러 문장, 왕복 줄이기)
- [ ] **3. 커밋**: `Task #8: 최종 보고서`
- [ ] **4. G4**: "쭉 진행" 지시(PR 생성까지)에 따라 멈추지 않는다. 보고서 `승인` 칸에 그 지시를 적는다.
- [ ] **5. push와 PR 생성**: `git push -u origin task/8-pg-driver-cancel`, `gh pr create --base main --title "Task #8: Driver trait과 PostgreSQL 드라이버 (스트리밍, 쿼리 취소)" --body-file <파일>`. PR 템플릿을 따르고 측정값을 넣고 `closes #8`로 끝낸다.
- [ ] **6. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **7. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`. `gh issue view 8 --json state`로 이슈가 닫혔는지 확인한다.
