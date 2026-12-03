# Task #49 1단계 보고서: DBeaver 기능 확인과 조사 문서

| 항목 | 값 |
|---|---|
| 이슈 | #49 |
| 브랜치 | `task/49-dbeaver-gap` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_49.md](../plans/task_49.md) |
| 구현계획서 | [task_49_impl.md](../plans/task_49_impl.md) |
| 작성일 | 2026-12-04 |
| 승인 | 작업지시자 지시 "머지 완료 됐으니 작업 진행 쭉 해줘"(2026-12-04)에 따라 멈추지 않고 진행(작업 절차 1절 예외) |

## 1. 한 일

- [DBeaver 대비 기능 차이](../tech/dbeaver_gap.md)를 새로 썼다(`kind: snapshot`). 기준, 요약, 영역별 비교(10개 영역), DA-DB에서 공들인 것, DBeaver 유료판 전용 기능, 로드맵과 대조(로드맵에 없는 차이 26개), 출처로 구성했다.
- [문서 지도](../README.md)의 문서 목록에 한 행을 더하고 `last_verified`를 2026-12-04로 바꿨다.

**DA-DB 기능 다시 확인**(구현계획서 1단계 1번). 이슈 조사에서 "없음"이나 "하나뿐"이라고 한 것을 코드로 확인했다.

| 내용 | 근거 |
|---|---|
| 에디터 내용을 저장하거나 복원하지 않는다 | `crates/app/src/sql_editor.rs`의 `SqlEditor::new`는 빈 에디터(자리표시 글자만)를 만든다. `crates/app`과 `crates/config`에서 에디터 글자를 파일에 쓰거나 읽는 코드를 찾았으나 테스트 도우미(`main_view.rs`의 `editor_text`) 말고는 없다 |
| 연결은 한 번에 하나 | `crates/app/src/connection_panel.rs`의 `ConnectionStatus`(값 하나)와 `active() -> Option<ConnectionId>` |
| 트리의 객체 종류 | `crates/core/src/catalog.rs`의 `RelationKind`(Table, PartitionedTable, View, MaterializedView, ForeignTable). `crates/core/src/driver.rs`의 `Connection`에는 `schemas`, `relations`, `columns`, `search_path`뿐이다 |
| 결과 표의 메뉴와 키 | `crates/app/src/result_panel.rs`의 동작은 `RunFromResults`, `CopySelection`, `CopyWithHeaders`, `ExportCsv` 넷이다. 우클릭 메뉴는 `복사`, `머리글과 함께 복사`, `CSV로 내보내기…`다. 셀 글자는 `CELL_TEXT_MAX_CHARS = 200`에서 자른다 |
| 테마와 설정 화면이 없다 | `crates/app/src`에서 테마를 바꾸는 코드가 없다(`cx.theme()`로 색을 읽기만 한다) |
| macOS·Linux 키체인 | `crates/config/src/keychain.rs`의 `cfg(not(windows))` 갈래, #18 최종 보고서("macOS·Linux에서는 '연결할 때 묻기'만 쓴다") |

**DBeaver 항목 확인**(1단계 2번). 이슈를 등록할 때 위키로 확인하지 못한 항목과 엇갈린 항목을 GitHub 위키 35쪽에서 다시 확인했다.

| 항목 | 결과 |
|---|---|
| 여러 연결 동시 사용, 연결 폴더, 연결 유형(색·자동 커밋·실행 확인), 읽기 전용, 드라이버 관리자 | 무료판에 있음 |
| 객체 편집 화면, DDL 보기, SQL 만들기, 화면에서 테이블 만들기 | 무료판에 있음. 다이어그램에서 테이블 만들기는 유료판만 |
| 트리의 객체 종류 | "schemas, tables, views, procedures, and more"뿐이다. 인덱스·제약 등 하나하나는 미확인으로 적었다 |
| 스크립트 여러 개와 파일 저장, 템플릿, 변수 패널 | 무료판에 있음. `:name` 매개변수 문법은 미확인 |
| 레코드 보기, 자동·수동 커밋(스마트 커밋, 트랜잭션 로그) | 무료판에 있음 |
| 테마(Light, Dark, Classic), 단축키 바꾸기 | 무료판에 있음 |
| mock data generation | 유료판만으로 풀렸다. 페이지 안내 "available in Enterprise, and Ultimate editions only"와 PRO 표시가 같다 |
| 대시보드 | 무료판에 있음. 페이지 안내에 Community가 있다. 판 비교표의 "Server health dashboards"(유료)와는 다른 기능으로 보고 따로 적지 않았다 |
| 실행 계획 | 표 보기가 있다. PostgreSQL·MySQL은 무료판, SQL Server·ClickHouse 등은 유료판만. 그림 보기는 미확인 |
| MongoDB, Redis | 엇갈림으로 남았다. 각 페이지는 유료판만이라 하고, Community Edition 페이지는 지원 DB로 꼽는다 |
| 세션 관리자, 락 관리자, 가져오기, DB 간 옮기기, 백업·복원, 필터, 값 패널 | 무료판에 있음 |
| AI | AI 채팅. OpenAI, GitHub Copilot, Ollama는 무료판, 나머지 공급자는 유료판만. AI 자동완성은 26.1에서 빠졌다 |

## 2. 계획과 달라진 점

- **표의 행을 DBeaver 쪽에서 확인한 기능으로 한정했다.** 두 쪽에 모두 있어 견줄 거리가 없는 것(문법 강조 등)은 넣지 않았다. 위키 문구로 확인하지 못한 행을 늘어놓으면 "미확인"만 많아지고 차이가 묻힌다. DA-DB에만 있는 것과 공들인 것은 4절에 따로 모았다.
- **"다른 OS" 행의 DBeaver 칸은 미확인이다.** 이번에 문서로 확인하지 않았다.
- **유료판 전용 기능 절(5절)에 "일부 DB의 실행 계획과 세션 관리자"를 더했다.** SQL Server와 ClickHouse(DA-DB의 P2·P3 대상)의 실행 계획이 DBeaver 무료판에 없다는 것은 배치에 쓸 수 있는 정보다.

## 3. 테스트와 확인 결과

**C1~C4**
```
== C1
D:\BAK\Source\DA-DB\mydocs\manual\templates\impl.md: task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\report.md: ../plans/task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\report.md: ../plans/task_{이슈}_impl.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\stage.md: ../plans/task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\stage.md: ../plans/task_{이슈}_impl.md
D:\BAK\Source\DA-DB\mydocs\working\task_43_stage5.md: child_session.md
== C2
== C3
== C4
```
- 템플릿 자리표시자 5건은 판정에서 뺀다(구현계획서 공통 제약).
- `task_43_stage5.md`의 한 건은 `main`에 원래 있던 것이다. `perf_measurement.md`의 한 줄을 grep 출력 그대로 인용한 것이라 링크가 원래 문서 기준이다. 인용을 바꾸지 않으려고 고치지 않았다.
- 이번에 새로 건 앵커 두 개를 직접 확인했다: `background_research.md`의 `## 성능 목표 비교`(14행), `task_49.md`의 `### 3.3 로드맵에 배치하는 방식`(53행).

**문구 점검**(1단계 4번): `dbeaver_gap.md`에서 `빠르`, `속도`를 찾았고 출력이 없다. 4절은 시작 시간과 메모리만 견주고 "쿼리 실행 시간은 견주지 않는다"고 적었다.

**바뀐 파일**
```
$ git diff --name-only main   (커밋 전, 새 파일 제외)
mydocs/README.md
mydocs/plans/task_49.md
mydocs/plans/task_49_impl.md
$ git status --short
 M mydocs/README.md
?? mydocs/tech/dbeaver_gap.md
```
`mydocs/` 밖은 바뀌지 않았다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계는 [조사 문서 6절](../tech/dbeaver_gap.md#6-로드맵과-대조)의 "로드맵에 없는 차이" 26개를 배치한다.
- 배치 기준 3(유료판 전용은 넣지 않음)에 걸리는 것은 26개 가운데 없다. 26개는 모두 무료판에 있는 기능에서 나왔다. 유료판 전용 기능은 5절에만 있다.
- 실행 계획은 SQL Server·ClickHouse에서 DBeaver도 유료판만이다. 실행 계획 보기를 배치할 때 "어느 DB부터"를 함께 적는다.
