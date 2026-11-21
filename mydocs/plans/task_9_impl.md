# Task #9 구현계획서: 화면과 드라이버 연결, Phase 0 판정

| 항목 | 값 |
|---|---|
| 이슈 | #9 |
| 브랜치 | `task/9-wire-driver-verdict` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_9.md](task_9.md) |
| 작성일 | 2026-11-21 |
| 승인 | 2026-11-21 (G2, 실행 방식: 이 세션에서 직접 실행. 작업지시자 지시 "쭉 진행"으로 남은 G3와 G4에서 멈추지 않고 G5 머지 앞에서 멈춘다) |

> **실행하는 에이전트에게:** superpowers:executing-plans로 단계별로 실행한다. 체크박스(`- [ ]`)로 진행을 표시한다. 작업지시자가 "쭉 진행"을 지시했으므로(2026-11-21) 남은 G3와 G4에서 멈추지 않고 G5 머지 승인 앞에서 멈춘다(작업 절차 1절). 범위나 규칙을 바꿔야 하거나 판정 측정에서 통과하지 못한 항목이 나오면 멈춘다. 단계 보고서의 `승인` 칸에 그 지시를 적는다.

**목표:** 연결 정보 입력 → 실행 → 결과 표(스크롤하면 다음 묶음) → 취소를 실제 PostgreSQL로 동작하게 잇고, 합격 기준 전체를 재서 Phase 0을 판정한다.

**구성**
- 1~4단계: 화면과 드라이버를 잇는다. 단계마다 가짜 드라이버로 헤드리스 테스트한다. Docker가 필요 없다.
- 5단계: 측정 도구를 보강하고 실제 앱과 테스트 컨테이너로 판정 측정을 한다. PC가 잠기지 않아야 한다.
- 6단계: 판정 문서와 문서를 정리한다.

**도구:** Rust 1.96(stable, MSVC), gpui-kit 0.10.0, Docker 29, PowerShell 7, git, gh

## 공통 제약

- Rust stable, edition 2024. `gpui-kit = "=0.10.0"`을 올리지 않는다.
- **새 의존성**
  - 새 크레이트 `dadb-drivers`(`crates/drivers/registry`)
  - app: `dadb-drivers`(path), `tokio`(워크스페이스, 기능 `rt-multi-thread`, `sync`, `time`)
  - app dev: `tokio`(`macros`)
  - 이 밖의 크레이트(TLS, 로깅, `futures` 실행기 등)는 넣지 않는다. app은 드라이버 크레이트(`dadb-driver-postgres`)를 직접 의존하지 않는다.
- **고정값**

  | 항목 | 값 |
  |---|---|
  | tokio 작업 스레드 | `WORKER_THREADS = 2`, 스레드 이름 `dadb-db` |
  | 묶음 크기 | `CHUNK_ROWS = 1_000` |
  | 다음 묶음 요청 기준 | `LOAD_MORE_THRESHOLD = 500`(행) |
  | 연결 입력 기본값 | 호스트 `localhost`, 포트 `5432`, 사용자 `postgres`, DB `postgres`, 비밀번호 빈칸 |
  | 측정 모드 환경변수 | `DADB_PROBE_CONNECT`(`사용자@호스트:포트/DB`), `DADB_PROBE_PASSWORD`, `DADB_CANCEL_PROBE`(결과 파일 경로) |
  | 측정 쿼리 | #8 `tests/streaming.rs`의 `HUNDRED_K_SQL`과 같은 20열 10만 행 |
  | 안전 안내 문구 | `테스트용 DB에만 연결한다(안전 장치 없음)` |
  | 요소 id | `conn-host`, `conn-port`, `conn-user`, `conn-password`, `conn-database`, `conn-connect`, `conn-status`, `query-status`, `cancel-query` |
- lint, 문서, 테스트 규칙은 #8과 같다.
  - 테스트 밖에서 `unwrap()` 금지, 예외는 `#[expect(lint, reason)]`
  - 상태 `match`에 `_` 갈래를 두지 않는다
  - 비밀번호는 화면 문자열, 로그, 결과 파일, 에러에 나오지 않는다
- GPUI Kit API는 추측하지 않고 소스로 확인한다([GPUI 작업 시 주의](../manual/gpui_guide.md)). 이번에 확인해 둔 위치:
  - 입력란: `gpui-base-0.10.0/src/input/base/state.rs`(`masked`, `set_value`, `value`, `set_cursor_position`)
  - 표: `gpui-component-0.10.0/src/table/delegate.rs`(`has_more`, `load_more_threshold`, `load_more`)
  - 테스트: `gpui-kit-0.10.0/src/test.rs`(`click`, `find`, `input`, `press`)
- **헤드리스 테스트와 tokio**: `run_until_parked`는 tokio 스레드에서 끝나는 작업을 기다리지 않는다. 테스트는 `cx.executor().allow_parking()`을 켜고, 조건이 맞을 때까지 `run_until_parked`와 짧은 대기를 되풀이하는 도우미 `settle(cx, 조건)`(최대 5초)을 쓴다.
- 단계마다 커밋 전에 `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`(Docker 필요)를 통과한다. 5단계부터는 `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`와 `cargo test -p dadb-app --features frame-probe`도 통과한다.
- 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령))를 실행한다. 템플릿 자리표시자 5건은 판정에서 뺀다.
- 커밋 메시지: `Task #9: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 같은 커밋에 넣는다.

## 검토 시 주의할 점

1. **이전 실행의 늦은 이벤트.** 다시 실행하면 이전 실행의 `Cancelled`나 `Closed`가 늦게 도착한다. 실행마다 `RunId`를 붙이고, 지금 실행이 아닌 이벤트는 버려야 한다. → 3단계 `events_of_old_run_are_ignored`, `rerun_cancels_previous_and_shows_new_result`
2. **취소를 눌렀는데 쿼리가 먼저 끝난 경우.** `UPDATE`가 끝난 뒤 취소가 도착하면 변경은 이미 반영됐다. 화면은 "취소됨"이 아니라 "명령 완료"를 보여야 한다. → 4단계 `command_after_cancel_is_command_done`
3. **연결이 끊긴 뒤 실행.** 연결이 끊긴 상태로 Ctrl+Enter를 누르면 멈추지 않고 "먼저 연결한다"가 나와야 한다. 연결 상태도 "연결 안 됨"으로 돌아가야 한다. → 3단계 `lost_connection_returns_to_disconnected`
4. **아주 빠른 스크롤로 표 끝에 닿은 경우.** 요청 중에 또 요청하면 묶음이 두 번 붙거나 순서가 꼬인다. 요청 중에는 다시 요청하지 않아야 한다. → 3단계 `scrolling_near_end_requests_next_chunk_once`
5. **에러 위치에 한글과 줄바꿈이 섞인 경우.** PostgreSQL 위치는 글자 단위(1부터)다. 바이트로 세면 커서가 엉뚱한 곳으로 간다. → 3단계 `line_col_counts_characters_not_bytes`

---

## 1단계: 드라이버 등록과 tokio 세션

**파일**
- 생성: `crates/drivers/registry/Cargo.toml`, `crates/drivers/registry/src/lib.rs`
- 생성: `crates/app/src/runtime.rs`, `crates/app/src/session.rs`, `crates/app/src/fake_driver.rs`(`#[cfg(test)]`)
- 수정: 워크스페이스 `Cargo.toml`(멤버), `crates/app/Cargo.toml`, `crates/app/src/main.rs`(모듈), `Cargo.lock`
- 생성: `mydocs/working/task_9_stage1.md`

**다른 단계와 주고받는 것** (만드는 것)
- `dadb-drivers`
  - `[features] default = ["postgres"]`, `postgres = ["dep:dadb-driver-postgres"]`
  - `pub fn drivers() -> Vec<Box<dyn Driver>>`
- `runtime.rs`
  - `pub fn spawn<F>(future: F) -> std::io::Result<DbTask<F::Output>>`(`F: Future + Send + 'static`, `F::Output: Send + 'static`)
    - 첫 호출 때 `static RUNTIME: OnceLock<Runtime>`에 멀티 스레드 런타임(작업 스레드 2, 이름 `dadb-db`)을 만든다.
    - 런타임을 만들지 못하면 `Err`를 돌려준다.
  - `pub struct DbTask<T>`: `Future<Output = Option<T>>`. tokio 작업이 패닉하거나 중단되면 `None`이다. drop하면 tokio 작업을 중단(`abort`)한다.
- `session.rs`
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct RunId(pub u64)`
  - `pub enum SessionEvent`. 모두 `run: RunId`를 가진다.
    - `Columns { columns: Arc<[ColumnInfo]> }`, `Chunk { chunk: ResultChunk }`, `End`
    - `Command { rows_affected: Option<u64> }`
    - `Failed { error: QueryError }`
    - `Closed`: 결과를 닫았다
  - 명령은 비공개 enum: `Execute { run, sql: String, first_rows: usize }`, `NextChunk { run, max_rows: usize }`, `Close { run }`
  - `pub async fn connect(driver: Arc<dyn Driver>, config: ConnectionConfig) -> Result<(Session, UnboundedReceiver<SessionEvent>), ConnectError>`
    - tokio에서 연결하고 세션 작업을 띄운다.
    - 런타임을 만들지 못했거나 작업이 중단되면 `ConnectError::Unreachable`로 바꾼다.
  - `pub struct Session`(연결 하나의 주인): `handle(&self) -> SessionHandle`
    - `Drop`: 세션 작업이 실행 중이거나 결과를 열고 있으면(`busy: Arc<AtomicBool>`) 취소를 보낸다. 기다리지 않는다.
  - `#[derive(Clone)] pub struct SessionHandle`: 명령 채널의 약한 송신자(`WeakUnboundedSender`)와 `Arc<dyn CancelHandle>`
    - `execute(run, sql, first_rows)`, `next_chunk(run, max_rows)`, `close(run)`
    - `cancel()`: tokio에서 취소를 보낸다. 기다리지 않는다.
    - 세션이 없어졌으면 아무 일도 하지 않는다. `Session`을 drop하면 채널이 닫혀 세션 작업이 끝난다.
  - 세션 작업
    - 명령을 차례로 처리한다. `Execute`를 받으면 `execute` 뒤 `Columns`를 보내고, 첫 `first_rows`행을 받아 `Chunk`(또는 `End`)를 보낸다. 열린 결과는 들고 있는다.
    - `NextChunk`는 열린 결과의 실행 번호와 같을 때만 처리한다.
    - `Close`나 새 `Execute`가 오면 열린 결과를 닫고 `Closed`를 보낸다. 새 `Execute`는 이어서 처리한다.
    - 열 없는 결과는 `Command`, 에러는 `Failed`를 보낸다.
- `fake_driver.rs` (`#[cfg(test)]`)
  - `pub struct FakeDriver { pub state: Arc<FakeState> }`, `FakeState { pub cancels: AtomicUsize }`
  - SQL에 따라 동작한다.

    | SQL | 동작 |
    |---|---|
    | `fake rows N` | 열 `fake_columns()`, N행을 `fake_chunk`로 |
    | `fake sleep` | 취소될 때까지 `execute`에서 기다린 뒤 `Cancelled`(PostgreSQL처럼 `execute`에서 기다린다) |
    | `fake update` | `Command { rows_affected: Some(3) }` |
    | `fake error` | `Server`(SQLSTATE `42601`, 위치 `Some(6)`) |
    | `fake lost` | `ConnectionLost` |

  - 연결: 비밀번호 `wrong`으로 시작하면 `Rejected`(SQLSTATE `28P01`), 호스트 `unreachable`이면 `Unreachable`, 그 밖에는 성공한다.

- [ ] **1. 실패하는 테스트 작성**
  - `dadb-drivers`: `postgres_is_registered_by_default`: `drivers()`의 id 목록이 `["postgres"]`
  - `runtime.rs`
    - `spawned_future_runs_on_tokio`: 띄운 future 안에서 `tokio::runtime::Handle::try_current().is_ok()`이고, 돌려준 값을 받는다.
    - `dropping_task_aborts_tokio_work`: 200ms 뒤 표시를 세우는 작업을 띄우고 바로 drop한다. 400ms 뒤에도 표시가 없다.
  - `session.rs` (`#[tokio::test]`, `FakeDriver`)
    - `execute_streams_columns_then_chunks_until_end`: `fake rows 2500`, `first_rows` 1000 → `Columns`, `Chunk`(1000) → `next_chunk` 1000 → `Chunk`(1000) → `Chunk`(500) → `End`. 모두 같은 `run`
    - `command_reports_rows_affected`: `fake update` → `Command { Some(3) }`
    - `server_error_is_reported_with_run`: `fake error` → `Failed { Server(42601) }`
    - `cancel_while_executing_reports_cancelled`: `fake sleep` 실행 중 `cancel()` → `Failed { Cancelled }`
    - `close_releases_stream_and_next_execute_runs`: `fake rows 5000` 첫 묶음 뒤 `close` → `Closed`. 이어서 `fake update` → `Command`
    - `dropping_busy_session_sends_cancel`: `fake sleep` 실행 중 `Session` drop → 5초 안에 `cancels == 1`
    - `connect_rejects_wrong_password_without_leaking_it`: 비밀번호 `wrong-7f3a` → `Rejected`. 에러의 `Display`·`Debug`에 `wrong-7f3a`가 없다
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-drivers -p dadb-app` → 타입이 없어 컴파일 실패
- [ ] **3. 구현**: 위 인터페이스대로. 세션 작업은 열린 결과를 돌려주는 함수 안에서 빌림이 끝나게 짠다(결과 스트림이 연결을 빌린다, #8).
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-drivers -p dadb-app` → 새 테스트와 기존 app 테스트 통과
- [ ] **5. 공통 확인**: cargo 명령 세 가지
- [ ] **6. 단계 보고서**: `mydocs/working/task_9_stage1.md`
- [ ] **7. 커밋**: `Task #9: 1단계 - 드라이버 등록과 tokio 세션`
- [ ] **8. G3 게이트**

---

## 2단계: 연결 정보 입력

**파일**
- 생성: `crates/app/src/connection_bar.rs`
- 수정: `crates/app/src/main_view.rs`, `crates/app/src/main.rs`(`dadb_drivers::drivers()`의 첫 드라이버를 `MainView`에 넘긴다)
- 생성: `mydocs/working/task_9_stage2.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 1단계의 `session::connect`, `Session`, `SessionEvent`, `FakeDriver`
- 만드는 것
  - `connection_bar.rs`
    - `#[derive(Debug, Clone, PartialEq, Eq)] pub enum ConnectionStatus { Disconnected, Connecting, Connected { label: String }, Failed { message: String } }`
    - `pub struct ConnectRequested(pub ConnectionConfig)`: 연결 버튼(`conn-connect`)이나 입력란에서 Enter를 누르면 보낸다.
    - `pub struct ConnectionBar`: 입력란 다섯 개(`conn-*`, 비밀번호는 `masked(true)`)
      - `set_status(&mut self, status, cx)`
      - `fill(&mut self, config: &ConnectionConfig, window, cx)`: 비밀번호 칸은 채우지 않는다. 측정 모드가 쓴다.
    - 순수 함수
      - `pub fn config_from_fields(host: &str, port: &str, user: &str, password: &str, database: &str) -> Result<ConnectionConfig, FieldError>`
      - `pub enum FieldError { EmptyHost, BadPort }`, `FieldError::text()`는 "호스트를 입력한다", "포트는 1~65535 숫자다"
      - `pub fn connection_label(config: &ConnectionConfig) -> String`: `사용자@호스트:포트/DB`
      - `pub fn connect_error_text(err: &ConnectError) -> String`: `Unreachable`은 "서버에 연결하지 못했습니다: {원인}", `Rejected`는 `{ServerError}`
  - `MainView::new(window, cx, probes: Probes, driver: Arc<dyn Driver>)`
    - 위에서부터 `ConnectionBar`, 에디터, 결과 표
    - `ConnectRequested`를 받으면: 상태를 `Connecting`으로 바꾼다. 이전 `Session`을 버린다(실행 중이면 `Drop`이 취소를 보낸다). `session::connect`를 GPUI 작업에서 기다린 뒤 `Connected`나 `Failed`로 바꾼다.
    - 세션 이벤트를 받는 GPUI 작업은 `MainView`가 세션마다 하나 든다. 이벤트를 받으면 `cx.notify()`를 부른다.

- [ ] **1. 실패하는 테스트 작성**
  - 순수 함수
    - `config_requires_host_and_numeric_port`: 호스트 빈칸 → `EmptyHost`. 포트 `abc`, `0`, `70000` → `BadPort`. 기본값 → `Ok`, 포트 5432
    - `label_never_contains_password`: 비밀번호 `s3cr3t`인 설정의 라벨이 `postgres@localhost:5432/postgres`이고 `s3cr3t`가 없다
  - 헤드리스(`FakeDriver`)
    - `connect_button_connects_and_shows_label`: 비밀번호 `pw-1234`를 치고 `conn-connect`를 클릭 → `settle` → `conn-status`에 `postgres@localhost:5432/postgres`가 있고 `pw-1234`는 없다
    - `wrong_password_shows_server_message_without_password`: 비밀번호 `wrong-9b1c` → 상태가 `Failed`이고 메시지에 `28P01`이 있으며 `wrong-9b1c`는 없다
    - `password_field_is_masked`: 비밀번호 입력란 상태가 가려져 있다(`is_masked()`)
    - `window_shows_safety_notice`: 안전 안내 문구가 보인다
    - `opening_window_does_not_connect`: 창만 열면 상태가 `Disconnected`이고 `FakeDriver` 연결 횟수가 0이다(`FakeState`에 `connects: AtomicUsize`를 더한다)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app` → 컴파일 실패
- [ ] **3. 구현**: 위 인터페이스대로. 기존 `main_view.rs` 테스트의 창 여는 도우미는 `FakeDriver`를 넘기게 바꾼다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app`
- [ ] **5. 공통 확인**: cargo 명령 세 가지
- [ ] **6. 단계 보고서**: `mydocs/working/task_9_stage2.md`
- [ ] **7. 커밋**: `Task #9: 2단계 - 연결 정보 입력`
- [ ] **8. G3 게이트**

---

## 3단계: 실행과 결과 표

**파일**
- 생성: `crates/app/src/query_state.rs`
- 수정: `crates/app/src/result_panel.rs`(실제 결과, 다음 묶음, 상태 줄, 가짜 적재를 화면에서 뺌), `crates/app/src/main_view.rs`(실행 요청과 이벤트 전달), `crates/app/src/sql_editor.rs`(`text`를 테스트 밖에서도 쓴다, 커서 옮기기)
- 생성: `mydocs/working/task_9_stage3.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 1·2단계 전부
- 만드는 것
  - `query_state.rs`
    - `pub const CHUNK_ROWS: usize = 1_000;`, `pub const LOAD_MORE_THRESHOLD: usize = 500;`
    - `#[derive(Debug, Clone, PartialEq, Eq)] pub enum QueryState`(이 단계 변형)
      - `Idle`
      - `Running { run }`
      - `Streaming { run, received: usize, more: bool, fetching: bool }`
      - `Done { rows: usize }`, `CommandDone { rows_affected: Option<u64> }`
      - `Failed { message: String, position: Option<u32> }`
    - `pub fn on_event(self, event: &SessionEvent) -> QueryState`: 아래 표. 지금 실행(`run`)이 아닌 이벤트는 상태를 바꾸지 않는다.

      | 지금 | 이벤트 | 다음 |
      |---|---|---|
      | `Running` | `Columns` | `Streaming { received: 0, more: true, fetching: true }` |
      | `Streaming` | `Chunk` | `received += 행 수`, `fetching: false` |
      | `Running`/`Streaming` | `End` | `Done { rows: received }` |
      | 아무 상태 | `Command` | `CommandDone` |
      | `Running`/`Streaming` | `Failed` | `Failed { message: query_error_text, position }` |
      | 그 밖 | 그 밖 | 그대로 |

    - `pub fn fetch_requested(self) -> QueryState`: `Streaming`에서 `fetching: true`로 바꾼다.
    - `pub fn wants_more(&self) -> bool`: `Streaming { more: true, fetching: false }`
    - `pub fn active_run(&self) -> Option<RunId>`
    - `pub fn status_text(&self, columns: usize) -> String`
      - `Idle`: "결과 없음. Ctrl+Enter로 실행한다"
      - `Running`: "실행 중…"
      - `Streaming`: "{n}행 받음(더 있음)" 또는 "{n}행 받는 중…"
      - `Done`: "{n}행 × {c}열"
      - `CommandDone`: "완료: 영향받은 행 {n}"(`None`이면 "완료")
      - `Failed`: "오류: {message}" 뒤에 위치가 있으면 " ({p}번째 글자)"
      - 행 수에는 `with_commas`를 쓴다.
    - `pub fn query_error_text(err: &QueryError) -> String`
      - `Server`: `{ServerError}`(메시지와 SQLSTATE)
      - `ConnectionLost`: "연결이 끊겼습니다. 다시 연결한다"
      - `Unexpected`: "드라이버가 처리하지 못한 SQL입니다(예: 매개변수 $1, COPY)"
      - `Cancelled`: "취소됨"
    - `pub fn line_col(sql: &str, position: u32) -> Option<(u32, u32)>`: 1부터 센 글자 위치를 0부터 센 (줄, 글자)로. 범위 밖이면 `None`
  - `ResultPanel`
    - `pub fn run(&mut self, run: RunId, sql: String, session: SessionHandle, mode: FetchMode, cx)`
      - 이전 실행이 받는 중이면 취소하고 닫은 뒤 새로 실행한다.
      - `pub enum FetchMode { OnScroll, All }`. `All`은 끝까지 받는다(측정 모드와 일부 테스트).
    - `pub fn handle_event(&mut self, event: SessionEvent, cx)`: `Chunk`는 `ResultRows`에 붙이고, 상태는 `on_event`로 바꾼다.
    - delegate: 실행 상태, `SessionHandle`, 실행 번호를 든다.
      - `has_more` = `wants_more()`, `load_more_threshold` = 500
      - `load_more`: `next_chunk(run, CHUNK_ROWS)`를 보내고 `fetch_requested`
    - 상태 줄 요소 id `query-status`
  - `MainView`
    - 실행 번호를 하나씩 늘린다. `RunRequested`가 오면 연결돼 있을 때 에디터 글을 `ResultPanel::run`에 넘긴다. 연결이 없으면 상태 줄에 "먼저 연결한다"를 보여 준다.
    - 이벤트가 `Failed { ConnectionLost }`면 `Session`을 버리고 연결 상태를 `Disconnected`로 바꾼다.
    - `Failed`에 위치가 있으면 `line_col`로 에디터 커서를 옮긴다.
  - `SqlEditor`: `pub fn text(&self, cx) -> SharedString`, `pub fn move_cursor_to(&self, line: u32, col: u32, window, cx)`
  - 측정용 빌드(`scroll_probe.rs`)는 지금 가짜 적재로 데이터를 채운다. 가짜 드라이버는 테스트 전용이라 측정용 빌드에서 쓸 수 없다. 그래서 가짜 적재는 `#[cfg(feature = "frame-probe")]`인 `ResultPanel` 메서드로만 남긴다. 5단계에서 실제 연결로 바꾼 뒤 지운다. 일반 빌드의 화면에는 가짜 적재가 없다.

- [ ] **1. 실패하는 테스트 작성**
  - `query_state.rs` (순수)
    - `running_then_columns_and_chunk_is_streaming`
    - `end_is_done_with_row_count`
    - `command_is_command_done`
    - `failed_keeps_message_and_position`
    - `events_of_old_run_are_ignored`(검토 1)
    - `fetch_requested_blocks_wants_more_until_chunk`
    - `status_texts`: 상태마다 위 문구
    - `query_error_texts`: `Unexpected`가 "드라이버가 처리하지 못한 SQL입니다"로 시작한다. `Server`는 SQLSTATE를 담는다.
    - `line_col_counts_characters_not_bytes`(검토 5): `"SELECT '가나'\nFRM x"`에서 위치 13(줄바꿈 다음 `F`) → `(1, 0)`. 위치 9(`가`) → `(0, 8)`. 위치 0과 범위 밖 → `None`
  - 헤드리스(`FakeDriver`, 연결한 뒤)
    - `ctrl_enter_runs_sql_and_shows_first_chunk`: `fake rows 100000` → 1,000행, 상태 줄 "1,000행 받음(더 있음)"
    - `scrolling_near_end_requests_next_chunk_once`(검토 4): 600행으로 스크롤 → 2,000행. 그대로 다시 그려도 2,000행
    - `command_shows_rows_affected`: `fake update` → "완료: 영향받은 행 3"
    - `server_error_moves_cursor_to_position`: `fake error` → 상태 줄에 `42601`, 에디터 커서가 `(0, 5)`
    - `rerun_cancels_previous_and_shows_new_result`(검토 1): `fake sleep` 실행 중 `fake rows 10` 실행 → `cancels == 1`, 10행, "10행 × 20열"
    - `lost_connection_returns_to_disconnected`(검토 3): `fake lost` → 연결 상태 `Disconnected`. 다시 Ctrl+Enter → "먼저 연결한다"
    - `ctrl_enter_without_connection_asks_to_connect`
  - 기존 테스트를 실제 흐름으로 옮긴다: `only_visible_cells_are_converted`, `far_rows_show_their_own_values`(`FetchMode::All`), `rerun_scrolls_back_to_top`, `dragging_a_column_header_keeps_headers_with_their_data`
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app` → 컴파일 실패
- [ ] **3. 구현**: 위 인터페이스대로. `LoadStatus`는 `QueryState`로 바꾸고, `start_fake_load`는 측정용 기능 안으로 옮긴다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app`
- [ ] **5. 공통 확인**: cargo 명령 세 가지. `--features frame-probe` 빌드도 컴파일되는지 본다.
- [ ] **6. 단계 보고서**: `mydocs/working/task_9_stage3.md`
- [ ] **7. 커밋**: `Task #9: 3단계 - 실행과 결과 표`
- [ ] **8. G3 게이트**

---

## 4단계: 취소

**파일**
- 수정: `crates/app/src/query_state.rs`(취소 상태), `crates/app/src/result_panel.rs`(취소 버튼), `crates/app/src/main_view.rs`(창을 닫을 때)
- 생성: `mydocs/working/task_9_stage4.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 3단계의 `QueryState`, `ResultPanel`, `SessionHandle::cancel`·`close`
- 만드는 것
  - `QueryState`에 변형 둘: `Cancelling { run, received: usize }`, `Cancelled { received: usize }`
  - `pub fn request_cancel(self) -> QueryState`: `Running`·`Streaming` → `Cancelling`. `Cancelling`은 그대로(다시 누를 수 있다).
  - `pub fn can_cancel(&self) -> bool`: `Running`, `Streaming { more: true }`, `Cancelling`
  - `on_event` 추가

    | 지금 | 이벤트 | 다음 |
    |---|---|---|
    | `Cancelling` | `Chunk`, `Columns`, `End` | 그대로(취소 뒤 온 행은 붙이지 않는다) |
    | `Cancelling` | `Failed { Cancelled }`, `Closed` | `Cancelled { received }` |
    | `Cancelling` | `Failed`(그 밖) | `Failed` |
    | `Cancelling` | `Command` | `CommandDone`(검토 2) |

  - `status_text`: `Cancelling`은 "취소 중…", `Cancelled`는 "취소됨({n}행 받음)"
  - 취소 버튼 `cancel-query`: `can_cancel()`일 때만 그린다. 누르면 같은 처리 안에서 `request_cancel`, `cx.notify()`를 한 뒤 `cancel()`과 `close(run)`을 보낸다. `Cancelling`에서 다시 누르면 `cancel()`만 다시 보낸다.
  - 창을 닫을 때: `MainView`가 버려지면 `Session`도 버려지고, `Session`의 `Drop`이 취소를 보낸다(1단계). 따로 처리할 것이 없는지 테스트로 확인한다.

- [ ] **1. 실패하는 테스트 작성**
  - 순수
    - `cancel_request_moves_to_cancelling`
    - `cancelling_ignores_chunks_and_ends_cancelled`
    - `command_after_cancel_is_command_done`(검토 2)
    - `can_cancel_only_while_running_or_streaming_more`
  - 헤드리스
    - `cancel_button_appears_only_while_running`: 실행 전·다 받은 뒤에는 `try_find("cancel-query")`가 `None`. `fake sleep` 중에는 있다
    - `clicking_cancel_shows_cancelling_on_next_frame`: `fake sleep` 중 `cancel-query` 클릭 직후(`settle` 없이) 상태가 `Cancelling`이다. 바로 다음 `render_frame`에서 `query-status`에 "취소 중"이 보인다(로드맵: 다음 프레임에 취소 상태)
    - `cancelled_query_keeps_received_rows`: `fake rows 100000` 첫 묶음 뒤 취소 → `Cancelled { received: 1000 }`, 표 1,000행
    - `cancel_can_be_pressed_again`: `Cancelling`에서 다시 클릭 → `cancels == 2`
    - `closing_window_cancels_running_query`: `fake sleep` 중 창을 닫는다 → 5초 안에 `cancels == 1`
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app` → 컴파일 실패
- [ ] **3. 구현**
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app`
- [ ] **5. 공통 확인**: cargo 명령 세 가지
- [ ] **6. 단계 보고서**: `mydocs/working/task_9_stage4.md`
- [ ] **7. 커밋**: `Task #9: 4단계 - 취소`
- [ ] **8. G3 게이트**

---

## 5단계: 측정 도구와 판정 측정

**파일**
- 생성: `crates/app/src/probe_connect.rs`(측정 모드 연결 정보), `crates/app/src/cancel_probe.rs`(취소 측정)
- 수정: `crates/app/src/main.rs`, `main_view.rs`(측정 모드 자동 연결), `scroll_probe.rs`(실제 데이터)
- 수정: `scripts/measure_memory.ps1`, `scripts/measure_scroll.ps1`
- 생성: `scripts/check_ime.ps1`, `scripts/check_cancel.ps1`
- 수정: `mydocs/manual/perf_measurement.md`
- 생성: `mydocs/working/task_9_stage5.md`

**다른 단계와 주고받는 것**
- 만드는 것
  - `probe_connect.rs`
    - `pub fn parse_probe_target(text: &str, password: &str) -> Option<ConnectionConfig>`: `사용자@호스트:포트/DB`
    - `Probes`에 `connect: Option<ConnectionConfig>`를 더한다. `main.rs`에서만 환경변수를 읽는다.
    - 있으면 `MainView`가 연결 입력란을 채우고 바로 연결한다.
  - `cancel_probe.rs` (`DADB_CANCEL_PROBE`, 일반 release 빌드에도 들어간다. 시작 측정처럼 환경변수가 없으면 아무 일도 하지 않는다)
    - 연결 뒤 `SELECT pg_sleep(60)`을 실행하고, 1초 뒤 취소 버튼과 같은 처리를 부른다.
    - 결과 파일에 줄마다 `이름 시각(Unix ms)`을 쓰고 끝낸다.
      - `cancel_clicked`
      - `first_frame_after`(그 프레임의 상태 줄 문자열 포함)
      - `cancelled`(`Cancelled` 이벤트를 받은 시각)
  - `scroll_probe.rs`: 측정 모드 연결로 측정 쿼리를 `FetchMode::All`로 받은 뒤 시나리오를 돈다. 결과 파일 머리에 실제 창 크기(물리·논리)를 쓴다.
  - `scripts/measure_memory.ps1`
    - `-Connect`(`사용자@호스트:포트/DB`), `-Container`(Docker 컨테이너 이름)를 더한다. 비밀번호는 `-Password`로 받아 환경변수에만 넣는다.
    - 값을 읽은 뒤 `docker exec <컨테이너> psql -tAc "select count(*) from pg_stat_activity where application_name='DA-DB'"`가 1인지 확인한다. 아니면 그 회는 무효다.
  - `scripts/measure_scroll.ps1`: 같은 연결 매개변수, `-Window` 값 검증, 결과 파일을 `target/measure/scroll-*.txt`로 보관, 매 프레임 창 활성(비활성 프레임이 있으면 그 회는 무효). #7 M-5 그대로
  - `scripts/check_cancel.ps1`: 테스트 컨테이너에서 앱을 취소 측정 모드로 띄운다. 관찰용 `psql`로 10ms마다 그 연결(`application_name='DA-DB'`)의 `state`를 읽는다. 결과 파일 시각과 맞춰 다음을 낸다(5회).
    - 취소 → 다음 프레임 시간과 그 프레임의 문구
    - 취소 → 서버가 `active`에서 벗어날 때까지 시간
    - 연결 유지 여부
  - `scripts/check_ime.ps1`: #6 2단계 보고서 2·3.3절의 방식과 케이스(C1~C8)
    - `SendInput`, UI Automation으로 값 읽기, 화면 캡처, 키마다 앱 창이 맨 앞인지 확인
    - 대상: SQL 에디터, 연결 입력란(호스트, 사용자, DB 이름)
    - 케이스 C9를 더한다: 에디터에서 `gksrmf`(조합 중) 뒤 Ctrl+Enter. 기대: 실행 요청이 한 번 가고, 에디터에 `한글`이 남는다(마지막 글자가 사라지지 않음).
    - 결과와 캡처는 `target/measure/ime-*`에 둔다.

- [ ] **1. 실패하는 테스트 작성**
  - `parse_probe_target_reads_user_host_port_db`: `postgres@localhost:55432/postgres` → 사용자, 호스트, 포트 55432, DB
  - `parse_probe_target_rejects_malformed`: `@:/`, `postgres@localhost/postgres`(포트 없음), 포트 `abc` → `None`
  - `cancel_probe_lines_have_names_and_times`: 결과 줄 형식 순수 함수
  - 기존 `scroll_probe` 순수 테스트는 그대로 통과
- [ ] **2. 테스트 실패 확인** → **3. 구현** → **4. 통과 확인**: `cargo test -p dadb-app`, `cargo test -p dadb-app --features frame-probe`
- [ ] **5. 측정 준비**
  - 테스트 컨테이너 `docker run -d --name dadb-measure -e POSTGRES_PASSWORD=<임의> -p 55432:5432 postgres:18-alpine`
  - release 빌드 두 가지(일반, `frame-probe`). mimalloc 비교용 빌드는 #7 4단계와 같은 방식으로 따로 만든다.
  - 작업지시자에게 측정을 시작한다고 알린다(PC 잠금 금지, 앱 창 맨 앞). 조건(AC 전원, 디스플레이 배율, 화면 갱신 주기)을 기록한다.
- [ ] **6. 판정 측정** (수행계획서 3.9절)
  - 한글 입력: `check_ime.ps1`, 대상 4개 × C1~C9(비밀번호 입력란 제외)
  - 콜드 스타트: `measure_startup.ps1` 5회
  - 대기 메모리: `measure_memory.ps1` 연결 안 함·연결함 각 5회
  - 스크롤: `measure_scroll.ps1` 1280×800, 2560×1440 각 5회
  - 취소: `check_cancel.ps1` 5회
  - 기록: 10만 행 수신 뒤 메모리(스크롤 측정 중 받은 직후), 실행 파일 크기, mimalloc 넣은 빌드와 번갈아 잰 콜드 스타트·대기 메모리·스크롤
  - 측정이 끝나면 컨테이너를 지운다.
- [ ] **7. 성능 측정 안내서**: 3·4·6절에 연결 매개변수, 새 절 "쿼리 취소"(`check_cancel.ps1`), 측정 결과 보관 위치. `last_verified`, 문서 목록
- [ ] **8. 공통 확인**: cargo 명령(기능 있음·없음), C1~C4
- [ ] **9. 단계 보고서**: `mydocs/working/task_9_stage5.md`. 측정 조건, 항목별 표, 무효 회와 이유, 한글 입력 케이스표와 캡처 경로
- [ ] **10. 커밋**: `Task #9: 5단계 - 측정 도구와 판정 측정`
- [ ] **11. G3 게이트**. 통과하지 못한 항목이 있으면 범위와 관계없이 멈추고 보고한다(로드맵 "통과하지 못했을 때").

---

## 6단계: Phase 0 판정과 문서

**파일**
- 생성: `mydocs/tech/phase0_verdict.md`(front matter `kind: snapshot`)
- 수정: `mydocs/tech/architecture.md`, `mydocs/tech/tech_stack.md`, `mydocs/tech/roadmap.md`, `mydocs/manual/ime_checklist.md`, `mydocs/manual/gpui_guide.md`, `CLAUDE.md`(9절), `mydocs/README.md`
- 생성: `mydocs/working/task_9_stage6.md`

- [ ] **1. 판정 문서**
  - 판정 요약표: 항목, 기준, 결과, 판정, 근거 문서
  - 통과하지 못한 항목: 원인, 시도, 작업지시자에게 물을 것
  - Phase 0에서 확인한 것과 확인하지 못한 것: macOS·Linux 한글 입력은 "미확인"(로드맵)
  - **Phase 1 이슈 계획 제안**: 로드맵 "Phase 1 진행 순서안" 1~4를 이슈 단위로 나누고, 이슈마다 제목, 범위, 선행 이슈, 크기를 적는다. 다음 남은 일을 해당 이슈에 넣는다.
    - #7·#8·#9의 남은 일
    - 안전 장치
    - TLS
    - 해석하지 않는 타입
    - 바이트 기준 묶음
    - 오래 열린 결과 정책
    - 여러 문장
    - 드라이버의 사소한 것
    - DB를 고르는 칸
  - 이슈 등록은 판정 승인 뒤에 한다(범위 밖).
- [ ] **2. 아키텍처**: "app과 드라이버 연결" 절을 더한다. 드라이버 등록 크레이트, tokio 런타임(첫 연결 때, 스레드 2), 세션(명령·이벤트, `RunId`, 버리기 전 취소), 실행 상태 표, 다음 묶음 기준을 적는다. 크레이트 구조 그림에 `drivers/registry`를 더한다.
- [ ] **3. 기술 스택**: 비동기 행에 "첫 연결 때 만드는 tokio 멀티 스레드 런타임(작업 스레드 2)"과 TLS 미지원(Phase 1)
- [ ] **4. 로드맵**: P0-4 행 결과. Phase 0 합격 기준 표에 판정 문서 링크
- [ ] **5. IME 체크리스트**: 자동 확인 스크립트(`scripts/check_ime.ps1`)와 케이스 C9
- [ ] **6. GPUI 작업 시 주의**: tokio 연동 줄을 실제 방식(첫 연결 때 런타임, `DbTask`, 헤드리스 테스트의 `allow_parking`·`settle`)으로 고친다.
- [ ] **7. CLAUDE.md 9절**: `scripts/check_ime.ps1`, `scripts/check_cancel.ps1`, 연결 매개변수가 붙은 측정 명령
- [ ] **8. 공통 확인**: C1~C4, cargo 명령
- [ ] **9. 단계 보고서**: `mydocs/working/task_9_stage6.md`
- [ ] **10. 커밋**: `Task #9: 6단계 - Phase 0 판정과 문서`
- [ ] **11. G3 게이트**

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 새 검토자(가장 좋은 모델)가 브랜치 전체를 본다. 중요 이상은 고치고(실패하는 테스트 먼저), 사소한 것은 최종 보고서 남은 일에 적는다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_9_report.md`. 판정 요약(판정 문서 링크), 계획 대비 변경, 최종 검토, 측정값, 남은 일
- [ ] **3. 커밋**: `Task #9: 최종 보고서`
- [ ] **4. G4 게이트** (push와 PR 생성 포함)
- [ ] **5. push와 PR 생성**: PR 템플릿, 측정값, `closes #9`
- [ ] **6. G5 게이트**
- [ ] **7. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`, 이슈 닫힘 확인
