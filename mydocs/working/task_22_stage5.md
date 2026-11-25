# Task #22 5단계 보고서: 오래 열린 결과와 실행 시간

| 항목 | 값 |
|---|---|
| 이슈 | #22 |
| 브랜치 | `task/22-run-result-policy` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_22.md](../plans/task_22.md) |
| 구현계획서 | [task_22_impl.md](../plans/task_22_impl.md) |
| 작성일 | 2026-11-25 |
| 승인 | 2026-11-25 (G3, "ㄱㄱㄱ") |

## 1. 한 일

- **세션**(`session.rs`)
  - 세션 작업의 채널, 취소 문, 설정을 `Exchange`로 묶었다. 인자가 늘어 clippy `too_many_arguments`에 걸리지 않게 하려는 것이다.
  - `SessionOptions.idle_close`(기본 5분, `query_state::IDLE_CLOSE_MINUTES`)
  - **오래 열린 결과**: 마지막 문장의 결과가 열려 있는 동안 명령을 `timeout_at(마지막 묶음을 보낸 때 + idle_close)`으로 기다린다. 시간이 지나면 `IdleClosed`를 보내고 `drain`에 들어간다.
    - `drain`은 `tokio::select!`로 남은 행 받기(`CHUNK`)와 명령을 함께 기다린다. 결과가 끝나거나 에러면 끝낸다. 새 `Execute`가 오면 그때만 취소하고(`CancelGate::cancel`) 그 명령을 처리한다. `NextChunk`·`Close`는 버린다.
    - **취소하지 않고 받아서 버린다.** `BEGIN` 뒤라면 취소가 트랜잭션을 실패 상태로 만들기 때문이다(수행계획서 3.7절).
  - **실행 시간**: 첫 문장을 실제로 보낸 시각(취소를 기다린 시간 제외)부터 재고, 마지막 문장의 첫 응답(`Columns`·`Command`) 직전이나 어느 문장이든 `Failed` 직전에 `Timing { run, elapsed }`를 한 번 보낸다.
  - 모듈 문서 주석의 취소 경로 설명을 `CancelGate` 기준으로 고쳤다(2단계에서 바뀐 것).
- **실행 상태**(`query_state.rs`)
  - `QueryState::IdleClosed { received }`. 받는 중에 `IdleClosed`가 오면 이 상태가 되고, 취소 중이면 `Cancelled`가 된다.
  - `Elapsed { Unknown, Waiting, Took }`, `status_text(columns, progress, elapsed)`, `elapsed_text`, `waiting_text`
  - 문구: `1,000행 받음(더 있음, 5분 동안 더 받지 않으면 닫는다)`, `5분 동안 더 받지 않아 결과를 닫았다(1,000행만 보인다)`, 끝난 문구 뒤 ` · 35 ms`, 실행 중 `실행 중… 3초`(여러 문장이면 `문장 2/5 실행 중… 3초`)
- **결과 패널**: 실행을 보낸 시각(GPUI 실행기 시계)과 세션이 잰 시간을 든다. 첫 응답을 기다리는 동안 1초마다 다시 그리는 작업(`ticker`)을 띄우고, 응답이 오거나 실행이 끝나면 멈춘다.
- **가짜 드라이버**: `FakeState.read_rows`(받아서 버린 행 포함), `fake slow rows N`(묶음마다 50 ms)
- **app `Cargo.toml`**: tokio에 `macros` 기능(`select!`)

## 2. 계획과 달라진 점

- **ticker 테스트를 더했다**: `waiting_redraws_every_second_until_response`. 헤드리스 테스트의 `render_frame`은 알림과 상관없이 창을 그려서, 계획의 `running_status_counts_seconds`만으로는 ticker를 빼도 통과했다(변이 확인에서 찾음). 실제 앱은 알림이 없으면 다시 그리지 않는다. 새 테스트는 기다리는 동안 결과 패널이 1초마다 알리는지, 끝난 뒤 멈추는지 센다.
- **`fetch_restarts_idle_timer`의 시간**: 계획의 300/200/250 ms 대신 400/250/300 ms로 잡았다. 50 ms 여유는 느린 기계에서 흔들릴 수 있다.
- **실행 시간을 붙이는 문구**: 받는 중·완료·실패·취소됨에만 붙이고, 오래 열린 결과를 닫은 문구에는 붙이지 않는다. 닫힘 문구에 첫 응답 시간이 붙으면 헷갈린다.
- **`CLOSE_WAIT`은 6단계에서 더한다**(쓰는 곳이 없어 `dead_code`).
- **기존 테스트 기대값을 새 동작에 맞췄다**
  - 3단계 묶음 실행 테스트 둘(`batch_runs_in_order_and_reports_last_result`, `batch_stops_at_first_error`): 응답 앞에 `Timing`이 온다.
  - 세션 테스트의 `next_event`는 `Timing`도 건너뛴다.
  - 화면 테스트 도우미 `status_line`은 끝의 실행 시간(` · 35 ms`, ` · 1.23초`)을 떼고 돌려준다. 시간까지 보는 테스트는 `status_line_raw`를 쓴다.
  - `ctrl_enter_runs_sql_and_shows_first_chunk`, `status_texts`의 받는 중 문구에 닫힘 안내가 붙었다.

## 3. 테스트와 확인 결과

**새 테스트**
- `session.rs`: `idle_result_is_closed_and_drained`, `idle_close_drains_without_cancel`, `fetch_restarts_idle_timer`, `execute_during_drain_runs_after_cancel`, `timing_precedes_first_response`
- `query_state.rs`: `elapsed_text_units`, `waiting_text_units`, `status_with_timing`, `idle_close_ends_streaming`
- `main_view.rs`: `running_status_counts_seconds`, `waiting_redraws_every_second_until_response`, `finished_status_shows_elapsed`

**RED 확인**: 테스트를 먼저 쓰고 돌렸다. 새 이름이 없어 컴파일 에러로 실패했다(`no variant named IdleClosed`, `no variant named Timing`, `struct SessionOptions has no field named idle_close`, `no field read_rows`, `unresolved imports super::Elapsed …` 등 35개).

**변이 확인**: 하나씩 바꾸고 돌렸다. 되돌린 뒤 모두 통과한다.

```
# 오래 열린 결과를 닫을 때 취소도 보냄
test session::tests::idle_close_drains_without_cancel ... FAILED
# 묶음을 보낸 뒤 닫는 시간을 다시 재지 않음
test session::tests::fetch_restarts_idle_timer ... FAILED
# ticker를 띄우지 않음
test main_view::tests::running_status_counts_seconds ... ok            ← 잡지 못함(2절)
test main_view::tests::waiting_redraws_every_second_until_response ... FAILED   (알림 0회)
```

**흔들림 확인**: `cargo test -p dadb-app`를 3번 돌려 모두 181개 통과했다.

**전체 확인**

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings                        → 통과
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → 통과
cargo test --workspace                                                       → 모두 통과, 실패 0
  app 181(+1 무시), config 52, core 60(+1 무시), 드라이버 단위 33, 드라이버 목록 1
  드라이버 통합: 취소 8, 연결 7, 쿼리 15, 읽기 전용 4, 스트리밍 6(+2 무시), TLS 16, 타입 7
cargo test -p dadb-app --features frame-probe                                → 206 통과(+1 무시)
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 6단계: 창을 닫을 때 `SessionHandle::cancel_and_wait`(+ `CancelGate::wait_idle`)과 `CLOSE_WAIT`을 더한다. 닫는 중 상태 줄 `취소를 보내는 중…`도 결과 패널에 둔다.
- 7단계: 실제 앱에서 실행 중 시간 표시(1초마다 바뀌는지)를 본다. tokio `macros` 기능을 더한 뒤의 실행 파일 크기를 기록한다.
