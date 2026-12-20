# Task #71 1단계 보고서: core 편집 값과 저장 반영

| 항목 | 값 |
|---|---|
| 이슈 | #71 |
| 브랜치 | `task/71-cell-edit-save` |
| 마일스톤 | P2 |
| 수행계획서 | [task_71.md](../plans/task_71.md) |
| 구현계획서 | [task_71_impl.md](../plans/task_71_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 편집 값 `crates/core/src/edit/value.rs`(새 파일, 테스트는 `edit/value/tests.rs`)

- `edit_text(value, zone)`: 편집기에 넣을 처음 글. `Value::write_plain`과 같아 자르지 않고 제어 문자를 그대로 둔다. NULL은 빈 글이다.
- `edit_kind(original, column)`: 글을 읽을 종류. 셀의 지금 값의 종류이고, NULL이면 열의 종류다.
- `edit_value(text, kind, dialect)`: 사용자가 쓴 글을 값으로 읽는다.
  - 글자 열은 글 그대로다(빈 글, 앞뒤 공백 포함). 기타(`Other`)도 그대로다. 사용자 정의 타입은 빈 글이 맞는 값일 수 있어서다.
  - 다른 열은 앞뒤 공백을 떼고, 빈 글은 `Empty` 에러다(NULL은 메뉴로 넣는다).
  - 참거짓(`true`·`t`·`false`·`f`, 대소문자 무시), 정수(`i64`), 실수(`NaN`·`Infinity` 포함), 십진수(특수 값과 유한 십진수), 바이트(`\x` 16진 두 자리씩), UUID(32자리나 8-4-4-4-12), JSON(빈 글이 아닌 글 그대로)
  - 날짜(`YYYY-MM-DD`, 연도 넷 이상, 끝의 ` BC`는 천문 연도 `1 - n`, `0000 BC`는 거절), 시각(`HH:MM:SS`, 소수 1~6자리, `24:00:00`), 날짜와 시각, 시간대 있는 날짜와 시각(시각 쪽에서 오프셋 `+HH`·`+HH:MM`·`+HH:MM:SS`를 찾는다. 분·초는 59까지), 시간대 있는 시각
  - 간격·주소·배열·범위·다중 범위·복합은 `Value::Other(앞뒤 공백 뗀 글)`로 두어 서버가 열 타입으로 바꾸게 한다.
  - SQLite 방언이면 그 종류로 읽지 못한 글(빈 글은 빼고)을 `Value::Text`로 둔다.
- `EditValueError`(thiserror): 변이마다 화면에 보일 글이 무엇을 쓰라고 말한다.
- `crates/core/src/edit.rs`, `crates/core/src/lib.rs`: 모듈과 다시 내보내기.

### 저장 반영 `crates/core/src/result.rs`

- `ResultRows::with_saved_edits(cells, removed)`: 바꾼 칸이 들었거나 지운 행이 든 묶음만 새로 만들고(값을 복사해 바꾸고 지운 행을 뺀다, 빈 묶음은 남기지 않는다), 나머지 묶음은 `Arc::clone`으로 나눠 쓴다. 원래 `ResultRows`는 그대로다. 범위 밖의 행·열은 건너뛴다.

### 보이는 차례 `crates/app/src/row_view.rs`

- `RowView::without_rows(removed)`: `Received`는 그대로, `Sorted`·`Filtered`는 지운 받은 행 번호를 빼고 뒤 번호를 당긴다(`partition_point`). 다시 정렬하거나 거르지 않는다.
- 4단계(저장한 뒤 반영)에서 쓴다. 그때까지 `#[cfg_attr(not(test), expect(dead_code, …))]`를 붙였다.

## 2. 계획과 달라진 점

- **읽을 종류와 방언 추가**: 계획 검토(수행계획서 8절)에서 SQLite 열 종류가 첫 행으로 짐작한 것이라 한 열에 값 종류가 섞인다는 것을 찾았다. 그래서 `edit_kind`를 더했고, `edit_value`가 방언을 받아 SQLite에서는 읽지 못한 글을 글자 값으로 둔다.
- **기타 종류**: 계획은 `Other`도 다른 파서 없는 종류처럼 앞뒤 공백을 떼고 빈 글을 거절하는 것이었다. 사용자 정의 타입(enum 값, `citext`)은 공백과 빈 글이 맞는 값일 수 있어 글 그대로 둔다.

## 3. 테스트와 확인 결과

### 새 테스트

- `edit::value::tests`(10개)
  - `edit_text_reads_back_to_same_value`: 종류마다 경계 값(` BC` 날짜, `24:00:00`, 오프셋 `+09`·`+05:30`·`-00:19:32`, `Infinity`, 빈 글, 줄바꿈과 제어 문자, `\x`, UUID 등)이 세 시간대에서 처음 글로 다시 읽혀 같은 값이 된다.
  - `nan_reads_back_to_nan`, `null_edit_text_is_empty`
  - `edit_value_rejects_bad_text`, `edit_value_error_text_says_what_to_write`
  - `edit_value_accepts_loose_forms`, `edit_value_keeps_other_kinds_as_text`, `text_kinds_keep_spaces`
  - `edit_kind_follows_cell_value`, `sqlite_keeps_unreadable_text_as_text`
- `result::tests`: `rows_with_saved_edits_share_untouched_chunks`, `rows_with_saved_edits_remove_rows`, `rows_with_saved_edits_skip_cells_out_of_range`
- `row_view::tests::row_view_without_removed_rows`

```text
test row_view::tests::row_view_without_removed_rows ... ok
test edit::value::tests::edit_kind_follows_cell_value ... ok
test edit::value::tests::edit_value_accepts_loose_forms ... ok
test edit::value::tests::edit_value_error_text_says_what_to_write ... ok
test edit::value::tests::edit_value_keeps_other_kinds_as_text ... ok
test edit::value::tests::edit_text_reads_back_to_same_value ... ok
test edit::value::tests::edit_value_rejects_bad_text ... ok
test edit::value::tests::nan_reads_back_to_nan ... ok
test edit::value::tests::null_edit_text_is_empty ... ok
test edit::value::tests::sqlite_keeps_unreadable_text_as_text ... ok
test edit::value::tests::text_kinds_keep_spaces ... ok
test result::tests::rows_with_saved_edits_remove_rows ... ok
test result::tests::rows_with_saved_edits_share_untouched_chunks ... ok
test result::tests::rows_with_saved_edits_skip_cells_out_of_range ... ok
```

### 전체 확인

- `cargo fmt --all`: 바뀐 것 없음
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings`: 통과
- `cargo test --workspace -- --test-threads=4`(Docker 켬):

```text
EXIT=0
58 suites, 1885 passed, 0 failed, 21 ignored
```

### 변이 확인

코드를 하나씩 일부러 틀리게 바꿔 테스트가 잡는지 보고 되돌렸다(되돌린 파일은 원본과 같음을 `cmp`로 확인).

```text
[M1-share] (바뀌지 않은 묶음도 새로 만든다) restored: result::tests::rows_with_saved_edits_share_untouched_chunks --- FAILED
result::tests::rows_with_saved_edits_skip_cells_out_of_range --- FAILED
[M2-sqlite] (SQLite에서도 읽기 에러를 낸다) restored: edit::value::tests::sqlite_keeps_unreadable_text_as_text --- FAILED
[M3-bc] (기원전 연도를 -n으로 읽는다) restored: edit::value::tests::edit_text_reads_back_to_same_value --- FAILED
edit::value::tests::edit_value_accepts_loose_forms --- FAILED
[M4-sign] (오프셋 부호를 버린다) restored: edit::value::tests::edit_value_accepts_loose_forms --- FAILED
edit::value::tests::edit_text_reads_back_to_same_value --- FAILED
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 화면(3단계)은 편집기를 열 때 `edit_text(셀 값)`을 넣고, 적용할 때 `edit_value(글, edit_kind(셀 값, 열 종류), 결과의 방언)`으로 읽는다. 글이 처음 글과 같으면 읽지 않는다.
- 4단계는 `with_saved_edits`와 `without_rows`로 반영한 뒤 `without_rows`의 `dead_code` 예외를 뺀다.
