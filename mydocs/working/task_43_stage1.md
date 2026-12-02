# Task #43 1단계 보고서: 자식 세션 확인

| 항목 | 값 |
|---|---|
| 이슈 | #43 |
| 브랜치 | `task/43-child-session-ui-check` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_43.md](../plans/task_43.md) |
| 구현계획서 | [task_43_impl.md](../plans/task_43_impl.md) |
| 작성일 | 2026-12-02 |
| 승인 | 2026-12-02 (G3, 끝내기는 가안) |

## 1. 한 일

수행계획서 4절의 위험을 확인용 코드로 하나씩 확인했다. 확인용 코드는 `target/spike43/`에 두었고 커밋하지 않는다(2단계부터 다듬어 옮긴다).

| 파일 | 하는 일 |
|---|---|
| `wts.ps1` | 자식 세션 API(`WTSIsChildSessionsEnabled`, `WTSEnableChildSessions`, `WTSGetChildSessionId`, `WTSQuerySessionInformation`), `GetSystemMetrics(SM_REMOTESESSION)` |
| `typelib.ps1` | mstscax.dll 형식 라이브러리에서 CLSID와 인터페이스 GUID를 찾는다 |
| `connector.ps1` | 연결기 최소판. WinForms `AxHost`로 원격 데스크톱 ActiveX를 올려 자식 세션에 연결하고, `window-state.txt`로 창 상태를 바꾼다 |
| `agent.ps1` | 도우미 최소판. 콘솔 세션이면 끝나고, 하트비트를 쓰고, `jobs\*.ps1`을 하나씩 실행한다 |
| `spike_setup.ps1` | 관리자: 자식 세션 켜기와 임시 작업 `\DA-DB\spike-agent` 등록, `-Undo`로 되돌리기 |
| `submit.ps1`, `capture.ps1`, `desktop_shot.ps1`, `render_check.ps1`, `timing.ps1`, `watch_parent.ps1`, `fg_watch.ps1` | 작업 넣기, 찍기 두 방식(`CopyFromScreen`, `PrintWindow`)과 색 수 세기, 시간별 찍기, 원래 세션 관찰, 자식 세션의 맨 앞 창 기록 |

## 2. 계획과 달라진 점

- **ActiveX 버전**: 계획은 "가장 높은 ProgID"였다. 이 PC(Windows 11 26100)에서는 `MsTscAx.MsTscAx.13`(MsRdpClient12)이 레지스트리에 있지만 만들 수 없다(`CLASS_E_CLASSNOTAVAILABLE`). 그래서 **만들 수 있는 것 가운데 가장 높은 것**(`.12`, CLSID `1DF7C823-…`)을 쓴다.
- **숨기는 방법: 최소화와 레지스트리 값.** 계획은 네 상태(보이기, 최소화, 숨김, 화면 밖)를 비교하는 것이었다. 비교해 보니 상태만으로는 되지 않았다. 원격 데스크톱 클라이언트 설정 `HKCU\Software\Microsoft\Terminal Server Client\RemoteDesktop_SuppressWhenMinimized = 2`를 **연결하기 전에** 켜 두고 최소화해야 출력이 유지된다(3.3절).
  - 이 값은 사용자의 일반 원격 데스크톱 클라이언트에도 적용된다. 최소화해도 화면을 계속 받는다는 뜻이라 해는 없다.
  - 그래도 시스템 설정이므로 2단계의 `-Setup`이 켜고 `-Remove`가 되돌린다. 원래 값은 `setup.json`에 적는다.
- **되돌린 뒤 레지스트리가 처음과 완전히 같지 않다**(3.6절).
  - `WTSEnableChildSessions(false)`는 `fDenyChildConnections`를 지우지 않고 1로 남긴다. 처음에는 값이 없었다. 2단계 `-Remove`는 처음에 없었으면 지운다.
  - 원격 데스크톱 서비스가 스스로 만든 관리 항목(인증서, `ClusterSettings`, `LastRemoteLogonTime`)은 그대로 둔다. 서비스가 관리하는 값이라 지우지 않는다.
- **더 확인한 것**
  - 자식 세션의 프로세스와 메모리(3.7절)
  - 앱이 쓰는 그래픽 드라이버(3.8절)
  - 원래 세션을 쓰는 동안 출력이 유지되는지(3.4절)
- **사고: 남아 있던 `dadb-measure` 컨테이너를 지웠다.**
  - 처음 연결 확인 때 이전 작업에서 남은, 멈춘 `dadb-measure` 컨테이너와 이름이 겹쳐 새 컨테이너가 뜨지 않았다.
  - 정리 명령(`docker rm -f dadb-measure`)이 그 컨테이너를 지웠다. 측정 안내서상 매번 만들고 지우는 테스트 컨테이너다.
  - 작업지시자에게 알렸다. 그 뒤 확인은 이름이 겹치지 않는 `dadb-measure-43`으로 했다.

## 3. 테스트와 확인 결과

### 3.1 바꾸기 전 상태와 자식 세션 켜기

```
ChildEnabled: False
SM_REMOTESESSION(console): 0
fDenyTSConnections    : 1
 SESSIONNAME   USERNAME   ID  STATE
 services                  0  Disc
>console       (사용자)    1  Active
```

관리자로 `WTSEnableChildSessions(true)`를 부른 뒤에는 `ChildEnabled: True`, `fDenyTSConnections`는 1 그대로였다. 레지스트리에 `fDenyChildConnections=0`과 원격 데스크톱 인증서 항목이 생겼다.

### 3.2 연결, 로그인, 도우미 자동 시작

```
13:40:38.375 Connect() called
13:40:39.423 Connected=2 childId=-1 connectState=-2 user=
13:40:50.401 Connected=1 childId=2 connectState=-1 user=
13:40:52.408 Connected=1 childId=2 connectState=0 user=(사용자)
13:40:58     도우미 시작: session=2 console=1 SM_REMOTESESSION=1
```

- **로그인 방식**: 연결 창 안에 Windows 로그인 화면이 나오고, 작업지시자가 거기서 비밀번호를 쳤다(작업지시자 확인). 자격 증명 대화상자(CredUI)는 나오지 않았다. 연결 요청에서 로그인 끝까지 약 14초 걸렸다.
- 원래 세션(ID 1)은 끊기지 않고 Active였다. `query session`에 자식 세션(ID 2)이 Active로 생겼다.
- **작업 스케줄러의 로그온 트리거가 자식 세션 안에서 도우미를 띄웠다.** Run 키는 확인할 필요가 없었다.
- `SM_REMOTESESSION`은 자식 세션에서 1, 원래 세션에서 0이다.
- 자식 세션에서 `docker version`, `docker ps`가 된다. 한글 출력이 깨지지 않는다.

### 3.3 앱 그리기와 창 상태

앱(release)이 자식 세션에서 뜨고 그려진다. AI가 캡처를 보고 연결 패널, 에디터, 결과 영역을 알아봤다.
- `CopyFromScreen`: 화면 그대로라 위에 뜬 다른 창(카카오톡)이 함께 찍힌다.
- `PrintWindow(PW_RENDERFULLCONTENT)`: 앱 창만 찍힌다.

**상태별 결과**(상태를 바꾸고 4초 뒤)

| 연결기 창 | 앱 `CopyFromScreen` | 앱 `PrintWindow` | `check_ime -Targets 'SQL 에디터'` |
|---|---|---|---|
| 보이기(다른 창에 가려짐) | 실패("핸들이 잘못되었습니다") | 성공 | 실패("앱 창이 맨 앞이 아니다") |
| 최소화 | 실패 | 성공 | 실패 |
| 숨김(`Hide`) | 실패 | 성공 | 실패 |
| 화면 밖(-4000,-4000) | 성공 | 성공 | **모두 통과**(C1~C10) |

**시간에 따른 결과**(자식 세션 화면 전체 찍기)

화면 밖 상태도 처음에는 됐지만, 몇 분 뒤 출력이 멈춘 일이 한 번 있었다(13시 58분쯤). 상태를 다시 바꾸기 전까지 돌아오지 않았다. 그래서 시간과 레지스트리 값을 바꿔 가며 다시 봤다.

```
--- 레지스트리 없이
offscreen  + 2s FAIL   (13시 58분부터 멈춰 있던 상태 그대로)
offscreen  +15s FAIL
offscreen  +30s FAIL
offscreen  +60s FAIL
visible    + 2s OK
visible    +15s OK
visible    +30s OK
visible    +60s OK
--- SuppressWhenMinimized=2 (다시 연결하지 않음)
minimized  + 2s FAIL
minimized  +15s FAIL
minimized  +30s FAIL
minimized  +60s FAIL
offscreen  + 2s OK
offscreen  +15s OK
offscreen  +30s OK
offscreen  +60s OK
--- SuppressWhenMinimized=2를 켠 뒤 다시 연결
minimized  + 2s OK
minimized  +15s OK
minimized  +30s OK
offscreen  + 2s OK
offscreen  +15s OK
offscreen  +30s OK
```

레지스트리 값은 연결할 때 읽힌다. 켠 뒤 다시 연결해야 최소화 상태에서 출력이 유지된다.

### 3.4 원래 세션을 쓸 때와 잠글 때

10초마다 자식 세션 화면을 찍으면서, 원래 세션의 맨 앞 창과 잠금 화면(`LockApp`)을 기록했다.

**레지스트리 값 없이, 화면 밖 상태**(작업지시자가 PC를 쓰다가 Win+L로 잠그고 풀었다)

```
14:35:01 fg=Discord
14:35:02 fg=Code
14:35:12 shot=OK  … 14:36:17 shot=OK
14:36:27 fg=LockApp
14:36:35 shot=FAIL … 14:38:07 shot=FAIL   (잠금 중 7번 모두 실패)
14:38:08 fg=Code                         (잠금 해제)
14:38:19 shot=OK  … 14:41:55 shot=OK
```

- PC를 쓰는 동안(창 바꾸기, 글자 치기)에는 출력이 유지된다.
- 잠근 동안에는 출력이 멈춘다. 풀면 10초 안에 저절로 돌아온다.
- 13시 58분에 멈춘 것도 같은 종류(잠금이나 화면 꺼짐)였을 것으로 본다. 그때는 상태를 바꾸기 전까지 돌아오지 않았다는 점이 다르다. 원인은 확인하지 못했다.

**레지스트리 값을 켜고 다시 연결, 최소화 상태**

```
14:46:09 shot=OK  … 14:46:48 shot=OK
14:46:52 fg=LockApp
14:47:00 shot=OK  … 14:47:51 shot=OK   (잠금 중 5번 모두 성공)
14:48:01 fg=Idle                        (잠금 해제)
14:48:06 shot=OK
```

이어서 `check_ime.ps1` 전체를 넣고 작업지시자가 다시 잠갔다. 그 결과는 다음과 같다.

```
start 14:48:21
판정(값 비교 케이스): 모두 통과
end 14:50:05
```

Windows 기록(Winlogon)상 14시 48분 26초에 잠겼다. 검사의 거의 전부가 잠긴 동안 돌았다.

### 3.5 확인 스크립트 전체(자식 세션)

최소화 이전, 화면 밖 상태에서 돌렸다. 연결한 상태의 검사는 테스트 컨테이너 `dadb-measure-43`으로 했다.

```
== check_ime full 14:21:12
판정(값 비교 케이스): 모두 통과        (6개 입력란 × C1~C10)
== check_ime -Connect 14:23:00
판정(값 비교 케이스): 모두 통과        (C9: 서버의 pg_stat_activity까지 'SELECT 1 AS 한글')
== check_cancel 14:23:24
3회: 다음 프레임 30 ms('취소됨(0행 받음)'), UI 취소됨 62 ms, 서버 멈춤 21 ms(state=idle), 연결 유지 예 (pid 127)
4회: 다음 프레임 32 ms('취소됨(0행 받음)'), UI 취소됨 63 ms, 서버 멈춤 13 ms(state=idle), 연결 유지 예 (pid 137)
5회: 다음 프레임 32 ms('취소됨(0행 받음)'), UI 취소됨 63 ms, 서버 멈춤 33 ms(state=idle), 연결 유지 예 (pid 147)
판정(다음 프레임에 취소 상태, 서버 1초 안, 연결 유지): 통과
```

- 맨 앞 창 기록(자식 세션): `14:21:14 KakaoTalk → 14:21:14 DA-DB → 14:22:56 KakaoTalk`. 검사 중에는 포커스를 뺏기지 않았다.
- AI가 C1(`한그` 조합 밑줄)과 C8(한자 후보창이 커서 아래) 캡처를 보고 정상으로 판정했다.
- **`check_ime.ps1`은 고칠 곳이 없다.**

이 결과의 앞에 실패가 두 번 있었다.
- `check_ime` 전체가 DB 칸의 C7에서 "앱 창이 맨 앞이 아니다"로 멈췄다. 13시 58분에 출력이 멈춘 것과 같은 때다.
- 연결한 상태의 검사 둘은 위의 컨테이너 사고로 실패했다.

### 3.6 연결기를 끝냈다가 다시 연결, 되돌리기

```
연결기 프로세스를 끝낸 뒤: child connectState=4 (Disconnected), query session: ID 2 Disc
도우미 하트비트: 계속 갱신됨(끊긴 세션에서도 돈다)
다시 연결: 14:42:23 Connect() → 14:42:42 Connected=1 childId=2 connectState=0 (같은 세션 ID 2, 약 19초)
```

다시 연결할 때 로그인 화면이 다시 나왔는지: 작업지시자는 "안 쳤던거 같은데?"라고 답했다. 끊긴 자식 세션에 다시 붙을 때는 비밀번호 없이 붙는 것으로 본다. 2단계 7번(끝내기 뒤 다시 연결)에서 한 번 더 확인한다.

되돌리기는 자식 세션 로그아웃, `spike_setup.ps1 -Undo`, `RemoteDesktop_SuppressWhenMinimized` 삭제 순서로 했다. 그 결과는 다음과 같다.

```
ChildEnabled: False
task: (없음)
SuppressWhenMinimized: (없음)
fDenyTSConnections: 1
--- 처음과 다른 레지스트리 값
"fDenyChildConnections"=dword:00000001
"LastRemoteLogonTime"="2026-12-02T05:42:43.288Z"
[...\Terminal Server\ClusterSettings]
"LastLSMInstanceID"=…
"Certificate"=…, "CertificateOld"=…, "SelfSignedCertificate"=…, "SelfSignedCertStore"="Remote Desktop", "Flags"=dword:00000001
```

### 3.7 자식 세션의 프로세스와 메모리

자식 세션에 로그인하면 사용자의 시작 프로그램이 모두 한 번 더 뜬다.

```
count=43  privateMB=1479  wsMB=2392
explorer 357 MB, logioptionsplus_agent 267, StartMenuExperienceHost 182, SearchHost 158, dwm 154,
WindowsTerminal 133, svchost(6) 121, TextInputHost 108, KakaoTalk 100, … ctfmon 53, tailscale-ipn 39 …
```

- 연결해 두는 동안 메모리를 약 1.5 GB(개인 메모리) 더 쓴다.
- 자식 세션 안에 PowerToys 오류 창이나 카카오톡 로그인 창 같은 팝업이 뜬다. `check_ime`는 키를 보내기 전에 앱을 맨 앞으로 가져와서 이번에는 문제가 없었다.
- 한글 입력기(`ctfmon`)도 뜬다. 탐색기를 대신하는 셸(3절의 "다"안)은 쓰지 않는다.

### 3.8 그래픽 드라이버

자식 세션과 원래 세션에서 앱이 불러온 그래픽 모듈이 같다. 자식 세션에서도 소프트웨어 렌더링(WARP)이 아니라 Intel GPU 드라이버로 그린다.

```
session=2         graphics modules: dxgi.dll, d3d11.dll, Microsoft.Internal.WarpPal.dll, igd10iumd64.dll, igd10um64xe.DLL, igdgmm64.dll
console session   graphics modules: dxgi.dll, d3d11.dll, Microsoft.Internal.WarpPal.dll, igd10iumd64.dll, igd10um64xe.DLL, igdgmm64.dll
```

### 3.9 로컬 확인

Rust 코드는 바꾸지 않았다. 작업 절차 2절에 따라 돌렸다.

```
fmt exit=0
clippy exit=0
test exit=0   (모든 test result: ok. 통과 669, 실패 0, 무시 9)
```

## 4. 피드백과 반영

- **로그인 방식**: "창 안에 Windows 로그인 화면이 나와서 거기서 쳤다." 그래서 연결기는 로그인이 끝날 때까지 창을 화면에 보이고, 끝나면 최소화한다.
- **Win+L 대상**: 작업지시자가 "win+l로 잠구는건 내 메인 pc 세션?"이라고 물었다. 원래 세션이라고 답하고 그 세션을 잠가 확인했다.
- **사고 알림**: 남아 있던 `dadb-measure` 컨테이너를 지운 일을 알렸다.
- **다시 연결할 때 로그인**: "안 쳤던거 같은데?" 3.6절과 5절에 반영했다.
- **끝내기**: 작업지시자가 "응 가로 해서 진행하자"로 G3를 승인하고 가안을 골랐다(2026-12-02). 끝내기는 연결만 끊고, 메뉴에 "자식 세션 로그아웃"을 따로 둔다.

## 5. 다음 단계에 미치는 영향

**2단계(연결기와 설치)**
- **ActiveX**
  - 만들 수 있는 가장 높은 ProgID를 쓴다(지금은 `.12`).
  - `IMsRdpExtendedSettings`: IID `302D8188-0052-4807-806A-362B628F9AC5`, IUnknown 기반. 메서드는 `PutProperty(BSTR, ref VARIANT)`, `GetProperty(BSTR)` 순서다.
  - 연결 전에 주는 값: `ConnectToChildSession = true`, `DesktopScaleFactor = 100`, `DeviceScaleFactor = 100`, `AdvancedSettings9.EnableCredSspSupport = true`, `RedirectClipboard = false`, `SecuredSettings3.KeyboardHookMode = 0`
  - 나머지 속성은 PowerShell의 COM 어댑터로 바로 쓴다. 상태는 이벤트 대신 1초마다 읽는다(`Connected`, `WTSGetChildSessionId`, 그 세션의 `WTSConnectState`와 사용자 이름).
  - .NET 10에서 `System.Windows.Forms`와 함께 `Add-Type`하려면 `System.Windows.Forms.Primitives`, `System.ComponentModel.Primitives`, `System.Drawing.Primitives`를 참조한다. `System.Drawing`을 쓰는 C#은 WindowsDesktop 폴더의 `System.Private.Windows*.dll`도 참조해야 한다.
- **`-Setup`이 할 일**
  - 자식 세션을 켠다.
  - `RemoteDesktop_SuppressWhenMinimized`를 2로 둔다. 원래 값(없음 포함)은 `setup.json`의 `suppressWhenMinimizedBefore`에 적는다.
  - `fDenyChildConnections`가 처음에 있었는지를 `setup.json`의 `denyChildConnectionsExisted`에 적는다.
  - 작업 스케줄러에 로그온 트리거로 등록한다.
- **`-Remove`는 이 값들을 처음 상태로 되돌린다.** 원격 데스크톱 서비스가 만든 관리 항목은 건드리지 않는다.
- **연결기의 순서**
  1. 연결 전에 레지스트리 값이 2인지 확인한다. 아니면 "먼저 -Setup"을 출력하고 끝난다.
  2. 창을 화면에 보이고 로그인을 기다린다.
  3. 로그인을 확인하고 하트비트가 오면 최소화하고 작업 표시줄에서 뺀다. `ShowInTaskbar = false`로 최소화해도 출력이 유지되는지는 2단계에서 확인한다.
- **도우미가 세션을 가리는 조건**
  - 원래 세션이면 끝난다: `SM_REMOTESESSION`이 0이거나, 자기 세션이 `WTSGetActiveConsoleSessionId()`와 같다.
  - 그다음에 `child.json`을 확인한다. 구현계획서대로다.

**3단계(작업 실행과 보내기)**
- 도우미가 자식 pwsh를 띄울 때 `StandardOutputEncoding`/`StandardErrorEncoding`을 UTF-8로 두고, 도우미 자신의 `[Console]::OutputEncoding`도 UTF-8로 두면 한글이 깨지지 않았다.
- `pwsh -File`은 배열 인자를 한 문자열로 받는다는 것을 다시 확인했다(구현계획서 4단계의 `|` 나누기가 필요한 이유).
- 작업지시자가 잠그고 자리를 비워도 확인이 돈다. 합격 기준 확인(3단계 9번)에 잠금도 넣는다.

**4단계(화면 찍기)**
- `capture_app.ps1`은 `PrintWindow(PW_RENDERFULLCONTENT)`로 찍는다. 다른 창이 끼지 않고, 창 상태와 상관없이 된다.
- 색 수 기준(100개)은 빈 앱 화면이 178개라 맞는다.
- 전체 화면으로 다시 찍는 것은 `CopyFromScreen`이다.

**작업지시자가 정할 것: 자식 세션의 메모리**

시작 프로그램 때문에 연결해 두는 동안 약 1.5 GB를 더 쓴다. 연결기의 "끝내기"를 다음 둘 중 어느 쪽으로 할지 정해야 한다.

| 안 | 내용 | 대가 |
|---|---|---|
| 가 | 끝내기 = 연결만 끊기(지금 계획) | 다시 연결이 빠르다. 끊긴 세션의 프로세스는 남는다 |
| 나 | 끝내기 = 로그아웃 | 메모리를 돌려받는다. 다음에 연결하면 새로 로그인하고 시작 프로그램이 다시 뜬다 |

다시 연결할 때는 로그인이 필요 없어 보이므로(3.6절) **가**를 권한다. 대신 메모리를 돌려받고 싶을 때 쓰도록 메뉴에 "자식 세션 로그아웃"을 따로 둔다. 다음 연결 때는 새로 로그인한다.
