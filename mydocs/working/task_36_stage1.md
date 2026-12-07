# Task #36 1단계 보고서: 결과 패널과 화면

| 항목 | 값 |
|---|---|
| 이슈 | #36 |
| 브랜치 | `task/36-clear-results-on-switch` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_36.md](../plans/task_36.md) |
| 구현계획서 | [task_36_impl.md](../plans/task_36_impl.md) |
| 작성일 | 2026-12-07 |
| 승인 | 작업지시자의 "쭉 진행해" 지시(2026-12-07)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **문구**(`query_state.rs`)
  - `connection_switched_text(previous, state, progress)`: 바꾸기 직전 상태가 취소 버튼이 보이는 상태(`can_cancel`)일 때만 문구를 준다.
    - 문장 하나: `이전 연결({이름})의 실행을 취소했다`
    - 여러 문장: `이전 연결({이름})의 실행을 문장 {n}/{count}에서 취소했다`, 앞 문장이 있으면 뒤에 `(앞 {k}개는 실행됨)`
    - 남은 행을 이어 받으며 내보내는 중(`Exporting`)이면 뒤에 ` · CSV 내보내기를 취소했다. 파일은 남기지 않았다`
- **결과 패널**(`result_panel.rs`)
  - `forget_previous`(비공개): 이어 받던 내보내기, `generation`, 앞 문장 탭, 넘친 결과 수, 보이는 탭, 알림, 우클릭 메뉴를 버린다. `run`의 앞부분을 이리로 옮겨 둘이 함께 쓴다.
  - `clear_for_new_connection(previous, cx)`: 문구를 먼저 정하고, `forget_previous` 뒤에 탭 이름, 기다리는 동안 다시 그리기 작업, 마지막 결과의 행과 열(정렬 포함), 실행 상태(`Idle`), 진행, 시작 시각과 걸린 시간, 세션 핸들을 비운다. 표는 맨 위로 돌리고 `refresh`한다. 세션 핸들로 취소를 보내지 않는다.
- **화면**(`main_view.rs`)
  - `start_connect`: `disconnect` 앞에서 `connected_label`의 이름으로 `clear_for_new_connection`을 부른다. 세션을 버린 뒤에는 끊은 실행도 `Cancelled`가 되어, 사용자가 이미 취소한 실행과 가릴 수 없기 때문이다.
  - 연결 끊김(`on_session_event`), 세션 종료(`on_session_ended`), 삭제(`delete_saved`)는 `start_connect`를 지나지 않으므로 지금처럼 결과와 에러가 남는다.
- **테스트**
  - `query_state.rs`의 `switch_tests`: `cut_run_names_previous_connection`(실행 중, 받는 중, 취소 중), `cut_script_tells_where_it_stopped`(둘째 문장, 첫 문장), `cut_export_mentions_file`, `finished_results_need_no_notice`(취소할 것이 없는 상태 13가지)
  - 새 파일 `main_view/tests/switch.rs`(헤드리스 10개)
    - 비운다: `read_only_rejection_is_cleared_by_switch`(이슈의 예), `switch_drops_rows_and_tabs`, `failed_connect_also_clears`, `reconnecting_same_connection_clears`, `lost_connection_keeps_error_until_next_connect`(뒷부분)
    - 남긴다: `lost_connection_keeps_error_until_next_connect`(앞부분), `cancelled_prompt_keeps_results`, `kept_running_write_keeps_results`
    - 알린다: `switch_mid_script_reports_progress`(문장 2/3, 취소 요청 1번)
    - 내보내기: `save_dialog_open_during_switch_skips_export`, `switch_while_export_finishes_keeps_file`
  - 고친 기존 테스트(`main_view.rs`): `reconnect_while_running_ends_previous_run`(실행 상태 `Idle`, 알림 줄, 취소 요청 1번), `reconnect_during_export_removes_file`(`Idle`, 행 0, 알림 줄에 실행과 내보내기를 함께 알림)

## 2. 계획과 달라진 점

- **파일을 끝내는 중(`ExportFinishing`)에 연결을 바꾸면 알리지 않는다.** 구현계획서의 고정값 표에는 `CSV 내보내기를 취소했다. 파일은 남기지 않았다`로 적었다. 하지만 이때 쓰는 작업은 이미 끝 명령(`Finish`)을 받았다. 뒤에 보낸 그만두기(`Abort`)보다 먼저 처리해 파일을 끝까지 쓴다(`csv_export::start`는 명령을 차례로 처리한다). 그래서 계획한 문구는 사실과 다르다. 테스트(`switch_while_export_finishes_keeps_file`)에서 처음 계획대로 쓴 확인이 실패해 알았다.
  - 다시 실행할 때(`run`)도 같은 길이고 지금도 알리지 않는다. 그래서 같은 동작으로 두었다. 파일은 끝까지 쓰고, 알림 줄은 비고, 늦게 오는 "다 썼다"는 내보내기를 버렸으므로 보이지 않는다.
  - 이름도 `switch_while_export_finishes_removes_file`에서 `switch_while_export_finishes_keeps_file`로 바꿨다.
  - 결과를 끝까지 받은 뒤 파일 끝내기(마지막 묶음 쓰기와 이름 바꾸기)를 기다리는 짧은 틈에서만 생긴다.
- **여러 문장 테스트는 상태 줄이 `문장 2/3`이 될 때까지 기다린다.** 가짜 드라이버가 둘째 문장을 받은 직후에는 화면이 그 문장의 `Statement` 이벤트를 아직 처리하지 않았을 수 있다. 그때 누르면 지금 문장이 첫 문장(`fake update`, 쓰기로 분류)으로 보여 잃는 작업 확인이 뜬다. 처음 실행에서 이 때문에 테스트가 멈췄다.
- 화면 테스트의 연결 이름은 목록 순서가 이름순이어도 넣은 순서여도 같게 `가 읽기 전용`, `나 읽기 쓰기`로 정했다.

## 3. 테스트와 확인 결과

새 테스트와 고친 테스트

```
test main_view::tests::lost_connection_keeps_error_message ... ok
test main_view::tests::reconnect_while_running_ends_previous_run ... ok
test main_view::tests::reconnect_during_export_removes_file ... ok
test main_view::tests::switch::lost_connection_keeps_error_until_next_connect ... ok
test main_view::tests::switch::kept_running_write_keeps_results ... ok
test main_view::tests::switch::failed_connect_also_clears ... ok
test main_view::tests::switch::save_dialog_open_during_switch_skips_export ... ok
test main_view::tests::switch::switch_mid_script_reports_progress ... ok
test main_view::tests::switch::switch_drops_rows_and_tabs ... ok
test main_view::tests::switch::read_only_rejection_is_cleared_by_switch ... ok
test main_view::tests::switch::reconnecting_same_connection_clears ... ok
test main_view::tests::switch::cancelled_prompt_keeps_results ... ok
test main_view::tests::switch::switch_while_export_finishes_keeps_file ... ok
test query_state::switch_tests::cut_export_mentions_file ... ok
test query_state::switch_tests::cut_run_names_previous_connection ... ok
test query_state::switch_tests::cut_script_tells_where_it_stopped ... ok
test query_state::switch_tests::finished_results_need_no_notice ... ok
```

(`cargo test --workspace` 기록에서 뽑았다. 첫 줄은 연결 끊김의 에러가 남는 기존 테스트로, 그대로 통과한다.)

변이 확인: `start_connect`에서 `clear_for_new_connection` 호출을 빼면, 비우거나 알리는 것을 보는 테스트 9개가 실패한다. 남기는 것을 보는 테스트(`cancelled_prompt_keeps_results`, `kept_running_write_keeps_results`, `switch_while_export_finishes_keeps_file`)는 지나치게 비우는 것을 막는 테스트라 그대로 통과한다.

```
test main_view::tests::switch::lost_connection_keeps_error_until_next_connect ... FAILED
test main_view::tests::switch::switch_while_export_finishes_keeps_file ... ok
test main_view::tests::switch::kept_running_write_keeps_results ... ok
test main_view::tests::switch::switch_mid_script_reports_progress ... FAILED
test main_view::tests::switch::reconnecting_same_connection_clears ... FAILED
test main_view::tests::switch::read_only_rejection_is_cleared_by_switch ... FAILED
test main_view::tests::switch::switch_drops_rows_and_tabs ... FAILED
test main_view::tests::switch::failed_connect_also_clears ... FAILED
test main_view::tests::switch::cancelled_prompt_keeps_results ... ok
test main_view::tests::switch::save_dialog_open_during_switch_skips_export ... FAILED
test main_view::tests::reconnect_while_running_ends_previous_run ... FAILED
test main_view::tests::reconnect_during_export_removes_file ... FAILED
```

(`switch` 필터에 걸린 다른 테스트 이름 줄은 뺐다.)

전체 확인
- `cargo fmt --all`: 적용
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과. 처음에는 `assert!(….is_empty())`가 `assert_is_empty`에 걸려 `assert_eq!(…, Vec::<String>::new())`로 고쳤다.
- `cargo test --workspace`(Docker 켬):

```
     Running unittests src\main.rs (… dadb_app-….exe)
test result: ok. 523 passed; 0 failed; 5 ignored; 0 measured; 0 filtered out; finished in 72.77s
     Running unittests src\lib.rs (… dadb_config-….exe)
test result: ok. 88 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.04s
     Running unittests src\lib.rs (… dadb_core-….exe)
test result: ok. 181 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 0.03s
```

  - 드라이버(MySQL, PostgreSQL, SQLite), SSH, doc 테스트를 합쳐 결과 묶음 48개, 통과 1,177, 실패 0, 무시 18(측정용)이다. 드라이버와 SSH는 고치지 않았다.
  - 이번 단계에서 `dadb-app`에 더한 테스트는 14개(단위 4, 화면 10)다. 고친 기존 테스트 2개는 수가 늘지 않는다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 실제 앱 확인에서 볼 것: 읽기 전용 연결의 거절 문구가 다른 연결로 바꾼 뒤 사라지는지, 실행 중에 바꾼 뒤 알림 줄에 이전 연결 이름이 보이는지.
- 아키텍처 문서의 세션 절에 "새 연결을 시작하면 결과 패널을 비운다"를 더한다.
