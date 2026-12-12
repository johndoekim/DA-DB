# Task #82 4단계 보고서: 앱 - 범위 선택과 복사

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

- `crates/app/src/cell_range.rs`(새): 범위 판정과 이동을 순수 함수로 둔다. 번호는 모두 보이는 행·열 번호다.
  - `CellRange { anchor, focus }`: 덮는 행·열(`rows()`, `cols()`), 셀이 안에 있는지(`contains`), 덮개를 그릴 셀인지(`shades`, 범위 안이고 지금 셀이 아님. 지금 셀은 표가 고른 셀로 그린다).
  - `RangeSelection`: 붙잡은 셀과 범위. `select(셀, shift)`는 Shift이거나 넓히기로 했으면 붙잡은 셀에서 그 셀까지 범위로 하고, 아니면 그 셀을 붙잡고 범위를 푼다. 붙잡은 셀로 돌아오면 범위가 없다. `extend_from(지금 셀)`은 다음 한 번의 셀 고르기를 넓히기로 한다(Shift+방향키). `clear()`.
  - `RangeStep { Up, Down, Left, Right, FirstRow, LastRow }::apply`: 지금 셀을 옮기고 표 안으로 자른다.
- `crates/app/src/result_panel.rs`
  - delegate가 `range: RangeSelection`을 든다. 보이는 순서가 바뀌면(`next_view_job`: 정렬, 거르기, 새 결과) 그리고 열을 옮기면(`reorder_column`) 푼다.
  - 표 이벤트 구독: `SelectCell`이면 그때의 Shift(`window.modifiers().shift`)로 `select`를 부른다. `SelectRow`·`SelectColumn`·`ClearSelection`(Esc 포함)이면 푼다. `RightClickedCell`은 범위 안이면 범위를 두고 메뉴만 열고, 밖이면 전처럼 그 셀을 고르고 메뉴를 연다.
  - 키(`ResultPanel` 문맥): `shift-up/down/left/right`, `ctrl-shift-home/end`(macOS `cmd-shift-up/down`). 지금 셀을 옮겨 고르기 전에 `extend_from`을 부른다. 셀을 고르지 않았으면 그대로다. 마지막 행까지 넓히면 표가 그 행으로 스크롤해 더 받을 행을 받는다(Ctrl+End와 같다).
  - 덮개: `render_td`가 범위 안 셀(지금 셀 빼고)에 칸을 채우는 `table_active` 덮개를 얹는다. 범위가 없으면 `Option` 확인 하나다.
  - 복사: 셀을 골랐고 범위가 있으면 범위를 복사한다. 열 복사의 백그라운드 작업(`ColumnCopy`)을 열·범위 공용 `BlockCopy { 보이는 행 구간, 결과 열들, 머리글 }`로 넓혔다. 보이는 행·열 순서로 탭 구분 글자를 만들고, 머리글과 함께면 열 이름 줄을 앞에 둔다. 알림은 `범위를 복사했다(N행 × M열)`이다.
  - 값 패널과 메뉴의 거르기는 표가 고른 셀(범위의 움직이는 끝)을 따른다. 따로 고칠 것이 없었다.
- `crates/app/src/query_state.rs`: `Copied::Range { rows, cols }`와 문구.
- 테스트
  - `crates/app/src/main_view/tests/range.rs`(새, 9개): Shift+클릭 범위 복사(아래로, 위로), 머리글과 함께 복사, Shift+방향키로 넓히고 줄이기(붙잡은 셀로 돌아오면 범위 없음), 방향키·클릭만 누르면 풀림(누른 셀을 새로 붙잡음), Ctrl+Shift+End·Home, 범위 안 우클릭 메뉴의 `복사`가 범위를 복사, 범위 밖 우클릭은 그 셀, 정렬·거르기·열 옮기기·새 결과가 범위를 풂.
  - `cell_range.rs` 단위 5개, `result_panel.rs` 단위 2개(범위 복사가 거른 행·정렬·옮긴 열을 따름, 정렬·열 옮기기·새 결과가 범위와 붙잡은 셀을 풂). 기존 열 복사 단위 테스트는 `BlockCopy`에 맞췄다.

## 2. 계획과 달라진 점

- **범위 판정을 새 모듈 `cell_range.rs`에 두었다.** 계획은 `result_panel.rs`였다. 파일이 3천 줄을 넘어 순수 로직을 떼어 DB·창 없이 단위 테스트한다.
- **열 복사와 범위 복사를 한 작업으로 합쳤다.** 계획은 `CopyWork::Range(RangeCopy)`를 더하는 것이었다. 열 복사는 "모든 보이는 행 × 열 하나" 범위라 같은 코드로 만든다. 열 복사의 글자와 알림은 그대로다(기존 테스트 통과).
- **덮개는 범위 안 셀 가운데 지금 셀을 빼고 그린다.** 지금 셀은 GPUI Kit이 고른 셀 배경과 테두리로 그리므로, 덮개를 얹으면 색이 두 번 겹친다.
- **화면 테스트의 Shift+클릭은 Shift를 누른 채 클릭하고 뗀다.** 표는 셀을 고른 이벤트를 클릭 처리가 끝난 뒤에 받는다. GPUI Kit 테스트 도우미의 `click_with_modifiers`는 클릭 직후 같은 호출 안에서 Shift를 되돌려, 이벤트를 받을 때 Shift가 풀려 있다. 실제 앱에서는 사람이 Shift를 누르고(`ModifiersChanged`) 클릭한 뒤 떼므로, 테스트도 그 순서로 보냈다.
- 실패 확인: 범위 크기를 늘 `None`으로 돌려주는 자리만 두고 돌려 9개 중 7개가 실패했다(나머지 2개는 범위가 풀리는지 보는 테스트라 그때도 통과). 구현 뒤 `next_view_job`의 범위 풀기를 빼면 단위 테스트가 실패했다(뒤집어 확인함).

## 3. 테스트와 확인 결과

```
cargo test -p dadb-app range: 16 passed; 0 failed (화면 9, cell_range 5, 단위 2)
cargo test -p dadb-app -- --test-threads=4: 867 passed; 0 failed; 7 ignored (3단계 851)
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings: 통과
cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings: 통과
```

이 단계는 `app` 크레이트만 바꿨다. Docker 전체 실행은 7단계 최종 검토에서 돈다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 6단계 실제 앱 확인
  - `render_td`에 범위 확인이 하나 늘었다. 10만 행 스크롤 S1·S2·S3를 자식 세션에서 `main`과 번갈아 잰다.
  - 범위 덮개 화면을 찍는다. 실제 Windows에서 Shift+클릭이 범위를 만드는지(마우스를 뗄 때 Shift 상태) 본다.
- 5단계 고정 탭: 고정한 탭도 같은 표(`new_table`)라 범위 선택과 복사가 그대로 된다.
