---
kind: snapshot
status: active
canonical: mydocs/tech/background_research.md
last_verified: 2026-11-23
---

# 배경 조사 요약 (2026-11 기준)

> 2026-11-19 조사 기준("지원 DB 선정 근거" 절은 2026-11-20 조사). 경쟁 제품 수치(실행 시간, 메모리 등)는 각 프로젝트가 직접 밝힌 값이므로 인용 전에 다시 확인할 것.

경쟁 제품이나 프레임워크 선택 배경이 필요할 때 이 문서를 본다. 특정 시점의 조사 기록이므로 수치와 현황은 시간이 지나면 달라진다.

## 성능 목표 비교

이 프로젝트의 성능 목표([CLAUDE.md 3절](../../CLAUDE.md))와 DBeaver 측정값을 나란히 둔 표다.

| 지표 | 목표 | 참고: DBeaver |
|---|---|---|
| 콜드 스타트 | 1초 미만 | 약 5.2초 (DBDelve 측 측정) |
| 대기 메모리 | 150MB 미만 | 약 606MB (M1 Pro, DBDelve 측 측정) |
| 10만 행 결과 스크롤 | 놓친 화면 갱신이 휠 스크롤 0.1%, 스크롤 막대 끌기 0.5% 이하 | – |
| 쿼리 취소 | 누르는 즉시 UI에 반영 | – |

## DBeaver가 무거운 이유

- Java로 만들었고, 그 위에 **Eclipse RCP**(OSGi 플러그인 구조)를 쓴다. 무거운 원인은 두 가지가 겹친 것이다.
  - JVM: 시작할 때 클래스를 불러오고 JIT가 예열되는 시간, 힙을 미리 크게 잡는 메모리 구조, GC.
  - Eclipse 플랫폼: 시작할 때 플러그인을 대량으로 불러온다. 체감상 Java 자체보다 이쪽 비중이 크다.
- 장점: **JDBC 생태계**. 거의 모든 DB 업체가 JDBC 드라이버를 공식으로 내놓기 때문에 많은 DB를 쉽게 지원할 수 있다. Rust에서는 마이너 DB로 갈수록 드라이버가 없거나 미성숙하다.

## Rust로 바꾸면

- **좋아지는 것**: 시작 속도, 대기 메모리, 설치 크기, 큰 결과를 처리할 때 GC로 인한 끊김.
- **거의 그대로인 것**: 쿼리 실행 시간(DB 서버가 결정), 데이터를 받아오는 속도(대부분 네트워크가 병목), 스크롤 성능(언어보다 UI 가상 스크롤 구현이 좌우).
- **백엔드만 Rust로 바꾸면 효과가 작다.** 무거움의 큰 부분이 JVM과 Eclipse UI에 있으므로, UI까지 네이티브로 가야 체감이 달라진다.

## 경쟁 현황

| 분류 | 프로젝트 | 메모 |
|---|---|---|
| Tauri (Rust + 웹 UI) | DBX (t8y2/dbx) | 가장 활발. 약 20MB, 지원 DB 수 많음. 지향점이 이 프로젝트와 가장 비슷한 경쟁자 |
| | Tabularis | PostgreSQL, MySQL/MariaDB, SQLite. SQL 노트북, 시각적 EXPLAIN, 플러그인 |
| | SqlKit | Tauri v2 + Vue. AI 에이전트 기능 중심 |
| | QoreDB, DataZen, TableR 등 | 비슷한 구성의 소규모 프로젝트 |
| 네이티브 UI | **DBDelve** | **GPUI 기반. 같은 기술 스택의 직접 경쟁자.** 초기 알파 단계, Windows 지원은 실험적. DBeaver 연결 정보 가져오기 지원 |
| | DBFlux | GPUI 기반, 키보드 중심. 매우 초기 |
| TUI | rainfrog | PostgreSQL, MySQL, SQLite. vim 키 바인딩 |
| | sabiql | PostgreSQL 전용. psql을 감싸는 방식 |
| | gobang | 2021년 이후 개발 중단 |

정리하면, Tauri 기반 "가볍고 여러 DB 지원" 자리는 붐빈다. UI까지 네이티브인 쪽은 DBDelve 말고는 비어 있다. 대부분 생긴 지 1년이 안 된 프로젝트라, 꾸준히 관리하는 것 자체가 경쟁력이 된다.

## UI 프레임워크 비교 (GPUI를 고른 이유)

| | GPUI + gpui-component | egui | iced | Slint |
|---|---|---|---|---|
| 대용량 테이블 | 기본 제공 (행·열 가상 스크롤) | 행 가상 스크롤만 | 기본 테이블은 기능 약함 (0.14 기준 열 너비 조절 기능 부족) | 직접 구현할 가능성 높음 |
| SQL 에디터 | 기본 제공 (Tree-sitter, LSP) | 직접 구현 | text_editor 위에 직접 구현 | 직접 구현 |
| 한글 입력 | 양호 | 약함 | 양호 (winit 기반) | 확인 필요 |
| 안정성 | 상용 앱(Longbridge Pro)에서 사용 중. API 변동 잦음 | 가장 안정적 | 1.0 이전 | 1.x. 데스크톱 기능은 2025년 가을부터 보강 중 |
| 탈락 사유 | – | 한글 입력, 완성도 | 테이블과 에디터를 직접 만들어야 함 | 테이블과 에디터 부족 |

- 비교표의 일부(한글 지원, 테이블 기능)는 gpui-component 측이 작성한 비교를 참고한 것이라 그쪽에 유리하게 쓰였을 수 있다. Phase 0에서 직접 확인할 것.
- Tauri는 개발이 가장 쉽지만, 경쟁 제품과 차별점이 없어서 제외했다.
- Slint 라이선스: 오픈소스 앱이면 GPLv3로 무료(내 코드는 MIT/Apache 가능), 비공개 데스크톱 앱이면 Royalty-free 라이선스.

## 지원 DB 선정 근거 (2026-11)

목표 지원 DB를 "점유율 상위 5개 정도"로 정하면서 찾아본 자료다. 결정은 관계형 5개(PostgreSQL, MySQL/MariaDB, SQLite, SQL Server, Oracle)이고, 검토한 안은 [Task #5 수행계획서 3.1절](../plans/task_5.md)에 있다.

**DB-Engines 순위 (2026년 7월)**

| 순위 | DB | 점수 |
|---|---|---|
| 1 | Oracle | 1132 |
| 2 | MySQL | 846 |
| 3 | Microsoft SQL Server | 698 |
| 4 | PostgreSQL | 687 |
| 5 | MongoDB | 386 |
| 6 | Snowflake | 216 |

- 2026년 3월에도 상위 5개의 순서가 같았다. 2026년 상반기에 점수가 가장 많이 오른 DB는 PostgreSQL이다.
- DB-Engines 점수는 검색량, 구인 공고, 질문 수 같은 관심도 지표다. 실제 설치 수나 사용량이 아니다.

**Stack Overflow 개발자 설문 (2025)**

- 많이 쓰는 DB는 PostgreSQL, MySQL, SQLite 순이다. 4~5위는 인용한 출처마다 다르다(Redis, DynamoDB, SQL Server 등).
- 비율도 출처마다 다르다. PostgreSQL을 예로 들면 49%(전문 개발자)로 적은 곳과 58%로 적은 곳이 있다. 인용할 때는 공식 결과 페이지에서 다시 확인한다.

**정리**

- 기업 쪽 지표(DB-Engines)에서는 Oracle과 SQL Server가 강하다. 개발자 쪽 지표(설문)에서는 PostgreSQL, MySQL, SQLite가 강하다.
- 관계형 5개를 고르면 두 지표의 상위권을 모두 포함한다. MongoDB만 빠지는데, 결과가 표가 아니라서 전용 화면이 필요하므로 뒤로 미뤘다.

**Rust 드라이버 현황 (2026-11)**

- SQL Server: `tiberius`는 사실상 관리가 멈췄다. 커뮤니티 포크 `tiberius-ng`가 이어받았고, SQL Server 2017~2022와 Azure SQL로 테스트한다고 밝힌다.
- Oracle: Oracle이 직접 관리하는 순수 Rust 드라이버 `oracledb`가 베타로 나왔다. Instant Client가 필요 없다. 이 밖에 개인이 만든 순수 Rust 드라이버(`oracle-rs`, 같은 이름의 예전 `oracledb` 0.x)도 있다. 널리 쓰이던 `oracle` 크레이트는 ODPI-C 기반이라 실행 시 Oracle 클라이언트가 필요하다.
- `sqlx`가 서버 측 쿼리 취소를 지원하는지는 찾지 못했다. `tokio-postgres`(`postgres`)는 `CancelToken`으로 PostgreSQL 취소 요청을 보낸다. PostgreSQL 문서에 따르면 취소 요청은 보낸다고 반드시 효과가 있는 것이 아니다. 서버가 이미 쿼리를 끝냈으면 아무 일도 일어나지 않는다.

## 참고 링크

- gpui-component: https://github.com/longbridge/gpui-component / 문서: https://longbridge.github.io/gpui-component/docs/
- Zed (GPUI 소스): https://github.com/zed-industries/zed
- DBDelve: https://github.com/ShayanAbbas1/dbdelve
- DBFlux: https://github.com/0xErwin1/dbflux
- DBX: https://github.com/t8y2/dbx
- Tabularis: https://tabularis.dev
- SqlKit: https://github.com/geek-fun/sqlkit
- rainfrog: https://github.com/achristmascarl/rainfrog
- sabiql: https://github.com/riii111/sabiql
- DB-Engines 2026년 7월 순위(HelloGitHub 정리): https://hellogithub.com/en/report/db-engines
- 2026년 DB 순위 분석(Redgate): https://www.red-gate.com/simple-talk/databases/what-are-the-top-database-platforms-in-2026-a-look-at-the-latest-data/
- Stack Overflow Developer Survey 2025: https://survey.stackoverflow.co/2025/technology/
- tiberius-ng 소개(Rust 포럼): https://users.rust-lang.org/t/tiberius-ng-a-maintained-continuation-of-the-tiberius-sql-server-driver/142157
- tiberius-ng: https://docs.rs/crate/tiberius-ng/latest
- oracledb(Oracle 공식): https://docs.rs/crate/oracledb/latest
- oracle-rs: https://github.com/stiang/oracle-rs
- postgres `CancelToken`: https://docs.rs/postgres/0.19.5/postgres/struct.CancelToken.html
- PostgreSQL 취소 요청(libpq): https://www.postgresql.org/docs/17/libpq-cancel.html
