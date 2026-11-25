# Task #22 구현계획서: 실행과 결과 정책

| 항목 | 값 |
|---|---|
| 이슈 | #22 |
| 브랜치 | `task/22-run-result-policy` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_22.md](task_22.md) |
| 작성일 | 2026-11-25 |
| 승인 | 2026-11-25 (G2, "진행해줘". 실행 방식: 이 세션에서 직접 실행) |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).

**목표:** 커서 문장·선택 영역·여러 문장을 실행하고, 취소가 다음 실행을 건드리지 않게 하며, COPY·큰 값·오래 열린 결과·창 닫기를 수행계획서 3절대로 다룬다.

**구성**
- 1단계: core 순수 함수(문장 나누기와 고르기, COPY 판별). 화면은 그대로다.
- 2단계: 세션의 취소 순서(`CancelGate`)와 core 취소 약속. 아직 문장은 하나씩이다.
- 3단계: 여러 문장 실행과 Ctrl+Enter 범위. 2단계의 순서 위에 올린다.
- 4단계: 드라이버 결과 경로(바이트 한도, COPY, `query_typed_raw` 확인)
- 5단계: 오래 열린 결과, 실행 시간
- 6단계: 창 닫기
- 7단계: 실제 앱 확인, 측정, 문서

**도구:** Rust 1.96(stable, MSVC), tokio-postgres 0.7.18, gpui-kit 0.10.0(gpui-pre 0.3.12), Docker(`postgres:18-alpine`), PowerShell 7, git, gh

## 공통 제약

- Rust stable, edition 2024. `gpui-kit = "=0.10.0"`을 올리지 않는다.
- **새 의존성은 없다.** app의 tokio에 `macros` 기능만 더한다(5단계 `tokio::select!`). 컴파일 때만 쓰는 매크로이고 테스트 빌드에는 이미 켜져 있다. 실행 파일 크기는 7단계에서 기록한다.
- **core는 순수하다.** 문장 나누기·고르기·COPY 판별은 `sql_check` 안에 두고 DB 없이 테스트한다. app은 드라이버 크레이트를 직접 쓰지 않는다.
- **고정 이름** (core 것은 모두 `dadb_core`에서 내보낸다)

  | 항목 | 이름 |
  |---|---|
  | 문장 나누기 | `pub fn split_statements(sql: &str, dialect: SqlDialect) -> Vec<Range<usize>>`. 범위는 첫 토큰 시작부터 마지막 토큰 끝까지, `;`는 넣지 않는다(`Risk.statement`와 같다). 빈 문장은 없다 |
  | 실행할 문장 | `pub fn statements_to_run(sql: &str, selection: Range<usize>, dialect: SqlDialect) -> Vec<Range<usize>>`. 범위는 `sql` 전체 기준 |
  | COPY 판별 | `pub enum ClientCopy { FromStdin, ToStdout }`, `pub fn client_copy(sql: &str, dialect: SqlDialect) -> Option<ClientCopy>` |
  | COPY 에러 | `QueryError::ClientCopy(ClientCopy)`, `#[error("COPY의 STDIN·STDOUT은 실행할 수 없습니다")]` |
  | 취소 표시 지우기 | `CancelHandle::reset(&self)`. 드라이버의 `execute`는 더 지우지 않는다 |
  | 묶음 한도 | `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct ChunkLimit { pub rows: usize, pub bytes: usize }` (driver.rs) |
  | 묶음 받기 | `ResultStream::next_chunk(&mut self, limit: ChunkLimit) -> Result<Option<ResultChunk>, QueryError>`, `ResultStream::finished(&self) -> bool` |
  | 실행 번호 | `RunId(pub u64)`에 `PartialOrd, Ord`를 더한다 |
  | 세션 설정 | `pub struct SessionOptions { pub idle_close: Duration, pub cancel_wait: Duration }`, `Default`는 5분과 5초. `session::connect(driver, config, options)` |
  | 취소 순서 | app `src/cancel_gate.rs`의 `CancelGate`(2단계 "만드는 것") |
  | 새 세션 이벤트 | `Statement { run, index: usize, count: usize }`, `Timing { run, elapsed: Duration }`, `IdleClosed { run }` |
  | 묶음 상수 | app `query_state.rs`: `CHUNK_ROWS = 1_000`(그대로), `CHUNK_BYTES = 4 * 1024 * 1024`, `CHUNK: ChunkLimit`, `IDLE_CLOSE_MINUTES: u64 = 5`, `CLOSE_WAIT = Duration::from_secs(1)` |

- **화면 문구** (그대로 쓴다. app 안내 문구는 해라체다)

  | 쓰는 곳 | 문구 |
  |---|---|
  | 실행할 문장 없음 | `실행할 문장이 없다` |
  | 여러 문장 실행 중 | `문장 {i}/{n} 실행 중…`(뒤에 경과 시간) |
  | 여러 문장 끝 | 지금 문구 앞에 `문장 {n}개 실행 · ` |
  | 여러 문장 실패 | `문장 {i}/{n}에서 실패(앞 {i-1}개는 실행됨): {에러 문구}`. `i == 1`이면 지금처럼 `오류: …` |
  | COPY | `COPY의 STDIN·STDOUT은 이 앱에서 쓸 수 없다. 서버 파일 경로를 쓰거나 SELECT로 조회한다` |
  | `Unexpected` | `드라이버가 처리하지 못한 SQL입니다`(#21의 `(예: COPY)`를 뺀다) |
  | 결과가 열려 있음 | `{n}행 받음(더 있음, 5분 동안 더 받지 않으면 닫는다)` |
  | 오래 열린 결과를 닫음 | `5분 동안 더 받지 않아 결과를 닫았다({n}행만 보인다)` |
  | 세션이 끝남 | `연결 작업이 예기치 않게 끝났다. 다시 연결한다` |
  | 창을 닫는 중 | `취소를 보내는 중…` |
  | 창 닫기 확인 버튼 | `취소하고 닫기` |

- **실행 시간 표기** (`elapsed_text`): 1초 미만 `{ms} ms`, 1분 미만 `{초}.{두 자리}초`(버림), 그 이상 `{분}분 {초}초`. 끝난 상태 문구 뒤에 ` · {표기}`를 붙인다. 실행 중에는 `실행 중…`(1초 미만), `실행 중… {초}초`, `실행 중… {분}분 {초}초`. 수행계획서 3.8절 예시의 `0.12초`는 이 규칙대로 `120 ms`로 쓴다.
- **확인 명령**
  - 단계마다 커밋 전에 통과한다: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`(Docker 필요)
  - app을 고친 단계는 `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`도 통과한다.
  - 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령))를 실행한다.
- **커밋**: `Task #22: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 같은 커밋에 넣는다.

## 검토 시 주의할 점

1. **커서가 문장 경계에 있을 때**: `;` 바로 뒤, 문장 사이 빈 줄, 마지막 문장 뒤 주석, 첫 문장 앞. 사용자는 "방금 쓴 문장"이 실행되길 기대한다. → 1단계 `statement_at_cursor_boundaries`
2. **선택 영역이 문자열·달러 따옴표 중간에서 시작하거나 끝날 때**: 닫히지 않은 따옴표는 끝까지로 보므로 한 문장으로 보낸다. 패닉하지 않고, 서버 문법 에러로 끝나야 한다. → 1단계 `selection_cutting_a_string_is_one_statement`
3. **다시 실행을 연달아 누를 때**(앞의 취소 요청이 끝나기 전에 또 다시 실행): 나가 있는 취소가 둘 이상이어도 모두 끝난 뒤에 새 문장을 보내야 한다. → 2단계 `rapid_reruns_wait_for_every_cancel`
4. **취소 요청이 서버에 닿지 않을 때**(원격이 끊김): 세션이 영영 멈추면 안 된다. `cancel_wait` 뒤에는 다음 문장을 보낸다. → 2단계 `begin_waits_at_most_cancel_wait`
5. **`BEGIN` 뒤에 결과를 열어 둔 채 자리를 비울 때**: 오래 열린 결과를 닫는 일이 취소를 보내면 트랜잭션을 잃는다. 취소 없이 받아서 버려야 한다. → 5단계 `idle_close_drains_without_cancel`

---

## 1단계: core 문장 나누기와 고르기

**파일**
- 수정: core `src/sql_check/mod.rs`, `src/lib.rs`
- 테스트: core `src/sql_check/tests.rs`
- 생성: `mydocs/working/task_22_stage1.md`

**만드는 것**
- 공통 제약의 `split_statements`, `statements_to_run`, `ClientCopy`, `client_copy`
- 내부 `statements(tokens)`가 `BEGIN ATOMIC … END`를 센다(방언 `Postgres`).
  - 단어 `BEGIN` 바로 다음이 단어 `ATOMIC`이면 본문 깊이 +1
  - 본문 안에서 `CASE`는 +1, `END`는 `CASE`가 열려 있으면 그것을 닫고 아니면 본문 깊이 −1
  - 괄호 깊이 0이고 본문 깊이 0인 `;`에서만 나눈다.
  - `find_risks`, `is_read_only_sql`, `lifts_read_only`도 같은 나누기를 쓰므로 함께 바뀐다.
- **커서 규칙**(`selection`이 비었을 때, 커서 = `selection.start`)
  - 각 문장의 영역은 첫 토큰 시작부터 끝 `;`의 끝까지다(`;`가 없으면 마지막 토큰 끝).
  - 영역 안(`start <= 커서 <= end`)에 든 첫 문장. 그런 문장이 없으면 커서 앞에서 끝난 마지막 문장. 그것도 없으면 첫 문장. 문장이 없으면 빈 목록이다.
- **선택 규칙**: `sql.get(selection)`이 `None`(범위 밖, 글자 경계 아님)이면 빈 목록이다. 아니면 그 조각을 `split_statements`로 나누고 `selection.start`만큼 민다.
- **COPY 규칙**: 첫 단어가 `COPY`인 문장에서 같은 깊이(괄호 밖)의 단어를 훑는다. `FROM` 다음 단어가 `STDIN`이면 `FromStdin`, `TO` 다음이 `STDOUT`이면 `ToStdout`. 여러 문장이면 처음 찾은 것을 돌려준다.

- [ ] **1. 실패하는 테스트 작성** (`src/sql_check/tests.rs`, 방언 `Postgres`. 범위는 `&sql[r]`로 비교한다)
  - `split_keeps_quoted_semicolons`: `"SELECT ';'; SELECT $$a;b$$; -- x;\nSELECT (1;2)"` → `["SELECT ';'", "SELECT $$a;b$$", "SELECT (1;2)"]`
  - `split_skips_empty_and_comment_only`: `" ; /* a */ ;\n"` → 빈 목록
  - `begin_atomic_body_is_one_statement`: `"CREATE FUNCTION f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT 1; SELECT CASE WHEN true THEN 1 END; END; SELECT 2"` → 2개, 둘째가 `"SELECT 2"`
  - `transaction_begin_still_splits`: `"BEGIN; UPDATE t SET a = 1; COMMIT"` → 3개
  - `atomic_body_update_is_not_a_separate_risk`: `"CREATE FUNCTION f() RETURNS void LANGUAGE sql BEGIN ATOMIC SELECT 1; UPDATE t SET a = 1; END"`의 `find_risks`가 비어 있다(지금은 본문의 둘째 문장을 따로 잘라 `UpdateWithoutWhere`로 잡는다). 같은 `UPDATE`를 본문 밖 문장으로 두면 잡는다.
  - `statement_at_cursor_boundaries`: `sql = "SELECT 1;\n\nSELECT 2; -- c\n"`
    - 커서 3 → `"SELECT 1"`, 커서 9(`;` 바로 뒤) → `"SELECT 1"`, 커서 10(빈 줄) → `"SELECT 1"`
    - 커서 11(`SELECT 2` 시작) → `"SELECT 2"`, 커서 `sql.len()` → `"SELECT 2"`
    - `"  SELECT 1"` 커서 0 → `"SELECT 1"`, `"SELECT 1;SELECT 2"` 커서 9 → `"SELECT 1"`
    - `""`와 `"-- only"` → 빈 목록
  - `selection_runs_each_statement_inside`: `sql = "SELECT 1; SELECT 2; SELECT 3"`, 선택 `10..28` → `["SELECT 2", "SELECT 3"]`(범위가 `sql` 기준)
  - `selection_cutting_a_string_is_one_statement`: `sql = "SELECT 'a;b'; SELECT 2"`, 선택 `9..` → 한 개(`"b'; SELECT 2"`)
  - `selection_out_of_range_is_empty`: `"SELECT 1"`에 선택 `3..50` → 빈 목록. `"한글"`에 `1..2`(글자 경계 아님) → 빈 목록
  - `client_copy_finds_stdio`
    - `FromStdin`: `"COPY t FROM STDIN"`, `"copy t (a, b) from stdin with (format csv)"`, `"COPY BINARY t FROM STDIN"`, `"COPY t FROM stdin;"`
    - `ToStdout`: `"COPY (SELECT 1) TO STDOUT"`, `"COPY t TO STDOUT WITH CSV HEADER"`
    - `None`: `"COPY t FROM '/tmp/x'"`, `"COPY t TO PROGRAM 'gzip > x'"`, `"SELECT 'COPY t FROM STDIN'"`, `"/* COPY t FROM STDIN */ SELECT 1"`, `"COPY (SELECT * FROM stdin) TO '/tmp/x'"`
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core sql_check`. 없는 함수로 컴파일 에러가 난다.
- [ ] **3. 구현**: 위 "만드는 것"대로 한다. `lib.rs`에서 새 이름을 내보낸다. 모듈 문서 주석에 나누기 규칙(빈 줄은 구분이 아님, `BEGIN ATOMIC`)을 적는다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-core`. #20 판별 테스트가 그대로 통과해야 한다.
- [ ] **5. 전체 확인**: 공통 제약의 확인 명령
- [ ] **6. 단계 보고서**: `mydocs/working/task_22_stage1.md`
- [ ] **7. 커밋**: `Task #22: 1단계 - core 문장 나누기와 고르기`
- [ ] **8. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 2단계: 취소를 실행에 묶기

**파일**
- 생성: app `src/cancel_gate.rs`
- 수정: core `src/driver.rs`(`CancelHandle::reset`), 드라이버 `src/connection.rs`, `src/cancel.rs`
- 수정: app `src/session.rs`, `src/result_panel.rs`, `src/main_view.rs`(연결 시작, 이벤트 작업), `src/query_state.rs`, `src/fake_driver.rs`, `src/main.rs`(모듈)
- 테스트: 드라이버 `tests/cancel.rs`
- 생성: `mydocs/working/task_22_stage2.md`

**다른 단계와 주고받는 것** (만드는 것)
- `CancelHandle::reset(&self)`: 문서 주석 "취소 요청 표시를 지운다. 세션이 문장을 시작하기 직전에 부른다. `execute`는 표시를 지우지 않는다." PostgreSQL은 지금의 `PgCancelHandle::reset`을 trait 메서드로 옮기고, `execute` 첫 줄의 `reset()`을 지운다.
- `CancelGate` (`pub(crate)`)

  | 메서드 | 하는 일 |
  |---|---|
  | `fn new(handle: Arc<dyn CancelHandle>) -> Arc<Self>` | |
  | `fn cancel(self: &Arc<Self>, run: RunId)` | `run` 이하를 취소된 것으로 기록한다. 그 실행이 지금 문장을 실행 중이면 서버에 보낸다(`runtime::spawn_detached`, 나가 있는 수 +1, 끝나면 −1과 알림) |
  | `async fn begin(&self, run: RunId, wait: Duration) -> Begin` | 나가 있는 취소가 0이 될 때까지 최대 `wait` 기다린다. 닫혔으면 `Closed`, `run`이 취소됐으면 `Cancelled`. 아니면 **잠금 안에서** `handle.reset()` 뒤 "실행 중 = `run`"으로 두고 `Go` |
  | `fn end(&self)` | "실행 중"을 지운다. 문장의 결과 스트림까지 닫은 뒤 부른다 |
  | `fn close(self: &Arc<Self>)` | 닫힘으로 두고, 실행 중인 실행이 있으면 `cancel`과 같이 보낸다 |
  | `async fn wait_idle(&self, limit: Duration)` | 나가 있는 취소가 0이 되거나 `limit`이 지날 때까지 기다린다 |

  `pub(crate) enum Begin { Go, Cancelled, Closed }`. 상태는 `Mutex<GateState { executing: Option<RunId>, cancelled_upto: Option<RunId>, in_flight: usize, closed: bool }>`와 `tokio::sync::Notify`다.
- `SessionHandle::cancel(&self, run: RunId)`(인자가 는다), `SessionHandle::cancel_and_wait(&self, run: RunId, limit: Duration) -> impl Future<Output = ()> + 'static`(6단계가 쓴다. tokio에서 `cancel` 뒤 `wait_idle(limit)`)
- `session::connect(driver, config, options: SessionOptions)`. 이 단계에서 `cancel_wait`를 쓴다(`idle_close`는 5단계).
- `Session`의 `busy`를 없애고 `Drop`에서 `gate.close()`를 부른다. 세션 작업은 명령을 꺼낼 때마다 `begin`의 `Closed`로 끝난다(줄 서 있던 `Execute`는 실행하지 않는다, M-2).
- 세션 작업이 끝나면 화면의 이벤트 작업이 그것을 알아 `MainView::on_session_ended`를 부른다(M-4). 지금 연결의 이벤트 작업일 때만 연결 상태를 `Failed { message: 세션이 끝남 문구 }`로 두고, 결과 패널의 실행 중인 실행을 같은 문구의 `Failed`로 끝낸다.
- 가짜 드라이버
  - `FakeState.log: Mutex<Vec<String>>`: `execute:{sql}`, `cancel-start`, `cancel-end`, `reset`을 순서대로 남긴다.
  - `FakeState.cancel_delay: Mutex<Duration>`: 취소가 끝나기까지 기다릴 시간(기본 0). `Duration::MAX`면 끝나지 않는다.
  - `fake panic`: `execute`에서 패닉한다.

- [ ] **1. 실패하는 테스트 작성**
  - `cancel_gate.rs` 단위(`#[tokio::test]`, 기록용 가짜 `CancelHandle`이 `reset`·`cancel-start`·`cancel-end`를 남긴다)
    - `cancel_before_begin_skips_run`: `cancel(R1)` 뒤 `begin(R1)` → `Cancelled`, 서버 취소 0회
    - `cancel_while_executing_sends_once`: `begin(R1)`=`Go` 뒤 `cancel(R1)` → `cancel-start` 1회
    - `cancel_after_end_sends_nothing`: `begin(R1)`, `end()`, `cancel(R1)` → 0회
    - `next_begin_waits_for_cancel`: 취소가 200 ms 걸리게 하고 `begin(R1)`, `cancel(R1)`, `end()`, `begin(R2)` → `Go`, 기록에서 `cancel-end`가 R2의 `reset`보다 앞
    - `rapid_reruns_wait_for_every_cancel`: 취소 둘이 각각 100 ms·300 ms 걸리게 하고 `begin(R2)` → 두 `cancel-end`가 모두 R2의 `reset`보다 앞
    - `begin_waits_at_most_cancel_wait`: 취소가 끝나지 않게 하고 `begin(R2, 100 ms)` → 100 ms 이상 300 ms 미만에 `Go`
    - `reset_comes_before_cancel_of_same_run`: `begin(R1)` 뒤 `cancel(R1)` → 기록 `["reset", "cancel-start", …]`
    - `close_cancels_executing_and_refuses_begin`: `begin(R1)`, `close()` → 취소 1회, `begin(R2)` → `Closed`
  - `session.rs`(가짜 드라이버)
    - `rerun_waits_for_cancel_before_next_execute`: `cancel_delay` 200 ms. `execute(R1, "fake rows 5000")`의 첫 묶음을 받은 뒤 `cancel(R1)`, `execute(R2, "fake update")` → `Command { run: R2 }`. `log`에서 `cancel-end`가 `execute:fake update`보다 앞
    - `dropping_session_skips_queued_execute`: `execute(R1, "fake sleep")`이 시작된 뒤 `execute(R2, "fake update")`를 보내고 곧바로 세션을 버린다 → 5초 안에 취소 1회, `executed == ["fake sleep"]`
    - `session_panic_closes_events`: `execute(R1, "fake panic")` → 5초 안에 `events.recv()`가 `None`
    - 지금 테스트 `dropping_busy_session_sends_cancel`, `cancel_while_executing_reports_cancelled`는 새 `cancel(run)`으로 고쳐 그대로 통과한다.
  - `main_view.rs`
    - `session_panic_shows_failed_connection`: `fake panic` 실행 → 연결 상태가 세션이 끝남 문구의 `Failed`이고, 실행 상태도 같은 문구의 `Failed`
    - 지금 테스트 `rerun_cancels_previous_and_shows_new_result`가 그대로 통과한다(취소 1회).
  - 드라이버 통합 `tests/cancel.rs`
    - `cancel_flag_is_cleared_only_by_reset`: 쉬는 연결에 `cancel()`(서버가 버린다) 뒤 `SET statement_timeout = '50ms'`, `SELECT pg_sleep(1)` → `Cancelled`(표시가 남았다). `reset()` 뒤 같은 쿼리 → `Server`(SQLSTATE `57014`)
    - `cancel_before_next_query_does_not_hit_it`: 20회 반복. `SELECT generate_series(1, 100000)`의 첫 묶음(1,000행)을 받고, `cancel().await`, 스트림을 버리고, `reset()`, `SELECT pg_sleep(0.05), 1` → 매번 `Ok`. 취소를 기다린 시간의 중앙값과 최대를 출력한다(7단계 "다시 실행 지연").
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app`, `cargo test -p dadb-driver-postgres --test cancel`. 새 이름은 컴파일 에러로, `cancel_flag_is_cleared_only_by_reset`은 지금 코드(`execute`가 지움)에서 `Server`로 실패한다.
- [ ] **3. 경합 재현 기록**: `cancel_before_next_query_does_not_hit_it`에서 `cancel().await` 대신 `tokio::spawn`으로 보내고 기다리지 않게 바꿔 돌려, 57014가 몇 번 나오는지 보고서에 적는다. 나오지 않으면 반복 수를 200으로 늘려 본다. 확인 뒤 되돌린다.
- [ ] **4. 구현**: 위 "만드는 것"대로 한다.
  - 세션 작업은 `Execute`마다 `begin(run, options.cancel_wait)`으로 시작하고, 열 없는 결과·에러·결과 스트림을 닫을 때 `end()`를 부른다.
  - `ResultPanel::run`과 `cancel`은 `session.cancel(run)`을 부른다. 다시 실행은 지금처럼 `cancel(이전)`, `close(이전)`, `execute(새)` 순서로 보내고, 순서는 세션의 `begin`이 지킨다.
  - `connect`를 부르는 곳은 `MainView`의 연결 시작 하나다. `SessionOptions::default()`를 넘긴다(측정 모드도 이 길로 연결한다).
- [ ] **5. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **6. 변이 확인**: `begin`에서 나가 있는 취소를 기다리지 않게 바꾸면 `next_begin_waits_for_cancel`, `rerun_waits_for_cancel_before_next_execute`가 실패하는 것을 본다. 결과를 보고서에 적는다.
- [ ] **7. 전체 확인**: 공통 제약의 확인 명령
- [ ] **8. 단계 보고서**: `mydocs/working/task_22_stage2.md`
- [ ] **9. 커밋**: `Task #22: 2단계 - 취소를 실행에 묶기`
- [ ] **10. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 3단계: 여러 문장 실행

**파일**
- 수정: app `src/session.rs`, `src/sql_editor.rs`, `src/main_view.rs`, `src/run_guard.rs`, `src/result_panel.rs`, `src/query_state.rs`
- 생성: `mydocs/working/task_22_stage3.md`

**만드는 것**
- `Command::Execute { run, statements: Vec<String>, first_rows: usize }`, `SessionHandle::execute(&self, run: RunId, statements: Vec<String>, first_rows: usize)`. 4단계에서 `first_rows`가 `ChunkLimit`이 된다.
- 세션의 묶음 실행
  - 문장마다 `begin` → `Statement { run, index, count }` → `execute`
  - 에러면 `Failed`를 보내고 멈춘다. `begin`이 `Cancelled`면 `Failed { error: Cancelled }`를 보내고 멈춘다.
  - 마지막이 아닌 문장이 행을 내면 `next_chunk`를 `Ok(None)`까지 불러 버린다. 이 묶음에는 이벤트를 보내지 않는다. 받는 중 에러면 `Failed`를 보내고 멈춘다.
  - 마지막 문장은 지금과 같다(열이 없으면 `Command`, 있으면 `Columns`와 첫 묶음).
- `SqlEditor::selection(&self, cx: &App) -> Range<usize>`: `EditorState::selected_range()`. 선택이 없으면 `cursor()..cursor()`와 같다.
- `MainView`
  - `last_run: Option<LastRun>`, `struct LastRun { run: RunId, source: String, ranges: Vec<Range<usize>>, current: usize }`
  - `fn request_run(&mut self, source: String, selection: Range<usize>, window, cx)`: `statements_to_run`. 비었으면 `ResultPanel::show_nothing_to_run`.
  - `pub fn run(&mut self, source: String, ranges: Vec<Range<usize>>, mode: FetchMode, cx)`. 측정 모드는 `vec![0..sql.len()]`을 넘긴다.
  - `Statement` 이벤트가 오면 `current = index`로 바꾼다. `running_sql`은 `source[ranges[current]]`다.
  - `move_cursor_to_error`: 문장 안 위치를 `source` 위치로 바꾼다. `source[..ranges[current].start]`의 글자 수를 더해 `line_col(source, …)`를 부른다.
- `run_guard::check_run(statements: &[&str], dialect, access, running: Option<&str>) -> RunCheck`
  - 판별은 문장마다 한다. `Blocked`는 하나라도 읽기 전용을 풀면이다.
  - `RiskLine.preview`는 그 문장에서 만든다.
- `QueryState::NothingToRun`(`active_run`·`can_cancel`은 `None`·`false`)
- `query_state.rs`: `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct Progress { pub index: usize, pub count: usize }`, `status_text(&self, columns: usize, progress: Progress) -> String`. 5단계에서 `elapsed: Elapsed` 인자가 는다.
- `ResultPanel::run(run, statements: Vec<String>, session, mode, cx)`. 진행은 `Statement` 이벤트로 바꾼다.

- [ ] **1. 실패하는 테스트 작성**
  - `session.rs`
    - `batch_runs_in_order_and_reports_last_result`: `["fake update", "fake rows 10"]` → `Statement{0,2}`, `Statement{1,2}`, `Columns`, `Chunk(10)`, `End`. `executed`가 그 순서
    - `batch_stops_at_first_error`: `["fake update", "fake error", "fake update"]` → `Statement{0,3}`, `Statement{1,3}`, `Failed(Server 42601)`. `executed`가 앞의 둘
    - `batch_discards_intermediate_rows`: `["fake rows 2500", "fake update"]` → `Columns`·`Chunk` 없이 `Command { rows_affected: Some(3) }`
    - `cancel_stops_batch`: `["fake sleep", "fake update"]` 중 `cancel(R1)` → `Failed(Cancelled)`, `executed == ["fake sleep"]`
  - `run_guard.rs`
    - `checks_only_given_statements`: `check_run(&["SELECT 1"], …)` → `Go`. `check_run(&["SELECT 1", "DELETE FROM t"], …)` → `Ask`의 위험 한 줄, 미리 보기 `DELETE FROM t`
    - `read_only_blocks_if_any_statement_lifts`: 읽기 전용에서 `&["SELECT 1", "SET transaction_read_only = off"]` → `Blocked`
  - `query_state.rs` `batch_status_texts`(열 20개)
    - `Running`, `Progress{1,5}` → `문장 2/5 실행 중…`
    - `Done{10}`, `Progress{4,5}` → `문장 5개 실행 · 10행 × 20열`
    - `Failed{"x"}`, `Progress{2,5}` → `문장 3/5에서 실패(앞 2개는 실행됨): x`
    - `Progress{0,1}`이면 지금 문구 그대로. `NothingToRun` → `실행할 문장이 없다`
  - `main_view.rs`(입력 뒤 커서는 `move_cursor_to`로 옮기거나 `ctrl-a`로 모두 선택한다)
    - `ctrl_enter_runs_statement_at_cursor`: `fake update;\nselect fake rows 10;` 커서 (1, 3) → `executed`의 마지막이 `select fake rows 10`, 결과 10행
    - `ctrl_enter_runs_selected_statements`: 같은 글을 모두 선택 → `executed`에 둘이 순서대로, 상태 줄이 `문장 2개 실행 · 10행 × 20열`
    - `risky_statement_outside_cursor_is_not_asked`: `DELETE FROM orders;\nselect fake rows 10` 커서 (1, 0) → 확인 창(`risk-cancel`)이 뜨지 않고 실행된다.
    - `error_in_second_statement_moves_cursor_there`: `fake update;\nfake error` 모두 선택 → 커서 (1, 5)
    - `empty_editor_shows_nothing_to_run`: 주석만(`-- x`) → `NothingToRun`, `executed` 비어 있음
    - `rerun_asks_only_when_current_statement_writes`: `select fake rows 10;\nupdate fake sleep where true` 모두 선택 실행 → 둘째 실행 중에 다시 실행하면 실행 중인 쓰기 확인이 뜬다. `update t set a = 1 where true;\nselect fake sleep`은 둘째 문장(읽기) 실행 중이라 뜨지 않는다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app`
- [ ] **3. 구현**: 위 "만드는 것"대로 한다. 결과 패널은 실행 중인 실행의 `Statement` 이벤트로 진행을 바꾸고, 새 실행마다 `Progress { index: 0, count: statements.len() }`로 시작한다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app`. #20 확인 창 테스트가 그대로 통과해야 한다.
- [ ] **5. 전체 확인**: 공통 제약의 확인 명령
- [ ] **6. 단계 보고서**: `mydocs/working/task_22_stage3.md`
- [ ] **7. 커밋**: `Task #22: 3단계 - 여러 문장 실행`
- [ ] **8. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 4단계: 드라이버 결과 경로

**파일**
- 수정: core `src/driver.rs`, `src/error.rs`, `src/lib.rs`
- 수정: 드라이버 `src/connection.rs`
- 수정: app `src/session.rs`, `src/result_panel.rs`, `src/query_state.rs`, `src/fake_driver.rs`
- 테스트: 드라이버 `tests/query.rs`, `tests/streaming.rs`, `tests/common/mod.rs`(도우미의 묶음 한도)
- 생성: `mydocs/working/task_22_stage4.md`

**만드는 것**
- 공통 제약의 `ChunkLimit`, `next_chunk(limit)`, `finished()`, `QueryError::ClientCopy`
  - `next_chunk` 문서 주석: `rows`가 0이면 1로 본다. 행마다 값 바이트를 더하고, 합이 `bytes` 이상이 되면 그 행까지 넣고 멈춘다. 묶음은 적어도 1행이다.
  - `finished` 문서 주석: "결과의 끝을 이미 읽었으면 `true`. 그 뒤 `next_chunk`는 `Ok(None)`이다. 요청보다 적게 온 묶음이 결과의 끝을 뜻하지 않는다."
- PostgreSQL `collect`가 `RawValue`의 바이트 길이(NULL은 0)를 더한다. `execute`는 `prepare` 전에 `client_copy`를 불러 `Some`이면 `ClientCopy`로 돌려준다.
- 세션: 묶음을 보낸 뒤 `stream.finished()`면 바로 `End`를 보낸다. 지금의 "요청보다 적으면 다시 부르기"를 없앤다. 명령의 `first_rows`·`max_rows`를 `ChunkLimit`으로 바꾼다.
- app: `CHUNK_BYTES`, `CHUNK`. `pub fn load_more_threshold(last_chunk_rows: usize) -> usize`는 `(last_chunk_rows / 2).clamp(1, LOAD_MORE_THRESHOLD)`다. 결과 표 delegate가 마지막 묶음의 행 수를 기억하고 `load_more_threshold()`에서 쓴다.
- 가짜 스트림: 행 하나를 `FAKE_ROW_BYTES = 1_024`바이트로 센다. `finished()`는 `next == total`이다. `FakeState.read_rows: AtomicUsize`에 읽은 행 수를 더한다(5단계가 쓴다).
- `query_error_text`: `ClientCopy(_)` → 공통 제약의 COPY 문구, `Unexpected` → `드라이버가 처리하지 못한 SQL입니다`

- [ ] **1. 실패하는 테스트 작성**
  - 드라이버 통합
    - `tests/streaming.rs` `byte_limit_cuts_chunks`: `SELECT repeat('x', 1048576) FROM generate_series(1, 10)`, 한도 `{ rows: 1_000, bytes: 4 MiB }` → 묶음 행 수 `[4, 4, 2]`. 셋째 뒤 `finished()`가 `true`
    - `tests/streaming.rs` `row_bigger_than_limit_is_its_own_chunk`: 같은 쿼리, `bytes: 10` → 묶음마다 1행
    - `tests/query.rs` `finished_is_known_without_extra_call`: `SELECT generate_series(1, 10)` 한도 1,000행 → 10행 뒤 `finished()`. 한도 10행 → 10행 뒤 `false`, 다음 `next_chunk`가 `None`이고 `true`
    - `tests/query.rs` `client_copy_is_refused_and_connection_survives`: `CREATE TABLE c(a int)` 뒤 `COPY c FROM STDIN` → `ClientCopy(FromStdin)`, `COPY (SELECT 1) TO STDOUT` → `ClientCopy(ToStdout)`. 같은 연결로 `SELECT 1`이 된다.
    - `tests/query.rs` `server_file_copy_runs_as_command`: `COPY (SELECT 1 UNION ALL SELECT 2) TO '/tmp/dadb_copy.csv'` → `Command { rows_affected: Some(2) }`
  - app
    - `session.rs` `byte_cut_chunk_does_not_end_result`: `fake rows 25`, 첫 한도 `{ rows: 1_000, bytes: 10 * 1_024 }` → `Columns`, `Chunk(10)`(`End` 없음). 같은 한도로 두 번 더 요청 → `Chunk(10)`, `Chunk(5)`, `End`
    - `result_panel.rs` 또는 `query_state.rs` `load_more_threshold_follows_last_chunk`: `1_000 → 500`, `40 → 20`, `1 → 1`, `0 → 1`
    - `query_state.rs`: `ClientCopy(FromStdin)`의 문구, `Unexpected`의 새 문구
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-postgres`, `cargo test -p dadb-app`
- [ ] **3. 구현**: 위 "만드는 것"대로 한다. 드라이버 테스트 도우미는 `common::CHUNK = ChunkLimit { rows: CHUNK_ROWS, bytes: usize::MAX }`를 쓴다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 받는 시간 비교**: `cargo test -p dadb-driver-postgres --release --test streaming measure_receive_time -- --ignored --nocapture`를 변경 전(이 단계 시작 때)과 뒤에 재서 중앙값을 보고서에 적는다. 바이트를 세는 비용이 5%를 넘으면 멈추고 원인을 본다.
- [ ] **6. `query_typed_raw` 확인** (임시 통합 테스트 `tests/typed_raw.rs`. tokio-postgres를 직접 쓴다)
  - `CREATE TYPE mood AS ENUM ('a', 'b')`, 새 연결에서 `query_typed_raw("SELECT 'a'::mood FROM generate_series(1, 20000)", [])`가 10초 안에 모든 행을 주는지 본다.
  - 같은 방식으로 `SELECT 1::money`의 열 정보를 결과 전에 얻을 수 있는지 본다.
  - **판단**: 수행계획서 3.10절대로, 둘 다 왕복을 늘리지 않고 풀릴 때만 `prepare` 대신 쓴다. 그때는 이 테스트를 회귀 테스트로 남긴다. 못 풀면 테스트 파일을 지우고, 결과(멈춤 여부, 걸린 시간, 원인)를 보고서와 7단계 아키텍처 문서에 적는다. `connection.rs`의 "쓰지 않는다" 주석에 확인한 날짜와 보고서 경로를 더한다.
- [ ] **7. 전체 확인**: 공통 제약의 확인 명령
- [ ] **8. 단계 보고서**: `mydocs/working/task_22_stage4.md`
- [ ] **9. 커밋**: `Task #22: 4단계 - 바이트 기준 묶음, COPY 막기`
- [ ] **10. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 5단계: 오래 열린 결과와 실행 시간

**파일**
- 수정: app `Cargo.toml`(tokio `macros`), `src/session.rs`, `src/query_state.rs`, `src/result_panel.rs`, `src/fake_driver.rs`, `src/main_view.rs`(테스트)
- 생성: `mydocs/working/task_22_stage5.md`

**만드는 것**
- **오래 열린 결과**(세션)
  - 마지막 문장의 결과가 열려 있는 동안 명령을 `tokio::time::timeout(options.idle_close, commands.recv())`로 기다린다. 묶음을 보낼 때마다 시간을 다시 잰다.
  - 시간이 지나면 `IdleClosed { run }`을 보내고, 받아서 버리기에 들어간다. `tokio::select!`로 `next_chunk(CHUNK)`와 명령을 함께 기다린다.
    - 끝(`None`)이나 에러 → `end()` 뒤 다음 명령을 기다린다. 이벤트는 보내지 않는다.
    - `Execute` → `gate.cancel(run)`, 스트림을 버리고, `end()` 뒤 그 명령을 처리한다(`begin`이 취소를 기다린다).
    - `NextChunk`, `Close` → 버린다.
  - **취소하지 않는다**(검토 시 주의할 점 5).
- **실행 시간**(세션): 첫 `begin`이 `Go`일 때 `Instant::now()`를 잰다. 마지막 문장의 첫 응답(`Columns`·`Command`) 직전이나, 어느 문장이든 `Failed` 직전에 `Timing { run, elapsed }`를 한 번 보낸다. `begin`이 `Cancelled`라 보내지 않았으면 `Timing`도 없다.
- `query_state.rs`
  - `QueryState::IdleClosed { received: usize }`. `on_event`: `Streaming`에서 `IdleClosed` 이벤트 → `IdleClosed { received }`
  - `pub enum Elapsed { Unknown, Waiting(Duration), Took(Duration) }`, `status_text(&self, columns: usize, progress: Progress, elapsed: Elapsed) -> String`. 세션 이벤트 `Timing`과 헷갈리지 않게 이름을 다르게 둔다.
  - `pub fn elapsed_text(elapsed: Duration) -> String`, `pub fn waiting_text(waited: Duration) -> String`
  - 문구는 공통 제약의 "결과가 열려 있음", "오래 열린 결과를 닫음", "실행 시간 표기"
- `result_panel.rs`
  - delegate가 `started: Option<Instant>`(GPUI 실행기 `now()`)과 `took: Option<Duration>`을 든다.
  - 새 실행마다 GPUI 작업 하나를 띄워 1초마다 `cx.notify()`를 한다(`background_executor().timer`). `took`이 생기거나 실행이 끝나면 멈춘다.
  - 그릴 때 `took`이 있으면 `Elapsed::Took`, 첫 응답 전이면 `Elapsed::Waiting(now - started)`, 그 밖은 `Elapsed::Unknown`이다.
- 가짜 드라이버 `fake slow rows N`: `fake rows N`과 같고, 묶음마다 50 ms 기다린다(받아서 버리는 도중에 명령이 오는 경우를 만든다).

- [ ] **1. 실패하는 테스트 작성**
  - `session.rs`(`SessionOptions { idle_close: 200 ms, .. }`)
    - `idle_result_is_closed_and_drained`: `fake rows 5000` 첫 묶음 뒤 기다리면 `IdleClosed { run: R1 }`. 그 뒤 `Chunk` 없음, 5초 안에 `read_rows == 5000`
    - `idle_close_drains_without_cancel`: 위와 같고 `cancels == 0`
    - `fetch_restarts_idle_timer`: `idle_close` 300 ms. 첫 묶음 뒤 200 ms에 `next_chunk` → 그 뒤 250 ms 안에는 `IdleClosed`가 없다.
    - `execute_during_drain_runs_after_cancel`: `fake slow rows 5000`의 `IdleClosed` 직후 `execute(R2, "fake update")` → `Command { run: R2 }`, 취소 1회
    - `timing_precedes_first_response`: `fake update` → `Statement`, `Timing`, `Command`. `fake error` → `Timing`, `Failed`. 배치 `["fake update", "fake rows 10"]`에서 `Timing`은 `Columns` 바로 앞에 한 번
  - `query_state.rs`
    - `elapsed_text_units`: `0 → "0 ms"`, `35 ms → "35 ms"`, `999 ms → "999 ms"`, `1_000 ms → "1.00초"`, `1_239 ms → "1.23초"`, `59_999 ms → "59.99초"`, `60 s → "1분 0초"`, `63.5 s → "1분 3초"`, `3_725 s → "62분 5초"`
    - `waiting_text_units`: `500 ms → "실행 중…"`, `3.9 s → "실행 중… 3초"`, `65 s → "실행 중… 1분 5초"`
    - `status_with_timing`: `CommandDone{Some(3)}` + `Took(35 ms)` → `완료: 영향받은 행 3 · 35 ms`. `Streaming{1_000, more}` → `1,000행 받음(더 있음, 5분 동안 더 받지 않으면 닫는다)`. `IdleClosed{1_000}` → `5분 동안 더 받지 않아 결과를 닫았다(1,000행만 보인다)`
  - `main_view.rs`
    - `running_status_counts_seconds`: `select fake sleep` 실행 뒤 `cx.executor().advance_clock(3 s)` → 상태 줄 `실행 중… 3초`
    - `finished_status_shows_elapsed`: `fake update` 실행 뒤 상태 줄이 `완료: 영향받은 행 3 · `로 시작하고 ` ms`로 끝난다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app`
- [ ] **3. 구현**: 위 "만드는 것"대로 한다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app`
- [ ] **5. 전체 확인**: 공통 제약의 확인 명령
- [ ] **6. 단계 보고서**: `mydocs/working/task_22_stage5.md`
- [ ] **7. 커밋**: `Task #22: 5단계 - 오래 열린 결과와 실행 시간`
- [ ] **8. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 6단계: 창을 닫을 때

**파일**
- 수정: app `src/main.rs`, `src/main_view.rs`, `src/confirm_dialog.rs`, `src/result_panel.rs`
- 생성: `mydocs/working/task_22_stage6.md`

**만드는 것**
- `RunningAction::Close`, 확인 버튼 문구 `취소하고 닫기`
- `MainView::should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool`
  - 닫는 중이면 `false`
  - 취소 버튼이 보이는 실행이 없으면 `true`
  - 실행 중인 쓰기가 있으면 실행 중인 쓰기 확인 창(`RunningAction::Close`)을 띄우고 `false`. 확인하면 `begin_close`를 부른다.
  - 그 밖은 `begin_close` 뒤 `false`
- `fn begin_close(&mut self, window, cx)`: 닫는 중으로 두고, `ResultPanel::show_closing`(상태 줄 `취소를 보내는 중…`)을 부른다. `session.handle().cancel_and_wait(run, CLOSE_WAIT)`를 기다린 뒤 `window.remove_window()`를 부른다.
- `main.rs`: 창을 연 뒤 `window.on_window_should_close(cx, …)`로 `MainView::should_close`를 잇는다.
- `MainView::new`에서 `cx.on_app_quit(…)`를 건다. 실행 중이면 `cancel_and_wait(run, CLOSE_WAIT)`를 돌려준다. GPUI가 200 ms에서 끊는다.

- [ ] **1. Windows 확인**(코드 전에): 작은 임시 변경으로 실제 앱에서 닫기 훅이 `false`를 돌려준 뒤 `remove_window()`로 창이 닫히고 프로세스가 끝나는지 본다. 안 되면 멈추고 작업지시자에게 수행계획서 4.5절 B안으로 바꿀지 묻는다. 결과를 보고서에 적고 임시 변경은 버린다.
- [ ] **2. 실패하는 테스트 작성** (`main_view.rs`. 테스트 창의 `simulate_close`를 쓸 수 있으면 그것으로, 아니면 `should_close`를 직접 부른다)
  - `closing_while_idle_closes_at_once`: 연결만 한 상태 → `true`, 취소 0회
  - `closing_during_write_asks_first`: `update fake sleep where true` 실행 중 → `false`, `running-preview`가 보인다. `running-keep`을 누르면 창이 남고 취소 0회
  - `confirming_close_cancels_then_closes`: 위에서 `running-cancel`을 누르면 취소 1회, 5초 안에 창이 닫힌다(`cx.windows()`가 빈다).
  - `closing_during_read_cancels_and_closes`: `select fake sleep` 실행 중 → 확인 창 없이 취소 1회, 상태 줄 `취소를 보내는 중…`, 5초 안에 창이 닫힌다.
  - `close_wait_is_capped`: `cancel_delay = Duration::MAX`, `select fake sleep` 실행 중 닫기 → 실제 시간 1초 뒤 2초 안에 창이 닫힌다.
- [ ] **3. 테스트 실패 확인**: `cargo test -p dadb-app`
- [ ] **4. 구현**: 위 "만드는 것"대로 한다.
- [ ] **5. 테스트 통과 확인**: `cargo test -p dadb-app`
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령
- [ ] **7. 단계 보고서**: `mydocs/working/task_22_stage6.md`
- [ ] **8. 커밋**: `Task #22: 6단계 - 창을 닫을 때`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 7단계: 확인·측정·문서

**파일**
- 수정: `mydocs/tech/architecture.md`, `mydocs/tech/phase0_verdict.md`
- 생성: `mydocs/working/task_22_stage7.md`

- [ ] **1. 실제 앱 확인** (테스트 컨테이너 `dadb-measure`, release 빌드)
  - 여러 문장: `SELECT 1;\nSELECT x;\nSELECT 3` 모두 선택 실행 → 상태 줄 `문장 2/3에서 실패(앞 1개는 실행됨): …`, 커서가 둘째 줄 `x`로 간다. 커서 문장 실행과 `BEGIN ATOMIC` 함수 만들기도 한 번씩 본다.
  - COPY: `COPY (SELECT 1) TO STDOUT` → COPY 문구, 이어서 `SELECT 1`이 된다.
  - 다시 실행 경합: `SELECT generate_series(1, 100000)`을 연 채 `SELECT pg_sleep(0.05), 1`로 20회 다시 실행 → 57014가 한 번도 나오지 않는다.
  - 창 닫기: `SELECT pg_sleep(60)` 실행 중 창을 닫고, 컨테이너 안 `psql`의 `\watch 0.02`로 그 백엔드가 1초 안에 `active`를 벗어나는지 본다. 5회
  - 실행 중 시간 표시가 1초마다 바뀌는지 본다.
- [ ] **2. 측정** ([성능 측정](../manual/perf_measurement.md), 기준: #21 측정값)
  - 콜드 스타트 `measure_startup.ps1` 10회, 대기 메모리 `measure_memory.ps1 -Connect` 5회
  - 쿼리 취소 `check_cancel.ps1` 5회
  - 한글 입력 `check_ime.ps1`(C9 포함)
  - 스크롤: 2560×1440 하나, 유효 3회(작업지시자가 G1에서 정함)
  - 실행 파일 크기
  - 다시 실행 지연: 2단계 `cancel_before_next_query_does_not_hit_it`를 release로 돌려 나온 중앙값과 최대
  - 목표를 넘으면 멈추고 보고한다.
- [ ] **3. 문서**
  - 아키텍처 "Driver trait": `ChunkLimit`, `finished`, `CancelHandle::reset`, `ClientCopy`. MySQL·SQLite가 같은 약속을 지킬 수 있는지(수행계획서 5절)
  - 아키텍처 "app과 드라이버 연결": 그림의 취소 경로(`CancelGate`), 명령과 이벤트, 묶음 실행, 실행 상태 표(`NothingToRun`, `IdleClosed`), 오래 열린 결과, 실행 시간, 창 닫기. "창을 닫을 때의 취소는 보내기만 하고 기다리지 않는다"를 고친다. 취소 경합 설명(지금 73행 근처)을 해결된 내용으로 바꾼다.
  - 아키텍처 "안전 장치": 판별이 보낼 문장에만 하는 것, 나누기 규칙(`BEGIN ATOMIC`, 빈 줄은 구분이 아님)
  - 아키텍처 "PostgreSQL 드라이버": 바이트 세기, COPY, `query_typed_raw` 확인 결과. 382행 근처 "결과 메모리의 상한은 #22에서 본다"를 "묶음 하나만 막았다. 전체 상한은 후속 제안"으로 고친다.
  - 판정 문서 3절: "알고 있는 제약"의 취소 경합과 "확인하지 못한 것"의 창 닫기 취소에 `#22에서 고쳤다(…)` 한 줄씩
  - C1~C4를 실행한다.
- [ ] **4. 전체 확인**: 공통 제약의 확인 명령
- [ ] **5. 단계 보고서**: `mydocs/working/task_22_stage7.md`(측정표 포함)
- [ ] **6. 커밋**: `Task #22: 7단계 - 확인·측정·문서`
- [ ] **7. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 브랜치 전체를 새 검토자에게 맡기고, 지적은 최종 보고서에 처리와 함께 적는다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_22_report.md`. 남은 일에 결과 전체 메모리 상한, `COPY … TO STDOUT` 표시, 트랜잭션 안이 아니면 오래 열린 결과를 취소로 닫기(#35 뒤)를 후속 제안으로 넣는다.
- [ ] **3. 커밋**: `Task #22: 최종 보고서`
- [ ] **4. G4 게이트에서 멈추고 승인을 요청한다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **5. push와 PR 생성**: PR 템플릿을 따르고, 측정값을 넣고, `closes #22`로 끝낸다.
- [ ] **6. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **7. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
