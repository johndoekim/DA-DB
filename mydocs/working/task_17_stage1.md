# Task #17 1단계 보고서: Phase 1 시작 문서와 측정 보강

| 항목 | 값 |
|---|---|
| 이슈 | #17 |
| 브랜치 | `task/17-scroll-stall-investigation` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_17.md](../plans/task_17.md) |
| 구현계획서 | [task_17_impl.md](../plans/task_17_impl.md) |
| 작성일 | 2026-11-23 |
| 승인 | 2026-11-23 (G3. "쭉 진행" 지시가 있었지만 시험 측정 기준 하나를 넘어 멈추고 승인받았다. 5절) |

## 1. 한 일

- **Phase 1 시작 문서**
  - `CLAUDE.md` 6절: "현재 Phase 1(마일스톤 `P1 MVP`)이다."
  - `phase0_verdict.md`
    - 4절 첫 문단: 판정 승인(2026-11-22)과 이슈 #17~#29 등록
    - 4절 표에 `이슈` 열을 더했다(P1-k → #(16+k), 이슈 링크).
    - 2.2절에 #17 링크를 더했다.
  - `roadmap.md` "Phase 1 진행 순서안": 첫 문단, 맨 앞 "먼저: #17 스크롤 간헐 정지 조사", 항목마다 이슈 번호
- **보강 전 실행 파일 보관**: `target/measure/dadb-app-before-17.exe`(40,754,176 B, 커밋하지 않는다)
- **의존성**
  - 루트 `[workspace.dependencies]`에 `windows = "0.62"`
  - app의 `[target.'cfg(windows)'.dependencies]`에 `optional = true`로 두고 기능 5개(`Win32_Foundation`, `Win32_System_Threading`, `Win32_System_WindowsProgramming`, `Win32_System_ProcessStatus`, `Win32_System_Performance`)를 켰다.
  - `frame-probe = ["gpui-kit/profiler", "dep:windows"]`
- **`crates/app/src/thread_usage.rs`** (새 파일, `frame-probe`에서만 컴파일)
  - `UsageSample { at, cycles, faults }`
  - `sample()`: `QueryThreadCycleTime(GetCurrentThread())`와 `GetProcessMemoryInfo(GetCurrentProcess()).PageFaultCount`. 다른 OS나 호출 실패는 `None`
  - `cycles_per_us()`: 바쁜 반복 20 ms × 5번 가운데 가장 큰 값
  - `qpc_now()`: `QueryPerformanceCounter`와 `QueryPerformanceFrequency`
- **`crates/app/src/scroll_probe.rs`**
  - 시나리오 `S0`(`Redraw`, 같은 화면 4,000프레임)와 `S1b`(`EndToEndAgain`)를 더했다. 기본은 `S1,S2,S3`
  - `DADB_SCROLL_PROBE_SCENARIOS`를 읽는 `scenarios()`
  - 측정 설정을 `ScrollProbe { path, window_size, scenarios }`로 묶었다(`main.rs`, `main_view.rs`도 고쳤다).
  - 프레임 기록에 `cpu_us`, `faults`, `at_us`를 더했다(`UsageLog::for_draw`: draw 직전 표본과 다음 표본의 차이).
  - 0.5 ms 넘는 뷰 기록(`ViewTiming`)을 프로파일러 저널에서 모아, 그 뷰를 담은 프레임에 붙인다(`views_of_frames`, `format_views`).
  - Settle이 끝나면 사이클을 보정하고, 기준 시각(`Instant`, QPC)을 찍고, 저널 수집기를 만든다. 모든 시나리오가 끝나면 한 번 더 보정한다.
  - 결과 파일 형식 v3
- **`scripts/measure_scroll.ps1`**
  - `-Scenarios`, `-Priority`, `-Affinity`
  - 띄운 직후 우선순위와 코어 마스크를 설정하고 다시 읽어 `# condition` 줄로 남긴다.
  - 무효 조건을 더했다: `scenarios=`가 요청과 다름, 다시 읽은 조건이 요청과 다름
  - 조사용 실행(S0·S1b를 넣은 실행)은 판정하지 않고, 못 잰 프레임이 있어도 무효로 하지 않는다(2절 9).
- **`scripts/analyze_scroll.ps1`** (새 파일): 튄 프레임 분류(실행 못 함, 섞임, 계산, 모름), 페이지 폴트 몰림, 가장 긴 뷰. 요약은 조건 × 시나리오별이고, 분포는 (작업 − 중앙값)을 1 ms 구간으로 센다. 못 잰 프레임은 튄 프레임 "모름"으로 센다.
- **`mydocs/manual/perf_measurement.md`** 6절: 시나리오 표(S0·S1b), 새 인자, 무효 규칙, v3 형식과 칸 설명, 분석 스크립트 사용법

## 2. 계획과 달라진 점

1. **배포 빌드 크기 기준값**: #9 기록 40,550,400 B가 아니라 지금 `main`의 40,551,936 B를 기준으로 삼았다. 1,536 B 차이는 #9 마지막 커밋(ada3873, 최종 검토 반영) 때문이다. 보강 전후 크기는 같다.
2. **`windows`는 루트 `[workspace.dependencies]`에 선언했다.** 워크스페이스의 다른 의존성과 같은 방식이다.
3. **`FrameRecord`에 `draw_end`도 넣었다.** 계획은 `draw_start + draw_us`로 프레임 끝을 정했는데, `draw_us`는 마이크로초로 잘린 값이라 마지막 1 µs 안에서 끝난 뷰가 빠질 수 있다.
4. **저널은 Prepare에서도 비운다.** 계획은 Run과 Drain에서만 비우게 했다. Prepare에서 쌓인 항목이 다음 Run 첫 프레임으로 넘어오지 않게 한다. 어느 프레임에도 들지 않는 뷰는 시나리오 끝에서 버린다.
5. **`measure_scroll.ps1`**
   - 프레임 없음·못 잰 프레임 검사를 S1·S2만이 아니라 S0·S1b에도 한다(S3는 참고라 보지 않는다). 9에서 조사용 실행은 못 잰 프레임 검사를 다시 뺐다.
   - v2 결과 파일(보강 전 실행 파일)은 `scenarios=`가 없다. 기본 시나리오를 돈 것으로 보아, 2단계 영향 확인에서 무효가 되지 않게 했다.
   - 실행 조건은 띄운 직후 설정하고 `loaded` 때 한 번 더 읽는다.
6. **`analyze_scroll.ps1 -Path`는 쉼표로 나눈 경로와 와일드카드를 받는다.** `pwsh -File`로 부르면 배열이 문자열 하나로 들어오기 때문이다.
7. **실패 확인 단계의 오류 번호**: 1-3은 계획에 적은 E0599·E0425가 아니라 E0599·E0432였다. 테스트 모듈의 `use super::{…}`가 먼저 실패했다(3절).
8. **`perf_measurement.md`의 `last_verified`를 2026-11-23으로 고쳤다.**
9. **측정 규칙 조정 (작업지시자 승인, 2026-11-23)**: 시험 측정 3번이 모두 S0·S1·S1b의 못 잰 프레임 1~2개(12,000프레임 중)로 무효가 됐다.
   - 원인: 못 잰 프레임은 모두 draw만 15~17 ms 걸린 느린 프레임이다. 보강 전 실행 파일에서도 같은 일이 생겼다.
   - 이유: 계획대로 다시 재면 절반쯤이 무효가 된다. 그러면 느린 회가 빠지는 쪽으로 결과가 치우친다.
   - 바꾼 것
     - 조사용 실행(S0·S1b를 넣은 실행)은 못 잰 프레임이 있어도 무효로 하지 않고 판정도 하지 않는다.
     - 분석 스크립트는 못 잰 프레임을 튄 프레임 "모름"으로 센다.
     - 2단계 영향 확인은 전·후 3회씩 번갈아 잰다. 기준은 "보강 후 S1·S2 작업 중앙값(3회 평균)이 보강 전보다 5% 넘게 느리지 않다"로 바꾼다(오늘은 보강 전끼리도 회마다 16% 차이가 나서, 2회씩으로는 ±5%를 가를 수 없다).
10. **측정 컨테이너를 다시 만들었다.** `dadb-measure`가 없어서 임시 비밀번호로 새로 띄웠다. 비밀번호는 저장소 밖 스크래치 파일에만 있다.
11. **P코어 마스크를 미리 정했다(2단계 항목).** `GetSystemCpuSetInformation`의 `EfficiencyClass`가 가장 높은(1) 논리 프로세서는 0~7이고, 프로세서 그룹은 하나다. 마스크는 `0xFF`다(i5-1340P: P코어 4개 × 2스레드, E코어 8개).

## 3. 테스트와 확인 결과

**RED** (`cargo test -p dadb-app --features frame-probe …`)
- 1-3: `error[E0432]: unresolved imports super::REDRAW_FRAMES, super::scenarios`, `error[E0599]: no variant … named Redraw / EndToEndAgain found for enum Scenario`
- 1-4: `error[E0432]: unresolved imports super::cycles_per_us, super::qpc_now, super::sample`
- 1-5: `error[E0432]: unresolved imports super::FrameUsage, super::UsageLog, super::ViewRecord, super::format_views, super::views_of_frames`

**GREEN과 전체 확인** (2026-11-23, 규칙 조정 뒤)
- `cargo fmt --all -- --check`: 출력 없음
- `cargo clippy --workspace --all-targets -- -D warnings`: 경고 없음
- `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 경고 없음
- `cargo test --workspace`: 139개 통과, 1개 무시(측정용), 실패 0
- `cargo test -p dadb-app --features frame-probe`: `test result: ok. 95 passed; 0 failed; 0 ignored`
  - 새 테스트: `thread_usage` 4개(`busy_loop_adds_cpu_cycles`, `cycle_rate_is_plausible`, `touching_new_memory_adds_page_faults`, `qpc_anchor_is_available`)
  - `scroll_probe` 9개(`redraw_keeps_the_same_row_for_redraw_frames`, `second_pass_moves_like_first_pass`, `scenarios_parse_names_or_default`, `usage_is_delta_between_sample_before_draw_and_next`, `usage_is_unknown_without_surrounding_samples`, `cpu_is_unknown_without_cycle_rate`, `records_carry_usage_and_offset`, `views_are_matched_to_the_draw_that_contains_them`, `view_lines_name_each_view_once`)
  - v3로 바꾼 기존 테스트: `format_record_writes_tab_separated_fields`
- C1~C4: 출력 없음(템플릿 자리표시자 5건 제외)

**배포 빌드가 그대로인지**
- `cargo build --release -p dadb-app` 뒤 `target/release/dadb-app.exe`: 40,551,936 B(보강 전과 같다)
- `cargo tree -p dadb-app -e normal --depth 1`에 `windows`가 없다.
- `git diff Cargo.lock`: `dadb-app` 의존성 목록에 `"windows 0.62.2",` 한 줄만 늘었다.
- 측정용 실행 파일: 보강 전 40,754,176 B → 보강 후 40,761,856 B

**분석 스크립트 확인** (스크래치의 가짜 v3 파일, 커밋하지 않음)
- 파일 1
  - 헤더 `scenarios=S1,S0`, `cycles_per_us=2000.000`, `cycles_per_us_end=2010.000`
  - S1 202프레임: 보통 프레임은 작업 8,000, CPU 7,800, 폴트 2
    - 100번째: 작업 20,000, CPU 8,000, 폴트 2
    - 150번째: 작업 19,000, CPU 18,500, 폴트 500
  - S0 200프레임: 작업 6,000, CPU 5,900, 폴트 1
  - 뷰 줄 3개, `done`, `# condition priority=Normal affinity=0xFFFF`
- 파일 2: 같은 내용에서 `done`을 뺐다.
- 파일 3: 파일 1에서 S1 50번째를 못 잰 프레임(작업 `-`)으로 바꿨다.

| 입력 | 결과 |
|---|---|
| 파일 1, 2 | 파일 2는 "제외(done 줄 없음)". S1 튄 프레임 2(실행 못 함 1, 계산 1, 모름 0), 폴트 몰림 1. S0 튄 프레임 0 |
| 파일 3 | S1 프레임 202(못 잰 1), 튄 프레임 3(실행 못 함 1, 계산 1, 모름 1), 폴트 몰림 1 |

**시험 측정** (2560×1440, `-Scenarios S1,S1b,S0`, 측정 컨테이너)

먼저 Docker 엔진이 멈춰 있어서 복구했다(4절).

규칙 조정 전 3번은 모두 무효였다.

| 시각 | 무효 이유 | S1 / S1b / S0 작업 중앙값 (ms) |
|---|---|---|
| 18:26 | S0 못 잰 프레임 1 | 10.60 / 11.43 / 10.85 |
| 18:30 | S1b 못 잰 1, S0 못 잰 2 | 14.06 / 16.22 / 9.60 |
| 18:34 | S1 못 잰 1 | 16.46 / 13.82 / 11.09 |

규칙 조정 뒤 1번(19:04, `scroll-2560x1440-20261123-190415-1.txt`)

| 기대 | 결과 | |
|---|---|---|
| 유효, 헤더 v3, `scenarios=S1,S1b,S0` | 유효, v3, `scenarios=S1,S1b,S0` | 맞음 |
| 두 보정값이 100~10,000이고 차이 10% 이하 | 2,173.567 / 2,186.417, 차이 0.6% | 맞음 |
| 튀지 않은 프레임 CPU 비율 중앙값 0.5~1.1 | S1 1.06, S1b 1.07, **S0 1.11** | **S0가 넘음** |
| `V` 줄에 `TableState` | `gpui_component::table::state::TableState<…ResultTableDelegate>` 외 뷰 4개, `V` 줄 24,842개, `journal_lost=0` | 맞음 |
| 판정 줄 "판정 안 함" | "판정 안 함(조사용 실행이다)" | 맞음 |

이 회의 시나리오별 값

| 시나리오 | 프레임(못 잰) | 작업 중앙값 | 16.7 ms 초과 | 튄 프레임(1,000프레임당) | 분류(실행 못 함/섞임/계산/모름) |
|---|---|---|---|---|---|
| S1 | 4,004 (2) | 11.31 ms | 477 | 522 (130.4) | 5 / 4 / 511 / 2 |
| S1b | 4,004 (0) | 10.61 ms | 216 | 303 (75.7) | 10 / 5 / 288 / 0 |
| S0 | 4,005 (0) | 6.71 ms | 67 | 408 (101.9) | 8 / 2 / 398 / 0 |

**S0 CPU 비율 1.11을 따로 확인했다.**
- 이 기준은 사이클을 시간으로 잘못 바꿨는지 보려는 것이다(구현계획서 "검토 시 주의할 점" 2).
- `cpu_us`는 정의상 draw 직전 표본부터 다음 프레임 표본까지라, 프레임 사이의 다른 UI 스레드 작업도 들어간다. 작업이 가벼운 S0(중앙값 6.7 ms)에서는 그 몫이 커서 비율이 1을 넘을 수 있다.
- 더 강한 확인을 했다. 한 스레드의 CPU 시간은 같은 구간의 경과 시간을 넘을 수 없으므로, 프레임마다 `cpu_us`를 다음 프레임까지의 `at_us` 간격과 비교했다.

| 시나리오 | 프레임 | 전체 CPU ÷ 경과 시간 | `cpu_us`가 간격 × 1.02 + 0.2 ms를 넘은 프레임 | 프레임별 최대 비 |
|---|---|---|---|---|
| S0 | 4,004 | 0.511 | 0 | 1.005 |
| S1 | 4,003 | 0.760 | 0 | 1.006 |
| S1b | 4,003 | 0.705 | 0 | 1.012 |

변환이 몇 %만 부풀려졌어도 UI 스레드가 쉬지 않는 프레임에서 간격을 넘었을 것이다. 변환은 맞다고 본다.

## 4. 피드백과 반영

- **Docker 복구**: 시험 측정 전 Docker 엔진이 17:53부터 "starting"에 머물렀다(HTTP 500, `wsl -l -v`도 응답 없음).
  - 작업지시자 선택 "WSL 재시작"에 따라 `wsl --shutdown`을 냈다. 3분 넘게 끝나지 않았다.
  - 작업지시자 선택 "강제 종료"에 따라 `wsl --shutdown --force`로 복구했다.
  - `tqm-postgres`는 재시작 정책대로 다시 올라왔다. `dadb-measure`는 내가 시작했다.
- **측정 규칙**: 작업지시자 선택 "규칙 조정 후 계속"(2절 9)

## 5. 다음 단계에 미치는 영향

- **오늘 PC는 Phase 0 측정(11/22 밤)보다 느리다.** 그래서 2단계 결과는 Phase 0 숫자와 바로 비교하지 않는다. 2단계는 조건을 번갈아 재므로, 같은 날 안에서 조건끼리 비교하는 데는 쓸 수 있다.

  | 조건(2560×1440, 기본 시나리오) | S1 작업 중앙값 | S1 16.7 ms 초과 |
  |---|---|---|
  | 보강 전, 11/22 | 8.3~8.4 ms | 1~5 |
  | 보강 전, 오늘 2회 | 9.39 / 10.90 ms | 176 / 684 |
  | 보강 후, 오늘 2회 | 10.41 / 10.46 ms | 277 / 315 |
  | 보강 후, 오늘, `-Affinity 0xFF` 1회 | 8.63 ms | 146 |
  | 보강 후, 오늘, 바로 이어 기본 1회 | 12.28 ms | 251 |

  - 위 진단 측정은 2단계 영향 확인과 같은 방식이지만 회수가 적어 판정에 쓰지 않는다. 2단계에서 3회씩 다시 잰다.
  - 연속 부하에서 점점 느려졌다: 시험 측정 3번의 S1 중앙값이 10.6 → 14.1 → 16.5 ms. 2단계는 회 사이에 30초를 쉰다.
  - 확인한 환경: 전원 구성표 "균형 조정", 전원 모드 "최고 성능"(AC). 원격 세션은 없다. 쉬고 있을 때 전체 CPU 사용률은 12~15%다.
- **먼저 보인 경향** (분류는 2단계에서 한다)
  - 튄 프레임 대부분이 "계산"(CPU 비율 약 1.05)이다.
  - S0는 같은 행만 다시 그리는데도 `TableState` prepaint가 5~14 ms로 오르내린다. 같은 일이 더 느린 코어나 낮은 클럭에서 돈 모습이다.
  - `cpu_us`는 이 둘을 가르지 못한다. 보정값이 일정(약 2,185 사이클/µs)한 것으로 보아, 이 사이클은 코어 클럭과 상관없이 일정한 속도로 센다. "계산" 안에서 코어 종류나 클럭을 가르려면 2단계의 P코어 조건이나 3단계 ETW(문맥 전환의 CPU 번호)가 필요하다.
- **G3 결정**: 구현계획서 "검토 시 주의할 점" 2의 "튀지 않은 프레임 CPU 비율 중앙값 1.1 이하"를 위의 경과 시간 비교로 바꾼다. 기준은 `cpu_us`가 간격 × 1.02 + 0.2 ms를 넘는 프레임이 0.1% 이하다. `analyze_scroll.ps1`이 요약에 `CPU>경과`로 보인다(2단계에서 더한다).
- P코어 마스크: `0xFF`
