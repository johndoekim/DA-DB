---
kind: guide
status: active
canonical: mydocs/manual/perf_measurement.md
last_verified: 2026-11-21
---

# 성능 측정

콜드 스타트, 대기 메모리, 바이너리 크기, 스크롤 프레임 시간을 재는 방법이다. 측정 방법을 이렇게 정한 이유는 [Task #6 수행계획서 3.3절](../plans/task_6.md#33-측정-방법)(콜드 스타트, 메모리)과 [Task #7 수행계획서 3.1절](../plans/task_7.md#31-프레임-시간-gpui-프로파일러의-프레임-작업-시간)(스크롤)에 있다.

## 1. 언제 재는가

성능에 영향을 줄 수 있는 변경(의존성 추가, 시작 시 초기화 로직 등)을 했을 때 잰다. 결과는 PR 설명에 남긴다([CLAUDE.md](../../CLAUDE.md) 3절).

| 지표 | 목표 | 판정 값 |
|---|---|---|
| 콜드 스타트 | 1초 미만 | 10회 중앙값 |
| 대기 메모리 | 150MB 미만 | Private Bytes 5회 중앙값 |
| 10만 행 스크롤 | 프레임 작업 시간 16.7ms 이하 | 창 1280×800과 2560×1440 각각 5회, S1·S2의 모든 프레임 |

쿼리 취소는 DB 연결이 생긴 뒤에 잴 방법을 정한다.

## 2. 측정 조건

- Windows에서 release 빌드로 잰다: `cargo build --release -p dadb-app`
- OS 파일 캐시가 데워진 상태에서 잰다. 콜드 스타트 스크립트는 첫 실행을 버린다.
- 노트북은 전원을 연결한다. 무거운 프로그램(빌드, 백신 검사 등)이 도는 중에는 재지 않는다.
- 스크립트가 도는 동안 앱 창이 떴다 닫힌다. 키보드와 마우스를 건드릴 필요는 없다.
- 결과에는 기기 사양(7절)을 함께 적는다. 다른 기기에서 잰 값끼리는 비교하지 않는다.

## 3. 콜드 스타트

```powershell
pwsh scripts/measure_startup.ps1
```

- 정의: 실행부터 에디터에 입력할 수 있을 때까지.
- 시작점: 스크립트가 프로세스를 띄우기 직전의 시스템 시각.
- 끝점: 앱이 에디터에 포커스를 준 뒤 첫 프레임을 그린 시각. 스크립트가 환경변수 `DADB_STARTUP_PROBE`에 결과 파일 경로를 넣으면 앱이 이 시각(UNIX epoch 밀리초)을 그 파일에 쓰고 종료한다. 환경변수가 없거나 비어 있으면 앱은 아무것도 하지 않는다.
- 시각은 그 프레임을 그린 다음 프레임 요청 때 기록된다. 그래서 최대 한 프레임(60Hz에서 약 16.7ms) 길게 잰다. 판정에는 불리한 쪽이다.
- 출력: 버린 회, 회별 값, 중앙값, 최댓값, 목표 대비 판정, 실행 파일 크기.
- 인자: `-Runs`(기본 10), `-Warmup`(기본 1), `-TimeoutSeconds`(기본 30), `-Exe`(기본 `target/release/dadb-app.exe`).
- 한 회라도 시간 안에 끝나지 않거나 결과 파일이 없으면 오류로 끝난다.

재부팅 직후 첫 실행은 참고값으로 한 번만 잰다. 재부팅하고 로그인한 뒤 다른 프로그램을 열기 전에 다음을 실행한다.

```powershell
pwsh scripts/measure_startup.ps1 -Warmup 0 -Runs 1
```

## 4. 대기 메모리

```powershell
pwsh scripts/measure_memory.ps1
```

앱을 띄우고 10초 기다린 뒤 값을 읽고 앱을 끝낸다. 5회 반복해 항목마다 중앙값을 낸다. 인자는 `-Runs`(기본 5), `-WaitSeconds`(기본 10), `-Exe`.

| 항목 | 출처 | 용도 |
|---|---|---|
| Private Bytes | `Process.PrivateMemorySize64` | **판정** |
| 개인 작업 집합 | CIM `Win32_PerfFormattedData_PerfProc_Process.WorkingSetPrivate` | 참고. 작업 관리자 "메모리" 열과 같은 값 |
| Working Set | `Process.WorkingSet64` | 참고 |
| GPU 전용 메모리 | CIM `Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory.DedicatedUsage` | 참고 |
| GPU 공유 메모리 | 같은 클래스의 `SharedUsage` | 참고 |

- 성능 카운터 이름은 Windows 언어에 따라 바뀌어 `Get-Counter`에 영어 이름을 넣으면 한국어 Windows에서 실패한다. 그래서 지역화되지 않는 CIM 클래스를 쓴다.
- 앱이 내장 GPU에서 그리면 전용 메모리는 0이고 GPU 메모리는 공유 메모리로 잡힌다. 어느 GPU에서 그리는지는 GPU 메모리 인스턴스 이름의 `luid`로 알 수 있다.
- GPU 카운터 클래스가 없는 기기에서는 "없음"으로 출력하고 계속한다.

## 5. 바이너리 크기

콜드 스타트 스크립트 마지막 줄에 나온다. 따로 볼 때는 다음을 쓴다. 목표는 없고 기록만 한다.

```powershell
(Get-Item target/release/dadb-app.exe).Length
```

## 6. 스크롤 프레임 시간

```powershell
cargo build --release -p dadb-app --features frame-probe --target-dir target/frame-probe
pwsh scripts/measure_scroll.ps1
```

- **지표**: 프레임 작업 시간. GPUI 프로파일러(`FrameTiming::work`)가 잰다.
  - 화면 갱신 신호를 받은 때(또는 창 내용이 바뀐 때 중 늦은 쪽)부터 그 프레임을 화면에 넘기기 시작할 때까지다. 화면 갱신을 기다리는 시간은 들어가지 않는다.
  - 함께 기록: 놓친 화면 갱신 수, 그리기 단계(layout, prepaint, paint) 시간
- **측정용 빌드**: `frame-probe` 기능을 켠 빌드에만 프로파일러와 자동 스크롤 코드가 들어간다. 배포 빌드(`target/release`)와 섞이지 않게 `target/frame-probe`에 따로 만든다. 콜드 스타트와 대기 메모리는 배포 빌드로 잰다.
- **흐름**
  1. 앱이 창(기본 논리 1280×800)을 열고 가짜 결과 10만 행 × 20열을 받는다.
  2. 다 받으면 결과 파일에 `loaded` 줄을 쓰고 2초 기다린다. 스크립트가 이때 메모리를 읽는다(10만 행 적재 후 메모리, 목표 없음).
  3. 시나리오를 돌리고 프레임 기록을 쓴 뒤 종료한다.

  | 시나리오 | 움직임 | 용도 |
  |---|---|---|
  | S1 | 맨 위에서 맨 아래까지 한 프레임에 한 화면씩. 매 프레임 보이는 행이 모두 새 행이다 | 판정 |
  | S2 | 한 프레임에 3행씩 10초 | 판정 |
  | S3 | 맨 끝과 맨 앞을 20번 오간다 | 참고 |

- **판정**: 창 1280×800(기본)과 2560×1440(`-Window 2560x1440`) 각각 5회 모두에서 S1·S2의 모든 프레임 작업 시간이 16.7ms 이하이면 통과다. 큰 창은 보이는 셀이 4배 넘게 많아 더 무겁다([Task #7 수행계획서](../plans/task_7.md) 8절).
  - 창이 비활성이었거나 S1·S2에 못 잰 프레임(화면 갱신 신호가 없는 프레임)이 있는 회는 무효다.
  - 무효인 회가 있으면 "판정 불가"로 끝난다.
- **조건**: PC 잠금 해제, 측정 창 활성(도는 동안 다른 창을 누르지 않는다), AC 전원. GPUI는 비활성 창이나 저전력 상태에서 프레임을 늦춘다. 한 회에 몇 분 걸린다.
- **인자**: `-Runs`(기본 5), `-TimeoutSeconds`(기본 600), `-Window`(예: `2560x1440`, 비우면 1280x800), `-Exe`(기본 `target/frame-probe/release/dadb-app.exe`)
- **결과 파일 형식** (앱과 스크립트의 약속)

  ```
  loaded <적재에 걸린 ms>
  # frame-probe v1 window=<가로>x<세로> refresh_hz=<수|-> active=<true|false> rows=<행 수>
  S1	<work_us|->	<draw_us>	<missed|->	<layout_us>	<prepaint_us>	<paint_us>
  ...
  done
  ```

## 7. 기기 사양 수집

```powershell
$cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
$cv = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
"CPU: $($cpu.Name.Trim()) ($($cpu.NumberOfCores)코어 $($cpu.NumberOfLogicalProcessors)스레드)"
"RAM: {0:N1} GB" -f ((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB)
Get-CimInstance Win32_VideoController | ForEach-Object { "GPU: $($_.Name) (드라이버 $($_.DriverVersion))" }
"OS: Windows $($cv.DisplayVersion) (빌드 $($cv.CurrentBuild).$($cv.UBR))"
"디스플레이 배율: {0}%" -f ((Get-ItemProperty 'HKCU:\Control Panel\Desktop\WindowMetrics').AppliedDPI / 96 * 100)
Get-PhysicalDisk | ForEach-Object { "저장장치: $($_.FriendlyName) ($($_.MediaType))" }
```

## 8. 결과 기록 형식

단계 보고서나 PR 설명에 아래 표로 적는다. 구성을 비교할 때는 열을 늘린다.

| 항목 | 값 |
|---|---|
| 기기 | CPU, RAM, GPU(앱이 그리는 GPU 표시), OS, 배율, 전원 |
| 커밋 | `git rev-parse --short HEAD` |
| 콜드 스타트 중앙값 / 최댓값 | ms |
| Private Bytes 중앙값 | MB |
| 개인 작업 집합 / Working Set | MB |
| GPU 전용 / 공유 메모리 | MB |
| 실행 파일 크기 | 바이트(MB) |
| 재부팅 직후 1회 | ms 또는 "미측정" |
| 스크롤 S1·S2 작업 시간 | 중앙값 / 99% / 최대 ms, 16.7ms 초과 프레임 수, 판정 |
| 화면 갱신 주기, 측정 창 크기 | Hz, 논리 픽셀 |
| 10만 행 적재 | 적재 시간 ms, 적재 후 Private Bytes MB |
