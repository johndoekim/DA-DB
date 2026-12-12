# Task #84 1단계 보고서: core 내장 목록과 타입 자리

| 항목 | 값 |
|---|---|
| 이슈 | #84 |
| 브랜치 | `task/84-completion-extras` |
| 마일스톤 | P2 |
| 수행계획서 | [task_84.md](../plans/task_84.md) |
| 구현계획서 | [task_84_impl.md](../plans/task_84_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/core/src/complete/builtins.rs`(새): DB마다 고른 내장 함수·타입 고정 목록. 이름은 대문자이고 바이트 순서로 정렬했다.
  - PostgreSQL: 함수 198개(13부터 있는 것. 집계·창·문자열·수·날짜·JSON·배열·전문 검색·시스템 함수, `COALESCE`·`NULLIF`·`GREATEST`·`LEAST`·`TRIM`·`EXTRACT` 같은 문법 함수 포함), 타입 52개(`SERIAL` 계열과 `TIMESTAMP WITH TIME ZONE`·`DOUBLE PRECISION` 같은 여러 낱말 타입 포함).
  - MySQL·MariaDB: 함수 164개(MySQL 8.4·9.7, MariaDB 11.8·12.3에 모두 있는 것), 타입 37개(`CAST` 대상인 `SIGNED`·`UNSIGNED` 포함).
  - SQLite: 함수 75개(묶어 넣은 엔진 3.54.1. 수학 함수는 빌드에서 켜지 않아 뺐다), 관례 타입 11개.
  - 키워드로 더 자주 쓰는 이름의 함수(MySQL `INSERT`, SQLite `LIKE`·`GLOB`)는 문장 첫머리 후보를 흐리므로 넣지 않았다.
- `crates/core/src/complete.rs`
  - `FunctionKind { Scalar, Aggregate, Window }`, `BuiltinFunction { name, kind }`, `builtin_functions(dialect)`, `builtin_types(dialect)`.
  - `KeywordCaseMode { Auto(기본), Upper, Lower }`와 `resolve(맥락의 대소문자)`. 설정이 자동이면 맥락 규칙을 따르고, 아니면 늘 그것이다.
  - `Place::Type`: 타입 이름이 오는 자리.
- `crates/core/src/complete/site.rs`: `place_at`이 다른 자리보다 먼저 타입 자리를 본다(`is_type_slot`).
  - `::` 뒤(PostgreSQL 방언만, 붙은 두 `:`).
  - `CAST(… AS` 뒤. `AS`에서 같은 괄호 깊이를 거슬러 올라가 여는 괄호 앞이 `CAST`여야 한다. 같은 깊이의 쉼표를 넘으면 함수 인자 목록이라 아니다.
  - `CREATE [낱말…] TABLE [IF NOT EXISTS] [스키마.]이름 (` 안 요소의 첫 낱말(열 이름) 뒤. 테이블 제약·`LIKE`·MySQL 인덱스·MariaDB `PERIOD`로 시작하는 요소는 열이 아니다(`NOT_COLUMN_WORDS`).
  - `ALTER [낱말…] TABLE … ADD [COLUMN] [IF NOT EXISTS] 이름` 뒤.
  - `ALTER [COLUMN] 이름 [SET DATA] TYPE` 뒤. `ALTER TYPE` 문장은 아니다. 열 이름이 `type`인 경우(`CREATE TABLE t (type `)도 열 정의로 본다.
  - 타입 낱말을 하나 친 뒤(`int ` 다음)는 지금처럼 그 밖 자리다.
- `crates/core/src/lib.rs`: 새 이름을 내보낸다.
- `crates/app/src/completion_items.rs`: `Place::Type`을 지금처럼 그 밖 자리와 같이 다룬다. 타입 후보는 2단계에서 낸다. 그래서 이 단계에서 앱 동작은 바뀌지 않는다.

## 2. 계획과 달라진 점

- 대소문자 모드는 `completion_site`에 넘기지 않고 `KeywordCaseMode::resolve`로 맥락의 값을 덮는다. `completion_site`의 인자를 늘리지 않고 앱이 설정을 적용하는 한 곳에서 쓴다.
- MySQL 타입 목록에 `SIGNED`·`UNSIGNED`를 넣었다. 타입 자리에서는 타입만 내므로, 빼면 MySQL `CAST(x AS ` 뒤에서 지금(키워드로 나옴)보다 후보가 줄어든다. 2단계 통합 테스트는 MySQL 타입을 "임시 테이블 열이나 `CAST` 대상"으로 확인한다.
- MySQL `MODIFY`·`CHANGE [COLUMN]` 뒤는 타입 자리로 보지 않았다. 수행계획서 3.6절의 범위대로이고, 그 자리는 지금처럼 키워드(MySQL 타입 이름은 키워드다)가 나온다.

## 3. 테스트와 확인 결과

```
$ cargo test -p dadb-core --lib -- builtin type_place not_type keyword_case_mode
test complete::tests::builtin_lists_hold_common_names ... ok
test complete::tests::builtin_lists_are_sorted_uppercase ... ok
test complete::tests::type_place_range_and_case ... ok
test complete::tests::keyword_case_mode_overrides_site ... ok
test complete::tests::type_place_in_other_dialects ... ok
test complete::tests::type_place ... ok
test complete::tests::not_type_place ... ok
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 305 filtered out; finished in 0.00s

$ cargo test -p dadb-core
test result: ok. 309 passed; 0 failed; 3 ignored; 0 measured; 0 filtered out; finished in 1.52s

$ cargo test -p dadb-app -- --test-threads=4
test result: ok. 911 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out; finished in 213.66s

$ cargo fmt --all
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
(경고 없음)
```

- 테스트를 먼저 쓰고 돌렸을 때 목록 테스트 둘은 통과하고(목록을 함께 썼다) 타입 자리 테스트 셋이 실패했다(`type_place`, `type_place_in_other_dialects`, `type_place_range_and_case`). 구현 뒤 통과했다.
- 처음 구현은 `TYPE` 낱말이면 `ALTER … TYPE`만 보고 끝냈다. 열 이름이 `type`인 `CREATE TABLE t (type `을 놓쳐, 열 정의 판정으로 이어지게 고치고 사례를 더했다.
- 변이 확인: `creates_table`의 `TABLE` 확인을 늘 참으로 바꾸면 `not_type_place`가 실패했고(`CREATE INDEX i ON t (a `), 제약 낱말 `primary`를 목록에서 빼면 `not_type_place`가 실패했다. 둘 다 되돌렸다.
- clippy는 `doc_markdown`(제품 이름 뒤 조사)을 냈고 고쳤다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계는 `Place::Type`에서 `builtin_types`만, 그 밖 자리에서 `builtin_functions`와 사용자 함수를 낸다. 함수·타입 이름은 키워드 대소문자(`KeywordCase::apply`)를 따른다.
- 키워드와 이름이 같은 함수(`LEFT`, `REPLACE`, MySQL `IF`·`DATE` 등)가 있다. 2단계에서 키워드 후보와 함수 후보를 둘 다 내고 키워드를 앞에 둔다(설명으로 가린다).
- 3단계 설정 "함수·타입 후보"를 끄면 앱이 `Place::Type`을 그 밖 자리로 본다(1단계 앱 동작과 같다).
