# Task #67 구현계획서: 결과 필터

| 항목 | 값 |
|---|---|
| 이슈 | #67 |
| 브랜치 | `task/67-result-filter` |
| 마일스톤 | P2 |
| 수행계획서 | [task_67.md](task_67.md) |
| 작성일 | 2026-12-12 |
| 승인 | 2026-12-12 작업지시자의 이어서 진행 지시("…계속 머지를 해가면서 쭉 진행해줘")로 진행한다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).

**목표:** 받은 결과를 열 조건으로 거르고, 복사·CSV·정렬이 보이는 행을 따르게 하며, 결과 표·CSV의 P1 남은 일 11개를 고친다.

## 공통 제약

- 거르기는 값을 옮기지 않고 보일 행 번호(`Vec<u32>`, 보이는 행 → 받은 행)만 만든다. 받은 묶음은 `Arc`로 나눠 가진다(`ResultRows::clone`).
- 판정 로직은 core 순수 함수다(CLAUDE.md 8절). 앱은 부르기만 한다.
- 정렬·거르기 작업은 백그라운드 실행기에서 하고 번호로 늦은 결과를 버린다.
- 거른 동안과 정렬한 동안은 다음 묶음을 받지 않는다(`has_more`).
- 문구는 `query_state.rs`의 순수 함수·상수로 둔다(화면 테스트가 같은 글을 읽는다).
- 새 의존성은 없다.
- 상태는 `bool` 대신 enum으로 든다(23-4).

## 검토 시 주의할 점

- NULL은 `NULL` 조건에만 맞는다. `≠`·`포함 안 함`에서 NULL 행이 보이면 틀린 것이다(1단계).
- 수 비교: `Int` 9007199254740993과 `9007199254740993`이 같아야 한다(실수로 바꾸면 틀린다). `Decimal` `1.10`과 `1.1`이 같다(1단계).
- `timestamptz` 글자는 PC 시간대 오프셋을 붙인다. 백그라운드 작업은 자기 `pc_time_zone()`을 만든다(1·2단계).
- 거른 결과에서 선택·값 패널·레코드 보기의 앞뒤 행은 보이는 행 수 안에서 움직인다(2단계).
- 거르기 전에 요청한 묶음이 거른 뒤에 오면 붙이고 다시 거른다. 붙인 행이 거르지 않은 채 보이면 안 된다(2단계).
- 열을 옮기면 거르기 칩은 열 이름을 그대로 보인다(조건은 결과 열 번호로 든다)(3단계).
- 열린 결과 CSV: 이어 받은 묶음에도 거르기를 적용한다. 정렬은 지금처럼 반영하지 않는다(4단계).
- 다시 실행 직후 끝난 내보내기 알림이 새 실행의 알림을 지우지 않는지(4단계).
- 한글 입력: 값 칸에서 한글 조합 중 Enter로 조건을 더하면 마지막 글자까지 들어가야 한다(5단계).

---

## 1단계: core 거르기

**파일**
- 생성: `crates/core/src/filter.rs`(+ 테스트 `crates/core/src/filter/tests.rs`)
- 수정: `crates/core/src/lib.rs`(내보내기), `crates/core/src/value/order.rs`(`Decimal` 글자 비교를 crate 안에 공개), `crates/core/src/value/nested.rs`(23-7)

- [ ] **1. 실패하는 테스트 작성**
  - `FilterOp` 열 가지의 맞음·안 맞음: 글자(`=` 대소문자 가림, `포함` 대소문자 안 가림, 한글), 수(`Int`·`Float`·`Decimal` 섞임, `1`과 `1.00`, 2^53+1), 날짜·시각(앞부분만 넣은 `≥`), `timestamptz`(오프셋 글자), 바이트(`\x..`), 배열, 불린
  - NULL은 `NULL`에만 맞는다(`≠`, `포함 안 함` 포함)
  - 수 열 비교 조건에 수가 아닌 글자 → `FilterError::NotNumber`, 값이 필요한 조건에 빈 글자 → `FilterError::Empty`
  - `filter_order`: 받은 순서·정렬 순서를 따라 맞는 행만, 여러 조건 AND, 조건이 없으면 순서 그대로
  - 23-7: 배열 원소 `e\u{301}`가 자르는 자리에 걸리면 `é` 전체가 남거나 전체가 빠진다
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core filter` (컴파일 에러)
- [ ] **3. 구현**
  - `pub enum FilterOp { Equal, NotEqual, Contains, NotContains, Less, LessOrEqual, Greater, GreaterOrEqual, IsNull, IsNotNull }`, `FilterOp::ALL`, `label()`, `needs_operand()`
  - `pub struct RowFilter { col, op, operand: Box<str>, lower: Box<str>(포함용), number: Option<…>(수로 읽힌 값) }`, `RowFilter::new(col, op, operand, kind) -> Result<Self, FilterError>`, 접근자
  - `pub struct FilterScratch`(행마다 할당하지 않으려고 되쓰는 버퍼) + `RowFilter::matches(&self, &Value, &mut FilterScratch, zone) -> bool`
  - `pub fn filter_order(rows: &ResultRows, filters: &[RowFilter], order: Option<&[u32]>, zone) -> Vec<u32>`
  - `nested.rs` `Bounded`: 한도에서 멈출 때 다음 글자가 앞 글자와 한 묶음이면(결합 문자, 한글 자모) 마저 쓴다
  - 측정 테스트 `filter_100k_rows_time`(`#[ignore]`, release): 정수 `>`, 글자 `=`, 글자 `포함`, numeric `≥`, 정렬 순서와 함께
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-core`
- [ ] **5. 전체 확인**: fmt, clippy, `cargo test --workspace`
- [ ] **6. 측정**: `cargo test -p dadb-core --release -- --ignored filter_100k_rows_time --nocapture`
- [ ] **7. 단계 보고서**: `mydocs/working/task_67_stage1.md`
- [ ] **8. 커밋**: `Task #67: 1단계 - core 거르기`

## 2단계: 결과 표에 거르기와 표 다듬기

**파일**
- 생성: `crates/app/src/row_view.rs`(보일 행 갈래 `RowView { Received, Sorted(Vec<u32>), Filtered(Vec<u32>) }`와 보이는 행 → 받은 행)
- 수정: `crates/app/src/result_panel.rs`, `crates/app/src/query_state.rs`(문구), `crates/app/src/main.rs`(모듈)
- 테스트: `crates/app/src/main_view/tests/filter.rs`(새), `result_panel.rs` 단위 테스트

- [ ] **1. 실패하는 테스트 작성**
  - delegate 단위: 거르면 행 수가 맞는 행 수, 거르고 정렬, 늦은 작업 버림, 거른 뒤 붙은 행은 다시 거를 때까지 보이지 않음
  - 화면: 거르는 중 안내, 거른 결과의 탭 안내(받은 N행 중 M행), 거른 동안 이어 받지 않음과 풀면 이어 받음, 거르기 전 요청한 묶음 합치기, 새 실행이 거르기를 풂, 셀·행·열 복사가 보이는 행(열 복사는 끝난 뒤 클립보드), Ctrl+End·Ctrl+Home(마지막 행에 가면 다음 묶음), 새 실행 뒤 정렬 아이콘이 처음(23-5), 새 실행 뒤 선택 풀림(23-3), 값 패널 앞뒤 행이 보이는 행 안
- [ ] **2. 테스트 실패 확인**
- [ ] **3. 구현**
  - delegate: `row_order`·`sort_pending`·`sorting`을 `view: RowView`, `job: ViewJob { Idle, Running { generation, task } }`로. `filters: Arc<[RowFilter]>`. `set_filters`, `refresh_view`(정렬·거르기 작업), `rows_count`·`received_row`·`has_more`가 갈래를 따른다
  - 작업: `ViewJob` 명세(받은 행, 정렬, 조건, 번호)를 백그라운드에서 `sorted_order` → `filter_order`
  - 탭 안내: `filtered_text(shown, received, more)`, `FILTERING_TEXT`
  - 복사: 보이는 행. 열 복사는 `cx.background_executor()`에서 글자를 만들고 클립보드에 넣는다. 그동안 `열을 복사하는 중…`
  - `ResultPanel` 키: `ctrl-end` → `LastRow`, `ctrl-home` → `FirstRow`(macOS `cmd-`)
  - `column_width(TimeTz)` 넓히기(21-7)
  - `LiveExport.requested`를 enum으로(23-4)
- [ ] **4. 테스트 통과 확인**
- [ ] **5. 전체 확인**
- [ ] **6. 단계 보고서**: `mydocs/working/task_67_stage2.md`
- [ ] **7. 커밋**: `Task #67: 2단계 - 결과 표 거르기와 표 다듬기`

## 3단계: 거르기 줄과 메뉴

**파일**
- 생성: `crates/app/src/result_filter.rs`(거르기 줄 뷰 `FilterBar`)
- 수정: `crates/app/src/result_panel.rs`, `crates/app/src/query_state.rs`
- 테스트: `crates/app/src/main_view/tests/filter.rs`

- [ ] **1. 실패하는 테스트 작성**
  - 상태 줄 `거르기` 단추와 Ctrl+F가 줄을 연다(값 칸에 포커스). 열 고르기 처음 값은 고른 셀의 열
  - 열·조건을 고르고 값을 넣어 `더하기`(Enter)하면 칩이 생기고 표가 걸러진다. 칩 ×로 빼고, `닫기`는 모두 풀고 줄을 닫는다
  - `NULL` 조건에서는 값 칸을 쓸 수 없다
  - 수 열 비교에 글자 → 알림, 조건을 만들지 않음
  - 우클릭 `이 값으로 거르기`·`이 값 빼고`·`NULL만`·`거르기 풀기`
  - 열을 옮겨도 칩은 같은 열 이름. 결과 탭을 바꾸면 그 탭의 칩
  - 한글 값으로 거르기
- [ ] **2. 테스트 실패 확인**
- [ ] **3. 구현**: `FilterBar`(열 `Select`(찾기), 조건 `Select`, 값 `Input`(`aria_label` `거르기 값`), 칩, 알림), `FilterBarEvent { Add, Remove, Clear }`, 결과 패널이 받아 delegate에 건다. 표 열 목록은 결과·열 순서가 바뀌면 다시 채운다
- [ ] **4~5. 테스트와 전체 확인**
- [ ] **6. 단계 보고서**: `mydocs/working/task_67_stage3.md`
- [ ] **7. 커밋**: `Task #67: 3단계 - 거르기 줄과 메뉴`

## 4단계: CSV

**파일**
- 수정: `crates/app/src/csv_export.rs`, `crates/app/src/result_panel.rs`, `crates/app/src/query_state.rs`
- 테스트: `csv_export.rs` 단위 테스트, `main_view.rs`의 CSV 화면 테스트

- [ ] **1. 실패하는 테스트 작성**
  - 닫힌 결과: 거르고 정렬한 표를 내보내면 보이는 행만 보이는 순서로
  - 열린 결과: 받은 행 중 맞는 행 + 이어 받은 묶음 중 맞는 행만, 알림 문구
  - 23-2: 같은 이름으로 두 번 내보내면 `.part`가 다르다(쓰는 작업 단위 테스트)
  - 23-1: 닫힌 결과를 쓰는 중에 창을 닫으면 `.part`가 남지 않는다
  - 36-1: 파일을 끝내는 중에 다시 실행하면 끝난 뒤 `CSV로 N행을 내보냈다`를 알린다
- [ ] **2. 테스트 실패 확인**
- [ ] **3. 구현**
  - `ToWriter::Rows { rows, view: RowView }`, `start(…, filters)`가 `Received` 행과 이어 받은 묶음에 거르기를 적용
  - `part_path(path, tag)`: `{이름}.{프로세스}-{번호}.part`
  - `ResultPanel`이 쓰는 중인 모든 `.part`를 든다(`discard_export`가 모두 지운다)
  - 다시 실행·연결 바꾸기 때 `ExportFinishing` 내보내기는 진행을 계속 받아 끝나면 알린다
  - 문구: `closed_export_text`·`Exported` 상태에 거른 행만 썼다는 표시
- [ ] **4~5. 테스트와 전체 확인**
- [ ] **6. 단계 보고서**: `mydocs/working/task_67_stage4.md`
- [ ] **7. 커밋**: `Task #67: 4단계 - 거른 결과 CSV와 내보내기 다듬기`

## 5단계: 실제 앱 확인과 측정

**파일**
- 수정: `scripts/check_ime.ps1`(거르기 값 칸), 측정용 스위치가 필요하면 `crates/app/src/scroll_probe.rs`
- 문서: `mydocs/working/task_67_stage5.md`

- [ ] **1. 한글 입력**: `run_in_child.ps1 scripts/check_ime.ps1`(연결 없이와 연결해서). 거르기 값 칸 C1~C8
- [ ] **2. 화면 캡처**: 거르기 줄, 칩, 우클릭 메뉴, 탭 안내, `timetz` 열 너비(밝게·어둡게)
- [ ] **3. 메모장 붙여 넣기(23-8)**: 자식 세션에서 셀·행 복사 → 메모장에 붙여 넣어 글을 읽는다
- [ ] **4. 10만 행 스크롤**: release `frame-probe`를 이 브랜치와 `main`으로 각각 만들고 자식 세션에서 번갈아 잰다(S1·S2·S3). 원래 세션의 다른 프로세스 CPU를 재기 전에 적는다
- [ ] **5. 10만 행 거르기 시간**: 1단계 측정 테스트 다시(release), 실제 앱에서 거르기 시작 → 결과까지
- [ ] **6. 단계 보고서와 커밋**: `Task #67: 5단계 - 실제 앱 확인과 측정`

## 6단계: 문서와 최종 검토

**파일**
- 수정: `mydocs/tech/architecture.md`("결과 표"에 거르기, CSV), `mydocs/tech/roadmap.md`, `mydocs/manual/gpui_guide.md`(배운 것), `mydocs/manual/ime_checklist.md`(거르기 값 칸)

- [ ] **1. 문서**
- [ ] **2. 최종 검토**: 바뀐 코드를 처음부터 다시 읽고 결함을 고친다(서브에이전트 검토 포함)
- [ ] **3. 단계 보고서와 커밋**: `Task #67: 6단계 - 문서와 최종 검토`

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `mydocs/report/task_67_report.md`
- [ ] **2. 커밋**: `Task #67: 최종 보고서`
- [ ] **3. push와 PR 생성**: PR 템플릿을 따르고 `closes #67`로 끝낸다
- [ ] **4. CI 통과 확인 뒤 머지**: 작업지시자가 머지까지 이어서 하라고 지시했다. `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
