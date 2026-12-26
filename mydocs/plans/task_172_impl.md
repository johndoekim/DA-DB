# Task #172 구현계획서: 화면에서 테이블 만들기와 고치기

| 항목 | 값 |
|---|---|
| 이슈 | #172 |
| 브랜치 | `task/172-table-designer` |
| 마일스톤 | P4 |
| 수행계획서 | [task_172.md](task_172.md) |
| 작성일 | 2026-12-27 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

**목표:** SQL을 쓰지 않고 테이블을 만들고 고치고, 객체의 이름을 바꾸고 지운다. 실행하기 전에 SQL을 보이고 확인받는다.

## 공통 제약

- 방언마다 다른 것은 core의 `table_design`에만 있다. `app`은 `supports(dialect, feature)`에 묻는다.
- 바뀐 것만 문장에 쓴다. MySQL의 열 정의만 전체를 다시 적고, 모르는 속성은 서버의 글 그대로 옮긴다.
- 지우는 변경은 확인 화면의 위험 색 단추로만 실행한다. Enter로 실행되지 않는다.
- 읽기 전용 연결에서는 메뉴를 꺼 둔다. 드라이버의 읽기 전용도 그대로 막는다.
- 문구는 두 언어로 쓴다. 메뉴는 `테이블 만들기…`, `구조 바꾸기…`, `이름 바꾸기…`, `삭제…`다.
- 구조는 메뉴를 누를 때만 읽는다.

## 검토 시 주의할 점

- 이름을 맞바꾸거나 한 칸씩 미는 이름 바꾸기(1단계)
- 닫히지 않은 따옴표, 주석, `;`가 든 기본값과 조건(1단계)
- MySQL의 `ON UPDATE`, 문자 집합, `INVISIBLE`, `SRID`, 주석, MariaDB의 열 `CHECK`가 `MODIFY` 뒤에 남는지(2단계)
- 중간 문장이 실패했을 때 앞 문장이 되돌아가는지(2단계는 드라이버로, 3단계는 화면으로)
- 창을 연 뒤 다른 곳에서 바뀐 구조(3단계)
- 수동 커밋의 열린 트랜잭션(3단계)

---

## 1단계: 구조와 SQL (core)

**파일**
- 생성: `crates/core/src/table_design.rs`와 `table_design/{write,postgres,mysql,sqlite,sqlserver,fragment,problem,objects,shown,tests}.rs`
- 수정: `sql_check/ddl.rs`(`create_table_items`), `export/sql.rs`(`write_text_literal`을 크레이트 안에 열기), `lib.rs`

**내보내는 것**
- 읽은 구조 `TableShape`, `ColumnShape`, `TableDesign::new`, `TableDesign::draft`
- 고친 내용 `TableDraft`, `ColumnDraft`, `KeyDraft`, `KeySpec`
- `create_table_sql(schema, &TableDraft, dialect) -> Result<TableChange, DraftProblem>`, `alter_table_sql(&TableDesign, &TableDraft, dialect)`
- `drop_sql(DropTarget, dialect, cascade) -> Option<String>`, `can_drop`, `rename_relation_sql`
- `shown_columns(create) -> Option<Vec<ColumnShape>>`(MySQL의 `SHOW CREATE TABLE`)

- [ ] **1. 테스트**: 방언마다 만들기·고치기·지우기·이름 바꾸기 문장, 바꾸지 않으면 문장이 없음, 이름이 겹치지 않는 차례, 거절할 조각, SQLite가 못 하는 것, MySQL 정의 읽기와 다시 적기
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 2단계: 지금 구조 읽기 (드라이버)

**파일**
- 수정: `crates/core/src/driver.rs`(`Connection::table_shape(&mut self, schema, table) -> Result<Option<TableShape>, QueryError>`. 테이블이 아니면 `None`), 드라이버 넷의 `ddl.rs`와 `connection.rs`
- 테스트: `crates/core/tests/common/table_design.rs`(공통 본문), 드라이버마다 `tests/table_design.rs`

- [ ] **1. 테스트**: 만든 테이블을 읽으면 고른 것과 같다. 모든 종류의 변경을 한 번에 적용하고 다시 읽는다. 바꾸지 않은 열은 그대로다. 이름에 대문자, 공백, 따옴표, 한글, 예약어를 쓴다. 객체를 지우고 이름을 바꾼다. MySQL과 MariaDB는 속성이 남는지, SQL Server는 기본값 제약의 이름이 남는지 본다.
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 3단계: 실행 길, 이름 바꾸기와 삭제 (app)

**파일**
- 생성: `session/alter.rs`, `main_view/alter.rs`, `alter_dialog.rs`(확인 화면)
- 수정: `session.rs`, `live.rs`(`TransferRole`), `catalog_session.rs`(`LoadTarget::TableShape`), `connection_panel.rs`(메뉴)
- 테스트: `main_view/tests/alter.rs`

- [ ] **1. 테스트**: 메뉴에서 열고, SQL이 보이고, 확인해야 실행되고, 트리가 새로 읽힌다. 실패하면 되돌리고 창에 서버의 오류가 남는다. 읽기 전용에서는 메뉴가 꺼져 있다. 수동 커밋이면 열어 두고 알린다. 트랜잭션이 없는 DB에서 열린 트랜잭션이 있으면 시작하지 않는다. Enter로 실행되지 않는다. 취소하면 되돌린다.
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 4단계: 만들기와 고치기 창 (app)

**파일**
- 생성: `table_dialog.rs`와 하위 파일(열, 제약·인덱스)
- 테스트: `main_view/tests/table_design.rs`
- 문서: `README.md`, `mydocs/tech/architecture.md`, `mydocs/tech/roadmap.md`

- [ ] **1. 테스트**: 열·제약·인덱스를 더해 만든다. 지금 구조를 불러와 고친다. 문제가 있으면 그 칸을 알리고 다음으로 가지 않는다. 할 수 없는 칸은 꺼지고 이유가 보인다. 연 뒤 구조가 바뀌었으면 적용하지 않는다. SQL을 새 탭에 연다.
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

---

## 마무리: 최종 보고서와 PR

- [ ] 전체 확인(Windows, Linux), 실행 파일 크기, 최종 보고서, push와 PR(`closes #172`), 머지
