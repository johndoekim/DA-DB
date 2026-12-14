# Task #104 4단계 보고서: 저장과 반영

| 항목 | 값 |
|---|---|
| 이슈 | #104 |
| 브랜치 | `task/104-add-rows` |
| 마일스톤 | P2 |
| 수행계획서 | [task_104.md](../plans/task_104.md) |
| 구현계획서 | [task_104_impl.md](../plans/task_104_impl.md) |
| 작성일 | 2026-12-14 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `cell_edit.rs`
  - `EditBuffer::statements`는 `SaveStatements { statements, new_rows }`를 돌려준다.
    - 문장 차례: `UPDATE`·`DELETE`(받은 행 차례) 다음, 새 행마다 만든 차례로 `insert_row_sql`의 문장.
    - `Reread::Returning`이면 `INSERT … RETURNING` 하나(`ReturnsRow`).
    - `Reread::Select`면 `INSERT`(`OneRow`) 바로 뒤 `SELECT`(`Reread`).
    - `Reread::Unavailable`이면 `INSERT`(`OneRow`)만이다.
    - `new_rows`는 새 행마다 다시 읽는지(`NewRowRead::{Reread, Unavailable}`)다.
  - `read_back(new_rows, rows, reread, columns, width) -> ReadBack { values, rows, unread }`
    - 세션이 다시 읽어 온 행(`Saved.rows`, 다시 읽는 문장마다 하나)을 새 행에 맞춘다.
    - 결과 열 차례의 값으로 편다. 같은 테이블 열의 칸은 같은 값, 테이블 열이 아닌 열은 NULL이다.
    - 다시 읽을 길이 없거나 `SELECT`가 행 하나를 내지 않은 새 행은 `unread`로 센다.
- `row_view.rs`: `with_appended(first, count)`. 받은 그대로와 정렬한 보기는 그대로다(순서 밖의 행은 이미 뒤에 받은 순서로 보인다). 거른 보기는 붙인 행 번호를 순서 끝에 더한다. 저장한 새 행이 거르기 조건에 맞지 않아도 사라지지 않는다.
- `query_state.rs`
  - `rows_removed(removed)`를 `rows_changed(removed, added)`로 바꿨다. 끝난 결과의 행 수에서 지운 행을 빼고 붙인 행을 더한다.
  - `with_new_row_notes(text, unread, blank_expressions)`: 저장 글 뒤에 붙인다.
    - 다시 읽지 못한 새 행이 있으면 "새 행 N개는 다시 읽지 못해 표에 넣지 않았다(다시 실행하면 보인다)".
    - 다시 읽은 새 행에 식 열이 있으면 "새 행의 식 열은 NULL로 두었다(다시 실행하면 보인다)".
- `result_panel/edit.rs`
  - `SavePlan`에 `new_rows`를 더했다. `count`는 변경 건수(`EditBuffer::count`)이고, 다시 읽는 `SELECT`는 세지 않는다.
  - `begin_save(run, handle, new_rows, cx)`가 새 행마다 다시 읽는지를 `Saving`에 둔다. `main_view::send_save`가 계획의 `new_rows`를 넘긴다.
  - `save_finished`: 성공이면 `read_back`으로 다시 읽은 행을 만든다. `apply_saved`가 그 행들을 묶음 하나로 받은 행 끝에 붙이고, 보기는 `with_appended`, 상태는 `rows_changed`다. 메모리 몫은 지금처럼 새 크기로 다시 센다. 실패면 새 행을 그대로 둔다.
- 테스트
  - `cell_edit/tests.rs`: `statements_put_inserts_last`(PostgreSQL), `mysql_rereads_with_select_after_insert`, `read_back_spreads_twins_and_blanks_expressions`. 기존 `statements` 테스트는 SQL 글만 견준다.
  - `row_view.rs`: `appended_rows_show_last`.
  - `query_state.rs`: `new_row_notes_follow_save_text`, `rows_changed_counts_removed_and_added`.
  - `main_view/tests/add_row_save.rs`(헤드리스 화면, 가짜 드라이버):
    - `saved_new_row_is_read_back`: 확인 창의 SQL, 보낸 문장, 다시 읽은 값이 표 끝 받은 행으로 보이는지, 주지 않은 칸이 서버 값인지, 건수 0, 행 수 +1.
    - `update_delete_then_insert_same_key`: 지울 행의 키로 넣는 새 행이 `DELETE` 뒤에 가서 저장된다.
    - `saved_new_row_stays_in_filtered_view`.
    - `mysql_rereads_given_key_and_leaves_out_unread_row`: MySQL 방언 확인 창(`() VALUES ()`, `INSERT` 뒤 `SELECT`)과 알림.
    - `reread_finding_no_row_is_not_failure`: `SELECT`가 행을 내지 않아도 저장은 성공이고 알린다.
    - `failed_save_keeps_new_rows`.

## 2. 계획과 달라진 점

- 2~4단계를 커밋 하나로 묶었다. 까닭은 [2단계 보고서](task_104_stage2.md) 2절에 있다.
- 새 행마다 다시 읽는지는 `SavedEdits`가 아니라 저장 계획(`SavePlan.new_rows`)이 들고 `begin_save`에 넘긴다. `EditBuffer::saved`는 방언과 고칠 대상을 모르기 때문이다. 상태는 `bool` 대신 `NewRowRead`다.
- 화면 테스트 `confirm_shows_insert_and_reread`는 `saved_new_row_is_read_back`(PostgreSQL)와 `mysql_rereads_given_key_and_leaves_out_unread_row`(MySQL)의 확인 창 검사로 나눠 넣었다. `delete_then_insert_same_key`는 `UPDATE`까지 보는 `update_delete_then_insert_same_key`로 했다.
- `expression_column_of_new_row_is_null_with_notice`는 화면 테스트로 두지 않았다. 가짜 드라이버의 `fake_items` 결과에는 식 열이 없다. 식 열을 NULL로 펴는 것은 `read_back_spreads_twins_and_blanks_expressions`, 알림 글은 `new_row_notes_follow_save_text`가 본다.

## 3. 테스트와 확인 결과

```
$ cargo test -p dadb-app -- main_view::tests::add_row_save:: row_view query_state::tests::new_row query_state::tests::rows_changed cell_edit::tests::statements cell_edit::tests::mysql cell_edit::tests::read_back
test result: ok. 17 passed; 0 failed; 0 ignored; 0 measured; 1163 filtered out

$ cargo test -p dadb-app
test result: ok. 1172 passed; 0 failed; 8 ignored; 0 measured; 0 filtered out
```

2~4단계를 합친 전체 확인:

```
cargo fmt --all -- --check                                   변경 없음
cargo clippy --workspace --all-targets -- -D warnings        경고 없음
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings   경고 없음
cargo test --workspace --no-fail-fast -- --test-threads=4    59묶음, 2223 통과, 0 실패, 23 무시
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 5단계 IME 확인은 새 행 칸의 입력란(빈 입력란, 안내 글 `기본값`)에서 한글 조합을 본다.
- 성능: 새 행이 없으면 칸 그리기는 뺄셈 하나(`new_row_at`), `has_more`는 비교 하나가 늘었다. 5단계에서 10만 행 스크롤을 잰다.
