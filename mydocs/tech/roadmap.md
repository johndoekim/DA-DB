---
kind: canonical
status: active
canonical: mydocs/tech/roadmap.md
last_verified: 2026-11-23
---

# 단계별 범위

기능 범위를 판단할 때 이 문서를 본다. 현재 단계와 범위 밖 기능을 다루는 규칙은 [CLAUDE.md 6절](../../CLAUDE.md)에 있다. 이 문서의 내용을 정한 이유와 검토한 안은 [Task #5 수행계획서](../plans/task_5.md)에 있다.

## 지원 DB 목표

**관계형 DB 5개: PostgreSQL, MySQL/MariaDB, SQLite, SQL Server, Oracle.**

- 5개 모두 같은 SQL 에디터와 표 결과 화면을 쓴다. 그래서 새 DB를 추가할 때 app 크레이트를 고치지 않는다는 원칙(CLAUDE.md 5절)을 지키기 쉽다.
- 5개를 마친 뒤 ClickHouse, DuckDB, MongoDB, Redis로 확장한다. MongoDB와 Redis는 결과가 표가 아니어서 전용 화면이 필요하다.
- 선정에 쓴 순위 자료는 [배경 조사](background_research.md#지원-db-선정-근거-2026-11)에 있다.

## Phase별 범위

| Phase | 지원 DB | 기능 |
|---|---|---|
| Phase 0, 스파이크 | PostgreSQL | SQL 에디터, 10만 행 결과 표, 쿼리 취소. 한글 입력, 스크롤 성능, 쿼리 취소를 확인하는 것이 목적이다. 막혔을 때 할 일(UI 프레임워크 재검토 포함)은 아래 "통과하지 못했을 때"에 있다 |
| Phase 1, MVP | PostgreSQL, MySQL/MariaDB, SQLite | 연결 관리(키체인 저장), 스키마 트리, SQL 에디터(문법 강조, 기본 자동완성), 결과 테이블(정렬, 복사, CSV 내보내기), 쿼리 취소, SSH 터널, 안전 장치(CLAUDE.md 7절: 읽기 전용 모드, 운영 DB 태그와 색상, 위험한 쿼리 실행 전 확인) |
| Phase 2 | SQL Server, Oracle | DBeaver 연결 정보 가져오기, 셀 편집, 실행 기록 |
| Phase 3 | ClickHouse, DuckDB, MongoDB(전용 화면), Redis(전용 화면) | – |

- MVP는 작업지시자가 주로 쓰는 PostgreSQL을 중심에 둔다. MVP 동안 직접 매일 쓰면서 다듬는다.
- Oracle은 Instant Client 없이 쓸 수 있는 순수 Rust 드라이버가 나와서 기본 지원으로 둔다. 드라이버 상태는 [기술 스택](tech_stack.md)에 있다.

### Phase 1 진행 순서안

판정을 승인하고(2026-11-22) 이슈 #17~#29로 나눴다. #17 조사 뒤 #30을 더했다(2026-11-23). 이슈마다의 범위는 [Phase 0 판정](phase0_verdict.md) 4절에 있다.

- 먼저: #17 스크롤 간헐 정지 조사
- #17에서 나온 후속: #30 결과 표 그리기 비용 줄이기(스크롤 여유). 순서는 작업지시자가 정한다.
1. PostgreSQL로 매일 쓸 수 있게 만든다: 연결 관리와 안전 장치, 결과 테이블 기능, 스키마 트리, 에디터 기능(#18~#25)
2. MySQL/MariaDB, SQLite 드라이버를 추가한다. app 크레이트를 고치지 않고 추가되는지가 core 추상화의 첫 검증이다(#27·#28).
3. SSH 터널(#29)
4. CI(GitHub Actions에서 fmt, clippy, test)도 후보로 둔다(#26).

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
