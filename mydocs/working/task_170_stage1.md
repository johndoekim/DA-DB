# Task #170 1단계 보고서: 바꾸기와 옮기기

| 항목 | 값 |
|---|---|
| 이슈 | #170 |
| 브랜치 | `task/170-copy-between-dbs` |
| 마일스톤 | P4 |
| 수행계획서 | [task_170.md](../plans/task_170.md) |
| 구현계획서 | 수행계획서 5절 |
| 작성일 | 2026-12-27 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

## 1. 한 일

- core `import/convert.rs`: 두 열의 종류로 옮길 수 있는지 가르고(`kind_fit`), 값 하나를 받는 열의 종류로 바꾼다(`copy_value`). 값이 달라지면 오류다.
- core `import/copy.rs`: 보내는 열을 읽는 방법, 이은 열만 읽는 문장(`copy_select`), 받는 테이블에 넣을 열(`CopyColumns`)을 만든다.
- core `import/batch.rs`: CSV 가져오기의 묶음 만들기가 다른 DB에서 받은 행도 받는다(`push_values`).
- 드라이버 시험 `crates/drivers/registry/tests/copy.rs`: PostgreSQL, MySQL, MariaDB, SQL Server, SQLite를 함께 띄우고 모든 짝을 실제로 옮겨 견준다.
- **SQL Server에 넣는 묶음을 줄였다.** 한 문장에 값 1,000개까지만 담는다. CSV 가져오기도 같은 묶음을 쓴다.

## 2. 계획과 달라진 점

- **MySQL의 `TIMESTAMP`를 시점으로 옮긴다.** 처음에는 보이는 글을 옮겼다. 세션 시간대가 UTC인 MySQL에서 한국 시간대의 PostgreSQL로 옮기면 9시간이 어긋났다. 받는 열도 시점을 담으면 시점으로 읽고 쓴다. 드라이버 시험은 MySQL과 MariaDB의 세션 시간대를 다르게 두고 시점이 같은지 본다.
- MySQL `TIMESTAMP`에 담을 수 없는 시점(2038년 1월 뒤 등)은 서버가 거절하기 전에 앱이 알린다.
- 앱의 읽기(`session/read_out.rs`)와 채널(`import_feed.rs`)은 부르는 화면이 있어야 clippy의 안 쓰는 코드 검사를 통과한다. 2단계 커밋에 함께 넣는다.

## 3. 테스트와 확인 결과

| 확인 | 결과 |
|---|---|
| `cargo test -p dadb-core --lib -- import export` | 56개 통과 |
| `cargo test -p dadb-drivers --test copy` | 1개 통과(시험 하나가 다섯 서버의 모든 짝을 돈다) |
| `cargo test -p dadb-driver-<이름> --test import`(postgres, mysql, sqlite, sqlserver) | 5개 통과 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 통과 |

**SQL Server의 묶음 크기**(release, Linux 컨테이너 안에서, 행 하나를 넣는 데 걸린 시간)

| 열 수 | 1,000행씩 | 250행씩 | 100행씩 | 25행씩 |
|---|---|---|---|---|
| 2 | 61 µs | 10 µs | 11 µs | 16 µs |
| 4 | 56 µs | 11 µs | 14 µs | 21 µs |
| 10 | 163 µs | 111 µs | 23 µs | 29 µs |
| 40 | 1,055 µs | 545 µs | 428 µs | 84 µs |

어느 폭이든 한 문장의 값이 1,000개를 넘으면 행마다 다섯 배쯤 느려졌다. 그래서 행 수가 아니라 값의 수로 정했다. 문장이 늘어 서버와 오가는 횟수도 는다. 왕복이 수십 ms인 먼 서버에서는 덕을 덜 보거나 느려질 수 있다. 그런 서버로는 재지 않았다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 창은 `kind_fit`의 결과를 열마다 보이고, 옮길 수 없는 열이 이어져 있으면 시작을 막는다.
- 시점은 테이블에서 옮길 때만 맞춘다. 쿼리 결과는 문장을 바꾸지 않으므로 MySQL `TIMESTAMP`의 보이는 시각이 간다. 문서의 한계에 적는다.
