# Task #104 구현계획서: 셀 편집 3 - 행 추가

| 항목 | 값 |
|---|---|
| 이슈 | #104 |
| 브랜치 | `task/104-add-rows` |
| 마일스톤 | P2 |
| 수행계획서 | [task_104.md](task_104.md) |
| 작성일 | 2026-12-14 |
| 승인 | 2026-12-12 작업지시자의 이어서 진행 지시로 진행한다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외). 이 작업은 예외(이어서 진행 지시)로 단계 보고서를 쓰고 커밋한 뒤 다음 단계로 간다.

**목표:** 고칠 수 있는 결과에 새 행을 더해 같은 변경 목록과 저장 길로 저장하고, 저장한 행을 서버에서 다시 읽어 받은 행 끝에 붙인다.

## 공통 제약

- 새 행은 보이는 받은 행 뒤에 그린다. 새 행이 있는 동안 더 받지 않는다(수행계획서 3.1절).
- 문장 차례는 `UPDATE`·`DELETE`(받은 행 차례) 다음 `INSERT`(만든 차례)다. 새 행 하나가 변경 한 건이고 `SAVE_LIMIT`(1,000)에 든다.
- 다시 읽기: PostgreSQL·SQLite 방언은 `INSERT … RETURNING`, MySQL 방언은 `INSERT` 바로 뒤 `SELECT`(키를 모두 줬으면 그 키, 키가 자동 번호 열 하나이고 주지 않았거나 NULL이면 `LAST_INSERT_ID()`), 그 밖은 다시 읽지 않는다(수행계획서 3.3절).
- 다시 읽는 열은 결과 열 중 테이블 열(같은 열은 앞 것 하나)이다. 식·집계 열은 NULL로 둔다.
- 다시 읽지 못한 새 행은 표에 넣지 않고 알린다(3.5절).
- 단축키는 `Alt+Insert`, 메뉴·버튼 이름은 `행 추가`, 값을 주지 않은 칸의 글은 `기본값`이다.
- `app`은 방언별 SQL을 만들지 않는다. 문장 모양은 core가 정한다.
- 테스트 밖에서 `unwrap()`을 쓰지 않는다. 상태는 `bool` 대신 열거형으로 든다(`RowRef`, `SaveCheck`, `Reread`). 사용자 글은 지금 말투(평서형 "…다")를 따른다.
- 새 의존성은 없다.

## 검토 시 주의할 점

- **MySQL의 자동 번호 열이 키가 아님**: 키는 다른 열(기본값 식)이고 자동 번호 열은 따로 있으면 `LAST_INSERT_ID()`를 쓰지 않는다(1단계 단위 테스트와 MySQL 통합 테스트).
- **MySQL 키를 직접 준 자동 번호 열**: 준 키로 읽는다. 앞 `INSERT`가 남긴 `LAST_INSERT_ID()`를 쓰지 않는다(1단계).
- **지운 행의 키로 새 행을 넣음**: `DELETE` 뒤 `INSERT`라 저장된다(4단계 세션·화면 테스트).
- **열린 결과에 새 행**: 표 끝까지 스크롤해도 더 받지 않아 새 행이 밀려나지 않는다. 새 행을 버리면 다시 받는다(3단계).
- **거른·정렬한 표에 저장한 새 행**: 저장한 뒤 표에서 사라지지 않는다(4단계).
- **값을 하나도 주지 않은 새 행**: 기본값 행(`DEFAULT VALUES`, `() VALUES ()`)으로 저장하고 다시 읽는다(1·4단계).

---

## 1단계: core - 넣는 문장과 다시 읽기

**파일**
- 수정: `crates/core/src/edit.rs`(`EditTarget`에 자동 번호 키, `with_column_sources`), `crates/core/src/edit/sql.rs`(`InsertSql`, `Reread`, `insert_row_sql`, `reread_columns`), `crates/core/src/lib.rs`(내보내기)
- 테스트: `crates/core/src/edit/sql/tests.rs`, `crates/core/src/edit/tests.rs`, `crates/drivers/{postgres,mysql,sqlite}/tests/edit.rs`

- [ ] **1. 실패하는 테스트 작성**
  - `insert_returning_reads_table_columns`: PostgreSQL·SQLite 방언, 결과 열 `[id, name, id*2(None), name(중복)]`, 값 `[(1, 'a')]` → `INSERT INTO "s"."t" ("name") VALUES ('a') RETURNING "id", "name"`, `Reread::Returning`. 값이 없으면 `… DEFAULT VALUES RETURNING "id", "name"`.
  - `reread_columns_skip_expressions_and_twins`: 위 결과 → `[0, 1]`.
  - `mysql_rereads_by_given_key`: 키 `[0]`, 값 `[(0, 5), (1, 'a')]` → `INSERT INTO `s`.`t` (`id`, `name`) VALUES (5, 'a')`, `Reread::Select("SELECT `id`, `name` FROM `s`.`t` WHERE `id` = 5")`.
  - `mysql_rereads_auto_key_by_last_insert_id`: 자동 번호 키(`with_column_sources`에 `Identity(AutoIncrement)`), 키를 주지 않음 → `… WHERE `id` = LAST_INSERT_ID()`. 키에 NULL을 줘도 같다. 값이 없으면 `INSERT INTO … () VALUES ()`.
  - `mysql_cannot_reread_server_key`: 키가 기본값 식 열(자동 번호 아님)이고 주지 않음 → `Reread::Unavailable`. 자동 번호 열이 키가 아닌 다른 열이어도 `Unavailable`. 복합 키의 한 열만 자동 번호여도 키를 다 주지 않으면 `Unavailable`.
  - `column_sources_mark_only_single_auto_key`(`edit/tests.rs`): 키 열 이름 비교는 `same_name`(MySQL 대소문자 무시)이다.
  - 드라이버 통합 테스트 `inserted_rows_are_read_back`(세 DB, Docker): `serial`/`AUTO_INCREMENT`/`INTEGER PRIMARY KEY` 키와 기본값 열이 있는 테이블에 키를 주지 않은 행·키를 준 행·값이 없는 행을 넣고, `Reread`대로 읽은 값이 서버의 행(`SELECT … ORDER BY`)과 같다. 트랜잭션·저장점 안에서도 읽는다. MySQL은 키가 아닌 자동 번호 열이 있는 테이블에서 `Unavailable`이다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core edit::` → `insert_row_sql`이 없어 컴파일 실패.
- [ ] **3. 구현**
  - `EditTarget`에 `auto_key: AutoKey`(`None`/`Single`) 칸. `edit_target`은 `None`으로 만든다.
  - `pub fn with_column_sources(self, columns: &[ColumnDetail], dialect: SqlDialect) -> Self`: 키가 열 하나이고 그 테이블 열의 `source`가 `Some(ColumnSource::Identity(_))`이면 `Single`.
  - `pub fn reread_columns(&self, dialect: SqlDialect) -> Vec<usize>`.
  - `pub fn insert_row_sql(&self, values: &[(usize, &Value)], dialect: SqlDialect, zone: &dyn UtcOffsetSource) -> Result<InsertSql, EditSqlError>`. `pub struct InsertSql { pub insert: String, pub reread: Reread }`, `pub enum Reread { Returning, Select(String), Unavailable }`. `WHERE` 쓰기는 `write_where`와 같은 리터럴 규칙을 쓴다.
  - `insert_sql`은 그대로 둔다(내보내기 등이 쓰지 않으면 `insert_row_sql`이 안에서 쓴다).
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-core`, `cargo test -p dadb-driver-postgres --test edit`, `-p dadb-driver-mysql --test edit`, `-p dadb-driver-sqlite --test edit`.
- [ ] **5. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] **6. 단계 보고서**: `mydocs/working/task_104_stage1.md`
- [ ] **7. 커밋**: `Task #104: 1단계 - 넣는 문장과 다시 읽기`

---

## 2단계: 세션과 카탈로그

**파일**
- 수정: `crates/app/src/cell_edit.rs`(`SaveSql`, `SaveCheck`), `crates/app/src/session.rs`(`save`가 확인 방법을 따르고 다시 읽은 행을 답에 넣음), `crates/app/src/catalog_session.rs`(`fetch_edit_target`이 `relation_details`로 `with_column_sources`), `crates/app/src/main_view.rs`·`history_recorder.rs`(문장 글 꺼내기), `crates/app/src/fake_driver.rs`(`RETURNING` 흉내)
- 테스트: `crates/app/src/session/tests/*`, `crates/app/src/catalog_session.rs` 테스트

- [ ] **1. 실패하는 테스트 작성**
  - `save_collects_returned_rows`: `[OneRow UPDATE, ReturnsRow INSERT, Reread SELECT]` → `Saved { rows: [Some(행), Some(행)] }`, 커밋.
  - `returning_must_give_one_row`: `ReturnsRow`가 0행이나 2행 → `SaveFailure::RowsAffected { rows: Some(0|2) }`, 되돌림.
  - `reread_without_one_row_is_not_failure`: `Reread`가 0행 → 저장 성공, 그 자리 `None`.
  - `reread_error_rolls_back`: `Reread`가 에러 → `SaveFailure::Statement`, 되돌림.
  - `cancel_while_reading_returned_rows`: 행을 받는 동안 취소 → `Cancelled`, 되돌림.
  - 카탈로그: `edit_target_marks_auto_key`: 가짜 드라이버의 `relation_details`가 키 열을 `Identity`로 주면 판별한 대상이 자동 번호 키다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app session::` → 형이 없어 컴파일 실패.
- [ ] **3. 구현**
  - `pub struct SaveSql { pub sql: String, pub check: SaveCheck }`, `pub enum SaveCheck { OneRow, ReturnsRow, Reread }`. `save_script`는 `&[SaveSql]`을 받는다.
  - `SessionHandle::save(run, statements: impl Into<Arc<[SaveSql]>>)`. 답은 `Result<Saved, Box<SaveError>>`, `pub struct Saved { pub outcome: SaveOutcome, pub rows: Vec<Option<Box<[Value]>>> }`(`ReturnsRow`·`Reread` 문장마다 차례로 하나).
  - `send_save_sql`은 열 있는 결과의 행을 끝까지 받아 처음 두 행까지 든다(`Sent::Rows { count, first }`).
  - `fetch_edit_target`: 대상을 정한 뒤 `relation_details`가 `Some`이면 `with_column_sources`.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app session:: catalog_session::`
- [ ] **5. 전체 확인**: fmt, clippy, `cargo test --workspace`
- [ ] **6. 단계 보고서**: `mydocs/working/task_104_stage2.md`
- [ ] **7. 커밋**: `Task #104: 2단계 - 저장 문장의 확인 방법과 다시 읽기`

---

## 3단계: 변경 목록과 표의 새 행

**파일**
- 수정: `crates/app/src/cell_edit.rs`(`EditBuffer` 새 행), `crates/app/src/result_panel.rs`(`rows_count`, `render_td`·`render_tr`, `has_more`, 행동 `AddRow`, `Alt+Insert`, 도구 막대 버튼), `crates/app/src/result_panel/edit.rs`(`RowRef`, 편집기·NULL·되돌리기·지우기, 메뉴), `crates/app/src/query_state.rs`(글)
- 테스트: `crates/app/src/cell_edit/tests.rs`, 결과 패널 헤드리스 테스트(`crates/app/src/main_view/tests/` 또는 `result_panel` 테스트 모듈)

- [ ] **1. 실패하는 테스트 작성**
  - 순수(`cell_edit/tests.rs`): `new_rows_count_and_fit`(새 행 하나 = 한 건, `SAVE_LIMIT`), `new_row_values_and_default`(주지 않은 칸 `None`, NULL과 구별, 되돌리면 다시 `None`), `remove_new_row`, `clear_drops_new_rows`.
  - 화면: `add_row_appends_editable_row`(버튼 → 판별 → 표 끝 새 행, 첫 고칠 수 있는 칸 편집기 열림, 건수 1), `new_row_cell_shows_default`(`기본값` 글), `type_into_new_row`(Enter 적용, 값 보임), `null_and_revert_on_new_row`, `delete_new_row_removes_it`, `add_row_refused_on_read_only`(#71 까닭), `add_row_on_pinned_tab_refused`, `open_result_stops_fetching_with_new_rows`(`has_more` 거짓, 버리면 참), `alt_insert_adds_row`, `add_row_on_empty_result`(0행 결과).
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app cell_edit:: add_row` → 컴파일 실패.
- [ ] **3. 구현**
  - `EditBuffer`: `new_rows: Vec<BTreeMap<usize, Value>>`(쌓는 열 → 값). `add_row() -> usize`, `new_rows() -> usize`(수), `new_cell(ix, col, columns) -> NewCell`(`Given(&Value)`/`Default`), `set_new(ix, col, value, columns) -> bool`, `revert_new(ix, col, columns)`, `remove_new(ixs)`. `count`·`fits`·`is_empty`·`clear`가 새 행을 센다.
  - `pub(super) enum RowRef { Received(usize), New(usize) }`. 델리게이트 `shown_row(row) -> Option<RowRef>`: `row < visible_rows()`면 받은 행, 아니면 새 행. `rows_count` = 보이는 받은 행 + 새 행.
  - 칸 그리기: 새 행 칸은 준 값, 아니면 흐린 `기본값`(고칠 수 없는 열은 빈 칸). 새 행 줄은 성공색 옅게(`edit::new_tint`).
  - `has_more`에 `self.edit.buffer.new_rows() == 0`.
  - `EditIntent::AddRow`. 판별이 끝나면 새 행을 만들고 스크롤해 그 행의 첫 고칠 수 있는 칸을 고르고 편집기를 연다.
  - 편집기·`perform`·`set_in`·`editor_text`가 `RowRef`를 받는다. 새 행 칸의 읽을 종류는 `edit_kind(&Value::Null, 열 종류)`.
  - 메뉴: 편집 항목 앞에 `행 추가`. 새 행의 `행 지우기`는 바로 뺀다.
- [ ] **4. 테스트 통과 확인**: 위 테스트와 #71 셀 편집 테스트 전부(`cargo test -p dadb-app edit`).
- [ ] **5. 전체 확인**: fmt, clippy(+ `--features frame-probe`), `cargo test --workspace`
- [ ] **6. 단계 보고서**: `mydocs/working/task_104_stage3.md`
- [ ] **7. 커밋**: `Task #104: 3단계 - 표의 새 행`

---

## 4단계: 저장과 반영

**파일**
- 수정: `crates/app/src/cell_edit.rs`(`statements`가 `SaveSql`, `INSERT`를 뒤에, `saved`가 새 행 정보), `crates/app/src/result_panel/edit.rs`(`save_plan`, `save_finished`, `apply_saved`), `crates/app/src/row_view.rs`(`with_appended`), `crates/app/src/query_state.rs`(행 수 늘리기, 알림 글), `crates/app/src/main_view.rs`(답 처리)
- 테스트: `cell_edit/tests.rs`, `row_view.rs` 테스트, 화면 헤드리스 테스트

- [ ] **1. 실패하는 테스트 작성**
  - 순수: `statements_put_inserts_last`(`UPDATE`·`DELETE` 뒤 `INSERT`, 다시 읽기 `SELECT`는 그 `INSERT` 바로 뒤), `saved_lists_new_rows_with_reread`.
  - `RowView`: `with_appended`(받은 그대로, 정렬, 거른 보기 모두 새 번호가 뒤에 붙는다).
  - 화면(가짜 드라이버): `saved_new_row_is_read_back`(다시 읽은 값이 표 끝 받은 행으로 보임, 기본값 칸이 서버 값, 건수 0, 행 수 +1), `saved_new_row_stays_in_filtered_view`, `unread_new_row_is_left_out_with_notice`, `expression_column_of_new_row_is_null_with_notice`, `failed_save_keeps_new_rows`, `confirm_shows_insert_and_reread`, `delete_then_insert_same_key`.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app saved_new_row` → 실패.
- [ ] **3. 구현**
  - `EditBuffer::statements(...) -> Result<Vec<SaveSql>, EditSqlError>`: `INSERT`는 `insert_row_sql`. `Reread::Returning` → `ReturnsRow`, `Select(sql)` → `OneRow` 다음 `Reread`, `Unavailable` → `OneRow`.
  - `SavedEdits`에 `inserted: usize`(새 행 수)와 `reread: Vec<bool>`(새 행마다 다시 읽는지).
  - `apply_saved`: 다시 읽은 행을 결과 열 차례 값(`reread_columns`대로, 같은 테이블 열의 칸에 같은 값, 식 열 NULL)으로 만들어 묶음 하나로 붙인다. 보기는 `RowView::with_appended`, 상태는 행 수를 늘린다. 메모리 몫을 새 크기로 맞춘다.
  - 알림: 다시 읽지 못한 행 수, 식 열이 있으면 다시 실행하라는 글을 저장 글 뒤에 붙인다.
- [ ] **4. 테스트 통과 확인**: 위 테스트와 #71 저장 테스트 전부.
- [ ] **5. 전체 확인**: fmt, clippy, `cargo test --workspace`
- [ ] **6. 단계 보고서**: `mydocs/working/task_104_stage4.md`
- [ ] **7. 커밋**: `Task #104: 4단계 - 저장과 반영`

---

## 5단계: 측정, 문서, 최종 검토

**파일**
- 수정: `mydocs/tech/architecture.md`("셀 편집"), `mydocs/tech/roadmap.md`, `mydocs/manual/ime_checklist.md`, `scripts/check_ime.ps1`(새 행 칸 대상)
- 생성: `mydocs/working/task_104_stage5.md`

- [ ] **1. 한글 입력**: `check_ime.ps1`에 새 행 칸 대상을 더하고 자식 세션에서 돌린다(C1–C8).
- [ ] **2. 측정**(자식 세션, `main`과 번갈아): 10만 행 스크롤(휠·끌기), 콜드 스타트, 대기 메모리. 바이너리 크기.
- [ ] **3. 화면 확인**: `capture_app.ps1`로 새 행(기본값 글, 쓴 값), 확인 창, 저장 뒤 표를 찍어 본다.
- [ ] **4. 최종 검토**: 서브에이전트로 브랜치 전체를 검토하고, 고칠 것은 고치고 둘 것은 까닭을 적는다. 변이 테스트로 새 테스트가 잡는지 본다.
- [ ] **5. 전체 확인**: fmt, clippy(+ frame-probe), `cargo test --workspace`
- [ ] **6. 단계 보고서**와 **커밋**: `Task #104: 5단계 - 측정, 문서, 최종 검토`

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `mydocs/report/task_104_report.md`
- [ ] **2. 커밋**: `Task #104: 최종 보고서`
- [ ] **3. G4**: 이어서 진행 지시로 push와 PR 생성까지 간다.
- [ ] **4. push와 PR 생성**: PR 템플릿을 따르고 `closes #104`로 끝낸다.
- [ ] **5. G5**: 같은 지시로 CI 통과 뒤 머지한다.
- [ ] **6. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
