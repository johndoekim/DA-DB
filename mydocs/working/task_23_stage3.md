# Task #23 3단계 보고서: 정렬과 열 옮기기

| 항목 | 값 |
|---|---|
| 이슈 | #23 |
| 브랜치 | `task/23-result-table-features` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_23.md](../plans/task_23.md) |
| 구현계획서 | [task_23_impl.md](../plans/task_23_impl.md) |
| 작성일 | 2026-11-26 |
| 승인 | 2026-11-26 (G3, "응 그렇게 진행해줘 추천대로". 큰 결과의 정렬은 C안(백그라운드 정렬)으로 정하고 3단계 보완으로 넣음). 보완(6절)은 2026-11-26 G3, "승인 후 진행해줘" |

## 1. 한 일

**정렬**(수행계획서 3.2절, `result_panel.rs`)
- 열 정의에 `.sortable()`을 붙였다. 머리글의 정렬 아이콘을 누르면 GPUI Kit이 내림차순 → 오름차순 → 원래 순서로 돌리며 delegate의 `perform_sort`를 부른다.
- delegate는 값을 옮기지 않고 `row_order: Option<Vec<u32>>`(보이는 행 → 받은 행 번호)를 둔다. 순서는 1단계의 `ResultRows::sorted_order`가 만든다. 원래 순서로 돌리면 배열을 버린다.
- 정렬한 동안에는 `has_more`가 `false`라 스크롤해도 다음 묶음을 요청하지 않는다. 원래 순서로 돌리면 다시 이어 받는다.
- 정렬하기 전에 요청해 둔 묶음이 정렬한 뒤에 오면 붙이고 다시 정렬한다(`resort`).
- 더 받을 행이 남은 결과를 정렬했으면 `tab-status`에 `받은 1,000행만 정렬했다. 원래 순서로 돌리면 이어 받는다`를 보인다. 마지막 결과에만 보인다(2절).
- 새 결과(`set_rows`)가 오면 정렬과 행 순서를 비운다. GPUI Kit도 열 정의를 다시 읽어 정렬 아이콘이 처음으로 돌아간다.

**열 옮기기**(수행계획서 3.3절)
- 표의 열 옮기기를 켰다(`col_movable(false)`를 지움). GPUI Kit이 머리글을 옮기며 delegate의 `move_column`을 부르면, delegate가 `col_order`(보이는 열 → 결과 열)와 글자 수 배열을 같은 방식으로 옮긴다.
- 셀, 머리글, 정렬, 글자 수가 모두 보이는 번호를 `col_order`로 바꿔 찾는다. 열 정의의 키는 결과 열 번호(`col-{결과 열}`)라 옮겨도 같다.
- 새 결과가 오면 원래 열 순서와 처음 너비로 돌아간다.

**열 너비 글자 수**(#7 M-3)
- `ColumnWidthsChanged` 구독을 지우고, 표가 다시 그려질 때마다(`observe`) `TableState::col_width`로 지금 너비를 읽어 `sync_widths`로 맞춘다. 끄는 동안에도 너비가 바뀌므로 마우스를 놓기 전에 글자가 늘어난다.
- `sync_widths`는 글자 수가 바뀌었을 때만 `true`를 돌려주고, 그때만 표를 다시 그리게 해 되풀이되지 않는다. 열 수가 다르면(열 정의를 다시 만들기 전) 아무것도 하지 않는다.

**그 밖**
- `render_td`가 셀을 한 번만 찾는다(`value_at`). #7 M-8의 "`render_td`가 셀을 두 번 찾는다"도 함께 고쳤다. `display_cell`과 `column_info`는 테스트에서만 쓴다.
- 가짜 드라이버: `FakeState.chunk_requests`(묶음 요청 횟수), `fake held rows N`(첫 묶음 뒤의 묶음을 `FakeState.release`까지 붙잡음)

## 2. 계획과 달라진 점

- **#9 M-6 테스트를 화면 테스트에서 delegate·세션 테스트로 옮겼다.**
  - 계획의 `fetch_in_flight_is_not_requested_again`(헤드리스)는, 요청 중 조건을 일부러 지우면 실패하지 않고 멈췄다. 표가 그릴 때마다 `load_more` → 요청 → 다시 그리기가 되풀이되어 `run_until_parked`가 돌아오지 않는다.
  - 그래서 `request_while_fetching_sends_nothing`(`result_panel.rs`, tokio 테스트)로 바꿨다. 가짜 드라이버로 세션을 열고, 다음 묶음이 붙잡혀 있는 동안 delegate의 `request_more`를 세 번 부른다. 묶음을 놓아준 뒤 드라이버가 받은 요청이 두 번(첫 묶음, 다음 묶음)인지 본다.
  - 조건을 지우면 3 ≠ 2로 실패한다(3절).
- **`fake held rows`를 더했다**: `fake slow rows`(묶음마다 50 ms)로는 테스트를 병렬로 돌리는 부하에서 묶음이 확인 전에 와 버려 "요청 중" 상태를 잡지 못할 때가 있었다.
- **#7의 기존 테스트 하나를 고쳤다**: `dragging_a_column_header_keeps_headers_with_their_data`는 열 옮기기가 꺼져 있어 끌어도 그대로인지 봤다. 이제 끌면 머리글과 셀이 함께 옮겨 가는지 본다. 같은 것을 보던 새 테스트(`dragging_header_moves_column`)는 지웠다.
- **받은 행만 정렬 안내는 마지막 결과에만 보인다**: 앞 문장 탭은 이어 받을 행이 없어 "원래 순서로 돌리면 이어 받는다"가 맞지 않는다. 구현계획서의 "앞 탭을 볼 때는 그 탭 문구 뒤에 ` · `로 잇는다"는 적용하지 않았다.
- **열 너비 끄기 테스트가 헤드리스로 됐다**: 계획은 안 되면 6단계 실제 앱 확인으로 옮긴다고 했다. 메모 열이 보이게 옆으로 스크롤한 뒤, 머리글 오른쪽 경계를 마우스로 누르고 끌어(놓지 않음) 확인했다.

## 3. 테스트와 확인 결과

**새 테스트**
- `result_panel.rs`: `sort_maps_rows_and_restores`, `moved_column_draws_its_cells`, `sort_and_widths_follow_moved_column`, `sync_widths_reports_change_once`, `request_while_fetching_sends_nothing`(#9 M-6)
- `main_view.rs`(헤드리스): `sorting_partial_result_stops_fetching_until_unsorted`, `chunk_requested_before_sort_is_merged`, `new_run_clears_sort_and_column_order`, `dragging_column_border_updates_text_before_release`(#7 M-3). 정렬은 실제 정렬 아이콘(`icon-sort`)을 눌러서, 열 옮기기는 머리글을 끌어서 한다.
- 고친 테스트: `dragging_a_column_header_keeps_headers_with_their_data`(2절), `wider_column_shows_more_text`(`set_column_widths` → `sync_widths`)

**RED 확인**: 테스트를 먼저 쓰고 돌렸다.

```
error[E0599]: no method named `apply_sort` found for struct `ResultTableDelegate` in the current scope (5곳)
error[E0599]: no method named `column_info` found for ... `ResultTableDelegate` (4곳)
error[E0599]: no method named `reorder_column` found for struct `ResultTableDelegate` in the current scope (3곳)
error[E0599]: no method named `sync_widths` found for struct `ResultTableDelegate` in the current scope (5곳)
error[E0609]: no field `chunk_requests` on type `std::sync::Arc<FakeState>`
error: could not compile `dadb-app` (bin "dadb-app" test) due to 18 previous errors
```

구현 뒤 첫 실행에서 넷이 실패했다. 고친 내용은 다음과 같다.
- "요청 중" 확인 둘: GPUI Kit이 `load_more`를 작업으로 불러 프레임을 그린 직후에는 아직 요청 전이었다. 스크롤 도우미에 `run_until_parked`를 더했다. 그 뒤에도 병렬 실행에서 가끔 묶음이 먼저 와서 `fake held rows`로 바꿨다.
- 열 옮기기 기존 테스트: 2절
- 열 너비 끄기: 메모 열이 화면 밖이라 머리글이 그려지지 않았다. 옆으로 스크롤하게 고쳤다.

```
test result: ok. 211 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out
```

**변이 확인**: 모두 잡혔고, 되돌린 뒤 211개가 다시 통과한다.

| 바꾼 것 | 실패한 테스트 |
|---|---|
| 정렬한 동안에도 더 받음(`has_more`에서 정렬 조건을 뺌) | `sorting_partial_result_stops_fetching_until_unsorted` |
| 묶음이 붙어도 다시 정렬하지 않음 | `chunk_requested_before_sort_is_merged` |
| 새 결과에서 정렬을 비우지 않음 | `new_run_clears_sort_and_column_order` |
| 요청 중(`fetching`)이어도 다음 묶음을 요청함 | `request_while_fetching_sends_nothing`(요청 3 ≠ 2) |
| 다시 그릴 때 열 너비를 맞추지 않음 | `dragging_column_border_updates_text_before_release` |
| 열을 옮길 때 글자 수를 옮기지 않음 | `sort_and_widths_follow_moved_column` |

변이를 넣고 돌린 회 가운데 몇 번은 변이와 상관없는 기존 테스트 하나씩이 실패했다(`cancel_can_be_pressed_again`, `cancel_when_small_result_ends_shows_result`, `far_rows_show_their_own_values`). 셋 다 실제 시간 한도(5초)로 기다리는 테스트다. 변이 없이 전체를 다섯 번 연달아 돌렸을 때는 다섯 번 모두 211개가 통과했다. 부하가 큰 때 시간 한도에 걸리는 것으로 보고, 4단계부터도 지켜본다.

**10만 행 정렬 시간**(`sort_100k_rows_time`, core, release, 1,000행 묶음 100개, 5회)

```
정수 열 10만 행 정렬: 중앙값 26.4016ms, 최대 29.2779ms
글자 열 10만 행 정렬: 중앙값 74.8037ms, 최대 76.6295ms
numeric 열 10만 행 정렬: 중앙값 176.6397ms, 최대 187.1454ms
```

세 열 모두 한 프레임(16.7 ms)을 넘는다. 수행계획서 4.6절대로 이 단계에서는 바꾸지 않고 아래 5절에 제안한다. 1,000행(처음 받는 묶음)이면 100분의 1 규모라 1 ms 안팎이다.

**전체 확인**

```
cargo fmt --all                                                         → 변경 없음
cargo clippy --workspace --all-targets -- -D warnings                   → exit 0
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → exit 0
cargo test --workspace                                                  → exit 0
test result: ok. 211 passed; 0 failed; 1 ignored (app)
test result: ok. 80 passed; 0 failed; 2 ignored (core, 측정용 둘)
test result: ok. 52 passed (config), 33 passed, 16·15·8·7·7·6·4·1 passed (드라이버 통합 테스트, Docker)
```

## 4. 피드백과 반영

- **큰 결과의 정렬 시간**(G3, 2026-11-26): 작업지시자가 5절의 C안(백그라운드 정렬)을 골랐다. 4단계 앞에 "3단계 보완"으로 넣었다. 내용은 아래 6절이다.

## 5. 다음 단계에 미치는 영향

**작업지시자가 정할 것: 큰 결과의 정렬 시간**

끝까지 스크롤해 10만 행을 받은 뒤 정렬 아이콘을 누르면 화면이 한 번 0.03~0.18초 멈춘다. 처음 받은 1,000행을 정렬할 때는 느끼지 못한다.

| 안 | 내용 | 장점 | 단점 |
|---|---|---|---|
| A | 그대로 둔다 | 지금 구조 그대로다 | 큰 결과에서 누를 때 한 번 멈춘다(numeric 열 최대 0.19초) |
| B | 정렬 키를 미리 만든다(numeric은 한 번만 해석) | 바꿀 곳이 core 한 곳이다 | numeric이 빨라질 뿐 글자 열(75 ms)은 그대로 한 프레임을 넘는다 |
| C | 백그라운드에서 정렬한다(수행계획서 4.6절 B안) | 화면이 멈추지 않는다. 받은 행은 1단계에서 `Arc`로 나눠 가져 값을 복사하지 않고 넘긴다 | "정렬 중" 상태가 생기고, 정렬하는 동안 묶음이 오면 다시 정렬해야 한다 |

**C안을 추천한다.** CLAUDE.md 2절이 약속하는 "대용량 결과에서도 끊김 없는" 화면에 맞고, 받은 행을 넘기는 길(`ResultRows::clone`)은 이미 있다. 정하시면 4단계 앞에 "3단계 보완"으로 넣는다.

**그 밖**
- 4단계(복사)는 보이는 번호를 `row_order`·`col_order`로 바꿔 값을 찾는다(`value_at`). 복사한 행·열은 보이는 순서다.
- 5단계(CSV)의 "보이는 순서"는 `row_order`(없으면 받은 순서)와 `col_order`다.
- 정렬 아이콘은 GPUI Kit 그대로 내림차순부터 돈다(G1에서 정함).

## 6. 보완: 백그라운드 정렬

**한 일**(`result_panel.rs`)
- 정렬 아이콘을 누르면(`perform_sort`) delegate가 정렬 작업(`SortJob`: 받은 행, 결과 열, 방향, 작업 번호)을 만들고, GPUI 백그라운드 실행기에서 `sorted_order`를 돌린다. 받은 행은 `ResultRows::clone`(묶음 `Arc`)이라 값을 복사하지 않는다.
- 작업이 끝나면 표에 행 순서를 넣는다(`finish_sort`). 그사이 다른 정렬을 시작했거나 정렬을 풀었거나 새 결과가 왔으면(작업 번호가 다르면) 버린다.
- 정렬이 도는 동안에는 앞 행 순서(처음이면 받은 순서)를 그대로 보이고, `tab-status`에 `정렬 중…`을 보인다. 다른 안내가 있으면 ` · `로 잇는다.
- 정렬한 뒤 묶음이 오면 다시 정렬 작업을 돌린다. 그동안 새로 붙은 행은 맨 아래에 받은 순서로 보인다(빈 행이나 같은 행이 두 번 보이지 않는다).
- 정렬은 늘 백그라운드에서 한다. 작은 결과만 바로 정렬하는 길을 따로 두지 않았다. 1,000행이면 한 프레임 안에 끝나 차이가 보이지 않는다.

**테스트 도우미 고치기**: `run_all`이 최대 30초까지 기다린다(`settle_within`).
- 원인: 기존 테스트 `far_rows_show_their_own_values`가 보완 뒤 전체 실행 여섯 번 가운데 한 번 `5초 안에 조건이 맞아야 한다`로 실패했다. `run_all`이 debug 빌드로 10만 행(묶음 100개)을 끝까지 받는 데 기다리는 한도가 5초였다.
- 이번 변경 때문인지 보려고 이 테스트만 따로 다섯 번씩 돌렸다. 지금 코드는 2.20~2.32초, 2단계 커밋(`c164adc`)은 3.25~3.31초(한 번 6.44초)였다. 변경 때문에 느려진 것이 아니고, 원래 5초 한도에 가까운 테스트가 병렬 실행 부하에서 넘친 것이다.
- 3단계 변이 확인 중 가끔 실패한 다른 두 테스트(`cancel_can_be_pressed_again`, `cancel_when_small_result_ends_shows_result`)는 이번 보완의 실행들에서는 실패하지 않았다. 그대로 둔다.

**새 테스트**
- `result_panel.rs`: `stale_sort_result_is_dropped`(앞서 시작한 작업의 결과는 버린다), `default_order_drops_pending_sort`(원래 순서로 돌리면 돌던 작업의 결과는 버린다), `rows_after_sorted_order_show_in_received_order`
- `main_view.rs`: `sorting_shows_notice_until_done`(누른 직후에는 `정렬 중…`과 앞 순서, 작업이 끝나면 정렬된 순서)
- 정렬 아이콘을 누르는 기존 화면 테스트는 도우미(`click_sort`)가 작업이 끝날 때까지 돌린다. delegate 단위 테스트의 `apply_sort`는 백그라운드를 거치지 않는 테스트용 함수가 됐다.

**RED 확인**

```
error[E0599]: no method named `begin_sort` found for struct `ResultTableDelegate` in the current scope (4곳)
error[E0599]: no method named `finish_sort` found for struct `ResultTableDelegate` in the current scope (3곳)
error[E0599]: no method named `sort_pending` found for struct `ResultTableDelegate` in the current scope (3곳)
error: could not compile `dadb-app` (bin "dadb-app" test) due to 10 previous errors
```

**변이 확인**: 모두 잡혔다.

| 바꾼 것 | 실패한 테스트 |
|---|---|
| 작업 번호가 달라도 결과를 넣음 | `stale_sort_result_is_dropped` |
| 행 순서 뒤에 붙은 행을 찾지 못함(빈 칸) | `rows_after_sorted_order_show_in_received_order` |
| 누르면 UI 스레드에서 바로 정렬 | `sorting_shows_notice_until_done` |
| 묶음이 붙어도 다시 정렬하지 않음 | `chunk_requested_before_sort_is_merged` |

**전체 확인**

```
cargo fmt --all                                                         → 변경 없음
cargo clippy --workspace --all-targets -- -D warnings                   → exit 0
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → exit 0
cargo test --workspace                                                  → exit 0
test result: ok. 215 passed; 0 failed; 1 ignored (app)
test result: ok. 80 passed; 0 failed; 2 ignored (core)
cargo test -p dadb-app를 세 번 더 연달아 → 세 번 모두 215 passed
```
