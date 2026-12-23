# Task #121 구현계획서: 셀 저장 때 남의 변경 덮어쓰기 막기

| 항목 | 값 |
|---|---|
| 이슈 | #121 |
| 브랜치 | `task/121-edit-conflict` |
| 마일스톤 | P3 |
| 수행계획서 | [task_121.md](task_121.md) |
| 작성일 | 2026-12-23 |
| 승인 | 2026-12-22 작업지시자가 Phase 3 이슈를 머지까지 이어서 진행하라고 지시했다 |

**목표:** 받은 뒤 다른 세션이 바꾼 칸은 묻지 않고 덮어쓰지 않는다.

## 공통 제약

- 읽기, 견주기, 쓰기는 저장의 한 트랜잭션(또는 저장점) 안에서 한다. 견줘서 하나라도 다르면 쓰는 문장을 하나도 보내지 않는다.
- 받은 값을 베끼지 않는다. 세션에는 결과 저장소(`ResultRows`, 묶음을 나눠 쓴다)를 넘긴다.
- 읽는 문장도 저장 문장과 같은 길(`send_save_sql`)로 보내 취소할 수 있게 한다.
- 묻는 창에서 Enter로는 아무 일도 하지 않는다. Esc와 `취소`는 변경을 그대로 둔다.

## 검토 시 주의할 점

1. 다른 세션이 같은 행의 **다른** 칸을 바꿨다. 묻지 않고 저장하고, 그 칸의 남의 변경은 남는다 → 1단계 통합 테스트
2. 수동 커밋에서 같은 칸을 두 번 잇달아 저장한다. DB가 다르게 적어 두지 않는 타입이면 묻지 않는다 → 3단계 테스트
3. 값이 NULL이던 칸, NULL로 바뀐 칸 → 1단계 테스트
4. 저장을 취소하거나 되돌린 뒤에도 변경과 받은 값이 그대로다 → 2·3단계 테스트
5. 묻는 창이 떠 있는 사이 탭의 연결을 바꾸거나 다시 실행했다. 창의 단추가 다른 결과를 고치지 않는다 → 3단계 테스트

---

## 1단계: core와 드라이버

**파일**
- 추가: `crates/core/src/edit/check.rs`(테스트 포함)
- 수정: `crates/core/src/edit.rs`, `crates/core/src/edit/sql.rs`, `crates/core/src/lib.rs`
- 테스트: `crates/drivers/{postgres,mysql,sqlite,sqlserver}/tests/edit.rs`

- [x] **1. 읽는 문장**: `EditTarget::current_sql(&self, row: &[Value], columns: &[usize], change: RowChange, dialect, zone) -> Result<String, EditSqlError>`. `RowChange::{Update, Delete}`. `SELECT <열> FROM <테이블>[ WITH (REPEATABLEREAD)] WHERE <키>[ FOR NO KEY UPDATE | FOR UPDATE]`. PostgreSQL의 `Delete`에는 잠금을 붙이지 않는다. 테스트: 네 방언의 글 전체
- [x] **2. 견주기**: `sameness(received: &Value, current: &Value) -> Sameness`. `Sameness::{Same, Different, Unknown}`
  - NaN끼리는 `Same`이다. 배열·복합 안에서도 같다
  - 소수는 끝자리 0을 빼고 견준다(`1.5` = `1.50`)
  - `Other` 값이 괄호로 싼 타입 이름뿐이면(쉼표가 없는 `(…)`) 한쪽이라도 그러면 `Unknown`이다
- [x] **3. 드라이버 통합 테스트**(DB마다): 받은 행을 다시 읽으면 모든 열이 `Same`이다(그 DB의 편집할 수 있는 타입을 담은 행). 다른 세션이 바꾸면 그 칸만 `Different`다. 읽은 뒤에는 다른 세션의 `UPDATE`가 기다린다(SQLite는 우리 쓰기나 그쪽 쓰기가 실패한다)
- [x] **4. 단계 보고서, 커밋**: `Task #121: 1단계 - 지금 값 읽고 견주기`

## 2단계: 세션

**파일**: `crates/app/src/cell_edit.rs`, `crates/app/src/session.rs`, `crates/app/src/fake_driver.rs`, `crates/app/src/history_recorder.rs`, `crates/app/src/query_state.rs`, `crates/app/src/diagnostics/error_kind.rs`

- [x] **1. 확인 목록**: `SaveStatements`에 `checks: Vec<RowCheck>`. `RowCheck { row: usize, columns: Vec<usize>, sql: String }`. 고친 행은 고친 칸, 지울 행은 `reread_columns`다. 새 행은 없다
- [x] **2. 저장**: `SessionHandle::save(run, SaveJob)`. `SaveJob { checks, rows: ResultRows, statements }`. 감싸는 문장 → 확인 모두 → (모두 같으면) 쓰기 → 닫는 문장
- [x] **3. 답**: `SaveFailure::Conflict(Vec<RowConflict>)`. `RowConflict { row: usize, found: FoundRow }`, `FoundRow::{Missing, Changed(Vec<(usize, Value)>)}`(결과 열과 지금 값)
- [x] **4. 기록과 로그**: 실행 기록에는 쓰는 문장만 남기고 결과는 실패로 둔다. 로그의 에러 이름은 `conflict`다
- [x] **5. 테스트**: 다르면 쓰는 문장이 하나도 나가지 않는다. 여러 행의 다른 칸을 모두 모은다. 읽는 동안 취소하면 되돌린다. 저장점 안에서는 저장점까지만 되돌린다
- [x] **6. 단계 보고서**. 커밋은 3단계와 함께 한다(세션의 저장 함수가 바뀌면 화면도 바뀌어야 컴파일된다)

## 3단계: 화면

**파일**
- 추가: `crates/app/src/conflict_dialog.rs`, `crates/app/src/main_view/tests/edit_conflict.rs`
- 수정: `crates/app/src/result_panel/edit.rs`, `crates/app/src/main_view.rs`, `crates/app/src/confirm_dialog.rs`

- [x] **1. 묻는 창**: 바뀐 칸마다 한 줄(키, 열, 받은 값, 지금 값, 내 값). 창보다 길면 목록 안에서 굴린다. 단추 `취소`, `지금 값으로`, `덮어쓰기`. 찾지 못한 행뿐이면 `취소`, `변경 버리기`
- [x] **2. 받아들이기**: `ResultPanel::settle_conflict(run, mine: Mine)`. 지금 값을 받은 값 자리에 넣는다. `Mine::Drop`이면 그 칸의 변경과 지울 표시를 뺀다. 찾지 못한 행의 변경은 어느 쪽이든 뺀다
- [x] **3. 덮어쓰기**: 이어서 바로 저장한다. 또 다르면 다시 묻는다. 남은 변경이 없으면 보내지 않는다
- [x] **4. 앞서 저장한 칸**: 패널이 저장한 칸을 기억하고, 그 칸이 다르다고 나오면 창에 `앞서 저장한 값을 DB가 다르게 적었을 수 있다`를 보인다
- [x] **5. 견줄 수 없는 칸**: 저장 확인 창에 `N칸은 그사이 바뀌었는지 볼 수 없다`. 확인 창에는 쓰는 문장만 보이고, 먼저 지금 값을 읽어 견준다는 것을 한 줄로 알린다
- [x] **6. 테스트, 단계 보고서, 커밋**: `Task #121: 2·3단계 - 견준 뒤 저장과 묻는 창`

## 4단계: 확인과 문서

- [x] **1. 실제 앱**(자식 세션): 앱에서 고치는 동안 `psql`로 같은 칸을 바꾸고 저장 → 창 → 두 단추. 밝은·어두운 화면
- [x] **2. 측정**: 콜드 스타트, 메모리, 스크롤을 앞 이슈의 빌드와 견준다. 1,000건 저장 시간을 앞 이슈의 빌드와 견준다
- [x] **3. 전체 확인**: fmt, clippy(측정용 빌드 포함), `cargo test --workspace`
- [x] **4. 문서, 단계 보고서, 커밋**: `Task #121: 4단계 - 확인과 문서`

## 마무리: 최종 보고서와 PR

- [ ] 최종 검토 → 최종 보고서 → Linux → push와 PR(`closes #121`) → CI → 머지
