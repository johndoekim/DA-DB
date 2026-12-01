# Task #25 4단계 보고서: 한글 입력 확인

| 항목 | 값 |
|---|---|
| 이슈 | #25 |
| 브랜치 | `task/25-editor-autocomplete` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_25.md](../plans/task_25.md) |
| 구현계획서 | [task_25_impl.md](../plans/task_25_impl.md) |
| 작성일 | 2026-12-01 |
| 승인 | G3 생략: 작업지시자 지시 "g3 까지 계속 승인해"(2026-12-01, 작업 절차 1절 예외)에 따라 멈추지 않고 진행 |

## 1. 한 일

`scripts/check_ime.ps1`을 고쳤다.

- **인자**: `-Connect`(사용자@호스트:포트/DB), `-Password`, `-Container`, `-Tls`. `check_cancel.ps1`과 같은 이름이다.
  - `-Connect`를 주면 앱을 측정 모드 연결로 띄운다. 스키마 트리에 `public` 행이 보일 때까지 기다린다(최대 20초).
  - `-Connect`만 주고 `-Container`가 없으면 시작하지 않는다.
  - 비밀번호는 앱의 환경변수에만 넣는다.
- **C9(연결)**: 영문 `SELECT 1 AS ` 뒤에 `gksrmf`을 조합하는 중에 Ctrl+Enter를 누른다. 에디터 값과, 컨테이너의 psql로 읽은 `pg_stat_activity`의 SQL이 모두 `SELECT 1 AS 한글`이어야 한다(`Get-ServerQuery`). 연결하지 않으면 지금 그대로다.
- **C10(새 케이스, 에디터만)**
  - 영문 `sel`로 자동완성 메뉴를 띄우고 캡처(`*-C10-menu.png`)한다. 한/영 키로 바꿔 `gksrmf` 뒤 Enter를 누른다.
  - 기대값은 `sel한글` 뒤 줄바꿈이다.
- 머리말의 케이스 목록, 예시, 끝 안내에 C10과 연결 인자를 더했다.

## 2. 계획과 달라진 점

- **연결 확인 컨테이너**: 측정용 컨테이너 `dadb-measure`의 비밀번호를 모르고, 컨테이너 설정에서 꺼내 읽지 않았다. 대신 trust 인증의 일회용 컨테이너(`dadb-ime-check`, `postgres:18-alpine`, 포트 55441)를 띄웠다. 비밀번호가 없으니 남는 비밀값도 없다. 5단계 측정에도 쓰고 끝나면 지운다.
- **실제 앱 확인은 일회용 스크립트로 했다**(`check_ime.ps1`의 도우미, 실제 키 입력, UI Automation). 자동완성 메뉴 행은 접근성 이름이 후보 글자라 메뉴에 무엇이 있는지 읽을 수 있다. 스크립트는 저장소에 넣지 않았다.
- **확인하지 못한 것**
  - 트리에서 `big`을 펼치는 중에 다른 이름을 기다리는 경우는 실제 앱에서 따로 해 보지 않았다. 늦게 채워지는 길은 A(처음 치는 글자로 `public` 관계를 불러옴)와 C(`big`의 관계 1만 개를 불러옴)에서 봤고, 트리와 함께 기다리는 경우는 화면 테스트(`tree_view_keeps_load_after_completion_withdraws`)로 확인했다.
  - Microsoft IME의 "Shift+Space로 한/영 전환" 설정은 켜 보지 않았다(기본은 꺼짐). 기본 설정에서 Ctrl+Space는 IME가 가로채지 않는다(F).

## 3. 테스트와 확인 결과

**`check_ime.ps1`, 연결하지 않음**(release, Windows, Microsoft IME): `target/measure/ime-20261201-201429/result.txt`

```
SQL 에디터 C1: 통과 '한글 '
SQL 에디터 C2: 통과 '한글 입력 '
SQL 에디터 C3: 통과 '한글\n'
SQL 에디터 C4: 통과 '한글,'
SQL 에디터 C5: 통과 '한글;'
SQL 에디터 C6: 통과 '한글''
SQL 에디터 C7: 통과 'SELECT '한글 입력 테스트', 이름 FROM 사용자;'
SQL 에디터 C8: 통과 '韓'
SQL 에디터 C9: 통과 '한글'
SQL 에디터 C10: 통과 'sel한글\n'
…(대화상자 입력란 5개의 C1~C8 모두 통과)
판정(값 비교 케이스): 모두 통과
```

C10 캡처에 `sel`로 뜬 메뉴(`SELECT`, 맞는 부분 칠함)가 보였다. 메뉴를 거쳐 통과한 것이다.

**`check_ime.ps1 -Connect postgres@localhost:55441/postgres -Container dadb-ime-check`**: `target/measure/ime-20261201-201728/result.txt`

```
SQL 에디터 C7: 통과 'SELECT '한글 입력 테스트', 이름 FROM 사용자;'
SQL 에디터 C8: 통과 '韓'
서버가 실행한 SQL: 'SELECT 1 AS 한글'
SQL 에디터 C9: 통과 'SELECT 1 AS 한글'
SQL 에디터 C10: 통과 'sel한글\n'
…(나머지 모두 통과)
판정(값 비교 케이스): 모두 통과
```

#9의 M-8(연결된 상태에서 조합 중 Ctrl+Enter)을 확인했다. 서버가 받은 SQL에 마지막 글자 `글`이 있다. C8 캡처에서 한자 후보창은 조합 중인 글자 바로 아래에 있고, 자동완성 메뉴와 겹치지 않았다.

처음 연결 실행은 내가 출력을 앞 16줄에서 끊어(`Select-Object -First`) 스크립트가 중간에 멈췄다. 남은 앱 프로세스를 끝내고 키체인에 남은 항목이 없음(0개)을 확인한 뒤 다시 돌렸다. 위가 다시 돌린 결과다.

**실제 앱 확인**(release, 측정 모드 연결, `prepare_big_schema.ps1` 기본값과 `public.orders`·`users`·`order_items`)

```
A 메뉴: order_items True, orders True, 키워드 ORDER False
A Tab으로 관계+별칭: 통과 'SELECT * FROM order_items oi '
B 같은 이름 열은 별칭.열: 통과 'SELECT * FROM orders o JOIN users u ON true WHERE o.id '
C big. 메뉴: t00001 True, 점을 친 뒤 1,364 ms
C 큰 스키마에서 고르기: 통과 'SELECT * FROM big.t09990 t '
D Ctrl+Space 하나 바로 넣기: 통과 'SELECT * FROM users WHERE email '
E 실행 전 메뉴: note True
E Ctrl+Enter 뒤 글: 통과 'SELECT 1 AS x FROM users WHERE ote'
E 실행 뒤 메뉴: note False
E 서버가 받은 SQL: 'SELECT 1 AS x FROM users WHERE ote'
F 한글 모드 Ctrl+Space 메뉴: note True, IME 모드 1
G 끊은 트리 연결 수: 1
G 끊긴 뒤 메뉴: qty False, 키워드 QUOTES True, 트리 상태 줄 False
G 끊긴 뒤 FROM ord 메뉴: orders False, 키워드 ORDER True
```

- **A**: 처음 치는 글자에는 `public`의 관계가 아직 없어 메뉴가 닫혀 있다가, 불러온 뒤 채워졌다. 연결되어 있으면 관계 자리에서는 키워드를 내지 않는다(`ORDER` 없음).
- **C**
  - "1,364 ms"는 UI Automation으로 500개 행이 있는 창을 훑는 시간이 들어간 상한이라, 불러오는 시간이 아니다.
  - 닫혀 있던 메뉴가 열렸으므로 이름은 1초 안에 왔다(1초 규칙).
  - 캡처에 `t00001`…과 설명 `테이블`이 보인다.
- **E**: 메뉴가 열린 채 Ctrl+Enter를 누르면 메뉴가 닫히고, 글 그대로 실행된다.
  - 처음에는 `no`를 쳤다. `NO`가 키워드라 다 친 단어 규칙으로 메뉴가 닫혀 있었다(맞는 동작).
  - 메뉴가 열리도록 `ote`로 바꿨다.
- **F**: 한글 모드에서도 Ctrl+Space가 메뉴를 띄운다. IME 모드는 한글 그대로다.
- **G**: 서버에서 트리 연결만 끊었다. 그 뒤 새 이름을 불러오면 끊긴 것을 알고 키워드만 낸다.
  - `트리 상태 줄`이 False인 것은 상태 줄 문구 뒤에 원인이 붙어 이름이 정확히 맞지 않아서다. 캡처에서 상태 줄을 봤다.

**전체 확인**: 이 단계는 스크립트만 고쳤다. `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`는 3단계 뒤 그대로 통과한다(코드 변경 없음).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 5단계 측정에서 연결이 필요한 것(대기 메모리, 쿼리 취소, 자동완성 뒤 메모리)은 `dadb-ime-check` 컨테이너를 쓴다. trust 인증이라 `-Password`에는 아무 값이나 준다. 측정이 끝나면 컨테이너를 지운다.
- CLAUDE.md 9절의 `check_ime.ps1` 줄에 연결 인자를 더한다(5단계 문서).
