# Task #23 2단계 보고서: 결과 탭

| 항목 | 값 |
|---|---|
| 이슈 | #23 |
| 브랜치 | `task/23-result-table-features` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_23.md](../plans/task_23.md) |
| 구현계획서 | [task_23_impl.md](../plans/task_23_impl.md) |
| 작성일 | 2026-11-26 |
| 승인 | 2026-11-26 (G3, "승인 후 진행") |

## 1. 한 일

여러 문장을 실행하면 열 있는 결과를 낸 문장마다 결과 탭이 생긴다(수행계획서 3.6절).

**세션**(`session.rs`)
- 새 이벤트 `SessionEvent::Earlier { run, index, result }`, `EarlierResult::{Rows { columns, chunk, truncated }, Dropped }`.
- `SessionHandle::execute(run, statements, first, earlier)`: `earlier`는 첫 묶음을 보낼 앞 결과의 최대 수다. 결과 패널은 `EARLIER_TABS`(19)를 넘긴다.
- 마지막이 아닌 문장이 열 있는 결과를 내면(`discard`)
  - 보낸 앞 결과가 `earlier`개보다 적으면 첫 묶음을 받는다. 스트림이 끝을 아직 읽지 않았으면 한 묶음을 더 받아 본다(`first_rows`). 없으면 `truncated: false`, 있으면 `true`이고 그 묶음은 버린다. `Earlier { Rows }`를 보낸 뒤 남은 행은 지금처럼 받아서 버린다.
  - 이미 `earlier`개를 보냈으면 `Earlier { Dropped }`를 보내고 받아서 버린다.
  - 첫 묶음을 받은 뒤 실패하면 받은 만큼을 `truncated: true`로 보낸 뒤 `Failed`를 보낸다. 첫 묶음부터 실패하면 `Earlier` 없이 `Failed`만 보낸다.
- 마지막 문장은 그대로다(`Columns`, `Chunk`, `End`, 오래 열린 결과). 취소·닫기 순서(`CancelGate`)도 바꾸지 않았다.

**결과 패널**(`result_panel.rs`)
- 지금까지의 표를 마지막 문장의 결과(`live`)로 둔다. 실행 상태, 진행, 시간, 세션은 그대로 `live`의 delegate가 든다.
- 앞 문장 탭(`ResultTab { table, label, truncated, _subscriptions }`)은 `Earlier { Rows }`가 오면 만든다. delegate는 세션 없이 첫 묶음과 `Done { rows }` 상태만 든다. 표마다 열 너비 구독과 다시 그리기 구독을 따로 두고, 탭을 버리면 함께 버린다.
- 보이는 탭(`ShownTab::{Earlier(n), Live}`)
  - 앞 탭이 생기면 그 탭을 보인다.
  - `live`에 열이 오면 `Live`를 보인다.
  - 새로 실행하면 앞 탭을 모두 버리고 `Live`로 돌아간다.
- 탭 줄(`TabBar`, id `result-tabs`)은 탭이 둘 이상일 때만 그린다. 탭 수는 앞 탭 수 + (`live`에 열이 있으면 1)이다. 탭을 누르면 그 탭의 표를 그린다.
- 상태 줄
  - `query-status`는 지금 문구 그대로다. 넘친 결과가 있으면 뒤에 ` · 결과 {k}개는 탭 상한(20개)을 넘어 버렸다`를 붙인다.
  - 앞 탭을 볼 때는 `tab-status`에 `{rows}행 × {cols}열`, 또는 `처음 {rows}행만 받았다(나머지는 받아서 버렸다) · {cols}열`을 보인다.
- `handle_event`가 창(`&mut Window`)을 받는다. 앞 탭의 표(`TableState::new`)를 만들 때 필요하다. `MainView::on_session_event`가 넘긴다.

**순수 함수**(`query_state.rs`)
- `EARLIER_TABS = 19`
- `tab_label(index, sql)`
  - 이어진 공백 문자(줄바꿈 포함)는 공백 하나로 줄인다.
  - 앞부분은 글자 묶음 30개에서 자르고 `…`를 붙인다. 자르기는 core `display_text`에 맡겨 셀 표시와 같게 했다(app은 `unicode-segmentation`을 직접 쓰지 않는다).
  - 아주 긴 문장은 앞 400글자만 훑는다.
- `earlier_tab_text(rows, columns, truncated)`, `dropped_text(dropped)`

**그 밖**
- delegate의 고유 함수 `cell_text`를 `display_cell`로 바꿨다(#7 M-8, 구현계획서 공통 제약).

## 2. 계획과 달라진 점

- **`display_cell` 이름 바꾸기를 이 단계에서 했다**: 계획은 4단계(복사)와 함께였다. 이 단계의 탭 테스트가 셀을 읽어서 먼저 바꿨다.
- **가짜 드라이버의 `chunk_requests`를 3단계로 미뤘다**: 이 값을 쓰는 테스트(#9 M-6)가 3단계에 있다.
- **`shown_table()`은 테스트 전용이 아니다**: 그리기가 쓴다.
- **`ResultTab`에 구독 필드**: 계획의 필드 셋에 더했다. 계획 본문의 "탭을 버리면 구독도 버린다"를 지키려는 것이다.
- **앞 탭의 묶음이 열 정보와 다르면**(드라이버 버그): 실행을 실패로 바꾸지 않고, 열만 있고 행이 없는 탭을 보인다. 그때는 세션이 이미 다음 문장으로 넘어갔기 때문이다. 계획에는 정해 두지 않은 경우다.
- **화면 테스트에서 탭 줄 찾기**: GPUI Kit 테스트 도구는 `TabBar` 자체를 `try_find`로 찾지 못한다. 그 안의 탭(id가 번호)이 `result-tabs` 경로 아래 있는지로 본다(도우미 `tab_bar_shown`). 탭을 누르는 것은 `within("result-tabs").click(n)`이다.
- **계획에 없던 테스트 넷**: `earlier_result_without_rows_has_no_chunk`(행이 없는 앞 결과), `tab_label_of_huge_statement_is_short`(1 MB짜리 문장), `earlier_tab_text_tells_whether_rows_were_cut`, `dropped_text_names_the_tab_limit`

## 3. 테스트와 확인 결과

**새 테스트**
- `session.rs`: `batch_reports_each_earlier_result`, `exact_chunk_earlier_result_is_not_truncated`, `earlier_result_without_rows_has_no_chunk`, `earlier_results_over_limit_are_dropped`, `cancel_during_earlier_result_stops_batch`
- 고친 테스트: `batch_discards_intermediate_rows`는 `Earlier`를 받은 뒤 `Command`를 받고, 받아서 버린 행이 2,500행인지도 본다. `cancel_between_statements_reports_next_turn`은 첫 문장의 `Earlier`를 건너뛴다. 나머지 세션 테스트는 새 인자(`EARLIER_TABS`)만 더했다.
- `query_state.rs`: `tab_label_collapses_whitespace_and_cuts_at_graphemes`, `tab_label_of_huge_statement_is_short`, `earlier_tab_text_tells_whether_rows_were_cut`, `dropped_text_names_the_tab_limit`
- `main_view.rs`(헤드리스): `each_result_gets_a_tab`, `single_result_has_no_tab_bar`, `rerun_replaces_tabs`, `failure_keeps_earlier_tabs`, `tabs_over_limit_report_dropped`

**RED 확인**: 테스트를 먼저 쓰고 돌렸다. 새 이름과 인자가 없어 컴파일 에러로 실패했다.

```
error[E0061]: this method takes 3 arguments but 4 arguments were supplied (32곳)
error[E0432]: unresolved import `crate::query_state::EARLIER_TABS`
error[E0432]: unresolved import `crate::result_panel::ShownTab`
error[E0432]: unresolved import `super::EarlierResult`
error[E0432]: unresolved imports `super::dropped_text`, `super::earlier_tab_text`, `super::tab_label`
error[E0599]: no method named `shown_tab` found for reference `&ResultPanel` in the current scope
error[E0599]: no method named `shown_table` found for reference `&ResultPanel` in the current scope
error[E0599]: no method named `tab_labels` found for reference `&ResultPanel` in the current scope
error[E0599]: no variant named `Earlier` found for enum `SessionEvent` (3곳)
error: could not compile `dadb-app` (bin "dadb-app" test) due to 42 previous errors
```

구현 뒤 첫 실행에서 `each_result_gets_a_tab`이 `exists(cx, handle, "result-tabs")`에서 실패했다. 탭 이름은 맞았고, 테스트 도구가 `TabBar`를 찾지 못한 것이었다(2절). 도우미를 고친 뒤 통과했다.

```
test result: ok. 202 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 7.65s
```

**변이 확인**: 모두 잡혔고, 되돌린 뒤 202개가 다시 통과한다.

| 바꾼 것 | 실패한 테스트 |
|---|---|
| 첫 묶음 뒤 한 묶음 더 받아 보기에서 "끝"을 "더 있음"으로 | `exact_chunk_earlier_result_is_not_truncated` |
| 앞 결과를 보낸 뒤 남은 수를 줄이지 않음 | `earlier_results_over_limit_are_dropped`, `tabs_over_limit_report_dropped` |
| 결과가 하나여도 탭 줄을 그림 | `single_result_has_no_tab_bar`, `rerun_replaces_tabs`, `failure_keeps_earlier_tabs` |
| 다시 실행할 때 앞 탭을 버리지 않음 | `rerun_replaces_tabs` |

**전체 확인**

```
cargo fmt --all                                                         → 변경 없음
cargo clippy --workspace --all-targets -- -D warnings                   → exit 0
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → exit 0
cargo test --workspace                                                  → exit 0
test result: ok. 202 passed; 0 failed; 1 ignored (app)
test result: ok. 80 passed; 0 failed; 1 ignored (core)
test result: ok. 52 passed (config), 33 passed, 16·15·8·7·7·6·4·1 passed (드라이버 통합 테스트, Docker)
```

**쿼리 취소 회귀**(`check_cancel.ps1`, release, `postgres:18-alpine`, 5회씩 두 번)

```
1회: 다음 프레임 33 ms('취소됨(0행 받음)'), UI 취소됨 66 ms, 서버 멈춤 14 ms(state=idle), 연결 유지 예 (pid 126)
2회: 다음 프레임 16 ms('취소됨(0행 받음)'), UI 취소됨 33 ms, 서버 멈춤 19 ms(state=idle), 연결 유지 예 (pid 135)
3회: 다음 프레임 16 ms('취소됨(0행 받음)'), UI 취소됨 33 ms, 서버 멈춤 15 ms(state=idle), 연결 유지 예 (pid 144)
4회: 다음 프레임 17 ms('취소됨(0행 받음)'), UI 취소됨 33 ms, 서버 멈춤 14 ms(state=idle), 연결 유지 예 (pid 153)
5회: 다음 프레임 16 ms('취소됨(0행 받음)'), UI 취소됨 33 ms, 서버 멈춤 17 ms(state=idle), 연결 유지 예 (pid 163)

요약 (5회)
  다음 프레임: 최대 33 ms
  서버 멈춤: 최대 19 ms, 중앙값 15 ms (20ms 간격 확인이라 실제보다 길게 나온다)
판정(다음 프레임에 취소 상태, 서버 1초 안, 연결 유지): 통과
```

- 판정은 "취소한 다음 프레임의 상태 줄이 취소 상태인지"다. 두 번 모두 다섯 회 전부 다음 프레임에 취소 상태였다.
- 다음 프레임까지의 시간은 첫 번째 묶음(Git Bash에서 실행, 출력 글자가 깨져 위에 붙이지 않음)에서 최대 17 ms였다. 둘째 묶음의 1회만 33 ms다. 그 회에서 다음 프레임 자체가 한 번 늦게 그려진 것이다. 이 단계는 실행 경로의 화면 쪽(탭 줄은 결과가 하나면 그리지 않음)과 앞 문장 처리만 바꿨고 `pg_sleep` 한 문장에는 앞 결과가 없다.
- 서버 멈춤은 첫 묶음에서 최대 42 ms, 중앙값 22 ms였다. #22 최종 보고서는 다음 프레임 최대 17 ms, 서버 최대 34 ms였다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3~5단계의 정렬, 열 옮기기, 복사, CSV는 탭마다 따로다. 보이는 탭의 표는 `shown_table()`이고, 앞 탭의 delegate는 세션이 없고 상태가 `Done`이다.
- 앞 탭에는 다음 묶음이 없다(`has_more`가 `false`). 정렬해도 "받은 행만 정렬" 안내는 마지막 결과에만 해당한다.
- 측정(`scroll_probe`)과 취소 확인(`cancel_probe`)은 `table()`(= `live`)을 그대로 쓴다. 측정 쿼리는 문장 하나라 탭 줄이 없다.
