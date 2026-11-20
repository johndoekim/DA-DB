---
kind: canonical
status: active
canonical: mydocs/tech/roadmap.md
last_verified: 2026-11-20
---

# 단계별 범위

기능 범위를 판단할 때 이 문서를 본다. 현재 단계와 범위 밖 기능을 다루는 규칙은 [CLAUDE.md 6절](../../CLAUDE.md)에 있다.

- **Phase 0, 스파이크 (주말 분량)**: PostgreSQL 연결 → 쿼리 에디터 → 10만 행 DataTable. **한글 입력과 스크롤 성능을 확인**한다. 여기서 막히면 UI 프레임워크 선택부터 다시 검토한다.
- **Phase 1, MVP**: PostgreSQL, MySQL/MariaDB, SQLite 지원. 연결 관리(키체인 저장), 스키마 트리, SQL 에디터(문법 강조, 기본 자동완성), 결과 테이블(정렬, 복사, CSV 내보내기), 쿼리 취소, SSH 터널.
- **Phase 2**: SQL Server, ClickHouse, DuckDB 추가. DBeaver 연결 정보 가져오기, 셀 편집, 실행 기록.
- **Phase 3**: MongoDB, Redis(전용 화면), Oracle(선택 설치).

## GitHub 마일스톤 대응

이슈를 등록할 때 아래 마일스톤을 지정한다.

| Phase | 마일스톤 |
|---|---|
| Phase 0 | P0 스파이크 |
| Phase 1 | P1 MVP |
| Phase 2 | P2 |
| Phase 3 | P3 |
