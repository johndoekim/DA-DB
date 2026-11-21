# Task #7 2단계 보고서: 결과 표와 가짜 데이터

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

- **`crates/app/src/fake_result.rs`** (새 파일)
  - `FAKE_ROWS = 100_000`, `FAKE_CHUNK_ROWS = 1_000`, `fake_columns()`(20열), `fake_chunk(start_row, rows)`
  - 행·열 번호를 SplitMix64로 섞어 값을 정한다. 난수 크레이트는 쓰지 않았다.
  - 열 구성은 구현계획서 2단계 표 그대로다(한글 이름, 줄바꿈이 든 약 300자 메모, 10% NULL, 997행마다 NaN, 1009행마다 Infinity 등).
- **`crates/app/src/result_panel.rs`** (새 파일)
  - `ResultTableDelegate`: `ResultRows`를 DataTable에 잇는다.
    - `render_td`가 그 셀 하나만 `display_text(CELL_TEXT_MAX_CHARS = 200)`로 바꾸고 변환 횟수를 센다.
    - 셀은 한 줄로 그리고 넘치면 말줄임으로 자른다. NULL은 흐린 색이다.
    - 열 너비는 DB 타입으로 정하고, 숫자 열은 오른쪽 정렬이다.
  - `ResultPanel`: 표와 상태 줄(`Empty` / `Loading { received }` / `Done { rows }`)
    - `start_fake_load`: 진행 중인 적재 작업을 버리고 저장소를 비운다. 묶음은 백그라운드 실행기에서 만들고, 메인 스레드에서는 붙이기만 한다.
    - 상태 줄 문구: "결과 없음. Ctrl+Enter로 실행한다" / "가짜 데이터 받는 중: 12,000행" / "가짜 데이터 100,000행 × 20열"
- **`crates/app/src/sql_editor.rs`**
  - 에디터 상태의 `InputEvent::PressEnter { secondary: true }`(Ctrl+Enter)를 받아 `RunRequested` 이벤트를 보낸다. 에디터는 Ctrl+Enter를 줄바꿈 없이 "제출"로 다루므로 새 단축키를 만들지 않았다.
  - 테스트를 `gpui_kit::open_window`(Root 포함)로 바꿨다(#6 검토 M-8).
- **`crates/app/src/main_view.rs`**
  - 위 40%는 에디터, 아래는 결과 패널로 나눴다. `RunRequested`를 받으면 `start_fake_load`를 부른다.
  - `MainView::new(window, cx, startup_probe)`로 바꿔 측정 환경변수 읽기를 `main.rs`로 옮겼다(#6 검토 M-3).
  - 테스트도 `open_window`로 1280×800 창을 연다.
- **`crates/app/src/main.rs`**: 새 모듈 등록, 측정 환경변수를 읽어 `MainView`에 넘긴다.
- **`crates/app/Cargo.toml`**: `dadb-core = { path = "../core" }`

## 2. 계획과 달라진 점

- **`startup_probe_records_after_focused_frame` 테스트를 쓰지 않았다.**
  - 계획은 #6 검토 M-3에 맞춰 준비 시각 기록을 헤드리스로 시험하는 것이었다.
  - GPUI 0.3.12의 테스트 플랫폼은 다음 프레임 콜백(`on_next_frame`)을 일으키는 공개 API가 없다. 프레임 요청은 GPUI 내부 테스트에서만 쓰는 `simulate_frame_request`로만 할 수 있다.
  - 환경변수 읽기를 `main.rs`로 옮기는 구조 변경만 했다. 동작은 3단계에서 `measure_startup.ps1`로 다시 확인한다.
- **실행과 화면 확인(구현계획서 6번)을 3단계 측정 때 함께 한다.** 이 단계를 마칠 때 PC가 잠겨 있었다(잠금 화면, 입력 없음 약 3시간 20분). 화면 확인과 3단계 측정 모두 잠금 해제가 필요하므로 한 번에 한다. 확인 결과는 3단계 보고서에 적는다.
- **테스트 전용 접근자를 `#[cfg(test)]`로 두었다.** `converted_cells`, `reset_converted_cells`, `table`, `status`는 지금 테스트에서만 쓴다. 3단계 측정 코드가 쓰게 되면 `frame-probe` 기능 조건을 더한다.
- **`with_commas_groups_thousands` 테스트를 더했다.** 계획에 없던 상태 줄 쉼표 함수의 테스트다. 구현과 함께 썼고 실패를 먼저 보지는 않았다.

## 3. 테스트와 확인 결과

### 3.1 TDD

테스트를 먼저 쓰고 컴파일이 실패하는 것을 확인했다.

```
$ cargo test -p dadb-app      (구현 전)
error[E0061]: this function takes 2 arguments but 3 arguments were supplied   (MainView::new)
error[E0432]: unresolved import ...                                           (fake_result, result_panel)
error[E0609]: no field ... on type ...                                        (MainView.results 등)
```

구현 뒤 `dadb-app` 테스트 17개가 모두 통과했다(약 3초).

| 테스트 | 확인하는 것 |
|---|---|
| `fake_columns_has_twenty_named_columns` | 20열, 0번 `id`/`int8`, 19번 `note_ko`/`text` |
| `fake_chunk_is_deterministic` | 같은 행은 같은 값(표시 문자열로 비교) |
| `fake_rows_cover_every_value_kind` | 0~999행에 `Value` 14개 변형이 모두 나온다 |
| `fake_rows_include_korean_newlines_and_nan` | 한글, 줄바꿈, NaN이 있다 |
| `fake_chunk_ids_follow_row_numbers` | 99,000행부터 1,000행의 마지막 `id`가 100000 |
| `editor_is_focused_on_start` | 시작하면 에디터에 포커스(기존, 새 창 방식) |
| `typed_text_goes_into_editor` | 입력이 에디터에 들어간다(기존, 새 창 방식) |
| `ctrl_enter_loads_fake_result` | Ctrl+Enter → 100,000행, 상태 `Done`, 에디터 텍스트에 줄바꿈 없음 |
| `rerun_replaces_previous_result` | Ctrl+Enter 두 번 → 200,000이 아니라 100,000행 |
| `only_visible_cells_are_converted` | 한 프레임의 변환 횟수가 보이는 셀 수 이하 |
| `far_rows_show_their_own_values` | 99,990행으로 스크롤하면 보이는 범위에 들어가고 0열이 `99991` |
| `hangul_composition_commits_every_syllable` | 기존 한글 조합 테스트(새 창 방식) |
| `with_commas_groups_thousands` | `100000` → `100,000` |
| 그 밖 4개 | 기존 `startup_probe` 테스트 |

### 3.2 보이는 셀만 변환하는지

1280×800 테스트 창에서 결과 표에 보이는 범위는 13행 × 10열이었다. 한 프레임에 정확히 130개를 바꿨다.

```
visible rows 0..13 cols 0..10 converted 130
```

변이 확인: `render_td`가 그 행의 20열을 모두 바꾸게 잠시 고치면 테스트가 실패한다. 확인 뒤 되돌렸다.

```
2730 cells converted for 13 rows x 10 cols visible
test result: FAILED. 0 passed; 1 failed
```

### 3.3 lint

clippy가 지적한 것과 처리
- `manual_is_multiple_of` 5곳: `is_multiple_of`로 바꿨다.
- `doc_markdown` 3곳: `NaN`, `SplitMix64`, `DataTable`에 백틱을 달았다.
- `redundant_closure` 1곳: `ResultPanel::start_fake_load`를 그대로 넘겼다.
- `dead_code`: 테스트 전용 접근자를 `#[cfg(test)]`로 두었다(2절).

`usize` → `u64` 변환은 pedantic 변환 lint에 걸리지 않았다.

### 3.4 공통 확인

```
$ cargo fmt --all --check
(변경 없음)

$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s)

$ cargo test --workspace
dadb_app: 17 passed / dadb_core: 18 passed / dadb_driver_postgres: 0 / doctest: 0
```

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 3단계 측정 전에 PC 잠금 해제를 요청할 때 이 단계의 화면 확인도 함께 한다.
- 3단계 측정 코드가 `ResultPanel::{table, status}`, `ResultTableDelegate::converted_cells`를 쓰면 `#[cfg(any(test, feature = "frame-probe"))]`로 바꾼다.
- 테스트 창(1280×800)에서 결과 표에 보이는 행은 13행이다. 3단계 측정 창도 같은 크기라, S1(한 프레임에 한 화면)은 약 7,700프레임이 된다(100,000 ÷ 13).
