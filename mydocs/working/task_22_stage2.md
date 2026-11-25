# Task #22 2단계 보고서: 취소를 실행에 묶기

| 항목 | 값 |
|---|---|
| 이슈 | #22 |
| 브랜치 | `task/22-run-result-policy` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_22.md](../plans/task_22.md) |
| 구현계획서 | [task_22_impl.md](../plans/task_22_impl.md) |
| 작성일 | 2026-11-25 |
| 승인 | 2026-11-25 (G3, "진행해줘") |

## 1. 한 일

- **core** `CancelHandle::reset(&self)`: 취소 요청 표시를 지운다. 세션이 문장을 시작하기 직전에 부른다. `Connection::execute`는 더 지우지 않는다(M-3).
- **PostgreSQL 드라이버**: `PgCancelHandle::reset`을 trait 메서드로 옮기고, `execute` 첫 줄의 `reset()`을 지웠다.
- **app `cancel_gate.rs`(새 파일)**: `CancelGate`와 `Begin::{Go, Cancelled, Closed}`
  - `cancel(run)`: `run` 이하를 취소된 것으로 기록한다. 그 실행이 지금 문장을 실행 중일 때만 서버에 보낸다(나가 있는 수 +1, 끝나면 −1과 알림).
  - `begin(run, wait)`: 나가 있는 취소가 0이 될 때까지 최대 `wait` 기다린다. 닫혔으면 `Closed`, 취소된 실행이면 `Cancelled`, 아니면 같은 잠금 안에서 `reset()` 뒤 "실행 중 = run"으로 두고 `Go`
  - `end()`, `close()`(세션을 버림: 실행 중이면 취소, 이 뒤로는 `Closed`)
- **app 세션**
  - `RunId`에 `PartialOrd, Ord`를 더했다.
  - `SessionOptions { cancel_wait }`(기본 5초), `connect(driver, config, options)`
  - 세션 작업은 `Execute`마다 `begin`으로 시작하고, 문장(결과 스트림 포함)이 끝나면 `end`를 부른다. `Cancelled`면 보내지 않고 `Failed(Cancelled)`를 보낸다.
  - `Session`의 `busy`를 없애고 `Drop`에서 `gate.close()`를 부른다. 줄 서 있던 `Execute`는 실행하지 않는다(M-2).
  - `SessionHandle::cancel(run)`(인자가 늘었다)
- **app 화면**
  - 결과 패널의 취소와 다시 실행이 `cancel(run)`을 부른다. 다시 실행은 지금처럼 `cancel(이전)`, `close(이전)`, `execute(새)`를 보내고, 순서는 세션의 `begin`이 지킨다.
  - 세션 작업이 끝나 이벤트 채널이 닫히면 `MainView::on_session_ended(연결 번호)`를 부른다. 지금 연결을 아직 쥐고 있을 때만 연결 상태와 실행 상태를 `연결 작업이 예기치 않게 끝났다. 다시 연결한다`로 실패시킨다(M-4). `ResultPanel::session_failed`, `query_state::SESSION_ENDED_TEXT`
- **가짜 드라이버**: `FakeState.log`(`execute:{sql}`, `reset`, `cancel-start`, `cancel-end`), `FakeState.cancel_delay`(`Duration::MAX`면 닿지 않음), `fake panic`

## 2. 계획과 달라진 점

- **`cancel_and_wait`·`wait_idle`은 6단계, `SessionOptions.idle_close`는 5단계에서 더한다.** 이번 단계에는 쓰는 곳이 없어 `dead_code`가 `-D warnings`에 걸린다. 이름과 시그니처는 계획 그대로다.
- **화면 테스트 도우미를 고쳤다.** 이번 변경으로 "세션이 문장을 시작하기 전에 누른 취소는 서버에 보내지 않고 그 실행을 건너뛴다"가 정상 동작이 됐다. 그래서 취소 요청 수를 세는 테스트가 타이밍에 따라 흔들릴 수 있다.
  - `start_sleep`, `start_write_sleep`이 가짜 드라이버가 그 문장을 실제로 실행하기 시작할 때까지 기다린다(`wait_executing`). 이 도우미를 쓰는 테스트 13개의 인자가 늘었다.
  - `rerun_cancels_previous_and_shows_new_result`도 첫 실행이 시작된 뒤 다시 실행한다.
  - `cancel_can_be_pressed_again`은 처음에 실패했다. 가짜 드라이버는 첫 취소에 바로 깨어나서, 두 번째를 누를 때는 실행 중인 문장이 없어 보낼 곳이 없었다. 이 테스트가 보려는 것은 "아직 실행 중일 때 다시 누르면 다시 보낸다"이므로, 첫 취소가 닿는 데 300 ms 걸리게 하고 그 사이에 두 번째를 누르게 했다.
- **가짜 드라이버의 취소**는 `cancel_delay`만큼 기다린 뒤 `fake sleep`을 깨운다. 서버가 취소 요청을 받은 때를 흉내 낸 것이다.

## 3. 테스트와 확인 결과

**새 테스트**
- `cancel_gate.rs`: `cancel_before_begin_skips_run`, `cancel_while_executing_sends_once`, `cancel_after_end_sends_nothing`, `next_begin_waits_for_cancel`, `rapid_reruns_wait_for_every_cancel`, `begin_waits_at_most_cancel_wait`, `reset_comes_before_cancel_of_same_run`, `close_cancels_executing_and_refuses_begin`
- `session.rs`: `rerun_waits_for_cancel_before_next_execute`, `dropping_session_skips_queued_execute`, `session_panic_closes_events`
- `main_view.rs`: `session_panic_shows_failed_connection`
- 드라이버 통합 `tests/cancel.rs`: `cancel_flag_is_cleared_only_by_reset`, `cancel_before_next_query_does_not_hit_it`

**RED 확인**
- 테스트를 먼저 쓰고 돌렸다. 새 이름이 없어 컴파일 에러로 실패했다(`unresolved imports super::Begin, super::CancelGate`, `method reset is not a member of trait CancelHandle`, `this function takes 2 arguments but 3 arguments were supplied` 등).
- M-3은 동작으로도 확인했다. trait에 `reset`만 더하고 `execute`가 표시를 지우는 지금 동작을 둔 채 돌렸다.

```
test cancel_flag_is_cleared_only_by_reset ... FAILED
Err(Server(ServerError { sqlstate: "57014", message: "canceling statement due to statement timeout", detail: None, hint: None, position: None }))
test result: FAILED. 7 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 14.14s
```

**경합 재현 기록**(구현계획서 2단계 3번): `cancel_before_next_query_does_not_hit_it`에서 취소를 `tokio::spawn`으로 보내고 기다리지 않게 바꿨다. 20회로는 드물어 200회로 늘렸다. **200회 가운데 12회(6%) 새 쿼리가 멈췄다.** 9회는 `Cancelled`(취소 표시가 `reset` 뒤에 켜져 사용자 취소로 보임), 3회는 `Server(57014, "canceling statement due to user request")`였다. 확인한 뒤 되돌렸다.

```
      9 Cancelled
      3 Server(57014)
85 89 93 97 102 110 137 141 155 166 170 192   (멈춘 회차)
```

되돌린 테스트(취소 요청이 끝난 뒤 다음 쿼리)는 20회 모두 통과한다. 취소 요청 대기(로컬 컨테이너, 디버그 빌드): 중앙값 4.8 ms, 최대 12.2 ms. 7단계에서 release로 다시 잰다.

**변이 확인**(구현계획서 2단계 6번): `begin`이 나가 있는 취소를 기다리지 않게(`if true || …`) 바꾸고 돌렸다. 되돌린 뒤 모두 통과한다.

```
test cancel_gate::tests::next_begin_waits_for_cancel ... FAILED
test cancel_gate::tests::begin_waits_at_most_cancel_wait ... FAILED
test cancel_gate::tests::rapid_reruns_wait_for_every_cancel ... FAILED
test session::tests::rerun_waits_for_cancel_before_next_execute ... FAILED
test result: FAILED. 5 passed; 4 failed; 0 ignored; 0 measured; 145 filtered out; finished in 0.06s
```

**흔들림 확인**: 도우미를 고친 뒤 `cargo test -p dadb-app`를 4번 돌려 모두 153개 통과했다.

**전체 확인**

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings                        → 통과
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → 통과
cargo test --workspace                                                       → 모두 통과, 실패 0
  app 153(+1 무시), config 52, core 60(+1 무시), 드라이버 단위 33, 드라이버 목록 1
  드라이버 통합: 취소 8, 연결 7, 쿼리 12, 읽기 전용 4, 스트리밍 4(+2 무시), TLS 16, 타입 7
cargo test -p dadb-app --features frame-probe                                → 178 통과(+1 무시)
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계 묶음 실행은 문장마다 `begin`/`end`를 부른다. 한 실행의 둘째 문장부터는 그 실행이 취소됐으면 `Cancelled`로 멈춘다.
- 화면 테스트에서 취소 요청 수를 셀 때는 `wait_executing`으로 문장이 시작된 뒤에 누른다.
- 7단계 아키텍처 문서: 그림의 "취소 버튼 ── CancelHandle(세션을 거치지 않음)"과 취소 경합 설명을 `CancelGate` 기준으로 고친다.

> **7단계에서 보완했다.** 실제 앱 확인에서 다시 실행 경합이 20회 모두 남았다. tokio-postgres의 `cancel_query`는 취소 패킷을 쓰고 닫기만 하고 돌아와, "취소 요청이 끝남"이 "서버가 처리함"을 뜻하지 않았다. 이 단계의 통합 테스트는 TLS 시도(`Prefer`) 연결이라 SSLRequest 왕복에 그 틈이 가려졌다. 드라이버가 본 연결의 TCP를 직접 맺어 붙은 주소로 취소를 보내고 서버가 연결을 닫을 때까지 기다리게 고쳤다. 원인과 확인은 [7단계 보고서](task_22_stage7.md) 2절에 있다.
