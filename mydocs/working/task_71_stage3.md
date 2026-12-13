# Task #71 3단계 보고서: 결과 표 편집

| 항목 | 값 |
|---|---|
| 이슈 | #71 |
| 브랜치 | `task/71-cell-edit-save` |
| 마일스톤 | P2 |
| 수행계획서 | [task_71.md](../plans/task_71.md) |
| 구현계획서 | [task_71_impl.md](../plans/task_71_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 변경 목록 `crates/app/src/cell_edit.rs`

- `EditBuffer`(순수): 받은 행·테이블 열을 키로 고친 값을 쌓고, 지울 행을 따로 든다.
  - `set`: 받은 값과 같으면 그 변경을 뺀다. 지울 행의 칸은 바꾸지 않는다.
  - `revert_cell`, `mark_deleted`, `unmark_deleted`, `clear`, `count`(바꾼 칸과 지울 행을 합친 건수)
  - `fits(rows)`: 새로 더할 행만 세어 1,000건(`SAVE_LIMIT`)을 넘지 않는지 본다.
  - `statements(target, rows, dialect, zone)`: 받은 행 차례로 한 행의 바꾼 칸을 `UPDATE` 한 문장에, 지울 행은 `DELETE`로 만든다. 지울 행의 바꾼 칸은 쓰지 않는다.
  - `saved()`: 저장에 반영할 칸과 지울 행(4단계의 `with_saved_edits`·`without_rows`).
- `EditColumns`: 결과 열을 테이블 열로 묶는다. 같은 테이블 열이 두 번 나오면 두 칸이 한 변경을 나눠 본다.

### 결과 패널 편집 `crates/app/src/result_panel/edit.rs`(새 하위 모듈), `crates/app/src/result_panel.rs`

- 지금 결과의 대리자에 `EditState { target, buffer, editor }`를 둔다. 새 실행, 연결 바꿈이면 처음으로 돌리고 판별 중인 요청을 거둔다.
- **판별**: 처음 고치려 할 때 `EditTargetNeeded`를 낸다. MainView가 `EditAccess`(트리 연결 또는 거절 글)를 돌려주면 패널이 그 트리 연결에 `LoadTarget::EditTarget`을 보낸다. 서버 정렬 결과면 감싸기 전 문장을 쓴다. 답이 오면 하려던 일(열기, NULL, 지울 표시)을 이어서 한다.
  - 트리 연결이 실패·끊기거나(`Unavailable`·`Lost`) 놓이면 "판별 중"을 풀고 까닭을 알림 줄에 보인다.
- **편집기**: 두 번 누름, F2, 메뉴 `고치기`로 그 칸에 입력란(접근성 이름 `셀 값 편집`)을 연다. 처음 글은 칸의 값이고 모두 골라 둔다. NULL이면 빈 글에 자리 글 `NULL`.
  - 감싸기 `div`의 키 문맥 `CellEditor`에 Esc(취소), 위·아래(적용하고 한 행 위·아래 칸을 고름)를 묶었다. Enter는 입력란의 `PressEnter`로 적용한다. 적용하지 못하면(읽지 못하는 글) 위·아래 키에도 선택이 움직이지 않는다.
  - 감싸기는 오른쪽 마우스 누름을 멈춘다. 입력란 안을 오른쪽 단추로 눌러도 표 메뉴가 열려 편집기가 닫히지 않는다.
  - 다른 칸을 고르거나 포커스를 잃으면 적용한다. 닫을 때 표에 포커스를 준다(SQL 에디터로 가지 않게).
  - 처음 글 그대로면 변경으로 치지 않는다. NULL 칸은 빈 글로 열리므로 그대로 Enter면 NULL이 남는다(빈 문자열로 바꾸려면 값 패널, 5단계). 읽지 못하는 글이면 입력란이 남고 까닭이 알림 줄에 보인다.
  - 여러 줄 값, 테이블 열이 아닌 칸, 지울 행의 칸은 열지 않고 까닭을 보인다.
- **표시**: 고친 칸은 경고색, 지울 행은 위험색과 취소선으로 칠한다. 값 복사(셀, 행, 열, 범위)와 접근성 이름은 고친 값을 쓴다. 변경이 없으면 칸마다 변경 목록을 찾지 않는다.
- **키와 메뉴**: 결과 표 문맥에 `f2` → `EditCell`, `delete` → `MarkRowsDeleted`. 우클릭 메뉴에 `고치기`, `NULL로 바꾸기`, `이 셀 되돌리기`(고친 칸), `행 지우기`·`지우기 취소`(범위가 걸친 행). 메뉴 항목은 테이블에서 온 열이 하나라도 있고 고칠 수 없다고 판별되지 않은 결과에만 둔다(식만 고른 결과, `SHOW` 같은 결과에는 없다). F2·두 번 누름은 어느 결과에서나 판별해 까닭을 보인다.
- **변경 줄**: 상태 줄에 `변경 N건`과 `되돌리기` 단추. `저장`은 4단계에서 더한다.
- 1,000건을 넘기는 지울 표시·변경은 받지 않고 알림을 남긴다.

### 연결과 거절 `crates/app/src/main_view.rs`, `crates/app/src/sql_workspace.rs`

- 작업 공간이 탭의 `EditTargetNeeded`를 `WorkspaceEvent::EditTarget(탭)`으로 올린다.
- MainView는 그 탭의 연결이 읽기 전용이면 `읽기 전용 연결이라 고칠 수 없다`, 연결이 없으면 `연결되어 있지 않아 고칠 수 없다`, 트리 연결이 없으면 `트리 연결이 없어 고칠 수 있는지 알 수 없다`로 거절하고, 아니면 트리 연결을 넘긴다.

### 알림 글 `crates/app/src/query_state.rs`

- 판별 중, 마지막 결과만, 테이블 열 아님, 여러 줄, 지울 행, 1,000건, 읽기 전용, 연결 없음, 트리 연결 없음·닫힘, 판별 실패, `변경 N건`.

### core `crates/core/src/result.rs`

- `ResultRows::shared_columns()`: 열 정보를 복사하지 않고 판별 요청에 넘긴다.

### 화면 확인 시드 `scripts/fixtures/edit_seed`

- 빈 SQLite DB에 쓰기 연결(`편집 확인`) 하나와, 기본 키가 있는 테이블을 만들고 읽는 SQL.

## 2. 계획과 달라진 점

- **편집 코드를 하위 모듈로 나눔**: `result_panel.rs`가 이미 3,000줄이 넘어 편집 상태·처리·그리기를 `result_panel/edit.rs`에 두었다.
- **판별 요청을 패널이 보냄**: 계획은 MainView가 트리 연결에 요청을 보내고 답·실패를 패널에 넘기는 것이었다. MainView는 접근 가능 여부(트리 연결 또는 거절 글)만 정하고, 요청·답·실패 구독은 패널이 한다. 판별 중인 결과가 바뀌거나 사라질 때 요청을 거두는 일이 한곳에 모인다.
- **`same_table_column_twice_edits_both_cells`를 단위 테스트로**: 가짜 드라이버 결과에 같은 테이블 열이 두 번 나오는 결과가 없어, `EditBuffer`·`EditColumns` 단위 테스트(`twin_columns_share_one_edit`, `saved_edits_cover_twin_cells`)로 확인했다.
- **헤드리스 테스트 둘을 더함**: `unavailable_catalog_explains_edit`(트리 연결이 연결되지 못함), `marking_over_limit_is_refused`(1,000건).
- **복사는 고친 값, 정렬·거르기·내보내기는 받은 값**: 수행계획서 3.2절은 저장 전 복사·내보내기가 원래 값이라고 적었다. 복사는 보이는 값을 옮기는 것이라 고친 값을 쓰게 했다(보이는 것과 붙여 넣은 것이 다르면 헷갈린다). 정렬·거르기는 받은 값 기준 그대로다(고친 값으로 다시 정렬하면 고치는 중에 행이 움직인다). 내보내기는 받은 값이다. 저장한 뒤에는 모두 저장한 값이다.
- **왼쪽 누름은 멈추지 않음**: 계획은 감싸기가 왼쪽·오른쪽 누름을 모두 멈추는 것이었다. 결과 표는 행 머리가 있어 같은 칸을 다시 눌러도 행으로 넓히지 않고 같은 칸을 다시 고를 뿐이다. 변이 확인에서 왼쪽 누름을 멈추지 않아도 동작이 같아 뺐다. 오른쪽 누름은 표 메뉴가 열려 편집기가 닫히므로 멈춘다.
- **위·아래 키**: 한 줄 입력란은 위·아래 키를 처리하지 않아, 묶지 않아도 표가 받아 다른 칸을 고르고 적용된다. 묶은 까닭은 적용하지 못할 때 선택이 움직이지 않게 하려는 것이다. 테스트를 그 경우로 고쳤다.
- **편집 초기화를 한곳에**: 받은 행을 바꾸는 `set_rows`에서도 편집을 지우던 것을 빼고, 새 실행과 연결 바꿈의 `reset_edit`(판별 요청을 거둔다)만 지운다. 지금 결과 표에 행이 새로 오는 것은 이 둘 뒤뿐이다(앞 문장 결과는 따로 탭으로 온다).
- **메뉴 항목을 출처 있는 결과에만**: 처음에는 지금 결과면 늘 편집 항목을 두었다. 전체 테스트에서 거르기 메뉴 테스트(`menu_filters_by_cell_value`, `menu_on_null_cell_filters_null`)가 항목이 늘어 실패했고, 고칠 수 없는 결과에 항목이 보이는 것도 맞지 않아 출처 열이 있는 결과에만 두었다.
- **core에 `shared_columns` 추가**: 판별 요청에 열 정보를 넘기려면 `Arc`가 필요했다.
- **화면 확인 시드 추가**: 편집하려면 쓰기 연결과 기본 키가 있는 테이블이 필요해 `edit_seed`를 더했다.

## 3. 테스트와 확인 결과

### 새 테스트

- 변경 목록 `cell_edit::tests`(6개): 같은 값이면 빠짐과 되돌리기, 지울 행의 바꾼 칸, 같은 테이블 열 두 칸, 받은 행 차례의 문장, 저장에 반영할 칸, 새 행만 세는 1,000건
- 헤드리스 `main_view::tests::edit`(19개, 가짜 드라이버)
  - 열기·적용·취소: `double_click_opens_cell_editor_after_target_loads`, `f2_opens_editor_and_enter_applies`, `escape_cancels_cell_edit_without_clearing_selection`, `clicking_another_cell_applies_edit`, `bad_value_keeps_editor_open_with_reason`, `arrow_keys_while_editing_apply`, `unchanged_text_is_not_an_edit`
  - 편집기와 포커스: `clicking_inside_editor_keeps_it_open`, `closing_editor_keeps_focus_on_table`
  - 거절: `not_editable_result_shows_reason`, `read_only_connection_does_not_edit`, `pinned_tab_does_not_edit`, `multiline_value_points_to_value_panel`, `marking_over_limit_is_refused`
  - 표시와 되돌리기: `null_menu_and_delete_mark_and_revert`, `editing_survives_sort_and_filter`, `new_run_drops_edit_target_and_buffer`
  - 트리 연결: `edit_target_released_catalog_clears_loading`, `unavailable_catalog_explains_edit`

### 실행 결과

| 확인 | 결과 |
|---|---|
| `cargo fmt --all` | 바뀐 것 없음 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 통과 |
| 측정용 빌드 clippy(`--features frame-probe`) | 통과 |
| `cargo test -p dadb-app cell_edit` | 6개 통과 |
| `cargo test -p dadb-app main_view::tests::edit` | 19개 통과 |
| `cargo test --workspace --no-fail-fast -- --test-threads=4`(Docker 켬) | 58개 묶음, 1,929개 통과, 실패 0, 무시 21(측정용) |

### 변이 확인

테스트가 동작을 붙잡는지 보려고 코드를 하나씩 일부러 틀리게 바꿔 돌렸다. 모두 실패했고, 파일은 매번 원래대로 돌렸다(`cmp`로 확인).

| 바꾼 것 | 실패한 테스트 |
|---|---|
| E1 편집기의 Esc 묶음을 뺌 | `escape_cancels_cell_edit_without_clearing_selection`, `closing_editor_keeps_focus_on_table` |
| E2 편집기의 오른쪽 누름을 멈추지 않음 | `clicking_inside_editor_keeps_it_open` |
| E3 편집기를 닫을 때 표에 포커스를 주지 않음 | `closing_editor_keeps_focus_on_table`, `arrow_keys_while_editing_apply` |
| E4 편집기의 위·아래 묶음을 뺌 | `bad_value_keeps_editor_open_with_reason` |
| E5 다른 칸을 골라도 적용하지 않음 | `clicking_another_cell_applies_edit` |
| E6 1,000건 한도를 보지 않음 | `marking_over_limit_is_refused` |
| E7 읽기 전용 연결을 거절하지 않음 | `read_only_connection_does_not_edit` |
| E8 고정 탭에서도 고침(F2) | `pinned_tab_does_not_edit` |
| E9 처음 글과 같아도 변경으로 침 | `unchanged_text_is_not_an_edit` |
| E10 새 실행이 변경을 버리지 않음 | `new_run_drops_edit_target_and_buffer` |
| E11 트리 연결이 놓여도 판별 중으로 남음 | `edit_target_released_catalog_clears_loading` |

처음 돌렸을 때 E2(그때는 왼쪽 누름), E4, E8, E9, E10은 테스트가 잡지 못했다. E2는 동작이 같아 코드를 뺐고(2절), 나머지는 테스트를 더해 잡았다: 읽지 못하는 글에서 아래 키, 고정 탭에서 F2, NULL로 바꾼 칸을 그대로 Enter, 그리고 `set_rows`가 편집을 지우지 않게 한 뒤의 새 실행.

### 화면 확인

자식 세션에서 `capture_app.ps1`로 찍었다(release, 창 1600×1000, 새 시드 `edit_seed`).

```
pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1 -Seed scripts/fixtures/edit_seed -Name edit `
  -Invoke '편집 확인|연결|SQL 에디터|key:ctrl+a|key:ctrl+enter|wait:2000|dclick:배|wait:1500|key:p|key:e|key:a|key:r|key:enter|wait:500|rclick:귤|행 지우기|wait:500|dclick:21|wait:1500'
```

- 바꾼 칸(2행 `name`을 `pear`로)은 경고색으로 칠해진다.
- 지울 행(3행)은 위험색과 취소선이다.
- 편집 중인 칸(5행 `qty`)에 입력란이 열리고 처음 글이 모두 골라져 있다.
- 상태 줄에 `변경 2건`과 `되돌리기`가 보인다.
- 찍을 때 메모리(Private Bytes) 101.8 MB.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계는 변경 줄에 `저장`을 더하고, `EditBuffer::statements`로 문장을 만들어 `SessionHandle::save`로 보낸다. 성공하면 `saved()`로 받은 행에 반영한다(`with_saved_edits`·`without_rows`).
- 새 실행·연결 바꿈·탭 닫기 등 변경을 잃는 곳에서 묻기(`LosingWork`)에 `저장하지 않은 변경`을 더한다. 지금은 묻지 않고 버린다.
- `dead_code` 예외(`EditColumns::twins`, `SavedEdits`, `statements`, `saved`, 세션 저장, `save_text`, `TargetState::Ready.target`)를 4단계에서 뺀다.
