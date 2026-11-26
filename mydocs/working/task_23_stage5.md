# Task #23 5단계 보고서: CSV 내보내기

| 항목 | 값 |
|---|---|
| 이슈 | #23 |
| 브랜치 | `task/23-result-table-features` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_23.md](../plans/task_23.md) |
| 구현계획서 | [task_23_impl.md](../plans/task_23_impl.md) |
| 작성일 | 2026-11-26 |
| 승인 | 2026-11-26 (G3, "진행해") |

## 1. 한 일

**CSV 파일 쓰기**(새 파일 `csv_export.rs`, 수행계획서 3.5절)
- `CsvFile`(동기 I/O)
  - `create`: `{고른 이름}.part`를 만들고 BOM을 쓴다.
  - `write_header`: 열 이름 줄을 보이는 열 순서로 쓴다.
  - `write_rows`: 받아 둔 행을 쓴다. 순서 배열이 있으면 그 순서(보이는 순서)이고, 순서 배열보다 행이 많으면(다시 정렬하는 중에 붙은 행) 나머지는 표처럼 받은 순서로 뒤에 쓴다.
  - `write_chunk`: 이어 받은 묶음 하나를 받은 순서로 쓴다.
  - 칸은 core의 `write_field(Csv)`다(쉼표, CRLF, 감싸기, NULL은 빈 칸). 줄 하나를 `String`에 모아 `BufWriter`로 쓰고, 그 `String`은 되쓴다.
  - `finish`: 내보내고 파일을 닫은 뒤 고른 이름으로 바꾼다. 같은 이름의 파일이 있으면 바꾼다. 실패하면 `.part`를 지운다.
  - `abandon`, 그리고 끝내지 않고 버릴 때(`Drop`): `.part`를 지운다. 모아 둔 글자는 내보내지 않는다.
- 쓰는 작업 `start`: 백그라운드 실행기에서 `CsvFile`을 들고 명령(`ToWriter`: `Rows`, `Chunk`, `Finish`, `Abort`)을 차례로 처리하고 진행(`FromWriter`: `Wrote { rows }`, `Done`, `Failed`)을 보낸다. 시간대는 작업 안에서 `pc_time_zone()`으로 새로 만든다. 명령 송신자가 모두 없어지면 `Abort`와 같다.
- 저장 창의 기본 이름 `default_file_name`: `result_{YYYYMMDD}_{HHMMSS}.csv`(PC 시각).

**실행 상태**(`query_state.rs`)
- 새 상태 `Exporting { run, received, written }`, `Exported { shown, written, sorted }`, `ExportFailed { message, received }`
  - `Exporting`: 실행 중으로 본다(`active_run`이 그 실행, `can_cancel`). 더 받을 때를 표가 정하지 않는다(`wants_more`가 `false`). `Chunk`·`End`가 와도 상태는 그대로이고, 끝은 쓰는 작업이 다 썼다고 알릴 때 정한다. 취소하면 `Cancelling`, 세션을 버리면 `Cancelled`, 받기 실패면 `Failed`, 오래 닫힘이면 `IdleClosed`다.
- 상태를 바꾸는 순수 함수: `start_export`(더 받을 행이 남은 `Streaming`일 때만), `export_wrote`, `export_done`, `export_failed`. 내보내는 중이 아니면 그대로다.
- 상태 줄 문구(구현계획서 화면 문구 표 그대로): `CSV로 내보내는 중… 2,500행`, `CSV로 2,500행을 내보냈다(표에는 1,000행)`(정렬했으면 ` · 정렬은 반영하지 않았다`), `CSV를 쓰지 못했다: {원인}. 남은 행은 받아서 버린다`. 받는 중과 같이 여러 문장이면 앞에 문장 수, 뒤에 첫 응답까지 걸린 시간을 붙인다.
- 알림 문구: `closed_export_text`(`CSV로 10행을 내보냈다`, `받은 1,000행만 CSV로 내보냈다`), `export_failed_text`, `EXPORT_CANCELLED_TEXT`, `RESULT_CHANGED_TEXT`

**결과 패널**(`result_panel.rs`)
- 동작 `ExportCsv`, 상태 줄 버튼 `CSV로 내보내기`(id `export-csv`), 우클릭 메뉴의 `CSV로 내보내기…`. 보이는 탭에 열이 있을 때만 보인다.
- 저장 창(`prompt_for_new_path`): 이번 실행 중 마지막으로 내보낸 폴더, 없으면 `std::env::home_dir()`, 그것도 없으면 현재 폴더에서 열린다.
- 경로가 오면 저장 창을 띄울 때의 결과(새로 실행할 때마다 느는 번호)와 보이는 탭이 그대로인지 본다. 바뀌었으면 `결과가 바뀌어 CSV로 내보내지 않았다`만 알린다.
- **열린 결과**(마지막 문장의 결과에 더 받을 행이 남음): 상태를 `Exporting`으로 바꾸고, 받아 둔 행을 받은 순서로 보낸다. 이후로는 다음과 같이 이어 받는다.
  - `Wrote`가 오면 다음 묶음을 요청한다. 이미 요청해 둔 묶음이 있거나 끝을 받았으면 요청하지 않는다. 묶음 하나를 다 쓴 뒤에 다음을 요청하므로, 쓰는 동안 들고 있는 행은 묶음 하나다.
  - 온 묶음은 표에 붙이지 않고 쓰는 작업에 넘긴다. `End`가 오면 `Finish`를 보낸다.
  - `Done`이 오면 `Exported`로 끝난다.
- **닫힌 결과**(그 밖: 끝까지 받음, 취소, 오래 닫힘, 앞 문장 탭, 내보낸 뒤의 결과): 받아 둔 행을 보이는 순서(정렬, 열 순서)로 보내고 바로 `Finish`. 끝나면 알림으로 보인다. 다 받은 결과(`Done`, 잘리지 않은 앞 탭)만 `CSV로 N행을 내보냈다`이고, 나머지는 `받은 N행만 CSV로 내보냈다`다.
- **쓰기 실패**(열린 결과): 취소하지 않고 닫기만 보내고 `ExportFailed`. 남은 행은 세션이 받아서 버린다. 닫힌 결과의 실패는 알림만 남긴다.
- **그만두기**
  - 취소 버튼, 다시 실행, 다시 연결·연결 끊김, 읽기 전용 차단, 결과 받기 실패, 세션 작업 종료로 열린 결과가 `Exporting`이 아니게 되면 쓰는 작업에 `Abort`를 보낸다. 쓰는 작업이 `.part`를 지운다.
  - 다시 실행이 아니면 `CSV 내보내기를 취소했다. 파일은 남기지 않았다`를 알린다. 취소 버튼은 같은 처리 안에서 상태와 알림이 바뀐다.
- **창 닫기**(`show_closing`): `Abort`를 보내고 `.part`를 쓰는 작업을 기다리지 않고 바로 지운다. 취소는 지금처럼 메인 화면이 보낸다.
- 파일로 간 행이 있는 결과(`rows_to_file`)에는 그 뒤에 온 묶음을 표에 붙이지 않는다. 붙이면 표 중간이 빈다. 취소한 사이 결과가 먼저 끝나면(`Cancelling`에 `End`) 다 받은 것으로 보이지 않고 `Cancelled`로 끝낸다.
- 열린 결과를 내보내며 이어 받는 동안에는 그 탭의 버튼과 메뉴 항목을 숨긴다. 앞 탭은 그동안에도 내보낼 수 있다.

**가짜 드라이버**: `fake broken rows N`(첫 묶음 뒤의 묶음 요청이 서버 에러 22012로 실패). 첫 묶음 뒤 묶음의 동작(`Ready`, `Held`, `Broken`)을 enum 하나로 묶었다(clippy `struct_excessive_bools`).

## 2. 계획과 달라진 점

- **실제 앱 확인(계획 5번)을 6단계로 미뤘다.**
  - 100만 행 내보내기의 메모리·시간과 엑셀 확인은 실제 앱에서 SQL을 입력하고 OS 저장 창을 다뤄야 한다.
  - PC를 쓰는 동안 하면 키 입력과 포커스가 작업지시자의 창과 엉킨다(4단계에서 측정 창이 그려지지 않은 것과 같은 조건).
  - 6단계의 PC를 비워 두는 측정 시간에 함께 한다. 6단계 3번에 이미 "CSV 100만 행(5단계)"이 기록할 값으로 들어 있다.
- **`write_header`가 `io::Result<()>`를 돌려준다.** 계획 시그니처에는 반환이 없었다. 쓰기는 실패할 수 있다.
- **상태를 바꾸는 순수 함수를 더했다**(`start_export`, `export_wrote`, `export_done`, `export_failed`). 계획은 상태 이름만 정했다. DB 없이 단위 테스트한다.
- **계획이 정하지 않은 경우를 이렇게 정했다**
  - 열린 결과를 내보내며 이어 받는 동안에는 그 탭의 내보내기를 숨긴다. 같은 결과를 두 번 이어 받을 수 없다.
  - 취소와 결과 끝이 겹치면 `Cancelled`(위 1절)
  - 내보내는 중 `IdleClosed`는 `IdleClosed`. 다음 묶음을 곧바로 요청하므로 일어날 일이 거의 없지만, 닫히면 더 오지 않는다.
  - 결과 받기 실패 말고도 열린 결과가 내보내는 중이 아니게 되는 모든 경우(다시 연결, 연결 끊김, 읽기 전용 차단, 세션 작업 종료)에 내보내기를 그만두고 알린다.
  - 닫힌 결과를 쓰는 작업은 새로 실행해도 멈추지 않는다. 그 행은 `Arc`로 나눠 가진 것이라 새 결과와 상관없고, 끝나면 알림이 뜬다.
  - 끝내지 않고 버린 `CsvFile`(작업이 버려짐, 패닉)도 `.part`를 지운다.
- **계획에 없던 테스트**
  - `csv_export.rs`: `default_name_uses_local_time`, `part_path_appends_part`, `rows_follow_given_order_and_columns`, `writer_reports_progress_then_done`, `abort_or_dropped_sender_leaves_no_file`
  - `main_view.rs`: `export_follows_moved_columns`, `read_only_block_during_export_removes_file`, `fetch_failure_during_export_removes_file`, `cancel_racing_end_during_export_shows_cancelled`, `reconnect_during_export_removes_file`, `right_click_menu_exports_shown_tab`, `second_export_starts_in_last_folder`
- **테스트하지 않은 길**
  - 세션 작업이 내보내는 중에 죽는 경우: 가짜 드라이버는 `execute`에서만 패닉한다. 다른 경우와 같은 확인(`stop_export_if_ended`)을 부른다.
  - 내보내기를 시작할 때 이미 다음 묶음을 요청해 둔 경우에 다시 요청하지 않는 것: 두 번 요청해도 결과 파일은 같고 묶음 하나가 더 메모리에 있을 뿐이라 화면에서 보이지 않는다.
- **범위 밖으로 둔 것**: 창 닫기가 아닌 길로 앱이 끝날 때(로그오프, `on_app_quit`)는 `.part`가 남을 수 있다. GPUI가 200 ms만 기다리는 길이라 이번에 다루지 않았다.

## 3. 테스트와 확인 결과

**새 테스트 33개**
- `csv_export.rs`(9): `writes_bom_header_and_rows_then_renames`, `finish_replaces_existing_file`, `abandon_removes_part_file`, `create_failure_reports_failed`와 2절의 5개
- `query_state.rs`(7): `export_continues_only_an_open_result`, `exporting_is_active_and_cancellable_but_does_not_fetch`, `exporting_keeps_state_on_chunks_and_end`, `exporting_ends_on_failure_cancel_drop_or_idle_close`, `export_counts_written_rows_then_ends`, `export_status_texts`, `closed_export_notices`
- `main_view.rs`(17, 헤드리스. 저장 창은 `simulate_new_path_selection`으로 임시 폴더 안 경로를 고른다)
  - 계획의 10개: `export_open_result_continues_to_end`(2,501줄, 표 1,000행, 상태 줄), `export_sorted_open_result_uses_received_order`(id 1~2,500 차례, 정렬 문구, 표는 정렬 그대로), `export_closed_sorted_result_uses_visible_order`, `export_earlier_tab_writes_received_rows_only`, `export_tricky_values`(파일 내용 전체), `cancel_during_export_removes_file`(같은 처리 안에서 `Cancelling`과 알림, 끝나면 `Cancelled`, 파일 없음, 버튼 숨김), `write_failure_closes_without_cancel`(취소 0회, 문구, 다음 실행이 돈다), `rerun_during_export_aborts_export`, `result_changed_while_dialog_open_skips_export`, `closing_during_export_removes_part_file`(닫기 훅 직후 `.part` 없음)
  - 2절의 7개

**RED 확인**
- `csv_export.rs`: 시그니처만 두고 몸통이 에러를 돌려주게 해서 8개가 모두 `미구현`으로 실패했다(기본 이름 테스트는 뒤에 더해 컴파일 에러 뒤 빈 문자열로 실패).
- `query_state.rs`: 변형이 없어 컴파일 에러로 실패한 뒤, 변형과 빈 함수만 두고 돌려 6개가 실패했다. `exporting_keeps_state_on_chunks_and_end`는 그때 이미 통과했다(그 무렵 `Exporting`이 실행 중이 아니어서 이벤트를 버렸다). 아래 변이 M12로 잡는 것을 확인했다.
- `main_view.rs`: 13개가 `export-csv` 버튼이 없어 실패했다(`write_failure_closes_without_cancel`도 같다).
- 구현 뒤에 더한 테스트(`cancel_racing_end_…`, `fetch_failure_…`, `read_only_block_…`)와 강화한 단언(취소 직후 알림)은 아래 변이로 잡는 것을 확인했다.

```
test result: FAILED. 0 passed; 8 failed (csv_export, 미구현)
test result: FAILED. 9 passed; 7 failed (export 필터, 빈 함수)
test result: FAILED. 16 passed; 13 failed (export 필터, 버튼 없음)
```

**변이 확인**: 17개 모두 잡혔고, 되돌린 뒤 모두 다시 통과한다.

| | 바꾼 것 | 실패한 테스트 |
|---|---|---|
| M1 | 취소와 끝이 겹칠 때 `Cancelled`로 바꾸지 않음 | `cancel_racing_end_during_export_shows_cancelled` |
| M2 | `Wrote` 뒤에 다음 묶음을 요청하지 않음 | `export_open_result_continues_to_end` |
| M3 | 쓰기 실패에 취소도 보냄 | `write_failure_closes_without_cancel` |
| M4 | 이어 받은 묶음을 표에 붙임 | `export_open_result_continues_to_end` |
| M5 | 취소 버튼에서 내보내기를 바로 그만두지 않음 | `cancel_during_export_removes_file`(처음에는 살아남아 단언을 강화했다) |
| M6 | 창을 닫을 때 `.part`를 바로 지우지 않음 | `closing_during_export_removes_part_file` |
| M7 | 결과가 바뀌었는지 보지 않음 | `result_changed_while_dialog_open_skips_export` |
| M8 | 열린 결과를 정렬 순서로 씀 | `export_sorted_open_result_uses_received_order` |
| M9 | 닫힌 결과를 받은 순서로 씀 | `export_closed_sorted_result_uses_visible_order` |
| M10 | 세션을 버릴 때 내보내기를 그만두지 않음 | `reconnect_during_export_removes_file` |
| M11 | 마지막 폴더를 기억하지 않음 | `second_export_starts_in_last_folder` |
| M12 | `Exporting`에 `End`가 오면 `Done` | `exporting_keeps_state_on_chunks_and_end` |
| M13 | 파일로 간 결과 표시(`rows_to_file`)를 켜지 않음 | `export_open_result_continues_to_end` |
| M14 | 이어 받는 동안에도 버튼을 보임 | `cancel_during_export_removes_file` |
| M15 | 세션 이벤트 뒤에 내보내기가 끝났는지 보지 않음 | `fetch_failure_during_export_removes_file`(처음에는 살아남아 테스트를 더했다) |
| M16 | `CsvFile`을 버릴 때 `.part`를 지우지 않음 | `abandon_removes_part_file`, `abort_or_dropped_sender_leaves_no_file` |
| M17 | 읽기 전용 차단에서 내보내기를 그만두지 않음 | `read_only_block_during_export_removes_file` |

**전체 확인**

```
cargo fmt --all                                                         → 변경 없음
cargo clippy --workspace --all-targets -- -D warnings                   → exit 0
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → exit 0
cargo test --workspace                                                  → exit 0
test result: ok. 259 passed; 0 failed; 1 ignored (app)
test result: ok. 80 passed; 0 failed; 2 ignored (core)
cargo test -p dadb-app를 두 번 더 → 두 번 모두 259 passed
```

새 의존성은 없다(`tokio` 채널, `chrono` 시각은 이미 쓰고 있다).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- **6단계 측정 시간에 CSV 확인을 더한다**(약 5분): release 앱에서 `SELECT g, md5(g::text), now() FROM generate_series(1, 1000000) g`를 내보내며 1초 간격으로 Private Bytes를 재고(내보내기 전 대비 최대 증가, 걸린 시간), 엑셀이 있으면 파일을 열어 한글과 줄바꿈 칸을 본다.
- 6단계 문서: [아키텍처](../tech/architecture.md)의 결과 표 절에 CSV 내보내기(쓰는 작업, `.part`, 이어 받기 상태와 그만두는 경우, 묶음 하나씩 요청)를 적는다.
