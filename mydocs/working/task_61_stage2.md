# Task #61 2단계 보고서: 탭 모델, 탭 화면, 실행·닫기 규칙

| 항목 | 값 |
|---|---|
| 이슈 | #61 |
| 브랜치 | `task/61-editor-tabs` |
| 마일스톤 | P2 |
| 수행계획서 | [task_61.md](../plans/task_61.md) |
| 구현계획서 | [task_61_impl.md](../plans/task_61_impl.md) |
| 작성일 | 2026-12-08 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **`crates/app/src/sql_tab.rs`(새 파일)**: 탭 하나(`SqlTab`: 화면 키 `TabKey`, 내용 번호 `TabId`, 이름 번호, 몸체, 연결된 파일, 편집·바꿈 횟수, 파일 알림, 저장할 글 표시)와 몸체(`TabBody::Waiting { text, cursor }`, `TabBody::Open { editor, results }`). 순수 함수 `tab_label`(파일 이름, ●, `새 SQL {n}`), `next_number`(비어 있는 가장 작은 이름 번호), `next_tab_id`(본 번호보다 큰 내용 번호), `file_name`. `TabFile`을 여기로 옮겼다.
- **`crates/app/src/sql_workspace.rs`(다시 씀)**: 탭 목록과 고른 탭, 보존.
  - 처음에 빈 탭 하나(에디터 잠김)를 만들고 되살린다. 되살린 탭 가운데 고른 탭이 그 탭(에디터)을 받고, 나머지는 글만 든다(3.2 A). 처음 고를 때 에디터와 결과 패널을 만든다(`ensure_open`).
  - 파일 탭은 모두 파일 스레드에서 다시 읽는다. 다 읽거나 한도(2초)가 지나면 마친다. 한도가 지나면 읽은 탭은 읽은 글, 못 읽은 탭은 보존한 글과 이유다(`Reopening`, `reopened`, `finish_restore`).
  - 형식 1이나 번호 없는 파일 없는 탭에는 비어 있는 가장 작은 번호를 주고 형식 2로 다시 쓴다.
  - 저장: 목록, 저장할 글이 있는 탭의 내용, 닫거나 바꾼 탭의 옛 내용 지우기를 한 번에 보낸다. 실패하면 다음에 다시 쓴다. 입력·탭 고르기·옮기기는 1초 뒤, 새 탭·닫기·열기·저장은 바로 쓴다.
  - 내용 번호는 늘기만 한다. 빈 탭에 파일을 열면 새 번호를 받고 옛 번호는 지울 목록에 들어간다(50-11).
  - 탭 조작: `new_tab`, `activate`, `activate_next`(끝에서 돈다), `move_tab`, `move_active`, `close_tab`(마지막이면 빈 탭을 남긴다. 고른 탭을 닫으면 오른쪽, 없으면 왼쪽), `set_catalog`·`clear_catalog`(모든 에디터와 나중 에디터).
  - 열기(3.3 A): 이미 열린 파일이면 그 탭을 고른다. 고른 탭이 빈 `새 SQL`이면 그 탭에, 아니면 새 탭에 연다.
  - 에디터·결과 표의 Ctrl+Enter를 `WorkspaceEvent::Run(TabKey)`로 내보낸다.
  - 보존 글을 복사 없이(`SharedString`) 작업 스레드로 넘긴다. `SqlEditor::snapshot`(글을 두 번 복사)을 지우고 `cursor_offset`을 두었다(50-16).
- **`crates/app/src/main_view.rs`**
  - `editor`·`results` 필드를 없애고 고른 탭의 것을 쓴다. `LastRun`에 실행한 탭을 넣었다. 실행은 그 탭의 결과 패널로 보내고, 세션 이벤트는 그 실행을 들고 있는 패널로 보낸다(탭이 닫혔으면 버린다). 서버 에러 위치는 실행한 탭의 에디터로 옮긴다. 연결을 바꾸거나 끊을 때의 결과 패널 처리는 모든 탭 패널에 한다.
  - 새로(Ctrl+N, Ctrl+T)는 새 탭, 열기(Ctrl+O)는 새 탭(3.3 A). 지금 글을 바꾸던 `replace_after_asking`을 지웠다.
  - 탭 줄(`render_tab_bar`): GPUI Kit `TabBar`, 탭마다 이름과 닫기 단추(`tab-close`), 끝에 + 단추(`tab-new`). 탭을 누르면 고른다. 끌어 다른 탭 위에 놓으면 그 자리로 옮긴다(`DraggedTab`, `on_drag`·`on_drop`).
  - 단축키: Ctrl+W 탭 닫기, Ctrl+Tab·Ctrl+PageDown 다음, Ctrl+Shift+Tab·Ctrl+PageUp 앞, Ctrl+Shift+PageDown·PageUp 옮기기(macOS는 Cmd+T·W, 탭 이동은 Ctrl).
  - 탭 닫기(`close_tab_after_asking`): 사라질 글이 있으면 저장·저장 안 함·취소를 묻는다. 닫을 때 그 탭의 실행에 취소를 보낸다.
  - 창 닫기 확인(`close_from`): 바뀐 파일 탭마다 차례로 묻는다. [저장 안 함]을 고른 탭은 모았다가 닫을 때 반영한다.
  - **연결 하나를 나눠 쓰는 실행 규칙**(3.4 A): 다른 탭이 연결에서 일하는 중(`QueryState::is_busy`: 첫 응답 대기, 취소 중, CSV로 이어 받기)이면 실행하지 않고 이 탭 알림 줄에 `{탭} 탭이 실행 중이라 실행하지 않았다…`를 보인다. 다른 탭이 결과를 열어 두기만 했으면(더 받을 행이 남음, 묶음을 받는 중 포함) 그 탭 패널에 취소를 보내 닫고(받은 행은 남는다) 알림 줄에 이유를 보인 뒤 실행한다(`close_results_elsewhere`). 열린 결과를 닫는 방법은 같은 탭에서 다시 실행할 때와 같다.
  - **실행 중인 쓰기를 든 탭 닫기**(`close_tab_checked`): 그 탭이 마지막 실행의 탭이고 실행 중인 문장이 쓰기면 잃는 작업 확인(`취소하고 탭 닫기`, `RunningAction::CloseTab`)을 거친다. 연결은 그대로라 트랜잭션은 묻지 않는다. 사라질 글 확인 다음 차례다.
  - **묻는 창 쌓임 막기**(22-5, 50-13): 창 닫기는 묻는 창이 떠 있으면(`has_active_dialog`) 창을 더 띄우지 않는다. 탭 닫기도 같다. 차례로 묻는 창 사이(앞 창을 닫은 뒤 다음 창)는 막지 않는다.
- **`query_state.rs`**: `QueryState::is_busy`. **`result_panel.rs`**: `set_notice`. **`confirm_dialog.rs`**: `RunningAction::CloseTab`.
- **테스트**
  - `sql_tab.rs`: `label_shows_file_name_mark_or_number`, `next_number_fills_the_smallest_gap`, `next_tab_id_is_larger_than_any_seen`
  - `sql_workspace.rs`(옮긴 것 7개 + 새것): `wrap_index_goes_around`, `restore_opens_only_the_active_tab`, `version_1_workspace_gets_numbers_and_is_rewritten`, `new_and_close_tabs_update_the_workspace`, `save_writes_only_changed_tabs`, `move_and_step_tabs`, `restore_timeout_keeps_files_read_so_far`
  - `main_view/tests/tabs.rs`(새 파일): 탭 줄 고르기와 포커스, + 단추, 단축키(이동·돌기·옮기기), 끌어 옮기기, 빈 탭 닫기, 글 있는 탭 닫기 묻기(취소, 닫기 단추와 저장 안 함), 마지막 탭 닫기, 바뀐 파일 탭 [저장] 뒤 닫기, 탭마다 결과, 다른 탭 실행 중이면 막기(`run_is_refused_while_another_tab_is_running`), 다른 탭의 열린 결과 닫기(`run_closes_result_left_open_in_another_tab`), 실행 중인 탭 닫기와 늦은 이벤트(`closing_running_tab_cancels_and_drops_late_events`), 실행 중인 쓰기 탭 닫기 확인(`closing_tab_with_running_write_asks`), 닫기 두 번에 창 하나(`second_close_request_does_not_stack_dialogs`)
  - `query_state.rs`: `busy_means_the_connection_is_working`
  - `main_view/tests/file.rs`: 옛 동작(열기·새로가 지금 글을 바꾸고 묻는다)을 보던 셋을 새 동작으로 바꿨다(`open_while_modified_opens_new_tab`, `open_already_open_file_selects_its_tab`, `new_opens_tab_and_keeps_text`). `새 SQL 1` 이름과 대화상자 안 Ctrl+N(탭 수)도 맞췄다.

## 2. 계획과 달라진 점

- **계획의 2단계(탭 모델)와 3단계(탭 화면과 규칙)를 한 단계로 합쳤다.** 모델만 먼저 커밋하면 탭 조작 메서드를 테스트만 써서 `dead_code` 예외를 붙여야 했다. 그래서 탭 줄·단축키·탭 닫기를 당겼고, 2단계 전체 테스트를 기다리는 동안 실행 규칙과 묻는 창 막기까지 같은 파일에 넣어 2단계만 따로 커밋할 수 없게 됐다. 남은 단계는 번호를 하나씩 당긴다: 3단계 P1 남은 일, 4단계 확인·측정·문서.
- 2단계 전체 테스트 중간에 `dadb-ssh`의 `unreachable_server_is_reported`가 한 번 실패했다(`Other(KexInit)`). 빈 포트를 잡았다 놓은 뒤 연결하는 테스트라, 그 사이 다른 테스트가 같은 포트에 SSH 서버를 띄운 경쟁으로 보인다. 이번 변경은 그 크레이트를 고치지 않았고, 따로 세 번 돌려 모두 통과했다. 실패한 묶음 뒤의 묶음이 돌지 않아 `--no-fail-fast`로 다시 돌렸다(3절). 중간에 멈춘 실행이 남긴 MySQL·MariaDB 테스트 컨테이너 10개는 지웠다.
- 되살릴 때 폴더 치우기는 1단계에서 이미 넣었다.
- `restore_timeout_keeps_files_read_so_far`는 파일 스레드를 두 읽기 사이에 붙잡을 수 없어(첫 테스트가 기다리기만 했다) 스레드를 처음부터 붙잡고 첫 탭의 읽기 결과만 `reopened`로 넣는다. 실제 코드 경로(읽기 결과 → 한도 → 마치기)를 그대로 지난다.

## 3. 테스트와 확인 결과

구현 중 RED: 새로 쓴 테스트를 처음 돌렸을 때 `restore_timeout_keeps_files_read_so_far`가 5초 한도에 걸렸고(위), 탭 화면 테스트 `each_tab_keeps_its_results`는 가짜 드라이버가 처리하지 않는 SQL이라 실패했다(`select fake rows 10`으로 바꿨다). 바뀐 동작을 보던 기존 테스트 5개가 실패한 것을 확인하고 새 동작으로 고쳤다.

```
test main_view::tests::file::ctrl_n_in_connection_dialog_does_nothing ... FAILED
test main_view::tests::file::save_untitled_asks_for_path ... FAILED
test main_view::tests::file::open_over_modified_file_asks ... FAILED
test main_view::tests::file::discard_then_open_replaces_text ... FAILED
test main_view::tests::file::new_after_untitled_text_asks ... FAILED
test result: FAILED. 523 passed; 5 failed; 5 ignored
```

GREEN

- `cargo test -p dadb-app sql_workspace` → `ok. 18 passed`
- `cargo test -p dadb-app main_view::tests::tabs` → `ok. 15 passed`
- `cargo test -p dadb-app main_view::tests::file` → `ok. 18 passed`

전체 확인

- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test --workspace --no-fail-fast`(Docker 켬): 테스트 묶음 48개 가운데 47개 `ok`, 통과 1212, 제외 18. app `561 passed; 0 failed; 5 ignored`
  - 실패 9개는 모두 `dadb-driver-mysql`의 `tests/cancel.rs`에서 MySQL·MariaDB 컨테이너가 시작 한도 안에 뜨지 않은 것이다(`Docker가 켜져 있어야 한다 … WaitContainer(StartupTimeout)`). 그때 원래 세션에서 다른 Docker 작업(작업지시자의 컨테이너 여러 개)이 돌고 있었다. 드라이버 코드는 바꾸지 않았고, 그 묶음만 다시 돌려 `ok. 10 passed; 0 failed; 1 ignored`였다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계(P1 남은 일): 섞인 줄바꿈 알림, Windows 파일 쓰기(`ReplaceFileW`), 작업 공간 알림 문구, 테스트 빈칸, 닫을 때 `dadb-io` 기다리기.
