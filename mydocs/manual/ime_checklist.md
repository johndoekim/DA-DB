---
kind: guide
status: active
canonical: mydocs/manual/ime_checklist.md
last_verified: 2026-12-03
---

# 한글(IME) 체크리스트

GPUI 업데이트, 에디터 수정, 입력 컴포넌트 변경이 있을 때마다 확인한다.

- [ ] SQL 에디터, 셀 편집, 검색창, 연결 이름 입력란에서 조합 중인 글자가 제대로 보인다
- [ ] 스페이스, 엔터, 문장부호로 확정할 때 마지막 글자가 사라지지 않는다
- [ ] 스페이스가 두 번 들어가지 않는다 (macOS에서 알려진 유형의 버그)
- [ ] 한/영 전환이 즉시 반영된다
- [ ] 후보창이 커서 위치에 뜬다
- [ ] 에디터 자동완성 메뉴가 열린 채 한글을 조합하고 Enter를 치면 후보가 들어가지 않고 줄이 바뀐다(#25)
- [ ] macOS, Windows(Microsoft IME), Linux(IBus, fcitx5)에서 각각 확인한다

확인 결과는 해당 작업의 단계 보고서 "테스트와 확인 결과"에 OS별로 적는다.

**실행 전 확인 창은 Enter로 실행하지 않는다**(#20). 한국어 IME는 조합을 확정하면서 Enter도 넘긴다. 그래서 위험한 SQL 확인 창과 실행 중인 쓰기 확인 창은 Enter를 확인으로 받지 않고, 실행은 버튼으로만 한다. 확인 창을 바꾸면 Enter·Ctrl+Enter로 실행되지 않는지 다시 본다(헤드리스 테스트 `enter_and_ctrl_enter_do_not_run_risky_sql`).

**Windows 자동 확인**: `pwsh scripts/check_ime.ps1`(release 빌드 필요). 시스템 입력으로 실제 Microsoft IME에 키를 보내고 UI Automation으로 값을 읽는다. 대상은 SQL 에디터와 새 연결 대화상자의 입력란(연결 이름, 호스트, 사용자, DB 이름, CA 파일, "SSH 터널" 탭의 SSH 호스트·SSH 사용자·키 파일(#29), 파일)이다. 파일 칸은 파일로 여는 DB에만 있어서 스크립트가 DB 선택 상자에서 SQLite를 고른 뒤 맨 마지막에 확인한다(#28). #27에서 데이터베이스 이름 칸의 이름이 `DB`에서 `DB 이름`으로 바뀌었다(`DB`는 드라이버 선택 칸이다). 대화상자는 연결 패널의 "+ 새 연결" 버튼을 UI Automation으로 눌러 연다. CA 파일 칸은 검증 모드에서만 쓸 수 있어서, 대화상자를 열면 TLS 선택 상자를 펼쳐 키보드로 "인증서 검증(전체)"를 고른다(#19. 펼친 목록의 항목은 UI Automation에 보이지 않는다). 경로에는 사용자 폴더 이름처럼 한글이 들어갈 수 있다. 대화상자에서 Enter는 저장이라(한국어 IME는 조합을 확정하면서 Enter도 넘긴다) C3는 저장된 값에 마지막 글자까지 들어갔는지로 판정한다(#18). 케이스 C1~C8은 [Task #6 2단계 보고서](../working/task_6_stage2.md) 3.3절과 같고, C9(에디터에서 한글 조합 중 Ctrl+Enter)는 #9에서 더했다. 1번(조합 표시)과 5번(후보창 위치)은 스크립트가 남긴 캡처를 보고 판정한다. 방법은 [성능 측정](perf_measurement.md) 6.2절에 있다. 도는 동안 PC를 쓰려면 `pwsh scripts/run_in_child.ps1 scripts/check_ime.ps1`로 [자식 세션](child_session.md)에서 돌린다(#43).

**자동완성과 한글**(#25)
- 에디터 자동완성은 한글로는 메뉴를 자동으로 띄우지 않는다. 한글 조합이 시작되면 열린 메뉴를 닫는다. GPUI Kit은 조합 중에 메뉴를 닫지 않는다.
- **C10**(에디터만): 영문 `sel`로 메뉴를 띄우고 캡처(`*-C10-menu.png`)한 뒤, 한/영 키로 바꿔 `gksrmf`을 치고 Enter를 누른다. 기대값은 `sel한글` 뒤 줄바꿈이다. 캡처에 메뉴가 보여야 메뉴를 거친 확인이다.
- **연결된 상태**: `check_ime.ps1 -Connect <사용자@호스트:포트/DB> -Password <...> -Container <컨테이너>`로 앱을 측정 모드 연결로 띄운다.
  - C9는 영문 `SELECT 1 AS ` 뒤에 한글을 조합하는 중에 Ctrl+Enter를 누른다.
  - 에디터 값과, 컨테이너의 psql로 읽은 `pg_stat_activity`의 SQL이 모두 `SELECT 1 AS 한글`이어야 한다(#9 M-8).
  - 연결하면 C7의 영문 `SELECT`, `FROM`도 자동완성 메뉴를 지난다.
- 에디터 키 처리를 바꾸면 연결 없이와 연결해서 두 번 돌린다.
