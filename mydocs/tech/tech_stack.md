---
kind: decision
status: active
canonical: mydocs/tech/tech_stack.md
last_verified: 2026-11-21
---

# 기술 스택

드라이버를 추가하거나 의존성을 고를 때 이 표를 따른다. 표에 없는 크레이트를 새로 넣을 때는 CLAUDE.md 8절(코딩 규칙)에 따라 바이너리 크기와 시작 시간에 주는 영향을 확인한다.

DB 드라이버는 표에 적힌 것도 후보로 본다. 그 DB 작업을 시작할 때 크레이트가 계속 관리되는지, 실행 중인 쿼리를 서버에서 멈추는 취소를 지원하는지 다시 확인하고 이 표를 고친다. 각 DB를 어느 Phase에서 지원하는지는 [로드맵](roadmap.md)에 있다.

| 영역 | 선택 | 비고 |
|---|---|---|
| UI | **GPUI Kit** (`gpui-kit`, 구 gpui-component) | GPUI와 GPUI Component를 짝 맞춘 버전으로 함께 가져온다. crates.io 정확한 버전으로 고정([GPUI 작업 시 주의](../manual/gpui_guide.md)). DataTable(가상 스크롤), 코드 에디터(Tree-sitter, LSP), 독 레이아웃 기본 제공. SQL 문법 강조는 `tree-sitter-sql` 기능으로 켠다 |
| 비동기 | GPUI executor + 드라이버용 tokio 런타임 | [GPUI 작업 시 주의](../manual/gpui_guide.md) 참고 |
| PostgreSQL, MySQL/MariaDB, SQLite | `sqlx` | Phase 0~1. **서버 측 쿼리 취소를 지원하는지 확인하지 못했다.** PostgreSQL은 Phase 0(P0-3)에서 확인하고, 안 되면 취소를 지원하는 크레이트(예: `tokio-postgres`의 `CancelToken`)로 바꾼다. MySQL, SQLite는 Phase 1에서 따로 확인한다 |
| SQL Server | `tiberius-ng` | Phase 2. sqlx는 MSSQL 지원을 중단했다. 원래 쓰려던 `tiberius`는 사실상 관리가 멈췄고, 커뮤니티 포크 `tiberius-ng`(0.13.1)가 이어받았다(2026-11 확인) |
| Oracle | `oracledb` (Oracle 공식) | Phase 2. 순수 Rust 드라이버라 Instant Client가 필요 없어 기본 빌드에 넣는 것이 목표다. 아직 베타다(26.0.0-beta.1, 2026-11 확인). 베타 상태가 문제가 되면 `oracle`(ODPI-C 기반, 실행 시 Instant Client 필요)을 선택 설치로 두는 안으로 돌아간다 |
| ClickHouse | `clickhouse` | Phase 3 |
| DuckDB | `duckdb` | Phase 3 |
| MongoDB | `mongodb` (공식) | Phase 3. 표 형태가 아닌 전용 결과 화면 필요 |
| Redis | `redis` | Phase 3. 전용 화면 필요 |
| 자격 증명 | `keyring` | OS 키체인 사용. 비밀번호를 평문 설정 파일에 저장하지 않는다 |
| 설정 | `serde` + TOML | |

UI 프레임워크로 GPUI를 고른 이유는 [배경 조사](background_research.md#ui-프레임워크-비교-gpui를-고른-이유)에 있다.
