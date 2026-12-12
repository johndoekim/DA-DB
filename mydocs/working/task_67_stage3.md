# Task #67 3단계 보고서: 거르기 줄과 메뉴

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

- `crates/app/src/result_filter.rs`(새): 거르기 줄 뷰 `FilterBar`
  - 열 고르기(`Select`, 찾기 가능, 보이는 열 순서), 조건 고르기(`FilterOp::ALL` 순서), 값 칸(`Input`, 접근성 이름 `거르기 값`), `더하기` 단추. 값 칸 Enter도 더한다.
  - 열 항목은 `ColumnItem { name, choice: ColumnChoice { col, kind } }`라 이름이 같은 열(`a.id`, `b.id`)도 결과 열 번호로 가린다. 조건 항목은 `OpItem(FilterOp)`.
  - `NULL`·`NULL 아님`을 고르면 값 칸을 쓸 수 없다(`disabled`). 이때는 `더하기`로 더한다.
  - 조건을 만들지 못하면(`FilterError`) 줄에 까닭을 보이고(`filter-error`), 값·열·조건을 바꾸면 지운다.
  - 줄은 고른 것만 들고, 만든 조건은 `FilterBarEvent::Add`로 결과 패널에 보낸다.
  - `chip_text`: `이름 조건 값`. 수 열이 아니면 값을 따옴표로 감싸고, 제어 글자는 빈칸, 30글자를 넘으면 자른다.
- `crates/app/src/result_panel.rs`
  - 상태 줄 `거르기` 단추(`filter-open`)와 Ctrl+F(macOS Cmd+F, 결과 패널 안)로 줄을 연다. 고른 셀(열)의 열을 고르고 값 칸에 포커스를 준다. 줄은 처음 열 때 만든다.
  - 줄 옆에 보이는 탭의 조건을 칩으로 보이고(`filter-chip-text`), `×`(`filter-chip-remove`)로 하나씩 뺀다. `닫기`(`filter-close`)는 조건을 모두 풀고 줄을 닫고 표로 포커스를 돌린다.
  - 줄은 열었거나 보이는 탭에 조건이 있을 때만 그린다. 조건은 탭마다 따로라 탭을 바꾸면 그 탭의 칩이 보인다.
  - 열 고르기는 (표, 결과 번호, 열 옮긴 수)가 바뀔 때만 다시 채운다(`ColumnsKey`). 패널은 표가 스크롤할 때마다 다시 그려지므로 그릴 때는 세 값만 견준다.
  - 셀 우클릭 메뉴: `이 값으로 거르기`·`이 값 빼고`(셀이 NULL이면 `NULL만`·`NULL 빼고`), 조건이 있으면 `거르기 풀기`. 셀 값은 복사와 같은 글자(`write_plain`)로 `=`·`≠` 조건을 만든다. 메뉴로 거르면 줄을 열어 칩을 보인다.
  - 같은 조건을 두 번 더하면 그대로다.
  - 2단계에서 붙인 `cfg_attr(not(test), expect(dead_code))`를 뗐다.
  - `render`가 길어져(clippy `too_many_lines`) 동작 묶기를 `with_actions`로 뺐다.

## 2. 계획과 달라진 점

- Ctrl+F는 결과 패널 안에서만 줄을 연다. SQL 에디터에 포커스가 있으면 GPUI Kit 입력란의 찾기(`Input` 문맥의 `ctrl-f`)가 받는다. 에디터의 찾기를 가리지 않으려는 것이라 그대로 둔다.
- `NULL` 조건에서 값 칸을 쓸 수 없게 하자 값 칸의 Enter도 받지 않는다(GPUI Kit 입력란이 쓸 수 없으면 Enter 이벤트를 내지 않는다). `NULL` 조건은 `더하기`로 더한다.
- 빈 글자 셀에서 `이 값으로 거르기`는 `거를 값을 넣는다`를 알린다. 빈 값 조건은 만들지 않는다(1단계 `FilterError::Empty`). 빈 글자만 고르는 조건이 필요하면 따로 제안한다.

## 3. 테스트와 확인 결과

```
result_filter 단위(1): chip_text_quotes_text_and_cuts_long_values
main_view::tests::filter 화면(새 8, 모두 21):
  ctrl_f_opens_bar_on_selected_column      Ctrl+F → 고른 셀의 열, 값 칸 포커스, 포함 "USER1" → 2행, 값 칸 비움
  filter_button_opens_bar_and_chips_come_off  단추로 열기(첫 열), 칩 둘, × 하나, 닫기 → 모두 풂
  null_condition_needs_no_value            NULL이면 값 칸에 글이 들어가지 않음, 더하기로 memo NULL → 1행
  number_column_rejects_text               id > 열 → 알림, 조건 없음, 값을 고치면 알림이 사라짐
  menu_filters_by_cell_value               메뉴 항목 이름, 이 값으로 → id = 3, 거르기 풀기, 이 값 빼고 → id ≠ 3
  menu_on_null_cell_filters_null           NULL 셀 메뉴는 NULL만·NULL 빼고, amount NULL 아님 → 2행
  chips_keep_column_names_and_follow_tabs  열을 옮겨도 칩 이름 그대로, 앞 탭은 칩 없음, 돌아오면 다시 보임
  korean_value_filters                     name_ko 포함 "민준"(100행 중 가짜 데이터로 센 행 수)
cargo test -p dadb-app -- --test-threads=4: 834 passed; 0 failed; 7 ignored
cargo fmt --all, cargo clippy --workspace --all-targets -- -D warnings: 통과
cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings: 통과
```

화면 테스트를 쓰며 알게 된 것(6단계에 `gpui_guide.md`로 옮긴다):

- 테스트 찾기(`try_find`)는 `id`를 붙인 `div`를 찾지 못한다. 접근성 노드가 있는 요소(단추, `Label`, 입력란)만 관찰된다. 줄이 보이는지는 `filter-close`·`filter-add` 단추로 본다.
- 입력란의 `disabled`는 접근성 값(`ElementSnapshot::disabled`)으로 나오지 않는다. 글이 들어가지 않는 것으로 확인한다.
- 메뉴 항목 이름은 `within("popup-menu").find_all_by_role(Role::MenuItem)`의 `label()`로 읽는다.

한글 입력(값 칸 IME), 화면 캡처는 5단계에서 실제 앱으로 본다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계 열린 결과 내보내기는 보이는 탭 delegate의 `filters()`를 쓰는 작업에 넘겨, 받은 행과 이어 받은 묶음을 함께 거른다.
- 5단계 `check_ime.ps1`은 값 칸을 접근성 이름 `거르기 값`으로 찾는다. 줄은 결과가 있어야 열리므로(상태 줄 `거르기` 단추) 연결해서 확인하는 경우에만 볼 수 있다.
