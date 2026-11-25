# Task #21 1단계 보고서: 에러와 메시지

| 항목 | 값 |
|---|---|
| 이슈 | #21 |
| 브랜치 | `task/21-pg-values-messages` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_21.md](../plans/task_21.md) |
| 구현계획서 | [task_21_impl.md](../plans/task_21_impl.md) |
| 작성일 | 2026-11-25 |
| 승인 | 작업지시자의 "승인받지 말고 pr 전까지 쭉 진행" 지시(2026-11-25)로 멈추지 않고 진행 |

## 1. 한 일

- **core** `error.rs`
  - `QueryError::ParametersUnsupported { count }`("매개변수가 든 SQL은 실행할 수 없습니다")
  - `QueryError::Decode { column, source }`("열 "{column}"의 값을 해석하지 못했습니다")
  - `ConnectError::Auth(AuthFailure)`("인증하지 못했습니다"), `AuthFailure::{UnsupportedMethod { supported }, Other(BoxError)}`. `lib.rs`에서 내보낸다.
- **PostgreSQL 드라이버**
  - `error.rs`
    - `is_connection_failure(severity, code)`: FATAL·PANIC이면 연결 끊김. 다른 severity면 아니다. severity가 없으면(9.6 미만 서버) 예전 SQLSTATE 목록
    - `auth_failure_kind(kind_text, cause_text)`: 표시 문구 `authentication error`와 원인 문구로 판별한다. `connect_failure`에서 rustls 검사 바로 다음에 본다. 지원하는 방식은 `["password", "md5", "scram-sha-256"]`
  - `connection.rs`
    - prepare 직후 매개변수가 있으면 `ParametersUnsupported`로 돌려주고 `query_raw`를 부르지 않는다.
    - 값 해석 실패는 `Decode`에 열 이름을 담는다(에러 경로에서만 이름을 복제한다).
- **app**
  - `query_error_text`: 새 두 갈래 문구. `Unexpected`는 `드라이버가 처리하지 못한 SQL입니다(예: COPY)`
  - `connect_error_text`: `Auth` 두 갈래 문구
  - `line_col`: 위치가 글자 수 + 1이면 입력 끝을 돌려준다(#9 M-1).
  - 가짜 드라이버: `fake error end`(위치 15인 42601)

## 2. 계획과 달라진 점

- **값 해석 실패 통합 테스트를 바꿨다.** 계획의 `SQL_ASCII` DB 방법은 쓸 수 없었다.
  - 서버는 `client_encoding`이 UTF8이면 보내기 전에 바이트를 검사해 22021(`invalid byte sequence for encoding "UTF8": 0xff`)을 낸다. `SQL_ASCII` DB도 같다.
  - 그래서 실제로 해석에 실패하는 다른 값을 썼다: `'294276-12-31 23:59:59'::timestamp`. PostgreSQL의 timestamp 상한(294276년)은 1970년 기준 마이크로초(`i64`, 약 294247년까지)에 담기지 않아 `OutOfRange("timestamp")`가 난다. 테스트 이름은 `undecodable_value_names_the_column`이다.
  - 이것은 이번에 찾은 한계다. 294247~294276년 timestamp가 하나라도 있으면 결과 전체가 실패한다. 이번 범위 밖이라 최종 보고서의 남은 일에 적는다.
  - 수행계획서 범위 밖의 "UTF-8이 아닌 문자열(SQL_ASCII DB) 보여 주기"는 서버가 보내지 않으므로 할 일이 없다. 최종 보고서에 적는다.
- **dblink 테스트**: 서버 에러는 `execute`가 아니라 첫 묶음을 받을 때 온다. `first_chunk`로 확인했다.
- **지금 테스트 하나를 바꿨다.** `line_col_counts_characters_not_bytes`는 "글자 수 + 1 → `None`"을 확인했다. 이번에 일부러 바꾼 동작(M-1)이라 `Some((1, 5))`로 고치고, 글자 수 + 2가 `None`인 확인을 더했다.

## 3. 테스트와 확인 결과

**새 테스트**
- 드라이버 단위: `connection_failure_follows_severity`, `auth_failure_is_recognized`
- 드라이버 통합
  - `tests/query.rs`: `parameters_are_refused_before_running`, `undecodable_value_names_the_column`, `error_level_connection_sqlstate_keeps_connection`
  - `tests/connect.rs`: `unsupported_auth_method_is_reported`(GSSAPI 요청, 모르는 SASL 방식)
- app: `query_error_texts`(새 갈래), `line_col_accepts_end_of_input`, `connect_error_texts`(Auth), `error_at_end_moves_cursor_to_end`

**RED 확인**: 테스트를 먼저 쓰고 돌렸다. 없는 갈래와 함수 때문에 컴파일 에러로 실패했다(`unresolved imports super::AuthKind, super::auth_failure_kind`, `no variant named Decode`, `no variant named ParametersUnsupported`, `no variant … Auth`).

**변이 확인**: 구현을 일부러 빼고 `cargo test -p dadb-driver-postgres --test query`를 돌렸다.

```
# severity를 무시(예전 목록)하고 매개변수 검사를 뺐을 때
test parameters_are_refused_before_running ... FAILED
test error_level_connection_sqlstate_keeps_connection ... FAILED
test result: FAILED. 10 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 13.48s
```

되돌린 뒤 전체 확인:

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings                      → 통과
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → 통과
cargo test --workspace                                                     → 모두 통과, 실패 0
  app 138, config 52, core 35(+1 무시), 드라이버 단위 19, 드라이버 목록 1
  드라이버 통합: 취소 6, 연결 6, 쿼리 12, 읽기 전용 4, 스트리밍 4(+1 무시), TLS 16, 타입 2
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2·4·5단계의 디코더 에러는 모두 `QueryError::Decode`로 열 이름과 함께 화면에 간다.
- 4단계 money 소수 자리 질의는 매개변수 검사 뒤에 둔다(구현계획서 순서 그대로).
