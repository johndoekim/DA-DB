# Task #50 구현계획서: SQL 보존과 파일 열기·저장

| 항목 | 값 |
|---|---|
| 이슈 | #50 |
| 브랜치 | `task/50-sql-persist-file` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_50.md](task_50.md) |
| 작성일 | 2026-12-04 |
| 승인 | 2026-12-04 (G2, 실행 방식: 이 세션에서 직접 실행, 끝에 새 검토자) |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).

**목표:** 에디터 내용을 설정 폴더의 작업 공간 파일에 보존해 다시 열면 되살리고, SQL 파일을 열고 저장하며, 내용이 사라질 때 묻는다.

**구성**
- 1단계: 작업 공간 파일(`dadb-config`)과 SQL 파일 읽기·쓰기(app의 순수 로직), 큰 글 한도 재기
- 2단계: 보존과 되살리기(app)
- 3단계: 파일 열기·저장과 묻기(app)
- 4단계: 한글 입력 확인, 화면 캡처, 콜드 스타트·대기 메모리, 문서

## 공통 제약

- Rust stable, edition 2024. **새 의존성 없음.** 잠금은 표준 라이브러리 `File::try_lock`을 쓴다.
- 크레이트 경계(CLAUDE.md 5절)
  - 설정 폴더의 작업 공간 파일은 `dadb-config`만 읽고 쓴다.
  - 사용자가 고른 SQL 파일은 app이 읽고 쓴다(CSV 내보내기와 같다). 바이트 ↔ 글 변환은 순수 함수로 둔다.
  - 파일 I/O는 모두 `dadb-io` 스레드(`IoWorker`)에서 한다. UI 스레드에서 하지 않는다.
- **고정값**

  | 항목 | 값 |
  |---|---|
  | 작업 공간 폴더 | 설정 폴더 아래 `editor` (`WORKSPACE_DIR`) |
  | 목록 파일 | `workspace.toml` (`WORKSPACE_FILE`), 형식 버전 1 (`WORKSPACE_VERSION`) |
  | 내용 파일 | `tab-{id}.sql`. 이번에는 id 1 하나 |
  | 잠금 파일 | `workspace.lock` (`LOCK_FILE`) |
  | 저장 지연 | 마지막 변경 뒤 1초 (`SAVE_DELAY`) |
  | 되살리기 한도 | 2초 (`RESTORE_TIMEOUT`) |
  | 열기 크기 한도 | 1단계에서 재서 정한다 (`OPEN_LIMIT_BYTES`) |
  | 새 파일 줄바꿈 | Windows CRLF, 그 밖 LF (`LineEnding::platform_default`) |
  | 단축키 | 새로 `ctrl-n`, 열기 `ctrl-o`, 저장 `ctrl-s`, 다른 이름으로 `ctrl-shift-s`. macOS는 `cmd-` (gpui_guide: `secondary-`를 쓰지 않는다) |
  | 에디터 위 줄 | 파일 이름 라벨 id `editor-file`(없으면 "저장하지 않은 SQL", 바뀌었으면 끝에 ` ●`), 버튼 `file-new` "새로", `file-open` "열기", `file-save` "저장", `file-save-as` "다른 이름으로". 버튼 접근성 이름은 글자와 같다 |
  | 창 제목 | `{파일 이름}{ ●} - DA-DB`. 파일이 없으면 `DA-DB` |
  | 묻는 창 | 제목 "저장하지 않은 변경", 버튼 `unsaved-save` "저장", `unsaved-discard` "저장 안 함", `unsaved-cancel` "취소". Enter로 확인되지 않는다(#20 창과 같다) |

- **작업 공간 형식**(`workspace.toml`)

  ```toml
  version = 1

  [[tabs]]
  id = 1
  file = 'C:\Users\me\쿼리 모음\report.sql'   # 파일에 연결되지 않았으면 칸이 없다
  modified = true                             # 내용이 파일과 다르다. 파일이 없으면 false
  cursor = 120                                # 커서 바이트 위치
  ```

  - 모르는 칸이 있거나 더 높은 버전이면 읽지 않는다. 그 실행에서는 작업 공간 파일을 덮어쓰지 않는다(연결 목록과 같다).
  - 저장 순서는 내용 파일 → 목록 파일이다. 둘 다 임시 파일에 다 쓴 뒤 이름을 바꾼다.
  - 되살리기: 파일에 연결되어 있고 `modified = false`면 그 파일을 다시 읽는다. 아니면 내용 파일을 쓴다.
- 코드 규칙은 CLAUDE.md 8절과 [Rust 스타일](../manual/rust_style.md)을 따른다.
  - 라이브러리 크레이트는 `thiserror`, app은 `anyhow`
  - 테스트 밖에서 `unwrap()`을 쓰지 않는다. lint 예외는 `#[expect(lint, reason = "...")]`
  - 상태는 `bool` 대신 enum으로 둔다. 상태 `match`에 `_` 갈래를 두지 않는다
- **단계마다 커밋 전**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령))를 실행한다.
- 커밋 메시지: `Task #50: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 같은 커밋에 넣는다.

## 검토 시 주의할 점

1. **되살리기 전에 저장이 돌아 보존한 내용을 지우는 경우.** 읽지 못한 실행, 늦은 실행, 다른 앱이 잠근 실행에서 저장하면 안 된다. → 2단계 `unreadable_workspace_is_not_overwritten`, `slow_restore_gives_up_and_keeps_files`, `second_instance_does_not_persist`
2. **창이 닫히는 사이 마지막 입력을 잃는 경우.** 저장 지연(1초) 안에 창을 닫으면 그 몫이 써지기 전에 끝나면 안 된다. → 2단계 `closing_saves_pending_text`
3. **한글·공백이 든 Windows 경로.** TOML에 그대로 쓰고 읽혀야 한다. → 1단계 `workspace_round_trips_tab_fields`
4. **사용자 파일의 바이트가 말없이 바뀌는 경우.** CRLF, BOM이 있던 파일을 열고 저장하면 그대로여야 한다. → 1단계 `encode_restores_crlf_and_bom`, 3단계 `save_writes_crlf_back`
5. **포커스가 에디터 밖일 때 단축키.** 결과 표나 연결 패널에 포커스가 있어도 Ctrl+S가 저장해야 한다. 대화상자 안에서는 듣지 않아야 한다. → 3단계 `ctrl_s_from_results_saves`, `ctrl_n_in_connection_dialog_does_nothing`

---

## 1단계: 작업 공간 파일과 SQL 파일 읽기·쓰기

**파일**
- 생성: `crates/config/src/workspace.rs`, `crates/app/src/sql_file.rs`
- 수정: `crates/config/src/lib.rs`(내보내기), `crates/app/src/main.rs`(모듈), `crates/app/src/sql_editor.rs`(측정용 무시 테스트)

### 1-1. 작업 공간 파일 (`dadb-config`)

- [ ] **실패하는 테스트 작성**(`workspace.rs`의 `#[cfg(test)]`)
  - `workspace_round_trips_tab_fields`: 탭 하나(`file = C:\Users\me\쿼리 모음\report.sql`, `modified = true`, `cursor = 120`)를 `render_workspace`한 글을 `parse_workspace`하면 같은 값이다
  - `untitled_tab_has_no_file_field`: `file = None`을 그린 글에 `file`이 없고, 다시 읽으면 `None`이다
  - `newer_version_is_refused`: `version = 2` → `WorkspaceError::NewerVersion { found: 2 }`
  - `unknown_field_is_refused`: 탭에 `color = 1` → `WorkspaceError::Format(_)`
  - `missing_workspace_is_none`: 빈 임시 폴더 → `load_workspace`가 `Ok(None)`
  - `save_then_load_returns_text`: 글 `"SELECT '가';\r\n"`을 저장하고 읽으면 바이트까지 같다. 폴더에 `.tmp`가 남지 않는다
  - `second_lock_is_held`: 같은 폴더에 `lock_workspace`를 두 번 부르면 두 번째가 `Err(LockError::Held)`다
  - `lock_is_released_on_drop`: 첫 잠금을 버리면 다시 잡힌다
- [ ] **실패 확인**: `cargo test -p dadb-config workspace` → `workspace` 모듈이 없다는 컴파일 오류
- [ ] **구현**
  - `pub struct TabId(pub u32)`, `pub struct SavedTab { pub id: TabId, pub file: Option<PathBuf>, pub modified: bool, pub cursor: usize }`
  - `pub struct SavedWorkspace { pub tabs: Vec<SavedTab> }`, `pub struct LoadedTab { pub tab: SavedTab, pub text: String }`
  - `pub fn parse_workspace(text: &str) -> Result<SavedWorkspace, WorkspaceError>`, `pub fn render_workspace(workspace: &SavedWorkspace) -> String`
  - `pub fn load_workspace(config_dir: &Path) -> Result<Option<Vec<LoadedTab>>, WorkspaceError>`: 목록이 없으면 `None`. 내용 파일이 없는 탭은 빈 글
  - `pub fn save_workspace(config_dir: &Path, workspace: &SavedWorkspace, texts: &[(TabId, &str)]) -> Result<(), WorkspaceError>`: 공통 제약의 순서와 방식. 임시 파일 이름은 연결 목록처럼 프로세스 id를 붙인다(`file.rs`의 `write_synced`, 이름 바꾸기 방식을 같이 쓴다)
  - `pub struct WorkspaceLock`(잠금 파일 핸들을 들고 있다), `pub fn lock_workspace(config_dir: &Path) -> Result<WorkspaceLock, LockError>`. `LockError::Held`, `LockError::Io(io::Error)`
  - `WorkspaceError`: `Io`, `Syntax(String)`, `NewerVersion { found: i64 }`, `Format(String)`. 문구는 연결 목록 `LoadError`와 맞춘다
- [ ] **통과 확인**: 같은 명령 → 8개 통과

### 1-2. SQL 파일 읽기·쓰기 (app `sql_file.rs`)

- [ ] **실패하는 테스트 작성**
  - `bom_is_removed_and_remembered`: `EF BB BF` + `SELECT 1;` → 글 `SELECT 1;`, `format.bom == true`
  - `crlf_is_normalized_and_remembered`: `"a\r\nb\r\n"` → `"a\nb\n"`, `LineEnding::Crlf`
  - `lf_file_stays_lf`: `"a\nb"` → `LineEnding::Lf`
  - `invalid_utf8_is_refused`: `[0xB0, 0xA1]`(CP949 "가") → `OpenError::NotUtf8`
  - `encode_restores_crlf_and_bom`: 위 BOM·CRLF 파일을 `decode` 뒤 `encode`하면 처음 바이트와 같다
  - `too_large_file_is_refused`: 한도 4바이트로 10바이트 파일을 `read_sql_file` → `OpenError::TooLarge { bytes: 10, limit: 4 }`
  - `write_replaces_file_and_leaves_no_temp`: 있는 파일에 `write_sql_file` 뒤 읽으면 새 글이고, 폴더에 `.tmp`가 없다
- [ ] **실패 확인**: `cargo test -p dadb-app sql_file` → 모듈이 없다는 컴파일 오류
- [ ] **구현**
  - `pub enum LineEnding { Lf, Crlf }`, `pub const fn platform_default() -> LineEnding`
  - `pub struct FileFormat { pub line_ending: LineEnding, pub bom: bool }`, `impl Default`(플랫폼 줄바꿈, BOM 없음)
  - `pub struct SqlText { pub text: String, pub format: FileFormat }`
  - `pub fn decode(bytes: &[u8]) -> Result<SqlText, OpenError>`: `\r\n`이 하나라도 있으면 CRLF로 보고 모두 `\n`으로 바꾼다
  - `pub fn encode(text: &str, format: FileFormat) -> Vec<u8>`
  - `pub fn read_sql_file(path: &Path, limit: u64) -> Result<SqlText, OpenError>`: 크기는 읽기 전에 메타데이터로 본다
  - `pub fn write_sql_file(path: &Path, text: &str, format: FileFormat) -> io::Result<()>`: 같은 폴더 임시 파일(`{이름}.{pid}.tmp`)에 다 쓴 뒤 이름을 바꾼다
  - `pub enum OpenError { Io(io::Error), NotUtf8, TooLarge { bytes: u64, limit: u64 } }`. app은 `thiserror`를 의존하지 않으므로 `Display`를 직접 구현한다. 문구: `NotUtf8` → "UTF-8 파일만 열 수 있다", `TooLarge` → "파일이 너무 크다({bytes} > {limit} 바이트)"
- [ ] **통과 확인**: 같은 명령 → 7개 통과

### 1-3. 큰 글 한도 재기

- [ ] `sql_editor.rs` 테스트에 `#[ignore]` 테스트 `large_sql_set_value_time`을 둔다. 1, 5, 10, 20 MB SQL(같은 `INSERT` 줄 반복)을 `set_text`로 넣고 걸린 시간과 그 뒤 한 번 그리는 시간을 출력한다.
- [ ] `cargo test -p dadb-app --release -- --ignored large_sql_set_value_time --nocapture`
- [ ] **정하기**: 넣기와 그리기가 합쳐 300 ms 이하인 가장 큰 크기를 `OPEN_LIMIT_BYTES`로 둔다(1 MB보다 작으면 1 MB로 두고 보고한다). 값과 근거를 보고서와 상수 주석에 적는다.

### 1-4. 마무리

- [ ] 공통 제약의 3개 명령
- [ ] **단계 보고서** `mydocs/working/task_50_stage1.md`(재 본 값과 정한 한도 포함)
- [ ] **커밋**: `Task #50: 1단계 - 작업 공간 파일과 SQL 파일 읽기·쓰기`
- [ ] **G3 게이트에서 멈추고 승인을 요청한다.**

---

## 2단계: 보존과 되살리기

**파일**
- 생성: `crates/app/src/sql_workspace.rs`
- 수정: `crates/app/src/main_view.rs`, `crates/app/src/connection_store.rs`, `crates/app/src/sql_editor.rs`, `crates/app/src/main.rs`
- 테스트: `sql_workspace.rs`와 `main_view.rs`의 테스트

### 2-1. `IoWorker` 나눠 쓰기

- [ ] `ConnectionStore::new(dir, keychain, io: Option<Arc<IoWorker>>, cx)`로 바꾼다. `MainView::new`에서 `IoWorker::start()`를 한 번 하고 둘(연결 목록, 작업 공간)에 나눠 준다. 띄우지 못하면 둘 다 `None`(지금의 "작업 스레드를 띄우지 못했다"와 같은 문구).
- [ ] 기존 연결 목록 테스트가 그대로 통과한다(동작이 바뀌지 않는 리팩터링이라 새 테스트는 없다).

### 2-2. 작업 공간 모델 (`sql_workspace.rs`)

- [ ] **실패하는 테스트 작성**(헤드리스, 임시 설정 폴더)
  - `restores_saved_text_and_cursor`: `save_workspace`로 `"SELECT 1;\nSELECT 2;"`, 커서 10을 써 두고 화면을 띄우면, 다 읽은 뒤 에디터 글과 커서가 같고 에디터에 포커스가 있다
  - `editor_is_locked_until_restored`: 띄운 직후 `SqlEditor::is_locked()`가 참이고, 다 읽은 뒤 거짓이다
  - `undo_after_restore_keeps_text`: 되살린 뒤 Ctrl+Z를 눌러도 글이 그대로다(빈 에디터로 돌아가지 않는다)
  - `restore_reads_clean_file_from_disk`: 탭이 파일(`a.sql`)에 연결되고 `modified = false`면, 내용 파일이 아니라 `a.sql`의 지금 글을 넣는다
  - `saves_after_typing_stops`: 글을 치고 테스트 시계를 1초 넘기면 `load_workspace`의 글이 친 글이다
  - `does_not_save_while_typing`: 치고 0.5초, 다시 치고 0.5초 → 작업 공간 파일이 없다. 1초 더 → 있다
  - `unreadable_workspace_is_not_overwritten`: 문법이 틀린 `workspace.toml`을 두고 띄우고, 친 뒤 1초 넘겨도 파일 바이트가 그대로다. 에디터 위 줄에 "이전 SQL을 불러오지 못했다"가 보인다
  - `slow_restore_gives_up_and_keeps_files`: 같은 `IoWorker`에 3초 걸리는 일을 먼저 넣고 띄운다. 2초 뒤 빈 에디터로 풀리고, 친 뒤 1초 넘겨도 작업 공간 파일이 그대로다
  - `second_instance_does_not_persist`: 테스트가 `lock_workspace`로 잠가 두고 띄우면, 친 뒤 1초 넘겨도 파일이 없고 에디터 위 줄에 "다른 DA-DB 창이 SQL 보존을 쓰고 있다"가 보인다
  - `closing_saves_pending_text`: 치고 바로 창을 닫으면(저장 지연 전), 창이 닫힌 뒤 작업 공간에 친 글이 있다
- [ ] **실패 확인**: `cargo test -p dadb-app sql_workspace` → `SqlWorkspace`가 없다는 컴파일 오류
- [ ] **구현**
  - `pub enum Persistence { Restoring, Active, Off(OffReason) }`, `pub enum OffReason { NoConfigDir, Held, Unreadable(String), TimedOut }`
  - `pub struct TabFile { pub path: Option<PathBuf>, pub format: FileFormat, pub modified: bool }`
  - `pub struct SqlWorkspace`. `new(config_dir: Option<PathBuf>, io: Option<Arc<IoWorker>>, editor: WeakEntity<SqlEditor>, cx)`가 되살리기를 시작한다. `dadb-io`의 일 하나가 잠금 → `load_workspace` → (깨끗한 파일이면) `read_sql_file`을 하고, `RESTORE_TIMEOUT` 타이머와 먼저 끝나는 쪽을 받는다.
  - 되살리면 `SqlEditor::restore(text, cursor)`(`set_value`라 되돌리기 기록이 비고 `Change`가 오지 않는다)와 `unlock`·포커스를 한다.
  - `pub fn edited(&mut self, cx)`: 파일에 연결되어 있으면 `modified = true`. 저장 작업을 `SAVE_DELAY` 뒤로 다시 건다(앞 작업을 버린다). `Active`가 아니면 걸지 않는다.
  - `pub fn flush(&mut self, cx) -> Task<()>`: 걸린 저장이 있으면 바로 쓴다.
  - `pub fn is_settled(&self) -> bool`(`Restoring`이 아니다), `pub fn persistence(&self) -> &Persistence`, `pub fn tab(&self) -> &TabFile`
  - `SqlEditor`: `pub struct Edited;`를 내보내고(`InputEvent::Change`에서), `pub fn restore(&self, text: &str, cursor: usize, window, cx)`, `pub fn set_locked(&mut self, locked: bool, cx)`, `pub fn is_locked(&self) -> bool`. 그리기에서 `Editor::new(..).disabled(locked)`(gpui_guide: 상태가 아니라 요소에 넘긴다)
  - `MainView`
    - 에디터를 잠근 채 시작하고 작업 공간을 만든다. `Edited`를 받아 `edited`를 부른다.
    - `should_close`: 걸린 저장이 있으면 `false`를 돌려주고 `flush` 뒤 코드로 닫는다(`begin_close`와 같은 길).
    - `on_app_quit`: `flush`를 기다린다(200 ms 안).
    - 에디터 위 줄에 `Off(Unreadable|Held|TimedOut)` 문구를 보인다(3단계에서 파일 이름과 함께 꾸민다).
    - `schedule_ready_record`(콜드 스타트 끝점)는 `is_settled()`도 기다린다.
- [ ] **통과 확인**: `cargo test -p dadb-app sql_workspace`와 `cargo test -p dadb-app main_view` → 새 테스트 10개와 기존 테스트 통과

### 2-3. 마무리

- [ ] 공통 제약의 3개 명령
- [ ] **실제 앱 확인**(자식 세션, 약 1분): `cargo build --release -p dadb-app` 뒤 임시 설정 폴더로 띄워 글을 넣고 닫은 다음 다시 띄워 찍는다. 화면 확인용 짧은 스크립트를 스크래치에 써서 `run_in_child.ps1`로 보낸다. 쓴 방법은 보고서에 남긴다.
- [ ] **단계 보고서** `mydocs/working/task_50_stage2.md`
- [ ] **커밋**: `Task #50: 2단계 - 보존과 되살리기`
- [ ] **G3 게이트에서 멈추고 승인을 요청한다.**

---

## 3단계: 파일 열기·저장과 묻기

**파일**
- 수정: `crates/app/src/sql_workspace.rs`, `crates/app/src/main_view.rs`, `crates/app/src/confirm_dialog.rs`
- 테스트: `sql_workspace.rs`, `main_view.rs`의 테스트

### 3-1. 묻는 때 (순수 로직)

- [ ] **실패하는 테스트 작성**(`sql_workspace.rs`)
  - `untitled_empty_discards_without_asking`, `untitled_text_asks_before_discard`
  - `clean_file_discards_without_asking`, `modified_file_asks_before_discard`
  - `close_asks_only_for_modified_file`: 파일 + 바뀜만 묻고, 파일 없는 글은 비어 있지 않아도 묻지 않는다
- [ ] **실패 확인**: `cargo test -p dadb-app sql_workspace` → 함수가 없다는 컴파일 오류
- [ ] **구현**: `pub fn discard_needs_confirm(tab: &TabFile, text_is_empty: bool) -> bool`, `pub fn close_needs_confirm(tab: &TabFile) -> bool`
- [ ] **통과 확인**: 같은 명령

### 3-2. 동작과 화면

- [ ] **실패하는 테스트 작성**(`main_view.rs` 헤드리스)
  - `open_reads_file_into_editor`: Ctrl+O → `did_prompt_for_paths`, `simulate_path_prompt_response`로 `"SELECT 1;\r\n"` 파일을 주면 에디터 글이 `"SELECT 1;\n"`, `editor-file` 라벨이 파일 이름(● 없음)
  - `save_writes_crlf_back`: 위 파일을 열고 글을 친 뒤(라벨에 ●) Ctrl+S → 파일 바이트에 `\r\n`이 있고 라벨의 ●가 사라진다
  - `save_untitled_asks_for_path`: 파일 없는 글에서 Ctrl+S → `did_prompt_for_new_path`, 고른 경로에 글이 써지고 라벨이 그 이름이 된다
  - `open_over_modified_file_asks`: 바뀐 파일에서 Ctrl+O → `unsaved-save` 버튼이 있는 창이 뜬다. `unsaved-cancel`을 누르면 글이 그대로고 파일 창이 뜨지 않는다
  - `discard_then_open_replaces_text`: 같은 상황에서 `unsaved-discard` → 파일 창 → 고른 파일 글이 들어간다
  - `new_after_untitled_text_asks`: 파일 없는 글이 있을 때 Ctrl+N → 묻는 창. `unsaved-discard` → 빈 에디터, 라벨 "저장하지 않은 SQL"
  - `non_utf8_file_is_refused`: `[0xB0, 0xA1]` 파일을 열면 에디터 글이 그대로고 에디터 위 줄에 "UTF-8 파일만 열 수 있다"가 보인다
  - `closing_modified_file_asks_and_cancel_keeps_window`: 바뀐 파일에서 창 닫기 → 묻는 창, `unsaved-cancel` → 창이 남는다
  - `close_discard_reopens_saved_file_next_time`: `unsaved-discard`로 닫은 뒤 같은 설정 폴더로 다시 띄우면 파일의 저장된 글이 들어가고 ●가 없다
  - `ctrl_s_from_results_saves`: 결과 표에 포커스가 있을 때 Ctrl+S → 저장(파일 없는 글이면 파일 창)
  - `ctrl_n_in_connection_dialog_does_nothing`: 연결 대화상자 입력란에서 Ctrl+N → 에디터 글과 묻는 창 모두 그대로
- [ ] **실패 확인**: `cargo test -p dadb-app main_view` → 동작(`OpenSql` 등)이 없다는 컴파일 오류
- [ ] **구현**
  - 동작 `NewSql`, `OpenSql`, `SaveSql`, `SaveSqlAs`(`gpui_kit::actions!`). `MainView` 그리기의 맨 바깥에 `key_context("MainView")`를 두고 공통 제약의 키를 묶는다. 대화상자는 창 위 층이라 이 문맥 밖이다(테스트로 확인한다).
  - `SqlWorkspace`
    - `open(path)`: `read_sql_file(path, OPEN_LIMIT_BYTES)`를 `dadb-io`에서. 성공하면 에디터 `restore(text, 0)`, 탭을 그 파일(`modified = false`)로, 작업 공간 저장
    - `save()`: 파일이 없으면 `save_as()`. 있으면 `write_sql_file`. 성공하면 `modified = false`, 작업 공간 저장
    - `save_as(path)`: 쓰고 탭을 그 경로로 바꾼다. 형식은 지금 것을 지킨다(새 글이면 기본값)
    - `new_untitled()`: 빈 글, 파일 없음
    - 실패 문구는 에디터 위 줄에 보이고, 다음 성공한 동작에서 지운다
  - 파일 창: 열기는 `prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None })`. 저장은 `prompt_for_new_path(폴더, 이름)`. 폴더는 지금 파일의 폴더, 없으면 이번 실행에서 마지막으로 쓴 폴더, 그것도 없으면 홈 폴더(`std::env::home_dir`. CSV 내보내기와 같고 새 의존성이 없다). 이름은 지금 파일 이름, 없으면 `query.sql`
  - `confirm_dialog.rs`: `pub fn open_unsaved_confirm(window, cx, name: &str, on_save: OnConfirm, on_discard: OnConfirm)`. 공통 제약의 제목과 버튼
  - 닫기 흐름(`should_close`): `close_needs_confirm`이면 먼저 묻는다. 저장 → 저장이 끝나면 다음 확인으로, 저장 안 함 → 작업 공간에 `modified = false`로 쓰고 다음 확인으로, 취소 → 멈춤. 다음 확인은 지금의 실행 중인 쿼리 흐름이다. 확인을 차례로 거는 작은 함수로 묶어 #35가 이어 붙일 수 있게 한다.
  - 에디터 위 줄(공통 제약)과 창 제목. 창 제목은 탭이 바뀔 때만 `window.set_window_title`로 바꾼다(매 프레임 부르지 않는다).
- [ ] **통과 확인**: `cargo test -p dadb-app main_view`, `cargo test -p dadb-app sql_workspace`

### 3-3. 마무리

- [ ] 공통 제약의 3개 명령
- [ ] **화면 확인**(자식 세션): `capture_app.ps1 -Name editor-bar`, `-Invoke '새로' -Name new`. 찍은 화면에서 에디터 위 줄과 창 제목(`elements.txt`)을 본다.
- [ ] **단계 보고서** `mydocs/working/task_50_stage3.md`
- [ ] **커밋**: `Task #50: 3단계 - 파일 열기·저장과 묻기`
- [ ] **G3 게이트에서 멈추고 승인을 요청한다.**

---

## 4단계: 확인, 측정, 문서

- [ ] **한글 입력 확인**(자식 세션, 약 5분): `pwsh scripts/run_in_child.ps1 scripts/check_ime.ps1`. 모든 대상 × 케이스 통과. 캡처로 1·5번을 본다([IME 체크리스트](../manual/ime_checklist.md)).
- [ ] **콜드 스타트, 대기 메모리**(원래 세션, PC를 쓰지 않는 약 8분. 미리 작업지시자에게 알린다)
  - `main`과 이 브랜치의 배포 빌드를 `target/measure/`에 따로 복사한다.
  - 콜드 스타트: `measure_startup.ps1 -Exe <main>`, `-Exe <branch>`를 두 번씩 번갈아(각 10회)
  - 대기 메모리: `measure_memory.ps1 -Connect … -Container dadb-measure -Exe …`를 하나씩 번갈아(각 5회)
  - 판정: 콜드 스타트 중앙값 1초 미만, Private Bytes 중앙값 150 MB 미만. 넘으면 멈추고 보고한다.
  - 실행 파일 크기를 적는다.
- [ ] **문서**
  - [GPUI 가이드](../manual/gpui_guide.md): `EditorState::set_value`(되돌리기 기록을 비우고 `Change`를 보내지 않는다), 에디터 잠그기(`Editor::disabled`), 파일 창(`prompt_for_paths`, 헤드리스 `simulate_path_prompt_response`), 창 제목
  - [아키텍처](../tech/architecture.md): 작업 공간 파일과 `dadb-config`의 몫, `IoWorker`를 나눠 쓰는 것
  - [성능 측정](../manual/perf_measurement.md) 3절: 콜드 스타트 끝점이 되살리기 뒤라는 것
  - [로드맵](../tech/roadmap.md): #50 결과 한 줄
  - `mydocs/README.md`: 고친 문서의 날짜
- [ ] C1~C4, 공통 제약의 3개 명령
- [ ] **단계 보고서** `mydocs/working/task_50_stage4.md`
- [ ] **커밋**: `Task #50: 4단계 - 확인, 측정, 문서`
- [ ] **G3 게이트에서 멈추고 승인을 요청한다.**

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 브랜치 전체를 새 검토자(가장 좋은 모델)에게 맡긴다. Critical과 Important는 테스트로 고치고, Minor는 보고서에 남긴다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_50_report.md`
- [ ] **3. 커밋**: `Task #50: 최종 보고서`
- [ ] **4. G4 게이트에서 멈추고 승인을 요청한다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **5. push와 PR 생성**: PR 템플릿을 따르고 `closes #50`으로 끝낸다. 콜드 스타트·대기 메모리·실행 파일 크기를 적고, 스크롤과 쿼리 취소를 재지 않은 이유를 한 줄씩 적는다.
- [ ] **6. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **7. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
