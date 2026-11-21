# Task #7 구현계획서: 10만 행 DataTable 스크롤 확인 (가짜 데이터)

| 항목 | 값 |
|---|---|
| 이슈 | #7 |
| 브랜치 | `task/7-datatable-scroll` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_7.md](task_7.md) |
| 작성일 | 2026-11-21 |
| 승인 | 2026-11-21 (G2, 실행 방식: 이 세션에서 직접 실행. 작업지시자 지시 "쭉 진행"으로 남은 G3는 멈추지 않는다) |

> **실행하는 에이전트에게:** superpowers:executing-plans(또는 subagent-driven-development)로 단계별로 실행한다. 체크박스(`- [ ]`)로 진행을 표시한다. **각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).**

**목표:** core에 결과 타입을 만들고, 가짜 10만 행 × 20열을 DataTable로 보여 주고, GPUI 프로파일러로 스크롤 프레임 작업 시간을 재서 16.7ms 기준을 판정한다.

**구성**
- 1단계: 화면과 상관없는 결과 타입과 표시 문자열 변환을 core에 만든다.
- 2단계: 결과 표 화면과 가짜 데이터를 붙인다.
- 3단계: 측정용 빌드와 스크립트로 판정 측정을 한다.
- 4단계: 결과를 반영하고 문서를 정리한다.

측정(3단계)을 화면(2단계)과 나눈 이유는 측정 코드가 측정용 빌드에만 들어가고, 측정에는 PC 잠금 해제가 필요해 작업지시자와 시점을 맞춰야 하기 때문이다.

**도구:** Rust 1.96(stable, MSVC), gpui-kit 0.10.0, PowerShell 7, git, gh

## 공통 제약

- Rust stable, edition 2024. `gpui-kit = "=0.10.0"`을 올리지 않는다.
- 새 의존성은 `dadb-core`의 `thiserror = "2"`(워크스페이스 의존성으로 등록) 하나뿐이다. 2.0.21이 이미 잠금 파일에 있다. `chrono`, `time`, `rand`는 넣지 않는다.
- 프로파일러(`gpui-kit/profiler`)는 `dadb-app`의 Cargo 기능 `frame-probe`로만 켠다. 측정용 빌드는 `cargo build --release -p dadb-app --features frame-probe --target-dir target/frame-probe`로 따로 만든다. 일반 `target/release`에는 섞지 않는다.
- 이 계획의 고정값

  | 항목 | 값 |
  |---|---|
  | 가짜 결과 크기 | `FAKE_ROWS = 100_000`, `FAKE_CHUNK_ROWS = 1_000`, 20열 |
  | 셀 표시 글자 수 | `CELL_TEXT_MAX_CHARS = 200` |
  | 측정 창 | 논리 1280×800 |
  | 측정 환경변수 | `DADB_SCROLL_PROBE`(결과 파일 경로) |
  | 판정 기준 | 프레임 작업 시간 16.7ms(`16_667` µs) 이하 |
  | 반복 | 5회 |
  | 시나리오 | S1 한 프레임에 한 화면씩 끝까지 / S2 한 프레임에 3행씩 10초 / S3 맨 끝과 맨 앞 20번 왕복 |

- lint: 워크스페이스 lint 그대로. 테스트 밖에서 `unwrap()` 금지. lint 예외는 `#[expect(lint, reason = "...")]`. pedantic의 변환 lint(`cast_possible_truncation` 등)가 날짜 계산에서 걸리면 `try_from`으로 바꾸고, 범위가 증명되는 곳만 이유를 단 `#[expect]`로 둔다.
- `dadb-core`는 `#![warn(missing_docs)]`라 공개 항목에 모두 문서 주석을 단다.
- 단계마다 커밋 전에 `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`를 통과한다. 3단계부터는 `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`와 `cargo test -p dadb-app --features frame-probe`도 통과한다.
- 문서를 고친 단계는 [Task #1 구현계획서](task_1_impl.md#공통-확인-명령)의 C1~C4를 실행한다. C1의 템플릿 자리표시자 5건은 판정에서 뺀다(#5, #6과 같은 기준).
- 커밋 메시지: `Task #7: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 그 단계의 변경과 같은 커밋에 넣는다.
- 문서는 한국어, UTF-8(BOM 없음).

## 검토 시 주의할 점

테스트로 직접 잡히지 않지만 문제가 되기 쉬운 경우들이다.

1. **측정 창이 비활성이거나 PC가 잠긴 상태로 잰 경우.** GPUI가 프레임을 늦추거나 그리지 않아 값이 왜곡된다. 측정 앱이 창 활성 상태와 화면 갱신 주기를 결과 파일 머리에 쓰고, 스크립트가 비활성인 회를 무효로 표시한다. → 3단계 5번, 7번
2. **프로파일러가 프레임 작업 시간을 못 잰 프레임을 통과로 세는 경우.** 화면 갱신 신호가 없으면 작업 시간이 비어 있다. 이런 프레임 수를 따로 세어 출력하고, S1·S2에서 하나라도 있으면 그 회를 무효로 한다. → 3단계 2번(짝짓기 테스트), 7번
3. **측정용 빌드와 배포 빌드가 섞이는 경우.** 콜드 스타트와 대기 메모리는 배포 빌드(`target/release`)로 재야 한다. 일반 빌드의 기능 목록에 `profiler`가 없는지 확인한다. → 3단계 8번
4. **한글, 긴 문자열, 줄바꿈, NaN 같은 값이 셀 표시를 깨거나 느리게 하는 경우.** 표시 규칙은 1단계 테스트로 고정하고, 가짜 데이터에 이런 값을 넣어 2단계에서 화면으로 본다. → 1단계 1번, 2단계 1번, 9번
5. **적재 중에 다시 실행하거나 스크롤하는 경우.** 결과가 두 번 붙거나(20만 행) 맨 끝 근처를 그리다 잘못된 행이 보일 수 있다. → 2단계 1번(`rerun_replaces_previous_result`, `far_rows_show_their_own_values`)

---

## 1단계: core 결과 타입

**파일**
- 생성: `crates/core/src/value.rs`, `crates/core/src/result.rs`
- 수정: `crates/core/src/lib.rs`(모듈과 다시 내보내기), `crates/core/Cargo.toml`(`thiserror`), 워크스페이스 `Cargo.toml`(`[workspace.dependencies] thiserror = "2"`), `mydocs/tech/architecture.md`(`Value` 절)
- 생성: `mydocs/working/task_7_stage1.md`

**다른 단계와 주고받는 것** (만드는 것)
- `value.rs`
  - `pub enum Value`: 수행계획서 3.2절의 14개 변형 그대로. `#[derive(Debug, Clone, PartialEq)]`.
  - newtype 넷, 모두 `#[derive(Debug, Clone, Copy, PartialEq, Eq)]`, PostgreSQL 출력 형식의 `Display`
    - `Date(i32)`: 1970-01-01부터의 일 수. 연도는 천문 연도(0년 = 기원전 1년)
    - `Time(i64)`: 자정부터의 마이크로초, `0..=86_400_000_000`(24:00:00 포함, PostgreSQL과 같음)
    - `Timestamp(i64)`, `TimestampTz(i64)`: epoch부터의 마이크로초
  - 생성자와 접근자
    - `Date::from_days(i32) -> Date`, `Date::from_ymd(year: i32, month: u32, day: u32) -> Option<Date>`, `Date::days(self) -> i32`
    - `Time::from_micros(i64) -> Option<Time>`, `Time::from_hms_micro(hour: u32, minute: u32, second: u32, micro: u32) -> Option<Time>`
    - `Timestamp::from_micros(i64) -> Timestamp`, `Timestamp::new(date: Date, time: Time) -> Option<Timestamp>`(곱셈·덧셈 넘침이면 `None`)
    - `TimestampTz::from_micros(i64) -> TimestampTz`, `TimestampTz::from_utc(date: Date, time: Time) -> Option<TimestampTz>`
  - 표시: `Value::display_text(&self, max_chars: usize) -> String`
    - `max_chars`는 출력 글자 수(`char` 개수) 기준이다. 넘으면 `max_chars`글자 뒤에 `…`를 붙인다.
    - 줄바꿈, 탭 등 제어 문자는 공백 하나로 바꾼다.
- `result.rs`
  - `pub struct ColumnInfo { pub name: Box<str>, pub db_type: Box<str> }`, `ColumnInfo::new(name: impl Into<Box<str>>, db_type: impl Into<Box<str>>) -> Self`
  - `pub struct ResultChunk`
    - `new(width: usize, values: Vec<Value>) -> Result<Self, ResultError>`
    - `width(&self) -> usize`, `row_count(&self) -> usize`, `row(&self, ix: usize) -> Option<&[Value]>`
  - `pub struct ResultRows`
    - `new(columns: Arc<[ColumnInfo]>) -> Self`, `push_chunk(&mut self, chunk: ResultChunk) -> Result<(), ResultError>`
    - `columns(&self) -> &[ColumnInfo]`, `row_count(&self) -> usize`, `cell(&self, row: usize, col: usize) -> Option<&Value>`
    - 셀 찾기는 묶음 시작 행 번호 목록을 이진 탐색한다.
  - `#[derive(Debug, thiserror::Error, PartialEq, Eq)] pub enum ResultError`
    - `ZeroWidth`
    - `RaggedChunk { width: usize, len: usize }`: 값 개수가 열 수의 배수가 아님
    - `WidthMismatch { expected: usize, actual: usize }`
- `lib.rs`: `pub use value::{Date, Time, Timestamp, TimestampTz, Value}; pub use result::{ColumnInfo, ResultChunk, ResultError, ResultRows};`

- [ ] **1. 실패하는 테스트 작성**
  - `value.rs` (`#[cfg(test)] mod tests`)
    - `value_fits_in_24_bytes`: `size_of::<Value>() <= 24`
    - `date_displays_iso_and_round_trips_days`
      - `from_ymd(2026, 11, 21)` → `"2026-11-21"`
      - `from_days(0)` → `"1970-01-01"`
      - `from_ymd(1969, 12, 31).days() == -1`
      - `from_ymd(2024, 2, 29)` → `"2024-02-29"`
    - `date_rejects_impossible_days`: `from_ymd(2023, 2, 29)`, `from_ymd(2026, 13, 1)`, `from_ymd(2026, 4, 31)`가 모두 `None`
    - `date_before_year_one_displays_bc`: `from_ymd(0, 1, 1)` → `"0001-01-01 BC"`, `from_ymd(-43, 3, 15)` → `"0044-03-15 BC"`
    - `time_trims_trailing_fraction_zeros`
      - `from_hms_micro(0, 0, 0, 0)` → `"00:00:00"`
      - `(13, 45, 30, 120_000)` → `"13:45:30.12"`
      - `(23, 59, 59, 999_999)` → `"23:59:59.999999"`
      - `from_micros(86_400_000_000)` → `"24:00:00"`
      - `from_micros(-1)`, `from_micros(86_400_000_001)`은 `None`
    - `timestamp_displays_date_and_time`
      - 2026-11-21 02:02:53.123456 → `"2026-11-21 02:02:53.123456"`
      - `Timestamp::from_micros(-500_000)` → `"1969-12-31 23:59:59.5"` (epoch 이전 내림 나눗셈)
    - `timestamptz_displays_utc_offset`: 같은 시각의 `TimestampTz` → `"2026-11-21 02:02:53.123456+00"`
    - `scalars_display_like_postgres_clients`
      - `Null` → `"NULL"`, `Bool(true)` → `"true"`, `Int(-42)` → `"-42"`
      - `Float(1.5)` → `"1.5"`, `NAN` → `"NaN"`, `INFINITY` → `"Infinity"`, `NEG_INFINITY` → `"-Infinity"`
      - `Uuid`(바이트 0x00..0x0f) → `"00010203-0405-0607-0809-0a0b0c0d0e0f"`
      - `Bytes([0x01, 0xab])` → `"\x01ab"`
    - `text_control_characters_become_spaces`: `Text("a\nb\tc\r\nd")` → `"a b c  d"`
    - `long_text_is_cut_by_characters_not_bytes`: 한글 `'가'` 300자, `max_chars = 200` → 결과의 `chars().count() == 201`이고 `'…'`로 끝난다
    - `long_bytes_are_cut`: 바이트 200개, `max_chars = 10` → `"\x01020304…"`꼴로 11글자
    - `decimal_json_other_display_their_text`: `Decimal("12345.67")`, `Json("{\"a\":1}")`, `Other("1 day")`는 원래 문자열 그대로
  - `result.rs`
    - `chunk_rejects_zero_width`: `ResultChunk::new(0, vec![]) == Err(ResultError::ZeroWidth)`
    - `chunk_rejects_ragged_values`: `new(3, 값 4개)` → `Err(RaggedChunk { width: 3, len: 4 })`
    - `chunk_splits_rows_by_width`: `new(2, [Int(1), Int(2), Int(3), Int(4)])` → `row_count() == 2`, `row(1) == Some(&[Int(3), Int(4)][..])`, `row(2) == None`
    - `rows_find_cells_across_chunks_of_different_sizes`: 2열, 3행 묶음 뒤 2행 묶음 → `row_count() == 5`, `cell(3, 1)`은 두 번째 묶음 0행 1열 값, `cell(5, 0) == None`, `cell(0, 2) == None`
    - `rows_reject_chunk_with_other_width`: 2열 저장소에 3열 묶음 → `Err(WidthMismatch { expected: 2, actual: 3 })`, 행 수는 그대로
    - `rows_accept_empty_chunk`: 0행 묶음을 넣어도 `Ok`이고 행 수는 그대로
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core` → 타입이 없어 컴파일 실패
- [ ] **3. 구현**: 위 인터페이스대로 `value.rs`, `result.rs`. 일 수 ↔ 연월일 변환은 Howard Hinnant의 `days_from_civil`/`civil_from_days` 알고리즘(그레고리력, 천문 연도)을 쓴다. 표시 문자열은 `String::with_capacity`로 한 번에 만든다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-core` → 위 테스트 모두 통과
- [ ] **5. pedantic 후보 lint 판단** (#6에서 넘어온 일, [Rust 코딩 지침](../manual/rust_style.md) 8절)
  - `cargo clippy --workspace --all-targets -- -D warnings`로 `must_use_candidate`, `missing_errors_doc`, `missing_panics_doc`가 걸리는 곳을 센다.
  - 기준: 공개 API 문서를 좋게 만드는 것(`# Errors`, `# Panics` 절, `#[must_use]`)이면 코드를 고친다. 잡음만 늘리는 것이면 워크스페이스에서 끄고 이유를 주석으로 단다.
  - 결정 표(lint, 걸린 수, 처리, 이유)를 단계 보고서에 적는다. rust_style.md 반영은 4단계에서 한다.
- [ ] **6. 아키텍처 문서**: `architecture.md`의 "`Value`에는 최소한 ..." 문단을 확정한 `Value`, newtype, `ColumnInfo`, `ResultChunk`, `ResultRows` 설명과 "따로 다루지 않는 타입은 `Other`, `i64`를 넘는 정수는 `Decimal`" 규칙으로 바꾼다. `last_verified`와 문서 목록 날짜를 맞춘다.
- [ ] **7. 공통 확인**: cargo 명령 세 가지, C1~C4
- [ ] **8. 단계 보고서**: `mydocs/working/task_7_stage1.md`(pedantic 결정 표 포함)
- [ ] **9. 커밋**: `Task #7: 1단계 - core 결과 타입`
- [ ] **10. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 2단계: 결과 표와 가짜 데이터

**파일**
- 생성: `crates/app/src/fake_result.rs`, `crates/app/src/result_panel.rs`
- 수정: `crates/app/src/main_view.rs`, `crates/app/src/sql_editor.rs`, `crates/app/src/main.rs`, `crates/app/Cargo.toml`(`dadb-core` 의존)
- 생성: `mydocs/working/task_7_stage2.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 1단계의 `Value`, `ColumnInfo`, `ResultChunk`, `ResultRows`, `Value::display_text`
- 만드는 것
  - `fake_result.rs`
    - `pub const FAKE_ROWS: usize = 100_000;`, `pub const FAKE_CHUNK_ROWS: usize = 1_000;`
    - `pub fn fake_columns() -> Arc<[ColumnInfo]>`
    - `pub fn fake_chunk(start_row: usize, rows: usize) -> ResultChunk`: 행 번호만으로 값이 정해진다(splitmix64 해시).
  - `result_panel.rs`
    - `pub const CELL_TEXT_MAX_CHARS: usize = 200;`
    - `pub struct ResultTableDelegate`
      - 필드 `rows: ResultRows`
      - 필드 `converted_cells: u64`: `render_td`가 값을 문자열로 바꿀 때마다 1 늘린다. 테스트와 3단계 측정이 읽는다.
      - `TableDelegate` 구현. 열 너비는 `db_type`에 따라 정한다.
    - `pub struct ResultPanel`: `Entity<TableState<ResultTableDelegate>>`와 `LoadStatus { Empty, Loading { received: usize }, Done { rows: usize } }`를 가진 뷰
      - `start_fake_load(&mut self, cx: &mut Context<Self>)`
      - `row_count(&self, cx: &App) -> usize`
      - `table(&self) -> &Entity<TableState<ResultTableDelegate>>`
      - `status(&self) -> &LoadStatus`
  - `sql_editor.rs`: `pub struct RunRequested;`, `impl EventEmitter<RunRequested> for SqlEditor`. 에디터 상태의 `InputEvent::PressEnter { secondary: true, .. }`(Ctrl+Enter, 에디터가 줄바꿈 없이 제출로 다룬다)를 받아 `RunRequested`를 보낸다.
  - `main_view.rs`: 에디터(위, 높이 40%), 상태 줄, `ResultPanel`(아래, 나머지)을 세로로 놓는다. `RunRequested`를 받으면 `start_fake_load`를 부른다.
  - #6 최종 검토에서 미룬 항목 가운데 이 단계가 고치는 파일의 것(수행계획서 2절)
    - M-3: `MainView::new(window, cx, startup_probe: Option<PathBuf>)`로 바꾸고 환경변수 읽기를 `main.rs`로 옮긴다.
    - M-8: `main_view.rs`, `sql_editor.rs` 테스트를 `gpui_kit::open_window`(Root 포함)로 연다.

**가짜 데이터 열** (`fake_columns`, 이름 / DB 타입 / 값)

| # | 이름 | 타입 | 값 |
|---|---|---|---|
| 0 | `id` | `int8` | `Int(row + 1)` |
| 1 | `name_ko` | `text` | 한글 성 8개 × 이름 8개 조합 |
| 2 | `name_en` | `text` | `user{row+1}` |
| 3 | `email` | `text` | `user{row+1}@example.com` |
| 4 | `is_active` | `bool` | `Bool` |
| 5 | `age` | `int4` | 10%는 `Null`, 나머지 18~77 |
| 6 | `score` | `float8` | 997행마다 `NaN`, 1009행마다 `Infinity`, 나머지 실수 |
| 7 | `price` | `numeric` | `Decimal("12345.67"`꼴) |
| 8 | `birth_date` | `date` | 1950-01-01 ~ 2010-12-31 |
| 9 | `login_time` | `time` | 하루 안의 시각(마이크로초 포함) |
| 10 | `created_at` | `timestamp` | 2020~2026년 |
| 11 | `updated_at` | `timestamptz` | 2020~2026년 |
| 12 | `uid` | `uuid` | 해시로 만든 16바이트 |
| 13 | `payload` | `jsonb` | `{"row":N,"tags":["a","b"],"ok":true}`꼴 |
| 14 | `avatar` | `bytea` | 8~64바이트 |
| 15 | `memo` | `text` | 한글과 영어가 섞이고 줄바꿈이 있는 약 300자 |
| 16 | `wait` | `interval` | 50%는 `Null`, 나머지 `Other("1 day 02:03:04"`꼴) |
| 17 | `category` | `text` | 가전, 도서, 식품, 의류, 스포츠 가운데 하나 |
| 18 | `ratio` | `float8` | 0~1 |
| 19 | `note_ko` | `text` | 한글 문장 약 40자. 50행마다 빈 문자열 |

- [ ] **1. 실패하는 테스트 작성**
  - `fake_result.rs`
    - `fake_columns_has_twenty_named_columns`: 20개, 0번은 `id`/`int8`, 19번은 `note_ko`/`text`
    - `fake_chunk_is_deterministic`: `fake_chunk(500, 10)`을 두 번 만들어 모든 셀의 `display_text(200)`가 같다(NaN 때문에 `==` 대신 표시 문자열로 비교)
    - `fake_rows_cover_every_value_kind`: 0~999행에 `Value`의 14개 변형이 모두 나온다(`std::mem::discriminant` 집합의 크기 14)
    - `fake_rows_include_korean_newlines_and_nan`: 0~999행에 한글(U+AC00~U+D7A3)이 든 `Text`, `'\n'`이 든 `Text`, `Float(NaN)`이 있다
    - `fake_chunk_ids_follow_row_numbers`: `fake_chunk(99_000, 1_000)`의 마지막 행 `id`가 `Int(100_000)`
  - `main_view.rs` (`gpui_kit::open_window`, 창 1280×800)
    - 기존 `editor_is_focused_on_start`, `typed_text_goes_into_editor`는 새 시그니처(`None`)로 유지
    - `ctrl_enter_loads_fake_result`: 에디터에 `SELECT 1` 입력 뒤 `press("ctrl-enter")`, `run_until_parked` → 결과 행 수 `100_000`, 상태 `Done { rows: 100_000 }`, 에디터 텍스트는 `"SELECT 1"` 그대로(줄바꿈 없음)
    - `rerun_replaces_previous_result`: `ctrl-enter`를 두 번 연달아 누르고 `run_until_parked` → 행 수 `100_000`(20만이 아님)
    - `only_visible_cells_are_converted`: 적재 뒤 한 프레임 그리고 `converted_cells`를 0으로 돌린 다음, 스크롤 없이 한 프레임 더 그린다. 이때 변환 횟수가 0보다 크고 `(보이는 행 수 + 1) × (보이는 열 수 + 1)` 이하다. 보이는 행·열은 `TableState::visible_range()`.
    - `far_rows_show_their_own_values`: `scroll_to_row(99_990)` 뒤 프레임을 그리면 보이는 행 범위가 99,990 근처를 포함한다. 그 행의 0열 셀 표시가 `fake_chunk`로 만든 같은 행의 `id`와 같다.
    - `startup_probe_records_after_focused_frame`(M-3): 임시 파일 경로를 넘겨 `MainView`를 만들고 프레임을 그리면, 파일에 0보다 큰 밀리초가 쓰인다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app` → 새 모듈과 시그니처가 없어 컴파일 실패
- [ ] **3. 구현**
  - `fake_result.rs`: 위 표대로.
  - `result_panel.rs`
    - `start_fake_load`: 진행 중인 적재 작업(`Task`)이 있으면 버린다. `ResultRows::new(fake_columns())`로 비운 뒤 `cx.spawn`으로 묶음을 차례로 만든다.
    - 각 묶음은 `cx.background_spawn`에서 `fake_chunk`로 만들고, 메인 스레드에서 `push_chunk` 후 상태를 갱신하고 `cx.notify()`한다.
    - `render_td`
      - `rows.cell(row, col)`을 `display_text(CELL_TEXT_MAX_CHARS)`로 바꾼다.
      - `Null`은 흐린 색으로 그린다.
      - 숫자(`Int`, `Float`, `Decimal`)는 오른쪽 정렬한다.
    - 상태 줄 문구
      - `Empty`: "결과 없음. Ctrl+Enter로 실행한다"
      - `Loading`: "가짜 데이터 받는 중: {n}행"
      - `Done`: "가짜 데이터 {n}행 × 20열"
  - `sql_editor.rs`, `main_view.rs`, `main.rs`: 위 인터페이스대로.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app` → 새 테스트와 기존 테스트 모두 통과
- [ ] **5. 공통 cargo 명령 세 가지 통과**
- [ ] **6. 실행 확인**: `cargo build --release -p dadb-app` 뒤 실행해 캡처로 본다(PC 잠금 해제 필요)
  - 시작 화면: 에디터와 빈 결과 표, 상태 줄 문구
  - Ctrl+Enter 뒤 진행 표시가 늘다가 "100,000행 × 20열"로 끝난다
  - 한글, 긴 메모(잘림 표시 `…`), NULL, NaN, 날짜·시각 셀이 깨지지 않는다
  - 맨 끝으로 스크롤하면 `id` 100000이 보인다
- [ ] **7. 단계 보고서**: `mydocs/working/task_7_stage2.md`(캡처로 본 내용 포함)
- [ ] **8. 커밋**: `Task #7: 2단계 - 결과 표와 가짜 데이터`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 3단계: 프레임 측정

**파일**
- 생성: `crates/app/src/scroll_probe.rs`(`#[cfg(feature = "frame-probe")]`), `scripts/measure_scroll.ps1`
- 수정: `crates/app/Cargo.toml`(`[features] frame-probe = ["gpui-kit/profiler"]`), `crates/app/src/main.rs`, `crates/app/src/main_view.rs`, `mydocs/manual/perf_measurement.md`, `mydocs/README.md`(날짜)
- 생성: `mydocs/working/task_7_stage3.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 2단계의 `ResultPanel::start_fake_load`, `status`, `table`, `TableState::scroll_to_row`, `visible_range`
- 만드는 것(`scroll_probe.rs`)
  - `pub const SCROLL_PROBE_ENV: &str = "DADB_SCROLL_PROBE";`
  - `pub enum Scenario { EndToEnd, Wheel, Jump }`. 결과 파일 표기는 `S1`, `S2`, `S3`.
  - `pub struct ScrollPlan`
    - `new(scenario: Scenario) -> Self`
    - `next_row(&mut self, elapsed: Duration, current: usize, page_rows: usize, total_rows: usize) -> Option<usize>`: 다음 프레임에 맨 위에 둘 행. `None`이면 시나리오가 끝났다.
  - `pub struct FrameRecord { scenario: Scenario, work_us: Option<u64>, draw_us: u64, missed: Option<u64>, layout_us: u64, prepaint_us: u64, paint_us: u64 }`
  - `pub fn records_from_events(events: &[FrameEvent], window: WindowId, scenario: Scenario) -> Vec<FrameRecord>`
    - 같은 창의 `Draw` 다음에 오는 `Present`와 짝짓는다. 작업 시간은 `FrameTiming::work(present.present_start)`, 놓친 갱신은 `missed_refreshes(present.present_start)`.
    - GPUI 프로파일러가 쓰는 방식과 같다.
  - `pub fn format_record(record: &FrameRecord) -> String`: 탭으로 나눈 한 줄. 비어 있는 값은 `-`.
- 결과 파일 형식(스크립트와의 약속)

  ```
  # frame-probe v1 window=1280x800 refresh_hz=<수|-> active=<true|false> rows=100000
  loaded <적재에 걸린 ms>
  S1	<work_us|->	<draw_us>	<missed|->	<layout_us>	<prepaint_us>	<paint_us>
  ...
  done
  ```

- [ ] **1. 실패하는 테스트 작성** (`cargo test -p dadb-app --features frame-probe`)
  - `end_to_end_moves_one_page_per_frame_and_stops_at_last_page`: 전체 100행, 한 화면 30행이면 0에서 시작해 30, 60, 70을 내고 다음은 `None`
  - `wheel_moves_three_rows_until_ten_seconds`: `elapsed` 9.9초면 현재 + 3, 10초면 `None`
  - `jump_alternates_last_and_first_row_twenty_times`: 전체 100행이면 99, 0, 99, 0, ...으로 40번 낸 뒤 `None`
  - `records_pair_draw_with_next_present`: 신호 시각이 있는 `Draw` 뒤 `Present` → 기록 1개, `work_us`는 `present_start - work_start`
  - `draw_without_signal_is_unmeasured`: 신호 시각이 없는 `Draw` → `work_us == None`(통과로 세지 않는다)
  - `events_of_other_windows_are_ignored`: 다른 `WindowId`의 이벤트는 기록되지 않는다
  - `format_record_writes_tab_separated_fields`: `S1\t12000\t9000\t0\t1000\t2000\t3000`, 빈 값은 `-`
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app --features frame-probe` → 모듈이 없어 컴파일 실패
- [ ] **3. 구현**
  - `scroll_probe.rs`: 위 인터페이스대로.
  - 측정 흐름(`frame-probe` 기능과 `DADB_SCROLL_PROBE`가 모두 있을 때만)
    1. `main.rs`가 창을 논리 1280×800으로 열고 경로를 `MainView`에 넘긴다.
    2. `MainView`가 창을 활성화(`window.activate_window()`)하고 가짜 적재를 시작한다.
    3. `Done`이 되면 머리 줄과 `loaded` 줄을 쓴다. 2초 기다린다(스크립트가 메모리를 읽는다).
    4. `gpui_kit::set_trace_enabled(true)` 뒤 시나리오 S1 → S2 → S3를 차례로 돌린다. 매 프레임 `window.on_next_frame`에서 `ScrollPlan::next_row`대로 `scroll_to_row`를 부르고, `FrameTimingCollector::collect_unseen`으로 모은 이벤트를 기록으로 바꾼다.
    5. 모두 쓰고 `done`을 쓴 뒤 `cx.quit()`한다. 파일 쓰기에 실패해도 종료한다.
  - 기능이 없는 빌드에는 이 코드가 컴파일되지 않는다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app --features frame-probe`와 `cargo test --workspace` 모두 통과
- [ ] **5. `scripts/measure_scroll.ps1`**
  - 인자: `-Exe`(기본 `target/frame-probe/release/dadb-app.exe`), `-Runs`(기본 5), `-TimeoutSeconds`(기본 600)
  - 회마다 결과 파일 경로를 `DADB_SCROLL_PROBE`에 넣고 띄운다. `loaded` 줄이 나오면 그 프로세스의 Private Bytes, 개인 작업 집합, Working Set을 읽는다(#6 메모리 스크립트와 같은 출처). 종료를 기다린다.
  - 시나리오별 출력
    - 프레임 수, 못 잰 프레임 수
    - 작업 시간 중앙값·99퍼센타일·최댓값(ms)
    - 16.7ms를 넘은 프레임 수, 놓친 갱신 합계
  - 회별 출력: 적재 시간, 적재 후 메모리, `active`, `refresh_hz`
  - 판정
    - `active=false`이거나 S1·S2에 못 잰 프레임이 있는 회는 "무효"로 표시하고 판정에서 뺀다.
    - 유효한 회가 5회 미만이면 "판정 불가"다.
    - 유효한 5회 모두에서 S1·S2의 넘은 프레임이 0이면 "통과", 아니면 "초과"다.
  - #6 스크립트와 같은 형식: PowerShell 7 전용, `[ValidateRange(1, 1000)]`로 `-Runs` 검사(#6 검토 M-6과 같은 실수를 하지 않는다)
- [ ] **6. 측정용 빌드와 스크립트 확인**: `cargo build --release -p dadb-app --features frame-probe --target-dir target/frame-probe` 뒤 `pwsh scripts/measure_scroll.ps1 -Runs 1`로 한 번 돌려 출력 형식을 확인한다. **PC 잠금이 풀려 있어야 하므로 시작 전에 작업지시자에게 알린다.**
- [ ] **7. 판정 측정**
  - `pwsh scripts/measure_scroll.ps1`(5회). 결과와 함께 적을 것: 기기 사양(#6과 같은 수집 명령), 화면 갱신 주기, 창 활성 상태.
- [ ] **8. 배포 빌드 재측정**
  - `cargo build --release -p dadb-app` 뒤 `cargo tree -p dadb-app -e features`에 `profiler`가 없는지 확인한다.
  - `pwsh scripts/measure_startup.ps1`, `pwsh scripts/measure_memory.ps1`로 콜드 스타트와 대기 메모리를 잰다. #6 기준값(197 ms, 102.0 MB)과 비교한다.
- [ ] **9. mimalloc 재측정** (#6에서 넘어온 일)
  - `mimalloc`을 잠시 넣고 측정용 빌드와 배포 빌드를 다시 만든다. 스크롤(5회), 적재 후 메모리, 대기 메모리를 잰다.
  - 넣지 않은 경우와 같은 순서로 번갈아 잰다(#6 검토 M-1: 구성을 묶어서 차례로 재면 편차가 섞인다).
  - 되돌린 뒤 `git status --short`, `git diff --stat`, `git grep -n mimalloc -- Cargo.toml Cargo.lock crates`로 남은 것이 없는지 확인한다.
- [ ] **10. 성능 측정 안내서**: `perf_measurement.md`
  - "스크롤 프레임 시간" 절 추가: 측정용 빌드 명령, 스크립트, 지표 뜻, 조건(잠금 해제, 창 활성, AC 전원), 판정, 결과 기록 형식
  - "10만 행 적재 후 메모리"를 결과 기록 형식에 더한다.
  - #6 검토 M-2(콜드 스타트 끝점은 최대 한 프레임 길게 잰다)도 이 문서를 고치는 김에 반영한다.
  - `last_verified`와 문서 목록 날짜를 맞춘다.
- [ ] **11. 공통 확인**: cargo 명령 세 가지, `--features frame-probe`로 clippy와 test, C1~C4
- [ ] **12. 단계 보고서**: `mydocs/working/task_7_stage3.md`
  - 기기 사양
  - 시나리오별 결과 표(회별, 종합), 판정
  - 적재 시간과 적재 후 메모리
  - 콜드 스타트·대기 메모리 비교(#6 → #7)
  - mimalloc 비교와 권고
- [ ] **13. 커밋**: `Task #7: 3단계 - 스크롤 프레임 측정`
- [ ] **14. G3 게이트에서 멈추고 승인을 요청한다.** mimalloc을 넣을지 작업지시자에게 묻는다. S1·S2에 넘은 프레임이 있으면 4단계에서 무엇을 시도할지(수행계획서 3.6절 범위)도 함께 보고한다.

---

## 4단계: 판정 반영과 문서 정리

**파일**
- 수정(결과에 따라): `crates/app/src/result_panel.rs` 등 개선 대상, `crates/app/Cargo.toml`과 `main.rs`(mimalloc을 넣기로 한 경우)
- 수정: `mydocs/tech/roadmap.md`, `mydocs/manual/rust_style.md`, `CLAUDE.md`, `mydocs/README.md`
- 생성(넘는 프레임이 남은 경우): `mydocs/troubleshootings/` 아래 문서
- 생성: `mydocs/working/task_7_stage4.md`

- [ ] **1. 넘는 프레임이 있었다면**
  - 3단계의 단계별 시간(레이아웃, prepaint, paint)으로 원인을 찾는다.
  - 수행계획서 3.6절의 범위에서 개선한다: 보이는 행 표시 문자열 캐시, 할당 줄이기, 열 너비 고정, 표시 글자 수, DataTable 옵션.
  - 개선마다 측정용 빌드로 다시 재서 효과를 표로 남긴다.
  - 그래도 넘으면 원인, 시도, 재현 방법을 `mydocs/troubleshootings/`에 남긴다(front matter, 문서 목록 등록). 멈추고 작업지시자에게 보고한다.
  - 넘는 프레임이 없었다면 코드는 바꾸지 않는다.
- [ ] **2. mimalloc 결정 반영**: 넣기로 했으면 3단계 9번의 변경을 넣고 두 측정을 다시 돌려 보고서에 적는다. rust_style.md 9절 M-MIMALLOC-APPS 행을 결정과 측정값으로 고친다(#6 검토 M-1의 "8 ms" 문구도 함께 바로잡는다).
- [ ] **3. rust_style.md 8절**: 1단계의 pedantic 후보 lint 결정을 반영한다(워크스페이스 `Cargo.toml` 주석 포함).
- [ ] **4. 로드맵**
  - P0-2 행과 Phase 0 합격 기준 표의 "측정 방법은 P0-2 수행계획서에서 정한다"를 [성능 측정](../manual/perf_measurement.md) 링크로 바꾼다.
  - 같은 표의 "측정 방법은 P0-1 수행계획서에서 정한다" 두 곳도 같이 고친다(#6 검토 M-7).
- [ ] **5. CLAUDE.md 9절**: 측정용 빌드와 `pwsh scripts/measure_scroll.ps1` 두 줄을 더한다.
- [ ] **6. 공통 확인**: cargo 명령(기능 있음·없음), C1~C4
- [ ] **7. 단계 보고서**: `mydocs/working/task_7_stage4.md`
- [ ] **8. 커밋**: `Task #7: 4단계 - 판정 반영과 문서 정리`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 새 검토자(가장 좋은 모델)가 브랜치 전체를 본다(#6과 같은 방식). 중요 이상은 고치고, 사소한 것은 최종 보고서 남은 일에 적는다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_7_report.md`
  - 판정(시나리오별 표), 측정 조건
  - 적재 후 메모리, 콜드 스타트·대기 메모리 비교
  - mimalloc 결정, pedantic 결정
  - 계획 대비 변경, 최종 검토 결과, 남은 일(#8 이후로 넘긴 것)
- [ ] **3. 커밋**: `Task #7: 최종 보고서`
- [ ] **4. G4 게이트에서 멈추고 승인을 요청한다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **5. push와 PR 생성**: `git push -u origin task/7-datatable-scroll`, `gh pr create --base main --title "Task #7: 10만 행 DataTable 스크롤 확인 (가짜 데이터)" --body-file <파일>`. PR 템플릿을 따르고 성능 측정값을 넣고 `closes #7`로 끝낸다.
- [ ] **6. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **7. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`. `gh issue view 7 --json state`로 이슈가 닫혔는지 확인한다.
