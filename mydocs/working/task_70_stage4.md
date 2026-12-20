# Task #70 4단계 보고서: 바꾸는 SQL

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

### 값 표기 `crates/core/src/export/sql.rs`

- 글자 값의 백슬래시와 NUL을 쓰는 방식을 `Escapes { Export, ModeIndependent }`(`pub(crate)`)로 나눴다.
- `write_sql_literal`(내보내기)은 `Export`를 쓴다. 출력은 바꾸기 전과 같다(#83 테스트 그대로 통과).
- 편집은 `ModeIndependent`를 쓴다(수행계획서 3.4절 C).
  - PostgreSQL 방언
    - `\`가 든 글자는 `E'…'`로 쓰고 안의 `\`를 `\\`로 쓴다.
    - 바이트열은 `E'\\x…'`로 쓴다.
    - `E'…'`는 `standard_conforming_strings`가 켜져도 꺼져도 뜻이 같다.
  - MySQL 방언: `\`나 NUL이 든 글자는 `_utf8mb4 X'…'`(UTF-8 바이트의 16진)로 쓴다. `NO_BACKSLASH_ESCAPES`와 상관없다.
  - 그 밖의 값은 `Export`와 같다.

### 문장 함수 `crates/core/src/edit/sql.rs`(새)

- `EditTarget`의 메서드로 두었다. `zone`은 `&dyn UtcOffsetSource`다.
  - `update_sql(row, changes, dialect, zone)`: `UPDATE 스키마.테이블 SET 열 = 값, … WHERE 키 = 원래 값 AND …`
  - `delete_sql(row, dialect, zone)`: `DELETE FROM 스키마.테이블 WHERE …`
  - `insert_sql(values, dialect, zone)`
    - #83의 `insert_prefix`로 열 목록을 쓴다.
    - 값이 없으면 기본값 행이다. PostgreSQL·SQLite 방언은 `DEFAULT VALUES`, MySQL 방언은 `() VALUES ()`다.
- 테이블은 `qualified_name`, 열은 `quote_identifier`로 쓴다. 문장 끝에 `;`는 없다.
- `WHERE`는 `row`의 원래 키 값이다. 키 열을 바꿔도 그렇다.
- **`EditSqlError`**(`thiserror`)
  - `NothingToChange`
  - `ReadOnlyColumn { col }`: 출처 없는 열이나 범위 밖 열. 화면 글은 1부터 센다.
  - `SameColumnTwice { column }`
  - `NullKey { column }`
  - `RowWidth { expected, actual }`
- `lib.rs`가 `EditSqlError`를 내보낸다.

### 단위 테스트 `edit/sql/tests.rs`(7개)

- 방언별 문장 모양
  - 스키마와 따옴표 이름
  - 식 열은 건너뛰기
- 키를 고치는 `UPDATE`(`WHERE`는 원래 값)
- 복합 키의 `AND`, 키 순서
- 백슬래시·NUL·따옴표·바이트열 표기
  - 두 방언의 편집 표기
  - 내보내기 표기는 그대로
- 키 값에도 같은 표기를 쓴다.
- `DELETE`, `INSERT`, 기본값 행
- 모든 에러

### 드라이버 실행 테스트 `tests/edit.rs`(드라이버 셋)

화면(#71)이 밟을 차례를 그대로 밟는다(`edit_target_of`).

1. 실행한다.
2. 출처 이름을 받는다(`column_origins`).
3. 판별한다(`edit_relation`).
4. 테이블 열과 제약에서 키를 고른다(`columns`, `objects(…, Constraints)`, `row_keys`, `edit_target`).

그 뒤 만든 문장을 실행한다. 영향받은 행이 1인지 보고, 다시 읽은 값이 준 값과 같은지 본다.

- **PostgreSQL**(`built_statements_change_exactly_the_row`, `results_that_cannot_be_edited`)
  - 고유 제약 키 테이블에서 `UPDATE`·`DELETE`·`INSERT`를 `standard_conforming_strings` `on`과 `off`에서 한 번씩 한다.
    - 키 글자에는 `\`와 `'`가 든다.
    - `off`의 차례는 `on`에서 넣은 행을 키로 가리킨다.
  - `off`에서 기본 키 테이블의 `UPDATE`도 본다.
    - 고치는 값: 따옴표·`\`·한글·이모지·탭·줄바꿈이 든 글자, `\`·`'`·NUL이 든 바이트열, 마이크로초 `timestamptz`, `"Mixed Case"` 열
    - 키 자체도 고친다.
  - 고칠 수 없는 결과
    - 자기 조인 → `NotOneRelation`
    - 집계 → `NoTableColumns`
    - 뷰(서버가 뷰를 출처로 준다) → `NoKey`
    - 키 없는 열 목록 → `KeyNotInResult`
- **MySQL**(네 서버, `checks`가 부르는 `edits`)
  - 같은 차례를 기본 모드와 `NO_BACKSLASH_ESCAPES`에서 한 번씩 한다.
    - 고치는 글자에는 NUL도 든다.
    - 시각 열은 `DATETIME(6)`이다.
    - 같은 값으로 고치면 영향받은 행이 0이라(아래 5절), 모드마다 다른 값으로 고친다.
  - 고칠 수 없는 결과: PostgreSQL과 같은 넷이다.
  - MySQL 서버에서는 하나를 더 본다. 함수 키 부분이 든 고유 제약(`UNIQUE (a, (LOWER(b)))`)만 있는 테이블 → `NoKey`
- **SQLite**
  - NUL이 든 글자와 실수로 `UPDATE`·`DELETE`·`INSERT`를 본다.
  - 기본 키 열에 NULL이 든 행 → `NullKey`
  - 고칠 수 없는 결과
    - 자기 조인
    - 집계
    - 뷰(엔진이 아래 테이블을 출처로 준다) → `OtherRelation`
    - 키 없는 테이블 → `NoKey`
    - `KeyNotInResult`

## 2. 계획과 달라진 점

- 값 표기의 enum 이름을 `TextEscapes`가 아니라 `Escapes`로 했다. 바이트열 표기도 가르기 때문이다.
- 드라이버 실행 테스트는 2단계에서 정한 대로 `tests/origin.rs`가 아니라 `tests/edit.rs`에 두었다.
- 기본 키 테이블의 `UPDATE`는 PostgreSQL `off`, MySQL `NO_BACKSLASH_ESCAPES`에서만 본다. 기본 설정의 표기는 단위 테스트가 고정하고, 두 설정 모두에서 실행하는 것은 고유 제약 키 테이블 쪽이 맡는다.

## 3. 테스트와 확인 결과

```
$ cargo test -p dadb-core
test result: ok. 326 passed; 0 failed; 3 ignored (lib)
$ cargo test -p dadb-driver-sqlite --test edit
test result: ok. 5 passed; 0 failed
$ cargo test -p dadb-driver-postgres --test edit
test result: ok. 5 passed; 0 failed
$ cargo test -p dadb-driver-mysql --test edit -- --test-threads=4    # MySQL 9.7·8.4, MariaDB 12.3·11.8
test result: ok. 4 passed; 0 failed

$ cargo clippy --workspace --all-targets -- -D warnings   # 경고 없음
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings   # 경고 없음
```

변이 확인. 문장 코드를 일부러 망가뜨리고 테스트를 돌린 뒤 되돌렸다(`cmp`로 원본과 같음을 확인).

```
M5: 편집 표기를 Export로(`Escapes::ModeIndependent` 셋을 `Escapes::Export`로)
   core: backslashes_and_nul_do_not_depend_on_server_settings, key_values_use_the_same_literals FAILED
   PostgreSQL: built_statements_change_exactly_the_row FAILED (off에서 `'\x…'`가 NUL로 읽혀 서버가 거절)
   MySQL 9.7: mysql_latest_origins FAILED (NO_BACKSLASH_ESCAPES에서 키 `'x\\y''z'`가 다른 글자로 읽혀 영향받은 행 0)
M6: NULL 키 검사 빼기
   core: bad_requests_are_errors FAILED
   SQLite: null_primary_key_rows_cannot_be_addressed FAILED
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- #71이 알아야 할 것은 5단계 문서([아키텍처](../tech/architecture.md#셀-편집-준비) "셀 편집 준비")에 적는다.
  - MySQL 드라이버는 `CLIENT_FOUND_ROWS`를 켜지 않는다. 그래서 같은 값으로 고친 `UPDATE`의 영향받은 행이 0이다.
  - 계산 열과 `IDENTITY` 열은 서버가 거절한다.
  - 실수·시각 키는 영향받은 행이 0일 수 있다.
- 5단계: 실행 파일 크기를 비교하고 문서를 마무리한다. 최종 검토와 전체 테스트를 한다.
