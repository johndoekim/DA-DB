# Task #25 구현계획서: 에디터 자동완성

| 항목 | 값 |
|---|---|
| 이슈 | #25 |
| 브랜치 | `task/25-editor-autocomplete` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_25.md](task_25.md) |
| 작성일 | 2026-12-01 |
| 승인 | 2026-12-01 (G2, "g3 까지 계속 승인해". 실행 방식: 이 세션에서 직접 실행(AI 추천안)). G3는 이 지시에 따라 멈추지 않고 G4에서 멈춘다(작업 절차 1절 예외. 판정을 통과하지 못하거나 범위를 바꿔야 하면 멈춘다) |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).

**목표:** SQL 에디터에서 칠 때 키워드와 스키마 트리의 이름(스키마, 관계, 열)을 DBeaver처럼 제안한다(수행계획서 3절).

**구성**
- 1단계: 키워드 자동완성. 에디터에 메뉴를 달고, core 키워드 목록과 거르기·정렬을 만든다. GPUI Kit에 대한 가정을 먼저 확인한다.
- 2단계: core 맥락 판정(커서 자리, 문장의 관계·별칭, 별칭 만들기). 문자열·주석 안에서는 띄우지 않는다.
- 3단계: 이름 후보. `search_path` 조회, 트리 저장소에서 후보 모으기, 불러오기와 다시 채우기, 연결 따라 바꾸기.
- 4단계: 한글 입력 확인(C10, 연결된 C9)과 실제 앱 확인
- 5단계: 측정과 문서

**수행계획서와 다른 점**
- **키워드 목록과 거르기·정렬을 2단계에서 1단계로 당긴다.** 1단계의 공급자가 키워드를 내려면 둘 다 필요하다.
- **문장 영역은 커서 앞뒤의 `;`로 정한다.** 수행계획서 3.3절은 `statements_to_run`과 같은 영역이라고 했다. 그런데 그 규칙은 커서가 `;` 뒤의 빈자리에 있을 때 바로 앞 문장을 고른다. 그러면 새 문장을 치기 시작할 때 앞 문장의 열이 섞인다. 문자열·주석 안의 `;`는 세지 않는 것은 같다.
- **`search_path`는 트리 연결의 불러오기 하나로 읽는다**(`LoadTarget::SearchPath`). 스키마 목록보다 먼저 요청한다. 트리 연결은 하나씩 처리하므로, 스키마 목록이 왔으면 `search_path`도 끝난 것이다.
- **새로 정한 세부**(AI 판단)
  - 메뉴 행은 500개까지다.
  - 실패한 자리는 자동완성이 다시 요청하지 않는다. 다시 시도는 트리의 실패 행으로 한다.
  - Ctrl+Space로 바로 넣는 것은 이미 불러온 이름으로 후보가 하나일 때뿐이다.
  - 다 친 단어에서 닫기는 자동으로 띄울 때만 한다. Ctrl+Space는 늘 메뉴를 보인다.
  - 넣은 뒤 붙이는 공백은 커서 바로 뒤가 공백·줄바꿈·`)`·`,`·`;`이면 붙이지 않는다.
  - 대소문자 무시는 ASCII만 한다(한글은 대소문자가 없다).
  - 숫자로 시작하는 단어(`LIMIT 200`)에는 띄우지 않는다.
  - 연결되어 이름을 쓸 수 있으면 관계 자리와 `이름.` 뒤에서는 이름만 낸다. 키워드는 그 밖의 자리에서 낸다.
  - 문장에서 같은 별칭을 두 번 쓰면 먼저 나온 것으로 찾는다.
  - 1초가 지나도록 닫혀 있던 메뉴는 기다리기를 버린다. 남은 불러오기는 요청하지 않는다.
  - 따옴표 식별자 안에서는 띄우지 않는다.

**도구:** Rust 1.96(stable, MSVC), gpui-kit 0.10.0(gpui-pre 0.3.12, gpui-component 0.10.0, gpui-base 0.10.0), lsp-types 0.97.0(GPUI Kit이 이미 쓰는 것), tokio 1.54, tokio-postgres 0.7, Docker(`postgres:13`~`18-alpine`), PowerShell 7, git, gh

## 공통 제약

- Rust stable, edition 2024. `gpui-kit = "=0.10.0"`을 올리지 않는다.
- **새 의존성은 `lsp-types`뿐이다.** 워크스페이스에 `lsp-types = "=0.97.0"`을 두고 app만 쓴다. `Cargo.lock`에 새 패키지가 생기면 멈추고 보고한다.
- **core는 순수하다.** 맥락 판정, 키워드, 별칭, 거르기·정렬 규칙은 core에 두고 DB·GPUI 없이 테스트한다. app의 후보 모으기(`completion_items.rs`)도 GPUI 엔티티 없이 테스트하는 순수 함수다. app은 SQL 규칙을 따로 만들지 않는다.
- **UI 스레드에서 DB I/O를 하지 않는다.** 이름은 트리 연결의 불러오기로만 얻는다. 메뉴는 불러오기를 기다리지 않는다.
- **트리 이름을 복제하지 않는다.** 거르기·정렬은 저장소의 이름을 빌려 하고, 글자(`String`)는 메뉴에 남긴 행(최대 500개)만 만든다(CLAUDE.md 8절).
- **고정 이름** (core 것은 모두 `dadb_core`에서 내보낸다)

  | 항목 | 이름 |
  |---|---|
  | 키워드(1단계) | core 새 파일 `src/complete.rs`, `src/complete/keywords.rs`. `pub fn completion_keywords(dialect: SqlDialect) -> &'static [&'static str]`. 대문자, 바이트 순서 정렬 |
  | 거르기·정렬(1단계) | `complete.rs`. `pub enum MatchRank { Prefix, Contains }`, `pub enum CandidateGroup { Name, Keyword }`(둘 다 `Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord`, 앞이 먼저), `pub fn match_rank(label: &str, typed: &str) -> Option<MatchRank>`, `pub fn rank_candidates<T>(items: &mut Vec<T>, typed: &str, label: impl Fn(&T) -> &str, group: impl Fn(&T) -> CandidateGroup, limit: usize)`, `pub fn is_exact_match(label: &str, typed: &str) -> bool` |
  | 맥락(2단계) | `complete.rs`. `pub struct CompletionSite { pub typed: Range<usize>, pub place: Place, pub relations: Vec<RelationRef> }`, `pub enum Place { Nothing, Relation(RelationPlace), Member { path: Vec<Box<str>>, relation: Option<RelationPlace> }, General }`, `pub enum RelationPlace { WithAlias, Plain }`, `pub struct RelationRef { pub schema: Option<Box<str>>, pub name: Box<str>, pub alias: Option<Box<str>> }`, `pub fn completion_site(sql: &str, cursor: usize, dialect: SqlDialect) -> CompletionSite`. 맥락 코드는 `src/complete/site.rs` |
  | 별칭(2단계) | `complete.rs`. `pub fn suggest_alias(relation: &str, taken: &[&str], dialect: SqlDialect) -> String` |
  | 주석 범위(2단계) | `sql_check/lexer.rs`. `pub(crate) struct Lexed { pub tokens: Vec<Token>, pub comments: Vec<Range<usize>> }`, `pub(crate) fn lex(sql: &str, dialect: SqlDialect) -> Lexed`. `tokenize`는 `lex(..).tokens`로 남긴다 |
  | 조회 메서드(3단계) | `Connection::search_path(&mut self) -> Result<Vec<SchemaInfo>, QueryError>`. PG `catalog.rs`에 `SEARCH_PATH_SQL`, `pub(crate) async fn search_path(client: &Client, cancel: &PgCancelHandle) -> Result<Vec<SchemaInfo>, QueryError>` |
  | 트리 저장소(3단계) | `LoadTarget::SearchPath`, `Loaded::SearchPath(Vec<SchemaInfo>)`. `CatalogTree::request_search_path(&mut self) -> Option<(LoadId, LoadTarget)>`, `CatalogTree::search_path(&self) -> &[Box<str>]`(읽기 전이나 실패면 빈 목록) |
  | 후보(1단계에 만들고 3단계에 넓힌다) | app 새 파일 `src/completion_items.rs`(순수). `pub enum Trigger { Typed, Invoked }`, `pub struct Suggestions { pub typed: Range<usize>, pub items: Vec<CompletionItem>, pub missing: Vec<Parent> }`, `pub fn suggest(text: &Rope, cursor: usize, trigger: Trigger, names: Option<&CatalogTree>, dialect: SqlDialect) -> Suggestions`, `pub fn highlight_typed(query: &str, item: &CompletionItem) -> Vec<Range<usize>>`, `pub const MAX_ITEMS: usize = 500;`. 1단계에서는 `names`를 늘 `None`으로 부르고 `missing`은 비어 있다 |
  | 공급자(1단계에 만들고 3단계에 넓힌다) | app 새 파일 `src/completion.rs`. `pub struct SqlCompletion`(`CompletionProvider` 구현, 안의 상태는 `RefCell`). `SqlCompletion::new() -> Self`, `set_catalog(&self, catalog: Option<Entity<CatalogModel>>, cx: &mut App)`, `suggest_now(&self, text: &Rope, cursor: usize, trigger: Trigger, cx: &App) -> Suggestions`, `refill(&self, editor: &Entity<EditorState>, window: &mut Window, cx: &mut App)`. `pub const LATE_OPEN_LIMIT: Duration = Duration::from_secs(1);` |
  | 에디터 동작(1단계) | `sql_editor.rs`. `gpui_kit::actions!(sql_editor, [TriggerCompletion, AcceptCompletion]);`, `pub fn bind_keys(cx: &mut App)`이 키 문맥 `"Input && mode == editor"`에 `ctrl-space`(모든 OS) → `TriggerCompletion`, `tab` → `AcceptCompletion`을 묶는다. `SqlEditor::new`에서 부른다(`ConnectionPanel`과 같다). `pub const MENU_MAX_WIDTH: Pixels = px(480.);` |
  | 에디터 연결(3단계) | `SqlEditor::set_catalog(&mut self, catalog: Entity<CatalogModel>, window: &mut Window, cx: &mut Context<Self>)`, `SqlEditor::clear_catalog(&mut self, cx: &mut Context<Self>)` |

- **화면 문구**(메뉴 오른쪽 설명 글자. 그대로 쓴다)

  | 후보 | 설명 |
  |---|---|
  | 키워드 | `키워드` |
  | 스키마 | `스키마` |
  | 관계 | `relation_kind_text(종류)`(`테이블`, `뷰` 등, #24 `panel_rows.rs`) |
  | 문장의 별칭 | `별칭 · {관계 이름}` |
  | 문장의 관계 이름 | 저장소에서 찾으면 `relation_kind_text(종류)`, 못 찾으면(CTE 등) `관계` |
  | 열 | `{타입} · {관계 이름}`(예: `int8 · orders`) |

  보일 글자는 `display_label(이름, 128)`이다. 키워드는 대문자다.
- **확인 명령**
  - 단계마다 커밋 전에 통과한다: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`(Docker 필요)
  - app을 고친 단계는 `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`도 통과한다.
  - 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령))를 실행한다.
- **커밋**: `Task #25: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 같은 커밋에 넣는다.

## 검토 시 주의할 점

1. **메뉴가 열린 채 한글을 조합하고 Enter를 칠 때**: 한국어 IME는 조합을 확정하면서 Enter도 넘긴다. 그 Enter가 후보를 넣으면 안 되고 줄을 바꿔야 한다. GPUI Kit은 조합 중에 메뉴를 닫지 않는다(소스 확인). → 1단계 `composition_closes_open_menu`, 4단계 C10
2. **큰 스키마에서 키를 칠 때마다**: 관계 1만 개가 모두 걸리는 `FROM t`나 빈 글자의 Ctrl+Space에서 UI가 멈추면 안 된다. → 3단계 `relation_place_is_capped`, `ten_thousand_relations_suggest_time`
3. **이름에 대문자, 공백, `"`, 한글이 있거나 SQL에 따옴표 없이 대문자로 쓴 이름**: 넣을 때는 따옴표를 붙이고, `FROM Users`는 `users`를 가리킨다(PostgreSQL은 따옴표 없는 이름을 소문자로 바꾼다). → 2단계 `names_fold_like_postgres`, 3단계 `quoted_names_are_inserted_quoted`
4. **불러오는 동안 계속 칠 때와 늦은 응답**: 앞 요청의 관심을 거둬야 하고, 글이나 커서가 바뀌었으면 다시 채우지 않는다. 닫혀 있던 메뉴는 1초가 지나면 열지 않는다. → 3단계 `superseded_request_withdraws_interest`, `late_names_refill_open_menu`, `closed_menu_does_not_open_late`
5. **여러 문장 스크립트, 문자열 안의 `.`과 `;`**: 다른 문장의 관계가 섞이거나 `'a.b'` 안에서 메뉴가 뜨면 안 된다. → 2단계 `statement_bounds_follow_semicolons`, `nothing_inside_strings_and_comments`

---

## 1단계: 키워드 자동완성

**파일**
- 생성: core `src/complete.rs`, `src/complete/keywords.rs`, `src/complete/tests.rs`
- 수정: core `src/lib.rs`
- 수정: `Cargo.toml`(워크스페이스 `lsp-types`), app `Cargo.toml`
- 생성: app `src/completion_items.rs`, `src/completion.rs`
- 수정: app `src/main.rs`(`mod`), `src/sql_editor.rs`
- 수정: PG `tests/catalog.rs`(키워드 확인 한 개)
- 생성: `mydocs/working/task_25_stage1.md`

**만드는 것**: 공통 제약의 키워드, 거르기·정렬, 후보(키워드만), 공급자(키워드만), 에디터 동작.

**규칙**
- **`completion_keywords`**
  - PostgreSQL 13~18의 `SELECT upper(word) FROM pg_get_keywords()` 결과(비예약어 포함)의 합집합이다.
  - 버전마다 컨테이너를 한 번씩 띄워 모은다. 목록 맨 위 주석에 모은 버전과 날짜를 적는다(`ident/keywords.rs`와 같은 방식).
- **`match_rank`**
  - `typed`가 비었으면 `Prefix`다.
  - `label`이 `typed`로 시작하면 `Prefix`, 안에 있으면 `Contains`, 없으면 `None`이다. 대소문자는 ASCII만 무시한다.
  - 글자마다 새 글자를 만들지 않는다.
- **`rank_candidates`**
  - `match_rank`가 `None`인 항목은 뺀다.
  - 정렬 순서는 (`MatchRank`, `CandidateGroup`, `label`의 ASCII 소문자 바이트 순서)다. 같으면 원래 순서를 지킨다(안정 정렬).
  - 앞에서 `limit`개만 남긴다.
- **`is_exact_match`**: ASCII 대소문자를 무시하고 같으면 `true`다.
- **`suggest`(1단계 범위)**
  - 친 글자(`typed`)는 커서 바로 앞의 단어 글자다. 단어 글자는 lexer와 같다: ASCII 영숫자, `_`, `$`, 0x80 이상 바이트.
  - 친 글자가 숫자로 시작하면 후보가 없다.
  - 키워드를 `rank_candidates`(그룹 `Keyword`, `MAX_ITEMS`)로 거른다.
  - `Trigger::Typed`이고 남은 후보 가운데 `is_exact_match`가 하나라도 있으면 후보를 비운다(메뉴가 닫힌다).
  - **`CompletionItem`**
    - `label`: 보일 글자
    - `detail`: 설명 글자
    - `text_edit`: `CompletionTextEdit::Edit`. 범위는 `typed`이고, 글 위치는 `RopeExt::offset_to_position`으로 바꾼다.
    - `new_text`: 넣을 글자. 키워드는 대문자 뒤에 공백 규칙(맨 위 "새로 정한 세부")을 따른다.
  - GPUI Kit 메뉴는 받은 목록을 거르지 않고 그대로 보인다. 그래서 거르기는 여기서만 한다.
- **`highlight_typed`**: `query`에서 마지막 `.`이나 공백 뒤의 글자로 `highlight_contains`를 부른다. GPUI Kit이 넘기는 `query`에는 `o.i`처럼 점 앞이 들어간다.
- **`SqlCompletion`(1단계 범위)**
  - `is_completion_trigger`: 넣은 글자가 한 글자이고, 그 글자가 ASCII 영숫자나 `_`, `.`이면 `true`다. 한글이나 붙여 넣은 글은 `false`다.
  - `completions`: `suggest(text, offset, Typed 또는 Invoked, None, Postgres)`의 `items`를 `Task::ready`로 돌려준다. `trigger_kind`가 `INVOKED`면 `Invoked`, 아니면 `Typed`다.
- **`SqlEditor`**
  - 만들 때 공급자를 단다(`state.lsp_mut().completion_provider`). 일치 칠하기는 `highlight_typed`, 메뉴 너비는 `MENU_MAX_WIDTH`(`lsp_mut().completion_menu.max_width`)다.
  - 그리는 요소를 `div().key_context("SqlEditor")`로 감싼다. 거기에 `TriggerCompletion`과 `AcceptCompletion`의 `on_action`을 단다.
  - **`AcceptCompletion`(Tab)**: `state.route_overlay_action(Box::new(Enter { secondary: false, shift: false }), ..)`가 `true`면 끝이다. `false`면(메뉴가 닫힘) `cx.propagate()`로 넘긴다. GPUI는 처리하지 않은 키를 다음 바인딩(GPUI Kit의 `tab` → `IndentInline`)으로 보낸다(`gpui-pre` `window.rs`의 `dispatch_key_event`).
  - **`TriggerCompletion`(Ctrl+Space)**
    - 한글 조합 중이면(`marked_text_range`) 아무것도 하지 않는다.
    - `suggest_now(.., Invoked, ..)`의 후보가 하나이고 `missing`이 비었으면 `state.insert_completion(&후보, typed, ..)`로 바로 넣는다.
    - 아니면 `state.show_completions(window, cx)`를 부른다.
  - **한글 조합이 시작되면 닫는다**: `cx.observe_in(&state, window, ..)`에서 메뉴가 열려 있고(`completion_menu_state().open`) `marked_text_range`가 있으면 `dismiss_completion_overlay`를 부른다.
  - **Ctrl+Enter**: 지금의 `PressEnter { secondary: true }` 처리에서 `RunRequested`를 내기 전에 `dismiss_completion_overlay`를 부른다. GPUI Kit 메뉴는 Ctrl+Enter를 받지 않고 넘긴다(소스 확인).

- [ ] **1. GPUI Kit 가정 확인(먼저)**: 아래 `sql_editor.rs` 테스트 가운데 가정을 확인하는 것부터 키워드 몇 개짜리 임시 공급자로 돌린다.
  - 확인할 테스트: `tab_accepts_only_when_menu_open`, `space_closes_menu`, `ctrl_enter_with_menu_open_runs_and_closes`, `composition_closes_open_menu`, `refilled_menu_accepts_new_item`
  - 하나라도 안 되면 다음 일로 가지 않고 보고한다. 동작이 수행계획서 3.2절과 달라지므로 작업지시자가 정한다(수행계획서 5절 1번).
- [ ] **2. 실패하는 테스트 작성**
  - `complete/tests.rs`
    - `keyword_list_is_sorted_uppercase`: 이웃한 두 단어가 앞 < 뒤이고, 모든 단어가 ASCII 대문자와 `_`다. `SELECT`, `FROM`, `ABORT`(비예약어)가 있다.
    - `match_rank_prefers_prefix`
      - `("SELECT", "sel")` → `Prefix`
      - `("CASE", "se")` → `Contains`
      - `("FROM", "x")` → `None`
      - `("FROM", "")` → `Prefix`
      - `("주문", "주")` → `Prefix`
    - `ranking_orders_prefix_group_then_name`
      - 입력: `[("CASE", Keyword), ("select", Keyword), ("session_id", Name), ("base", Name), ("SET", Keyword)]`, `typed` `"se"`
      - 결과: `["session_id", "select", "SET", "base", "CASE"]`
    - `ranking_keeps_order_of_equal_labels`: 같은 `label` 둘(`id`, 설명만 다름)은 넣은 순서대로다.
    - `ranking_truncates_to_limit`: 1000개, `limit` 500 → 500개
    - `exact_match_ignores_ascii_case`: `("FROM", "from")` → `true`, `("FROM", "fro")` → `false`
  - `completion_items.rs`
    - `keywords_replace_typed_word_in_upper_case`: `"sel"`, 커서 3, `Typed` → 첫 후보 `label` `SELECT`, `detail` `키워드`, `text_edit` 범위 (0,0)–(0,3), `new_text` `"SELECT "`
    - `exact_word_gives_no_items_when_typed`: `"from"`, 커서 4 → `Typed`면 빈 목록이다. `Invoked`면 `FROM`이 있다.
    - `no_space_before_whitespace_or_closer`: `"sel x"`, 커서 3 → `new_text` `"SELECT"`. `"count(i)"`, 커서 7 → `new_text`에 공백이 없다.
    - `number_gives_no_items`: `"LIMIT 20"`, 커서 8 → 빈 목록
    - `positions_count_characters`: `"한글 sel"`, 커서 끝 → 범위 (0,3)–(0,6)
    - `highlight_uses_word_after_dot`: `highlight_typed("o.i", label "id")` → `[0..1]`
  - `sql_editor.rs`(헤드리스. 에디터에 포커스를 주고 글자마다 `commit`한 뒤 `run_until_parked`. 메뉴는 `completion_menu_state()`로 읽는다)
    - `typing_letters_opens_filtered_menu`: `s` → 메뉴가 열린다. `sel` → 첫 행 `SELECT`이고 모든 행에 `sel`이 든다(대소문자 무시).
    - `enter_accepts_candidate`: `sel` + `enter` → 글 `"SELECT "`, 메뉴 닫힘
    - `tab_accepts_only_when_menu_open`: `sel` + `tab` → `"SELECT "`. 빈 에디터에서 `tab` → 글이 공백만이고 비어 있지 않다(들여쓰기).
    - `space_closes_menu`: `sel` + `" "` → 메뉴 닫힘, 글 `"sel "`
    - `exact_word_closes_menu_and_enter_breaks_line`: `from` → 메뉴 닫힘. `enter` → `"from\n"`
    - `escape_closes_menu_only`: `sel` + `escape` → 메뉴 닫힘, 글 `"sel"`
    - `ctrl_enter_with_menu_open_runs_and_closes`: `sel` + `ctrl-enter` → `RunRequested` 1번, 메뉴 닫힘, 글 `"sel"`
    - `ctrl_space_opens_menu_without_typing`: `"SELECT * "`, 커서 끝, `ctrl-space` → 메뉴가 열리고 `FROM`이 있다.
    - `ctrl_space_inserts_single_candidate`: `"selec"`, `ctrl-space` → 글 `"SELECT "`, 메뉴 닫힘
    - `hangul_does_not_open_menu`: `compose`로 `ㅎ`, `하`, `한` 뒤 `commit("한")` → 메뉴 닫힘
    - `composition_closes_open_menu`: `sel`(메뉴 열림) → `compose("ㅎ")` → 메뉴 닫힘. `commit("한")` + `enter` → `"sel한\n"`
    - `refilled_menu_accepts_new_item`: `sel`(메뉴 열림) 뒤 `present_completion_items`로 `text_edit`가 (0,0)–(0,3) `"SELECTED "`인 후보 하나를 넣는다. `enter` → `"SELECTED "`
    - 지금의 테스트(삽입, 한글 조합)는 그대로 통과해야 한다.
  - PG `tests/catalog.rs`: `completion_keywords_cover_server`. 서버 `pg_get_keywords()`의 모든 단어(대문자)가 `completion_keywords(Postgres)`에 있다.
- [ ] **3. 테스트 실패 확인**: `cargo test -p dadb-core -p dadb-app`. 새 이름이 없어 컴파일 에러로 실패한다.
- [ ] **4. 구현**: 위 규칙대로 한다. 공개 항목에 문서 주석을 단다(core `#![warn(missing_docs)]`).
- [ ] **5. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **6. 실제 앱 확인**(release): `sel`, `fr`, Tab, Esc, Ctrl+Space, Ctrl+Enter를 해 본다. 메뉴 너비와 일치 칠하기를 캡처로 남긴다(저장소에 넣지 않는다).
- [ ] **7. 전체 확인**: 공통 제약의 확인 명령
- [ ] **8. 단계 보고서**: `mydocs/working/task_25_stage1.md`. 1번 가정 확인 결과, 모은 키워드 수, `Cargo.lock` 변화(새 패키지 없음)를 적는다.
- [ ] **9. 커밋**: `Task #25: 1단계 - 키워드 자동완성`
- [ ] **10. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 2단계: core 맥락 판정

**파일**
- 생성: core `src/complete/site.rs`
- 수정: core `src/complete.rs`, `src/complete/tests.rs`, `src/sql_check/lexer.rs`, `src/sql_check/mod.rs`(`tokenize` 쓰는 곳은 그대로), `src/lib.rs`
- 수정: app `src/completion_items.rs`(`Place::Nothing`이면 후보 없음. 그 밖은 아직 키워드)
- 생성: `mydocs/working/task_25_stage2.md`

**받는 것**: 1단계의 `completion_keywords`, `QUOTED_KEYWORDS`(별칭과 예약어 판정). **만드는 것**: 공통 제약의 맥락, 별칭, 주석 범위.

**규칙**(`completion_site`)
- **문장**
  - 커서 앞의 마지막 `;` 토큰 뒤부터, 커서 뒤의 첫 `;` 토큰 앞까지의 토큰만 본다.
  - 커서가 글자 경계가 아니거나 `sql` 밖이면 `Place::Nothing`이다.
- **`Nothing`**
  - 커서가 주석 범위 안이면 `Nothing`이다. 줄 주석이 커서에서 끝나는 경우(줄 끝)도 안이다.
  - 커서가 문자열(달러 따옴표 포함)이나 따옴표 식별자 토큰의 안이면 `Nothing`이다. 닫히지 않은 토큰은 끝(글 끝)도 안이다.
  - 친 글자가 숫자로 시작해도 `Nothing`이다.
- **`typed`**: 커서 바로 앞의 단어 글자 범위다(1단계와 같다). 빈 범위일 수 있다.
- **이름 바꾸기**: 따옴표 없는 단어는 ASCII 소문자로, 따옴표 식별자는 따옴표를 벗기고 `""`를 `"`로 바꾼다. PostgreSQL이 이름을 읽는 방식이다.
- **자리 판정**: `typed` 앞의 토큰을 본다.
  - `.` 앞에 이름이 1~2개 이어지면(`a.`, `a.b.`) `Member { path }`다. 그 이름들 앞이 관계 자리면 `relation`에 그 종류를 둔다.
  - 앞 토큰이 `FROM`, `JOIN`이면 `Relation(WithAlias)`이다.
  - 앞 토큰이 `UPDATE`, `INTO`, `TABLE`, `ONLY`(앞에 관계 자리 키워드가 있을 때)면 `Relation(Plain)`이다.
  - 앞 토큰이 `,`이고, 같은 괄호 깊이에서 그 앞의 가장 가까운 절 키워드가 `FROM`이면 `Relation(WithAlias)`다.
    - 절 키워드: `SELECT FROM WHERE GROUP HAVING ORDER LIMIT OFFSET JOIN ON USING SET VALUES RETURNING UNION INTERSECT EXCEPT WINDOW INTO UPDATE`
  - 그 밖은 `General`이다.
- **문장의 관계(`relations`)**
  - 관계 자리 뒤의 `[스키마 .] 이름 [AS] [별칭]`을 나온 순서대로 모은다.
  - 괄호 깊이와 상관없이 모은다.
  - 관계 자리 바로 뒤가 `(`이면(서브쿼리, 함수) 관계가 아니다. `ONLY`, `LATERAL`은 건너뛴다.
  - 별칭은 이름 토큰이다. 단, `QUOTED_KEYWORDS`의 단어, `set`, `values`는 별칭이 아니다.
  - `typed`와 겹치는 토큰은 모으지 않는다. 치는 중인 단어가 관계로 잡히지 않게 하려는 것이다.
- **`suggest_alias`**
  - 관계 이름을 `_`로 나눈 낱말마다 첫 글자를 소문자로 잇는다. 영문이 아닌 글자는 그대로 쓴다. 결과가 비면 `t`다.
  - 결과가 `taken`(대소문자 무시)이나 `QUOTED_KEYWORDS`에 있으면 `2`부터 번호를 붙여 처음 비는 것을 쓴다.
  - `taken`에는 부르는 쪽이 문장의 별칭과 관계 이름을 넣는다.

- [ ] **1. 실패하는 테스트 작성**(`complete/tests.rs`. `|`는 커서 자리다)
  - `nothing_inside_strings_and_comments`
    - 다음은 모두 `Nothing`이다: `SELECT 'a.b|`, `SELECT 'x' -- c|`, `SELECT /* a.| */ 1`, `DO $$ BEGIN x.|`, `SELECT "My T|`, `LIMIT 20|`
    - `SELECT 'x' |`는 `General`이다.
  - `relation_places`
    - `WithAlias`: `SELECT * FROM o|`, `SELECT * FROM a JOIN b|`, `SELECT * FROM a LEFT JOIN b|`, `SELECT * FROM a, b|`
    - `Plain`: `UPDATE o|`, `INSERT INTO o|`, `TRUNCATE TABLE o|`
    - `General`: `SELECT a, b|`, `SELECT * FROM a WHERE x = 1 AND y|`, `SELECT * FROM orders o|`(관계 뒤)
  - `member_paths`
    - `SELECT o.|` → `Member { ["o"], None }`, `typed` 빈 범위
    - `SELECT o.na|` → `typed`가 `na`
    - `SELECT * FROM sales.|` → `Member { ["sales"], Some(WithAlias) }`
    - `SELECT s.o.|` → `["s", "o"]`
    - `SELECT "My T".|` → `["My T"]`
    - `SELECT Orders.|` → `["orders"]`
  - `names_fold_like_postgres`: `SELECT * FROM Public."Order Items" AS OI|`에서 커서가 `OI` 뒤가 아닌 문장 끝일 때, `relations`가 `[public."Order Items" oi]`다.
  - `relations_are_collected_at_any_depth`
    - SQL: `SELECT * FROM public.orders o JOIN users AS u ON o.uid = u.id, items WHERE x IN (SELECT 1 FROM audit.log) AND |`
    - 결과: `[public.orders o, users u, items -, audit.log -]`
  - `subqueries_and_keywords_are_not_relations`
    - `SELECT * FROM (SELECT 1) s, ONLY t|` → `relations` `[]`(`t`는 치는 중)
    - `SELECT * FROM ONLY t WHERE |` → `[t -]`
    - `UPDATE t SET |` → `[t -]`(별칭 `set` 아님)
  - `statement_bounds_follow_semicolons`
    - `SELECT * FROM a;\nSELECT | FROM b` → `[b -]`
    - `SELECT * FROM a; |` → `[]`
    - `SELECT ';' FROM a WHERE |` → `[a -]`(문자열 안의 `;`)
  - `typed_word_is_not_a_relation`: `SELECT * FROM ord|` → `relations` `[]`
  - `alias_rules`
    - `order_items` → `oi`
    - `users` → `u`, `Users` → `u`
    - `users`에 `taken` `["U"]` → `u2`
    - `orders`에 `taken` `["o", "o2"]` → `o3`
    - `orders_new` → `on`이 예약어라 `on2`
    - `_x` → `x`, `___` → `t`
    - `한글_표` → `한표`
  - `lexer.rs`: `lex_reports_comment_spans`. `SELECT 1 -- a\n/* b /* c */ */ 2` → 주석 범위 둘. 토큰은 지금 `tokenize`와 같다.
  - `completion_items.rs`: `no_items_inside_string`. `"SELECT 'sel"`, 커서 끝, `Invoked` → 빈 목록
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core`. 새 이름이 없어 컴파일 에러로 실패한다.
- [ ] **3. 구현**: 위 규칙대로 한다. `sql_check` 테스트는 그대로 통과해야 한다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 전체 확인**: 공통 제약의 확인 명령
- [ ] **6. 단계 보고서**: `mydocs/working/task_25_stage2.md`. 근사라서 덜 맞는 경우(수행계획서 5절 5번)를 찾은 대로 적는다.
- [ ] **7. 커밋**: `Task #25: 2단계 - core 맥락 판정`
- [ ] **8. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 3단계: 이름 후보

**파일**
- 수정: core `src/driver.rs`(`search_path`, 문서 주석)
- 수정: PG `src/catalog.rs`, `src/connection.rs`, `tests/catalog.rs`
- 수정: app `src/fake_driver.rs`, `src/catalog_session.rs`, `src/catalog_tree.rs`, `src/catalog_model.rs`, `src/completion_items.rs`, `src/completion.rs`, `src/sql_editor.rs`, `src/main_view.rs`
- 수정: `mydocs/tech/architecture.md`(Driver trait 코드 블록에 `search_path`)
- 생성: `mydocs/working/task_25_stage3.md`

**받는 것**: 2단계의 `completion_site`, `suggest_alias`. #24의 `CatalogTree`(`request`, `withdraw`, `children`, `node`, `state`, `find_schema`), `CatalogModel`, `relation_kind_text`. **만드는 것**: 공통 제약의 조회 메서드, 트리 저장소 확장, 후보와 공급자의 이름 부분, 에디터 연결.

**조회**
- `SEARCH_PATH_SQL`: `SELECT s::text FROM unnest(pg_catalog.current_schemas(false)) WITH ORDINALITY AS t(s, n) ORDER BY n`
  - 서버가 실제로 찾는 순서다. `$user`가 풀려 있고, 없는 스키마와 암묵적 `pg_catalog`는 빠진다.
  - 에러는 다른 카탈로그 조회와 같이 `query_error(err, cancel.was_requested())`로 바꾼다.
- **fake**: `FakeCatalog.search_path: Vec<SchemaInfo>`이고 기본값은 `[public]`이다. 부르면 `catalog_calls`에 `search_path`를 남긴다.

**트리 저장소와 모델**
- `catalog_session.rs` `fetch`: `LoadTarget::SearchPath`면 `connection.search_path()`를 부르고, 결과를 `Loaded::SearchPath`로 보낸다.
- `CatalogTree`
  - `request_search_path`: 읽는 중이 아니면 번호를 받아 조회를 돌려준다. 번호는 노드 불러오기와 같은 줄에서 받는다.
  - `apply`는 그 번호의 응답을 노드 대신 `search_path`에 넣는다.
  - 실패하면 전에 읽은 값을 그대로 둔다. `ConnectionLost`면 `lose`도 부른다.
- `CatalogModel`
  - `new`는 `request_search_path`를 `request(Parent::Root)`보다 먼저 보낸다.
  - `refresh(Parent::Root, ..)`는 `search_path`도 다시 읽는다.

**후보 모으기**
- 공급자는 모델 상태가 `Open`이나 `Connecting`일 때만 `names`를 넘긴다. `Unavailable`·`Lost`이거나 연결이 없으면 `None`이다.
- `names`가 `None`이면 `Nothing`이 아닌 모든 자리에서 키워드만 낸다. 수행계획서 3.2절의 "키워드만"이다.
- `names`가 있으면 `Relation`·`Member`에서는 이름만 내고, `General`에서는 키워드와 이름을 함께 낸다.
- **관계 찾기**: 문장의 관계와 `Member` 경로의 이름을 저장소 노드로 찾는다. 따옴표가 없던 이름은 이미 소문자다.
  - **스키마가 없으면** `search_path` 순서로 스키마마다 찾는다.
    - 그 스키마의 관계를 아직 불러오지 않았으면(`NotLoaded`, `Stale`, `Loading`) 그 스키마를 `missing`에 넣고, 이 관계는 더 찾지 않는다. 뒤 스키마에서 찾으면 틀린 관계일 수 있어서다.
    - 처음 찾은 것을 쓴다.
  - **스키마가 있으면** 그 스키마에서만 찾는다.
  - **관계를 찾았는데** 열을 아직 불러오지 않았으면 그 관계를 `missing`에 넣는다.
  - **루트가 아직 `Loaded`가 아니면** `Parent::Root`를 `missing`에 넣는다. 루트가 왔으면 `search_path`도 끝났다.
  - `Failed`인 자리는 없는 것으로 보고 `missing`에 넣지 않는다. `Refreshing`은 불러온 것으로 본다.
- **`Relation(place)`**
  - 스키마 이름을 낸다. 넣을 글자는 `{따옴표(이름)}.`이다.
  - `search_path` 스키마의 관계를 낸다. 앞 스키마의 같은 이름이 가리는 관계는 빼고, 넣을 글자는 `{따옴표(이름)}`이다.
  - `WithAlias`면 이름 뒤에 ` {suggest_alias(이름, 문장의 별칭과 관계 이름)}`를 붙인다.
- **`Member { path, relation }`**
  - `relation`이 있으면 `path[0]`을 스키마로 보고 그 스키마의 관계를 낸다. 별칭 규칙은 `Relation`과 같다.
  - `relation`이 없으면 다음 순서로 찾고, 처음 맞는 것을 쓴다.
    1. `path`가 하나이고 문장의 별칭과 같은 이름이다.
    2. `path`가 하나이고 문장의 관계 이름과 같은 이름이다.
    3. `path`가 하나이고 스키마 이름이다. 그 스키마의 관계를 별칭 없이 낸다.
    4. `path`가 둘이다(`스키마.관계`).
  - 1·2·4번이면 그 관계의 열을 이름만 넣는다.
- **`General`**
  - 키워드를 낸다.
  - 문장 관계의 열을 낸다. 같은 이름의 열이 둘 이상의 관계에 있으면 그 열은 `{별칭}.{열}`로 넣는다. 별칭이 없으면 `{따옴표(관계 이름)}.{열}`이다.
  - 문장의 별칭과 관계 이름을 낸다.
- **넣을 글자**: 이름은 `quote_identifier`를 거친다. 끝의 공백 규칙은 1단계와 같다. 스키마는 공백 대신 `.`이다.
- **순서**: 이름은 `CandidateGroup::Name`, 키워드는 `Keyword`로 `rank_candidates`에 넣는다. `CompletionItem`은 남은 행만 만든다.

**공급자와 에디터**
- **`completions`**
  - 앞 요청이 기다리던 자리의 관심을 모두 거둔다(`CatalogModel::withdraw`).
  - `suggest`의 `missing` 가운데 `Loaded`·`Refreshing`·`Failed`가 아닌 자리마다 `CatalogModel::request`를 부른다. 불러오는 중이면 관심만 는다.
  - 기다리는 것이 있으면 `Pending`(글 `Rope`, 커서, 기다리는 자리, 시작 시각, `Trigger`)을 둔다.
  - 지금 후보는 바로 돌려준다.
- **`refill`**(`SqlEditor`가 `cx.observe_in(&catalog, window, ..)`에서 부른다)
  - `Pending`이 없으면 아무것도 하지 않는다.
  - 에디터의 글이나 커서가 `Pending`과 다르면 관심을 거두고 `Pending`을 버린다.
  - 기다리는 자리가 모두 아직 불러오는 중이면 기다린다.
  - 하나라도 끝났으면 다음을 한다.
    1. 끝난 자리의 관심을 거둔다.
    2. `suggest`를 다시 부른다. 새로 생긴 `missing`은 요청해 기다리는 자리에 더한다.
    3. 에디터에 포커스가 있고 조합 중이 아니면 `present_completion_items`로 보인다. 시작 자리와 `query`는 `completion_menu_state()`의 지금 값을 넘기고, 없으면 `typed` 시작과 친 글자를 넘긴다.
       - 메뉴가 열려 있으면 늘 보인다.
       - 닫혀 있으면 시작한 지 `LATE_OPEN_LIMIT` 안일 때만 보인다.
       - 닫혀 있고 `LATE_OPEN_LIMIT`가 지났으면 보이지 않는다. 관심을 모두 거두고 `Pending`을 버린다.
    4. 기다리는 자리가 없으면 `Pending`을 버린다.
- **`set_catalog`**: 옛 모델에 남은 관심을 거두고 `Pending`을 버린 뒤 모델을 바꾼다.
- **`SqlEditor`**
  - `set_catalog`는 공급자에 모델을 넘기고 모델을 `observe_in`한다.
  - `clear_catalog`는 공급자의 모델을 `None`으로 하고 구독을 버린다.
- **MainView**
  - `on_connected`에서 모델을 만든 뒤 `editor.set_catalog(모델)`을 부른다.
  - `disconnect`에서 `editor.clear_catalog()`를 부른다.

- [ ] **1. 실패하는 테스트 작성**
  - PG `tests/catalog.rs`
    - `search_path_defaults_to_public`: 새 연결의 `search_path()` → `[public]`
    - `search_path_follows_set_and_skips_missing`: 같은 연결에서 `SET search_path = app, nope, public`(스키마 `app`은 만들어 둔다) → `[app, public]`
  - `fake_driver.rs`: `fake_search_path_returns_fixture`. 결과가 `[public]`이고 `catalog_calls`에 `search_path`가 있다.
  - `catalog_session.rs`: `loads_search_path`. `load(1, SearchPath)` → `Loaded::SearchPath([public])`
  - `catalog_tree.rs`
    - `search_path_is_applied`: 응답 `[app, public]` → `search_path()`가 `[app, public]`
    - `failed_search_path_keeps_previous`: 읽은 뒤 다시 읽다가 서버 에러가 나면 값이 그대로다.
    - `late_search_path_is_ignored`: 앞 번호의 늦은 응답은 버린다.
  - `completion_items.rs`(저장소를 테스트 응답으로 채워 만든다. 기본 카탈로그는 fake와 같다. `public.orders` 열 `id int8`, `user_id int8`, `total numeric`을 더한다)
    - `columns_of_statement_relations`: `SELECT e| FROM users` → `email`(`text · users`)이 있다. 커서 뒤가 공백이라 넣을 글자는 `"email"`이다.
    - `ambiguous_column_is_qualified`: `SELECT i| FROM orders o JOIN users u ON true` → `id` 행이 둘이다. 설명은 `int8 · orders`, `int8 · users`이고 넣을 글자는 `"o.id"`, `"u.id"`다.
    - `member_after_alias_gives_columns`: `SELECT u.| FROM users u` → 후보가 `email`, `id`, `note`(같은 그룹이라 이름순)뿐이다. 키워드는 없다.
    - `relation_place_offers_search_path_relations_with_alias`: `SELECT * FROM o|` → `orders`(`테이블`), 넣을 글자 `"orders o "`. `UPDATE o|` → `"orders "`. 키워드는 없다.
    - `alias_avoids_taken_names`: `SELECT * FROM orders o JOIN o|` → `orders`의 넣을 글자 `"orders o2 "`
    - `schema_names_end_with_dot`: `SELECT * FROM au|` → `audit`(`스키마`), 넣을 글자 `"audit."`
    - `schema_member_offers_its_relations`: `SELECT * FROM audit.|` → `log`, 넣을 글자 `"log l "`
    - `search_path_order_and_shadowing`: `search_path` `[app, public]`, 두 스키마 모두 `orders`가 있다. `FROM ord|` → `orders`는 한 행(`app`의 것)이다. `SELECT x| FROM orders`의 열은 `app.orders`의 열이다.
    - `missing_names_are_reported`: `SELECT | FROM users`, `public` 관계 미적재 → `missing` `[public]`. `public`을 적재하면 → `missing` `[users]`
    - `failed_parent_is_not_requested`: `users` 열 `Failed` → `missing`이 비고 열 후보가 없다.
    - `quoted_names_are_inserted_quoted`: 스키마 `Mixed`, 그 안의 관계 `My Table`, 그 열 `한글`, `search_path` `[public]`
      - `SELECT * FROM Mi|` → `"\"Mixed\"."`
      - `SELECT * FROM "Mixed".|` → `"\"My Table\" m "`(별칭은 `_`로만 나눈다)
      - `SELECT | FROM "Mixed"."My Table"`에서 `Invoked` → `한글`의 넣을 글자 `"\"한글\""`(커서 뒤가 공백)
    - `relation_place_is_capped`: 관계 1만 개 스키마에서 `FROM t|` → `items`가 `MAX_ITEMS`개
    - `ten_thousand_relations_suggest_time`(`#[ignore]`, 측정용): 관계 1만 개(`t00001`~`t10000`), `t00001`의 열 20개. `SELECT * FROM t|`와 `SELECT c| FROM t00001`을 각각 20회 재고 중앙값·최대를 출력한다. 명령: `cargo test -p dadb-app --release -- --ignored ten_thousand_relations_suggest_time --nocapture`
  - `main_view.rs`(헤드리스, fake. 연결한 뒤 에디터에 포커스를 주고 `simulate_input`으로 친다)
    - `completion_offers_columns_after_connect`: `SELECT  FROM users`의 7에서 `e` → 메뉴에 `email`이 있다.
    - `late_names_refill_open_menu`: `catalog_delay` 300 ms, `SELECT  FROM users`의 7에서 `n` → 처음 메뉴는 키워드뿐이다(`NOT` 등). 불러온 뒤 `note`가 더해진다. `catalog_calls`에 `columns:public.users`가 한 번이다.
    - `closed_menu_does_not_open_late`: `catalog_delay` 1500 ms, `SELECT u. FROM users u`의 `u.` 뒤에 커서를 두고 `ctrl-space` → 메뉴가 열리지 않는다. `relations:public`이 온 뒤에도 닫혀 있고, 기다리기를 버려 `columns:public.users`를 부르지 않는다.
    - `member_menu_opens_when_names_arrive_in_time`: `catalog_delay` 100 ms, `SELECT u FROM users u`의 8(첫 `u` 뒤)에서 `.` → 처음에는 메뉴가 닫혀 있다. 관계와 열을 불러온 뒤(합쳐 1초 안) 메뉴에 `email`, `id`, `note`가 있다.
    - `superseded_request_withdraws_interest`: `catalog_delay` `Duration::MAX`, `SELECT  FROM users;\n`의 7에서 `e`(`relations:public` 시작), 그 뒤 커서를 글 끝(빈 문장)으로 옮겨 `x` → `catalog_cancels` == 1이고 `relations:public`은 한 번뿐이다.
    - `keywords_only_when_catalog_unavailable`: `refuse_catalog`, `SELECT * FROM u` → 메뉴에 `users`가 없고 키워드(`UNION` 등)만 있다.
    - `disconnect_falls_back_to_keywords`: 연결을 지운 뒤 `SELECT * FROM u` → 키워드만
    - `reconnect_switches_catalog`: 다시 연결하면 새 모델의 이름이 나온다. 옛 모델의 늦은 응답(`catalog_delay` 200 ms 동안 다시 연결)이 메뉴를 바꾸지 않는다.
    - `tree_view_keeps_load_after_completion_withdraws`: `catalog_delay` 300 ms. 트리에서 `public`을 펼친다(불러오는 중). 위 글에서 `e`를 쳐 자동완성이 같은 자리를 요청하고, 글 끝에서 `x`를 쳐 거둔다. 트리의 불러오기는 이어져 `catalog_cancels` == 0이고 관계 행이 보인다.
    - 지금 테스트 가운데 `catalog_calls` 전체를 비교하는 것이 있으면 맨 앞에 `search_path`를 더한다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app -p dadb-driver-postgres`. 새 이름이 없어 컴파일 에러로 실패한다.
- [ ] **3. 구현**: 위대로 한다. core `trait_objects_are_send`는 그대로 통과해야 한다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 시간 확인**: `ten_thousand_relations_suggest_time`을 돌린다. 중앙값이 16 ms를 넘으면 멈추고 보고한다(수행계획서 5절 4번: 백그라운드 실행기로 옮길지 정한다).
- [ ] **6. 문서**: 아키텍처 Driver trait 코드 블록에 `search_path`를 더하고, 아래 목록에 한 줄 더한다. "트리 연결에서만 부른다. 서버가 이름을 찾는 순서이고, 에디터 연결의 `SET search_path`는 보이지 않는다(#25)."
- [ ] **7. 전체 확인**: 공통 제약의 확인 명령, C1~C4
- [ ] **8. 단계 보고서**: `mydocs/working/task_25_stage3.md`. 5번 시간을 적는다.
- [ ] **9. 커밋**: `Task #25: 3단계 - 이름 후보`
- [ ] **10. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 4단계: 한글 입력 확인

**파일**
- 수정: `scripts/check_ime.ps1`
- 생성: `mydocs/working/task_25_stage4.md`

**받는 것**: 1~3단계의 에디터. **만드는 것**: C10과 연결된 C9.

**스크립트**
- **인자**: `-Connect`(사용자@호스트:포트/DB), `-Password`, `-Container`, `-Tls`(`disable` 기본)를 더한다. `check_cancel.ps1`과 같은 이름과 검증이다.
- **`-Connect`를 주면**
  - 앱을 측정 모드 연결(`DADB_PROBE_CONNECT`, `DADB_PROBE_PASSWORD`, `DADB_PROBE_TLS`)로 띄운다.
  - 케이스를 돌리기 전에 연결될 때까지 기다린다. 패널의 `측정 연결` 행이 보이고 트리의 스키마 행이 보이면 연결된 것이다(최대 20초).
  - 비밀번호는 앱의 환경변수에만 넣고 출력하지 않는다.
- **C9**
  - 연결하지 않으면 지금 그대로다.
  - 연결하면 영문으로 `SELECT 1 AS `를 친다. 한글로 바꿔 `gksrmf`을 조합하는 중에 Ctrl+Enter를 누른다.
  - 기대값: 에디터 값이 `SELECT 1 AS 한글`이다. 컨테이너의 psql로 읽은 값도 같아야 한다. 읽는 쿼리는 `SELECT query FROM pg_stat_activity WHERE application_name = 'DA-DB' AND query LIKE 'SELECT 1 AS %'`다(2초 안).
- **C10(새 케이스, 에디터만)**
  - 영문으로 `sel`을 친 뒤 캡처한다(`$target-C10-menu`. 메뉴가 보여야 한다).
  - 한/영 키로 바꿔 `gksrmf`을 치고 Enter를 누른다.
  - 기대값: `sel한글` 뒤 줄바꿈이다.
- 머리말 주석의 케이스 목록과 예시에 C10과 연결 인자를 더한다.

- [ ] **1. 스크립트 고치기**: 위대로 한다.
- [ ] **2. 연결하지 않고 전체 실행**: `pwsh scripts/check_ime.ps1`. C1~C10 모두 통과해야 한다. C7은 영문 `SELECT`, `FROM`에서 메뉴가 뜨는 길을 지난다. C1·C8·C10 캡처를 본다.
- [ ] **3. 연결하고 전체 실행**: 로컬 컨테이너에 `-Connect … -Password … -Container …`로 실행한다. C9 연결 판정을 포함해 모두 통과해야 한다.
  - 실패하면 다음 일로 가지 않고 원인을 찾아 보고한다. 에디터를 고쳐야 하면 고치고 다시 돌린다.
- [ ] **4. 실제 앱 확인**(release, 로컬 컨테이너, `prepare_big_schema.ps1` 기본값)
  - 수행계획서 3.2절 표의 동작을 하나씩 해 본다.
  - `big.` 뒤의 관계 1만 개, 별칭이 붙은 `FROM`, `JOIN`, 같은 이름의 열, Ctrl+Space 하나 바로 넣기, 메뉴가 열린 채 Ctrl+Enter를 확인한다.
  - 트리 연결이 바쁠 때(`big`을 펼치는 중) 이름이 늦게 채워지는 것을 본다.
  - 트리 연결이 끊긴 뒤 키워드만 나오는지 본다.
  - 한/영 전환 단축키(Shift+Space 설정 포함)가 Ctrl+Space와 겹치지 않는지 본다.
- [ ] **5. 전체 확인**: 공통 제약의 확인 명령
- [ ] **6. 단계 보고서**: `mydocs/working/task_25_stage4.md`. 두 실행 결과(`target/measure/ime-*/result.txt`)와 실제 앱에서 본 것을 적는다.
- [ ] **7. 커밋**: `Task #25: 4단계 - 한글 입력 확인`
- [ ] **8. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 5단계: 측정과 문서

**파일**
- 수정: `mydocs/tech/architecture.md`(새 "자동완성" 절), `mydocs/manual/ime_checklist.md`, `mydocs/manual/gpui_guide.md`, `mydocs/manual/perf_measurement.md`, `CLAUDE.md`(9절 `check_ime.ps1` 줄)
- 생성: `mydocs/working/task_25_stage5.md`

**측정**(release, Windows, 로컬 Docker `postgres:18-alpine`)

| 지표 | 명령 | 기준 |
|---|---|---|
| 콜드 스타트 | `measure_startup.ps1` 10회, `main` 빌드와 같은 시간대에 번갈아 | 1초 미만, `main`과 비교 |
| 대기 메모리 | `measure_memory.ps1 -Connect … -Container …` | 150 MB 미만, #24 값과 비교 |
| 자동완성을 쓴 뒤 메모리(기록) | 측정 모드 연결로 띄운 release 앱에서 `SELECT * FROM big.t`를 쳐 메뉴를 띄우고 닫은 뒤, `measure_memory.ps1`과 같은 CIM 값(Private Bytes)을 3회 읽는다 | 150 MB 미만 |
| 쿼리 취소 | `check_cancel.ps1` 5회 | 다음 프레임, 서버 1초 안 |
| 후보 만들기 시간(기록) | 3단계 `ten_thousand_relations_suggest_time` | 중앙값 16 ms 미만 |
| 실행 파일 크기(기록) | release `dadb-app.exe` | `main`과 비교 |

- 10만 행 스크롤은 결과 표와 패널을 바꾸지 않아 재지 않는다(수행계획서 7절).

- [ ] **1. 측정**: 위 표대로 잰다. 기준을 넘으면 멈추고 보고한다.
- [ ] **2. 문서**
  - **아키텍처 새 "자동완성" 절**
    - 구성: core 맥락 판정, app 후보 모으기, 공급자, 에디터
    - 동작 표와 정한 이유: [수행계획서](task_25.md) 3~4절
    - 이름 불러오기: 관심 수, 기다리지 않기, 1초 규칙
    - `search_path` 차이(에디터 연결의 `SET`이 보이지 않음)
    - macOS Ctrl+Space가 입력 소스 전환과 겹친다는 것(확인하지 않음)
  - **GPUI 작업 시 주의**
    - `CompletionProvider`를 다는 법(`lsp_mut()`)
    - 메뉴는 후보를 거르지 않는다.
    - 넣을 범위는 `text_edit`로 준다(`insert_text`만 주면 바꾸지 않고 덧붙인다).
    - 다시 채우기는 `present_completion_items`로 하고, 그러면 선택이 첫 행으로 돌아간다.
    - 메뉴는 Enter·Esc·↑↓만 받는다. 처리하지 않은 바인딩은 `cx.propagate()`로 다음 바인딩에 넘긴다(Tab).
    - 한글 조합 중에 메뉴가 닫히지 않는다.
    - `lsp-types`는 `Position` 말고는 다시 내보내지 않는다.
  - **한글(IME) 체크리스트**: 자동완성 메뉴와 한글(C10, 한글로 자동으로 띄우지 않음), 연결된 C9
  - **성능 측정 안내**: 후보 만들기 시간 테스트, `check_ime.ps1`의 연결 인자
  - **CLAUDE.md 9절**: `check_ime.ps1` 줄에 `[-Connect <...> -Password <...> -Container <...>]`를 더한다.
- [ ] **3. 전체 확인**: 공통 제약의 확인 명령, C1~C4
- [ ] **4. 단계 보고서**: `mydocs/working/task_25_stage5.md`. 측정값 표를 넣는다.
- [ ] **5. 커밋**: `Task #25: 5단계 - 측정과 문서`
- [ ] **6. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `mydocs/report/task_25_report.md`. 남은 일에 후속으로 제안할 것을 적는다.
  - `*` 펼치기
  - 키워드 대소문자 자동 바꾸기
  - 서브쿼리·CTE 범위 구분
  - 함수·타입 후보
  - 자동완성 설정 화면
  - macOS Ctrl+Space 확인
- [ ] **2. 커밋**: `Task #25: 최종 보고서`
- [ ] **3. G4 게이트에서 멈추고 승인을 요청한다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **4. push와 PR 생성**: PR 템플릿을 따르고 `closes #25`로 끝낸다. 5단계 측정값을 넣는다.
- [ ] **5. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **6. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
