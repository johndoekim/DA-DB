---
kind: snapshot
status: active
canonical: mydocs/tech/dbeaver_gap.md
last_verified: 2026-12-04
---

# DBeaver 대비 기능 차이 (2026-12 기준)

DA-DB에 있는 기능과 DBeaver Community Edition의 기능을 영역별로 견준 시점 기록이다. 기능 범위를 정할 때 참고한다. 차이를 어느 Phase에 넣을지는 [로드맵](roadmap.md)이 정본이다. 조사 과정은 [Task #49 수행계획서](../plans/task_49.md)에 있다.

## 1. 기준

- **DA-DB**: `main`의 `c9ecae8`(#29 SSH 터널 머지, 2026-12-04). 작업마다의 최종 보고서(`mydocs/report/`)를 읽고, "없다"고 적은 기능은 코드에서 다시 확인했다.
- **DBeaver**: Community Edition(무료판) 26.3.0(2026-11-30 릴리스). 유료판(Lite, Enterprise, Ultimate, Team)에만 있는 기능은 5절에 따로 둔다. 목표는 무료판 수준이다.
- **무료판 여부 판단**: GitHub 위키의 세 가지를 본다. 기능 페이지의 판 안내 문구("This feature is available in … editions only"), 위키 목록의 "Available only in PRO" 표시, [Community Edition](https://github.com/dbeaver/dbeaver/wiki/Community-Edition) 페이지다. 확인한 날은 2026-12-04다.
- **표시**
  - 있음: 위키에서 무료판에 있다고 확인했다.
  - 유료판만: 판 안내 문구나 PRO 표시가 있다.
  - 엇갈림: 위키 페이지끼리 다르게 말한다.
  - 미확인: 이번에 문서로 확인하지 못했다. 기억으로 채우지 않았다.
- 표의 행은 DBeaver 쪽에서 확인한 기능이다. 두 쪽에 모두 있어 견줄 거리가 없는 것(문법 강조 등)은 넣지 않았다.

## 2. 요약

DA-DB는 "연결 → 스키마 트리 → SQL 작성 → 실행 → 결과 보기·복사·CSV" 흐름을 PostgreSQL, MySQL/MariaDB, SQLite에서 갖췄다. 이 흐름 안의 묶음 단위 스트리밍, 쿼리 취소, 안전 장치, 한글 입력은 공들여 만들었고, 시작 시간과 대기 메모리는 DBeaver보다 훨씬 작다(4절).

차이는 이 흐름 바깥에 있다.
- **작업 공간**: 에디터가 하나이고 내용을 저장하지 않는다. 연결은 한 번에 하나다. 실행 기록이 없다.
- **데이터 수정**: 결과 표에서 값을 고칠 수 없다. 결과 필터, 값 패널, 레코드 보기가 없다.
- **객체 정보**: 트리는 스키마, 테이블·뷰, 열까지다. DDL 보기, 객체 편집 화면, SQL 만들기가 없다.
- **트랜잭션**: 자동 커밋만 있다.
- **주변 도구**: 가져오기, CSV 밖의 내보내기, DB 간 옮기기, 실행 계획 보기, SQL 포맷, ER 다이어그램, 세션·락 관리, 대시보드, 백업·복원, 테마와 설정이 없다.

지원 DB도 3개로 DBeaver보다 훨씬 적다. 다만 목표를 9개로 정한 것은 로드맵의 결정이다.

## 3. 영역별 비교

### 3.1 지원 DB

| 기능 | DBeaver CE | DA-DB |
|---|---|---|
| 관계형 DB | 있음. JDBC 드라이버로 여러 DB를 쓰고, 드라이버 관리자에서 드라이버를 내려받거나 더한다 | PostgreSQL, MySQL/MariaDB, SQLite. 드라이버는 실행 파일에 들어 있다 |
| MongoDB, Redis | 엇갈림. 각 페이지는 "available in Lite, Enterprise, and Ultimate editions only"라고 하지만, Community Edition 페이지는 지원 DB로 꼽는다 | 없음 |

### 3.2 연결

| 기능 | DBeaver CE | DA-DB |
|---|---|---|
| 여러 연결 동시 사용 | 있음. 연결된 것만 보는 필터, 스크립트마다 연결 고르기, 스크립트마다 따로 연결 열기 | 없음. 한 번에 연결 하나. 연결하면 에디터용과 트리용 연결 둘을 맺는다 |
| 연결 폴더 | 있음 | 없음. 목록 하나 |
| 연결 유형 | 있음. 개발·테스트·운영 유형마다 배경색, 자동 커밋, SQL 실행 확인 | 일부. 운영 태그 하나만 있다. 켜면 목록에 `운영`, 연결된 동안 에디터 위에 빨간 띠, 읽기 전용이 기본값 |
| 읽기 전용 | 있음. 데이터 편집, 구조 변경, 스크립트 실행, 가져오기를 막는다 | 있음. DB 서버에 걸고 연결 직후 정말 걸렸는지 확인한다. 걸리지 않으면 연결을 실패로 돌린다 |
| TLS | 있음 | 있음. 다섯 가지 모드, CA 파일, 실패 이유별 안내, 상태 줄의 암호화 표시 |
| SSH 터널 | 있음 | 있음. 비밀번호·개인 키 인증, 처음 보는 서버의 지문 확인, 바뀐 호스트 키 거절. PostgreSQL과 MySQL/MariaDB |
| 프록시 | 있음 | 없음 |
| 드라이버 관리자 | 있음 | 해당 없음. 드라이버를 실행 파일에 넣는다 |

### 3.3 스키마 트리와 객체

| 기능 | DBeaver CE | DA-DB |
|---|---|---|
| 트리의 객체 | 있음. 위키는 "schemas, tables, views, procedures, and more"라고만 한다. 인덱스·제약·FK·트리거·시퀀스·사용자를 하나씩 보이는지는 미확인 | 스키마 → 테이블·뷰(보통, 분할, 뷰, 구체화 뷰, 외부 테이블) → 열(타입, NOT NULL, PK). 펼칠 때 불러온다 |
| 객체 편집 화면 | 있음. 객체의 속성과 하위 항목을 보이고, 화면에서 테이블을 만들고 고친다 | 없음 |
| DDL 보기 | 있음 | 없음 |
| SQL 만들기 | 있음. 트리와 결과 표에서 SELECT, INSERT, UPDATE, DELETE, MERGE, DDL | 일부. 이름 넣기(따옴표 규칙 포함), `SELECT * FROM … LIMIT 200;` 넣기 |
| ER 다이어그램 | 있음(보기). 편집과 다이어그램에서 테이블 만들기는 유료판만 | 없음 |

### 3.4 SQL 에디터

| 기능 | DBeaver CE | DA-DB |
|---|---|---|
| 스크립트 여러 개와 파일 저장 | 있음. 스크립트를 여러 개 열고, 프로젝트의 Scripts 폴더에 파일로 저장한다 | 없음. 에디터 하나이고 내용을 저장하지 않아, 앱을 닫으면 쓴 SQL이 사라진다 |
| 자동완성 | 있음 | 있음. 키워드, 스키마·테이블·열, `FROM` 뒤 테이블에 별칭 붙이기, `별칭.` 뒤 열 |
| SQL 포맷 | 있음 | 없음 |
| 템플릿 | 있음 | 없음 |
| 변수 | 있음. 변수 패널(`@set`). `:name` 같은 매개변수 문법은 미확인 | 없음. `$1` 같은 매개변수 SQL은 보내기 전에 막고 값을 직접 쓰라고 안내한다 |
| 실행 계획 | 있음. 표 보기. PostgreSQL·MySQL은 무료판, SQL Server·ClickHouse 등은 유료판만. 그림 보기는 미확인 | 없음. `EXPLAIN`을 직접 실행하면 결과 표에 글자로 보인다 |
| 실행 기록 | 있음. Query Manager가 실행을 기록하고 거른다 | 없음 |

### 3.5 결과 표

| 기능 | DBeaver CE | DA-DB |
|---|---|---|
| 셀 편집 | 있음 | 없음 |
| 필터 | 있음 | 없음 |
| 정렬 | 있음 | 있음. 백그라운드에서 정렬한다. 더 받을 행이 남았으면 받은 행만 정렬하고 그렇다고 알린다 |
| 값 패널 | 있음. 셀 값을 보고 고친다 | 없음. 셀에는 200자까지 보이고, 전체 값은 복사로 꺼낸다 |
| 레코드 보기(한 행을 세로로) | 있음(Tab으로 바꾼다) | 없음 |
| 복사 | 있음 | 있음. 셀·행·열, 머리글과 함께. 엑셀에 붙이면 칸이 나뉜다 |

### 3.6 트랜잭션

| 기능 | DBeaver CE | DA-DB |
|---|---|---|
| 자동·수동 커밋 전환 | 있음. 수동 커밋, 스마트 커밋, 트랜잭션 로그 | 없음. 자동 커밋이고 `BEGIN`/`COMMIT`을 직접 쓴다. 쓰기 문장이 실행 중일 때 다시 실행하거나 연결을 바꾸려 하면 묻는다. 커밋하지 않은 트랜잭션이 있을 때 연결 바꾸기 확인은 #35 |

### 3.7 데이터 옮기기

| 기능 | DBeaver CE | DA-DB |
|---|---|---|
| 내보내기 | 있음. CSV, DBUnit, JSON, Markdown, 소스 코드, SQL, TXT, XML, XLSX, HTML | CSV만. 더 받을 행이 남은 결과는 남은 행을 이어 받아 파일에 바로 쓴다 |
| 가져오기 | 있음. CSV, XLSX, XML. 매핑 전략 고르기는 유료판만 | 없음 |
| DB 간 옮기기 | 있음 | 없음 |
| 백업·복원 | 있음. DB의 기본 클라이언트 도구(pg_dump 등)를 부른다 | 없음 |

### 3.8 관리와 모니터링

| 기능 | DBeaver CE | DA-DB |
|---|---|---|
| 세션 관리자 | 있음(일부 DB는 유료판만) | 없음 |
| 락 관리자 | 있음 | 없음 |
| 대시보드 | 있음(페이지 안내에 Community가 있다) | 없음 |

### 3.9 화면과 환경

| 기능 | DBeaver CE | DA-DB |
|---|---|---|
| 테마 | 있음. Light, Dark, Classic | 없음. GPUI Kit 기본 테마 |
| 단축키 바꾸기 | 있음 | 없음 |
| 환경 설정 | 있음 | 없음. 설정 화면이 없다 |
| 다른 OS | 미확인 | Windows에서만 확인한다(키체인, 한글 입력, 성능 측정). macOS·Linux는 키체인을 쓰지 않고 연결할 때 비밀번호를 묻는다 |

### 3.10 AI

| 기능 | DBeaver CE | DA-DB |
|---|---|---|
| AI 채팅 | 있음. OpenAI, GitHub Copilot, Ollama. 다른 공급자(Claude, Gemini, Azure OpenAI, Bedrock, Grok)는 유료판만. AI 자동완성은 26.1에서 빠졌다 | 없음 |

## 4. DA-DB에서 공들인 것

**DBeaver와 견준 값**

| 지표 | DA-DB | DBeaver |
|---|---|---|
| 콜드 스타트 | 177~184 ms(10회 중앙값, #29) | 약 5.2초 |
| 대기 메모리 | 106.6~107.1 MB(PostgreSQL에 연결, #29) | 약 606 MB |

DBeaver 값은 다른 프로젝트(DBDelve)가 다른 기기(M1 Pro)에서 잰 것이라 같은 조건의 비교는 아니다([배경 조사](background_research.md#성능-목표-비교)). 쿼리 실행 시간은 DB 서버와 네트워크가 정하므로 견주지 않는다(CLAUDE.md 2절).

**DA-DB 쪽 사실**(DBeaver와 견주지 않았다)
- 큰 결과: 1,000행이나 4 MiB 단위로 받아 오고, 10만 행 스크롤 판정을 통과했다(#23). CSV 내보내기는 100만 행에 약 1초, 메모리는 0.5 MB 안팎 늘었다(#23).
- 쿼리 취소: 누른 뒤 화면이 취소 상태로 바뀌기까지 최대 31 ms, 서버에서 쿼리가 멈추기까지 최대 26 ms다(#29, 바로 연결, 5회). 늦게 닿은 취소가 다음 쿼리를 멈추지 않는다(#22).
- 읽기 전용: 연결 직후 정말 걸렸는지 확인하고, 걸리지 않으면 연결하지 않는다(#20).
- 위험한 SQL 확인: 직접 만든 낱말 나누기로 문자열·주석 안의 단어는 세지 않는다. CTE, `DO` 블록, MySQL 저장 프로그램 안까지 본다(#20, #27).
- 한글 입력: Windows Microsoft IME로 에디터와 입력란을 자동으로 확인한다(`scripts/check_ime.ps1`).
- SSH 터널: 로컬 포트를 열지 않아 터널에서도 DB 호스트 이름으로 TLS 인증서를 검증한다(#29).

## 5. DBeaver 유료판 전용 기능 (참고)

목표 밖이다. 위키의 판 안내 문구나 PRO 표시로 확인했다.

- 시각적 쿼리 빌더, 분석 차트(Lite 이상)
- 작업 예약, 데이터 비교, 스키마 비교, 목 데이터 생성, ER 다이어그램 편집(Enterprise 이상)
- Git 연동(무료판은 확장을 설치해 쓴다), PostgreSQL 디버거, 클라우드 탐색기
- 일부 DB의 실행 계획(SQL Server, ClickHouse 등)과 세션 관리자(Redshift 등)
- AI 공급자 일부(Claude, Gemini, Azure OpenAI, Bedrock, Grok)
- MongoDB, Redis는 엇갈림(3.1절)

## 6. 로드맵과 대조

**로드맵에 이미 있는 것**
- 지원 DB: P2 SQL Server·Oracle, P3 ClickHouse·DuckDB·MongoDB·Redis
- P2 기능: DBeaver 연결 정보 가져오기, 셀 편집, 실행 기록
- 열린 P1 이슈: #30 결과 표 그리기 비용, #35 커밋하지 않은 트랜잭션이 있을 때 연결 바꾸기 확인, #36 연결을 바꾸면 결과 패널 비우기

**로드맵에 없는 차이와 배치**

2026-12-04에 #49에서 배치했다. 배치 기준(기준 1~5)과 지금의 배치는 [로드맵](roadmap.md#dbeaver와의-차이-배치-2026-12)이 정본이다. 기준 3(유료판 전용)에 걸린 항목은 없다. 26개 모두 무료판에 있는 기능에서 나왔다.

| 번호 | 항목 | 영역 | 배치 | 이유 |
|---|---|---|---|---|
| 1 | SQL 보존(앱을 다시 열면 남음)과 SQL 파일 열기·저장 | 3.4 | P1(#50) | 앱을 닫으면 쓴 SQL이 사라져 매일 쓰기를 막는다. 에디터 하나로 할 수 있어 작다(기준 1) |
| 2 | 에디터 탭 여러 개 | 3.4 | P2 | 3과 함께 "탭마다 연결"로 설계한다(기준 4). 1이 있으면 에디터 하나로도 매일 쓸 수 있다 |
| 3 | 여러 연결 동시 사용 | 3.2 | P2 | 2와 묶음. 세션과 연결 패널 상태를 넓히는 큰 작업이다(기준 4·5). 연결 수에 따른 메모리를 함께 잰다(기준 2) |
| 4 | 연결 폴더 | 3.2 | P2 | DBeaver 연결 정보 가져오기(P2)와 함께 둔다. 가져올 연결에 폴더가 있다(기준 4) |
| 5 | 연결 유형 여러 개(개발·테스트·운영)와 유형별 기본값 | 3.2 | 미정 | 가장 중요한 구분(운영)은 운영 태그로 이미 있다 |
| 6 | 수동 커밋 모드 | 3.6 | P2 | `BEGIN`/`COMMIT`을 직접 쓰면 되므로 매일 쓰기를 막지 않는다. #35(P1)의 트랜잭션 상태 확인 위에 쌓는다(기준 5) |
| 7 | 결과 필터 | 3.5 | P2 | 셀 편집(P2)과 같은 결과 표 작업이라 함께 설계한다(기준 4). 표를 그리는 경로에 닿으면 스크롤을 잰다(기준 2) |
| 8 | 값 패널과 레코드 보기 | 3.5 | P2 | 셀 편집이 값 패널을 쓴다(기준 4). 지금도 복사로 전체 값을 꺼낼 수 있다 |
| 9 | 트리의 객체 종류 늘리기(인덱스, 제약·FK, 함수 등) | 3.3 | P2 | SQL Server·Oracle 드라이버가 들어오는 P2에 core 카탈로그를 한 번 넓혀, 드라이버마다 한 번에 만든다(기준 5) |
| 10 | DDL 보기와 객체 정보 화면 | 3.3 | P2 | 9와 같은 카탈로그 작업이다(기준 4) |
| 11 | 화면에서 테이블 만들기·고치기 | 3.3 | 미정 | 구조를 바꾸는 큰 화면이고 SQL로 할 수 있다. 10이 생긴 뒤 다시 본다 |
| 12 | SQL 만들기(INSERT, UPDATE, DELETE, DDL) | 3.3 | P3 | 9·10의 카탈로그를 쓴다(기준 5). 이름 넣기와 `SELECT` 넣기는 이미 있다 |
| 13 | SQL 포맷 | 3.4 | P3 | 매일 쓰기를 막지 않는다. 포맷 크레이트를 쓰면 실행 파일 크기와 시작 시간을 잰다(기준 2) |
| 14 | 템플릿 | 3.4 | 미정 | 자동완성과 겹친다 |
| 15 | 변수·매개변수 | 3.4 | 미정 | 요구를 보고 정한다. 값 입력란이 생기면 한글 입력 확인 대상도 는다 |
| 16 | 실행 계획 보기 | 3.4 | P3 | `EXPLAIN`을 실행하면 글자로는 이미 보인다. DB마다 계획 형식이 달라 지원 DB가 갖춰진 뒤가 낫다(기준 5). DBeaver 무료판도 SQL Server·ClickHouse는 없다 |
| 17 | 내보내기 형식 늘리기(JSON, SQL INSERT, XLSX 등) | 3.7 | P3(XLSX는 미정) | CSV 내보내기 경로를 그대로 쓸 수 있다. XLSX는 새 의존성이라 크기를 먼저 잰다(기준 2) |
| 18 | 가져오기 | 3.7 | 미정 | 쓰기 경로라 읽기 전용·운영 표시와 맞춰야 한다. 셀 편집(P2) 뒤 |
| 19 | DB 간 옮기기 | 3.7 | 미정 | 18 뒤 |
| 20 | 백업·복원 | 3.7 | 미정 | DB 기본 도구를 부르는 기능이다. 요구를 보고 정한다 |
| 21 | ER 다이어그램 | 3.3 | 미정 | 그리는 비용이 커서 열 때만 불러온다는 조건(기준 2). 트리에 FK(9)가 들어온 뒤 |
| 22 | 세션·락 관리, 대시보드 | 3.8 | 미정 | SQL로 조회할 수 있다. 대시보드는 열어 둔 동안만 돈다는 조건(기준 2) |
| 23 | 프록시 | 3.2 | 미정 | SSH 터널로 대부분 닿는다 |
| 24 | 테마, 단축키, 환경 설정 | 3.9 | P2(테마), 미정(단축키, 설정 화면) | GPUI Kit에 밝은·어두운 테마(`ThemeMode`)가 있어 테마 고르기는 작다. 설정 화면은 설정할 거리가 쌓이면 |
| 25 | macOS·Linux 지원(키체인 포함) | 3.9 | 미정 | 확인할 기기가 없다. 로드맵의 "측정은 Windows에서 한다"와 같다 |
| 26 | AI 채팅 | 3.10 | 미정 | 옵션(기본 꺼짐)으로만(기준 2). 외부로 보낼 내용을 보이고 확인받는 방식과 함께 |

## 7. 출처

모두 2026-12-04에 읽었다. 위키 주소는 `https://github.com/dbeaver/dbeaver/wiki/` 뒤에 페이지 이름을 붙인다.

- 릴리스: https://github.com/dbeaver/dbeaver/releases (26.3.0이 Latest)
- 판 비교표(유료판끼리): https://dbeaver.com/edition/
- 위키 목록과 무료판 소개: (목록) https://github.com/dbeaver/dbeaver/wiki, `Community-Edition`
- 연결: `Separate-Connections`, `Manage-Connections`, `Connection-Types`, `Create-Connection`, `Driver-Manager`
- 트리와 객체: `Database-Navigator`, `Database-Object-Editor`, `Properties-Editor`, `New-Table-Creation`, `SQL-Generation`
- SQL 에디터: `Script-Management`, `SQL-Templates`, `Variables-panel`, `Query-Execution-Plan`
- 결과 표: `Data-Filters`, `Value-Panel`, `Shortcuts`(레코드 보기)
- 트랜잭션: `Auto-and-Manual-Commit-Modes`
- 데이터 옮기기: `Data-export`, `Data-import`, `Data-migration`, `Backup-Restore`, `Mock-Data-Generation`
- 관리: `Session-Manager-Guide`, `Lock-Manager`, `Dashboards`
- 화면: `User-Interface-Themes`, `Shortcuts`
- AI: `AI-Smart-Assistance-in-DBeaver-Community`, `AI-integration-with-OpenAI`, `AI-integration-with-GitHub-Copilot`, `AI-integration-with-Ollama`
- 유료판: `Visual-Query-Builder`, `Task-Scheduler`, `Project-team-work`, `MongoDB`, `Redis`
