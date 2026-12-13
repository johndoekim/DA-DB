# Task #71 구현계획서: 셀 편집 2 - 편집 화면과 저장

| 항목 | 값 |
|---|---|
| 이슈 | #71 |
| 브랜치 | `task/71-cell-edit-save` |
| 마일스톤 | P2 |
| 수행계획서 | [task_71.md](task_71.md) |
| 작성일 | 2026-12-13 |
| 승인 | 2026-12-12 작업지시자의 이어서 진행 지시로 진행한다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).

**목표:** 결과 표와 값 패널에서 값을 고치고 행을 지울 표시를 한다. 만든 SQL을 확인한 뒤 트랜잭션 안에서 저장하고, 문장마다 영향받은 행이 1이 아니면 되돌린다.

## 공통 제약

- `app`은 드라이버 크레이트를 직접 쓰지 않는다. 판별·SQL·값 읽기는 core 순수 함수다. 세션·트리 연결은 `core::Connection`만 쓴다.
- UI 스레드에서 DB I/O를 하지 않는다. 판별은 트리 연결 작업에서, 저장은 세션 작업(tokio)에서 한다.
- 받은 행 묶음은 바꾸지 않는다. 저장한 뒤 반영은 새 묶음을 만든다(copy-on-write).
- 테스트가 아니면 `unwrap()`을 쓰지 않는다. lint 예외는 `#[expect(.., reason = "…")]`다.
- 저장 문장 텍스트는 `EditTarget::update_sql`·`delete_sql`만 만든다(`WHERE`는 늘 키).
- 트랜잭션 감싸기 문장은 세 DB가 같은 글로 받는 것만 쓴다:
  - `BEGIN`, `COMMIT`, `ROLLBACK`
  - `SAVEPOINT dadb_edit`, `RELEASE SAVEPOINT dadb_edit`, `ROLLBACK TO SAVEPOINT dadb_edit`
- 화면 글은 한국어, 문장은 `-다`체다. 알림 글은 지금 알림(`query_state.rs`의 글 함수)과 같은 꼴로 쓴다.
- 헤드리스 테스트는 시간에 기대지 않는다(#102): 끝나지 않은 동안은 `fake held rows`, 기다림은 `settle`.

## 검토 시 주의할 점

- **키를 바꾸는 편집**: `WHERE`는 원래 키 값이다(core가 한다). 같은 저장에서 한 행의 키를 바꾸고 다른 행을 그 키로 가리키면, 문장 차례에 따라 영향받은 행이 0이 될 수 있다. 0이면 되돌리므로 다른 행이 바뀌지는 않는다(4단계 테스트).
- **지울 표시와 바꾼 칸이 같은 행**: 지울 행이면 그 행의 바꾼 칸은 저장하지 않는다(`DELETE`만). 지울 표시를 풀면 바꾼 칸이 되살아난다(3단계 `EditBuffer` 테스트).
- **원래 값과 같은 값**: 같은 값(`==`)으로 고치면 변경에서 뺀다. `Float(NaN)`처럼 `==`가 거짓인 값은 바뀐 것으로 남는다. 영향받은 행은 맞은 행 수라 1이다(MySQL도 `CLIENT_FOUND_ROWS`로).
- **줄 선 저장**: PostgreSQL 트랜잭션 안의 열린 결과를 받아서 버리는 동안 온 저장도 사용자의 `취소`가 닿아야 한다(2단계 테스트).
- **SQLite `SAVEPOINT`**: 트랜잭션 밖에서는 쓰지 않는다. 트랜잭션 밖이면 `BEGIN`이다(2단계 드라이버 테스트).
- **수동 커밋 + 트랜잭션 없음**
  - PostgreSQL·SQLite 드라이버는 `BEGIN`을 받으면 암묵적 `BEGIN`을 더하지 않는다(`begins_implicitly`가 거짓).
  - MySQL은 `autocommit = 0`에서 `BEGIN`이 앞 트랜잭션을 커밋한다. 상태가 트랜잭션 없음일 때만 `BEGIN`을 쓰므로 커밋할 것이 없다(2단계 드라이버 테스트).
- **저장 중 결과가 바뀜**: 저장하는 동안 같은 탭에서 다시 실행하거나 탭을 닫으면, 답(`Saved`)을 받을 결과가 없다. 반영하지 않고 알림만 남기며, 트랜잭션 상태는 맞춘다(4단계 테스트).
- **화면에 보인 값과 저장한 값**: 확인 창의 SQL은 실제로 실행할 문장 그대로다(같은 `Vec<String>`을 세션에 보낸다).
- **되돌리기와 취소 문**: `CancelGate::begin(run)`은 그 실행이 취소됐으면 문장을 보내지 않는다(`cancel_gate.rs:132`). 되돌리기(`ROLLBACK`, `ROLLBACK TO`, `RELEASE`)를 같은 길로 보내면 취소 뒤 되돌리기가 빠진다. 되돌리기는 `begin_command`로 보낸다(2단계 테스트).
- **실패 뒤 상태**: 실패한 뒤 드라이버의 트랜잭션 상태를 다시 읽고 되돌릴지 정한다. `ROLLBACK TO` 실패는 트랜잭션 전체가 되돌려진 것으로 본다(2단계 테스트).
- **저장 중인 연결**: 저장은 실행 기록(`active_run`)이 아닌 따로 둔 기록이다. 바쁨 판단 넷(`busy_elsewhere`, `running_sql`, `active_runs`, 트랜잭션 줄의 `working`)과 "잃는 작업"이 모두 이 기록을 본다(4단계 테스트).
- **SQLite 값 종류**: 읽는 종류는 셀 값의 종류다(`edit_kind`). SQLite는 읽지 못한 글을 글자 값으로 둔다(1단계 테스트).

---

## 1단계: core 편집 값과 저장 반영

**파일**
- 생성: `crates/core/src/edit/value.rs`(+ `edit/value/tests.rs`)
- 수정: `crates/core/src/edit.rs`(모듈과 다시 내보내기), `crates/core/src/result.rs`(`ResultRows`), `crates/core/src/lib.rs`, `crates/app/src/row_view.rs`
- 테스트: core 단위 테스트, `row_view.rs` 단위 테스트

- [ ] **1. 실패하는 테스트 작성**
  - `edit_text_reads_back_to_same_value`: 종류마다 대표 값(경계 포함: ` BC` 날짜, `24:00:00`, 오프셋 `+05:30`·`+00:19:32`, `NaN`·`Infinity`, 빈 글, 줄바꿈과 제어 문자가 든 글, `\x` 바이트, UUID)에 대해 `edit_value(&edit_text(&v, zone), kind) == Ok(v)`
  - `edit_value_rejects_bad_text`: `abc`→정수, `2026-02-30`→날짜, 오프셋 없는 시간대 시각, 홀수 자리 `\x`, 빈 글→정수 각각 에러이고 글이 까닭을 말한다
  - `edit_value_accepts_loose_forms`: 참거짓 `T`·`false`, 정수 앞뒤 공백, 시각의 소수 자리 수가 달라도 읽는다
  - `edit_value_keeps_other_kinds_as_text`: 간격·주소·배열·범위·복합·기타 → `Value::Other(글 그대로)`
  - `edit_kind_follows_cell_value`: 셀 값의 종류를 쓰고, NULL이면 열 종류다
  - `sqlite_keeps_unreadable_text_as_text`: SQLite에서 정수 열에 `abc`는 `Text("abc")`, 빈 글은 에러다
  - `rows_with_saved_edits_share_untouched_chunks`: 바꾼 칸이 든 묶음만 새것이고(`Arc::ptr_eq`로 나머지 같음), 값이 바뀌고, 원래 `ResultRows`는 그대로다
  - `rows_with_saved_edits_remove_rows`: 지운 행이 빠지고 행 수·`row(i)`가 맞다. 빈 묶음은 남기지 않는다
  - `row_view_without_removed_rows`(app): `Sorted`·`Filtered` 배열에서 지운 번호가 빠지고 뒤 번호가 당겨진다. `Received`는 그대로다
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core edit::value`, `cargo test -p dadb-app row_view` (컴파일 에러: 함수 없음)
- [ ] **3. 구현**
  - `pub fn edit_text(value: &Value, zone: &dyn UtcOffsetSource) -> String`: 화면 글과 같은 꼴이다. 자르지 않고 제어 문자를 바꾸지 않는다. NULL은 빈 글이다(편집기는 NULL을 따로 보인다).
  - `pub const fn edit_kind(original: &Value, column: ColumnKind) -> ColumnKind`: 셀 값의 종류, NULL이면 열 종류
  - `pub fn edit_value(text: &str, kind: ColumnKind, dialect: SqlDialect) -> Result<Value, EditValueError>`: SQLite면 빈 글이 아닌 읽기 에러를 `Value::Text`로 둔다
  - `EditValueError`(thiserror, 화면에 보일 글)
  - `ResultRows::with_saved_edits(&self, cells: Vec<(usize, usize, Value)>, removed: &[usize]) -> ResultRows`: 행 번호는 받은 행이고 `removed`는 오름차순이다.
  - `RowView::without_rows(&self, removed: &[usize]) -> RowView`
- [ ] **4. 테스트 통과 확인**: 위 명령이 통과한다
- [ ] **5. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] **6. 단계 보고서**: `mydocs/working/task_71_stage1.md`
- [ ] **7. 커밋**: `Task #71: 1단계 - core 편집 값과 저장 반영`
- [ ] **8. G3 게이트**(이어서 진행 지시로 멈추지 않는다)

---

## 2단계: 드라이버와 세션

**파일**
- 수정:
  - `crates/drivers/mysql/src/capabilities.rs`(+ `tests/edit.rs`)
  - `crates/app/src/session.rs`
  - `crates/app/src/catalog_session.rs`, `crates/app/src/catalog_model.rs`
  - `crates/app/src/fake_driver.rs`
- 테스트:
  - `crates/drivers/{postgres,mysql,sqlite}/tests/edit.rs`(저장 감싸기 문장이 세 DB에서 도는지)
  - `session.rs` 테스트, `catalog_session.rs` 테스트, `fake_driver.rs` 테스트

- [ ] **1. 실패하는 테스트 작성**
  - **MySQL**
    - `capabilities` 단위 테스트: `CLIENT_FOUND_ROWS`를 요청한다.
    - 통합 테스트 `same_value_update_counts_matched_row`: 같은 값 `UPDATE`가 `Some(1)`이다(MySQL·MariaDB).
  - **드라이버 셋** `save_wrappers_run_in_each_mode`
    - 자동 커밋에서 `BEGIN`, `UPDATE`, `COMMIT`과 `BEGIN`, `UPDATE`, `ROLLBACK`
    - 트랜잭션 안에서 `SAVEPOINT dadb_edit`, `UPDATE`, `RELEASE SAVEPOINT dadb_edit`와 `SAVEPOINT`, 실패한 문장, `ROLLBACK TO SAVEPOINT dadb_edit`, `RELEASE SAVEPOINT dadb_edit`
    - 수동 커밋에서 `BEGIN`, `UPDATE` 뒤 상태가 트랜잭션 안이고, 롤백하면 값이 원래대로다
    - 각각 값과 트랜잭션 상태를 다시 읽는다
  - **세션**(가짜 드라이버)
    - `save_in_auto_commit_wraps_in_transaction`: 실행한 글이 `BEGIN`, 문장들, `COMMIT`이고, 답이 `Saved{Ok(Committed)}`, 상태가 트랜잭션 없음이다
    - `save_rolls_back_when_rows_affected_is_not_one`: 둘째 문장이 0행이면 `ROLLBACK`이다. 답이 몇 번째 문장과 받은 수를 든다. 셋째 문장은 실행하지 않는다
    - `save_rolls_back_on_server_error`
    - `save_in_manual_commit_leaves_transaction_open`: `BEGIN`, 문장, 커밋 없음이고 답이 `Ok(InTransaction)`이다
    - `save_in_open_transaction_uses_savepoint`: 성공 `RELEASE`, 실패 `ROLLBACK TO` + `RELEASE`이고, 실패해도 상태는 트랜잭션 안이다
    - `save_refused_in_failed_transaction`: 아무것도 실행하지 않는다
    - `save_closes_open_result_first`: 열린 결과는 `Closed` 뒤 저장한다
    - `cancel_during_save_rolls_back`: 행 잠금을 흉내 내는 문장을 쓴다. 취소하면 `Cancelled`이고 `ROLLBACK`이다
    - `cancel_queued_save_while_draining`: PostgreSQL 트랜잭션 안의 결과를 받아서 버리는 동안 줄 선 저장을 취소하면 실행하지 않고 `Cancelled`다
    - `cancel_after_statements_rolls_back_before_commit`: 마지막 문장 뒤 `COMMIT` 전에 취소되면 커밋하지 않고 `ROLLBACK`을 보낸다(되돌리기가 취소 문에 막히지 않는다)
    - `failed_save_skips_rollback_when_transaction_is_gone`: 실패한 뒤 상태가 트랜잭션 없음이면 `ROLLBACK`을 보내지 않는다
    - `failed_rollback_to_savepoint_reports_whole_rollback`: `ROLLBACK TO`가 실패하면 답이 트랜잭션 전체가 되돌려졌다고 말한다
  - **트리 연결** `edit_target_load_runs_origin_key_steps`: 가짜 카탈로그의 테이블로 `Loaded::EditTarget(Ok(..))`이고, 조인 문장이면 `Err(NotOneRelation)`이다. 요청에 든 방언을 쓴다.
  - **가짜 드라이버**: `savepoint`·`release savepoint`·`rollback to savepoint`가 트랜잭션 상태를 PostgreSQL처럼 바꾼다(실패한 트랜잭션도 `rollback to`로 되살아난다). `FakeState.write_results`(쓰기 문장마다 꺼내 쓸 영향받은 행 수나 에러, 비면 1)가 그대로 나온다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app session::tests::save`, `cargo test -p dadb-mysql --test edit`(Docker) — 명령·함수가 없어 컴파일 에러, MySQL은 `Some(0)`
- [ ] **3. 구현**
  - **MySQL** `capabilities.rs`: `CapabilityFlags::CLIENT_FOUND_ROWS`를 `wanted`에 더한다. `tests/edit.rs:202`의 주석을 고친다.
  - **세션** `session.rs`
    - `Command::Save { run, statements: Arc<[String]> }`, `SessionHandle::save(run, statements)`
    - `SessionEvent::Saved { run, result: Result<SaveOutcome, SaveError> }`
    - `SaveOutcome { Committed, InTransaction }`
    - `SaveError`: 실패 까닭(`TransactionFailed`, `Statement { index, error }`, `RowsAffected { index, rows }`, `Commit(..)`)과 되돌리기 결과를 든다
    - 순수 함수 `save_wrap(status: TransactionStatus, mode: CommitMode) -> Result<SaveWrap, SaveError>`(단위 테스트)
    - 감싸기(`BEGIN`·`SAVEPOINT`)와 고치는 문장은 `gate.begin(run)`으로 취소를 받는다. `COMMIT`·`RELEASE`(성공) 앞에서 `begin(run)`을 다시 보고, 취소됐으면 되돌린다.
    - 되돌리기는 `gate.begin_command(run)`으로 보낸다. 보내기 전에 `transaction_status()`를 읽어, 트랜잭션 없음이면 보내지 않는다.
    - `ROLLBACK TO`가 실패하면 `ROLLBACK`을 보내고(상태가 트랜잭션 안일 때) 답에 전체 되돌림을 적는다
    - 줄 선 명령 취소(`wait_queued_cancel`)가 `Save`도 본다
  - **트리 연결**: `LoadTarget::EditTarget { statement: Arc<str>, columns: Arc<[ColumnInfo]>, dialect: SqlDialect }` → `Loaded::EditTarget(Result<EditTarget, NotEditable>)`. 연결에는 방언을 읽는 길이 없어, 요청한 쪽이 `CatalogModel::dialect()`를 넣는다.
  - **가짜 드라이버**: 위 트랜잭션 말, `write_results`, `fake_items`의 출처와 카탈로그 키
    - `select * from fake_items limit N` 결과 열에 `ColumnOrigin::Named`를 준다
    - `FakeCatalog`의 `fake_items`에 열과 기본 키 제약을 둔다
- [ ] **4. 테스트 통과 확인**: 위 테스트와 드라이버 통합 테스트(Docker)가 통과한다
- [ ] **5. 전체 확인**: fmt, clippy(일반·측정용 빌드), `cargo test --workspace`
- [ ] **6. 단계 보고서**: `mydocs/working/task_71_stage2.md`
- [ ] **7. 커밋**: `Task #71: 2단계 - 드라이버와 세션`
- [ ] **8. G3 게이트**

---

## 3단계: 결과 표 편집

**파일**
- 생성:
  - `crates/app/src/cell_edit.rs`: `EditBuffer`(순수)와 칸 안 입력란 상태
  - `crates/app/src/main_view/tests/edit.rs`
- 수정: `crates/app/src/result_panel.rs`, `crates/app/src/main_view.rs`(판별 요청을 트리 연결에 넘기고 답을 돌려준다), `crates/app/src/live.rs`(필요하면)
- 테스트: `cell_edit.rs` 단위 테스트, `main_view/tests/edit.rs` 헤드리스 테스트

- [ ] **1. 실패하는 테스트 작성**
  - **`EditBuffer` 단위 테스트**
    - 바꾸기, 같은 값으로 바꾸면 빠짐, NULL로, 셀 되돌리기, 모두 되돌리기, 건수
    - 지울 표시와 그 행의 바꾼 칸(`DELETE`만, 풀면 되살아남)
    - `statements(&EditTarget, &ResultRows, dialect, zone)`가 받은 행 차례로 `UPDATE`(한 행의 바꾼 칸을 한 문장에)·`DELETE`를 만든다
    - 저장에 반영할 칸·지울 행 목록
  - **헤드리스**(가짜 드라이버, `select * from fake_items limit 5`)
    - `double_click_opens_cell_editor_after_target_loads`: 두 번 누르면 판별을 한 번 요청하고, 답이 오면 그 칸에 입력란(`aria_label` `셀 값 편집`)이 열리며 처음 글이 칸의 값이다
    - `f2_opens_editor_and_enter_applies`: 글을 바꾸고 Enter → 칸에 새 값, 바뀐 칸 표시, 변경 줄 `변경 1건`
    - `escape_cancels_cell_edit_without_clearing_selection`
    - `clicking_another_cell_applies_edit`(포커스 잃음)
    - `bad_value_keeps_editor_open_with_reason`: 정수 열에 `abc` → 입력란이 남고 까닭이 보인다
    - `not_editable_result_shows_reason`: 조인 결과 → 알림 줄에 `NotEditable` 글, 입력란 없음
    - `read_only_connection_does_not_edit`: 판별을 요청하지 않는다
    - `pinned_tab_does_not_edit`
    - `null_menu_and_delete_mark_and_revert`: 메뉴 `NULL로 바꾸기`, Delete 키로 지울 표시(범위가 걸친 행), `이 셀 되돌리기`, 변경 줄 `되돌리기`
    - `multiline_value_points_to_value_panel`
    - `editing_survives_sort_and_filter`: 정렬·거르기 뒤에도 같은 받은 행의 칸이 바뀐 것으로 보인다
    - `new_run_drops_edit_target_and_buffer`(묻기는 4단계)
    - `clicking_inside_editor_keeps_it_open`: 입력란 안을 누르거나 두 번 누르면 편집이 이어지고 선택이 그대로다
    - `closing_editor_keeps_focus_on_table`: Enter·Esc 뒤 포커스가 표에 있다(SQL 에디터로 가지 않는다)
    - `arrow_keys_while_editing_apply`: 편집 중 위·아래 키로 다른 칸이 골라지면 적용한다
    - `unchanged_text_is_not_an_edit`: 처음 글 그대로 Enter → 변경 없음
    - `same_table_column_twice_edits_both_cells`: 같은 테이블 열이 두 번 나오면 두 칸이 함께 바뀌고 문장에는 한 번 쓴다
    - `edit_target_released_catalog_clears_loading`: 트리 연결이 실패·끊기면 "판별 중"이 풀리고 까닭이 보인다
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app cell_edit`, `cargo test -p dadb-app main_view::tests::edit`
- [ ] **3. 구현**
  - **`ResultPanel`**: 지금 결과마다 `EditState { target: Unknown | Loading | Ready(EditTarget) | NotEditable(글), buffer, editor: Option<CellEditor> }`.
    - 판별은 `ResultPanelEvent::EditTargetNeeded { run, statement, columns }`를 낸다. MainView가 읽기 전용이면 바로 거절하고, 아니면 그 연결의 트리 연결에 `LoadTarget::EditTarget`을 보내 답을 `ResultPanel::edit_target_loaded(run, ..)`로 넘긴다.
    - MainView는 각 카탈로그 모델의 `Inspected`를 받는다. 모델이 실패하거나 놓이면(`object_panel.rs:159-172`와 같다) 판별 중인 결과에 까닭을 넘긴다. 트리 연결이 없으면 "트리 연결이 없어 고칠 수 있는지 알 수 없다"를 보인다.
    - 서버 정렬 결과면 감싸기 전 문장(`sort_base.statement`)을 쓴다.
    - 변경은 테이블 열로 쌓는다. 같은 테이블 열의 칸이 여럿이면 함께 바꾸고, 문장에는 한 번 쓴다.
    - 지울 표시와 바꾼 칸은 합쳐 1,000건까지다. 넘으면 알림을 남기고 더 받지 않는다.
  - **대리자**
    - `render_td`는 변경 목록이 비지 않았을 때만 받은 행 칸을 찾아 새 값과 표시 색을 그린다.
    - 편집 중인 칸에는 `Input`을 그린다. 감싸기 `div`에 키 문맥 `CellEditor`를 두어 Esc·Enter를 먼저 받는다. 감싸기는 왼쪽·오른쪽 마우스 누름을 멈춘다(`cx.stop_propagation()`).
    - 편집기를 닫는 같은 처리 안에서 표에 포커스를 준다. 칸이 화면 밖으로 나가 포커스를 잃으면 적용하고 표에 포커스를 준다.
    - `render_tr`는 지울 행을 칠한다.
  - **입력**
    - 표 이벤트 `DoubleClickedCell`를 받는다. 편집 중인 칸이면 무시한다. 편집 중에 `SelectCell`이 다른 칸이면 적용한다.
    - 처음 글과 같으면 변경으로 치지 않는다. 읽을 종류는 `edit_kind(셀 값, 열 종류)`, 방언은 결과의 방언이다.
    - `ResultPanel` 문맥 키를 묶는다: `f2` → `EditCell`, `delete` → `MarkRowsDeleted`.
    - 메뉴 항목: `NULL로 바꾸기`, `행 지우기`·`지우기 취소`, `이 셀 되돌리기`.
  - **변경 줄**: 상태 줄의 알림 오른쪽에 `변경 N건`, `저장`(4단계에서 연결), `되돌리기` 단추를 둔다.
- [ ] **4. 테스트 통과 확인**
- [ ] **5. 전체 확인**: fmt, clippy(일반·측정용 빌드), `cargo test --workspace`. 화면은 자식 세션에서 `capture_app.ps1`로 찍어 본다(편집 중인 칸, 바뀐 칸, 지울 행).
- [ ] **6. 단계 보고서**: `mydocs/working/task_71_stage3.md`
- [ ] **7. 커밋**: `Task #71: 3단계 - 결과 표 편집`
- [ ] **8. G3 게이트**

---

## 4단계: 저장

**파일**
- 수정: `crates/app/src/confirm_dialog.rs`, `crates/app/src/main_view.rs`, `crates/app/src/result_panel.rs`, `crates/app/src/query_state.rs`(알림 글), 실행 기록 모듈(#64)
- 테스트: `main_view/tests/edit.rs`

- [ ] **1. 실패하는 테스트 작성**
  - `save_shows_sql_and_runs_on_confirm`: `저장`·Ctrl+S → 확인 창에 실행할 문장(읽기 전용 에디터)과 건수 → `저장` 단추 → 가짜 드라이버가 받은 글이 `BEGIN`, 문장, `COMMIT`, 표에 새 값이 남고 바뀐 칸 표시와 변경 줄이 사라지며, 알림 `변경 N건을 저장했다`
  - `enter_does_not_confirm_save`
  - `save_dialog_shows_production_band`
  - `save_failure_keeps_edits_and_explains`: `write_results`로 0행 → 알림에 몇 번째 문장·받은 수·되돌렸음, 변경 목록은 그대로
  - `save_removes_deleted_rows_and_keeps_sort_and_filter`: 지운 행이 사라지고 보이는 차례는 그대로다(다시 정렬하지 않음)
  - `manual_commit_save_leaves_transaction_open`: 상태 줄이 트랜잭션 안, 커밋 버튼이 켜진다
  - `save_closes_open_result`: 더 받을 행이 남은 결과는 닫히고 알림·확인 창에 적힌다
  - `save_refused_while_connection_busy`
  - `cancel_button_cancels_running_save`: 붙잡는 문장으로 저장 중 `취소` → `Cancelled`, 되돌렸다는 알림
  - `save_answer_after_result_replaced`: 저장 중 다시 실행 → 답은 반영하지 않고 트랜잭션 상태만 맞춘다
  - `save_is_recorded_in_history`
  - `pending_edits_ask_before_rerun_close_tab_and_disconnect`: 다시 실행, 탭 닫기, 연결 끊기·바꾸기, 연결 지우기, 창 닫기에서 "잃는 작업" 확인이 뜨고, 취소하면 변경이 남는다. 지금 확인 없이 지나가는 다시 실행의 빠른 길도 묻는다
  - `saving_connection_is_busy`: 저장 중에는 같은 연결의 다른 탭 실행, 커밋·롤백, 커밋 방식 바꾸기를 거절하고, 다른 탭의 실행을 취소해도 저장이 끊기지 않는다
  - `save_refused_while_sort_job_runs`
  - `save_refused_over_limit`: 1,000건이 넘으면 거절한다
  - `rollback_after_manual_save_marks_result_stale`: 수동 커밋에서 저장한 뒤 롤백하면 그 결과에 "값이 DB와 다를 수 있다" 알림이 남는다
  - `ctrl_s_without_edits_saves_sql_file`
  - `save_clears_selection_after_row_delete`
- [ ] **2. 테스트 실패 확인**
- [ ] **3. 구현**
  - **확인 창**: `confirm_dialog::open_save_confirm(window, cx, name, tag, &SavePreview, on_save)`. 문장들(`;`과 줄바꿈으로 이음, 읽기 전용 `Editor`)과 열린 결과를 닫는다는 줄을 보인다. 운영 표시는 `open_risk_confirm`과 같고, `on_ok(|_,_,_| false)`다.
  - **MainView**: `save_edits(tab)`
    1. 연결이 바쁘거나 정렬·거르기 작업 중이거나 1,000건이 넘으면 거절한다.
    2. 그 연결의 결과 패널에서 열린 결과를 닫는다(`close_open`).
    3. `RunId`를 받고 연결마다 저장 중 기록(`live.saving`, `transaction_command`와 같은 꼴)을 둔다.
    4. 실행 기록을 남긴다. `HistoryRecorder`에 저장용 시작을 더하고, `Saved`를 기록의 끝으로 처리한다(되돌린 저장은 되돌림으로).
    5. `handle.save(run, statements)`를 보낸다.
    6. `on_session_event`가 `Saved`를 그 저장을 보낸 패널(`saving_run() == Some(run)`)에 넘기고 저장 중 기록을 지운 뒤 `sync_transaction`한다.
  - **바쁨**: `busy_elsewhere`, `running_sql`, `active_runs`, 트랜잭션 줄의 `working`이 저장 중 기록을 본다. 창 닫기와 "잃는 작업"은 실행 중인 쓰기로 본다.
  - **Ctrl+S**: 변경이 있는 결과 패널이면 저장, 없으면 지금처럼 SQL 파일 저장이다. 편집 중인 글은 먼저 적용한다.
  - **롤백 뒤**: 수동 커밋에서 저장한 결과는 그 트랜잭션이 롤백되면 알림을 남긴다.
  - **결과 패널**: 성공이면 `ResultRows::with_saved_edits`, `RowView::without_rows`로 반영한다. `rows_generation`을 올리고, 행을 지웠으면 선택과 범위를 지운다. 메모리 예산 몫은 바뀐 크기만큼 맞춘다. 상태 줄·알림을 둔다. `row_view.rs`의 `without_rows`에 붙인 `dead_code` 예외를 뺀다.
  - **"잃는 작업"**: 지금 확인(`open_losing_work_confirm` 등)이 쓰는 목록에 "저장하지 않은 변경 N건"을 더한다. 자리는 `request_run`(빠른 길 포함), `close_tab_checked`, 창 닫기와 `close_from`, 연결 끊기, `connect_saved`, `choose_tab_connection`, `confirm_delete`다.
- [ ] **4. 테스트 통과 확인**
- [ ] **5. 전체 확인**: fmt, clippy(일반·측정용 빌드), `cargo test --workspace`, 자식 세션 화면 찍기(확인 창)
- [ ] **6. 단계 보고서**: `mydocs/working/task_71_stage4.md`
- [ ] **7. 커밋**: `Task #71: 4단계 - 저장`
- [ ] **8. G3 게이트**

---

## 5단계: 값 패널 편집

**파일**
- 수정: `crates/app/src/value_panel.rs`, `crates/app/src/result_panel.rs`
- 테스트: `main_view/tests/value_panel.rs` 또는 `edit.rs`

- [ ] **1. 실패하는 테스트 작성**
  - `value_panel_edits_selected_cell`: 고칠 수 있는 셀이면 패널 에디터에 쓸 수 있다. 글을 바꾸면 `적용`·`되돌리기`가 켜진다. `적용` → 표의 칸이 바뀐 것으로 보인다. 처음 글은 원래 글(`raw`)이다.
  - `value_panel_edit_of_multiline_value`
  - `value_panel_does_not_edit_cut_or_bytes_or_read_only`
  - `value_panel_shows_pending_value`: 칸에서 고친 값이 패널에 보인다
  - `moving_selection_with_unapplied_panel_text_keeps_it_unapplied`: 적용하지 않은 글은 버리고 알린다
- [ ] **2. 테스트 실패 확인**
- [ ] **3. 구현**
  - `ValuePanel`이 편집할 수 있는지와 처음 글을 받는다(`CellSource`에 `editable`과 고친 값).
  - `Editor::new(..).readonly(!editable)`
  - `PanelEvent::Apply(Value)`
  - 결과 패널은 같은 `EditBuffer` 길로 적용한다.
  - 패널 키에 변경 세대(`edit_generation`)를 더해 고친 값을 다시 채운다.
- [ ] **4. 테스트 통과 확인**
- [ ] **5. 전체 확인**
- [ ] **6. 단계 보고서**: `mydocs/working/task_71_stage5.md`
- [ ] **7. 커밋**: `Task #71: 5단계 - 값 패널 편집`
- [ ] **8. G3 게이트**

---

## 6단계: 측정, 문서, 최종 검토

**파일**
- 수정: `scripts/check_ime.ps1`(대상 `셀 값 편집`과 편집하는 `셀 값`, 여는 도우미), `mydocs/tech/architecture.md`, `mydocs/tech/roadmap.md`, `mydocs/manual/ime_checklist.md`(필요하면)

- [ ] **1. 측정**
  - 10만 행 스크롤: 측정용 빌드, 자식 세션, `main`과 번갈아 잰다(`perf_measurement.md`).
  - 실행 파일 크기: `main`과 비교한다.
- [ ] **2. 한글 입력**: `run_in_child.ps1 scripts/check_ime.ps1 -Connect … -Targets '셀 값 편집','셀 값'`. 결과를 OS별로 적는다(Windows만 확인하면 그렇게 적는다).
- [ ] **3. 문서**
  - 아키텍처 "셀 편집 준비"를 "셀 편집"으로 넓힌다: 판별 시점, 변경 목록, 값 읽기, 저장 감싸기, 저장 뒤 반영, 한계.
  - MySQL 드라이버 절에 `CLIENT_FOUND_ROWS`를 적는다. 영향받은 행은 맞은 행 수이고, `INSERT … ON DUPLICATE KEY UPDATE`가 바뀐 것 없을 때 1이 된다.
  - 서버가 저장한 값을 바꿔 둘 수 있다(채우기, 반올림, 트리거)는 한계를 적는다.
  - 로드맵 #71 메모를 적는다.
- [ ] **4. 최종 검토**
  - 새 검토자 서브에이전트에게 브랜치 차이를 준다(쓰기 경로·트랜잭션·키·IME 중심).
  - 찾은 것은 코드로 다시 확인한 뒤 고치거나 문서에 적는다.
  - 고친 것은 변이로 테스트가 잡는지 본다.
- [ ] **5. 전체 확인**: fmt, clippy(일반·측정용 빌드), `cargo test --workspace`
- [ ] **6. 단계 보고서**: `mydocs/working/task_71_stage6.md`
- [ ] **7. 커밋**: `Task #71: 6단계 - 측정, 문서, 최종 검토`
- [ ] **8. G3 게이트**

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 후속 이슈 등록**: "셀 편집 3 - 행 추가"(P2, 이슈 템플릿)
- [ ] **2. 최종 보고서**: `mydocs/report/task_71_report.md`
- [ ] **3. 커밋**: `Task #71: 최종 보고서`
- [ ] **4. G4**: 이어서 진행 지시로 push와 PR 생성까지 한다. PR 템플릿을 따르고 `closes #71`로 끝낸다.
- [ ] **5. G5**: CI 통과 뒤 이어서 진행 지시로 머지한다.
- [ ] **6. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
