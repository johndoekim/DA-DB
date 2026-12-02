# Task #43 구현계획서: UI 자동 확인을 자식 세션에서 돌리기

| 항목 | 값 |
|---|---|
| 이슈 | #43 |
| 브랜치 | `task/43-child-session-ui-check` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_43.md](task_43.md) |
| 작성일 | 2026-12-02 |
| 승인 | 2026-12-02 (G2) |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외). 실행은 이 세션에서 직접 한다. 관리자 승인(UAC), 자식 세션 로그인, 원래 세션 잠그기처럼 작업지시자의 손이 필요한 확인은 그때 부탁한다.

**목표:** 연결기, 도우미, 보내기, 화면 찍기 스크립트를 만든다. `check_ime.ps1`, `check_cancel.ps1`, AI의 일회성 화면 확인을 자식 세션에서 돌려, 그동안 작업지시자가 PC를 그대로 쓰게 한다.

## 공통 제약

- **스크립트 형식**: PowerShell 7(`#Requires -Version 7.0`). 지금 스크립트들처럼 파일 하나에 필요한 C#을 `Add-Type`으로 넣는다. 공용 모듈은 만들지 않는다. 출력 문구는 한국어로 쓰고, 끝맺음은 지금 스크립트들과 같게 한다("…한다", "…없다").
- **파일과 이름**
  - 저장소: `scripts/child_session.ps1`(연결기), `scripts/screen_agent.ps1`(도우미 원본), `scripts/run_in_child.ps1`(보내기), `scripts/capture_app.ps1`(화면 찍기)
  - 저장소 밖 폴더 `$env:LOCALAPPDATA\DA-DB\child-session\`(아래에서 "도우미 폴더")
    - `screen_agent.ps1`: `-Setup`이 넣는 도우미 복사본
    - `setup.json`, `child.json`
    - `queue\`: `agent.alive`와 작업 파일들
  - 작업 스케줄러 작업: 경로 `\DA-DB\`, 이름 `screen-agent`
  - 뮤텍스: 연결기 `Local\DA-DB-child-session`, 도우미 `Local\DA-DB-screen-agent`
- **파일 형식**(UTF-8 JSON)
  - `setup.json`: `{ "childSessionsWereEnabled": false, "pwsh": "<pwsh.exe 경로>", "setupAt": "<UTC ISO>" }`
  - `child.json`: `{ "sessionId": 3, "parentSessionId": 1, "connectorPid": 1234, "width": 1920, "height": 1080, "connectedAt": "<UTC ISO>" }`. 연결기가 로그인을 확인한 뒤 쓰고, 끝날 때 지운다.
  - `queue\agent.alive`: `{ "sessionId": 3, "pid": 5678, "agentSha256": "<자기 파일 해시>", "time": "<UTC ISO>", "job": "<실행 중인 작업 id 또는 null>" }`. 2초마다 쓴다.
  - 작업 id: `yyyyMMdd-HHmmss-fff-<16진 8자리>`. 이름 순서가 넣은 순서다.
  - `queue\<id>.job`: `{ "script": "<.ps1 절대 경로>", "args": ["<문자열>", ...], "cwd": "<절대 경로>", "timeoutSeconds": 1800 }`
  - `queue\<id>.log`: 스크립트의 표준 출력과 표준 에러(UTF-8, 줄 단위로 바로 쓴다)
  - `queue\<id>.exit`: 종료 코드 한 줄. 임시 이름으로 쓴 뒤 이름을 바꿔, 읽는 쪽이 반쯤 쓴 파일을 보지 않게 한다.
  - `queue\<id>.cancel`: 보내기가 취소할 때 만든다.
- **종료 코드**
  - 보내기는 스크립트의 종료 코드를 그대로 돌려준다.
  - 도우미가 정하는 코드: `124` 제한 시간 초과, `125` 작업 파일 오류, `130` 취소
  - 보내기가 정하는 코드: `2` 도우미를 쓸 수 없음(설치 안 됨, 로그인 시간 초과, 자식 세션 안에서 실행)
- **인자 전달**
  - 보내기 스크립트는 남는 인자(`ValueFromRemainingArguments`)를 문자열 그대로 작업의 `args`에 넣는다. 도우미는 `ProcessStartInfo.ArgumentList`로 `pwsh -NoProfile -File <script> <args...>`를 실행한다. 그래서 `pwsh scripts/check_ime.ps1 …`과 똑같이 받는다(2026-12-02 실험으로 확인).
  - 보내기 스크립트 자신의 인자는 대상 스크립트와 겹치지 않는 이름을 쓴다: `-JobTimeoutSeconds`, `-LoginWaitSeconds`. `check_cancel.ps1`에 이미 `-TimeoutSeconds`가 있다.
- **비밀값**
  - 작업 파일에 테스트 컨테이너 비밀번호가 들어갈 수 있다. 도우미는 작업 파일을 읽은 즉시 지운다.
  - 도우미와 보내기는 인자를 출력하거나 로그에 쓰지 않는다. 스크립트 이름만 쓴다.
  - Windows 비밀번호는 어떤 파일에도 두지 않는다.
- **시스템 설정**
  - `-Setup`/`-Remove`만 시스템을 바꾼다.
  - `HKLM\SYSTEM\CurrentControlSet\Control\Terminal Server`의 `fDenyTSConnections`(지금 1)는 어느 단계에서도 바꾸지 않는다. 자식 세션이 이것을 요구하면 멈추고 묻는다.
- **자식 세션 화면**: 1920×1080, 배율 100%. `-Width`/`-Height`로 바꿀 수 있다(800~3840, 600~2160).
- **단계 커밋 전 로컬 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`. Rust 코드는 바꾸지 않지만 작업 절차 2절을 따른다.
- **커밋 메시지**: `Task #43: {N}단계 - {요약}`. 본문은 한국어로 쓰고 `Co-Authored-By` 줄로 끝낸다. 단계 보고서는 그 단계의 변경과 같은 커밋에 넣는다.
- **멈출 때**(수행계획서 4절)
  - 앱이 자식 세션에서 그려지지 않아 앱 코드를 고쳐야 할 때
  - `AxHost` 방식이 막혀 MsRdpEx로 바꿔야 할 때
  - `fDenyTSConnections`를 바꿔야 할 때
  - 도우미를 자식 세션에서 자동으로 띄울 방법이 없을 때

## 검토 시 주의할 점

1. **원래 세션에서 도우미가 돌면 안 된다.**
   - 작업 스케줄러의 로그온 트리거는 작업지시자가 평소에 로그인할 때도 실행된다. 이때 도우미가 하트비트를 쓰면, 보내기가 작업을 작업지시자의 화면에서 돌리게 된다. 이 작업이 막으려는 바로 그 상황이다.
   - 이중으로 막는다. 도우미는 원래 세션이면 하트비트를 쓰지 않고 끝난다. 보내기는 하트비트의 세션이 `child.json`의 세션과 같고 자기 세션과 다를 때만 작업을 넣는다.
   - 2단계 확인 5·6번에서 시험한다.
2. **보내기 스크립트와 대상 스크립트의 인자 이름이 겹치면 인자를 가로챈다.** 3단계 확인 2번에서 `-TimeoutSeconds`, 한글과 공백이 든 값, 스위치가 그대로 도착하는지 본다.
3. **작업 중에 자식 세션이 끊길 수 있다.** 연결기를 끝내거나, 원래 세션을 잠그는 경우 등이다. 보내기가 멈춘 채로 남으면 안 된다. 스크립트 실패나 제한 시간으로 끝나고 앱 프로세스가 남지 않아야 한다. 3단계 확인 7번.
4. **작업이 동시에 둘 들어올 수 있다.** 작업지시자와 AI, 또는 두 세션이 보내는 경우다. 앞 작업이 끝난 뒤 순서대로 돌아야 한다. 3단계 확인 5번.
5. **저장소의 도우미를 고치고 `-Setup`을 다시 돌리지 않으면 옛 복사본이 돈다.** 보내기가 해시를 비교해 알린다. 3단계 확인 6번.

---

## 1단계: 확인

**파일**
- 확인용 코드: `target/spike43/`(Git에 넣지 않는다. 2단계부터 다듬어 옮긴다)
- 보고서: `mydocs/working/task_43_stage1.md`

**확인용 코드**
- **연결기 최소판** `target/spike43/connector.ps1`
  - WinForms 창에 원격 데스크톱 ActiveX 컨트롤을 `AxHost`로 올린다.
  - CLSID는 하드코딩하지 않는다. 레지스트리의 버전 붙은 ProgID `MsTscAx.MsTscAx.<n>` 가운데 가장 높은 것에서 읽는다.
  - 설정: `Server = "localhost"`, `AdvancedSettings`의 `EnableCredSspSupport = true`, 화면 크기 1920×1080, `SmartSizing = true`. `IMsRdpExtendedSettings`의 `Property("ConnectToChildSession") = true`를 연결 전에 준다. 인터페이스 IID는 mstscax.dll의 형식 라이브러리에서 확인한다.
  - 이벤트를 받지 않는다. 1초마다 상태를 읽는다: `Connected` 속성, `WTSGetChildSessionId`, 그 세션의 `WTSConnectState`.
  - 확인용으로 상태 파일 `target/spike43/window-state.txt`(`visible`/`minimized`/`hidden`/`offscreen`)를 읽어 창 상태를 바꾼다.
- **도우미 최소판** `target/spike43/agent.ps1`: 하트비트를 쓰고, `target/spike43/jobs/*.ps1`을 하나씩 실행해 로그와 종료 코드를 남긴다.

- [ ] **1. 바꾸기 전 상태를 적는다.**
  - `WTSIsChildSessionsEnabled` 값
  - `Terminal Server` 키와 그 아래 `WinStations` 키의 값 목록(`reg export`를 `target/spike43/`에 둔다)
  - `query session` 출력
- [ ] **2. 자식 세션을 켠다**(관리자 승인 부탁): `WTSEnableChildSessions(true)`를 관리자 pwsh로 부른다.
  - 확인: `WTSIsChildSessionsEnabled`가 참이 된다.
  - 1번의 레지스트리와 비교해 바뀐 값을 적는다. `-Remove`가 되돌릴 대상이다. `fDenyTSConnections`가 그대로 1이어야 한다.
- [ ] **3. 도우미 자동 시작을 준비한다**: 임시 작업 스케줄러 작업 `\DA-DB\spike-agent`(로그온 트리거, 지금 사용자, 대화형)로 `agent.ps1`을 등록한다.
- [ ] **4. 연결하고 로그인한다**(작업지시자 로그인 부탁)
  - 확인: `query session`에 새 세션이 생기고, 그 ID가 `WTSGetChildSessionId` 값과 같다.
  - 확인: 원래 세션이 끊기지 않는다.
  - 로그인 방식(CredSSP 대화상자인지, 자식 세션 안의 로그인 화면인지)과 걸린 시간을 적는다.
- [ ] **5. 자동 시작**
  - 확인: 하트비트의 세션 ID가 자식 세션 ID와 같다.
  - 되지 않으면 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`으로 다시 해 본다.
  - 둘 다 안 되면 작업지시자가 자식 세션 창에서 도우미를 손으로 띄워 나머지를 확인하고, 2단계 전에 멈추고 묻는다.
  - 원래 세션에서 `GetSystemMetrics(SM_REMOTESESSION)` 값을 적는다. 자식 세션에서도 이 값을 적는다. 2단계 도우미가 세션을 가리는 데 쓴다.
- [ ] **6. 앱이 그려지는지 본다.** 도우미로 release 앱을 띄우고 5초 뒤 창을 두 방식으로 찍는다.
  - 방식: `CopyFromScreen`(창 영역), `PrintWindow(PW_RENDERFULLCONTENT)`
  - 통과 기준: 창이 뜨고, PNG에 서로 다른 색이 100개 이상이며, AI가 PNG를 보고 연결 패널과 에디터를 알아본다.
- [ ] **7. 창 상태별로 찍기와 키 입력을 확인한다.** 상태 파일로 `visible`, `minimized`, `hidden`, `offscreen`을 차례로 둔다. 상태마다 다음을 한다.
  - 6번의 두 방식으로 찍는다.
  - `check_ime.ps1 -Targets 'SQL 에디터'`를 돌린다.
  - 표로 적는다. `minimized`가 실패하면 `HKCU\Software\Microsoft\Terminal Server Client`의 `RemoteDesktop_SuppressWhenMinimized = 2`로 한 번 더 본다.
  - 통과 기준: 숨긴 상태(`hidden`, `offscreen`, `minimized` 중 하나)에서 찍기와 `check_ime`가 모두 된다.
  - 어느 숨긴 상태도 안 되면, 창을 보이게 두되 작업 표시줄과 다른 창 뒤로 보내는 방식을 확인하고 보고한다.
- [ ] **8. 확인 스크립트 전체**(7번에서 고른 상태로)
  - `check_ime.ps1` 전체가 "모두 통과"한다.
  - `dadb-measure` 컨테이너를 띄우고 `docker ps`, `check_ime.ps1 -Connect …`, `check_cancel.ps1 -Connect …`를 돌린다(Docker를 쓸 수 있는가).
  - C1·C8·C10 캡처를 AI가 보고 조합 표시와 후보창이 보이는지 판정한다.
- [ ] **9. 원래 세션을 잠근다**(작업지시자 부탁). Win+L 뒤 1분 기다렸다가 다시 들어온다. 그동안의 하트비트, 자식 세션 상태(`query session`), 연결기 상태를 적는다. 잠근 동안 `check_ime -Targets 'SQL 에디터'`를 넣어 결과를 적는다.
- [ ] **10. 연결기를 끝냈다가 다시 띄운다.**
  - 자식 세션이 끊김 상태로 남는지 본다.
  - 다시 연결할 때 같은 세션으로 돌아가는지, 로그인을 다시 하는지 본다.
  - 도우미가 계속 살아 있는지 본다.
- [ ] **11. 되돌린다.**
  - 임시 작업 `\DA-DB\spike-agent`와 Run 키 항목을 지운다.
  - 자식 세션 로그아웃(`logoff <ID>`), 자식 세션 끄기(`WTSEnableChildSessions(false)`)를 한다.
  - 레지스트리가 1번과 같아졌는지 비교한다. 2단계의 `-Setup`이 원래 상태(꺼져 있었음)를 기록하게 하려는 것이다.
- [ ] **12. 로컬 확인**: 공통 제약의 세 명령
- [ ] **13. 단계 보고서**에 적을 것
  - 1~11번 결과
  - 2단계부터 쓸 결정: 숨기는 방법, 찍는 방법, 자동 시작 방법, 세션을 가리는 조건, 로그인 방식
  - ActiveX를 올린 방법(CLSID를 찾는 법, 인터페이스 정의)
  - `check_ime.ps1`에서 고칠 곳(있으면)
- [ ] **14. 커밋**: `Task #43: 1단계 - 자식 세션 확인`
- [ ] **15. G3**

---

## 2단계: 연결기와 설치

**파일**
- 생성: `scripts/child_session.ps1`, `scripts/screen_agent.ps1`(이 단계에서는 하트비트와 세션 확인만)
- 보고서: `mydocs/working/task_43_stage2.md`

**인터페이스**
- `child_session.ps1`
  - 인자 없음: 연결기를 숨은 pwsh 프로세스로 따로 띄우고 바로 끝난다. 출력은 "자식 세션 연결 창에서 로그인한다"이다. 이미 떠 있으면(뮤텍스) "이미 연결되어 있다"를 출력하고 0으로 끝난다.
  - `-Width`, `-Height`
  - `-Setup`(관리자): 관리자가 아니면 "관리자 PowerShell에서 다시 실행한다"를 출력하고 1로 끝난다. 아무것도 바꾸지 않는다.
    - 다음을 한다.
      - `setup.json`이 없을 때만 지금의 `WTSIsChildSessionsEnabled`를 `childSessionsWereEnabled`에 적는다.
      - 자식 세션을 켠다.
      - 도우미 폴더를 만들고 `scripts/screen_agent.ps1`을 복사한다.
      - 작업 스케줄러 작업을 등록하거나 갱신한다: 로그온 트리거, 지금 사용자, 대화형, 실행 시간 제한 없음. 실행은 `<pwsh> -NoProfile -WindowStyle Hidden -File <도우미 폴더>\screen_agent.ps1`
    - 다시 돌려도 오류가 나지 않는다. 복사본은 새로 덮는다.
  - `-Remove`(관리자): 작업을 지우고, `childSessionsWereEnabled`가 거짓이면 자식 세션을 끄고, 도우미 폴더를 지운다. 없는 것은 건너뛴다.
  - 내부용 `-Run`: 실제 연결기 창과 메시지 루프. 사용자는 쓰지 않는다.
- 연결기(`-Run`)
  - 1단계의 연결 방식을 쓴다.
  - 로그인을 확인하면 `child.json`을 쓰고, 하트비트의 `sessionId`가 자식 세션과 같아지면 1단계에서 고른 방법으로 창을 숨긴다.
  - 알림 영역 아이콘의 메뉴
    - 보기, 숨기기
    - 다시 시작: 자식 세션을 로그아웃하고 다시 연결한다. 도우미가 죽었을 때 쓴다.
    - 끝내기: `child.json`을 지우고 연결을 끊는다.
  - 연결이 끊기면 창을 보이고 아이콘 풍선으로 알린다.
- `screen_agent.ps1`(이 단계)
  - 시작하면 세션을 가린다.
    - 1단계에서 확인한 `SM_REMOTESESSION` 조건으로 원래 세션이면 바로 0으로 끝난다.
    - 아니면 `child.json`을 최대 60초 기다린다. `sessionId`가 자기 세션과 같고, `connectorPid` 프로세스가 살아 있고, 그 프로세스의 세션이 자기 세션과 달라야 한다. 아니면 0으로 끝난다.
  - 뮤텍스로 세션당 하나만 돈다.
  - 2초마다 `agent.alive`를 쓴다. 루프의 예외는 잡아서 다음 회로 넘어간다.

- [ ] **1. 위 인터페이스대로 두 스크립트를 쓴다.** 1단계의 확인용 코드를 다듬어 옮긴다.
- [ ] **2. 관리자가 아닐 때**: 일반 pwsh에서 `pwsh scripts/child_session.ps1 -Setup`
  - 기대: 관리자 안내 문구와 종료 코드 1. 작업 스케줄러, 도우미 폴더, `WTSIsChildSessionsEnabled`가 그대로다.
- [ ] **3. 설치**(관리자 승인 부탁): `-Setup`
  - 기대: `setup.json`의 `childSessionsWereEnabled`가 `false`, 자식 세션이 켜짐, 작업 `\DA-DB\screen-agent`가 있음, 복사본의 해시가 원본과 같음.
  - 한 번 더 돌리면 오류 없이 같은 상태이고 `childSessionsWereEnabled`도 그대로 `false`다.
- [ ] **4. 연결**(작업지시자 로그인 부탁): `pwsh scripts/child_session.ps1`
  - 기대: 터미널이 바로 돌아온다. 로그인 뒤 `child.json`이 생기고, 하트비트의 세션이 자식 세션이고, 창이 숨는다.
  - 다시 실행하면 "이미 연결되어 있다"를 출력한다. `fDenyTSConnections`는 1이다.
- [ ] **5. 원래 세션에서 도우미를 직접 돌린다**(검토 시 주의할 점 1번)
  - `pwsh -NoProfile -File $env:LOCALAPPDATA\DA-DB\child-session\screen_agent.ps1`
  - 기대: 1초 안에 0으로 끝나고, `agent.alive`의 `pid`와 `sessionId`가 자식 세션의 도우미 그대로다.
- [ ] **6. 남은 `child.json`이 원래 세션을 가리켜도 도우미가 돌지 않는다.**
  - 연결기를 끝낸 뒤 `child.json`을 손으로 만든다. `sessionId`는 원래 세션 ID, `connectorPid`는 지금 pwsh의 PID로 한다.
  - 5번처럼 도우미를 돌린다. 기대: 0으로 끝나고 하트비트를 쓰지 않는다. 확인한 뒤 그 파일을 지운다.
- [ ] **7. 메뉴**
  - 보기와 숨기기가 창을 바꾼다.
  - 끝내기를 누르면 연결기 프로세스가 끝나고 `child.json`이 지워지며, `query session`에서 자식 세션이 끊김 상태다.
  - 다시 연결하면 같은 세션 ID로 돌아온다(1단계 10번 결과와 같아야 한다).
  - 다시 시작을 누르면 새 세션 ID로 로그인한 뒤 하트비트가 새 세션에서 온다.
- [ ] **8. 되돌리기**(관리자 승인 부탁)
  - `-Remove` 기대: 작업이 없고, 자식 세션이 꺼지고, 도우미 폴더가 없다. `Terminal Server` 레지스트리가 1단계 1번과 같다.
  - `-Remove`를 한 번 더 돌려도 오류가 없다.
  - 이어서 `-Setup`을 다시 하고 연결한다(3단계 준비).
- [ ] **9. 로컬 확인**: 공통 제약의 세 명령
- [ ] **10. 단계 보고서**: 2~8번 결과
- [ ] **11. 커밋**: `Task #43: 2단계 - 연결기와 설치`
- [ ] **12. G3**

---

## 3단계: 작업 실행과 보내기

**파일**
- 수정: `scripts/screen_agent.ps1`(작업 실행)
- 생성: `scripts/run_in_child.ps1`
- 수정(1단계에서 필요가 드러났을 때만): `scripts/check_ime.ps1`. 원래 세션에서도 지금처럼 돌아야 한다.
- 확인용 스크립트(커밋하지 않는다): `target/spike43/echo_args.ps1`(받은 인자를 한 줄에 하나씩 `[…]`로 출력하고 `exit 7`), `target/spike43/sleep.ps1`(`Start-Sleep 600`)
- 보고서: `mydocs/working/task_43_stage3.md`

**인터페이스**
- `screen_agent.ps1`(더하는 것)
  - 0.5초마다 `queue\*.job`의 이름이 가장 앞선 것을 `.running`으로 이름을 바꿔 가져온다. 이름 바꾸기가 실패하면 건너뛴다.
  - 읽고 바로 지운다. 확인할 것: `script`가 있는 `.ps1` 파일, `cwd`가 있는 폴더, `timeoutSeconds`가 10~7200. 틀리면 `.log`에 이유를 쓰고 `.exit`에 125를 쓴다.
  - 실행: `pwsh -NoProfile -File script args...`, 작업 폴더는 `cwd`. 표준 출력과 에러는 UTF-8로 `.log`에 한 줄씩 바로 쓴다(한글이 깨지면 안 된다).
  - 실행 중에 `.cancel`이 생기면 프로세스 트리를 끝내고(`Process.Kill($true)`) 130을 쓴다. 제한 시간을 넘기면 같은 방식으로 124를 쓴다.
  - 하트비트의 `job`에 실행 중인 id를 쓴다.
  - 시작할 때 하루 넘은 `.log`/`.exit`/`.cancel`을 지운다.
- `run_in_child.ps1`
  - `param([Parameter(Mandatory, Position = 0)] [string]$Script, [ValidateRange(10, 7200)] [int]$JobTimeoutSeconds = 1800, [ValidateRange(10, 1800)] [int]$LoginWaitSeconds = 300, [Parameter(ValueFromRemainingArguments)] [string[]]$ScriptArgs)`
  - 순서
    1. `$Script`를 지금 폴더 기준 절대 경로로 푼다. 자기 세션이 `child.json`의 `sessionId`와 같으면 "자식 세션 안에서는 쓸 수 없다"를 출력하고 2로 끝난다.
    2. 도우미가 있는지 본다. 조건은 셋이다. `agent.alive`가 10초 안에 쓰였고, 세션이 `child.json`의 세션과 같고, 그 세션이 자기 세션과 다르다.
       - 없고 연결기도 없으면 연결기를 띄우고 "자식 세션 연결 창에서 로그인한다(최대 N초 기다린다)"를 출력한다.
       - `$LoginWaitSeconds` 안에 생기지 않으면 2로 끝난다.
       - 도우미 폴더가 없으면 "먼저 `child_session.ps1 -Setup`"을 출력하고 2로 끝난다.
    3. 하트비트의 `agentSha256`이 저장소 `scripts/screen_agent.ps1`의 해시와 다르면 경고만 출력한다: "도우미가 저장소 버전과 다르다. -Setup을 다시 돌리고 연결기 메뉴의 다시 시작을 누른다".
    4. 작업 파일을 넣는다. 임시 이름으로 쓴 뒤 `.job`으로 이름을 바꾼다. 앞에 작업이 있으면 "앞 작업 N개를 기다린다"를 출력한다.
    5. 이렇게 출력한다.
       - 시작할 때: `[자식 세션 <ID>] <스크립트 이름> 실행`
       - 실행 중: `.log`를 따라 출력한다.
       - `.exit`가 생기면: `[자식 세션] 종료 코드 <n>`을 출력하고 `.log`/`.exit`를 지운 뒤 그 코드로 끝난다.
    6. Ctrl+C로 끝나면 `finally`에서 `.cancel`을 만든다. 아직 시작하지 않은 작업이면 `.job`을 지운다.
    7. 기다리는 동안 하트비트가 30초 넘게 끊기면 "도우미가 응답하지 않는다"를 출력하고 2로 끝난다.

- [ ] **1. 위 인터페이스대로 고치고 만든다.** `-Setup`을 다시 돌려 복사본을 바꾸고, 연결기 메뉴의 다시 시작으로 새 도우미를 띄운다.
- [ ] **2. 인자 전달**(검토 시 주의할 점 2번)
  - `pwsh scripts/run_in_child.ps1 target/spike43/echo_args.ps1 -TimeoutSeconds 60 -Targets 'SQL 에디터' -Flag -Connect 'u@h:1/db'`
  - 기대: 줄이 `[-TimeoutSeconds] [60] [-Targets] [SQL 에디터] [-Flag] [-Connect] [u@h:1/db]` 순서로 나오고 한글이 깨지지 않으며, 종료 코드가 7이다.
  - 작업이 끝난 뒤 `queue\`에 `.job`/`.log`/`.exit`가 남지 않는다.
- [ ] **3. 작업 파일 오류**: 없는 경로, `.txt` 파일, `-JobTimeoutSeconds 5`
  - 앞의 두 경우 기대: 종료 코드 125와 이유
  - 마지막 경우 기대: 매개변수 검증 오류(보내기에서 거른다)
- [ ] **4. 시간 초과와 취소**
  - `run_in_child.ps1 target/spike43/sleep.ps1 -JobTimeoutSeconds 10`. 기대: 약 10초 뒤 124. 자식 세션에 그 pwsh가 남지 않는다(`Get-Process pwsh`의 `SessionId`로 본다).
  - 실행 중인 작업에 `.cancel`을 손으로 만든다. 기대: 130.
  - 보내기의 Ctrl+C는 작업지시자에게 터미널에서 한 번 눌러 달라고 부탁한다. 어려우면 보고서에 "코드로만 확인"이라고 적는다.
- [ ] **5. 동시에 둘**(검토 시 주의할 점 4번): `sleep.ps1 -JobTimeoutSeconds 15`를 두 터미널에서 거의 동시에 보낸다.
  - 기대: 두 번째가 "앞 작업 1개를 기다린다"를 출력하고, 첫 번째가 끝난 뒤 시작하며, 둘 다 124로 끝난다.
- [ ] **6. 옛 복사본**(검토 시 주의할 점 5번): 저장소의 `screen_agent.ps1` 끝에 빈 줄을 하나 더한 채 `echo_args.ps1`을 보낸다.
  - 기대: 경고가 나오고 작업은 돈다. 빈 줄은 되돌린다.
- [ ] **7. 작업 중 끊김**(검토 시 주의할 점 3번): `check_ime.ps1`을 보내고 C2쯤에서 연결기 메뉴의 끝내기를 누른다(AI가 연결기 프로세스를 끝내는 것으로 대신해도 된다).
  - 기대: 보내기가 멈춘 채로 남지 않고 0이 아닌 코드로 끝난다. 자식 세션에 `dadb-app`이 남지 않는다.
  - 끊긴 뒤에도 하트비트가 이어지면 스크립트 실패로 끝난다. 하트비트가 끊기면 보내기 순서 7번(30초)에 따라 2를 돌려준다. 어느 쪽이었는지 적는다.
  - 다시 연결해 둔다.
- [ ] **8. 확인 스크립트**(`cargo build --release -p dadb-app` 뒤)
  - `pwsh scripts/run_in_child.ps1 scripts/check_ime.ps1`이 "모두 통과"와 종료 코드 0으로 끝난다.
  - `dadb-measure` 컨테이너를 띄우고 다음 둘을 돌린다. 둘 다 통과한다.
    - `check_ime.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure`
    - `check_cancel.ps1`(같은 연결)
  - C1·C8·C10 캡처를 AI가 보고 판정한다.
- [ ] **9. 합격 기준: PC를 쓰는 동안**
  - 작업지시자에게 `check_ime.ps1`(연결 안 함)을 도는 동안 평소처럼 PC를 써 달라고 부탁한다. 다른 창에 글자 치기, 마우스 움직이기 등이다.
  - 기대: 결과가 8번과 같고, 작업지시자의 입력이 자식 세션의 앱에 들어가지 않으며, 자식 세션의 키가 작업지시자의 창에 들어가지 않는다.
- [ ] **10. 원래 세션에서는 지금처럼**: `pwsh scripts/check_ime.ps1 -Targets 'SQL 에디터'`가 지금처럼 통과한다. `check_ime.ps1`을 고쳤을 때만 한다.
- [ ] **11. 로컬 확인**: 공통 제약의 세 명령
- [ ] **12. 단계 보고서**: 2~10번 결과, `check_ime.ps1`을 고쳤다면 고친 곳과 이유
- [ ] **13. 커밋**: `Task #43: 3단계 - 작업 실행과 보내기`
- [ ] **14. G3**

---

## 4단계: 화면 찍기

**파일**
- 생성: `scripts/capture_app.ps1`
- 보고서: `mydocs/working/task_43_stage4.md`

**인터페이스**
- `param([string]$Exe = 'target/release/dadb-app.exe', [string[]]$Invoke = @(), [ValidateRange(0, 60)] [int]$WaitSeconds = 2, [ValidateRange(800, 3840)] [int]$Width = 1600, [ValidateRange(600, 2160)] [int]$Height = 1000, [string]$Name = 'app', <check_ime.ps1과 같은 -Connect, -Password, -Tls>)`
  - `-Exe` 경로는 다른 스크립트와 같은 규칙으로 푼다. 직접 준 상대 경로는 지금 폴더 기준, 기본값은 저장소 기준이다.
  - `-Invoke`의 각 값은 `|`로도 나눈다. `-File`로는 배열을 넘길 수 없어서, 보내기로 넘길 때는 `-Invoke '+ 새 연결|TLS'`로 쓴다.
- 앱 띄우기는 `check_ime.ps1`과 같다.
  - 빈 임시 설정 폴더(`DADB_CONFIG_DIR`)를 쓰고 `DADB_NO_ERROR_BOX=1`을 준다. 측정 환경변수는 지운다.
  - `-Connect`를 주면 측정 연결이 `● 측정 연결`이 될 때까지 기다린다.
- 순서
  1. 창을 `-Width`×`-Height`로 맞춘다.
  2. `-Invoke`의 이름을 차례로 누른다. 누르기는 `check_ime.ps1`의 `Invoke-Element`와 같다. 못 찾으면 0이 아닌 코드로 끝난다.
  3. `-WaitSeconds` 기다린다.
  4. 1단계에서 고른 방식으로 앱 창을 찍는다. 서로 다른 색이 100개 미만이면 전체 화면으로 다시 찍고 그 사실을 출력한다.
  5. 앱을 끝낸다.
- 결과는 `target/screen/<yyyyMMdd-HHmmss>/`에 둔다.
  - `<Name>.png`
  - `elements.txt`: 창 안의 이름 있는 요소. 줄마다 `컨트롤 형식<탭>이름<탭>사각형`이다.
  - 마지막 줄에 PNG 절대 경로를 출력한다.

- [ ] **1. 위 인터페이스대로 쓴다.**
- [ ] **2. 기본**: `pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1`
  - 기대: 종료 코드 0, PNG가 1600×1000이다. AI가 PNG를 보고 연결 패널과 에디터를 알아본다. `elements.txt`에 `+ 새 연결`이 있다.
- [ ] **3. 누르기**: `… capture_app.ps1 -Invoke '+ 새 연결' -Name dialog`
  - 기대: PNG에 새 연결 대화상자가 보이고, `elements.txt`에 `연결 이름`이 있다.
  - `-Invoke '없는 이름'`이면 이름을 밝힌 오류와 0이 아닌 코드로 끝나고 앱이 남지 않는다.
- [ ] **4. 연결한 화면**: `… -Connect … -Password … -Name connected`
  - 기대: 스키마 트리가 보인다.
- [ ] **5. 일회성 확인 흐름을 끝까지 한 번 돈다.**
  1. 앱 코드에 눈에 보이는 임시 변경을 넣는다. 예: 상태 줄 문구 끝에 `(확인)`
  2. release 빌드 → 3번 명령 → PNG에서 변경을 찾는다.
  3. 변경을 되돌리고 `git diff`에 남지 않았는지 본다.
  - 걸린 시간(빌드 제외)을 적는다.
- [ ] **6. 로컬 확인**: 공통 제약의 세 명령
- [ ] **7. 단계 보고서**: 2~5번 결과(캡처는 `target/`에 두고 저장소에 넣지 않는다)
- [ ] **8. 커밋**: `Task #43: 4단계 - 화면 찍기`
- [ ] **9. G3**

---

## 5단계: 문서

**파일**
- 생성: `mydocs/manual/child_session.md`(front matter: `kind: guide`, `status: active`, 정본은 자기 경로)
- 수정: `CLAUDE.md`, `mydocs/manual/perf_measurement.md`, `mydocs/README.md`
- 보고서: `mydocs/working/task_43_stage5.md`

- [ ] **1. 안내서** `child_session.md`
  - 무엇이고 왜 쓰는가: 수행계획서 1절 요약
  - 처음 설치: `-Setup`, 관리자 승인
  - 연결과 로그인: 부팅마다 한 번, 1단계에서 본 로그인 방식
  - 쓰는 법
    - `run_in_child.ps1` 예: `check_ime`, `check_cancel`, `capture_app`
    - 종료 코드 표
    - 비밀번호를 다루는 방식
  - AI의 일회성 확인 흐름: 고침 → release 빌드 → `capture_app` → PNG 판정
  - 알려진 제약
    - 1단계 결과(잠금, 끊김, 숨기기)
    - 자식 세션은 하나뿐이다.
    - 화면은 1920×1080이다.
    - **성능 측정은 자식 세션에서 하지 않는다**: 그리는 경로가 달라서다. 나중에 따로 이슈를 잡는다.
  - 문제 해결: 도우미가 응답하지 않을 때(다시 시작), 옛 복사본 경고, 로그인 대기 시간 초과
  - 되돌리기: `-Remove`
- [ ] **2. CLAUDE.md**
  - 9절 명령어 블록에 세 줄을 더한다: `child_session.ps1 [-Setup|-Remove]`, `run_in_child.ps1 <스크립트> [인자...]`, `capture_app.ps1 [-Invoke …]`
  - 10절 표에 한 줄을 더한다: "UI를 자동으로 확인하거나 앱 화면을 찍어 볼 때 → `child_session.md`"
- [ ] **3. 성능 측정 안내서**
  - 6.1·6.2절: 자식 세션에서 돌리는 명령 한 줄씩
  - 2절 측정 조건: "콜드 스타트, 대기 메모리, 스크롤은 자식 세션에서 재지 않는다(그리는 경로가 다르다)"
  - `last_verified`를 바꾼다.
- [ ] **4. 문서 목록**: `mydocs/README.md`에 안내서를 등록한다.
- [ ] **5. 남은 문구 확인**
  - `CLAUDE.md`와 `mydocs/manual`에서 "사용자 입력이 3초", "PC를 쓰지", "check_ime" 언급이 새 방식과 어긋나지 않는지 본다.
  - 고친 링크가 열리는지 본다.
- [ ] **6. 로컬 확인**: 공통 제약의 세 명령
- [ ] **7. 단계 보고서**: 고친 문서와 위치
- [ ] **8. 커밋**: `Task #43: 5단계 - 문서`
- [ ] **9. G3**

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 새 검토자(서브에이전트)가 브랜치 전체(`main..task/43-child-session-ui-check`)를 검토한다. 고칠 것은 `Task #43: 최종 검토 반영 - {요약}`으로 고치고, 미룰 것은 최종 보고서에 남긴다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_43_report.md`
  - 결과 요약, 계획 대비 변경 사항, 단계별 확인 결과
  - 성능: 앱 코드를 바꾸지 않아 재지 않았다는 점
  - 남은 일
    - 성능 측정을 자식 세션으로 옮기기(후속 이슈 번호)
    - 자식 세션 안의 UI 조작 MCP 서버(UFO² 검토에서 나온 생각, 필요할 때)
- [ ] **3. 커밋**: `Task #43: 최종 보고서`
- [ ] **4. G4 게이트에서 멈추고 승인을 요청한다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **5. push와 PR 생성**: PR 템플릿을 따르고 `closes #43`으로 끝낸다.
- [ ] **6. G5**: PR 머리 커밋의 CI가 통과했는지 확인한 뒤 멈추고 머지 승인을 요청한다.
- [ ] **7. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
