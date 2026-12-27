# Task #174 구현계획서: DB 구조 비교

| 항목 | 값 |
|---|---|
| 이슈 | #174 |
| 브랜치 | `task/174-schema-compare` |
| 마일스톤 | P4 |
| 수행계획서 | [task_174.md](task_174.md) |
| 작성일 | 2026-12-27 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

**목표:** 같은 드라이버로 연결한 두 스키마나 두 테이블의 구조를 견주어 다른 곳을 하나씩 보인다.

## 공통 제약

- 읽기만 한다. 조회는 트리 연결에서 하고 취소할 수 있다.
- `app`은 드라이버를 모른다. 조회문은 드라이버에, 비교와 글 만들기는 core에 둔다.
- 비교하지 않는 속성은 화면에 적는다. 견줄 수 없는 것을 같다고 하지 않는다.
- 새 의존성을 넣지 않는다.
- 문구는 두 언어로 쓴다. 메뉴는 `구조 비교…`(Compare structure…)다.

## 검토 시 주의할 점

- 스키마 이름이 다른 두 스키마의 외래 키, 식, 뷰 본문(1단계에서 자기 스키마 이름을 뺀다)
- 서버가 지은 제약 이름(2단계). SQL Server의 `PK__t__3213E83F…`, SQLite의 이름 없는 제약
- 내용이 같은 인덱스가 여럿일 때의 짝짓기(2단계)
- 대소문자만 다른 테이블 둘이 한 스키마에 있을 때(2단계). 똑같은 이름을 먼저 짝짓는다
- 비교하는 동안 연결을 끊거나 탭을 닫을 때(4단계)
- 같은 연결의 두 스키마. 트리 연결 하나에 조회 둘이 줄을 선다(4단계)

---

## 1단계: 구조 읽기 (core, 드라이버)

**파일**
- 생성: `crates/core/src/outline.rs`
- 수정: `crates/core/src/driver.rs`, 드라이버 넷(조회는 새 파일 `outline.rs`), `crates/app/src/fake_driver.rs`
- 테스트: `crates/core/tests/common/schema_outline.rs`(공통 본문), 드라이버마다 `tests/schema_outline.rs`

**내보내는 것**
- `SchemaOutline { relations: Vec<OutlinedRelation> }`. 이름순이다. 뷰와 구체화된 뷰도 담는다.
- `OutlinedRelation { name, kind, comment, columns: Vec<OutlinedColumn>, parts: Vec<OutlinedPart>, definition: Option<Box<str>> }`. `definition`은 뷰의 본문이다.
- `OutlinedColumn { detail: ColumnDetail, collation: Option<Box<str>> }`
- `OutlinedPart { name: Option<Box<str>>, kind: PartKind, text: Box<str> }`, `PartKind { PrimaryKey, Unique, ForeignKey, Check, Exclusion, Index }`. `text`는 이름과 자기 스키마를 뺀 정의다(예: `(a) REFERENCES t(id) ON DELETE CASCADE`). 제약이 만든 인덱스는 따로 담지 않는다.
- `Connection::schema_outline(&mut self, schema: &str, relation: Option<&str>) -> Result<SchemaOutline, QueryError>`. 없는 스키마나 관계는 비어 있다.
- `without_home(text, schema, dialect) -> String`: 글에서 자기 스키마의 한정을 뺀다. 다른 이름의 끝부분은 건드리지 않는다

- [ ] **1. 테스트**(실제 서버): 같은 DDL로 만든 두 스키마의 결과가 같다. 속성을 하나씩 바꾼 쪽은 그 자리만 다르다: 타입, NULL, 기본값, 자동 번호, 계산식, 정렬 규칙, 주석, 열 순서, 기본 키, 고유, 외래 키의 대상과 규칙, CHECK 식, 인덱스의 열·방향·고유·조건·포함 열, 뷰의 본문. 관계 하나만 읽은 것은 전체에서 그 관계만 뽑은 것과 같다. 특수한 이름과 없는 스키마
- [ ] **2. 구현**: 조회 수가 테이블 수를 따라 늘지 않게 한다(SQLite는 파일이라 테이블마다 읽어도 된다)
- [ ] **3. 확인, 단계 보고서, 커밋**

## 2단계: 비교 (core)

**파일**
- 생성: `crates/core/src/compare.rs`, `compare/{text,tests}.rs`

**내보내는 것**
- `compare(base: &SchemaOutline, other: &SchemaOutline) -> SchemaDiff`, `compare_relations(base: &OutlinedRelation, other: &OutlinedRelation) -> Vec<Change>`(이름이 다른 두 테이블도 견준다)
- `SchemaDiff { relations: Vec<RelationDiff>, same: usize }`
- `RelationDiff { name, other_name: Option, kind, state: DiffState }`, `DiffState { OnlyBase, OnlyOther, Changed(Vec<Change>) }`
- `Change { subject: Subject, name, base: Option<String>, other: Option<String> }`. 이름만 다른 제약과 인덱스는 `Subject`로 가릴 수 있다
- `SchemaDiff::report(names: [&str; 2], …) -> String`: 복사할 글

- [ ] **1. 테스트**: 짝짓기(똑같은 이름, 대소문자, 이름이 다른 같은 제약, 내용이 같은 인덱스 둘), 열 순서만 다른 경우, 한쪽에만 있는 것, 비교의 방향을 바꾸면 결과도 바뀌어 같은 차이다, 무작위 구조에서 자기 자신과 비교하면 차이가 없다
- [ ] **2. 구현**
- [ ] **3. 테이블 1,000개의 비교 시간을 재고 확인, 단계 보고서, 커밋**

## 3단계: 도구 탭 (app)

**파일**
- 이름 바꾸기: `main_view/diagram.rs` → `main_view/tool_tabs.rs`
- 수정: `main_view.rs`, `main_view/header.rs`

**내보내는 것**
- `ToolView { Diagram(Entity<DiagramView>), Compare(Entity<CompareView>) }`. 종류마다 하나씩, 연 순서로 편집 탭들 뒤에 선다. 닫기, 다음 탭, 창 제목, 포커스, 에디터 키 막기는 종류와 상관없이 같다

- [ ] **1. 테스트**: 지금의 다이어그램 시험이 그대로 통과한다. 도구 탭 둘을 오가고 하나만 닫는다(4단계에서 더한다)
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 4단계: 화면 (app)

**파일**
- 생성: `crates/app/src/compare_view.rs`와 하위 파일
- 수정: `catalog_session.rs`(`LoadTarget::SchemaOutline`), `connection_panel.rs`(메뉴), `main_view.rs`
- 테스트: `main_view/tests/compare.rs`
- 문서: `README.md`, `mydocs/tech/{architecture,roadmap}.md`

- [ ] **1. 테스트**: 메뉴에서 열면 기준이 정해지고, 같은 드라이버의 연결만 고를 수 있다. 이름이 같은 스키마와 테이블을 저절로 고른다. 비교하면 요약과 차이가 보인다. 이름만 다른 것을 켜고 끈다. 차이에서 양쪽의 DDL을 연다. 글로 복사한다. 닫거나 다시 고르면 조회를 거둔다. 실패하면 어느 쪽인지와 이유를 보인다. 운영 연결에는 표시를 붙인다
- [ ] **2. 구현**
- [ ] **3. 화면을 PNG로 뽑아 두 테마로 본다. 실행 파일 크기, 확인, 단계 보고서, 커밋**

---

## 마무리: 최종 보고서와 PR

- [ ] 전체 확인(Windows, Linux), 최종 보고서, push와 PR(`closes #174`), 머지
