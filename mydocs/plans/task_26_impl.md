# Task #26 구현계획서: CI와 측정 도구 정리

| 항목 | 값 |
|---|---|
| 이슈 | #26 |
| 브랜치 | `task/26-ci` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_26.md](task_26.md) |
| 작성일 | 2026-12-01 |
| 승인 | 2026-12-01 (G2, 작업지시자 "내가 쭉 진행이라고 했으면 pr 전까지 가야지") |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외). 이번 작업은 작업지시자가 "승인 후 쭉 진행"(2026-12-01)을 지시했으므로 G3와 G4에서 멈추지 않는다. 범위나 규칙을 바꿔야 하거나 판정을 통과하지 못하면 멈춘다. 실행은 이 세션에서 직접 한다.

**목표:** push마다 Linux 러너에서 fmt, clippy, 테스트(드라이버 통합 테스트 포함)를 돌리는 CI를 만들고, #6에서 미룬 사소한 항목 4건(M-4, M-5, M-6, M-9)을 고친다.

## 공통 제약

- **CI**
  - 파일: `.github/workflows/ci.yml`. 러너 `ubuntu-24.04` 하나
  - 도는 때: 모든 브랜치의 `push`와 `workflow_dispatch`. 같은 ref의 앞선 실행은 취소한다(`concurrency`, `cancel-in-progress: true`)
  - 권한: `contents: read`. 비밀값(secrets)은 쓰지 않는다
  - 액션: `actions/checkout@v7`, `Swatinem/rust-cache@v2`. Rust는 러너에 있는 `rustup`으로 stable과 `clippy`·`rustfmt`를 설치한다. 버전은 고정하지 않는다
  - 환경변수: `CARGO_TERM_COLOR=always`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=line-tables-only`(빌드 시간과 디스크를 줄이되, 패닉 위치는 파일과 줄로 남는다)
  - 명령(이 순서로):
    ```
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cargo test --workspace --locked
    ```
- **push와 CI 결과 기록**(이번 작업만, 수행계획서 2절)
  - 1단계부터 단계 커밋마다 `task/26-ci`를 push한다. PR은 G4 뒤에 만든다.
  - 1단계는 CI가 GitHub에서 통과해야 끝나므로, 단계 보고서를 변경 커밋과 따로 커밋한다(`1단계 보고서`). 작업 절차 2절 "단계 보고서는 그 단계의 변경과 같은 커밋에 넣는다"의 예외다.
  - 2~4단계는 보고서를 변경과 같은 커밋에 넣는다. 그 커밋을 push한 CI의 결과는 다음 단계 보고서(4단계는 최종 보고서)에 적는다. CI가 실패하면 다음 단계로 넘어가지 않고 고친다.
- **단계 커밋 전 로컬 확인(Windows)**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`. 3단계는 `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`와 `cargo test -p dadb-app --features frame-probe`도 돌린다. Linux CI는 `cfg(windows)` 코드를 보지 않기 때문이다.
- **측정**: [성능 측정](../manual/perf_measurement.md) 2절 조건을 따른다(release 빌드, 전원 연결, 빌드나 Docker 빌드가 도는 중에는 재지 않는다). 대기 메모리 판정은 테스트 컨테이너 `dadb-measure`에 연결한 상태(`-Connect`)로 하고, 연결하지 않은 값도 적는다. 비밀번호는 출력하거나 문서에 남기지 않는다.
- **커밋 메시지**: `Task #26: {N}단계 - {요약}`. 본문은 한국어로 쓰고 `Co-Authored-By` 줄로 끝낸다.

## 검토 시 주의할 점

1. **공유 러너에서 시간 한도 테스트가 흔들린다**("취소가 1초 안에" 등). 1단계에서 같은 커밋을 두 번(첫 실행과 다시 돌리기) 돌려 둘 다 통과하는지 본다. 한 번이라도 실패하면 한도를 늘리지 않고 원인과 함께 보고한 뒤 멈춘다.
2. **Linux에서만 다르게 동작하는 테스트**(경로 구분자, 파일 잠금과 지우기, 글꼴과 글자 폭, 설정 폴더 위치). 1단계 Docker 확인에서 잡는다. 테스트 코드나 `cfg` 분기를 조금 고치는 것을 넘어서면 멈추고 묻는다.
3. **측정 결과 파일을 새로만 만들 때 스크립트가 파일을 미리 만들면 측정이 깨진다.** 결과 파일을 쓰는 세 스크립트(`measure_startup`, `measure_scroll`, `check_cancel`)는 회마다 GUID 이름을 쓰고, 파일을 미리 만들지 않으며, 앱이 끝난 뒤에만 읽거나 덧붙이는 것을 확인했다. 3단계에서 `measure_startup.ps1` 정상 실행으로 다시 확인한다.
4. **시작 실패 메시지 상자가 측정 스크립트를 멈출 수 있다.** 확인을 누를 때까지 앱이 끝나지 않는다. 스크립트는 시간 초과로 프로세스를 끝내고 오류로 끝나야 한다. 3단계의 임시 실패 빌드로 확인한다.
5. **`-Exe` 경로**: 다른 폴더에서 상대 경로를 줄 때, 절대 경로를 줄 때, 기본값을 다른 폴더에서 쓸 때 각각 기대한 파일을 가리켜야 한다. 2단계에서 확인한다.

---

## 1단계: CI와 Linux 빌드

**파일**
- 생성: `.github/workflows/ci.yml`
- 수정: Linux에서 실패하는 곳이 나오면 해당 테스트나 `cfg` 분기(지금은 알 수 없다. 고친 곳과 이유를 보고서에 적는다)
- 보고서: `mydocs/working/task_26_stage1.md`

- [ ] **1. 이 PC의 Docker에서 Linux 빌드와 테스트를 맞춘다.** 저장소는 읽기 전용으로 붙이고, 빌드 결과와 레지스트리는 Docker 볼륨에 둔다. 공식 `rust:1` 이미지(Debian)를 쓰고, 마지막 확인은 GitHub의 Ubuntu 러너에서 한다.
  ```powershell
  docker run -d --name dadb-linux-ci -v "${PWD}:/src:ro" -v dadb-linux-target:/target `
    -v dadb-linux-cargo:/usr/local/cargo/registry -v /var/run/docker.sock:/var/run/docker.sock `
    -e CARGO_TARGET_DIR=/target -e CARGO_PROFILE_DEV_DEBUG=line-tables-only `
    -e TESTCONTAINERS_HOST_OVERRIDE=host.docker.internal -w /src rust:1 sleep infinity
  docker exec dadb-linux-ci bash -c "apt-get update && apt-get install -y --no-install-recommends <패키지> && rustup component add clippy rustfmt"
  docker exec dadb-linux-ci cargo fmt --all --check
  docker exec dadb-linux-ci cargo clippy --workspace --all-targets --locked -- -D warnings
  docker exec dadb-linux-ci cargo test --workspace --locked
  ```
  - 처음 넣어 볼 패키지: `pkg-config libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libfontconfig-dev libfreetype-dev`. 빌드 오류를 보고 더하거나 빼며, 최소 목록을 `ci.yml`과 기술 스택 문서에 쓴다.
  - 통과 기준: 세 명령이 모두 종료 코드 0으로 끝난다.
  - 컨테이너 안에서 testcontainers가 PostgreSQL 컨테이너에 붙지 못하면, 통합 테스트는 빼고 돌린다(`cargo test --workspace --locked --exclude dadb-driver-postgres`, `cargo test -p dadb-driver-postgres --lib --locked`). 이 경우 통합 테스트는 GitHub에서만 확인하고 보고서에 적는다.
- [ ] **2. Linux에서 실패한 곳을 고친다.** 고친 곳마다 원인과 고친 방법을 보고서에 적는다. 앱 동작을 바꿔야 하면 멈추고 묻는다(검토 시 주의할 점 2번). 고친 뒤 Windows 로컬 확인도 다시 통과해야 한다.
- [ ] **3. `ci.yml`을 쓴다.** 공통 제약의 값을 그대로 쓴다. 패키지 목록만 1번에서 정한 값으로 채운다.
  ```yaml
  name: CI
  on:
    push:
    workflow_dispatch:
  concurrency:
    group: ci-${{ github.ref }}
    cancel-in-progress: true
  permissions:
    contents: read
  env:
    CARGO_TERM_COLOR: always
    CARGO_INCREMENTAL: 0
    CARGO_PROFILE_DEV_DEBUG: line-tables-only
  jobs:
    check:
      name: fmt, clippy, test
      runs-on: ubuntu-24.04
      timeout-minutes: 90
      steps:
        - uses: actions/checkout@v7
        - name: GPUI가 Linux에서 쓰는 시스템 패키지
          run: sudo apt-get update && sudo apt-get install -y --no-install-recommends <1번에서 정한 목록>
        - name: Rust stable
          run: rustup toolchain install stable --profile minimal --component clippy,rustfmt && rustup default stable
        - uses: Swatinem/rust-cache@v2
        - run: cargo fmt --all --check
        - run: cargo clippy --workspace --all-targets --locked -- -D warnings
        - run: cargo test --workspace --locked
  ```
- [ ] **4. 로컬 확인(Windows)**: 공통 제약의 세 명령
- [ ] **5. 커밋과 push**: `Task #26: 1단계 - CI 워크플로와 Linux 빌드`, `git push -u origin task/26-ci`
- [ ] **6. GitHub에서 확인한다**: `gh run watch`로 첫 실행(캐시 없음)을 본다. 실패하면 고쳐서 `Task #26: 1단계 - CI 고침({원인})`으로 커밋하고 push한다. 디스크가 모자라 실패하면 러너에 미리 깔린 큰 도구(`/usr/share/dotnet`, `/usr/local/lib/android` 등)를 지우는 단계를 체크아웃 다음에 더한다.
  - 통과 기준: 세 단계가 모두 성공하고, 통합 테스트가 건너뛰지 않고 실제로 돌았다(테스트 출력에 `dadb_driver_postgres`의 통합 테스트 결과가 나온다).
- [ ] **7. 시간과 흔들림을 확인한다**: 통과한 실행을 `gh run rerun <id>`로 한 번 더 돌린다(캐시 사용). 두 실행의 단계별 시간(`gh run view <id> --json jobs`)을 적는다. 두 번 모두 통과해야 한다(검토 시 주의할 점 1번).
- [ ] **8. 정리**: `docker rm -f dadb-linux-ci`. 볼륨(`dadb-linux-target`, `dadb-linux-cargo`)은 작업이 끝날 때 지운다.
- [ ] **9. 단계 보고서**: Linux 패키지 목록, 고친 곳, CI 실행 링크와 결과, 캐시 없음·있음 시간, 러너 디스크 여유(필요하면), 한 달 사용 시간 어림의 근거
- [ ] **10. 커밋과 push**: `Task #26: 1단계 보고서`. 이 커밋의 CI 결과는 2단계 보고서에 적는다.
- [ ] **11. G3**: "쭉 진행" 지시에 따라 멈추지 않는다. 보고서 `승인` 칸에 그 지시를 적는다.

---

## 2단계: 측정 스크립트 경계 (M-6)

**파일**
- 수정: `scripts/measure_startup.ps1`, `scripts/measure_memory.ps1`, `scripts/measure_scroll.ps1`, `scripts/check_cancel.ps1`, `scripts/check_ime.ps1`
- 보고서: `mydocs/working/task_26_stage2.md`

**바꾸는 것**
- **`-Exe` 경로(다섯 스크립트)**: 지금의 `$exePath = if ([IO.Path]::IsPathRooted($Exe)) { $Exe } else { Join-Path $repoRoot $Exe }`를 다음으로 바꾼다. 도움말(`.DESCRIPTION`)에 "직접 준 상대 경로는 지금 폴더 기준, 기본값은 저장소 기준"을 한 줄 적는다.
  ```powershell
  $exePath = if ($PSBoundParameters.ContainsKey('Exe')) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Exe) } else { Join-Path $repoRoot $Exe }
  ```
- **`measure_startup.ps1`**
  - `[ValidateRange(1, 1000)] [int]$Runs`, `[ValidateRange(0, 100)] [int]$Warmup`, `[ValidateRange(1, 600)] [int]$TimeoutSeconds`. 기본값은 그대로(10, 1, 30)다.
  - `Measure-Once`를 `try`/`finally`로 감싼다. `finally`에서 프로세스가 살아 있으면 `Kill()` 뒤 `WaitForExit()`하고, 결과 파일이 있으면 지운다. 시간 초과 메시지는 그대로 둔다.
- **`measure_memory.ps1`**
  - `[ValidateRange(1, 100)] [int]$Runs`, `[ValidateRange(1, 600)] [int]$WaitSeconds`. 기본값은 그대로(5, 10)다.
  - 개인 작업 집합 조회(`Win32_PerfFormattedData_PerfProc_Process`)를 `Get-PrivateWorkingSet([int]$procId)` 함수로 빼고, 실패하면 `$null`을 돌려준다(GPU 조회 함수와 같은 방식). 출력은 "없음"이 되고 판정(Private Bytes)은 계속한다.

- [ ] **1. 고치기 전 동작을 확인한다**: `pwsh scripts/measure_startup.ps1 -Runs 0` → 지금은 "판정 … 통과"가 나온다(고칠 대상 확인).
- [ ] **2. 위 내용을 고친다.**
- [ ] **3. 잘못된 인자**: 다음이 모두 매개변수 검증 오류로 끝나고 앱을 띄우지 않는다.
  - `measure_startup.ps1 -Runs 0`, `-Warmup -1`, `-TimeoutSeconds 0`
  - `measure_memory.ps1 -Runs 0`, `-WaitSeconds 0`
- [ ] **4. `-Exe` 경로** (`cargo build --release -p dadb-app` 뒤)
  - `target` 폴더에서 `pwsh ../scripts/measure_startup.ps1 -Exe release/dadb-app.exe -Warmup 0 -Runs 1` → 1회 값이 나온다.
  - `target` 폴더에서 `pwsh ../scripts/measure_startup.ps1 -Warmup 0 -Runs 1`(기본값) → 1회 값이 나온다.
  - 저장소 루트에서 `pwsh scripts/measure_startup.ps1 -Exe release/dadb-app.exe -Runs 1` → `실행 파일이 없다: D:\BAK\Source\DA-DB\release\dadb-app.exe`
  - 절대 경로 `-Exe D:\BAK\Source\DA-DB\target\release\dadb-app.exe` → 1회 값이 나온다.
  - `measure_scroll.ps1`, `check_cancel.ps1`, `check_ime.ps1`: `target` 폴더에서 `-Exe none.exe`(필수 인자는 형식만 맞는 값) → 오류 경로가 `D:\BAK\Source\DA-DB\target\none.exe`다. 실제 측정은 돌리지 않는다(경로 처리만 바뀌었다).
- [ ] **5. 시간 초과**: `pwsh scripts/measure_startup.ps1 -Exe C:\Windows\System32\charmap.exe -Warmup 0 -Runs 1 -TimeoutSeconds 2` → `1회: 2초 안에 끝나지 않았다`. 실행 전후로 `charmap` 프로세스 수가 같고, 임시 폴더에 새 `dadb_ready_*`·`dadb_config_*`가 남지 않는다.
- [ ] **6. 기준값(3단계 변경 전 앱)을 잰다**: `pwsh scripts/measure_startup.ps1`(10회), `dadb-measure` 컨테이너를 띄워 `measure_memory.ps1 -Connect … -Container dadb-measure`(5회)와 연결하지 않은 값(5회). 실행 파일 크기를 적는다. 측정이 끝나면 컨테이너를 지운다.
- [ ] **7. 로컬 확인(Windows)**: 공통 제약의 세 명령
- [ ] **8. 단계 보고서**: 3~6번 결과, 1단계 보고서 커밋의 CI 결과, 성능 카운터 실패 분기는 코드로만 확인했다는 점(일부러 실패시킬 방법이 없다)
- [ ] **9. 커밋과 push**: `Task #26: 2단계 - 측정 스크립트 경계`. CI가 통과한 뒤 3단계로 간다.
- [ ] **10. G3**: 1단계와 같다.

---

## 3단계: 앱의 시작 실패와 측정 파일 (M-4, M-5, M-9)

**파일**
- 생성: `crates/app/src/probe_file.rs`
- 수정: `crates/app/src/main.rs`, `crates/app/src/startup_probe.rs`, `crates/app/src/cancel_probe.rs`(`finish`), `crates/app/src/scroll_probe.rs`(`loading`), `crates/app/Cargo.toml`
- 테스트: `probe_file.rs`, `startup_probe.rs`, `main.rs`의 `#[cfg(test)]` 모듈
- 보고서: `mydocs/working/task_26_stage3.md`

**인터페이스**
- `probe_file::write_new(path: &Path, contents: &str) -> std::io::Result<()>`: 측정 환경변수가 가리키는 파일을 새로 만들어 쓴다(`OpenOptions::new().write(true).create_new(true)`). 이미 있으면 `ErrorKind::AlreadyExists`로 실패하고 내용은 그대로 둔다. `startup_probe::record_ready`, `cancel_probe`의 `finish`, `scroll_probe`의 `loading`(첫 쓰기)이 쓴다. `scroll_probe`가 나중에 덧붙이는 쓰기(`append`)는 그대로다.
- `main.rs`
  - `const STARTUP_FAILURE_EXIT_CODE: i32 = 1;`
  - `fn startup_failure_text(err: &anyhow::Error) -> String`: `창을 열지 못했습니다: {err:#}`(지금 문구 그대로)
  - `fn report_startup_failure(err: &anyhow::Error)`: 표준 에러에 쓰고, Windows에서는 `show_error_box(WINDOW_TITLE, &text)`를 부른다.
  - `#[cfg(windows)] fn show_error_box(title: &str, text: &str)`: `MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), MB_OK | MB_ICONERROR)`. `unsafe` 블록에 `// SAFETY:` 주석을 단다.
  - `main`의 실패 갈래: `cx.quit()` 대신 `report_startup_failure(&err); std::process::exit(STARTUP_FAILURE_EXIT_CODE)`. 창이 열리기 전이라 정리할 것이 없다. `quit` 뒤 `run`이 돌아오지 않는 OS(macOS)에서도 종료 코드가 정해진다.
- `crates/app/Cargo.toml`: `windows`를 Windows에서 늘 의존한다. 측정용 기능은 `frame-probe`가 켠다.
  ```toml
  # 시작 실패 메시지 상자(MessageBoxW). GPUI가 이미 같은 버전과 기능으로 넣고 있어 새 패키지가 아니다.
  [target.'cfg(windows)'.dependencies]
  windows = { workspace = true, features = ["Win32_Foundation", "Win32_UI_WindowsAndMessaging"] }

  [features]
  # 측정용 빌드: UI 스레드 CPU 시간, 페이지 폴트, QPC 시각용 Windows 기능을 더 켠다.
  frame-probe = ["gpui-kit/profiler", "windows/Win32_System_Threading", "windows/Win32_System_WindowsProgramming",
                 "windows/Win32_System_ProcessStatus", "windows/Win32_System_Performance"]
  ```
  Linux에서 `windows/...` 기능 이름 때문에 Cargo가 거부하면, 측정용 기능을 기본 기능 목록에 함께 두는 방식으로 바꾸고 보고서에 적는다(배포 실행 파일에는 쓰지 않는 함수라 들어가지 않는다).

- [ ] **1. 실패하는 테스트를 쓴다**(테스트 임시 폴더는 `tempfile::tempdir()`)
  - `probe_file::write_new_creates_file_with_contents`: `write_new(dir/"a.txt", "123")`이 `Ok`이고 파일 내용이 `"123"`이다.
  - `probe_file::write_new_keeps_existing_file`: 파일에 `"옛 내용"`을 써 둔 뒤 `write_new(path, "123")`의 에러 종류가 `ErrorKind::AlreadyExists`이고 내용은 `"옛 내용"`이다.
  - `startup_probe::ready_stamp_before_epoch_is_zero`: `ready_stamp(UNIX_EPOCH - Duration::from_millis(1)) == "0"`
  - `startup_probe::record_ready_writes_stamp`(고쳐 쓴다): `record_ready(path, UNIX_EPOCH + 1_700_000_000_123ms)` 뒤 파일 내용이 정확히 `"1700000000123"`이다(`ready_stamp` 결과와 비교하지 않는다).
  - `startup_probe::record_ready_keeps_existing_file`: 이미 있는 파일에 `record_ready`가 실패하고 내용은 그대로다.
  - `main::startup_failure_text_shows_causes`: `anyhow!("디스플레이 없음").context("창 만들기 실패")` → `"창을 열지 못했습니다: 창 만들기 실패: 디스플레이 없음"`
- [ ] **2. 실패를 확인한다**: `cargo test -p dadb-app -- probe_file startup_probe startup_failure` → `write_new`와 `startup_failure_text`가 없어 컴파일 오류가 난다.
- [ ] **3. 구현한다**: 위 인터페이스대로. `cancel_probe`와 `scroll_probe`의 `std::fs::write`를 `write_new`로 바꾼다. 실패를 무시하는 지금의 처리(`let _ =`)와 그 주석은 그대로 둔다.
- [ ] **4. 통과를 확인한다**: `cargo test -p dadb-app` 통과, `cargo test -p dadb-app --features frame-probe` 통과
- [ ] **5. 시작 실패를 실제로 확인한다**(임시 변경, 커밋하지 않는다)
  - `open_main_window` 첫 줄에 `anyhow::bail!("확인용 실패");`를 넣고 `cargo build --release -p dadb-app --target-dir target/m4-check`로 빌드한다. 측정용 release 실행 파일을 덮어쓰지 않으려고 폴더를 나눈다.
  - 실행하면 제목 "DA-DB", 내용 "창을 열지 못했습니다: 확인용 실패"인 메시지 상자가 뜬다. 캡처를 `target/measure/`에 둔다. 확인(Enter)을 누르면 종료 코드가 1이다.
  - `pwsh scripts/measure_startup.ps1 -Exe target/m4-check/release/dadb-app.exe -Warmup 0 -Runs 1 -TimeoutSeconds 5` → `1회: 5초 안에 끝나지 않았다`. 앱 프로세스가 남지 않는다(검토 시 주의할 점 4번).
  - 임시 줄을 지우고 `git diff`에 남지 않았는지 확인한다. `target/m4-check`를 지운다.
- [ ] **6. 측정 파일이 그대로 동작하는지 본다**: `pwsh scripts/measure_startup.ps1`(10회)이 결과 파일을 읽어 끝까지 돈다(검토 시 주의할 점 3번). 이 값이 변경 뒤 콜드 스타트다.
- [ ] **7. 성능을 잰다**: 대기 메모리(연결함 5회, 연결 안 함 5회)와 실행 파일 크기. 2단계 기준값과 비교해 보고서에 적는다.
- [ ] **8. 로컬 확인(Windows)**: 공통 제약의 세 명령과 `frame-probe` clippy·테스트
- [ ] **9. 단계 보고서**: 테스트 결과, 메시지 상자 확인(캡처 경로), 측정값 비교, 2단계 커밋의 CI 결과
- [ ] **10. 커밋과 push**: `Task #26: 3단계 - 시작 실패와 측정 파일`. CI가 통과한 뒤 4단계로 간다.
- [ ] **11. G3**: 1단계와 같다.

---

## 4단계: 문서

**파일**
- 수정: `mydocs/manual/hyper_waterfall.md`, `CLAUDE.md`, `.github/pull_request_template.md`, `mydocs/manual/perf_measurement.md`, `mydocs/tech/tech_stack.md`
- 보고서: `mydocs/working/task_26_stage4.md`

- [ ] **1. 작업 절차**(`hyper_waterfall.md`)
  - 2절 표 7행: push하고 PR을 만든 뒤 **PR의 CI가 통과했는지 확인하고** G5 승인을 요청한다. 실패하면 고치고 다시 확인한다.
  - 2절 목록: CI(`.github/workflows/ci.yml`)는 push마다 Linux에서 같은 세 명령을 돈다. Windows 전용 코드는 보지 않으므로 커밋 전 로컬 확인을 대신하지 않는다.
  - 1절 "쭉 진행" 예외: 작업지시자가 정한 대로 고친다(#25, #26 정정). "쭉 진행"을 받으면 G2(구현계획서)에서도 멈추지 않고, 계획의 확인 항목과 검토한 안은 AI의 권고대로 정해 계획서에 적는다. 1단계부터 PR 생성까지 묻지 않는다. 판정을 통과하지 못하면 멈추고, G5 머지는 따로 승인받는다. 고친 날짜와 이유(두 번의 정정)를 적는다.
  - `last_verified`를 2026-12-01로 바꾼다.
- [ ] **2. CLAUDE.md**: 4절 흐름의 G5를 "**G5** 머지 승인(PR의 CI 통과 뒤)"으로 바꾼다. 4절 "예외" 줄을 작업 절차 1절과 같게 고친다. 9절 명령어 블록에 `# CI(.github/workflows/ci.yml)가 push마다 Linux에서 fmt·clippy·test를 돈다` 한 줄을 더한다.
- [ ] **3. PR 템플릿**: "테스트 결과"에 `- CI: <!-- 실행 링크와 결과 -->` 줄을 더한다.
- [ ] **4. 성능 측정**(`perf_measurement.md`)
  - 1절 끝: 스크립트의 `-Exe`는 직접 준 상대 경로를 지금 폴더 기준으로, 기본값을 저장소 기준으로 푼다.
  - 3절 인자: `-Runs` 1~1000, `-Warmup` 0~100, `-TimeoutSeconds` 1~600. 앱이 창을 열지 못하면 종료 코드 1로 끝나고 Windows에서는 메시지 상자를 띄운다. 스크립트는 시간 초과로 끝낸다.
  - 4절 인자: `-Runs` 1~100, `-WaitSeconds` 1~600. 개인 작업 집합 조회가 실패하면 "없음"으로 출력하고 판정은 계속한다.
  - 측정 결과 파일은 앱이 새로 만들 때만 쓴다(이미 있으면 쓰지 않는다).
  - `last_verified`를 바꾼다.
- [ ] **5. 기술 스택**(`tech_stack.md`): CI 줄. GitHub Actions `ubuntu-24.04` 하나, push마다 fmt·clippy·test(드라이버 통합 테스트는 러너의 Docker), Linux 시스템 패키지 목록(1단계), Windows 전용 코드는 로컬에서 확인한다는 점, 고른 이유(수행계획서 3절). `last_verified`를 바꾼다.
- [ ] **6. 남은 문구 확인**: `mydocs/manual`, `mydocs/tech`, `CLAUDE.md`에서 바뀐 동작과 어긋나는 문구를 찾는다(`창을 열지 못`, `-Runs`, `-Exe`, `cx.quit`, `덮어`). 고친 링크가 열리는지 본다.
- [ ] **7. 로컬 확인(Windows)**: 공통 제약의 세 명령
- [ ] **8. 단계 보고서**: 고친 문서와 위치, 3단계 커밋의 CI 결과
- [ ] **9. 커밋과 push**: `Task #26: 4단계 - 문서`
- [ ] **10. G3**: 1단계와 같다.

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 새 검토자(서브에이전트)가 브랜치 전체(`main..task/26-ci`)를 검토한다. 고칠 것은 `Task #26: 최종 검토 반영 - {요약}`으로 고치고, 미룰 것은 최종 보고서에 남긴다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_26_report.md`
  - 결과 요약, 계획 대비 변경 사항, 단계별 CI 결과(4단계 커밋 포함)
  - CI 시간(캐시 없음·있음)과 한 달 사용 시간 어림
  - 측정값(콜드 스타트, 대기 메모리, 실행 파일 크기의 변경 전 → 후). 10만 행 스크롤과 쿼리 취소는 재지 않은 이유
  - 남은 일: Windows CI를 다시 볼 조건(예: 다른 사람이 기여할 때), Linux 키체인·한글 입력·성능은 미확인, 한글 입력 자동 확인을 VM에서 돌리기
- [ ] **3. 커밋과 push**: `Task #26: 최종 보고서`
- [ ] **4. G4**: "쭉 진행" 지시에 따라 멈추지 않는다. 보고서 `승인` 칸에 그 지시를 적는다.
- [ ] **5. PR 생성**: `gh pr create`. PR 템플릿을 따르고 `closes #26`으로 끝낸다. 성능 측정값과 재지 않은 지표의 이유를 적는다.
- [ ] **6. G5**: PR 머리 커밋의 CI가 통과했는지 확인한 뒤 멈추고 머지 승인을 요청한다.
- [ ] **7. 머지와 정리**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`. Docker 볼륨 `dadb-linux-target`, `dadb-linux-cargo`를 지운다. 머지 뒤 `main` push의 CI 결과를 확인한다.
