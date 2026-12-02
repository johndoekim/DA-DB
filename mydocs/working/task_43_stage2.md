# Task #43 2단계 보고서: 연결기와 설치

| 항목 | 값 |
|---|---|
| 이슈 | #43 |
| 브랜치 | `task/43-child-session-ui-check` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_43.md](../plans/task_43.md) |
| 구현계획서 | [task_43_impl.md](../plans/task_43_impl.md) |
| 작성일 | 2026-12-02 |
| 승인 | 2026-12-02 (G3) |

## 1. 한 일

**`scripts/child_session.ps1`(연결기와 설치)**
- `-Setup`(관리자)
  - 자식 세션을 켜고, `RemoteDesktop_SuppressWhenMinimized`를 2로 둔다.
  - 도우미를 `%LOCALAPPDATA%\DA-DB\child-session\`에 복사하고, 작업 스케줄러 `\DA-DB\screen-agent`(로그온 트리거, 대화형, 제한 권한, 실행 시간 제한 없음)에 등록한다.
  - 처음 돌 때만 `setup.json`에 원래 값을 적는다: `childSessionsWereEnabled`, `denyChildConnectionsExisted`, `suppressWhenMinimizedBefore`, `pwsh`, `setupAt`.
- `-Remove`(관리자)
  - 연결기 프로세스를 끝내고, 자식 세션이 있으면 로그아웃하고, 작업을 지운다.
  - `setup.json`대로 자식 세션 설정과 레지스트리 두 값을 되돌리고, 도우미 폴더를 지운다.
- 인자 없음: 설치 상태(`setup.json`, 자식 세션 켜짐, 레지스트리 값 2)를 확인하고, 연결기를 숨은 pwsh로 따로 띄운 뒤 바로 끝난다. 이미 떠 있으면(뮤텍스 `Local\DA-DB-child-session`) "이미 연결되어 있다"를 출력한다.
- 연결기(`-Run`)
  - 1단계에서 확인한 방식으로 원격 데스크톱 ActiveX를 올린다. 창은 작업 표시줄 단추 없이 주 모니터 가운데에 뜬다.
  - 1초마다 상태를 읽어 다음 순서로 간다.
    1. 로그인을 확인하면 `child.json`을 쓴다.
    2. 도우미 하트비트가 오면 최소화한다(`SW_SHOWMINNOACTIVE`).
  - 연결이 끊기면 창을 보이고 알림 풍선을 띄운다.
  - 알림 영역 아이콘의 메뉴: 보기, 숨기기, 다시 시작(로그아웃 뒤 새로 로그인), 자식 세션 로그아웃, 끝내기(연결만 끊기). 창의 닫기 단추는 숨기기다.
- `-Action Show|Hide|Restart|Logoff|Disconnect`: 떠 있는 연결기에 메뉴와 같은 동작을 시킨다. 명령 파일(`connector.cmd`)로 전한다.

**`scripts/screen_agent.ps1`(도우미, 이 단계에서는 하트비트까지)**
- 세션을 가린다: 원격 세션이 아니거나 콘솔 세션이면 끝난다. 그다음 `child.json`이 자기 세션을 가리키고 그 연결기가 다른 세션에서 살아 있을 때까지 최대 60초 기다린다.
- 뮤텍스 `Local\DA-DB-screen-agent`로 세션당 하나만 돈다.
- 2초마다 `queue\agent.alive`를 쓴다: `sessionId`, `pid`, `agentSha256`, `time`, `job`, `display`

## 2. 계획과 달라진 점

| 무엇 | 계획 | 한 것 | 이유 |
|---|---|---|---|
| `-Action` 인자 | 없음 | 메뉴 동작을 명령으로도 부른다 | 확인을 스크립트로 하고, 3단계 보내기와 안내서가 쓸 수 있다 |
| 메뉴 | 보기, 숨기기, 다시 시작, 끝내기 | "자식 세션 로그아웃"을 더했다 | 1단계 G3에서 작업지시자가 가안을 골랐다 |
| `setup.json` | 자식 세션 원래 값만 | `denyChildConnectionsExisted`, `suppressWhenMinimizedBefore`를 더했다 | 1단계 결과(레지스트리 값과 원래 상태 되돌리기) |
| 하트비트 | 세션, pid, 해시, 시각, job | `display`(화면이 그려지는가)를 더했다 | 1단계의 출력 멈춤을 보내기가 알아채게 한다. 이 단계에서는 최소화 상태의 출력 유지를 확인하는 데 썼다 |
| 숨기기 | 1단계에서 고른 방법 | 작업 표시줄 단추 없이 최소화 | Windows 기본 설정(`ARW_HIDE`)에서 최소화한 창은 그려지지 않는다. 최소화 위치를 화면 밖으로 정하는 코드는 Windows가 (-1,-1)로 바꿔 효과가 없어 뺐다 |
| 창 위치 | 정하지 않음 | 주 모니터 가운데 | 3.5절. 모니터가 셋이라 연결 창과 자격 증명 창이 사용자가 보지 않는 모니터에 떴다 |
| `-Remove`가 연결기를 찾는 법 | `child.json`의 pid | 프로세스 명령 줄(`child_session.ps1 … -Run`) | 로그인 전에는 `child.json`이 없다 |
| 남은 `child.json` 시험(7번) | 자식 세션의 `child.json` 확인을 시험 | 원래 세션에서는 첫 번째 확인(원격 세션 아님)에서 끝나, `child.json` 확인만 따로 시험하지는 못했다 | 원래 세션에서는 자식 세션 쪽 가림을 일으킬 방법이 없다. 결과(원래 세션에서는 돌지 않는다)는 같다 |

**잘못 짚었다가 되돌린 것: 연결 중 "항상 위"**
- 다시 붙기가 멈춘 원인을 처음에는 "가려진 창에서는 연결이 진행되지 않는다"로 보고, 연결하는 동안 창을 항상 위에 두었다.
- 실제 원인은 다른 모니터에 뜬 자격 증명 창이었다(3.5절). 항상 위는 오히려 자격 증명 창을 가린다.
- 그래서 빼고, 처음에 맨 앞으로 한 번만 올린다.

**사고: 남은 명령 파일**
- 멈춘 연결기에 보낸 끝내기 명령이 처리되지 않고 남아, 다음에 뜬 연결기가 그 명령을 읽고 바로 끝났다.
- 두 군데를 고쳤다. 보내기가 응답을 못 받으면 자기가 쓴 명령 파일을 지운다. 연결기는 시작할 때 남은 명령 파일을 지운다.

## 3. 테스트와 확인 결과

### 3.1 관리자가 아닐 때, 설치 전(2번)

```
--- -Setup (관리자 아님)
관리자 PowerShell에서 다시 실행한다
exit=1
ChildEnabled=False task= root=False
--- 연결(설치 전)
먼저 관리자 PowerShell에서 pwsh scripts/child_session.ps1 -Setup을 실행한다
exit=1
--- -Action Show(연결기 없음)
연결기가 떠 있지 않다
exit=1
--- -Width 100
child_session.ps1: 매개 변수 'Width'에 대한 인수의 유효성을 검사할 수 없습니다. 100 인수가 허용되는 최소 범위인 800보다 작습니다. …
exit=1
```

### 3.2 설치(3번)

관리자로 `-Setup`을 두 번 이어서 돌렸다.

```
== Setup 15:01:13
before: ChildEnabled=False fDenyChildConnections=1 fDenyTSConnections=1 SuppressWhenMinimized= task= root=False
자식 세션: 켬
RemoteDesktop_SuppressWhenMinimized: 2
도우미: C:\Users\…\AppData\Local\DA-DB\child-session\screen_agent.ps1
작업 스케줄러: \DA-DB\screen-agent (로그온 트리거, …)
exit=0
after:  ChildEnabled=True fDenyChildConnections=0 fDenyTSConnections=1 SuppressWhenMinimized=2 task=screen-agent root=True
setup.json: { "childSessionsWereEnabled": false, "denyChildConnectionsExisted": true, "suppressWhenMinimizedBefore": null, … }
== Setup 15:01:18
before: ChildEnabled=True fDenyChildConnections=0 fDenyTSConnections=1 SuppressWhenMinimized=2 task=screen-agent root=True
…
exit=0
after:  (같음), setup.json의 setupAt 그대로
repo agent hash = copy agent hash
task action: C:\Program Files\PowerShell\7\pwsh.exe -NoProfile -WindowStyle Hidden -File "…\child-session\screen_agent.ps1"
trigger: MSFT_TaskLogonTrigger, principal: Interactive Limited
```

`denyChildConnectionsExisted`가 `true`인 것은 1단계 되돌리기가 남긴 `fDenyChildConnections=1` 때문이다. 이 작업 전에는 값이 없었다.

### 3.3 연결(4번)

```
15:01:38.527 시작 pid=21840 MsTscAx.MsTscAx.12 {1DF7C823-…} 1920x1080
15:01:39.431 연결 요청
15:02:22.476 phase=connecting connected=1 child=3 state=-1 user=False
15:02:23.546 로그인 확인: 자식 세션 3
15:02:29.478 도우미 확인 pid=18692
15:02:30.444 phase=ready …
--- 다시 실행
이미 연결되어 있다
exit=0
fDenyTSConnections=1
```

작업지시자가 연결 창 안의 로그인 화면에서 로그인했다(42초).

### 3.4 원래 세션에서는 도우미가 돌지 않는다(5·6번, 검토 시 주의할 점 1번)

```
=== 원래 세션에서 도우미 직접 실행
exit=0 in 1779 ms
heartbeat unchanged: True
[17380] 원래 세션(세션 1, 원격 0, 콘솔 1)이라 끝낸다
=== 남은 child.json이 원래 세션을 가리킬 때(연결기를 끝낸 뒤 sessionId=1로 만든 파일)
exit=0 heartbeat unchanged: True
[8420] 원래 세션(세션 1, 원격 0, 콘솔 1)이라 끝낸다
=== 작업 스케줄러에서 작업을 직접 실행(Start-ScheduledTask)
[38672] 원래 세션(세션 1, 원격 0, 콘솔 1)이라 끝낸다
```

- 작업을 직접 실행하면 원래 세션에서 뜬다. 그래서 도우미가 죽었을 때 로그아웃 없이 자식 세션 안에 다시 띄울 방법은 없다. "다시 시작"이 그 길이다.
- 이 시험 때문에 세션 3의 도우미를 끝냈고, 아래 7번의 다시 시작으로 새 도우미를 띄웠다.

### 3.5 메뉴와 동작(7번)

**보기, 숨기기, 출력 유지**

```
after Show: fg is connector = True; iconic=False rect=(792,406)-(1768,985)
after Hide: iconic=True
display=True
```

**끝내기와 다시 연결**

| 언제 | 대상 | 결과 |
|---|---|---|
| 15:03:49 | 끝내기 | 연결기 끝, `child.json` 지움, 세션 3 `Disc` |
| 15:04:19 | 다시 연결(세션 3) | 자격 증명을 묻지 않고 5초 만에 붙음 |
| 15:04:29 | 다시 시작 | 세션 3 로그아웃 → 새 세션 4에 **4초 만에 자동 로그인** → 도우미 확인 |
| 15:06 / 15:11 | 다시 연결(세션 4) | "연결 중"에서 멈춤 |
| 15:23 | 다시 연결(세션 4, 고친 연결기) | 자격 증명 창이 7초에 뜸 → 작업지시자 입력 → 16초 만에 준비 |
| 15:24 | 알림 영역 메뉴(작업지시자): 보기, 숨기기, 자식 세션 로그아웃 | `로그아웃 4` → `끝: 로그아웃` → 연결기 종료, 세션 4 없음 |

15시 6분과 11분에 멈춘 원인은 다음과 같다.
- 원격 데스크톱 클라이언트가 Windows 자격 증명 창("Windows 보안", `CredentialUIBroker`)을 띄우고 입력을 기다렸다.
- 이 PC는 모니터가 셋이다(주 2560×1440, 오른쪽 1920×1080, 왼쪽 1707×1067). 연결 창이 오른쪽 모니터 (3032,226)에 떴고, 자격 증명 창도 그 가운데 (3292,360)에 떠서 작업지시자가 보지 못했다.
- 이 상태에서 보낸 끝내기는 자격 증명 창이 닫힐 때까지 끝나지 않았다.
- 연결 창을 주 모니터 가운데에 두도록 고친 뒤에는 자격 증명 창도 주 모니터에 떴다.

**로그인과 자격 증명 정리**(관찰)
- 자식 세션을 켠 뒤 첫 연결: 연결 창 안의 Windows 로그인 화면에서 입력한다(1단계 13:40, 이 단계 15:01).
- 그 뒤 새 세션 로그인(다시 시작 15:04, 재설치 뒤 15:25): 입력 없이 4~7초에 로그인된다.
- 끊긴 세션에 다시 붙기: 묻지 않을 때(세션 3)도 있고, 자격 증명 창이 뜰 때(세션 4)도 있다. 어느 경우에 묻는지는 확인하지 못했다.

**로그인 직후 출력**

새 세션에 로그인한 뒤 처음 몇 초는 `display=False`이고, 약 10초 뒤부터 `True`가 유지된다.

```
15:25:58 도우미 확인 → 15:26:01 display=False → 15:26:09~15:26:23 display=True
```

### 3.6 되돌리기와 재설치(8번)

관리자로 `-Remove`, `-Remove`, `-Setup`을 이어서 돌렸다. 첫 시도는 UAC가 취소되어 다시 했다.

```
== Remove 15:24:53
before: ChildEnabled=True fDenyChildConnections=0 fDenyTSConnections=1 SuppressWhenMinimized=2 task=screen-agent root=True
작업 스케줄러: \DA-DB\screen-agent 지움
자식 세션: 끔
레지스트리: 설치 전 값으로 되돌림
도우미 폴더: …\DA-DB\child-session 지움
exit=0
after:  ChildEnabled=False fDenyChildConnections=1 fDenyTSConnections=1 SuppressWhenMinimized= task= root=False
== Remove 15:25:11
설치 기록(setup.json)이 없어 자식 세션 설정과 레지스트리는 그대로 둔다
exit=0
after:  (같음)
== Setup 15:25:23
exit=0
after:  ChildEnabled=True fDenyChildConnections=0 fDenyTSConnections=1 SuppressWhenMinimized=2 task=screen-agent root=True
```

`-Remove` 뒤의 상태가 3.2절 설치 전(`before`)과 같다. 재설치한 뒤 연결하자 새 세션 5에 자동으로 로그인됐고(7초), 도우미가 떴다. 3단계는 이 연결로 시작한다.

### 3.7 로컬 확인

Rust 코드는 바꾸지 않았다.

```
fmt exit=0
clippy exit=0
test exit=0
results=18 passed=669 failed=0 ignored=9
```

두 스크립트는 PowerShell 파서로 문법 오류가 없음을 확인했다(`[Parser]::ParseFile`, 오류 0).

## 4. 피드백과 반영

- "화면이 안 떴는데 다시 보여줘": 연결 창이 오른쪽 모니터에 떠 있었다. 이를 계기로 주 모니터 가운데에 두도록 고쳤다.
- 작업지시자가 보낸 화면(연결 창 안에 자식 세션 바탕 화면과 PowerToys·CrossDevice 오류 창)으로 연결 상태를 확인했다.
- "1 보임 / 2 기억 안남": 오른쪽 모니터의 자격 증명 창을 작업지시자가 닫았다. 3시 7분의 연결이 입력으로 된 것인지는 알 수 없다.
- "방금 로그인했음": 15시 23분의 자격 증명 창에 입력했다.
- "1번 했음": 알림 영역 메뉴로 보기, 숨기기, 자식 세션 로그아웃을 했다. 메뉴로 한 보기와 숨기기는 기록이 남지 않아, 메뉴 동작도 기록하도록 고쳤다.

## 5. 다음 단계에 미치는 영향

- **보내기(`run_in_child.ps1`)**
  - 도우미 확인 뒤 `display`가 `True`가 될 때까지 최대 30초 기다렸다가 작업을 넣는다. 그래도 `False`면 "자식 세션 화면이 그려지지 않는다"고 알리고 넣는다(로그인 직후, 1단계의 출력 멈춤).
  - 연결기를 띄울 때는 "주 모니터의 연결 창이나 Windows 보안 창에 입력한다"고 출력한다.
- **도우미를 새로 띄우는 길**은 연결기의 다시 시작(로그아웃 뒤 자동 로그인)뿐이다. 3단계 1번(도우미 바꾸기)은 `-Setup`으로 복사본을 바꾼 뒤 `-Action Restart`로 한다. `-Setup`은 관리자가 필요하므로, 확인 중에는 복사본만 직접 덮어써도 된다(사용자 폴더).
- 하트비트의 `job`은 이제 `null`로 쓴다.
