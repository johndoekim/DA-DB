# Task #68 구현계획서: 트리 객체 종류 늘리기

| 항목 | 값 |
|---|---|
| 이슈 | #68 |
| 브랜치 | `task/68-tree-object-kinds` |
| 마일스톤 | P2 |
| 수행계획서 | [task_68.md](task_68.md) |
| 작성일 | 2026-12-10 |
| 승인 | 2026-12-08 작업지시자의 이어서 진행 지시("여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G2에서 멈추지 않고 진행 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외: 이번 작업은 이어서 진행 지시에 따라 멈추지 않는다).

**목표:** 스키마 트리에 함수·프로시저·시퀀스와 관계의 제약·인덱스·트리거를 폴더로 더하고, PostgreSQL·MySQL/MariaDB·SQLite에서 펼칠 때 불러온다.

## 공통 제약

- core 타입(`crates/core/src/catalog.rs`)
  - `ObjectGroup { Functions, Procedures, Sequences, Constraints, Indexes, Triggers }`
  - `GroupParent { Schema, Relation(RelationKind) }`
  - `ObjectScope<'a> { Schema(&'a str), Relation { schema: &'a str, relation: &'a str } }`
  - `ObjectInfo { name: Option<Box<str>>, detail: ObjectDetail }`. 이름이 없는 것은 SQLite 제약뿐이다.
  - `ObjectDetail`
    - `Routine { kind: RoutineKind, arguments: Box<str> }`, `RoutineKind { Function, Aggregate, Window, Procedure }`
    - `Sequence`
    - `Index { key: IndexKey, columns: Box<[Box<str>]> }`, `IndexKey { Primary, Unique, Plain }`. 식 인덱스는 식 글자를 열 자리에 둔다.
    - `Constraint { kind: ConstraintKind, columns: Box<[Box<str>]> }`, `ConstraintKind { PrimaryKey, Unique, ForeignKey(ForeignTarget), Check, Exclusion }`, `ForeignTarget { schema, relation, columns }`
    - `Trigger { timing: TriggerTiming, events: Box<[TriggerEvent]> }`, `TriggerTiming { Before, After, InsteadOf }`, `TriggerEvent { Insert, Update, Delete, Truncate }`
- `Connection`
  - `fn object_groups(&self, parent: GroupParent) -> &'static [ObjectGroup]`: 그 부모 아래 폴더와 순서. 연결을 맺은 뒤 바뀌지 않는다.
  - `async fn objects(&mut self, scope: ObjectScope<'_>, group: ObjectGroup) -> Result<Vec<ObjectInfo>, QueryError>`: 이름순(이름 없는 것은 뒤). 없는 자리는 빈 목록. 그 부모에 없는 묶음도 빈 목록이다(화면은 부르지 않는다).
- 묶음 표는 수행계획서 3.2절 표 그대로다. 드라이버마다 단위 테스트로 표를 확인한다.
- 이름은 SQL에 붙이지 않는다: PostgreSQL은 매개변수, MySQL은 16진 리터럴(`name_literal`), SQLite는 `pragma` 인자를 따옴표로 감싸지 않고 `pragma_…` 테이블 함수의 매개변수로 넘긴다.
- 화면 문구(한국어)
  - 폴더: `함수`, `프로시저`, `시퀀스`, `제약`, `인덱스`, `트리거`
  - 객체 행 오른쪽의 흐린 글: 함수 `(인자)`·집계·윈도, 인덱스 `기본 키`·`고유`·열, 제약 `기본 키 (열)`·`고유 (열)`·`외래 키 (열) → 스키마.관계`·`검사`·`배제`, 트리거 `BEFORE INSERT, UPDATE`
  - 이름이 없는 제약은 이름 자리에 종류와 열을 보인다.
- 이름 넣기·복사: 함수·프로시저·시퀀스는 `스키마.이름`, 제약·인덱스·트리거는 이름만(수행계획서 3.5절). 이름이 없으면 메뉴 항목을 끄고 Enter·두 번 누르기는 아무것도 하지 않는다.
- 단계마다 커밋 전: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`(Docker 필요). 측정용 코드를 바꾼 단계는 `cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings`와 `cargo test -p dadb-app --features frame-probe --target-dir target/frame-probe`도.
- 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령)).
- 커밋 메시지: `Task #68: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 같은 커밋에 넣는다.

## 검토 시 주의할 점

1. 같은 이름의 함수(인자만 다름)가 새로고침 뒤에도 각각 같은 노드로 남는지(4단계).
2. 폴더 노드가 자동완성의 관계·열 찾기에 섞이지 않는지(관계 이름이 `함수`여도)(4단계).
3. 관계 종류마다 맞는 폴더만 보이는지: 뷰에 인덱스 폴더가 없는지 등(1~4단계).
4. MySQL에서 대소문자만 다른 이름, 한글·따옴표·백슬래시 이름이 맞게 찾히는지(3단계).
5. PostgreSQL의 겹친 함수, 식 인덱스, 부분 인덱스, 여러 열 외래 키의 열 순서(2단계).
6. 새로고침이 펼쳐 둔 폴더도 다시 불러오는지, 접어 둔 폴더는 `Stale`로 남는지(4단계).
7. 이름이 없는 SQLite 제약에서 이름 넣기·복사가 아무것도 하지 않는지(4단계).
8. pgbouncer transaction 모드에서 카탈로그 조회(2단계).

---

## 1단계: core 카탈로그 타입과 `Connection` 메서드

**파일**
- 수정: `crates/core/src/catalog.rs`, `crates/core/src/driver.rs`, `crates/core/src/lib.rs`
- 수정(빈 구현): `crates/drivers/postgres/src/connection.rs`, `crates/drivers/mysql/src/connection.rs`, `crates/drivers/sqlite/src/connection.rs`, `crates/app/src/fake_driver.rs`
- 테스트: `crates/core/src/catalog.rs`

- [ ] **1. 실패하는 테스트**
  - `object_group_parent`: 묶음이 스키마 것인지 관계 것인지(`ObjectGroup::parent_level`)
  - `object_detail_matches_group`: `ObjectDetail`이 어느 묶음의 것인지(`ObjectDetail::group`). 드라이버 통합 테스트가 결과를 확인할 때 쓴다.
  - `object_sort_puts_unnamed_last`: 이름순 정렬 도우미(`sort_objects`): 이름 있는 것은 바이트 순, 같은 이름은 인자 순, 이름 없는 것은 뒤
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core catalog` → 타입이 없어 컴파일 실패
- [ ] **3. 구현**
  - 공통 제약의 타입과 메서드. 드라이버와 가짜 드라이버는 `object_groups`가 빈 목록, `objects`가 빈 목록을 돌려준다(2·3단계에서 채운다).
  - 가짜 드라이버는 이 단계에서 묶음 표와 객체를 시험이 정할 수 있게 한다(4단계 화면 테스트용).
- [ ] **4. 테스트 통과 확인**
- [ ] **5. 전체 확인**
- [ ] **6. 단계 보고서**, **7. 커밋** `Task #68: 1단계 - core 카탈로그 타입`

## 2단계: PostgreSQL

**파일**
- 수정: `crates/drivers/postgres/src/catalog.rs`, `crates/drivers/postgres/src/connection.rs`
- 테스트: `crates/drivers/postgres/tests/catalog.rs`, `crates/drivers/postgres/src/catalog.rs`(단위)

- [ ] **1. 실패하는 테스트**
  - 단위: `object_groups_follow_relation_kind`(수행계획서 3.2절 표), `trigger_type_bits`(`pg_trigger.tgtype` 비트 → 때·사건), `routine_kinds_map_from_prokind`
  - 통합(`catalog.rs`): 스키마에 함수 둘(같은 이름, 인자 다름), 집계, 프로시저, 시퀀스, 테이블(기본 키, 고유, 여러 열 외래 키, 검사, 식 인덱스, 부분 인덱스, BEFORE·AFTER 트리거), 뷰(INSTEAD OF 트리거), 구체화 뷰(인덱스), 한글·따옴표 이름. 묶음마다 `objects`가 내는 목록을 확인한다. 없는 스키마·관계는 빈 목록이다. 시스템 트리거(외래 키가 만드는 내부 트리거)는 보이지 않는다.
- [ ] **2. 실패 확인**: 빈 구현이라 목록이 비어 실패
- [ ] **3. 구현**: 묶음마다 조회 하나(`pg_proc`+`pg_get_function_identity_arguments`, `pg_class relkind 'S'`, `pg_constraint`+`pg_attribute`, `pg_index`+`pg_get_indexdef(…, 열 번호, true)`, `pg_trigger NOT tgisinternal`). 매개변수로 이름을 넘긴다.
- [ ] **4. pgbouncer 확인**(24-8)
  - 컨테이너(pgbouncer 최신, `pool_mode=transaction`)를 PostgreSQL 컨테이너 앞에 두고 트리 조회(스키마, 관계, 열, 새 묶음)와 에디터 실행 몇 개를 돌린다. 확인 방법은 통합 테스트(`tests/pgbouncer.rs`)로 둘 수 있으면 두고, 컨테이너 둘을 잇기 어렵으면 스크립트로 확인하고 보고서에 적는다.
  - `max_prepared_statements`를 0으로 둔 설정에서도 본다. 카탈로그가 실패하면 조회를 이름 없는 문장(`query_typed`)으로 바꾸고 다시 본다.
- [ ] **5. 전체 확인**, **6. 단계 보고서**, **7. 커밋** `Task #68: 2단계 - PostgreSQL 객체 조회`

## 3단계: MySQL·MariaDB와 SQLite

**파일**
- 수정: `crates/drivers/mysql/src/catalog.rs`, `crates/drivers/mysql/src/connection.rs`, `crates/drivers/sqlite/src/catalog.rs`, `crates/drivers/sqlite/src/connection.rs`(작업 스레드에 보낼 일 하나)
- 테스트: `crates/drivers/mysql/tests/catalog.rs`, `crates/drivers/sqlite/tests/catalog.rs`, 각 `catalog.rs` 단위

- [ ] **1. 실패하는 테스트**
  - MySQL 단위: 묶음 표(MySQL·MariaDB), `ACTION_TIMING`·`EVENT_MANIPULATION` → 때·사건, 인덱스 `NON_UNIQUE`·`PRIMARY` → `IndexKey`
  - MySQL 통합(최신 MySQL·MariaDB): 함수, 프로시저, 테이블(기본 키, 고유, 외래 키, 검사, 인덱스 여러 열, 트리거), MariaDB 시퀀스, 대소문자만 다른 이름, 한글 이름
  - SQLite 통합: 테이블(정수 기본 키, 여러 열 기본 키, 고유, 외래 키 둘, 인덱스, 식 인덱스, 트리거), 뷰(INSTEAD OF 트리거), `temp`·붙인 DB 스키마, 이름 없는 제약의 `name: None`
- [ ] **2. 실패 확인**, **3. 구현**
  - MySQL: `ROUTINES`(+`PARAMETERS`로 인자 표기), `TABLES`(`SEQUENCE`), `STATISTICS`, `TABLE_CONSTRAINTS`+`KEY_COLUMN_USAGE`+`REFERENTIAL_CONSTRAINTS`, `TRIGGERS`. MariaDB인지는 연결이 이미 안다.
  - SQLite: `pragma_index_list`·`pragma_index_info`·`pragma_index_xinfo`(식 인덱스), `pragma_foreign_key_list`, `pragma_table_info`, `sqlite_schema`(트리거, `type = 'trigger'`). 트리거의 때·사건은 저장된 `CREATE TRIGGER` 글의 머리에서 읽는다(트리거 이름 뒤의 `BEFORE`·`AFTER`·`INSTEAD OF`와 `INSERT`·`UPDATE`·`DELETE`, 순수 함수와 단위 테스트).
- [ ] **4. 통과 확인**, **5. 전체 확인**, **6. 단계 보고서**, **7. 커밋** `Task #68: 3단계 - MySQL·SQLite 객체 조회`

## 4단계: 트리

**파일**
- 수정: `crates/app/src/catalog_session.rs`(`LoadTarget::Objects`, `Loaded::Objects`, 연결을 맺으면 묶음 표를 알림), `crates/app/src/catalog_tree.rs`(`NodeKind::Group`, `NodeKind::Object`, 맞추는 열쇠, 묶음 표), `crates/app/src/catalog_model.rs`, `crates/app/src/panel_rows.rs`(행, 글), `crates/app/src/connection_panel.rs`(그리기, 메뉴, 이름 글), `crates/app/src/completion_items.rs`(필요하면)
- 테스트: 각 파일 단위 테스트, `crates/app/src/main_view/tests/`(트리 화면 테스트 파일)

- [ ] **1. 실패하는 테스트**
  - 저장소: 스키마의 관계를 넣으면 폴더가 앞에, 관계의 열을 넣으면 폴더가 뒤에 온다. 폴더를 원하면 `LoadTarget::Objects`가 나간다. 같은 이름의 함수 둘이 새로고침 뒤 같은 번호다. 관계 종류마다 폴더가 다르다. 묶음 표가 빈 DB는 폴더가 없다.
  - 저장소: `remove`가 사라진 노드의 이름과 자식 목록을 놓는다(24-10).
  - 행: 폴더는 펼칠 수 있고 객체는 아니다. 객체 글(흐린 글) 규칙.
  - 자동완성: 폴더 이름과 같은 관계가 있어도 관계 후보와 `이름.` 뒤 찾기가 그대로다.
  - 화면(가짜 드라이버): 폴더를 펼치면 객체가 보인다, 객체 이름 넣기(`스키마.함수`, 인덱스 이름), 이름 없는 제약의 넣기·복사, 폴더 새로고침, 관계 새로고침이 펼친 폴더도 다시 불러옴
  - 끊긴 뒤 다시 시도한 실패 행의 문구가 처음과 같다(24-12).
- [ ] **2. 실패 확인**, **3. 구현**
  - 묶음 표는 트리 연결을 맺을 때 세션이 `object_groups`로 읽어 모델에 넘긴다(부모 여섯 가지).
  - 맞추는 열쇠: 종류 + 이름 + (함수면 인자, 이름 없는 제약이면 보이는 글)
  - 24-9: `Begin::Cancelled`가 기대는 불변식(트리마다 `LoadId`가 늘기만 한다)을 주석과 `debug_assert`로 드러낸다.
  - 24-13: `PanelRow::Node.expandable` → enum, `ConnectionPanel.auto_expanded` → enum, `StatementArea.terminated` → enum
- [ ] **4. 통과 확인**, **5. 전체 확인**, **6. 단계 보고서**, **7. 커밋** `Task #68: 4단계 - 트리 폴더와 객체 노드`

## 5단계: 테스트 빈틈과 실제 앱 확인

**파일**
- 테스트: `crates/app/src/main_view/tests/`(트리·연결 테스트 파일)
- 생성: `scripts/fixtures/tree_seed/`(SQLite 연결 하나, 함수가 없는 DB라 폴더는 제약·인덱스·트리거. 필요하면 PostgreSQL 임시 컨테이너로도 찍는다)
- 수정(필요하면): `scripts/capture_app.ps1`(오른쪽 클릭 단계 `rclick:<이름>`)

- [ ] **1. 테스트 빈틈(24-11)**
  - 다시 연결하는 순간 옛 모델에 나가 있던 조회의 응답이 새 트리에 들어가지 않는다.
  - 트리 연결을 맺는 중에 다시 연결하면 앞 연결의 결과를 버린다.
  - 연결 행 메뉴의 문구(열린 연결: 끊기, 새로고침)
  - 이름 넣기는 한 번 되돌리기(Ctrl+Z)로 사라진다.
- [ ] **2. 실제 앱 확인(24-2, 자식 세션, `capture_app.ps1`)**
  - 읽기 전용·운영 표시 연결의 트리
  - 다시 연결 단추
  - 메뉴: 이름 복사, `SELECT` 넣기 뒤 Ctrl+Enter, 새로고침(다른 연결로 테이블을 만든 뒤)
  - 키보드 이동(↑↓→←, Enter)
  - 새 폴더와 객체(밝게·어둡게)
  - 경계 끌기, 다른 프로그램에 붙여 넣기, 한글 조합 중 넣기는 할 수 있는 만큼 하고 못 한 것을 적는다.
- [ ] **3. 전체 확인**, **4. 단계 보고서**, **5. 커밋** `Task #68: 5단계 - 테스트 빈틈과 실제 앱 확인`

## 6단계: 트리 스크롤 측정과 문서

**파일**
- 수정: `crates/app/src/scroll_probe.rs`(트리 시나리오), `scripts/measure_scroll.ps1`(시나리오 이름), `scripts/prepare_big_schema.ps1`(함수 1천 개 선택 인자)
- 문서: `mydocs/tech/architecture.md`("Driver trait", "스키마 트리"), `mydocs/manual/perf_measurement.md`(트리 시나리오), `mydocs/tech/roadmap.md`, `mydocs/README.md`(날짜)

- [ ] **1. 트리 스크롤 시나리오(24-7)**: 측정용 빌드에 `T2`(트리 휠: 연결 패널 목록을 휠처럼 한 줄 높이씩 스크롤)를 더한다. 큰 스키마(`-Expand big`)를 펼친 채 돈다. 시나리오 이름을 고르는 단위 테스트.
- [ ] **2. 측정**(자식 세션, `main`과 번갈아)
  - 10만 행 스크롤 `-Expand big`(S1·S0·S2, 2판)
  - 트리 스크롤 `T2`(브랜치만, 조사용)
  - 연결한 대기 메모리, 콜드 스타트
  - 큰 스키마 펼치기: `catalog_timing`(관계 1만 개 조회, 함수 1천 개 조회), 헤드리스 행 목록 만들기
  - 실행 파일 크기
- [ ] **3. 문서**, C1~C4
- [ ] **4. 전체 확인**(frame-probe 두 명령 포함), **5. 단계 보고서**, **6. 커밋** `Task #68: 6단계 - 트리 스크롤 측정과 문서`

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**(새 서브에이전트)와 반영
- [ ] **2. 최종 보고서**: `mydocs/report/task_68_report.md`
- [ ] **3. 커밋**: `Task #68: 최종 검토 반영과 최종 보고서`
- [ ] **4. push와 PR 생성**: PR 템플릿을 따르고 `closes #68`로 끝낸다.
- [ ] **5. CI 통과 뒤 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
