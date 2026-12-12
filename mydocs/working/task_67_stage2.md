# Task #67 2단계 보고서: 결과 표 거르기와 표 다듬기

| 항목 | 값 |
|---|---|
| 이슈 | #67 |
| 브랜치 | `task/67-result-filter` |
| 마일스톤 | P2 |
| 수행계획서 | [task_67.md](../plans/task_67.md) |
| 구현계획서 | [task_67_impl.md](../plans/task_67_impl.md) |
| 작성일 | 2026-12-12 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/app/src/row_view.rs`(새): 보이는 행 → 받은 행 갈래 `RowView { Received, Sorted(Arc<[u32]>), Filtered(Arc<[u32]>) }`. `len(받은 행 수)`, `received(보이는 행, 받은 행 수)`. 정렬 순서를 만든 뒤 붙은 행은 뒤에 받은 순서로 보이고, 거른 순서를 만든 뒤 붙은 행은 다시 거를 때까지 보이지 않는다. 표·복사·CSV가 같은 갈래를 쓴다. 배열은 `Arc`라 백그라운드 작업에 넘길 때 복사하지 않는다.
- `crates/app/src/result_panel.rs`
  - delegate의 `row_order`·`sort_generation`·`sort_pending`·`sorting`을 `view: RowView`, `sort`, `filters: Arc<[RowFilter]>`, `view_generation`, `work: ViewWork { Idle, Pending { generation } }`, `view_task`로 바꿨다.
  - 정렬과 거르기를 한 작업(`ViewJob`)으로 백그라운드에서 만든다: `sorted_order` → `filter_order`. 늦게 끝난 작업은 번호로 버린다(`finish_view`). 정렬도 거르기도 없으면 바로 받은 순서로 돌아간다.
  - `set_filters`(delegate, 패널): 조건을 바꾸면 선택을 풀고 맨 위로 간다. 3단계 거르기 줄이 부른다(그때까지 `cfg_attr(not(test), expect(dead_code))`).
  - 거른 동안은 이어 받지 않는다(`has_more`). 묶음이 붙으면 정렬·거르기를 다시 한다(`refresh_view`).
  - 탭 안내: `받은 N행 중 M행이 맞는다. 거르기를 풀면 이어 받는다` / `N행 중 M행이 맞는다`, `거르는 중…`. 정렬 안내·앞 탭 안내와 ` · `로 잇는다.
  - 복사(23-10): 셀·행은 바로, 열은 `ColumnCopy`를 백그라운드에서 만들고 끝나면 클립보드에 넣는다. 그동안 `열을 복사하는 중…`. 모두 보이는 행(거른 것, 정렬 순서)을 쓴다.
  - 23-6: `ResultPanel`에 `FirstRow`(`ctrl-home`, macOS `cmd-up`)·`LastRow`(`ctrl-end`, `cmd-down`). 고른 열을 그대로 두고 첫·마지막 보이는 행을 고른다. GPUI Kit이 그 행으로 스크롤해 표 끝이 보이면 다음 묶음을 받는다. `End`·`Home`은 GPUI Kit 그대로(셀 고르기에서 끝·첫 열).
  - 21-7: `timetz` 열 처음 너비 180px(`12:34:56.123456+05:30`이 들어간다).
  - 23-4: `LiveExport.requested: bool` → `next: NextChunk { Requested, Idle }`.
  - 값 패널의 다음 행, 레코드 보기의 셀 찾기가 보이는 행 수 안에서 움직인다.
- `crates/app/src/csv_export.rs`: `ToWriter::Rows { rows, view: RowView }`, `write_rows(rows, &RowView, …)`. 닫힌 결과는 보이는 행만 보이는 순서로 쓴다. 열린 결과(이어 받기)는 지금처럼 받은 순서(`Received`)다.
- `crates/app/src/query_state.rs`: `FILTERING_TEXT`, `COPYING_TEXT`, `filtered_text`.

## 2. 계획과 달라진 점

- **CSV 쓰는 작업의 `RowView` 전환을 4단계에서 당겨 왔다.** 2단계에서 delegate가 `RowView`로 바뀌면서, 닫힌 결과를 내보낼 때 거른 순서를 `order`로 넘기면 `write_rows`가 순서 뒤에 남은 받은 행까지 써 버린다(정렬 중에 붙은 행을 받은 순서로 뒤에 쓰는 규칙). 화면에서 거르기를 걸 수 있게 되는 3단계 전에 고쳐 두려고 `write_rows`가 `RowView`를 받게 했다. 4단계에는 열린 결과 거르기, `.part` 이름(23-2), 모든 `.part` 들기(23-1), 끝내는 중 알림(36-1), 알림 문구가 남는다.
- 구현계획서의 `job: ViewJob { Idle, Running { generation, task } }` 대신 상태 `ViewWork { Idle, Pending { generation } }`와 작업 `view_task: Option<Task<()>>`를 따로 두었다. 작업 명세(`ViewJob`)를 백그라운드로 넘기고 상태는 비교만 하게 하려는 것이다.
- 23-3(다시 실행하면 선택이 풀림)은 #66에서 이미 고쳐져 화면 테스트만 더했다. 23-5(정렬 아이콘)도 화면 테스트로 지킨다.
- 실패를 먼저 확인하지 않은 테스트가 있다. 기존 테스트를 새 API로 옮기는 동안 구현과 함께 썼다. Ctrl+End 테스트는 키를 묶지 않으면 GPUI Kit에 묶인 키가 없어 선택이 그대로라 실패한다.

## 3. 테스트와 확인 결과

```
result_panel 단위(17): filter_shows_only_matching_rows, filter_keeps_sorted_order,
  stale_filter_result_is_dropped, rows_after_filtered_order_wait_for_refilter, new_rows_clear_filter,
  column_copy_follows_filter, stale_sort_result_is_dropped·default_order_drops_pending_sort(새 API) 외
row_view 단위(3): received_shows_every_row, sorted_shows_later_rows_after_the_order, filtered_shows_only_its_rows
csv_export 단위: filtered_view_writes_only_its_rows(새), 기존 쓰기 테스트를 RowView로
main_view::tests::filter(12, 새):
  filtering_shows_notice_until_done, filtering_open_result_stops_fetching_until_cleared,
  chunk_requested_before_filter_is_filtered, new_run_clears_filter, copy_follows_visible_rows,
  column_copy_shows_progress_until_done, value_panel_moves_within_visible_rows,
  ctrl_end_goes_to_last_row_and_loads_more, ctrl_end_follows_filtered_rows,
  new_run_resets_sort_icon(23-5), new_run_clears_selection(23-3),
  export_closed_filtered_result_writes_visible_rows
cargo test -p dadb-app -- --test-threads=4: 825 passed; 0 failed; 7 ignored
cargo fmt --all, cargo clippy --workspace --all-targets -- -D warnings: 통과
cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings: 통과
```

`core`는 1단계 뒤로 바뀌지 않아 워크스페이스 전체는 1단계 실행(1,649 통과)으로 갈음한다. 드라이버와 `core`는 이 단계에서 고치지 않았다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계 거르기 줄은 `ResultPanel::set_filters(Vec<RowFilter>)`로 조건을 건다. 칩은 보이는 탭 delegate의 `filters()`와 결과 열 이름으로 그린다(열을 옮겨도 이름이 같다). 지금 붙인 `cfg_attr(not(test), expect(dead_code))`를 뗀다.
- 4단계 열린 결과 내보내기는 받은 행을 `RowView::Filtered`(받은 순서로 거른 것)로 보내고, 이어 받은 묶음을 `row_matches`로 거른다.
