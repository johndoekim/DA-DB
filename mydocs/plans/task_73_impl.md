# Task #73 구현계획서: 연결 폴더

| 항목 | 값 |
|---|---|
| 이슈 | #73 |
| 브랜치 | `task/73-connection-folders` |
| 마일스톤 | P2 |
| 수행계획서 | [task_73.md](task_73.md) |
| 작성일 | 2026-12-13 |
| 승인 | 2026-12-12 작업지시자의 이어서 진행 지시로 진행한다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외). 이 작업은 예외(이어서 진행 지시)로 단계 보고서를 쓰고 커밋한 뒤 다음 단계로 간다.

**목표:** 연결 파일 형식 7에 중첩 폴더를 더하고, 연결 패널에서 폴더를 펼치고 접고, 만들고, 이름을 바꾸고, 지우고, 연결과 폴더를 메뉴로 옮긴다.

## 공통 제약

- 형식 버전은 7이다. 폴더 표 배열 `[[folders]]`의 칸은 `id`(문자열, 10진 숫자), `name`, `parent`(없으면 맨 위)다. 연결 표의 새 칸은 `folder`(없으면 맨 위)이고 `commit` 뒤, `ssh` 표 앞에 쓴다.
- 폴더 배치는 `ConnectionProfile`에 두지 않는다. `ConnectionList`가 든다(수행계획서 3.2절).
- 폴더 조작과 검사는 `dadb-config`의 순수 함수다. 패널 행과 키 판단은 `panel_rows.rs`의 순수 함수다. 파일 일은 지금처럼 `dadb-io` 스레드에서 한다(UI 스레드 I/O 없음).
- 테스트 밖에서 `unwrap()`을 쓰지 않는다. 상태는 `bool` 대신 열거형으로 든다(폴더 펼침 `FolderFold`).
- `main_view.rs`에는 이벤트를 잇는 줄만 더한다. 폴더 대화상자와 지우기 확인은 새 모듈 `folder_dialog.rs`에 둔다.
- 사용자 글은 지금 말투(평서형 "…다")를 따른다. 폴더 경로 글은 이름을 ` / `로 잇고, 맨 위는 `맨 위`다.
- 새 의존성은 없다.

## 검토 시 주의할 점

- **편집이 폴더를 바꾸지 않는다**: 폴더 안의 연결을 편집 대화상자로 고쳐 저장해도 그 폴더에 남는다(1단계 `upsert_keeps_folder`, 3단계 화면 테스트).
- **손으로 고친 파일**: 형식 6에 `folder` 칸, 없는 폴더를 가리키는 연결, 폴더 순환, 겹치는 폴더 id는 파일을 읽지 않고 덮어쓰지 않는다. 이름이 겹치는 폴더는 읽는다(1단계).
- **접은 폴더 안의 열린 연결**: 접어도 연결은 끊기지 않고, 선택은 폴더로 옮기고, 다시 펼치면 그 연결의 트리 펼침이 되살아난다(2단계).
- **폴더를 자기 아래로 옮기기**: 메뉴에 그 항목이 없고, 모델도 거절한다(1단계, 3단계).
- **측정 모드와 기존 트리**: 측정 모드 연결과 트리 행의 깊이·키 동작이 폴더가 없을 때 지금과 같다(2단계, 기존 `panel_rows` 테스트와 `T2` 시나리오).

---

## 1단계: 파일 형식 7과 폴더 모델

**파일**
- 생성: `crates/config/src/folder.rs`
- 수정: `crates/config/src/file.rs`, `crates/config/src/lib.rs`, `crates/app/src/connection_store.rs`, `crates/app/src/main_view.rs`(테스트의 `parse_connections`·`save_connections` 호출)
- 테스트: `folder.rs`, `file.rs`의 `tests`, `connection_store.rs`·`main_view` 테스트

**인터페이스(만드는 것)**
- `FolderId(pub u64)`: `Debug, Clone, Copy, PartialEq, Eq, Hash`, 파일에는 `ConnectionId`처럼 10진 문자열. `FolderId::new_unique(existing: impl IntoIterator<Item = FolderId>, now: SystemTime) -> FolderId`.
- `ConnectionFolder { pub id: FolderId, pub name: String, pub parent: Option<FolderId> }`.
- `ConnectionList`(필드는 비공개):
  - `ConnectionList::new(connections: Vec<ConnectionProfile>) -> Self`(폴더 없음)
  - `connections(&self) -> &[ConnectionProfile]`, `folders(&self) -> &[ConnectionFolder]`, `folder(&self, id: FolderId) -> Option<&ConnectionFolder>`, `folder_of(&self, id: ConnectionId) -> Option<FolderId>`
  - `upsert(&mut self, profile: ConnectionProfile, folder: Option<FolderId>)`: 있는 id면 같은 자리를 바꾸고 배치는 그대로(`folder`는 무시), 새 id면 끝에 더하고 `folder`에 둔다(없는 폴더면 맨 위).
  - `remove_connection(&mut self, id: ConnectionId)`: 연결과 배치를 지운다.
  - `new_folder_id(&self, now: SystemTime) -> FolderId`
  - `add_folder(&mut self, id: FolderId, name: &str, parent: Option<FolderId>) -> Result<(), FolderError>`
  - `rename_folder(&mut self, id: FolderId, name: &str) -> Result<(), FolderError>`
  - `remove_folder(&mut self, id: FolderId) -> Result<(), FolderError>`: 바로 아래 폴더와 연결을 그 위 폴더(없으면 맨 위)로 옮기고 폴더를 지운다. 옮긴 폴더의 이름이 옮겨 간 곳과 겹쳐도 옮긴다(이름 검사는 대화상자에서만).
  - `contents(&self, id: FolderId) -> FolderContents { folders: usize, connections: usize }`: 바로 아래의 수.
  - `move_connection(&mut self, id: ConnectionId, to: Option<FolderId>) -> Result<(), FolderError>`
  - `move_folder(&mut self, id: FolderId, to: Option<FolderId>) -> Result<(), FolderError>`: 자기 자신이나 자기 아래로는 `IntoItself`, 옮겨 갈 곳에 같은 이름이 있으면 `NameTaken`.
  - `path(&self, id: FolderId) -> Vec<&str>`: 맨 위 폴더부터의 이름.
  - `move_targets(&self, item: FolderItem) -> Vec<MoveTarget>`: `MoveTarget { to: Option<FolderId>, current: bool }`. 첫 항목은 맨 위, 이어서 모든 폴더를 행 순서(위 폴더 다음 그 아래)로. `FolderItem::Folder(id)`이면 자기와 자기 아래를 뺀다.
  - `ConnectionList::from_parts(connections, folders: Vec<ConnectionFolder>, placement: Vec<(ConnectionId, FolderId)>) -> Result<Self, String>`: 파일 읽기가 쓴다. 겹치는 폴더 id, 없는 위 폴더, 순환, 없는 폴더·연결을 가리키는 배치를 거절한다(글은 몇 번째 폴더·연결인지와 id만 담는다).
- `FolderItem { Connection(ConnectionId), Folder(FolderId) }`.
- `FolderError { EmptyName, NameTaken, NoSuchFolder, NoSuchConnection, IntoItself }`와 `text(self) -> &'static str`(화면 글).
- 파일 API: `parse_connections(text) -> Result<ConnectionList, LoadError>`, `render_connections(&ConnectionList) -> String`, `load_connections(dir) -> Result<ConnectionList, LoadError>`, `save_connections(dir, &ConnectionList)`, `StoredConnections::load(dir) -> Result<(Self, ConnectionList), LoadError>`, `StoredConnections::save(&mut self, &ConnectionList)`.
- 앱 저장소: `ConnectionStore::list(&self) -> &ConnectionList`. `profiles()`는 `list().connections()`다. `persist`는 키체인 일이 없는 저장도 받는다(`Option<SecretJob>`).

- [ ] **1. 실패하는 테스트 작성**
  - `folder.rs`: `add_rename_remove_folder`(만들기·이름 바꾸기·지우기 뒤 `folders()`와 `folder_of`), `names_are_trimmed_and_checked`(`"  운영 "` → `운영`, 빈 이름 `EmptyName`, 같은 위 폴더의 같은 이름 `NameTaken`, 다른 위 폴더면 받음, 대소문자가 다르면 받음, 이름 바꾸기에서 자기 이름은 받음), `remove_folder_moves_contents_up`(가운데 폴더를 지우면 그 아래 폴더와 연결이 위 폴더로, 맨 위 폴더를 지우면 맨 위로), `move_folder_refuses_itself_and_below`(`IntoItself`, 옮겨 갈 곳 이름 겹침 `NameTaken`), `move_connection_to_root_and_back`, `upsert_keeps_folder`(있는 id를 `upsert(…, None)`해도 폴더 그대로), `new_connection_goes_to_folder`, `removing_connection_drops_placement`, `path_and_move_targets`(경로 `["운영", "서울"]`, 폴더 옮기기 후보에서 자기와 아래가 빠지고 `current`가 표시됨), `from_parts_rejects_bad_tree`(겹치는 id, 없는 위 폴더, 자기 자신이 위 폴더, 둘이 서로 위 폴더, 없는 폴더에 든 연결)
  - `file.rs`: `folders_round_trip`(중첩 폴더와 연결 배치를 쓰고 읽어 같음, 파일에 `version = 7`, `[[folders]]`가 `[[connections]]` 앞, `parent`·`folder`는 있을 때만), `file_without_folders_has_no_folder_table`, `version_6_file_is_read_without_folders`(형식 6 → 모두 맨 위), `version_6_with_folder_fields_is_refused`(맨 위 `folders`, 연결의 `folder` 각각), `folder_errors_are_format_errors`(없는 폴더를 가리키는 연결, 순환, 겹치는 폴더 id → `LoadError::Format`), `duplicate_folder_names_are_read`, `version_8_is_newer`
  - 기존 테스트의 `version = 6` 기대값을 7로 바꾸고, 반환 타입을 `ConnectionList`에 맞춘다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-config` — 새 타입이 없어 컴파일 오류.
- [ ] **3. 구현**: `folder.rs`(모델), `file.rs`(`FolderRecord`, `ProfileRecord.folder`, `refuse_folders(table, version)`(형식 6 이하), `FORMAT_VERSION = 7`, 읽기는 `from_parts`의 글을 `LoadError::Format`으로), `lib.rs` 다시 내보내기, `connection_store.rs`(`list: ConnectionList`, `upsert`는 `list.upsert(profile, None)`, `remove`는 `remove_connection`, 저장 사본은 목록 전체).
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-config`, `cargo test -p dadb-app connection_store`, `cargo test -p dadb-app main_view::tests` — 모두 통과.
- [ ] **5. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] **6. 변이 확인**: 순환 검사, 형식 6 거절, 자기 아래 옮기기 거절, `upsert`의 배치 유지를 하나씩 망가뜨려 테스트가 잡는지 본다.
- [ ] **7. 단계 보고서**: `mydocs/working/task_73_stage1.md`
- [ ] **8. 커밋**: `Task #73: 1단계 - 파일 형식 7과 폴더 모델`

---

## 2단계: 패널 행과 키

**파일**
- 수정: `crates/app/src/panel_rows.rs`, `crates/app/src/connection_panel.rs`
- 테스트: `panel_rows.rs`의 `tests`, 새 `crates/app/src/main_view/tests/folders.rs`

**인터페이스**
- `panel_rows.rs`:
  - `FolderFold { Open, Closed }`
  - `Layout { pub folders: Vec<FolderSlot>, pub connections: Vec<Option<usize>> }`, `FolderSlot { pub parent: Option<usize>, pub fold: FolderFold }`. 번호는 `ConnectionList`의 폴더·연결 목록 자리다.
  - `panel_rows(layout: &Layout, lives: &[LiveTree<'_>]) -> Vec<PanelRow>`
  - `PanelRow::Folder { index: usize, depth: usize }`, `PanelRow::Connection { index: usize, depth: usize }`, `PanelRow::TreeStatus { live: usize, depth: usize }`. 트리 노드와 자리표시 행의 `depth`는 연결 행 깊이를 더한 값이다.
  - `navigate(rows, selected, key, lives, layout) -> Nav`. `Nav::ExpandFolder(usize)`, `Nav::CollapseFolder(usize)`를 더한다.
- `connection_panel.rs`:
  - `collapsed: HashSet<FolderId>`(접은 폴더. 처음엔 비어 모두 펼침). `fn layout(&self, cx: &App) -> Layout`.
  - `RowKey::Folder(FolderId)`. 사라진 행의 선택은 가장 가까운 보이는 위 폴더로(`fallback`).
  - `toggle_folder(&mut self, id: FolderId, cx)`, `reveal_folder(&mut self, id: FolderId, cx)`(그 폴더와 위 폴더를 모두 펼친다).
  - `render_folder(index, depth, selected, …)`: 펼침 표시, 이름, 접혀 있고 안(아래 폴더 포함)에 열린 연결이 있으면 `열림 N`. 누르면 고르고 두 번 누르면 펼치기·접기.
  - 연결 행은 깊이만큼 들여쓴다. Enter는 폴더 행에서 펼치기·접기.

- [ ] **1. 실패하는 테스트 작성**
  - `panel_rows.rs`: `folders_come_first_then_connections`(맨 위와 폴더 안 모두 폴더 먼저, 파일 순서), `nested_depths`(폴더 0, 하위 폴더 1, 그 안 연결 2, 그 연결의 트리 노드 3부터), `closed_folder_hides_everything_below`, `tree_under_folder_is_indented`(연결된 연결의 스키마 행 깊이 = 연결 깊이 + 1, `TreeStatus`도), `no_folders_is_unchanged`(폴더 없는 `Layout`의 행이 지금 결과와 같음: 기존 테스트가 겸한다), `probes_stay_first`, `right_expands_folder_then_enters`, `left_collapses_folder_then_goes_up`(연결 행의 ←는 폴더 행), `enter_toggles_folder`는 화면 테스트에서.
  - `main_view/tests/folders.rs`(헤드리스): `seeded_folders_are_listed`(형식 7 파일을 두고 띄우면 폴더·연결 행 순서와 깊이), `collapse_keeps_connection_and_selection_moves_to_folder`(연결된 연결의 폴더를 접으면 연결은 그대로, 선택은 폴더), `expansion_survives_edits`(폴더 하나를 접고 다른 연결을 편집·추가·삭제해도 접힘 유지, 접힌 폴더 안의 트리 펼침도 다시 펼치면 남음), `collapsed_folder_shows_open_count`.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app panel_rows` — `Layout`이 없어 컴파일 오류.
- [ ] **3. 구현**: 위 인터페이스대로. 그리기의 들여쓰기는 지금 `indent(depth)`를 그대로 쓴다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app panel_rows`, `cargo test -p dadb-app folders`, 기존 트리 테스트(`tree_gaps`, `tree_objects`, `multi`) 통과.
- [ ] **5. 전체 확인**: fmt, clippy(작업 공간과 `--features frame-probe`), `cargo test --workspace`
- [ ] **6. 변이 확인**: 폴더 먼저 순서, 접힌 폴더 숨기기, 트리 깊이 더하기, ←의 폴더 접기를 하나씩 망가뜨려 본다.
- [ ] **7. 단계 보고서**: `mydocs/working/task_73_stage2.md`
- [ ] **8. 커밋**: `Task #73: 2단계 - 패널 행과 키`

---

## 3단계: 폴더 다루기

**파일**
- 생성: `crates/app/src/folder_dialog.rs`
- 수정: `crates/app/src/connection_panel.rs`, `crates/app/src/connection_store.rs`, `crates/app/src/main_view.rs`(새 연결의 폴더), `crates/app/src/main.rs`(모듈)
- 테스트: `main_view/tests/folders.rs`, `connection_store.rs`

**인터페이스**
- `ConnectionStore`: `add_folder(&mut self, name: &str, parent: Option<FolderId>, cx) -> Result<FolderId, String>`, `rename_folder(&mut self, id, name, cx) -> Result<(), String>`, `remove_folder(&mut self, id, cx)`, `move_item(&mut self, item: FolderItem, to: Option<FolderId>, cx) -> Result<(), String>`, `upsert_in(&mut self, profile, folder: Option<FolderId>, secrets, cx)`(지금 `upsert`는 `upsert_in(…, None, …)`). 목록을 고칠 수 없는 상태면 `Err`(글 "연결 목록을 고칠 수 없다").
- `folder_dialog.rs`:
  - `FolderForm`(이름 입력란, 접근성 이름 `폴더 이름`, 오류 글).
  - `open_folder_dialog(window, cx, request: FolderRequest, on_save: Rc<dyn Fn(&str, &mut App) -> Result<(), String>>)`. `FolderRequest { title: &'static str("새 폴더" / "폴더 이름 바꾸기"), name: String(처음 값), place: String(위치 글) }`. Enter와 저장 버튼이 `on_save`를 부르고, `Err`면 글을 보이고 닫지 않는다. 바깥을 눌러도 닫지 않는다.
  - `open_folder_delete_confirm(window, cx, name: &str, contents: FolderContents, place: &str, on_confirm: OnConfirm)`: "'운영' 폴더를 삭제할까요?", 안에 든 것이 있으면 "안의 폴더 N개와 연결 M개는 '맨 위'로 옮긴다. 연결은 지우지 않는다". Enter로 지운다(잃는 것이 없다).
- `PanelEvent::New`는 `PanelEvent::New(Option<FolderId>)`(만들 폴더)가 된다. `main_view.open_editor`가 저장할 때 `upsert_in`에 넘기고 패널의 `reveal_folder`를 부른다.
- `connection_panel.rs`:
  - 머리글 `+ 폴더` 버튼(`conn-new-folder`), 폴더 행 메뉴(`새 폴더`, `이름 바꾸기`, `폴더로 옮기기` ▸, `삭제`), 연결 행 메뉴에 `폴더로 옮기기` ▸. 하위 메뉴 항목 글은 `맨 위`와 폴더 경로, 지금 자리는 표시하고 누를 수 없다.
  - `place_for_new(&self, cx) -> Option<FolderId>`: 고른 행이 폴더면 그 폴더, 연결·트리 행이면 그 연결의 폴더, 그 밖은 `None`.
  - 아래 `편집`·`삭제` 버튼은 폴더 행에서 이름 바꾸기·지우기다. `연결`은 폴더 행에서 꺼진다.
  - 옮긴 뒤 옮겨 간 폴더를 `reveal_folder`하고 옮긴 행을 고른다.

- [ ] **1. 실패하는 테스트 작성**(헤드리스, `main_view/tests/folders.rs`)
  - `new_folder_is_saved_in_selected_folder`(폴더 행을 고르고 `+ 폴더` → 이름 `서울` 저장 → 파일에 `parent`가 그 폴더)
  - `new_folder_at_root_without_selection`
  - `folder_dialog_refuses_empty_and_taken_names`(대화상자가 닫히지 않고 오류 글, 파일 그대로)
  - `rename_folder_keeps_contents`
  - `delete_folder_moves_contents_up`(확인 창 글에 수와 옮겨 갈 곳, 지운 뒤 연결은 남고 위 폴더로)
  - `move_connection_by_menu_reveals_target`(접힌 폴더로 옮기면 그 폴더가 펼쳐지고 옮긴 연결이 골라짐, 파일에 `folder`)
  - `move_folder_menu_excludes_itself_and_below`(메뉴 항목을 모델 함수로 확인)
  - `new_connection_goes_to_selected_folder`(폴더 안 연결을 고르고 `+ 새 연결` → 저장 → 같은 폴더)
  - `edit_keeps_folder`(폴더 안 연결을 편집 대화상자로 이름만 바꿔 저장 → 같은 폴더)
  - `folder_buttons_follow_selection`(폴더 행에서 `연결` 꺼짐, `편집`·`삭제` 켜짐)
  - 대화상자 글과 버튼은 테스트가 접근성 이름으로 찾을 수 있게 `id`를 둔다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app folders` — 새 함수가 없어 컴파일 오류.
- [ ] **3. 구현**: 위 인터페이스대로. GPUI Kit 하위 메뉴(`PopupMenu::submenu`)가 키보드로 열리지 않거나 접근성 이름으로 누를 수 없으면 옮기기를 폴더 목록 대화상자로 바꾸고 보고서에 적는다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app folders` 통과.
- [ ] **5. 전체 확인**: fmt, clippy(작업 공간과 `--features frame-probe`), `cargo test --workspace`
- [ ] **6. 변이 확인**: 새 연결 자리, 지우기의 위로 옮기기, 옮긴 뒤 펼치기, 편집의 폴더 유지를 하나씩 망가뜨려 본다.
- [ ] **7. 단계 보고서**: `mydocs/working/task_73_stage3.md`
- [ ] **8. 커밋**: `Task #73: 3단계 - 폴더 다루기`

---

## 4단계: 측정, 확인, 문서, 최종 검토

**파일**
- 수정: `scripts/check_ime.ps1`(대상 `폴더 이름`), `mydocs/manual/ime_checklist.md`, `mydocs/tech/architecture.md`, `mydocs/tech/roadmap.md`
- 생성: 캡처용 형식 7 씨앗(스크래치 폴더)

- [ ] **1. 한글 입력**: `check_ime.ps1`에 `폴더 이름`을 더한다. `+ 폴더`로 대화상자를 열고 C1~C8을 본다. C3은 Enter로 저장해 `한글` 폴더 행이 생기는지 본다. 자식 세션에서 돌린다(`run_in_child.ps1`).
- [ ] **2. 화면 캡처**: 중첩 폴더, 접힌 폴더의 `열림 N`, 폴더 메뉴와 옮기기 하위 메뉴, 지우기 확인 창, 폴더 대화상자 오류 글을 찍어 본다.
- [ ] **3. 측정**: 실행 파일 크기, 콜드 스타트와 대기 메모리를 자식 세션에서 main과 번갈아 잰다(폴더가 있는 형식 7 파일과 main용 형식 6 파일, 연결 수 같게).
- [ ] **4. 문서**: `architecture.md` "연결 저장"(형식 7 예시, 폴더 규칙, 배치를 `ConnectionList`에 둔 이유)과 패널 행(폴더 깊이, 펼침 보존), `roadmap.md`의 #73 메모, `ime_checklist.md`의 대상 칸.
- [ ] **5. 최종 검토**: 서브에이전트에게 브랜치 전체 검토를 맡기고, 나온 결함을 고치고 변이로 확인한다.
- [ ] **6. 전체 확인**: fmt, clippy(작업 공간과 `--features frame-probe`), `cargo test --workspace`
- [ ] **7. 단계 보고서**: `mydocs/working/task_73_stage4.md`
- [ ] **8. 커밋**: `Task #73: 4단계 - 측정, 문서, 최종 검토`

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `mydocs/report/task_73_report.md`(후속 제안: 끌어 놓기, 다시 열 때 펼침 되살리기를 #85에)
- [ ] **2. 커밋**: `Task #73: 최종 보고서`
- [ ] **3. G4**: 이어서 진행 지시로 진행한다(push와 PR 생성 포함).
- [ ] **4. push와 PR 생성**: PR 템플릿을 따르고 `closes #73`으로 끝낸다.
- [ ] **5. G5**: 작업지시자의 지시("계속 머지를 해가면서")로 PR의 CI가 통과하면 머지한다.
- [ ] **6. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
