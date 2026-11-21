# Task #7 1단계 보고서: core 결과 타입

| 항목 | 값 |
|---|---|
| 이슈 | #7 |
| 브랜치 | `task/7-datatable-scroll` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_7.md](../plans/task_7.md) |
| 구현계획서 | [task_7_impl.md](../plans/task_7_impl.md) |
| 작성일 | 2026-11-21 |
| 승인 | 작업지시자 지시 "쭉 진행"(2026-11-21)으로 G3에서 멈추지 않음 |

## 1. 한 일

- **`crates/core/src/value.rs`** (새 파일)
  - `Value`: 수행계획서 3.2절의 14개 변형
  - 날짜·시간 newtype 넷: `Date(i32)`, `Time(i64)`, `Timestamp(i64)`, `TimestampTz(i64)`. 생성자, 접근자, PostgreSQL 출력 형식의 `Display`가 있다.
  - `Value::display_text(max_chars)`: 셀 표시 문자열
  - 일 수와 연월일 사이의 변환은 Howard Hinnant의 `days_from_civil`/`civil_from_days` 알고리즘을 따랐다. 외부 크레이트는 쓰지 않았다.
- **`crates/core/src/result.rs`** (새 파일)
  - `ColumnInfo`, `ResultChunk`(행 우선으로 펼친 `Vec<Value>`), `ResultRows`(묶음 시작 행 번호를 이진 탐색해 셀을 찾음)
  - `ResultError`(`thiserror`): `ZeroWidth`, `RaggedChunk`, `WidthMismatch`
- **`crates/core/src/lib.rs`**: 두 모듈을 비공개로 두고 타입만 크레이트 루트에서 다시 내보낸다.
- **의존성**: 워크스페이스 `[workspace.dependencies]`에 `thiserror = "2"`를 넣고 `dadb-core`가 받는다. 2.0.21이 이미 잠금 파일에 있어 `Cargo.lock`에는 `dadb-core`의 의존성 세 줄만 늘었다. 새로 받는 크레이트는 없다.
- **[아키텍처](../tech/architecture.md)**: "`Value`에는 최소한 ..." 한 문단을 "결과 타입" 절로 바꿨다. 변형 표, 날짜·시간 표현과 표시 형식 표, 표시 문자열 규칙, `ColumnInfo`·`ResultChunk`·`ResultRows`를 설명한다.

## 2. 계획과 달라진 점

- **타임스탬프의 기원전 표시를 시각 뒤에 붙였다.** 계획은 날짜의 기원전 표시(`0044-03-15 BC`)만 정했다. 타임스탬프는 PostgreSQL처럼 시각 뒤에 붙는다(`0044-03-15 12:00:00 BC`). 이 경우는 테스트하지 않았다.
- **`ColumnInfo::new`에는 `#[must_use]`를 달지 않았다.** `must_use_candidate`가 제네릭 인자(`impl Into<Box<str>>`)를 받는 이 함수는 짚지 않았다.

## 3. 테스트와 확인 결과

### 3.1 TDD

테스트를 먼저 쓰고 타입이 없어 컴파일이 실패하는 것을 확인했다.

```
$ cargo test -p dadb-core      (구현 전)
error[E0432]: unresolved imports `super::Date`, `super::Time`, `super::Timestamp`, `super::TimestampTz`, `super::Value`
error[E0432]: unresolved imports `super::ColumnInfo`, `super::ResultChunk`, `super::ResultError`, `super::ResultRows`
```

구현 뒤 18개 모두 통과했다.

| 테스트 | 확인하는 것 |
|---|---|
| `value_fits_in_24_bytes` | `size_of::<Value>() <= 24` |
| `date_displays_iso_and_round_trips_days` | `2026-11-21`, epoch `1970-01-01`, 1969-12-31은 -1일, 윤일 |
| `date_rejects_impossible_days` | 2023-02-29, 13월, 4월 31일은 `None` |
| `date_before_year_one_displays_bc` | 0년 → `0001-01-01 BC`, -43년 → `0044-03-15 BC` |
| `time_trims_trailing_fraction_zeros` | `00:00:00`, `13:45:30.12`, `23:59:59.999999`, `24:00:00`, 범위 밖 `None` |
| `timestamp_displays_date_and_time` | `2026-11-21 02:02:53.123456`, epoch 이전 `1969-12-31 23:59:59.5` |
| `timestamptz_displays_utc_offset` | 끝에 `+00` |
| `scalars_display_like_postgres_clients` | `NULL`, `true`, `-42`, `1.5`, `NaN`, `Infinity`, `-Infinity`, UUID, `\x01ab` |
| `text_control_characters_become_spaces` | `"a\nb\tc\r\nd"` → `"a b c  d"` |
| `long_text_is_cut_by_characters_not_bytes` | 한글 300자 → 200자 + `…`(201글자) |
| `long_bytes_are_cut` | 바이트 200개, 10글자 → `\x01020304…` |
| `decimal_json_other_display_their_text` | 소수, JSON, 기타는 문자열 그대로 |
| `chunk_rejects_zero_width` | 열 0개 → `ZeroWidth` |
| `chunk_rejects_ragged_values` | 3열에 값 4개 → `RaggedChunk { width: 3, len: 4 }` |
| `chunk_splits_rows_by_width` | 2열 값 4개 → 2행, 범위 밖 `None` |
| `rows_find_cells_across_chunks_of_different_sizes` | 3행 묶음 + 2행 묶음에서 셀 찾기, 범위 밖 `None` |
| `rows_reject_chunk_with_other_width` | 열 수가 다르면 `WidthMismatch`, 행 수 그대로 |
| `rows_accept_empty_chunk` | 0행 묶음은 성공, 행 수 그대로 |

### 3.2 pedantic 후보 lint 판단 (#6에서 넘어온 일)

`#[must_use]`를 잠시 모두 빼고 `cargo clippy -p dadb-core --all-targets`로 센 뒤 원래대로 되돌렸다.

| lint | 걸린 수 | 처리 | 이유 |
|---|---|---|---|
| `must_use_candidate` | 17 | 켜 둔다. `#[must_use]`를 단다 | core 공개 API의 생성자와 접근자는 결과를 버리면 의미가 없다. 표시가 문서 역할을 하고 비용이 없다 |
| `missing_errors_doc` | 2 (`ResultChunk::new`, `ResultRows::push_chunk`) | 켜 둔다. `# Errors` 절을 쓴다 | 드라이버를 쓰는 사람이 어떤 경우에 실패하는지 알아야 한다 |
| `missing_panics_doc` | 0 | 켜 둔다 | 공개 함수에 패닉 경로가 없다. 생기면 문서로 알리게 한다 |

세 lint 모두 끄지 않는다. [Rust 코딩 지침](../manual/rust_style.md) 8절과 워크스페이스 `Cargo.toml` 주석은 4단계에서 고친다.

그 밖에 걸린 lint와 처리
- `manual_is_multiple_of`: `values.len() % width != 0`을 `!values.len().is_multiple_of(width)`로 바꿨다.
- `doc_markdown`: 문서 주석의 `NaN`에 백틱을 달았다.
- `needless_pass_by_value`: 테스트 도우미 `shown`이 `&Value`를 받게 바꿨다.
- `civil_from_days`의 `i64` → `u32` 변환: 알고리즘이 월 1~12, 일 1~31을 보장한다. 그래서 `#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = ...)]`로 막았다.

### 3.3 공통 확인

```
$ cargo fmt --all --check
(변경 없음)

$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.85s

$ cargo test --workspace
dadb_app: 7 passed / dadb_core: 18 passed / dadb_driver_postgres: 0 / doctest: 0
```

C1은 템플릿 자리표시자 5건뿐이다(#5, #6과 같은 기준으로 판정에서 뺀다). C2~C4는 출력이 없다.

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 2단계의 `fake_chunk`는 열 수를 고정해 `ResultChunk::new`를 부르므로 실패할 수 없다. 이 불변식은 `expect("이유")`로 처리한다.
- 4단계에서 rust_style.md 8절에 위 결정 표를 반영한다.
