# Task #104 1단계 보고서: 넣는 문장과 다시 읽기

| 항목 | 값 |
|---|---|
| 이슈 | #104 |
| 브랜치 | `task/104-add-rows` |
| 마일스톤 | P2 |
| 수행계획서 | [task_104.md](../plans/task_104.md) |
| 구현계획서 | [task_104_impl.md](../plans/task_104_impl.md) |
| 작성일 | 2026-12-14 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `core/src/edit.rs`
  - `EditTarget`에 `auto_key: AutoKey`(`Unknown`/`Single`) 칸을 더했다. `edit_target`은 `Unknown`으로 만든다.
  - `with_column_sources(columns: &[ColumnDetail], dialect)`: 키가 한 열이고, 그 테이블 열의 값이 자동 번호(`ColumnSource::Identity`)이면 `Single`로 적는다. 다시 부르면 앞의 표시를 새로 정한다. 이름 비교는 `same_name`이다.
- `core/src/edit/sql.rs`
  - `InsertSql { insert, reread }`, `Reread::{Returning, Select(String), Unavailable}`.
  - `reread_columns(dialect)`: 다시 읽을 결과 열이다. 테이블 열에서 온 결과 열이고, 같은 테이블 열은 앞 것 하나다.
  - `insert_row_sql(values, dialect, zone)`:
    - PostgreSQL·SQLite 방언: `INSERT …` 끝에 `RETURNING <다시 읽을 열>`을 붙인다. 값이 없으면 `DEFAULT VALUES RETURNING …`이다.
    - MySQL 방언: 키 열을 모두 NULL이 아닌 값으로 줬으면 `SELECT <열> FROM <테이블> WHERE <키> = <준 값>`이다. 키가 자동 번호 열 하나이고 주지 않았거나 NULL을 줬으면 `WHERE <키> = LAST_INSERT_ID()`이다. 그 밖은 `Unavailable`이다.
  - `WHERE` 쓰기를 `write_key`로 뺐다. `UPDATE`·`DELETE`와 다시 읽는 `SELECT`가 같은 리터럴 규칙을 쓴다(SQLite 글자 키의 `COLLATE BINARY` 포함).
  - 공개 함수에는 `expect`를 두지 않았다(clippy `missing_panics_doc`). 테이블 열이 아닌 칸은 건너뛴다.
- `core/src/lib.rs`: `InsertSql`, `Reread`를 내보낸다.
- 테스트
  - `core/src/edit/sql/tests.rs`: `reread_columns_skip_expressions_and_twins`, `insert_returning_reads_table_columns`, `mysql_rereads_by_given_key`, `mysql_rereads_auto_key_by_last_insert_id`, `mysql_cannot_reread_server_key`.
  - `core/src/edit/tests.rs`: `column_sources_mark_only_single_auto_key`. 대소문자, 자동 번호 열이 키가 아닌 경우, 다시 적기, 복합 키를 본다.
  - 드라이버 통합 테스트(Docker) `inserted_rows_are_read_back`
    - PostgreSQL: `serial` 키와 기본값 열에 세 가지 행을 넣고, 돌려받은 값이 서버의 행과 같은지 본다. 세 가지는 키를 주지 않은 행, 값이 없는 행, 키를 준 행이다. 저장점 안에서도 본다.
    - SQLite: 같은 내용을 `INTEGER PRIMARY KEY` 키로 본다. 저장점 안에서도 본다.
    - MySQL 9.7·8.4, MariaDB 12.3·11.8: 같은 세 행에 키에 NULL을 준 행을 더해 넣고, 다시 읽는 `SELECT`가 넣은 행을 읽는지 본다. 직접 준 키(10) 뒤의 NULL 키 행은 11이다. 트랜잭션 안에서도 읽는다. 키가 기본값 열이고 자동 번호 열이 따로 있는 테이블은 `Unavailable`이다.

## 2. 계획과 달라진 점

- 단위 테스트를 구현 뒤에 썼다. 새 테스트가 구현을 잡는지는 5단계 변이 테스트에서 본다.
- 자동 번호 표시는 `bool` 대신 열거형 `AutoKey`로 했다(공통 제약).

## 3. 테스트와 확인 결과

```
$ cargo test -p dadb-core edit::
test result: ok. 31 passed; 0 failed; 0 ignored; 0 measured; 318 filtered out

$ cargo test -p dadb-driver-sqlite --test edit
test inserted_rows_are_read_back ... ok
test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out

$ cargo test -p dadb-driver-postgres --test edit inserted
test inserted_rows_are_read_back ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 7 filtered out

$ cargo test -p dadb-driver-mysql --test edit -- --test-threads=2
test mariadb_latest_origins ... ok
test mariadb_previous_origins ... ok
test mysql_latest_origins ... ok
test mysql_previous_origins ... ok
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

전체 확인:

```
$ cargo fmt --all -- --check
(출력 없음, 종료 코드 0)

$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음, 종료 코드 0)

$ cargo test --workspace --no-fail-fast -- --test-threads=4
59개 묶음: 2191 passed, 0 failed, 23 ignored
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계의 `fetch_edit_target`은 대상을 정한 뒤 `relation_details`를 읽어 `with_column_sources`를 부른다.
- 다시 읽은 행의 값은 `reread_columns` 차례다. 4단계가 이 차례로 결과 열 값을 만든다. 같은 테이블 열의 칸은 같은 값이고, 식 열은 NULL이다.
- 다시 읽는 `SELECT`(MySQL)는 `INSERT` 바로 뒤에 보내야 한다. `LAST_INSERT_ID()`는 세션의 마지막 자동 번호다.
