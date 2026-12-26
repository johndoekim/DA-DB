# Task #161 1단계 보고서: DB 목록과 지금 DB 이름

| 항목 | 값 |
|---|---|
| 이슈 | #161 |
| 브랜치 | `task/161-server-databases` |
| 마일스톤 | P4 |
| 수행계획서 | [task_161.md](../plans/task_161.md) |
| 구현계획서 | [task_161_impl.md](../plans/task_161_impl.md) |
| 작성일 | 2026-12-26 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

## 1. 한 일

- `core`에 서버의 DB를 나타내는 타입을 두었다(`crates/core/src/database.rs`): DB 하나(`DatabaseInfo`), 다른 DB가 있을 수 있는 드라이버인지(`OtherDatabases`), 지금 쓰는 DB의 이름을 읽는 칸(`DatabaseWatch`).
- `Connection`에 `other_databases`, `databases`, `database_watch`를 더했다. 기본 구현이 있어 MySQL과 SQLite 드라이버의 코드는 고치지 않았다.
- **PostgreSQL**: 연결을 받고, 템플릿이 아니고, `CONNECT` 권한이 있는 DB만 이름순으로 준다. 지금 DB는 뺀다.
- **SQL Server**: 시스템 DB가 아니고, 온라인이고, 들어갈 수 있는 DB만 준다. `USE`로 DB가 바뀌면 서버가 보내는 알림을 보고 이름 칸을 바꾼다.

## 2. 계획과 달라진 점

- 시험을 `catalog.rs`에 넣지 않고 드라이버마다 `tests/databases.rs`를 새로 만들었다. DB를 만들고 권한을 바꾸는 시험이라 다른 카탈로그 시험과 컨테이너를 나눠 쓰지 않는다.
- MySQL과 SQLite의 `OtherDatabases::None` 확인은 2단계 커밋에 넣었다.

## 3. 테스트와 확인 결과

드라이버마다 컨테이너를 띄워 DB를 만들고 확인했다.

```text
$ cargo test -p dadb-driver-postgres --test databases
test databases_list_what_can_be_opened ... ok
test result: ok. 1 passed; 0 failed; 0 ignored
$ cargo test -p dadb-driver-sqlserver --test databases
test databases_list_what_can_be_opened_and_follow_use ... ok
test result: ok. 1 passed; 0 failed; 0 ignored
```

- PostgreSQL: 이름에 따옴표와 한글이 든 DB가 그대로 나오고, 받은 이름으로 연결된다. 연결을 받지 않는 DB와 템플릿은 나오지 않는다. 권한을 거둔 DB는 관리자에게만 나온다.
- SQL Server: 시스템 DB와 들어갈 수 없는 DB는 나오지 않는다. `USE` 뒤에 이름 칸이 바뀌고, 실패한 `USE`에는 그대로다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 목록의 이름은 서버가 준 원래 이름이라 연결 설정의 DB 칸에 그대로 넣는다.
- 이름표는 연결 설정이 아니라 `DatabaseWatch`의 값으로 보인다.
