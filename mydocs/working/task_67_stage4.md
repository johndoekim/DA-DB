# Task #67 4단계 보고서: 거른 결과 CSV와 내보내기 다듬기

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

- `crates/core/src/result.rs`: `ResultRows::row(row)`(한 행의 값 조각)를 더했다. `cell`도 이것을 쓴다. 쓰는 작업이 행마다 거르기 조건을 맞춰 볼 때 쓴다.
- `crates/app/src/csv_export.rs`
  - `start`가 거르기 조건(`filters`)을 받는다. 조건이 있으면 받아 둔 행(`ToWriter::Rows`)과 이어 받은 묶음(`ToWriter::Chunk`) 모두 맞는 행만 쓴다. 조건 맞추기에 드는 버퍼(`FilterScratch`)는 파일마다 하나다.
  - `start`는 `Writer { to, from, part }`를 돌려준다. 패널은 `part`로 쓰는 중인 `.part`를 든다.
  - 23-2: `.part` 이름이 `{고른 이름}.{프로세스}-{번호}.part`라 내보낼 때마다 다르다(`new_part_path`). 같은 이름으로 두 번 내보내거나(다른 탭, 앱 둘) 한쪽이 끝나 `.part`를 지워도 다른 쪽 파일을 건드리지 않는다. 테스트는 `has_part`로 남은 `.part`를 찾는다.
  - `write_rows`·`write_chunk`가 쓴 행 수를 돌려준다(거르면 받은 행 수와 다르다).
- `crates/app/src/query_state.rs`
  - `FileRows { sort: FileSort, filter: FileFilter }`: 파일이 표와 다른 점. 알림 뒤에 ` · 거르기에 맞는 행만 썼다`, ` · 정렬은 반영하지 않았다`를 붙인다. `Exported`의 `sorted: bool`을 바꿨다.
  - `closed_export_text`가 거르기 메모를 붙인다. `finished_export_text`(`앞 결과를 CSV로 N행 내보냈다`), `VIEW_PENDING_TEXT`(`정렬·거르기가 끝난 뒤에 다시 내보낸다`)를 더했다.
- `crates/app/src/result_panel.rs`
  - 열린 결과를 내보내면 보이는 탭의 조건을 쓰는 작업에 넘긴다. 받은 순서로 쓰므로 정렬은 반영하지 않는다(전과 같음). 닫힌 결과는 이미 거른 보이는 순서(`RowView`)를 쓰고 쓰는 작업에는 조건을 넘기지 않는다.
  - 닫힌 결과인데 정렬·거르기 작업이 아직 돌면(보이는 순서가 없음) 내보내지 않고 `VIEW_PENDING_TEXT`를 알린다.
  - 23-1: 쓰는 중인 `.part`를 모두 `parts`에 든다(이어 받는 것, 닫힌 결과, 끝내는 중인 것). 쓰는 작업이 끝나면(진행 채널이 닫히면) 뺀다. 창을 닫을 때 `discard_all_exports`가 이어 받던 내보내기를 그만두고 든 `.part`를 모두 바로 지운다. 탭을 닫을 때(`discard_export`)는 전처럼 이어 받던 것만 지운다. 닫힌 결과를 쓰는 작업은 받아 둔 행만 쓰므로 탭이 없어도 끝까지 쓴다.
  - 36-1: 다시 실행하거나 연결을 바꿀 때(`forget_previous`) 결과를 끝까지 받아 파일만 끝내던 내보내기(`ExportFinishing`)는 그만두지 않고 `finishing`으로 옮긴다. 파일이 끝나면 `앞 결과를 CSV로 N행 내보냈다`(실패면 그 까닭)를 알림에 더한다(`on_finishing_export`). 새 실행의 알림은 지우지 않고 ` · `로 잇는다.
- `crates/app/src/main_view.rs`: 창 닫기 두 곳(조용히 닫기, 실행을 기다려 닫기)과 `show_closing`이 `discard_all_exports`를 부른다.

## 2. 계획과 달라진 점

- 닫힌 결과를 보이는 순서로 쓰는 것(`ToWriter::Rows { view }`)은 2단계로 당겼다(2단계 보고서). 이 단계는 열린 결과 거르기와 알림, 23-1·23-2·36-1을 했다.
- 23-1 화면 테스트는 "다시 실행한 뒤 앞 결과의 파일을 끝내는 중에 창을 닫기"로 했다. 테스트 실행기에서는 닫힌 결과의 쓰는 작업이 행과 끝 명령을 한 번에 처리해, 쓰는 도중(`.part`만 있는 때)을 잡을 수 없다. 닫힌 결과도 같은 `parts` 목록으로 지운다.
- 정렬·거르기 작업 중 닫힌 결과 내보내기(`VIEW_PENDING_TEXT`)는 화면 테스트를 두지 않았다. 테스트에서 저장 창 응답과 거르는 작업의 순서를 정할 수 없다. 거르기는 10만 행도 짧아(5단계에서 잰다) 드물다.
- 열린 결과를 거른 채 내보낸 상태 줄은 `CSV로 1,505행을 내보냈다(표에는 1,000행) · 거르기에 맞는 행만 썼다`다. `표에는`은 받은 행 수다. 보이는 행 수는 탭 상태(`1,000행 중 5행이 맞는다`)가 보인다.

## 3. 테스트와 확인 결과

```
core 단위: rows_find_cells_across_chunks_of_different_sizes에 row(3)·row(5)(없는 행) 더함
csv_export 단위: part_path_differs_for_each_export, two_exports_to_same_name_do_not_clash,
  writer_filters_rows_and_chunks(받아 둔 행과 묶음 모두 거름), 그 밖은 has_part로 바꿈
query_state 단위: export_done(FileRows), finished_export_text, 거르기·정렬 메모
화면(새 3, 고침 2):
  filter::export_open_filtered_result_writes_matching_rows   2,500행 열린 결과, id > 995, 정렬 → 996..=2500,
                                                             상태 줄 두 메모, .part 없음
  filter::export_closed_filtered_result_writes_visible_rows  알림 끝에 " · 거르기에 맞는 행만 썼다"
  rerun_while_export_finishes_keeps_file_and_tells           파일을 끝내는 중 다시 실행 → 1,000행 파일, 알림
  closing_while_earlier_export_finishes_removes_part_file    다시 실행 뒤 앞 파일을 끝내는 중 창 닫기 → .part 없음
  switch::switch_while_export_finishes_keeps_file            연결을 바꾼 뒤 "앞 결과를 CSV로 1,000행 내보냈다"
cargo test -p dadb-app -- --test-threads=4: 839 passed; 0 failed; 7 ignored
cargo test -p dadb-core: 269 passed; 0 failed; 3 ignored
cargo fmt --all, cargo clippy --workspace --all-targets -- -D warnings: 통과
cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings: 통과
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 5단계: 실제 앱에서 한글 입력(`거르기 값`), 화면 캡처, 23-8(메모장 붙여넣기), 10만 행 스크롤과 거르기 시간을 본다.
- 6단계: `architecture.md`에 거르기 흐름과 쓰는 작업의 조건, `.part` 이름 규칙을 적는다.
