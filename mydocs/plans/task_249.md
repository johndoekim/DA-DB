# Task #249 수행계획서: 세션이 시험보다 먼저 끝나면 가끔 실패하는 시험 고치기

| 항목 | 값 |
|---|---|
| 이슈 | #249 |
| 브랜치 | `task/249-flaky-session-tests` |
| 마일스톤 | P3 |
| 작성일 | 2027-01-02 |
| 승인 | 2027-01-02 작업지시자가 이슈를 등록해 PR 생성까지 진행하라고 지시했다. 검토한 안은 권고대로 정했다 |

단계가 하나라 간소 경로를 쓴다. 구현계획(5절)을 이 문서에 합치고 단계 보고서는 생략한다.

## 1. 목적

#248을 머지한 뒤 `main`의 Windows CI에서 `close_releases_stream_and_next_execute_runs`가 한 번 실패했다(1,978개 통과). 다시 돌리면 통과하지만, 그대로 두면 CI와 릴리스 빌드가 가끔 멈춘다.

**원인**: 세션은 시험과 다른 스레드에서 돈다. 이 시험은 결과를 닫고 바로 다음 실행을 보내면서, 세션이 아직 앞 결과의 남은 행을 버리는 중이라고 본다. 시험 스레드가 그 사이에 밀리면 세션이 먼저 다 버린다. 그러면 기다릴 것이 없어 `Queued` 이벤트를 내지 않고 다음 문장을 바로 실행한다. 앱의 동작은 맞다.

시험이 다음 명령을 보내기 전에 0.4초를 쉬게 해 보니 같은 자리에서 실패했다. 같은 가정을 하는 시험이 다섯 개 더 있었고 모두 실패했다. 이 다섯은 `fake slow rows`(묶음마다 50 ms)에 기대어 여유가 0.1~0.2초쯤 있을 뿐이다.

| 시험 | 늦으면 생기는 일 |
|---|---|
| `session::tests::close_releases_stream_and_next_execute_runs` | `Queued`가 오지 않는다 |
| `session::tests::write_being_drained_is_not_cancelled_by_next_execute` | `Queued`가 오지 않는다 |
| `session::tests::read_in_transaction_closes_by_driver_capability` | `Queued`가 오지 않는다 |
| `main_view::tests::commit::rerun_in_transaction_drains_open_result` | 알림 줄이 비어 있다 |
| `session::tests::cancel_between_statements_reports_next_turn` | 취소가 닿기 전에 다음 문장까지 실행한다 |
| `session::tests::cancel_during_earlier_result_stops_batch` | 취소가 닿기 전에 마지막 문장까지 실행한다 |

## 2. 범위

**포함**: 위 시험 여섯 개

**범위 밖**
- 앱 코드
- `fake slow rows`를 쓰는 나머지 시험 셋. 시험 스레드가 늦어도 결과가 같거나(`idle_read_outside_transaction_is_cancelled`, `results_arrive_in_the_tab_that_ran`) 여유가 2초쯤이다(`execute_after_idle_cancel_waits_for_cancels`)

## 3. 검토한 방식

| 안 | 내용 | 결정 |
|---|---|---|
| A | `fake held rows`로 버릴 묶음을 붙잡고, 시험이 다음 명령을 보낸 뒤 풀어 준다 | **채택**. 시간에 기대지 않는다. 가짜 드라이버의 설명도 이런 시험에 이것을 쓰라고 한다 |
| B | 묶음마다 기다리는 시간을 늘린다 | 드물어질 뿐 없어지지 않고 시험이 느려진다 |
| C | `Queued`가 오지 않아도 통과시킨다 | 기다린다고 알리는 기능을 확인하지 못한다 |

## 4. 위험 요소

- **시험이 느슨해질 수 있다.** 고친 뒤 앱을 일부러 고장 내서 시험이 잡는지 본다.
- **붙잡은 묶음을 풀지 않으면 시험이 멈춘다.** 세션은 결과를 닫기 전과 앞 문장의 결과를 보이기 전에 한 묶음을 더 읽으므로, 그 묶음은 먼저 풀어야 한다.

## 5. 할 일과 완료 기준

1. 여섯 시험에 0.4초 쉬기를 넣어(커밋하지 않음) 실패하는 것을 본다
2. A로 고치고, 쉬기를 둔 채 통과하는 것을 본다
3. 쉬기를 빼고, 앱의 알림과 취소 확인을 일부러 없애면 여섯 개가 실패하는 것을 본다(되돌린다)
4. fmt, clippy, 전체 시험과 CI가 통과한다

## 6. 성능 영향

해당 없음
