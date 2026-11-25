# Task #20 1단계 보고서: core 위험한 SQL 판별

| 항목 | 값 |
|---|---|
| 이슈 | #20 |
| 브랜치 | `task/20-safety-guards` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_20.md](../plans/task_20.md) |
| 구현계획서 | [task_20_impl.md](../plans/task_20_impl.md) |
| 작성일 | 2026-11-25 |
| 승인 | 2026-11-25 (G3). 이어서 작업지시자가 "쭉 진행"을 지시했다 |

## 1. 한 일

- **`dadb-core` `sql_check` 모듈**(새로 만듦). `std`만 쓰는 순수 함수다.
  - `lexer.rs`: 토크나이저
    - 버리는 것: `--` 줄 주석, 중첩되는 `/* */` 블록 주석
    - 한 토큰으로 묶는 것: `'…'`(`''`), `E'…'`(`\` 이스케이프), `"…"`(`""`), `$$…$$`·`$태그$…$태그$`
    - `$1` 같은 매개변수는 `Other`다. 닫히지 않은 문자열·주석은 입력 끝까지다.
    - 바이트 단위로 읽고 ASCII 문자에서만 자르므로 한글 식별자도 한 단어다.
  - `mod.rs`: 공개 타입과 판정
    - `SqlDialect::Postgres`
    - `RiskKind`: `UpdateWithoutWhere`, `DeleteWithoutWhere`, `Drop`, `Truncate`, `DropColumn`, `DoBlock`
    - `Risk { kind, statement, target }`
    - `find_risks(sql, dialect)`, `is_read_only_sql(sql, dialect)`, `lifts_read_only(sql, dialect)`
  - 모듈 주석에 한계를 적었다: 함수·프로시저·트리거 안의 쓰기, `MERGE`, `standard_conforming_strings = off`
- **판정 방법**: 구현계획서 "판정 방법"대로 했다.
  - 최상위 `;`로 문장을 나눈다.
  - 규칙은 두 곳에 적용한다. 하나는 문장의 처음이고, 하나는 `UPDATE`·`DELETE`·`WITH`로 시작하는 괄호 묶음(CTE 본문, `COPY (…)`)이다.
  - 앞에 붙은 `WITH`(본문 문장), `EXPLAIN ANALYZE`, `PREPARE … AS`는 건너뛰고 실제 문장을 본다.
  - `UPDATE`·`DELETE`의 `WHERE`는 같은 깊이에서만 센다. 그래서 서브쿼리 안의 `WHERE`는 세지 않는다.
  - `ALTER TABLE … DROP` 뒤가 `CONSTRAINT`·`DEFAULT`·`NOT`·`IDENTITY`·`EXPRESSION`이면 열 삭제가 아니다.
  - 대상 이름은 쓴 그대로 돌려준다(`public."Orders"`, `주문`). `DROP`은 객체 종류 단어를 건너뛴 뒤의 이름이다.
- **`dadb-core` `lib.rs`**: 위 타입과 함수 셋을 내보낸다.

## 2. 계획과 달라진 점

- **`EXPLAIN ANALYZE`의 읽기 판정**
  - 계획은 "`ANALYZE` 없는 `EXPLAIN`"만 읽기 문장으로 봤다. 바꾼 뒤에는 `EXPLAIN ANALYZE <문장>`을 안쪽 문장으로 판정한다.
  - 이유: `EXPLAIN ANALYZE SELECT …`는 SELECT만 실행하므로 실제로 읽기다. 쓰기로 보면 이 문장을 실행하는 중에 다시 실행할 때 확인 창이 쓸데없이 뜬다(5단계).
  - 쓰기 문장(`EXPLAIN ANALYZE DELETE …`)은 계획대로 쓰기다.
  - `EXPLAIN (ANALYZE false) …`·`off`·`0`은 실행하지 않는 것으로 본다. 위험 판정에서도 마찬가지다.
  - 두 경우를 테스트 표에 더했다: 읽기 목록의 `EXPLAIN ANALYZE SELECT 1`, 안전한 문장 목록의 `EXPLAIN (ANALYZE false) DELETE FROM t`. 구현을 일부러 계획대로 되돌리면 두 테스트가 실패하는 것을 확인했다(3절).
- **토크나이저 테스트 하나를 더했다**: `words_include_korean_and_dollar`. 한글 식별자, 단어 안의 `$`, 점과 괄호가 따로 나뉘는지 본다.

## 3. 테스트와 확인 결과

**실패 확인** (구현 전, 테스트만 쓴 상태)

```
$ cargo test -p dadb-core sql_check
error[E0432]: unresolved import `crate::sql_check::SqlDialect`
error[E0432]: unresolved imports `super::RiskKind`, `super::SqlDialect`, `super::find_risks`, `super::is_read_only_sql`, `super::lifts_read_only`
error[E0432]: unresolved imports `super::TokenKind`, `super::tokenize`
error: could not compile `dadb-core` (lib test) due to 3 previous errors
```

**통과**

```
$ cargo test -p dadb-core sql_check
test sql_check::tests::one_megabyte_is_linear ... ignored, 시간 측정용. release에서 손으로 돌린다
test sql_check::lexer::tests::lexer_skips_comments_and_strings ... ok
test sql_check::lexer::tests::words_include_korean_and_dollar ... ok
test sql_check::tests::read_only_lifting_is_recognized ... ok
test sql_check::tests::safe_statements_are_not_flagged ... ok
test sql_check::tests::statement_ranges_point_at_the_statement ... ok
test sql_check::tests::unclosed_literal_runs_to_end ... ok
test sql_check::tests::risky_statements_are_found ... ok
test sql_check::tests::read_statements_are_recognized ... ok
test sql_check::tests::targets_are_named ... ok
test result: ok. 9 passed; 0 failed; 1 ignored; 0 measured; 26 filtered out; finished in 0.00s
```

**변이 확인** (2절의 두 테스트)
- 구현을 계획대로 되돌렸다: `EXPLAIN ANALYZE`는 늘 쓰기, `ANALYZE false`도 실행으로 본다.
- 그러면 두 테스트가 실패한다. 되돌린 코드를 원래대로 돌리면 다시 통과한다.

```
test sql_check::tests::safe_statements_are_not_flagged ... FAILED
test sql_check::tests::read_statements_are_recognized ... FAILED
test result: FAILED. 7 passed; 2 failed; 1 ignored; 0 measured; 26 filtered out; finished in 0.00s
```

**1 MB 판별 시간** (release, `cargo test -p dadb-core --release one_megabyte_is_linear -- --ignored --nocapture`)
- 입력: `UPDATE t SET a = 'x;y' WHERE id = 1;\n`을 이어 붙인 1,048,580바이트(문장 약 2.8만 개)

| 회 | 시간 |
|---|---|
| 1 | 10.86 ms |
| 2 | 10.47 ms |
| 3 | 10.91 ms |

- 기준(100 ms)의 약 1/10이다. Ctrl+Enter 때 UI 스레드에서 돌려도 한 프레임(16.7 ms) 안이다. 보통 SQL은 수백 바이트라 재지 않아도 될 만큼 짧다.

**전체 확인**
- `cargo fmt --all`: 줄 바꿈만 고쳤다.
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과(경고 0)
- `cargo test --workspace`(Docker 29.0.1): 모두 통과, 실패 0
  - app 110, config 45, core 35(+측정용 1 무시), 드라이버 단위 17, 드라이버 목록 1
  - 드라이버 통합 테스트: 취소 6, 연결 5, 쿼리 9, 스트리밍 4(+1 무시), TLS 16, 타입 2

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계는 `SqlDialect`를 `Driver::dialect`의 반환 타입으로 쓴다.
- 5단계 `run_guard`는 `find_risks`, `is_read_only_sql`, `lifts_read_only`를 그대로 쓴다.
  - `fake sleep`과 `fake rows N`은 `is_read_only_sql`에서 쓰기로 나온다. 그래서 구현계획서 5단계대로 일부 기존 테스트의 SQL을 `select fake …`로 바꿔야 한다.
- 대상 이름은 쓴 그대로라 따옴표가 남는다(`public."Orders"`). 확인 창 문구에도 그대로 보인다.
