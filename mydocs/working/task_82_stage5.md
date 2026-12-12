# Task #82 5단계 보고서: 앱 - 고정 탭

| 항목 | 값 |
|---|---|
| 이슈 | #82 |
| 브랜치 | `task/82-result-table-extras` |
| 마일스톤 | P2 |
| 수행계획서 | [task_82.md](../plans/task_82.md) |
| 구현계획서 | [task_82_impl.md](../plans/task_82_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/core/src/result.rs`: `ResultRows::approx_bytes()`(받은 묶음 크기의 합). 고정할 결과를 통째로 셀 때 쓴다. 단위 테스트 1개.
- `crates/app/src/result_budget.rs`
  - `PINNED_BUDGET_BYTES`(256 MiB, 결과 메모리 한도의 1/4).
  - `ResultBudget::pin(bytes) -> Option<PinnedShare>`: 고정 탭 합계가 상한을 넘으면 세지 않고 `None`. 센 몫은 앱 전체 셈(`used`)에도 더하므로, 고정 탭이 많으면 새 결과가 한도에 일찍 닿는다.
  - `PinnedShare`: 버리면(고정 풀기, 결과 패널이 없어짐) 두 셈에서 뺀다. 단위 테스트 1개.
- `crates/app/src/query_state.rs`: `PINNED_TABS`(5), `PIN_LIMIT_TEXT`, `PIN_MEMORY_TEXT`, `pinned_label`(`고정 n: 글 머리`, 결과 탭 이름의 문장 번호를 바꾼다), `pinned_tab_text`(`고정한 결과(연결) · 10행 × 20열`, 받은 행까지 고정했으면 `받은 1,000행만 · 20열`). 단위 테스트 1개.
- `crates/app/src/result_panel.rs`
  - `ShownTab::Pinned(n)`과 `ResultPanel.pinned: Vec<PinnedTab { tab, source_label, connection, share }>`. 탭 줄 순서는 고정 탭, 앞 문장 탭, 마지막 결과다. 고정 탭이 있으면 마지막 결과가 없어도(연결을 바꿈) 탭 줄을 그린다.
  - 상태 줄 `고정` 단추(`pin-tab`): 보이는 결과(마지막 문장의 결과나 앞 문장 탭)에 열이 있으면 있다. 누르면 새 표가 받은 행을 나눠 갖고(묶음 `Arc`) 열 순서와 정렬·거르기를 이어받아 고정 탭이 되고, 그 탭을 보인다. 마지막 결과면 `Done`이 아닐 때(더 받을 행이 남음, 취소, 파일로 보냄) 받은 행까지라고 표시한다. 고정 탭은 닫힌 결과라 더 받지 않는다.
  - 고정 탭을 보이면 `고정 풀기`(`unpin-tab`): 그 탭을 닫고 마지막 결과를 보인다. 남은 고정 탭의 번호를 다시 매긴다. 떠 있는 저장 창은 탭 번호가 바뀌었으므로 내보내지 않는다(`generation`).
  - 다시 실행(`forget_previous`)과 연결 바꾸기(`clear_for_connection`)는 앞 문장 탭만 버리고 고정 탭은 둔다. 에디터 탭을 닫으면 결과 패널과 함께 버려진다.
  - 탭 안내: 고정 탭은 고정한 때의 연결 이름과 행·열 수(`pinned_tab_text`).
  - 정렬·거르기·복사·범위·값 패널·CSV는 앞 문장 탭과 같은 길을 쓴다(`shown_earlier`를 고정 탭도 돌려주는 `shown_closed`로 바꿨다). CSV는 받은 행까지 고정한 탭을 `받은 N행만`으로 알린다.
  - `column()`이 delegate의 정렬을 머리글 정렬 아이콘으로 돌려준다. GPUI Kit은 열 정의를 다시 만들 때(`refresh`)만 이것을 읽는다. 정렬을 이어받은 고정 탭이 아이콘을 보이고, 다시 누르면 그 다음 방향(내림차순 → 오름차순)으로 간다. 다른 표는 `refresh` 때 정렬이 없으므로(새 결과) 전과 같다.
  - `set_run_connection`: 화면이 실행 전에 연결 이름을 넘긴다.
- `crates/app/src/main_view.rs`: `run_as`가 실행할 연결 이름을 결과 패널에 넘긴다.
- 테스트 `crates/app/src/main_view/tests/pinned.rs`(새, 12개): 다시 실행해도 남음(행, 탭 안내, 복사), 앞 문장 탭 고정, 정렬을 이어받고 고정 탭에서 다시 정렬, CSV, 열린 결과는 받은 행까지(Ctrl+End에도 더 받지 않음), 고정 풀기, 풀면 번호를 다시 매김, 연결을 바꿔도 남음(탭 줄, 연결 이름), 6번째 고정 거절, 결과 메모리 셈(고정 순간 두 번, 다시 실행하면 고정 몫만, 풀면 0), 메모리 상한 거절, 에디터 탭을 닫으면 셈에서 빠짐.

## 2. 계획과 달라진 점

- **고정 탭 이름은 `고정 n: 글 머리`다.** 결과 탭 이름이 `1: fake rows 10`처럼 문장 번호로 시작해서, 계획대로 `고정 n: 탭 이름`이면 `고정 1: 1: fake rows 10`이 된다. 문장 번호를 고정 번호로 바꿨다.
- **고정하면 그 고정 탭을 보인다.** 계획에 없던 것을 정했다. `고정 풀기` 단추가 바로 보여 고정했음을 알 수 있다. 새로 실행하면 새 결과를 보인다.
- **정렬·거르기·열 순서를 이어받는다.** 계획은 "받아 둔 행을 나눠 가진다"까지였다. 정렬하거나 거른 결과를 견주려고 고정하는 경우가 많아 보이는 대로 남긴다. 사용자가 바꾼 열 너비, 고른 셀, 스크롤 위치는 이어받지 않는다.
- **`main_view.rs`는 연결 이름만 넘긴다.** `ResultPanel::run`에 인자를 늘리지 않으려고 `set_run_connection`을 따로 둔다.
- 실패 확인: 테스트가 새 `ShownTab::Pinned`를 써서 구현 전에는 컴파일되지 않는다. 구현 뒤 탭 줄 조건(고정 탭만 있어도 그림), 정렬 이어받기, 고정 몫 세기를 하나씩 빼면 5개 테스트가 실패했다(뒤집어 확인함).

## 3. 테스트와 확인 결과

```
cargo test -p dadb-core: 288 passed; 0 failed; 3 ignored (1단계 287)
cargo test -p dadb-app pinned: 13 passed; 0 failed (화면 12, 문구 1)
cargo test -p dadb-app -- --test-threads=4: 881 passed; 0 failed; 7 ignored (4단계 867)
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings: 통과
cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings: 통과
```

core는 메서드 하나만 더했다. Docker 전체 실행은 7단계 최종 검토에서 돈다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 6단계 실제 앱 확인
  - 10만 행 결과를 고정하고 다시 실행한 뒤의 메모리를 잰다. 고정 탭이 받은 행만큼 들고, 풀면 놓는지 본다.
  - 고정 탭 화면(탭 줄, `고정 풀기`, 탭 안내)을 찍는다.
- 그리는 비용: 고정 탭 이름은 고정·풀 때만 만들고, 그릴 때는 단추 하나와 비교 몇 개가 는다. 10만 행 스크롤 측정은 고정 탭 없이 한다.
