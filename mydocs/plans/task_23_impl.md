# Task #23 구현계획서: 결과 표 기능

| 항목 | 값 |
|---|---|
| 이슈 | #23 |
| 브랜치 | `task/23-result-table-features` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_23.md](task_23.md) |
| 작성일 | 2026-11-26 |
| 승인 | 2026-11-26 (G2, "진행". 실행 방식: 이 세션에서 직접 실행(AI 추천안)) |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).

**목표:** 결과 표에 정렬, 열 옮기기, 복사, CSV 내보내기, 결과 탭, 결과 표의 Ctrl+Enter, 접근성 라벨을 수행계획서 3절대로 넣고, #7·#9의 남은 일을 끝낸다.

**구성**
- 1단계: core 순수 함수(정렬 비교, 자르지 않은 글자, 탭 구분·CSV 칸, 셀 표시 고치기, 묶음 나눠 갖기). 화면은 그대로다.
- 2단계: 결과 탭. 세션이 앞 문장의 결과를 보내고, 결과 패널이 탭을 둔다.
- 3단계: 정렬, 열 옮기기, 열 너비 글자 수(#7 M-3), 다음 묶음 테스트(#9 M-6)
- 4단계: 복사, 우클릭 메뉴, 결과 표의 Ctrl+Enter, 접근성 라벨
- 5단계: CSV 내보내기
- 6단계: 실제 앱 확인, 측정, 문서

**도구:** Rust 1.96(stable, MSVC), gpui-kit 0.10.0(gpui-pre 0.3.12, gpui-component 0.10.0), unicode-segmentation 1.13, Docker(`postgres:18-alpine`), PowerShell 7, git, gh

## 공통 제약

- Rust stable, edition 2024. `gpui-kit = "=0.10.0"`을 올리지 않는다.
- **새 의존성은 `unicode-segmentation` 하나다.** 워크스페이스 `Cargo.toml`에 `unicode-segmentation = "1.13"`을 두고 core만 쓴다. `Cargo.lock`의 기존 `1.13.3`을 그대로 써야 한다(새 패키지가 받아지면 멈추고 보고한다). 실행 파일 크기는 1단계와 6단계에서 기록한다. CSV는 크레이트 없이 만든다(수행계획서 4.5절).
- **core는 순수하다.** 정렬 비교, 글자 만들기, CSV 칸은 core에 두고 DB 없이 테스트한다. 파일 I/O와 클립보드는 app에 둔다. app은 드라이버 크레이트를 직접 쓰지 않는다.
- **핫패스**(`render_td`, `display_text`)에는 셀마다 할당을 더하지 않는다. 순서 배열은 인덱스를 한 번 거치기만 한다.
- **고정 이름** (core 것은 모두 `dadb_core`에서 내보낸다)

  | 항목 | 이름 |
  |---|---|
  | 정렬 방향 | `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum SortDirection { Ascending, Descending }` (core `result.rs`) |
  | 값 비교 | `pub fn compare_values(a: &Value, b: &Value) -> std::cmp::Ordering` (core 새 파일 `value/order.rs`). 오름차순 기준이고 NULL이 가장 크다 |
  | 정렬 순서 | `ResultRows::sorted_order(&self, col: usize, direction: SortDirection) -> Vec<u32>`. 보이는 행 → 받은 행 번호. 안정 정렬. `col`이 범위 밖이면 받은 순서(`0..n`) |
  | 자르지 않은 글자 | `Value::write_plain(&self, out: &mut String, zone: &dyn UtcOffsetSource)`. NULL은 아무것도 쓰지 않는다. 제어 문자를 바꾸지 않는다. 그 밖은 `display_text`와 같은 모양(불린 `true`/`false`, 바이트 `\x…` 전체, `TimestampTz`는 `zone`) |
  | 칸 나누기 | `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum TextTable { Tsv, Csv }` (core 새 파일 `export.rs`). `fn separator(self) -> char`(`'\t'`/`','`), `fn line_end(self) -> &'static str`(`"\n"`/`"\r\n"`) |
  | 칸 쓰기 | `pub fn write_field(out: &mut String, value: &Value, table: TextTable, zone: &dyn UtcOffsetSource)`, `pub fn write_name(out: &mut String, name: &str, table: TextTable)`. 감싸는 규칙은 1단계 |
  | BOM | `pub const CSV_BOM: &str = "\u{feff}";` |
  | 묶음 나눠 갖기 | `ResultRows`의 묶음을 `Vec<Arc<ResultChunk>>`로 둔다. `ResultRows::clone`은 값을 복사하지 않는다(문서 주석에 적는다). 공개 함수 시그니처는 그대로다 |
  | 앞 결과 이벤트 | `SessionEvent::Earlier { run: RunId, index: usize, result: EarlierResult }`, `pub enum EarlierResult { Rows { columns: Arc<[ColumnInfo]>, chunk: Option<ResultChunk>, truncated: bool }, Dropped }` (app `session.rs`) |
  | 실행 명령 | `SessionHandle::execute(&self, run: RunId, statements: Vec<String>, first: ChunkLimit, earlier: usize)`. `earlier`는 탭을 줄 앞 결과의 최대 수 |
  | 탭 상수 | app `query_state.rs`: `pub const EARLIER_TABS: usize = 19;` 문서 주석 "앞 결과 19개와 마지막 결과 하나로 탭 20개(수행계획서 3.6절). 앞 탭은 묶음 하나(최대 4 MB)를 들고 있어 최악 80 MB다." |
  | 탭 이름 | app `query_state.rs`: `pub fn tab_label(index: usize, sql: &str) -> String`. `{index + 1}: {앞부분}`. 공백 문자(줄바꿈 포함)를 이어 붙은 것끼리 공백 하나로 줄이고, 30 글자 묶음(grapheme)을 넘으면 30에서 자르고 `…`를 붙인다 |
  | 탭 | app `result_panel.rs`: `struct ResultTab { table: Entity<TableState<ResultTableDelegate>>, label: SharedString, truncated: bool }`, `enum ShownTab { Earlier(usize), Live }` |
  | 표 상태 이름 | delegate 필드 `row_order: Option<Vec<u32>>`, `col_order: Vec<usize>`(보이는 열 → 결과 열), `sort: Option<(usize, SortDirection)>`(결과 열 번호) |
  | 셀 글자 | delegate의 고유 함수 `cell_text`를 `display_cell(&self, row: usize, col: usize) -> Option<String>`로 바꾼다(#7 M-8). 인자는 보이는 행·열 번호다 |
  | 동작 | `gpui_kit::actions!(result_panel, [RunFromResults, CopySelection, CopyWithHeaders, ExportCsv]);`. `pub fn bind_keys(cx: &mut App)`가 `"secondary-enter"` → `RunFromResults`, `"secondary-c"` → `CopySelection`을 키 문맥 `"ResultPanel"`에 묶는다. `main.rs`의 앱 초기화에서 부른다 |
  | 실행 요청 | `ResultPanel`이 `sql_editor::RunRequested`를 낸다(`EventEmitter<RunRequested>`). `MainView`가 받아 에디터의 글자와 선택 영역으로 `request_run`을 부른다 |
  | CSV 파일 | app 새 파일 `src/csv_export.rs`. 5단계 "만드는 것" |
  | 새 실행 상태 | `QueryState::Exporting { run: RunId, received: usize, written: usize }`, `QueryState::Exported { shown: usize, written: usize, sorted: bool }`, `QueryState::ExportFailed { message: String, received: usize }` |
  | 화면 id | 상태 줄 `query-status`(그대로), 탭 안내 `tab-status`, 알림 `result-notice`, 내보내기 버튼 `export-csv`, 탭 줄 `result-tabs` |

- **화면 문구** (그대로 쓴다. app 안내 문구는 해라체다. 수행계획서 3절의 합니다체 예시는 이 표대로 해라체로 쓴다)

  | 쓰는 곳 | 문구 |
  |---|---|
  | 받은 행만 정렬(`tab-status`) | `받은 {n}행만 정렬했다. 원래 순서로 돌리면 이어 받는다` |
  | 앞 탭(`tab-status`) | 다 받음 `{rows}행 × {cols}열`, 다 받지 않음 `처음 {rows}행만 받았다(나머지는 받아서 버렸다) · {cols}열` |
  | 넘친 결과(`query-status` 뒤) | ` · 결과 {k}개는 탭 상한({EARLIER_TABS + 1}개)을 넘어 버렸다` |
  | 복사(`result-notice`) | `셀을 복사했다`, `행을 복사했다`, `열을 복사했다({n}행)`. 고른 것이 없으면 `복사할 셀, 행, 열을 먼저 고른다` |
  | 내보내는 중(`query-status`) | `CSV로 내보내는 중… {written}행` |
  | 이어 받아 내보냄(`query-status`) | `CSV로 {written}행을 내보냈다(표에는 {shown}행)`. 정렬했으면 뒤에 ` · 정렬은 반영하지 않았다` |
  | 내보내기 실패, 열린 결과(`query-status`) | `CSV를 쓰지 못했다: {원인}. 남은 행은 받아서 버린다` |
  | 닫힌 결과 내보냄(`result-notice`) | 다 받음 `CSV로 {n}행을 내보냈다`, 다 받지 않음 `받은 {n}행만 CSV로 내보냈다` |
  | 내보내기 실패, 닫힌 결과(`result-notice`) | `CSV를 쓰지 못했다: {원인}` |
  | 내보내기 취소(`result-notice`) | `CSV 내보내기를 취소했다. 파일은 남기지 않았다` |
  | 저장 창 중 결과 바뀜(`result-notice`) | `결과가 바뀌어 CSV로 내보내지 않았다` |
  | 표 이름(접근성) | `쿼리 결과` |
  | 버튼·메뉴 | 버튼 `CSV로 내보내기`, 메뉴 `복사`, `머리글과 함께 복사`, `CSV로 내보내기…` |
  | 저장 창 기본 이름 | `result_{YYYYMMDD}_{HHMMSS}.csv`(PC 시각) |

  행 수에는 지금처럼 천 단위 쉼표를 넣는다(`with_commas`). `{원인}`은 `std::io::Error`의 `Display`다.
- **확인 명령**
  - 단계마다 커밋 전에 통과한다: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`(Docker 필요)
  - app을 고친 단계는 `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`도 통과한다.
  - 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령))를 실행한다.
- **커밋**: `Task #23: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 같은 커밋에 넣는다.

## 검토 시 주의할 점

1. **정렬한 채 묶음이 오거나 다시 실행할 때**: 정렬 전에 요청한 묶음이 정렬 뒤에 오면 붙이고 다시 정렬해야 한다. 다시 실행하면 정렬과 열 순서가 풀려야 한다. 옛 순서 배열이 새 결과에 남으면 범위 밖 행을 찾는다. → 3단계 `chunk_requested_before_sort_is_merged`, `new_run_clears_sort_and_column_order`
2. **아주 긴 값(1 MB 문자열)의 복사와 CSV**: 화면과 달리 자르지 않고 전부 써야 한다. → 1단계 `write_plain_keeps_whole_long_text`, 4단계 `ctrl_c_copies_selected_cell_full_value`
3. **같은 이름의 파일이 이미 있는 곳으로 내보낼 때**: OS 저장 창이 덮어쓰기를 묻고, 이름 바꾸기는 기존 파일을 바꿔야 한다. 실패하면 `.part`를 지워야 한다. → 5단계 `finish_replaces_existing_file`
4. **내보내는 중에 창을 닫을 때**: 창 닫기는 지금처럼 취소를 보낸다. 쓰던 `.part`는 남기지 않는다. → 5단계 `closing_during_export_removes_part_file`
5. **탭 이름에 줄바꿈, 긴 문장, 결합 문자가 있을 때**: 탭 줄이 여러 줄이 되거나 글자 중간에서 잘리면 안 된다. → 2단계 `tab_label_collapses_whitespace_and_cuts_at_graphemes`

---

## 1단계: core 순수 함수

**파일**
- 수정: 워크스페이스 `Cargo.toml`, core `Cargo.toml`, `src/lib.rs`, `src/value.rs`, `src/result.rs`
- 생성: core `src/value/order.rs`, `src/export.rs`
- 테스트: 같은 파일의 `#[cfg(test)] mod tests`
- 생성: `mydocs/working/task_23_stage1.md`

**다른 단계와 주고받는 것** (만드는 것): 공통 제약의 `SortDirection`, `compare_values`, `ResultRows::sorted_order`, `Value::write_plain`, `TextTable`, `write_field`, `write_name`, `CSV_BOM`, 묶음 나눠 갖기.

**규칙**
- **비교**(`compare_values`): 변형 순위로 먼저 가르고 같은 변형끼리 비교한다. 순위는 `Bool, Int, Float, Decimal, Text, Json, Bytes, Uuid, Date, Time, TimeTz, Timestamp, TimestampTz, Interval, Inet, Array, Range, Multirange, Composite, Other`, 그리고 `Null`이 맨 뒤다. 서로 다른 수 변형(`Int`와 `Decimal`)도 순위로만 가른다. 한 열에 섞이는 것은 특수 값뿐이고, 섞어서 수로 비교하면 근삿값 때문에 전순서가 깨질 수 있어서다.
  - `Float`: NaN끼리 같고 NaN이 가장 크다. `-0.0 == 0.0`
  - `Decimal`: 문자열을 수로 비교한다(부호, 정수부 자릿수, 정수부, 소수부. 앞 0과 끝 0은 무시한다). 순서는 `-Infinity` < 수 < `Infinity` < `NaN` < 수로 읽지 못하는 글자다(PostgreSQL과 같게 `NaN`을 모든 수보다 크게 둔다). 읽지 못하는 글자끼리는 글자 순서다.
  - `Text`, `Json`, `Other`: `str` 비교(코드 포인트 순서). `Bytes`, `Uuid`: 바이트 비교. 날짜·시각: 안의 수. `TimestampTz`: 시점. `TimeTz`: UTC로 바꾼 시각, 같으면 오프셋. `Interval`: 월을 30일로 친 전체 길이(PostgreSQL과 같다). `Inet`: 주소 종류(v4 < v6), 주소 바이트, 접두어 길이
  - `Array`, `Range`, `Multirange`, `Composite`: `write_output_text`로 만든 글자의 순서. `sorted_order`가 이런 열을 정렬할 때는 행마다 글자를 한 번만 만들어 두고 비교한다.
- **`sorted_order`**: 열의 값 참조를 `(행 번호, &Value)`로 한 번 모은 뒤 `sort_by`(안정)로 정렬한다. `Descending`은 비교를 뒤집는다. 그래서 NULL은 오름차순에서 맨 뒤, 내림차순에서 맨 앞이다.
- **감싸기**(`write_field`, `write_name`): `Tsv`는 글자에 `\t`, `\n`, `\r`, `"`가 있으면, `Csv`는 `,`, `"`, `\n`, `\r`가 있으면 `"`로 감싸고 안의 `"`는 `""`로 쓴다. NULL은 빈 칸이다(감싸지 않는다).
- **셀 표시**(`display_str`, 수행계획서 3.9절)
  - 글자 수는 글자 묶음(grapheme cluster)으로 센다. `max_chars`개 묶음을 넘으면 거기서 자르고 `…`를 붙인다. 묶음 반복은 앞에서부터만 읽어, 긴 값 전체를 훑지 않는다.
  - 제어 문자(`char::is_control`)와 U+2028, U+2029는 공백 하나로 바꾼다.
  - U+202A–U+202E, U+2066–U+2069는 쓰지 않는다(개수에도 넣지 않는다).

- [ ] **1. 실패하는 테스트 작성**
  - `value/order.rs`
    - `nulls_sort_last_ascending_first_descending`: 값 `[Int(2), Null, Int(1)]`의 `sorted_order(Ascending)` → `[2, 0, 1]`, `Descending` → `[1, 0, 2]`
    - `numbers_compare_by_value`: `Decimal("10") > Decimal("9.5")`, `Decimal("-1.50") == Decimal("-1.5")`, `Decimal("0.010") == Decimal(".01")`, `Decimal`끼리 `"-Infinity"` < `"-123"` < `"Infinity"` < `"NaN"` < `"1e"`(읽지 못함), `Float(NaN) > Float(f64::INFINITY)`, `Float(-0.0) == Float(0.0)`
    - `mixed_variants_sort_by_rank`: 한 열에 `Date`와 `Other("infinity")`, `Null`이 섞이면 날짜들 → `Other` → `Null` 순서다. 비교가 전순서인지 세 값의 모든 순열로 확인한다(반대칭, 추이).
    - `text_sorts_by_code_point`: `["b", "B", "가", "a"]` → `["B", "a", "b", "가"]`
    - `equal_values_keep_received_order`: `[Int(1), Int(1), Int(0)]` 오름차순 → `[2, 0, 1]`
    - `interval_and_timetz_follow_postgres`: `'1 mon'` == `'30 days'`, `12:00+09` < `12:00+00`(UTC 03:00 < 12:00)
  - `export.rs`
    - `tsv_quotes_tabs_newlines_and_quotes`: `"a\tb"` → `"\"a\tb\""`, `"say \"hi\""` → `"\"say \"\"hi\"\"\""`, `"a,b"` → `"a,b"`, `Null` → `""`
    - `csv_quotes_commas_and_newlines`: `"a,b"` → `"\"a,b\""`, `"줄\n바꿈"` → `"\"줄\n바꿈\""`, `"a\tb"` → `"a\tb"`, 열 이름 `"x,y"` → `"\"x,y\""`
    - `line_ends`: `Tsv` `"\n"`, `Csv` `"\r\n"`
  - `value.rs`
    - `write_plain_keeps_whole_long_text`: 1 MB(1,048,576자) `Text`의 `write_plain` 결과가 원래 글자와 같다. `"a\tb\nc"`도 그대로다. `Null`은 빈 글자, `Bool(true)`는 `"true"`, `Bytes([0x0a, 0xff])`는 `"\\x0aff"`
    - `display_keeps_combining_marks_with_base`: `"e\u{301}"`를 10번 이은 값, `max_chars` 3 → `"e\u{301}e\u{301}e\u{301}…"`
    - `display_keeps_nfd_hangul_whole`: NFD `"\u{1112}\u{1161}\u{11AB}"`("한")을 10번 이은 값, `max_chars` 3 → 묶음 3개와 `…`(`char` 10개)
    - `display_replaces_line_separators`: `"a\u{2028}b\u{2029}c"` → `"a b c"`
    - `display_drops_bidi_controls`: `"abc\u{202E}def"` → `"abcdef"`, `"\u{2066}x\u{2069}"` → `"x"`
  - `result.rs`
    - `clone_shares_chunks`: 묶음 둘을 붙인 저장소를 `clone`한 뒤 두 저장소의 `cell(1500, 0)`이 같은 주소(`std::ptr::eq`)다
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core`. 새 이름은 컴파일 에러로, 표시 테스트는 지금 코드에서 값이 달라 실패한다.
- [ ] **3. 구현**: 위 규칙대로 한다. `lib.rs`에서 새 이름을 내보내고 공개 항목에 문서 주석을 단다. `display_text` 문서 주석에 묶음 단위와 방향 제어 문자 규칙을 적는다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-core`. 지금의 `display_text`·`ResultRows` 테스트가 그대로 통과해야 한다.
- [ ] **5. 실행 파일 크기**: `cargo build --release -p dadb-app`의 크기를 `main`(커밋 `2717d18`) 빌드와 비교해 보고서에 적는다.
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령
- [ ] **7. 단계 보고서**: `mydocs/working/task_23_stage1.md`. 수행계획서 3.2절이 남긴 "변형별로 어느 순서를 따랐는지"를 표로 적는다.
- [ ] **8. 커밋**: `Task #23: 1단계 - core 정렬 비교와 글자 만들기`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 2단계: 결과 탭

**파일**
- 수정: app `src/session.rs`, `src/query_state.rs`, `src/result_panel.rs`, `src/main_view.rs`, `src/fake_driver.rs`, `src/scroll_probe.rs`, `src/cancel_probe.rs`(결과 표를 찾는 곳이 있으면)
- 생성: `mydocs/working/task_23_stage2.md`

**만드는 것**
- 공통 제약의 `SessionEvent::Earlier`, `EarlierResult`, `SessionHandle::execute(…, earlier)`, `EARLIER_TABS`, `tab_label`, `ResultTab`, `ShownTab`
- **세션**(`run_batch`, `discard`): 마지막이 아닌 문장이 열 있는 결과를 내면
  - 보낸 앞 결과가 `earlier`개보다 적으면: 첫 묶음을 `first` 한도로 받는다. 스트림이 끝나지 않았으면(`!finished()`) 한 묶음을 더 받아 본다. 없으면 `truncated: false`, 있으면 `true`(그 묶음은 버린다). `Earlier { Rows }`를 보낸 뒤 남은 행을 지금처럼 받아서 버린다. 행이 하나도 없으면 `chunk: None`이다.
  - `earlier`개를 이미 보냈으면: `Earlier { Dropped }`를 보내고 받아서 버린다.
  - 첫 묶음이나 더 받아 보기에서 실패하면, 받은 묶음이 있으면 `truncated: true`로 `Earlier`를 보낸 뒤 지금처럼 `Failed`를 보낸다.
  - 마지막 문장은 지금 그대로다(`Columns`, `Chunk`, `End`, 오래 열린 결과).
- **결과 패널**
  - 지금의 표를 "마지막 결과" 탭(`live`)으로 둔다. 실행 상태(`QueryState`), 진행, 시간, 세션은 지금처럼 `live`의 delegate가 든다. 앞 탭의 delegate는 세션이 없고 상태가 `Done { rows }`다.
  - `run`: 앞 탭을 모두 버리고 넘친 수를 0으로, 보이는 탭을 `Live`로, 알림을 비운다. 문장마다 `tab_label`을 만들어 두고 `session.execute(run, statements, CHUNK, EARLIER_TABS)`를 보낸다.
  - `Earlier { Rows }`: 탭을 만들고 그 탭을 보인다. `Dropped`: 넘친 수를 1 늘린다. `live`가 `Columns`를 받으면 `Live`를 보인다.
  - 탭 줄(`TabBar`, id `result-tabs`)은 탭이 둘 이상일 때만 그린다. 탭 수는 앞 탭 수 + (`live`에 열이 있으면 1)이다.
  - 상태 줄은 `query-status`(지금 문구, 넘친 결과가 있으면 뒤에 넘친 결과 문구)와, 앞 탭을 볼 때 `tab-status`(앞 탭 문구)다.
  - 표마다 `observe`와 이벤트 구독을 따로 둔다. 탭을 버리면 구독도 버린다.
  - `table()`(테스트·측정용)은 `live`를 돌려준다. 보이는 탭의 표는 `shown_table()`(`#[cfg(test)]`)이다.
- **가짜 드라이버**: `FakeState.chunk_requests: AtomicUsize`(결과 스트림의 `next_chunk`를 부른 횟수, 3단계가 쓴다)

- [ ] **1. 실패하는 테스트 작성**
  - `session.rs`(가짜 드라이버)
    - `batch_reports_each_earlier_result`: `["fake rows 10", "fake update", "fake rows 1500", "fake rows 5"]`, `earlier` 19 → `Earlier { index: 0, Rows { 10행, truncated: false } }`, `Earlier { index: 2, Rows { 1,000행, truncated: true } }`, 그다음 마지막 문장의 `Columns`, `Chunk`(5행), `End`. `index: 1`의 `Earlier`는 없다.
    - `exact_chunk_earlier_result_is_not_truncated`: `["fake rows 1000 lazy", "fake rows 1"]` → `Earlier { Rows { 1,000행, truncated: false } }`
    - `earlier_results_over_limit_are_dropped`: `earlier` 2, `"fake rows 3"` 네 개 → `Rows` 둘(0, 1), `Dropped` 하나(2), 마지막 `Columns`. `read_rows` == 12
    - `cancel_during_earlier_result_stops_batch`: `["fake slow rows 5000", "fake rows 1"]`. 첫 `Earlier`를 받은 뒤 `cancel(R1)` → `Failed(Cancelled)`, 마지막 문장의 `Columns`는 없다. `executed`에 `"fake rows 1"`이 없다.
    - 지금의 `batch_discards_intermediate_rows`, `batch_runs_in_order_and_reports_last_result`는 `Earlier` 이벤트를 넣어 고친다. 받아서 버린 행 수(`read_rows`)는 그대로다.
  - `query_state.rs`
    - `tab_label_collapses_whitespace_and_cuts_at_graphemes`: `tab_label(2, "SELECT *\n  FROM orders")` → `"3: SELECT * FROM orders"`. 40자짜리 문장 → 30 묶음 + `…`. NFD "한" 40개 → 묶음 30개 + `…`
  - `main_view.rs`(헤드리스, `ctrl-a` 뒤 `ctrl-enter`로 전체 실행)
    - `each_result_gets_a_tab`: `"fake rows 10; fake update; fake rows 1500; fake rows 5"` → 탭 3개, 이름 `"1: fake rows 10"`, `"3: fake rows 1500"`, `"4: fake rows 5"`, 보이는 탭은 마지막. 둘째 탭으로 바꾸면 `tab-status`가 `"처음 1,000행만 받았다(나머지는 받아서 버렸다) · 20열"`
    - `single_result_has_no_tab_bar`: `"fake rows 10"` → `result-tabs`가 없다.
    - `rerun_replaces_tabs`: 위 네 문장 실행 뒤 `"fake rows 3"` 실행 → 탭 줄 없음, 행 3
    - `failure_keeps_earlier_tabs`: `"fake rows 3; fake error"` → 탭 1개(`live`에 열이 없어 탭 줄 없음, 보이는 것은 앞 탭), `query-status`는 지금의 둘째 문장 실패 문구
    - `tabs_over_limit_report_dropped`: `"fake rows 1"` 22개 → 탭 20개, `query-status`가 `" · 결과 2개는 탭 상한(20개)을 넘어 버렸다"`로 끝난다
    - 지금의 화면 테스트(`ctrl_enter_runs_selected_statements` 등)는 그대로 통과한다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app`. 새 이름은 컴파일 에러로 실패한다.
- [ ] **3. 구현**: 위 "만드는 것"대로 한다. `SessionEvent::run`과 `QueryState::on_event`의 `match`에 `Earlier`를 더한다(`on_event`는 상태를 바꾸지 않는다). `_` 갈래를 더하지 않는다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 취소 회귀 확인**: `pwsh scripts/check_cancel.ps1 -Connect … -Password … -Container …`(release). 다음 프레임 반영과 서버 1초 안이 그대로인지 본다.
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령
- [ ] **7. 단계 보고서**: `mydocs/working/task_23_stage2.md`
- [ ] **8. 커밋**: `Task #23: 2단계 - 결과 탭`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 3단계: 정렬과 열 옮기기

**파일**
- 수정: app `src/result_panel.rs`, `src/query_state.rs`(문구), `src/main_view.rs`(테스트)
- 생성: `mydocs/working/task_23_stage3.md`

**만드는 것**
- delegate의 `row_order`, `col_order`, `sort`. 셀·머리글·글자 수·`load_more`가 보이는 번호를 이 배열로 바꿔 찾는다. `row_order`가 `None`이면 받은 순서다.
- `fn apply_sort(&mut self, col_ix: usize, sort: ColumnSort)`: `perform_sort`가 부른다. `col_ix`는 보이는 열 번호다. `Default`는 `row_order`·`sort`를 비우고, `Ascending`·`Descending`은 `rows.sorted_order(col_order[col_ix], …)`로 채운다.
- 열 정의: `Column::new(format!("col-{결과 열}"), 이름).sortable()`. 키는 결과 열 번호라 옮겨도 같다.
- `has_more`: 지금 조건에 `self.sort.is_none()`을 더한다.
- 정렬한 채 묶음이 붙으면(`Chunk`) 같은 열·방향으로 `row_order`를 다시 만든다.
- `set_rows`(새 결과)에서 `row_order`, `sort`를 비우고 `col_order`를 `0..열 수`로 되돌린다.
- 열 옮기기: `TableState::col_movable(true)`. delegate `move_column(col_ix, to_ix)`는 `col_order`와 글자 수 배열을 같은 방식(`remove` 뒤 `insert`)으로 옮긴다.
- 정렬 안내: `live`가 더 받을 행이 남은 채 정렬됐으면 `tab-status`에 받은 행만 정렬 문구를 보인다. 앞 탭을 볼 때는 그 탭 문구 뒤에 ` · `로 잇는다.
- **열 너비 글자 수**(M-3): `fn sync_widths(&mut self, widths: &[Pixels]) -> bool`. 글자 수가 바뀌었을 때만 고치고 `true`. 결과 패널의 `observe`가 표가 다시 그려질 때 `(0..열 수).map(|ix| table.col_width(ix))`로 읽어 넘기고, `true`일 때만 `cx.notify()`. `ColumnWidthsChanged` 구독은 지운다(`observe`가 대신한다).

- [ ] **1. 실패하는 테스트 작성**
  - `result_panel.rs`(delegate 단위, 가짜 결과 10행)
    - `sort_maps_rows_and_restores`: id 열(정수)에 `Descending` → `display_cell(0, 0)`이 가장 큰 id. `Default` → 원래 첫 행
    - `moved_column_draws_its_cells`: 0열을 2로 옮긴 뒤 `column(2).name`이 원래 0열 이름이고 `display_cell(0, 2)`가 원래 `(0, 0)` 값
    - `sort_and_widths_follow_moved_column`: 0열을 2로 옮긴 뒤 보이는 2열로 정렬하면 원래 0열 기준이다. `sync_widths`로 보이는 2열만 1,200px로 넓히면 원래 0열 글자 수만 는다.
    - `sync_widths_reports_change_once`: 같은 너비를 두 번 넘기면 둘째는 `false`
  - `main_view.rs`(헤드리스)
    - `sorting_partial_result_stops_fetching_until_unsorted`: `"fake rows 100000"` 첫 묶음 뒤 정렬, 900행으로 스크롤하고 프레임을 그려도 행 1,000. `tab-status`가 `"받은 1,000행만 정렬했다. 원래 순서로 돌리면 이어 받는다"`. 원래 순서로 돌린 뒤 스크롤하면 2,000
    - `chunk_requested_before_sort_is_merged`: `"fake slow rows 5000"`, 600행으로 스크롤해 요청이 나간 뒤 묶음이 오기 전에 내림차순 정렬 → 묶음이 오면 행 2,000이고 `display_cell(0, 0)`이 2,000행 가운데 가장 큰 id
    - `new_run_clears_sort_and_column_order`: 정렬하고 열을 옮긴 뒤 다시 실행 → 머리글 순서와 첫 행이 원래대로이고 정렬 아이콘이 없다
    - `fetch_in_flight_is_not_requested_again`(#9 M-6): `"fake slow rows 5000"`, 600행으로 스크롤해 요청이 나간 상태(`Streaming { fetching: true }`)를 확인한 뒤, 그 상태에서 900행까지 스크롤하며 프레임을 다섯 번 그린다. 묶음이 온 뒤 `chunk_requests` == 2(첫 묶음과 한 번)
    - `dragging_column_border_updates_text_before_release`: 머리글 경계를 마우스로 누르고 오른쪽으로 끈다(놓지 않음). 프레임을 그린 뒤 그 열 셀의 글자가 넓어진 너비만큼 길다. 헤드리스로 끌기를 흉내 낼 수 없으면 이 테스트 대신 6단계 실제 앱 확인 항목으로 옮기고 보고서에 적는다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app`
- [ ] **3. 구현**: 위 "만드는 것"대로 한다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 정렬 시간**: core에 `#[ignore = "측정용: 10만 행 정렬 시간"]` 테스트 `sort_100k_rows_time`를 두고(가짜 결과와 같은 20열 10만 행, 정수 열·글자 열·`Decimal` 열) `cargo test -p dadb-core --release -- --ignored sort_100k_rows_time --nocapture`로 5회 잰다. 한 프레임(16.7 ms)을 넘는 열이 있으면 수행계획서 4.6절대로 보고서에 적고 백그라운드 정렬을 제안한다(이 단계에서 바꾸지 않는다).
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령
- [ ] **7. 단계 보고서**: `mydocs/working/task_23_stage3.md`
- [ ] **8. 커밋**: `Task #23: 3단계 - 정렬과 열 옮기기`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 4단계: 복사, Ctrl+Enter, 접근성

**파일**
- 수정: app `src/result_panel.rs`, `src/main_view.rs`, `src/main.rs`(`bind_keys`), `src/fake_driver.rs`
- 생성: `mydocs/working/task_23_stage4.md`

**만드는 것**
- 공통 제약의 동작과 `bind_keys`. 결과 패널 뿌리 요소에 `key_context("ResultPanel")`와 동작 처리를 둔다.
- 셀 선택: `TableState::cell_selectable(true)`. 행 머리 열(`row_header`)은 아래 5번 측정으로 정한다. 숨기면 이미 고른 셀을 다시 눌러 행을 고른다(GPUI Kit 동작).
- **복사**(`CopySelection`, `CopyWithHeaders`): 보이는 탭 표의 `selection()`을 본다. 번호는 보이는 번호이고 `row_order`·`col_order`로 바꿔 값을 찾는다. 글자는 클립보드(`cx.write_to_clipboard(ClipboardItem::new_string(…))`)로 보내고 들고 있지 않는다.
  - 셀: `write_plain`. 머리글과 함께면 `{이름}\n{값}`
  - 행: 보이는 열 순서로 `write_field(Tsv)`를 `\t`로 잇는다. 머리글과 함께면 그 앞에 `write_name(Tsv)` 줄
  - 열: 받은 행을 보이는 순서로 `write_field(Tsv)`를 `\n`으로 잇는다. 머리글과 함께면 첫 줄이 이름
  - 끝에 줄 끝을 붙이지 않는다. 알림은 화면 문구 표대로 쓴다.
- **우클릭 메뉴**: 셀 선택을 켜면 GPUI Kit은 셀 우클릭에 delegate의 `context_menu`를 부르지 않는다. 결과 패널이 `TableEvent::RightClickedCell`을 받아 그 셀을 고르고, `PopupMenu`를 만들어 마우스 위치에 띄운다(`deferred(anchored())`, 메뉴가 닫히면(`DismissEvent`) 버린다). 위치는 표를 감싼 요소의 캡처 단계 마우스 다운에서 적어 둔다. 항목은 `복사`, `머리글과 함께 복사`, `CSV로 내보내기…`(5단계 전에는 숨긴다)
- **Ctrl+Enter**: `RunFromResults` → `cx.emit(RunRequested)`. `MainView`가 `subscribe_in(&results, …)`으로 받아 에디터의 글자·선택으로 `request_run`을 부른다. 포커스는 옮기지 않는다.
- **접근성**: delegate `cell_label`은 `display_cell`과 같은 글자(NULL은 `"NULL"`)를 `SharedString`으로 돌려준다. `DataTable::new(…).accessibility_label("쿼리 결과")`. 탭 이름은 `Tab`의 글자로 보인다.
- 가짜 드라이버: `fake tricky`. 열 `id`(int8), `memo`(text), `amount`(numeric), `at`(timestamptz) 3행. 값에 `,`, `"`, `\t`, 줄바꿈, 한글, NULL을 넣는다. 5단계도 쓴다.

- [ ] **1. 실패하는 테스트 작성** (`main_view.rs` 헤드리스. 클립보드는 `cx.read_from_clipboard()`로 읽는다)
  - `ctrl_c_copies_selected_cell_full_value`: `"fake rows 10"`, 메모 열(약 300자) `(0, MEMO)` 셀을 고르고 표에 포커스를 둔 채 `ctrl-c` → 클립보드가 잘리지 않은 메모 전체, `result-notice`가 `"셀을 복사했다"`
  - `ctrl_c_copies_row_in_visible_column_order`: `"fake tricky"`, 0열을 끝으로 옮기고 0행을 고른 뒤 `ctrl-c` → `write_field(Tsv)` 규칙대로 감싼 값이 옮긴 순서로 `\t`로 이어진다(탭·줄바꿈이 든 메모는 `"`로 감싸졌다)
  - `copy_column_follows_sort`: `"fake rows 10"`, id 열 내림차순 정렬 뒤 열을 고르고 복사 → `"10\n9\n…\n1"`, 알림 `"열을 복사했다(10행)"`
  - `copy_with_headers_adds_names`: 행을 고르고 `CopyWithHeaders` → 첫 줄이 열 이름들
  - `copy_without_selection_asks_to_select`: 아무것도 고르지 않고 `ctrl-c` → 클립보드가 바뀌지 않고 알림 `"복사할 셀, 행, 열을 먼저 고른다"`
  - `copy_from_earlier_tab_uses_that_tab`: 두 결과 실행 뒤 앞 탭을 보고 셀 복사 → 앞 탭의 값
  - `ctrl_enter_in_result_table_runs_editor_statement`: 에디터 `"fake rows 3;\nfake rows 5"`, 커서를 둘째 문장에 두고 결과 표에 포커스를 준 뒤 `ctrl-enter` → `executed`의 마지막이 `"fake rows 5"`, 포커스가 표에 남는다
  - `ctrl_enter_in_result_table_asks_before_risky_sql`: 에디터 `"DELETE FROM t"`, 표에 포커스를 두고 `ctrl-enter` → 위험 확인 창이 뜨고 아무것도 보내지 않는다(`executed` 그대로)
  - `cells_expose_labels`: `"fake tricky"` 뒤 test-support로 접근성 트리를 읽어 `(0, 1)` 셀 라벨이 화면 글자와 같고, NULL 셀은 `"NULL"`, 표 이름은 `"쿼리 결과"`. test-support에 라벨을 읽는 길이 없으면 delegate `cell_label`을 직접 부르는 테스트로 바꾸고 실제 앱 확인을 6단계에 더한다.
  - `right_click_cell_opens_copy_menu`: 셀을 우클릭하면 그 셀이 선택되고 메뉴에 `복사`가 있다. 메뉴의 `복사`를 누르면 클립보드가 그 셀 값이다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app`
- [ ] **3. 구현**: 위 "만드는 것"대로 한다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 행 머리 열 정하기**: 측정용 빌드에서 `measure_scroll.ps1`을 2560×1440 S1로 행 머리 열을 보일 때와 숨길 때 각 1회 잰다(정식 판정은 6단계). 놓친 갱신 차이가 측정 편차(#17 기록) 안이면 보이고, 넘으면 숨긴다. 값과 결정을 보고서에 적는다.
- [ ] **6. 실제 앱 짧은 확인**: 셀 복사 → 메모장에 붙여 넣기, 행 복사 → 엑셀(있으면)에 붙여 넣기, 결과 표에서 Ctrl+Enter
- [ ] **7. 전체 확인**: 공통 제약의 확인 명령
- [ ] **8. 단계 보고서**: `mydocs/working/task_23_stage4.md`
- [ ] **9. 커밋**: `Task #23: 4단계 - 복사, 결과 표 Ctrl+Enter, 접근성`
- [ ] **10. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 5단계: CSV 내보내기

**파일**
- 생성: app `src/csv_export.rs`
- 수정: app `src/result_panel.rs`, `src/query_state.rs`, `src/main_view.rs`(테스트, 창 닫기), `src/main.rs`(모듈)
- 생성: `mydocs/working/task_23_stage5.md`

**만드는 것**
- `csv_export.rs`
  - `pub struct CsvFile`(동기 I/O). `fn create(path: &Path) -> io::Result<Self>`: `{path}.part`를 만들고 `CSV_BOM`을 쓴다. `fn write_header(&mut self, columns: &[ColumnInfo], cols: &[usize])`, `fn write_rows(&mut self, rows: &ResultRows, order: Option<&[u32]>, cols: &[usize], zone: &dyn UtcOffsetSource) -> io::Result<usize>`, `fn write_chunk(&mut self, chunk: &ResultChunk, cols: &[usize], zone) -> io::Result<usize>`(쓴 행 수), `fn finish(self) -> io::Result<PathBuf>`(flush 뒤 고른 이름으로 바꾼다. 실패하면 `.part`를 지운다), `fn abandon(self)`(`.part`를 지운다). 줄 하나를 `String`에 모아 `BufWriter`로 쓴다.
  - 쓰는 작업: `pub fn start(path: PathBuf, columns: Arc<[ColumnInfo]>, cols: Vec<usize>, executor: &BackgroundExecutor) -> (tokio::sync::mpsc::UnboundedSender<ToWriter>, tokio::sync::mpsc::UnboundedReceiver<FromWriter>)`. 백그라운드에서 `CsvFile`을 들고 명령을 하나씩 처리한다. 시간대는 작업 안에서 `pc_time_zone()`을 새로 만든다.
  - `pub enum ToWriter { Rows { rows: ResultRows, order: Option<Vec<u32>> }, Chunk(ResultChunk), Finish, Abort }`
  - `pub enum FromWriter { Wrote { rows: usize }, Done { path: PathBuf, rows: usize }, Failed(String) }`. `Wrote`의 `rows`는 지금까지 쓴 전체 행 수다. 실패하면 `.part`를 지우고 `Failed`를 보낸 뒤 끝난다.
- **흐름**(결과 패널, 수행계획서 3.5절)
  - `ExportCsv`(버튼, 메뉴): 보이는 탭에 열이 있을 때만. `cx.prompt_for_new_path(폴더, Some(기본 이름))`. 폴더는 이번 실행 중 마지막으로 내보낸 폴더, 없으면 `std::env::home_dir()`, 그것도 없으면 현재 폴더다. 경로가 오면 실행 번호와 탭이 그대로인지 본다. 바뀌었으면 알림만 남긴다.
  - 받아 둔 행: `ToWriter::Rows { rows: rows.clone(), order }`. `order`는 보이는 순서다. 단 이어 받을 때(아래)는 `None`이다.
  - **이어 받기**: 보이는 탭이 `live`이고 상태가 더 받을 행이 남은 `Streaming`이면 `Exporting`으로 바꾼다. `Wrote`가 오면 `next_chunk`를 요청하고, 그 `Chunk`는 표에 붙이지 않고 `ToWriter::Chunk`로 넘긴다. `End`가 오면 `Finish`. `Done`이 오면 `Exported { shown, written, sorted }`.
  - **닫힌 결과**(그 밖): `Rows` 뒤 바로 `Finish`. 결과는 알림으로 보인다.
  - **취소**(버튼, 다시 실행, 창 닫기): 지금처럼 `cancel`·`close`를 보내고 `Abort`. 창 닫기(`show_closing`)는 `.part`를 바로 지운다(쓰는 작업을 기다리지 않는다).
  - **쓰기 실패**(`Failed`, 열린 결과): `close`만 보내고(`cancel` 없음) `ExportFailed`. 닫힌 결과면 알림만.
  - **결과 받기 실패**(`Failed` 이벤트, 이어 받는 중): `Abort`, 상태는 지금의 `Failed`, 알림 `CSV 내보내기를 취소했다. 파일은 남기지 않았다`
  - `QueryState`: `Exporting`은 `active_run`이 `Some(run)`, `can_cancel`이 `true`, `wants_more`가 `false`다. `on_event`는 `Exporting`에서 `Chunk`와 `End`를 받아도 상태를 바꾸지 않는다(표에 붙이지 않으므로 `received`는 그대로이고, 끝은 `FromWriter::Done`이 정한다). `Failed`는 지금처럼 `Failed`가 된다. `request_cancel`은 `Exporting { run, received, .. }` → `Cancelling { run, received }`.

- [ ] **1. 실패하는 테스트 작성**
  - `csv_export.rs`(`tempfile`)
    - `writes_bom_header_and_rows_then_renames`: 열 `a`, `b`, 행 `(1, "x,y")` → 파일이 `"\u{feff}a,b\r\n1,\"x,y\"\r\n"`, `.part`가 없다
    - `finish_replaces_existing_file`: 같은 이름 파일이 있으면 내용이 바뀐다
    - `abandon_removes_part_file`
    - `create_failure_reports_failed`: 없는 폴더 경로 → `FromWriter::Failed`, 파일이 없다
  - `main_view.rs`(헤드리스, `cx.simulate_new_path_selection`으로 `tempdir` 안 경로를 고른다)
    - `export_open_result_continues_to_end`: `"fake rows 2500"` → 파일 2,501줄, 표 행 1,000 그대로, `query-status` `"CSV로 2,500행을 내보냈다(표에는 1,000행)"`
    - `export_sorted_open_result_uses_received_order`: 정렬 뒤 이어 받기 → 파일의 id가 1부터 차례대로, 문구 끝에 `" · 정렬은 반영하지 않았다"`
    - `export_closed_sorted_result_uses_visible_order`: `"fake rows 10"`(다 받음) 내림차순 → 파일 id 10부터, 알림 `"CSV로 10행을 내보냈다"`
    - `export_earlier_tab_writes_received_rows_only`: `"fake rows 1500; fake rows 1"`, 앞 탭 → 1,000행, 알림 `"받은 1,000행만 CSV로 내보냈다"`
    - `export_tricky_values`: `"fake tricky"` → 파일 내용이 1단계 감싸기 규칙과 같다(NULL은 빈 칸, `timestamptz`는 화면과 같은 오프셋)
    - `cancel_during_export_removes_file`: `"fake slow rows 50000"`, 내보내기 중 `cancel` → 같은 처리 안에서 상태가 `Cancelling`, 끝나면 `Cancelled`, 파일과 `.part`가 없다, 알림 `"CSV 내보내기를 취소했다. 파일은 남기지 않았다"`
    - `write_failure_closes_without_cancel`: 고른 경로의 폴더를 없는 것으로 → `ExportFailed`, 가짜 드라이버 `cancels` == 0, 문구가 `"CSV를 쓰지 못했다: "`로 시작해 `". 남은 행은 받아서 버린다"`로 끝난다
    - `rerun_during_export_aborts_export`: 내보내는 중 다시 실행 → 취소 1회, `.part` 없음, 새 결과가 보인다
    - `result_changed_while_dialog_open_skips_export`: 저장 창이 떠 있는 동안 다시 실행하고 경로를 고르면 파일을 만들지 않고 알림 `"결과가 바뀌어 CSV로 내보내지 않았다"`
    - `closing_during_export_removes_part_file`: 내보내는 중 창 닫기(`should_close`) → `.part`가 없다
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app`
- [ ] **3. 구현**: 위 "만드는 것"대로 한다. 메뉴의 `CSV로 내보내기…`를 보인다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 실제 앱 확인**(release, 로컬 PostgreSQL): `SELECT g, md5(g::text), now() FROM generate_series(1, 1000000) g`를 내보내며 1초 간격으로 Private Bytes를 잰다. 내보내기 전과 비교한 최대 증가와 걸린 시간을 적는다. 엑셀이 있으면 파일을 열어 한글과 줄바꿈 칸을 본다(없으면 "미확인").
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령
- [ ] **7. 단계 보고서**: `mydocs/working/task_23_stage5.md`
- [ ] **8. 커밋**: `Task #23: 5단계 - CSV 내보내기`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 6단계: 확인·측정·문서

**파일**
- 수정: `mydocs/tech/architecture.md`, `mydocs/manual/gpui_guide.md`, 필요하면 `mydocs/manual/perf_measurement.md`, `mydocs/README.md`(목록의 `last_verified`)
- 생성: `mydocs/working/task_23_stage6.md`

- [ ] **1. 10만 행 스크롤**: [성능 측정](../manual/perf_measurement.md) 6절대로 측정용 빌드에서 1280×800과 2560×1440을 잰다(S1 휠, S2 막대 끌기). 판정 기준은 CLAUDE.md 3절(놓친 갱신 휠 0.1%, 막대 0.5% 이하). #17 판정값(1280×800 S1 0.003%, 2560×1440 S1 0.175%)과 함께 적는다. 측정 쿼리는 문장 하나라 탭 줄이 없다는 점과, 행 머리 열(4단계 결정)을 적는다.
- [ ] **2. 콜드 스타트, 대기 메모리, 쿼리 취소**: `measure_startup.ps1`(10회), `measure_memory.ps1 -Connect`(5회), `check_cancel.ps1`. #22 최종 보고서 값과 비교한다.
- [ ] **3. 기록만 하는 값**: 10만 행 정렬 시간(3단계 측정), 10만 행 열 복사 시간(실제 앱에서 끝까지 받은 뒤 열 복사, 동작부터 알림까지), CSV 100만 행(5단계), 앞 탭 20개를 연 뒤의 Private Bytes(`"SELECT … FROM generate_series(1, 1000)"` 21개), 실행 파일 크기
- [ ] **4. 실제 앱 확인**(release, 로컬 PostgreSQL, UI Automation 또는 손으로): 정렬 아이콘 세 번 누르기, 열을 끌어 옮기기, 열 너비를 끄는 동안 글자가 늘어나는지(3단계에서 헤드리스로 못 했으면), 셀·행·열 복사와 붙여 넣기, 우클릭 메뉴, 결과 탭 여러 개, 결과 표의 Ctrl+Enter, 내레이터나 UI Automation으로 셀 라벨 읽기, CSV를 엑셀로 열기(있으면)
- [ ] **5. 문서**
  - [아키텍처](../tech/architecture.md): 결과 표(정렬·열 순서·복사·CSV, 문자열 정렬이 DB 정렬 규칙과 다름), app과 드라이버 연결(`Earlier` 이벤트, 탭 상한, 앞 결과는 첫 묶음까지), `ResultRows`(묶음을 `Arc`로 나눠 갖는다), 여러 문장 실행 절의 "결과 탭 여러 개는 #23이다"를 고친다.
  - [GPUI 작업 시 주의](../manual/gpui_guide.md): 셀 선택을 켜면 셀 우클릭에 delegate의 메뉴가 불리지 않는다, `col_width`는 끄는 동안의 너비를 준다, 정렬 아이콘은 내림차순부터 돈다.
  - C1~C4를 실행한다.
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령
- [ ] **7. 단계 보고서**: `mydocs/working/task_23_stage6.md`
- [ ] **8. 커밋**: `Task #23: 6단계 - 확인·측정·문서`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 새 서브에이전트에게 브랜치 전체(`main...HEAD`)를 수행계획서·구현계획서와 함께 검토하게 하고, 반영할 것은 반영해 `Task #23: 최종 검토 반영`으로 커밋한다(#22와 같다).
- [ ] **2. 최종 보고서**: `mydocs/report/task_23_report.md`. 남은 일에 후속 제안(서버에서 다시 정렬, 범위 선택 복사, 이전 결과 고정 탭, 다른 내보내기 형식)을 적는다.
- [ ] **3. 커밋**: `Task #23: 최종 보고서`
- [ ] **4. G4 게이트에서 멈추고 승인을 요청한다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **5. push와 PR 생성**: PR 템플릿을 따르고 측정값을 넣고 `closes #23`으로 끝낸다.
- [ ] **6. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **7. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
