# Task #172 1단계 보고서: 구조와 SQL (core)

| 항목 | 값 |
|---|---|
| 이슈 | #172 |
| 브랜치 | `task/172-table-designer` |
| 마일스톤 | P4 |
| 수행계획서 | [task_172.md](../plans/task_172.md) |
| 구현계획서 | [task_172_impl.md](../plans/task_172_impl.md) |
| 작성일 | 2026-12-27 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

## 1. 한 일

- `table_design`을 더했다. 드라이버가 읽은 구조(`TableShape`)와 화면이 고친 사본(`TableDraft`)을 견줘 문장을 만든다. I/O가 없다.
- 네 방언의 만들기, 고치기, 지우기, 이름 바꾸기 문장을 만든다.
  - PostgreSQL: 지울 것, 이름 바꾸기, 바꿀 것과 더할 것을 `ALTER TABLE`로 묶는다. 인덱스와 주석은 따로 된 문장이다.
  - MySQL과 MariaDB: `ALTER TABLE` 한 문장이다. 열의 정의를 다시 적을 때 모르는 속성도 옮긴다.
  - SQLite: 열 더하기·지우기·이름 바꾸기와 인덱스만 된다. 나머지는 `Unsupported`다.
  - SQL Server: 기본값 제약을 지우고 다시 만든다. 사용자가 지은 이름은 지킨다. 주석은 확장 속성이다.
- 사용자가 쓴 조각(타입, 기본값, 조건)을 토큰으로 나눠 보고, 뒤의 글을 먹는 조각은 거절한다.
- MySQL의 `SHOW CREATE TABLE`에서 열 정의를 읽는 `shown_columns`를 더했다.

## 2. 계획과 달라진 점

없음.

## 3. 테스트와 확인 결과

| 확인 | 결과 |
|---|---|
| `cargo test -p dadb-core` | 638 통과, 0 실패, 7 무시(시간 측정용) |
| 그 가운데 이번에 더한 것 | 17 통과 |
| `cargo clippy -p dadb-core --all-targets -- -D warnings` | 통과 |

처음 돌렸을 때 `ARRAY['a', 'b']`의 쉼표를 거절했다. 대괄호도 괄호로 세게 고쳤다.

실제 서버에서 되는지는 아직 보지 않았다. 2단계에서 본다.

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 드라이버는 `Connection::table_shape`로 `TableShape`를 준다. 제약과 인덱스는 이미 있는 `objects`로 읽는다.
- 타입을 다시 적으면 정렬 규칙이 기본으로 돌아가므로, 드라이버가 `type_text`에 `COLLATE`를 붙인다.
