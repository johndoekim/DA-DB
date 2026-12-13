# Task #85 구현계획서: 연결 패널 편의

| 항목 | 값 |
|---|---|
| 이슈 | #85 |
| 브랜치 | `task/85-panel-conveniences` |
| 마일스톤 | P2 |
| 수행계획서 | [task_85.md](task_85.md) |
| 작성일 | 2026-12-14 |
| 승인 | 2026-12-12 작업지시자의 이어서 진행 지시로 진행한다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외). 이 작업은 예외(이어서 진행 지시)로 단계 보고서를 쓰고 커밋한 뒤 다음 단계로 간다.

**목표:** 연결 패널을 접고 너비를 남기며, 연결을 복제하고, 저장 전에 연결해 보고, 새 SQLite 파일을 만들고, 불러온 트리에서 이름을 찾는다.

## 공통 제약

- 패널 상태 파일은 설정 폴더의 `layout.toml`, 형식 1이다. 칸: `version`, 표 `[connection_panel]`의 `width`(정수 px, 없으면 앱 처음 값)와 `collapsed`(참·거짓, 없으면 거짓). 호환 규칙은 `settings.toml`과 같다(더 새 버전, 모르는 칸, 틀린 문법, 읽지 못함 → 처음 값으로 쓰고 덮어쓰지 않는다).
- 너비 범위는 지금 상수 그대로다(`PANEL_MIN_WIDTH` 200, `PANEL_MAX_WIDTH` 640, `PANEL_DEFAULT_WIDTH` 300 px). 저장된 너비는 읽을 때 이 범위로 자른다.
- 파일·키체인 일은 `dadb-io`, DB·SSH 일은 드라이버용 tokio 런타임(`runtime::spawn`)에서 한다. UI 스레드에서 I/O하지 않는다. 예외는 시작 스레드(`dadb-config-dir`)의 `layout.toml` 읽기다(수행계획서 3.2절).
- `app`은 드라이버 크레이트를 직접 쓰지 않는다. 새 SQLite 파일은 core `Driver::create_file`로 만든다.
- 비밀값(비밀번호, SSH 비밀번호·키 암호)은 결과 글, 알림, 로그, 에러 글에 넣지 않는다. 비밀값을 담는 형에 `Debug`를 새로 붙이지 않는다.
- 상태는 `bool` 대신 열거형으로 든다(`PanelFold`, 테스트 진행 상태).
- 테스트 밖에서 `unwrap()`을 쓰지 않는다. 사용자 글은 지금 말투(평서형 "…다")를 따른다.
- 새 의존성은 없다. 아이콘은 GPUI Kit에 든 Lucide 아이콘을 쓴다.

## 검토 시 주의할 점

- **옛 빌드가 남긴 상태 파일, 손으로 고친 파일**: 더 새 버전이나 모르는 칸이 있으면 읽은 값 대신 처음 값으로 그리고, 너비를 바꿔도 파일을 덮어쓰지 않는다(1단계).
- **너비가 범위 밖인 파일**: 0이나 10000 같은 값은 범위로 자른다. 패널이 사라지거나 창을 넘지 않는다(1단계).
- **운영 연결 복제**: 복제본도 운영 표시와 읽기 전용을 그대로 갖는다(2단계).
- **이미 있는 파일을 새 파일로 고름**: OS 저장 창에서 바꾸기를 눌러도 원래 파일 내용이 그대로다(2단계 드라이버 테스트와 화면 테스트).
- **편집 중 테스트의 빈 비밀번호 칸**: 저장된 비밀번호로 테스트한다. 비밀번호를 비우기로 고른 경우(`빈 비밀번호로 바꾸기`)에는 빈 비밀번호로 테스트한다(3단계).
- **찾기 중 고른 행**: 찾기 글을 바꾸거나 지워도 고른 행이 남아 있으면 그대로 고르고, 사라지면 가장 가까운 보이는 조상을 고른다(4단계).

---

## 1단계: 패널 접기와 상태 저장

**파일**
- 생성: `crates/config/src/layout.rs`, `crates/app/src/panel_layout.rs`, `crates/app/src/main_view/tests/layout.rs`
- 수정: `crates/config/src/lib.rs`, `crates/app/src/main.rs`(`ConfigDirLookup`), `crates/app/src/main_view.rs`(`Storage`, 크기 상태, 띠, `Ctrl+B`), `crates/app/src/connection_panel.rs`(머리글 접기 버튼, `PanelEvent::Collapse`), `crates/app/src/main_view/tests.rs`(테스트 `Storage`)

**인터페이스(만드는 것)**
- `dadb_config`
  - `LAYOUT_FILE: &str = "layout.toml"`, `LAYOUT_VERSION: u32 = 1`
  - `UiLayout { pub connection_panel: PanelLayout }`(`Default`), `PanelLayout { pub width: Option<u32>, pub fold: PanelFold }`, `PanelFold { Open, Collapsed }`(기본 `Open`)
  - `LoadedLayout { pub layout: UiLayout, pub problem: Option<SettingsProblem> }`, `read_layout(dir: &Path) -> LoadedLayout`, `write_layout(dir: &Path, layout: &UiLayout) -> io::Result<()>`(임시 파일에 쓰고 바꾸기, `replace_file`)
- `app`
  - `main.rs`: `ConfigDirLookup::finish(self) -> StartupConfig { dir: Option<PathBuf>, layout: LoadedLayout }`. 폴더를 환경변수로 받아도 스레드에서 읽는다. 폴더가 없으면 `LoadedLayout::default()`.
  - `Storage.layout: LoadedLayout`
  - `panel_layout.rs`: `LayoutStore { dir, io }`, `panel_width(saved: Option<u32>) -> Pixels`(자르기), `save_layout(store: Option<&LayoutStore>, layout: UiLayout, cx: &mut App) -> Task<LayoutSaved>`(쓰기 직전에 다시 읽어 문제가 있으면 쓰지 않는다. 결과 `Written`, `Kept(SettingsProblem)`, `Failed(String)`, `Unavailable`)
  - `MainView`: `panel_split: Entity<ResizableState>`, `panel_fold: PanelFold`, `layout: UiLayout`(마지막으로 쓴 값), 액션 `TogglePanel`(`ctrl-b`, macOS `cmd-b`)
  - `PanelEvent::Collapse`

**할 일**
- [ ] **1. 실패하는 테스트**
  - `layout.rs` 단위: `missing_file_is_default`, `round_trip_keeps_width_and_fold`, `width_absent_is_none`, `newer_version_is_kept`(`problem == NewerVersion`), `unknown_field_is_invalid`, `bad_syntax_is_invalid`
  - `panel_layout.rs` 단위: `panel_width_clamps`(None → 300, 10 → 200, 5000 → 640, 420 → 420)
  - 화면(`tests/layout.rs`): `saved_width_is_used_at_start`(`layout.toml`에 420 → 첫 그리기 뒤 `panel_split`의 첫 크기 420), `ctrl_b_collapses_and_expands`(접으면 패널 행이 그려지지 않고 띠의 펴기 버튼이 있다. 다시 누르면 패널과 이전 너비), `collapse_button_in_header`(머리글 버튼), `collapse_moves_focus_to_editor`, `fold_and_width_are_saved`(접은 뒤와 끌기 끝(`resize_panel`) 뒤 파일 값), `collapsed_at_start`(파일의 `collapsed = true`면 접힌 채 시작), `newer_layout_file_is_not_overwritten`(형식 2 파일 → 접어도 파일 글이 그대로)
- [ ] **2. 실패 확인**: `cargo test -p dadb-config layout`, `cargo test -p dadb-app layout` → 컴파일 오류(없는 형·함수)
- [ ] **3. 구현**
  - `ResizablePanelGroup::with_state(&self.panel_split)`와 `on_resize`로 첫 크기를 읽어, 바뀌었으면 `save_layout`. 처음 크기는 `panel_width(saved)`.
  - 접힘이면 연결 패널을 숨기고(`visible(false)`, 안 되면 나누기 없이 그린다. 수행계획서 4절) 왼쪽에 폭 32 px 띠와 펴기 버튼(`panel-left-open`, 툴팁 `연결 패널 펴기 (Ctrl+B)`). 머리글 맨 앞에 접기 버튼(`panel-left-close`, 툴팁 `연결 패널 접기 (Ctrl+B)`).
  - 접을 때 포커스가 패널 안이면 에디터에 준다.
  - `architecture.md`의 "패널 너비 … 저장하지 않는다"를 고친다(문서는 5단계에서 한꺼번에).
- [ ] **4. 통과 확인**: 위 두 명령
- [ ] **5. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] **6. 변이 확인**: 자르기 없앰, 문제 파일 덮어쓰기, 접을 때 저장 안 함 → 해당 테스트가 잡는다
- [ ] **7. 단계 보고서**: `mydocs/working/task_85_stage1.md`
- [ ] **8. 커밋**: `Task #85: 1단계 - 패널 접기와 상태 저장`

---

## 2단계: 연결 복제와 새 SQLite 파일

**파일**
- 생성: `crates/drivers/sqlite/src/create.rs`(또는 `open.rs`에 함수), `crates/app/src/main_view/tests/duplicate.rs`
- 수정: `crates/core/src/driver.rs`, `crates/core/src/error.rs`, `crates/config/src/folder.rs`, `crates/config/src/dbeaver/plan.rs`, `crates/drivers/sqlite/src/lib.rs`, `crates/app/src/connection_store.rs`, `crates/app/src/connection_panel.rs`, `crates/app/src/connection_dialog.rs`, `crates/app/src/driver_choice.rs`, `crates/app/src/main_view.rs`

**인터페이스(만드는 것)**
- core
  - `CreateFileError { Unsupported, Exists, Io(BoxError) }`(thiserror, 글은 경로를 담지 않는다)
  - `Driver::create_file(&self, path: &Path) -> Result<(), CreateFileError>`(async, 기본값 `Err(Unsupported)`). 문서: 빈 DB 파일을 새로 만든다. 이미 있는 파일은 `Exists`로 거절하고 건드리지 않는다.
- config: `ConnectionList::copy_name(&self, name: &str) -> String`. 끝의 ` (n)`을 떼고, `이름 (2)`부터 비어 있는 첫 번호를 붙인다. `ConnectionList::unique_name(&self, name: &str) -> String`(가져오기의 함수를 옮김, 비어 있으면 그대로).
- sqlite: `create_file`은 `OpenOptions::create_new`로 만들고(이미 있으면 `Exists`), 엔진으로 열어 `PRAGMA user_version = 0`을 써 DB 머리를 남긴다. 블로킹 일은 `spawn_blocking`.
- app
  - `PanelEvent::Duplicate(ConnectionId)`, 연결 행 메뉴 `복제`(편집 다음)
  - `ConnectionStore::duplicate(&mut self, id: ConnectionId, cx) -> Task<Result<Duplicated, String>>`: `Duplicated { id: ConnectionId, missed: Vec<SecretKind> }`. 프로필이 키체인에 둔 종류만 읽어(`read_secrets`) 새 id로 `upsert_in(원본 폴더, SecretChanges::set(..))`. 없는 항목(NotFound)은 건너뛰고, 읽기 실패는 `missed`에 담는다.
  - 복제 뒤 새 행을 고르고 보이게 한다. `missed`가 있으면 알림 `{종류}를 복사하지 못했다. 편집에서 다시 넣는다`.
  - `DriverChoice.driver: Arc<dyn Driver>`(폼이 `create_file`·테스트에 쓴다)
  - SQLite 폼 `새 파일…`(id `conn-form-new-file`): `prompt_for_new_path(시작 폴더, Some("새 DB.sqlite"))` → 런타임에서 `create_file` → 성공이면 경로 칸에 넣고 폼 안내 줄에 `빈 DB 파일을 만들었다`, `Exists`면 `이미 있는 파일이라 만들지 않았다. 그 파일을 쓰려면 찾아보기로 고른다`, 그 밖은 `파일을 만들지 못했다: {까닭}`

**할 일**
- [ ] **1. 실패하는 테스트**
  - config: `copy_name_numbers_from_two`(`A` → `A (2)`, `A (2)`가 있으면 `A (3)`, `A (2)`를 복제하면 `A (3)`, 빈 번호를 먼저 쓴다), `unique_name_keeps_free_name`. 가져오기 테스트는 그대로 통과
  - sqlite 드라이버: `create_file_makes_empty_database`(머리 `SQLite format 3\0`, 연결해 `sqlite_master` 0행), `create_file_refuses_existing`(내용 그대로, `Exists`), `create_file_missing_folder_fails`(`Io`)
  - core: `default_create_file_is_unsupported`(가짜 드라이버)
  - 화면(`tests/duplicate.rs`): `duplicate_copies_profile_and_secrets`(이름 `(2)`, 같은 폴더, 운영·읽기 전용 그대로, 키체인에 같은 비밀번호·SSH 비밀값, 새 행 고름, 파일에 저장), `duplicate_without_saved_secrets`(묻기 연결은 키체인을 읽지 않는다), `duplicate_reports_unread_secret`(키체인 읽기 실패 → 복제는 되고 알림에 종류만), `new_sqlite_file_fills_path`(가짜 드라이버 `create_file` 성공 → 경로 칸), `new_sqlite_file_refuses_existing`(→ 안내 줄, 경로 칸 그대로)
- [ ] **2. 실패 확인**: `cargo test -p dadb-config copy_name`, `cargo test -p dadb-driver-sqlite create_file`, `cargo test -p dadb-app duplicate` → 컴파일 오류
- [ ] **3. 구현**: 위 인터페이스. 가져오기는 `ConnectionList::unique_name`을 쓴다.
- [ ] **4. 통과 확인**: 위 명령
- [ ] **5. 전체 확인**: fmt, clippy, `cargo test --workspace`
- [ ] **6. 변이 확인**: 복제가 비밀값을 넘기지 않음, 운영 표시 버림, `create_new` 대신 `create`, 번호를 1부터 → 해당 테스트가 잡는다
- [ ] **7. 단계 보고서**: `mydocs/working/task_85_stage2.md`
- [ ] **8. 커밋**: `Task #85: 2단계 - 연결 복제와 새 SQLite 파일`

---

## 3단계: 연결 테스트

**파일**
- 생성: `crates/app/src/connection_test.rs`, `crates/app/src/main_view/tests/connection_test.rs`
- 수정: `crates/app/src/session.rs`(`try_connect`), `crates/app/src/connection_dialog.rs`, `crates/app/src/main_view.rs`

**인터페이스(만드는 것)**
- `session::try_connect(driver: Arc<dyn Driver>, config: ConnectionConfig, tunnel: Option<TunnelRequest>) -> Result<(), ConnectError>`(async): 런타임에서 터널(에디터 길만, 두 번째 로그인을 기다리지 않는다)과 `driver.connect` 한 번. 연결과 터널은 바로 버린다(닫는다).
- `connection_test.rs`
  - `TestState { Idle, Running(Task<()>), Passed, Failed(String) }`(폼이 든다. 입력이 바뀌면 `Idle`로, 진행 중인 작업은 버린다)
  - `TestTools { tunnels: Arc<dyn TunnelOpener>, store: Entity<ConnectionStore> }`: 폼이 받는다(편집의 `Keep` 비밀값 읽기, 터널).
  - `run_test(form, tools, cx)`: 폼의 `build_profile` 검증 → 비밀값 정하기(친 값, 편집에서 비었으면 키체인, 비우기를 골랐으면 빈 값) → `try_connect` → 결과 글. 성공 `연결했다`. 실패는 `connect_error_text`. 처음 보는 호스트 키는 `처음 보는 SSH 서버다({호스트}:{포트}, 지문 {지문}). 저장한 뒤 연결하면 호스트 키를 확인하고 믿을 수 있다`.
- 대화상자: 바닥 왼쪽 `연결 테스트` 버튼(id `conn-form-test`, 진행 중 `테스트 중…`·누를 수 없음), 오류 줄 위에 결과 줄(id `conn-form-test-result`, 성공은 성공 색, 실패는 위험 색).

**할 일**
- [ ] **1. 실패하는 테스트**
  - `session.rs` 단위: `try_connect_opens_one_connection_and_drops_it`(가짜 드라이버의 연결 수 1, 끝나면 열린 연결 0), `try_connect_through_tunnel`(가짜 터널로 길을 바꾼다), `try_connect_reports_driver_error`
  - 화면(`tests/connection_test.rs`): `test_button_reports_success`, `test_button_reports_rejection`(서버 거절 글, 입력한 비밀번호가 글에 없다), `test_uses_typed_password`(가짜 드라이버가 받은 비밀번호), `edit_test_reads_saved_password`(빈 칸 → 키체인 값), `edit_test_with_cleared_password`(빈 비밀번호), `test_validation_error_shows_field_error`(포트가 틀리면 연결하지 않는다), `unknown_host_key_is_not_trusted_in_dialog`(알림 글, known_hosts에 쓰지 않음), `closing_dialog_drops_running_test`, `edit_input_resets_result`, `read_only_test_applies_access`(가짜 드라이버가 받은 `access`)
- [ ] **2. 실패 확인**: `cargo test -p dadb-app try_connect`, `cargo test -p dadb-app connection_test` → 컴파일 오류
- [ ] **3. 구현**: 위 인터페이스. 결과 글은 `connect_error_text`·`ssh_failure_text`만으로 만든다.
- [ ] **4. 통과 확인**: 위 명령
- [ ] **5. 전체 확인**: fmt, clippy, `cargo test --workspace`
- [ ] **6. 변이 확인**: 편집의 빈 칸을 빈 비밀번호로, 끝나도 연결을 들고 있음, 입력이 바뀌어도 결과 유지, 처음 보는 키를 믿음 → 해당 테스트가 잡는다
- [ ] **7. 단계 보고서**: `mydocs/working/task_85_stage3.md`
- [ ] **8. 커밋**: `Task #85: 3단계 - 연결 테스트`

---

## 4단계: 트리 이름 찾기

**파일**
- 생성: `crates/app/src/main_view/tests/panel_search.rs`
- 수정: `crates/app/src/panel_rows.rs`(`search_rows`), `crates/app/src/connection_panel.rs`(찾기 칸, 키, 선택), `crates/app/src/main_view.rs`(키 이음이 필요하면)

**인터페이스(만드는 것)**
- `panel_rows::search_rows(layout: &Layout, lives: &[LiveTree<'_>], name_of: impl Fn(PanelRow) -> Option<&str>, query: &str) -> Vec<PanelRow>`
  - 모든 폴더와 불러온 노드를 펼친 것처럼 행을 만들고, 이름에 `query`가 든 행(대소문자 무시, 유니코드 소문자 비교)과 그 조상만 남긴다. 불러오는 중·실패·빈 자리·트리 상태 행은 뺀다. 이름이 빈 노드(묶음 폴더, 이름 없는 객체)는 묶음 글(`group_text`)로 비교하지 않는다(자식이 맞을 때만 조상으로 남는다).
  - 행 순서와 깊이는 `panel_rows`와 같다. 한 번 훑기(조상 쌓기)로 O(행 수)다.
- `ConnectionPanel`
  - `search: Entity<InputState>`(placeholder `이름 찾기`), `query: Option<SearchQuery>`(빈 글이면 `None`)
  - `rebuild_rows`가 `query`가 있으면 `search_rows`를 쓴다. 찾기 글이 바뀔 때만 다시 거른다.
  - 키: 찾기 칸에서 `Esc` → 글을 지운다. `Enter`·`↓` → 첫 행을 고르고 목록에 포커스. 맞는 행이 없으면 목록 자리에 `이름이 맞는 항목이 없다. 펼친 적 없는 노드는 찾지 않는다`.
  - 한글 조합 중에는 거르지 않고 조합이 끝나면 거른다(`marked_text_range`). 화면으로 보고 다르게 정하면 보고서에 적는다.
- 측정: `search_ten_thousand_relations_time`(무시 테스트, release): 관계 1만 개 스키마와 열 5만 개를 불러온 트리에서 `search_rows` 한 번의 시간(중앙값, 최댓값). 판정 16.7 ms 안.

**할 일**
- [ ] **1. 실패하는 테스트**
  - `panel_rows` 단위: `search_keeps_matches_and_ancestors`, `search_reveals_collapsed_loaded_nodes`, `search_ignores_unloaded_and_placeholders`, `search_is_case_insensitive`(`ORDERS` ↔ `orders`, 한글 이름), `search_matches_folders_and_connections`, `empty_group_folder_kept_only_as_ancestor`
  - 화면(`tests/panel_search.rs`): `typing_filters_rows`, `clearing_restores_expansion`(찾기 전 펼침 그대로), `esc_clears_query`, `enter_selects_first_match`, `no_match_shows_hint`, `selection_survives_filter`, `new_children_loaded_while_searching_are_filtered`(찾는 중에 노드가 더 오면 다시 거른다)
- [ ] **2. 실패 확인**: `cargo test -p dadb-app search` → 컴파일 오류
- [ ] **3. 구현**: 위 인터페이스
- [ ] **4. 통과 확인**: 위 명령. `cargo test -p dadb-app --release -- --ignored search_ten_thousand_relations_time --nocapture`(16.7 ms 안). 찾기 글이 없을 때 행이 그대로인지 `ten_thousand_relations_frame_time`을 main과 비교한다.
- [ ] **5. 전체 확인**: fmt, clippy, `cargo test --workspace`
- [ ] **6. 변이 확인**: 조상을 남기지 않음, 대소문자 구분, 불러오는 중 행을 남김, 지운 뒤 펼침을 바꿈 → 해당 테스트가 잡는다
- [ ] **7. 단계 보고서**: `mydocs/working/task_85_stage4.md`
- [ ] **8. 커밋**: `Task #85: 4단계 - 트리 이름 찾기`

---

## 5단계: 측정·확인·문서·최종 검토

- [ ] **1. 한글 입력**: `check_ime.ps1`에 찾기 칸 대상을 더해 자식 세션에서 C1~C8(`ime_checklist.md` 대상 칸도 고친다)
- [ ] **2. 측정(자식 세션, `main`과 번갈아)**: 실행 파일 크기, 콜드 스타트(빈 설정 폴더, 그리고 `layout.toml`이 있는 설정 폴더), 대기 메모리(연결한 상태)
- [ ] **3. 화면 캡처**: 접은 패널(띠), 복제 메뉴와 복제 뒤, 연결 테스트 결과, SQLite `새 파일…`, 찾기 결과
- [ ] **4. 문서**: `architecture.md`(패널 상태 파일, 접기, 복제, 테스트, `Driver::create_file`과 SQLite 결정 문장, 찾기), `roadmap.md` #85 메모, `mydocs/README.md`(새 문서가 있으면)
- [ ] **5. 최종 검토**: 새 서브에이전트에 브랜치 차이를 맡긴다(비밀값 노출, 파일 덮어쓰기, 호환 규칙, 찾기 거르기). 지적을 고치고 보고서에 표로 남긴다.
- [ ] **6. 전체 확인**: fmt, clippy(frame-probe 포함), `cargo test --workspace`
- [ ] **7. 단계 보고서**: `mydocs/working/task_85_stage5.md`
- [ ] **8. 커밋**: `Task #85: 5단계 - 측정, 문서, 최종 검토`

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `mydocs/report/task_85_report.md`(범위 밖 제안: 폴더 펼침 되살리기, 끌어 놓기, 서버 이름 찾기)
- [ ] **2. 커밋**: `Task #85: 최종 보고서`
- [ ] **3. G4**: 이어서 진행 지시로 멈추지 않는다
- [ ] **4. push와 PR 생성**: `closes #85`
- [ ] **5. G5**: CI 통과 뒤 같은 지시로 머지한다
- [ ] **6. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull --ff-only`
