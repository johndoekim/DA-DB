---
kind: canonical
status: active
canonical: mydocs/tech/roadmap.md
last_verified: 2026-12-31
---

# 단계별 범위

기능 범위를 판단할 때 이 문서를 본다. 현재 단계와 범위 밖 기능을 다루는 규칙은 [CLAUDE.md 6절](../../CLAUDE.md)에 있다. 이 문서의 내용을 정한 이유와 검토한 안은 [Task #5 수행계획서](../plans/task_5.md)에 있다. DBeaver와의 기능 차이와 그 배치는 아래 [DBeaver와의 차이 배치](#dbeaver와의-차이-배치-2026-12)에 있다(#49).

## 지원 DB 목표

**관계형 DB 5개: PostgreSQL, MySQL/MariaDB, SQLite, SQL Server, Oracle.**

- 5개 모두 같은 SQL 에디터와 표 결과 화면을 쓴다. 그래서 새 DB를 추가할 때 app 크레이트를 고치지 않는다는 원칙(CLAUDE.md 5절)을 지키기 쉽다.
- 5개를 마친 뒤 ClickHouse, DuckDB, MongoDB, Redis로 확장한다. MongoDB와 Redis는 결과가 표가 아니어서 전용 화면이 필요하다.
- 선정에 쓴 순위 자료는 [배경 조사](background_research.md#지원-db-선정-근거-2026-11)에 있다.

## Phase별 범위

| Phase | 지원 DB | 기능 |
|---|---|---|
| Phase 0, 스파이크 | PostgreSQL | SQL 에디터, 10만 행 결과 표, 쿼리 취소. 한글 입력, 스크롤 성능, 쿼리 취소를 확인하는 것이 목적이다. 막혔을 때 할 일(UI 프레임워크 재검토 포함)은 아래 "통과하지 못했을 때"에 있다 |
| Phase 1, MVP | PostgreSQL, MySQL/MariaDB, SQLite | 연결 관리(키체인 저장), 스키마 트리, SQL 에디터(문법 강조, 기본 자동완성), 결과 테이블(정렬, 복사, CSV 내보내기), 쿼리 취소, SSH 터널, 안전 장치(CLAUDE.md 7절: 읽기 전용 모드, 운영 DB 태그와 색상, 위험한 쿼리 실행 전 확인), SQL 보존과 파일 열기·저장 |
| Phase 2 | SQL Server | DBeaver 연결 정보 가져오기와 연결 폴더, 셀 편집과 값 패널·레코드 보기·결과 필터, 실행 기록, 에디터 탭과 여러 연결 동시 사용, 수동 커밋 모드, 트리의 객체 종류 늘리기(인덱스, 제약·FK, 함수 등)와 DDL 보기·객체 정보, 테마(OS의 밝게·어둡게 따르기), 에디터 파일 편의(최근 파일, 끌어다 놓아 열기, 파일 변경 알리기, UTF-8이 아닌 파일, 전체 실행), 결과 표 더하기(`COPY` 결과, 서버에서 다시 정렬, 범위 선택 복사, 고정 탭, collation 정렬은 서버 정렬로), 내보내기 형식 늘리기(JSON, SQL INSERT, XLSX)와 내보내기 설정, 자동완성 넓히기(`*` 펼치기, 키워드 대소문자, CTE 범위, 함수·타입 후보, 자동완성 설정 화면), 연결 패널 편의(패널 접기·너비 저장, 연결 복제·테스트, 새 SQLite 파일, 트리 이름 검색) |
| Phase 3, 오픈베타 | 새 DB 없음 | Windows 배포 패키지, 릴리스 자동화, 로그와 크래시 기록, 버전 표시와 새 버전 알림, 공개 문서, 남의 변경 덮어쓰기 막기, 작은 결함 다듬기, 출시 판정. 새 기능보다 다른 사람이 내려받아 믿고 쓸 수 있게 하는 것이 목적이다 |
| Phase 4, 베타 뒤 | Oracle(시작 조건 있음), ClickHouse, DuckDB, MongoDB(전용 화면), Redis(전용 화면) | SQL 포맷, SQL 만들기(INSERT·UPDATE·DELETE·DDL), 실행 계획 보기(PostgreSQL·MySQL/MariaDB·SQLite부터), CSV 가져오기. 순서는 베타를 써 본 뒤 정한다. 지금 생각은 SQL 포맷부터다 |

- MVP는 작업지시자가 주로 쓰는 PostgreSQL을 중심에 둔다. MVP 동안 직접 매일 쓰면서 다듬는다.
- Oracle은 Instant Client 없이 쓸 수 있는 순수 Rust 드라이버가 나와서 기본 지원으로 둔다. 드라이버 상태는 [기술 스택](tech_stack.md)에 있다. 다만 그 드라이버(`oracledb`)에는 실행 중인 쿼리를 멈추는 공개 API가 아직 없어, 생기면 시작한다(#59). P2 동안 조건이 채워지지 않아 P3로(#78, 2026-12-20), 오픈베타에 꼭 필요하지 않아 다시 P4로 옮겼다(#112, 2026-12-24).
- SQL Server와 Oracle은 작업지시자가 쓰지 않는다. 점유율이 높아 지원 DB에 넣었다(#59에서 확인). 그래서 P2에서는 PostgreSQL에서 바로 쓰는 기능 뒤에 둔다.
- #49에서 더한 기능(2026-12-04, [DBeaver와의 차이 배치](#dbeaver와의-차이-배치-2026-12)): P1의 SQL 보존과 파일 열기·저장, P2의 연결 폴더·값 패널·레코드 보기·결과 필터·에디터 탭과 여러 연결 동시 사용·수동 커밋 모드·트리 객체와 DDL·테마, 그때 P3이던(지금 P4) SQL 포맷·SQL 만들기·실행 계획. 나머지는 처음 계획(#5)에 있던 것이다.
  - 만들 때 잴 것: SQL 보존은 콜드 스타트, 여러 연결 동시 사용은 연결 수에 따른 메모리, 결과 필터는 10만 행 스크롤, 새 의존성(SQL 포맷 등)은 실행 파일 크기와 시작 시간(CLAUDE.md 8절).
- #80에서 더한 기능(2026-12-07): P1 이슈 보고서의 남은 일에서 나온 로드맵 밖 기능 제안 24개를 작업지시자 지시로 P2에 넣었다. P2 칸의 에디터 파일 편의, 결과 표 더하기, 내보내기, 자동완성 넓히기, 연결 패널 편의가 그것이다. P3에 있던 내보내기 형식 늘리기(JSON, SQL INSERT)와 Phase 미정이던 XLSX 내보내기도 P2로 옮겼다. 항목과 받을 이슈는 [Task #80 수행계획서](../plans/task_80.md) 3.2절에 있다.
  - 만들 때 잴 것: collation 정렬과 XLSX는 새 의존성의 실행 파일 크기와 시작 시간, 파일 변경 알리기는 대기 메모리. 크면 지연 로딩이나 옵션으로 넣는다(CLAUDE.md 2절).

### Phase 1 진행 순서안

판정을 승인하고(2026-11-22) 이슈 #17~#29로 나눴다. #17 조사 뒤 #30을 더했다(2026-11-23). 이슈마다의 범위는 [Phase 0 판정](phase0_verdict.md) 4절에 있다. #49 조사 뒤 #50을 더했다(2026-12-04). #50의 범위는 이슈 본문과 [DBeaver 대비 기능 차이](dbeaver_gap.md#6-로드맵과-대조) 6절에 있다. #59에서 남은 #30을 P2로 옮기고 P1 MVP 마일스톤을 닫았다(2026-12-07). 닫힌 이슈는 26개다.

- 먼저: #17 스크롤 간헐 정지 조사
- #17에서 나온 후속: #30 결과 표 그리기 비용 줄이기(스크롤 여유). 순서는 작업지시자가 정한다. #59에서 P2로 옮겼다(아래 Phase 2 진행 순서안).
- #49에서 나온 후속: #50 SQL 보존과 파일 열기·저장. 순서는 작업지시자가 정한다. #50에서 만들었다(2026-12-04): 에디터 내용을 설정 폴더에 보존해 다시 열면 되살리고, UTF-8 SQL 파일을 열고 저장하며, 사라질 글이 있으면 묻는다. 설계는 [아키텍처](architecture.md#에디터-작업-공간)에 있다.
1. PostgreSQL로 매일 쓸 수 있게 만든다: 연결 관리와 안전 장치, 결과 테이블 기능, 스키마 트리, 에디터 기능(#18~#25)
2. MySQL/MariaDB, SQLite 드라이버를 추가한다. app 크레이트를 고치지 않고 추가되는지가 core 추상화의 첫 검증이다(#27·#28).
3. SSH 터널(#29)
4. CI(GitHub Actions에서 fmt, clippy, test)도 후보로 둔다(#26).

### Phase 2 진행 순서안

#59에서 나눴다(2026-12-07). 위 Phase별 범위 표의 P2 기능, P1 이슈 보고서의 "남은 일" 가운데 아직 할 것(분류는 [#59 1단계 보고서](../working/task_59_stage1.md) 1.2절), 열려 있던 #30·#45를 담았다. 정한 이유와 검토한 안은 [Task #59 수행계획서](../plans/task_59.md) 3절에 있다. #80에서 로드맵 밖 기능 제안 24개를 받을 이슈 다섯(#81~#85)을 끼우고 #65에 셋을 더했다([Task #80 수행계획서](../plans/task_80.md) 3.2절).

- **나누는 단위**: 함께 설계할 묶음을 이슈 하나로 두되, L(5단계 이상)보다 커질 묶음은 함께 쓸 설계를 정하는 이슈와 그 위에 쌓는 이슈로 나눈다. P1 남은 일은 같은 코드를 고치는 이슈에 넣고, 맞는 기능 이슈가 없는 결함은 영역별 다듬기 이슈로 묶었다.
- **순서 기준**(차례로 본다): ① 선행 관계(core를 넓히는 것이 그것을 쓰는 것보다 앞) ② 작업지시자의 매일 쓰기에 주는 효과(PostgreSQL 중심) ③ 위험을 일찍 확인하는 효과. 항목마다의 근거는 [#59 2단계 보고서](../working/task_59_stage2.md)에 있다.
- 크기는 단계 수로 어림한다(S: 1~2단계, M: 3~4단계, L: 5단계 이상). 이슈를 시작할 때 수행계획서에서 다시 보고, 커지면 나눈다.
- 순서는 작업지시자가 바꿀 수 있다. 순서만 바꾸면 이 표만 고친다. 선행 관계를 바꾸면 그 이슈 본문의 "선행 이슈" 줄과, 본문에 적은 순서 근거("그 앞에 둔다" 등)도 고친다.
- "잴 것"은 그 이슈에서 CLAUDE.md 3절 지표, 8절(새 의존성의 실행 파일 크기와 시작 시간), [IME 체크리스트](../manual/ime_checklist.md)(새 입력란)대로 확인할 것이다.

| 순서 | 이슈 | 제목 | 범위 | 선행 | 크기 | 잴 것 |
|---|---|---|---|---|---|---|
| 1 | [#60](https://github.com/johndoekim/DA-DB/issues/60) | Phase 2-1: 테마(OS의 밝게·어둡게 따르기) | GPUI Kit의 밝은·어두운 테마와 OS 설정 따르기. 운영 표시가 두 테마에서 눈에 띄는지 | - | S | 콜드 스타트 |
| 2 | [#61](https://github.com/johndoekim/DA-DB/issues/61) | Phase 2-2: 에디터 탭 | 탭 여러 개(새로, 닫기, 옮기기), 탭마다 에디터 글과 결과, 작업 공간 형식의 탭 항목(#50이 대비함), 탭마다 연결을 둘 자리 설계. P1 남은 일: 작업 공간 결함·확인 9개, 닫기 확인 창이 쌓임 | - | L | 콜드 스타트(탭 되살리기), 대기 메모리, 한글 입력(탭 이름을 고칠 수 있게 하면) |
| 3 | [#62](https://github.com/johndoekim/DA-DB/issues/62) | Phase 2-3: 여러 연결 동시 사용(탭마다 연결) | 연결 여러 개를 함께 열기(연결마다 세션과 트리 연결), 탭마다 연결 고르기, 연결 패널의 연결된 행 여러 개, 상태 줄과 운영 표시가 탭의 연결을 따름, 끊기·닫기 확인을 연결마다, `measure_memory.ps1`을 연결 여러 개로 넓히기. P1 남은 일: 늦은 묻기 창이 다른 창 위에 뜸, 결과 전체 메모리 상한 등 5개 | #61 | L | 연결 수(1·3·5)에 따른 대기 메모리, 콜드 스타트 |
| 4 | [#63](https://github.com/johndoekim/DA-DB/issues/63) | Phase 2-4: 수동 커밋 모드 | 연결마다 자동·수동 커밋 전환, 커밋·롤백 버튼, core에 커밋 방식과 "취소가 트랜잭션을 깨는지" 능력, PostgreSQL·MySQL·SQLite 구현(#35 상태 칸 위에). P1 남은 일: 트랜잭션과 열린 결과 10개 | #62 | L | 쿼리 취소(취소 경로가 바뀌면) |
| 5 | [#64](https://github.com/johndoekim/DA-DB/issues/64) | Phase 2-5: 실행 기록 | 실행한 SQL을 연결·시각·결과와 함께 설정 폴더에 남기고, 찾아서 에디터에 다시 넣기. 비밀번호가 든 문장을 남기지 않는 규칙(CLAUDE.md 7절), 보존 한도 | #62 | M | 콜드 스타트(기록은 열 때 읽는다), 대기 메모리, 한글 입력(검색칸) |
| 6 | [#65](https://github.com/johndoekim/DA-DB/issues/65) | Phase 2-6: 자동완성 다듬기 | P1 남은 일 12개: 문맥 오판(`DISTINCT ON`, `extract` 등), 큰 스크립트에서 키마다 다시 나누기, 별칭·중복 열, 실제 앱과 IME 확인. #80에서 더함: `*` 펼치기, 키워드 대소문자 자동, 서브쿼리·CTE 범위 | - | L | 큰 스크립트의 키 입력 비용, 한글 입력 |
| 7 | [#81](https://github.com/johndoekim/DA-DB/issues/81) | Phase 2-21: 에디터 파일·실행 편의 | 최근 파일, 끌어다 놓아 열기, 다른 프로그램의 파일 변경 알리기(열린 파일만 감시), UTF-8이 아닌 파일, 전체 실행 단축키(#80) | #61 | M | 대기 메모리(파일 감시), 실행 파일 크기(인코딩 변환), 콜드 스타트 |
| 8 | [#30](https://github.com/johndoekim/DA-DB/issues/30) | 결과 표 그리기 비용 줄이기(스크롤 여유) | 막대를 끄는 동안 자리만 그리기, 표를 스크롤하는 동안 바뀌지 않은 패널을 다시 그리지 않기, UI 스레드 우선순위 조사. 함께 본 것: Alt 키가 놓친 프레임을 만드는지, 셀 선택 비용, PostgreSQL 값 표시의 핫패스 할당 | #17(닫힘) | M | 10만 행 스크롤(자식 세션에서 `main`과 번갈아) |
| 9 | [#45](https://github.com/johndoekim/DA-DB/issues/45) | 성능 측정을 자식 세션에서 돌리기 | 측정 스크립트를 자식 세션에서 돌리고 기준값을 다시 잡아 판정 기준으로 삼는다. P1 남은 일: 측정 스크립트 결함 12개, 큰 스키마를 펼친 채 스크롤 재측정, 자식 세션 스크립트 결함과 확인 스크립트를 저장소에 둘지 | - | L | 콜드 스타트, 대기 메모리, 10만 행 스크롤 기준값(자식 세션) |
| 10 | [#66](https://github.com/johndoekim/DA-DB/issues/66) | Phase 2-7: 값 패널과 레코드 보기 | 고른 셀의 전체 값(긴 글, JSON 정리, 바이트), 한 행을 세로로 보기. 읽기만 하고 편집은 #71. 별도 패널이라 #30과 앞뒤가 자유롭다 | - | M | 10만 행 스크롤(패널을 연 채), 대기 메모리 |
| 11 | [#67](https://github.com/johndoekim/DA-DB/issues/67) | Phase 2-8: 결과 필터 | 받은 행을 열 조건으로 거르기(값을 옮기지 않고 번호 배열로), 정렬·복사·CSV와 맞추기, 더 받을 행이 남은 결과에서의 동작, 셀 편집(#71)과 함께 볼 점. P1 남은 일: 결과 표·CSV 결함 11개 | #30 | L | 10만 행 스크롤, 10만 행 거르기 시간, 한글 입력(필터 칸) |
| 12 | [#82](https://github.com/johndoekim/DA-DB/issues/82) | Phase 2-22: 결과 표 더하기 | `COPY … TO STDOUT` 결과를 표로, 서버에서 다시 정렬, 범위 선택 복사, 이전 결과 고정 탭, collation 정렬(의존성이 크면 지연 로딩·옵션)(#80) | #67 | L | 10만 행 스크롤, 실행 파일 크기와 콜드 스타트(collation), 대기 메모리(고정 탭) |
| 13 | [#83](https://github.com/johndoekim/DA-DB/issues/83) | Phase 2-23: 내보내기 넓히기 | JSON·SQL INSERT·XLSX 내보내기(P3·미정에서 옮김), 다시 실행해 내보내기, CSV 구분자·인코딩(#80) | #67 | M | 실행 파일 크기와 콜드 스타트(XLSX), 내보내는 동안 메모리 |
| 14 | [#68](https://github.com/johndoekim/DA-DB/issues/68) | Phase 2-9: 트리 객체 종류 늘리기 | core 카탈로그에 인덱스, 제약(PK·UNIQUE·FK·CHECK), 함수·프로시저, 시퀀스, 트리거를 더하고 PostgreSQL·MySQL·SQLite 구현, 트리 노드. P1 남은 일: 트리 결함·확인과 트리 스크롤 시나리오 8개 | - | L | 트리 스크롤(시나리오를 이 이슈에서 만든다), 큰 스키마 펼치기 시간 |
| 15 | [#69](https://github.com/johndoekim/DA-DB/issues/69) | Phase 2-10: DDL 보기와 객체 정보 | 테이블·뷰·함수 등의 DDL 보기(PostgreSQL은 테이블 DDL을 직접 만든다), 객체 정보 화면(열·제약·인덱스) | #68 | L | - |
| 16 | [#84](https://github.com/johndoekim/DA-DB/issues/84) | Phase 2-24: 자동완성 넓히기 | 함수·타입 후보, 자동완성 항목만 담는 작은 설정 화면(앱의 첫 설정 화면)(#80) | #68 | M | 콜드 스타트(설정 읽기), 한글 입력(설정 화면) |
| 17 | [#70](https://github.com/johndoekim/DA-DB/issues/70) | Phase 2-11: 셀 편집 1 - 결과 열의 출처와 바꾸는 SQL | core 결과 열에 출처(테이블, 열), 드라이버가 채우기, 행을 가리킬 키(PK는 이미 있다. NOT NULL UNIQUE는 #68 뒤), 바꾸는 SQL을 만드는 순수 함수, 편집할 수 없는 결과 판별 | - | M | 실행 파일 크기(SQLite 열 메타데이터 기능), 10만 행 스크롤 |
| 18 | [#71](https://github.com/johndoekim/DA-DB/issues/71) | Phase 2-12: 셀 편집 2 - 편집 화면과 저장 | 셀 편집(값 패널 포함), 바뀐 셀 표시, 저장·되돌리기, 읽기 전용·운영 표시·실행 전 확인(CLAUDE.md 7절), 저장은 늘 트랜잭션 안에서(자동 커밋이어도). 행 추가·삭제는 수행계획서에서 정한다 | #63, #66, #67, #70 | L | 10만 행 스크롤, 한글 입력(셀 편집기) |
| 19 | [#72](https://github.com/johndoekim/DA-DB/issues/72) | Phase 2-13: 연결·키체인·TLS·SSH 다듬기 | P1 남은 일 21개: 키체인 쓰기 실패 뒤 처리, 비밀값이 메모리에 오래 남음, CA 파일 경로, SSH 키 파일 경로와 known_hosts 결함 등 | - | L | 실행 파일 크기(zeroize 등 새 의존성) |
| 20 | [#73](https://github.com/johndoekim/DA-DB/issues/73) | Phase 2-14: 연결 폴더 | 연결 파일 형식에 폴더(형식 버전 7. 6은 #63이 썼다), 패널에서 폴더 펼치기·접기, 연결을 폴더로 옮기기 | #72 | M | 콜드 스타트(연결 파일 읽기), 한글 입력(폴더 이름) |
| 21 | [#74](https://github.com/johndoekim/DA-DB/issues/74) | Phase 2-15: DBeaver 연결 정보 가져오기 | DBeaver 작업 공간의 연결과 폴더 읽기, 저장된 자격 증명을 키체인으로, 연결 유형(Production 등)과 읽기 전용을 운영 태그와 읽기 전용으로(CLAUDE.md 7절), 가져올 연결 고르기, 옮기지 못하는 설정 알리기 | #73 | M | 실행 파일 크기(새 의존성이 들면) |
| 22 | [#85](https://github.com/johndoekim/DA-DB/issues/85) | Phase 2-25: 연결 패널 편의 | 패널 접기·너비 저장, 연결 복제, 연결 테스트 버튼, 새 SQLite 파일 만들기, 트리 이름 검색(#80) | #73, #68 | L | 트리 검색 시간, 패널 스크롤, 콜드 스타트, 한글 입력(검색칸) |
| 23 | [#104](https://github.com/johndoekim/DA-DB/issues/104) | Phase 2-26: 셀 편집 3 - 행 추가 | 고칠 수 있는 결과에 새 행 더하기, 같은 변경 목록·저장 길, 저장한 새 행을 키로 다시 읽어 서버가 정한 값 보이기. #71에서 나눴다 | #71 | M | 10만 행 스크롤, 한글 입력(새 행의 칸) |
| 24 | [#75](https://github.com/johndoekim/DA-DB/issues/75) | Phase 2-16: 실행·드라이버 다듬기 | P1 남은 일 21개: PostgreSQL 값(먼 timestamp, 재귀 깊이, 추가 타입), MySQL 드라이버(`COM_QUIT`, 취소 연결의 DB, 큰 패킷 버퍼 등), 취소 순서(`CancelGate`), 문장 판별(`TRUNCATE PARTITION`, `begin`·`end` 이름) | - | L | 쿼리 취소(취소 순서를 고치면) |
| 25 | [#76](https://github.com/johndoekim/DA-DB/issues/76) | Phase 2-17: SQL Server 드라이버 1 - 연결·실행·취소 | TDS를 직접 말하는 드라이버로 연결(TLS 포함. 처음 안은 `tiberius-ng`였다), 읽기 전용을 거는 방법 확인, 묶음 받기, 취소(Attention), 타입 대응, 결과 집합 여럿과 배치 구분 `GO`(MySQL `DELIMITER`와 함께 설계. core와 결과 패널을 고친다), 통합 테스트와 CI, 드라이버 자체는 app을 고치지 않고 더해지는지 | #75 | L | 실행 파일 크기, 콜드 스타트, 쿼리 취소 |
| 26 | [#77](https://github.com/johndoekim/DA-DB/issues/77) | Phase 2-18: SQL Server 드라이버 2 - 카탈로그·DDL·편집·수동 커밋 | #68·#69의 카탈로그와 DDL, #70의 결과 열 출처, #63의 커밋 방식을 SQL Server로 구현 | #63, #69, #70, #76 | M | - |
| 27 | [#129](https://github.com/johndoekim/DA-DB/issues/129) | Phase 2-27: GPUI Kit 0.10.0을 1.1.0으로 올리기 | GPUI가 Zed의 공식 crates.io 판으로 바뀐다. 바뀐 동작 고치기, 한글 입력·화면·취소 확인, P2를 마칠 때의 스크롤 판정 | #30 | M | 콜드 스타트, 대기 메모리, 10만 행 스크롤(목표 판정), 실행 파일 크기, 한글 입력 |

- **#30은 #45의 방법으로 잰다.** 자식 세션에서 `main`과 번갈아 재므로 작업지시자가 PC를 비우지 않아도 된다([성능 측정](../manual/perf_measurement.md#64-main과-비교) 6.4절). 원래 #67 전에 #30을 마치기로 했지만(같은 셀 그리기 경로), 작업지시자가 #67부터 하라고 지시해(2026-12-12) #67을 먼저 했다.
- #66에서 값 패널과 레코드 보기를 만들었다(2026-12-10, [아키텍처](architecture.md#결과-표) "결과 표"). #71은 이 패널의 읽기 전용 에디터를 편집기로 넓히고, 패널 너비와 열림 저장은 #85에서 연결 패널 너비와 함께 본다.
- #68에서 트리에 객체 폴더(함수·프로시저·시퀀스, 제약·인덱스·트리거)를 더했다(2026-12-10, [아키텍처](architecture.md#스키마-트리) "스키마 트리"). #69의 DDL 보기와 객체 정보는 이 객체 노드에서 연다. #70이 기다리던 NOT NULL UNIQUE 키는 고유 제약 조회(`Connection::objects`)와 열의 NOT NULL로 알 수 있다. 측정용 빌드의 트리 스크롤 시나리오 `T2`는 #85의 패널 스크롤 측정에도 쓴다.
- #69에서 DDL 보기와 객체 정보 패널을 만들었다(2026-12-10, [아키텍처](architecture.md#ddl-보기와-객체-정보) "DDL 보기와 객체 정보"). #77·#78은 `Connection::ddl`·`relation_details`·`name_scope`를 구현한다. 객체 패널의 너비와 열림 저장은 #85에서 연결 패널·값 패널과 함께 본다.
- #67에서 결과 거르기를 만들었다(2026-12-12, [아키텍처](architecture.md#결과-표) "결과 표"). 작업지시자가 #67부터 하라고 지시해(2026-12-12) #30보다 먼저 했다. #30의 브랜치는 #67의 행 보기(`RowView`)와 거르기 줄 위에서 다시 잰다. #71의 셀 편집은 거른 표에서 보이는 행 → 받은 행 번호(`RowView::received`)로 고칠 행을 찾는다. #82의 서버 정렬과 범위 선택 복사, #83의 다른 형식 내보내기도 보이는 행(`RowView`)과 쓰는 작업의 조건(`csv_export::start`의 `filters`, #83에서 `export::start`)을 따른다.
- #82에서 결과 표 더하기를 했다(2026-12-13, [아키텍처](architecture.md#결과-표) "결과 표"). PostgreSQL `COPY … TO STDOUT`(text·csv)을 결과로 받고, 받은 행만 정렬한 결과를 서버에서 다시 정렬하고, 범위를 골라 복사하고, 결과를 고정 탭으로 남긴다. collation 정렬은 ICU(실행 파일 약 +1.2 MB)를 넣지 않고 서버 정렬로 대신했다. #83의 다른 형식 내보내기는 CSV처럼 보이는 탭(고정 탭 포함)을 쓴다. #71의 셀 편집은 범위 선택(`RangeSelection`)과 함께 고른 셀이 어디인지 정해야 한다.
- #83에서 내보내기를 넓혔다(2026-12-13, [아키텍처](architecture.md#결과-표) "결과 표"의 "내보내기"). 내보내기 창에서 CSV(구분자, UTF-8 BOM·UTF-8·CP949), JSON, SQL `INSERT`, XLSX를 고르고, 마지막 문장이 읽기면 다시 실행해 모든 행을 표에 받지 않고 파일로 쓴다. XLSX는 새 의존성 없이 `flate2`로 직접 써서 실행 파일이 약 +0.2 MB 커졌다. 고른 형식과 선택지는 앱을 끌 때까지만 기억한다. #85의 설정 화면에서 기본 형식·인코딩을 저장할지 본다.
- #84에서 자동완성을 넓히고 앱의 첫 설정 화면을 만들었다(2026-12-13, [아키텍처](architecture.md#자동완성) "자동완성", [앱 설정](architecture.md#앱-설정)). 식 자리에 내장 함수(DB마다 고른 목록)와 트리 `함수` 폴더의 사용자 함수를, 타입 자리(`::`, `CAST(… AS`, 열 정의, `ALTER … TYPE`)에 내장 타입을 낸다. 설정은 설정 폴더의 `settings.toml`(형식 1)에 두고, 에디터 위 줄의 `설정` 단추와 Ctrl+,로 여는 대화상자에서 바꾼다. 다른 설정(위 #83 메모의 내보내기 기본값 등)은 묶음(`SettingsSection`)과 파일의 표를 더해 붙인다. 사용자 정의 타입은 트리에 타입 폴더가 생기면 같은 길로 낸다.
- #70에서 셀 편집의 바탕을 만들었다(2026-12-13, [아키텍처](architecture.md#셀-편집) "셀 편집"). 결과 열의 출처(드라이버 셋), 고칠 수 있는 결과 판별(테이블 하나만 읽는 문장, 기본 키 또는 NOT NULL 고유 제약), 바꾸는 `UPDATE`·`DELETE`·`INSERT`(서버 설정과 상관없는 값 표기)를 core와 드라이버에 두었다. #77·#78은 `ColumnInfo::origin`이나 `Connection::column_origins`를 채운다.
- #71에서 셀 편집 화면과 저장을 만들었다(2026-12-13, [아키텍처](architecture.md#셀-편집) "셀 편집"). 칸 안 입력란과 값 패널에서 고치고, 행을 지울 표시를 하고, 만든 SQL을 확인 창에 보인 뒤 트랜잭션(또는 저장점) 안에서 저장한다. 문장마다 영향받은 행이 1이 아니면 되돌린다. MySQL 드라이버는 `CLIENT_FOUND_ROWS`를 켰다. 행 추가는 #104로 나눴다(수행계획서 3.7절). 저장 뒤에는 서버에서 다시 읽지 않아, 서버가 바꿔 둔 값(채우기, 반올림, 트리거)은 다시 실행해야 보인다.
- #72에서 연결·키체인·TLS·SSH의 P1 남은 일 21개를 고쳤다(2026-12-13, [아키텍처](architecture.md#연결-저장) "연결 저장", "SSH 터널"). 다른 곳에서 바뀐 연결 파일은 덮어쓰지 않고, 파일 저장이 실패한 변경의 키체인 일은 다음 저장 때 한다. CA·키 파일 경로는 절대 경로나 `~`만 받는다. #73의 연결 폴더는 형식 버전을 올리며 이 충돌 검사(`StoredConnections`)와 경로 규칙 위에서 파일을 고친다.
- #73에서 연결 폴더를 만들었다(2026-12-13, [아키텍처](architecture.md#연결-저장) "연결 저장"의 "연결 폴더"). 연결 파일 형식 7에 폴더(중첩 가능)와 연결의 폴더 칸을 더했고, 배치는 `ConnectionProfile`이 아니라 `ConnectionList`가 든다. 옮기기는 메뉴의 하위 메뉴로만 한다. 끌어 놓기와, 앱을 다시 열 때 폴더 펼침 되살리기는 후속 제안이다(#85의 패널 상태 저장과 함께 본다). #74의 DBeaver 가져오기는 DBeaver 폴더를 이 폴더로 옮긴다.
- #74에서 DBeaver 연결 정보 가져오기를 만들었다(2026-12-14, [아키텍처](architecture.md#연결-저장) "연결 저장"의 "DBeaver 가져오기"). PostgreSQL·MySQL·SQLite 연결과 그 폴더, 저장된 비밀번호를 옮긴다. 연결 유형은 운영 태그와 커밋 방식으로, 읽기 전용은 그대로 옮긴다. TLS 인증서 검증은 끄지 않고 옮긴다(CA 파일과 클라이언트 인증서는 #182부터 경로를 옮긴다). 옮기지 못하는 SSH(DBeaver 안에 저장한 키)와 네트워크 프로필이 있는 연결은 까닭을 보이고 막는다(에이전트와 점프 서버는 #183, 프록시는 #184부터 옮긴다). SQL Server(#76)·Oracle(#78) 드라이버를 더할 때 대응 표(`dadb-config`의 `dbeaver/plan.rs` `DATABASES`)에도 더한다. 그때까지 그 연결은 `지원하지 않는 DB`로 막힌다.
- #85에서 연결 패널 편의를 만들었다(2026-12-14, [아키텍처](architecture.md#연결-패널-편의) "연결 패널 편의"). 패널 접기(Ctrl+B)와 너비·접힘 저장(새 파일 `layout.toml`, 형식 1), 연결 복제(키체인의 비밀값도 복사), 연결 대화상자의 연결 테스트, SQLite 새 파일(`Driver::create_file`), 불러온 트리 노드의 이름 찾기다. 값 패널·객체 패널의 너비와 열림 저장, 내보내기 기본 형식 저장, 폴더 펼침 되살리기, 끌어 놓기, 서버에 묻는 이름 찾기는 범위 밖으로 두었다. 화면 상태는 `layout.toml`에 칸을 더하면 되고, [최종 보고서](../report/task_85_report.md)에서 후속으로 제안한다.
- #104에서 행 추가를 만들었다(2026-12-14, [아키텍처](architecture.md#셀-편집) "셀 편집"의 "행 추가"). 고칠 수 있는 결과의 표 끝에 새 행을 더하고(Alt+Insert), 같은 변경 목록과 저장 길로 `UPDATE`·`DELETE` 뒤에 `INSERT`를 보낸다. 넣은 행은 PostgreSQL·SQLite는 `RETURNING`, MySQL은 준 키나 `LAST_INSERT_ID()`로 다시 읽어 서버가 정한 값(자동 번호, 기본값)을 표에 보인다. 다시 읽지 못한 행은 표에 넣지 않고 알린다. #77·#78의 드라이버도 다시 읽는 방법(방언)을 정해야 한다.
- #75에서 실행·드라이버의 P1 남은 일 21개를 고쳤다(2026-12-14, [아키텍처](architecture.md#driver-trait) "Driver trait", "PostgreSQL 드라이버의 연결과 실행"·"타입 대응", "MySQL 드라이버의 연결과 실행"). PostgreSQL은 범위 밖 `timestamp`와 새 타입(`macaddr`, 기하 타입, `tsvector` 등)을 글로 보이고 값의 중첩을 32겹까지 받는다. MySQL은 닫을 때 끝 인사(`COM_QUIT`)를 보내고 취소 연결은 DB 없이 연다. 문장 판별은 `TRUNCATE PARTITION`을 묻고 `begin`·`end` 같은 이름에 본문 모드를 켜지 않는다. 확인 창은 위험한 줄을 보인다. 끊긴 까닭(서버 메시지)을 보이고, 취소는 앞 결과를 버리는 동안에도 다음 문장을 보내지 않으며, 느리거나 실패한 취소 요청을 알린다. #76·#77·#78의 드라이버는 `execute`에서 취소 표시를 보고(`CancelHandle::reset` 계약), 끝 인사가 있으면 `Connection::close`를, 남은 행을 미리 다 받으면 `ResultStream::fully_read`를 구현한다.
- #76에서 SQL Server 드라이버의 연결·실행·취소를 만들었다(2026-12-19, [아키텍처](architecture.md#sql-server-드라이버의-연결과-실행) "SQL Server 드라이버의 연결과 실행"). 처음 안 `tiberius-ng` 대신 TDS를 직접 말한다([기술 스택](tech_stack.md)). 문장 하나의 결과 여럿(`ResultStream::next_result`, 탭 `2-1`·`2-2`)은 MySQL `CALL`에도 된다. `GO`와 MySQL `DELIMITER`를 구분 줄로 알아듣는다. 드라이버를 더하는 데 app은 고치지 않았다(결과 여럿을 보이는 화면과 측정 모드의 드라이버 고르기는 따로 더했다). #77은 빈 트리를 채운다: 카탈로그·DDL·결과 열 출처(서버의 `COLINFO`·`TABNAME` 토큰을 쓸 수 있는지 본다)·자동완성 함수 목록.
- #77에서 SQL Server의 트리·DDL·객체 정보·셀 편집·수동 커밋·자동완성을 만들었다(2026-12-20, [아키텍처](architecture.md#sql-server-드라이버의-카탈로그와-ddl) "SQL Server 드라이버의 카탈로그와 DDL"). 결과 열의 출처는 편집을 시작할 때 서버에 문장을 다시 묻는다. 토큰(`COLINFO`)으로 받으려면 서버가 키 열을 결과에 더해 읽어 사용자의 쿼리가 느려진다. DB마다 다른 저장 문장(`BEGIN`, 저장점)과 DDL 문장 나누기를 app에서 core로 옮겨, Oracle(#78)을 더할 때는 app을 고치지 않는다.
- #45에서 성능 측정을 자식 세션으로 옮겼다(2026-12-20, [성능 측정](../manual/perf_measurement.md) 1절). 콜드 스타트, 대기 메모리, 쿼리 취소는 자식 세션에서 목표로 판정한다. 스크롤은 작업마다 `main`과 견주고, 놓친 화면 갱신의 목표는 GPUI 버전을 올릴 때와 Phase를 마칠 때 원래 세션에서 판정한다. P2를 마칠 때의 판정은 #129에서(2026-12-23, [최종 보고서](../report/task_129_report.md)), P3를 마칠 때의 판정은 #120에서(2026-12-25, [최종 보고서](../report/task_120_report.md)) 통과했다.
- #30에서 결과 표 스크롤의 프레임 작업을 줄였다(2026-12-21, [문제 기록](../troubleshootings/datatable_large_window_scroll.md) "프레임 작업 줄이기"). 스크롤 막대를 한 화면 이상씩 연달아 끄는 동안은 셀 글자 대신 흐린 막대를 그리고, 멈추면 글자를 그린다. 표를 스크롤하는 동안 에디터, 연결 패널, 탭 줄과 도구 줄은 지난 프레임을 다시 쓴다. 2560×1440에서 막대 끌기(S1)의 작업 중앙값이 `main`의 절반이 됐다. 화면 읽기 프로그램을 켠 동안에는 다시 쓰지 않는다. 측정의 휠 시나리오(S2)가 실제보다 가벼운 일을 재던 결함을 고쳤으므로, **P2를 마칠 때의 스크롤 판정은 새 S2로 한다.** 후속 제안 셋: UI 스레드를 멀티미디어 작업(MMCSS)에 넣기, GPUI Kit 올리기(#129에서 했다), GPUI Kit에 열 감싸기 비용을 줄이는 패치 보내기.
- #129에서 GPUI Kit을 1.1.0으로 올렸다(2026-12-23, [1단계 보고서](../working/task_129_stage1.md)). 앱이 그 버전에 맞춰 바꾼 것은 [GPUI 작업 시 주의](../manual/gpui_guide.md)에 #129로 표시했다. 성능 비교는 [3단계 보고서](../working/task_129_stage3.md)에 있다.
- Oracle 드라이버(#78)는 P3로 옮겼다(2026-12-20, 작업지시자 결정). 그 뒤 #112에서 P4로 옮겼다(2026-12-24). 시작 조건(`oracledb`의 공개 취소 API, 업스트림 [#24](https://github.com/oracle/rust-oracledb/issues/24))이 P2 동안 채워지지 않았다. 범위는 이슈 본문 그대로이고, 시작할 때 둘로 나눌지 정한다([기술 스택](tech_stack.md)).
- 새 이슈 #60~#78은 #59에서, #81~#85는 #80에서 등록했다(2026-12-07). #104는 #71에서 행 추가를 나눠 등록했다(2026-12-13). #81~#85는 로드맵 밖 기능 제안을 받는 이슈로, 각각 그 코드를 먼저 고치는 이슈 바로 뒤에 두었다. 제목의 `Phase 2-N`은 등록할 때의 순서이고, 뒤에 순서가 바뀌어도 고치지 않는다.

### Phase 3 진행 순서안

#112에서 정했다(2026-12-24, [수행계획서](../plans/task_112.md)). 목표는 오픈베타다. 다른 사람이 내려받아 설치하고, 문제가 생기면 알릴 수 있어야 한다.

| 순서 | 이슈 | 제목 | 선행 | 상태(2026-12-25) |
|---|---|---|---|---|
| 1 | [#118](https://github.com/johndoekim/DA-DB/issues/118) | Phase 3-6: 바깥에서 바뀐 파일 덮어쓰기 막기 | - | 끝 |
| 2 | [#123](https://github.com/johndoekim/DA-DB/issues/123) | Phase 3-11: 화면 상태와 설정 기억하기 | - | 끝 |
| 3 | [#115](https://github.com/johndoekim/DA-DB/issues/115) | Phase 3-3: 로그와 크래시 기록 | - | 끝 |
| 4 | [#121](https://github.com/johndoekim/DA-DB/issues/121) | Phase 3-9: 셀 저장 때 남의 변경 덮어쓰기 막기 | - | 끝 |
| 5 | [#124](https://github.com/johndoekim/DA-DB/issues/124) | Phase 3-12: 작은 사용성 결함 다듬기 | - | 끝 |
| 6 | [#117](https://github.com/johndoekim/DA-DB/issues/117) | Phase 3-5: PgBouncer 뒤에서 쿼리 실행 | - | 끝 |
| 7 | [#122](https://github.com/johndoekim/DA-DB/issues/122) | Phase 3-10: PostgreSQL 트랜잭션 안의 큰 결과 기다림 없애기 | - | 끝 |
| 8 | [#112](https://github.com/johndoekim/DA-DB/issues/112) | Phase 3-0: P3 범위를 오픈베타로 다시 정하기 | - | 끝 |
| 9 | [#114](https://github.com/johndoekim/DA-DB/issues/114) | Phase 3-2: Windows CI와 릴리스 자동화 | - | 끝 |
| 10 | [#113](https://github.com/johndoekim/DA-DB/issues/113) | Phase 3-1: Windows 배포 패키지 | #112 | 끝 |
| 11 | [#116](https://github.com/johndoekim/DA-DB/issues/116) | Phase 3-4: 버전 표시와 업데이트 알림 | #114 | 끝 |
| 12 | [#119](https://github.com/johndoekim/DA-DB/issues/119) | Phase 3-7: 공개 문서와 라이선스 | #113, #115, #116 | 끝 |
| 13 | [#120](https://github.com/johndoekim/DA-DB/issues/120) | Phase 3-8: 베타 출시 판정 | 위 모두 | 끝. 아홉 항목 모두 통과([보고서](../report/task_120_report.md)). 출시는 작업지시자가 정한다 |
| 14 | [#146](https://github.com/johndoekim/DA-DB/issues/146) | Phase 3-13: 처음 쓰는 사람이 막히는 화면 고치기 | - | 끝 |
| 15 | [#147](https://github.com/johndoekim/DA-DB/issues/147) | Phase 3-14: 화면 배치와 크기 다듬기 | #146 | 끝 |
| 16 | [#148](https://github.com/johndoekim/DA-DB/issues/148) | Phase 3-15: 화면 문구 다듬기 | #147 | 끝 |
| 17 | [#152](https://github.com/johndoekim/DA-DB/issues/152) | Phase 3-16: 영어 화면과 언어 설정 | #148 | 끝 |
| 18 | [#154](https://github.com/johndoekim/DA-DB/issues/154) | Phase 4-1: 테이블 데이터 바로 열기 | - | 끝 |
| 19 | [#155](https://github.com/johndoekim/DA-DB/issues/155) | Phase 4-2: 서버 메시지 보기(NOTICE, PRINT) | - | 끝 |
| 20 | [#156](https://github.com/johndoekim/DA-DB/issues/156) | Phase 4-3: SQL 주석 토글(Ctrl+/) | - | 끝 |
| 21 | [#157](https://github.com/johndoekim/DA-DB/issues/157) | Phase 4-4: 행 복제와 여러 셀 붙여넣기 | - | 끝 |
| 22 | [#210](https://github.com/johndoekim/DA-DB/issues/210) | Phase 3-17: 모아서 본 화면에서 찾은 것 고치기 | #173 | 끝 |
| 23 | [#217](https://github.com/johndoekim/DA-DB/issues/217) | Phase 3-18: SQL Server 암호화 연결에서 긴 SQL을 실행하면 끊기는 문제 | - | 끝 |
| 24 | [#238](https://github.com/johndoekim/DA-DB/issues/238) | README를 베타 출시에 맞게 고치기 | - | 끝 |
| 25 | [#242](https://github.com/johndoekim/DA-DB/issues/242) | ClickHouse의 평문 포트에 연결할 때 가끔 시간 초과로 실패하는 문제 | - | 끝 |
| 26 | [#246](https://github.com/johndoekim/DA-DB/issues/246) | ClickHouse 결과를 열어 두면 SSH 터널에서 가끔 연결이 끊기는 문제 | - | 끝 |
| 27 | [#249](https://github.com/johndoekim/DA-DB/issues/249) | 세션이 시험보다 먼저 끝나면 가끔 실패하는 시험 고치기 | - | 끝 |

- **소스 공개**: 저장소를 공개했고 라이선스는 MIT다. 문제는 GitHub Issues로 받는다(2026-12-31 작업지시자 결정, #238). 버그 신고 양식을 두었고, 릴리스 워크플로가 만드는 배포본은 이 저장소에서 새 버전을 확인한다(#243).
- **작업지시자의 답을 기다리는 것**: 코드 서명에 비용을 들일지, 베타 대상을 Windows로 할지. 답이 올 때까지는 지금 상태를 유지하는 쪽(서명 없음, Windows 64비트)으로 준비한다. 릴리스를 올리는 일은 답을 받은 뒤에 한다.
- #146~#148은 베타 출시 앞의 디자인 검토(2026-12-25)에서 나왔다. #120의 깨끗한 Windows 확인은 이 셋과 #152가 든 배포본으로 했다(2027-01-02).
- 제목의 `Phase 3-N`은 등록할 때의 순서다.
- #154~#157은 DBeaver 25.3.2와 다시 견줘 나온 차이 가운데 매일 쓰는 흐름에 드는 것이라 P3에서 한다(2026-12-26). 제목의 `Phase 4-N`은 등록할 때의 이름이다.

## DBeaver 25.3.2와 다시 견준 차이 (2026-12-26)

이 PC에 깔린 DBeaver 25.3.2 무료판의 명령 목록과 `main`을 견줘 차이 37개를 이슈로 등록했다(#154~#190). 작업지시자가 #154부터 번호 순서대로 머지까지 이어서 진행하라고 지시했다. 매일 쓰는 흐름에 드는 #154~#157은 P3로 옮겨 "Phase 3 진행 순서안"에 넣었고, 나머지는 P4다. 이슈마다 `main`을 배포할 수 있는 상태로 둔다. 비용(#180), 기기(#190), 바깥에 올리는 일은 그때 따로 묻는다. 이 목록이 아래 "Phase 미정 후보"보다 새것이다.

- [#158](https://github.com/johndoekim/DA-DB/issues/158) 외래 키로 연결된 행 열기(끝)
- [#159](https://github.com/johndoekim/DA-DB/issues/159) 서버에서 필터(끝)
- [#160](https://github.com/johndoekim/DA-DB/issues/160) 고른 셀의 합계·평균과 전체 행 수(끝)
- [#161](https://github.com/johndoekim/DA-DB/issues/161) 한 연결에서 여러 DB 보기(끝)
- [#162](https://github.com/johndoekim/DA-DB/issues/162) SQL 포맷(끝)
- [#163](https://github.com/johndoekim/DA-DB/issues/163) 실행 계획 보기(끝)
- [#164](https://github.com/johndoekim/DA-DB/issues/164) SQL 만들기(INSERT, UPDATE, DELETE)(끝)
- [#165](https://github.com/johndoekim/DA-DB/issues/165) 변수와 매개변수(끝)
- [#166](https://github.com/johndoekim/DA-DB/issues/166) 결과 열 숨기기(끝)
- [#167](https://github.com/johndoekim/DA-DB/issues/167) SQL에서 테이블 정의로 바로 가기(끝)
- [#168](https://github.com/johndoekim/DA-DB/issues/168) 서버 전체에서 이름과 데이터 찾기(끝)
- [#169](https://github.com/johndoekim/DA-DB/issues/169) CSV 가져오기(끝)
- [#170](https://github.com/johndoekim/DA-DB/issues/170) DB 간 데이터 복사(끝)
- [#171](https://github.com/johndoekim/DA-DB/issues/171) 백업과 복원(끝)
- [#172](https://github.com/johndoekim/DA-DB/issues/172) 화면에서 테이블 만들기와 고치기(끝)
- [#173](https://github.com/johndoekim/DA-DB/issues/173) ER 다이어그램 보기(끝)
- [#174](https://github.com/johndoekim/DA-DB/issues/174) DB 구조 비교(끝)
- [#175](https://github.com/johndoekim/DA-DB/issues/175) 세션과 락 관리(끝)
- [#176](https://github.com/johndoekim/DA-DB/issues/176) 서버 상태 대시보드(끝)
- [#177](https://github.com/johndoekim/DA-DB/issues/177) 테이블 유지보수 메뉴(끝)
- [#178](https://github.com/johndoekim/DA-DB/issues/178) SQL 템플릿(끝)
- [#179](https://github.com/johndoekim/DA-DB/issues/179) 작업 저장과 다시 실행(끝)
- [#180](https://github.com/johndoekim/DA-DB/issues/180) AI 도우미
- [#181](https://github.com/johndoekim/DA-DB/issues/181) SQL Server Windows 인증과 Active Directory(끝. Entra ID는 넣지 않음)
- [#182](https://github.com/johndoekim/DA-DB/issues/182) TLS 클라이언트 인증서(끝. PKCS#12와 Windows 인증서 저장소는 넣지 않음)
- [#183](https://github.com/johndoekim/DA-DB/issues/183) SSH 에이전트와 점프 서버(끝. `~/.ssh/config`는 읽지 않음)
- [#184](https://github.com/johndoekim/DA-DB/issues/184) SOCKS 프록시(끝. SOCKS5만)
- [#185](https://github.com/johndoekim/DA-DB/issues/185) ClickHouse 드라이버(끝. 셀 편집과 화면에서 테이블 만들기·고치기는 넣지 않음)
- [#186](https://github.com/johndoekim/DA-DB/issues/186) DuckDB 드라이버(끝. 파일만. 메모리 DB와 MotherDuck은 넣지 않음)
- [#187](https://github.com/johndoekim/DA-DB/issues/187) 지원 DB 더 고르기(끝. CockroachDB·TiDB·YugabyteDB를 고쳐 쓰는 #231과 BigQuery #232를 등록했다. 시작은 작업지시자가 정한다. [다음에 지원할 DB](next_databases.md))
- [#188](https://github.com/johndoekim/DA-DB/issues/188) 단축키 바꾸기(끝. 이어서 누르는 두 단계 키와 DBeaver 키 묶음은 넣지 않음)
- [#189](https://github.com/johndoekim/DA-DB/issues/189) 글자 크기, 날짜·숫자 형식, 테마 고르기(끝. 메뉴와 단추의 글자 크기는 Windows 화면 배율에 맡긴다)
- [#190](https://github.com/johndoekim/DA-DB/issues/190) macOS와 Linux 배포본
- [#224](https://github.com/johndoekim/DA-DB/issues/224) 의존성 검사와 시험 제한 시간 고치기(끝. 목록에 없던 것이고 #183의 CI를 보다가 찾았다)
- [#228](https://github.com/johndoekim/DA-DB/issues/228) 다른 스레드의 일을 기다리지 않는 창 시험 고치기(끝. 목록에 없던 것이고 #185를 머지한 뒤의 CI에서 찾았다)
- [#234](https://github.com/johndoekim/DA-DB/issues/234) DuckDB 연결 스레드가 도는 중에 끝나는 프로세스가 죽는 문제 고치기(끝. 목록에 없던 것이고 #186을 머지한 뒤의 CI에서 찾았다)

## DBeaver와의 차이 배치 (2026-12)

#49에서 DA-DB와 DBeaver Community Edition 26.3.0을 견주고, 로드맵에 없던 차이 26개를 배치했다. 차이 목록과 항목별 배치 이유는 [DBeaver 대비 기능 차이](dbeaver_gap.md#6-로드맵과-대조) 6절에 있다. P1~P4에 넣은 것은 위 [Phase별 범위](#phase별-범위) 표에 있다. 이 절의 배치 기준과 본문은 #49 때의 것이고, 그때의 "P3"는 지금의 P4다. 항목마다의 지금 상태는 [같은 문서 8절](dbeaver_gap.md#8-오픈베타-앞에서-다시-견줌-2026-12-24)에 있다.

**배치 기준**(위에서부터 차례로 본다. 1~5를 정한 과정은 [Task #49 수행계획서](../plans/task_49.md#33-로드맵에-배치하는-방식) 3.3절에 있다. 6은 #49 최종 검토에서 더했다. 1~5만으로는 미정으로 둔 항목의 절반가량이 근거가 비었다)
1. P1의 목표인 "PostgreSQL로 매일 쓰기"를 막고 크기가 작으면 P1에 넣는다.
2. 시작 시간, 대기 메모리, 스크롤 성능과 부딪히면(CLAUDE.md 2절) 지연 로딩이나 옵션으로 넣을 수 있을 때만 후보로 두고 그 조건을 적는다.
3. DBeaver에서도 유료판에만 있는 기능은 넣지 않는다. 목표는 무료판 수준이다. DBeaver 문서끼리 엇갈리면 유료로 본다.
4. 함께 설계해야 하는 것은 같은 Phase에 둔다.
5. 크기와 다른 Phase 작업과의 관계를 본다.
6. 매일 쓰기를 막지 않고 지금 쓸 수 있는 다른 방법(SQL로 하기, 비슷한 기능, 앱 밖 도구)이 충분하거나 확인할 수단이 없으면, Phase 미정 후보로 두고 다시 볼 조건을 적는다. 다른 방법이 충분하지 않으면 기준 5로 P2와 P3를 고른다.

**Phase 미정 후보**: 지금은 Phase에 넣지 않는다. 조건이 생기면 다시 본다.

| 항목 | 다시 볼 조건 |
|---|---|
| 연결 유형 여러 개(개발·테스트·운영)와 유형별 기본값 | 운영 태그 말고 유형 구분이 필요하다는 사용 경험이 생기면 |
| 화면에서 테이블 만들기·고치기 | 조건이던 DDL 보기와 객체 정보는 생겼다(#69). 커서 베타 사용자의 요구를 보고 정한다. 구조를 바꾸는 화면이라 안전 장치(읽기 전용, 실행 전 확인)와 함께 설계한다 |
| 템플릿 | 자동완성으로 모자라다는 사용 경험이 생기면 |
| 변수·매개변수 | 값만 바꿔 같은 쿼리를 자주 돌린다는 요구가 생기면. 지금 PostgreSQL·SQLite는 매개변수가 든 문장을 실행하기 전에 막는다(#21, #28) |
| CSV 밖의 가져오기(XLSX 등) | CSV 가져오기(P4)가 생긴 뒤 |
| DB 간 옮기기 | 가져오기가 생긴 뒤 |
| 백업·복원 | 요구가 생기면. DB 기본 도구(pg_dump 등)를 부르는 방식으로 |
| ER 다이어그램 | 조건이던 트리의 FK는 생겼다(#68). 커서 베타 사용자의 요구를 보고 정한다. 그리는 비용이 커서 열 때만 불러온다는 조건으로 |
| 세션·락 관리, 대시보드 | 요구가 생기면. 대시보드는 주기적으로 조회하므로 열어 둔 동안만 돈다는 조건으로 |
| 프록시 | SSH 터널로 닿지 않는 환경이 생기면 |
| 단축키 바꾸기, 자동완성 밖의 환경 설정 | 설정할 거리가 쌓이면. 자동완성 설정 화면은 #80에서 P2(#84)에 넣었고, 뒤에 다른 설정이 붙을 수 있는 틀로 만든다 |
| macOS·Linux 지원(키체인 포함) | 확인할 기기를 마련하면. 한글 입력도 그때 확인한다 |
| AI 채팅 | 옵션(기본 꺼짐)으로만. 외부 서비스로 스키마나 데이터를 보내므로 보낼 내용을 보이고 확인받는 방식과 함께 |

**넣지 않음**: DBeaver 유료판에만 있는 기능(기준 3). 무료판 수준의 차이를 다 채운 뒤 다시 본다.
- 시각적 쿼리 빌더, 분석 차트, 작업 예약, 데이터 비교, 구조를 맞추는 SQL 만들기, 목 데이터 생성, ER 다이어그램 편집, Git 연동(무료판은 확장을 설치해 쓸 수 있으나 페이지 안내는 유료판이다), PostgreSQL 디버거, 클라우드 탐색기
- 스키마 비교도 여기에 있었다. 설치된 무료판에 간단한 구조 비교가 있어 #174에서 넣었다.
- [조사 문서 5절](dbeaver_gap.md#5-dbeaver-유료판-전용-기능-참고)의 나머지는 다른 자리가 있다. MongoDB·Redis는 #5에서 정한 P3 지원 DB 그대로다. 일부 DB의 실행 계획(SQL Server, ClickHouse)은 P3 "실행 계획 보기"에서 그 드라이버를 만들 때 정한다. 유료판 AI 공급자는 "AI 채팅"(미정)을 다시 볼 때 함께 본다.

## Phase 0 진행 순서

막힐 가능성이 큰 것부터 확인하되, 처음부터 최종 크레이트 구조(`app`/`core`/`drivers/postgres`)로 만든다. 통과한 코드는 MVP의 기반으로 쓴다. 각 이슈는 따로 [작업 절차](../manual/hyper_waterfall.md)를 거친다.

| 순서 | 이슈 | 확인하는 위험 | 주요 내용 |
|---|---|---|---|
| P0-1 | [#6](https://github.com/johndoekim/DA-DB/issues/6) | 한글 입력 | Cargo 워크스페이스 뼈대, GPUI Kit을 crates.io 정확한 버전으로 고정, 창과 SQL 에디터(문법 강조 포함), 한글 입력 확인. 콜드 스타트와 대기 메모리의 측정 방법을 정하고 기준값을 잰다. 바이너리 크기를 기록한다 |
| P0-2 | [#7](https://github.com/johndoekim/DA-DB/issues/7) | 스크롤 성능 | core의 `Value`와 결과 묶음 타입 초안, 가짜 데이터 10만 행 × 20열로 DataTable 스크롤, 보이는 셀만 문자열로 변환. 프레임 시간 측정 방법을 정하고 판정한다 |
| P0-3 | [#8](https://github.com/johndoekim/DA-DB/issues/8) | 쿼리 취소 | Driver·Connection trait, PostgreSQL 드라이버의 묶음 단위 스트리밍과 서버 측 취소, testcontainers 통합 테스트. `sqlx`에 서버 측 취소 요청이 없어 `tokio-postgres`로 바꿨다. 취소 뒤 서버에서 멈출 때까지 최대 30ms(통합 테스트, release) |
| P0-4 | [#9](https://github.com/johndoekim/DA-DB/issues/9) | 전체 흐름 | tokio 런타임과 GPUI 연결, 연결 정보 입력(저장하지 않음), 쿼리 실행 → 결과 표, 스크롤하면 다음 묶음 요청, 취소 버튼. 합격 기준 전체(한글 입력과 성능 지표 4개)를 재고 Phase 0 판정 보고서와 Phase 1 이슈 계획을 낸다. 스크롤을 뺀 넷이 통과했다([Phase 0 판정](phase0_verdict.md)) |

- P0-1과 P0-2는 DB 없이 GPUI만 확인한다. GPUI가 맞지 않는 것으로 드러나도 DB 쪽 작업이 버려지지 않는다.
- P0-4의 연결 정보는 입력만 받고 저장하지 않는다. 키체인 저장은 Phase 1에서 한다. 비밀번호는 Phase 0에서도 로그와 에러 메시지에 남기지 않는다.

## Phase 0 합격 기준

판정 결과(2026-11-22)는 [Phase 0 판정](phase0_verdict.md)에 있다. 한글 입력(Windows), 쿼리 취소, 콜드 스타트, 대기 메모리는 통과했고, 10만 행 스크롤은 간헐 정지로 기준을 넘었다.

| 항목 | 기준 | 확인 방법 |
|---|---|---|
| 한글 입력 | Phase 0에 있는 입력란에서 [IME 체크리스트](../manual/ime_checklist.md) 1~5번 항목이 Windows Microsoft IME로 모두 통과. 아직 없는 입력란(셀 편집, 검색창 등)은 그 기능을 만드는 Phase에서 확인한다 | P0-1(SQL 에디터), P0-4(SQL 에디터, 연결 정보 입력란)에서 직접 확인 |
| 10만 행 스크롤 | release 빌드에서 10만 행 × 20열을 끝까지 스크롤하는 동안 프레임 시간이 한 프레임(60Hz 기준 16.7ms)을 넘지 않음 | [성능 측정](../manual/perf_measurement.md) 6절(창 1280×800과 2560×1440) |
| 쿼리 취소 | `SELECT pg_sleep(60)` 실행 중 취소하면 다음 프레임에 UI가 취소 상태로 바뀌고, 1초 안에 서버에서 그 연결(백엔드 pid)의 `pg_stat_activity.state`가 `active`에서 벗어남. 연결은 끊지 않고 유지한다(`pg_stat_activity`는 연결마다 한 행이고 쉬는 연결도 마지막 쿼리 문자열을 보여 주므로, 쿼리 문자열이 사라지는지로 판정하지 않는다) | P0-3 통합 테스트, P0-4에서 직접 확인 |
| 콜드 스타트 | release 빌드에서 실행부터 에디터에 입력할 수 있을 때까지 1초 미만 | [성능 측정](../manual/perf_measurement.md) 3절 |
| 대기 메모리 | PostgreSQL에 연결하고 결과가 없는 상태에서 150MB 미만 | [성능 측정](../manual/perf_measurement.md) 4절. P0-4에서 다시 잰다 |

- 측정은 Windows에서 한다. macOS와 Linux의 한글 입력은 확인할 기기를 마련하면 확인하고, 그전까지는 판정 보고서에 "미확인"으로 적는다.
- 10만 행을 받은 뒤의 메모리는 목표 없이 기록만 한다. 결과 스트리밍이 제대로 되는지 보는 참고값이다.

**통과하지 못했을 때**
- 한글 입력이나 스크롤: 먼저 원인이 GPUI Kit 쪽인지, 우회할 수 있는지 조사해 `mydocs/troubleshootings/`에 남긴다. 우회할 수 없으면 UI 프레임워크를 다시 검토하는 이슈를 등록한다. 프레임워크를 바꿀지는 작업지시자가 정한다.
- 쿼리 취소: PostgreSQL 드라이버 크레이트를 바꾼다. Driver trait 뒤에 있으므로 app 크레이트는 바뀌지 않는다.
- 콜드 스타트나 메모리: 원인을 측정해 보고하고, 어떻게 할지는 작업지시자가 정한다.

## GitHub 마일스톤 대응

이슈를 등록할 때 아래 마일스톤을 지정한다.

| Phase | 마일스톤 |
|---|---|
| Phase 0 | P0 스파이크 |
| Phase 1 | P1 MVP |
| Phase 2 | P2 |
| Phase 3 | P3 |
| Phase 4 | P4 |
