---
kind: guide
status: active
canonical: mydocs/manual/perf_measurement.md
last_verified: 2026-12-21
---

# 성능 측정

콜드 스타트, 대기 메모리, 바이너리 크기, 스크롤 프레임 시간, 쿼리 취소를 재는 방법이다. 한글 입력 자동 확인도 여기에 적는다. 측정 방법을 이렇게 정한 이유는 [Task #6 수행계획서 3.3절](../plans/task_6.md#33-측정-방법)(콜드 스타트, 메모리)과 [Task #7 수행계획서 3.1절](../plans/task_7.md#31-프레임-시간-gpui-프로파일러의-프레임-작업-시간)(스크롤)에 있다.

## 1. 언제 재는가

성능에 영향을 줄 수 있는 변경(의존성 추가, 시작 시 초기화 로직 등)을 했을 때 잰다. 결과는 PR 설명에 남긴다([CLAUDE.md](../../CLAUDE.md) 3절).

**지표마다 꼭 재는 때** (작업지시자 결정, 2026-11-24, #18). 아래에 해당하지 않는 지표는 재지 않아도 된다. 재지 않았으면 PR 설명에 이유를 한 줄 적는다.

| 지표 | 꼭 재는 때 | 걸리는 시간 |
|---|---|---|
| 콜드 스타트, 대기 메모리 | 의존성을 더함, 시작할 때 하는 일이나 첫 화면 구성이 바뀜 | `main`과 비교하면 2묶음 약 4분, 4묶음 약 8분 |
| 쿼리 취소 | 세션, 드라이버, 취소 경로가 바뀜 | 약 1분(5회) |
| 한글 입력 | 입력란이나 에디터가 바뀜, GPUI 버전을 올림([IME 체크리스트](ime_checklist.md)) | 약 5분. 자식 세션에서 돌리면 PC를 써도 된다([자식 세션](child_session.md)) |
| 10만 행 스크롤: `main`과 비교 | 결과 표를 그리는 경로나 표와 같은 창에서 매 프레임 그리는 것이 바뀜 | 한 묶음(창 크기 둘, 쪽마다 3회) 약 50분 |
| 10만 행 스크롤: 목표 판정 | GPUI 버전을 올림, Phase 판정 | 약 30분. 원래 세션에서 재므로 그동안 PC를 쓰지 않는다 |

**어디서 무엇으로 판정하는가**(#45). 원래 세션은 작업지시자가 쓰는 화면이고, [자식 세션](child_session.md)은 앱 창을 따로 띄우는 화면이다.

| 지표 | 재는 곳 | 판정 |
|---|---|---|
| 콜드 스타트, 대기 메모리, 쿼리 취소 | 자식 세션 | 아래 목표를 지키고, `main`보다 나빠지지 않았다 |
| 10만 행 스크롤(작업마다) | 자식 세션 | `main`보다 나빠지지 않았다 |
| 10만 행 스크롤(GPUI 버전, Phase) | 원래 세션 | 아래 목표(놓친 화면 갱신)를 지킨다 |

- 자식 세션은 원격 데스크톱을 거쳐 화면을 약 32 Hz로만 갱신한다. 놓친 화면 갱신의 목표는 59 Hz 화면에서 정한 것이라 자식 세션에서는 뜻이 다르다.
- 자식 세션은 원래 세션보다 느리다. 콜드 스타트와 대기 메모리는 거기서 목표를 지키면 원래 세션에서도 지킨다.
- 자식 세션에서 잰 값을 원래 세션에서 잰 옛 기록과 견주지 않는다. 같은 때에 번갈아 잰 `main`과 견준다([6.4절](#64-main과-비교)).
- 원래 세션에서 재는 스크롤은 범위를 줄일 수 있다(예: 2560×1440만, 유효 3회). 줄일지는 작업지시자가 정하고, 줄인 범위를 보고서와 PR 설명에 적는다.

| 지표 | 목표 | 판정 값 |
|---|---|---|
| 콜드 스타트 | 1초 미만 | 10회 중앙값 |
| 대기 메모리 | 150MB 미만 | Private Bytes 5회 중앙값 |
| 10만 행 스크롤 | 놓친 화면 갱신 S2(휠) 0.1% 이하, S1(스크롤 막대 끌기 부하) 0.5% 이하 | 창 1280×800과 2560×1440 각각 유효한 5회 합계 |
| 쿼리 취소 | 다음 프레임에 UI가 취소 상태, 1초 안에 서버 쿼리 멈춤, 연결 유지 | 5회 모두 |

**측정 모드 연결과 테스트 컨테이너**: 대기 메모리(연결한 상태), 스크롤(실제 데이터), 쿼리 취소는 앱이 PostgreSQL에 스스로 연결해서 잰다.
- 앱은 환경변수 `DADB_PROBE_CONNECT`(`사용자@호스트:포트/DB`)와 `DADB_PROBE_PASSWORD`가 있으면 연결 입력란을 채우고 바로 연결한다. 스크립트가 `-Connect`와 `-Password`로 넣는다. 값은 출력하지 않고 결과 파일에도 쓰지 않는다.
- TLS 모드는 `DADB_PROBE_TLS`(연결 파일의 값 `disable`, `prefer`, `require`, `verify-full`. 없으면 `disable`)로 정한다. `measure_memory.ps1`과 `check_cancel.ps1`은 `-Tls`로 넣는다(#19). 모르는 값이면 측정 연결을 하지 않는다.
- 드라이버는 `DADB_PROBE_DRIVER`(드라이버 id. 없으면 목록의 첫 드라이버인 PostgreSQL)로 정한다(#76). `check_cancel.ps1`과 `capture_app.ps1`은 `-Driver sqlserver`로 넣는다. 나머지 측정 스크립트는 이 변수를 지우고 PostgreSQL로 잰다.
- 측정에는 테스트 컨테이너만 쓴다. 운영 DB에 붙이지 않는다.
- 측정 모드 연결과 예시 연결 파일의 연결은 읽기·쓰기이고 운영 표시가 없다(#20). 그래서 운영 띠와 실행 전 확인 창은 측정에 들지 않는다.

```powershell
docker run -d --name dadb-measure -e POSTGRES_PASSWORD=<테스트 비밀번호> -p 55432:5432 postgres:18-alpine
# 측정이 끝나면
docker rm -f dadb-measure
```

TLS로 연결한 상태의 메모리와 취소는 TLS를 켠 컨테이너에 `-Tls require`로 붙어 잰다(#19). Debian 이미지(`postgres:18`)에 든 자체 서명 인증서(`ssl-cert-snakeoil`)를 쓴다. alpine 이미지에는 이 인증서가 없다.

```powershell
docker run -d --name dadb-measure-tls -e POSTGRES_PASSWORD=<테스트 비밀번호> -p 55433:5432 postgres:18 `
  -c ssl=on -c ssl_cert_file=/etc/ssl/certs/ssl-cert-snakeoil.pem -c ssl_key_file=/etc/ssl/private/ssl-cert-snakeoil.key
pwsh scripts/measure_memory.ps1 -Connect postgres@localhost:55433/postgres -Password <테스트 비밀번호> -Container dadb-measure-tls -Tls require
pwsh scripts/check_cancel.ps1 -Connect postgres@localhost:55433/postgres -Password <테스트 비밀번호> -Container dadb-measure-tls -Tls require
# 측정이 끝나면
docker rm -f dadb-measure-tls
```

- Git Bash에서 실행하면 컨테이너 안 경로(`/etc/ssl/...`)가 Windows 경로로 바뀐다. PowerShell에서 실행하거나 `MSYS_NO_PATHCONV=1`을 앞에 붙인다.

- 측정 결과 파일과 캡처는 `target/measure/`에 둔다(저장소 밖, `target`은 git에서 무시된다).
- **스크립트 공통**(#26)
  - `-Exe`: 직접 준 상대 경로는 지금 폴더를 기준으로 푼다(PowerShell 관례). 기본값은 저장소 루트를 기준으로 하므로 어느 폴더에서 돌려도 된다.
  - 앱이 결과를 쓰는 측정(콜드 스타트, 스크롤, 쿼리 취소)은 회마다 새 이름(GUID)의 결과 파일 경로를 환경변수로 넘긴다. 앱은 그 파일을 새로 만들 때만 쓰고, 이미 있으면 쓰지 않는다. 스크립트는 결과 파일이 없는 것으로 실패를 안다.
  - 앱이 창을 열지 못하면 종료 코드 1로 끝나고, Windows에서는 이유를 메시지 상자로 보인다. 메시지 상자는 확인을 누를 때까지 앱을 붙잡으므로, 스크립트는 `DADB_NO_ERROR_BOX=1`을 넘겨 상자 없이 바로 끝나게 한다. 그래서 스크립트는 종료 코드로 실패를 바로 알고, 상자만 띄운 프로세스를 재지 않는다.

## 2. 측정 조건

- Windows에서 release 빌드로 잰다: `cargo build --release -p dadb-app`
- OS 파일 캐시가 데워진 상태에서 잰다. 콜드 스타트 스크립트는 첫 실행을 버린다.
- 노트북은 전원을 연결한다. 무거운 프로그램(빌드, 백신 검사 등)이 도는 중에는 재지 않는다.
- 스크립트가 도는 동안 앱 창이 떴다 닫힌다. 키보드와 마우스를 건드릴 필요는 없다.
- 결과에는 기기 사양(7절)을 함께 적는다. 다른 기기에서 잰 값끼리는 비교하지 않는다.
- **연결 목록**: 측정 스크립트(콜드 스타트, 메모리, 스크롤, 취소)는 사용자의 연결 목록 대신 예시 연결 파일(`scripts/fixtures/measure_connections.toml`, 연결 10개, 모두 "연결할 때 묻기")을 임시 폴더에 복사해 `DADB_CONFIG_DIR`로 넘긴다(#18). 그래서 측정값이 사용자 파일에 따라 달라지지 않고, 스크립트가 사용자 파일과 키체인을 건드리지 않는다. 앱은 띄울 때 이 파일을 백그라운드에서 읽으므로 콜드 스타트와 대기 메모리에 그 몫이 들어간다.
- **자식 세션에서 잰다**(#45): 앱 창이 작업지시자의 화면에 뜨지 않게 `pwsh scripts/run_in_child.ps1 <스크립트>`로 돌린다. 원래 세션에서는 스크롤의 목표 판정만 잰다.
- **`main`과 비교할 실행 파일 만들기**(#60): `git worktree add --detach target/wt-main main`으로 `main`을 꺼내 빌드하고, 실행 파일을 다른 폴더(`target/measure-main/`)에 복사해 둔다. 브랜치 실행 파일도 `target/measure-branch/`에 복사해 두고 둘을 `-Exe`로 넘긴다.
  - **worktree에서 `--target-dir`를 저장소의 `target`으로 주지 않는다.** 의존성을 다시 빌드하지 않아 빠르지만, 두 트리의 작업 공간 크레이트가 같은 지문을 써서 그 뒤 브랜치를 빌드해도 다시 컴파일하지 않는다(#60은 `dadb-app`이, #61은 `dadb-config`까지 `main` 것이 남아 빌드가 깨졌다). 고치려면 작업 공간 크레이트를 모두 지운다(`cargo clean --release -p dadb-app -p dadb-config -p dadb-core …`). `main`은 따로 `--target-dir target/wt-main-target`으로 빌드한다(처음 한 번만 오래 걸린다).
  - 두 실행 파일이 다른지(크기, 해시, 브랜치에만 있는 문자열) 확인한다.
- **되살릴 탭이 있는 상태**(#61): `measure_startup.ps1`·`measure_memory.ps1`의 `-Seed <폴더>`가 그 폴더의 파일을 회마다 설정 폴더에 넣는다. `scripts/fixtures/tabs10_seed`는 파일 없는 탭 10개(탭마다 31줄)다. 작업 공간 형식 2라 #61 앞의 빌드(`main`)는 읽지 않으므로 브랜치끼리만 비교한다.
- **VM에서 재지 않는다**: Hyper-V 같은 VM에는 기본으로 GPU가 없어 GPUI가 CPU로 그린다(소프트웨어 렌더링). 호스트 프로세스의 CPU 부하도 VM 안에서 보이지 않아 스크롤 측정의 무효 판정(6절)이 동작하지 않는다(#18에서 검토).

## 3. 콜드 스타트

```powershell
pwsh scripts/run_in_child.ps1 scripts/measure_startup.ps1
```

- 정의: 실행부터 에디터에 입력할 수 있을 때까지.
- 시작점: 스크립트가 프로세스를 띄우기 직전의 시스템 시각.
- 끝점: 앱이 에디터에 포커스를 준 뒤 첫 프레임을 그린 시각. #50부터는 이전 SQL 되살리기가 끝난 뒤다. 되살리는 동안은 에디터가 잠겨 입력할 수 없기 때문이다. 측정 스크립트의 임시 설정 폴더에는 작업 공간(`editor/`)이 없으므로, 잰 값에는 "보존한 SQL이 없다"를 확인하는 몫만 들어간다. 스크립트가 환경변수 `DADB_STARTUP_PROBE`에 결과 파일 경로를 넣으면 앱이 이 시각(UNIX epoch 밀리초)을 그 파일에 쓰고 종료한다. 환경변수가 없거나 비어 있으면 앱은 아무것도 하지 않는다.
- 시각은 그 프레임을 그린 다음 프레임 요청 때 기록된다. 그래서 최대 한 프레임(60Hz에서 약 16.7ms) 길게 잰다. 판정에는 불리한 쪽이다.
- 출력: 버린 회, 회별 값, 중앙값, 최댓값, 목표 대비 판정, 실행 파일 크기.
- 인자: `-Runs`(기본 10, 1~1000), `-Warmup`(기본 1, 0~100), `-TimeoutSeconds`(기본 30, 1~600), `-Exe`(기본 `target/release/dadb-app.exe`). 범위 밖의 값은 앱을 띄우기 전에 거절한다(#26: 전에는 `-Runs 0`이 "통과"로 나왔다).
- 한 회라도 시간 안에 끝나지 않거나 결과 파일이 없으면 오류로 끝난다. 그때도 앱을 끝내고 그 회의 결과 파일을 지운다.

재부팅 직후 첫 실행은 참고값으로 한 번만 잰다. 재부팅하고 로그인한 뒤 다른 프로그램을 열기 전에 다음을 실행한다.

```powershell
pwsh scripts/measure_startup.ps1 -Warmup 0 -Runs 1
```

## 4. 대기 메모리

```powershell
pwsh scripts/run_in_child.ps1 scripts/measure_memory.ps1                       # 연결하지 않은 상태(참고)
pwsh scripts/run_in_child.ps1 scripts/measure_memory.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure
```

판정은 연결한 상태로 한다(로드맵 합격 기준: PostgreSQL에 연결하고 결과가 없는 상태). 값을 읽은 뒤 `-Container`의 `pg_stat_activity`에 앱 연결이 둘(에디터 연결 `application_name='DA-DB'`와 스키마 트리 연결 `'DA-DB tree'`, #24·#62) 있는지 확인하고, 아니면 그 회는 무효다. 연결하지 않은 값도 함께 기록한다.

**연결 여러 개**(#62): `-Connect`에 `;`로 여러 대상을 주면 대상마다 연결한다(`DADB_PROBE_CONNECT`). 같은 대상을 되풀이해도 된다(측정 모드 연결은 대상마다 따로 연다). 대상은 모두 `-Container`의 서버여야 하고, 앱 연결이 대상마다 둘인지 센다. 연결 수에 따른 증가량을 기록할 때 쓴다(#62: 연결 1·3·5개에 106.2·107.1·108.0 MB, 연결마다 약 0.45 MB).

```powershell
pwsh scripts/measure_memory.ps1 -Connect 'postgres@localhost:55432/postgres;postgres@localhost:55432/postgres;postgres@localhost:55432/postgres' -Password <테스트 비밀번호> -Container dadb-measure
```

**저장된 연결 100개**(#62, 18-3·18-6): `-Seed scripts/fixtures/connections100_seed`로 연결 목록에 연결 100개를 넣고 콜드 스타트(`measure_startup.ps1 -Seed`도 같다)와 대기 메모리를 잰다.

**큰 스키마를 펼친 상태**(#24): 스키마 트리가 큰 스키마에서도 대기 메모리 목표를 지키는지 잰다. 측정 DB에 큰 스키마를 한 번 만들고, `-Expand`로 그 스키마를 펼친 채 잰다. 앱은 연결한 뒤 스키마 목록을 불러오면 `DADB_PROBE_EXPAND`의 스키마를 펼친다.

```powershell
pwsh scripts/prepare_big_schema.ps1 -Container dadb-measure   # 스키마 500개, big에 테이블 1만 개(열 20개). 약 1분
pwsh scripts/prepare_big_schema.ps1 -Container dadb-measure -Functions 1000   # big에 함수 1천 개도(#68, 함수 폴더)
pwsh scripts/measure_memory.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure -Expand big
```

`prepare_big_schema.ps1`은 이미 있으면 지우고 다시 만든다. 테이블을 한 트랜잭션에서 수천 개 만들면 잠금 테이블이 넘쳐 psql `\gexec`로 문장마다 커밋한다.

앱을 띄우고 10초 기다린 뒤 값을 읽고 앱을 끝낸다. 5회 반복해 항목마다 중앙값을 낸다. 인자는 `-Runs`(기본 5, 1~100), `-WaitSeconds`(기본 10, 1~600), `-Exe`다.

| 항목 | 출처 | 용도 |
|---|---|---|
| Private Bytes | `Process.PrivateMemorySize64` | **판정** |
| 개인 작업 집합 | CIM `Win32_PerfFormattedData_PerfProc_Process.WorkingSetPrivate` | 참고. 작업 관리자 "메모리" 열과 같은 값 |
| Working Set | `Process.WorkingSet64` | 참고 |
| GPU 전용 메모리 | CIM `Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory.DedicatedUsage` | 참고 |
| GPU 공유 메모리 | 같은 클래스의 `SharedUsage` | 참고 |

- 성능 카운터 이름은 Windows 언어에 따라 바뀌어 `Get-Counter`에 영어 이름을 넣으면 한국어 Windows에서 실패한다. 그래서 지역화되지 않는 CIM 클래스를 쓴다.
- 앱이 내장 GPU에서 그리면 전용 메모리는 0이고 GPU 메모리는 공유 메모리로 잡힌다. 어느 GPU에서 그리는지는 GPU 메모리 인스턴스 이름의 `luid`로 알 수 있다.
- GPU 카운터 클래스가 없는 기기에서는 "없음"으로 출력하고 계속한다. 개인 작업 집합 조회가 실패해도 "없음"으로 두고 판정(Private Bytes)은 계속한다(#26).

## 5. 바이너리 크기

콜드 스타트 스크립트 마지막 줄에 나온다. 따로 볼 때는 다음을 쓴다. 목표는 없고 기록만 한다.

```powershell
(Get-Item target/release/dadb-app.exe).Length
```

## 6. 스크롤 프레임 시간

```powershell
cargo build --release -p dadb-app --features frame-probe --target-dir target/frame-probe
pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호>
pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Window 2560x1440
pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Expand big   # 스키마 트리를 펼친 채(#24, 4절의 큰 스키마)
pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Expand big -Scenarios T2   # 트리를 스크롤(#68, 조사용)
```

- **스키마 트리를 펼친 채**(#24): 왼쪽 패널은 결과 표를 스크롤하는 프레임마다 다시 그려진다. 그래서 트리를 펼친 상태(`-Expand big`)도 재어, 보이는 트리 행의 비용이 스크롤 여유를 줄이지 않는지 본다.
- **트리를 스크롤**(#68, `T2`): 결과 표 대신 연결 패널의 트리 목록을 한 프레임에 한 행씩 10초 내린다. 큰 스키마를 펼친 채(`-Expand big`) 재고, 앱은 결과를 다 받고 펼친 자리를 다 불러온 뒤에 시작한다. 기준이 없어 조사용이다. 헤드리스 측정은 `cargo test -p dadb-app --release -- --ignored ten_thousand_relations_frame_time --nocapture`다.
- **지표**: 프레임 작업 시간. GPUI 프로파일러(`FrameTiming::work`)가 잰다.
  - 화면 갱신 신호를 받은 때(또는 창 내용이 바뀐 때 중 늦은 쪽)부터 그 프레임을 화면에 넘기기 시작할 때까지다. 화면 갱신을 기다리는 시간은 들어가지 않는다.
  - 함께 기록: 놓친 화면 갱신 수, 그리기 단계(layout, prepaint, paint) 시간
- **측정용 빌드**: `frame-probe` 기능을 켠 빌드에만 프로파일러와 자동 스크롤 코드가 들어간다. 배포 빌드(`target/release`)와 섞이지 않게 `target/frame-probe`에 따로 만든다. 콜드 스타트와 대기 메모리는 배포 빌드로 잰다.
- **표 폭**: #18부터 창 왼쪽에 연결 패널(240px)이 있어 결과 표가 그만큼 좁다. 같은 창 크기에서도 #17까지보다 보이는 열이 적다(측정 쿼리 기준 1280×800에서 10열 → 8열, 2560×1440에서 16열 → 15열. 열 너비는 값 종류로 정해진다). #18 이전 값과 비교할 때 이 차이를 함께 본다.
- **흐름**
  1. 앱이 창(기본 논리 1280×800)을 열고 측정 모드 연결로 PostgreSQL에 연결해 측정 쿼리(`scroll_probe.rs`의 `SCROLL_SQL`, 10만 행 × 20열)의 결과를 끝까지 받는다. #7까지는 가짜 결과였다.
  2. 다 받으면 결과 파일에 `loaded` 줄을 쓰고 2초 기다린다. 스크립트가 이때 메모리를 읽는다(10만 행 적재 후 메모리, 목표 없음).
  3. 시나리오를 돌리고 프레임 기록을 쓴 뒤 종료한다.

  | 시나리오 | 움직임 | 용도 |
  |---|---|---|
  | S0 | 스크롤하지 않고 같은 화면을 4,000프레임 다시 그린다 | 조사용(#17) |
  | S1 | 맨 위에서 맨 아래까지 한 프레임에 한 화면씩. 매 프레임 보이는 행이 모두 새 행이다. #30부터 앱이 글자 대신 자리를 그린다 | 판정 |
  | S1b | 같은 프로세스에서 S1을 한 번 더 돈다 | 조사용(#17) |
  | S2 | 한 프레임에 3행씩 10초 | 판정 |
  | S3 | 맨 끝과 맨 앞을 20번 오간다 | 참고 |
  | T2 | 결과 표 대신 연결 패널의 트리 목록을 한 프레임에 한 행씩 10초 | 조사용(#68) |

  기본으로 S1·S2·S3을 이 순서로 돈다. `-Scenarios`로 고르면 적은 순서대로 돈다.

- **S2는 v5(#30)부터 값의 뜻이 다르다.** v4까지의 S2는 실제 휠보다 가벼운 일을 쟀다. 표의 `scroll_to_row`는 이미 보이는 행이면 움직이지 않아서, 여덟 프레임 가운데 일곱은 같은 화면을 다시 그리고 하나만 한 화면 가까이 뛰었다. v5는 매 프레임 3행씩 움직인다. 그래서 v4로 잰 S2(#7~#45의 판정과 비교)는 v5의 값과 견주지 않는다. `compare_perf.ps1`은 두 빌드의 형식이 다르면 "비교 불가"로 끝낸다. `main`이 v4이면 `main`의 사본에 새 `scroll_probe.rs`의 스크롤 부분을 넣어 빌드한다.
- **스크롤 시나리오는 바뀐 것만 그린다**(v5, #30). v4까지는 매 프레임 `Window::refresh`로 창 전체를 새로 그려, 캐시한 뷰(에디터, 연결 패널, 값 패널)까지 다시 그린 최악값을 쟀다. v5는 사용자가 스크롤할 때처럼 표나 트리의 알림만으로 그린다. S0만 창 전체를 새로 그린다. #30을 하는 동안 만든 3단계 빌드의 v5 파일(머리 줄에 `mmcss=`이 없다)은 아직 창 전체를 새로 그렸다. 뒤의 v5 파일과 함께 분석하지 않는다.
- **S1은 자리만 그리는 비용이다**(#30). 앱은 한 화면 이상씩 연달아 뛰면 셀 글자 대신 흐린 막대를 그린다(`skim.rs`). 글자까지 그리는 비용은 `-NoSkim`으로 잰다. 반 화면보다 느리게 끌면 글자를 그리므로, 그때의 비용은 S2와 `-NoSkim` S1 사이다.

- **자식 세션에서는 판정하지 않는다**(#45): 원격 세션이면 스크립트가 스스로 알고, 못 잰 프레임과 다른 프로세스 CPU로 회를 무효로 하지 않는다. 종합은 "판정 안 함"으로 끝난다. 원래 세션에서도 견줄 값만 필요하면 `-CompareOnly`를 준다. 아래 판정은 원래 세션에서 잰 것에만 쓴다.
- **판정**(2026-11-23 #17에서 바꿈): 창 1280×800(기본)과 2560×1440(`-Window 2560x1440`) 각각 유효한 5회를 합쳐, 놓친 화면 갱신이 S1 0.5% 이하, S2 0.1% 이하이면 통과다. 큰 창은 보이는 셀이 4배 넘게 많아 더 무겁다([Task #7 수행계획서](../plans/task_7.md) 8절).
  - 놓친 갱신은 그 프레임 때문에 건너뛴 화면 갱신(59 Hz) 수다. 작업 시간이 16.7ms를 조금 넘어도 놓치지 않을 수 있어, 사용자가 보는 끊김에 더 가깝다. 16.7ms 초과 수도 함께 보인다.
  - 이전 기준(#7~#16)은 "모든 프레임 작업 시간 16.7ms 이하"였다. 데스크톱 운영체제에서는 다른 프로세스 부하 때문에 평소에도 맞출 수 없어 바꿨다(평소 S1 놓친 갱신 0.13%, [#17 4단계](../working/task_17_stage4.md)).
  - 창이 한 프레임이라도 비활성이었거나(시나리오를 도는 동안 매 프레임 확인), PC가 잠겼거나, S0·S1·S1b·S2·T2에 못 잰 프레임(화면 갱신 신호가 없는 프레임)이 있는 회는 무효다(조사용 실행은 아래처럼 예외).
  - 결과 파일의 `scenarios=`가 요청과 다르거나, 다시 읽은 우선순위·코어 마스크가 요청과 다른 회도 무효다.
  - 다른 프로세스 CPU나 창 비활성으로 무효가 된 회만 다시 잰다(유효한 회가 `-Runs`개가 되거나 시도가 그 2배가 될 때까지). 못 잰 프레임처럼 느린 회와 함께 오는 이유나, 요청과 다른 조건처럼 다시 재도 같은 이유로 무효이면 더 재지 않는다. 느린 회를 골라 버리면 판정이 통과 쪽으로 치우치기 때문이다. PC가 잠겨도 멈춘다. 잠김은 스크립트가 도는 세션의 것만 본다.
  - 앱이 죽거나 시간을 넘긴 회도 무효이고 거기서 멈춘다(#45). 그때까지 잰 값으로 종합을 낸다.
  - 유효한 회가 모자라면 "판정 불가"로 끝난다. 무효인 회가 있으면 그 회까지 합친 놓친 갱신도 보인다. S1·S2를 모두 돌리지 않았으면 "판정 안 함"으로 끝난다.
  - 결과 파일의 `throttle=`·`sql=`·`panel=`·`skim=`·`mmcss=`이 요청과 다른 회도 무효다.
  - 판정 측정에서는 측정하는 동안(적재 직후부터 앱이 끝날 때까지) 다른 프로세스가 쓴 CPU가 150%(코어 1.5개)를 넘은 회도 무효다. 성능 카운터로 모든 프로세스(서비스 포함)를 보고, 측정 앱, 스크립트, Idle, System은 뺀다. 첫 표본이 적재 뒤 2초보다 늦으면 "모름"이고(#45), 재는 사이에 끝난 프로세스는 셀 수 없다.
  - 조사용 실행(`-Scenarios`에 S0, S1b, T2를 넣거나, `-NoThrottle`, `-Sql`, `-ValuePanel`, `-NoSkim`, `-Mmcss`를 준 실행)은 판정하지 않는다. 못 잰 프레임이나 다른 프로세스 부하가 있어도 무효로 하지 않고 개수와 값만 보인다. 못 잰 프레임은 대개 draw만으로 한 화면 갱신 주기에 가까운 느린 프레임이라, 그런 회를 버리면 조사 대상이 빠진다(#17).
- **조건**: PC 잠금 해제, 측정 창 활성(도는 동안 다른 창을 누르지 않는다), AC 전원. GPUI는 비활성 창이나 저전력 상태에서 프레임을 늦춘다. 한 회에 몇 분 걸린다.
  - 스크립트는 측정 창이 뜰 때(세 번까지)와 적재가 끝났을 때 Alt 키를 한 번 보내고 창을 앞으로 가져온다(#18). 뒤에서 띄운 프로세스는 Windows가 창을 앞으로 가져오지 못하게 막아(전경 잠금) 창이 처음부터 비활성으로 남았기 때문이다.
  - #18에서 이렇게 고친 뒤 창은 활성이었지만, S1 시작 0.45초 안에 못 잰 프레임 5개가 나왔다. Alt 키가 창을 메뉴 상태로 만든 여파로 보지만 확인하지 않았다. #30에서 적재 뒤의 Alt 키를 뺀 사본과 번갈아 쟀다(자식 세션, 2560×1440 S1, 각 6회). 두 쪽 모두 S1 처음 0.5초에 못 잰 프레임이 0개라 Alt 키를 그대로 둔다. 원래 세션에서 다시 나오면 그때 다시 본다.
  - 다른 앱(브라우저 등)을 닫는다. Docker·WSL을 다시 띄운 직후는 피한다. #17에서는 WSL을 강제로 다시 띄운 뒤 약 1시간 40분 동안 띄엄띄엄 모든 프레임이 1.3~2.4배 느렸다.
  - 백신의 전체 검사가 도는 동안은 재지 않는다. #120에서 검사가 다른 프로세스 CPU를 377~496%로 올려 20회가 모두 무효였다. 백신처럼 권한이 높은 프로세스의 CPU는 `Get-Process`로 보이지 않을 수 있으니 성능 카운터(`Win32_PerfRawData_PerfProc_Process`)로 본다.
  - 원격 데스크톱(Chrome 원격 데스크톱 등)은 연결을 끊는다. 연결되어 있으면 바뀐 화면을 보내느라 CPU를 쓴다(#23에서 `remoting_network` 약 33%). #23 2560×1440 판정은 브라우저를 닫고 원격 연결을 끊은 뒤 다시 재서 S1 0.514% → 0.265%, S2 0.265% → 0.033%가 되었다. 두 조건의 효과를 나눠 재지는 않았다.
- **인자**
  - `-Connect`(필수), `-Password`, `-Runs`(기본 5), `-TimeoutSeconds`(기본 600), `-Exe`(기본 `target/frame-probe/release/dadb-app.exe`)
  - `-Window`: 예 `2560x1440`. 비우면 1280x800. 형식을 검사한다.
  - `-Scenarios`: 쉼표로 나눈 시나리오 이름(기본 `S1,S2,S3`). 형식을 검사한다. 앱에는 `DADB_SCROLL_PROBE_SCENARIOS`로 넘긴다.
  - `-Priority`: 측정 프로세스 우선순위(`Normal` 기본, `AboveNormal`, `High`)
  - `-Affinity`: 측정 프로세스 코어 마스크(예 `0xF`). 비우면 바꾸지 않는다.
  - `-NoThrottle`(조사용): 측정 프로세스와 UI 스레드의 실행 속도 전원 제한(EcoQoS)을 끈다. 앱에는 `DADB_SCROLL_PROBE_THROTTLE=off`로 넘긴다.
  - `-Sql`(조사용): 측정 쿼리를 바꾼다. 앱에는 `DADB_SCROLL_PROBE_SQL`로 넘긴다. 비우면 `scroll_probe.rs`의 `SCROLL_SQL`이다.
  - `-ValuePanel value|record`(조사용, #66): 결과를 다 받은 뒤 첫 셀을 고르고 값 패널을 `값` 탭이나 `행` 탭으로 연 채 잰다. 앱에는 `DADB_SCROLL_PROBE_PANEL`로 넘긴다. 패널이 오른쪽 360 px를 차지해 표에 보이는 열이 줄어든다. 스크롤하는 동안 패널은 다시 그리지 않는다. 패널까지 그리는 비용은 S0으로 본다(v4까지는 모든 시나리오가 패널을 매 프레임 다시 그렸다). 뷰 기록(`V` 줄)에서 캐시한 뷰를 다시 그린 시간은 `request_layout`이 아니라 `prepaint`에 든다.
  - `-NoSkim`(조사용, #30): 빠르게 넘기는 동안에도 자리만 그리지 않고 글자를 그린다. 앱에는 `DADB_SCROLL_PROBE_SKIM=off`로 넘긴다.
  - `-Mmcss`(조사용, #30): 측정을 시작할 때 UI 스레드를 멀티미디어 작업(MMCSS의 `Games`)에 넣고 끝날 때까지 둔다. 앱에는 `DADB_SCROLL_PROBE_MMCSS=on`으로 넘긴다. 운영체제가 그 작업의 설정대로 스레드 우선순위를 높인다. 측정용 빌드에만 있다.
- **결과 파일 보관**: `target/measure/scroll-<창>-<시각>-<회>.txt`
- **결과 파일 형식 v5** (앱과 스크립트의 약속. v2·v3 줄은 앞 7칸·10칸이 같다. v4와는 칸이 같고 머리 줄의 `skim=`과 스크롤 시나리오의 뜻이 다르다)

  ```
  loaded <적재에 걸린 ms>
  # frame-probe v5 window=<요청 가로>x<세로> actual=<실제 논리 가로>x<세로> physical=<물리 가로>x<세로> scale=<배율> refresh_hz=<수|-> active=<true|false> rows=<행 수> scenarios=<이름,…> cycles_per_us=<수|-> cycles_per_us_end=<수|-> qpc_anchor=<틱|-> qpc_freq=<Hz|-> journal_lost=<수> throttle=<프로세스>/<UI 스레드>|- sql=<default|custom> panel=<value|record|-> skim=<on|off> mmcss=<on|off|-> anchor_unix_ms=<ms|-> tree_rows=<수> tree_top=<수>
  <시나리오>	<work_us|->	<draw_us>	<missed|->	<layout_us>	<prepaint_us>	<paint_us>	<cpu_us|->	<faults|->	<at_us>	<processor|->
  ...
  # view <id> <뷰 타입 이름>
  V	<시나리오>	<프레임 번호>	<request_layout|prepaint|paint>	<self_us>	<id>
  ...
  done
  # condition priority=<다시 읽은 우선순위> affinity=<다시 읽은 16진수 마스크>
  # background other_cpu_pct=<수|-> sampled_after_ms=<수|->
  # invalid <이유>; <이유>
  ```

  - `cpu_us`: 그 프레임 draw 직전 표본부터 다음 프레임 표본까지 UI 스레드가 실제로 CPU를 쓴 시간(`QueryThreadCycleTime`을 바쁜 반복으로 잰 `cycles_per_us`로 나눈 값). draw, present, 그 사이의 다른 UI 스레드 작업이 들어간다.
  - `faults`: 같은 구간의 프로세스 페이지 폴트 수(다른 스레드 포함)
  - `at_us`: 기준 시각부터 그 프레임 draw 시작까지. 기준 시각은 `qpc_anchor`와 같은 순간이라 ETW 시각으로 바꿀 수 있다(`qpc_anchor + at_us × qpc_freq / 10^6`).
  - `cycles_per_us`는 시나리오 시작 전, `cycles_per_us_end`는 끝난 뒤에 잰다.
  - `processor`: 그 프레임 draw 직전 표본 때 UI 스레드가 돌던 논리 프로세서 번호(`GetCurrentProcessorNumber`)
  - `throttle=`: 앱이 시작할 때 다시 읽은 실행 속도 전원 제한 상태. `default`(운영체제에 맡김), `off`, `on`. 읽지 못하면 `-`
  - `sql=`: 측정 쿼리가 `SCROLL_SQL`이면 `default`, 바꿨으면 `custom`
  - `panel=`: 값 패널을 연 탭(`value`, `record`). 열지 않았으면 `-`. #66 이전 빌드의 파일에는 없고, 스크립트는 `-`로 본다
  - `skim=`: 빠르게 넘기는 동안 자리만 그리면 `on`(앱 그대로), `-NoSkim`이면 `off`. #30 이전 빌드(v4)의 파일에는 없고, 늘 글자를 그렸다
  - `mmcss=`: `-Mmcss`로 UI 스레드를 멀티미디어 작업에 넣었으면 `on`, 넣지 않았으면 `off`, 넣으려다 실패했으면 `-`(그 회는 무효). 이 값이 없는 파일(#30 5단계 앞)은 `off`로 본다
  - `anchor_unix_ms`: 기준 시각의 벽시계 시각(유닉스 ms). 1초 간격 시스템 기록(`typeperf`)과 맞출 때 쓴다.
  - `tree_rows=`: 끝날 때 연결 패널 목록의 행 수(연결 행과 트리 행). `T2`가 스크롤한 목록의 크기다. `tree_top=`은 끝날 때 목록 맨 위 행 번호로, `T2`가 실제로 내렸는지 본다. 둘 다 #68 이전 빌드의 파일에는 없다
  - `V` 줄: GPUI 프로파일러가 0.5 ms 넘게 걸렸다고 기록한 뷰 한 단계의 자기 시간. 프레임 번호는 그 시나리오의 기록 줄 순서(0부터)다. 뷰 이름은 `# view` 줄에 처음 나올 때 한 번 쓴다.
  - `journal_lost`: 프로파일러 저널에서 읽기 전에 덮어써진 항목 수. 0이 아니면 뷰 기록이 빠졌을 수 있다.
  - `# condition`·`# background` 줄은 앱이 끝난 뒤 스크립트가 붙인다. `other_cpu_pct`는 측정하는 동안 다른 프로세스가 쓴 CPU 평균이다(코어 하나 = 100). `sampled_after_ms`는 적재가 끝난 것을 본 뒤 첫 표본을 얻기까지 걸린 시간이다(#45).
  - `# invalid`: 무효인 회에만 있다(#45). `analyze_scroll.ps1`이 이 줄이 있는 파일을 뺀다. `-IncludeInvalid`면 넣는다. #45 앞의 파일에는 없어 무효였는지 알 수 없다.
- **분석**: `pwsh scripts/analyze_scroll.ps1 -Path <결과 파일, 쉼표나 와일드카드>`. 튄 프레임(작업 시간 > 중앙값 + 5 ms)을 뽑아 CPU 비율, 페이지 폴트, 가장 긴 뷰와 함께 보이고, 조건 × 시나리오별로 요약한다. 못 잰 프레임은 튄 프레임으로 세고 "모름"으로 분류한다. `CPU>경과`는 CPU 시간이 다음 프레임까지의 경과 시간을 넘는 프레임 수로, 사이클 보정이 맞는지 본다(0.1% 이하여야 한다). `-PCores 0-7`처럼 P코어 번호를 주면 튀지 않은 프레임과 튄 프레임 가운데 E코어에서 돈 비율을 보인다. v4 파일부터 `throttle=`·`sql=`·`panel=`도, v5 파일은 `skim=`·`mmcss=`도 조건으로 묶는다. `skim=`이 없는 파일은 `-`로 보아 v5와 합치지 않는다.
- **해석**(#17에서 정함)
  - CPU 비율(`cpu_us / work_us`)이 0.7 미만인 튄 프레임은 "실행 못 함"이다. UI 스레드가 그 프레임 동안 돌지 못했다(다른 스레드에 밀림, 기다림).
  - 0.9 이상은 "계산"이다. UI 스레드가 돌고 있었는데 오래 걸렸다. 일이 많았는지 같은 일이 느리게 돌았는지(클럭, 다른 프로세스와 자원 다툼)는 가르지 못한다. S0(같은 화면 다시 그리기)에서 단계별 시간이 함께 늘었는지, 프로세서 번호(`-PCores`), 1초 간격 시스템 기록으로 가른다.
  - 폴트 몰림은 작업 시간 1 ms당 폴트 수가 튀지 않은 프레임의 99퍼센타일을 넘은 것이다(#45에서 바꿈. 전에는 폴트 수를 그대로 견줘 긴 프레임이 늘 몰림으로 나왔다). 많으면 어떤 구조가 커지는지(메모리 할당) 의심한다. #17에서는 거의 없었다.
  - 분포(1 ms 구간)에 기준 앞 빈 구간이 없으면 튄 프레임은 따로 떨어진 무리가 아니라 꼬리다. 기준(`-SpikeUs`)을 바꿔도 결론이 같은지 본다.
  - 조건을 비교할 때는 번갈아 재고 회별 값을 함께 본다. #17에서는 조건보다 시각(느린 때)이 더 큰 변수였다.
- **1초 간격 시스템 기록**(조사용, 관리자 권한 불필요): 측정하는 동안 `typeperf -cf <카운터 목록 파일> -si 1 -o <파일>.csv -f CSV -y`를 따로 띄운다. #17에서 쓴 카운터는 `\Processor Information(*)\% Processor Performance`, `% Processor Time`, `% Performance Limit`, `Performance Limit Flags`, `\Thermal Zone Information(*)\Temperature`, `% Passive Limit`, `Throttle Reasons`, `\Process(*)\% Processor Time`이다. 프레임 시각은 헤더의 `anchor_unix_ms + at_us / 1000`(유닉스 ms)으로 맞춘다. 이 PC의 열 영역 값은 늘 같아 쓸모가 없었다.
- **ETW**(조사용, 관리자 권한 필요, #17에서는 쓰지 않았다): 관리자 창에서 `wpr -start CPU -filemode`, 측정, `wpr -stop target\measure\trace-<시각>.etl` 순서로 남긴다. 튄 프레임의 ETW 시각은 `qpc_anchor + at_us × qpc_freq / 10^6`이다. 추적 파일은 커밋하지 않는다.

## 6.1 쿼리 취소

```powershell
cargo build --release -p dadb-app
pwsh scripts/check_cancel.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure
# 자식 세션에서(#43): 같은 인자를 run_in_child.ps1 뒤에 붙인다
pwsh scripts/run_in_child.ps1 scripts/check_cancel.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure
# SQL Server(#76)
docker run -d --name dadb-measure-mssql -e ACCEPT_EULA=Y -e MSSQL_SA_PASSWORD=<테스트 비밀번호> -p 51433:1433 mcr.microsoft.com/mssql/server:2022-latest
pwsh scripts/run_in_child.ps1 scripts/check_cancel.ps1 -Driver sqlserver -Connect sa@localhost:51433/master -Password <테스트 비밀번호>
```

- 앱을 취소 측정 모드(`DADB_CANCEL_PROBE`, 결과 파일 경로)로 띄운다. 앱은 연결해 60초 걸리는 문장(`DADB_CANCEL_PROBE_SQL`. 스크립트가 드라이버에 맞춰 넣는다: `SELECT pg_sleep(60)`, `WAITFOR DELAY '00:01:00'`)을 실행하고, 실행 중이 된 지 1초 뒤 취소 버튼과 같은 처리를 부른다. 그 시각, 바로 다음 프레임의 시각과 상태 줄, "취소됨"이 된 시각을 쓰고 2초 뒤 끝낸다.
- 스크립트는 컨테이너 안의 `psql \watch`로 앱 연결의 pid와 state를 20ms마다 읽고, 줄을 받은 시각을 붙인다. 앱은 연결을 둘(에디터, 스키마 트리) 맺으므로 `pg_sleep`을 실행한 백엔드(`query LIKE '%pg_sleep%'`)만 본다(#24). 취소 뒤 처음으로 `active`가 아닌 줄의 시각을 서버가 멈춘 시각으로 본다. 확인 간격만큼 실제보다 길게 나온다. SQL Server는 PowerShell에 든 SqlClient로 같은 일을 한다(실행 중인 요청이 있으면 `active`). 컨테이너 안의 `sqlcmd`는 출력을 수십 KB씩 모았다가 내보내 20ms 간격을 볼 수 없다.
- 판정: 5회 모두 (1) 취소 다음 프레임의 상태 줄이 취소 상태("취소 중…" 또는 "취소됨"), (2) 서버 멈춤 1초 미만, (3) 같은 pid가 취소 뒤에도 남음(연결 유지).
- 결과 파일 형식: 줄마다 `이름<탭>Unix 밀리초<탭>설명`. 이름은 `cancel_clicked`, `first_frame_after`(설명은 그 프레임의 상태 줄), `cancelled`, 마지막 줄 `done`(실패하면 `error`).

## 6.2 한글 입력 자동 확인

```powershell
cargo build --release -p dadb-app
pwsh scripts/check_ime.ps1
pwsh scripts/check_ime.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure   # 연결된 상태(#25)
pwsh scripts/run_in_child.ps1 scripts/check_ime.ps1   # 자식 세션에서(#43). 인자는 그대로 붙인다
```

**자식 세션에서 돌리기**(#43)
- `check_ime.ps1`은 실제 키를 보내고 앱 창을 맨 앞으로 가져오므로, 원래 세션에서 돌리면 그동안 PC를 쓰지 못한다. [자식 세션](child_session.md)에서 돌리면 PC를 쓰거나 잠가도 된다.
- 시작 전 "사용자 입력이 3초 없음" 기다림과 키마다 하는 맨 앞 창 확인은 자식 세션 안의 입력과 창을 본다.
- 캡처는 자식 세션 화면(1920×1080)에서 찍힌다. 결과 폴더는 같다.

[IME 체크리스트](ime_checklist.md) 1~5번을 Windows Microsoft IME로 확인한다. 방식은 [Task #6 2단계 보고서](../working/task_6_stage2.md) 2절과 같다. 대상, 케이스, 안전장치는 스크립트 머리말에 있다. 대상은 SQL 에디터와 새 연결 대화상자의 연결 이름, 호스트, 사용자, DB 이름, CA 파일, 파일(SQLite, #28)이다. 앱은 빈 임시 설정 폴더(`DADB_CONFIG_DIR`)로 띄우고, 대화상자의 키체인 저장을 꺼서 사용자의 연결 목록과 키체인을 건드리지 않는다(#18). 결과와 캡처는 `target/measure/ime-<시각>/`에 둔다. 캡처는 저장소에 넣지 않는다(앱 창 주변이 함께 찍힐 수 있다).

`-Connect`를 주면 측정 모드 연결로 띄워, 연결 패널의 측정 연결 행에 연결됨 점(접근성 이름 `측정 연결 연결됨`)이 붙을 때까지 기다린다(#25). C9는 연결된 상태에서 실행한 SQL을 `-Container`의 `pg_stat_activity`로 확인하고, C10은 자동완성 메뉴가 열린 채 한글 Enter를 확인한다([IME 체크리스트](ime_checklist.md) "자동완성과 한글").

## 6.3 자동완성 후보 만들기 시간

```powershell
cargo test -p dadb-app --release -- --ignored ten_thousand_relations_suggest_time --nocapture
```

관계 1만 개(`t00001`의 열 20개)인 저장소에서 키 한 번의 후보 만들기(`completion_items::suggest`)를 20회 재고 중앙값과 최대를 출력한다. `SELECT * FROM t|`(관계 1만 개가 모두 맞음)와 `SELECT c| FROM t00001`(열과 키워드) 두 경우다. 후보는 UI 스레드에서 키마다 만들므로 한 프레임(16 ms)보다 훨씬 작아야 한다. #25에서 각각 중앙값 1.4 ms, 34 µs였다.

## 6.4 `main`과 비교

```powershell
# main의 실행 파일은 2절의 방법으로 만든다. 스크롤은 측정용 빌드(-BaseProbe, -BranchProbe)도 필요하다.
pwsh scripts/run_in_child.ps1 -JobTimeoutSeconds 7200 scripts/compare_perf.ps1 `
  -Base target/measure-main/dadb-app.exe -Branch target/measure-branch/dadb-app.exe `
  -Metrics startup,memory -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure
```

두 실행 파일을 번갈아 재고 지표마다 표 한 줄로 견준다. `-Metrics`는 `startup`, `memory`, `cancel`, `scroll`을 쉼표로 나눠 준다. 묶음(`-Rounds`, 기본 4)마다 먼저 재는 쪽을 바꾼다. 뒤에 잰 쪽이 늘 유리하거나 PC가 바빠지는 영향이 한쪽에 몰리는 것을 막는다.

| 비교 | 뜻 | 할 일 |
|---|---|---|
| 같다 | 브랜치의 중앙값이 `main`보다 5% 넘게 크지 않다 | 통과 |
| 더 잰다 | 5% 넘게 크지만 두 쪽의 값 범위가 겹친다 | `-Rounds`를 늘려 다시 잰다 |
| 나빠짐 | 5% 넘게 크고 범위가 겹치지 않는다 | 판정 실패. 멈추고 원인을 찾는다 |
| 비교 불가 | 한쪽에 재지 못한 회가 있다(앱이 죽음, 시간 초과 등). 스크롤은 창 크기나 측정 형식(v4, v5)이 달라도 그렇다 | 출력의 이유를 보고 다시 잰다. 잰 회만으로 견주면 실패한 쪽이 좋아 보일 수 있다 |
| 참고 | 보이기만 하는 값이다 | 아래를 본다 |

- **스크롤을 2560×1440으로 재려면 자식 세션이 그보다 커야 한다.** 기본은 1920×1080이고, 들어가지 않는 창은 Windows가 줄인다(1920×1032). 재기 전에 `child_session.ps1 -Action Disconnect`로 끝낸 뒤 `child_session.ps1 -Width 2560 -Height 1600`으로 다시 연결한다. 다시 붙을 때 Windows 비밀번호가 필요할 수 있으니 작업지시자가 자리에 있을 때 한다. 실제 크기가 요청과 다르면 스크립트가 알린다.
- 나빠졌는지는 콜드 스타트, 대기 메모리, 스크롤 S1·S2의 작업 중앙값으로만 정한다. 다음은 같은 실행 파일끼리 재도 5% 넘게 흔들려 **참고**로 보이기만 한다.
  - 스크롤 S3과 16.7 ms를 넘은 프레임의 비율. 이것까지 판정에 넣으면 #30의 값으로 같은 실행 파일끼리 견줘도 절반 넘게 "같다"가 나오지 않는다.
  - 쿼리 취소의 두 시간. 화면 갱신 간격(자식 세션은 약 31 ms)과 서버 확인 간격(20 ms)만큼 흔들린다. 취소는 목표로만 판정한다.
- 5%는 #30에서 같은 실행 파일의 스크롤 회별 값이 2~5% 흔들린 것을 보고 정했다.
- 스크롤은 한 번에 `-Rounds 2`까지만 준다. 한 묶음이 약 45분이고 도우미의 제한 시간은 길어야 2시간이라, 기본 4묶음은 표를 내기 전에 끊긴다(#115).
- **스크롤이 "더 잰다"로 나오면 한 회씩 번갈아 다시 잰다**: `-Rounds 6 -ScrollRuns 1 -Windows <그 크기>`(1280×800이면 약 1시간). PC가 느린 때와 빠른 때를 분 단위로 오가면 세 회씩 몰아 잴 때 느린 때가 한쪽에 몰린다. #152에서 그렇게 S2가 +28%로 나왔는데, 두 실행 파일 모두 한 회 안에서 2.5 ms와 4.2 ms를 오갔고 한 회씩 번갈아 재니 -5.5%였다.
- 목표를 넘은 묶음이 있으면 표 아래에 적고, 종료 코드는 참고를 뺀 모두가 "같다"이고 목표도 지켰을 때만 0이다.
- 같은 실행 파일을 `-Base`와 `-Branch`에 주면 그때 이 PC에서 값이 얼마나 흔들리는지 볼 수 있다.
- 스크립트의 시험은 `scripts/tests/test_measure.ps1`(측정과 비교)과 `scripts/tests/test_child.ps1`(자식 세션)이다. 앱과 자식 세션 없이 돈다. 스크립트를 고치면 돌린다.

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

`main`과 비교한 것은 `compare_perf.ps1`이 낸 표를 단계 보고서나 PR 설명에 그대로 붙이고, 기기와 세션(원래, 자식), 커밋을 적는다. 하나만 잰 것은 아래 표로 적는다.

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
| 쿼리 취소 | 다음 프레임 ms와 문구, 서버 멈춤 최대·중앙값 ms, 연결 유지, 판정 |
| 한글 입력 | 대상 × 케이스 통과 수, 캡처로 본 1·5번 판정 |

**자식 세션에서 잰 `main`의 값**(2026-12-20, `852bd22`, #45). 값이 어느 정도인지 어림하는 데만 쓴다. 판정은 같은 때에 번갈아 잰 `main`으로 한다.

| 지표 | 값 |
|---|---|
| 콜드 스타트 | 247 ms |
| 대기 메모리(연결함) | 99.8 MB |
| 스크롤 작업 중앙값 1280×800 | S1 5.8 ms, S2 5.6 ms |
| 스크롤 작업 중앙값 1920×1032 | S1 7.2 ms, S2 6.7 ms |
