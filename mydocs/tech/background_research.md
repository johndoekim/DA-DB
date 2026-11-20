---
kind: snapshot
status: active
canonical: mydocs/tech/background_research.md
last_verified: 2026-11-20
---

# 배경 조사 요약 (2026-11 기준)

> 2026-11-19 조사 기준. 경쟁 제품 수치(실행 시간, 메모리 등)는 각 프로젝트가 직접 밝힌 값이므로 인용 전에 다시 확인할 것.

경쟁 제품이나 프레임워크 선택 배경이 필요할 때 이 문서를 본다. 특정 시점의 조사 기록이므로 수치와 현황은 시간이 지나면 달라진다.

## 성능 목표 비교

이 프로젝트의 성능 목표([CLAUDE.md 3절](../../CLAUDE.md))와 DBeaver 측정값을 나란히 둔 표다.

| 지표 | 목표 | 참고: DBeaver |
|---|---|---|
| 콜드 스타트 | 1초 미만 | 약 5.2초 (DBDelve 측 측정) |
| 대기 메모리 | 150MB 미만 | 약 606MB (M1 Pro, DBDelve 측 측정) |
| 10만 행 결과 스크롤 | 프레임 드랍 없음 | – |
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
