# Task #21 5단계 보고서: 배열, 범위, 복합 타입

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

- **core** `value/nested.rs`
  - 타입
    - `Array { dims, elements }`: `ArrayDim { lower, len }`. 차원 길이의 곱이 원소 수와 같아야 만든다.
    - `Range::{Empty, Bounded { lower, upper }}`, `RangeBound::{Unbounded, Inclusive, Exclusive}`
    - `Value::{Array, Range, Multirange, Composite}`, `ColumnKind::{Array, Range, Multirange, Composite}`
  - 표시는 PostgreSQL `array_out`·`range_out`·`multirange_out`·`record_out`과 같은 꼴이다.
    - 따옴표: 배열은 `\` 이스케이프와 `NULL` 글자를 감싼다. 복합과 범위는 `"`·`\`를 두 번 쓴다.
    - 하한이 1이 아닌 배열은 `[하한:상한]=` 앞붙이를 쓴다.
  - 글자 수 제한 쓰기(`Bounded`): `max_chars`를 넘으면 `fmt::Error`로 멈추고 `…`를 붙인다. 원소 하나는 `max_chars + 1`글자까지만 만든다. 그래서 원소가 아주 많거나 긴 배열도 보이는 만큼만 문자열로 바꾼다.
  - `Value::write_output_text`: 원소용 출력 함수 글자다. 불린은 `t`/`f`이고, `timestamptz`는 PC 시간대를 따른다.
- **PostgreSQL 드라이버** `decode/nested.rs`
  - `array`·`range`·`multirange`·`composite`·`record` 해석
  - 차원 수는 0~6이어야 한다. 원소 수 × 4바이트(길이 칸)가 남은 바이트보다 크면 할당하기 전에 `Malformed`다. 남는 바이트가 있어도 `Malformed`다.
  - `record`: 필드 OID를 `Type::from_oid`로 찾는다. 모르는 타입이나 money가 있으면 셀이 `(record)`다.
- **`decode.rs`**
  - `Decoder::{Array, Range, Multirange, Composite, Record}`
  - `decoder_for`: 안의 디코더가 `Unsupported`면 바깥도 타입 이름이다(`(_macaddr)`). `Type::RECORD`는 `Record`다.
- **app** `result_panel.rs`: 새 종류의 너비 200, 숫자 정렬 아님

## 2. 계획과 달라진 점

- **통합 비교에서 서버 글자의 제어 문자를 공백으로 바꿔 비교한다.** 화면 표시는 줄바꿈 같은 제어 문자를 공백 하나로 바꾼다(지금 규칙). 원소 안 줄바꿈(`E'line\nbreak'`)을 비교하려고 서버 글자에도 같은 규칙을 적용했다. 따옴표로 감싸는지는 그대로 비교된다.
- **지금 테스트의 기대값을 바꿨다.** `values_without_text_equality_decode_as_expected`의 `_int4` 열은 이제 `Array`다(의도한 변경).
- **통합 테스트는 구현 뒤에 처음 돌렸다.** 단위 테스트는 구현 전에 실패를 봤다(3절). 통합 테스트가 실제로 잡는지는 변이 확인으로 봤다.
- 구현계획서의 `nested_values_quote_like_postgres` 하나를 core에서 세 테스트로 나눴다(배열, 복합·범위, 중첩·시간대).
- **원소 글자를 다 만들지 못하면(보일 글자 수보다 길면) 따옴표를 연다.** 긴 문자열은 대개 공백이 있어 서버도 감싼다. 어차피 그 뒤는 잘려 보이지 않는다.

## 3. 테스트와 확인 결과

**새 테스트**
- core(`value/nested.rs`)
  - `arrays_quote_like_postgres`: NULL, 2차원, 특수 문자 다섯 가지, 하한 0, 빈 배열, 불린 `t`/`f`, 줄바꿈
  - `composites_and_ranges_quote_like_postgres`: 복합 NULL 필드와 `""`, 범위 `[1,5)`·`empty`·`(,5]`, 다중 범위와 빈 다중 범위
  - `nested_values_follow_the_zone_and_each_other`: 배열 안 `timestamptz`가 +05:30, 배열 안 복합, 복합 안 배열, 배열 안 bytea
  - `huge_array_display_stops_early`: 원소 100만 개 배열 → 201글자, `…`로 끝나고 10 ms 안
  - `long_element_is_cut_inside_the_quote`, `array_new_checks_shape`
- 드라이버 단위(`decode/nested.rs`)
  - `array_bytes_are_read`: NULL 원소, 2차원 하한 0, 빈 배열
  - `malformed_array_is_an_error_without_huge_allocation`: 길이 `i32::MAX`, 음수 길이, 7차원, 남는 바이트
  - `range_bytes_are_read`, `multirange_bytes_are_read`, `composite_bytes_are_read`(필드 수가 다르면 `Malformed`)
  - `record_reads_builtin_fields_by_oid`: 모르는 OID와 money → `(record)`
  - `unsupported_element_makes_container_unsupported`: `_macaddr`, 소수 자리를 모르는 `_money`
- 드라이버 통합
  - `SAME_AS_TEXT`
    - 배열 15건: 특수 문자·줄바꿈, `timestamptz`·bytea·jsonb·interval·inet·범위·복합·enum 원소
    - 범위 5건, 다중 범위 2건
    - 복합 6건: 이름 있는 타입, 테이블 행 타입, `record`, 배열·범위·`timestamptz`가 든 `record`
  - `record_with_unknown_field_shows_type_name`, `money_inside_array_uses_server_scale`
  - 스트리밍 `expected_row`의 배열 열이 `Array([1:2], [g, g + 1])`
  - `measure_large_array`(측정용, 무시)

**RED 확인**
- core: `unresolved imports nested::Array …`, `no variant … Array/Composite/Multirange/Range found for enum Value`(컴파일 에러)
- 드라이버 단위: 7개 모두 실패(`assertion failed`, 해석하지 않아 `Other`가 나옴)

**변이 확인**: `decoder_for`에서 `Type::RECORD`와 `Kind::Array`를 끄고 `--no-fail-fast`로 돌렸다.

```
test hundred_thousand_rows_arrive_in_chunks ... FAILED
test values_without_text_equality_decode_as_expected ... FAILED
test money_inside_array_uses_server_scale ... FAILED
test values_display_like_postgres_text ... FAILED
```

**받는 시간**(release, 5회)

| 측정 | 5회 | 중앙값 | 기준 |
|---|---|---|---|
| 10만 행(`measure_receive_time`) | 399.9, 416.3, 420.1, 404.1, 422.9 ms | 416.3 ms | 2단계 426.6 ms. 늘지 않았다(멈춤 기준 +20%) |
| 원소 100만 개 배열 하나(`measure_large_array`) | 164.1, 166.6, 157.9, 163.5, 168.1 ms | 164.1 ms | – |

**결과 메모리 어림**(계산값)
- 원소 100만 개 int4 배열: 원소 `Value` 24 B × 1,000,000 = 24 MB. 받은 바이트는 약 8 MB(원소마다 길이 4 B + 값 4 B)다. 수행계획서 3.1절대로 자르지 않는다.
- 측정 쿼리의 `ARRAY[g, g + 1]` 열은 행마다 약 96 B를 힙에 둔다. 배열 머리 32 B, 차원 16 B, 원소 48 B이고 할당자 머리는 뺐다. 전에는 `"(_int4)"` 문자열 7 B였다. 10만 행이면 결과 저장소가 약 9 MB 는다. 대기 메모리 목표(결과가 없는 상태)와는 관계가 없다.

**전체 확인**

```
cargo fmt --all --check                                                    → 통과
cargo clippy --workspace --all-targets -- -D warnings                      → 통과
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → 통과
cargo test --workspace --no-fail-fast                                      → 모두 통과, 실패 0
  app 141(+1 무시), config 52, core 50(+1 무시), 드라이버 단위 32, 드라이버 목록 1
  드라이버 통합: 취소 6, 연결 6, 쿼리 12, 읽기 전용 4, 스트리밍 4(+2 무시), TLS 16, 타입 6
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 6단계 스크롤 측정에서 측정 쿼리의 interval·배열·`timestamptz` 열이 이제 실제 값으로 그려진다. #17 기준과 비교할 때 이 점을 함께 적는다.
- 아키텍처 문서에 적을 것: 원소의 불린 `t`/`f`, inet 출력 함수, 제어 문자 규칙, 익명 `record`의 한계, 큰 배열의 메모리
