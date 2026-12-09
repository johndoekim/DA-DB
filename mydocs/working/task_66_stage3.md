# Task #66 3단계 보고서: 레코드 보기

| 항목 | 값 |
|---|---|
| 이슈 | #66 |
| 브랜치 | `task/66-value-panel` |
| 마일스톤 | P2 |
| 수행계획서 | [task_66.md](../plans/task_66.md) |
| 구현계획서 | [task_66_impl.md](../plans/task_66_impl.md) |
| 작성일 | 2026-12-10 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/app/src/value_panel.rs`
  - `PanelTab::Record`와 탭 줄(`값`·`행`), 닫기 단추(`value-panel-close`). `ValuePanelState::show`(그 탭으로 열기)와 `close`
  - `행` 탭(레코드 보기): 머리 줄 `N번째 행`(표에 보이는 순서)과 `이전 행`·`다음 행` 단추, 열 목록
    - 열 목록은 `uniform_list`로 보이는 줄만 만든다. 줄: 열 이름(굵게), DB 타입(흐리게), 값(셀처럼 `display_text`로 200자까지 한 줄, NULL은 흐리게)
    - 고른 셀의 열 줄에 바탕색을 칠하고, 그 줄이 보이게 목록을 스크롤한다.
    - 고른 것이 없으면 안내 `셀이나 행을 고르면 그 행이 보인다`
  - 줄을 누르거나 앞뒤 단추를 누르면 `PanelEvent`(`PickColumn`, `MoveRow`)를 낸다. 표의 선택은 결과 패널이 바꾼다.
  - 패널이 열림 상태(`Global`)를 지켜본다. 캐시해 그리므로 탭을 바꾸면 스스로 다시 그려야 한다.
- `crates/app/src/result_panel.rs`
  - `sync_value_panel`이 탭에 따라 보일 것을 정한다(`panel_target`): `값` 탭은 고른 셀, `행` 탭은 고른 셀이나 행의 받은 행 번호와 보이는 열 순서. 비교 자리(`PanelKey`)에 열 옮긴 수(`col_moves`), 보이는 행, 고른 열을 넣어 정렬·열 옮기기·같은 행 안의 열 바꾸기를 따른다.
  - `PanelEvent::PickColumn` → 고른 행의 그 셀을 고르고 `값` 탭을 연다. `MoveRow` → 고른 셀(행)을 한 행 옮긴다. 첫 행·끝 행(받은 행 끝)에서는 그대로다. 표의 `set_selected_cell`·`set_selected_row`가 스크롤도 함께 한다.
  - 동작 `PreviousRow`·`NextRow`(Alt+↑·Alt+↓, `ResultPanel` 문맥): 값 패널이 열려 있으면 한 행 옮긴다.
- `crates/app/src/main_view.rs`: `ToggleRecordView`(Shift+F7)
- 화면 테스트 7개(아래)

## 2. 계획과 달라진 점

- **닫기 단추를 이 단계에서 넣었다.** 수행계획서의 여닫기에 있었는데 2단계 구현계획에서 빠졌다. 탭 줄을 넣는 이 단계에서 함께 넣었다.
- **Alt+↑·Alt+↓는 `값` 탭에서도 듣는다.** 계획은 레코드 보기의 키였다. 값을 보며 같은 열의 앞뒤 행으로 옮기는 일도 흔해, 패널이 열려 있으면 두 탭 모두 옮긴다. 패널이 닫혀 있으면 아무 일도 하지 않는다(표의 다른 키와 겹치지 않는다).
- **한 탭만 내용을 든다.** `행` 탭을 보이면 `값` 탭의 값(에디터 글)을 비우고, 반대도 같다. 패널이 보이는 것만 메모리에 둔다. 탭을 돌아오면 다시 만든다.
- **테스트를 늘렸다.** 닫기 단추(`close_button_closes_panel`), 결과 탭을 바꾸면 그 탭의 선택을 보이는지(`switching_result_tab_shows_its_selection`). 수행계획서의 "결과 탭 바꾸기"를 2단계에서 확인하지 않았다.

## 3. 테스트와 확인 결과

TDD 순서: 테스트만 넣은 뒤 `cargo test -p dadb-app value_panel` → 6개 실패(`shift_f7_opens_record_view`, `record_view_follows_selected_row`, `next_and_previous_row_move_selection`, `record_view_with_moved_columns`, `close_button_closes_panel`, `clicking_record_row_shows_value`). `switching_result_tab_shows_its_selection`은 2단계의 그릴 때 맞추기로 이미 통과했다. 구현한 뒤:

```
test main_view::tests::value_panel::shift_f7_opens_record_view ... ok
test main_view::tests::value_panel::record_view_follows_selected_row ... ok
test main_view::tests::value_panel::next_and_previous_row_move_selection ... ok
test main_view::tests::value_panel::clicking_record_row_shows_value ... ok
test main_view::tests::value_panel::record_view_with_moved_columns ... ok
test main_view::tests::value_panel::close_button_closes_panel ... ok
test main_view::tests::value_panel::switching_result_tab_shows_its_selection ... ok
(2단계 테스트 14개 포함)
test result: ok. 21 passed; 0 failed; 1 ignored; 0 measured; 732 filtered out
```

전체 확인:

```
cargo fmt --all: 바뀐 것 없음
cargo clippy --workspace --all-targets -- -D warnings: 통과
cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings: 통과
cargo test -p dadb-app --features frame-probe --target-dir target/frame-probe: 772 passed; 0 failed; 7 ignored
cargo test --workspace(Docker 켬): 테스트 묶음 50개 모두 ok. 통과 1497, 실패 0, 제외 20. app 747 passed; 0 failed; 7 ignored
```

clippy가 잡은 것 둘을 고쳤다. `MainView::render`가 102줄(한도 100)이 되어 패널 동작 둘을 메서드 없이 `on_action` 클로저로 달았다. 패널 이벤트 구독을 필드(`_panel_events`)에 들지 않고 `detach()`했다(`used_underscore_binding`). 결과 패널이 패널을 들고 있어 구독도 그동안만 산다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계 스크롤 측정은 패널을 닫은 채(기준), `값` 탭을 연 채, `행` 탭을 연 채를 잰다. 스크롤 중에는 선택이 바뀌지 않아 패널은 다시 그리지 않아야 한다.
- 2단계에서 남긴 실제 앱의 큰 값 열기 확인을 함께 한다.
