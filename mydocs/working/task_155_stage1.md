# Task #155 1단계 보고서: core 타입과 드라이버

| 항목 | 값 |
|---|---|
| 이슈 | #155 |
| 브랜치 | `task/155-server-messages` |
| 마일스톤 | P3 |
| 수행계획서 | [task_155.md](../plans/task_155.md) |
| 구현계획서 | [task_155_impl.md](../plans/task_155_impl.md) |
| 작성일 | 2026-12-26 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

## 1. 한 일

- core `message.rs`: 메시지 하나(`ServerMessage`), 상한까지 담는 마지막 메시지들(`MessageTail`), 드라이버와 세션이 나눠 갖는 칸(`MessageLog`). `Connection`에 `message_log`와 `fetch_warnings`를 더했다. 둘 다 기본 구현이 있어 SQLite 드라이버는 고치지 않았다.
- PostgreSQL: 연결 작업이 `poll_message`로 `Notice`를 꺼내 칸에 넣는다. 끊긴 까닭을 남기던 `Farewell`은 메시지 칸을 함께 드는 `Heard`가 됐다.
- SQL Server: 심각도 10 이하의 알림(`INFO`)을 칸에 넣는다. `USE`마다 오는 5701·5703은 뺀다.
- MySQL·MariaDB: 응답이 싣는 경고 수를 읽고, 0보다 크면 `SHOW WARNINGS`로 글을 받는다.

## 2. 계획과 달라진 점

- **`fetch_warnings`가 다음 문장을 받는다.** 실제 서버에서 확인하니 `SHOW WARNINGS`가 `ROW_COUNT()`를 -1로 바꿨다. `INSERT IGNORE …; SELECT ROW_COUNT();`를 함께 실행하면 틀린 수가 나온다. 이어지는 문장에 `ROW_COUNT`가 있으면 묻지 않게 했다. 따로 실행하면 막지 못하므로 README에 적었다.

  | 서버 | 값 | 묻지 않음 | 물음 |
  |---|---|---|---|
  | MySQL 9.7, MariaDB 12.3 | 경고 있는 `INSERT` 3행 뒤 `ROW_COUNT()` | 3 | -1 |
  | 같다 | `FOUND_ROWS()`, `@@warning_count` | 같다 | 같다 |

  `LAST_INSERT_ID()`는 물은 뒤에도 방금 넣은 행의 번호였다.

## 3. 테스트와 확인 결과

실제 서버(testcontainers)로 돌린 새 시험:

```text
PostgreSQL 18
test unheard_messages_are_not_kept ... ok
test messages_arrive_with_their_statement ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; finished in 5.82s

SQL Server 2022
test messages_arrive_with_their_batch ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 16.37s

MySQL 9.7·8.4, MariaDB 12.3·11.8
test mariadb_previous ... ok
test mariadb_latest ... ok
test mysql_latest ... ok
test mysql_previous ... ok
test result: ok. 4 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 43.97s
```

core의 메시지 단위 시험은 12개 통과했다. 전체 시험은 2단계 뒤에 함께 돌린다.

**측정**(release, PostgreSQL 18 컨테이너, 2026-12-26)

메시지가 없는 10만 행 결과를 끝까지 받는 시간(15번의 중앙값)을 `main`(93b29cd)과 번갈아 네 번 쟀다. 두 쪽의 범위가 겹친다.

| 차례 | `main` | 브랜치 |
|---|---|---|
| 1 | 53.2 ms | 51.4 ms |
| 2 | 50.3 ms | 49.2 ms |
| 3 | 48.5 ms | 45.4 ms |
| 4 | 46.6 ms | 47.4 ms |

`NOTICE`를 쏟아 내는 문장에서 세션처럼 0.1초마다 꺼냈다. 개수가 늘어도 메모리는 그대로다.

| `NOTICE` 수 | 걸린 시간 | 시험 프로세스의 최대 작업 집합 |
|---|---|---|
| 1,000 | 5.4 ms | 12.9 MB |
| 100,000 | 324 ms | 13.0 MB |
| 1,000,000 | 3.58 s | 13.2 MB |

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 세션은 문장이 끝난 뒤 취소 문 안에서 `fetch_warnings`를 부르고, 함께 실행하는 다음 문장을 넘긴다.
