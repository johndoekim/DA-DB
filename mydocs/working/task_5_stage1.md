# Task #5 1단계 보고서: 로드맵, 기술 스택, 배경 조사 문서 개편

| 항목 | 값 |
|---|---|
| 이슈 | #5 |
| 브랜치 | `task/5-project-plan` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_5.md](../plans/task_5.md) (간소 경로: 구현계획은 7절) |
| 작성일 | 2026-11-20 |
| 승인 | 2026-11-20 |

## 1. 한 일

- **[로드맵](../tech/roadmap.md)을 다시 썼다.** 절은 다음과 같다.
  - 지원 DB 목표(관계형 5개)
  - Phase별 범위(표)와 Phase 1 진행 순서안
  - Phase 0 진행 순서(P0-1~P0-4). 이슈 번호 칸은 `–`로 두고 2단계에서 채운다.
  - Phase 0 합격 기준과 통과하지 못했을 때 할 일
  - GitHub 마일스톤 대응(기존 표 유지)
- **[기술 스택](../tech/tech_stack.md)을 고쳤다.**
  - 표 위에 드라이버 재확인 원칙을 넣었다. 드라이버는 그 DB 작업을 시작할 때 관리 상태와 서버 측 취소 지원 여부를 다시 확인한다.
  - `sqlx` 행: 서버 측 취소를 확인하지 못했다는 점을 적었다. PostgreSQL은 P0-3에서 확인하고 안 되면 크레이트를 바꾸며, MySQL과 SQLite는 Phase 1에서 확인한다.
  - SQL Server 행: `tiberius`를 `tiberius-ng`로 바꿨다.
  - Oracle 행: `oracle`(Instant Client 필요, 기본 빌드 제외)을 `oracledb`(Oracle 공식, 순수 Rust, 베타, 기본 빌드 목표)로 바꿨다. 베타 상태가 문제가 되면 돌아갈 안도 적었다.
  - ClickHouse, DuckDB, MongoDB, Redis 행에 지원 Phase를 적었다.
- **[배경 조사](../tech/background_research.md)에 "지원 DB 선정 근거 (2026-11)" 절을 추가했다.**
  - DB-Engines 2026년 7월 순위표와 Stack Overflow 2025 설문, 그리고 두 지표를 비교한 정리
  - Rust 드라이버 현황
  - 참고 링크 9개
  - 문서 맨 위의 조사 기준일 안내에 이 절의 조사일(2026-11-20)을 덧붙였다.

## 2. 계획과 달라진 점

- **로드맵에서 Phase 0의 "주말 분량" 표기를 뺐다.** Phase 0을 이슈 4개로 나눠 각각 작업 절차를 거치게 되어, 주말 분량이라는 추정이 맞지 않게 됐다. 일정 추정을 남겨야 하면 알려 달라.
- **C1 판정에서 템플릿의 자리표시자 링크 5건을 뺐다.** `mydocs/manual/templates/`의 `task_{이슈}.md` 같은 링크다. `main`에 원래 있던 의도된 자리표시자이고, 이번 단계에서 템플릿은 바꾸지 않았다(아래 `git diff main --stat -- mydocs/manual/templates` 출력이 비어 있음). C2와 C3도 templates를 검사에서 제외한다.

## 3. 테스트와 확인 결과

**C1~C4와 `last_verified` 확인** ([Task #1 구현계획서](../plans/task_1_impl.md)의 명령)

```
== C1 깨진 상대 링크 ==
D:\BAK\Source\DA-DB\mydocs\manual\templates\impl.md: task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\report.md: ../plans/task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\report.md: ../plans/task_{이슈}_impl.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\stage.md: ../plans/task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\stage.md: ../plans/task_{이슈}_impl.md
== C2 front matter 누락 ==
== C3 문서 목록 누락 ==
== C4 BOM ==
== last_verified (바꾼 문서 front matter / README 목록) ==
roadmap.md | last_verified: 2026-11-20 | README: 2026-11-20
tech_stack.md | last_verified: 2026-11-20 | README: 2026-11-20
background_research.md | last_verified: 2026-11-20 | README: 2026-11-20
```

- C1: 템플릿 자리표시자 5건 말고는 깨진 링크가 없다(2절 참고).
- C2, C3, C4: 출력 없음(통과).
- `last_verified`: 바꾼 세 문서 모두 front matter와 문서 목록이 2026-11-20으로 같다. 오늘 확인했으므로 고칠 것이 없다.

**템플릿을 바꾸지 않았는지 확인**

```
$ git diff main --stat -- mydocs/manual/templates
(출력 없음)
```

**바뀐 파일**

```
 mydocs/tech/background_research.md | 45 +++++++++++++++++++++++++-
 mydocs/tech/roadmap.md             | 66 +++++++++++++++++++++++++++++++++++---
 mydocs/tech/tech_stack.md          | 16 +++++----
 3 files changed, 114 insertions(+), 13 deletions(-)
```

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 2단계에서 Phase 0 이슈 4개를 등록한 뒤 [로드맵](../tech/roadmap.md)의 "Phase 0 진행 순서" 표 `이슈` 칸(지금은 `–`)에 번호를 채운다.
- 각 Phase 0 이슈 본문의 내용은 로드맵의 표와 합격 기준을 따른다.
