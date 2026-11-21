# Task #9 3단계 보고서: 실행과 결과 표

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

- **`crates/app/src/query_state.rs`** (새 파일, 순수 함수)
  - `QueryState`: `Idle`, `NotConnected`, `Running`, `Streaming { received, more, fetching }`, `Done`, `CommandDone`, `Failed { message, position }`
  - `on_event`: 구현계획서 3단계 표대로 상태를 바꾼다. 지금 실행이 아닌 이벤트는 무시한다.
  - `fetch_requested`, `wants_more`, `active_run`, `status_text`
  - `query_error_text`: `_` 갈래 없음. `Unexpected`는 "드라이버가 처리하지 못한 SQL입니다(예: 매개변수 $1, COPY)"
  - `line_col`: PostgreSQL 위치(1부터, 글자)를 에디터 위치(0부터 줄·글자)로 바꾼다.
  - `with_commas`(결과 표에서 옮김), `CHUNK_ROWS = 1,000`, `LOAD_MORE_THRESHOLD = 500`
- **`crates/app/src/result_panel.rs`**
  - delegate가 실행 상태, `SessionHandle`, `FetchMode`를 든다.
  - `has_more`/`load_more_threshold`/`load_more`로 표 끝에서 500행 남으면 다음 1,000행을 요청한다. 요청 중에는 다시 요청하지 않는다.
  - `ResultPanel::run`: 이전 실행이 받는 중이면 취소하고 닫는다. 그 뒤 새 실행을 보내고 표를 비운 다음 맨 위로 옮긴다.
  - `handle_event`: 지금 실행의 이벤트만 받는다. `Columns`면 표 열을 다시 만들고, `Chunk`면 붙인다. `FetchMode::All`이면 다음 묶음을 바로 요청한다.
  - 상태 줄을 `Label`(`query-status`)로 그린다. 표가 바뀌면(`load_more`) 상태 줄도 다시 그린다.
  - 가짜 적재(`start_fake_load`)는 `frame-probe` 기능 안으로 옮겼다. 측정용 빌드만 쓰고 5단계에서 지운다.
- **`crates/app/src/main_view.rs`**
  - `run(sql, mode)`: 연결이 없으면 "먼저 연결한다", 있으면 실행 번호를 하나 늘려 결과 표에 넘긴다. Ctrl+Enter는 `OnScroll`이다.
  - 세션 이벤트를 결과 표로 넘긴다.
    - 서버 에러에 위치가 있으면 그 실행의 SQL로 위치를 세어 에디터 커서를 옮긴다.
    - 연결이 끊기면 세션을 버리고 "연결 안 됨"으로 바꾼다.
  - 커서를 옮기려면 창이 필요해 연결과 이벤트 작업을 `subscribe_in`·`spawn_in`·`update_in`으로 바꿨다.
- **`crates/app/src/sql_editor.rs`**: `text`를 테스트 밖에서도 쓴다. `move_cursor_to`, 테스트용 `cursor`
- **`crates/app/src/session.rs`**
  - `SessionEvent::run()`
  - 요청보다 적게 온 묶음 뒤에는 바로 `End`를 보낸다(아래 2절).
- **`crates/app/src/main.rs`**: `fake_result`는 테스트와 측정용 빌드에서만 컴파일한다. `session`의 임시 `expect(dead_code)`를 지웠다.
- **`crates/app/src/scroll_probe.rs`**: 적재가 끝났는지 `QueryState::Done`으로 본다.

## 2. 계획과 달라진 점

- **`QueryState::NotConnected`를 더했다.** 연결 없이 Ctrl+Enter를 누른 경우를 상태 하나로 두어 상태 줄 문구("먼저 연결한다")도 `status_text`가 한 곳에서 만든다.
- **요청보다 적게 온 묶음 뒤에는 세션이 바로 `End`를 보낸다.**
  - `next_chunk`는 `max_rows`행이 모이거나 결과가 끝나면 돌려준다는 약속이 있다(core). 그래서 적게 왔으면 끝이다.
  - 세션이 한 번 더 `next_chunk`를 불러 `End`를 확인한다. 그래서 작은 결과(10행)가 다음 요청을 기다리지 않고 바로 "10행 × 20열"이 된다.
  - 테스트 `small_result_is_done_at_once`를 더했다.
- **열이 바뀌면 표의 `refresh`를 부른다.** 처음 구현에서 빠져 머리글과 셀이 그려지지 않았다(`dragging_...`, `only_visible_cells_are_converted` 실패). `Columns`를 받을 때 표가 열 정의를 다시 만들게 했다.
- **`MainView`의 연결·이벤트 작업에 창을 넘긴다.** 서버 에러 위치로 에디터 커서를 옮기려면 창이 필요하다.

## 3. 테스트와 확인 결과

**RED**: `cargo test -p dadb-app --no-run`

```
error[E0432]: unresolved import `crate::result_panel::FetchMode`
error[E0432]: unresolved imports `crate::query_state::CHUNK_ROWS`, `crate::query_state::QueryState`
error[E0432]: unresolved imports `super::QueryState`, `super::line_col`, `super::query_error_text`
error[E0599]: no method named `cursor` found for reference `&SqlEditor` in the current scope
error[E0599]: no method named `run` found for mutable reference `&mut MainView` in the current scope
error[E0599]: no method named `state` found for reference `&ResultPanel` in the current scope
```

첫 실행: 54개 통과, 2개 실패(열을 바꾼 뒤 `refresh`가 빠짐, 2절). 고친 뒤 GREEN.

**GREEN**: `cargo test -p dadb-app`

```
test query_state::tests::command_is_command_done ... ok
test query_state::tests::end_is_done_with_row_count ... ok
test query_state::tests::events_of_old_run_are_ignored ... ok
test query_state::tests::failed_keeps_message_and_position ... ok
test query_state::tests::fetch_requested_blocks_wants_more_until_chunk ... ok
test query_state::tests::line_col_counts_characters_not_bytes ... ok
test query_state::tests::query_error_texts ... ok
test query_state::tests::running_then_columns_and_chunk_is_streaming ... ok
test query_state::tests::status_texts ... ok
test query_state::tests::with_commas_groups_thousands ... ok
test main_view::tests::command_shows_rows_affected ... ok
test main_view::tests::ctrl_enter_runs_sql_and_shows_first_chunk ... ok
test main_view::tests::ctrl_enter_without_connection_asks_to_connect ... ok
test main_view::tests::lost_connection_returns_to_disconnected ... ok
test main_view::tests::rerun_cancels_previous_and_shows_new_result ... ok
test main_view::tests::scrolling_near_end_requests_next_chunk_once ... ok
test main_view::tests::server_error_moves_cursor_to_position ... ok
test main_view::tests::small_result_is_done_at_once ... ok
...
test result: ok. 56 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.59s
```

- 옮긴 기존 테스트(`only_visible_cells_are_converted`, `far_rows_show_their_own_values`, `rerun_scrolls_back_to_top`, `dragging_...`)도 실제 흐름(연결 → 실행)으로 통과한다.
- `cargo test --workspace`: 121개 통과, 1개 무시(측정용)
- `cargo test -p dadb-app --features frame-probe`: 64개 통과
- `cargo clippy --workspace --all-targets -- -D warnings`, `--features frame-probe`: 경고 없음

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 4단계는 `QueryState`에 `Cancelling`, `Cancelled`를 더한다. 위의 `settled` 도우미(테스트)와 `active_run`도 함께 고친다.
- 다시 실행할 때의 취소는 이미 보낸다(`ResultPanel::run`). 4단계는 취소 버튼과 "취소 중" 상태를 더한다.
- 알려진 경합: 이전 쿼리가 막 끝난 뒤 도착한 취소가 새 쿼리를 멈출 수 있다(#8 아키텍처 "취소 경합"). 받는 중이던 결과를 다시 실행할 때만 생기고, 그때 새 쿼리는 서버 에러(57014)로 보인다. 판정 문서에 적는다.
