# Task #9 1단계 보고서: 드라이버 등록과 tokio 세션

| 항목 | 값 |
|---|---|
| 이슈 | #9 |
| 브랜치 | `task/9-wire-driver-verdict` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_9.md](../plans/task_9.md) |
| 구현계획서 | [task_9_impl.md](../plans/task_9_impl.md) |
| 작성일 | 2026-11-21 |
| 승인 | 작업지시자 지시 "쭉 진행"(2026-11-21)으로 G3에서 멈추지 않음 |

## 1. 한 일

- **`crates/drivers/registry`** (새 크레이트 `dadb-drivers`)
  - 기능 `postgres`(기본으로 켬)가 `dadb-driver-postgres`를 켠다.
  - `drivers() -> Vec<Box<dyn Driver>>`가 켜진 드라이버를 돌려준다.
  - 워크스페이스 멤버에 더했다.
- **`crates/app/src/runtime.rs`**
  - `spawn`: 첫 호출 때 tokio 멀티 스레드 런타임(작업 스레드 2, 이름 `dadb-db`)을 만든다. 두 스레드가 동시에 만들려 할 때를 막으려고 잠금을 하나 둔다. 진 쪽 런타임을 비동기 문맥에서 버리면 tokio가 패닉하기 때문이다.
  - `DbTask<T>`: GPUI에서 기다릴 수 있는 future다. 버리면 tokio 작업도 중단한다.
  - `spawn_detached`: 결과를 기다리지 않는 작업(취소 요청)에 쓴다.
- **`crates/app/src/session.rs`**
  - `RunId`, `SessionEvent`(`Columns`, `Chunk`, `End`, `Command`, `Failed`, `Closed`), 비공개 명령(`Execute`, `NextChunk`, `Close`)
  - `connect(driver, config)`: tokio에서 연결하고 세션 작업을 띄운다.
  - `Session`: 연결 하나의 주인이다. 실행 중이거나 결과를 열고 있을 때 버리면 취소를 보낸다.
  - `SessionHandle`: 약한 송신자와 취소 핸들을 든다. `execute`, `next_chunk`, `close`, `cancel`
  - 세션 작업: 열린 결과를 받는 함수 안에서 연결의 빌림이 끝나게 짰다. 지금 실행이 아닌 `NextChunk`와 `Close`는 무시한다.
- **`crates/app/src/fake_driver.rs`** (테스트 전용): 구현계획서 1단계의 SQL 동작과 연결 동작. 연결 횟수와 취소 횟수를 센다.
- **의존성**
  - app: `dadb-drivers`, `tokio`(`rt-multi-thread`, `sync`, `time`)
  - app dev: `tokio`(`macros`), `async-trait`
  - 새로 받은 크레이트는 없다(`Cargo.lock`은 경로 의존성만 늘었다).

## 2. 계획과 달라진 점

- **`spawn_detached`를 더했다.** 취소 요청은 결과를 기다리지 않는다. `DbTask`는 버리면 작업을 중단하므로 기다리지 않는 쪽 함수가 따로 필요했다. 테스트 `detached_work_keeps_running`을 더했다.
- **`Close`도 실행 번호를 본다.** 구현계획서는 `NextChunk`만 실행 번호를 보게 했다. 이전 실행에 보낸 늦은 `Close`가 새 결과를 닫지 않게 `Close`도 지금 실행과 같을 때만 처리한다.
- **`dadb-drivers`의 lint 예외.**
  - 드라이버마다 cfg로 한 줄씩 넣는 구조라 `vec_init_then_push`와(기능을 다 끄면) `unused_mut`가 걸린다.
  - 기능에 따라 걸리기도 하고 안 걸리기도 해서 지침 8절대로 이유를 단 `allow`를 썼다.
  - 배열 원소에 cfg를 다는 방식은 stable Rust에서 안 된다.
  - 기능을 끈 빌드에서는 테스트 모듈도 끈다.
- **`session` 모듈에 `#[cfg_attr(not(test), expect(dead_code))]`를 임시로 달았다.** 2단계에서 화면에 이으면 이 기대가 어긋나 경고가 나므로, 그때 지운다.

## 3. 테스트와 확인 결과

**RED**
- `cargo test -p dadb-drivers` → `unresolved import super::drivers`
- `cargo test -p dadb-app --no-run` → `unresolved imports super::RunId, super::Session, super::SessionEvent, super::connect`, `super::spawn, super::spawn_detached`

**GREEN**: `cargo test -p dadb-app -- runtime:: session::`

```
test runtime::tests::spawned_future_runs_on_tokio ... ok
test session::tests::server_error_is_reported_with_run ... ok
test session::tests::command_reports_rows_affected ... ok
test session::tests::connect_rejects_wrong_password_without_leaking_it ... ok
test session::tests::cancel_while_executing_reports_cancelled ... ok
test session::tests::close_releases_stream_and_next_execute_runs ... ok
test session::tests::execute_streams_columns_then_chunks_until_end ... ok
test session::tests::dropping_busy_session_sends_cancel ... ok
test runtime::tests::detached_work_keeps_running ... ok
test runtime::tests::dropping_task_aborts_tokio_work ... ok
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 22 filtered out; finished in 0.42s
```

- `cargo test -p dadb-drivers`: `postgres_is_registered_by_default` 통과
- `cargo test --workspace`: 97개 통과, 1개 무시(측정용)
- `cargo clippy --workspace --all-targets -- -D warnings`: 경고 없음
- `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 경고 없음
- `cargo clippy -p dadb-drivers --all-targets --no-default-features -- -D warnings`: 경고 없음

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 2단계는 `session::connect`를 GPUI 작업에서 기다린다. 연결 버튼의 헤드리스 테스트에는 `allow_parking`과 `settle`이 필요하다(공통 제약).
- `main.rs`의 `session` 모듈 `expect(dead_code)`를 지운다.
