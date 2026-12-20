# Task #104 3단계 보고서: 변경 목록과 표의 새 행

| 항목 | 값 |
|---|---|
| 이슈 | #104 |
| 브랜치 | `task/104-add-rows` |
| 마일스톤 | P2 |
| 수행계획서 | [task_104.md](../plans/task_104.md) |
| 구현계획서 | [task_104_impl.md](../plans/task_104_impl.md) |
| 작성일 | 2026-12-14 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `cell_edit.rs`(`EditBuffer`)
  - 새 행을 `new_rows: Vec<BTreeMap<usize, Value>>`(만든 차례, 쌓는 열 → 준 값)로 든다.
  - `add_row()`(건수가 `SAVE_LIMIT`이면 `None`), `new_rows()`, `new_cell(ix, col, columns) -> Option<NewCell>`(`Given(&Value)`/`Default`), `set_new`, `revert_new`, `remove_new`.
  - `count`·`is_empty`·`clear`가 새 행을 센다. 새 행 하나가 변경 한 건이다.
  - 글: `DEFAULT_CELL_TEXT = "기본값"`, `ADD_ROW_LABEL = "행 추가"`.
- `result_panel/edit.rs`
  - 칸이 든 행을 `RowRef::{Received(받은 행), New(새 행)}`로 나타낸다. 편집기, NULL로 바꾸기, 되돌리기, 값 넣기(`set_in`)가 `CellRef = (RowRef, 결과 열)`를 받는다.
  - 델리게이트: `new_row_at(row)`(보이는 받은 행 뒤면 새 행 번호), `cell_ref`, `selected_new_rows`, `new_cell_text`(준 값은 받은 값처럼, 주지 않은 칸은 흐린 `기본값`, 고칠 수 없는 열은 빈 칸).
  - `EditIntent::AddRow`: 고칠 대상을 모르면 먼저 판별한다. 열린 편집기는 먼저 적용한다. 새 행을 더한 뒤 그 행의 첫 고칠 수 있는 칸을 골라(그 칸으로 스크롤) 편집기를 연다. 1,000건이 차면 `EDIT_LIMIT_TEXT`를 알린다.
  - 지우기: 고른 새 행은 지울 표시 없이 바로 뺀다. 받은 행과 새 행에 걸친 범위는 받은 행에 지울 표시를 하고 새 행은 뺀다. 새 행에 열린 편집기는 닫는다(뒤 새 행의 번호가 당겨진다).
  - 새 행 칸의 편집기는 빈 입력란에 안내 글 `기본값`이고, 읽을 종류는 `edit_kind(&Value::Null, 열 종류)`다.
  - 메뉴: 편집 항목 앞에 `행 추가`. 새 행 칸은 값을 줬으면 `이 셀 되돌리기`, 행 항목은 `행 지우기`다.
  - `행 추가` 단추(`can_add_row`): 지금 결과가 보이고, 테이블 열에서 온 열이 있고, 고칠 수 없다고 판별하지 않았고, 저장하는 중이 아닐 때 둔다.
- `result_panel.rs`
  - `rows_count` = 보이는 받은 행 + 새 행. 새 행 줄은 성공색을 옅게(`new_tint`) 칠하고, 칸은 `new_cell_text`로 그린다. 화면 낭독기 글(`cell_label`)도 같다.
  - `has_more`에 `new_rows() == 0`을 더했다. 새 행이 있는 동안 더 받지 않는다(새 행이 표 끝에서 밀려나지 않게).
  - 동작 `AddRow`, 단축키 `Alt+Insert`, 도구 막대 단추 `행 추가`(설명 "표 끝에 새 행을 더한다(Alt+Insert)"). 단추는 `add_row_button`으로 뺐다(`render`가 clippy `too_many_lines` 한도를 넘었다).
  - Shift+방향키 범위는 새 행까지 넓힌다(받은 행과 새 행을 함께 지울 수 있게). 새 행 칸도 범위 색을 칠한다. 범위 복사는 지금처럼 받은 행만 쓴다(`BlockCopy`가 보이는 받은 행 수로 자른다).
  - `EditBuffer`가 커져 `CopyWork::Block`을 `Box`로 감쌌다(clippy `large_enum_variant`).
- 테스트
  - `cell_edit/tests.rs`: `new_rows_count_and_fit`, `new_row_values_and_default`, `remove_and_clear_new_rows`.
  - `main_view/tests/add_row.rs`(헤드리스 화면): `add_row_appends_editable_row`, `alt_insert_adds_row_and_typed_values_show`, `null_and_revert_on_new_row`, `delete_removes_new_rows_and_marks_received`, `menu_deletes_new_row_while_editing_another`, `add_row_refused_on_read_only_connection`, `add_row_on_pinned_tab_refused`, `add_row_hidden_without_table_columns`, `open_result_stops_fetching_with_new_rows`, `add_row_on_empty_result`, `new_row_stays_last_when_sorted`.

## 2. 계획과 달라진 점

- 2~4단계를 커밋 하나로 묶었다. 까닭은 [2단계 보고서](task_104_stage2.md) 2절에 있다.
- 테스트 이름을 합치거나 바꿨다.
  - `new_row_cell_shows_default`는 `add_row_appends_editable_row`에 넣었다.
  - `type_into_new_row`와 `alt_insert_adds_row`는 `alt_insert_adds_row_and_typed_values_show` 하나로 합쳤다.
  - `remove_new_row`와 `clear_drops_new_rows`는 `remove_and_clear_new_rows` 하나로 합쳤다.
  - `delete_new_row_removes_it`는 범위까지 보는 `delete_removes_new_rows_and_marks_received`로 했다.
  - 더한 테스트: `menu_deletes_new_row_while_editing_another`, `add_row_hidden_without_table_columns`, `new_row_stays_last_when_sorted`.
- 델리게이트의 `shown_row(row) -> Option<RowRef>` 대신 `new_row_at(row)`와 `cell_ref(row, col)`을 두었다. 받은 행 쪽은 기존 `cell_key`를 그대로 쓴다.
- 편집기가 열린 새 행을 지우는 경우는 메뉴로 만들 수 없다. 다른 칸을 오른쪽 누르면 먼저 편집기를 적용하기 때문이다. 그래서 다른 새 행을 지울 때 번호가 당겨지는 것을 본다(`menu_deletes_new_row_while_editing_another`).

## 3. 테스트와 확인 결과

[4단계 보고서](task_104_stage4.md)의 3절에 2~4단계를 합친 결과를 적었다. 3단계 테스트만 따로 돌린 결과:

```
$ cargo test -p dadb-app -- cell_edit:: main_view::tests::add_row::
test result: ok. 25 passed; 0 failed; 0 ignored; 0 measured; 1155 filtered out

$ cargo test -p dadb-app -- main_view::tests::edit   # #71 셀 편집 화면 테스트 전부
test result: ok. 67 passed; 0 failed; 0 ignored; 0 measured; 1113 filtered out
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 저장은 새 행의 칸(쌓는 열 → 값)을 `insert_row_sql`에 그대로 넘긴다.
- 값 패널과 레코드 보기는 새 행을 다루지 않는다. 새 행 칸을 고르면 값 패널은 비고, 복사·내보내기·정렬·거르기는 받은 행만 본다.
