# Task #54 2단계 보고서: 트랜잭션 밖의 읽기 결과는 취소로 닫기

| 항목 | 값 |
|---|---|
| 이슈 | #54 |
| 브랜치 | `task/54-idle-cancel-stale-result` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_54.md](../plans/task_54.md) |
| 구현계획서 | [task_54_impl.md](../plans/task_54_impl.md) |
| 작성일 | 2026-12-07 |
| 승인 | 작업지시자의 "응 쭉 진행해줘" 지시(2026-12-07)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **판단 함수**(`run_guard.rs`)
  - `IdleClose { Cancel, Drain }`과 `idle_close(dialect, access, sql, transaction)`. 상태가 `Idle`이고 쓰기 문장이 아니면 `Cancel`, 그 밖은 `Drain`이다. `match`에 `_` 갈래는 없다.
  - "쓰기 문장"은 비공개 `is_write(dialect, access, sql)`로 뗐다. 읽기 전용 연결이면 늘 아니고, 아니면 `!is_read_only_sql`이다. `running_write`(실행 중인 쓰기 확인, #20)도 이 함수를 쓴다. 동작은 같다.
  - 문서 주석에 트랜잭션 안과 트랜잭션 밖 쓰기 결과를 빼는 까닭을 적었다.
- **세션**(`session.rs`)
  - `start_session`이 `dialect`, `access`를 받는다. `connect`(테스트)와 `open`이 이미 가진 값을 넘긴다.
  - 세션 작업의 `Exchange`에 `CloseRule { dialect, access, transaction }`을 둔다. `for_result(sql)`가 그때의 상태 칸을 읽어 `idle_close`를 부른다.
  - 오래 열린 결과를 닫을 때(한 묶음을 더 받아 남은 행이 있으면) `IdleClosed`를 보낸 뒤 `Cancel`이면 `gate.cancel(run)`을 부른다. 어느 쪽이든 `drain`으로 결과가 끝날 때까지 받는다. 취소가 걸리면 드라이버가 `Cancelled`를 돌려주고 `drain`이 조용히 끝난다.
  - `IdleClosed`, `execute`, `drain`의 문서 주석을 새 동작으로 고쳤다.
  - 화면 이벤트와 상태 줄 문구는 그대로다.
- **테스트**
  - 판단 함수: `idle_read_outside_transaction_is_cancelled`(`SELECT`, 앞 주석, `WITH … SELECT`, `SHOW`, `EXPLAIN`), `write_result_outside_transaction_is_drained`(`DELETE … RETURNING`, 데이터를 바꾸는 `WITH`, `EXPLAIN ANALYZE DELETE`, MySQL `CALL`, SQLite `INSERT … RETURNING`), `open_transaction_is_drained`(`InTransaction`·`Failed` × 두 접근 방식), `read_only_connection_cancels_any_statement_outside_transaction`(MySQL `CALL`, `SELECT f()`)
  - 세션: `idle_read_outside_transaction_is_cancelled`, `idle_read_inside_transaction_is_drained`, `idle_close_on_read_only_connection_cancels`, `idle_cancel_that_never_arrives_still_drains`, `execute_after_idle_cancel_runs`
  - 기존 `idle_close_drains_without_cancel`의 이름을 `idle_write_result_is_drained`로 바꾸고, `fake …`가 쓰기로 분류되는 경우라고 주석을 달았다.

## 2. 계획과 달라진 점

- **`idle_write_result_is_drained`에 100 ms 기다림을 더했다.** 변이 확인에서 "늘 `Cancel`"로 바꿔도 이 테스트가 통과했다. 취소 요청은 다른 작업이 세므로, 받은 행이 5,000이 된 바로 그때 취소 수를 보면 아직 0일 수 있다. 같은 파일의 다른 테스트처럼 잠깐 둔 뒤 확인하게 고쳤고, 다시 변이를 넣어 이 테스트가 실패하는 것을 봤다.
- `execute_after_idle_cancel_runs`는 취소 수를 "1 이상"으로 본다. 버리는 동안 새 실행이 오면 `drain`이 한 번 더 취소를 보낸다(이미 실행 중인 문장이라 해가 없고, 다음 문장은 나가 있는 취소가 끝난 뒤에 보낸다).

## 3. 테스트와 확인 결과

판단 함수(구현 전, RED):

```
error[E0432]: unresolved imports `super::IdleClose`, `super::idle_close`
error: could not compile `dadb-app` (bin "dadb-app" test) due to 1 previous error
```

판단 함수(구현 뒤): `cargo test -p dadb-app run_guard` → `test result: ok. 11 passed; 0 failed`

세션(구현 전, RED):

```
test session::tests::idle_close_of_complete_result_reports_end ... ok
test session::tests::idle_write_result_is_drained ... ok
test session::tests::idle_result_is_closed_and_drained ... ok
test session::tests::idle_read_inside_transaction_is_drained ... ok
test session::tests::idle_read_outside_transaction_is_cancelled ... FAILED
test session::tests::idle_close_on_read_only_connection_cancels ... FAILED
test session::tests::idle_cancel_that_never_arrives_still_drains ... FAILED
test result: FAILED. 4 passed; 3 failed; 0 ignored; 0 measured; 507 filtered out; finished in 5.25s
test session::tests::execute_after_idle_cancel_runs ... ok
```

받아서 버리는 경우(`idle_read_inside_transaction_is_drained`, `execute_after_idle_cancel_runs`)는 지금 동작을 지키는 테스트라 구현 전에도 통과한다. 아래 변이 확인으로 이 테스트들이 잘못된 구현을 잡는지 봤다.

세션(구현 뒤): `cargo test -p dadb-app session::tests` → `test result: ok. 54 passed; 0 failed`

변이 확인(`CloseRule::for_result`가 늘 같은 값을 돌려주게 바꿈):

```
== mutation: IdleClose::Drain
test session::tests::idle_cancel_that_never_arrives_still_drains ... FAILED
test session::tests::idle_close_on_read_only_connection_cancels ... FAILED
test session::tests::idle_read_outside_transaction_is_cancelled ... FAILED
test result: FAILED. 51 passed; 3 failed
== mutation: IdleClose::Cancel (idle_write_result_is_drained를 고친 뒤)
test session::tests::execute_during_drain_runs_after_cancel ... FAILED
test session::tests::idle_read_inside_transaction_is_drained ... FAILED
test session::tests::idle_write_result_is_drained ... FAILED
test result: FAILED. 51 passed; 3 failed
```

되돌린 뒤 `cargo test -p dadb-app session::tests` → `test result: ok. 54 passed; 0 failed`

전체 확인: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`(종료 코드 0), `cargo test --workspace`(아래)

처음 돌린 `cargo test --workspace`에서는 `main_view::tests::cancel_when_small_result_ends_shows_result` 하나가 실패했다(`left: Cancelled { received: 0 }`, `right: Done { rows: 10 }`).

- 실행 직후 취소를 누르는 테스트다. 세션이 문장을 시작하기 전에 취소가 닿으면 이렇게 끝난다. 이번 변경은 오래 열린 결과를 닫는 경로만 지나므로 이 테스트와 닿지 않는다.
- #23, #35, #53에서도 부하가 클 때 같은 메시지로 실패했다고 기록돼 있다.
- 혼자 30번 돌리면 30번 모두 통과했다(`fails=0 / 30`).

다시 돌린 결과:

```
cargo test --workspace → 종료 코드 0
테스트 바이너리 68개: 통과 1,163, 실패 0, 무시 18(측정용)
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 실제 앱에서는 5분을 기다려야 닫힌다(`IDLE_CLOSE_MINUTES`). 3단계 확인은 경우마다 5분 남짓 걸린다.
- 상태 줄 문구가 그대로라, 3단계는 서버 쪽(`produced` 시퀀스, `pg_stat_activity`)으로 취소와 받아서 버림을 가른다.
