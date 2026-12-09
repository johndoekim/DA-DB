# Task #66 구현계획서: 값 패널과 레코드 보기

| 항목 | 값 |
|---|---|
| 이슈 | #66 |
| 브랜치 | `task/66-value-panel` |
| 마일스톤 | P2 |
| 수행계획서 | [task_66.md](task_66.md) |
| 작성일 | 2026-12-10 |
| 승인 | 2026-12-08 작업지시자의 이어서 진행 지시("여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G2에서 멈추지 않고 진행 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외: 이번 작업은 이어서 진행 지시에 따라 멈추지 않는다).

**목표:** 결과 표 오른쪽에 값 패널(고른 셀의 전체 값, JSON·XML 정리, 16진)과 레코드 보기(고른 행의 세로 목록)를 둔다. 읽기만 한다.

## 공통 제약

- 값 보기 변환(정리, 16진, 자르기)은 core의 순수 함수로 두고 단위 테스트한다(CLAUDE.md 8절).
- 값 글자는 고른 셀 하나만 만든다. 큰 값은 한도까지만 만든다(글자 1 MiB, 바이트 64 KiB. 2단계 측정으로 조정).
- 값 글자 만들기는 백그라운드 실행기에서 한다. `ResultRows`(값을 `Arc`로 나눠 가짐)를 넘기고 값은 복사하지 않는다. 늦게 끝난 앞 작업은 번호로 버린다.
- 패널 뷰는 처음 열 때 만든다. 닫혀 있으면 결과 표 경로와 메모리는 그대로다.
- 패널은 캐시한 뷰(`Entity::cached`)로 그린다. 표 스크롤로 다시 그리지 않는다.
- 단축키: F7(값), Shift+F7(행)은 `MainView` 키 문맥, Alt+↑·Alt+↓(앞뒤 행)는 결과 패널 키 문맥.
- 화면 문구는 한국어, 앱 코드는 색을 들지 않고 `cx.theme()`에서 읽는다(GPUI 가이드).
- 단계마다 커밋 전: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`(Docker 필요). 측정용 코드를 바꾼 단계는 `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`와 `cargo test -p dadb-app --features frame-probe`도.
- 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령)).
- 커밋 메시지: `Task #66: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 같은 커밋에 넣는다.

## 검토 시 주의할 점

1. 정렬하거나 열을 옮긴 뒤에도 패널이 보이는 셀의 값을 보이는지(보이는 행·열 → 받은 행·열)(2단계).
2. 고른 셀이 빠르게 바뀔 때 늦게 끝난 앞 값이 덮어쓰지 않는지(2단계).
3. JSON 정리가 문자열 안의 괄호·쉼표·따옴표 이스케이프를 건드리지 않는지, 키 순서와 수 표기가 그대로인지(1단계).
4. 맞지 않는 JSON·XML은 원문으로 보이는지(1단계).
5. 큰 값의 자르기가 글자 경계(UTF-8)에서 하는지(1단계).
6. 새 실행, 결과 탭 바꾸기, 연결 바꾸기에서 앞 결과의 값이 남지 않는지(2단계).
7. 패널을 닫으면 만든 값 글자를 놓는지(2단계).
8. 레코드 보기의 앞뒤 행이 끝에서 멈추는지, 더 받을 행이 남은 결과에서 끝 행 다음으로 가면 어떻게 되는지(3단계: 표의 다음 묶음 요청은 표가 스크롤로 하므로, 표를 그 행으로 스크롤해 같은 길을 탄다).

---

## 1단계: core 값 보기 함수

**파일**
- 생성: `crates/core/src/value/view.rs`
- 수정: `crates/core/src/value.rs`(모듈, 내보내기), `crates/core/src/lib.rs`(내보내기)
- 테스트: `view.rs`의 `#[cfg(test)]`

- [ ] **1. 실패하는 테스트**
  - `pretty_json`
    - 객체·배열을 두 칸 들여 쓴다. 키 순서, 수 표기(`1.50`, `1e3`), 문자열 안의 `{`·`,`·`\"`는 그대로다.
    - 빈 객체·배열은 `{}`·`[]` 한 줄이다.
    - 원문의 공백·줄바꿈은 버리고 다시 쓴다(문자열 안은 그대로).
    - 짝이 맞지 않음, 닫히지 않은 문자열, 최상위 값이 둘 → `None`
    - `{`·`[`로 시작하지 않는 값(`"x"`, `1`)은 그대로 둔다(`Some(원문)`).
  - `pretty_xml`
    - 중첩 요소를 들여 쓴다. 글자만 든 요소는 한 줄(`<a>x</a>`). 빈 요소(`<a/>`), 주석, CDATA, 처리 지시(`<?xml …?>`), 선언은 줄 하나.
    - 속성 안의 `>`(따옴표 안)는 태그 끝으로 보지 않는다.
    - 닫는 태그가 맞지 않음, 닫히지 않은 태그 → `None`
  - `hex_dump`: 한 줄에 16바이트, `00000000  48 65 6c 6c 6f …  |Hello|` 꼴. 마지막 줄의 빈 칸 맞춤, 출력할 수 없는 바이트는 `.`.
  - `ValueView::of(value, db_type, zone, limits)`
    - `Null` → `Null`, 빈 `Text` → `Empty`
    - `Json` → 정리한 글과 원문(`Formats { pretty: Some, raw }`)
    - `Text`가 JSON으로 읽히면 정리를 함께 준다. 아니면 원문만.
    - `db_type == "xml"`이거나 `<`로 시작하면 XML 정리를 시도한다.
    - `Bytes` → 16진. 크기 줄은 `바이트 N개`, 글자 값은 `글자 N개`.
    - 한도를 넘으면 앞부분만(글자 경계) 만들고 `truncated: Some(전체 크기)`를 둔다. 정리는 자른 글에는 하지 않는다(짝이 깨지므로 원문만).
    - 그 밖의 값(수, 날짜, 배열 등)은 `write_plain` 글자.
- [ ] **2. 실패 확인**: `cargo test -p dadb-core view` → 함수가 없다는 컴파일 오류
- [ ] **3. 구현**
  - `pub fn pretty_json(text: &str) -> Option<String>`, `pub fn pretty_xml(text: &str) -> Option<String>`, `pub fn hex_dump(bytes: &[u8]) -> String`
  - `pub struct ViewLimits { pub text_bytes: usize, pub bytes: usize }`, `pub const VIEW_LIMITS: ViewLimits`
  - `pub enum ValueView { Null, Empty, Shown(ShownValue) }`, `pub struct ShownValue { pub raw: String, pub pretty: Option<String>, pub format: ViewFormat, pub size: ValueSize, pub truncated: bool }`, `pub enum ViewFormat { Text, Json, Xml, Hex }`, `pub enum ValueSize { Chars(usize), Bytes(usize) }`
  - 문자열을 한 번 훑는 상태 기계로 만든다(트리를 만들지 않는다).
- [ ] **4. 통과 확인**: `cargo test -p dadb-core view`
- [ ] **5. 전체 확인**, **6. 보고서** `task_66_stage1.md`, **7. 커밋** `Task #66: 1단계 - 값 보기 함수`

## 2단계: 값 패널

**파일**
- 생성: `crates/app/src/value_panel.rs`(패널 뷰, 열림 상태 `Global`)
- 수정: `crates/app/src/result_panel.rs`(패널 자리, 선택 구독, 값 찾기), `crates/app/src/main_view.rs`(F7 동작과 키), `crates/app/src/main.rs`(모듈)
- 테스트: `value_panel.rs` 단위, `crates/app/src/main_view/tests/`의 화면 테스트(새 파일 `value_panel.rs`)

- [ ] **1. 실패하는 테스트**(화면)
  - `f7_opens_and_closes_value_panel`: F7 → 패널(`value-panel`)이 보인다. 다시 F7 → 없다.
  - `selected_cell_shows_full_value`: 긴 글자 셀(250자, 줄바꿈 포함)을 고르면 패널 에디터 값이 전체 값과 같다.
  - `json_cell_is_pretty_and_raw_on_request`: JSON 셀 → 정리한 글. `원문`을 누르면 원문.
  - `null_and_empty_are_told_apart`: NULL 셀 → `value-null` 라벨, 빈 문자열 → `value-empty` 라벨.
  - `bytes_cell_shows_hex`
  - `large_value_is_cut_and_told`: 한도를 넘는 값 → 앞부분과 `value-truncated` 알림
  - `sorted_table_shows_visible_cell`: 정렬한 뒤 첫 행 셀을 고르면 정렬된 첫 행의 값
  - `new_run_clears_value_panel`: 새로 실행하면 `셀을 고르면 값이 보인다` 안내
  - `stale_value_is_dropped`: 셀 A를 고르고 끝나기 전에 B를 고르면 B의 값만 남는다(백그라운드 작업을 잡아 두는 시험 도구로)
  - `typing_in_value_panel_changes_nothing`: 패널 에디터에서 글자를 쳐도 값이 그대로다
- [ ] **2. 실패 확인**: `cargo test -p dadb-app value_panel` → 컴파일 오류(없는 동작·뷰)
- [ ] **3. 구현**
  - `value_panel.rs`
    - `pub struct ValuePanelState { open: Option<PanelTab> }`(`Global`), `pub enum PanelTab { Value, Record }`
    - `pub struct ValuePanel`: `EditorState`(읽기 전용으로 그림, `soft_wrap(true)`, `line_number(false)`, `searchable(true)`), 지금 보이는 `ValueView`, 형식 고르기(`원문`·`정리`), 작업 번호, 백그라운드 작업
    - `show_cell(rows: ResultRows, row, col, db_type, cx)`: 번호를 올리고 `cx.background_spawn`으로 `ValueView::of`를 만든 뒤 번호가 같으면 에디터에 `set_value`
    - `clear(cx)`: 안내만 보이고 에디터 글을 비운다(메모리를 놓는다)
  - `result_panel.rs`
    - `ResultTableDelegate::cell_source(row, col) -> Option<(ResultRows, usize, usize, &ColumnInfo)>`(보이는 → 받은 번호)
    - 표 구독에 `SelectCell`·`SelectRow`를 더해 패널이 열려 있으면 `show_cell`을 부른다. 결과 탭 바꾸기, 새 실행, 연결 바꾸기에서 패널을 비운다.
    - 그리기: 패널이 열려 있으면 `h_resizable("result-split")`로 표와 패널(`resizable_panel().size(360px).size_range(240px..900px)`)을 나눈다. 패널은 `value_panel.clone().cached(…)`.
  - `main_view.rs`: `ToggleValuePanel`(F7) 동작이 `ValuePanelState`를 바꾸고 고른 탭의 결과 패널에 알린다(열 때 지금 선택을 보인다).
- [ ] **4. 통과 확인**: `cargo test -p dadb-app value_panel`
- [ ] **5. 큰 값 열기 시간**: release 빌드의 테스트 하나(`#[ignore]`, 손으로 돌림)로 1 MiB 한 줄 글자, 1 MiB 여러 줄 JSON, 64 KiB 바이트를 패널에 열고 다음 프레임까지 걸린 시간을 잰다. 한 프레임(16.7 ms)을 크게 넘으면 한도를 낮추거나 긴 줄의 줄 바꿈을 끄고 보고서에 적는다.
- [ ] **6. 전체 확인**, **7. 보고서** `task_66_stage2.md`, **8. 커밋** `Task #66: 2단계 - 값 패널`

## 3단계: 레코드 보기

**파일**
- 수정: `crates/app/src/value_panel.rs`(행 탭), `crates/app/src/result_panel.rs`(앞뒤 행 동작과 키), `crates/app/src/main_view.rs`(Shift+F7)
- 테스트: 같은 화면 테스트 파일

- [ ] **1. 실패하는 테스트**(화면)
  - `shift_f7_opens_record_view`: 셀을 고르고 Shift+F7 → `행` 탭, 열 이름과 값 줄들(`record-row-{열}`)
  - `record_view_follows_selected_row`: 다른 행의 셀을 고르면 그 행의 값
  - `next_and_previous_row_move_selection`: `다음 행`·Alt+↓ → 표의 선택이 다음 행이고 패널도 그 행. 첫 행에서 `이전 행`은 그대로.
  - `clicking_record_row_shows_value`: 줄을 누르면 그 셀이 골라지고 `값` 탭에 전체 값
  - `record_view_with_moved_columns`: 열을 옮긴 뒤 보이는 열 순서로 나온다
- [ ] **2. 실패 확인**, **3. 구현**
  - 행 탭은 `uniform_list`로 보이는 줄만 그린다. 줄: 열 이름(굵게), DB 타입(흐리게), 값(`display_text(200)`, NULL은 흐리게).
  - 앞뒤 행: 표의 `set_selected_cell(행±1, 열)`과 `scroll_to_row`. 끝 행에서는 멈춘다(더 받을 행이 있으면 표가 스크롤로 다음 묶음을 요청한다).
- [ ] **4. 통과 확인**, **5. 전체 확인**, **6. 보고서** `task_66_stage3.md`, **7. 커밋** `Task #66: 3단계 - 레코드 보기`

## 4단계: 확인과 문서

- [ ] **패널을 연 채 스크롤**
  - 측정용 스위치 `DADB_SCROLL_PROBE_PANEL=value`(frame-probe에서만 읽는다): 적재 뒤 첫 셀을 고르고 값 패널을 연 채 시나리오를 돈다. 결과 파일 헤더에 `panel=value|-`를 더한다. `measure_scroll.ps1 -ValuePanel`(조사용).
  - 자식 세션에서 2560×1440 `-Scenarios S1,S0,S2`를 `main`과 이 브랜치(패널 연 채)로 번갈아 3회씩 잰다. 작업 중앙값이 `main`보다 늘지 않는지(회별 범위가 겹치는지) 본다.
- [ ] **대기 메모리**: 자식 세션에서 `main`과 이 브랜치를 번갈아 잰다(`measure_memory.ps1 -Runs 5`).
- [ ] **실행 파일 크기**: release 크기를 `main`과 나란히 적는다.
- [ ] **화면 캡처**(`capture_app.ps1`, 밝게·어둡게): 값 패널(JSON 정리), 레코드 보기
- [ ] **문서**
  - `mydocs/tech/architecture.md` "결과 표": 값 패널과 레코드 보기(자리, 여닫기, 큰 값 한도, 정리 규칙, 캐시한 뷰)
  - `mydocs/manual/perf_measurement.md`: `-ValuePanel`, 헤더 `panel=`
  - `mydocs/manual/gpui_guide.md`: 읽기 전용 에디터와 캐시한 뷰에서 배운 것
  - `mydocs/tech/roadmap.md`: #66 결과 한 줄
  - `mydocs/README.md`: 고친 문서의 날짜
- [ ] **전체 확인**(frame-probe 두 명령 포함), C1~C4, **보고서** `task_66_stage4.md`, **커밋** `Task #66: 4단계 - 확인과 문서`

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**(새 서브에이전트)와 반영
- [ ] **2. 최종 보고서**: `mydocs/report/task_66_report.md`
- [ ] **3. 커밋**: `Task #66: 최종 검토 반영과 최종 보고서`
- [ ] **4. push와 PR 생성**: PR 템플릿을 따르고 `closes #66`으로 끝낸다.
- [ ] **5. CI 통과 뒤 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
