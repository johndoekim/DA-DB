# Task #22 1단계 보고서: core 문장 나누기와 고르기

| 항목 | 값 |
|---|---|
| 이슈 | #22 |
| 브랜치 | `task/22-run-result-policy` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_22.md](../plans/task_22.md) |
| 구현계획서 | [task_22_impl.md](../plans/task_22_impl.md) |
| 작성일 | 2026-11-25 |
| 승인 | 2026-11-25 (G3, "진행해줘") |

## 1. 한 일

core `sql_check`만 바꿨다. 화면과 드라이버는 그대로다.

- **`split_statements(sql, dialect) -> Vec<Range<usize>>`**: 문장마다 첫 토큰 시작부터 마지막 토큰 끝까지의 바이트 범위(`;` 제외). `Risk.statement`와 같은 범위다.
- **`statements_to_run(sql, selection, dialect) -> Vec<Range<usize>>`**
  - 선택이 있으면 선택한 글자만 나누고 `sql` 기준으로 민다.
  - 선택이 없으면 커서(`selection.start`)의 문장 하나를 고른다. 문장 영역(첫 토큰부터 끝 `;`까지) 안이면 그 문장이고, 두 영역에 걸치면 앞 문장이다. 문장 사이나 마지막 문장 뒤면 바로 앞 문장, 첫 문장 앞이면 첫 문장이다.
  - 선택이 `sql` 밖이거나 글자 경계가 아니면 빈 목록이다.
- **`ClientCopy::{FromStdin, ToStdout}`, `client_copy(sql, dialect)`**: 첫 단어가 `COPY`인 문장에서 괄호 밖의 `FROM STDIN`·`TO STDOUT`을 찾는다.
- **`BEGIN ATOMIC … END` 본문**: 내부 나누기(`statement_ranges`)가 `BEGIN` 바로 다음의 `ATOMIC`에서 본문 깊이를 올리고, 본문 안의 `CASE … END`를 세어 본문의 `END`와 구분한다. 본문 안의 `;`에서는 나누지 않는다. 판별 함수(`find_risks`, `is_read_only_sql`, `lifts_read_only`)도 같은 나누기를 쓰므로 함께 바뀌었다.
- 모듈 문서 주석에 나누기 규칙(빈 줄은 구분이 아님, `BEGIN ATOMIC`)을 적었다. `lib.rs`에서 새 이름을 내보낸다.

## 2. 계획과 달라진 점

- **구현계획서 문서 주석 문구 하나**: 계획은 커서가 "여러 영역에 걸치면"이라 했지만, 한 위치가 걸칠 수 있는 영역은 앞 문장의 `;` 끝과 다음 문장 시작이 붙은 경우(`SELECT 1;SELECT 2`) 둘뿐이라 "두 영역"으로 썼다. 동작은 같다.
- 그 밖은 없음

## 3. 테스트와 확인 결과

**새 테스트**(`crates/core/src/sql_check/tests.rs`): `split_keeps_quoted_semicolons`, `split_skips_empty_and_comment_only`, `begin_atomic_body_is_one_statement`, `transaction_begin_still_splits`, `atomic_body_update_is_not_a_separate_risk`, `statement_at_cursor_boundaries`, `selection_runs_each_statement_inside`, `selection_cutting_a_string_is_one_statement`, `selection_out_of_range_is_empty`, `client_copy_finds_stdio`

**RED 확인**: 테스트를 먼저 쓰고 돌렸다. 새 이름이 없어 컴파일 에러로 실패했다.

```
error[E0432]: unresolved imports `super::ClientCopy`, `super::client_copy`, `super::split_statements`, `super::statements_to_run`
error: could not compile `dadb-core` (lib test) due to 1 previous error
```

**변이 확인**: `BEGIN ATOMIC`을 세지 않게(`atomic += 1`을 뺌) 바꾸고 돌렸다. 되돌린 뒤 둘 다 통과한다.

```
test sql_check::tests::begin_atomic_body_is_one_statement ... FAILED
test sql_check::tests::atomic_body_update_is_not_a_separate_risk ... FAILED
test result: FAILED. 0 passed; 2 failed; 0 ignored; 0 measured; 59 filtered out; finished in 0.01s
```

`atomic_body_update_is_not_a_separate_risk`가 보이듯, 지금까지는 `BEGIN ATOMIC SELECT 1; UPDATE t SET a = 1; END`의 본문 둘째 문장을 따로 잘라 WHERE 없는 UPDATE로 잡았다(거짓 경보). 이제 잡지 않는다.

**판별 시간**(`one_megabyte_is_linear`, release, `--ignored`): 나누기에 단어 검사가 늘었지만 차이가 없다.

```
변경 전: 1048580 바이트 판별에 13.5207ms
변경 후: 1048580 바이트 판별에 13.3542ms
```

**전체 확인**

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings  → 통과
cargo test --workspace                                 → 모두 통과, 실패 0
  app 141(+1 무시), config 52, core 60(+1 무시), 드라이버 단위 33, 드라이버 목록 1
  드라이버 통합: 취소 6, 연결 7, 쿼리 12, 읽기 전용 4, 스트리밍 4(+2 무시), TLS 16, 타입 7
```

app을 고치지 않아 `frame-probe` clippy는 돌리지 않았다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계는 `statements_to_run`으로 보낼 문장을 고르고, 실행 전 판별을 그 문장마다 부른다.
- 4단계 드라이버는 `client_copy`로 COPY를 막는다.
- 판별의 문장 경계가 `BEGIN ATOMIC` 본문에서 바뀌었다. 본문 안의 위험한 문장은 이제 따로 잡지 않는다(함수를 만들 뿐 실행하지 않으므로). 7단계에서 아키텍처 "안전 장치" 절에 적는다.
