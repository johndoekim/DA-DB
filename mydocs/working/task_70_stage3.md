# Task #70 3단계 보고서: core 편집 판별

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

### `crates/core/src/edit.rs`(새)

- **`edit_relation(statement, dialect, origins) -> Result<EditRelation, NotEditable>`**: 다음을 차례로 본다.
  - 문장이 테이블 하나만 읽는가(`source_relation_name`)
  - 출처가 있는 결과 열이 하나 이상인가
  - 출처가 모두 같은 테이블인가
  - 그 테이블이 문장에 적은 이름(적었으면 스키마도)과 같은가. 이름 비교는 `same_name`을 따른다.
- **`row_keys(columns, constraints)`**: 행을 가리킬 키 후보를 만든다.
  - 기본 키(열 순서)가 먼저다.
  - 다음은 열이 모두 NOT NULL 테이블 열인 고유 제약이다.
  - 같은 열 집합은 한 번만 넣는다. 고유 인덱스와 식 글자가 든 제약은 쓰지 않는다.
- **`edit_target(relation, origins, keys, dialect) -> Result<EditTarget, NotEditable>`**: 결과에 열이 모두 있는 첫 키를 쓴다. 빈 키는 건너뛴다.
- **`EditTarget`**
  - 칸은 비공개이고 `edit_target`으로만 만든다.
  - 그래서 키가 비지 않고 키 열이 모두 테이블 열이라는 불변식이 선다. 바꾸는 SQL의 `WHERE`가 빠질 수 없다.
  - 읽기는 `schema()`, `relation()`, `columns()`, `key()`로 한다.
- **`NotEditable`**(`thiserror`, 화면에 그대로 보일 글)
  - `NotOneRelation`
  - `NoTableColumns`
  - `OtherRelation`
  - `NoKey`
  - `KeyNotInResult { key }`

### 그 밖의 파일

- `crates/core/src/sql_check/source.rs`: `source_relation_name(statement, dialect) -> Option<(Option<Box<str>>, Box<str>)>`를 더했다.
  - `source_relation`의 글자를 서버가 읽는 이름으로 나눈다.
  - 이름이 셋 이상이면 `None`이다.
- `identifier_name`과 `quoted_ident_closed`를 `complete/site.rs`에서 `sql_check/lexer.rs`로 옮겼다(`pub(crate)`).
  - 자동완성과 편집 판별이 같이 쓴다.
  - `site.rs`는 다시 내보내기만 하고, 동작은 같다.
- `crates/core/src/lib.rs`: `EditRelation`, `EditTarget`, `NotEditable`, `edit_relation`, `edit_target`, `row_keys`를 내보낸다.

### 단위 테스트 `edit/tests.rs`(8개)

- **고칠 수 있는 문장**(PostgreSQL·MySQL·SQLite 방언): 스키마, 별칭, `AS`, `LIMIT`, `TABLE`, 따옴표 이름, `DISTINCT … GROUP BY`
- **방언별 이름 규칙**
  - PostgreSQL 방언: `"T"`와 `My_T`(소문자로 접힘)는 다르다.
  - MySQL 방언은 대소문자를 가리지 않는다.
  - 적은 스키마가 다르면 고칠 수 없다.
- **고칠 수 없는 문장**: 자기 조인, 쉼표 조인, `FROM` 서브쿼리, `WITH`, `UNION`, 여러 문장, 이름 셋, 함수 `FROM f()`, `FROM` 없음, `UPDATE … RETURNING`
- **출처**: 식만 있음, 식 열 건너뛰기, SQLite 뷰(조인한 뷰와 테이블 하나 뷰), 스키마가 다른 같은 이름 테이블
- **키**
  - 기본 키 우선
  - NULL을 받는 고유 제약은 빼기
  - 기본 키와 같은 집합은 빼기
  - MySQL 식 글자 제약은 빼기
  - 순서만 다른 같은 집합은 한 번
  - 외래 키·검사 제약·고유 인덱스는 무시
- **대상**: 식 열은 `None`, 같은 열 두 번, 기본 키가 없으면 다음 키, 복합 키 순서, 모자란 복합 키, 키 없음, 빈 키, PostgreSQL 방언의 열 이름 대소문자
- **글**: `KeyNotInResult`의 화면 글

## 2. 계획과 달라진 점

- **`EditTarget`의 칸을 비공개로 했다.** 계획에는 `pub` 칸이었다.
  - 구현하다 보니 부르는 쪽이 빈 키로 대상을 만들거나 넘기면 `WHERE` 없는 `UPDATE`가 나올 수 있었다.
  - 그래서 칸을 감추고 `edit_target`이 빈 키를 건너뛰게 했다(CLAUDE.md 7절).
- 따옴표 벗기기는 "옮기거나 부른다"고 했던 것을 옮기기로 정했다. `edit`이 `complete`에 기대지 않게 하려는 것이다.
- 판별 코드를 `edit/target.rs`로 나누지 않고 `edit.rs`에 두었다. 300줄이 안 되고, 4단계의 문장 함수만 `edit/sql.rs`로 나눈다.
- 테스트를 구현 뒤에 썼다. 대신 아래 변이 확인으로 테스트가 판별 규칙을 잡는지 봤다.

## 3. 테스트와 확인 결과

```
$ cargo test -p dadb-core --lib edit::
test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 314 filtered out
```

변이 확인. 판별 코드를 일부러 망가뜨리고 테스트를 돌린 뒤 되돌렸다(`git diff --stat crates/core/src/edit.rs` 빈 출력):

```
M1: 문장 이름 비교 빼기
   test edit::tests::origins_must_all_be_the_named_relation ... FAILED
   test edit::tests::relation_names_follow_the_dialect ... FAILED
M2: NOT NULL 검사 빼기
   test edit::tests::keys_are_primary_then_not_null_unique_constraints ... FAILED
M3: 열 이름 비교를 늘 대소문자 무시로
   test edit::tests::composite_keys_need_every_column ... FAILED
M4: 출처 테이블 하나 검사 빼기
   test edit::tests::origins_must_all_be_the_named_relation ... FAILED
```

core 전체:

```
$ cargo test -p dadb-core
test result: ok. 319 passed; 0 failed; 3 ignored (lib)
test result: ok. 0 passed (doc)

$ cargo clippy --workspace --all-targets -- -D warnings   # 경고 없음
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings   # 경고 없음
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계의 바꾸는 SQL은 `EditTarget`의 메서드로 둔다. 키가 비지 않는다는 불변식에 기대어 `WHERE`를 늘 쓴다.
- 알려진 한계: SQLite에서 `temp` 스키마의 뷰가 같은 이름의 `main` 테이블을 가리면 판별이 그 뷰를 아래 테이블로 볼 수 있다.
  - 예: `CREATE TEMP VIEW t AS SELECT a.id, b.name FROM main.t a JOIN main.t b …`
  - 엔진이 뷰를 지나 아래 테이블을 출처로 주고, 이름도 같아서다.
  - 뷰가 자기 조인이면 다른 행을 가리킨다. 만들기 드문 모양이라 문서에 한계로 적는다(5단계).
