# Task #26 2단계 보고서: 측정 스크립트 경계 (M-6)

| 항목 | 값 |
|---|---|
| 이슈 | #26 |
| 브랜치 | `task/26-ci` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_26.md](../plans/task_26.md) |
| 구현계획서 | [task_26_impl.md](../plans/task_26_impl.md) |
| 작성일 | 2026-12-02 |
| 승인 | G3 생략: 작업지시자 지시 "승인 후 쭉 진행"(2026-12-01, 작업 절차 1절 예외)에 따라 멈추지 않고 진행 |

## 1. 한 일

[#6 최종 보고서](../report/task_6_report.md) 4절의 M-6(측정 스크립트 경계) 네 가지를 고쳤다.

| 문제 | 고친 곳 | 고친 방법 |
|---|---|---|
| `-Runs 0`이 "통과"로 나온다 | `measure_startup.ps1`, `measure_memory.ps1` | 범위 검사. `measure_startup`: `-Runs` 1~1000, `-Warmup` 0~100, `-TimeoutSeconds` 1~600. `measure_memory`: `-Runs` 1~100, `-WaitSeconds` 1~600. 기본값은 그대로다 |
| 프로세스 성능 카운터 조회가 실패하면 판정 값까지 잃는다 | `measure_memory.ps1` | 개인 작업 집합 조회를 `Get-PrivateWorkingSet`으로 빼고, 실패하면 `$null`("없음")을 돌려준다. 판정 값(Private Bytes)은 `Process`에서 읽으므로 그대로 나온다. GPU 조회와 같은 방식이다 |
| 시간을 넘기면 임시 파일이 남는다 | `measure_startup.ps1` | 회마다 `try`/`finally`로 감싼다. 프로세스가 살아 있으면 끝내고 종료를 기다린 뒤, 결과 파일이 있으면 지운다 |
| 상대 경로 `-Exe`를 저장소 루트 기준으로 푼다 | 다섯 스크립트(`measure_startup`, `measure_memory`, `measure_scroll`, `check_cancel`, `check_ime`) | 직접 준 `-Exe`는 지금 폴더를 기준으로 푼다(`GetUnresolvedProviderPathFromPSPath`, PowerShell 관례). 기본값은 지금처럼 저장소 루트 기준이라 어느 폴더에서 돌려도 된다. 도움말에 `.PARAMETER Exe`를 더했다 |

## 2. 계획과 달라진 점

없음.

## 3. 테스트와 확인 결과

**고치기 전**

```
$ pwsh scripts/measure_startup.ps1 -Runs 0 -Warmup 0
중앙값: 0 ms
최댓값:  ms
판정(목표 1000 ms 미만, 중앙값 기준): 통과
```

**잘못된 인자**(앱을 띄우지 않고 매개변수 검증 오류로 끝난다. 실행 전후 `dadb-app` 프로세스 0개)

```
measure_startup.ps1 -Runs 0 → exit=1 | 매개 변수 'Runs'에 대한 인수의 유효성을 검사할 수 없습니다. 0 인수가 허용되는 최소 범위인 1보다 작습니다. …
measure_startup.ps1 -Warmup -1 → exit=1 | 매개 변수 'Warmup'에 대한 … -1 인수가 허용되는 최소 범위인 0보다 작습니다. …
measure_startup.ps1 -TimeoutSeconds 0 → exit=1 | 매개 변수 'TimeoutSeconds'에 대한 … 0 인수가 허용되는 최소 범위인 1보다 작습니다. …
measure_memory.ps1 -Runs 0 → exit=1 | 매개 변수 'Runs'에 대한 … 최소 범위인 1보다 작습니다. …
measure_memory.ps1 -WaitSeconds 0 → exit=1 | 매개 변수 'WaitSeconds'에 대한 … 최소 범위인 1보다 작습니다. …
```

**`-Exe` 경로**(`cargo build --release -p dadb-app` 뒤)

| 실행한 곳 | 인자 | 결과 |
|---|---|---|
| `target` | `-Exe release/dadb-app.exe -Warmup 0 -Runs 1` | 1회 값이 나온다(1,273 ms: 빌드 직후 첫 실행) |
| `target` | 기본값, `-Warmup 0 -Runs 1` | 1회 값이 나온다(191 ms) |
| 저장소 루트 | `-Exe release/dadb-app.exe -Runs 1` | `실행 파일이 없다: D:\BAK\Source\DA-DB\release\dadb-app.exe` |
| 저장소 루트 | `-Exe D:\BAK\Source\DA-DB\target\release\dadb-app.exe -Warmup 0 -Runs 1` | 1회 값이 나온다(185 ms) |
| `target` | `measure_scroll.ps1 -Exe none.exe`(필수 인자는 형식만 맞춤) | `실행 파일이 없다: D:\BAK\Source\DA-DB\target\none.exe` |
| `target` | `check_cancel.ps1 -Exe none.exe` | `실행 파일이 없다: D:\BAK\Source\DA-DB\target\none.exe` |
| `target` | `check_ime.ps1 -Exe none.exe` | `실행 파일이 없다: D:\BAK\Source\DA-DB\target\none.exe` |

스크롤·취소·한글 입력 스크립트는 경로 처리만 바뀌어 실제 측정은 돌리지 않았다.

**시간 초과**(스스로 끝나지 않는 문자표 `charmap.exe`를 띄운다)

```
$ pwsh scripts/measure_startup.ps1 -Exe C:\Windows\System32\charmap.exe -Warmup 0 -Runs 1 -TimeoutSeconds 2
exit=1
| 1회: 2초 안에 끝나지 않았다
charmap 프로세스: 전 0, 후 0
dadb_ready_*: 전 0, 후 0
dadb_config_*: 전 0, 후 0
```

- 성능 카운터 조회가 실패하는 분기는 일부러 실패시킬 방법이 없어 코드로만 확인했다. GPU 조회와 같은 `try`/`catch` 방식이고, `$ErrorActionPreference = 'Stop'`이라 조회 실패는 `catch`로 온다.

**기준값(3단계 변경 전 앱)**: 측정 규칙([성능 측정](../manual/perf_measurement.md) 2절) 조건으로 쟀다. release 빌드이고, 빌드가 돌지 않는 상태다. 측정 컨테이너는 `dadb-measure`(`postgres:18-alpine`, 포트 55432)다.

| 지표 | 값 |
|---|---|
| 콜드 스타트(10회 중앙값 / 최댓값) | 180 ms / 193 ms (버림 186 ms) |
| 대기 메모리, 연결함(Private Bytes 5회 중앙값) | 145.8 MB (개인 작업 집합 44.4, Working Set 85.6, GPU 공유 68.9). 5회 모두 앱 연결 2개 확인 |
| 대기 메모리, 연결 안 함 | 144.6 MB (개인 작업 집합 43.0, Working Set 82.4, GPU 공유 68.5) |
| 실행 파일 | 45,425,664 바이트 |

```
$ pwsh scripts/measure_startup.ps1
버림 1회: 186 ms
 1회: 172 ms … 10회: 184 ms
중앙값: 180 ms
최댓값: 193 ms
판정(목표 1000 ms 미만, 중앙값 기준): 통과
$ pwsh scripts/measure_memory.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure
1회: Private Bytes 145.7 MB … 5회: 146.1 MB, 모두 연결 확인
판정(목표 150 MB 미만, Private Bytes 중앙값 기준): 통과
```

**로컬 확인(Windows, 1.96)**

```
cargo fmt --all --check                                → fmt=0
cargo clippy --workspace --all-targets -- -D warnings  → clippy=0
cargo test --workspace                                 → test=0 (dadb-app 390 passed; 4 ignored, 실패 0)
```

**1단계 보고서 커밋의 CI**: [46685617411](https://github.com/johndoekim/DA-DB/actions/runs/46685617411)(`4a9250a`) **통과**, 6분 2초(캐시 사용)

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 3단계는 같은 조건으로 콜드 스타트와 대기 메모리를 다시 재서 위 기준값과 비교한다.
- 대기 메모리(연결함)가 목표 150 MB에 4.2 MB 남았다. 3단계 변경(시작 실패 메시지 상자)은 실패할 때만 지나는 길이라 늘지 않아야 한다.
- 4단계 성능 측정 문서에 인자 범위와 `-Exe` 경로 규칙을 적는다.
- 이 커밋의 CI 결과는 3단계 보고서에 적는다.
