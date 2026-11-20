---
kind: decision
status: active
canonical: mydocs/tech/tech_stack.md
last_verified: 2026-11-20
---

# 기술 스택

드라이버를 추가하거나 의존성을 고를 때 이 표를 따른다. 표에 없는 크레이트를 새로 넣을 때는 CLAUDE.md 8절(코딩 규칙)에 따라 바이너리 크기와 시작 시간에 주는 영향을 확인한다.

| 영역 | 선택 | 비고 |
|---|---|---|
| UI | **GPUI + gpui-component** | DataTable(가상 스크롤), 코드 에디터(Tree-sitter, LSP), 독 레이아웃 기본 제공 |
| 비동기 | GPUI executor + 드라이버용 tokio 런타임 | [GPUI 작업 시 주의](../manual/gpui_guide.md) 참고 |
| PostgreSQL, MySQL/MariaDB, SQLite | `sqlx` | MVP 범위 |
| SQL Server | `tiberius` | sqlx는 MSSQL 지원을 중단함 |
| ClickHouse | `clickhouse` | |
| DuckDB | `duckdb` | |
| MongoDB | `mongodb` (공식) | 표 형태가 아닌 전용 결과 화면 필요 |
| Redis | `redis` | 전용 화면 필요 |
| Oracle | `oracle` | **실행 시 Oracle Instant Client 필요** → 별도 설치 안내, 기본 빌드에서는 제외 |
| 자격 증명 | `keyring` | OS 키체인 사용. 비밀번호를 평문 설정 파일에 저장하지 않는다 |
| 설정 | `serde` + TOML | |

UI 프레임워크로 GPUI를 고른 이유는 [배경 조사](background_research.md#ui-프레임워크-비교-gpui를-고른-이유)에 있다.
