# Task #70 2단계 보고서: 드라이버가 출처 채우기

| 항목 | 값 |
|---|---|
| 이슈 | #70 |
| 브랜치 | `task/70-result-column-source` |
| 마일스톤 | P2 |
| 수행계획서 | [task_70.md](../plans/task_70.md) |
| 구현계획서 | [task_70_impl.md](../plans/task_70_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### PostgreSQL 드라이버

- `connection.rs`
  - 결과 열에 `ColumnOrigin::Numbered { relation, column }`을 붙인다. 출처는 `Column::table_oid`, `column_id`이고, 둘 다 있을 때만 붙인다.
  - 열 정보를 만드는 부분을 `result_columns`로 뺐다. `execute`가 clippy 줄 수 한도(100줄)를 넘어서다.
- `catalog.rs`: `column_origins`를 구현했다.
  - 번호 출처만 모아 한 번 조회한다. 조회는 `unnest($1::oid[], $2::int2[]) WITH ORDINALITY`를 `pg_class`·`pg_namespace`·`pg_attribute`와 잇는다.
  - 시스템 열(음수 번호)과 지운 열은 찾지 않는다.
  - 번호 출처가 없으면 조회하지 않는다.
  - 취소는 다른 카탈로그 조회와 같은 `query` 도우미를 따른다.
- 이름은 물을 때의 이름이다.
  - 실행한 뒤 다른 세션이 테이블 이름을 바꾸면 새 이름을 준다.
  - 지운 테이블은 출처가 없다(테스트로 확인).

### MySQL 드라이버

- `columns.rs`: `ColumnDef`에 `origin: Option<OriginName>`을 더했다.
  - 열 정의의 `schema`, `org_table`, `org_name`이 모두 비어 있지 않고 UTF-8일 때만 채운다.
- `connection.rs`: 결과 열에 `ColumnOrigin::Named`를 붙인다. `column_origins`는 core 기본 구현을 쓴다.
- `catalog.rs`의 `constraints_sql`이 기본 키와 유일 제약의 열을 같은 이름의 인덱스(`STATISTICS`)에서 읽게 고쳤다(3절 참고).
  - 식 열은 `IndexExpressions`에 따라 `EXPRESSION`을 고른다. 인덱스 목록과 같은 방식이다.
  - 외래 키는 지금처럼 `KEY_COLUMN_USAGE`에서 읽는다.

### SQLite 드라이버

- `names.rs`: `describe`가 출처 C 함수 셋을 부른다.
  - 함수는 `sqlite3_column_database_name`, `_table_name`, `_origin_name`이다.
  - 셋 다 있고 UTF-8이면 `Named`다. 깨진 이름은 출처를 버린다.
- `libsqlite3-sys` 번들 빌드는 `SQLITE_ENABLE_COLUMN_METADATA`를 늘 켜고 컴파일한다. 그래서 `rusqlite` 기능을 더하지 않았다.

### 통합 테스트 `tests/edit.rs`(새, 드라이버 셋)

| 경우 | PostgreSQL 서버 | MySQL·MariaDB 서버(네 버전) | SQLite 엔진 |
|---|---|---|---|
| 테이블 열(별칭, `AS` 이름, 공백 든 따옴표 이름) | 출처 있음 | 출처 있음 | 출처 있음 |
| `id + 1`, `count(*) OVER ()`, `'k'`, 스칼라 서브쿼리 | 없음 | 없음 | 없음 |
| 조인 | 열마다 그 테이블 | 열마다 그 테이블 | 열마다 그 테이블 |
| 뷰(`SELECT * FROM v`) | 뷰 자체 | 뷰 자체 | 뷰 아래 테이블 |
| 시스템 열 | `ctid`: 없음 | - | `rowid`: `INTEGER PRIMARY KEY` 열, 없으면 `rowid` |
| 임시 테이블 | - | - | `temp` 스키마 |
| 실행 뒤 이름 바꿈·지움 | 새 이름, 지우면 없음 | - | - |

- SQLite `tests/query.rs`
  - `ColumnInfo` 기대값에 출처를 더했다.
  - CP949 이름 테스트에 "깨진 이름의 열은 출처가 없다"를 더했다.
- MySQL `tests/edit.rs`(MySQL 서버만): 함수 키 부분이 든 유일 제약의 열을 확인한다.

## 2. 계획과 달라진 점

- **MySQL 제약 열을 고쳤다.** 계획에서 "모자라면 고친다"고 한 경우가 실제로 나왔다.
  - MySQL 8.4·9.7 서버는 `UNIQUE KEY uq (a, (LOWER(b)))`의 제약 열을 `["a"]`로만 준다(고치기 전 출력: `MySql("9.7") 함수 키 부분 제약: [(Unique, ["a"])]`, 8.4도 같음).
  - 이대로면 `a`만으로 행을 가리키는 키가 된다. 트리에도 실제와 다른 열이 보였다(#68부터 있던 결함).
  - 고친 뒤에는 `["a", "lower(`b`)"]`다.
- 테스트 파일 이름을 `tests/origin.rs`가 아니라 `tests/edit.rs`로 했다. 4단계의 실행 테스트도 같은 파일에 둔다.
- 서버마다 뷰가 어떻게 보이는지는 계획 때 몰랐다.
  - PostgreSQL·MySQL·MariaDB 서버는 뷰 자체를 출처로 준다. 뷰에는 키가 없어 고칠 수 없다.
  - SQLite 엔진은 아래 테이블을 준다. 문장의 이름(뷰)과 달라 고칠 수 없다(3단계 판별).

## 3. 테스트와 확인 결과

```
$ cargo test -p dadb-driver-sqlite --test edit
test result: ok. 2 passed; 0 failed

$ cargo test -p dadb-driver-postgres --test edit
test result: ok. 3 passed; 0 failed; finished in 8.00s

$ cargo test -p dadb-driver-mysql --test edit --test catalog
test result: ok. 2 passed; 0 failed   (catalog, 고친 제약 조회가 기존 기대값을 지킴)
test result: ok. 4 passed; 0 failed   (edit, 네 서버)

$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
```

core와 드라이버 셋 전체(`cargo test -p dadb-core -p dadb-driver-sqlite -p dadb-driver-postgres -p dadb-driver-mysql -- --test-threads=4`):

```
test result 48묶음: 통과 720, 실패 0, 무시 13
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계 판별의 입력은 `column_origins`가 준 이름이다. 드라이버마다 뷰가 다르게 보이므로 판별 테스트에서 두 모양을 다 다룬다.
  - 뷰 자체: 키 없음
  - 아래 테이블: 이름이 다름
- 고유 제약의 열에는 식 글자가 들 수 있다(MySQL 함수 키 부분). 키 후보는 테이블 열인 이름만 받아야 한다.
