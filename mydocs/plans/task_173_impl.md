# Task #173 구현계획서: ER 다이어그램 보기

| 항목 | 값 |
|---|---|
| 이슈 | #173 |
| 브랜치 | `task/173-er-diagram` |
| 마일스톤 | P4 |
| 수행계획서 | [task_173.md](task_173.md) |
| 작성일 | 2026-12-27 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

**목표:** 스키마나 테이블의 관계를 그림으로 보고, 옮기고, 확대하고, SVG로 저장한다.

## 공통 제약

- 조회는 트리 연결에서 하고 취소할 수 있다. 배치는 백그라운드에서 한다.
- `app`은 드라이버를 모른다. 조회문은 드라이버에, 배치와 SVG는 core에 둔다.
- 메뉴를 누를 때만 만들고, 탭을 닫으면 모두 버린다.
- 새 의존성을 넣지 않는다.
- 문구는 두 언어로 쓴다. 메뉴는 `다이어그램 보기`(View diagram)다.

## 검토 시 주의할 점

- 서로 가리키거나 자기 자신을 가리키는 외래 키(2단계의 배치가 끝나야 한다)
- 다른 스키마의 테이블을 가리키는 외래 키, 다른 스키마에서 들어오는 외래 키(1단계)
- 열이 수백 개인 테이블, 이름이 아주 긴 테이블, 한글과 이모지 이름(2단계)
- SVG 안의 `<`, `&`, 제어 문자(2단계)
- 그림이 보이는 동안의 `Ctrl+S`, `Ctrl+W`, 실행 키(3단계)
- 연결을 끊은 뒤의 그림(3단계). 그림은 남고 새로고침은 꺼진다

---

## 1단계: 구조 읽기 (core, 드라이버)

**파일**
- 수정: `crates/core/src/catalog.rs`(타입), `crates/core/src/driver.rs`, 드라이버 넷의 `catalog.rs`와 `connection.rs`, `crates/app/src/fake_driver.rs`
- 테스트: `crates/core/tests/common/schema_map.rs`(공통 본문), 드라이버마다 `tests/schema_map.rs`

**내보내는 것**
- `SchemaMap { tables: Vec<MappedTable>, links: Vec<TableLink> }`
- `MappedTable { name, kind: RelationKind, columns: Vec<ColumnMeta> }`. 테이블만 담고 뷰는 뺀다. 이름순이다.
- `TableLink { schema, table, columns, target: ForeignTarget }`. 어느 한쪽이 그 스키마에 있는 외래 키다. 대상 열은 비지 않는다(SQLite는 기본 키로 채운다).
- `Connection::schema_map(&mut self, schema: &str) -> Result<SchemaMap, QueryError>`. 없는 스키마는 비어 있다.

- [ ] **1. 테스트**: 테이블마다 `columns`로 읽은 것과 같다. 복합 키, 자기 참조, 서로 가리키기, 다른 스키마로 나가고 들어오는 키, 대소문자·공백·따옴표·한글 이름, 파티션 테이블(부모만), 뷰는 빠짐, 빈 스키마와 없는 스키마
- [ ] **2. 구현**: 조회 수가 테이블 수를 따라 늘지 않게 한다(SQLite는 파일이라 테이블마다 읽어도 된다)
- [ ] **3. 확인, 단계 보고서, 커밋**

## 2단계: 배치, 선, SVG (core)

**파일**
- 생성: `crates/core/src/diagram.rs`, `diagram/{layout,route,svg,tests}.rs`

**내보내는 것**
- `DiagramScope { Schema, Table(name) }`, `ShownColumns { All, Keys, NameOnly }`
- `Diagram::new(&SchemaMap, schema, &DiagramScope, ShownColumns) -> Diagram`: 상자(`DiagramTable { title, name, schema, rows, rect }`)와 선(`DiagramLink`). 다른 스키마의 테이블은 `스키마.이름`이고 외래 키에 든 열만 보인다.
- `Diagram::move_table(index, dx, dy)`, `Diagram::bounds()`, `Diagram::route(link) -> Route`(직각으로 꺾은 점 넷까지)
- `Diagram::to_svg(&SvgColors) -> String`

- [ ] **1. 테스트**: 상자가 겹치지 않는다(무작위 구조 포함). 가리키는 테이블이 오른쪽에 있다. 순환이 있어도 끝난다. 같은 구조면 같은 배치다. 허브 하나에 테이블 200개가 붙어도 한 줄로 길어지지 않는다. 선은 상자의 옆면, 그 열의 높이에서 나온다. SVG가 올바른 XML이다
- [ ] **2. 구현**
- [ ] **3. 테이블 1,000개의 배치 시간을 재고 확인, 단계 보고서, 커밋**

## 3단계: 화면 (app)

**파일**
- 생성: `crates/app/src/diagram_view.rs`, `diagram_view/{paint,toolbar}.rs`, `crates/app/src/main_view/diagram.rs`
- 수정: `catalog_session.rs`(`LoadTarget::SchemaMap`), `connection_panel.rs`(메뉴), `main_view.rs`와 `main_view/header.rs`(탭), `main.rs`
- 테스트: `main_view/tests/diagram.rs`
- 문서: `README.md`, `mydocs/tech/{architecture,roadmap,dbeaver_gap}.md`

- [ ] **1. 테스트**: 메뉴에서 열면 탭이 생기고 테이블이 보인다. SQL 탭을 고르면 에디터로 돌아가고 다이어그램 탭은 남는다. 닫으면 조회를 거둔다. 확대, 맞추기, 끌기, 찾기, 열 고르기. 테이블에서 데이터와 정보를 연다. 보이는 동안 `Ctrl+S`와 실행 키는 SQL 탭에 닿지 않고 `Ctrl+W`는 다이어그램을 닫는다. 실패하면 이유와 다시 시도 단추를 보인다. SVG를 저장한다
- [ ] **2. 구현**
- [ ] **3. 테이블 200개와 1,000개의 프레임 CPU 시간, 실행 파일 크기, 확인, 단계 보고서, 커밋**

---

## 마무리: 최종 보고서와 PR

- [ ] 전체 확인(Windows, Linux), 최종 보고서, push와 PR(`closes #173`), 머지
