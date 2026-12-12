# Task #67 1단계 보고서: core 거르기

| 항목 | 값 |
|---|---|
| 이슈 | #67 |
| 브랜치 | `task/67-result-filter` |
| 마일스톤 | P2 |
| 수행계획서 | [task_67.md](../plans/task_67.md) |
| 구현계획서 | [task_67_impl.md](../plans/task_67_impl.md) |
| 작성일 | 2026-12-12 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/core/src/filter.rs`(새)
  - `FilterOp`: 조건 열 가지(`=`, `≠`, `포함`, `포함 안 함`, `<`, `≤`, `>`, `≥`, `NULL`, `NULL 아님`). `ALL`(화면 순서), `label`, `needs_operand`.
  - `RowFilter::new(결과 열, 조건, 넣은 값, 열 종류)`: 넣은 값을 한 번 읽어 둔다(십진수면 수, `포함`용 소문자). 값이 필요한데 비면 `FilterError::Empty`, 수 열(`Int`·`Float`·`Decimal`)을 크기로 견주는데 십진수가 아니면 `FilterError::NotNumber`. `NULL` 조건은 넣은 값을 버린다.
  - `RowFilter::matches(값, 버퍼, 시간대)`
    - NULL은 `NULL` 조건에만 맞는다(`≠`·`포함 안 함`에도 맞지 않는다).
    - `=`·`≠`·크기: 값이 수이고 넣은 값이 십진수면 수로 견준다. 정수는 십진수 글자로 바꿔 `Decimal`과 같은 규칙(`compare_decimal_text`)으로 견주어 2^53을 넘어도 근삿값이 없다. 실수는 실수로 견준다. 그 밖은 보이는 글자(`write_plain`, 복사·CSV와 같은 글자)를 코드 포인트 순서로 견준다.
    - `포함`: 값 글자와 넣은 값을 소문자로 바꿔 찾는다.
  - `FilterScratch`: 행마다 할당하지 않으려고 되쓰는 글자 버퍼 둘.
  - `row_matches(조건들, 한 행, …)`: CSV 쓰는 작업이 이어 받은 묶음의 행을 거를 때 쓴다(4단계).
  - `filter_order(받은 행, 조건들, 순서, 시간대)`: 조건을 모두 맞는 행 번호를 순서(정렬 순서, 없으면 받은 순서)대로 모은다.
- `crates/core/src/result.rs`: `ResultRows::column_values(열)`(crate 안). 한 열의 값 참조를 받은 순서로 모은다. `sorted_order`가 하던 것을 꺼내 거르기와 함께 쓴다.
- `crates/core/src/value/order.rs`: `compare_float`, `compare_decimal_text`, `is_finite_decimal`을 crate 안에 공개했다.
- `crates/core/src/value/nested.rs`(23-7): 배열·범위·복합 값 셀 글자를 자를 때, 한도에 닿은 다음 글자가 앞 글자와 한 글자 묶음(결합 문자, 한글 자모)이면 마저 쓴다(`joins_last`). 자르는 자리에서만 본다.
- `crates/core/src/lib.rs`: `FilterError`, `FilterOp`, `FilterScratch`, `RowFilter`, `filter_order`, `row_matches`를 내보낸다.

## 2. 계획과 달라진 점

- **거르기를 받은 순서로 먼저 판정한다.** 처음에는 순서(정렬 순서)를 따라 행마다 판정했다. 정렬 순서를 따라 값을 읽으면 메모리 접근이 흩어져 10만 행 `포함`이 받은 순서보다 세 배쯤 느렸다(아래 측정 2·3회차). 받은 순서로 맞는지(`Vec<bool>`)를 먼저 구하고 순서에 적용한다. 정렬과 함께 쓸 때 46 ms → 13 ms.
- **소문자 바꾸기에 ASCII 빠른 길을 넣었다.** 글자마다 `char::to_lowercase`로 바꾸면 긴 영문 값(약 90글자)에서 10만 행이 67 ms였다. ASCII 구간은 한꺼번에 바꿔 18 ms가 됐다. 결과는 글자마다 바꾼 것과 같다(`fold_matches_char_lowercase`).
- 실패를 먼저 확인하지 않았다. 테스트와 구현을 같은 차례에 쓰고 함께 돌렸다. 23-7의 결합 문자 테스트는 고치기 전 코드라면 `{abce…`를 내 실패한다(고친 줄이 그 경우만 다룬다).

## 3. 테스트와 확인 결과

```
cargo test -p dadb-core filter: 14 passed; 0 failed; 1 ignored
  (equal_compares_shown_text_exactly, contains_ignores_case, fold_matches_char_lowercase,
   null_matches_only_null_conditions, numbers_compare_as_numbers, text_compares_by_code_point,
   dates_compare_by_prefix, arrays_filter_by_shown_text, new_rejects_missing_or_wrong_operand,
   filter_order_keeps_matching_rows_in_given_order, filter_order_without_filters_returns_order,
   filter_on_missing_column_keeps_nothing, row_matches_checks_one_row, op_labels_and_operands)
cargo test -p dadb-core cut_keeps: value::nested::tests::cut_keeps_combining_marks_with_their_letter ... ok
cargo test -p dadb-core: 269 passed; 0 failed; 3 ignored
cargo fmt --all, cargo clippy --workspace --all-targets -- -D warnings: 통과
```

전체 실행(`cargo test --workspace`) 결과는 아래 3.2절에 있다.

### 3.1 10만 행 거르기 시간

`cargo test -p dadb-core --release -- --ignored filter_100k_rows_time --nocapture`. 1,000행 묶음 100개, 열 넷(정수, 이름 글자, numeric, 약 90글자 메모). 5회 중앙값과 최대값. PC는 이 세션의 원래 화면(다른 작업이 도는 중)이다.

| 조건 | 맞는 행 | 처음(행마다 셀 찾기) | 열 값 모으기 | 받은 순서로 판정 | ASCII 빠른 길(최종) |
|---|---|---|---|---|---|
| 정수 `> 500000` | 49,877 | 8.5 ms | 4.0 ms | 4.5 ms | 4.5 ms (최대 4.7) |
| 글자 `= 박도윤42` | 9 | 5.1 ms¹ | 1.1 ms | 1.7 ms | 1.6 ms (최대 1.7) |
| 글자 `포함 민준` | 12,520 | 12.7 ms | 14.1 ms | 9.5 ms | 11.0 ms (최대 12.0) |
| 긴 메모 `포함 LAZY DOG 97` | 828 | 65.4 ms | 69.4 ms | 67.1 ms | 18.3 ms (최대 31.1) |
| numeric `≥ 50000.5` | 50,099 | 5.4 ms | 7.2 ms | 3.3 ms | 6.8 ms (최대 7.1) |
| 정렬 순서 + 글자 `포함 민준` | 12,520 | 41.9 ms | 46.3 ms | 11.5 ms | 13.0 ms (최대 16.4) |

¹ 처음 회차는 넣은 값이 `김민준42`(맞는 행 0)였다. 이름 생성 규칙상 나올 수 없는 값이라 `박도윤42`로 바꿨다.

같은 PC의 10만 행 정렬(`sort_100k_rows_time`): 정수 23.6 ms, 글자 74.0 ms, numeric 117.7 ms. 거르기는 정렬보다 짧고, 긴 값이 아니면 한 프레임(16.7 ms) 안팎이다. 수행계획서 3.4 A대로 늘 백그라운드에서 한다(정렬과 한 작업).

### 3.2 전체 실행

`cargo test --workspace --no-fail-fast -- --test-threads=4`(Docker 켬): 실행 파일 54개, 1,649 통과, 0 실패, 21 무시. 이 실행에는 2단계에서 고치던 `app` 코드도 들어 있다(앱 단위 테스트 812 통과). 1단계 커밋은 `core`만 담는다. `core`는 더한 것만 있어(공개 항목 추가, `sorted_order` 안쪽 정리) `main`의 `app`이 그대로 빌드된다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계의 정렬·거르기 작업은 `sorted_order` → `filter_order(…, Some(&순서), …)`로 한 번에 만든다. 백그라운드 작업 안에서 `pc_time_zone()`을 새로 만든다(`PcTimeZone`은 `Sync`가 아니다).
- `RowFilter`는 결과 열 번호로 건다. 화면은 보이는 열 → 결과 열(`col_order`)로 바꿔 넣는다.
- 4단계 CSV 쓰는 작업은 이어 받은 묶음의 행을 `row_matches`로 거른다.
