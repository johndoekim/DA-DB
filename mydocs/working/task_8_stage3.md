# Task #8 3단계 보고서: 바이너리 값 변환

| 항목 | 값 |
|---|---|
| 이슈 | #8 |
| 브랜치 | `task/8-pg-driver-cancel` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_8.md](../plans/task_8.md) |
| 구현계획서 | [task_8_impl.md](../plans/task_8_impl.md) |
| 작성일 | 2026-11-21 |
| 승인 | 작업지시자 지시 "쭉 진행"(2026-11-21, PR 생성까지)으로 G3에서 멈추지 않음 |

## 1. 한 일

- **`crates/drivers/postgres/src/decode.rs`**
  - `Decoder`에 `Bool`, `Int2`, `Oid`, `Float4`, `Float8`, `Numeric`, `Json`, `Jsonb`, `Bytea`, `Uuid`, `Date`, `Time`, `Timestamp`, `TimestampTz`를 더했다(모두 19개).
  - `DecodeError`에 `UnknownJsonbVersion`, `BadNumeric`, `OutOfRange`를 더했다.
  - `decoder_for`: 구현계획서 3단계 표대로 고른다. enum은 `Text`, 도메인은 바탕 타입, 이름이 `citext`인 타입은 `Text`, 나머지는 `Unsupported("(타입이름)")`.
  - `numeric_text`: 10000진수 자리 배열을 PostgreSQL 출력과 같은 십진 문자열로 바꾼다. 소수점 아래는 정확히 `dscale`자리다. 부호 칸이 알 수 없는 값이거나, 자리가 0~9999 밖이거나, 길이가 맞지 않으면 `BadNumeric`.
  - `widen_f32`: `f32`를 지수 표기(`{:e}`, 가장 짧은 십진 표기)로 32바이트 스택 버퍼에 써서 `f64`로 다시 읽는다. 셀마다 힙 할당을 하지 않는다.
  - 날짜·시각: 2000-01-01 기준을 1970-01-01 기준으로 바꾼다(`PG_EPOCH_DAYS = 10_957`, `PG_EPOCH_MICROS = 946_684_800_000_000`). `i32::MAX`·`i64::MAX`는 `Other("infinity")`, `MIN`은 `Other("-infinity")`. 더하기가 넘치거나 시각이 범위 밖이면 `OutOfRange`.
- **`tests/types.rs`** (새 파일)
  - `values_display_like_postgres_text`: 식 45개를 `SELECT 식, (식)::text`로 실행해 `display_text(200)`과 서버 문자열을 비교한다.
  - `values_without_text_equality_decode_as_expected`: `char(4)`, enum, 도메인, interval, 배열, timetz, inet, NULL의 값과 열 종류
- **[아키텍처](../tech/architecture.md)**: `Other`의 뜻을 "드라이버가 만든 표시 문자열"로 고쳤다. "PostgreSQL 드라이버의 타입 대응" 절(표)을 더했다.

## 2. 계획과 달라진 점

- **도메인 열의 DB 타입 이름은 `"posint"`가 아니라 `"int4"`다.** 구현계획서는 `5::posint`의 `db_type`을 `"posint"`로 기대했다. 서버는 RowDescription에서 도메인 열을 바탕 타입으로 알려 준다(PostgreSQL `printtup.c`의 `getBaseTypeAndTypmod`). 통합 테스트는 `("int4", Int)`, 값 `Int(5)`를 기대하게 썼다. `Kind::Domain` 처리는 단위 테스트(`domain_enum_and_citext_use_their_base`)로 확인한다. 도메인 처리가 쓰일 곳(배열 원소 등)이 생기면 다시 본다.
- **단위 테스트를 하나 더했다.** `time_out_of_range_is_an_error`: 구현계획서의 변환 규칙(`Time` 범위 밖은 `OutOfRange`)을 확인한다.
- **`citext`는 단위 테스트로만 확인했다.** 컨테이너에 확장이 없어 통합 테스트에서는 뺐다.
- **문서 주석의 "PostgreSQL의"를 "PostgreSQL 서버의"로 썼다** (2단계와 같은 `doc_markdown` 이유).

## 3. 테스트와 확인 결과

**RED (단위)**: 테스트를 먼저 쓰고 `cargo test -p dadb-driver-postgres --lib`

```
error[E0599]: no variant, associated function, or constant named `BadNumeric` found for enum `DecodeError` in the current scope
error[E0599]: no variant, associated function, or constant named `Bool` found for enum `Decoder` in the current scope
...
error: could not compile `dadb-driver-postgres` (lib test) due to 42 previous errors
```

**RED (통합)**: 구현 전 `cargo test -p dadb-driver-postgres --test types`

```
test values_without_text_equality_decode_as_expected ... FAILED
test values_display_like_postgres_text ... FAILED
    "true: 우리 \"(bool)\", PostgreSQL \"true\", 값 Other(\"(bool)\")",
    "(-32768)::int2: 우리 \"(int2)\", PostgreSQL \"-32768\", 값 Other(\"(int2)\")",
    "0.1::float4: 우리 \"(float4)\", PostgreSQL \"0.1\", 값 Other(\"(float4)\")",
    "'0'::numeric: 우리 \"(numeric)\", PostgreSQL \"0\", 값 Other(\"(numeric)\")",
    ...
```

**GREEN**: `cargo test --workspace`

```
     Running unittests src\lib.rs (target\debug\deps\dadb_driver_postgres-...)
test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running tests\cancel.rs
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 10.32s
     Running tests\connect.rs
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 6.82s
     Running tests\query.rs
test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 11.58s
     Running tests\types.rs
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 5.15s
```

app 22개, core 26개도 통과했다.

- `cargo fmt --all`: 적용
- `cargo clippy --workspace --all-targets -- -D warnings`: 경고 없음(`doc_markdown` 3곳을 고친 뒤)
- C1: 템플릿 자리표시자 5건만(판정에서 뺌). C2, C3, C4: 출력 없음

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 4단계의 10만 행 쿼리 20열은 모두 이 단계에서 해석하는 타입이거나 `Other`(interval, `_int4`)다.
- `float4` 열 하나가 셀마다 스택 버퍼 포맷과 파싱을 한다. 4단계 수신 시간 측정에 이 비용이 들어간다.
