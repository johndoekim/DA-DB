# Task #75 1단계 보고서: PostgreSQL 값 읽기

| 항목 | 값 |
|---|---|
| 이슈 | #75 |
| 브랜치 | `task/75-exec-driver-polish` |
| 마일스톤 | P2 |
| 수행계획서 | [task_75.md](../plans/task_75.md) |
| 구현계획서 | [task_75_impl.md](../plans/task_75_impl.md) |
| 작성일 | 2026-12-14 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **21-1 범위 밖 `timestamp`**(`postgres/src/decode.rs`)
  - 2000년 기준 마이크로초를 1970년 기준 `i64`로 옮기다 넘치면(294247-01-10 04:00:54.775808부터 서버 상한 294276-12-31까지) 일 수와 하루 안 시각으로 나눠 `날짜 시각` 글을 만들고 `Value::Other`로 둔다(`Moment::Beyond`).
  - `timestamptz`는 UTC로 보이고 끝에 `+00`을 붙인다. PC 시간대 오프셋은 시각 값으로만 구한다.
  - 결과 전체가 `Decode` 에러가 되지 않는다.
- **21-3 길이 0인 배열 차원**
  - core `Array::new`: 길이 0인 차원이 있으면 차원 0개의 빈 배열로 만든다(원소가 있으면 `None`). PostgreSQL은 빈 배열을 차원 0개로 보내므로 뜻이 같다.
  - 드라이버 `array()`: 길이 0인 차원이 있으면 원소 수를 0으로 두고 안쪽 차원의 곱을 세지 않는다.
  - core `write_dims`: 안쪽 차원 길이의 곱을 `checked_mul`로 센다. 넘치면 쓸 원소가 없다.
- **21-4 중첩 깊이**(`decode/nested.rs`)
  - `Decoder::decode_in(raw, depth)`. 배열·범위·다중 범위·복합·`record`가 들어갈 때 깊이를 하나 늘리고, `MAX_NESTING`(32)을 넘으면 `DecodeError::TooDeep`("값이 너무 깊이 겹쳐 있습니다")이다.
  - 값 표시와 해제도 재귀지만, 값은 드라이버가 만든 것만 있으므로 이 한도로 함께 묶인다.
- **21-5 money 소수 자리**(`connection.rs`): `simple_query`로 물어 왕복이 1회다. 서버 글이 0~255 정수가 아니면 지금처럼 `Unexpected` 에러다.
- **21-9 새 타입**(새 파일 `decode/other.rs`)
  - `Decoder::Shown(Shown)`: `macaddr`, `macaddr8`, `bit`·`varbit`, `pg_lsn`, `point`, `line`, `lseg`, `box`, `path`, `polygon`, `circle`, `tsvector`. 이진 형식(`*_send`)을 읽어 출력 함수(`*_out`)와 같은 글을 `Value::Other`로 둔다. 열 종류는 `Other`다.
  - 실수는 core `display_float`(이제 `pub`)로 쓴다. `float8` 출력과 같다(`1e+20`).
  - 길이 칸을 믿고 미리 메모리를 잡지 않는다(`path`·`polygon` 점 수, `tsvector` 어휘 수).
  - 배열·복합 안에서도 읽는다. `tsquery` 등은 지금처럼 타입 이름(`(tsquery)`)이다.
- **테스트**
  - 단위: `decode/other.rs`의 `hardware_addresses`, `bit_strings`, `wal_position`, `geometric_shapes`, `paths_and_polygons`, `text_search_vectors`. `decode.rs`의 `timestamp_beyond_i64_epoch_shows_text`, `shown_types_decode_to_text`. `decode/nested.rs`의 `zero_length_dimension_is_empty_array`, `nesting_deeper_than_limit_is_an_error`. core `array_new_checks_shape`에 0 길이 차원 경우.
  - 통합(Docker, PostgreSQL 18): `values_display_like_postgres_text`의 서버 `::text` 비교 목록에 새 타입 23식과 범위 밖 `timestamp` 둘을 더했다. `timestamptz_beyond_i64_epoch_shows_utc_text`를 더했다.
  - 바꾼 테스트: macaddr를 "해석하지 않는 타입"의 예로 쓰던 셋(`unknown_type_shows_its_name`, `columns_report_name_type_and_kind`, `record_with_unknown_field_shows_type_name`)은 `tsquery`로 바꿨다. `undecodable_value_names_the_column`은 범위 밖 `timestamp` 대신 `ROW`를 33겹 겹친 값으로 해석 실패를 만든다.

## 2. 계획과 달라진 점

- 21-4의 배열 경우: 구현계획서는 "배열 안 `record`"를 시험하려 했지만 `record[]`는 tokio-postgres에서 의사 타입이라 해석하지 않는 타입(`(_record)`)이다. 대신 `record` 31겹·32겹 안의 `int4[]`로 배열도 한 겹으로 세는지 본다.
- `undecodable_value_names_the_column`이 쓰던 해석 실패(범위 밖 `timestamp`)가 이제 성공이라, 실제 서버 값으로 만들 수 있는 다른 실패(깊이 한도)로 바꿨다. 21-4가 서버 값에서도 동작하는지 함께 본다.

## 3. 테스트와 확인 결과

```text
$ cargo test --no-fail-fast -p dadb-driver-postgres -p dadb-core   (묶음별 "test result" 합계, Docker PostgreSQL 18)
20 suites, 569 passed, 0 failed, 7 ignored
$ cargo clippy -p dadb-core -p dadb-driver-postgres -p dadb-app --all-targets -- -D warnings
(경고 없음)
$ cargo fmt --all -- --check
(출력 없음)
```

**변이 확인**(`scratchpad/mut75_1.sh`, 바꾼 코드를 하나씩 되돌려 테스트가 잡는지 봄)

| 바꾼 곳 | 바꾼 내용 | 결과 |
|---|---|---|
| `tsvector` 가중치 | 3을 `B`로 | `text_search_vectors` |
| `tsvector` 따옴표 | `'`를 두 번 쓰지 않기 | `text_search_vectors` |
| `path` 닫힘 | 괄호를 바꿔 쓰기 | `paths_and_polygons` |
| `bit` 바이트 수 | `bits / 8 + 1` | `bit_strings` |
| `path`·`polygon` 점 수 미리 확인 | 빼기 | 살아남음 → 확인을 뺐다(아래) |
| 범위 밖 `timestamptz` | `+00`을 붙이지 않기 | `timestamp_beyond_i64_epoch_shows_text` |
| 범위 밖 기준일 | 2000년 기준을 더하지 않기 | `timestamp_beyond_i64_epoch_shows_text` |
| `tsvector` 디코더 | 목록에서 빼기 | `shown_types_decode_to_text` |
| 깊이 한도 | `>=`를 `>`로 | `nesting_deeper_than_limit_is_an_error` |
| 이름 있는 복합의 깊이 | 늘리지 않기 | 살아남음 → 테스트를 더해 잡음 |
| 드라이버 0 길이 차원 | 확인을 빼기 | 살아남음 → 테스트를 더해 잡음 |
| core 0 길이 차원 | 확인을 빼기 | `array_new_checks_shape` |
| money 소수 자리 | 읽은 값을 버리기 | `money_uses_server_scale`, `money_inside_array_uses_server_scale`(통합) |

- 점 수 미리 확인: `path`·`polygon`·`tsvector`는 점·어휘 수만큼 미리 메모리를 잡지 않고 읽는 대로 글을 늘린다. 큰 수를 보내도 바이트가 모자라는 곳에서 멈추므로 확인이 하는 일이 없었다. 확인(`ensure_room`)을 뺐다.
- 이름 있는 복합의 깊이: `nesting_deeper_than_limit_is_an_error`에 `int4`를 담은 복합 디코더 33겹을 더했다.
- 드라이버 0 길이 차원: 앞이 아니라 뒤에 0 길이 차원이 있으면(`[2^31-1 × 3, 0]`) 앞 차원의 곱이 넘친다. `zero_length_dimension_is_empty_array`에 그 경우를 더했다.
- 처음 돌릴 때 결과 줄을 자르는 바람에 money 변이는 통합 테스트 결과를 보지 못했다. 통합 테스트만 따로 돌려 잡히는 것을 봤다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- core `display_float`이 공개 함수가 되었다. 다른 드라이버가 실수를 담은 글을 만들 때도 쓴다.
