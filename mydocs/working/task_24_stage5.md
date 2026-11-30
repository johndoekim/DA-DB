# Task #24 5단계 보고서: 트리 동작

| 항목 | 값 |
|---|---|
| 이슈 | #24 |
| 브랜치 | `task/24-schema-tree` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_24.md](../plans/task_24.md) |
| 구현계획서 | [task_24_impl.md](../plans/task_24_impl.md) |
| 작성일 | 2026-11-30 |
| 승인 | G3 생략: 작업지시자 지시 "응 쭉 진행해줘"(2026-11-30, 작업 절차 1절 예외)에 따라 멈추지 않고 진행 |

## 1. 한 일

트리에서 찾은 이름을 에디터에 넣고, 오른쪽 클릭 메뉴로 복사·`SELECT` 넣기·새로고침을 한다. 어느 동작도 실행하지 않는다.

- **에디터**(`sql_editor.rs`)
  - `insert_text(text, window, cx)`: 선택 영역이 있으면 바꾸고(`EditorState::replace`), 없으면 커서 자리에 넣는다(`insert`).
  - `insert_statement(statement, dialect, window, cx)`: core `insert_after_statement`로 정한 자리에 넣는다. 그래서 커서가 넣은 문장 끝에 온다.
  - 둘 다 조합 중인 한글이 있으면 먼저 확정한다(`unmark_text`). 한 번의 되돌리기로 되돌아간다(`EditIntent::Atomic`).
- **패널**(`connection_panel.rs`)
  - `PanelEvent::InsertName(String)`, `PanelEvent::InsertSelect(String)`. `PanelEvent`는 `Copy`를 뺐다.
  - 넣을 글자(`name_text`): 관계는 `qualified_name(스키마, 이름)`, 스키마·열은 `quote_identifier(이름)`. 이름 복사도 같은 글자다.
  - 관계·열 행의 두 번 누르기와 Enter는 `InsertName`이다. 스키마는 지금처럼 펼치기·접기다.
  - **오른쪽 클릭 메뉴**(GPUI Kit `context_menu`, `PopupMenuItem::on_click`). 행을 바깥 `div`로 감싸 메뉴를 단다. 메뉴를 열면 그 행을 고른다.
    - 관계: `이름 복사`, `SELECT 넣기`, `새로고침`
    - 스키마: `이름 복사`, `새로고침`
    - 열: `이름 복사`
    - 연결 행: `연결`(드라이버가 없으면 꺼짐), `편집`, `삭제`. 연결된 행이면 `새로고침`(스키마 목록)이 더해진다. 패널 아래 버튼과 같은 이벤트라 같은 확인을 거친다.
  - 복사는 `cx.write_to_clipboard(ClipboardItem::new_string(…))`
  - 새로고침(`refresh`)은 `CatalogModel::refresh(부모, 펼친 자리)`다. 펼쳐 둔 자식은 펼친 채로 다시 불러온다.
  - 실패 행과 트리 상태 행의 글자가 패널 폭에서 줄을 바꾼다(`flex_1().min_w_0()`). 아래 2절.
- **MainView**: `InsertName`은 `editor.insert_text` 뒤 에디터에 포커스, `InsertSelect`는 `editor.insert_statement(sql, 세션의 방언)` 뒤 에디터에 포커스다.
- `catalog_model` 모듈의 임시 `#[allow(dead_code)]`을 지웠다(`refresh`, `dialect`를 이제 쓴다).

## 2. 계획과 달라진 점

- **실패 행·상태 행의 긴 글자를 줄 바꿈하게 고쳤다.** 계획에 없던 것이다.
  - 4단계에서 실패 행의 글자를 눌러도 다시 불러오지 않았다. 그때는 "테스트 도우미가 그 요소에만 누르기를 보낸다"고 보고 행을 누르게 바꿨지만, 그 판단이 틀렸다. 도우미는 요소 가운데 위치로 누른다.
  - 진짜 원인은 긴 실패 문구(`불러오지 못했다: permission denied for schema broken (SQLSTATE 42501) · 누르면 다시 불러온다`)가 줄을 바꾸지 않고 패널 밖으로 넘친 것이다. 글자 가운데가 패널 밖에 있었다. 실제 화면에서도 원인이 잘려 보였을 것이다.
  - 글자에 `flex_1().min_w_0()`를 주어 패널 폭에서 줄을 바꾸게 했다. 가변 높이 목록이라 두 줄 행도 그린다. 테스트는 다시 글자(`tree-failed`)를 누르고 통과한다. 4단계 보고서의 그 문장도 바로잡았다.
- **`InsertSelect`는 SQL만 싣고, 문장 나누기의 방언은 `MainView`가 세션에서 읽는다.** 트리는 연결이 있을 때만 있으므로 세션이 늘 있다.
- **측정 연결 행에는 메뉴를 두지 않았다.** 수행계획서 3.7절의 메뉴는 저장된 연결 행 것이다. 측정 연결은 목록에 없어 편집·삭제할 것이 없다.

## 3. 테스트와 확인 결과

**RED**
- `cargo test -p dadb-app --no-run`: `no method named insert_text`, `no method named insert_statement`(에디터 테스트).
- 에디터 메서드를 만든 뒤 화면 테스트 8개를 돌렸다. 패널 동작이 없어 모두 실패했다.

```
test main_view::tests::connection_row_menu_has_actions ... FAILED
test main_view::tests::menu_copy_name_writes_clipboard ... FAILED
test main_view::tests::tree_actions_never_execute ... FAILED
test main_view::tests::menu_refresh_reloads_expanded ... FAILED
test main_view::tests::menu_select_inserts_preview ... FAILED
test main_view::tests::quoted_names_are_inserted_quoted ... FAILED
test main_view::tests::double_click_relation_inserts_qualified_name ... FAILED
test main_view::tests::enter_on_column_inserts_column_name ... FAILED
```

**GREEN**

```
test sql_editor::tests::insert_text_keeps_composed_syllable ... ok
test sql_editor::tests::insert_statement_goes_after_current_statement ... ok
test sql_editor::tests::insert_text_at_cursor ... ok
test sql_editor::tests::insert_text_replaces_selection ... ok

test main_view::tests::failed_load_shows_retry_row ... ok
test main_view::tests::menu_copy_name_writes_clipboard ... ok
test main_view::tests::double_click_relation_inserts_qualified_name ... ok
test main_view::tests::connection_row_menu_has_actions ... ok
test main_view::tests::enter_on_column_inserts_column_name ... ok
test main_view::tests::quoted_names_are_inserted_quoted ... ok
test main_view::tests::menu_select_inserts_preview ... ok
test main_view::tests::menu_refresh_reloads_expanded ... ok
test main_view::tests::tree_actions_never_execute ... ok
```

- `insert_text_keeps_composed_syllable`: 끝에서 `한`을 조합하는 중에 `x`를 넣으면 `한x`이고 조합 범위가 없다(검토 시 주의할 점 5번).
- `quoted_names_are_inserted_quoted`: 관계는 `"Mixed"."My Table"`, 열은 `"한글"`이다(검토 시 주의할 점 2번).
- `menu_refresh_reloads_expanded`: `public`의 새로고침이 `relations:public`과 펼쳐 둔 `columns:public.users`를 한 번씩 더 부른다. fake 카탈로그에서 `orders`를 지우고 새로고침하면 `orders` 행이 사라지고 `users`의 열 셋은 남는다.
- `tree_actions_never_execute`: 두 번 누르기, 이름 복사, `SELECT` 넣기 뒤에도 실행한 SQL이 없다.

**전체 확인**
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 통과. 처음에는 `semicolon_if_nothing_returned` 하나가 걸려 고쳤다.
- `cargo test --workspace`: 모두 통과(`dadb-app` 325개, 그 밖의 단위·통합 테스트 모두 ok). 마지막 수정 뒤 `cargo test -p dadb-app`를 다시 돌려 `325 passed; 0 failed; 3 ignored`.

**실제 앱 확인**: 이 세션에서는 화면을 볼 수 없어 하지 못했다. 작업지시자 확인이 필요하다. 할 일은 두 번 눌러 넣고 Ctrl+Enter로 실행하기, `SELECT 넣기` 뒤 Ctrl+Enter, 이름 복사 뒤 다른 프로그램에 붙여 넣기, 다른 도구로 테이블을 만든 뒤 새로고침이다.

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 6단계에서 큰 스키마를 펼친 상태로 대기 메모리와 10만 행 스크롤을 잰다(`-Expand big`).
- 에디터에 글을 넣는 길이 생겼으므로 6단계에서 IME 체크리스트를 돌린다.
