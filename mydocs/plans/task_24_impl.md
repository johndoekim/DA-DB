# Task #24 구현계획서: 스키마 트리

| 항목 | 값 |
|---|---|
| 이슈 | #24 |
| 브랜치 | `task/24-schema-tree` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_24.md](task_24.md) |
| 작성일 | 2026-11-30 |
| 승인 | 2026-11-30 (G2, "ㄱㄱㄱ 승인". 실행 방식: 이 세션에서 직접 실행(AI 추천안)). G3·G4는 G1 때의 지시 "응 쭉 진행해줘"에 따라 멈추지 않는다(작업 절차 1절 예외) |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).

**목표:** 왼쪽 패널의 연결 아래에 스키마 → 관계 → 열 트리를 펼칠 때마다 트리 전용 연결로 불러오고, 찾은 이름을 에디터에 넣는다(수행계획서 3절).

**구성**
- 1단계: core 순수 함수(식별자 따옴표, 미리 보기 SQL, 문장 뒤에 넣기, 이름 표시)와 메타데이터 타입. 화면은 그대로다.
- 2단계: `Connection` 조회 메서드, PostgreSQL 카탈로그 조회와 통합 테스트, fake 드라이버 구현
- 3단계: 트리 연결(두 연결 함께 맺기, 트리 작업), 트리 저장소, `MainView` 연결, 스크립트 고치기
- 4단계: 트리 화면과 패널(가상 목록, 지연 로딩, 키보드, 선택, 너비 조절, 측정 연결 행)
- 5단계: 트리 동작(이름 넣기, 오른쪽 클릭 메뉴, 복사, `SELECT` 넣기, 새로고침)
- 6단계: 큰 스키마 측정, 실제 앱 확인, IME, 문서

**수행계획서와 다른 점**
- **trait 변경을 1단계에서 2단계로 옮긴다.** 1단계에서 `Connection`에 메서드를 더하면 PostgreSQL 드라이버가 빌드되도록 빈 구현을 두어야 한다. 그래서 trait, PostgreSQL 구현, fake 구현을 한 단계에 둔다.
- **큰 스키마 준비 스크립트를 6단계에서 4단계로 당긴다.** 4단계 처음에 1만 행 가상 목록을 실제 DB로 확인하려면 필요하다(수행계획서 5절 1번).

**도구:** Rust 1.96(stable, MSVC), gpui-kit 0.10.0(gpui-pre 0.3.12, gpui-component 0.10.0, gpui-base 0.10.0), tokio 1.54, tokio-postgres 0.7, Docker(`postgres:18-alpine`), PowerShell 7, git, gh

## 공통 제약

- Rust stable, edition 2024. `gpui-kit = "=0.10.0"`을 올리지 않는다. **새 의존성은 없다.** `Cargo.lock`에 새 패키지가 생기면 멈추고 보고한다.
- **core는 순수하다.** 식별자 따옴표, 미리 보기 SQL, 넣을 자리 계산, 이름 표시는 core에 두고 DB 없이 테스트한다. app은 드라이버 크레이트를 직접 쓰지 않고, app이 SQL 글자를 만들지 않는다.
- **트리 이름은 `Box<str>`로 한 번만 든다.** 행을 만들 때 이름을 복제하지 않는다(행은 `NodeId`만 든다). 그리는 행만 글자를 만든다(CLAUDE.md 5절, 8절).
- **UI 스레드에서 DB I/O를 하지 않는다.** 트리 조회는 트리 작업(tokio)이 하고 결과는 채널로 받는다.
- **고정 이름** (core 것은 모두 `dadb_core`에서 내보낸다)

  | 항목 | 이름 |
  |---|---|
  | 메타데이터 타입 | core 새 파일 `catalog.rs`. `pub struct SchemaInfo { pub name: Box<str> }`, `pub struct RelationInfo { pub name: Box<str>, pub kind: RelationKind }`, `pub enum RelationKind { Table, PartitionedTable, View, MaterializedView, ForeignTable }`, `pub struct ColumnMeta { pub name: Box<str>, pub type_name: Box<str>, pub nullability: Nullability, pub key: ColumnKey }`, `pub enum Nullability { NotNull, Nullable }`, `pub enum ColumnKey { Primary, Plain }`. 모두 `Debug, Clone, PartialEq, Eq`, enum은 `Copy`도 |
  | 조회 메서드(2단계) | `Connection::schemas(&mut self) -> Result<Vec<SchemaInfo>, QueryError>`, `Connection::relations(&mut self, schema: &str) -> Result<Vec<RelationInfo>, QueryError>`, `Connection::columns(&mut self, schema: &str, relation: &str) -> Result<Vec<ColumnMeta>, QueryError>` |
  | 식별자 | core 새 파일 `ident.rs`. `pub fn quote_identifier(name: &str, dialect: SqlDialect) -> Cow<'_, str>`, `pub fn qualified_name(schema: &str, relation: &str, dialect: SqlDialect) -> String`(`{따옴표(schema)}.{따옴표(relation)}`), `pub const PREVIEW_ROWS: u32 = 200;`, `pub fn preview_select(schema: &str, relation: &str, dialect: SqlDialect) -> String`(`SELECT * FROM {qualified_name} LIMIT 200;`) |
  | 키워드 목록 | core 새 파일 `ident/keywords.rs`. `pub(crate) const QUOTED_KEYWORDS: &[&str]`. 소문자, 정렬(`binary_search`로 찾는다) |
  | 문장 뒤에 넣기 | core `sql_check`. `pub struct StatementInsertion { pub at: usize, pub text: String }`, `pub fn insert_after_statement(sql: &str, cursor: usize, statement: &str, dialect: SqlDialect) -> StatementInsertion` |
  | 이름 표시 | core `value.rs`. `pub fn display_label(text: &str, max_chars: usize) -> String`. 셀 글자(`display_str`)와 같은 규칙이다 |
  | PG 카탈로그(2단계) | PG 새 파일 `src/catalog.rs`. `pub(crate) async fn schemas(client: &Client, cancel: &PgCancelHandle) -> Result<Vec<SchemaInfo>, QueryError>`, `relations(client, cancel, schema: &str)`, `columns(client, cancel, schema: &str, relation: &str)`. SQL 상수 `SCHEMAS_SQL`, `RELATIONS_SQL`, `COLUMNS_SQL` |
  | 트리 작업(3단계) | app 새 파일 `src/catalog_session.rs`. `pub struct LoadId(pub u64)`(`Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord`), `pub enum LoadTarget { Schemas, Relations { schema: Arc<str> }, Columns { schema: Arc<str>, relation: Arc<str> } }`, `pub enum Loaded { Schemas(Vec<SchemaInfo>), Relations(Vec<RelationInfo>), Columns(Vec<ColumnMeta>) }`, `pub struct CatalogEvent { pub id: LoadId, pub result: Result<Loaded, QueryError> }`, `pub struct CatalogSession`(버리면 트리 연결을 닫는다), `#[derive(Clone)] pub struct CatalogHandle`, `CatalogSession::handle(&self) -> CatalogHandle`, `CatalogHandle::load(&self, id: LoadId, target: LoadTarget)`, `CatalogHandle::withdraw(&self, id: LoadId)`, `pub(crate) fn start(connection: Box<dyn Connection>, cancel_wait: Duration) -> (CatalogSession, UnboundedReceiver<CatalogEvent>)`(tokio 안에서 부른다) |
  | 두 연결(3단계) | app `session.rs`. `pub struct Opened { pub session: Session, pub events: UnboundedReceiver<SessionEvent>, pub catalog: CatalogOpen }`, `pub enum CatalogOpen { Open { session: CatalogSession, events: UnboundedReceiver<CatalogEvent> }, Failed(ConnectError) }`, `pub async fn open(driver: Arc<dyn Driver>, config: ConnectionConfig, options: SessionOptions) -> Result<Opened, ConnectError>`. 지금의 `connect`는 에디터 연결만 여는 함수로 남긴다(세션 테스트가 쓴다) |
  | 트리 저장소(3단계) | app 새 파일 `src/catalog_tree.rs`(순수). 아래 3단계 "만드는 것" |
  | 트리 모델(3단계) | app 새 파일 `src/catalog_model.rs`. GPUI 엔티티 `CatalogModel`. 아래 3단계 "만드는 것" |
  | 패널 행(4단계) | app 새 파일 `src/panel_rows.rs`(순수). 아래 4단계 "만드는 것" |
  | 패널 동작(4단계) | `gpui_kit::actions!(connection_panel, [SelectPrevious, SelectNext, SelectFirst, SelectLast, ExpandRow, CollapseRow, ActivateRow]);`. `pub fn bind_keys(cx: &mut App)`이 키 문맥 `"ConnectionPanel"`에 `up`, `down`, `home`, `end`, `right`, `left`, `enter`를 묶는다. `ConnectionPanel::new`에서 부른다(`ResultPanel`과 같다) |
  | 패널 이벤트(5단계) | `PanelEvent::InsertName(String)`, `PanelEvent::InsertSelect(String)`. `PanelEvent`는 `Copy`를 빼고 `Clone`이다 |
  | 에디터(5단계) | `SqlEditor::insert_text(&self, text: &str, window: &mut Window, cx: &mut App)`, `SqlEditor::insert_statement(&self, statement: &str, dialect: SqlDialect, window: &mut Window, cx: &mut App)` |
  | 측정 연결 펼치기(4단계) | `probe_connect.rs`: `pub const PROBE_EXPAND_ENV: &str = "DADB_PROBE_EXPAND";`, `Probes.expand: Option<String>`(스키마 이름) |
  | 패널 폭(4단계) | `PANEL_WIDTH`를 지우고 `pub const PANEL_DEFAULT_WIDTH: Pixels = px(300.);`, `pub const PANEL_MIN_WIDTH: Pixels = px(200.);`, `pub const PANEL_MAX_WIDTH: Pixels = px(640.);` |
  | 화면 id | 연결 행 `("conn-item", 목록 번호)`·`conn-name`·`conn-target`·`conn-tag`(그대로), 측정 연결 행 `"conn-probe"`, 연결 행 펼침 화살표 `"conn-toggle"`, 트리 노드 행 `("tree-node", NodeId.0)`, 그 화살표 `("tree-toggle", NodeId.0)`, 그 종류·타입 글자 `("tree-detail", NodeId.0)`, 자리표시 행 `("tree-loading", 부모 칸)`·`("tree-failed", 부모 칸)`·`("tree-empty", 부모 칸)`(부모 칸: 루트 0, 노드 `NodeId.0 + 1`), 트리 상태 행 `"tree-status"`, 목록 `"conn-list"`(그대로) |

- **화면 문구** (그대로 쓴다. app 안내 문구는 해라체다)

  | 쓰는 곳 | 문구 |
  |---|---|
  | 불러오는 중 행 | `불러오는 중…` |
  | 실패 행 | `불러오지 못했다: {원인} · 누르면 다시 불러온다` |
  | 빈 자식 행 | `(비어 있음)` |
  | 트리 연결을 열지 못함(`tree-status`) | `트리 연결을 열지 못했다: {원인} · 다시 연결하면 다시 시도한다` |
  | 트리 연결 끊김(`tree-status`) | `트리 연결이 끊겼다: {원인} · 다시 연결하면 다시 연다` |
  | 관계 종류(`tree-detail`) | `테이블`, `파티션 테이블`, `뷰`, `구체화 뷰`, `외부 테이블` |
  | 열(`tree-detail`) | PK면 `{타입} · PK`, 아니고 NOT NULL이면 `{타입} · NOT NULL`, 그 밖은 `{타입}`. PK 열은 늘 NOT NULL이라 둘을 함께 쓰지 않는다 |
  | 메뉴 | 트리 `이름 복사`, `SELECT 넣기`, `새로고침`. 연결 행 `연결`, `편집`, `삭제`, `새로고침` |
  | 측정 연결 행 | 이름 `측정 연결`, 대상 `connection_label(config)` |
  | 목록 이름(접근성) | `연결과 스키마` |

  `{원인}`은 연결 실패면 `connect_error_text`, 조회 실패면 `query_error_text`다(둘 다 지금 있다). 이름은 `display_label(이름, 128)`로 그린다.
- **확인 명령**
  - 단계마다 커밋 전에 통과한다: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`(Docker 필요)
  - app을 고친 단계는 `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`도 통과한다.
  - 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령))를 실행한다.
- **커밋**: `Task #24: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 같은 커밋에 넣는다.

## 검토 시 주의할 점

1. **쿼리를 실행하는 동안과 결과를 열어 둔 동안 트리를 펼칠 때**: 이 작업이 트리 전용 연결을 둔 이유다. 에디터 쪽이 `fake sleep`을 기다리거나 다 받지 않은 결과를 열고 있어도 트리가 불러와야 한다. → 4단계 `tree_expands_while_query_runs`, `tree_expands_while_result_is_open`
2. **이름에 대문자, 공백, `"`, 한글, 방향 제어 문자가 있을 때**: 트리는 다듬은 글자로 그리고, 넣기와 복사는 원래 이름에 따옴표를 붙인다. → 1단계 `names_needing_quotes_are_quoted`, 4단계 `bidi_names_are_drawn_clean`, 5단계 `quoted_names_are_inserted_quoted`
3. **불러오는 중에 접었다가 바로 다시 펼치거나 다른 노드를 펼칠 때**: 늦은 취소가 다음 조회를 멈추면 안 되고, 거둔 조회의 늦은 응답이 상태를 덮으면 안 된다. → 3단계 `withdrawing_running_load_cancels_it`, `withdraw_last_interest_reverts_loading`, 4단계 `collapse_and_reexpand_while_loading`
4. **쓰는 도중 트리 연결만 끊길 때**(서버 재시작, `idle_session_timeout`): 불러온 노드는 남고, 새 불러오기는 바로 실패하며, 에디터는 그대로 쓴다. → 3단계 `lost_connection_fails_new_requests`, 4단계 `lost_catalog_keeps_loaded_nodes_and_editor`
5. **에디터에서 한글을 조합하는 중에 트리에서 이름을 넣을 때**: 조합 중이던 글자를 잃으면 안 된다. → 5단계 `insert_text_keeps_composed_syllable`

---

## 1단계: core 순수 함수와 메타데이터 타입

**파일**
- 생성: core `src/catalog.rs`, `src/ident.rs`, `src/ident/keywords.rs`
- 수정: core `src/lib.rs`, `src/value.rs`, `src/sql_check/mod.rs`, `src/sql_check/tests.rs`
- 생성: `mydocs/working/task_24_stage1.md`

**만드는 것**: 공통 제약의 메타데이터 타입, `quote_identifier`, `qualified_name`, `PREVIEW_ROWS`, `preview_select`, `QUOTED_KEYWORDS`, `StatementInsertion`, `insert_after_statement`, `display_label`.

**규칙**
- **`quote_identifier`(PostgreSQL)**: 첫 글자가 `a`–`z` 또는 `_`이고 나머지가 `a`–`z`, `0`–`9`, `_`이며 `QUOTED_KEYWORDS`에 없으면 `Cow::Borrowed`로 그대로 둔다. 아니면 `"`로 감싸고 안의 `"`는 `""`로 쓴다. 빈 이름은 `""`다. 서버 `quote_ident()`와 같은 규칙이다.
- **`QUOTED_KEYWORDS`**: PostgreSQL 13~18의 `SELECT word FROM pg_get_keywords() WHERE catcode <> 'U'` 결과의 합집합이다. 버전마다 컨테이너를 한 번씩 띄워 모은다. 목록 맨 위 주석에 모은 버전과 날짜를 적고, 18보다 늘어난 단어 수를 보고서에 적는다.
- **`insert_after_statement`**
  - 넣을 문장은 `statements_to_run(sql, cursor..cursor, dialect)`가 고르는 문장과 같다.
  - `at`은 그 문장 영역의 끝이다. `;`로 끝나면 `;` 뒤이고, 아니면 마지막 토큰 끝이다.
  - `text`는 문장이 `;`로 끝나지 않으면 `";\n" + statement`, 끝나면 `"\n" + statement`다.
  - 문장이 없으면(빈 글, 공백, 주석만 있음) `at`은 `cursor`다. `text`는 `cursor` 앞 글자가 있고 그것이 `\n`이 아니면 `"\n" + statement`, 아니면 `statement`다. 줄 주석 뒤에 이어 붙어 주석이 되지 않게 하기 위해서다.
  - 부르는 쪽은 넣은 뒤 커서를 `at + text.len()`에 둔다.
- `display_label`은 지금의 비공개 `display_str`을 그대로 부른다.

- [ ] **1. 실패하는 테스트 작성**
  - `ident.rs`
    - `plain_lowercase_names_stay_bare`: `users`, `_x`, `x1`, `abc_`는 `Cow::Borrowed`이고 글자가 같다.
    - `names_needing_quotes_are_quoted`: `Users` → `"Users"`, `my table` → `"my table"`, `a"b` → `"a""b"`, `한글` → `"한글"`, `1x` → `"1x"`, `a$b` → `"a$b"`, 빈 이름 → `""`
    - `keywords_are_quoted_except_unreserved`: `select` → `"select"`, `user` → `"user"`, `table` → `"table"`, `int` → `"int"`, `name` → `name`, `abort` → `abort`
    - `keyword_list_is_sorted_lowercase`: 이웃한 두 단어가 앞 < 뒤이고, 모든 단어가 ASCII 소문자와 `_`다.
    - `qualified_and_preview`: `qualified_name("public", "Users", Postgres)` → `public."Users"`, `preview_select("public", "orders", Postgres)` → `SELECT * FROM public.orders LIMIT 200;`
  - `sql_check/tests.rs` (넣을 문장은 모두 `"SELECT 3;"`)
    - `insertion_goes_after_terminated_statement`: `"SELECT 1;\nSELECT 2;"`, 커서 2 → `at` 9, `text` `"\nSELECT 3;"`
    - `insertion_adds_semicolon_to_open_statement`: `"SELECT 1"`, 커서 8 → `at` 8, `text` `";\nSELECT 3;"`
    - `insertion_skips_to_end_of_multiline_statement`: `"SELECT a,\n  b\nFROM t;\nSELECT 2;"`, 커서는 `b`의 위치 → `at`은 첫 `;` 바로 뒤
    - `insertion_into_empty_editor`: `""`, 커서 0 → `at` 0, `text` `"SELECT 3;"`. `"  \n"`, 커서 3 → `at` 3, `text` `"SELECT 3;"`
    - `insertion_after_comment_starts_new_line`: `"-- note"`, 커서 7 → `at` 7, `text` `"\nSELECT 3;"`
    - `insertion_keeps_dollar_quoted_body`: `"DO $$ BEGIN; END $$;"`, 커서 5 → `at`은 글 끝
    - `inserted_statement_is_the_one_to_run`: 위 여섯 경우마다 넣은 글에서 커서를 `at + text.len()`에 두면 `statements_to_run`이 범위 하나를 돌려주고 그 글자가 `"SELECT 3"`이다.
  - `value.rs`
    - `display_label_follows_cell_rules`: `display_label("a\u{202E}b\nc", 10)` → `"ab c"`. 70글자 이름에 `max_chars` 64 → 글자 64개와 `…`
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core`. 새 이름이 없어 컴파일 에러로 실패한다.
- [ ] **3. 구현**: 위 규칙대로 한다. `lib.rs`에서 새 이름을 내보내고, 공개 항목에 문서 주석을 단다(`#![warn(missing_docs)]`).
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-core`. 지금의 `sql_check` 테스트와 `display_text` 테스트가 그대로 통과해야 한다.
- [ ] **5. 전체 확인**: 공통 제약의 확인 명령
- [ ] **6. 단계 보고서**: `mydocs/working/task_24_stage1.md`. 키워드 목록을 모은 버전과 18보다 늘어난 단어 수를 적는다.
- [ ] **7. 커밋**: `Task #24: 1단계 - core 식별자 따옴표와 문장 뒤에 넣기`
- [ ] **8. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 2단계: 조회 메서드와 PostgreSQL 카탈로그

**파일**
- 수정: core `src/driver.rs`(`Connection`에 메서드 세 개, 문서 주석은 수행계획서 3.2절)
- 생성: PG `src/catalog.rs`, `tests/catalog.rs`
- 수정: PG `src/lib.rs`(`mod catalog`), `src/connection.rs`(`impl Connection`에서 `catalog`를 부른다)
- 수정: app `src/fake_driver.rs`
- 수정: `mydocs/tech/architecture.md`(Driver trait 절. "스키마·테이블 목록 조회는 Phase 1 스키마 트리에서 trait에 더한다" 줄을 실제 메서드로 바꾼다)
- 생성: `mydocs/working/task_24_stage2.md`

**받는 것**: 1단계의 메타데이터 타입. **만드는 것**: 조회 메서드, PG `catalog.rs`, fake 카탈로그.

**PostgreSQL 조회**
- `SCHEMAS_SQL`: `pg_catalog.pg_namespace`에서 `nspname`을 읽는다. `pg_catalog`, `information_schema`, `pg_toast`, `^pg_temp_`, `^pg_toast_temp_`는 뺀다. `ORDER BY nspname`이다(`name` 타입은 C 정렬이라 바이트 순서다).
- `RELATIONS_SQL`: `pg_class`와 `pg_namespace`를 잇고 `nspname = $1`로 거른다. `relkind IN ('r','p','v','m','f')`이고 `NOT relispartition`이며 `ORDER BY relname`이다. `relkind`는 `"char"`라 `i8`로 읽는다. 순서대로 `r` Table, `p` PartitionedTable, `v` View, `m` MaterializedView, `f` ForeignTable이다.
- `COLUMNS_SQL`: `pg_attribute`, `pg_class`, `pg_namespace`를 잇고 `nspname = $1 AND relname = $2 AND attnum > 0 AND NOT attisdropped`로 거르고 `ORDER BY attnum`이다. 읽는 값은 `attname`, `pg_catalog.format_type(atttypid, atttypmod)`, `attnotnull`, 그리고 PK 여부다. PK는 `EXISTS (SELECT 1 FROM pg_catalog.pg_index i WHERE i.indrelid = c.oid AND i.indisprimary AND a.attnum = ANY (i.indkey))`로 본다.
- 이름은 `client.query(SQL, &[&schema, …])`의 매개변수로 넘긴다.
- 에러는 `query_error(err, cancel.was_requested())`로 바꾼다(지금 `execute`와 같다).
- 모르는 `relkind`가 오면 `QueryError::Unexpected`다.

**fake 드라이버**
- `FakeState.catalog: Mutex<FakeCatalog>`
  - 기본값: 스키마 `audit`, `public`
  - `public`의 관계: `active_users` View, `orders` Table, `users` Table
  - `audit`의 관계: `log` PartitionedTable
  - `users`의 열: `id` `int8` NotNull Primary, `email` `text` NotNull Plain, `note` `text` Nullable Plain
  - 테스트가 값을 바꿔 넣을 수 있다.
- 특별한 스키마 이름
  - `broken`: `relations`가 서버 에러(42501, `permission denied for schema broken`)를 돌려준다.
  - `gone`: `relations`가 `ConnectionLost`를 돌려준다.
- `FakeState.catalog_calls: Mutex<Vec<String>>`: 부른 순서대로 `schemas`, `relations:{schema}`, `columns:{schema}.{relation}`을 남긴다.
- `FakeState.catalog_delay: Mutex<Duration>`
  - 조회마다 이만큼 기다린다. 기본값은 0이다.
  - `Duration::MAX`면 그 연결이 취소될 때까지 기다리고 `Cancelled`를 돌려준다.
- **연결 역할**: `FakeConnection`은 처음 받은 호출로 역할을 정한다. `execute`면 에디터, 조회 메서드면 트리다.
  - `FakeCancel`은 트리 역할 연결의 취소를 `FakeState.catalog_cancels`에 세고, 그 밖은 지금처럼 `cancels`에 센다.
  - `fake sleep`을 깨우는 `wake`는 연결마다 따로 둔다. 트리 취소가 에디터의 `fake sleep`을 깨우지 않게 하기 위해서다.

- [ ] **1. 실패하는 테스트 작성**
  - `tests/catalog.rs`(컨테이너, 관찰용 연결로 객체를 만든다)
    - `schemas_hide_system_schemas`
      - 준비: `CREATE SCHEMA app; CREATE SCHEMA "Mixed Case";`. 관찰용 연결에서 `CREATE TEMP TABLE tmp (x int)`을 해서 임시 스키마를 만든다.
      - 확인: 결과에 `Mixed Case`, `app`, `public`이 이 순서로 있다. `pg_catalog`, `information_schema`, `pg_toast`, `pg_temp_`·`pg_toast_temp_`로 시작하는 이름은 없다.
    - `relations_list_kinds_and_hide_partitions`
      - 준비: `app`에 테이블 `t`, 파티션 테이블 `p`와 그 파티션 `p_2026`, 뷰 `v`, 구체화 뷰 `m`, 시퀀스 `seq`, 인덱스를 만든다. `CREATE FOREIGN DATA WRAPPER w; CREATE SERVER s FOREIGN DATA WRAPPER w;` 뒤에 외부 테이블 `f`를 만든다.
      - 확인: 결과가 `[f ForeignTable, m MaterializedView, p PartitionedTable, t Table, v View]`이다.
    - `columns_follow_definition_order`
      - 준비: `CREATE TABLE app.c (b text NOT NULL, a int, x varchar(255), d timestamptz, PRIMARY KEY (a, b)); ALTER TABLE app.c DROP COLUMN x;`
      - 확인: 결과가 `[b "text" NotNull Primary, a "integer" NotNull Primary, d "timestamp with time zone" Nullable Plain]`이다.
    - `names_arrive_unquoted`: `"Mixed Case"` 안에 `"a""b"`, `"한글"` 테이블을 만든다. `relations("Mixed Case")`의 이름이 `a"b`, `한글`이다.
    - `missing_objects_are_empty`: `relations("nope")`, `columns("public", "nope")` 모두 `Ok(vec![])`다.
    - `catalog_works_on_read_only_connection`: 읽기 전용 설정으로 연결해도 `schemas()`가 `public`을 돌려준다.
    - `schemas_query_can_be_cancelled`
      - 준비: 관찰용 연결에서 `BEGIN; LOCK TABLE pg_catalog.pg_namespace IN ACCESS EXCLUSIVE MODE;`로 조회를 기다리게 한다.
      - 실행: 드라이버 연결의 `schemas()`를 띄운 뒤 `cancel_handle().cancel()`
      - 확인: 1초 안에 `Err(Cancelled)`다. `ROLLBACK` 뒤 같은 연결의 `schemas()`가 성공한다.
      - 잠글 수 없으면(권한, 서버가 거절) 멈추고 보고한다. 그러면 fake 테스트(3단계)로 대신할지는 작업지시자가 정한다.
    - `quote_identifier_agrees_with_server`
      - 확인할 이름: `pg_get_keywords()`의 모든 단어와 `users`, `Users`, `my table`, `a"b`, `한글`, `_x`, `x1`, `1x`, `a$b`, 빈 이름
      - 서버가 감싸는 이름(`quote_ident(이름) <> 이름`)은 우리 결과가 서버와 글자까지 같다.
      - 서버가 감싸지 않는데 우리가 감싸는 이름은 `pg_get_keywords()`에서 `catcode = 'U'`인 단어뿐이다. 그 수를 테스트 실패 메시지에 넣고 보고서에 적는다.
  - `fake_driver.rs`: `fake_catalog_returns_fixture`. `schemas()` → `[audit, public]`, `relations("public")` → 세 개(이름순), `columns("public", "users")` → 세 개, `relations("broken")` → 서버 에러, `catalog_calls` 기록
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-postgres --test catalog`. 메서드가 없어 컴파일 에러로 실패한다.
- [ ] **3. 구현**: 위대로 한다. core `driver.rs`의 `trait_objects_are_send`는 그대로 통과해야 한다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 문서**: 아키텍처의 Driver trait 코드 블록에 메서드 세 개를 더하고, 아래 목록에 한 줄 더한다. "트리 연결에서만 부른다. 시스템 스키마는 드라이버가 빼고, 순서는 드라이버가 정한다(#24)."
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령, C1~C4
- [ ] **7. 단계 보고서**: `mydocs/working/task_24_stage2.md`. 서버가 감싸지 않는데 우리가 감싸는 단어 수를 적는다.
- [ ] **8. 커밋**: `Task #24: 2단계 - 조회 메서드와 PostgreSQL 카탈로그`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 3단계: 트리 연결과 트리 저장소

**파일**
- 생성: app `src/catalog_session.rs`, `src/catalog_tree.rs`, `src/catalog_model.rs`
- 수정: app `src/main.rs`(`mod`), `src/session.rs`, `src/main_view.rs`, `src/fake_driver.rs`(`refuse_catalog`, `connect_accesses`)
- 수정: `scripts/check_cancel.ps1`, `scripts/measure_memory.ps1`
- 수정: `mydocs/tech/architecture.md`("app과 드라이버 연결" 절)
- 생성: `mydocs/working/task_24_stage3.md`

**받는 것**: 2단계의 조회 메서드, 지금의 `CancelGate`(`cancel_gate.rs`). **만드는 것**: 공통 제약의 트리 작업과 두 연결, 그리고 아래 이름들.

**트리 작업**(`catalog_session.rs`)
- 작업 하나가 트리 연결과 `CancelGate`를 든다. 요청은 받은 순서대로 줄을 선다.
- 요청마다 `gate.begin(RunId(id.0), cancel_wait)`으로 시작하고 끝나면 `gate.end()`를 부른다. `LoadId`는 늘기만 한다.
- 조회를 기다리는 동안에도 명령을 받는다. `tokio::select!`를 쓰고, `biased;`로 조회를 먼저 본다.
  - 실행 중인 요청의 `withdraw`면 `gate.cancel(RunId(id.0))`을 부른다.
  - 줄 서 있는 요청의 `withdraw`면 줄에서 뺀다.
  - 거둔 요청은 이벤트를 보내지 않는다. 취소로 끝나도, 그사이 결과가 와도 그렇다.
- `CatalogSession`을 버리면 `gate.close()`를 부르고 명령 채널을 닫는다. 실행 중인 조회에는 취소가 간다.

**두 연결**(`session::open`)
- `runtime::spawn` 안에서 `tokio::join!(biased; driver.connect(&config), driver.connect(&config))`로 두 연결을 함께 맺는다. 첫째가 에디터 연결이다. `biased;`라서 fake 드라이버가 받는 순서가 늘 같다.
- 에디터 연결이 실패하면 그 에러를 돌려준다. 트리 연결이 성공했어도 버린다.
- 에디터 연결만 성공하면 `CatalogOpen::Failed(그 에러)`다.
- 둘 다 맺은 뒤 `config`(비밀번호 포함)를 버린다. 에디터 세션은 지금 `connect`와 같은 방법으로 띄운다. 공통 부분은 함수 하나로 나눈다.

**트리 저장소**(`catalog_tree.rs`, 순수)
- `pub struct NodeId(pub u32)`(`Copy, Eq, Hash`), `pub enum Parent { Root, Node(NodeId) }`
- `pub enum NodeKind { Schema, Relation(RelationKind), Column { type_name: Box<str>, nullability: Nullability, key: ColumnKey } }`
- `pub enum LoadState { NotLoaded, Loading(LoadId), Loaded, Failed(String) }`
- `pub struct Node { pub name: Box<str>, pub kind: NodeKind }`. 부모, 자식, 상태, 관심 수는 저장소 안에 둔다.
- `CatalogTree` 메서드
  - `new() -> Self`
  - `state(&self, Parent) -> &LoadState`, `children(&self, Parent) -> &[NodeId]`, `node(&self, NodeId) -> &Node`
  - `target(&self, Parent) -> LoadTarget`: 그 부모의 자식을 불러올 조회
  - `find_schema(&self, name: &str) -> Option<NodeId>`
  - `request(&mut self, Parent) -> Option<(LoadId, LoadTarget)>`: 관심 수를 1 늘린다. 상태가 `NotLoaded`나 `Failed`면 `Loading`으로 바꾸고 조회를 돌려준다. 끊긴 뒤면 조회 없이 `Failed(끊긴 원인)`으로 둔다.
  - `withdraw(&mut self, Parent) -> Option<LoadId>`: 관심 수를 1 줄인다. 0이 되었고 `Loading`이면 `NotLoaded`로 되돌리고 거둘 번호를 돌려준다.
  - `refresh(&mut self, Parent, expanded: impl Fn(Parent) -> bool) -> Vec<(LoadId, LoadTarget)>`: 그 부모와, 그 아래에서 `expanded`이고 `Loaded`인 노드를 모두 다시 불러온다.
  - `apply(&mut self, CatalogEvent)`
    - 모르는 번호나 지금 `Loading`의 번호가 아닌 응답은 버린다.
    - 성공하면 자식을 이름으로 맞춘다. 남은 이름은 같은 `NodeId`와 그 아래를 그대로 두고, 사라진 이름은 자식에서 뺀다. 새 이름은 `NotLoaded`로 더한다. 순서는 받은 순서다.
    - 실패하면 `Failed(query_error_text(&err))`다. `ConnectionLost`면 `lose`도 부른다.
  - `lose(&mut self, message: String)`, `lost(&self) -> Option<&str>`
- **늦은 응답**: 거두거나 새로고침한 조회의 응답은 번호가 맞지 않아 버려진다. 사라진 노드의 응답도 같다.

**트리 모델**(`catalog_model.rs`, GPUI 엔티티)
- `pub struct CatalogModel { tree: CatalogTree, link: CatalogLink, dialect: SqlDialect, _events: Task<()> }`, `enum CatalogLink { Open(CatalogSession), Unavailable(String) }`
- `pub fn new(open: CatalogOpen, dialect: SqlDialect, cx: &mut Context<Self>) -> Self`: `Open`이면 이벤트를 받아 `tree.apply` 뒤 `cx.notify()`하는 작업을 띄우고, 곧바로 `request(Parent::Root)`를 보낸다. `Failed`면 `Unavailable(connect_error_text(&err))`다.
- `request(&mut self, Parent, cx)`, `withdraw(&mut self, Parent, cx)`, `refresh(&mut self, Parent, expanded, cx)`: 저장소가 돌려준 조회를 `CatalogHandle`로 보낸다.
- `tree(&self) -> &CatalogTree`, `dialect(&self) -> SqlDialect`
- `status(&self) -> CatalogStatus<'_>`, `pub enum CatalogStatus<'a> { Open, Unavailable(&'a str), Lost(&'a str) }`

**MainView**
- `on_connected`는 `session::open`의 `Opened`를 받는다. `CatalogModel`을 만들어 `catalog: Option<Entity<CatalogModel>>`에 둔다.
- `disconnect`는 `catalog`를 버린다. 다시 연결하면 새 모델을 만든다. 옛 모델의 이벤트 작업은 모델과 함께 멈춘다.
- 패널에 넘기는 일은 4단계에서 한다.

**fake 드라이버**
- `FakeState.refuse_catalog: AtomicBool`: 켜면 `connects`를 늘리기 전 값이 홀수인 연결 시도(`open`의 둘째, 곧 트리 연결)를 `Rejected(53300, "sorry, too many clients already")`로 거절한다. `open`이 `biased;`로 에디터부터 맺으므로 순서가 정해진다.
- `FakeState.connect_accesses: Mutex<Vec<AccessMode>>`: 연결 시도마다 접근 방식을 남긴다.

**스크립트**
- `check_cancel.ps1`: 관찰 쿼리에 `AND query LIKE '%pg_sleep%'`을 더한다. 취소 뒤에도 마지막 쿼리 글자는 남으므로 같은 pid를 계속 본다.
- `measure_memory.ps1`: 앱 연결이 2개(에디터와 트리)인지 센다. 문서 주석의 "하나"를 고친다.

- [ ] **1. 실패하는 테스트 작성**
  - `catalog_session.rs`(fake, tokio)
    - `loads_in_request_order`: `load(1, Schemas)`, `load(2, Relations{public})`, `load(3, Columns{public, users})` → 이벤트가 1, 2, 3 순서로 오고 내용은 fake 기본값이다. `catalog_calls` == `["schemas", "relations:public", "columns:public.users"]`
    - `withdrawing_queued_load_skips_it`: `catalog_delay` 100 ms, `load(1)`, `load(2)`, `withdraw(2)` → 이벤트는 1뿐이다. `catalog_calls`에 `relations:public`이 없다.
    - `withdrawing_running_load_cancels_it`
      - 준비: `catalog_delay` `Duration::MAX`, `load(1)`. `catalog_calls`에 남을 때까지 기다린다.
      - 실행: `withdraw(1)`, 그다음 `catalog_delay` 0, `load(2)`
      - 확인: `catalog_cancels` == 1, 이벤트는 2뿐이고 `Ok`다. `log`에서 `cancel-end`가 둘째 조회의 기록보다 앞이다.
    - `dropping_catalog_session_cancels_running_load`: 조회 중에 `CatalogSession`을 버린다. `catalog_cancels` == 1
    - `lost_connection_is_reported`: `load(1, Relations{gone})` → `Err(ConnectionLost)`
  - `session.rs`
    - `open_connects_editor_and_catalog`
      - `open` → `connects` == 2, `catalog`가 `Open`이다.
      - 에디터로 `fake rows 1`을 실행하면 `Columns`가 오고, 트리로 `load(1, Schemas)`를 하면 `Ok`가 온다.
    - `open_keeps_editor_when_catalog_refused`: `refuse_catalog` → `Ok(Opened)`이고 `catalog`는 `Failed(Rejected(53300))`다.
    - `open_fails_when_editor_refused`: 비밀번호 `wrong…` → `Err(Rejected(28P01))`
    - `open_applies_access_to_both_connections`: 읽기 전용 설정 → `connect_accesses` == `[ReadOnly, ReadOnly]`
  - `catalog_tree.rs`
    - `request_starts_load_once`: `request(Root)` → `Some((_, Schemas))`. 다시 부르면 `None`이고 상태는 그대로 `Loading`이다.
    - `apply_fills_children_in_order`: 스키마 `[audit, public]` 응답 → `children(Root)` 이름이 `[audit, public]`이고 상태는 `Loaded`다.
    - `withdraw_last_interest_reverts_loading`: `request`, `withdraw` → `Some(id)`, 상태 `NotLoaded`. 그 뒤 온 `apply(id)`는 버려져 자식이 없다.
    - `withdraw_keeps_load_while_other_interest`: `request` 두 번, `withdraw` 한 번 → `None`, 상태는 그대로 `Loading`
    - `failed_load_can_be_retried`: 서버 에러 응답 → `Failed(query_error_text(..))`. 다시 `request`하면 새 번호로 조회한다.
    - `refresh_keeps_surviving_children`
      - 준비: `public` 아래 `[orders, users]`, `users`의 열을 불러왔다.
      - 실행: `refresh(public, |p| p == users)` → `Relations{public}`과 `Columns{public, users}` 두 조회
      - 확인: 관계 응답 `[users, zeta]`를 넣으면 `users`의 `NodeId`가 그대로이고 열 자식도 남는다. `orders`는 자식에 없다. `zeta`는 `NotLoaded`다.
    - `late_result_for_removed_node_is_ignored`: 위에서 사라진 `orders`의 열 응답은 버려진다(패닉하지 않는다).
    - `lost_connection_fails_new_requests`: `ConnectionLost` 응답 → `lost()`가 `Some`이다. 이미 불러온 자식은 그대로다. 그 뒤의 `request(다른 노드)` → `None`, 상태 `Failed(끊긴 원인)`
  - `main_view.rs`(헤드리스)
    - `connecting_loads_schema_list`: 연결하면 `catalog`의 루트가 `Loaded`이고 자식 이름이 `[audit, public]`이다. `connects` == 2
    - `disconnect_drops_catalog`: 연결된 항목을 지우면 `catalog`가 `None`이다.
    - `catalog_refused_keeps_editor`: `refuse_catalog` → 연결 상태는 `Connected`이고, `status()`가 `Unavailable`이며 원인에 `too many clients`가 든다. `fake rows 1`을 실행할 수 있다.
    - `reconnect_replaces_catalog`: 다시 연결하면 모델이 새 엔티티다. 옛 모델의 늦은 응답(`catalog_delay` 200 ms 동안 다시 연결)이 새 모델에 붙지 않는다.
    - 지금의 테스트에서 `connects` 기대값은 연결 한 번에 2(에디터와 트리)로 고치고 주석을 단다. `cancels` 기대값은 그대로 통과해야 한다(트리 취소는 `catalog_cancels`에 센다).
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app`. 새 이름이 없어 컴파일 에러로 실패한다.
- [ ] **3. 구현**: 위 "트리 작업"부터 "MainView"까지대로 한다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 스크립트와 회귀 확인**(release)
  - 고친 `check_cancel.ps1`: 다음 프레임 반영과 서버 1초 안이 그대로인지 본다.
  - 고친 `measure_memory.ps1 -Connect …`: 연결 2개에서 유효로 나오는지, 값이 #23과 얼마나 다른지 본다.
- [ ] **6. 문서**: 아키텍처 "app과 드라이버 연결" 절
  - 그림에 트리 연결과 트리 작업을 더한다.
  - 세션 목록에 다음을 적는다. 두 연결을 함께 맺고 실패를 나눠 다루는 규칙, 트리 작업의 줄·거두기·`CancelGate`, 커밋하지 않은 DDL이 트리에 보이지 않는 것.
- [ ] **7. 전체 확인**: 공통 제약의 확인 명령, C1~C4
- [ ] **8. 단계 보고서**: `mydocs/working/task_24_stage3.md`. 대기 메모리 변화를 적는다.
- [ ] **9. 커밋**: `Task #24: 3단계 - 트리 연결과 트리 저장소`
- [ ] **10. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 4단계: 트리 화면과 패널

**파일**
- 생성: app `src/panel_rows.rs`, `scripts/prepare_big_schema.ps1`
- 수정: app `src/connection_panel.rs`, `src/main_view.rs`, `src/main.rs`(`DADB_PROBE_EXPAND`), `src/probe_connect.rs`, `src/fake_driver.rs`(테스트가 카탈로그를 바꾸는 도우미)
- 수정: `scripts/measure_memory.ps1`, `scripts/measure_scroll.ps1`(`-Expand <스키마>` → `DADB_PROBE_EXPAND`)
- 생성: `mydocs/working/task_24_stage4.md`

**받는 것**: 3단계의 `CatalogModel`, `CatalogTree`, `NodeId`, `Parent`, `CatalogStatus`.

**만드는 것**
- **패널 행**(`panel_rows.rs`, 순수)
  - `pub enum TreeKey { Live, Node(NodeId) }`(`Copy, Eq, Hash`), `pub enum LiveRow { Saved(usize), Probe }`
  - `pub enum PanelRow { Connection { index: usize }, Probe, Node { id: NodeId, depth: usize }, Loading { parent: Parent, depth: usize }, Failed { parent: Parent, depth: usize }, Empty { parent: Parent, depth: usize }, TreeStatus }`. 실패 문구는 그릴 때 저장소에서 읽는다(행에 글자를 담지 않는다).
  - `pub fn panel_rows(connections: usize, live: Option<LiveRow>, tree: Option<(&CatalogTree, CatalogStatus<'_>)>, expanded: &HashSet<TreeKey>) -> Vec<PanelRow>`
    - 측정 연결이면 `Probe` 행이 맨 앞이다.
    - 연결된 행 바로 뒤에 트리가 온다. `Live`가 펼쳐져 있을 때만이다.
    - 트리 연결이 열리지 않았거나 끊겼으면 트리 맨 앞에 `TreeStatus` 행을 둔다.
    - 펼친 노드는 상태에 따라 자식 행, `Loading`, `Failed`, `Empty` 가운데 하나를 그 아래에 둔다.
    - 깊이는 스키마 1, 관계 2, 열 3이다.
  - `pub enum NavKey { Up, Down, Home, End, Right, Left }`, `pub enum Nav { Select(usize), Expand(TreeKey), Collapse(TreeKey), Stay }`
  - `pub fn navigate(rows: &[PanelRow], selected: Option<usize>, key: NavKey, expanded: &HashSet<TreeKey>, live: Option<LiveRow>) -> Nav`. 규칙은 수행계획서 3.6절 "키보드"다. 펼칠 수 있는 행은 연결된 행, 스키마, 관계다. 열과 자리표시 행은 펼칠 수 없다.
  - `pub fn relation_kind_text(kind: RelationKind) -> &'static str`, `pub fn column_detail_text(type_name: &str, nullability: Nullability, key: ColumnKey) -> String`. 문구는 공통 제약의 표대로다.
- **패널**(`connection_panel.rs`)
  - 목록을 GPUI `list`(`ListState`, 가변 높이)로 그린다. 행 목록이 바뀌면(모델 알림, 펼치기·접기, 목록 변경) `panel_rows`를 다시 만들고 `ListState::reset`을 부른다. 보이는 행만 그린다.
  - 연결 행은 지금처럼 두 줄이다. id와 이름 표시(`●`, `연결 중…`, `운영`, `읽기 전용 · `)를 그대로 둔다. 연결된 행에는 화살표 `conn-toggle`이 붙는다.
  - 트리 행은 한 줄이다. 들여쓰기는 깊이 × 12px이고, 펼칠 수 있으면 화살표(`▸`/`▾`)가 붙는다. 이름은 `display_label(이름, 128)`이고 말줄임으로 자른다. 오른쪽의 `tree-detail`에는 종류나 타입을 흐린 색으로 둔다.
  - `pub fn set_catalog(&mut self, catalog: Option<Entity<CatalogModel>>, live: Option<LiveRow>, cx)`: 모델을 `observe`하고 `expanded`를 `{Live}`로 비운다.
  - 모델의 루트가 처음 `Loaded`가 되면, 스키마가 하나뿐일 때 그 스키마를 펼친다. 측정 모드에서는 `DADB_PROBE_EXPAND`의 스키마를 펼친다(`find_schema`).
  - **펼치기**: `expanded`에 넣고 `model.request(그 부모)`를 부른다. **접기**: `expanded`에서 빼고, 그 노드와 그 아래에서 펼쳐 둔 노드마다 `model.withdraw`를 부른다. 다시 펼치면 아래의 펼침도 되살아나고 다시 `request`한다. 연결된 행을 접으면 트리 전체가 그렇다.
  - **선택**: `selected: Option<RowKey>`, `enum RowKey { Connection(ConnectionId), Probe, Node(NodeId), Placeholder(TreeKey) }`. 행 목록이 바뀌어도 키로 다시 찾는다. 노드가 사라졌으면 가장 가까운 남은 조상으로 옮긴다. 연결·편집·삭제 버튼은 `RowKey::Connection`일 때만 켜진다.
  - **누르기**
    - 화살표: 펼치거나 접는다.
    - 행 한 번: 고르고 목록에 포커스를 준다.
    - 스키마 행 더블클릭: 펼치거나 접는다. 관계·열 행 더블클릭은 5단계에서 넣는다.
    - 실패 행 한 번: 다시 불러온다(`request`).
  - **키**: 목록 `on_action`에서 `navigate` 결과대로 한다. `ActivateRow`(Enter)는 행마다 다르다. 연결 행은 연결이고, 이미 연결된 항목이면 하지 않는다. 스키마는 펼치기·접기, 실패 행은 다시 불러오기다. 관계·열 행은 5단계에서 넣는다.
  - **접근성**: 목록 `role(Tree)`, `aria_label("연결과 스키마")`. 트리 행은 `role(TreeItem)`, 화면에 그린 글자를 라벨로, 펼칠 수 있으면 `aria_expanded`를 준다.
- **MainView**
  - `render`: 패널과 오른쪽을 `h_resizable("main-split")`으로 나눈다. 패널 쪽은 `resizable_panel().size(PANEL_DEFAULT_WIDTH).size_range(PANEL_MIN_WIDTH..PANEL_MAX_WIDTH)`다. 너비는 저장하지 않는다.
  - 연결되면 `panel.set_catalog(Some(model), live)`를 부른다. `live`는 저장된 연결이면 `Saved(목록 번호)`, 측정 연결이면 `Probe`다. 끊기면 `set_catalog(None, None)`이다.
- **큰 스키마 준비**(`prepare_big_schema.ps1 -Container <이름> [-Database postgres] [-Schemas 500] [-Tables 10000] [-Columns 20]`): 컨테이너 안의 psql로 `DO` 블록을 보낸다. 스키마 `bulk_001`~`bulk_499`(빈 스키마)와 `big`을 만들고, `big`에 `t00001`~`t10000` 테이블을 만든다. 테이블마다 `c01`~`c20` `int` 열이다. 이미 있으면 지우고 다시 만든다. 걸린 시간을 출력한다.

- [ ] **1. 1만 행 확인(먼저)**
  - 준비: `panel_rows`와 트리 행 그리기(화살표, 이름)만 먼저 만든다. `prepare_big_schema.ps1`로 로컬 컨테이너에 큰 스키마를 만든다.
  - 확인: release 앱으로 연결해 `big`을 펼치고, 휠과 스크롤 막대로 끝까지 내리며 멈춤이 보이는지 본다. 펼치기·접기에 걸린 시간을 보고서에 적는다.
  - 멈춤이 보이면 다음 일로 가지 않고 보고한다. 연결 행을 한 줄로 줄이고 `uniform_list`로 바꿀지는 작업지시자가 정한다(수행계획서 5절 1번).
- [ ] **2. 실패하는 테스트 작성**
  - `panel_rows.rs`
    - `rows_put_tree_under_live_connection`: 연결 3개, `Saved(1)`, 스키마 `[audit, public]`, `expanded {Live}` → `[Connection 0, Connection 1, Node audit 1, Node public 1, Connection 2]`
    - `collapsed_live_connection_hides_tree`: `expanded {}` → 연결 행 셋뿐이다.
    - `placeholder_rows_follow_state`: 펼친 `public`이 `Loading`이면 `Loading{public, 2}`, `Failed`면 `Failed{public, 2}`, 빈 `Loaded`면 `Empty{public, 2}`
    - `probe_row_comes_first`: `Probe` → `[Probe, Node audit, Node public, Connection 0, …]`
    - `tree_status_row_when_unavailable_or_lost`: `Unavailable`·`Lost` → 연결된 행 바로 뒤에 `TreeStatus`. 끊겼어도 불러온 노드 행은 그 뒤에 남는다.
    - `navigation_moves_expands_and_climbs`
      - `Down`·`Up`은 한 칸씩 움직인다. `Home`·`End`는 처음과 끝으로 간다.
      - 접힌 스키마에서 `Right`는 `Expand`, 펼친 스키마에서 `Right`는 첫 자식 `Select`다.
      - 펼친 스키마에서 `Left`는 `Collapse`, 관계 행에서 `Left`는 부모 스키마 `Select`다.
      - 연결되지 않은 연결 행과 열 행에서 `Right`는 `Stay`다.
    - `detail_texts`: `relation_kind_text` 다섯 개. `column_detail_text("int8", NotNull, Primary)` → `int8 · PK`, `("text", NotNull, Plain)` → `text · NOT NULL`, `("text", Nullable, Plain)` → `text`
  - `main_view.rs`(헤드리스, fake)
    - `tree_shows_schemas_under_connected_item`: 연결하면 `("tree-node", audit)`과 `("tree-node", public)`의 값이 `audit`, `public`이다.
    - `expanding_schema_loads_relations`: `("tree-toggle", public)`을 누르면 관계 행 셋이 보이고, `orders`의 `tree-detail`이 `테이블`이다. `catalog_calls`에 `relations:public`이 한 번 있다.
    - `only_schema_is_expanded_on_connect`: 카탈로그를 스키마 `public` 하나로 바꾸고 연결하면 관계 행이 바로 보인다.
    - `collapse_and_reexpand_while_loading`
      - 준비: `catalog_delay` `Duration::MAX`, `public`을 펼친다. `tree-loading`이 보인다.
      - 실행: 접는다(`catalog_cancels` == 1). `catalog_delay` 0으로 바꾸고 다시 펼친다.
      - 확인: 관계 행이 보인다.
    - `failed_load_shows_retry_row`: `broken`을 펼치면 `tree-failed`가 `불러오지 못했다: permission denied for schema broken (SQLSTATE 42501) · 누르면 다시 불러온다`다. 누르면 `catalog_calls`에 `relations:broken`이 두 번이다.
    - `lost_catalog_keeps_loaded_nodes_and_editor`: `public`을 펼친 뒤 `gone`을 펼친다. `tree-status`가 `트리 연결이 끊겼다: …`로 시작하고, `public`의 관계 행은 남는다. `fake rows 1`을 실행할 수 있다.
    - `tree_expands_while_query_runs`: `select fake sleep` 실행 중에 `public`을 펼치면 관계 행이 보인다.
    - `tree_expands_while_result_is_open`: `fake rows 5000`(다 받지 않은 결과) 뒤에 `public`을 펼치면 관계 행이 보인다.
    - `selection_survives_load`: `public`을 고른 뒤 `audit`을 펼쳐 불러와도 고른 행이 `public`이다.
    - `buttons_follow_connection_rows_only`: 트리 행을 고르면 `conn-edit`, `conn-delete`, `conn-connect`가 꺼지고, 연결 행을 고르면 켜진다.
    - `keyboard_moves_and_expands`: 목록에 포커스를 두고 `down`(audit) → `down`(public) → `right`(펼침, 관계 행 셋) → `right`(첫 관계 `active_users` 선택) → `left`(public 선택) → `left`(접힘)
    - `enter_on_connection_row_connects_once`: 연결되지 않은 행에서 `enter`면 연결하고, 연결된 행에서 다시 `enter`하면 `connects`가 늘지 않는다.
    - `bidi_names_are_drawn_clean`: 스키마 이름 `x\u{202E}y` → 행 값 `xy`
    - `probe_mode_shows_probe_row_and_expands_schema`: `Probes { connect, expand: Some("public") }` → `conn-probe`가 있고 `public`의 관계 행이 보인다.
  - `probe_connect.rs`: `probe_expand_reads_schema_name`. 빈 값은 `None`이다.
- [ ] **3. 테스트 실패 확인**: `cargo test -p dadb-app`
- [ ] **4. 구현**: 위 "만드는 것"대로 한다. 지금의 패널 테스트(`conn-item` 클릭, 더블클릭 연결, 운영 표시)는 그대로 통과해야 한다.
- [ ] **5. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **6. 실제 앱 확인**(release): 너비 끌기(최소·최대), 1만 관계 펼치기·접기, 키보드 이동, 실행 중 펼치기를 본다. 결과를 보고서에 적는다.
- [ ] **7. 전체 확인**: 공통 제약의 확인 명령
- [ ] **8. 단계 보고서**: `mydocs/working/task_24_stage4.md`. 1번의 1만 행 확인 결과를 적는다.
- [ ] **9. 커밋**: `Task #24: 4단계 - 트리 화면과 패널`
- [ ] **10. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 5단계: 트리 동작

**파일**
- 수정: app `src/sql_editor.rs`, `src/connection_panel.rs`, `src/main_view.rs`
- 생성: `mydocs/working/task_24_stage5.md`

**받는 것**: 1단계의 `qualified_name`, `quote_identifier`, `preview_select`, `insert_after_statement`. 4단계의 패널, 선택, `RowKey`.

**만드는 것**
- **에디터**
  - `insert_text`: 조합 중인 글자(`marked_text_range`)가 있으면 먼저 확정한다(`unmark_text`). 그 뒤 선택 영역이 있으면 `EditorState::replace`, 없으면 `EditorState::insert`를 부른다. 커서는 넣은 글 끝이다.
  - `insert_statement`: 같은 방법으로 조합을 확정한 뒤 `insert_after_statement(글, 커서, statement, dialect)`를 부른다. `set_selected_range(at..at)` 뒤 `insert(text)`로 넣는다. 그래서 커서가 `at + text.len()`이다.
  - 두 함수 모두 한 번의 되돌리기로 되돌아간다(`EditorState`가 `EditIntent::Atomic`으로 기록한다).
- **넣을 글자**(패널)
  - 관계 행: `qualified_name(스키마, 이름, dialect)`
  - 열 행: `quote_identifier(이름, dialect)`
  - 스키마 행: `quote_identifier(이름, dialect)`(메뉴의 이름 복사에만 쓴다)
  - `dialect`는 `CatalogModel::dialect`다.
- **더블클릭·Enter**: 관계·열 행이면 `PanelEvent::InsertName(글자)`를 낸다. `MainView`는 `editor.insert_text` 뒤 `editor.focus`를 부른다.
- **오른쪽 클릭 메뉴**: 행 `.context_menu`로 띄운다(GPUI Kit `ContextMenuExt`). 메뉴를 열면 그 행을 고른다.
  - 관계: `이름 복사`, `SELECT 넣기`(`PanelEvent::InsertSelect(preview_select(..))`), `새로고침`(그 관계의 `refresh`)
  - 스키마: `이름 복사`, `새로고침`
  - 열: `이름 복사`
  - 연결 행: `연결`, `편집`, `삭제`(지금 `PanelEvent`), 연결된 행이면 `새로고침`(`Parent::Root`의 `refresh`)
- **복사**: `cx.write_to_clipboard(ClipboardItem::new_string(글자))`
- **`SELECT` 넣기**: `MainView`가 `editor.insert_statement(sql, dialect)` 뒤 `editor.focus`를 부른다.
- **새로고침**: `model.refresh(부모, |p| expanded에 p가 있다)`

- [ ] **1. 실패하는 테스트 작성**
  - `sql_editor.rs`
    - `insert_text_at_cursor`: `"SELECT  FROM x"`, 커서 7 → `insert_text("public.orders")` → `"SELECT public.orders FROM x"`, 커서 20
    - `insert_text_replaces_selection`: `"SELECT a FROM x"`에서 `a`를 고르고 `insert_text("id")` → `"SELECT id FROM x"`
    - `insert_text_keeps_composed_syllable`: 끝에서 `"한"`을 조합 중(`compose`)일 때 `insert_text("x")` → 글자는 `"한x"`이고 조합 범위는 `None`이다.
    - `insert_statement_goes_after_current_statement`: `"SELECT 1"`, 커서 0 → `insert_statement("SELECT * FROM public.users LIMIT 200;", Postgres)` → `"SELECT 1;\nSELECT * FROM public.users LIMIT 200;"`, 커서는 글 끝
  - `main_view.rs`(헤드리스, fake)
    - `double_click_relation_inserts_qualified_name`: `public`을 펼치고 `orders`를 더블클릭하면 에디터 글이 `public.orders`이고 에디터에 포커스가 있다.
    - `enter_on_column_inserts_column_name`: `users`를 펼치고 `email` 행을 고른 뒤 `enter` → 에디터 글 `email`
    - `quoted_names_are_inserted_quoted`: 스키마 `Mixed`, 관계 `My Table`, 열 `한글` → 관계를 넣으면 `"Mixed"."My Table"`, 열을 넣으면 `"한글"`
    - `menu_copy_name_writes_clipboard`: `orders`를 오른쪽 클릭하고 `within("popup-menu").click(0)` → 클립보드 `public.orders`
    - `menu_select_inserts_preview`: 에디터 `"SELECT 1"`, 커서 0, `orders` 메뉴의 `SELECT 넣기` → 에디터 글 `"SELECT 1;\nSELECT * FROM public.orders LIMIT 200;"`
    - `menu_refresh_reloads_expanded`: `public`과 `users`를 펼친 뒤 `public`의 `새로고침` → `catalog_calls`에 `relations:public`과 `columns:public.users`가 한 번씩 더 있다. fake 카탈로그에서 `orders`를 지운 뒤 새로고침하면 `orders` 행이 사라진다.
    - `connection_row_menu_has_actions`: 연결 행을 오른쪽 클릭하면 메뉴 항목이 `연결`, `편집`, `삭제`다. 연결된 행이면 `새로고침`이 더해진다. `편집`을 누르면 편집 대화상자가 뜬다(`conn-form-save`).
    - `tree_actions_never_execute`: 위 동작을 모두 해도 `state.executed`가 비어 있다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app`
- [ ] **3. 구현**: 위 "만드는 것"대로 한다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 실제 앱 확인**(release, 로컬 컨테이너): 더블클릭으로 넣고 Ctrl+Enter로 실행, `SELECT 넣기` 뒤 Ctrl+Enter, 이름 복사 뒤 다른 프로그램에 붙여 넣기, 새로고침(다른 도구로 테이블을 만든 뒤)
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령
- [ ] **7. 단계 보고서**: `mydocs/working/task_24_stage5.md`
- [ ] **8. 커밋**: `Task #24: 5단계 - 트리 동작`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 6단계: 확인, 측정, 문서

**파일**
- 생성: PG `tests/catalog_timing.rs`(`#[ignore]`, 기록용)
- 수정: `mydocs/tech/architecture.md`(새 "스키마 트리" 절), `mydocs/manual/gpui_guide.md`, `mydocs/manual/perf_measurement.md`
- 생성: `mydocs/working/task_24_stage6.md`

**측정**(release, Windows, 로컬 Docker `postgres:18-alpine`, 큰 스키마는 `prepare_big_schema.ps1` 기본값)

| 지표 | 명령 | 기준 |
|---|---|---|
| 콜드 스타트 | `measure_startup.ps1` | 1초 미만, #23 값과 비교 |
| 대기 메모리 | `measure_memory.ps1 -Connect … -Container …` 두 번: 그대로, 그리고 `-Expand big` | 둘 다 150 MB 미만 |
| 10만 행 스크롤 | `measure_scroll.ps1 -Connect … -Expand big`, 1280×800과 2560×1440 | 휠 0.1%, 막대 0.5% 이하 |
| 쿼리 취소 | `check_cancel.ps1`(3단계에서 고친 것) | 다음 프레임, 서버 1초 안 |
| 기록 | `cargo test --release -p dadb-driver-postgres --test catalog_timing -- --ignored --nocapture` | 연결 하나와 둘(함께)의 연결 시간을 번갈아 20회 잰 중앙값, `relations("big")` 20회 중앙값 |
| 기록 | 실행 파일 크기 | #23과 비교 |

- 트리 1만 행을 끝까지 스크롤할 때 놓친 프레임은 측정용 빌드에 트리 시나리오가 없어 재지 않는다. 실제 앱에서 본 결과(4단계 1번)를 적고 "미측정"으로 둔다.

- [ ] **1. 측정**: 위 표대로 잰다. 기준을 넘으면 멈추고 보고한다.
- [ ] **2. 실제 앱 확인**: 수행계획서 3.4~3.8절의 동작을 하나씩 해 본다.
  - 읽기 전용 연결과 운영 표시 연결에서 트리가 보인다.
  - 트리 연결만 실패시킨다. 서버의 `max_connections`를 낮춰 두 번째 연결을 거절하게 한다.
  - 트리 연결만 끊는다. 관찰용 psql에서 `pg_terminate_backend`로 트리 백엔드를 끝낸다.
  - 다시 연결한다.
  - 창을 닫는다.
- [ ] **3. IME**: `pwsh scripts/check_ime.ps1`. 트리에서 이름을 넣은 뒤 에디터에서 한글을 입력해 본다(IME 체크리스트 1~5번).
- [ ] **4. 문서**
  - 아키텍처 새 "스키마 트리" 절: 트리 저장소(상태, 관심 수, 늦은 응답), 패널 행과 선택, 키보드, 이름 넣기·따옴표 규칙, `SELECT` 넣기 위치, 새로고침, 정한 이유는 [Task #24 수행계획서](task_24.md) 3~4절
  - GPUI 작업 시 주의: `list`(가변 높이)와 `ListState::reset`, `h_resizable` 크기 범위, GPUI Kit `Tree`의 제약(자식이 있어야 펼침, 항목을 바꾸면 선택이 풀림, 고정 높이), `EditorState::insert`·`replace`와 조합 중 글자
  - 성능 측정 안내: `prepare_big_schema.ps1`, `-Expand`, 앱 연결이 2개라는 점
- [ ] **5. 전체 확인**: 공통 제약의 확인 명령, C1~C4
- [ ] **6. 단계 보고서**: `mydocs/working/task_24_stage6.md`. 측정값 표를 넣는다.
- [ ] **7. 커밋**: `Task #24: 6단계 - 측정과 문서`
- [ ] **8. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `mydocs/report/task_24_report.md`. 후속으로 제안할 것을 남은 일에 적는다. 트리 이름 검색, 함수·시퀀스·인덱스 노드, 패널 너비 저장, 트리 연결의 앱 이름 구분, 트리 스크롤 측정 시나리오다.
- [ ] **2. 커밋**: `Task #24: 최종 보고서`
- [ ] **3. G4 게이트에서 멈추고 승인을 요청한다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **4. push와 PR 생성**: PR 템플릿을 따르고 `closes #24`로 끝낸다. 6단계 측정값을 넣는다.
- [ ] **5. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **6. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
