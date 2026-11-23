# Task #17 구현계획서: 결과 표 스크롤 간헐 정지 조사

| 항목 | 값 |
|---|---|
| 이슈 | #17 |
| 브랜치 | `task/17-scroll-stall-investigation` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_17.md](task_17.md) |
| 작성일 | 2026-11-22 |
| 승인 | 2026-11-22 (G2, 실행 방식: 이 세션에서 직접 실행, 끝에 새 검토자. "쭉 진행" 지시) |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외). 2단계 G3에서는 예외 지시가 있어도 멈춘다(수행계획서 4절).

**목표:** 측정용 빌드에 프레임별 UI 스레드 CPU 시간, 페이지 폴트, 뷰 기록을 더하고, 대조 시나리오와 실행 조건 실험으로 간헐 정지를 분류한다. 그 결과로 원인을 좁혀 고치거나, 작업지시자가 정할 근거를 낸다.

**구성**
- 1단계: Phase 1 시작 문서, 측정 보강, 분석 스크립트. 마지막에 시험 1회(약 4분)만 PC 잠금 해제가 필요하다.
- 2단계: 분류 측정. 약 1시간 동안 PC 잠금 해제가 필요하다.
- 3·4단계: 2단계 분류에 따라 아래 표에서 실험과 처리를 고른다. 2단계 보고서에 고른 실험을 적고 승인을 받는다.
- 5단계: 문서

**도구:** Rust 1.96(stable, MSVC), gpui-kit 0.10.0(gpui-pre 0.3.12), Docker 29, PowerShell 7, git, gh. ETW가 필요하면 Windows Performance Recorder(`wpr.exe`)와 Windows Performance Toolkit(`xperf`, `wpaexporter`)을 쓴다(설치되어 있다).

## 공통 제약

- Rust stable, edition 2024. `gpui-kit = "=0.10.0"`을 올리지 않는다. GPUI·GPUI Kit 실험(로컬 패치, `gpui-fast` 기능)은 따로 빌드하고 바로 되돌린다. 커밋하지 않는다.
- **새 의존성**: `windows` 0.62만 더한다. 잠금 파일에 이미 있는 0.62.2를 쓰므로 새 패키지는 없다.
  - app의 `[target.'cfg(windows)'.dependencies]`에 `optional = true`로 둔다.
  - 기능: `Win32_Foundation`, `Win32_System_Threading`, `Win32_System_WindowsProgramming`, `Win32_System_ProcessStatus`, `Win32_System_Performance`
  - `frame-probe = ["gpui-kit/profiler", "dep:windows"]`. 배포 빌드에는 들어가지 않는다.
- **고정값**

  | 항목 | 값 |
  |---|---|
  | 시나리오 지정 환경변수 | `DADB_SCROLL_PROBE_SCENARIOS`. 쉼표로 나눈 이름. 없거나, 비었거나, 모르는 이름이 하나라도 있으면 기본값 `S1,S2,S3` |
  | 시나리오 이름 | `S0`(다시 그리기만), `S1`, `S1b`(S1 두 번째 통과), `S2`, `S3` |
  | S0 프레임 수 | `REDRAW_FRAMES = 4_000`(2560×1440 S1 한 회와 비슷하다) |
  | 결과 파일 형식 | `v3`(아래) |
  | 사이클 보정 | 바쁜 반복 20 ms × 5번 가운데 가장 큰 값(마이크로초당 사이클). 시나리오 시작 전과 끝난 뒤 한 번씩 |
  | 튄 프레임 | 같은 파일·시나리오의 작업 시간 중앙값보다 5 ms 넘게 긴 프레임(`-SpikeUs 5000`) |
  | CPU 비율 분류 | `cpu_us / work_us`가 0.7 미만이면 "실행 못 함", 0.9 이상이면 "계산", 그 사이는 "섞임"(수행계획서 2절) |
  | 페이지 폴트 몰림 | 그 프레임의 폴트 수가 같은 파일·시나리오에서 튀지 않은 프레임의 99퍼센타일보다 크다 |

- **결과 파일 형식 v3** (앱과 스크립트의 약속. v2 줄은 앞 7칸이 같다)

  ```
  loaded <ms>
  # frame-probe v3 window=… actual=… physical=… scale=… refresh_hz=… active=… rows=… scenarios=<이름,…> cycles_per_us=<수|-> cycles_per_us_end=<수|-> qpc_anchor=<틱|-> qpc_freq=<Hz|-> journal_lost=<수>
  <시나리오>	<work_us|->	<draw_us>	<missed|->	<layout_us>	<prepaint_us>	<paint_us>	<cpu_us|->	<faults|->	<at_us>
  # view <id> <뷰 타입 이름>
  V	<시나리오>	<프레임 번호>	<request_layout|prepaint|paint>	<self_us>	<id>
  done
  # condition priority=<실제 값> affinity=<실제 16진수 마스크>
  ```

  - `cpu_us`: 그 프레임의 draw 직전 표본부터 다음 프레임 표본까지 UI 스레드가 쓴 CPU 시간. draw, present, 그 사이의 다른 UI 스레드 작업이 들어간다.
  - `faults`: 같은 구간의 프로세스 페이지 폴트 수(다른 스레드 포함).
  - `at_us`: 기준 시각(`qpc_anchor`와 같은 순간)부터 그 프레임 draw 시작까지. ETW 시각과 맞출 때 쓴다.
  - `# view` 줄은 이름이 처음 나올 때 한 번 쓴다. `V` 줄의 프레임 번호는 그 시나리오 안에서 0부터 센다.
  - `# condition` 줄은 앱이 끝난 뒤 스크립트가 붙인다. 값은 스크립트가 설정한 뒤 프로세스에서 다시 읽은 값이다.
- lint, 문서, 테스트 규칙은 #9와 같다.
  - 테스트 밖에서 `unwrap()`을 쓰지 않는다. 예외는 `#[expect(lint, reason)]`로 둔다.
  - `unsafe` 블록마다 `// SAFETY:` 주석을 단다.
  - 상태 `match`에 `_` 갈래를 두지 않는다.
- GPUI API는 소스로 확인한 것만 쓴다. 이번에 확인한 위치(`gpui-pre-0.3.12/src`):
  - `window.rs:1882~2110`: 프레임 요청 처리 순서는 플랫폼 신호 → `on_next_frame` 콜백 → draw → present다. 측정 콜백의 표본은 draw 직전에 찍힌다.
  - `profiler.rs:886~945`: `FrameTiming::work_start`는 신호와 첫 무효화 가운데 늦은 쪽이다. 측정 콜백이 매 프레임 `refresh`하므로 작업 시간은 콜백 시점부터 센다.
  - `profiler.rs:854~875`: `ViewTiming`(이름, 단계, 시작, 끝, 자기 시간)은 0.5 ms 이상만 기록된다.
  - `profiler/journal.rs:1305~1390`, `app.rs:2402`: `cx.foreground_journal().collector().collect_unseen()`. tracing 설정과 상관없이 쌓인다. 앱에서는 `gpui_kit::profiler::journal::{ForegroundJournalEntry, ForegroundEvent}`로 쓴다.
- **측정**
  - 테스트 컨테이너만 쓴다: `dadb-measure`(`postgres:18-alpine`, 포트 55432).
  - 측정 전에 작업지시자에게 알린다(PC 잠금 해제, 측정 창을 건드리지 않기, AC 전원). 잠김이나 창 비활성으로 무효가 된 회는 알리고 다시 잰다.
  - 결과 파일, ETW 추적, 캡처는 `target/measure/`에만 두고 커밋하지 않는다.
  - 비밀번호는 명령 인자로만 넘긴다. 문서와 보고서에는 `<테스트 비밀번호>`로 쓴다.
- **단계마다 커밋 전**
  - `cargo fmt --all`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`
  - `cargo test --workspace`(Docker 필요)
  - `cargo test -p dadb-app --features frame-probe`
- 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령))를 실행한다. 템플릿 자리표시자 5건은 판정에서 뺀다.
- 커밋 메시지: `Task #17: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 같은 커밋에 넣는다.

## 검토 시 주의할 점

1. **CPU 표본이 프레임과 어긋나는 경우.** 시나리오 첫 프레임 앞이나 마지막 프레임 뒤에 표본이 없으면 차이를 만들지 말고 `-`로 남겨야 한다. → 1단계 `usage_is_unknown_without_surrounding_samples`
2. **사이클을 시간으로 잘못 바꾸는 경우.** 값이 그럴듯해 보여도 분류 전체가 틀린다. → 보정값 두 개(시작, 끝)를 헤더에 남긴다. 1단계 시험 회와 2단계에서 다음 두 가지를 확인한다. 어긋나면 분류를 멈추고 보고한다.
   - 두 보정값의 차이가 10% 이하
   - 튀지 않은 프레임의 CPU 비율 중앙값이 1.1 이하
3. **측정 보강이 프레임 시간을 바꾸는 경우.** → 2단계 첫 측정에서 보강 전 실행 파일과 번갈아 잰다.
4. **시나리오 이름 오타로 긴 측정이 엉뚱한 시나리오로 도는 경우.** → 스크립트가 인자 형식을 검사하고, 헤더의 `scenarios=`가 요청과 다르면 그 회를 무효로 한다. 1단계 시험 회에서 확인한다.
5. **실행 조건이 실제로 적용되지 않은 경우.** 우선순위나 코어 고정이 조용히 실패하면 "효과 없음"으로 잘못 결론 낸다. → 스크립트가 설정한 뒤 다시 읽은 값을 `# condition`에 남기고, 요청과 다르면 무효로 한다. 2단계에서 확인한다.
6. **튄 프레임 기준(중앙값 + 5 ms)이 바탕 분포의 꼬리를 세는 경우.** → 분석 스크립트가 (작업 시간 − 중앙값)의 1 ms 구간 개수를 보인다. 2단계에서 기준 앞에 빈 구간이 있는지 확인하고, 없으면 기준을 바꿔 판단 근거와 함께 보고서에 남긴다.

---

## 1단계: Phase 1 시작 문서와 측정 보강

**파일**
- 생성: `crates/app/src/thread_usage.rs`, `scripts/analyze_scroll.ps1`
- 수정
  - `crates/app/Cargo.toml`, `Cargo.lock`
  - `crates/app/src/scroll_probe.rs`, `crates/app/src/main.rs`, `crates/app/src/main_view.rs`
  - `scripts/measure_scroll.ps1`
  - `CLAUDE.md`, `mydocs/tech/phase0_verdict.md`, `mydocs/tech/roadmap.md`, `mydocs/manual/perf_measurement.md`(6절 결과 파일 형식과 인자만. 해석은 5단계)
- 테스트: `scroll_probe.rs`와 `thread_usage.rs`의 `#[cfg(test)]` 모듈(`frame-probe`)

### 1-1. 보강 전 실행 파일 보관

- [ ] 코드를 고치기 전에 `cargo build --release -p dadb-app --features frame-probe --target-dir target/frame-probe`를 하고, 실행 파일을 `target/measure/dadb-app-before-17.exe`로 복사한다. 2단계의 영향 확인에 쓴다.
- [ ] 배포 빌드 크기도 적는다: `cargo build --release -p dadb-app` 뒤 `target/release/dadb-app.exe` 크기(#9 기록 40,550,400 B와 같아야 한다).

### 1-2. Phase 1 시작 문서

- [ ] `CLAUDE.md` 6절: "현재 Phase 1(마일스톤 `P1 MVP`)이다."로 바꾼다. 단계별 범위 링크는 그대로 둔다.
- [ ] `phase0_verdict.md`
  - 4절 첫 문단의 "이슈 등록은 이 판정을 작업지시자가 승인한 뒤에 한다"를 "작업지시자가 판정을 승인했고(2026-11-22) 13개를 이슈 #17~#29로 등록했다"로 바꾼다.
  - 4절 표에 `이슈` 열을 더한다. P1-1~P1-13이 차례로 #17~#29다(링크 `https://github.com/johndoekim/DA-DB/issues/N`).
  - 2.2절의 "Phase 1 이슈로 넘긴다(4절 P1-1)"에 #17을 덧붙인다.
  - 판정 값은 고치지 않는다(`kind: snapshot`).
- [ ] `roadmap.md` "Phase 1 진행 순서안"
  - 첫 문단을 "판정을 승인하고(2026-11-22) 이슈 #17~#29로 나눴다"로 바꾼다.
  - 항목마다 이슈 번호를 붙인다. 1 → #18~#25, 2 → #27·#28, 3 → #29, 4 → #26
  - 맨 앞에 "먼저: #17 스크롤 간헐 정지 조사"를 둔다.
- [ ] C1~C4 통과

### 1-3. 시나리오 S0·S1b와 시나리오 지정 (`scroll_probe.rs`)

- [ ] **실패하는 테스트 작성**
  - `redraw_keeps_the_same_row_for_redraw_frames`: `targets(Scenario::Redraw, 100_000, 30)`의 길이가 `REDRAW_FRAMES`이고 모두 0이다.
  - `second_pass_moves_like_first_pass`: `targets(Scenario::EndToEndAgain, 100, 30) == vec![30, 60, 70]`
  - `scenarios_parse_names_or_default`
    - `Some("S1,S1b,S0")` → `[EndToEnd, EndToEndAgain, Redraw]`
    - `None`, `Some("")`, `Some("S1,S9")` → `[EndToEnd, Wheel, Jump]`
  - `label`이 `S0`, `S1b`를 돌려주는지는 위 파싱 테스트와 `format_record` 테스트에서 함께 본다.
  - 도우미 `targets`의 "plan does not end" 한도를 1,000에서 10,000으로 올린다(S0가 4,000프레임이다).
- [ ] **실패 확인**: `cargo test -p dadb-app --features frame-probe scroll_probe` → `Redraw`, `EndToEndAgain`, `scenarios`가 없다는 컴파일 오류(E0599, E0425)
- [ ] **구현**
  - `Scenario`에 `Redraw`(S0)와 `EndToEndAgain`(S1b)을 더한다. `Scenario::ALL`은 `DEFAULT: [Self; 3] = [EndToEnd, Wheel, Jump]`로 바꾼다.
  - `pub const fn label(self)`: `Redraw` → `"S0"`, `EndToEndAgain` → `"S1b"`
  - `pub fn scenarios(value: Option<&OsStr>) -> Vec<Scenario>`
  - `ScrollPlan`의 `jumps`를 `steps`로 바꾼다. `Jump`과 `Redraw`가 함께 쓴다.
    - `Redraw`: `steps < REDRAW_FRAMES`인 동안 `Some(current)`
    - `EndToEndAgain`: `EndToEnd`와 같다.
  - `pub const SCROLL_PROBE_SCENARIOS_ENV: &str = "DADB_SCROLL_PROBE_SCENARIOS";`
  - 측정 설정을 `pub struct ScrollProbe { pub path: PathBuf, pub window_size: (f32, f32), pub scenarios: Vec<Scenario> }`로 묶는다.
    - `Probes.scroll`의 타입은 `Option<ScrollProbe>`가 된다(`main_view.rs`).
    - `main.rs`가 환경변수를 읽어 만든다. `probe_window_bounds`는 `probe.window_size`를 쓴다.
    - `start(probe: ScrollProbe, results, window)`
    - `Runner`는 `Scenario::ALL` 대신 `scenarios`를 돈다.
- [ ] **통과 확인**: 같은 명령 → 새 테스트 3개와 기존 `scroll_probe` 테스트가 모두 통과한다.

### 1-4. UI 스레드 사용량 표본 (`thread_usage.rs`, `frame-probe`에서만 컴파일)

- [ ] **실패하는 테스트 작성**(`#[cfg(all(test, windows))]`)
  - `busy_loop_adds_cpu_cycles`
    - `sample()`로 표본 a를 찍고, 20 ms 동안 바쁘게 돈 뒤 표본 b를 찍는다.
    - `b.cycles > a.cycles`이고, `(b.cycles - a.cycles) as f64 / cycles_per_us().expect(..)`가 10,000 이상(마이크로초)이다.
  - `cycle_rate_is_plausible`: `cycles_per_us()`가 `Some(r)`이고 `100.0 < r < 10_000.0`이다.
  - `touching_new_memory_adds_page_faults`: 16 MiB `vec![1u8; 16 << 20]`를 만들고 `black_box`로 넘긴 뒤 `b.faults >= a.faults + 1_000`이다.
  - `qpc_anchor_is_available`: `qpc_now()`가 `Some((ticks, freq))`이고 `freq > 0`이다.
- [ ] **실패 확인**: `cargo test -p dadb-app --features frame-probe thread_usage` → 모듈이나 함수가 없다는 컴파일 오류
- [ ] **구현**
  - `Cargo.toml`: 공통 제약의 `windows` 의존성과 `frame-probe` 기능
  - `pub struct UsageSample { pub at: Instant, pub cycles: u64, pub faults: u64 }`(`Debug, Clone, Copy, PartialEq, Eq`)
  - `pub fn sample() -> Option<UsageSample>`
    - Windows: `QueryThreadCycleTime(GetCurrentThread())`, `GetProcessMemoryInfo(GetCurrentProcess()).PageFaultCount`
    - 그 밖의 OS, 또는 호출이 실패하면 `None`
  - `pub fn cycles_per_us() -> Option<f64>`: 공통 제약의 사이클 보정
  - `pub fn qpc_now() -> Option<(i64, i64)>`: `QueryPerformanceCounter`, `QueryPerformanceFrequency`
  - `main.rs`에 `#[cfg(feature = "frame-probe")] mod thread_usage;`를 더한다.
- [ ] **통과 확인**: 같은 명령 → 4개 통과

### 1-5. 프레임 기록에 사용량, 뷰, 시각 붙이기 (`scroll_probe.rs`)

- [ ] **실패하는 테스트 작성**
  - `usage_is_delta_between_sample_before_draw_and_next`
    - 표본: base+0 ms(사이클 0, 폴트 10), base+16 ms(20,000, 12), base+33 ms(50,000, 20). 보정 2.0
    - draw 시작 base+17 ms → `FrameUsage { cpu_us: Some(15_000), faults: Some(8) }`
  - `usage_is_unknown_without_surrounding_samples`: draw 시작이 첫 표본 앞이거나 마지막 표본 뒤이면 둘 다 `None`
  - `cpu_is_unknown_without_cycle_rate`: 보정이 `None`이면 `cpu_us`만 `None`이고 `faults`는 있다.
  - `records_carry_usage_and_offset`: 기존 `records_pair_draw_with_next_present`의 사건(draw 시작 base+2 ms)에 표본 base+1 ms(사이클 1,000, 폴트 3)와 base+20 ms(25,000, 7), 보정 2.0, 기준 시각 base를 준다. `at_us == 2_000`, `cpu_us == Some(12_000)`, `faults == Some(4)`
  - `views_are_matched_to_the_draw_that_contains_them`
    - 프레임 두 개와 뷰 네 개: 프레임 0 안에 둘, 프레임 1 안에 하나, 둘 밖에 하나
    - 결과 `ViewRecord` 세 개의 `frame`이 `[0, 0, 1]`이다. 밖의 하나는 버린다.
  - `view_lines_name_each_view_once`: 같은 이름 둘, 다른 이름 하나 →
    ```
    # view 0 A
    V	S1	0	prepaint	6000	0
    V	S1	1	prepaint	7000	0
    # view 1 B
    V	S1	1	paint	1500	1
    ```
  - `format_record_writes_tab_separated_fields`를 v3로 바꾼다.
    - `"S1\t12000\t9000\t0\t1000\t2000\t3000\t11500\t4\t250000"`
    - 못 잰 프레임: `"S3\t-\t9000\t-\t1000\t2000\t3000\t-\t-\t250000"`
- [ ] **실패 확인**: `cargo test -p dadb-app --features frame-probe scroll_probe` → `UsageLog`, `FrameUsage`, `views_of_frames`, `format_views`가 없다는 컴파일 오류
- [ ] **구현**
  - `pub struct FrameUsage { pub cpu_us: Option<u64>, pub faults: Option<u64> }`
  - `pub struct UsageLog`
    - `new(cycles_per_us: Option<f64>)`
    - `push(&mut self, UsageSample)`
    - `for_draw(&self, draw_start: Instant) -> FrameUsage`: draw 시작 이전의 마지막 표본과 그다음 표본의 차이. 표본은 시각 순으로 쌓이므로 `partition_point`로 찾는다.
  - `FrameRecord`에 `cpu_us: Option<u64>`, `faults: Option<u64>`, `at_us: u64`, `draw_start: Instant`(출력하지 않는다)를 더한다.
  - `records_from_events(events, window, scenario, usage: &UsageLog, anchor: Instant) -> Vec<FrameRecord>`
  - `pub struct ViewRecord { pub scenario: Scenario, pub frame: usize, pub phase: ViewPhase, pub self_us: u64, pub name: &'static str }`
  - `pub fn views_of_frames(records: &[FrameRecord], views: &[ViewTiming]) -> Vec<ViewRecord>`: 뷰의 시작과 끝이 모두 `[draw_start, draw_start + draw_us]` 안인 프레임에 붙인다.
  - `pub fn format_views(views: &[ViewRecord]) -> Vec<String>`
  - `Runner`
    - Settle이 끝나면 `set_trace_enabled(true)` 앞에서 `cycles_per_us()`로 보정한다(바쁜 반복 100 ms가 기록에 들어가지 않게). 그다음 기준 시각 `Instant::now()`와 `qpc_now()`를 함께 찍고, 저널 수집기(`cx.foreground_journal().collector()`)를 만든다.
    - Prepare, Run, Drain의 매 `step` 처음에 `sample()`을 `UsageLog`에 넣는다.
    - Run과 Drain에서 저널을 비우며 `View` 항목만 모으고, 잃은 항목 수(`lost`)를 더한다.
    - 시나리오가 끝나면 기록과 뷰 기록을 만든다. 모든 시나리오가 끝나면 끝 보정(`cycles_per_us_end`)을 한다.
    - 파일에는 v3 헤더, 기록 줄, `format_views` 줄, `done` 순으로 쓴다.
  - 모듈 문서 주석의 형식 안내는 perf_measurement.md를 가리키는 그대로 둔다.
- [ ] **통과 확인**: `cargo test -p dadb-app --features frame-probe` → 전부 통과

### 1-6. 측정 스크립트와 분석 스크립트

- [ ] `measure_scroll.ps1`
  - 인자를 더한다.
    - `-Scenarios`(기본 `S1,S2,S3`, 형식 `^(S0|S1|S1b|S2|S3)(,(S0|S1|S1b|S2|S3))*$`)
    - `-Priority`(`Normal`, `AboveNormal`, `High`. 기본 `Normal`)
    - `-Affinity`(`0x`로 시작하는 16진수, 비우면 그대로)
  - 띄운 직후 우선순위와 코어 마스크를 설정하고 다시 읽는다. 결과 파일 끝에 `# condition` 줄을 붙인다.
  - 다음 회는 무효로 한다.
    - 다시 읽은 값이 요청과 다른 회
    - 헤더 `scenarios=`가 요청과 다른 회
  - 기록 줄은 7칸 이상이면 읽는다. 8~10칸은 `CpuUs`, `Faults`, `AtUs`다.
  - 판정은 S1·S2를 모두 돌린 경우에만 한다. 아니면 "판정 안 함(S1·S2를 모두 돌리지 않았다)"으로 끝낸다.
  - 환경변수 정리 목록에 `DADB_SCROLL_PROBE_SCENARIOS`를 더한다.
- [ ] `analyze_scroll.ps1 -Path <파일…> [-BudgetUs 16667] [-SpikeUs 5000]`
  - `done`이 없거나 `active=false`인 파일은 이유를 보이고 뺀다.
  - **요약**(조건 × 시나리오별)
    - 회, 프레임, 16.7 ms 초과, 튄 프레임, 1,000프레임당 튄 수, 작업 중앙값
    - 튀지 않은 프레임의 CPU 비율 중앙값
    - 튄 프레임 분류 수(실행 못 함 / 섞임 / 계산), 페이지 폴트 몰림 수
  - **튄 프레임 목록**
    - 파일 번호, 시나리오, 프레임 번호, `at_us`
    - 작업, layout/prepaint/paint, CPU 비율, 폴트(그 시나리오 99퍼센타일과 함께)
    - 자기 시간이 가장 긴 뷰(단계, 이름, 시간)
  - **분포**: (작업 − 중앙값)을 0~15 ms에서 1 ms 구간으로 센 개수
  - 조건은 `# condition` 줄로 묶는다. 없으면(v2 파일) `priority=- affinity=-`로 본다.
- [ ] **분석 스크립트 확인**: 스크래치에 만든 가짜 v3 파일 하나로 확인한다.
  - 파일 내용
    - S1 200프레임: 작업 8,000, CPU 7,800, 폴트 2
    - S1 튄 프레임 둘
      - 작업 20,000, CPU 8,000, 폴트 2
      - 작업 19,000, CPU 18,500, 폴트 500
    - S0 200프레임: 튄 것 없음
  - 기대 출력
    - S1: 튄 프레임 2, 실행 못 함 1, 계산 1, 폴트 몰림 1
    - S0: 튄 프레임 0
  - 가짜 파일은 커밋하지 않는다. 쓴 내용은 단계 보고서에 남긴다.

### 1-7. 문서와 시험 측정

- [ ] `perf_measurement.md` 6절을 고친다.
  - 결과 파일 형식 v3(공통 제약의 블록)
  - 새 인자 `-Scenarios`, `-Priority`, `-Affinity`
  - 시나리오 표에 S0·S1b를 "조사용"으로 더한다. S1b는 S1 바로 뒤에 둔다.
  - `analyze_scroll.ps1` 사용법 한 줄. 해석 기준은 5단계에서 쓴다.
- [ ] C1~C4 통과
- [ ] **배포 빌드가 그대로인지 확인**
  - `cargo build --release -p dadb-app` 뒤 크기가 1-1과 같다.
  - `cargo tree -p dadb-app -e normal --depth 1`에 `windows`가 없다.
  - `git diff Cargo.lock`은 `dadb-app` 의존성 목록에 `"windows 0.62.2"` 한 줄만 더한다.
- [ ] **시험 1회**(PC 잠금 해제 약 4분, 측정 전에 작업지시자에게 알린다)
  - `cargo build --release -p dadb-app --features frame-probe --target-dir target/frame-probe`
  - `pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Runs 1 -Window 2560x1440 -Scenarios S1,S1b,S0`
  - `pwsh scripts/analyze_scroll.ps1 -Path target/measure/scroll-2560x1440-<시각>-1.txt`
  - 기대
    - 유효, 헤더 `v3`, `scenarios=S1,S1b,S0`
    - 두 보정값이 100~10,000이고 차이가 10% 이하
    - 튀지 않은 프레임의 CPU 비율 중앙값이 0.5~1.1
    - `V` 줄에 결과 표 뷰(`TableState`)가 있다.
    - 판정 줄은 "판정 안 함"
- [ ] **전체 확인**: 공통 제약의 5개 명령
- [ ] **단계 보고서**: `mydocs/working/task_17_stage1.md`(테스트 수, 배포 빌드 크기, 잠금 파일 변경, 시험 회 결과와 보정값)
- [ ] **커밋**: `Task #17: 1단계 - Phase 1 시작 문서와 측정 보강`
- [ ] **G3 게이트에서 멈추고 승인을 요청한다.**

---

## 2단계: 분류 측정

**파일**
- 생성: `mydocs/working/task_17_stage2.md`
- 수정: 없음(측정만 한다. 스크립트에 결함이 나오면 고치고 보고서에 적는다)

PC 잠금 해제가 약 1시간 필요하다. 시작 전에 작업지시자에게 알린다. 창은 2560×1440만 잰다. 1280×800은 정지가 기준을 거의 넘지 않아서다. 필요하면 3단계에서 튄 프레임 기준으로 더한다.

- [ ] **측정 도구의 영향 확인**(약 10분)
  - 보강 전(`target/measure/dadb-app-before-17.exe`)과 보강 후를 번갈아 2회씩 잰다(전, 후, 전, 후).
  - 조건: `-Runs 1 -Window 2560x1440`, 기본 시나리오
  - 기준: 보강 후 S1·S2 작업 중앙값(2회 평균)이 보강 전의 ±5% 안이다. 넘으면 멈추고 보고한다.
- [ ] **P코어 마스크 정하기**: 스크래치 PowerShell에서 `GetSystemCpuSetInformation`을 불러 `EfficiencyClass`가 가장 높은 논리 프로세서로 마스크를 만든다. 마스크와 근거를 보고서에 적는다. 정하지 못하면 P코어 조건을 빼고 그 이유를 적는다.
- [ ] **분류 측정**(12회, 약 45분)
  - 순서: 기본, 높음, 기본, P코어, 기본, 높음, 기본, P코어, 기본, 높음, 기본, P코어
    - 기본 6회, `-Priority High` 3회, `-Affinity <P코어 마스크>` 3회
  - 매회 `measure_scroll.ps1 -Runs 1 -Window 2560x1440 -Scenarios S1,S1b,S0 [조건]`
  - 무효인 회는 같은 조건으로 다시 잰다.
- [ ] **분석**: 이번 12회의 결과 파일로 `analyze_scroll.ps1 -Path …`
- [ ] **판단 규칙**(내 판단. 숫자는 결과를 보기 전에 정해 둔다)
  - 측정 신뢰: 검토 시 주의할 점 2·5·6을 확인한다.
  - 주된 분류: 기본 조건 S1 튄 프레임의 2/3 이상이 한 분류에 들면 그 분류다. 아니면 "섞임"이다.
  - 실행 조건의 효과
    - 효과 있음: 기본 S1 튄 프레임이 15개 이상이고, 조건의 1,000프레임당 튄 수가 기본의 1/3 이하
    - 효과 없음: 기본의 2/3 이상
    - 그 사이: 판단 못 함
  - S0
    - "S0에서도 나온다": S0 튄 비율이 S1의 1/2 이상
    - "S0에서는 드물다": 1/5 이하
  - S1b
    - "두 번째 통과에서 사라진다": S1b 튄 비율이 S1의 1/5 이하
    - "그대로다": 1/2 이상
- [ ] **3단계 실험 고르기**: 아래 3단계 표에서 분류에 맞는 줄을 골라 실험 순서와 예상 시간을 보고서에 적는다.
- [ ] **단계 보고서**: 영향 확인, 마스크, 조건별 요약, 튄 프레임 목록(요약), 분포, 판단, 3단계 계획
- [ ] **커밋**: `Task #17: 2단계 - 분류 측정`
- [ ] **G3 게이트에서 멈추고 승인을 요청한다.** 3단계 실험 계획도 함께 승인받는다.

---

## 3단계: 원인 좁히기

2단계 분류에 맞는 줄의 실험을 한다. 실험마다 조건을 번갈아 재고, 회수와 판단 근거를 보고서에 남긴다.

| 2단계 분류 | 실험 | 방법 |
|---|---|---|
| 실행 못 함, 실행 조건 효과 있음 | 무엇이 스레드를 밀어냈는지 본다 | ETW 문맥 전환. 앱에서 고칠 길은 UI 스레드 우선순위 올리기와 코어 힌트다. 4단계에서 측정용이 아닌 코드로 시험한다 |
| 실행 못 함, 효과 없음 | 무엇을 기다렸는지 본다(잠금, 페이지 폴트 I/O, GPU 동기화) | ETW 문맥 전환과 ReadyThread 스택 |
| 계산 + S0에서도 나온다 | 표 내용과 상관없는 GPUI 프레임 작업을 찾는다 | 뷰 기록의 뷰·단계. ETW CPU 샘플링 스택. GPUI Fast(`gpui-kit` 기능 `gpui-fast`) 비교 빌드 |
| 계산 + 두 번째 통과에서 사라진다 | 처음 보는 내용의 캐시(글리프 래스터, 글꼴 대체)를 찾는다 | 내용 실험: 측정 쿼리를 ASCII만, 한글만, 같은 문자열 반복으로 바꾼다. ETW 샘플링 |
| 계산 + 그대로 + S0에서는 드물다 | 새 문자열마다 드는 일(셰이핑, 레이아웃 캐시 교체, 할당)을 찾는다 | 내용 실험: 열 수 줄이기, 짧은 문자열. ETW 샘플링 |
| 페이지 폴트 몰림 | 어느 구조가 커지는지 찾는다 | ETW 샘플링과 VirtualAlloc 스택. 미리 키우는 로컬 패치 |
| 섞임 또는 판단 못 함 | 표본을 늘린다 | 회수를 늘리고 1280×800을 더한다. 그래도 섞이면 ETW로 튄 프레임을 하나씩 본다 |

- **ETW**: 관리자 권한이 필요하다. 작업지시자에게 권한 있는 창에서 다음을 실행해 달라고 요청한다.
  ```powershell
  wpr -start CPU -filemode
  pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Runs 1 -Window 2560x1440 -Scenarios S1
  wpr -stop target\measure\trace-<시각>.etl
  ```
  - 튄 프레임의 시각은 `qpc_anchor + at_us × qpc_freq / 10^6`로 ETW 시각에 맞춘다.
  - 그 구간의 UI 스레드 샘플 스택과 문맥 전환을 `wpaexporter`나 `xperf`로 뽑는다. 정확한 명령은 실행할 때 확인해 보고서에 남긴다.
  - 추적 파일은 저장소에 넣지 않는다.
- **내용 실험**: 측정용 환경변수 `DADB_SCROLL_PROBE_SQL`로 측정 쿼리를 바꾼다. `frame-probe`에서만 읽는다. 아래 우회 어림에도 쓰므로 3단계 처음에 더하고, 비었으면 `SCROLL_SQL`을 쓰는지 테스트한다.
- **GPUI 쪽 실험**(GPUI Fast, 로컬 패치): `--target-dir target/frame-probe-exp`로 따로 빌드한다. 끝나면 `git status`로 되돌렸는지 확인한다. GPUI Fast가 빌드되지 않으면 그 사실만 남긴다.
- **분류와 상관없이 하는 것: 스크롤 막대 우회의 효과 어림**(수행계획서 2절 범위 밖 항목의 "어림까지")
  - 모든 셀이 빈 문자열인 쿼리로 S1을 3회 잰다(기본 쿼리와 번갈아).
  - 작업 중앙값과 튄 수를 보고서에 적는다. 셀 글자를 그리지 않을 때의 상한 효과로 본다.
- [ ] 실험과 결과
- [ ] **단계 보고서**: `mydocs/working/task_17_stage3.md`(실험별 조건, 회수, 결과, 결론. 원인을 함수나 구조 단위로 적는다. 못 좁혔으면 어디까지 좁혔는지 적는다)
- [ ] **커밋**: `Task #17: 3단계 - 원인 좁히기`
- [ ] **G3 게이트에서 멈추고 승인을 요청한다.**

---

## 4단계: 처리

3단계 결론에 따라 한 경우를 한다.

| 결론 | 처리 |
|---|---|
| 앱에서 고칠 수 있다 | 실패하는 테스트로 시작해 고친다. 판정 측정(두 창 × 5회)과 CLAUDE.md 3절 지표(콜드 스타트, 대기 메모리, 쿼리 취소)를 다시 잰다 |
| GPUI·GPUI Kit에 있다 | 근거, 고치는 방법 후보(로컬 패치로 효과를 잰 값 포함), 업스트림 보고 초안을 준비한다. 초안은 문제 기록의 "업스트림 보고" 절에 쓴다. 패치, 포크, 보고만 하기 가운데 무엇을 할지 작업지시자에게 묻는다 |
| 운영체제·드라이버·화면 합성에 있다 | 근거와 사용자가 겪는 정도(놓친 갱신 수와 빈도)를 정리한다. 기준을 어떻게 볼지 작업지시자에게 묻는다 |
| 우회할 수 없다 | UI 프레임워크 재검토 이슈를 제안한다. 등록은 작업지시자 승인 뒤에 한다 |

- 작업지시자가 정한 처리가 이 작업 범위를 넘으면(포크 유지, 프레임워크 교체 등) 따로 이슈로 둔다.
- [ ] 처리와 측정
- [ ] **단계 보고서**: `mydocs/working/task_17_stage4.md`
- [ ] **커밋**: `Task #17: 4단계 - {처리 요약}`
- [ ] **G3 게이트에서 멈추고 승인을 요청한다.**

---

## 5단계: 문서

**파일**
- 수정
  - `mydocs/troubleshootings/datatable_large_window_scroll.md`: "원인 조사 (Task #17)" 절. "모르는 것", "남은 후보", "업스트림 보고"를 고친다. `status`는 결론에 맞게 정한다.
  - `mydocs/tech/phase0_verdict.md` 2.2절: 후속 조사 결과로 가는 한 줄. 판정 값은 고치지 않는다.
  - `mydocs/manual/perf_measurement.md` 6절: 분류 기준(CPU 비율, 튄 프레임, 폴트 몰림)과 해석, ETW 순서
  - `CLAUDE.md` 9절: `pwsh scripts/analyze_scroll.ps1 -Path <결과 파일>` 한 줄
  - `mydocs/README.md`: 고친 문서의 날짜
- [ ] C1~C4 통과
- [ ] **전체 확인**: 공통 제약의 5개 명령
- [ ] **단계 보고서**: `mydocs/working/task_17_stage5.md`
- [ ] **커밋**: `Task #17: 5단계 - 문서`
- [ ] **G3 게이트에서 멈추고 승인을 요청한다.**

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 브랜치 전체를 새 검토자(가장 좋은 모델)에게 맡긴다. Critical과 Important는 테스트로 고치고, Minor는 보고서에 남긴다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_17_report.md`
- [ ] **3. 커밋**: `Task #17: 최종 보고서`
- [ ] **4. G4 게이트에서 멈추고 승인을 요청한다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **5. push와 PR 생성**: PR 템플릿을 따르고 `closes #17`로 끝낸다. 성능 측정값(배포 빌드 크기, 고쳤다면 3절 지표 전체)을 적는다.
- [ ] **6. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **7. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
