# Task #75 5단계 보고서: 실행과 취소

| 항목 | 값 |
|---|---|
| 이슈 | #75 |
| 브랜치 | `task/75-exec-driver-polish` |
| 마일스톤 | P2 |
| 수행계획서 | [task_75.md](../plans/task_75.md) |
| 구현계획서 | [task_75_impl.md](../plans/task_75_impl.md) |
| 작성일 | 2026-12-14 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **22-2 막힌 취소 뒤의 `begin`**
  - 취소 문(`CancelGate`)의 `cancel_locked`와 `close`가 `settled`도 깨운다. 나가 있는 취소 요청이 끝나기를 기다리는 `begin`이 그 실행이 취소됐거나 세션을 버렸으면 바로 `Cancelled`·`Closed`로 끝난다. 전에는 기다림 한도(5초)까지 기다렸다.
- **27-12 앞 결과를 버리는 동안의 취소**
  - core 계약: 취소 표시가 있으면 `Connection::execute`는 새 문장을 서버에 보내지 않고 `Cancelled`를 돌려준다(`CancelHandle::reset` 문서). 세션은 문장을 시작하기 전에 표시를 지우므로, 그 뒤의 표시는 이 문장의 취소다. SQLite 드라이버는 이미 그렇게 했다.
  - MySQL: `execute`가 앞 결과의 남은 행을 버린(`discard`) 뒤, 새 문장을 쓰기 전에 표시를 본다.
  - PostgreSQL: tokio-postgres는 놓은 결과의 남은 응답을 연결 작업이 버리게 두고 새 요청은 곧바로 보낸다. 그래서 결과 스트림(`PgResultStream`, `PgCopyStream`)이 끝까지 읽기 전에 버려지면 연결 상태 기록(`ReadyLog::abandon`)에 적고, 다음 `execute`가 빈 단순 질의(`""`) 하나의 답을 기다린다. 서버는 요청 순서대로 답하므로 그 답이 오면 앞 결과는 끝났다. 그 뒤 표시를 본다. 놓은 결과가 없으면 왕복이 늘지 않는다.
- **22-14 느리거나 실패한 취소 요청**
  - 취소 문은 요청마다 걸린 시간과 결과를 잰다. 실패하거나 3초(`SLOW_CANCEL`)를 넘으면 만들 때 받은 보고 함수로 `CancelReport::{Slow, Failed}`를 넘긴다. 세션은 이것을 `SessionEvent::CancelNotice { run, report }`로 보낸다. 보고 함수는 이벤트 채널의 약한 송신자만 든다(채널이 닫히는 것이 세션이 끝났다는 알림이다).
  - 화면: 그 실행을 시작한 결과 패널이 그 뒤 다른 실행을 하지 않았으면 알림 줄에 더한다. `취소 요청이 4.2초 걸렸다`, `취소 요청이 실패했다: 취소 요청을 보내지 못했습니다: …`. 실행 상태는 바꾸지 않아 다시 취소할 수 있다. 결과 패널은 마지막으로 시작한 실행 번호(`started`)를 든다. 실행이 끝난 뒤 온 보고는 `active_run()`으로 찾을 수 없기 때문이다.
- **28-8 다 읽은 결과의 5분 글**
  - core `ResultStream::fully_read()`(기본 `false`): 남은 행을 드라이버가 모두 받아 두었다. SQLite는 미리 읽기가 끝까지 읽었으면(문장을 닫아 잠금을 놓음) `true`다.
  - 세션: 묶음 이벤트에 이 값을 싣고(`SessionEvent::Chunk { fully_read }`), `true`면 쉬어도 닫지 않는다. 상태 줄 글은 `1,000행 받음(더 있음)`이다.
- **22-7 테스트 빈칸**
  - (a) 앞 문장에 한글이 있는 줄의 둘째 문장 에러로 커서를 옮기는 화면 테스트.
  - (b) 가짜 드라이버의 `reset`이 쉬는 동안 닿은 취소가 남긴 깨우기를 버린다. 실제 서버처럼 쉬는 연결의 취소는 다음 문장을 멈추지 않는다.
  - (c) `MainView::run`과 `ResultPanel::run`은 보낼 문장이 없으면 시작하지 않는다. 전에는 "실행 중"에 머물렀다.
- **테스트**
  - `cancel_gate`: `cancel_wakes_waiting_begin`, `close_wakes_waiting_begin`, `slow_or_failed_cancel_is_reported`.
  - 세션: `failed_cancel_is_reported`, `fully_read_result_is_not_idle_closed`. 화면: `failed_cancel_is_noticed`, `error_in_second_statement_after_korean_moves_cursor_there`, `run_with_no_statements_stays_idle`. 상태: `cancel_report_text_says_how_long_or_why`, `fully_read_streaming_has_no_idle_close_text`.
  - 가짜 드라이버: `fake_cancel_on_idle_connection_is_dropped`, `failing_cancel_is_unreachable`.
  - PostgreSQL 통합 `cancel_while_discarding_does_not_run_next`, MySQL 통합 같은 이름(네 서버). 행마다 10 KB를 내며 5 ms씩 쉬는 결과(취소하지 않으면 500초)의 첫 행을 받고 버린 뒤 `INSERT`를 실행하고 300 ms 뒤 취소한다. `Cancelled`이고 `INSERT`는 실행되지 않았다.
  - SQLite 통합 `fully_read_after_read_ahead_ends`: 작은 결과는 미리 읽기가 끝난 뒤의 묶음에서 `fully_read()`이고, 미리 읽기 한도보다 큰 결과는 아니다.
  - PostgreSQL `cancel_flag_is_cleared_only_by_reset`은 새 계약에 맞췄다. 표시가 남은 동안의 `SET`은 보내지 않으므로 취소 전에 보낸다.

## 2. 계획과 달라진 점

- 22-14 세션 시험은 실패한 취소만 본다. 취소 문은 드라이버 런타임에서 실제 시간으로 재므로 3초 넘는 취소를 세션 시험에 넣으면 시험이 3초 넘게 걸린다. 느린 판정은 취소 문 단위 시험(`slow_or_failed_cancel_is_reported`, 기준을 짧게)이 본다.
- PostgreSQL 앞 결과 닫기: 구현계획서는 "앞 결과(포털·스트림)를 먼저 끝까지 닫는다"고 했다. 놓은 스트림을 연결에 남겨 다음 호출이 읽게 하면, 연결 작업이 그 스트림의 채널이 비기를 기다려 메타데이터 조회 같은 다른 호출이 모두 멈춘다(tokio-postgres는 응답 채널에 한 칸만 둔다). 그래서 스트림은 그대로 버리고 빈 질의의 답으로 끝을 기다렸다.
- 22-7 (c)는 화면 테스트 하나가 두 곳을 다 본다. 결과 패널은 직접 부르고, 화면의 막기는 마지막 실행(`last_run`)이 바뀌지 않았는지로 본다. 결과 패널이 막으므로 상태만으로는 화면의 막기를 가리지 못한다.
- `ResultPanel::add_run_notice`는 알림 줄의 글을 바꾸지 않고 더한다(` · `). 앞선 알림(여러 문장 실행이 멈춘 곳 등)을 지우지 않기 위해서다.
- PostgreSQL 통합 테스트 8개(`cancel_stops_running_query_and_keeps_connection`, `cancel_stops_running_command`, `cancel_on_idle_connection_is_harmless`, `cancel_inside_transaction_aborts_it`, `copy_can_be_cancelled`, `large_result_is_not_read_ahead`, `cancel_works_over_tls`, `running_query_is_cancelled_through_tunnel`)에 `cancel.reset()`을 더했다. 취소한 뒤 같은 연결에서 다음 문장을 실행하는데, 새 계약에서는 표시가 남은 `execute`가 `Cancelled`다. 세션이 문장마다 하듯 다음 문장 전에 지운다. MySQL·SQLite 테스트는 고치지 않고 통과했다.
  - 앱에서 드라이버의 `execute`(MySQL의 카탈로그·DDL 조회처럼 안에서 `execute`를 쓰는 메서드 포함)를 부르는 길은 모두 취소 문의 `begin`·`begin_command`·`begin_shielded`를 거치고, 이것이 `reset`을 부른다(세션의 문장·커밋·롤백·커밋 방식 바꾸기·저장, 트리 세션의 요청마다). 그래서 앱의 동작은 테스트의 이 변경과 상관없다.

## 3. 테스트와 확인 결과

```text
$ cargo test --workspace --no-fail-fast -- --test-threads=4   (묶음별 "test result" 합계)
59 suites, 2255 passed, 8 failed, 23 ignored
  실패 8개는 모두 PostgreSQL 통합 테스트로, 취소한 뒤 `reset` 없이 같은 연결에서 다음 문장을 실행했다(아래 2절).
  cancel.rs 4, copy_out.rs 1, streaming.rs 1, tls.rs 1, tunnel.rs 1
$ cargo test -p dadb-driver-postgres --no-fail-fast -- --test-threads=4   (테스트를 고친 뒤)
225 passed, 0 failed, 4 ignored   (cancel.rs는 고친 뒤 다시 돌려 10 passed)
  → 워크스페이스 합계 2263 passed, 0 failed, 23 ignored
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo fmt --all -- --check
(출력 없음)
```

**변이 확인**(`scratchpad/mut75_5.sh`, 바꾼 코드를 하나씩 되돌려 테스트가 잡는지 봄). 17곳 모두 잡혔고 되돌린 파일은 원래와 같다.

| 되돌린 곳 | 잡은 테스트 |
|---|---|
| 22-2 `cancel_locked`의 `settled` 깨우기 | `cancel_wakes_waiting_begin` |
| 22-2 `close`의 `settled` 깨우기 | `close_wakes_waiting_begin` |
| 22-14 느림·실패 판정(`cancel_report`) | `slow_or_failed_cancel_is_reported` |
| 22-14 세션의 보고 함수(`CancelNotice` 보내기) | `failed_cancel_is_reported`, `failed_cancel_is_noticed` |
| 22-14 화면이 패널에 알림 더하기 | `failed_cancel_is_noticed` |
| 22-14 패널의 마지막 실행 번호(`started`) | `failed_cancel_is_noticed` |
| 22-7b 가짜 `reset`의 깨우기 버리기 | `fake_cancel_on_idle_connection_is_dropped` |
| 22-7c `MainView::run_as`의 빈 실행 막기 | `run_with_no_statements_stays_idle` |
| 22-7c `ResultPanel::run`의 빈 실행 막기 | `run_with_no_statements_stays_idle` |
| 28-8 다 읽은 결과는 쉬어도 닫지 않기(`idle_deadline`) | `fully_read_result_is_not_idle_closed` |
| 28-8 묶음 이벤트의 `fully_read` | `fully_read_result_is_not_idle_closed` |
| 28-8 상태에 `fully_read` 담기 | `fully_read_streaming_has_no_idle_close_text` |
| 28-8 상태 글 `(더 있음)` | `fully_read_streaming_has_no_idle_close_text` |
| 28-8 SQLite 작업자의 `read_all` | `fully_read_after_read_ahead_ends` |
| 28-8 SQLite 스트림의 `fully_read()` | `fully_read_after_read_ahead_ends` |
| 27-12 PostgreSQL 놓은 결과 기다리기(`take_abandoned`) | `cancel_while_discarding_does_not_run_next` |
| 27-12 PostgreSQL 결과를 버릴 때 적기(`Drop`) | `cancel_while_discarding_does_not_run_next` |

스크립트 밖에서 손으로 둘을 더 봤다. `execute`의 취소 표시 확인을 빼면 PostgreSQL `cancel_while_discarding_does_not_run_next`와 MySQL 두 서버(`mysql_latest_cancel`, `mariadb_previous_cancel`)의 같은 경우가 `Ok(())`로 실패한다(`INSERT`가 실행됨).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 6단계 `check_cancel.ps1` 측정: 22-2와 27-12는 취소 순서를 바꾸므로 보통 취소 경로가 그대로인지 잰다.
- `architecture.md`에 적을 것: `Connection::close`, `Risk.at`, `ServerClosed`, `ResultStream::fully_read`, `CancelReport`, `execute`의 취소 표시 계약.
- #76(SQL Server)의 드라이버도 `execute`에서 취소 표시를 보고, 남은 행을 미리 다 받는다면 `fully_read`를 켠다.
