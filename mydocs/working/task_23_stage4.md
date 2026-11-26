# Task #23 4단계 보고서: 복사, 결과 표 Ctrl+Enter, 접근성

| 항목 | 값 |
|---|---|
| 이슈 | #23 |
| 브랜치 | `task/23-result-table-features` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_23.md](../plans/task_23.md) |
| 구현계획서 | [task_23_impl.md](../plans/task_23_impl.md) |
| 작성일 | 2026-11-26 |
| 승인 | 2026-11-26 (G3, "이거 작업을 진행해") |

## 1. 한 일

**셀 선택**(`result_panel.rs`)
- 결과 표마다 `TableState::cell_selectable(true)`. 셀을 누르면 셀, 행 머리를 누르면 행, 열 머리글을 누르면 열이 선택된다.
- 행 머리 열은 GPUI Kit 기본대로 보인다. 보일지 숨길지는 6단계 정식 측정에서 정한다(2절).

**복사**(수행계획서 3.4절)
- 동작 `CopySelection`(Ctrl+C), `CopyWithHeaders`. 보이는 탭 표의 `selection()`을 보고, 보이는 번호를 정렬·열 순서로 바꿔 값을 찾는다.
  - 셀: 그 값 하나(`write_plain`, 자르지 않은 전체 값). 머리글과 함께면 `{열 이름}\n{값}`
  - 행: 보이는 열 순서로 `write_field(Tsv)`를 탭으로 잇는다. 머리글과 함께면 그 앞에 열 이름 줄
  - 열: 보이는 행 순서(정렬 포함)로 줄바꿈으로 잇는다. 머리글과 함께면 첫 줄이 열 이름
  - 끝에 줄 끝을 붙이지 않는다.
- 글자는 클립보드(`ClipboardItem`)로 보내고 들고 있지 않는다.
- 상태 줄 알림(`result-notice`): `셀을 복사했다`, `행을 복사했다`, `열을 복사했다(10행)`. 고른 것이 없으면 `복사할 셀, 행, 열을 먼저 고른다`. 새로 실행하면 알림을 지운다.

**우클릭 메뉴**
- 셀 선택을 켜면 GPUI Kit은 셀 우클릭에 delegate의 메뉴를 부르지 않고 `RightClickedCell` 이벤트만 낸다. 결과 패널이 이 이벤트를 받아 그 셀을 고르고, `PopupMenu`를 마우스 위치(`window.mouse_position()`)에 띄운다(`deferred(anchored())`).
- 항목은 `복사`, `머리글과 함께 복사`다. 메뉴의 동작은 보이는 표의 포커스로 보내져 결과 패널이 받는다. 메뉴가 닫히면(`DismissEvent`) 버린다.
- `CSV로 내보내기…`는 5단계에서 더한다.

**결과 표의 Ctrl+Enter**(3.7절)
- 동작 `RunFromResults`(Ctrl+Enter). 결과 패널이 `RunRequested`를 내고, 메인 화면이 에디터의 글과 커서·선택 영역으로 `request_run`을 부른다. 에디터의 Ctrl+Enter와 같은 길(`run_from_editor`)이라 안전 장치(읽기 전용, 위험한 SQL 확인, 실행 중인 쓰기 확인)도 같다. 포커스는 옮기지 않는다.
- 단축키는 키 문맥 `ResultPanel`에 묶는다(`bind_keys`, 결과 패널을 만들 때). macOS는 `cmd-`, 그 밖은 `ctrl-`다(2절).

**접근성**(3.8절)
- delegate `cell_label`: 화면에 그린 글자와 같은 글자(NULL은 `NULL`). GPUI Kit은 보조 기술이 연결되어 있을 때만 부른다.
- 표 이름 `쿼리 결과`(`DataTable::accessibility_label`). 탭 이름과 버튼은 그 글자가 이름이다.

**그 밖**
- 가짜 드라이버 `fake tricky`: 열 `id`, `memo`, `amount`, `at`(timestamptz) 3행. 쉼표, `"`, 탭, 줄바꿈, 한글, NULL이 든다. 5단계 CSV 테스트도 쓴다.
- `render`를 `status_text`, `tab_status_text`로 나눴다(clippy `too_many_lines`).

## 2. 계획과 달라진 점

- **행 머리 열 결정과 짧은 실제 앱 확인을 6단계로 미뤘다.**
  - 계획 5번은 2560×1440 S1에서 행 머리 열을 보일 때와 숨길 때를 한 번씩 재서 정하는 것이었다.
  - 재 보니 측정 창이 그려지지 않았다. 셀 선택을 켠 빌드로 S1·S2를 각각 600·900초 시간 한도까지 돌렸는데, 결과 파일에 `loaded`(적재)만 남았다.
  - 원인을 가르려고 앱을 직접 띄워 5초마다 보았다.
    - 셀 선택을 켠 빌드: 적재 뒤 CPU가 5초에 0.05초 안팎, 창은 응답한다. 계산에 갇힌 것이 아니라 프레임이 오지 않는 것이다.
    - 셀 선택을 끈 빌드: 같은 때 같은 방식으로 띄우자 적재 줄조차 쓰지 못하고 똑같이 멈췄다.
  - 셀 선택과 상관없이, 측정하는 동안 PC를 쓰고 있어서 큰 측정 창이 가려지거나 비활성이라 그려지지 않은 것으로 판단했다. 1280×800에서도 같은 빌드의 결과가 회마다 크게 달랐다(놓친 갱신 93/561 ↔ 0/604). 창이 활성이었는지에 따라 달랐다.
  - 그래서 이 조건으로는 판단하지 않았다. 행 머리 열은 GPUI Kit 기본(보임)으로 두고, 6단계에서 PC를 쓰지 않는 측정 시간에 두 경우를 함께 재서 정한다. 메모장·엑셀에 붙여 넣기와 결과 표의 Ctrl+Enter 확인도 6단계 실제 앱 확인으로 옮겼다.
- **단축키 글자**: 계획의 `secondary-enter`·`secondary-c`는 `KeyBinding::new`가 거절한다(`secondary`는 키맵 파일을 읽을 때만 OS를 알아 풀린다). GPUI Kit처럼 macOS는 `cmd-`, 그 밖은 `ctrl-`로 나눴다.
- **`bind_keys`를 부르는 곳**: 계획은 `main.rs`였다. 결과 패널을 만들 때 부르게 했다. 헤드리스 화면 테스트도 같은 묶음을 쓴다. 창 하나에 결과 패널은 하나다.
- **메뉴 위치**: 계획은 표를 감싼 요소의 캡처 단계 마우스 다운에서 적어 두는 것이었다. `RightClickedCell`이 같은 마우스 다운에서 나오므로 그때의 `window.mouse_position()`을 쓴다.
- **화면 테스트의 셀 id**: GPUI Kit은 고정되지 않은 셀을 `table-cell-{행}:{열}`로 등록한다(고정 열은 `table-cell:{행}:{열}`).
- **계획에 없던 테스트 하나**: `new_run_clears_notice`
- **표 이름 확인**: 계획의 `cells_expose_labels`는 표 이름 `쿼리 결과`도 보려 했다. 테스트 도구로 표 뿌리 요소를 찾을 길이 없어 셀 라벨만 확인했다. 표 이름은 6단계 실제 앱(UI Automation)에서 본다.

## 3. 테스트와 확인 결과

**새 테스트**(`main_view.rs`, 헤드리스. 클립보드는 테스트 플랫폼의 것을 읽는다)
- 복사: `ctrl_c_copies_selected_cell_full_value`(메모 300자 전체), `ctrl_c_copies_row_in_visible_column_order`(열을 옮긴 순서, 탭·줄바꿈·`"`가 든 값 감싸기), `copy_column_follows_sort`, `copy_with_headers_adds_names`, `copy_without_selection_asks_to_select`, `copy_from_earlier_tab_uses_that_tab`, `new_run_clears_notice`
- 우클릭 메뉴: `right_click_cell_opens_copy_menu`(우클릭한 셀이 선택되고, 메뉴의 `복사`를 누르면 그 셀 값, 메뉴가 닫힘)
- Ctrl+Enter: `ctrl_enter_in_result_table_runs_editor_statement`(커서가 있는 둘째 문장을 실행, 포커스가 표에 남음), `ctrl_enter_in_result_table_asks_before_risky_sql`
- 접근성: `cells_expose_labels`(셀 라벨이 화면 글자와 같고 NULL은 `NULL`)

**RED 확인**: 동작 이름이 없어 컴파일 에러로 실패한 뒤, 이름만 정의하고 돌려 새 테스트 11개가 모두 동작이 없어 실패하는 것을 봤다.

```
error[E0432]: unresolved import `crate::result_panel::CopyWithHeaders`
...
test result: FAILED. 215 passed; 11 failed; 1 ignored
```

구현 중에 고친 것: 단축키 글자(2절), 테스트의 셀 id(2절).

**변이 확인**: 모두 잡혔고, 되돌린 뒤 226개가 다시 통과한다.

| 바꾼 것 | 실패한 테스트 |
|---|---|
| 셀 복사를 화면처럼 자른 글자로 | `ctrl_c_copies_selected_cell_full_value` |
| 행 복사에서 칸을 감싸지 않음 | `ctrl_c_copies_row_in_visible_column_order` |
| 결과 표의 Ctrl+Enter가 실행 요청을 내지 않음 | `ctrl_enter_in_result_table_runs_editor_statement`, `ctrl_enter_in_result_table_asks_before_risky_sql` |
| 새로 실행해도 알림을 지우지 않음 | `new_run_clears_notice` |
| 셀 라벨이 없음 | `cells_expose_labels` |
| 우클릭이 셀을 고르지 않음 | `right_click_cell_opens_copy_menu` |

알림 변이 회에서 3단계 보고서의 시간 한도 테스트 `cancel_when_small_result_ends_shows_result`가 한 번 함께 실패했다(그 회는 49초가 걸렸다). 변이 없이 돌린 회들에서는 실패하지 않았다.

**전체 확인**

```
cargo fmt --all                                                         → 변경 없음
cargo clippy --workspace --all-targets -- -D warnings                   → exit 0
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → exit 0
cargo test --workspace                                                  → exit 0
test result: ok. 226 passed; 0 failed; 1 ignored (app)
test result: ok. 80 passed; 0 failed; 2 ignored (core)
cargo test -p dadb-app를 두 번 더 → 두 번 모두 226 passed
```

**측정 시도**(조사용, 판정에 쓰지 않음. 2절)

| 빌드 | 창 | 결과 |
|---|---|---|
| 셀 선택 켬 | 2560×1440 S1 | 600초 시간 한도, 결과 파일에 `loaded 986`만 |
| 셀 선택 끔 | 2560×1440 S1 | 끝까지 돌았으나 `active=false`(무효). 프레임 작업 6~10 ms |
| 셀 선택 끔 | 2560×1440 S2 | 207프레임, 작업 중앙값 6.69 ms, 놓친 갱신 0 |
| 셀 선택 켬 | 2560×1440 S2 | 900초 시간 한도, `loaded 1235`만 |
| 셀 선택 켬, 직접 띄움 | 2560×1440 S2 | 적재 뒤 CPU 5초에 0.05초 안팎, 창은 응답, 진행 없음 |
| 셀 선택 끔, 직접 띄움 | 2560×1440 S2 | 적재 줄도 못 쓰고 같은 모양으로 멈춤 |
| 셀 선택 켬, 직접 띄움 | 1280×800 S2 | 첫 회 작업 중앙값 8.60 ms, 놓친 갱신 93/561. 둘째 회 3.03 ms, 0/604(`active=true`) |
| 셀 선택 끔, 직접 띄움 | 1280×800 S2 | 4.99 ms, 2/333(`active=false`) |

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 5단계(CSV)는 메뉴에 `CSV로 내보내기…`를 더하고, 상태 줄 알림(`result-notice`)에 내보내기 결과를 보인다.
- **6단계 측정은 PC를 쓰지 않는 시간에 해야 한다.** 측정 창이 가려지거나 비활성이면 GPUI가 그리지 않아 측정이 시간 한도에 걸린다. 6단계에서 10만 행 스크롤 판정과 함께 행 머리 열을 보일 때와 숨길 때를 재서 정한다. 셀 선택(행 머리 열, 셀마다 클릭 처리와 id)이 스크롤 비용을 늘렸는지도 이때 본다.
