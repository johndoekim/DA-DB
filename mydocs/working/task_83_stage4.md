# Task #83 4단계 보고서: 앱 - 다시 실행해 내보내기

| 항목 | 값 |
|---|---|
| 이슈 | #83 |
| 브랜치 | `task/83-export-formats` |
| 마일스톤 | P2 |
| 수행계획서 | [task_83.md](../plans/task_83.md) |
| 구현계획서 | [task_83_impl.md](../plans/task_83_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `export_dialog.rs`
  - 범위 선택 상자(`export-scope`)와 설명(`export-scope-help`)을 더했다. `ExportScope::Result`("지금 결과")와 `ExportScope::Rerun`("다시 실행해 모든 행")이 있다.
    - "지금 결과"의 설명: "보이는 열 순서와 거르기대로 쓴다. 더 받을 행이 남았으면 이어 받아 쓴다".
    - "다시 실행해 모든 행"의 설명: "문장을 다시 실행해 모든 행을 표에 받지 않고 파일로 쓴다. 거르기는 적용하고 표의 정렬은 반영하지 않는다".
  - 범위 상자는 다시 실행할 수 있을 때만 보인다(`RerunChoice::Available`). 범위는 기억하지 않아 창은 늘 "지금 결과"로 열린다. 무거운 문장을 모르고 다시 실행하지 않게 하려는 것이다.
  - 선택 상자를 만드는 일과 고른 것을 받는 구독을 `choice_select` 하나로 합쳤다. 같은 꼴의 구독 네 개가 `ExportForm::new`를 100줄 넘게 늘렸기 때문이다.
- `result_panel.rs`
  - `can_rerun`: 다시 실행할 수 있는 조건이다. 보이는 탭이 마지막 문장의 결과이고, 그 실행의 문장이 있고, 결과를 낸 문장(`sort_base`)이 읽기(`is_read_only_sql`)여야 한다. 여러 문장을 실행했으면 마지막 문장만 다시 실행한다.
  - `rerun_export_to`: 저장 창에서 경로를 고르면 다음 순서로 진행한다.
    - 끝에 바꿀 수 있는 파일인지 확인한다(`check_target`). 이것은 지금 결과를 내보낼 때와 같다.
    - 창을 연 뒤 결과가 바뀌지 않았는지 다시 확인한다.
    - 쓸 파일과 방법(`RerunFile`)을 `RerunExportRequested`에 담아 보낸다. 방법은 경로, 형식, 창을 연 때의 열 이름, 열 순서, 거르기, 표를 정렬했는지다.
    - 이때는 `.part`를 만들지 않는다.
  - `run`이 `RunOrigin::Export`를 받으면 쓸 파일을 `pending_rerun`에 둔다.
    - 결과를 낸 원래 문장과 서버 정렬 안내는 `sort_base`로 이어 간다.
    - 탭 이름은 서버 정렬처럼 원래 문장으로 짓는다.
  - `start_rerun_export`: 다시 실행한 결과의 열 정보가 오면 실행된다.
    - 열 이름이 창을 연 때와 같으면 이어 받기 내보내기(`LiveExport`, `FileSource::Rerun`)를 시작한다. 묶음은 표에 붙이지 않고 파일로 간다.
    - 열 이름이 다르면 열 순서와 거르기가 맞지 않으므로 쓰지 않는다. 대신 "다시 실행한 결과의 열이 달라 …로 내보내지 않았다. 결과는 표에 받는다"를 알린다.
    - 세션이 첫 묶음을 아직 요청하지 않았으면 여기서 요청한다.
  - `stop_export_if_ended`: 다시 실행이 열 정보 없이 끝나면(실패, 취소, 열 없는 문장, 세션 끊김) 쓸 파일을 버린다. 그리고 "다시 실행해 결과를 받지 못해 …로 내보내지 않았다"를 알린다.
- `live.rs`: `RunOrigin::Export(RerunExport { base, notice, file })`와 `RerunExportRequested { sql, export }`. `RunOrigin`은 `Eq`를 뺐다(`RowFilter`가 `f64`를 든다).
- `sql_workspace.rs`, `main_view.rs`: 결과 패널의 요청을 `WorkspaceEvent::RerunExport`로 넘긴다.
  - 화면은 `run_server_sort`처럼 `request_run`으로 실행한다. 그래서 실행 전 확인, 같은 연결의 다른 탭, 실행 기록이 에디터 실행과 같다.
  - 서버 에러 위치로 에디터 커서를 옮기는 것은 에디터 글을 실행했을 때만 한다(`matches!(origin, RunOrigin::Editor)`).
- `query_state.rs`
  - `FileRows.source`(`FileSource::Table`, `FileSource::Rerun`)를 더했다.
  - 다시 실행해 내보낸 상태 줄은 "다시 실행해 CSV로 2,500행을 내보냈다"다. 표에 받은 행이 없으므로 "(표에는 …행)"을 적지 않는다. 같은 글을 `exported_text`로 뺐다(`plain_text`가 100줄을 넘었다).
  - 알림 문구 `rerun_not_exported_text`와 `rerun_columns_changed_text`를 더했다.

## 2. 계획과 달라진 점

- 다시 실행할 문장: 계획은 "`SortBase`에 실제로 실행한 문장을 더한다"였다. 이미 실행의 문장 목록(`run_statements`, 3단계)을 들고 있으므로 그 마지막 문장을 쓴다. 서버에서 정렬한 결과면 감싼 글이다.
- `RerunExport`의 내용: 계획의 `{ path, spec, file: FileRows }` 대신 `{ base, notice, file: Arc<RerunFile> }`이다. 다시 실행해도 다음 서버 정렬과 내보내기의 바탕이 원래 문장이어야 해서 원래 문장과 안내를 함께 넘긴다. 쓸 방법(열 이름, 순서, 거르기, 정렬)은 결과 패널만 읽으므로 `RerunFile`에 숨겼다.
- 열 이름 확인을 더했다. 창을 연 뒤 테이블이 바뀌어 다시 실행한 결과의 열이 다르면 열 번호에 걸린 열 순서와 거르기가 엉뚱한 열에 걸린다. 그래서 쓰지 않고 결과를 표에 받는다. 가짜 드라이버로는 같은 문장의 열을 바꿀 수 없어 테스트는 문구만 본다.
- 범위 이름: 3단계 보고서에는 "보이는 행"이라 적었지만 "지금 결과"로 정했다. 열린 결과는 보이는 행뿐 아니라 남은 행도 이어 받아 쓰기 때문이다.
- 행이 없는 결과(열은 있고 0행): 계획의 "행 없음이면 `.part`를 남기지 않는다"는 열 있는 결과가 오지 않은 경우(실패, 취소, 명령)로 읽었다. 열만 있고 0행인 결과는 지금 결과를 내보낼 때처럼 열 이름만 든 파일을 쓴다.
- 테스트를 구현 뒤에 썼다(계획은 실패하는 테스트를 먼저 쓴다). 대신 `start_rerun_export` 호출을 빼고 돌려 4개(`writes_all_rows`, `cancel`, `keeps_filters`, `server_sorted`)가 실패하는 것을 확인한 뒤 되돌렸다.
- 실패 테스트는 서버 정렬한 결과에 `FakeState.refuse_server_sort`를 켜서 다시 실행을 실패시킨다. 같은 문장이 처음에는 되고 다시 실행하면 실패하는 가짜 문장이 따로 없어서다.

## 3. 테스트와 확인 결과

새 테스트(`crates/app/src/main_view/tests/export.rs`):

- `rerun_export_writes_all_rows_without_table_rows`: `select fake rows 2500`(표에 1,000행)을 다시 실행해 내보낸다.
  - 파일에는 2,500행이 `id` 1~2,500 차례로 들고, `.part`는 남지 않는다.
  - 표는 0행이다.
  - 상태 줄은 "다시 실행해 CSV로 2,500행을 내보냈다"다.
  - 실행 기록에 같은 문장이 두 번 남는다.
  - 창을 다시 열면 범위가 "지금 결과"다.
- `rerun_export_is_only_for_read_statements`: 범위 상자가 언제 보이는지 본다.
  - 쓰기로 분류되는 `fake rows 10`에는 범위 상자가 없다.
  - 여러 문장 실행에서 앞 문장 탭에는 없고, 마지막 문장 탭에는 있다.
- `rerun_export_keeps_filters_and_notes_sort`: 정렬하고 `id > 2490`으로 거른 결과를 다시 실행해 내보낸다.
  - 받아 둔 1,000행에는 맞는 행이 없지만, 파일에는 2,491~2,500이 받은 순서로 든다.
  - 상태 줄은 "다시 실행해 CSV로 10행을 내보냈다 · 거르기에 맞는 행만 썼다 · 정렬은 반영하지 않았다"다.
- `rerun_export_cancel_leaves_no_part`: `select fake slow rows 500000`을 다시 실행해 쓰는 도중 취소한다.
  - 열 정보가 온 뒤 `.part`가 생긴다.
  - 취소하면 파일도 `.part`도 없고, "CSV 내보내기를 취소했다. 파일은 남기지 않았다"를 알린다.
- `rerun_export_without_rows_leaves_no_file`: 다시 실행이 서버 에러로 실패하는 경우다.
  - 파일도 `.part`도 없다.
  - 알림은 "다시 실행해 결과를 받지 못해 CSV로 내보내지 않았다"이고, 상태는 실패다.
  - 에디터 글은 그대로다.
- `rerun_export_of_server_sorted_result_reruns_wrapped_sql`: 서버에서 내림차순으로 정렬한 결과를 다시 실행해 내보낸다.
  - 감싼 글을 보내고, 파일에는 2,500~1이 서버가 정렬한 차례로 든다.
  - 탭 안내 "서버에서 정렬했다(id 내림차순)"와 탭 이름 "1: select fake rows 2500"은 그대로다.

`query_state.rs`: `rerun_export_texts_name_the_rerun`는 다시 실행해 내보낸 상태 줄(거르기·정렬·XLSX 포함)과 두 알림 문구를 본다.

```
$ cargo test -p dadb-app rerun_export
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 907 filtered out; finished in 4.93s

$ cargo test -p dadb-core
test result: ok. 302 passed; 0 failed; 3 ignored; 0 measured; 0 filtered out; finished in 1.57s

$ cargo test -p dadb-app -- --test-threads=4
test result: ok. 907 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out; finished in 194.77s

$ cargo fmt --all -- --check
$ cargo clippy --workspace --all-targets -- -D warnings
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
(경고 없음)
```

`start_rerun_export` 호출을 뺀 트리에서 돌린 결과:

```
test main_view::tests::export::rerun_export_writes_all_rows_without_table_rows ... FAILED
test main_view::tests::export::rerun_export_cancel_leaves_no_part ... FAILED
test main_view::tests::export::rerun_export_keeps_filters_and_notes_sort ... FAILED
test main_view::tests::export::rerun_export_of_server_sorted_result_reruns_wrapped_sql ... FAILED
test result: FAILED. 3 passed; 4 failed
```

처음 clippy에서 걸린 것과 고친 방법:

- `too_many_lines`가 두 곳에서 걸렸다.
  - `ExportForm::new`: 선택 상자와 구독을 `choice_select`로 합쳤다.
  - `QueryState::plain_text`: `exported_text`로 뺐다.
- `semicolon_if_nothing_returned`, `single_match_else`, `assertions_on_constants`(테스트의 상수 비교를 지웠다).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

5단계는 자식 세션에서 실제 앱으로 확인한다.

- 확인할 것:
  - 범위 상자와 설명
  - 테이블 이름 칸의 한글 입력
  - 10만 행 PostgreSQL 결과를 형식마다 다시 실행해 내보낸 파일(엑셀 COM, `ConvertFrom-Json`, `psql`)
- 측정할 것:
  - 실행 파일 크기
  - 콜드 스타트
  - 내보내는 동안 메모리
  - 다시 실행해 내보내기 도중 취소
