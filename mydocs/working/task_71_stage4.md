# Task #71 4단계 보고서: 저장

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

### 저장 요청 `crates/app/src/result_panel/edit.rs`, `crates/app/src/result_panel.rs`, `crates/app/src/sql_workspace.rs`

- 변경 줄에 `저장`(주 단추, 툴팁에 Ctrl+S)을 더했다. 결과 표 문맥의 Ctrl+S(macOS는 Cmd+S) → `SaveEdits`.
  - 지금 결과에 변경·열린 입력란·저장 중인 것이 없으면 Ctrl+S를 넘겨 지금처럼 SQL 파일을 저장한다.
  - 열린 입력란은 먼저 적용한다. 적용하지 못하면(읽지 못하는 글) 저장을 요청하지 않는다.
- 패널은 `EditSaveRequested`를 내고, 작업 공간이 `WorkspaceEvent::SaveEdits(탭)`으로 올린다.
- `save_plan`: 저장할 문장(`EditBuffer::statements`)과 건수, 지금 결과가 열려 있는지. 저장 중, 정렬·거르기 작업 중, 고칠 대상을 모름, 문장을 만들지 못함(키 값이 NULL 등)이면 까닭을 돌려준다.
- **저장 중**: `begin_save`로 저장 중 기록(`Saving`: 실행 번호, 세션 손잡이, 반영할 것, 건수)을 둔다. 그동안 고치기·되돌리기를 거절하고(`변경을 저장하는 중이다`), 변경 줄은 `변경 N건`과 `취소` 단추다. 알림 줄은 `변경 N건을 저장하는 중…`.
- **답**: `save_finished`
  - 성공이면 고친 값을 받은 행에 넣고(`with_saved_edits`) 지운 행을 보기에서 뺀다(`without_rows`, 다시 정렬하지 않는다). 결과 번호를 올리고, 메모리 예산 몫을 새 크기로 맞추고, 지운 행이 있으면 선택·범위를 지우고 행 수를 줄인다(`QueryState::rows_removed`). 저장하는 사이 정렬·거르기를 바꿨으면 새 행으로 다시 한다.
  - 실패면 변경을 그대로 둔다. 알림 줄은 `save_text`(몇 번째 문장이 왜 실패했고 어떻게 되돌렸는지).
  - 트랜잭션에 남은 저장(수동 커밋, 이미 열린 트랜잭션)은 표시해 두고, 그 트랜잭션이 롤백 단추로 롤백되면 `저장한 변경이 든 트랜잭션이 롤백됐다. 표의 값이 DB와 다를 수 있다`를 알린다. 커밋하면 표시만 지운다.
- **취소**: 변경 줄의 `취소`는 세션에 취소를 보낸다. 세션이 되돌리고 `Cancelled`로 답한다.
- **버림**: `discard_edits`는 변경과 입력란을 버리고, 저장 중이면 취소를 보낸다. 고칠 대상은 그대로다. 새 실행·연결 바꿈의 `reset_edit`도 저장 중이면 취소를 보낸다.
- **세션을 잃음**(`detach_session`): 기다리던 저장은 답이 오지 않으므로 끝내고 `연결이 끊겨 저장했는지 알 수 없다…`를 알린다. 트랜잭션에 남은 저장이면 롤백 알림을 남긴다. 저장하지 않은 변경은 남는다(다시 연결해 저장할 수 있다).

### 확인 창 `crates/app/src/confirm_dialog.rs`

- `open_save_confirm`(제목 `변경 저장`, 폭 640): `{연결}에 변경 N건을 저장한다`, 운영 연결이면 `운영` 표시, 실행할 SQL을 읽기 전용 에디터(줄 번호, 높이 240, 접근성 이름 `저장할 SQL`)로 늘 보인다.
  - 트랜잭션 줄: 커밋할 저장이면 `한 트랜잭션으로 저장하고 커밋한다. 한 문장이라도 실패하면 모두 되돌린다`, 트랜잭션에 남을 저장이면 `저장한 변경은 커밋하거나 롤백할 때까지 트랜잭션에 남는다`.
  - 열린 결과를 닫으면 `더 받을 행이 남은 결과를 먼저 닫는다`.
  - Enter로는 저장하지 않는다(`on_ok`가 `false`).
- "잃는 작업" 확인 창에 `저장하지 않은 셀 변경 N건을 버린다` 줄을 더했다. 잃는 것이 셀 변경뿐이면 제목은 `저장하지 않은 변경`, 단추는 `버리고 실행/연결/닫기/탭 닫기/끊기`, 돌아가기는 `돌아가기`다. 연결이 여럿인 창 닫기 확인은 가장 무거운 것을 제목으로 쓴다.
- 연결 지우기 확인에도 같은 줄을 보인다(`connection_dialog.rs`).

### 잃는 작업 `crates/app/src/run_guard.rs`

- `LosingWork`에 `unsaved_edits`를 더했다. `with_edits`로 건수를 더하고, `losing()`이 가장 무거운 것(롤백 > 취소 > 버림)을 준다.

### MainView `crates/app/src/main_view.rs`, `crates/app/src/live.rs`

- **저장 요청**(`save_edits`): 연결·바쁨을 본다(`save_check`).
  - 연결 없음, 읽기 전용, 이 탭이 저장 중, 같은 연결의 다른 탭이 실행·저장 중(`{탭} 탭이 실행 중이라 저장하지 않았다…`), 커밋·롤백 답을 기다림, 이 탭이 실행 중이면 까닭을 알림 줄에 보인다.
  - 확인 창(`save_preview`): 열린 결과는 이 탭과 같은 연결의 다른 탭까지 본다. 트랜잭션에 남는지는 수동 커밋이거나 트랜잭션이 열려 있는지로 정한다.
- **보내기**(`send_save`): 창이 떠 있던 사이 탭의 연결이 바뀌었거나 다시 맺었으면 보내지 않는다. 다시 확인하고, 문장이 창에 보인 것과 다르면 `변경이 바뀌어 저장하지 않았다. 다시 저장한다`. 같은 연결의 열린 결과를 닫기 규칙으로 닫고, 실행 번호를 받아 연결에 저장 중 기록(`LiveConnection.saving: SaveCommand { run, tab, first }`)을 두고, 실행 기록을 시작하고 보낸다.
- **답**(`answer_save`): 기다리던 저장이면 그 탭이 아직 그 연결을 쓸 때 패널에 넘긴다. 트랜잭션 표시를 맞추고, 저장하거나 되돌리다 연결이 끊겼으면(`SaveError::connection_lost`) 세션을 버린다.
  - 커밋·롤백 단추의 답(`Finished`)이 성공이면 그 연결의 결과 패널들에 트랜잭션이 끝났다고 알린다(롤백, 롤백으로 끝난 커밋이면 롤백). `on_session_event`가 100줄을 넘어 이 답들을 `answer_command`로 나눴다.
- **바쁨**: 저장 중인 연결은
  - 같은 탭의 실행을 거절한다(`변경을 저장하는 중이다`). 다른 탭의 실행은 다른 탭 실행 중과 같이 거절한다.
  - 커밋·롤백·커밋 방식 단추를 끈다.
  - 창 닫기는 그 저장을 취소할 실행으로 보고(`active_runs`) 취소가 닿기를 기다린다.
  - 세션을 버리면(끊김, 다시 연결, 끊기) 저장 중 기록을 지운다.
- **잃는 작업**
  - 연결: 실행 중인 쓰기에 저장의 첫 문장을 더하고, 그 연결을 쓰는 탭들의 셀 변경 건수를 더한다. 연결이 끊겨 세션이 없어도 남은 변경을 센다(다시 연결, 끊기, 지우기, 창 닫기).
  - 탭(`tab_losing_work`): 이 탭의 저장을 실행 중인 쓰기로 넣고 이 탭의 셀 변경을 더한다(탭 닫기, 다른 연결로 연결, 탭 연결 바꾸기). 저장은 저장점이나 저장용 트랜잭션 안이라 취소해도 앞서 열린 트랜잭션은 남는다.
  - 다시 실행(`request_run`): 이 탭에 셀 변경이 있으면 빠른 길로 가지 않고 `버리고 실행`을 묻는다. 서버 정렬, 내보내기 다시 실행도 같은 길이다.
- **버림**: 끊기·지우기(`remove_live`)는 그 연결을 쓰던 탭의 변경을 버린다. 탭 닫기는 그 탭의 변경을 버리고 저장 중이면 취소한다.

### 세션 `crates/app/src/session.rs`

- `SaveError::connection_lost`: 감싸기·문장·커밋 실패나 되돌리기 실패가 연결 끊김인지.
- 4단계에서 쓰는 곳이 생겨 `dead_code` 예외를 뺐다(세션 저장, `save_text`, `EditColumns::twins`, `SavedEdits`, `statements`, `saved`, `without_rows`).

### 실행 기록 `crates/app/src/history_recorder.rs`

- `start_save`: 저장 문장들을 이은 글(`;`과 줄바꿈, `cell_edit::save_script`, 확인 창과 같은 글) 하나로 남긴다. 결과는 `Saved`로 정한다.
  - 성공은 `Command { rows: 저장한 건수 }`, 취소는 `Cancelled`, 롤백으로 끝난 커밋은 `CommitRolledBack`, 그 밖의 실패는 알림 줄과 같은 문구다.
  - 값을 가린 글(비밀번호 열 등)의 실패는 서버 문구 대신 에러 코드만 남긴다(지금 기록과 같다).

### 알림 글 `crates/app/src/query_state.rs`

- 저장 중, 정렬·거르기 중, 실행 중, 커밋·롤백 중, 변경이 바뀜, 취소 중, 연결이 끊겨 모름, 저장한 트랜잭션 롤백, `변경 N건을 저장하는 중…`.
- `QueryState::rows_removed`: 저장한 삭제만큼 받은 행 수를 줄인다.
- 3단계에서 `with_commas` 앞에 잘못 붙은 문서 주석을 바로잡았다.

## 2. 계획과 달라진 점

- **저장 중 다시 실행은 거절**: 계획의 `save_answer_after_result_replaced`(저장 중 다시 실행하면 답을 반영하지 않음)는 저장하는 동안 그 연결이 바쁘다는 규칙과 맞지 않아, 저장 중에는 같은 탭·다른 탭의 실행을 거절하게 했다. 저장 중 결과가 바뀌는 길은 탭 닫기·다시 연결·끊기뿐이고, 모두 저장을 취소한다(`closing_tab_during_save_cancels_it`, `reconnect_during_save_frees_connection`). 같은 까닭으로 "다른 탭의 실행을 취소해도 저장이 끊기지 않는다"는 생기지 않는다.
- **저장 중 잃는 작업은 롤백으로 묻는다**: 저장하는 동안에는 저장용 트랜잭션(자동 커밋이면 `BEGIN`)이 열려 있어, 창 닫기·다시 연결 확인은 `롤백하고 닫기`·`롤백하고 연결`이다. 실제로 그 저장이 롤백되므로 그대로 두었다.
- **1,000건 넘는 저장 거절 테스트를 뺌**: 3단계에서 1,000건을 넘는 표시·변경을 받지 않으므로 화면에서 그 저장을 만들 수 없다(`marking_over_limit_is_refused`가 지킨다).
- **확인하지 못한 거절 셋**: 정렬·거르기 작업 중(`정렬·거르기가 끝난 뒤 저장한다`), 이 탭이 CSV로 이어 받는 중(`실행이 끝난 뒤 저장한다`), 커밋·롤백 답을 기다리는 중(`커밋·롤백이 끝난 뒤 저장한다`)은 가짜 드라이버로 그 상태를 붙잡을 수 없어 헤드리스 테스트가 없다. 확인 창과 [저장] 사이에 문장이 바뀐 경우(`변경이 바뀌어 저장하지 않았다`)도 창이 떠 있는 동안 표를 고칠 수 없어 만들 수 없다. 모두 같은 `save_check` 길이다.
- **세션 끊김 중 저장의 알림**: 저장을 기다리는 사이 세션이 끝나면(답 없이) `연결이 끊겨 저장했는지 알 수 없다…`를 보인다. 가짜 드라이버로 저장 중 세션 작업을 끝낼 수 없어 테스트가 없다. 저장 답이 연결 끊김이면(`SaveError::connection_lost`) 세션을 버리는 길은 확인했다(`edits_kept_after_connection_loss_still_ask`).
- **`discard_edits`는 고칠 대상을 남김**: 처음에는 끊기·지우기·탭 닫기에서 `reset_edit`를 불렀다. 그러면 판별 중인 요청도 거둬, 연결을 지울 때 `트리 연결이 닫혀 고칠 수 있는지 알 수 없다`가 보이지 않아 3단계 테스트(`edit_target_released_catalog_clears_loading`)가 실패했다. 버리는 것은 변경·입력란·저장 중인 것뿐이고, 고칠 대상과 판별은 결과가 그대로라 남긴다.
- **`on_session_event`를 나눔**: clippy `too_many_lines`(100줄)를 넘어 저장·커밋·롤백·커밋 방식의 답을 `answer_command`로 옮겼다.
- **저장 문장 글을 한곳에**: 확인 창과 실행 기록이 같은 글을 쓰게 `cell_edit::save_script`를 두었다.
- **테스트 파일**: 계획은 `main_view/tests/edit.rs`였다. 3단계 테스트가 이미 19개라 저장 테스트는 `main_view/tests/edit_save.rs`로 나누고 도우미를 함께 쓴다. 3단계의 `new_run_drops_edit_target_and_buffer`는 이제 `버리고 실행`을 받아들인 뒤 확인한다.
- **연결 끊김 시 변경을 남김**: 계획은 "잃는 작업"에 더하는 것까지였다. 연결이 끊겨도 변경은 남아(다시 연결해 저장할 수 있다), 세션이 없어도 그 연결의 변경을 세어 창 닫기·다시 연결·끊기에서 묻는다.

## 3. 테스트와 확인 결과

### 새 테스트

- 헤드리스 `main_view::tests::edit_save`(22개, 가짜 드라이버)
  - 확인과 보내기: `save_shows_sql_and_runs_only_on_confirm`(확인 창의 SQL, 확인 전에는 보내지 않음, `BEGIN`·문장·`COMMIT`, 반영), `enter_does_not_confirm_save`, `production_save_shows_tag`
  - Ctrl+S: `ctrl_s_saves_edits_before_sql_file`(변경이 없으면 SQL 파일 저장), `ctrl_s_applies_open_editor_first`
  - 결과: `failed_save_keeps_edits`(0행 → 되돌리고 변경 유지), `saved_delete_keeps_order_and_clears_selection`, `save_closes_open_result_first`, `save_is_recorded_in_history`
  - 트랜잭션: `manual_commit_save_stays_in_transaction`(저장점, 트랜잭션 안 표시, 커밋은 그대로, 롤백은 알림), `save_in_open_transaction_uses_savepoint`
  - 저장 중: `cancel_button_cancels_running_save`(고치기·같은 탭 실행·커밋 방식 거절, 취소하면 되돌림), `closing_tab_during_save_cancels_it`, `closing_window_during_save_cancels_it`, `reconnect_during_save_frees_connection`, `other_tab_waits_for_save`, `save_waits_for_other_tab_run`
  - 버리기 전 확인: `pending_edits_ask_before_rerun`, `pending_edits_ask_before_closing_tab`, `pending_edits_ask_before_disconnect`, `pending_edits_ask_before_closing_window`, `edits_kept_after_connection_loss_still_ask`
- 단위
  - `history_recorder::tests`(3개): `save_is_one_entry_with_saved_count`, `save_failures_are_recorded`, `masked_save_keeps_only_error_codes`
  - `session::tests::save::save_error_tells_connection_loss`
- 3단계의 `new_run_drops_edit_target_and_buffer`는 `버리고 실행`을 받아들인 뒤 확인하게 고쳤다.

### 실행 결과

| 확인 | 결과 |
|---|---|
| `cargo fmt --all -- --check` | 통과 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 통과 |
| 측정용 빌드 clippy(`--features frame-probe`) | 통과 |
| `cargo test -p dadb-app main_view::tests::edit` | 3단계 19개, 4단계 22개 통과 |
| `cargo test --workspace --no-fail-fast -- --test-threads=4`(Docker 켬) | 58개 묶음, 1,954개 통과, 실패 0, 무시 21(측정용). 이 뒤에 더한 저장 테스트 2개(`closing_window_during_save_cancels_it`, `reconnect_during_save_frees_connection`)는 따로 통과 |

### 변이 확인

코드를 하나씩 일부러 틀리게 바꿔 돌렸다. 24개 모두 테스트가 실패했고, 파일은 매번 원래대로 돌렸다(`cmp`로 확인).

| 바꾼 것 | 실패한 테스트 |
|---|---|
| S1 다시 실행의 빠른 길이 변경을 보지 않음 | `pending_edits_ask_before_rerun` |
| S2 탭 닫기가 변경을 보지 않음 | `pending_edits_ask_before_closing_tab`, `closing_tab_during_save_cancels_it` |
| S3 연결의 잃는 작업이 변경을 보지 않음 | 창 닫기, 끊기, 연결 끊김 뒤, 다시 연결 테스트 4개 |
| S4 세션이 없으면 변경을 세지 않음 | `edits_kept_after_connection_loss_still_ask` |
| S5 저장 중 같은 탭 실행을 거절하지 않음 | `cancel_button_cancels_running_save` |
| S6 저장 중 다른 탭 실행을 거절하지 않음 | `other_tab_waits_for_save` |
| S7 창 닫기가 저장을 취소하지 않음 | `closing_window_during_save_cancels_it` |
| S8 저장 중 트랜잭션 단추를 끄지 않음 | `cancel_button_cancels_running_save` |
| S9 커밋을 롤백으로 알림 | `manual_commit_save_stays_in_transaction` |
| S10 저장 중 연결이 끊겨도 세션을 남김 | `edits_kept_after_connection_loss_still_ask` |
| S11 세션을 버려도 저장 중 기록이 남음 | `reconnect_during_save_frees_connection` |
| S12 끊기가 변경을 버리지 않음 | `pending_edits_ask_before_disconnect` |
| S13 탭을 닫아도 저장을 취소하지 않음 | `closing_tab_during_save_cancels_it` |
| S14 저장 전에 열린 결과를 닫지 않음 | `save_closes_open_result_first` |
| S15 확인 창에 열린 결과를 닫는다는 줄이 없음 | `save_closes_open_result_first` |
| S16 열린 트랜잭션이면 남는다고 적지 않음 | `manual_commit_save_stays_in_transaction`, `save_in_open_transaction_uses_savepoint` |
| S17 다른 탭 실행 중에도 저장 | `save_waits_for_other_tab_run` |
| S18 실행 기록의 저장 건수가 틀림 | `save_is_one_entry_with_saved_count` |
| S19 값을 가린 저장의 서버 문구를 남김 | `masked_save_keeps_only_error_codes` |
| S20 변경이 없어도 Ctrl+S를 넘기지 않음 | `ctrl_s_saves_edits_before_sql_file` |
| S21 열린 입력란을 적용하지 않고 저장 | `ctrl_s_applies_open_editor_first` |
| S22 지운 뒤 선택이 남음 | `saved_delete_keeps_order_and_clears_selection` |
| S23 트랜잭션에 남은 저장을 표시하지 않음 | `manual_commit_save_stays_in_transaction` |
| S24 되돌리기의 연결 끊김을 보지 않음 | `save_error_tells_connection_loss` |

S3은 처음에 바꾼 코드가 타입을 정하지 못해 컴파일되지 않았다. 건수 합을 0으로 곱하게 바꿔 다시 돌렸다.

### 화면 확인

자식 세션에서 `capture_app.ps1`로 찍었다(release, 창 1600×1000, `edit_seed`).

```
pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1 -Seed scripts/fixtures/edit_seed -Name save-confirm `
  -Invoke '편집 확인|연결|SQL 에디터|key:ctrl+a|key:ctrl+enter|wait:2000|dclick:배|wait:1500|key:p|key:e|key:a|key:r|key:enter|wait:500|rclick:귤|행 지우기|wait:500|key:ctrl+s|wait:1500'
```

- 표에서 고치고 지울 표시를 한 뒤 Ctrl+S로 확인 창이 뜬다(표에 포커스가 있다).
- `편집 확인에 변경 2건을 저장한다`, 줄 번호가 있는 읽기 전용 에디터에 `UPDATE main.items SET name = 'pear' WHERE id = 2;`와 `DELETE FROM main.items WHERE id = 3;`, 트랜잭션 줄, [취소]·[저장].
- 찍을 때 메모리(Private Bytes) 102.6 MB(3단계 101.8 MB).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 5단계(값 패널 편집)는 같은 `EditBuffer`에 값을 넣는다. 저장 중이면 값 패널의 적용도 거절해야 한다(`refuse_while_saving`).
- 6단계에서 IME 확인(`check_ime.ps1`)과 화면 확인을 한 번 더 하고, 문서(로드맵, 사용자 문서)를 고친다.
