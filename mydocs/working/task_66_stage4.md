# Task #66 4단계 보고서: 확인과 문서

| 항목 | 값 |
|---|---|
| 이슈 | #66 |
| 브랜치 | `task/66-value-panel` |
| 마일스톤 | P2 |
| 수행계획서 | [task_66.md](../plans/task_66.md) |
| 구현계획서 | [task_66_impl.md](../plans/task_66_impl.md) |
| 작성일 | 2026-12-10 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **측정용 스위치**(frame-probe 빌드에만 들어간다)
  - `DADB_SCROLL_PROBE_PANEL=value|record`(`scroll_probe.rs`의 `probe_panel`): 결과를 다 받은 뒤 첫 셀을 고르고 값 패널을 그 탭으로 연 채 시나리오를 돈다. 결과 파일 머리 줄에 `panel=value|record|-`를 더했다.
  - `measure_scroll.ps1 -ValuePanel value|record`(조사용, 판정하지 않는다): 앱에 환경변수로 넘기고, 결과 파일의 `panel=`이 요청과 다르면 그 회를 무효로 한다. 회마다 출력에 `panel=`을 보인다.
  - `analyze_scroll.ps1`: `panel=`도 실행 조건으로 묶는다.
- **화면 확인 도구**
  - `capture_app.ps1`: 키 이름에 `f1`~`f12`를 더했다(F7, Shift+F7).
  - 시드 `scripts/fixtures/value_seed`: 빈 SQLite 연결(`값 확인`)과 확인용 SQL 둘(40행의 JSON 글자·바이트·NULL·빈 문자열, 8번째 행의 큰 값)
- **코드**: 값 패널의 탭 줄을 패널 너비로 칠했다(닫기 단추는 탭 줄의 `suffix`). 화면을 찍어 보니 탭 둘만 칠해져 고르지 않은 탭이 칠한 상자로 보여, 고른 탭처럼 보였다.
- **문서**
  - [아키텍처](../tech/architecture.md) "결과 표": 값 패널과 레코드 보기(여닫기, 자리, 따라가는 것, 값 글자, 만들기, 보이는 요소, `행` 탭, 스크롤, 큰 값의 메모리)
  - [GPUI 안내](../manual/gpui_guide.md): 읽기 전용 에디터, 창이 필요한 에디터 호출, 줄 바꿈 비용, 캐시한 뷰와 `Global`, 표 선택 API
  - [성능 측정](../manual/perf_measurement.md): `-ValuePanel`, 머리 줄 `panel=`
  - [자식 세션](../manual/child_session.md): F 키, `value_seed`
  - [로드맵](../tech/roadmap.md): #66 결과 한 줄(#71·#85로 넘기는 것)
  - [문서 목록](../README.md): 고친 문서의 날짜

## 2. 계획과 달라진 점

- **스크롤을 세 조건으로 쟀다.** 계획은 `main`과 이 브랜치(패널을 연 채)를 번갈아 재는 것이었다. 측정 쿼리의 20열은 약 3,440 px로 창(2560)보다 넓어, 패널(360 px)을 열면 표에 보이는 열이 둘쯤 준다. 그래서 패널을 연 쪽이 셀을 덜 그려 유리하다. 이 브랜치의 패널을 닫은 조건을 더해 `main` / 브랜치 / 브랜치(패널 연 채)를 번갈아 쟀다.
- **큰 값을 보이는 동안의 메모리를 더 쟀다**(3절). 큰 값 확인 화면을 찍을 때 메모리가 크게 보였다.
- **탭 줄 모양을 고쳤다**(1절 코드).

## 3. 테스트와 확인 결과

**10만 행 스크롤**(자식 세션 2560×1600, 창 2560×1440, frame-probe release, `-Runs 1 -Scenarios S1,S0,S2`를 `main` → 브랜치 → 브랜치(`-ValuePanel value`) 순으로 3판, 03:08~03:49)

- 실행 파일: `main` 667e840(`target/wt-main`에서 `--target-dir target/wt-main-target`), 브랜치는 이 단계의 코드. 측정용 PostgreSQL은 임시 컨테이너(`postgres:18-alpine`, 127.0.0.1:55442, 임의 비밀번호)다.
- 9회 모두 유효(행 100,000, 창 활성, `journal_lost=0`, 요청한 `panel=`과 같음). S0가 들어 조사용 실행이라 판정은 하지 않는다. 화면 갱신 32 Hz, 다른 프로세스 CPU 153~181%(#30 1단계에서 본 자식 세션의 성질).

작업 중앙값(ms, 판마다)

| 조건 | S1(막대 끌기) | S0(같은 화면) | S2(휠) |
|---|---|---|---|
| `main` | 13.37, 12.61, 12.53 | 8.73, 8.64, 8.76 | 8.76, 8.91, 8.81 |
| 브랜치(패널 닫음) | 12.75, 12.31, 12.13 | 8.63, 8.76, 8.70 | 8.82, 8.88, 9.03 |
| 브랜치(패널 연 채, `값` 탭) | 11.65, 11.36, 11.12 | 8.65, 8.89, 8.61 | 8.61, 9.04, 8.83 |

- 판정(계획: 작업 중앙값이 `main`보다 늘지 않는지, 판별 범위가 겹치는지): **통과**. S0·S2는 세 조건의 범위가 겹친다. S1은 브랜치가 `main`보다 조금 낮다(같은 그리기 경로라 흔들림으로 본다).
- 패널을 연 S1이 약 1 ms 낮은 것은 패널이 표 너비를 360 px 줄여 보이는 열이 둘쯤 줄기 때문이다(2절). 패널이 싸다는 근거로 쓰지 않는다.
- **패널은 스크롤하는 동안 다시 그리지 않았다.** 패널을 연 3회의 뷰 기록(0.5 ms 넘은 뷰 단계, `V` 줄)에서 `ValuePanel`의 `request_layout`(render)은 0번이다. `prepaint`만 S1 프레임의 1.0~1.6%(41~64번, 평균 약 0.57 ms), S0 23~31번, S2 0~3번 기록됐다. 캐시한 뷰는 프레임마다 앞 프레임의 결과를 다시 쓰는 prepaint를 거치고, 그것이 가끔 0.5 ms를 넘는 것으로 본다. S0에서 한 번씩 6.4 ms, 7.9 ms가 있었다.
  - (정정, 최종 보고서 3절) 이 근거는 틀렸다. 캐시한 뷰는 캐시를 쓰지 못하면 `render`를 `prepaint` 안에서 부르므로 `request_layout` 0번은 다시 그리지 않았다는 뜻이 아니다. 측정 도구는 매 프레임 `Window::refresh`로 모든 캐시를 무시해, 패널은 매 프레임 다시 그려졌다(`값` 탭은 대개 0.5 ms 아래라 기록되지 않았다). 실제 앱에서 다시 그리지 않는 것은 화면 테스트 `table_scroll_does_not_redraw_panel`이 본다.
- 놓친 갱신(S1, 32 Hz 기준): `main` 6, 10, 2 / 브랜치 1, 0, 1 / 패널 0, 5, 0. 자식 세션이라 판정에 쓰지 않는다.

**큰 값 열기**(실제 앱, 자식 세션, release, `value_seed`의 둘째 문장, 창 1600×1000): F7 뒤 300 ms에 찍은 화면에 1 MiB 한 줄 글자(자른 알림과 함께)와 64 KiB 16진이 모두 그려져 있었다. 2단계의 화면 없는 측정(38 ms, 17 ms)과 같이 멈춤으로 느낄 만한 지연은 없다.

**큰 값을 보이는 동안의 메모리**(같은 조건, 찍을 때의 Private Bytes, 회마다 앱을 새로 띄움)

| 상태 | Private Bytes |
|---|---|
| 결과만(패널 닫음) | 114.3 MB |
| 1 MiB 한 줄 글자를 보임 | 162.0 MB(+47.7) |
| 그 뒤 아래 행(작은 값)으로 옮김 | 120.9 MB(+6.6) |
| 64 KiB 바이트열(16진)을 보임 | 125.8 MB(+11.5) |

- 한 줄짜리 큰 글자는 에디터가 그 줄 전체의 글자 모양을 만들어 메모리를 많이 쓰는 것으로 본다. 보이는 동안만이고 다른 셀로 옮기면 대부분 돌아온다. 대기 메모리(패널을 열지 않은 상태)에는 영향이 없다.
- 이 이슈에서는 한도를 바꾸지 않았다(한도는 2단계에서 여는 시간으로 정했다). 한 줄 값의 한도를 따로 낮출지는 최종 보고서의 남은 일로 둔다.

**화면**(자식 세션, release, `value_seed`, 창 1600×1000, 밝게·어둡게)

| 화면 | 결과 |
|---|---|
| 값 패널, JSON 글자(`'…|쿼리 결과|key:left|key:f7'`) | 표 오른쪽에 패널. 탭 줄 `값`·`행`과 `닫기`, 머리 줄 `profile · text · 96자`, `JSON 정리`(고름)·`원문`. 들여 쓴 JSON(키 순서 그대로, `"서울"`, `true`). 표에서 고른 셀에 테두리 |
| 값 패널, 바이트(`key:f7`만) | `raw · blob · 13바이트`, 16진 덤프 한 줄. 패널 기본 너비(360 px)에서는 글자 칸이 오른쪽으로 넘쳐 옆으로 스크롤해야 보인다(16진은 줄을 바꾸지 않는다) |
| 레코드 보기(`key:shift+f7`) | `8번째 행`, `이전 행`·`다음 행`, 열 다섯 줄(이름 굵게, 타입 흐리게, 값 한 줄). 고른 열(`profile`) 줄에 바탕색, NULL은 흐리게 |
| 큰 값 | 위 "큰 값 열기" |

- 처음 찍은 화면에서 탭 줄이 탭 둘만 칠해져, 고르지 않은 탭이 칠한 상자로 보였다. 탭 줄을 패널 너비로 칠하게 고친 뒤 다시 찍었다(1절).

**실행 파일 크기**(release): `main` 53,535,744 → 브랜치 53,747,712 바이트(+211,968). 새 의존성은 없다.

**대기 메모리**(자식 세션, `measure_memory.ps1 -Runs 5 -Connect`, 같은 임시 PostgreSQL, `main` → 브랜치 2판)

| 비교 | Private Bytes 중앙값 |
|---|---|
| `main` | 107.3, 107.3 MB |
| 브랜치 | **107.4, 107.3 MB** |

- 판정: 150 MB 미만이고 `main`과 0.1 MB 안이다. **통과**. 패널은 처음 열 때 만들어 대기 상태에는 없다.

**문서 확인**(C1~C4, [Task #1 구현계획서](../plans/task_1_impl.md)의 명령)

```
== C1
D:\BAK\Source\DA-DB\mydocs\manual\templates\impl.md: task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\report.md: ../plans/task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\report.md: ../plans/task_{이슈}_impl.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\stage.md: ../plans/task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\stage.md: ../plans/task_{이슈}_impl.md
D:\BAK\Source\DA-DB\mydocs\working\task_43_stage5.md: child_session.md
D:\BAK\Source\DA-DB\mydocs\working\task_49_stage2.md: phase0_verdict.md
D:\BAK\Source\DA-DB\mydocs\working\task_59_stage2.md: tech_stack.md
== C2
== C3
== C4
```

- C1: 템플릿의 자리표시자 5건과 지난 작업의 단계 보고서 3건(이 작업에서 고치지 않았다)뿐이다. 이번에 고친 문서에는 깨진 링크가 없다. C2~C4: 출력 없음.
- `last_verified`: 고친 문서 다섯(아키텍처, 로드맵, GPUI 안내, 성능 측정, 자식 세션)의 머리와 문서 목록을 모두 2026-12-10으로 맞췄다.

**자동 확인**

```
cargo fmt --all -- --check: 통과
cargo clippy --workspace --all-targets -- -D warnings: 통과
cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings: 통과
cargo test -p dadb-app --features frame-probe --target-dir target/frame-probe: 773 passed; 0 failed; 7 ignored
cargo test --workspace --no-fail-fast(Docker 켬): 테스트 묶음 50개 모두 ok. 통과 1497, 실패 0, 제외 20. app 747 passed; 0 failed; 7 ignored
```

- 새 테스트 `probe_panel_opens_only_known_tab`(frame-probe 빌드): 넣은 뒤 구현 전에는 `probe_panel`·`panel_label`이 없어 컴파일되지 않았고, 구현한 뒤 통과했다.
- 탭 줄을 고친 뒤에도 값 패널 화면 테스트 21개(닫기 단추를 누르는 `close_button_closes_panel` 포함)가 그대로 통과한다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 최종 검토와 최종 보고서.
- 큰 한 줄 값의 메모리(3절)는 최종 보고서의 남은 일로 둔다.
