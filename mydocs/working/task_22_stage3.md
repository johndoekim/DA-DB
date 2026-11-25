# Task #22 3단계 보고서: 여러 문장 실행

| 항목 | 값 |
|---|---|
| 이슈 | #22 |
| 브랜치 | `task/22-run-result-policy` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_22.md](../plans/task_22.md) |
| 구현계획서 | [task_22_impl.md](../plans/task_22_impl.md) |
| 작성일 | 2026-11-25 |
| 승인 | 2026-11-25 (G3, "ㄱㄱㄱ") |

## 1. 한 일

- **세션**(`session.rs`)
  - `Command::Execute { run, statements, first_rows }`, `SessionHandle::execute(run, statements, first_rows)`
  - 새 이벤트 `Statement { run, index, count }`: 문장을 보내기 직전에 보낸다.
  - `run_batch`: 문장마다 `CancelGate::begin` → `Statement` → 실행 → `end`. 첫 에러나 취소에서 멈춘다. 마지막 문장만 지금처럼 결과를 보낸다.
  - `discard`: 마지막이 아닌 문장이 행을 내면 끝까지 받아서 버린다(취소하지 않는다). 이 문장의 묶음은 화면에 보내지 않는다.
- **실행 전 판별**(`run_guard.rs`): `check_run(statements: &[&str], …)`. 보낼 문장마다 판별하고, 읽기 전용 연결에서는 하나라도 읽기 전용을 풀면 막는다. 미리 보기는 그 문장에서 만든다.
- **실행 상태**(`query_state.rs`)
  - `Progress { index, count }`, `Progress::ONE`
  - `QueryState::NothingToRun`(`실행할 문장이 없다`)
  - `status_text(columns, progress)`: 문장이 여럿이면 실행 중 `문장 2/5 실행 중…`, 끝나면(받는 중 포함) 앞에 `문장 5개 실행 · `, 첫 문장이 아닌 곳에서 실패하면 `문장 3/5에서 실패(앞 2개는 실행됨): …`
- **에디터**(`sql_editor.rs`): `selection()`. 선택이 없으면 커서 위치의 빈 범위다(`EditorState::selected_range`, `cursor`).
- **화면**(`main_view.rs`)
  - Ctrl+Enter가 에디터 글과 선택 범위를 넘기고, `request_run`이 `statements_to_run`으로 보낼 문장을 고른다. 비었으면 `show_nothing_to_run`
  - `LastRun { run, source, ranges, current }`: `Statement` 이벤트로 `current`를 바꾼다. 실행 중인 쓰기 확인은 `source[ranges[current]]` 한 문장만 본다.
  - 서버 에러 위치에 그 문장의 시작 위치(글자 수)를 더해 에디터 커서를 옮긴다.
  - `run(source, ranges, mode)`. 측정 모드는 SQL 전체를 한 문장으로 보낸다.
- **결과 패널**: `run(run, statements, …)`, 진행(`Progress`)을 들고 `Statement` 이벤트로 바꾼다. `show_nothing_to_run`
- 측정 모드(`cancel_probe.rs`)는 `Progress::ONE`으로 상태 줄을 남긴다.

## 2. 계획과 달라진 점

- **실행할 문장이 없을 때 실행 중인 실행이 있으면 상태를 바꾸지 않는다.** 계획은 `NothingToRun`을 보인다고만 했다. 그 실행을 말없이 취소하면 #20의 실행 중인 쓰기 확인을 건너뛰게 되고, 상태만 바꾸면 그 실행을 더는 취소할 수 없다. 실행 중이 아니면 `NothingToRun`을 보인다.
- **여러 문장 실패 문구에는 위치(`N번째 글자`)를 붙이지 않는다.** 그 위치는 문장 안의 위치라 헷갈린다. 커서는 그 자리로 옮긴다. 첫 문장의 실패는 지금 문구(위치 포함) 그대로다.
- **`rerun_asks_only_when_current_statement_writes`를 두 테스트로 나눴다**: `rerun_asks_when_current_statement_writes`, `rerun_does_not_ask_when_current_statement_reads`. 한 연결에서 잠든 쓰기를 정리하는 과정이 끼면 테스트가 흐려진다.
- **기존 세션 테스트**: 실행마다 `Statement`가 먼저 오므로 `next_event`가 이를 건너뛰게 했다(새 테스트는 `next_any_event`로 본다). `session_panic_closes_events`도 진행 알림은 건너뛰고 채널이 닫히는지만 본다.
- **clippy `single_range_in_vec_init`**: 범위 하나짜리 `vec![0..n]`을 `std::iter::once(0..n).collect()`로 썼다.

## 3. 테스트와 확인 결과

**새 테스트**
- `session.rs`: `batch_runs_in_order_and_reports_last_result`, `batch_stops_at_first_error`, `batch_discards_intermediate_rows`, `cancel_stops_batch`
- `run_guard.rs`: `checks_only_given_statements`, `read_only_blocks_if_any_statement_lifts`
- `query_state.rs`: `batch_status_texts`
- `main_view.rs`: `ctrl_enter_runs_statement_at_cursor`, `ctrl_enter_runs_selected_statements`, `risky_statement_outside_cursor_is_not_asked`, `error_in_second_statement_moves_cursor_there`, `empty_editor_shows_nothing_to_run`, `rerun_asks_when_current_statement_writes`, `rerun_does_not_ask_when_current_statement_reads`

**RED 확인**: 테스트를 먼저 쓰고 돌렸다. 새 이름이 없어 컴파일 에러로 실패했다(`no variant named Statement found for enum SessionEvent`, `no variant … NothingToRun`, `unresolved import super::Progress`, 인자 수가 맞지 않음 등 50개).

**변이 확인**: `Statement` 이벤트로 `current`를 바꾸지 않게, 그리고 에러 위치에 문장 시작 위치를 더하지 않게 바꾸고 돌렸다. 되돌린 뒤 둘 다 통과한다.

```
test main_view::tests::error_in_second_statement_moves_cursor_there ... FAILED
test main_view::tests::rerun_asks_when_current_statement_writes ... FAILED
test result: FAILED. 0 passed; 2 failed; 0 ignored; 0 measured; 166 filtered out; finished in 5.96s
```

**#20 확인 창 테스트**: 모두 그대로 통과한다(판별 대상이 에디터 전체에서 보낼 문장으로 바뀌었지만, 기존 테스트는 한 문장만 입력한다).

**흔들림 확인**: `cargo test -p dadb-app`를 3번 돌려 모두 167개 통과했다.

**전체 확인**

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings                        → 통과
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → 통과
cargo test --workspace                                                       → 모두 통과, 실패 0
  app 167(+1 무시), config 52, core 60(+1 무시), 드라이버 단위 33, 드라이버 목록 1
  드라이버 통합: 취소 8, 연결 7, 쿼리 12, 읽기 전용 4, 스트리밍 4(+2 무시), TLS 16, 타입 7
cargo test -p dadb-app --features frame-probe                                → 192 통과(+1 무시)
```

실제 앱에서 여러 문장을 실행하는 확인은 구현계획서대로 7단계에서 한다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계: `Execute`의 `first_rows`와 `discard`의 묶음 크기가 `ChunkLimit`이 된다. `send_chunk`의 "요청보다 적으면 끝"을 `finished()`로 바꾼다.
- 5단계: `status_text`에 `elapsed` 인자가 는다. `Timing`은 마지막 문장의 첫 응답이나 실패 직전에 보낸다(`run_batch`가 첫 `begin`의 시각을 잰다).
- 6단계: 창을 닫을 때의 실행 중인 쓰기 확인도 `running_sql`(지금 문장 하나)을 쓴다.
