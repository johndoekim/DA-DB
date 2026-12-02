# Task #43 3단계 보고서: 작업 실행과 보내기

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

**`scripts/screen_agent.ps1`(작업 실행을 더함)**
- 0.5초마다 `queue\*.job` 가운데 이름이 가장 앞선 것을 `.running`으로 이름을 바꿔 가져온다. 읽은 즉시 지운다.
- 확인한다: `.ps1`인가, 스크립트와 실행 폴더가 있는가, 제한 시간이 10~7200초인가. 틀리면 이유를 `.log`에 쓰고 125로 끝낸다.
- C# `DadbJob`이 `pwsh -NoProfile -File <script> <args...>`를 실행한다. 출력과 에러는 줄마다 `.log`에 쓰고, 그동안에도 하트비트(`job`에 작업 id)를 쓴다.
- `.cancel`이 생기면 130, 제한 시간을 넘기면 124로 끝낸다. 둘 다 프로세스 트리를 끝낸다. 끝나면 `.exit`를 임시 이름으로 쓴 뒤 이름을 바꾼다.
- 남은 출력을 받을 때 10초까지만 기다린다. 스크립트가 띄운 프로세스가 출력 파이프를 잡고 살아남아도 멈추지 않게 하려는 것이다.
- 시작할 때 앞 도우미가 남긴 `.running`과 하루 넘은 결과 파일을 지운다. 자식 pwsh와 함께 쓰는 콘솔의 출력 코드 페이지를 UTF-8로 둔다.

**`scripts/run_in_child.ps1`(보내기, 새로 만듦)**
- `run_in_child.ps1 <스크립트> [-JobTimeoutSeconds 1800] [-LoginWaitSeconds 300] [인자...]`
- 다음 순서로 간다.
  1. 설치를 확인한다. 자식 세션 안에서 실행했으면 거절한다.
  2. 도우미를 확인한다. 없으면 연결기를 띄우고 로그인을 기다린다. 연결은 됐는데 하트비트가 30초 넘게 멈췄으면 바로 "다시 시작"을 안내한다.
  3. 도우미 버전(해시)을 비교한다.
  4. 화면이 그려질 때까지(`display`) 최대 30초 기다린다.
  5. 작업 파일을 넣는다.
  6. 로그를 따라 출력하고, 스크립트의 종료 코드로 끝난다.
- 작업을 넣은 뒤에는 그 세션의 하트비트만 본다. 실행 중에 화면이 그려지지 않게 되면 한 번 경고한다.
- Ctrl+C로 끝내면 시작하지 않은 작업은 지우고, 도는 작업은 `.cancel`로 끝낸 뒤 결과 파일을 치운다.

`check_ime.ps1`은 고치지 않았다(1단계 결과).

## 2. 계획과 달라진 점

- **Ctrl+C의 종료 코드는 0이다.** 계획은 130이었다.
  - 멈춘 스크립트의 `finally`에서는 `exit`가 듣지 않는다(확인함).
  - 프로세스를 강제로 끝내는 `[Environment]::Exit`는 이 스크립트를 부른 대화형 셸까지 닫는다.
  - 그래서 머리말에 "Ctrl+C로 멈추면 종료 코드는 PowerShell이 정한다(0)"고 적었다. 도는 작업은 계획대로 취소된다.
- **앞 작업 수는 하트비트로 센다.** 도우미가 작업 파일을 읽자마자 지우므로(비밀번호), 도는 작업은 파일로 남지 않는다. 처음에는 `.running`을 셌다가 안내가 나오지 않는 것을 3.5절에서 찾아 고쳤다.
- **작업을 넣은 뒤에는 세션 번호로 도우미를 본다.**
  - 처음에는 `child.json`까지 봤다. 그러면 끝내기로 연결이 끊겼을 때 도우미가 끊긴 세션에서 작업을 마저 돌리는데도 "도우미가 응답하지 않는다"로 30초 뒤 끝났을 것이다.
  - 7번을 확인하기 전에 코드를 읽다가 찾아 고쳤다.
- **도우미 바꾸기(1번)는 `-Setup` 없이 복사본을 직접 덮어썼다.** 사용자 폴더라 관리자가 필요 없고, 결과는 `-Setup`의 복사와 같다(해시 일치).
- **Ctrl+C 확인**은 작업지시자에게 부탁하지 않았다. 확인용 도구(`send_ctrlc.ps1`: 대상 콘솔에 붙어 `GenerateConsoleCtrlEvent`)로 보냈다.

## 3. 테스트와 확인 결과

### 3.1 도우미 바꾸기(1번)

```
15:37:18 명령: Restart → 다시 시작: 로그아웃 5
15:38:23 phase=connecting connected=1 child=6
15:38:26 로그인 확인: 자식 세션 6
15:38:29 도우미 확인 pid=39656
beat session=6 sha=A3E2BDB62834 repo=A3E2BDB62834
```

다시 시작이 연결 중에서 1분쯤 머물렀다. 작업지시자가 그동안 로그인했는지는 확인하지 않았다.

### 3.2 인자 전달(2번)

```
> pwsh -NoProfile -File scripts/run_in_child.ps1 target/spike43/echo_args.ps1 -TimeoutSeconds 60 -Targets 'SQL 에디터' -Flag -Connect 'u@h:1/db'
[자식 세션 6] echo_args.ps1 실행
session=6 cwd=D:\BAK\Source\DA-DB
[-TimeoutSeconds]
[60]
[-Targets]
[SQL 에디터]
[-Flag]
[-Connect]
[u@h:1/db]
표준 에러 한 줄
[자식 세션] 종료 코드 7
exit=7 in 5.8 s
queue leftovers:
```

### 3.3 작업 파일 오류(3번)

```
=== 없는 경로
스크립트가 없다: D:\BAK\Source\DA-DB\target\spike43\nothing.ps1
[자식 세션] 종료 코드 125
=== .txt
.ps1 파일만 실행한다: D:\BAK\Source\DA-DB\target\spike43\note.txt
[자식 세션] 종료 코드 125
=== -JobTimeoutSeconds 5
run_in_child.ps1: 매개 변수 'JobTimeoutSeconds'에 대한 인수의 유효성을 검사할 수 없습니다. 5 인수가 허용되는 최소 범위인 10보다 작습니다. …
```

### 3.4 시간 초과와 취소(4번)

`sleep.ps1`은 자식 pwsh를 하나 더 띄우고 600초 잔다. 프로세스 트리 끝내기를 보려는 것이다.

```
child pwsh before: 39656            (도우미만)
=== 시간 초과
[도우미] 제한 시간 10초를 넘겨 끝냈다
[자식 세션] 종료 코드 124
exit=124 in 11.3 s
child pwsh after: 39656
=== .cancel 직접
[도우미] 취소했다
exit=130
child pwsh after: 39656
=== Ctrl+C(send_ctrlc.ps1)
[자식 세션] 작업을 취소했다
run_in_child exited=True exit=0
도우미: 작업 … 끝: 종료 코드 130
child pwsh after: 39656
queue: []                           (고친 뒤. 고치기 전에는 취소된 작업의 .log/.exit가 남았다)
```

### 3.5 작업 둘(5번)

```
=== 0.3초 차이로 둘
A exit=124 at 16.4 s
B exit=124 at 32.2 s        (A가 끝난 뒤 돌았다. 안내는 없었다)
=== A가 도는 중에 B(고친 뒤)
A running: 20261202-154203-513-649bf2f6
[자식 세션] 앞 작업 1개를 기다린다
[자식 세션 6] echo_args.ps1 실행
…
B exit=7 after 16.6 s
A exit=124
```

### 3.6 옛 복사본(6번)

```
[자식 세션] 경고: 도는 도우미가 저장소의 screen_agent.ps1과 다르다. child_session.ps1 -Setup을 다시 돌리고 연결기 메뉴의 다시 시작을 누른다
[자식 세션 6] echo_args.ps1 실행
…
[자식 세션] 종료 코드 7
restored hash equal: True
```

### 3.7 작업 중 끊김(7번)

`check_ime.ps1`을 보내고 8초 뒤 `child_session.ps1 -Action Disconnect`(끝내기)를 보냈다.

```
disconnect at 15:53:50.938
run_in_child exit=1 after 0.7 s
SQL 에디터 C5: 통과 '한글;'
Exception: …check_ime.ps1:138 … 앱 창이 맨 앞이 아니다. 키를 보내지 않고 멈춘다
[자식 세션] 종료 코드 1
dadb-app in session 6: 0
 6  Disc
beat session=6 display=False age=1.9s
queue: []
```

하트비트는 끊긴 세션에서도 이어졌다. 스크립트가 실패로 끝났고, 보내기는 그 종료 코드를 돌려줬다.

이어서 보내기로 다시 연결했다. 보내기가 연결기를 띄웠고, 자격 증명을 묻지 않고 6초 만에 같은 세션 6에 붙었다.

```
[자식 세션] 연결을 기다린다. 주 모니터의 연결 창이나 Windows 보안 창이 뜨면 Windows 비밀번호로 로그인한다(최대 300초).
[자식 세션 6] echo_args.ps1 실행
…
exit=7 after 13.8 s
```

### 3.8 확인 스크립트(8번)

보내기로 돌렸다. 연결한 상태의 검사는 테스트 컨테이너 `dadb-measure-43`으로 했다.

```
== check_ime 15:42:30
판정(값 비교 케이스): 모두 통과
[자식 세션] 종료 코드 0
== check_ime -Connect 15:44:20      (7개 입력란 전체, C9 '서버가 실행한 SQL: 'SELECT 1 AS 한글'')
판정(값 비교 케이스): 모두 통과
[자식 세션] 종료 코드 0
== check_cancel 15:46:09
1회: 다음 프레임 32 ms('취소됨(0행 받음)'), UI 취소됨 63 ms, 서버 멈춤 24 ms(state=idle), 연결 유지 예 (pid 108)
2회: 다음 프레임 31 ms('취소됨(0행 받음)'), UI 취소됨 62 ms, 서버 멈춤 17 ms(state=idle), 연결 유지 예 (pid 118)
3회: 다음 프레임 32 ms('취소됨(0행 받음)'), UI 취소됨 63 ms, 서버 멈춤 16 ms(state=idle), 연결 유지 예 (pid 128)
4회: 다음 프레임 31 ms('취소됨(0행 받음)'), UI 취소됨 62 ms, 서버 멈춤 15 ms(state=idle), 연결 유지 예 (pid 139)
5회: 다음 프레임 31 ms('취소됨(0행 받음)'), UI 취소됨 63 ms, 서버 멈춤 19 ms(state=idle), 연결 유지 예 (pid 149)
판정(다음 프레임에 취소 상태, 서버 1초 안, 연결 유지): 통과
[자식 세션] 종료 코드 0
```

### 3.9 합격 기준: PC를 쓰는 동안(9번)

작업지시자가 "시작"이라고 한 뒤 `check_ime.ps1` 전체를 보냈다.
- 앞 1분: 작업지시자가 PC를 평소처럼 썼다.
- 그다음: Win+L로 잠갔다가 풀었다.

```
start 15:51:20
[자식 세션 6] check_ime.ps1 실행
…
판정(값 비교 케이스): 모두 통과
[자식 세션] 종료 코드 0
exit=0 end 15:53:03
--- Winlogon(TermSrv 알림)
15:52:25 event 4   (잠금)
15:52:57 event 5   (잠금 해제)
```

- 값 비교 케이스가 모두 통과했다. 작업지시자의 입력이 자식 세션의 앱에 들어갔다면 기대값이 깨졌을 것이다.
- C10 캡처를 AI가 보고 자동완성 메뉴(`SELECT 키워드`)를 확인했다.
- 자식 세션의 키가 작업지시자의 창에 들어갔는지: 작업지시자가 "뭐 그런건 없는거 같은데"라고 답했다. 엉뚱한 글자가 들어가거나 창이 저절로 바뀐 일이 없었다.

### 3.10 원래 세션에서는 지금처럼(10번)

`check_ime.ps1`을 고치지 않아 하지 않았다.

### 3.11 로컬 확인

```
fmt exit=0
clippy exit=0
test exit=0
results=18 passed=669 failed=0 ignored=9
scripts/child_session.ps1 parse errors=0
scripts/screen_agent.ps1 parse errors=0
scripts/run_in_child.ps1 parse errors=0
```

## 4. 피드백과 반영

- 작업지시자가 "승인 후 진행해줘"로 2단계 G3를 승인했다.
- 합격 기준 확인에서 작업지시자가 "시작"이라고 한 뒤 PC를 쓰고 잠갔다 풀었다.
- "뭐 그런건 없는거 같은데 승인 후 진행": 자식 세션의 키가 원래 세션으로 새지 않았음을 확인하고 3단계 G3를 승인했다.

## 5. 다음 단계에 미치는 영향

- 4단계의 `capture_app.ps1`은 `run_in_child.ps1`로 보낸다. 배열 인자는 `-File`로 넘어가지 않으므로 `-Invoke '+ 새 연결|TLS'`처럼 `|`로 나눈다(구현계획서대로).
- 보내기는 처음 실행할 때 화면 대기 때문에 몇 초 더 걸릴 수 있다(로그인 직후 10초 안팎).
- 안내서(5단계)에 적을 것
  - Ctrl+C의 종료 코드(0)
  - 작업이 도는 중에 연결을 끊으면 화면이 필요한 스크립트는 실패로 끝난다는 점
  - 끊긴 세션에 다시 붙을 때 자격 증명 창이 뜰 수 있다는 점
