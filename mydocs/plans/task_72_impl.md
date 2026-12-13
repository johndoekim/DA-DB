# Task #72 구현계획서: 연결·키체인·TLS·SSH 다듬기

| 항목 | 값 |
|---|---|
| 이슈 | #72 |
| 브랜치 | `task/72-connection-polish` |
| 마일스톤 | P2 |
| 수행계획서 | [task_72.md](task_72.md) |
| 작성일 | 2026-12-13 |
| 승인 | 2026-12-12 작업지시자의 이어서 진행 지시로 진행한다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외). 이 작업은 예외(이어서 진행 지시)로 단계 보고서를 쓰고 커밋한 뒤 다음 단계로 간다.

**목표:** P1에서 미룬 연결·키체인·TLS·SSH 결함 21개(수행계획서 1절 표)를 고친다.

## 공통 제약

- 비밀값은 로그, 에러 글, 테스트 출력에 넣지 않는다. 새 에러 글에도 비밀번호를 넣지 않는다(경로와 개수만).
- 키체인은 config 크레이트(`Keychain`)로만 다룬다. 파일·키체인 일은 dadb-io 작업 스레드에서 한다(UI 스레드 I/O 없음).
- 테스트 밖에서 `unwrap()`을 쓰지 않는다. 잠금 독(poison)은 실패로 다룬다.
- 상태는 `bool` 대신 열거형으로 든다(`PasswordStorage`, 새 확인란 상태).
- 새 의존성은 `zeroize`(이미 `Cargo.lock`의 1.9.2, core의 직접 의존성으로 `alloc` 기능만)뿐이다.
- 테스트에서 절대 경로는 플랫폼마다 다르게 만든다(Linux CI에서 `C:\…`는 상대 경로다). config 테스트 도우미 `abs(name: &str) -> PathBuf`(Windows `C:\dadb\{name}`, 그 밖 `/dadb/{name}`)를 둔다.
- 사용자 글은 지금 말투(평서형 "…다")를 따른다.

## 검토 시 주의할 점

- **연달아 줄 선 저장**: 저장 20번을 빠르게 줄 세워도 "다른 곳에서 바뀌었다"가 나오지 않아야 한다. 지금 `rapid_edits_leave_last_state_in_file`이 지킨다(1단계).
- **남긴 키체인 일과 연결**: 파일 저장이 실패한 뒤 연결하면 남긴 일의 값(새 비밀번호, 지운 항목)으로 연결해야 한다(1단계 `connect_after_failed_save_uses_pending_password`).
- **손으로 고친 파일의 `~`·따옴표·빈 값**: 읽기가 실패하지 않고, 연결할 때만 상대 경로를 거절한다(3단계 config 테스트).
- **SSH 인증 방식을 오가기**: 비밀번호를 친 뒤 키로 바꾸고 다시 비밀번호로 돌아오면 각 칸의 값이 남는다. 저장은 지금 방식의 칸만 쓴다(2단계).
- **철회된 키만 있는 `known_hosts`**: 처음 보는 키로 묻지 않고 거절한다(4단계).

---

## 1단계: 연결 파일과 키체인 (18-10, 18-11, 18-17, 18-23, 18-18, 18-20)

**파일**
- 수정: `crates/config/src/file.rs`(새 `StoredConnections`, `SaveError::Changed`), `crates/config/src/keychain.rs`(계속 실패 주입), `crates/config/src/lib.rs`(다시 내보내기)
- 수정: `crates/app/src/connection_store.rs`(작업 쪽 상태, 남긴 키체인 일, 18-11), `crates/app/src/main.rs`(18-20)
- 수정: `Cargo.toml`(`windows-native-keyring-store = { version = "1", default-features = false }`)
- 테스트: `crates/config/src/file.rs` 테스트, `crates/config/src/keychain.rs` 테스트, `crates/app/src/main_view.rs` 테스트 모듈(연결 저장 테스트 곁)

**인터페이스**
- config
  - `pub struct StoredConnections` (디렉터리와 마지막으로 읽거나 쓴 내용 `Option<Vec<u8>>`, 없던 파일은 `None`)
  - `StoredConnections::load(dir: PathBuf) -> Result<(StoredConnections, Vec<ConnectionProfile>), LoadError>`
  - `StoredConnections::save(&mut self, profiles: &[ConnectionProfile]) -> Result<(), SaveError>`: 지금 파일을 읽어 기억한 내용과 다르면 `SaveError::Changed`, 같으면 지금처럼 임시 파일에 쓰고 이름을 바꾼 뒤 쓴 내용을 기억한다.
  - `SaveError::Changed`(`#[error("다른 곳에서 파일이 바뀌었다")]`)
  - `Keychain::fail_always(&self, id: ConnectionId, kind: SecretKind)`, `Keychain::stop_failing(&self, id, kind)`(`test-support`). 켜 두면 그 항목의 읽기·쓰기·지우기가 모두 `KeychainError`(접근 실패)다. 지금 `fail_next`는 그대로 둔다.
- app
  - `connection_store.rs`의 작업 쪽 상태 `struct DiskState { file: Option<StoredConnections>, pending: Vec<SecretJob> }`, `Arc<Mutex<DiskState>>`를 모든 작업에 넘긴다. 읽기 작업이 `file`을 채운다.
  - `struct SecretJob { id: ConnectionId, changes: SecretChanges }`. `upsert`·`remove`는 클로저 대신 이 값을 `persist`에 넘긴다.
  - 저장 실패(`Io`, `Changed`)면 새 일을 `pending`에 붙인다. 성공이면 `pending`을 먼저, 새 일을 뒤에 한다. 다시 한 일이 또 실패하면 버리고 첫 실패 글을 알린다.
  - `read_secrets`는 `pending`의 마지막 일부터 본다(그 종류의 `Set(p)`면 `Ok(Some(p))`, `Delete`면 `Ok(None)`, 없으면 키체인).
  - 알림 글
    - 파일 바뀜: `다른 곳에서 연결 파일이 바뀌어 이 변경을 저장하지 않았다. 앱을 다시 열면 바뀐 파일을 읽는다(이 창의 변경은 잃는다)`
    - 18-11, 옛 항목을 지움: `{label}를 키체인에 저장하지 못했다: {err}. 연결할 때 묻는다`(지금 글)
    - 18-11, 지우기도 실패: `{label}를 키체인에 저장하지 못했고 옛 {label}도 지우지 못했다: {err}. 연결하면 옛 {label}를 쓴다`
- `main.rs`: `fn spawn_config_dir() -> Option<JoinHandle<Option<PathBuf>>>`(환경 변수가 있으면 `None`), `open_main_window`가 받아 `join`한다. 실패하면 그 자리에서 `default_config_dir()`.

- [ ] **1. 실패하는 테스트 작성**
  - config `stale_save_is_refused`: `load` 뒤 다른 내용으로 파일을 쓰면 `save`가 `SaveError::Changed`이고 파일은 다른 내용 그대로다.
  - config `saves_in_a_row_are_not_stale`: `load` 뒤 `save`를 두 번 하면 둘 다 성공한다. `missing_file_then_created_elsewhere_is_stale`: 없던 파일이 생기면 `Changed`.
  - config `fail_always_fails_every_call_until_stopped`: `fail_always` 뒤 `get`·`set`·`delete`가 모두 실패하고, `stop_failing` 뒤 성공한다.
  - app `failed_save_keeps_keychain_work_for_next_save`(18-10, 18-17): 연결 파일 임시 경로에 폴더를 만들어 저장을 막고(`temp_path` 방식, `save_failure_keeps_previous_file`와 같은 수) 연결을 지운다. `conn-store-error`가 보이고 그 비밀번호는 아직 키체인에 있다. 막은 폴더를 지우고 다른 연결을 고쳐 저장하면 지운 연결의 비밀번호가 없다.
  - app `connect_after_failed_save_uses_pending_password`: 저장을 막은 채 비밀번호를 바꾸고 연결하면 가짜 연결기가 받은 비밀번호가 새 값이다.
  - app `keychain_write_failure_removes_old_password`(18-11): 편집 저장 전에 그 항목에 `fail_next`를 한 번 건다(쓰기가 소비하고 이어지는 지우기는 성공한다). 알림이 `…연결할 때 묻는다`이고 옛 비밀번호가 없으며 연결하면 묻는 창이 뜬다.
  - app `keychain_write_and_delete_failure_tells_old_password_stays`: `fail_always` 뒤 편집 저장. 알림이 `…옛 DB 비밀번호도 지우지 못했다…`다.
  - app `file_changed_elsewhere_is_not_overwritten`(18-23): 앱이 읽은 뒤 테스트가 파일을 다른 연결 목록으로 쓰고, 앱에서 연결을 더한다. 알림이 파일 바뀜 글이고 파일은 테스트가 쓴 내용 그대로다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-config file::tests keychain::tests`, `cargo test -p dadb-app connection_store`·위 이름들. 없는 함수로 컴파일 실패, 앱 테스트는 지금 동작으로 실패.
- [ ] **3. 구현**: 위 인터페이스. `persist`의 첫 저장 전(읽기가 끝나기 전)은 지금처럼 저장하지 않는다(`state != Ready`).
- [ ] **4. 18-18, 18-20**: `Cargo.toml` 기능을 끄고 `cargo tree -e features -i windows-native-keyring-store`로 `search`가 없는지 본다. `cargo build --release -p dadb-app` 전후 실행 파일 크기를 적는다(같은 빌드 폴더, 앱은 띄우지 않는다). `main.rs`를 고친다.
- [ ] **5. 테스트 통과 확인**: 위 테스트와 `rapid_edits_leave_last_state_in_file`, `cargo test -p dadb-config`.
- [ ] **6. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, 측정용 빌드 clippy, `cargo test --workspace`
- [ ] **7. 변이 확인**: 비교를 끄기, 남긴 일을 버리기, `read_secrets`가 남긴 일을 보지 않기, 18-11 지우기를 빼기를 하나씩 해서 위 테스트가 잡는지 본다.
- [ ] **8. 단계 보고서**: `mydocs/working/task_72_stage1.md`
- [ ] **9. 커밋**: `Task #72: 1단계 - 연결 파일과 키체인`

---

## 2단계: 비밀값 (18-29, 18-15, 29-4, 18-24, 18-19, 29-7)

**파일**
- 수정: `crates/core/Cargo.toml`(`zeroize = { version = "1.9", default-features = false, features = ["alloc"] }`), `crates/core/src/connection.rs`
- 수정: `crates/config/src/profile.rs`(`TypedPassword`, `TypedSecrets`), `crates/app/src/connection_dialog.rs`, `crates/app/src/connection_dialog/ssh.rs`, `crates/app/src/main_view.rs`
- 테스트: `crates/config/src/profile.rs` 테스트, `crates/app/src/main_view/tests/ssh_form.rs`, `crates/app/src/main_view.rs` 테스트 모듈

**인터페이스**
- core: `impl Drop for Password`(내용을 `zeroize`). 공개 API는 그대로다.
- config
  - `pub enum TypedPassword<'a> { Typed(&'a str), ClearToEmpty }`
  - `secret_change(previous, next, typed: TypedPassword<'_>) -> SecretChange`: `ClearToEmpty`이고 다음이 키체인이면 `Set(Password::new(""))`. `Typed("")`는 지금처럼 키체인→키체인에서 `Keep`.
  - `TypedSecrets { password: TypedPassword<'a>, ssh_password: &'a str, ssh_passphrase: &'a str }`. `secret_changes`는 종류마다 맞는 칸을 쓴다.
- app
  - `ConnectionForm`: `save_password: bool` → `password_storage: PasswordStorage`, 새 `clear_password: PasswordClear { Keep, ClearToEmpty }`. 확인란 `빈 비밀번호로 바꾸기`(id `conn-clear-password`)는 원래 키체인 방식인 편집이고 저장 방식이 키체인일 때만 보인다. 켜면 비밀번호 칸을 비우고 막는다.
  - `SshForm`: `secret` → `password: Entity<InputState>`(접근성 이름 `SSH 비밀번호`), `passphrase: Entity<InputState>`(접근성 이름 `키 암호`). `save_secret: bool` → `storage: PasswordStorage`. 지금 방식의 칸만 그린다. `typed_secret` → `typed_password(&self, cx) -> SharedString`, `typed_passphrase(&self, cx) -> SharedString`. `FormField::SshSecret` → `SshPassword`, `SshPassphrase`.
  - `MainView.dialog_form: Option<WeakEntity<ConnectionForm>>`, `prompt: Option<WeakEntity<SecretPrompt>>`.

- [ ] **1. 실패하는 테스트 작성**
  - core `password_is_zeroed_on_drop`은 만들지 않는다(버린 메모리를 읽는 것은 정의되지 않은 동작이다). 대신 `Password`의 공개 동작(`expose`, `Debug` 가림, `Clone`)이 그대로인지 지금 테스트로 본다.
  - config `clear_to_empty_sets_empty_password`: 키체인→키체인 편집에서 `ClearToEmpty`는 `Set("")`, `Typed("")`는 `Keep`, 묻기→키체인의 `ClearToEmpty`도 `Set("")`.
  - config `ssh_kinds_use_their_own_typed_secret`: 새 키 방식 프로필에 `ssh_password: "pw"`, `ssh_passphrase: "pp"`를 주면 `SshPassphrase`만 `Set("pp")`이고 `SshPassword`는 `Keep`이다. 비밀번호 방식이던 프로필을 키 방식으로 바꾸면 `SshPassword`는 `Delete`(지금 규칙).
  - app `password_can_be_cleared_to_empty`(18-24): 키체인에 비밀번호가 있는 연결을 편집해 `conn-clear-password`를 켜고 저장하면 키체인 값이 빈 글이다. 새 연결과 "연결할 때 묻기"에서는 확인란이 없다.
  - app `ssh_secrets_keep_separate_fields`(29-7): 비밀번호 방식에서 `pw`를 치고 키 방식으로 바꿔 `pp`를 친 뒤 비밀번호 방식으로 돌아오면 칸이 `pw`다. 키 방식으로 저장하면 키체인의 키 암호가 `pp`이고 SSH 비밀번호 항목은 없다.
  - app `closed_dialog_drops_form`(18-15, 29-4): 편집 대화상자를 열고 취소로 닫은 뒤 나가는 애니메이션보다 시계를 넘기고 그리면 `dialog_form`이 `upgrade`되지 않는다. 묻는 창(`prompt`)도 같다.
  - 지금 테스트 고치기: `add_key_connection`(키 방식으로 바꾼 뒤 칸을 채운다), `FormField::SshSecret`·`secret_placeholder`·`secret()`을 쓰는 곳, profile `planned()`.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-config profile`, `cargo test -p dadb-app ssh_form password_can_be_cleared closed_dialog_drops_form`
- [ ] **3. 구현**: 위 인터페이스. `zeroize`를 넣은 뒤 `cargo tree -p dadb-core -i zeroize`로 새 패키지가 없는지 본다.
- [ ] **4. 테스트 통과 확인**: 위 테스트, `cargo test -p dadb-core`
- [ ] **5. 전체 확인**: fmt, clippy 둘, `cargo test --workspace`
- [ ] **6. 변이 확인**: `ClearToEmpty`를 `Keep`으로, SSH 칸을 하나로 되돌리기, 약한 참조를 강한 참조로 되돌리기.
- [ ] **7. 단계 보고서**: `mydocs/working/task_72_stage2.md`
- [ ] **8. 커밋**: `Task #72: 2단계 - 비밀값`

---

## 3단계: 경로와 대화상자 (19-2, 29-6, 19-4, 18-16, 28-7)

**파일**
- 생성: `crates/config/src/path.rs`(경로 다듬기와 풀기, 테스트 포함)
- 수정: `crates/config/src/file.rs`(빈 `tls_ca_file`, 따옴표 떼기), `crates/config/src/profile.rs`(폼 경로, `FieldError`, `ConnectionProfile::with_home`), `crates/config/src/ssh.rs`, `crates/config/src/lib.rs`
- 수정: `crates/app/src/main_view.rs`(연결 전 경로 풀기), `crates/app/src/connection_dialog.rs`(`overlay_closable(false)` 둘), `crates/app/src/connection_panel.rs`(파일 DB 행의 가운데 줄임)
- 수정: `scripts/check_ime.ps1`(경로 칸 케이스)
- 테스트: `crates/config/src/path.rs`, `file.rs`, `profile.rs` 테스트, `crates/app/src/main_view.rs` 테스트 모듈

**인터페이스**
- `path.rs`
  - `pub fn clean_path(text: &str) -> &str`: 앞뒤 공백을 떼고, 같은 따옴표(`"`, `'`) 한 쌍으로 감쌌으면 벗긴다.
  - `pub fn is_usable_path(path: &Path) -> bool`: 절대 경로이거나 `~`(`~`, `~/…`, `~\…`)로 시작한다.
  - `pub fn resolve_path(path: &Path, home: Option<&Path>) -> Result<PathBuf, PathProblem>`: `~`를 `home`으로 바꾸고, 바꾼 뒤에도 상대 경로면 `PathProblem::Relative`, `~`인데 `home`이 없으면 `PathProblem::NoHome`.
- `profile.rs`
  - `FieldError::RelativeCaFile`(`CA 파일은 절대 경로로 쓴다(~로 시작해도 된다)`), `FieldError::RelativeKeyFile`(같은 글, `is_ssh()`가 참)
  - `ConnectionProfile::with_home(&self, home: Option<&Path>) -> Result<ConnectionProfile, PathError>`: CA 파일·키 파일·SQLite 경로의 `~`를 풀고 CA·키가 상대 경로면 거절한 사본.
  - `pub struct PathError { field: PathField, path: PathBuf, problem: PathProblem }`, `PathField::{CaFile, KeyFile, DbFile}`. 글: `{CA 파일|SSH 키 파일} 경로가 상대 경로라 연결하지 않았다: {path}. 연결을 편집해 절대 경로로 고친다`, `사용자 폴더를 찾지 못해 {…} 경로의 ~를 풀 수 없다: {path}`
- `main_view.rs`: `MainView.home: Option<PathBuf>`(`std::env::home_dir()`로 만들 때 한 번). `connect_saved_now`가 드라이버를 찾은 뒤 `with_home`을 부르고, 거절이면 `request_blocked`로 실패를 보인다(비밀값을 읽지 않는다).

- [ ] **1. 실패하는 테스트 작성**
  - path `clean_path_strips_one_pair_of_quotes`: `"\"C:\\a b\\k\""`→`C:\a b\k`, `'~/k'`→`~/k`, `"\"a'"`는 그대로, 앞뒤 공백.
  - path `tilde_is_expanded_with_home`: `~/.ssh/id`·`~\.ssh\id`·`~`를 `abs("home")` 아래로, `~user/x`는 상대 경로로 본다(`Relative`), 홈이 없으면 `NoHome`.
  - file `empty_ca_file_is_none`(19-2): `tls = "verify-full"`, `tls_ca_file = ""`는 `VerifyFull { ca_file: None }`, `verify-ca`면 지금의 "CA 파일이 있어야 한다" 오류.
  - file `quoted_paths_in_file_are_cleaned`: 따옴표로 감싼 `key_file`·`tls_ca_file`·SQLite `path`를 벗겨 읽는다. `~`는 그대로 둔다.
  - profile `relative_paths_are_refused_in_form`(19-4): CA 파일 `ca.pem`은 `RelativeCaFile`, 키 파일 `id`는 `RelativeKeyFile`(`is_ssh()`), `~/ca.pem`과 `abs("ca.pem")`은 받는다. 지금 테스트의 `C:\…` 경로는 `abs(…)`로 바꾼다.
  - profile `with_home_resolves_and_refuses`: 손으로 쓴 상대 CA 경로는 `PathError`, `~` 키 파일은 풀린다.
  - app `relative_ca_file_is_refused_before_connect`: 상대 CA 경로를 담은 파일을 미리 쓰고 연결하면 실패 글이 보이고 가짜 연결기와 키체인 읽기가 불리지 않는다.
  - app `outside_click_keeps_connection_dialog`(18-16): 편집 대화상자를 연 뒤 대화상자 밖(`conn-status`)을 누르면 `conn-form-save`가 남는다. 묻는 창도 같다.
  - 28-7은 헤드리스로 볼 수 없다(접근성 글은 전체다). 5단계 화면 캡처로 본다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-config path file::tests profile`, `cargo test -p dadb-app relative_ca_file outside_click`
- [ ] **3. 구현**: 위 인터페이스. 연결 행의 파일 대상은 `text_ellipsis_middle()`, 네트워크 대상은 지금 그대로.
- [ ] **4. `check_ime.ps1`**: CA 파일·키 파일 케이스와 `Open-SshTab`이 절대 경로 앞부분을 먼저 넣고, 저장 값 확인 정규식을 그에 맞춘다. `Send-Text`가 `:`·`\`를 보낼 수 있는지 먼저 확인하고, 못 보내면 UI Automation `ValuePattern`으로 앞부분을 넣는다. 스크립트 실행은 5단계에서 한다.
- [ ] **5. 테스트 통과 확인**: 위 테스트
- [ ] **6. 전체 확인**: fmt, clippy 둘, `cargo test --workspace`
- [ ] **7. 변이 확인**: 따옴표 떼기 빼기, 폼의 상대 경로 허용, 연결 전 `with_home` 빼기, `overlay_closable(false)` 빼기.
- [ ] **8. 단계 보고서**: `mydocs/working/task_72_stage3.md`
- [ ] **9. 커밋**: `Task #72: 3단계 - 경로와 대화상자`

---

## 4단계: TLS·SSH 연결 (19-3, 29-1, 29-2, 29-3)

**파일**
- 수정: `crates/drivers/net/src/tls.rs`(19-3), `crates/core/src/tunnel.rs`(`SshFailure::RevokedHostKey`), `crates/app/src/tunnel.rs`(알림 글)
- 수정: `crates/ssh/src/known_hosts.rs`(29-1), `crates/ssh/src/login.rs`(29-1, 29-3), `crates/ssh/src/lib.rs`(29-2), `crates/ssh/src/test_server.rs`(인증 직후 끊기)
- 테스트: `tls.rs` 테스트, `known_hosts.rs` 테스트, `crates/ssh/src/tests.rs`, `app/src/tunnel.rs` 표 테스트

**인터페이스**
- `load_ca_roots`: 인증서를 모은 뒤 `RootCertStore::add_parsable_certificates`. 받은 것이 없으면 `TlsFailure::CaFile { reason: "읽을 수 있는 인증서가 없다(읽지 못한 인증서 {n}개)" }`. PEM이 깨진 파일은 지금처럼 실패한다.
- `known_hosts.rs`
  - `pub(crate) struct HostKeys<'a> { known: Vec<KnownKey<'a>>, revoked: Vec<PublicKey> }`, `known_keys` → `host_keys(files, host, port) -> HostKeys<'a>`. `@revoked` 줄은 호스트 패턴과 상관없이 `revoked`에 넣는다. `known`에서 철회된 키는 뺀다.
  - `Verdict::Revoked`(철회된 키가 맞으면 `Trusted`보다 먼저)
  - `host_key_algorithms(&HostKeys)`는 `known`만 본다.
- core `SshFailure::RevokedHostKey(Box<HostKey>)`(`#[error("SSH 서버의 호스트 키가 철회되었습니다")]`), app 글 `SSH 서버의 호스트 키가 known_hosts에서 철회(@revoked)된 키라 연결하지 않았다. 지문 {fingerprint}`
- `lib.rs` `open_stream`: 작업은 `Weak<TunnelCore>`를 든다. 채널이 열리면 `upgrade`해 스트림을 만들고, 실패하면 채널을 버린다. `unused`는 받을 쪽이 닫히고 `Weak::strong_count == 0`이면 돌아온다.
- `login.rs`: `logged_in: Arc<AtomicBool>` → `login: Arc<AtomicU8>`(`PENDING`, `LOGGED_IN`, `ENDED`). 로그인 작업은 인증 뒤 `PENDING → LOGGED_IN`을 `compare_exchange`하고, 실패(이미 `ENDED`)면 `SshFailure::Unreachable`(`인증 직후 SSH 서버가 연결을 끊었다`)를 돌려준다. `lost`는 `PENDING → ENDED`를 시도하고, 이미 `LOGGED_IN`이면 지금처럼 터널 끊김을 알린다.
- `test_server.rs`: `Options.drop_after_auth: Option<usize>`(이 순번의 로그인은 `auth_succeeded`에서 끊는다).

- [ ] **1. 실패하는 테스트 작성**
  - tls `bundle_skips_unparsable_certificates`: 맞는 CA PEM과, base64는 맞지만 인증서가 아닌 `CERTIFICATE` 블록을 잇면 루트 1개다. `bundle_without_usable_certificate_fails`: 그런 블록만 있으면 `CaFile`이고 글에 `1개`가 있다.
  - known_hosts `revoked_key_is_refused_even_with_plain_line`: `bastion K` + `@revoked bastion K` → `Revoked`. `revoked_only_is_not_new`: `@revoked * K`만 → `Revoked`. 다른 키를 내밀면 지금처럼 `New`·`Changed`. `revoked_algorithm_is_not_preferred`.
  - ssh `two_abandoned_opens_do_not_keep_sessions`(29-2): `abandoned_open_does_not_keep_sessions`처럼 `stuck`을 두 번 시간 초과시키고 터널을 버리면 세션이 모두 닫힌다.
  - ssh `drop_right_after_auth_is_a_failure`(29-3): `drop_after_auth: Some(1)`이면 `open`이 실패한다. `Some(2)`(제어 세션)면 `ready()`가 실패한다(`second_login_failure_reaches_ready`처럼).
  - app tunnel `ssh_failure_texts_tell_what_to_do`에 `RevokedHostKey`를 더한다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-net tls`, `cargo test -p dadb-ssh`
- [ ] **3. 구현**: 위 인터페이스. 로그인에서 `RevokedHostKey`를 돌려준다(`check`).
- [ ] **4. 테스트 통과 확인**: 위 테스트, `cargo test -p dadb-ssh`(Docker 없는 것), `cargo test -p dadb-ssh --test openssh`(Docker)
- [ ] **5. 전체 확인**: fmt, clippy 둘, `cargo test --workspace`(Docker 켬)
- [ ] **6. 변이 확인**: `add_parsable` 대신 첫 실패에서 멈추기, `Revoked` 검사 빼기, 강한 참조로 되돌리기, `compare_exchange` 대신 저장만 하기.
- [ ] **7. 단계 보고서**: `mydocs/working/task_72_stage4.md`
- [ ] **8. 커밋**: `Task #72: 4단계 - TLS·SSH 연결`

---

## 5단계: 측정, 화면 확인, 문서, 최종 검토

**파일**
- 수정: `mydocs/tech/architecture.md`, `mydocs/tech/tech_stack.md`, `mydocs/tech/roadmap.md`, 필요하면 `mydocs/manual/ime_checklist.md`

- [ ] **1. 실행 파일 크기**: `main`과 브랜치의 release 빌드(측정용 빌드)를 견준다.
- [ ] **2. 콜드 스타트, 대기 메모리**: 자식 세션에서 `main`과 번갈아(`measure_startup.ps1`, `measure_memory.ps1`). 측정 스크립트는 설정 폴더를 환경 변수로 주므로 18-20 길은 지나지 않는다(수행계획서 3.2절).
- [ ] **3. 한글 입력**: `run_in_child.ps1 scripts/check_ime.ps1`(연결 대화상자 기본 대상, 연결 없이). 경로 칸 케이스가 통과하는지 본다.
- [ ] **4. 화면 캡처**: 연결 편집 대화상자(빈 비밀번호 확인란), SSH 탭(키 암호 칸), 긴 SQLite 경로의 연결 행(가운데 줄임), 상대 경로 거절 알림.
- [ ] **5. 문서**: 아키텍처(연결 파일 충돌, 남긴 키체인 일, 빈 비밀번호, 비밀값 지우기와 한계, CA 묶음, 경로 규칙, `@revoked`, 로그인 상태), 기술 스택(키링 기능, `zeroize`), 로드맵 메모.
- [ ] **6. 최종 검토**: 새 검토자 서브에이전트에게 브랜치 차이와 수행계획서를 준다. 찾은 것을 코드로 확인하고 고친다.
- [ ] **7. 전체 확인**: fmt, clippy 둘, `cargo test --workspace`(Docker 켬)
- [ ] **8. 단계 보고서**: `mydocs/working/task_72_stage5.md`
- [ ] **9. 커밋**: `Task #72: 5단계 - 측정, 문서, 최종 검토`

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `mydocs/report/task_72_report.md`
- [ ] **2. 커밋**: `Task #72: 최종 보고서`
- [ ] **3. G4**: 이어서 진행 지시로 push와 PR 생성까지 한다.
- [ ] **4. push와 PR 생성**: PR 템플릿을 따르고 `closes #72`로 끝낸다.
- [ ] **5. G5**: 이어서 진행 지시로 CI 통과 뒤 머지한다.
- [ ] **6. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull --ff-only`
