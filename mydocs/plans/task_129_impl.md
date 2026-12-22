# Task #129 구현계획서: GPUI Kit 0.10.0을 1.1.0으로 올리기

| 항목 | 값 |
|---|---|
| 이슈 | #129 |
| 브랜치 | `task/129-gpui-kit-1-1` |
| 마일스톤 | P2 |
| 수행계획서 | [task_129.md](task_129.md) |
| 작성일 | 2026-12-22 |
| 승인 | 2026-12-22 (G2). "응 승인 후 끝까지 쭉 진행" 지시에 따라 멈추지 않고 진행한다 |

**목표:** `gpui-kit` 1.1.0으로 올리고, 0.10.0에서 사용자가 보던 동작과 성능 목표를 지킨다.

## 공통 제약

- `gpui-kit = "=1.1.0"`, 기능은 지금처럼 `tree-sitter-sql`만 켠다. `gpui-fast`는 켜지 않는다.
- 확인 창 여덟(위험한 SQL, 잃는 작업 둘, 저장하지 않은 글, 셀 저장, SSH 호스트 키, 연결 삭제, 폴더 삭제)에서 Enter는 늘 `on_ok`로 간다. 포커스가 단추에 있어도 같다. Space는 포커스가 있는 단추를 누른다. 창을 연 직후에는 단추에 포커스가 없다.
- 내보내기·설정·연결 편집 같은 입력 창은 새 기본 동작을 따른다. 첫 컨트롤이 포커스를 받고, 포커스가 있는 단추가 Enter를 받는다. 0.10.0에서는 `취소` 단추에 옮긴 뒤 Enter를 쳐도 저장됐는데, 이쪽이 맞다.
- 한 줄 입력란에 붙여 넣은 글은 끝의 줄바꿈을 버린다. 가운데 줄바꿈은 공백 하나가 된다(새 버전의 동작). 원래 든 공백은 지우지 않는다.
- 앱은 원래 세션에서 띄우지 않는다. 자식 세션 스크립트로만 띄운다.
- 기준값은 `main`(f152613)의 #30 보고서다: 전체 테스트 2,450 통과, 측정용 빌드 앱 테스트 1,285 통과. 새로 실패한 테스트는 `main`에서도 돌려 견준다.

## 검토 시 주의할 점

1. 대화상자를 열고 바로 이어서 친 Space(한글 조합을 끝내는 키이기도 하다)로 확인 창이 닫히지 않아야 한다 → 1단계 테스트
2. 비밀번호 끝에 원래 든 공백은 붙여 넣어도 남아야 한다 → 1단계 테스트
3. Ctrl+End로 끝까지 간 뒤 이어서 받는 묶음이 지금처럼 온다 → 1단계 테스트(기존)
4. 창을 여는 일이 한 차례 늦어져도 첫 화면이 어긋난 테마로 깜빡이지 않는다 → 1단계 테스트(기존), 3단계 콜드 스타트
5. 캐시한 패널이 옛 화면을 남기지 않는다(접근성 트리 포함) → 1단계 `reuse.rs`, 2단계 `elements.txt`

---

## 1단계: 버전 올리기와 고치기

**파일**
- 생성: `crates/app/src/single_line.rs`
- 수정: `Cargo.toml`, `Cargo.lock`, `crates/app/src/`의 `main.rs`, `confirm_dialog.rs`, `host_key_dialog.rs`, `connection_dialog.rs`, `connection_dialog/ssh.rs`, `folder_dialog.rs`, `connection_panel.rs`, `export_dialog.rs`, `history_view.rs`, `result_filter.rs`, `result_panel.rs`, `result_panel/edit.rs`, `main_view.rs`
- 테스트: `main_view.rs`, `main_view/tests/`(새 파일 `confirm_keys.rs`, `paste.rs`, `jump.rs`), `sql_editor.rs`, `sql_workspace.rs`

- [ ] **1. 버전과 창 열기**: `Cargo.toml`의 버전과 주석을 고친다. `open_main_window`는 `open_window`의 작업을 기다리는 작업을 띄우고, 실패하면 지금처럼 `report_startup_failure`와 종료 코드 1로 끝낸다. 테스트는 `testing::open_window(cx, options, build) -> (AnyWindowHandle, Entity<V>)` 하나로 모은다. 작업을 띄운 뒤 `run_until_parked`로 끝내고 결과를 꺼낸다.
- [ ] **2. 컴파일 통과와 테스트 기준 보기**: `cargo test -p dadb-app`. 실패한 테스트를 원인별로 적는다. 이것이 아래 3~6의 실패하는 테스트가 된다.
- [ ] **3. 표의 스크롤**
  - 테스트(`jump.rs`): 500행 결과에서 Ctrl+End를 누르면 마지막 행이 `visible_range`에 든다. Shift+↓로 화면 아래까지 넓히면 지금 셀이 보인다. 값 패널의 다음 행(Alt+↓)도 같다. 셀 편집 중 ↓로 다음 행에 가도 같다.
  - 구현: `result_panel.rs`에 `reveal_cell(table: &mut TableState<_>, row, col, cx)`와 `reveal_row(table, row, cx)`. 고른 뒤 셀은 `ScrollStrategy::Center`와 `scroll_to_col`, 행은 내려가면 `Bottom`, 올라가면 `Top`으로 스크롤한다(0.10.0과 같다). `move_row`, `jump_row`, `extend_range`, `pick_column`, `edit.rs`의 새 행 더하기와 `apply_and_step`이 쓴다. 오른쪽 누름은 이미 보이는 셀이라 고르기만 한다.
- [ ] **4. 확인 창의 Enter**
  - 테스트(`confirm_keys.rs`): 확인 창을 연 직후 Space를 눌러도 창이 남는다. Tab으로 단추마다 옮겨 Enter를 눌러도 창이 남고 실행한 SQL이 없다. Tab으로 `실행`에 옮겨 Space를 누르면 실행한다. 연결·폴더 삭제 창은 단추에 포커스가 있어도 Enter가 삭제다.
  - 구현: `confirm_dialog.rs`에 `bind_keys(cx)`(문맥 `ConfirmFooter`의 `enter` → GPUI Kit `Confirm`), `confirm_footer(DialogFooter) -> impl IntoElement`(그 문맥을 단 `div`), `KeepFocus::hold(&self, window, cx)`(첫 그리기 뒤 GPUI Kit이 단추로 옮긴 포커스를 창으로 되돌린다).
- [ ] **5. 붙여넣기**
  - 테스트(`paste.rs`): 연결 창 비밀번호 칸에 `"p w \r\n"`을 붙이면 값이 `"p w "`이다. `"a\r\nb\n"`은 `"a b"`다. 고른 글을 바꾸고 Ctrl+Z 한 번으로 돌아온다. 셀 편집기도 같다.
  - 구현: `single_line.rs`의 `pub fn single_line_input(state: &Entity<InputState>) -> Input`(`on_paste`에서 바꿔 넣는다). 앱의 `Input::new` 아홉 곳이 쓴다.
- [ ] **6. 되돌리기**: 파일을 다시 읽느라 잠갔다 푼 에디터(내용이 바뀌지 않음), 값 패널에서 고친 뒤의 Ctrl+Z를 테스트로 확인한다. 기록이 사라지면 잠그는 방법을 바꾼다.
- [ ] **7. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, 측정용 빌드의 clippy와 앱 테스트(`--features frame-probe`)
- [ ] **8. 단계 보고서와 커밋**: `mydocs/working/task_129_stage1.md`, `Task #129: 1단계 - GPUI Kit 1.1.0`

## 2단계: 실제 앱 확인

**파일**: 고칠 것이 나온 곳, `scripts/`(요소 이름이 바뀌었으면)

- [ ] **1. release 빌드**: 브랜치와 `main`(기준 화면용)
- [ ] **2. 한글 입력**: 자식 세션에서 `check_ime.ps1`을 연결 없이, 테스트 PostgreSQL에 연결해서 돌린다. 통과 기준은 `main`과 같은 항목이 모두 통과하는 것
- [ ] **3. 화면**: `capture_app.ps1`로 첫 화면, 연결 창, 확인 창, 결과 표, 값 패널, 설정, 내보내기, 실행 기록을 밝게·어둡게 찍어 `main`과 견준다. `elements.txt`의 요소 수와 이름도 견준다
- [ ] **4. 쿼리 취소**: `check_cancel.ps1` 5회 모두 통과
- [ ] **5. 단계 보고서와 커밋**: 찾은 문제와 고친 것. `Task #129: 2단계 - 실제 앱 확인`

## 3단계: 성능과 문서

- [ ] **1. 비교 측정**: `compare_perf.ps1`로 콜드 스타트, 대기 메모리, 취소, 스크롤을 `main`과 번갈아 잰다. 나빠졌으면 멈추고 보고한다
- [ ] **2. 스크롤 목표 판정**: 원래 세션에서 잰다. PC를 비워야 하므로 시간을 정해 달라고 요청한다. 그동안 할 수 있는 일은 먼저 끝낸다
- [ ] **3. 문서**: `gpui_guide.md`, `ime_checklist.md`, `perf_measurement.md`, `tech_stack.md`, `roadmap.md`, `troubleshootings/datatable_large_window_scroll.md`
- [ ] **4. Linux 확인**: CI가 막혀 있으면 #30처럼 `rust:1` 컨테이너에서 fmt, clippy, test를 돌린다
- [ ] **5. 단계 보고서와 커밋**: `Task #129: 3단계 - 성능과 문서`

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 새 검토자에게 브랜치 전체를 맡기고 찾은 것을 고친다
- [ ] **2. 최종 보고서와 커밋**: `mydocs/report/task_129_report.md`, `Task #129: 최종 보고서`
- [ ] **3. push와 PR**: `closes #129`. CI를 확인한다
- [ ] **4. 머지**: 작업지시자가 머지까지 승인했다(2026-12-22). 스크롤 판정과 CI(또는 로컬 Linux 결과)가 통과하지 못하면 멈춘다
