# Task #71 5단계 보고서: 값 패널 편집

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

### 값 패널 `crates/app/src/value_panel.rs`

- 패널이 받는 셀(`CellSource`)에 고친 값(`edited`)과 고칠 수 있는지(`editing: CellEditing`)를 더했다.
  - `Editable`: 고칠 수 있는 셀. 에디터에 쓸 수 있고 머리줄에 `적용`(주 단추)·`되돌리기`가 있다. 둘 다 바꾼 글이 있을 때만 켜진다.
  - `CanAsk`: 고칠 대상을 아직 모르지만 테이블 열에서 온 셀. 머리줄에 `고치기`가 있다. 누르면 결과 패널이 판별을 시작하고(`PanelEvent::BeginEdit`), 고칠 수 있다고 나오면 에디터에 포커스를 준다.
  - `ReadOnly`: 지금처럼 읽기만 한다.
- 처음 글은 고친 값이 있으면 그 값, 없으면 받은 값이다. 레코드 보기(`행` 탭)도 고친 값을 먼저 보인다.
- 에디터에서 고치지 않는 값(편집할 수 있는 셀이라도). 까닭을 에디터 위에 보인다(`value-edit-refusal`).
  - 바이트 값(16진, 빈 바이트): `바이트 값은 패널에서 고치지 않는다`
  - 잘린 값, 한 줄이 너무 길어 잘라 보인 값: `값의 앞부분만 보여 패널에서 고치지 않는다`
  - 정리한 글(`정리` 보기)인데 JSON 값이 아님: `정리한 글은 고치지 않는다. 원문으로 보면 고칠 수 있다`. JSON 값은 정리한 글도 같은 값으로 읽으므로 고칠 수 있다.
- NULL·빈 글자 값은 고칠 수 있으면 빈 에디터를 보인다(설명 줄 `NULL`·`빈 문자열`은 그대로).
- 글을 바꾸면(에디터의 `Change`) 바꾼 상태가 되고, `정리`/`원문` 단추를 끈다(보기를 바꾸면 글을 다시 채운다). `되돌리기`는 보인 값으로 다시 채운다.
- 글을 채우는 동안(백그라운드)에는 고칠 수 없다(`EditorText::Filling`).
- 에디터의 접근성 이름은 `셀 값`이다.

### 결과 패널 `crates/app/src/result_panel.rs`, `crates/app/src/result_panel/edit.rs`

- `cell_editing(live, 셀)`: 고정한 탭이거나 저장 중이면 `ReadOnly`, 고칠 대상이 정해졌고 그 열이 테이블 열이며 지울 행이 아니면 `Editable`, 대상을 모르거나 판별 중인데 열에 출처가 있으면 `CanAsk`, 그 밖은 `ReadOnly`.
- 패널 키(`PanelKey`)에 변경 목록의 번호(`edits`)와 `editing`을 더했다. 칸에서 고치거나 되돌리거나 지울 표시를 하면 패널이 새 값으로 다시 채운다.
- `적용`(`apply_panel`): 패널 글을 칸 입력란과 같은 길로 읽어(`read_into`: 원래 값과 열 종류로 `edit_value`) 변경 목록에 넣는다.
  - 읽지 못하면 알림 줄에 까닭을 보이고 패널 글은 그대로 둔다.
  - 그 사이 셀이 바뀌었으면(다른 셀, 다른 결과, 더는 고칠 수 없음) 글을 버리고 `값 패널에서 적용하지 않은 글을 버렸다`를 알린다.
  - 저장 중이면 거절한다(`변경을 저장하는 중이다`). 칸 입력란이 열려 있으면 먼저 닫는다.
- `고치기`(`panel_begin_edit`): 고른 셀로 판별만 한다(`EditIntent::Check`). 칸 입력란은 열지 않는다.
- Ctrl+S·`저장`: 칸 입력란 다음에 패널의 바꾼 글도 먼저 적용한다. 읽지 못하면 저장을 요청하지 않는다. 패널에 바꾼 글만 있어도 Ctrl+S는 변경 저장으로 간다.
- 적용하지 않은 글을 버리면 알린다: 다른 셀을 고를 때, 탭을 바꿀 때, 패널을 닫을 때 `값 패널에서 적용하지 않은 글을 버렸다`.
- 칸 입력란은 4 KiB(`CELL_EDITOR_MAX_BYTES`)를 넘는 글을 열지 않고 `긴 값(4 KiB 넘음)은 값 패널에서 고친다`를 알린다. 3단계에서 빠졌던 것이다.

### 변경 목록 `crates/app/src/cell_edit.rs`

- `EditBuffer::revision`: 값을 넣거나 되돌리거나 지울 표시를 하거나 비울 때마다 오르는 번호. 패널 키가 쓴다. 바뀌는 것이 없으면(식 열 되돌리기) 오르지 않는다.

### 알림 글 `crates/app/src/query_state.rs`

- `EDIT_LONG_TEXT`, `EDIT_PANEL_DROPPED_TEXT`.

## 2. 계획과 달라진 점

- **`PanelEvent::Apply`는 값을 싣지 않는다**: 계획은 `Apply(Value)`였다. 값을 읽으려면 원래 값, 열 종류, 방언이 필요해 패널이 아니라 결과 패널이 글을 읽는다. 칸 입력란과 같은 `edit_value` 길이다.
- **변경 세대 대신 번호와 `editing`**: 계획의 `edit_generation` 대신 `EditBuffer::revision`을 두고, 고칠 수 있는지(`editing`)도 패널 키에 넣었다. 저장을 시작하거나 판별이 끝나면 키가 바뀌어 패널이 읽기 전용·편집으로 바뀐다.
- **`고치기` 단추**: 계획은 "고칠 수 있는 셀이면 쓸 수 있다"였다. 고칠 대상은 처음 고칠 때 판별하므로(1·3단계), 판별 전에는 패널이 고칠 수 있는지 모른다. 판별을 시작하는 `고치기`를 두었다. 판별하는 동안에도 `고치기`를 둔다(아래 접근성 문제).
- **정리한 글은 JSON 값만 고침**: 계획에 없었다. 정리한 글(XML, 들여 쓴 글 등)을 그대로 읽으면 원문과 다른 값이 되므로 고치지 않고 `원문`으로 바꾸라고 알린다.
- **NULL·빈 글자에 빈 에디터**: 지금 패널은 NULL·빈 글자에 에디터를 두지 않는다. 고칠 수 있을 때만 빈 에디터를 둔다.
- **4 KiB 칸 입력란 거절**: 3단계 계획의 항목이었는데 빠져 있었다. 긴 값을 패널로 보내는 거절이라 이 단계에서 더했다.
- **레코드 보기도 고친 값을 보인다**: 계획은 `값` 탭만 적었다.
- **Ctrl+S가 패널 글을 먼저 적용**: 계획에 없었다. 적용하지 않은 패널 글을 두고 저장하면 그 글이 빠지므로 칸 입력란과 같이 먼저 적용한다.
- **버린 글을 알림**: 계획은 "적용하지 않은 글은 버리고 알린다"(셀 바꿈)였다. 탭 바꿈, 패널 닫기에도 알린다. 적용하지 않은 패널 글은 "잃는 작업"(실행·닫기 확인)에 세지 않는다. 칸 입력란의 글도 세지 않는 것과 같다.
- **테스트 파일과 이름**: `main_view/tests/edit_panel.rs`로 나눴다(3·4단계 파일이 이미 크다). 이름은 동작을 적게 바꿨다(`value_panel_edits_selected_cell` → `panel_edits_cell_after_check` 등).
- **긴 글은 붙여 넣어 시험**: 헤드리스 `window.input`은 글자마다 다시 그려 128 KiB 글이 10분을 넘었다. 잘린 값 거절은 순수 함수 단위 테스트(`panel_edits_only_whole_readable_text`)로 보고, 긴 값 테스트는 5,000자를 클립보드로 붙여 넣는다.
- **접근성 문제와 고침**: 화면 확인에서 `고치기`를 누른 뒤 값 패널의 UI Automation 요소가 모두 사라졌다(`셀 값`을 찾지 못함). 나눠 본 결과
  - 처음부터 편집으로 열린 패널(대상을 이미 앎)은 늘 정상이다.
  - 포커스가 있던 `고치기` 단추가 사라지면(판별 중이거나 판별 뒤) 패널 아래 요소가 트리에 나오지 않았다. 툴팁 유무에 따라 셀을 옮긴 뒤 돌아오는지가 달랐다.
  - 고침: 판별하는 동안 `고치기`를 두고(`CanAsk`), 고칠 수 있게 되면 에디터에 포커스를 준다(`AfterFill::FocusEditor`). 그 뒤로 요소가 모두 보이고, 누른 뒤 바로 쓸 수 있다.
  - GPUI(`gpui-fast`)의 접근성 트리가 포커스된 요소가 사라질 때 그 부모 아래를 다시 만들지 않는 것으로 보인다. 원인은 이 작업에서 고치지 않고 6단계에서 GPUI 안내서에 적는다.

## 3. 테스트와 확인 결과

### 새 테스트

- 헤드리스 `main_view::tests::edit_panel`(17개, 가짜 드라이버)
  - 고치기: `panel_edits_cell_after_check`(`고치기` → 판별 → 에디터에 포커스, 꺼진 `적용`·`되돌리기`, 적용하면 표·변경 수·패널), `edit_button_stays_while_checking`, `multiline_value_is_edited_in_panel`, `null_cell_is_edited_in_panel`, `long_value_is_edited_only_in_panel`(칸 입력란은 거절, 패널은 적용)
  - 거절: `bytes_and_pretty_text_are_not_edited_in_panel`, `bad_text_is_refused_and_kept`, `panel_is_read_only_while_saving`, `pinned_tab_is_not_edited_in_panel`, `read_only_connection_is_not_edited_in_panel`, `deleted_row_and_non_table_result_are_not_edited_in_panel`
  - 보이기와 버리기: `panel_shows_pending_value`(레코드 보기 포함), `moving_selection_drops_unapplied_panel_text`, `revert_button_restores_panel_text`, `json_layout_buttons_are_off_while_text_is_unapplied`, `panel_follows_revert_all_and_tells_dropped_text_on_close`
  - 저장: `ctrl_s_applies_panel_text_first`
- 단위
  - `value_panel::tests::panel_edits_only_whole_readable_text`(바이트, 잘린 값, 한 줄 자름, 정리한 글)
  - `cell_edit::tests::revision_grows_with_every_change`

### 실행 결과

| 확인 | 결과 |
|---|---|
| `cargo fmt --all -- --check` | 통과 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 통과 |
| 측정용 빌드 clippy(`--features frame-probe`) | 통과 |
| `cargo test --workspace --no-fail-fast -- --test-threads=4`(Docker 켬) | 58개 묶음, 1,974개 통과, 실패 0, 무시 21(측정용). 이 뒤에 더한 `edit_button_stays_while_checking`은 `edit_panel` 17개와 함께 따로 통과 |

### 변이 확인

코드를 하나씩 일부러 틀리게 바꿔 돌렸다. 파일은 매번 원래대로 돌렸다(`cmp`로 확인).

| 바꾼 것 | 실패한 테스트 |
|---|---|
| P1 고정한 탭도 고칠 수 있음 | `pinned_tab_is_not_edited_in_panel` |
| P2 저장 중에도 고칠 수 있음 | `panel_is_read_only_while_saving` |
| P3 지울 행도 고칠 수 있음 | `deleted_row_and_non_table_result_are_not_edited_in_panel` |
| P4 출처 없는 열에도 `고치기` | `deleted_row_and_non_table_result_are_not_edited_in_panel` |
| P5 `고치기`가 판별하지 않음 | `panel_edits_cell_after_check`, `read_only_connection_is_not_edited_in_panel` |
| P6 `저장`이 패널 글을 적용하지 않음 | `ctrl_s_applies_panel_text_first` |
| P7 Ctrl+S가 패널 글을 보지 않음 | `ctrl_s_applies_panel_text_first` |
| P8 칸 입력란이 긴 글도 엶 | `long_value_is_edited_only_in_panel` |
| P9 패널 글을 늘 글자로 읽음 | `bad_text_is_refused_and_kept` |
| P10 패널 키가 변경을 보지 않음 | 4개(`null_cell_is_edited_in_panel` 등) |
| P11 셀을 옮길 때 버린 글을 알리지 않음 | `moving_selection_drops_unapplied_panel_text` |
| P12 패널을 닫을 때 알리지 않음 | `panel_follows_revert_all_and_tells_dropped_text_on_close` |
| P13 패널이 고친 값을 보이지 않음 | 4개(`panel_shows_pending_value` 등) |
| P14 레코드 보기가 고친 값을 보이지 않음 | `panel_shows_pending_value` |
| P15 바꾼 글이 있어도 보기 단추가 켜짐 | `json_layout_buttons_are_off_while_text_is_unapplied` |
| P16 읽기 전용 NULL에도 빈 에디터 | `value_panel::null_and_empty_are_told_apart`, `editor_is_dropped_when_nothing_is_shown` |
| P17 글을 바꿔도 바꾼 상태가 아님 | 4개(`panel_edits_cell_after_check` 등) |
| P18 글을 채우는 동안에도 고칠 수 있음 | **잡지 못함**(아래) |
| P19 한 줄 자른 값도 고칠 수 있음 | `panel_edits_only_whole_readable_text` |
| P20 JSON 값의 정리한 글도 거절 | `bytes_and_pretty_text_are_not_edited_in_panel`, `json_layout_buttons_are_off_while_text_is_unapplied` |
| P21 `되돌리기`가 글을 남김 | `revert_button_restores_panel_text` |
| P22 값을 넣어도 번호가 그대로 | 4개(`bad_text_is_refused_and_kept` 등) |
| P23 비워도 번호가 그대로 | `panel_follows_revert_all_and_tells_dropped_text_on_close` |
| P24 지울 표시에 번호가 그대로 | `revision_grows_with_every_change` |
| P25 `고치기` 뒤 에디터에 포커스를 주지 않음 | `panel_edits_cell_after_check`, `edit_button_stays_while_checking` |
| P26 판별하는 동안 `고치기`를 뺌 | `panel_edits_cell_after_check`, `edit_button_stays_while_checking` |

P26이 `panel_edits_cell_after_check`도 깨는 것은, 판별 중 `ReadOnly`로 바뀌면 패널이 받은 셀을 고칠 수 없다고 보고 포커스 예약을 지우기 때문이다. 판별하는 동안 `고치기`를 두는 것이 포커스에도 필요하다.

P18은 글을 채우는 한 프레임 사이에 `적용`을 누를 수 없게 막는 것이다. 채우기는 같은 프레임 안에서 다시 그리기 전에 끝나 헤드리스로 그 사이를 만들 수 없다. 막지 않으면 채우기 전 글(앞 셀의 글)을 새 셀에 적용할 수 있어 그대로 둔다.

### 화면 확인

자식 세션에서 `capture_app.ps1`로 찍었다(release, 창 1600×1000, `edit_seed`).

```
pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1 -Seed scripts/fixtures/edit_seed -Name panel-edit `
  -Invoke '편집 확인|연결|SQL 에디터|key:ctrl+a|key:ctrl+enter|wait:2000|배|key:f7|wait:1000|고치기|wait:1500|key:ctrl+a|key:p|key:e|key:a|key:r|wait:800'
```

- 셀 `배`를 고르고 F7로 패널을 연 뒤 `고치기`를 누르면 판별 뒤 에디터에 포커스가 가고, 친 글 `pear`가 에디터에 들어가며 `적용`·`되돌리기`가 켜진다.
- UI Automation 요소에 `적용`, `되돌리기`, `셀 값`이 있다(고치기 전 문제는 2절).
- 찍을 때 메모리(Private Bytes) 102.8 MB(읽기 전용 패널 101.4 MB, 4단계 102.6 MB).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 6단계 한글 입력 확인(`check_ime.ps1`)의 대상 `셀 값`은 `고치기`를 누르면 포커스를 받는다. 여는 도우미는 셀을 고르고 F7, `고치기`를 누른다.
- GPUI 안내서에 포커스된 요소가 사라질 때의 접근성 트리 문제를 적는다.
