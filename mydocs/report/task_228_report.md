# Task #228 최종 보고서: 다른 스레드의 일을 기다리지 않는 창 시험 고치기

| 항목 | 값 |
|---|---|
| 이슈 | #228 |
| 브랜치 | `task/228-test-waits` |
| 마일스톤 | P4 |
| 수행계획서 | [task_228.md](../plans/task_228.md) |
| 구현계획서 | 수행계획서 4절에 합쳤다(간소 경로) |
| 작성일 | 2026-12-30 |
| 승인 | 2026-12-29 작업지시자가 남은 이슈를 머지해 가면서 이어서 처리하라고 지시했다 |

이 이슈는 지시받은 목록(#154~#190)에 없던 것이다. #185를 머지한 뒤의 `main` CI에서 찾아 AI가 등록했다.

## 1. 결과 요약

- `main`의 CI에서 실패한 창 시험 둘을 고쳤다. 앱의 결함이 아니라 시험이 다른 스레드의 일을 기다리지 않은 것이었다.
- 같은 문제가 있는 시험을 일곱 개 더 찾아 함께 고쳤다. PC가 바쁘면 언제든 실패할 수 있던 것들이다.
- 이 PR의 첫 CI에서 실패한 ClickHouse 시험 하나도 고쳤다. 순서가 정해지지 않은 결과를 순서까지 견주고 있었다.
- 앱과 드라이버의 코드는 바뀌지 않았다.

## 2. 찾은 방법과 고친 시험

작업 공간 저장과 가짜 드라이버의 카탈로그 답을 일부러 늦춰 창 시험 1,149개를 돌렸다. 늦추는 코드는 커밋하지 않았다.

- 저장을 500ms 늦추면 Linux에서 실패한 시험이 CI와 같은 줄에서 실패한다. 이 시험 하나뿐이다.
- 카탈로그 답을 300ms 늦추면 Windows에서 실패한 시험과 다른 일곱 개가 실패한다.

| 시험 | 기다리지 않던 것 | 고친 뒤 |
|---|---|---|
| `closing_while_idle_closes_at_once` | 탭의 연결을 작업 공간 파일에 쓰는 것 | 쓰기가 끝난 뒤 닫는다 |
| `edit_save::saved_delete_keeps_order_and_clears_selection`, `edit_save::key_moved_onto_other_touched_row_is_refused`, `edit_conflict::deleted_row_with_changed_cell_asks` | 고칠 테이블을 물은 답 | 지울 표시가 될 때까지 기다린다 |
| `edit::multiline_value_points_to_value_panel`, `edit::marking_over_limit_is_refused` | 위와 같다 | `편집할 수 있는지 확인하는 중…`이 다른 알림으로 바뀔 때까지 기다린다 |
| `server_search::stopping_and_closing_cancel_the_query` | 트리의 첫 조회 | 트리가 뜬 뒤 끝나지 않는 조회를 시작한다 |
| `sessions::refresh_runs_only_while_shown`, `table_design::table_is_made` | 다시 읽기(100ms만 기다렸다) | 읽은 횟수가 맞을 때까지 기다린다 |

### ClickHouse 시험

`generated_queries_run_latest`는 SQL을 정리하기 전과 뒤의 결과가 같은지 본다. 견주는 SQL 하나가 `SELECT … UNION ALL SELECT 100 ORDER BY 1`이다. ClickHouse는 이 `ORDER BY`를 마지막 `SELECT`에만 걸어, 두 조각 가운데 먼저 끝난 것이 앞에 온다. 같은 꼴의 SQL을 26.12 서버에서 400번 돌리니 399번은 `100, 1, 3`, 한 번은 `1, 3, 100`이었다.

`UNION ALL`이 있는 SQL만 두 결과를 정렬해 견준다. 나머지는 전처럼 순서까지 견준다.

## 3. 계획 대비 변경 사항

- 처음 계획은 창 시험만 고치는 것이었다. PR의 CI에서 ClickHouse 시험이 실패해 범위에 더했다.

## 4. 테스트와 성능 측정값

| 확인 | 결과 |
|---|---|
| 두 지연을 함께 건 창 시험 1,149개(Windows) | 모두 통과 |
| `cargo fmt --all -- --check` | 통과 |
| `cargo clippy --workspace --all-targets -- -D warnings`(Windows) | 통과 |
| 앱 시험 전체, 지연 없이(Windows) | 1,959개 통과, 0개 실패, 18개 건너뜀 |
| ClickHouse 드라이버 시험 전체 두 번(Windows) | 두 번 모두 91개 통과, 0개 실패, 2개 건너뜀 |
| 고친 ClickHouse 시험 열 번 되풀이(Windows) | 모두 통과 |
| Linux 전체 확인 | PR의 CI에 남는다 |

지연을 건 확인은 #186(DuckDB 드라이버) 브랜치에서 돌렸다. 고친 내용은 같다. 다른 드라이버의 시험은 바뀐 것이 없어 이 PC에서 다시 돌리지 않았고, PR의 CI가 돈다.

**성능**: 재지 않았다. 앱의 코드가 그대로다.

## 5. 남은 일

- CI의 Windows 작업은 `main`에 머지할 때만 돌므로 결과는 머지한 뒤에 확인한다.
