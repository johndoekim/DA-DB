# Task #23 1단계 보고서: core 정렬 비교와 글자 만들기

| 항목 | 값 |
|---|---|
| 이슈 | #23 |
| 브랜치 | `task/23-result-table-features` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_23.md](../plans/task_23.md) |
| 구현계획서 | [task_23_impl.md](../plans/task_23_impl.md) |
| 작성일 | 2026-11-26 |
| 승인 | 2026-11-26 (G3, "진행해줘") |

## 1. 한 일

core만 바꿨다. 화면과 드라이버는 그대로다(셀 표시 글자만 바뀐다).

- **정렬 비교**(새 파일 `value/order.rs`): `compare_values(a, b) -> Ordering`. 오름차순 기준이고 NULL이 가장 크다. 변형이 다르면 변형 순위로 가르고, 같은 변형끼리는 아래 표대로 비교한다.
- **정렬 순서**(`result.rs`): `SortDirection { Ascending, Descending }`, `ResultRows::sorted_order(col, direction) -> Vec<u32>`.
  - 열의 값 참조를 한 번 모은 뒤 안정 정렬한다. 비교할 때마다 셀을 찾는 이진 탐색을 하지 않는다.
  - 내림차순은 비교를 뒤집는다. 그래서 NULL은 오름차순에서 맨 뒤, 내림차순에서 맨 앞이고, 같은 값은 두 방향 모두 받은 순서를 지킨다.
  - 배열·범위·복합 값이 있는 열만 행마다 출력 글자를 한 번 만들어 두고 비교한다. 그런 값이 없는 열(대부분)은 만들지 않는다.
  - `col`이 범위 밖이면 받은 순서를 돌려준다.
- **묶음 나눠 갖기**: `ResultRows`가 묶음을 `Vec<Arc<ResultChunk>>`로 든다. `clone`이 값을 복사하지 않는다. 공개 함수 시그니처는 그대로다.
- **자르지 않은 글자**(`value.rs`): `Value::write_plain(&self, out: &mut String, zone)`. `display_text`와 같은 모양이지만 자르지 않고 제어 문자도 그대로 둔다. NULL은 아무것도 쓰지 않는다.
- **칸 쓰기**(새 파일 `export.rs`): `TextTable { Tsv, Csv }`(`separator`, `line_end`), `write_field`, `write_name`, `CSV_BOM`.
  - 칸에 나누는 글자(탭 또는 쉼표), `"`, `\n`, `\r`가 있을 때만 `"`로 감싸고 안의 `"`는 `""`로 쓴다.
  - 감쌀 때만 그 칸을 한 번 옮겨 쓴다. 감싸지 않는 칸은 할당이 늘지 않는다.
- **셀 표시**(`display_str`, 수행계획서 3.9절)
  - 글자 수를 글자 묶음(grapheme cluster)으로 센다. 결합 문자와 NFD 한글을 중간에서 자르지 않는다. 묶음은 앞에서부터만 읽는다.
  - U+2028·U+2029는 다른 제어 문자처럼 공백 하나로 바꾼다.
  - 방향 제어 문자(U+202A–U+202E, U+2066–U+2069)는 그리지 않고 글자 수에도 넣지 않는다.
  - 배열·범위·복합 값의 표시(`nested.rs`의 `Bounded`)도 같은 글자 규칙(`display_char`)을 쓴다.
- **의존성**: 워크스페이스에 `unicode-segmentation = "1.13"`을 두고 core만 쓴다. `Cargo.lock`은 기존 `1.13.3`을 그대로 쓰고, 바뀐 것은 `dadb-core`의 의존성 목록 한 줄이다.

**변형별 정렬 순서**(수행계획서 3.2절이 구현계획서에 남긴 표)

| 변형 | 순서 | PostgreSQL과 |
|---|---|---|
| `Bool` | `false` < `true` | 같다 |
| `Int` | 값 | 같다 |
| `Float` | 값. `NaN`이 가장 크고 `NaN`끼리 같다. `-0` = `0` | 같다 |
| `Decimal` | 수로 비교(앞 0·끝 0 무시). `-Infinity` < 수 < `Infinity` < `NaN` < 읽지 못하는 글자 | 같다(읽지 못하는 글자는 서버가 보내지 않는다) |
| `Text`, `Json`, `Other` | 코드 포인트 순서 | **다르다**: DB 정렬 규칙(collation)을 따르지 않는다. `json`은 서버가 정렬하지 못하는 타입이다 |
| `Bytes`, `Uuid` | 바이트 순서 | 같다 |
| `Date`, `Time`, `Timestamp` | 시간 순서 | 같다. 단 `infinity`·`-infinity`는 `Other`로 와서 모든 날짜 뒤에 온다(`-infinity`는 PostgreSQL에서 맨 앞) |
| `TimestampTz` | 시점 | 같다 |
| `TimeTz` | UTC로 바꾼 시각, 같으면 동쪽 오프셋이 큰 쪽이 앞 | 같다 |
| `Interval` | 한 달을 30일로 친 전체 길이 | 같다 |
| `Inet` | 주소 종류(v4 < v6), 짧은 접두어만큼의 주소, 접두어 길이, 주소 전체 | 같다(`network_cmp`) |
| `Array`, `Range`, `Multirange`, `Composite` | 출력 글자 순서(`timestamptz` 원소는 UTC) | **다르다**: PostgreSQL은 원소 단위로 비교한다. 예를 들어 PostgreSQL에서는 `{1,2}`가 `{1,10}`보다 앞이지만, 여기서는 글자 순서라 `{1,10}`이 앞이다 |
| 서로 다른 변형 | 위 표의 순위, `Null`은 맨 뒤 | 한 열에 섞이는 것은 특수 값뿐이다 |

## 2. 계획과 달라진 점

- **`Inet` 순서**: 구현계획서는 "주소 종류, 주소 바이트, 접두어 길이"였다. PostgreSQL의 `network_cmp`(주소 종류, 두 접두어 가운데 짧은 쪽만큼의 주소, 접두어 길이, 주소 전체)를 그대로 따랐다. 수행계획서 3.2절의 "PostgreSQL 순서에 맞추기 쉬운 것은 맞춘다"에 해당하고 어렵지 않았다. `10.0.0.0/8`이 `10.0.0.1/32`보다 앞에 오는 것이 계획 문구대로였다면 반대다.
- **`line_ends` 테스트를 빼다**: 상수 값을 그대로 확인하는 테스트라 뺐다. 나누는 글자는 `fields_append_to_existing_text`가 쓰고, CSV 줄 끝(CRLF)은 5단계의 파일 내용 테스트가 확인한다.
- **배열 등의 표시**: 방향 제어 문자 빼기와 U+2028·U+2029 바꾸기를 배열·범위·복합 값의 표시에도 넣었다. 수행계획서 3.9절은 `display_text`를 고친다고 했고, 이 값들도 `display_text`로 그려진다. 글자 묶음 경계 자르기는 문자열 값(`display_str`)에만 넣었다. 배열 표시는 글자를 하나씩 흘려 쓰며 세는 구조라, 원소 끝이 결합 문자인 드문 경우에는 아직 중간에서 잘릴 수 있다.
- **계획에 없던 테스트 여섯 개**: 계획의 테스트가 지나가지 않는 코드를 확인한다. `column_out_of_range_keeps_received_order`, `inet_follows_postgres_network_order`, `container_column_sorts_by_output_text`, `write_plain_appends`, `fields_append_to_existing_text`, `display_of_containers_drops_bidi_controls`
- **`Decimal`의 `+Infinity`**: `Infinity`와 같이 읽는다. PostgreSQL은 내보내지 않지만 입력으로는 받는 표기다.

## 3. 테스트와 확인 결과

**새 테스트**
- `value/order.rs`: `nulls_sort_last_ascending_first_descending`, `numbers_compare_by_value`, `mixed_variants_sort_by_rank`(세 값의 모든 조합으로 반대칭·추이 확인), `text_sorts_by_code_point`, `equal_values_keep_received_order`, `column_out_of_range_keeps_received_order`, `interval_and_timetz_follow_postgres`, `inet_follows_postgres_network_order`, `container_column_sorts_by_output_text`
- `export.rs`: `tsv_quotes_tabs_newlines_and_quotes`, `csv_quotes_commas_and_newlines`, `fields_append_to_existing_text`
- `value.rs`: `write_plain_keeps_whole_long_text`(1,048,576자), `write_plain_appends`, `display_keeps_combining_marks_with_base`, `display_keeps_nfd_hangul_whole`, `display_replaces_line_separators`, `display_drops_bidi_controls`, `display_of_containers_drops_bidi_controls`
- `result.rs`: `clone_shares_chunks`

**RED 확인**: 테스트를 먼저 쓰고 돌렸다. 새 이름이 없어 컴파일 에러로 실패했다.

```
error[E0432]: unresolved import `crate::result::SortDirection`
error[E0432]: unresolved import `super::compare_values`
error[E0432]: unresolved imports `super::TextTable`, `super::write_field`, `super::write_name`
error[E0599]: no method named `sorted_order` found for struct `ResultRows` in the current scope (8곳)
error[E0599]: no method named `write_plain` found for enum `Value` in the current scope
error: could not compile `dadb-core` (lib test) due to 14 previous errors
```

새 이름을 만든 뒤, 표시를 고치기 전에 다시 돌렸다. 표시 테스트 다섯 개가 값이 달라 실패했다.

```
test value::tests::display_of_containers_drops_bidi_controls ... FAILED
test value::tests::display_replaces_line_separators ... FAILED
test value::tests::display_drops_bidi_controls ... FAILED
test value::tests::display_keeps_combining_marks_with_base ... FAILED
test value::tests::display_keeps_nfd_hangul_whole ... FAILED
test result: FAILED. 75 passed; 5 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.02s
```

표시를 고친 뒤:

```
test result: ok. 80 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.03s
```

**변이 확인**: 코드를 하나씩 일부러 틀리게 바꾸고 돌렸다. 모두 잡혔고, 되돌린 뒤 80개가 다시 통과한다.

| 바꾼 것 | 실패한 테스트 |
|---|---|
| 내림차순을 "오름차순으로 정렬한 뒤 뒤집기"로 | `equal_values_keep_received_order`(같은 값의 받은 순서가 뒤집힌다) |
| 음수 `Decimal`의 크기 비교를 뒤집지 않음 | `numbers_compare_by_value` |
| 셀 표시를 글자 묶음 대신 `char`로 셈 | `display_keeps_combining_marks_with_base`, `display_keeps_nfd_hangul_whole` |
| 감쌀 때 안의 `"`를 두 번 쓰지 않음 | `tsv_quotes_tabs_newlines_and_quotes`, `csv_quotes_commas_and_newlines` |
| `ResultRows::clone`이 묶음을 깊이 복사 | `clone_shares_chunks` |

**전체 확인**

```
cargo fmt --all -- --check                                              → exit 0
cargo clippy --workspace --all-targets -- -D warnings                   → exit 0
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → exit 0
cargo test --workspace                                                  → exit 0
test result: ok. 188 passed; 0 failed; 1 ignored (app)
test result: ok. 80 passed; 0 failed; 1 ignored (core)
test result: ok. 52 passed (config), 33 passed, 16·15·8·7·7·6·4·1 passed (드라이버 통합 테스트, Docker)
```

**실행 파일 크기**(`cargo build --release -p dadb-app`, 같은 PC)

| 빌드 | 크기 |
|---|---|
| `main`(`2717d18`) | 43,890,176 B |
| 이 단계 | 43,904,000 B (+13,824 B) |

`unicode-segmentation`은 GPUI가 이미 링크하던 크레이트라 늘어난 것은 이번에 더한 코드(비교, 글자 만들기)다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계(정렬)는 `sorted_order`를 쓴다. 정렬할 열은 결과 열 번호로 넘긴다.
- 4·5단계(복사, CSV)는 `write_plain`, `write_field`, `write_name`, `TextTable::separator`·`line_end`, `CSV_BOM`을 쓴다. `ResultRows::clone`은 싸다.
- 셀 표시가 글자 묶음을 세므로, 6단계 스크롤 측정에서 `display_text` 비용이 바뀌었는지도 본다(측정 데이터는 ASCII라 묶음 하나가 글자 하나다).
