---
kind: guide
status: active
canonical: mydocs/manual/perf_measurement.md
last_verified: 2026-11-21
---

# 성능 측정

콜드 스타트, 대기 메모리, 바이너리 크기를 재는 방법이다. 측정 방법을 이렇게 정한 이유는 [Task #6 수행계획서 3.3절](../plans/task_6.md#33-측정-방법)에 있다.

## 1. 언제 재는가

성능에 영향을 줄 수 있는 변경(의존성 추가, 시작 시 초기화 로직 등)을 했을 때 잰다. 결과는 PR 설명에 남긴다([CLAUDE.md](../../CLAUDE.md) 3절).

| 지표 | 목표 | 판정 값 |
|---|---|---|
| 콜드 스타트 | 1초 미만 | 10회 중앙값 |
| 대기 메모리 | 150MB 미만 | Private Bytes 5회 중앙값 |

10만 행 스크롤과 쿼리 취소는 결과 표와 DB 연결이 생긴 뒤에 잴 방법을 정한다.

## 2. 측정 조건

- Windows에서 release 빌드로 잰다: `cargo build --release -p dadb-app`
- OS 파일 캐시가 데워진 상태에서 잰다. 콜드 스타트 스크립트는 첫 실행을 버린다.
- 노트북은 전원을 연결한다. 무거운 프로그램(빌드, 백신 검사 등)이 도는 중에는 재지 않는다.
- 스크립트가 도는 동안 앱 창이 떴다 닫힌다. 키보드와 마우스를 건드릴 필요는 없다.
- 결과에는 기기 사양(6절)을 함께 적는다. 다른 기기에서 잰 값끼리는 비교하지 않는다.

## 3. 콜드 스타트

```powershell
pwsh scripts/measure_startup.ps1
```

- 정의: 실행부터 에디터에 입력할 수 있을 때까지.
- 시작점: 스크립트가 프로세스를 띄우기 직전의 시스템 시각.
- 끝점: 앱이 에디터에 포커스를 준 뒤 첫 프레임을 그린 시각. 스크립트가 환경변수 `DADB_STARTUP_PROBE`에 결과 파일 경로를 넣으면 앱이 이 시각(UNIX epoch 밀리초)을 그 파일에 쓰고 종료한다. 환경변수가 없거나 비어 있으면 앱은 아무것도 하지 않는다.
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

## 6. 기기 사양 수집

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

## 7. 결과 기록 형식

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
