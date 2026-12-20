# Task #69 구현계획서: DDL 보기와 객체 정보

| 항목 | 값 |
|---|---|
| 이슈 | #69 |
| 브랜치 | `task/69-ddl-object-info` |
| 마일스톤 | P2 |
| 수행계획서 | [task_69.md](task_69.md) |
| 작성일 | 2026-12-10 |
| 승인 | 2026-12-08 작업지시자의 이어서 진행 지시("여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G2에서 멈추지 않고 진행 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외: 이번 작업은 이어서 진행 지시에 따라 멈추지 않는다).

**목표:** 트리에서 연 관계·객체의 DDL과 관계의 열·제약·인덱스·크기를 작업 영역 오른쪽 객체 패널에 보이고, DDL을 복사하거나 새 탭에 연다.

## 공통 제약

- core 타입(`crates/core/src/catalog.rs`)
  - `DdlTarget<'a>`
    - `Relation { schema: &'a str, name: &'a str, kind: RelationKind }`
    - `Object { scope: ObjectScope<'a>, group: ObjectGroup, name: &'a str, arguments: Option<&'a str> }`. `arguments`는 #68의 함수 인자 표기다(겹쳐 정의한 함수를 가른다).
  - `Ddl { Text(String), Missing, Unavailable(DdlGap) }`, `DdlGap { NoPrivilege, PartOfTable, Unsupported }`
  - `RelationDetails { columns: Vec<ColumnDetail>, estimated_rows: Option<u64>, sizes: Option<RelationSizes>, storage: Option<Box<str>>, comment: Option<Box<str>> }`
  - `ColumnDetail { meta: ColumnMeta, source: Option<ColumnSource>, comment: Option<Box<str>> }`
  - `ColumnSource { Default(Box<str>), Identity(IdentityKind), Generated { expression: Box<str>, stored: bool } }`, `IdentityKind { Always, ByDefault, AutoIncrement }`
  - `RelationSizes { table: u64, indexes: u64, total: u64 }`(바이트)
  - `NameScope { Schema, Relation }`
- `Connection`(`crates/core/src/driver.rs`)
  - `async fn ddl(&mut self, target: DdlTarget<'_>) -> Result<Ddl, QueryError>`: 문장마다 `;`로 끝내고 문장 사이는 빈 줄 하나다. 이름은 `quote_identifier` 규칙으로 감싼다.
  - `async fn relation_details(&mut self, schema: &str, relation: &str) -> Result<Option<RelationDetails>, QueryError>`: 관계가 없으면 `None`
  - `fn name_scope(&self, group: ObjectGroup) -> NameScope`: 연결을 맺은 뒤 바뀌지 않는다. 표는 수행계획서 3.5절 그대로다.
- 이름은 지금처럼 SQL에 붙이지 않는다: PostgreSQL 매개변수(`query_typed`), MySQL 16진 리터럴(`name_literal`). `SHOW CREATE …`처럼 매개변수를 받지 않는 문장은 core `quote_identifier`(MySQL 방언)로 감싼다. SQLite는 매개변수와 `pragma_…` 테이블 함수, 스키마 이름은 `quote_identifier`로 감싼다.
- 화면 문구(한국어)
  - 메뉴: `정보 보기`, `DDL 보기`. 패널 탭: `열`, `제약`, `인덱스`, `트리거`, `DDL`. 단추: `복사`, `새 탭에 열기`, `새로고침`, `닫기`
  - 머리 줄: `테이블 public.orders` 등 종류와 이름, 흐린 글로 `행 약 1,234 · 전체 96 KiB (테이블 64 KiB, 인덱스 32 KiB) · heap`, 주석
  - 알림: `불러오는 중…`, `이 객체가 없다(지워졌거나 이름이 바뀌었다)`, `권한이 없어 DDL을 읽지 못했다`, `테이블 정의의 일부다. 테이블의 DDL을 본다`, `이 종류의 DDL은 보이지 않는다`, `소유자·권한·정책은 넣지 않는다`, `연결이 닫혀 새로고침할 수 없다`, 1 MiB를 넘으면 `DDL이 길어 앞 1 MiB만 보인다. 복사와 새 탭은 전체다`
- 키: 트리 목록에 포커스가 있을 때 Alt+Enter(관계는 `열` 탭, 다른 객체는 `DDL` 탭)
- 단계마다 커밋 전: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`(Docker 필요). app을 고친 단계는 `cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings`와 `cargo test -p dadb-app --features frame-probe --target-dir target/frame-probe`도.
- 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령)).
- 커밋 메시지: `Task #69: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 같은 커밋에 넣는다.

## 검토 시 주의할 점

1. 겹쳐 정의한 함수에서 인자가 맞는 함수의 DDL이 오는지(2단계).
2. 대소문자만 다른 이름, 따옴표·백틱·백슬래시·한글 이름의 DDL과 정보(2·3단계).
3. PostgreSQL 파티션 테이블의 파티션과 경계, 상속 테이블의 물려받은 열, 18의 NOT NULL 제약(2단계).
4. 권한이 적은 MySQL 사용자의 함수 DDL(3단계).
5. 패널에서 다른 객체를 연 뒤 앞 요청의 늦은 결과를 버리는지, 패널을 닫으면 요청을 거두는지(4단계).
6. 연결을 끊거나 다시 연결한 뒤의 패널: 글은 남고 새로고침은 되지 않는다(4단계).
7. `새 탭에 열기`의 연결: 그 객체의 연결이 열려 있으면 그 연결, 닫혔으면 연결 없음(4단계).
8. 이름 넣기·복사의 범위(PostgreSQL 인덱스, MySQL 트리거)(4단계).
9. 패널을 여닫아도 연결 패널 너비가 그대로인지(4·5단계).
10. 1 MiB를 넘는 DDL(4단계).

---

## 1단계: core 타입과 `Connection` 메서드

**파일**
- 수정: `crates/core/src/catalog.rs`, `crates/core/src/driver.rs`, `crates/core/src/lib.rs`
- 수정(빈 구현): `crates/drivers/postgres/src/connection.rs`, `crates/drivers/mysql/src/connection.rs`, `crates/drivers/sqlite/src/connection.rs`
- 수정: `crates/app/src/fake_driver.rs`(DDL과 정보를 상태로 정해 돌려준다)

- [ ] **1. 실패하는 테스트 작성**
  - core: `object_name_text`(이름 범위에 따라 `스키마.이름`이나 이름만, 방언의 따옴표)
  - 가짜 드라이버: 정한 DDL·정보·이름 범위를 돌려주는지
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core catalog`, `cargo test -p dadb-app --bin dadb-app fake_driver`(컴파일 실패)
- [ ] **3. 구현**: 공통 제약의 타입과 메서드. 드라이버는 `Ddl::Unavailable(DdlGap::Unsupported)`·`None`·표를 우선 돌려준다(2·3단계에서 채운다).
- [ ] **4. 테스트 통과 확인**
- [ ] **5. 전체 확인**, **6. 단계 보고서**(`task_69_stage1.md`), **7. 커밋**(`Task #69: 1단계 - core DDL과 객체 정보 타입`)

---

## 2단계: PostgreSQL

**파일**
- 생성: `crates/drivers/postgres/src/ddl.rs`(조회와 글 만들기), `crates/drivers/postgres/tests/ddl.rs`
- 수정: `crates/drivers/postgres/src/connection.rs`, `crates/drivers/postgres/src/lib.rs`, `crates/drivers/postgres/tests/pgbouncer.rs`

- [ ] **1. 실패하는 테스트 작성**
  - 단위: 카탈로그 줄로 `CREATE TABLE` 글 만들기(열 표기, identity, 생성 열, 기본값, 정렬, 제약 순서, 저장 옵션, 파티션 키), 시퀀스 글
  - 통합(`tests/ddl.rs`, PostgreSQL 18)
    - 되돌려 확인: 테이블(제약 다섯 종류, 식·부분 인덱스, 트리거, 주석, identity, 생성 열), 파티션 테이블(파티션 둘과 하위 파티션), 상속 테이블, 뷰, 구체화된 뷰, 시퀀스(`OWNED BY`), 함수, 프로시저를 만들고 DDL을 읽는다. 지우고 그 DDL을 실행한 뒤 `columns`·`objects`와 다시 읽은 DDL이 같다.
    - 겹친 함수의 인자, 집계 함수(`Unsupported`), 없는 객체(`Missing`), 따옴표가 필요한 이름
    - `relation_details`: 열의 기본값·identity·생성 열·주석, `ANALYZE` 뒤 행 수 어림, 크기, 파티션 테이블 크기는 파티션의 합, 뷰는 크기 없음
    - `name_scope` 표
  - pgbouncer: DDL과 정보 조회도 세 바퀴에 넣는다
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-postgres --test ddl`
- [ ] **3. 구현**: 수행계획서 3.2절. 조회는 `query_typed`(이름 없는 문장). 대상 OID를 먼저 찾고(없으면 `Missing`), 종류별로 글을 만든다.
- [ ] **4. 테스트 통과 확인**, **5. 전체 확인**, **6. 단계 보고서**(`task_69_stage2.md`), **7. 커밋**(`Task #69: 2단계 - PostgreSQL DDL과 객체 정보`)

---

## 3단계: MySQL·MariaDB와 SQLite

**파일**
- 생성: `crates/drivers/mysql/src/ddl.rs`, `crates/drivers/mysql/tests/ddl.rs`, `crates/drivers/sqlite/src/ddl.rs`, `crates/drivers/sqlite/tests/ddl.rs`
- 수정: 두 드라이버의 `connection.rs`, `lib.rs`

- [ ] **1. 실패하는 테스트 작성**
  - MySQL 단위: `SHOW CREATE TABLE` 글에서 키·제약 줄 찾기(이름에 백틱·따옴표·한글, 같은 이름의 고유 키와 외래 키, 검사 제약, 주석의 `\n`), `ALTER TABLE … ADD …;` 만들기
  - MySQL·MariaDB 통합(최신 둘): 되돌려 확인(테이블, 뷰, 함수, 프로시저, 트리거, MariaDB 시퀀스), 인덱스·제약 DDL, 대소문자만 다른 이름, 권한이 적은 사용자의 함수(`NoPrivilege`), `relation_details`(엔진, `AUTO_INCREMENT`, 생성 열, 주석, 크기)
  - SQLite 단위·통합: 테이블 DDL에 인덱스·트리거가 붙는지, 자동 인덱스와 제약은 `PartOfTable`, 붙인 스키마, `sqlite_stat1`이 있을 때만 행 수, 기본값과 `AUTOINCREMENT`
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-mysql --test ddl`, `cargo test -p dadb-driver-sqlite --test ddl`
- [ ] **3. 구현**: 수행계획서 3.2절
- [ ] **4. 테스트 통과 확인**, **5. 전체 확인**, **6. 단계 보고서**(`task_69_stage3.md`), **7. 커밋**(`Task #69: 3단계 - MySQL·SQLite DDL과 객체 정보`)

---

## 4단계: 객체 패널

**파일**
- 생성: `crates/app/src/object_panel.rs`(뷰와 순수 글 함수), `crates/app/src/main_view/tests/object_panel.rs`(화면 테스트)
- 수정
  - `catalog_session.rs`: `LoadTarget::Ddl`·`LoadTarget::Details`(관계와 그 관계 종류의 묶음), `Loaded::Ddl`·`Loaded::Details`. 이름 범위도 묶음 표와 함께 읽는다.
  - `catalog_tree.rs`: 패널 요청에도 늘기만 하는 번호를 매기는 `issue_load`. 패널 요청의 연결 끊김도 트리에 알린다. `GroupTable`에 이름 범위
  - `catalog_model.rs`: `inspect(대상) -> LoadId`, `withdraw_inspect(id)`, 결과를 이벤트(`Inspected`)로 낸다.
  - `connection_panel.rs`: 메뉴 `정보 보기`·`DDL 보기`, Alt+Enter, `PanelEvent::Inspect`, 이름 넣기·복사가 이름 범위를 따른다.
  - `main_view.rs`: 객체 패널을 `main-split`의 세 번째 칸으로 여닫는다. `새 탭에 열기` 처리
  - `sql_workspace.rs`: 글을 넣은 새 탭(`new_tab_with_text`)

- [ ] **1. 실패하는 테스트 작성**
  - 순수: 머리 줄 글(행 수 어림, 크기 단위, 엔진, 없는 값), 열 줄 글(기본값·identity·생성 열), DDL 알림 문구, 1 MiB 자르기(글자 경계)
  - 트리 작업·모델(가짜 드라이버): 패널 요청이 번호 순서를 지키는지, 늦은 결과를 버리는지, 거두기, 끊김이 트리 상태에 남는지
  - 화면(`object_panel.rs`): 메뉴와 Alt+Enter로 열기, 관계 종류에 맞는 탭, DDL 복사(클립보드), 새 탭에 열기(글과 연결, 실행하지 않음), 다른 객체를 열면 바뀜, 닫기, 연결을 끊은 뒤 새로고침 안 됨, 이름 범위를 따르는 넣기, 연결 패널 너비가 그대로, 패널 에디터에서 한글을 쳐도 글이 바뀌지 않음
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app --bin dadb-app object_panel`
- [ ] **3. 구현**: 수행계획서 3.1·3.3~3.5절. 패널은 캐시한 뷰로 그리고, 목록은 보이는 줄만 그린다(`uniform_list`). DDL은 읽기 전용 GPUI Kit 에디터(찾기, 줄 번호)
- [ ] **4. 테스트 통과 확인**, **5. 전체 확인**(측정용 빌드 포함), **6. 단계 보고서**(`task_69_stage4.md`), **7. 커밋**(`Task #69: 4단계 - 객체 패널`)

---

## 5단계: 테스트 빈틈과 실제 앱 확인

**파일**
- 수정: 4단계 테스트, 필요하면 `scripts/capture_app.ps1`, `scripts/fixtures/tree_seed/`
- 생성: `mydocs/working/task_69_stage5.md`

- [ ] **1.** 1~4단계를 돌아보고 빠진 테스트를 더한다(고친 코드를 되돌리면 실패하는지 본다).
- [ ] **2.** 자식 세션(`run_in_child.ps1 capture_app.ps1`)으로 실제 앱 확인: 메뉴와 Alt+Enter로 열기, 밝게·어둡게, 탭, 복사한 DDL을 다른 프로세스가 읽음, 새 탭에 열기 뒤 Ctrl+Enter로 실행(임시 DB), 읽기 전용·운영 연결, 패널을 여닫아도 연결 패널 너비가 그대로. 못 한 것은 보고서에 적는다.
- [ ] **3. 전체 확인**, **4. 단계 보고서**, **5. 커밋**(`Task #69: 5단계 - 테스트 빈틈과 실제 앱 확인`)

---

## 6단계: 측정과 문서

**파일**
- 수정: `mydocs/tech/architecture.md`("Driver trait", "스키마 트리", 드라이버 절, 화면 배치), `mydocs/tech/roadmap.md`, 필요하면 `mydocs/manual/perf_measurement.md`
- 생성: `mydocs/working/task_69_stage6.md`

- [ ] **1. 측정**(자식 세션, `main`과 번갈아): 콜드 스타트, 연결한 대기 메모리, 큰 테이블 DDL을 연 채 메모리, 패널을 닫은 채 스크롤 S1·S0(`-Expand big`), 실행 파일 크기. 큰 테이블의 정보·DDL 조회 시간(원래 세션 통합 테스트 측정)
- [ ] **2. 문서**: 아키텍처, 로드맵(#69 줄)
- [ ] **3. 전체 확인**, **4. 단계 보고서**, **5. 커밋**(`Task #69: 6단계 - 측정과 문서`)

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 새 서브에이전트에게 브랜치 전체를 검토받고 반영한다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_69_report.md`
- [ ] **3. 커밋**: `Task #69: 최종 검토 반영과 최종 보고서`
- [ ] **4. push와 PR 생성**: PR 템플릿을 따르고 `closes #69`로 끝낸다.
- [ ] **5. CI 통과 확인 뒤 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
