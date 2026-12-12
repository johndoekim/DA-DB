# Task #70 구현계획서: 셀 편집 1 - 결과 열의 출처와 바꾸는 SQL

| 항목 | 값 |
|---|---|
| 이슈 | #70 |
| 브랜치 | `task/70-result-column-source` |
| 마일스톤 | P2 |
| 수행계획서 | [task_70.md](task_70.md) |
| 작성일 | 2026-12-13 |
| 승인 | 2026-12-12 작업지시자의 이어서 진행 지시로 진행한다 |

**목표:** 결과 열의 출처를 드라이버가 채우고, core 순수 함수가 고칠 수 있는 결과를 가려 바꾸는 SQL을 만든다.

## 공통 제약

- 단계마다 실패하는 테스트를 먼저 쓰고, 구현한 뒤 다음을 돌린다.
  - `cargo fmt --all`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - frame-probe clippy
  - 관련 테스트
- 단계 보고서는 그 단계 커밋에 넣는다.
- 앱(`crates/app`)은 고치지 않는다. 고쳐야 하면 core 추상화가 부족한 것이니 멈추고 다시 본다.
- 새 의존성과 `rusqlite` 기능은 더하지 않는다(수행계획서 4절).
- 타입 이름은 다음으로 정한다.
  - `ColumnOrigin`, `OriginName`, `EditRelation`, `EditTarget`, `NotEditable`, `EditSqlError`
  - `catalog::ColumnSource`(기본값 출처)와 겹치지 않게 결과 열 쪽은 "origin"이라 부른다.

## 검토 시 주의할 점

- **자기 조인**(`FROM t a JOIN t b`), 같은 테이블을 읽는 서브쿼리, 뷰: 다른 행을 고치는 SQL이 나오면 안 된다. 3·4단계에서 확인한다.
- **이름 비교**: 따옴표 쓴 이름(`"My T"`, `` `db`.`t` ``)과 스키마를 적은 이름을 본다. PostgreSQL 방언은 따옴표 없는 이름을 접는다. 3단계에서 확인한다.
- **키 값이 NULL**: SQLite의 NULL을 받는 기본 키에서 SQL을 만들지 않는다. 4단계에서 확인한다.
- **백슬래시와 NUL**
  - MySQL `NO_BACKSLASH_ESCAPES`, PostgreSQL `standard_conforming_strings = off`에서도 같은 값이어야 한다.
  - SQLite의 NUL도 본다.
  - 4단계 통합 테스트에서 확인한다.
- **MySQL 함수 키 부분**: 고유 제약 열이 모자라 보이는지 2단계에서 확인한다.
- **PostgreSQL 시스템 열**(`ctid`, 음수 열 번호): 출처가 없어야 한다. 2단계에서 확인한다.

---

## 1단계: core 출처 타입

- [x] **1. 타입**: `crates/core/src/result.rs`
  - `ColumnOrigin`
    - `Named(OriginName)`
    - `Numbered { relation: u32, column: i16 }`: PostgreSQL 테이블 OID와 열 번호
  - `OriginName { schema, relation, column: Box<str> }`
  - `ColumnInfo`
    - `origin: Option<ColumnOrigin>` 칸을 더한다.
    - `ColumnInfo::new`는 `None`이다.
    - `with_origin(self, Option<ColumnOrigin>) -> Self`를 더한다.
- [x] **2. trait**: `crates/core/src/driver.rs`
  - `Connection::column_origins(&mut self, columns: &[ColumnInfo]) -> Result<Vec<Option<OriginName>>, QueryError>`
  - 기본 구현: `Named`는 그대로, 번호와 `None`은 `None`.
  - `lib.rs`에서 내보낸다.
- [x] **3. 만드는 곳**: SQLite `value.rs`의 구조체 리터럴에 `origin: None`을 둔다(2단계에서 채운다).
- [x] **4. 테스트**: 기본 구현이 이름 출처만 돌려주는지(core 가짜 연결 없이 쓸 수 있는 자리면 core, 아니면 2단계 드라이버 테스트로).
- [x] **5. 보고서와 커밋**: `Task #70: 1단계 - core 출처 타입`

## 2단계: 드라이버가 출처 채우기

- [x] **1. PostgreSQL**
  - `connection.rs`의 열 정보에 `table_oid`·`column_id`가 둘 다 있으면 `Numbered`를 채운다.
  - `catalog.rs`에 `column_origins`를 더한다.
    - 번호 출처만 모아 `unnest($1::oid[], $2::int2[]) WITH ORDINALITY`로 `pg_class`·`pg_namespace`·`pg_attribute`를 한 번 조회한다.
    - `attnum > 0`, `NOT attisdropped`만 쓴다.
    - 번호 출처가 없으면 조회하지 않는다.
  - 취소는 다른 카탈로그 조회와 같은 `query` 도우미를 쓴다.
- [x] **2. MySQL**
  - `columns.rs`의 `ColumnDef`에 `origin: Option<OriginName>`을 둔다.
  - `schema_str`, `org_table_str`, `org_name_str`이 모두 비어 있지 않을 때만 채운다.
  - `connection.rs`는 `with_origin(Named)`으로 넘긴다.
- [x] **3. SQLite**
  - `names.rs`의 `describe`가 `sqlite3_column_database_name`, `_table_name`, `_origin_name`을 읽는다.
  - 셋 다 널이 아니고 UTF-8이면 `Named`다. 아니면 `None`이다(깨진 이름은 버린다).
  - `Described`에 `origin`을 더한다.
- [x] **4. 통합 테스트** (`crates/drivers/*/tests/origin.rs`, 새)
  - 테이블 열(별칭, 스키마를 적은 이름 포함)은 출처가 있다.
  - 식·집계·상수·스칼라 서브쿼리는 출처가 없다.
  - 조인은 각 테이블 출처가 있다.
  - 뷰는 서버가 주는 대로 적는다.
  - PostgreSQL `ctid`는 출처가 없다.
  - 기존 테스트의 `ColumnInfo` 기대값에는 출처를 더한다.
- [x] **5. MySQL 함수 키 부분**
  - MySQL 8.4에서 `UNIQUE KEY u (a, (lower(b)))`의 제약 열을 `objects(Constraints)`로 확인한다.
  - 모자라면 `constraints_sql`이 기본 키·고유 제약의 열을 `STATISTICS`(식 포함)에서 읽게 고치고, 테스트를 더한다.
- [x] **6. 보고서와 커밋**: `Task #70: 2단계 - 드라이버가 출처 채우기`

## 3단계: core 편집 판별

- [x] **1. 모듈**: `crates/core/src/edit.rs`(새)와 `edit/target.rs`, `edit/tests.rs`
- [x] **2. 문장의 테이블**
  - `sql_check/source.rs`에 `source_relation_name(statement, dialect) -> Option<(Option<Box<str>>, Box<str>)>`를 더한다.
    - `source_relation`의 글자를 서버가 읽는 이름(따옴표 벗기기, PostgreSQL 방언은 접기)으로 나눈다.
    - 이름이 셋 이상이면 `None`이다.
  - 따옴표 벗기기는 `complete/site.rs`의 `identifier_name`을 `sql_check` 쪽에서 같이 쓰도록 옮기거나 부른다.
- [x] **3. 판별 함수**
  - `edit_relation(statement, dialect, origins: &[Option<OriginName>]) -> Result<EditRelation, NotEditable>`
    - 문장이 테이블 하나만 읽고, 출처가 하나 이상 있고, 모두 같은 테이블이며 그 테이블이 문장의 테이블(이름, 적었으면 스키마)과 같아야 한다.
    - `EditRelation { schema, relation }`은 출처의 이름이다.
  - `row_keys(columns: &[ColumnMeta], constraints: &[ObjectInfo]) -> Vec<Box<[Box<str>]>>`
    - 기본 키(열 순서)가 먼저다.
    - 그다음은 열이 모두 있는 NOT NULL 열인 고유 제약이다(적은 순서, 같은 열 집합은 한 번).
  - `edit_target(relation: EditRelation, origins, keys, dialect) -> Result<EditTarget, NotEditable>`
    - 결과에 열이 모두 있는 첫 키를 쓴다.
    - `EditTarget { schema, relation, columns: Box<[Option<Box<str>>]>, key: Box<[usize]> }`
- [x] **4. `NotEditable`**(`thiserror`, 화면에 그대로 보일 글)
  - `NotOneRelation`
  - `NoTableColumns`
  - `OtherRelation`
  - `NoKey`
  - `KeyNotInResult { key: Box<[Box<str>]> }`
- [x] **5. 단위 테스트**
  - 단순 `SELECT`, 별칭, 스키마, 따옴표 이름, 방언별 대소문자
  - 조인·서브쿼리 `FROM`·`UNION`·`WITH`·여러 문장
  - 출처가 다른 테이블(뷰)
  - 식 열은 읽기 전용
  - 같은 열 두 번
  - 키 고르기: 기본 키 우선, 결과에 없는 기본 키와 있는 고유 제약, NULL을 받는 고유 제약 제외, 식 글자 제약 제외
- [x] **6. 보고서와 커밋**: `Task #70: 3단계 - core 편집 판별`

## 4단계: 바꾸는 SQL

- [x] **1. 값 표기**
  - `export/sql.rs`의 표기를 `TextEscapes { Export, ModeIndependent }`로 나눈다.
  - `write_sql_literal`은 지금 그대로 `Export`를 쓴다.
  - 편집은 `ModeIndependent`를 쓴다(수행계획서 3.4절 C).
- [x] **2. 문장 함수**(`edit/sql.rs`): `EditTarget`의 메서드로 둔다. `zone`은 `&dyn UtcOffsetSource`다.
  - `update_sql(&self, row: &[Value], changes: &[(usize, &Value)], dialect, zone) -> Result<String, EditSqlError>`
  - `delete_sql(&self, row, dialect, zone)`
  - `insert_sql(&self, values: &[(usize, &Value)], dialect, zone)`
  - 테이블은 `qualified_name(schema, relation)`로 쓴다.
- [x] **3. `EditSqlError`**
  - `NothingToChange`
  - `ReadOnlyColumn { col }`(출처 없음, 범위 밖)
  - `SameColumnTwice { column }`
  - `NullKey { column }`
  - `RowWidth { expected, actual }`
- [x] **4. 단위 테스트**
  - 방언별 문장 모양
  - 키를 고치는 `UPDATE`(`WHERE`는 원래 값)
  - 복합 키
  - 모든 에러
  - 백슬래시·NUL·따옴표·바이트열 표기, 내보내기 표기는 그대로
- [x] **5. 드라이버 실행 테스트**(`tests/origin.rs`에 더함)
  - 판별부터 `UPDATE`·`DELETE`·`INSERT` 실행까지 해 보고 다시 읽어 값이 같은지, 영향받은 행이 1인지 본다.
  - PostgreSQL은 `standard_conforming_strings = off`에서도 본다.
  - MySQL은 `NO_BACKSLASH_ESCAPES`를 켠 세션에서도 본다(네 서버).
  - SQLite는 NUL이 든 글자도 본다.
  - 자기 조인·뷰는 판별에서 막히는지 본다.
- [x] **6. 보고서와 커밋**: `Task #70: 4단계 - 바꾸는 SQL`

## 5단계: 측정, 문서, 최종 검토

- [ ] **1. 실행 파일 크기**: `main`과 브랜치의 `cargo build --release -p dadb-app` 결과 파일 크기를 비교한다(앱을 띄우지 않는다).
- [ ] **2. 문서**
  - `mydocs/tech/architecture.md`: 결과 열 출처, 편집 판별, 바꾸는 SQL, `column_origins`
  - `mydocs/tech/roadmap.md`: #70 메모와 #71이 쓸 것
- [ ] **3. 최종 검토**
  - 서브에이전트에게 맡긴다. 맡길 때 내 결론은 주지 않는다.
  - 찾은 것을 고치고 다시 확인한다.
- [ ] **4. 전체 확인**: `cargo test --workspace`(Docker)
- [ ] **5. 보고서와 커밋**: `Task #70: 5단계 - 측정, 문서, 최종 검토`

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `mydocs/report/task_70_report.md`
- [ ] **2. 커밋**: `Task #70: 최종 보고서`
- [ ] **3. push와 PR 생성**: PR 템플릿을 따르고 `closes #70`으로 끝낸다(이어서 진행 지시).
- [ ] **4. CI 통과 뒤 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull --ff-only`
