# Task #68 3단계 보고서: MySQL·MariaDB와 SQLite 객체 조회

| 항목 | 값 |
|---|---|
| 이슈 | #68 |
| 브랜치 | `task/68-tree-object-kinds` |
| 마일스톤 | P2 |
| 수행계획서 | [task_68.md](../plans/task_68.md) |
| 구현계획서 | [task_68_impl.md](../plans/task_68_impl.md) |
| 작성일 | 2026-12-10 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### core

- `crates/core/src/sql_check/ddl.rs`(새 파일): 저장된 `CREATE` 글에서 트리 정보를 읽는 순수 함수. 낱말은 실행 전 판별과 같은 토큰 나누기(`lexer`)로 나눈다. 그래서 따옴표 이름과 주석 안의 단어는 키워드로 보지 않는다.
  - `create_trigger_shape(sql, dialect)`: `CREATE TRIGGER` 머리에서 때(`BEFORE`·`AFTER`·`INSTEAD OF`, 적지 않으면 `BEFORE`)와 사건(`INSERT`·`UPDATE`·`DELETE`)을 읽는다.
  - `create_index_terms(sql, dialect)`: `CREATE INDEX`의 첫 괄호 안을 최상위 `,`로 나눈 항목. 끝의 `ASC`·`DESC`와 `COLLATE 이름`은 뺀다.
- `crates/core/src/catalog.rs`: `TriggerEvent`에 `PartialOrd`, `Ord`. 사건을 정한 순서(`INSERT`, `UPDATE`, `DELETE`, `TRUNCATE`)로 놓을 때 쓴다.

### SQLite(`crates/drivers/sqlite/src/catalog.rs`, `connection.rs`)

- 묶음 표: 테이블은 제약·인덱스·트리거, 뷰는 트리거. 스키마 묶음은 없다.
- 인덱스
  - `pragma_index_list`, `pragma_index_xinfo`(키 열만)에서 읽는다. 자동 인덱스(`sqlite_autoindex_…`)도 보인다.
  - 기본 키 인덱스(`origin = 'pk'`)는 `Primary`, 고유는 `Unique`다.
  - 식 항목은 그 스키마의 `sqlite_schema`에 저장된 `CREATE INDEX` 글에서 그 자리의 식을 읽는다. 읽지 못하면 `?`다.
- 제약: 모두 이름이 없다(`name: None`). SQLite 엔진이 제약 이름을 알려 주지 않는다.
  - 순서는 기본 키, 고유, 외래 키다. 고유와 외래 키는 적은 순서로 놓는다(`PRAGMA`는 나중에 적은 것을 앞에 둔다).
  - 기본 키 열은 `pragma_table_info`의 `pk` 순서다. 고유는 `origin = 'u'` 인덱스의 열이다.
  - 외래 키는 `pragma_foreign_key_list`의 번호로 묶는다. 대상 스키마는 같은 스키마다(SQLite 외래 키는 다른 스키마를 가리키지 못한다). 대상 열을 적지 않았으면 대상 열이 비어 있다.
  - 검사 제약은 알려 주지 않아 빠진다.
- 트리거: 그 스키마의 `sqlite_schema`(`type = 'trigger'`)에서 이름과 저장된 글을 읽고, 때와 사건은 `create_trigger_shape`로 읽는다. 관계 이름은 ASCII 대소문자를 가리지 않고 견준다(SQLite 엔진과 같다).
- 연결의 `objects`는 작업 스레드에 조회 하나를 보낸다(`lookup`). 스키마 자리는 빈 목록이다.

### MySQL·MariaDB(`crates/drivers/mysql/src/catalog.rs`, `connection.rs`, `handshake.rs`)

- 서버 종류(`Flavor`)와 버전을 핸드셰이크의 서버 버전 글자에서 읽어 연결이 든다.
  - 이름에 `MariaDB`가 들면 MariaDB 서버다.
  - MySQL 8.0.13 이상이면 인덱스의 식(`STATISTICS.EXPRESSION`)을 읽는다(`index_expressions`).
- 묶음 표: MySQL 서버 스키마는 함수·프로시저, MariaDB 서버 스키마는 시퀀스도 있다. 테이블은 제약·인덱스·트리거, 뷰는 묶음이 없다(뷰에는 트리거를 걸 수 없다).
- 조회(모두 `information_schema`, 이름은 16진 리터럴)
  - 함수·프로시저: `ROUTINES`에 `PARAMETERS`를 붙여 인자 표기를 만든다.
    - 프로시저는 `IN n int, OUT m int`처럼 방식을 붙이고, 함수는 방식을 뺀다(서버가 함수 매개변수에도 `IN`을 알려 준다).
    - 타입은 `DTD_IDENTIFIER` 그대로다(MariaDB 서버는 `int(11)`).
  - 시퀀스: `TABLES.TABLE_TYPE = 'SEQUENCE'`
  - 인덱스: `STATISTICS`. 이름이 `PRIMARY`면 `Primary`, `NON_UNIQUE = 0`이면 `Unique`다.
  - 제약: `TABLE_CONSTRAINTS`에 `KEY_COLUMN_USAGE`를 붙인다. 외래 키는 대상 스키마·테이블·열을 같은 순서로 가져온다. 이름이 같아도 종류가 다르면 다른 제약이다.
  - 트리거: `TRIGGERS`. 사건이 여러 줄이나 한 칸에 여럿이어도 모은다.
  - 줄을 객체로 바꾸는 일(`routines_from`, `indexes_from`, `constraints_from`, `triggers_from`)은 순수 함수다.
  - `information_schema`의 이름 정렬은 대소문자를 무시하므로 받은 뒤 `sort_objects`로 바이트 순에 놓는다.

### 테스트

- core 단위(`ddl.rs`)
  - `trigger_timing_and_event_are_read_from_the_head`, `other_statements_have_no_trigger_shape`
  - `index_terms_split_at_top_level_commas`, `broken_index_text_has_no_terms`
- SQLite 통합(`tests/catalog.rs`)
  - `table_objects_list_constraints_indexes_and_triggers`
    - 제약: 정수 기본 키, 고유 둘, 여러 열 외래 키, 대상 열 없는 외래 키, 빠지는 검사 제약
    - 인덱스: 식과 `COLLATE … DESC`가 든 인덱스(이름에 괄호), 부분 인덱스, 자동 인덱스
    - 트리거: 때를 적지 않은 트리거, 따옴표 이름 트리거
  - `views_and_without_rowid_tables_show_their_objects`: 뷰의 `INSTEAD OF` 트리거(관계 이름 대소문자 다름), `WITHOUT ROWID` 테이블의 여러 열 기본 키
  - `attached_schemas_and_missing_places`: 이름에 따옴표가 든 붙인 DB의 인덱스·트리거. 없는 스키마·관계와 스키마 자리는 빈 목록이다.
  - `object_groups_follow_relation_kind`
- MySQL 단위(`catalog.rs`)
  - `flavor_comes_from_server_version`, `index_expressions_start_at_mysql_8_0_13`, `object_groups_follow_flavor_and_relation_kind`
  - `function_arguments_drop_the_mode`, `routine_rows_gather_arguments`
  - `index_rows_gather_columns_and_key`, `constraint_rows_keep_kind_and_targets`, `trigger_rows_map_timing_and_events`
- MySQL 통합(`tests/catalog.rs`의 `mysql_latest_catalog`, `mariadb_latest_catalog`에 `objects_are_listed`를 더함, DB `objs`)
  - 실제 서버에서 본 묶음 표(서버 종류 가르기 확인)
  - 함수 둘(한글 이름 포함), 프로시저(`IN`·`OUT`), MariaDB 시퀀스
  - 제약: 기본 키, 고유, 여러 열 외래 키, 검사
  - 인덱스: MySQL 식 인덱스, 외래 키가 만든 인덱스
  - 트리거: BEFORE·AFTER
  - 대소문자만 다른 테이블, 따옴표·백슬래시 이름, 없는 자리

## 2. 계획과 달라진 점

- **MySQL 연결이 서버 종류를 몰랐다.** 구현계획서는 "MariaDB인지는 연결이 이미 안다"고 적었지만, 실제로는 시험 도우미만 알았다. 그래서 핸드셰이크에서 서버 버전 글자를 읽어 연결에 넣었다(`Flavor`, 버전).
- **MySQL 8.0.13 앞을 가렸다.** 그 앞 서버에는 `STATISTICS.EXPRESSION` 열이 없어 인덱스 조회가 실패한다. 그래서 버전으로 가려 식 대신 NULL을 고른다. 시험 서버(9.7, 8.4)는 모두 그 뒤라 단위 테스트로만 본다.
- **SQLite 트리거와 인덱스 식은 스키마 이름을 SQL에 붙여 읽는다.**
  - 계획은 "이름은 SQL에 붙이지 않는다"였다. 하지만 트리거 목록과 저장된 글에는 `PRAGMA` 함수가 없고, 스키마별 `sqlite_schema`는 테이블 이름 자리라 매개변수로 넘길 수 없다.
  - 그래서 먼저 있는 스키마인지 매개변수로 확인한다. 그다음 큰따옴표로 감싸고 안의 큰따옴표를 둘로 겹쳐 붙인다. 관계 이름은 그대로 매개변수다.
  - 이름에 큰따옴표가 든 붙인 DB로 확인했다(`attached_schemas_and_missing_places`).
- **SQLite 트리거·인덱스 글 해석을 core에 두었다.** 계획은 SQLite 드라이버의 순수 함수였다. core에 이미 SQLite 토큰 나누기(따옴표 식별자 `"…"`, `` `…` ``, `[…]`)가 있어 그것을 다시 쓴다.
- **SQLite 제약은 모두 이름이 없다.** `CONSTRAINT 이름`으로 적은 외래 키도 이름 없이 보인다. 이름은 `CREATE TABLE` 글을 해석해야 알 수 있어 넣지 않았다. 수행계획서 3.4절의 "이름 없는 제약" 처리(이름 자리에 종류와 열)가 그대로 적용된다.
- **MySQL 단위 테스트는 구현 뒤에 넣었다.** 줄을 객체로 바꾸는 함수를 먼저 구현하고 통합 테스트와 함께 확인했다. 통합 테스트는 처음 돌렸을 때 함수 인자의 `IN` 때문에 실패했고(아래), 고친 뒤 통과했다.

## 3. 테스트와 확인 결과

SQLite 통합 테스트만 넣고 빈 구현에서:

```
cargo test -p dadb-driver-sqlite --test catalog
test object_groups_follow_relation_kind ... FAILED
test attached_schemas_and_missing_places ... FAILED
test views_and_without_rowid_tables_show_their_objects ... FAILED
test table_objects_list_constraints_indexes_and_triggers ... FAILED
test result: FAILED. 4 passed; 4 failed; 0 ignored; 0 measured; 0 filtered out
```

구현한 뒤:

```
cargo test -p dadb-core ddl
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 247 filtered out

cargo test -p dadb-driver-sqlite --test catalog
test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

MySQL 통합 테스트를 처음 돌린 결과(함수 인자에 서버가 `IN`을 붙였다):

```
thread 'mysql_latest_catalog' panicked at crates\drivers\mysql\tests\catalog.rs:327:5:
  left: [ObjectInfo { name: Some("touch"), detail: Routine { kind: Function, arguments: "IN a int, IN s varchar(10)" } }, …]
 right: [ObjectInfo { name: Some("touch"), detail: Routine { kind: Function, arguments: "a int, s varchar(10)" } }, …]
```

MariaDB 서버도 같았다(`IN a int(11), IN s varchar(10)`). 함수는 방식을 빼도록 고친 뒤:

```
cargo test -p dadb-driver-mysql --lib catalog
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 42 filtered out

cargo test -p dadb-driver-mysql --test catalog
test mariadb_latest_catalog ... ok
test mysql_latest_catalog ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

전체 확인:

```
cargo fmt --all                                         → 바뀐 것 없음
cargo clippy --workspace --all-targets -- -D warnings   → 경고 없음
cargo test --workspace --no-fail-fast                   → 결과 51묶음(테스트 바이너리 43개와 문서 테스트 8개), 1536 통과, 0 실패, 20 무시(측정용)
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계 트리의 이름 없는 제약(SQLite)은 이름 자리에 종류와 열을 보이고, 맞추는 열쇠도 그 글이다. 같은 열의 같은 종류 제약이 둘이면(SQLite가 받아 준다) 열쇠가 겹친다. 4단계에서 순번을 붙여 가른다.
- MySQL 서버의 기본 키 제약과 인덱스 이름은 늘 `PRIMARY`다. 이름 넣기는 그대로 `PRIMARY`를 넣는다.
