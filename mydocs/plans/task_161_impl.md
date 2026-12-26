# Task #161 구현계획서: 한 연결에서 여러 DB 보기

| 항목 | 값 |
|---|---|
| 이슈 | #161 |
| 브랜치 | `task/161-server-databases` |
| 마일스톤 | P4 |
| 수행계획서 | [task_161.md](task_161.md) |
| 작성일 | 2026-12-26 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

**목표:** 저장된 연결 하나로 그 서버의 다른 DB를 트리에서 보고 탭마다 골라 SQL을 실행한다.

## 공통 제약

- `app`은 DB 종류로 갈라지지 않는다. 다른 DB를 보이는 드라이버인지는 `Connection`에 묻는다.
- 비밀번호를 열린 연결에 남기지 않는다.
- 화면 문구는 두 언어로 쓴다. 폴더 이름은 `다른 데이터베이스` / `Other databases`, 이름 표기는 `{연결 이름} / {DB}`다.
- 시작할 때와 연결할 때 서버에 더 묻지 않는다. 목록은 폴더를 펼칠 때 읽는다.

## 검토 시 주의할 점

- `USE`를 실행한 뒤의 이름표와, 다시 연결한 뒤의 이름표(2단계)
- 이름이 같은 연결 둘에서 각각 연 DB의 이름표(2단계)
- 저장된 연결을 끊거나 지울 때 연 DB의 실행 중인 쓰기를 묻는지(2단계)
- 저장된 연결은 닫혀 있고 DB만 열려 있는 상태(되살린 탭에서 연결)의 트리(3단계)
- 연결 행이나 폴더를 접었을 때 열린 운영 DB가 표시에서 빠지지 않는지(3단계)

---

## 1단계: DB 목록과 지금 DB 이름 (core, 드라이버)

**파일**
- 생성: `crates/core/src/database.rs`(`DatabaseInfo { name }`, `OtherDatabases { None, Listed }`, `DatabaseWatch`)
- 수정: `crates/core/src/driver.rs`(`Connection::other_databases() -> OtherDatabases`, `Connection::databases() -> Result<Vec<DatabaseInfo>, QueryError>`, `Connection::database_watch() -> Option<Arc<DatabaseWatch>>`. 모두 기본 구현이 있다), PostgreSQL·SQL Server 드라이버의 `catalog.rs`와 `connection.rs`
- 테스트: `crates/drivers/postgres/tests/catalog.rs`, `crates/drivers/sqlserver/tests/catalog.rs`

- [ ] **1. 테스트**: 다른 DB 둘(이름에 따옴표와 대문자), 연결을 받지 않는 DB, 권한이 없는 DB를 만들고 `databases()`가 열 수 있는 것만 이름순으로 주고 지금 DB·시스템 DB·템플릿을 빼는지 본다. 받은 이름으로 그대로 연결된다. SQL Server는 `USE` 뒤 `database_watch`가 바뀌고, 실패한 `USE`에는 그대로다. MySQL과 SQLite는 `OtherDatabases::None`이다.
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 2단계: 열린 연결 (app, config)

**파일**
- 수정: `crates/app/src/live.rs`(`LiveKey::Database(ConnectionId, DatabaseKey)`, `ConnectLabel.database`, `ConnectLabel::shown()`), `session.rs`(`Session::database()`), `main_view.rs`(연결, 끊기, 이름, 기록), `sql_workspace.rs`, `crates/config/src/workspace.rs`(형식 6, `SavedTab.database`), `crates/config/src/profile.rs`(`ConnectionProfile::with_database`)
- 테스트: `main_view/tests/databases.rs`, `workspace.rs`의 시험

- [ ] **1. 테스트**: DB를 열면 고른 탭이 그 DB를 쓰고 드라이버가 그 DB 이름·읽기 전용·커밋 방식으로 연결된다. 이름표가 `운영 / sales`다. `USE` 뒤 이름표가 바뀐다. 이미 열린 DB는 탭만 붙는다. 저장된 연결을 끊거나 지우면 연 DB도 닫히고, 실행 중인 쓰기가 있으면 한 번만 묻는다. 앱을 다시 열면 탭이 그 DB를 가리키고 `연결하기`로 연다. 실행 기록에 DB 이름이 남는다.
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 3단계: 트리와 화면 (app)

**파일**
- 수정: `catalog_session.rs`(`LoadTarget::Databases`), `catalog_tree.rs`(`NodeKind::Databases`, `NodeKind::Database`), `panel_rows.rs`(`PanelRow::Database`, `LiveRow::Database`), `connection_panel.rs`(행, 메뉴, 단추), `completion_items.rs`(루트의 폴더 건너뛰기)
- 테스트: 각 파일의 시험과 `main_view/tests/databases.rs`
- 문서: `README.md`, `mydocs/tech/architecture.md`, `mydocs/tech/roadmap.md`

- [ ] **1. 테스트**: 폴더가 스키마 앞에 접혀 있고 펼칠 때만 목록을 읽는다. 스키마가 하나뿐이면 폴더가 있어도 그 스키마를 펼친다. 이름을 두 번 누르면 연결한다. 연 DB는 연결 행 아래에 제 트리로 보이고, 운영 표시·탭 수·트랜잭션·오류가 보인다. 연결 행을 접으면 열린 DB 수가 보인다. 메뉴로 끊는다. 이름 찾기에 DB 이름이 걸린다. 자동완성의 스키마 후보에 폴더가 섞이지 않는다.
- [ ] **2. 구현**
- [ ] **3. 연결 수에 따른 메모리 측정**
- [ ] **4. 확인, 단계 보고서, 커밋**

---

## 마무리: 최종 보고서와 PR

- [ ] 전체 확인(Windows, Linux), 최종 보고서, push와 PR(`closes #161`), 머지
