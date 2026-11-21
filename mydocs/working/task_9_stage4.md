# Task #9 4단계 보고서: 취소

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

- **`crates/app/src/query_state.rs`**
  - 변형 둘
    - `Cancelling { run, received }`: 취소를 보냈고 응답을 기다린다.
    - `Cancelled { received }`: 취소됐고 받은 행은 남는다.
  - `request_cancel`: 실행 중·받는 중 → 취소 중. 취소 중은 그대로다(다시 누를 수 있다).
  - `can_cancel`: 실행 중, 더 받을 것이 있는 받는 중, 취소 중
  - `on_event` 추가
    - 취소 중에 `Closed`나 `Failed { Cancelled }` → 취소됨
    - 다른 에러 → 실패
    - `Command` → 명령 완료(쿼리가 먼저 끝났으면 변경은 이미 반영됐다)
    - 열·행·끝 → 그대로
  - 문구: "취소 중…", "취소됨(n행 받음)"
- **`crates/app/src/result_panel.rs`**
  - 상태 줄 옆에 취소 버튼(`cancel-query`). `can_cancel()`일 때만 그린다.
  - `cancel()`: 같은 처리 안에서 상태를 "취소 중"으로 바꾸고 다시 그리기를 요청한다.
    - 처음 누르면 취소를 보내고 결과를 닫는다.
    - 취소 중에 다시 누르면 취소만 다시 보낸다.
  - 취소 중에 온 열과 행은 표에 붙이지 않는다.
- **창을 닫을 때**: 따로 코드를 더하지 않았다. 창이 닫히면 `MainView`와 `Session`이 버려지고, 1단계의 `Session::drop`이 실행 중인 쿼리를 취소한다. 테스트로 확인했다.

## 2. 계획과 달라진 점

- **`on_event`에 "취소 중에는 열·행·끝을 무시"하는 갈래를 따로 두지 않았다.** 맨 끝의 "그대로" 갈래와 같아 pedantic `match_same_arms`가 걸렸다. 앞 갈래들이 `Cancelling`을 잡지 않으므로 동작은 같다. 주석으로 남겼다.
- **실제 앱에서 취소를 확인하는 일은 5단계로 옮겼다.** 수행계획서 6절은 4단계에서 실제 앱(로컬 Docker)으로 확인한다고 적었다. 구현계획서는 이를 5단계 `check_cancel.ps1`(측정 모드)로 옮겼다. 같은 측정을 두 번 하지 않으려는 것이다.

## 3. 테스트와 확인 결과

**RED**: `cargo test -p dadb-app --no-run`

```
error[E0599]: no method named `can_cancel` found for enum `QueryState` in the current scope
error[E0599]: no method named `request_cancel` found for enum `QueryState` in the current scope
error[E0599]: no variant named `Cancelled` found for enum `QueryState`
error[E0599]: no variant named `Cancelling` found for enum `QueryState`
```

**GREEN**: `cargo test -p dadb-app`

```
test main_view::tests::closing_window_cancels_running_query ... ok
test main_view::tests::clicking_cancel_shows_cancelling_on_next_frame ... ok
test main_view::tests::cancel_can_be_pressed_again ... ok
test main_view::tests::cancelled_query_keeps_received_rows ... ok
test main_view::tests::cancel_button_appears_only_while_running ... ok
test query_state::tests::can_cancel_only_while_running_or_streaming_more ... ok
test query_state::tests::cancel_request_moves_to_cancelling ... ok
test query_state::tests::cancel_status_texts ... ok
test query_state::tests::cancelling_ignores_chunks_and_ends_cancelled ... ok
test query_state::tests::command_after_cancel_is_command_done ... ok
test result: ok. 66 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.55s
```

- **"다음 프레임에 취소 상태"**(로드맵 합격 기준의 UI 쪽): `clicking_cancel_shows_cancelling_on_next_frame`이 확인한다. 클릭 직후 세션 응답을 기다리지 않은 상태에서 상태가 `Cancelling`이다. 바로 다음 `render_frame`에서 상태 줄(`query-status`)이 "취소 중…"이다. 실제 앱에서 걸리는 시간은 5단계에서 잰다.
- `cargo test --workspace`: 131개 통과, 1개 무시(측정용)
- `cargo clippy --workspace --all-targets -- -D warnings`, `--features frame-probe`: 경고 없음

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 5단계 취소 측정 모드(`cancel_probe`)는 `ResultPanel::cancel`을 버튼과 같은 처리로 부른다.
- 측정용 빌드의 가짜 적재는 5단계에서 실제 연결로 바꾸고 지운다.
