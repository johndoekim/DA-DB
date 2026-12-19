# Task #45 구현계획서: 성능 측정을 자식 세션에서 돌리기

| 항목 | 값 |
|---|---|
| 이슈 | #45 |
| 브랜치 | `task/45-child-session-perf` |
| 마일스톤 | P2 |
| 수행계획서 | [task_45.md](task_45.md) |
| 작성일 | 2026-12-20 |
| 승인 | 2026-12-19 작업지시자의 이어서 진행 지시("Phase2 남은 이슈들을 머지까지 계속 해 가면서 쭉 진행해줘")로 진행한다 |

> 각 단계가 끝나면 단계 보고서를 쓰고 커밋한다. 이어서 진행하는 지시가 있어 G3에서 멈추지 않는다. 판정에 실패하거나 범위를 바꿔야 하면 멈춘다.

**목표:** 콜드 스타트, 대기 메모리, 스크롤을 자식 세션에서 `main`과 번갈아 재고, 그 값으로 판정하거나 나빠졌는지 안다.

## 공통 제약

- 앱을 원래 세션에서 띄우지 않는다. 시험은 앱 없이 돌거나 자식 세션에서 돈다.
- 관리자 권한이 필요한 것(`-Setup`, `-Remove`)은 내가 실행하지 않는다. 판단하는 부분을 함수로 떼어 시험하고, 나머지는 작업지시자가 다음에 돌릴 때 적용된다고 적는다.
- 설치된 도우미 복사본(`%LOCALAPPDATA%\DA-DB\child-session\screen_agent.ps1`)을 손으로 바꾸지 않는다.
- 결과 파일 형식 v4의 앞 칸과 줄은 그대로 둔다. 더하는 줄은 `#`으로 시작한다. 옛 파일도 읽는다.
- 비밀번호는 출력하거나 결과 파일에 쓰지 않는다.
- 스크립트는 PowerShell 7에서 돈다. 새 모듈을 설치하지 않는다.

## 검토 시 주의할 점

| 입력이나 상황 | 확인하는 단계 |
|---|---|
| 첫 회부터 앱이 죽을 때, 유효한 회가 하나도 없을 때의 종합 출력 | 1 |
| `# invalid` 줄이 없는 옛 결과 파일 | 1 |
| pid가 다시 쓰인 프로세스의 CPU가 음수가 되거나 옛 값과 섞일 때 | 1 |
| 작업 스크립트가 띄운 프로세스가 출력 파이프를 잡은 채 남을 때 | 2 |
| 로그인한 세션에 다시 붙는 동안 잠깐 끊길 때 `loginExpired`로 잘못 보는지 | 2 |
| 비교하는 두 실행 파일이 같은 파일일 때, 한쪽만 실패할 때 | 3 |
| 원래 세션에서 비교 스크립트를 돌릴 때(앱 창이 뜬다) | 3 |

---

## 1단계: 측정 스크립트와 앱 시험

**파일**
- 생성: `scripts/tests/assert.ps1`(함수 꺼내기와 견주기), `scripts/tests/test_measure.ps1`
- 수정: `scripts/measure_scroll.ps1`, `scripts/analyze_scroll.ps1`, `scripts/measure_memory.ps1`, `crates/app/src/{scroll_probe,thread_usage,main_view}.rs`(main_view는 시험만), `.github/workflows/ci.yml`

- [ ] 17-4 앱을 띄우기 전에 성능 카운터를 데운다. `loaded` 줄을 본 뒤 첫 표본까지의 시간을 `# background`에 `sampled_after_ms`로 적는다. 2,000을 넘으면 `other_cpu_pct=-`
- [ ] 17-5 `-Scenarios`는 대소문자를 가린다. 17-12 같은 이름을 두 번 받지 않는다(스크립트는 거절, 앱은 기본 시나리오)
- [ ] 17-6 앱이 죽거나 시간을 넘긴 회를 무효(멈춤)로 기록하고 종합을 낸다
- [ ] 17-7 `# invalid <이유>; <이유>`를 결과 파일에 쓴다. `analyze_scroll.ps1`이 빼고, `-IncludeInvalid`로 넣는다
- [ ] 17-8 폴트 몰림을 ms당 폴트 수로 견준다
- [ ] 17-9 `UsageLog`: 두 draw가 같은 표본 구간에 들면 둘 다 "모름"
- [ ] 17-10 프로세스를 pid와 시작 시각(`ElapsedTime` 원시 값)으로 가린다
- [ ] 17-13 `-NoThrottle`이 아니면 `throttle=-`를 받아들이고 알린다
- [ ] 18-21 `measure_memory.ps1`은 인자를 다 본 뒤 임시 폴더를 만든다
- [ ] 17-11 `from_masks` 세 갈래 시험, 26-13 콜드 스타트 기록이 이전 SQL 되살리기와 에디터 포커스를 기다리는지 화면 시험
- [ ] 잠김은 자기 세션만 본다(#30 브랜치의 고침을 가져온다. 그 브랜치는 머지되지 않았다)

## 2단계: 자식 세션 스크립트

**파일**
- 생성: `scripts/tests/test_child.ps1`, `scripts/tests/job_echo.ps1`(받은 인자와 환경을 출력), `scripts/tests/job_wait.ps1`(오래 자거나 자손을 남김)
- 수정: `scripts/{child_session,run_in_child,screen_agent,capture_app}.ps1`

- [ ] 43-8 로그인 화면이 닫히면 `loginExpired`. 창을 누르면 다시 연결한다. `run_in_child.ps1`이 알린다
- [ ] 43-3 대화형 콘솔의 Ctrl+C는 130
- [ ] 43-4 `DadbJob`을 Job Object로 묶는다. 시험: 작업이 끝난 뒤 남은 자손이 없다
- [ ] 43-5 되돌릴 값을 정하는 함수(`Get-RestorePlan`)와 `-Setup`의 기록 규칙. 빈 작업 폴더 지우기
- [ ] 43-6 `capture_app.ps1` 결과 폴더와 종료 기다리기
- [ ] `run_in_child.ps1`을 가짜 도우미로 돌리는 시험: 인자 전달, 종료 코드, 시간 초과, 도우미가 사라짐

## 3단계: 비교 스크립트와 판정 규칙

**파일**
- 생성: `scripts/compare_perf.ps1`
- 수정: `scripts/measure_{startup,memory,scroll}.ps1`, `scripts/check_cancel.ps1`, `scripts/tests/test_measure.ps1`

- [ ] 측정 스크립트 넷에 `-Summary <파일>`(JSON): 회별 값, 중앙값, 판정
- [ ] 원격 세션이면 `measure_scroll.ps1`은 비교 측정이다. 다른 프로세스 CPU와 못 잰 프레임을 무효 이유로 쓰지 않고, "판정 안 함(자식 세션은 화면 갱신이 60 Hz가 아니다)"으로 끝난다
- [ ] `compare_perf.ps1 -Base <exe> -Branch <exe> -Metrics startup,memory,scroll,cancel -Rounds <수>`: 라운드마다 순서를 뒤집어 번갈아 재고, 지표별 표와 판정을 낸다
- [ ] 나빠졌는지 정하는 함수: 중앙값이 5% 넘게 길고 회별 범위가 겹치지 않으면 `나빠짐`, 5%를 넘지만 겹치면 `더 잰다`, 아니면 `같다`
- [ ] 원격 세션이 아니면 멈추고 `run_in_child.ps1`로 돌리라고 알린다(`-AllowDesktop`이면 돈다)

## 4단계: 재기

- [ ] 자식 세션 기준값: 콜드 스타트 20회 × 4, 대기 메모리 5회 × 2, 스크롤 S1·S2 1280×800과 2560×1440 각 3회
- [ ] 24-1 큰 스키마를 펼친 채 스크롤(`-Expand big`)과 펼치지 않은 값을 번갈아
- [ ] 같은 실행 파일끼리 비교해 `같다`가 나오는지(비교 방법 자체의 확인)

## 5단계: 문서와 마무리

- [ ] `perf_measurement.md` 1·2·3·4·6·8절, `child_session.md` 3·4·6절, CLAUDE.md 3절 표 아래와 9절, `roadmap.md`
- [ ] 최종 검토, 전체 시험

---

## 마무리: 최종 보고서와 PR

- [ ] 최종 보고서 `mydocs/report/task_45_report.md`, 커밋 `Task #45: 최종 보고서`
- [ ] push, PR(`closes #45`), CI, 머지
