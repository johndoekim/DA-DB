---
kind: guide
status: active
canonical: mydocs/manual/child_session.md
last_verified: 2026-12-21
---

# 자식 세션에서 UI 확인과 성능 측정 돌리기

UI를 조작하는 확인 스크립트(`check_ime.ps1`, `check_cancel.ps1`), AI의 화면 확인(`capture_app.ps1`), [성능 측정](perf_measurement.md)을 **Windows 자식 세션(child session)** 에서 돌리는 방법이다.

그동안 작업지시자는 원래 세션에서 PC를 그대로 쓴다. 메인 PC를 잠그고 자리를 비워도 돈다. 만든 과정과 확인 결과는 [Task #43](../plans/task_43.md)에 있다.

## 1. 무엇인가

- **자식 세션**은 지금 로그인한 사용자로 하나 더 여는 루프백 원격 데스크톱 세션이다. 원래 세션을 끊지 않고 키보드, 마우스, 포커스, 화면을 따로 쓴다. Windows 11 Pro 기본 기능이고, Power Automate의 PiP가 같은 기능을 쓴다.
- 일반 원격 데스크톱 루프백(localhost 접속)은 쓸 수 없다. Windows 11 Pro는 대화형 세션을 하나만 허용해서 원래 세션이 끊긴다.

| 파일 | 하는 일 |
|---|---|
| `scripts/child_session.ps1` | 설치와 되돌리기(관리자), 연결기(자식 세션 연결 창과 알림 영역 아이콘) |
| `scripts/screen_agent.ps1` | 자식 세션 안의 도우미. 작업 폴더의 작업을 실행한다. `-Setup`이 사용자 폴더에 복사해 로그온 때 띄운다 |
| `scripts/run_in_child.ps1` | 스크립트를 자식 세션에 보내고, 출력과 종료 코드를 그대로 돌려준다 |
| `scripts/capture_app.ps1` | 앱을 띄워 요소를 누르고 앱 창을 PNG로 찍는다 |

## 2. 설치와 되돌리기

관리자 PowerShell에서 한 번 실행한다.

```powershell
pwsh scripts/child_session.ps1 -Setup
```

- 자식 세션을 켠다(`WTSEnableChildSessions`).
- `HKCU\Software\Microsoft\Terminal Server Client`의 `RemoteDesktop_SuppressWhenMinimized`를 2로 둔다. 연결 창을 최소화하거나 메인 PC를 잠가도 자식 세션 화면이 계속 그려지게 하는 원격 데스크톱 클라이언트 설정이다. 일반 원격 데스크톱 연결에도 적용되지만 해는 없다.
- 도우미를 `%LOCALAPPDATA%\DA-DB\child-session\`에 복사하고, 작업 스케줄러 `\DA-DB\screen-agent`(로그온 트리거)에 등록한다.
- 바꾸기 전 값은 같은 폴더의 `setup.json`에 적는다.
- `screen_agent.ps1`을 고친 뒤에는 `-Setup`을 다시 돌려 복사본을 바꾸고, 연결기 메뉴의 "다시 시작"을 누른다. `run_in_child.ps1`은 복사본이 저장소와 다르면 경고한다.

외부에서 들어오는 원격 데스크톱(`fDenyTSConnections`)은 켜지 않는다. 자식 세션은 그것 없이 된다.

되돌리기도 관리자 PowerShell에서 한다.

```powershell
pwsh scripts/child_session.ps1 -Remove
```

- 연결기를 끝내고, 자식 세션을 로그아웃하고, 작업 스케줄러 작업과 도우미 폴더를 지운다.
- 자식 세션 설정과 레지스트리 두 값(`RemoteDesktop_SuppressWhenMinimized`, `fDenyChildConnections`)은 `setup.json`대로 설치 전 값으로 되돌린다. 설치한 적이 없으면(작업 스케줄러 작업도 `setup.json`도 없으면) 건드리지 않는다.
- 원격 데스크톱 서비스가 스스로 만든 관리 항목(인증서 등)은 그대로 둔다.

## 3. 연결과 로그인

```powershell
pwsh scripts/child_session.ps1          # 연결기를 띄우고 바로 끝난다
```

`run_in_child.ps1`도 연결기가 없으면 띄우므로, 보통은 따로 실행하지 않아도 된다.

1. 주 모니터 가운데에 "DA-DB 자식 세션" 창이 뜬다.
2. 로그인한다.
   - 자식 세션을 켠 뒤 처음에는 창 안에 Windows 로그인 화면이 나온다. Windows 비밀번호로 로그인한다.
   - 끊긴 세션에 다시 붙을 때는 "Windows 보안" 창이 뜨기도 한다. 뜨면 입력한다. 입력할 때까지 연결이 기다린다.
   - 그 밖에는 대개 저절로 로그인되거나 붙는다(보통 몇 초, 길게는 1분 남짓). 세션을 새로 만들 때도 끊긴 세션에 다시 붙을 때도, 저절로 된 때(2026-12-08~13)와 비밀번호가 필요했던 때(2026-12-19~20)가 있다. 필요했던 때에는 Windows에 PIN으로 로그인해 있었다. 넘겨줄 비밀번호가 없어서 묻는 것으로 보이지만 확인하지는 못했다.
   - **다시 붙은 세션이 잠겨 있을 수 있다**(#45). 연결 창이 잠금 화면을 보인 채 남는다. 창에서 Windows 비밀번호로 풀면 이어진다. 풀면 도우미와 연결기가 저절로 다시 이어져, 따로 다시 시작하지 않아도 된다(#30에서 확인). 그래서 측정하는 동안에는 연결을 끊었다 붙이지 않는다.
   - **로그인 화면은 약 37초 동안 입력이 없으면 Windows가 닫는다**(#45). 연결 창에 안내가 나오면 창을 눌러 다시 연결하고 35초 안에 로그인한다.
3. 도우미가 확인되면 창이 최소화되고, 작업 표시줄 오른쪽 알림 영역에 아이콘만 남는다.

자식 세션 안에도 사용자의 시작 프로그램(카카오톡, PowerToys 등)이 한 번 더 뜬다. 확인 스크립트는 앱을 맨 앞으로 가져와서 영향받지 않는다.

**알림 영역 메뉴**(아이콘 오른쪽 클릭). 같은 동작을 명령으로도 부를 수 있다: `pwsh scripts/child_session.ps1 -Action <이름>`

| 메뉴 | `-Action` | 하는 일 |
|---|---|---|
| 보기 | `Show` | 연결 창을 보이고 맨 앞으로 가져온다. 자식 세션 화면을 직접 볼 때 쓴다 |
| 숨기기 | `Hide` | 연결 창을 최소화한다. 창의 닫기 단추도 숨기기다 |
| 다시 시작(로그아웃 뒤 새로 로그인) | `Restart` | 자식 세션을 로그아웃하고 새로 로그인한다. 도우미가 죽었거나 새 도우미를 띄울 때, 연결이 끊겼을 때 쓴다. 연결 중에 눌러도 된다 |
| 자식 세션 로그아웃 | `Logoff` | 자식 세션을 로그아웃하고 연결기를 끝낸다. 메모리를 돌려받는다. 끝내기 뒤처럼 연결기가 없어도 `-Action Logoff`는 된다 |
| 끝내기(연결만 끊기) | `Disconnect` | 연결만 끊는다. 자식 세션과 도우미는 남아, 다음 연결 때 바로 붙는다 |

## 4. 확인 스크립트 돌리기

스크립트를 직접 돌릴 때와 같이 쓴다.

```powershell
cargo build --release -p dadb-app
pwsh scripts/run_in_child.ps1 scripts/check_ime.ps1
pwsh scripts/run_in_child.ps1 scripts/check_ime.ps1 -Targets 'SQL 에디터'
pwsh scripts/run_in_child.ps1 -JobTimeoutSeconds 600 scripts/check_cancel.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure
```

```
run_in_child.ps1 [-JobTimeoutSeconds <10~7200, 기본 1800>] [-LoginWaitSeconds <10~1800, 기본 300>] <스크립트.ps1> [인자...]
```

- **인자 전달**
  - `run_in_child.ps1`의 옵션은 **스크립트 경로 앞**에만 둔다.
  - 경로 뒤의 인자는 하나도 해석하지 않고 문자열 그대로 넘긴다. `-Debug`, `-Verbose`, `-TimeoutSeconds` 등 어떤 이름도 가로채지 않는다.
  - 배열 인자(`-Targets 'a','b'`)는 한 문자열로 넘어간다. 대상 스크립트를 `pwsh -File`로 직접 돌릴 때와 같다.
- **입력은 묻지 않는다.** 대상 스크립트는 `-NonInteractive`로 돈다. 입력을 물으면(빠진 필수 인자, `Read-Host` 등) 기다리지 않고 실패한다.
- **출력과 결과**: 출력은 자식 세션에서 나오는 대로 따라 보인다. 결과 파일과 캡처는 스크립트가 원래 쓰는 곳(`target/measure/…`)에 생긴다.
- **순서**: 작업은 한 번에 하나씩 돈다. 앞 작업이 있으면 "앞 작업 N개를 기다린다"를 출력하고 기다린다.
- **보내기가 먼저 끝나면 작업도 끝난다.** 터미널을 닫거나 프로세스를 끝내면, 도우미가 그 작업을 버리거나(아직 시작 전) 끝낸다(도는 중). 아무도 보지 않는 작업이 남지 않게 하려는 것이다.
- **AI가 부를 때**: 도구의 명령 제한 시간을 작업보다 길게 준다(`check_ime.ps1` 전체가 약 2분). 제한 시간에 보내기가 끝나면 작업도 끝난다.
- **환경 변수**: 작업은 도우미의 환경 변수(자식 세션에 로그인할 때의 값)로 돈다. 보내는 쪽의 `$env:`는 넘어가지 않는다. 로그인 뒤에 바꾼 PATH 등은 "다시 시작" 뒤에 반영된다.
- **비밀번호**: 인자에 든 테스트 컨테이너 비밀번호는 작업 파일에 잠깐 들어간다. 도우미는 작업 파일을 읽는 즉시 지운다. 두 스크립트는 인자를 출력하거나 기록하지 않는다.

**종료 코드**

| 코드 | 뜻 |
|---|---|
| 스크립트의 코드 | 스크립트가 끝난 대로 |
| 1 | 스크립트가 실패했거나(스크립트의 코드), 도우미가 작업을 처리하다 오류가 났다 |
| 2 | 쓸 수 없다: 사용법 오류, 설치 안 됨, 연결 끊김, 로그인 대기 시간 초과, 도우미가 응답하지 않음, 도우미가 작업을 잃음, 자식 세션 안에서 실행함 |
| 124 | 제한 시간(`-JobTimeoutSeconds`)을 넘겨 도우미가 프로세스 트리를 끝냈다 |
| 125 | 작업 파일 오류: `.ps1`이 아니거나 스크립트·폴더가 없다 |
| 130 | Ctrl+C로 멈췄거나 작업이 취소됐다 |

Ctrl+C로 멈추면 시작하지 않은 작업은 지우고, 도는 작업은 도우미가 끝낸다. 입력이 콘솔이 아니면(파이프로 부름) Ctrl+C를 받지 못해 종료 코드가 0으로 나올 수 있다.

## 5. AI의 화면 확인

UI를 고친 뒤 화면을 확인하는 흐름이다. 앱 창이 사용자 화면에 뜨지 않는다.

1. 코드를 고친다.
2. `cargo build --release -p dadb-app`
3. `pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1 [-Invoke '<이름>|<이름>'] [-Connect … -Password …] -Name <이름>`
4. 마지막 줄의 PNG(`target/screen/<시각>/<이름>.png`)를 읽고 판정한다.

- `-Invoke`는 UI Automation 접근성 이름이다. 같은 폴더의 `elements.txt`에 창 안의 이름 있는 요소가 있다.
  - `key:`로 시작하는 단계는 키를 보낸다(`key:ctrl+home`, `key:ctrl+enter`, `key:ctrl+pageup`, `key:ctrl+space`, `key:period`로 `.`, #65, `key:f7`처럼 F1~F12, #66). 에디터에서 실행하려면 먼저 `SQL 에디터`를 눌러 포커스를 준다(누른 자리로 커서가 옮겨진다). 앱 창이 맨 앞이 아니면 키를 보내지 않고 실패한다.
  - `append:`로 시작하는 단계는 임시 설정 폴더 안의 그 파일 끝에 ASCII 주석 한 줄을 붙인다(`append:files\shared.sql`, #81). 다른 프로그램이 열린 파일을 바꾼 상황을 만든다. 앱은 탭을 고를 때 파일을 보므로 다른 탭을 눌렀다가 돌아온다.
  - `rclick:`로 시작하는 단계는 그 이름의 요소를 마우스 오른쪽 단추로 누르고(`rclick:orders`, 오른쪽 클릭 메뉴), `dclick:`은 왼쪽 단추로 두 번 누른다(#68). `sclick:`은 Shift를 누른 채 왼쪽 단추로 한 번 누른다(결과 표 범위 선택, #82). 메뉴 항목은 이어서 이름으로 누른다(`rclick:orders|이름 넣기`). 하위 메뉴는 부모 항목을 누르면 열린다(`rclick:orders|SQL 넣기|INSERT`).
  - 이름은 그대로 견주고 `|`로 단계를 나눈다. 이름에 `|`가 든 요소(SQL 머리가 이름인 결과 탭 등)는 누를 수 없으니 시드 SQL에 `||` 대신 `concat()`을 쓴다. 메뉴 항목과 다른 요소가 같은 이름이면(연결 고르기 메뉴의 연결과 연결 패널의 행) 다른 요소가 눌릴 수 있다. 그때는 메뉴를 연 뒤 `key:down|key:enter`로 고른다.
  - `-Connect`의 측정 연결은 앱이 처음 고른 편집 탭에만 붙는다. 다른 탭은 `새 SQL 2|연결 없음|wait:800|key:down|key:down|key:enter`처럼 연결을 골라 쓴다.
  - `clipboard` 단계는 그때 클립보드에 든 글을 출력한다(#68). 앱이 복사한 글을 다른 프로그램이 읽는지 본다.
  - `save:`로 시작하는 단계는 앱이 띄운 OS 저장 창의 파일 이름 칸에 그 경로를 넣고 [저장]을 누른다(`save:C:\out\rows.csv`, #83). 절대 경로이고 아직 없는 파일이어야 한다(덮어쓰기 확인 창을 피한다). 저장 창의 칸과 단추는 UI Automation 패턴이 없어 창 메시지(`WM_SETTEXT`, `BM_CLICK`)로 다룬다. 칸을 찾지 못하면 저장 창의 요소 목록을 출력한다.
  - `until:`로 시작하는 단계는 이름에 그 글이 든 요소가 나타날 때까지 최대 180초 기다린다(`until:내보냈습니다`, #83). 파일 쓰기처럼 오래 걸리는 일이 끝나기를 기다린다. 상태 줄 글은 이름이 그 글인 요소다.
- `-Seed <폴더>`는 그 폴더의 파일을 앱의 임시 설정 폴더에 복사하고 띄운다. 연결 목록과 작업 공간 SQL을 미리 넣는다. `.toml` 파일의 `{{CONFIG_DIR}}`은 임시 설정 폴더 경로로 바뀐다(TOML 작은따옴표 문자열 안에만 쓴다).
  - `scripts/fixtures/theme_seed`: 운영 태그를 단 SQLite 연결(`운영 확인`, 비밀번호가 필요 없다)과 문법 강조·위험 SQL 확인용 SQL(#60)
  - `scripts/fixtures/tabs_seed`: 같은 연결과 에디터 탭 셋(`새 SQL 1`, 바뀐 파일 탭 `report.sql`, 깨끗한 파일 탭 `daily.sql`). 탭 1의 첫 문장은 몇 초 걸리는 SQLite 쿼리라 다른 탭 실행 중 알림을 볼 수 있다(#61)
  - `scripts/fixtures/history_seed`: 실행 기록 13개(연결 셋, 결과 종류마다. 마지막 줄은 시각이 앞선 롤백된 커밋이라 목록의 시각 순서를 본다)와 SQLite 연결(`로컬 확인`)(#64). `-Invoke '기록'`으로 기록 창을 연다. 검색은 `기록|기록 검색|key:o|key:r|…`로 검색칸을 눌러 친다
  - `scripts/fixtures/commit_seed`: 수동 커밋으로 저장한 운영 SQLite 연결(`운영 확인`)과 쓰기 두 문장(#63). `key:ctrl+a|key:ctrl+enter`로 실행하면 트랜잭션이 열리고, `커밋`·`롤백`을 누르거나 `key:ctrl+shift+c`·`key:ctrl+shift+r`로 끝낸다
  - `scripts/fixtures/value_seed`: 빈 SQLite 연결(`값 확인`)과 값 패널 확인용 SQL 둘(#66). 첫 문장은 40행에 JSON 글자·바이트·NULL·빈 문자열, 둘째 문장은 8번째 행에 큰 값(약 3.6 MB 한 줄 글자, 70,000바이트)이다. `'값 확인|연결|SQL 에디터|key:ctrl+home|key:ctrl+enter|wait:1500|쿼리 결과|key:left|key:f7'`로 첫 문장을 실행하고 표 가운데 셀(8번째 행)의 왼쪽 셀을 골라 값 패널을 연다. 둘째 문장은 `key:ctrl+end`로 실행한다. `key:shift+f7`은 `행` 탭이다
  - `scripts/fixtures/files_seed`: 파일 탭 셋과 최근 목록(#81). 탭 1 `korean.sql`은 CP949 파일(에디터 위 줄의 `CP949`), 탭 2 `shared.sql`은 고친 내용이 있는 탭, 탭 3 `other.sql`은 깨끗한 탭이다. `-Invoke '파일 메뉴|최근 파일'`로 최근 파일 메뉴를, `'shared.sql ●|append:files\shared.sql|other.sql|shared.sql ●'`로 다른 프로그램의 변경 알림과 `다시 읽기`를, `'shared.sql ●|wait:800|append:files\shared.sql|key:ctrl+s'`로 덮어쓸지 묻는 창(#118)을 본다
  - `scripts/fixtures/extras_seed`: 연결 없이 작업 공간 탭 둘(#82). `-Connect`(PostgreSQL)와 함께 쓴다. 탭 1의 첫 문장은 2,500행 조회라 첫 묶음 뒤에 행이 남는다. `'SQL 에디터|key:ctrl+home|key:ctrl+enter|wait:2000|Sort by id|wait:800|서버에서 정렬'`로 받은 행 정렬 뒤 서버 정렬을, `'…|wait:2000|사용자 2|sclick:user4@example.com|key:shift+down|key:ctrl+c|wait:800|clipboard'`로 범위 복사를, `'…|Sort by id|wait:800|고정|wait:800|SQL 에디터|key:ctrl+end|key:ctrl+enter'`로 고정 탭과 끝 문장의 `COPY … csv, HEADER` 결과를 본다. 탭 2는 10만 행 `COPY`, 행마다 10 ms 자는 `COPY`(1.5초 뒤 `취소`), `SELECT 1`(취소 뒤 연결 확인)이다
  - `scripts/fixtures/results_seed`: 연결 없이 작업 공간 SQL 하나(#76). SQL Server에 `-Driver sqlserver -Connect`로 붙어 쓴다. 첫 문장은 변수가 묶는 한 문장이 결과 셋을 낸다. `'SQL 에디터|key:ctrl+home|key:ctrl+enter|wait:2000'`로 탭 `1-1`~`1-3`을, `'SQL 에디터|key:ctrl+end|key:ctrl+enter|wait:2000'`로 첫 결과 뒤에 문장의 나머지를 기다리는 상태 줄을 본다
  - `scripts/fixtures/filter_seed`: 연결 없이 작업 공간 SQL 하나(#67). PostgreSQL에 수·글자·NULL·`timetz` 열 200행을 만든다. `-Connect`와 함께 `'SQL 에디터|key:ctrl+home|key:ctrl+enter|wait:1500|rclick:쿼리 결과|이 값 빼고'`로 셀 메뉴에서 거르고 필터 줄과 칩을 본다
  - `scripts/fixtures/export_seed`: 연결 없이 작업 공간 탭 둘(#83). `-Connect`(PostgreSQL)와 함께 쓴다. 탭 2(`새 SQL 2`)는 `export_src`(한글, 큰따옴표·쉼표·줄바꿈이 든 글자, 수, `timestamptz`, 참거짓, 10행마다 NULL, 바이트열이 든 10만 행)를 만드는 문장이라 먼저 한 번 실행한다. 탭 1의 첫 문장은 그 테이블 조회, 끝 문장은 행마다 0.5 ms 자는 10만 행 조회(취소 확인)다. `'SQL 에디터|key:ctrl+home|key:ctrl+enter|wait:2000|내보내기|저장 위치 고르기…|save:C:\out\rows.csv|until:내보냈습니다'`로 내보내기 창을 거쳐 저장한다. 형식과 범위는 상자를 눌러 연 뒤 `key:down`·`key:enter`로 고른다(펼친 목록의 항목은 UI Automation에 보이지 않는다)
  - `scripts/fixtures/tree_seed`: 같은 SQLite 파일(`tree.db`, `tree.sql`로 만들었다)에 연결 둘과 탭 둘(#68). `트리 운영`은 읽기 전용·운영 태그, `트리 쓰기`는 쓸 수 있다. DB에는 제약·인덱스(식 인덱스 포함)·트리거(한글 이름 포함)가 든 테이블, `WITHOUT ROWID` 테이블, `INSTEAD OF` 트리거가 든 뷰가 있다. `'트리 운영|연결|wait:1500|orders|key:right|wait:800|인덱스|key:right'`로 폴더를 펼친다. 탭 2(`새 SQL 2`)의 `CREATE TABLE refunds …`를 `트리 쓰기`로 실행한 뒤 `트리 운영`의 `main`을 새로고침하면 새 테이블이 보인다(`'트리 운영|연결|wait:1500|새 SQL 2|트리 쓰기|연결|wait:1500|SQL 에디터|key:ctrl+home|key:ctrl+enter|wait:1500|rclick:main|새로고침'`)
  - `scripts/fixtures/completion_seed`: 연결 없이 작업 공간 SQL 하나(#84). `-Connect`(PostgreSQL)와 함께 쓴다. 2~8번째 줄은 자동완성 자리(식, `::`, `CAST(… AS`, 열 정의, 사용자 함수, `FROM`, 대문자)이고, 줄 끝 `;` 앞에서 마지막 글자를 치거나 Ctrl+Space를 누른다. 3번째 줄(`1::tim`)은 친 단어가 후보(`TIME`)와 같아지지 않게 Ctrl+Space로 띄운다. `'SQL 에디터|key:ctrl+home|key:down|key:end|key:left|key:u|wait:800'`로 2번째 줄에 `u`를 친다. 사용자 함수 줄(6번째)은 DB에 `add_one(integer)`이 있어야 한다. 설정 창은 `'설정|입력할 때 자동으로 표시|키워드 대소문자|wait:400|key:down|key:down|key:enter|wait:400|설정 저장'`처럼 항목을 누르고 `설정 저장`(창의 [저장] 읽는 이름)으로 저장한다
  - `scripts/fixtures/edit_seed`: 빈 SQLite DB에 쓰기 연결(`편집 확인`)과, 기본 키가 있는 `items`(5행)를 만들고 읽는 SQL(#71). `'편집 확인|연결|SQL 에디터|key:ctrl+a|key:ctrl+enter|wait:2000|dclick:배|wait:1500|key:p|key:e|key:a|key:r|key:enter|wait:500|rclick:귤|행 지우기|wait:500|dclick:21|wait:1500'`로 칸을 고치고(`pear`), 행에 지울 표시를 하고, 다른 칸의 입력란을 연 채로 찍는다. 캡처마다 새 임시 폴더에 복사하므로 저장해도 남지 않는다
- 찍을 때의 메모리(Private Bytes, `measure_memory.ps1`의 판정 값과 같은 값)도 한 줄 출력한다(#64). 창을 연 상태를 한 번 볼 때 쓴다. 판정은 `measure_memory.ps1`로 한다.
- `-Theme light|dark`는 앱을 그 테마로 고정해 띄운다(`DADB_PROBE_THEME`). **자식 세션은 같은 사용자라 OS 설정(`HKCU`)을 원래 세션과 함께 쓴다.** 자식 세션에서 Windows의 밝게·어둡게를 바꾸면 작업지시자의 화면도 바뀌므로 이 옵션을 쓴다. 기본값 `os`는 OS 설정을 따른다.
- `-Language ko|en`은 앱의 언어를 고정한다(`DADB_PROBE_LANGUAGE`, #152). 기본값은 `ko`다. `en`이면 `-Invoke`의 이름도 영어로 준다(`'+ New'`). 글을 새로 쓰거나 너비가 정해진 자리를 고쳤으면 두 언어로 찍어 잘린 글이 없는지 본다.

```powershell
pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1 -Theme dark -Seed scripts/fixtures/theme_seed -Invoke '운영 확인|연결|SQL 에디터|key:ctrl+home|key:ctrl+enter' -Name dark-run
```
- 찍기는 `PrintWindow`로 앱 창만 찍는다. 다른 창이 끼지 않는다. 대화상자처럼 앱 창 안에 그려지는 것은 찍히지만, IME 후보창처럼 따로 뜨는 창은 찍히지 않는다.
- 더 복잡한 조작(글자 치기 등)이 필요하면 그때그때 스크립트를 써서 `run_in_child.ps1`로 보낸다.
- 화면 조작을 적는 시나리오 형식은 따로 두지 않는다(#43 작업지시자 결정).

## 6. 알려진 제약

- **화면을 약 32 Hz로만 갱신한다.** 원격 데스크톱이 그렇게 묶는다. 스크롤의 목표(놓친 화면 갱신)는 여기서 판정하지 않고 `main`과 견준다([성능 측정](perf_measurement.md) 1절, #45).
- **자식 세션은 하나뿐이고 잠글 수 없다.**
- **메모리**: 자식 세션에도 사용자의 시작 프로그램이 모두 한 번 더 떠서, 연결해 두는 동안 메모리를 약 1.5 GB(개인 메모리) 더 쓴다. 끝내기로 연결을 끊어도 남는다. 돌려받으려면 "자식 세션 로그아웃"을 쓴다.
- **화면 크기**: 1920×1080, 배율 100%.
  - 바꾸려면 연결기를 끝낸 뒤 `child_session.ps1 -Width <폭> -Height <높이>`로 직접 연결한다.
  - `run_in_child.ps1`이 연결기를 띄울 때나 연결기가 이미 떠 있을 때는 그대로다.
  - **2560×1440 창을 재려면 2560×1600으로 연결한다**(#30). 1920×1080 화면에는 그 창이 들어가지 않는다. `child_session.ps1 -Action Disconnect` 뒤 `child_session.ps1 -Width 2560 -Height 1600`. 자식 세션 안의 작업 영역이 2560×1552라 측정 창이 2560×1440 그대로 뜬다(원래 세션의 이 PC 화면에서는 2560×1392로 줄어든다). 크기를 바꾸려고 끊었다 붙이면 잠길 수 있으니 측정을 시작하기 전에 바꾼다.
- **작업 중에 연결을 끊으면** 화면이 필요한 스크립트는 실패로 끝난다("앱 창이 맨 앞이 아니다" 등). 도우미는 끊긴 세션에서도 돌고, `run_in_child.ps1`은 그 실패 코드를 돌려준다.
- **작업 중에 PC가 절전에 들어가면** 그 작업은 실패할 수 있다. 다시 돌린다.
- **로그인 직후 약 10초**는 화면이 아직 그려지지 않는다. `run_in_child.ps1`이 최대 30초 기다린다.

## 7. 문제 해결

| 증상 | 할 일 |
|---|---|
| "설치되어 있지 않다" | 관리자 PowerShell에서 `child_session.ps1 -Setup` |
| 연결이 진행되지 않는다 | 주 모니터에 "Windows 보안" 창이나 연결 창의 로그인 화면이 떠 있는지 본다. 알림 영역 메뉴의 "보기"로 연결 창을 띄워 본다 |
| "자식 세션 연결이 끊겨 있다" | 알림 영역 메뉴의 "다시 시작". 또는 끝내기 뒤 다시 실행한다 |
| 연결 창에 "로그인하지 않은 채 연결이 닫혔다" | 창을 누르고 35초 안에 로그인한다 |
| "자식 세션이 잠겨 있다" | 연결 창에서 Windows 비밀번호로 푼다 |
| "연결기가 끝났다" | `connector.log`를 본다(ActiveX를 만들지 못함 등) |
| "도우미가 작업을 가져간 뒤 결과를 남기지 않았다" | `agent.log`를 보고 다시 돌린다 |
| "도우미가 응답하지 않는다" | 알림 영역 메뉴의 "다시 시작". 도우미는 원래 세션에서 다시 띄울 수 없다(작업 스케줄러에서 직접 실행하면 원래 세션에서 떠서 바로 끝난다) |
| "도는 도우미가 저장소의 screen_agent.ps1과 다르다" | `child_session.ps1 -Setup`(관리자) 뒤 "다시 시작" |
| "자식 세션 화면이 그려지지 않는다" | 로그인 직후면 잠시 기다린다. 아니면 연결이 끊겼는지 본다(알림 영역 아이콘이 없으면 `child_session.ps1`로 다시 연결) |
| 끝내기나 `-Action`이 "응답하지 않는다" | "Windows 보안" 창이 떠 있으면 입력하거나 취소한다. 그 창이 닫힐 때까지 연결기가 기다린다 |

기록은 `%LOCALAPPDATA%\DA-DB\child-session\`의 `connector.log`(연결기), `agent.log`(도우미)에 있다. 비밀번호와 인자는 남기지 않는다.

## 8. 구조(고칠 때 참고)

- **도우미가 원래 세션에서 돌면 안 된다.** 로그온 트리거는 평소 로그인 때도 실행되기 때문이다. 그래서 다음 경우에는 바로 끝난다.
  - 원격 세션이 아니다(`SM_REMOTESESSION` 0).
  - 콘솔 세션이다.
  - `child.json`(연결기가 로그인 뒤 쓰는 자식 세션 번호와 연결기 pid)이 자기 세션을 가리키지 않는다.
- **`run_in_child.ps1`도 확인한다.** 하트비트의 세션이 `child.json`의 세션이고 자기 세션과 다를 때만 작업을 넣는다.
- **`%LOCALAPPDATA%\DA-DB\child-session\`**
  - `setup.json`: 설치 전 값
  - `child.json`
  - `connector.cmd`: `-Action` 명령
  - `connector.state`: 연결기 상태(`connecting`, `loginExpired`, `locked`, `waitAgent`, `ready`, `restarting`, `disconnected`). `run_in_child.ps1`이 연결 끊김을 알아본다.
  - `queue\agent.alive`: 하트비트. 2초마다 세션, pid, 도우미 해시, 시각, 실행 중인 작업, `display`(화면이 그려지는가)를 쓴다.
  - `queue\<id>.job|.log|.exit|.cancel`
- **작업 파일(`<id>.job`)**
  - 인자는 base64로 담는다. `ConvertFrom-Json`이 날짜처럼 생긴 문자열을 바꾸지 않게 하려는 것이다.
  - 보낸 쪽의 pid와 시작 시각을 담는다. 도우미는 보낸 쪽이 없으면 작업을 버리고, 실행 중에 사라지면 끝낸다.
  - 도우미는 가져간 작업에 어떤 경우에도 `.exit`를 남긴다. 보낸 쪽은 도우미가 작업을 가져간 뒤 10초 넘게 그 작업을 돌리지도 않고 결과도 없으면 "잃었다"로 끝낸다.
- **작업의 프로세스는 Windows의 작업 개체(Job Object)로 묶는다**(#45). 작업이 끝나거나 제한 시간을 넘기거나 도우미가 죽으면, 작업이 띄운 프로세스도 모두 끝난다.
- **시험**: `pwsh scripts/tests/test_child.ps1`. 가짜 도우미를 써서 자식 세션 없이 돈다. 스크립트를 고치면 돌린다.
- **연결 창을 숨기는 방법은 최소화와 위 레지스트리 값을 함께 쓰는 것이다.**
  - 다음 경우에는 원격 데스크톱이 자식 세션 화면을 그리지 않아 화면 캡처와 키 입력이 실패한다: 레지스트리 값 없이 최소화, 창 감추기, 다른 창에 가려짐.
  - 레지스트리 값이 없으면 메인 PC를 잠근 동안에도 그리지 않는다.
  - 화면 밖으로 옮기는 것은 한동안 됐지만 한 번 멈춘 일이 있어 쓰지 않는다(#43 1단계).
- **원격 데스크톱 ActiveX**: `MsTscAx.MsTscAx.<n>` 가운데 만들 수 있는 가장 높은 것을 쓴다. 이 PC에서는 `.13`이 레지스트리에 있지만 만들 수 없다. 자식 세션 연결은 `IMsRdpExtendedSettings`(`302D8188-0052-4807-806A-362B628F9AC5`)의 `ConnectToChildSession`으로 켠다.
