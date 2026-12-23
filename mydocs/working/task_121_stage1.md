# Task #121 1단계 보고서: 지금 값 읽고 견주기

| 항목 | 값 |
|---|---|
| 이슈 | #121 |
| 브랜치 | `task/121-edit-conflict` |
| 마일스톤 | P3 |
| 수행계획서 | [task_121.md](../plans/task_121.md) |
| 구현계획서 | [task_121_impl.md](../plans/task_121_impl.md) |
| 작성일 | 2026-12-23 |
| 승인 | 2026-12-22 작업지시자의 Phase 3 연속 진행 지시로 진행 |

## 1. 한 일

저장하기 바로 전에 행의 지금 값을 읽는 문장을 만들고, 받은 값과 견준다. 화면은 아직 쓰지 않는다.

- **읽는 문장**: 키로 한 행을 읽고, 저장이 끝날 때까지 다른 세션이 바꾸지 못하게 잠근다. 방언마다 잠그는 말이 다르다.

| DB | 고칠 행 | 지울 행 |
|---|---|---|
| PostgreSQL | `FOR NO KEY UPDATE` | 잠그지 않는다(`DELETE` 권한만 있는 사용자도 저장할 수 있게) |
| MySQL, MariaDB | `FOR UPDATE` | `FOR UPDATE` |
| SQL Server | `WITH (REPEATABLEREAD)` | `WITH (REPEATABLEREAD)` |
| SQLite | 없음 | 없음 |

- **견주기**: 같은 드라이버가 읽은 값끼리 견주므로 SQL의 비교 규칙을 타지 않는다. NaN끼리는 같고, 소수는 끝자리 0을 빼고 견준다. 드라이버가 값을 읽지 못해 타입 이름만 주는 칸은 `알 수 없음`이다.

## 2. 계획과 달라진 점

- 함수 이름이 `compare`에서 `sameness`가 됐다. 정렬용 `compare_values`가 이미 있어 헷갈리지 않게 했다.
- **MariaDB는 열린 트랜잭션에서 읽기를 거절할 수 있다.** 이미 본 행이 그사이 바뀌었으면 에러 1020을 내고 트랜잭션 전체를 되돌린다(11.6부터의 기본 설정). `UPDATE`를 바로 보내도 똑같이 거절하므로 남의 값을 덮어쓰지는 않는다. 자동 커밋의 저장은 새 트랜잭션이라 해당하지 않는다.
- PostgreSQL의 `xml`은 드라이버가 값으로 읽어 견줄 수 있다. 견줄 수 없는 타입의 예를 `tsquery`로 바꿨다.

## 3. 테스트와 확인 결과

| 대상 | 결과 |
|---|---|
| `dadb-core` | 421 passed, 0 failed, 4 ignored |
| PostgreSQL 편집 | 10 passed |
| MySQL 2종, MariaDB 2종 편집 | 4 passed |
| SQL Server 편집 | 1 passed, 1 ignored |
| SQLite 편집 | 10 passed |

- DB마다 편집할 수 있는 타입을 담은 행을 다시 읽어 모든 칸이 `같다`로 나오는지, 다른 세션이 바꾼 칸만 `다르다`로 나오는지 봤다.
- 읽은 뒤에는 다른 세션의 `UPDATE`가 막힌다(PostgreSQL, MySQL·MariaDB, SQL Server).

fmt와 clippy(워크스페이스 전체)를 통과했다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

없음
