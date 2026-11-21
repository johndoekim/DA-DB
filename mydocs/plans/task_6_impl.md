# Task #6 구현계획서: Cargo 워크스페이스와 GPUI SQL 에디터 (한글 입력 확인)

| 항목 | 값 |
|---|---|
| 이슈 | #6 |
| 브랜치 | `task/6-workspace-sql-editor` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_6.md](task_6.md) |
| 작성일 | 2026-11-20 |
| 승인 | 2026-11-20 (G2, 실행 방식: 이 세션에서 직접 실행. 작업지시자 지시 "pr 전까지 쭉 진행"으로 남은 G3는 멈추지 않는다) |

> **실행하는 에이전트에게:** superpowers:executing-plans(또는 subagent-driven-development)로 단계별로 실행한다. 체크박스(`- [ ]`)로 진행을 표시한다. **각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).**

**목표:** 최종 크레이트 구조의 워크스페이스에 GPUI Kit SQL 에디터 창을 만들어 Windows Microsoft IME 한글 입력을 확인하고, 콜드 스타트·대기 메모리·바이너리 크기의 측정 방법과 기준값을 남긴다.

**구성:** 1단계에서 워크스페이스, lint, 빈 창을 만들어 Windows에서 GPUI가 빌드되고 뜨는지 본다. 2단계에서 SQL 에디터를 붙이고 작업지시자가 한글 입력을 확인한다. 3단계에서 앱에 준비 시각 기록을 넣고 측정 스크립트로 기준값을 잰다. 4단계에서 mimalloc 결정과 문서 갱신을 반영한다. 한글 입력(2단계)과 측정(3단계)을 나눈 이유는 한글 입력이 실패하면 3단계를 계속할지 작업지시자가 정하기 때문이다(수행계획서 3.5절).

**도구:** Rust 1.96(stable, MSVC), gpui-kit 0.10.0, PowerShell 7, git, gh

## 공통 제약

- Rust stable, edition 2024, workspace `resolver = "3"`. `rust-version`과 `rust-toolchain.toml`은 두지 않는다(rust_style 9절 M-MSRV 제외).
- 디렉터리와 패키지 이름(수행계획서 3.4절)

  | 디렉터리 | 패키지 | 종류 |
  |---|---|---|
  | `crates/app` | `dadb-app` | 바이너리 |
  | `crates/core` | `dadb-core` | 라이브러리 |
  | `crates/drivers/postgres` | `dadb-driver-postgres` | 라이브러리 |

- 의존성: `gpui-kit = "=0.10.0"`을 `[workspace.dependencies]`에 두고 `dadb-app`만 받는다. 기본 기능(`component`, `assets`)에 `tree-sitter-sql`을 더한다. `test-support`는 `dadb-app`의 `[dev-dependencies]`에서만 켠다. 이번 작업 중에 버전을 올리지 않는다. `Cargo.lock`을 커밋한다.
- 그 밖에 넣는 의존성은 `dadb-app`의 `anyhow`뿐이다. mimalloc은 4단계에서 작업지시자가 정한 경우에만 넣는다.
- lint: [rust_style.md 8절](../manual/rust_style.md#8-lint-정책)의 `[workspace.lints.clippy]`, `clippy.toml`, `dadb-core`의 `#![warn(missing_docs)]`를 그대로 넣는다. 크레이트마다 `[lints] workspace = true`. pedantic 예외는 걸리는 것을 보고 2단계에서 확정한다.
- 테스트 밖에서 `unwrap()`을 쓰지 않는다. 앱의 에러는 `anyhow`로 다룬다.
- release 빌드에서는 콘솔 창이 뜨지 않게 `crates/app/src/main.rs` 맨 위에 `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`를 둔다. 측정은 release 빌드로 하므로 콘솔 창 생성이 시작 시간에 섞이지 않는다.
- 단계마다 커밋 전에 `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`를 통과한다.
- 문서를 고친 단계는 [Task #1 구현계획서](task_1_impl.md#공통-확인-명령)의 C1~C4(깨진 링크, front matter, 문서 목록, BOM)를 실행한다. 모두 출력이 없어야 한다.
- 커밋 메시지: `Task #6: {N}단계 - {요약}`. 본문은 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 메시지는 파일이나 heredoc으로 넘긴다(`git commit -F`). 단계 보고서는 그 단계의 변경과 같은 커밋에 넣는다.
- 문서는 한국어, UTF-8(BOM 없음).

## 검토 시 주의할 점

테스트로 직접 잡히지 않지만 문제가 되기 쉬운 경우들이다.

1. **한국어 Windows에서 측정 스크립트가 실패하는 경우.** 성능 카운터 이름(`\Process(*)\Working Set - Private` 등)은 Windows 언어에 따라 지역화돼 `Get-Counter`에 영어 이름을 넣으면 실패한다. 지역화되지 않는 CIM 클래스(`Win32_PerfFormattedData_PerfProc_Process`, `Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory`)를 쓴다. → 3단계 4번, 7번
2. **에디터에 포커스가 가기 전 프레임을 준비 시각으로 기록하는 경우.** 콜드 스타트가 실제보다 짧게 나온다. 기록 콜백에서 포커스를 확인하고, 포커스가 없으면 다음 프레임으로 미룬다. → 2단계 1번(시작 시 포커스 테스트), 3단계 3번
3. **측정 환경변수가 없을 때 앱이 파일을 쓰거나 종료하는 경우.** 일반 실행이 바로 꺼지면 안 된다. 값이 비어 있어도 측정 모드가 아니다. → 3단계 1번(`probe_path` 테스트), 3단계 6번(일반 실행 확인)
4. **한글 글꼴로 대체되지 않아 글자가 깨지는 경우.** 기본 고정폭 글꼴에 한글이 없을 수 있다. 에디터 안내 문구를 한글로 두어 입력 전에도 보이게 한다. → 2단계 3번, 7번
5. **측정용 임시 변경(문법 강조 제외, mimalloc)이 커밋에 섞이는 경우.** → 3단계 8번(`git status`와 `git diff`로 원상태 확인)

---

## 1단계: 워크스페이스와 빈 창

**파일**
- 생성: `Cargo.toml`(워크스페이스), `Cargo.lock`, `clippy.toml`
- 생성: `crates/core/Cargo.toml`, `crates/core/src/lib.rs`
- 생성: `crates/drivers/postgres/Cargo.toml`, `crates/drivers/postgres/src/lib.rs`
- 생성: `crates/app/Cargo.toml`, `crates/app/src/main.rs`, `crates/app/src/main_view.rs`
- 생성: `mydocs/working/task_6_stage1.md`

**다른 단계와 주고받는 것**
- 만드는 것: `MainView`(창의 루트 뷰, `crates/app/src/main_view.rs`). 2단계에서 에디터를, 3단계에서 준비 시각 기록을 붙인다. `fn open_main_window(cx: &mut App) -> anyhow::Result<()>`(`main.rs`). 창 제목은 `DA-DB`.

- [ ] **1. 워크스페이스 `Cargo.toml`**: `members`(공통 제약의 세 디렉터리), `resolver = "3"`, `[workspace.package]`(`edition = "2024"`, `version = "0.1.0"`, `publish = false`), `[workspace.dependencies]`(`gpui-kit`는 이 단계에서 기본 기능만), `[workspace.lints.clippy]`(rust_style 8절 그대로). 루트에 `clippy.toml`(rust_style 8절 그대로).
- [ ] **2. `dadb-core`, `dadb-driver-postgres`**: 각 `Cargo.toml`은 `[workspace.package]`와 `[lints] workspace = true`를 받는다. `lib.rs`에는 크레이트 문서 주석(`//!`) 한두 줄만 둔다. `dadb-core`에는 `#![warn(missing_docs)]`. 서로 의존하지 않는다(필요해지는 #8에서 잇는다).
- [ ] **3. `dadb-app`**: `[dependencies]` `gpui-kit`(workspace), `anyhow`. `main.rs`는 `gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(...)` 안에서 `gpui_kit::init(cx)` 뒤 `open_main_window`를 부른다. `open_main_window`가 실패하면 표준 에러에 원인을 쓰고 `cx.quit()`한다. 표준 에러 출력에는 `#[expect(clippy::print_stderr, reason = "로깅 크레이트를 정하기 전까지 시작 실패를 알릴 곳이 표준 에러뿐이다")]`를 단다. `MainView`는 빈 `div().size_full()`을 그린다. 창 제목은 `WindowOptions`의 `titlebar`로 `DA-DB`.
- [ ] **4. 빌드와 lint 확인**: 공통 제약의 cargo 명령 세 가지. 걸린 pedantic lint 목록을 단계 보고서에 적는다. 통과는 코드를 고치거나 이유를 단 `#[expect]`로 하고, 워크스페이스 단위로 끌 lint는 2단계에서 정한다.
- [ ] **5. 실행 확인**: `cargo build --release -p dadb-app` 뒤 PowerShell로 띄워 창 제목과 콘솔 창 여부를 본다. 통과 기준: `MainWindowTitle`이 `DA-DB`이고, 콘솔 창이 따로 뜨지 않는다.
  ```powershell
  $p = Start-Process target/release/dadb-app.exe -PassThru; Start-Sleep 3; $p.Refresh(); $p.MainWindowTitle; Stop-Process $p
  ```
- [ ] **6. 단계 보고서**: `mydocs/working/task_6_stage1.md`. 첫 빌드 시간, 걸린 pedantic lint 목록, 5번 출력을 적는다.
- [ ] **7. 커밋**: `Task #6: 1단계 - 워크스페이스와 빈 창`
- [ ] **8. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 2단계: SQL 에디터와 한글 입력 확인

**파일**
- 생성: `crates/app/src/sql_editor.rs`
- 수정: `Cargo.toml`(`gpui-kit`에 `tree-sitter-sql`, pedantic 예외 확정), `crates/app/Cargo.toml`(`[dev-dependencies]` `gpui-kit` + `test-support`), `crates/app/src/main_view.rs`
- 생성: `mydocs/working/task_6_stage2.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 1단계의 `MainView`, `open_main_window`
- 만드는 것: `pub struct SqlEditor`(`Entity<EditorState>`를 가진 뷰), `SqlEditor::new(window: &mut Window, cx: &mut Context<Self>) -> Self`, `SqlEditor::focus(&self, window: &mut Window, cx: &mut App)`, `SqlEditor::is_focused(&self, window: &Window, cx: &App) -> bool`, `SqlEditor::text(&self, cx: &App) -> SharedString`. `MainView`는 `editor: Entity<SqlEditor>`를 갖고, 만들 때 에디터에 포커스를 준다. 3단계 준비 시각 기록이 `is_focused`를 쓴다.

- [ ] **1. 실패하는 테스트 작성**: `crates/app/src/main_view.rs`의 `#[cfg(test)] mod tests`, `#[gpui_kit::test]`. 각 테스트는 `cx.update(gpui_kit::init)` 뒤 `cx.add_window_view(|window, cx| MainView::new(window, cx))`로 창을 열고 프레임을 그린 다음 확인한다.
  - `editor_is_focused_on_start`: 다른 조작 없이 `editor.is_focused(window, cx)`가 `true`.
  - `typed_text_goes_into_editor`: 창에 `"SELECT 1"`을 입력(`TestWindowExt::input`)하면 `editor.text(cx) == "SELECT 1"`.
  - `hangul_composition_commits_every_syllable`: 에디터 상태의 `EntityInputHandler`로 Microsoft IME가 "한글 "을 입력할 때의 순서를 흉내 낸다. 표시된 각 줄 뒤에 프레임을 그린다.
    1. 조합 `ㅎ` → `하` → `한` (`replace_and_mark_text_in_range(None, s, None, ..)`). 이때 `text == "한"`, `marked_text_range == Some(0..1)`
    2. 확정 `한`(`replace_text_in_range(None, "한", ..)`) 뒤 조합 `ㄱ` → `그` → `글`
    3. 확정 `글` 뒤 `" "` 입력
    4. 최종 `text == "한글 "`(공백 하나), `marked_text_range == None`
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app` → `SqlEditor`가 없어 컴파일 실패.
- [ ] **3. 구현**: `sql_editor.rs`의 `SqlEditor`. 상태는 `EditorState::new(window, cx).language("sql").line_number(true).placeholder("여기에 SQL을 입력한다")`. `Render`는 `gpui_kit::component::input::Editor::new(&self.state)`를 크기 가득 그린다. `Cargo.toml`의 `gpui-kit` 기능에 `tree-sitter-sql`을 더한다. `MainView::new`에서 `SqlEditor`를 만들고 `focus`를 부른다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app` → 세 테스트 통과. 헤드리스 테스트가 Windows에서 돌지 않으면(수행계획서 5절) 원인을 단계 보고서에 적고, 그 테스트는 `#[ignore = "이유"]`로 두고 작업지시자에게 보고한다.
- [ ] **5. pedantic 예외 확정**: `cargo clippy --workspace --all-targets -- -D warnings`. 걸리는 lint마다 코드로 고칠지, `[workspace.lints.clippy]`에서 끌지(이유 주석), 그 자리에서 `#[expect(.., reason)]`으로 막을지 정한다. 기준: 이 프로젝트 코드 전반에 반복될 잡음이면 끄고, 한 곳뿐이면 `#[expect]`. 결정 표(lint, 걸린 위치 수, 처리, 이유)를 단계 보고서에 적는다. rust_style.md 반영은 4단계에서 한다.
- [ ] **6. 공통 cargo 명령 세 가지 통과.**
- [ ] **7. 실행과 글꼴 확인**: `cargo run --release -p dadb-app`. 안내 문구의 한글이 네모나 빈칸 없이 보이고, `SELECT 1`에 문법 강조 색이 들어가는지 본다. 글자가 깨지면 한글이 있는 고정폭 글꼴(예: 맑은 고딕을 대체 글꼴로)을 지정하고 바꾼 내용을 보고서에 적는다.
- [ ] **8. 작업지시자 한글 입력 확인 요청**: 작업지시자에게 아래를 요청하고 결과를 받는다.
  - 대상: release 빌드의 SQL 에디터
  - 항목: [IME 체크리스트](../manual/ime_checklist.md) 1~5번. 5번(후보창)은 한자 키로 연다.
  - IME: Microsoft IME **새 버전**, 그리고 **이전 버전**(설정 > 시간 및 언어 > 언어 및 지역 > 한국어 > 언어 옵션 > Microsoft 입력기 > 호환성 > "이전 버전의 Microsoft IME 사용"). 둘 다 통과해야 합격이다.
  - 실패하면 수행계획서 3.5절의 범위에서만 우회를 시도하고, 원인과 시도를 `mydocs/troubleshootings/`에 남긴다(front matter, 문서 목록 등록, C1~C4).
- [ ] **9. 단계 보고서**: `mydocs/working/task_6_stage2.md`. 확인 결과를 IME 버전별 표(항목 1~5 × 새 버전/이전 버전)로 적는다. Windows 버전, 확인한 사람(작업지시자)도 적는다.
- [ ] **10. 커밋**: `Task #6: 2단계 - SQL 에디터와 한글 입력 확인`
- [ ] **11. G3 게이트에서 멈추고 승인을 요청한다.** 실패했다면 3·4단계를 계속할지 함께 묻는다.

---

## 3단계: 측정

**파일**
- 생성: `crates/app/src/startup_probe.rs`
- 수정: `crates/app/src/main_view.rs`, `crates/app/src/main.rs`(모듈 등록)
- 생성: `scripts/measure_startup.ps1`, `scripts/measure_memory.ps1`
- 생성: `mydocs/manual/perf_measurement.md`, 수정: `mydocs/README.md`(문서 목록)
- 생성: `mydocs/working/task_6_stage3.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 2단계의 `SqlEditor::is_focused`, `MainView`
- 만드는 것(`startup_probe.rs`)
  - `pub const STARTUP_PROBE_ENV: &str = "DADB_STARTUP_PROBE";`
  - `pub fn probe_path(value: Option<OsString>) -> Option<PathBuf>`: 값이 없거나 비어 있으면 `None`
  - `pub fn ready_stamp(now: SystemTime) -> String`: UNIX epoch 이후 밀리초를 10진 정수 문자열로. epoch 이전이면 `"0"`
  - `pub fn record_ready(path: &Path, now: SystemTime) -> std::io::Result<()>`: `ready_stamp`를 파일에 쓴다
  - 스크립트와의 약속: 결과 파일 내용은 밀리초 정수 한 줄이다.

- [ ] **1. 실패하는 테스트 작성** (`startup_probe.rs`의 `#[cfg(test)]`)
  - `probe_path_is_none_without_value`: `probe_path(None) == None`, `probe_path(Some("".into())) == None`
  - `probe_path_keeps_given_path`: `probe_path(Some(r"C:\tmp\ready.txt".into())) == Some(PathBuf::from(r"C:\tmp\ready.txt"))`
  - `ready_stamp_is_epoch_millis`: `ready_stamp(UNIX_EPOCH + Duration::from_millis(1_700_000_000_123)) == "1700000000123"`
  - `record_ready_writes_stamp`: `std::env::temp_dir()` 아래 고유한 파일에 기록하면 내용을 `trim()`한 값이 `ready_stamp(같은 시각)`과 같다. 테스트 끝에 파일을 지운다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app startup_probe` → 모듈이 없어 컴파일 실패.
- [ ] **3. 구현**: `startup_probe.rs`의 네 항목. `MainView`는 만들 때 `probe_path(std::env::var_os(STARTUP_PROBE_ENV))`를 `startup_probe: Option<PathBuf>`에 담는다. `render`에서 `self.startup_probe.take()`가 `Some(path)`이면 `schedule_ready_record(window, self.editor.clone(), path)`를 부른다. `take()`로 꺼내므로 한 번만 걸린다.
  - `fn schedule_ready_record(window: &Window, editor: Entity<SqlEditor>, path: PathBuf)`(`main_view.rs`): `window.on_next_frame`으로 콜백을 건다. GPUI는 그리는 중에 건 콜백을 그 프레임을 그린 직후에 부른다.
  - 콜백에서 에디터에 포커스가 있으면 `record_ready(&path, SystemTime::now())` 뒤 `cx.quit()`하고, 없으면 `schedule_ready_record`를 다시 불러 다음 프레임으로 미룬다.
  - 기록에 실패해도 `cx.quit()`한다. 스크립트가 결과 파일이 없는 것으로 실패를 알아챈다.
- [ ] **4. `scripts/measure_startup.ps1`**: 인자 `-Exe`(기본 `target/release/dadb-app.exe`), `-Runs`(기본 10), `-Warmup`(기본 1), `-TimeoutSeconds`(기본 30).
  - 회마다 새 임시 파일 경로를 `DADB_STARTUP_PROBE`에 넣고, 실행 직전 `[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()`를 적고 `[Diagnostics.Process]::Start`로 띄운다. 종료를 기다린 뒤 파일의 밀리초에서 빼서 그 회의 시간으로 한다.
  - 시간 안에 끝나지 않거나 파일이 없으면 그 회를 실패로 표시하고 스크립트를 오류로 끝낸다.
  - 출력: 회별 값, 중앙값, 최댓값(Warmup 제외), 실행 파일 크기(바이트, MB).
- [ ] **5. 스크립트 확인 (콜드 스타트)**: `cargo build --release -p dadb-app` 뒤 `pwsh scripts/measure_startup.ps1`. 통과 기준: 10회 모두 값이 나오고, 각 값이 0보다 크고 `TimeoutSeconds`보다 작다.
- [ ] **6. 일반 실행 확인** (검토 시 주의할 점 3): 환경변수 없이 띄워 5초 뒤에도 프로세스가 살아 있는지 본다(`$p.HasExited`가 `False`).
- [ ] **7. `scripts/measure_memory.ps1`**: 인자 `-Exe`, `-Runs`(기본 5), `-WaitSeconds`(기본 10). 환경변수 없이 띄우고 `WaitSeconds` 뒤 다음을 읽은 다음 프로세스를 끝낸다. 출력은 항목마다 회별 값과 중앙값(MB).
  - Private Bytes: `Process.PrivateMemorySize64` (판정용)
  - Working Set: `Process.WorkingSet64`
  - 개인 작업 집합: CIM `Win32_PerfFormattedData_PerfProc_Process`의 `WorkingSetPrivate`(`IDProcess`로 찾는다)
  - GPU 전용 메모리: CIM `Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory`의 `DedicatedUsage`(이름이 `pid_{PID}_`로 시작하는 인스턴스의 합). 클래스가 없으면 "없음"으로 출력하고 계속한다.
- [ ] **8. 세 구성 측정** (수행계획서 3.3절)
  - 기준: 현재 코드
  - 문법 강조 제외: `Cargo.toml`에서 `tree-sitter-sql`만 빼고 release 빌드, 두 스크립트 실행 후 되돌린다.
  - mimalloc: 최신 `mimalloc`을 `dadb-app`에 넣고 `main.rs`에 `#[global_allocator] static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;`를 둔 상태로 같은 측정 후 되돌린다.
  - 되돌린 뒤 `git status --short`와 `git diff --stat`로 임시 변경이 남지 않았는지 확인하고 출력을 보고서에 붙인다(검토 시 주의할 점 5).
  - 재부팅 직후 1회는 작업지시자에게 요청한다. 어려우면 "미측정"으로 적는다.
- [ ] **9. `mydocs/manual/perf_measurement.md`**: front matter(`kind: guide`, `status: active`, `canonical: mydocs/manual/perf_measurement.md`, `last_verified`). 절: 언제 재는가(CLAUDE.md 3절) / 측정 조건(release 빌드, 캐시가 데워진 상태, 기기 사양 기록, 판정 지표) / 콜드 스타트 재기 / 대기 메모리 재기 / 바이너리 크기 / 기기 사양 수집 명령(`Get-CimInstance`로 CPU, RAM, GPU와 드라이버 버전, OS 버전) / 결과 기록 형식(표). 측정 방법을 정한 이유는 수행계획서로 링크한다. `mydocs/README.md` 문서 목록에 한 줄 추가.
- [ ] **10. 공통 cargo 명령 세 가지와 C1~C4 통과.**
- [ ] **11. 단계 보고서**: `mydocs/working/task_6_stage3.md`. 기기 사양, 세 구성의 결과 표(콜드 스타트 중앙값·최댓값, Private Bytes 중앙값, 개인 작업 집합, Working Set, GPU 전용 메모리, 바이너리 크기), 목표(1초, 150MB) 대비 판정, mimalloc 권고와 그 이유.
- [ ] **12. 커밋**: `Task #6: 3단계 - 측정 방법과 기준값`
- [ ] **13. G3 게이트에서 멈추고 승인을 요청한다.** mimalloc을 넣을지 작업지시자에게 묻는다.

---

## 4단계: 결정 반영과 문서 정리

**파일**
- 수정(mimalloc을 넣기로 한 경우): `crates/app/Cargo.toml`, `crates/app/src/main.rs`, `Cargo.lock`
- 수정: `CLAUDE.md`, `mydocs/manual/gpui_guide.md`, `mydocs/manual/rust_style.md`, `mydocs/tech/tech_stack.md`, `mydocs/tech/architecture.md`, `mydocs/tech/roadmap.md`, `mydocs/README.md`
- 생성: `mydocs/working/task_6_stage4.md`

- [ ] **1. mimalloc 결정 반영**: 넣기로 했으면 3단계 8번의 변경을 실제로 넣고 두 스크립트를 다시 돌려 값을 보고서에 적는다. 넣지 않기로 했으면 코드는 바꾸지 않는다.
- [ ] **2. CLAUDE.md**: 5절과 10절의 "gpui-component"를 "GPUI Kit(gpui-kit)"로 고친다. 9절 명령 블록을 실제 명령으로 바꾸고 "프로젝트를 셋업한 뒤 실제 명령으로 바꿀 것" 줄을 지운다(`cargo run -p dadb-app`, 측정 스크립트 두 줄 추가). 10절 표에 `| 성능에 영향을 줄 수 있는 변경을 했을 때 | mydocs/manual/perf_measurement.md |` 행을 추가한다.
- [ ] **3. gpui_guide.md**: 의존성 고정 문단을 수행계획서 3.1절대로 바꾼다(crates.io 정확한 버전과 `Cargo.lock`, 버전 올리기는 별도 커밋, 막히는 수정이 main에만 있으면 git `rev`로 전환). 이름 변경(gpui-component → GPUI Kit, 저장소 `longbridge/gpui-kit`)과 예제 위치를 고친다.
- [ ] **4. rust_style.md**: 8절의 "후보" 주석을 2단계에서 확정한 예외 목록과 이유로 바꾼다. 9절 M-MIMALLOC-APPS 행에 결정과 측정값 위치(3단계 보고서)를 적는다.
- [ ] **5. tech_stack.md, architecture.md, roadmap.md**: tech_stack UI 행을 GPUI Kit으로, architecture 크레이트 구조에 패키지 이름(`dadb-` 접두어)과 이유 한 줄, roadmap P0-1 행의 "GPUI와 gpui-component를 `rev`로 고정"을 "GPUI Kit을 정확한 버전으로 고정"으로 고친다.
- [ ] **6. 문서 목록**: 고친 문서의 front matter와 `mydocs/README.md` 목록의 `last_verified`를 오늘 날짜로 맞춘다.
- [ ] **7. 이슈 #6 본문**: 목표의 "GPUI와 gpui-component를 git `rev`로 고정"을 "GPUI Kit(`gpui-kit`)을 crates.io 정확한 버전으로 고정"으로, "SQL 에디터" 줄에 "SQL 문법 강조 포함"을 더한다. `gh issue view 6 --json body`로 받아 고친 뒤 `gh issue edit 6 --body-file <파일>`.
- [ ] **8. 확인**: 공통 cargo 명령 세 가지, C1~C4. 이슈 본문을 다시 조회해 바뀐 두 줄을 보고서에 붙인다.
- [ ] **9. 단계 보고서**: `mydocs/working/task_6_stage4.md`
- [ ] **10. 커밋**: `Task #6: 4단계 - 결정 반영과 문서 정리`
- [ ] **11. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `mydocs/report/task_6_report.md`. 한글 입력 판정(IME 버전별), 측정 기준값 표, 바이너리 크기, pedantic 예외, mimalloc 결정, 계획 대비 변경, 남은 일(#7 이후로 넘긴 것).
- [ ] **2. 커밋**: `Task #6: 최종 보고서`
- [ ] **3. G4 게이트에서 멈추고 승인을 요청한다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **4. push와 PR 생성**: `git push -u origin task/6-workspace-sql-editor`, `gh pr create --base main --title "Task #6: Cargo 워크스페이스와 GPUI SQL 에디터 (한글 입력 확인)" --body-file <파일>`. PR 템플릿을 따르고 성능 측정값(CLAUDE.md 3절)을 넣고 `closes #6`으로 끝낸다.
- [ ] **5. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **6. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`. `gh issue view 6 --json state`로 이슈가 닫혔는지 확인한다.
