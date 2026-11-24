# Task #18 구현계획서: 연결 관리

| 항목 | 값 |
|---|---|
| 이슈 | #18 |
| 브랜치 | `task/18-connection-management` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_18.md](task_18.md) |
| 작성일 | 2026-11-24 |
| 승인 | 2026-11-24 (G2, 실행 방식: 이 세션에서 직접 실행) |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).

**목표:** 연결을 `connections.toml`과 OS 키체인에 저장하고, 왼쪽 연결 패널에서 추가·편집·삭제·연결한다. 앱을 다시 열어도 연결이 남는다.

**구성**
- 1~2단계: `dadb-config` 크레이트(프로필·파일, 키체인). GPUI 없이 단위 테스트한다.
- 3~4단계: 화면(연결 패널, 대화상자, 연결 흐름). 가짜 드라이버, 메모리 키체인, 임시 설정 폴더로 헤드리스 테스트한다.
- 5단계: 측정, 한글 입력 확인, 문서

**도구:** Rust 1.96(stable, MSVC), gpui-kit 0.10.0, Docker 29, PowerShell 7, git, gh

## 공통 제약

- Rust stable, edition 2024. `gpui-kit = "=0.10.0"`을 올리지 않는다.
- **새 의존성** (이 밖의 크레이트는 넣지 않는다)
  - 워크스페이스 `[workspace.dependencies]`: `serde = { version = "1", features = ["derive"] }`, `toml = "1"`, `dirs = "6"`, `keyring-core = "1"`, `windows-native-keyring-store = "1"`, `tempfile = "3"`
  - 새 크레이트 `dadb-config`(`crates/config`): `dadb-core`(path), `serde`, `toml`, `dirs`, `keyring-core`, `thiserror`. `[target.'cfg(windows)'.dependencies]`에 `windows-native-keyring-store`. dev: `tempfile`. 기능 `test-support`(메모리 키체인, 2단계)
  - app: `dadb-config`(path). app dev: `dadb-config`(기능 `test-support`), `tempfile`
  - app은 `keyring-core`, `toml`, 드라이버 크레이트를 직접 의존하지 않는다.
- **고정값**

  | 항목 | 값 |
  |---|---|
  | 설정 폴더 | `dirs::config_dir()` 아래 `DA-DB` |
  | 파일 이름 | `connections.toml`(`CONNECTIONS_FILE`) |
  | 임시 파일 | 같은 폴더의 `connections.toml.{프로세스 id}.tmp` |
  | 형식 버전 | `FORMAT_VERSION = 1` |
  | 파일 첫 줄 | `# DA-DB 연결 목록. 비밀번호는 이 파일에 없고 OS 키체인에 있다.` |
  | 키체인 서비스 | `DA-DB`(`KEYCHAIN_SERVICE`) |
  | 키체인 사용자 | `connection/{id}/password` |
  | Windows 보관 범위 | 항목 modifier `persistence = "Local"`(Windows 저장소에만 넘긴다. mock 저장소는 modifier를 받지 않는다) |
  | 설정 폴더 환경변수 | `DADB_CONFIG_DIR`(`main.rs`에서만 읽는다) |
  | 파일·키체인 작업 스레드 | 이름 `dadb-io`, 하나 |
  | 패널 너비 | `PANEL_WIDTH = px(240.)` |
  | 새 연결 기본값 | 호스트 `localhost`, 포트 `5432`, 사용자 `postgres`, DB `postgres`, 비밀번호 빈칸, 키체인에 저장 켬 |

- **화면 문구** (그대로 쓴다)

  | 쓰는 곳 | 문구 |
  |---|---|
  | 검증 | `호스트를 입력한다`, `포트는 1~65535 숫자다` |
  | 빈 목록 | `저장된 연결이 없다` |
  | 없는 드라이버 | `이 빌드에 없는 드라이버: {id}` |
  | 읽기 실패 | `연결 목록을 읽지 못했다: {원인}. 파일을 고치거나 옮긴 뒤 앱을 다시 연다: {경로}` |
  | 저장 실패 | `연결 목록을 저장하지 못했다: {원인}. 앱을 닫으면 이 변경은 사라진다` |
  | 키체인 쓰기 실패 | `비밀번호를 키체인에 저장하지 못했다: {원인}. 연결할 때 묻는다` |
  | 키체인 읽기 실패(묻기 대화상자) | `키체인에서 비밀번호를 읽지 못했다: {원인}` |
  | 키체인 미지원 | `이 OS에서는 아직 키체인을 쓰지 않는다. 연결할 때 묻는다` |
  | 체크 상자 | `비밀번호를 키체인에 저장` |
  | 편집 비밀번호 안내 | `비워 두면 바꾸지 않는다` |
  | 삭제 확인 | `'{이름}' 연결을 삭제할까요?` |
  | 연결 상태 | `연결 안 됨`, `연결 중…`, `연결됨: {이름}`, `연결 실패: {메시지}` |
  | 안전 안내 | `테스트용 DB에만 연결한다(안전 장치 없음)`(그대로) |

- **요소 id** (헤드리스 테스트와 `check_ime.ps1`이 쓴다. 일반 `div`는 `.test_support()`를 붙여야 테스트가 찾는다)
  - 패널: `conn-new`, `("conn-item", 순번)`, `conn-connect`, `conn-edit`, `conn-delete`, `conn-empty`, `conn-load-error`, `conn-store-error`, `conn-status`, `conn-notice`
  - 편집 대화상자: 입력란 `conn-form-name`·`-host`·`-port`·`-user`·`-password`·`-database`(접근성 이름 `연결 이름`, `호스트`, `포트`, `사용자`, `비밀번호`, `DB`), `conn-form-save-password`, `conn-form-error`, `conn-form-cancel`, `conn-form-save`
  - 비밀번호 묻기: `conn-prompt-password`(접근성 이름 `비밀번호`), `conn-prompt-reason`, `conn-prompt-cancel`, `conn-prompt-connect`
  - 삭제 확인: `conn-delete-cancel`, `conn-delete-confirm`
- **비밀값**: 비밀번호는 파일, 화면 문자열, 에러의 `Display`·`Debug`, 로그, 결과 파일에 나오지 않는다. 키체인 에러는 비밀값 바이트를 담지 않는 `KeychainError`로 바꾼다.
- **GPUI Kit API는 소스로 확인한 것만 쓴다.** 확인해 둔 위치:
  - 대화상자: `gpui-component-0.10.0/src/window_ext.rs`(`open_dialog`, `close_dialog`), `dialog/dialog.rs`(`on_ok`이 `false`를 돌려주면 닫지 않는다), `dialog/footer.rs`(`DialogFooter`, `DialogAction`, `DialogClose`). 빌더는 다시 불릴 수 있으므로 입력 상태 엔티티는 열기 전에 만든다.
  - 예제: `gpui-kit-0.10.0/tests/integration/overlays.rs`
  - 체크 상자: `gpui-component-0.10.0/src/checkbox.rs`(`checked`, `on_click(&bool, ..)`)
  - 입력란: `gpui-base-0.10.0/src/input/base/state.rs`(`placeholder`, `set_disabled`, `masked`)
  - 테스트 등록: `gpui-base-0.10.0/src/observe.rs`(`TestSupportExt::test_support`), 두 번 클릭 `gpui-kit-0.10.0/src/test.rs`(`double_click`)
- **헤드리스 테스트**: 파일·키체인 작업은 `dadb-io` 스레드에서 돈다. 기존 `settle(cx, 조건)`(최대 5초)으로 기다린다. 테스트는 실제 설정 폴더와 실제 키체인을 쓰지 않는다(임시 폴더, `Keychain::in_memory()`).
- 단계마다 커밋 전에 `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`(Docker 필요)를 통과한다. app을 고친 단계는 `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`도 통과한다.
- 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령))를 실행한다.
- 커밋 메시지: `Task #18: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 같은 커밋에 넣는다.

## 검토 시 주의할 점

1. **손으로 고친 파일의 id 중복.** 같은 id가 둘이면 키체인 항목 하나를 두 연결이 나눠 쓰고, 한쪽을 지우면 다른 쪽 비밀번호도 사라진다. 읽지 못한 파일로 봐야 한다. → 1단계 `duplicate_ids_are_refused`
2. **저장하다 실패한 경우.** 임시 파일 쓰기나 이름 바꾸기가 실패해도 이전 파일이 그대로 남아야 한다. → 1단계 `save_failure_keeps_previous_file`
3. **빠르게 연달아 고친 경우.** 편집을 두 번 연달아 저장하면 파일에는 마지막 상태가 남아야 한다. 작업 순서가 바뀌면 앞의 상태가 마지막에 쓰인다. → 3단계 `jobs_run_in_submission_order`, `rapid_edits_leave_last_state_in_file`
4. **이름에 한글, 따옴표, 역슬래시가 든 경우.** TOML 왕복에서 깨지면 다음 실행에 파일을 못 읽는다. → 1단계 `round_trip_keeps_every_field`
5. **연결 요청이 겹친 경우.** 키체인 읽기를 기다리는 동안 다른 연결을 누르면 마지막 요청만 연결해야 한다. 앞 요청이 늦게 끝나 덮어쓰면 상태 표시와 실제 세션이 어긋난다(M-5와 같은 종류). → 4단계 `later_connect_request_wins`

---

## 1단계: `dadb-config` 프로필과 파일

**파일**
- 생성: `crates/config/Cargo.toml`, `crates/config/src/lib.rs`, `crates/config/src/profile.rs`, `crates/config/src/file.rs`
- 수정: 워크스페이스 `Cargo.toml`(멤버, `[workspace.dependencies]`), `Cargo.lock`
- 생성: `mydocs/working/task_18_stage1.md`

**다른 단계와 주고받는 것** (만드는 것)
- `lib.rs`: `#![warn(missing_docs)]`(core와 같다). 아래 항목을 다시 내보낸다.
- `profile.rs`
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct ConnectionId(pub u64)`(`session::RunId`처럼 필드를 연다. 다른 모듈의 테스트가 `ConnectionId(42)`를 만든다). TOML에는 10진 문자열로 쓴다(TOML 정수는 `i64`다). `Display`는 10진 숫자.
    - `pub fn new_unique(existing: impl IntoIterator<Item = ConnectionId>, now: SystemTime) -> ConnectionId`: epoch부터의 나노초. 이미 있으면 1씩 올린다.
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)] #[serde(rename_all = "lowercase")] pub enum PasswordStorage { Keychain, Ask }`
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct ConnectionProfile { pub id, pub name: String, pub driver: String, pub host: String, pub port: u16, pub user: String, pub database: String, pub password: PasswordStorage }`
    - `pub fn target(&self) -> String`: `사용자@호스트:포트/DB`
    - `pub fn config(&self, password: Password) -> ConnectionConfig`
  - `pub struct ProfileInput { pub name: String, pub host: String, pub port: String, pub user: String, pub database: String, pub password: PasswordStorage }`: 편집 대화상자의 값 그대로
  - `pub fn build_profile(id: ConnectionId, driver: &str, input: &ProfileInput) -> Result<ConnectionProfile, FieldError>`: 이름·호스트·포트·사용자·DB의 앞뒤 공백을 지운다. 이름이 비면 `target()`과 같은 문자열을 이름으로 쓴다.
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum FieldError { EmptyHost, BadPort }`, `pub fn text(self) -> &'static str`
  - `pub fn connection_label(config: &ConnectionConfig) -> String`: `사용자@호스트:포트/DB`(app `connection_bar.rs`에서 옮긴다. 3단계에서 app이 쓴다)
  - `pub enum SecretChange { Keep, Set(Password), Delete }`
  - `pub fn secret_change(previous: Option<PasswordStorage>, next: PasswordStorage, typed: &str) -> SecretChange`: 수행계획서 3.2절 표. `previous`가 `None`이면 새 연결이다.

    | previous | next | typed | 결과 |
    |---|---|---|---|
    | `None` | `Keychain` | 무엇이든(빈 값 포함) | `Set(typed)` |
    | `Some(Ask)` | `Keychain` | 무엇이든 | `Set(typed)` |
    | `Some(Keychain)` | `Keychain` | `""` | `Keep` |
    | `Some(Keychain)` | `Keychain` | 빈 값이 아님(공백만 있어도) | `Set(typed)` |
    | `Some(Keychain)` | `Ask` | 무엇이든 | `Delete` |
    | `None`, `Some(Ask)` | `Ask` | 무엇이든 | `Keep` |

- `file.rs`
  - `pub const CONNECTIONS_FILE: &str = "connections.toml";`, `pub const FORMAT_VERSION: u32 = 1;`
  - `pub fn default_config_dir() -> Option<PathBuf>`: `dirs::config_dir()`에 `DA-DB`를 붙인다.
  - `pub fn parse_connections(text: &str) -> Result<Vec<ConnectionProfile>, LoadError>`
    - 먼저 `toml::Table`로 읽어 `version`을 본다. 없거나 정수가 아니면 `Format`, `FORMAT_VERSION`보다 크면 `NewerVersion`, 1보다 작으면 `Format`.
    - 그다음 `#[serde(deny_unknown_fields)]` 파일 구조체로 읽는다. 모르는 칸은 `Format`이다.
    - id가 겹치면 `Format`.
  - `pub fn render_connections(profiles: &[ConnectionProfile]) -> String`: 첫 줄 주석, `version = 1`, `[[connections]]`
  - `pub fn load_connections(dir: &Path) -> Result<Vec<ConnectionProfile>, LoadError>`: 파일이 없으면 빈 목록
  - `pub fn save_connections(dir: &Path, profiles: &[ConnectionProfile]) -> Result<(), SaveError>`: 폴더를 만들고, 임시 파일에 쓰고 `sync_all` 뒤 `std::fs::rename`으로 바꾼다(Windows에서도 있는 파일을 바꾼다). 실패하면 임시 파일을 지운다.
  - `#[derive(Debug, thiserror::Error)] pub enum LoadError { Io(#[source] io::Error), Syntax(String), NewerVersion { found: i64 }, Format(String) }`. 문구는 한국어(예: `NewerVersion`은 "더 새 버전의 앱이 쓴 파일이다(version {found})").
  - `#[derive(Debug, thiserror::Error)] pub enum SaveError { Io(#[source] io::Error) }`

- [ ] **1. 실패하는 테스트 작성**
  - `profile.rs`
    - `build_profile_requires_host_and_numeric_port`: 호스트 `" "` → `EmptyHost`. 포트 `abc`, `0`, `70000` → `BadPort`. 포트 `" 5432 "` → 5432. 호스트·사용자·DB 앞뒤 공백을 지운다
    - `empty_name_becomes_target`: 이름 `"  "` → `postgres@localhost:5432/postgres`
    - `config_keeps_password_as_typed`: `profile.config(Password::new(" pw "))`의 `password.expose()`가 `" pw "`
    - `connection_label_never_contains_password`: 비밀번호 `s3cr3t` 설정의 라벨이 `postgres@localhost:5432/postgres`이고 `s3cr3t`가 없다
    - `new_unique_skips_existing_ids`: `now`의 나노초 id가 이미 있으면 그 값 + 1, 그것도 있으면 + 2
    - `secret_change_follows_the_table`: 위 표의 여섯 줄. `typed`가 `" "`인 줄을 넣는다. `Set`은 `expose()`로 비교한다
  - `file.rs` (임시 폴더는 `tempfile::tempdir()`)
    - `round_trip_keeps_every_field`: 이름 `운영 "PG" \ 1`, 두 `PasswordStorage`를 가진 두 프로필 → `render` → `parse`가 같다
    - `rendered_file_starts_with_notice_and_version`: 첫 줄이 고정 주석이고 `version = 1`, `password = "keychain"`이 있다
    - `missing_file_is_empty_list`: 빈 폴더 → `Ok(vec![])`
    - `newer_version_is_refused`: `version = 2` → `NewerVersion { found: 2 }`
    - `unknown_field_is_refused`: 프로필에 `read_only = true`를 더한 파일 → `Format`
    - `missing_version_is_refused`: `version` 없는 파일 → `Format`
    - `syntax_error_is_refused`: `[[connections]` → `Syntax`
    - `duplicate_ids_are_refused`: 같은 id 두 개 → `Format`
    - `save_then_load_returns_same`: 없는 하위 폴더에 저장(폴더를 만든다) → 다시 읽으면 같다
    - `save_failure_keeps_previous_file`: A를 저장한 뒤 임시 파일 경로에 폴더를 만들어 두고 B를 저장 → `Err(Io)`, 다시 읽으면 A
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-config` → 크레이트와 타입이 없어 실패
- [ ] **3. 구현**: 위 인터페이스대로. `ConnectionId`의 문자열 직렬화는 `serde`의 `serialize_with`/`deserialize_with`나 직접 `impl`로 한다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-config`
- [ ] **5. 공통 확인**: cargo 명령 세 가지
- [ ] **6. 단계 보고서**: `mydocs/working/task_18_stage1.md`. app이 아직 이 크레이트를 쓰지 않으므로 실행 파일 크기는 3단계에서 잰다고 적는다.
- [ ] **7. 커밋**: `Task #18: 1단계 - dadb-config 프로필과 파일`
- [ ] **8. G3 게이트**

---

## 2단계: 키체인

**파일**
- 생성: `crates/config/src/keychain.rs`
- 수정: `crates/config/Cargo.toml`(`keyring-core`, Windows 저장소, 기능 `test-support`), `crates/config/src/lib.rs`, `Cargo.lock`
- 생성: `mydocs/working/task_18_stage2.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 1단계 `ConnectionId`
- 만드는 것 (`keychain.rs`)
  - `pub const KEYCHAIN_SERVICE: &str = "DA-DB";`
  - `pub struct Keychain`(`Send + Sync`). 저장소(`Arc<keyring_core::CredentialStore>`), 서비스 이름, 항목 modifier를 든다. 저장소는 `OnceLock`으로 처음 쓸 때 만든다.
    - `pub fn platform() -> Keychain`: Windows는 `windows_native_keyring_store::Store::new()`와 `persistence = "Local"`. 그 밖의 OS는 미지원 키체인
    - `pub fn unsupported() -> Keychain`
    - `#[cfg(any(test, feature = "test-support"))] pub fn in_memory() -> Keychain`: `keyring_core::mock::Store`, modifier 없음
    - `#[cfg(any(test, feature = "test-support"))] pub fn fail_next(&self, id: ConnectionId, failure: InjectedFailure)`: mock 항목에 `set_error`를 건다. `pub enum InjectedFailure { Access, BadValue }`(각각 `PlatformFailure`, `BadEncoding(b"s3cr3t-injected")`)
    - `pub fn is_supported(&self) -> bool`
    - `pub fn get_password(&self, id: ConnectionId) -> Result<Option<Password>, KeychainError>`: 항목이 없으면 `Ok(None)`
    - `pub fn set_password(&self, id: ConnectionId, password: &Password) -> Result<(), KeychainError>`
    - `pub fn delete_password(&self, id: ConnectionId) -> Result<(), KeychainError>`: 항목이 없으면 `Ok(())`
    - 항목 사용자 이름은 비공개 함수 `password_account(id) -> String`(`connection/{id}/password`)
  - `#[derive(Debug, thiserror::Error)] pub enum KeychainError { Unsupported, Access(String), BadValue }`
    - `Unsupported`: `이 OS에서는 아직 키체인을 쓰지 않는다`
    - `Access(String)`: 플랫폼 에러의 문구. `PlatformFailure`, `NoStorageAccess`, `TooLong`, `Invalid`, `Ambiguous`, `NoDefaultStore`, `NotSupportedByStore`
    - `BadValue`: `BadEncoding`, `BadDataFormat`. 담긴 바이트를 버린다
    - `keyring_core::Error`는 `#[non_exhaustive]`라 `_` 갈래가 꼭 있어야 한다. 아는 갈래를 모두 적고, `_`는 `Access("알 수 없는 키체인 오류")`로 둔다(그 에러의 내용은 담지 않는다)

- [ ] **1. 실패하는 테스트 작성** (`keychain.rs`의 `#[cfg(test)]`, `Keychain::in_memory()`)
  - `password_round_trip`: `set(id, "pw 한글 1")` → `get` → `Some("pw 한글 1")`
  - `empty_password_is_kept`: `set(id, "")` → `get` → `Some("")`
  - `missing_entry_is_none`, `delete_missing_entry_is_ok`
  - `delete_removes_entry`: set → delete → get → `None`
  - `entries_are_named_by_connection_id`: id 42에 쓴 뒤 같은 mock 저장소에서 서비스 `DA-DB`, 사용자 `connection/42/password` 항목을 직접 읽으면 같은 값
  - `bad_value_error_has_no_secret`: `fail_next(id, BadValue)` → `get`이 `Err(BadValue)`. `format!("{e} {e:?}")`에 `s3cr3t-injected`도, 그 바이트 목록(`115, 51`)도 없다
  - `access_error_is_reported`: `fail_next(id, Access)` → `Err(Access(_))`
  - `unsupported_keychain_refuses_everything`: `Keychain::unsupported()`는 `is_supported()`가 거짓이고 세 함수 모두 `Err(Unsupported)`
  - `#[cfg(windows)] windows_keychain_round_trip`: 비공개 생성자로 서비스 `DA-DB-test-{나노초}` 키체인을 만든다. `"pw 한글 1"` 쓰기·읽기, `""` 쓰기·읽기, 항목의 `persistence` 속성이 `Local`, 지운 뒤 `None`. 실패해도 항목을 지우도록 정리 가드를 둔다
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-config keychain` → 컴파일 실패
- [ ] **3. 구현**: 위 인터페이스대로. 키체인 호출을 한 스레드로 모으는 것은 app(3단계 `IoWorker`)이 맡는다. 이 크레이트는 막히는 호출을 그대로 노출한다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-config`. 끝난 뒤 `cmdkey /list:DA-DB-test*`가 아무것도 보이지 않는다
- [ ] **5. 공통 확인**: cargo 명령 세 가지
- [ ] **6. 단계 보고서**: `mydocs/working/task_18_stage2.md`
- [ ] **7. 커밋**: `Task #18: 2단계 - 키체인`
- [ ] **8. G3 게이트**

---

## 3단계: 연결 패널과 편집 대화상자

**파일**
- 생성: `crates/app/src/io_worker.rs`, `crates/app/src/connection_store.rs`, `crates/app/src/connection_panel.rs`, `crates/app/src/connection_dialog.rs`
- 삭제: `crates/app/src/connection_bar.rs`(문구와 상태는 `connection_panel.rs`로, 검증과 라벨은 `dadb-config`로)
- 수정: `crates/app/Cargo.toml`, `Cargo.lock`, `crates/app/src/main.rs`, `crates/app/src/main_view.rs`(배치, 연결 흐름, 테스트), `crates/app/src/probe_connect.rs`(라벨 함수 위치)
- 수정: `scripts/check_ime.ps1`(대화상자를 열고 확인, 아래 9번)
- 생성: `mydocs/working/task_18_stage3.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 1·2단계 전부, 기존 `session::connect`, `FakeDriver`(id `fake`)
- 만드는 것
  - `io_worker.rs`
    - `pub struct IoWorker`: 이름 `dadb-io` 스레드 하나가 `std::sync::mpsc`로 받은 일을 차례로 한다. 송신자를 모두 버리면 남은 일을 마치고 끝난다.
    - `pub fn start() -> std::io::Result<Arc<IoWorker>>`
    - `pub fn run<R: Send + 'static>(&self, job: impl FnOnce() -> R + Send + 'static) -> impl Future<Output = Option<R>> + Send + 'static`: 결과는 `tokio::sync::oneshot`으로 받는다. 스레드가 없어졌으면 `None`
  - `connection_store.rs`: `pub struct ConnectionStore`(GPUI 엔티티, 화면이 아닌 모델)
    - `pub enum StoreState { Loading, Ready, Unreadable { message: String } }`. `message`는 "읽기 실패" 문구 전체(경로 포함). 설정 폴더가 없거나 `IoWorker`를 띄우지 못해도 `Unreadable`이다.
    - `pub fn new(dir: Option<PathBuf>, keychain: Arc<Keychain>, cx: &mut Context<Self>) -> Self`: `IoWorker`를 띄우고 `load_connections`를 보낸다. 끝나면 상태를 바꾸고 `cx.notify()`
    - `pub fn state(&self) -> &StoreState`, `pub fn profiles(&self) -> &[ConnectionProfile]`, `pub fn profile(&self, id: ConnectionId) -> Option<&ConnectionProfile>`, `pub fn keychain_supported(&self) -> bool`, `pub fn save_error(&self) -> Option<&str>`, `pub fn new_id(&self) -> ConnectionId`
    - `pub fn upsert(&mut self, profile: ConnectionProfile, secret: SecretChange, cx: &mut Context<Self>)`: `Ready`일 때만. 목록을 바로 바꾸고(같은 id면 그 자리, 아니면 끝에), 파일 저장 → 키체인 변경 순서로 `IoWorker`에 보낸다. 실패하면 `save_error`에 "저장 실패" 또는 "키체인 쓰기 실패" 문구를 두고, 다음 저장이 성공하면 지운다.
    - `pub fn remove(&mut self, id: ConnectionId, cx: &mut Context<Self>)`: 목록 → 파일 저장 → 키체인 항목 삭제
    - `pub fn read_password(&self, id: ConnectionId) -> impl Future<Output = Result<Option<Password>, KeychainError>>`: `IoWorker`를 거친다. 일꾼이 없으면 `Err(KeychainError::Access(..))`
  - `connection_panel.rs`: `pub struct ConnectionPanel`(뷰)
    - `pub const SAFETY_NOTICE`(그대로 옮김), `pub const PANEL_WIDTH`
    - `#[derive(Debug, Clone, PartialEq, Eq)] pub enum ConnectionStatus { Disconnected, Connecting { name: String }, Connected { name: String }, Failed { message: String } }`, `pub fn status_text(&ConnectionStatus) -> String`, `pub fn connect_error_text(&ConnectError) -> String`(옮김)
    - `pub enum PanelEvent { New, Edit(ConnectionId), Delete(ConnectionId), Connect(ConnectionId) }`
    - `pub fn new(store: Entity<ConnectionStore>, driver_ids: Vec<&'static str>, cx) -> Self`: 저장소를 `observe`해서 다시 그린다.
    - `pub fn set_status(&mut self, status: ConnectionStatus, active: Option<ConnectionId>, cx)`: `active`는 지금 연결(또는 연결 중)인 항목. 측정 모드 연결은 `None`
    - 항목: `div().id(("conn-item", i)).test_support()`. 클릭하면 선택, 두 번 클릭하면 `Connect`. 첫 줄 이름(활성 항목이면 앞에 `●`, 연결 중이면 뒤에 `연결 중…`), 둘째 줄 `target()` 또는 `이 빌드에 없는 드라이버: {id}`
    - 버튼 `conn-connect`·`conn-edit`·`conn-delete`는 선택이 없거나 상태가 `Ready`가 아니면 쓸 수 없다. `conn-connect`는 없는 드라이버 항목에서도 쓸 수 없다. `conn-new`는 `Ready`일 때만.
    - 아래쪽: `conn-store-error`(있을 때), `conn-status`, `conn-notice`. 모두 `Label`
  - `connection_dialog.rs`
    - `pub struct ConnectionForm`(엔티티): 입력란 여섯 개, `save_password: bool`, `previous: Option<PasswordStorage>`, `error: Option<FieldError>`
      - `pub fn new(profile: Option<&ConnectionProfile>, keychain_supported: bool, window, cx) -> Self`: 새 연결이면 기본값, 편집이면 프로필 값(비밀번호 빈칸, 원래 `Keychain`이면 안내 문구를 placeholder로). 키체인 미지원이면 체크 상자를 끄고 쓸 수 없게 하며 미지원 문구를 옆에 둔다. 체크를 끄면 비밀번호 입력란을 `set_disabled(true)`
      - `pub fn input(&self, cx: &App) -> ProfileInput`, `pub fn typed_password(&self, cx: &App) -> SharedString`, `pub fn set_error(&mut self, error: Option<FieldError>, cx)`
      - `#[cfg(test)] pub enum FormField { Name, Host, Port, User, Password, Database }`
      - `#[cfg(test)] pub fn fill(&mut self, values: &[(FormField, &str)], window, cx)`, `#[cfg(test)] pub fn set_save_password(&mut self, on: bool, window, cx)`
    - `pub fn open_connection_dialog(window: &mut Window, cx: &mut App, form: Entity<ConnectionForm>, id: ConnectionId, driver: String, on_save: Rc<dyn Fn(ConnectionProfile, SecretChange, &mut App)>)`: 제목 `새 연결`/`연결 편집`. `on_ok`에서 `build_profile`과 `secret_change`를 부른다. 검증에 실패하면 `set_error` 후 `false`(닫지 않음)
    - `pub fn open_delete_confirm(window, cx, name: &str, on_confirm: Rc<dyn Fn(&mut Window, &mut App)>)`
  - `main_view.rs`
    - `pub struct Storage { pub config_dir: Option<PathBuf>, pub keychain: Arc<Keychain> }`
    - `MainView::new(window, cx, probes: Probes, drivers: Vec<Arc<dyn Driver>>, storage: Storage)`. 배치: 왼쪽 `ConnectionPanel`(너비 `PANEL_WIDTH`), 오른쪽 위아래로 에디터(35%)와 결과 표
    - `PanelEvent` 처리: `New`/`Edit` → `ConnectionForm`을 만들고 대화상자를 연다(`on_save`는 `store.upsert`). 열린 폼은 `dialog_form: Option<Entity<ConnectionForm>>`에 들고 있는다(테스트가 `fill`을 부른다). `Delete` → 확인 뒤 `store.remove`. `Connect(id)` → 이번 단계는 `Keychain` 방식만: `store.read_password` → `Some`이면 연결. 묻기(`Ask`, 항목 없음, 읽기 실패)는 4단계라 이번에는 상태를 `Failed`로 두지 않고 아무 일도 하지 않는다(4단계에서 채운다)
    - 드라이버는 프로필의 `driver`로 `drivers`에서 찾는다. 새 연결의 `driver`는 `drivers[0].id()`
    - 연결 시작 공통 함수: `fn start_connect(&mut self, config: ConnectionConfig, driver: Arc<dyn Driver>, name: String, active: Option<ConnectionId>, window, cx)`: 지금 세션을 버리고(`Connecting`) `session::connect`. 측정 모드도 이 함수를 쓴다(`name`은 `connection_label`, `active`는 `None`)
  - `main.rs`: `DADB_CONFIG_DIR`가 있으면 그 경로, 없으면 `default_config_dir()`. `Keychain::platform()`. `drivers()` 전부를 `Arc`로 넘긴다.

- [ ] **1. 실패하는 테스트 작성**
  - `io_worker.rs`
    - `job_result_comes_back`: `run(|| 7)`을 기다리면 `Some(7)`
    - `jobs_run_in_submission_order`: 공유 `Vec`에 0~49를 넣는 일 50개를 연달아 보내고 마지막 결과를 기다리면 `Vec`이 0~49 순서
  - `main_view.rs` 헤드리스(창 여는 도우미가 임시 폴더와 `Keychain::in_memory()`를 만들고 `TempDir`과 키체인을 돌려준다)
    - `empty_store_shows_empty_message`: 창을 열고 `settle` → `conn-empty`가 `저장된 연결이 없다`
    - `new_connection_is_listed_and_saved`: `conn-new` 클릭 → 폼 `fill`(이름 `로컬 PG`, 비밀번호 `s3cr3t-77`) → `conn-form-save` 클릭 → `("conn-item", 0)`이 보이고, `settle` 뒤 `connections.toml`에 `로컬 PG`가 있고 `s3cr3t-77`은 없다. 키체인 `get_password`가 `s3cr3t-77`
    - `connections_survive_reopening`: 위처럼 저장 → 창을 닫고 같은 폴더·같은 키체인으로 새 `MainView` → 목록에 `로컬 PG`
    - `invalid_port_keeps_dialog_open`: 포트 `abc`로 저장 → `conn-form-error`가 `포트는 1~65535 숫자다`, 대화상자가 열려 있고(`conn-form-save`가 보임) 목록은 비어 있다
    - `editing_keeps_password_when_left_blank`: 저장 → 편집으로 이름만 `로컬 PG 2`로 바꿔 저장 → 키체인 값은 그대로, 파일에는 새 이름
    - `switching_to_ask_deletes_keychain_entry`: 저장 → 편집에서 체크 해제 후 저장 → 키체인 `None`, 파일에 `password = "ask"`
    - `delete_asks_then_removes`: `conn-delete` → `conn-delete-cancel`이면 남음 → 다시 `conn-delete` → `conn-delete-confirm`이면 목록·파일·키체인에서 사라짐
    - `rapid_edits_leave_last_state_in_file`: `store.upsert`를 이름만 바꿔 20번 연달아 부른 뒤 `settle` → 파일의 이름이 20번째 값
    - `unreadable_file_is_not_overwritten`: 폴더에 `version = 2` 파일을 두고 창을 연다 → `conn-load-error`에 `읽지 못했다`와 파일 경로, `conn-new`를 쓸 수 없음, 파일 내용 그대로
    - `double_click_connects_with_keychain_password`: 비밀번호 `pw-1234`로 저장 → `("conn-item", 0)` 두 번 클릭 → `settle` → 상태 `Connected { name: "로컬 PG" }`, `conn-status`에 `pw-1234`가 없다
    - `wrong_password_shows_server_message_without_password`: 비밀번호 `wrong-9b1c`로 저장 후 연결 → `Failed`, 메시지에 `28P01`, `wrong-9b1c` 없음
    - `dialog_password_field_is_masked`: 새 연결 대화상자의 비밀번호 입력란이 가림 입력
    - 기존 테스트 옮기기: `connect_with` 도우미를 "저장된 연결을 만들고 두 번 클릭"으로 바꾼다. `window_shows_safety_notice`, `opening_window_does_not_connect`, 실행·취소 테스트는 그대로 통과해야 한다. `password_field_is_masked`, `connect_button_connects_and_shows_label`은 위 테스트로 바뀐다
  - `connection_panel.rs` 순수 함수: `status_texts`, `connect_error_texts`(옮김, 새 문구 `연결됨: {이름}`)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app` → 컴파일 실패
- [ ] **3. 구현**: 위 인터페이스대로. 대화상자 빌더 안에서는 엔티티를 만들지 않는다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app`
- [ ] **5. 실제 앱으로 대화상자의 한글 입력 먼저 확인**: `cargo build --release -p dadb-app` 뒤 실행해 새 연결 대화상자의 연결 이름 칸에서 한글 조합·확정·후보창 위치를 본다. 후보창이 어긋나면 원인을 조사해 `mydocs/troubleshootings/`에 남기고 G3에서 작업지시자에게 알린다.
- [ ] **6. 실행 파일 크기**: `target/release/dadb-app.exe` 크기를 기준값 40,551,936 B와 비교해 늘어난 몫을 적는다. `cargo tree -p dadb-app -e normal --target x86_64-pc-windows-msvc`로 새로 들어온 패키지를 적는다. `toml` 몫이 크면(300 KB 넘게) G3에서 JSON(수행계획서 4.4절 B안)을 다시 묻는다.
- [ ] **7. 공통 확인**: cargo 명령 세 가지와 `frame-probe` clippy
- [ ] **8. 단계 보고서**: `mydocs/working/task_18_stage3.md`. 수행계획서 3.2절의 "저장 실패는 알림으로"를 "패널에 남는 문구(`conn-store-error`)로"로 구체화했다고 적는다(다음 저장이 성공할 때까지 보여야 해서다).
- [ ] **9. `check_ime.ps1`**: 대상에 연결 이름을 더하고(`연결 이름`, `호스트`, `사용자`, `DB`), 확인 전에 UI Automation으로 `새 연결` 버튼을 눌러 대화상자를 연다(`InvokePattern`). 누를 수 없으면 단축키 `ctrl-alt-n`(액션 `NewConnection`)을 앱에 더하고 스크립트가 키로 연다. 끝나면 `conn-form-cancel`로 닫는다. 앱은 `DADB_CONFIG_DIR`를 빈 임시 폴더로 받는다. 이번 단계에서는 연결 이름 칸으로 한 번 돌려 동작만 확인하고, 기록용 전체 실행은 5단계에서 한다.
- [ ] **10. 커밋**: `Task #18: 3단계 - 연결 패널과 편집 대화상자`
- [ ] **11. G3 게이트**

---

## 4단계: 저장된 연결로 연결

**파일**
- 수정: `crates/app/src/connection_dialog.rs`(비밀번호 묻기), `crates/app/src/main_view.rs`(연결 흐름, 테스트), `crates/app/src/connection_panel.rs`(필요하면)
- 생성: `mydocs/working/task_18_stage4.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 3단계 전부
- 만드는 것
  - `connection_dialog.rs`
    - `pub struct PasswordPrompt`(엔티티): 가린 입력란 하나, 연결 이름, 이유 문구(`Option<String>`). `#[cfg(test)] pub fn fill(&mut self, password: &str, window, cx)`. MainView는 열린 것을 `prompt: Option<Entity<PasswordPrompt>>`에 든다
    - `pub fn open_password_prompt(window, cx, prompt: Entity<PasswordPrompt>, on_connect: Rc<dyn Fn(Password, &mut Window, &mut App)>)`: 제목 `{이름}에 연결`. 이유가 있으면 `conn-prompt-reason`에 보인다. 취소하면 아무것도 바꾸지 않는다.
  - `main_view.rs`의 `Connect(id)` 처리(수행계획서 3.5절 그림)
    - 드라이버가 없으면 아무것도 하지 않는다(패널이 이미 막는다. 이중 방어).
    - `pending: Option<Task<()>>`에 키체인 읽기를 둔다. 새 연결 요청이 오면 바꿔 끼워 앞의 것을 버린다.
    - `Keychain` → 읽기 결과 `Some` → `start_connect`. `None` → 묻기(이유 없음). `Err(e)` → 묻기(이유 `키체인에서 비밀번호를 읽지 못했다: {e}`)
    - `Ask` → 묻기
    - 묻기에서 연결을 누르면 `start_connect`. 연결 상태는 묻는 동안 바꾸지 않는다.
  - 연결된 항목
    - 편집: `store.upsert`만. 세션과 상태 그대로
    - 삭제: 확인 뒤 그 항목이 `active`면 먼저 연결을 끊는다(`Disconnected`, 실행 중이면 세션이 취소를 보낸다)

- [ ] **1. 실패하는 테스트 작성** (헤드리스)
  - `ask_storage_prompts_and_connects`: `Ask`로 저장 → 두 번 클릭 → `conn-prompt-password`가 보임, `pw`를 치고 `conn-prompt-connect` → `Connected`. 키체인은 여전히 `None`
  - `missing_keychain_entry_prompts`: `Keychain`으로 저장한 뒤 키체인 항목을 지우고 연결 → 묻기 대화상자, 이유 문구 없음
  - `keychain_read_failure_prompts_with_reason`: `fail_next(id, Access)` 뒤 연결 → `conn-prompt-reason`에 `키체인에서 비밀번호를 읽지 못했다`, 연결 상태는 그대로(`Disconnected`)
  - `cancelling_prompt_keeps_current_connection`: A(키체인)에 연결 → B(`Ask`) 연결 요청 → 묻기에서 `conn-prompt-cancel` → 상태 `Connected { name: A }`, `fake rows 10` 실행이 `Done { rows: 10 }`
  - `empty_saved_password_connects_without_prompt`: 새 연결을 비밀번호 빈칸으로 저장 → 연결 → 묻기 없이 `Connected`
  - `unknown_driver_cannot_connect`: 파일에 `driver = "nope"` 항목을 두고 창을 연다 → 항목에 `이 빌드에 없는 드라이버: nope`, 두 번 클릭해도 `FakeState::connects`가 0
  - `invalid_edit_while_connected_keeps_connection`(M-5): 연결된 항목을 편집해 포트 `abc`로 저장 → `conn-form-error` 표시, 상태 `Connected`, `fake rows 10` 실행이 `Done { rows: 10 }`
  - `editing_connected_profile_keeps_session`: 연결된 항목의 이름을 바꿔 저장 → 상태는 `Connected { name: 옛 이름 }`, 실행이 된다
  - `deleting_connected_profile_disconnects`: `fake sleep` 실행 중 그 항목 삭제 확인 → 상태 `Disconnected`, 실행은 `Cancelled { received: 0 }`, `FakeState::cancels == 1`
  - `later_connect_request_wins`: A·B 둘 다 `Keychain`. A 두 번 클릭 직후(기다리지 않고) B 두 번 클릭 → `settle` → `Connected { name: B }`, 패널 활성 항목 B
  - `probe_connect_bypasses_store`: `Probes { connect: Some(..) }`로 창을 연다 → `Connected { name: "postgres@localhost:5432/postgres" }`, 설정 폴더에 파일이 생기지 않는다
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app` → 새 테스트 실패
- [ ] **3. 구현**: 위대로
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app`
- [ ] **5. 실제 앱 확인**(로컬 Docker `postgres:18-alpine`, release 빌드, `DADB_CONFIG_DIR`는 임시 폴더)
  - 새 연결 저장 → 앱 재시작 → 목록에 남음 → 연결 → `SELECT 1`
  - `cmdkey /list:connection*`에 `connection/{id}/password.DA-DB`가 보이고, `connections.toml`에 비밀번호 문자열이 없다
  - 잘못된 비밀번호 → `연결 실패: …28P01…`, 비밀번호 없음
  - 삭제 → 파일과 `cmdkey` 목록 모두에서 사라짐
  - 결과를 단계 보고서에 적는다(화면 캡처는 `target/measure/` 아래, 커밋하지 않음)
- [ ] **6. 공통 확인**: cargo 명령 세 가지와 `frame-probe` clippy
- [ ] **7. 단계 보고서**: `mydocs/working/task_18_stage4.md`
- [ ] **8. 커밋**: `Task #18: 4단계 - 저장된 연결로 연결`
- [ ] **9. G3 게이트**

---

## 5단계: 확인·측정·문서

**파일**
- 생성: `scripts/fixtures/measure_connections.toml`(연결 10개, 모두 `password = "ask"`, 키체인을 쓰지 않는다)
- 수정: `scripts/measure_startup.ps1`, `scripts/measure_memory.ps1`, `scripts/measure_scroll.ps1`, `scripts/check_cancel.ps1`(실행마다 임시 폴더에 예시 파일을 복사해 `DADB_CONFIG_DIR`로 넘긴다), `scripts/check_ime.ps1`(필요하면)
- 수정: `CLAUDE.md`(5절 크레이트 목록에 `config`), `mydocs/tech/architecture.md`, `mydocs/tech/tech_stack.md`, `mydocs/manual/ime_checklist.md`, `mydocs/manual/perf_measurement.md`, `mydocs/README.md`(새 front matter 문서가 생겼을 때만)
- 생성: `mydocs/working/task_18_stage5.md`

- [ ] **1. 스크립트**: 위대로. 앱이 사용자 설정 폴더를 읽지 않는 것을 확인한다(스크립트 실행 전후 `%APPDATA%\DA-DB` 변화 없음).
- [ ] **2. 한글 입력**: `pwsh scripts/check_ime.ps1`. 대상 SQL 에디터, 연결 이름, 호스트, 사용자, DB. C1~C9, 체크리스트 1~5번(1·5번은 캡처로 판정)
- [ ] **3. 측정** (release, [성능 측정](../manual/perf_measurement.md) 절차, 예시 연결 파일)

  | 지표 | 명령 | 기준 |
  |---|---|---|
  | 콜드 스타트 | `measure_startup.ps1` 10회 | 1초 미만. #9 중앙값 208 ms와 비교 |
  | 대기 메모리 | `measure_memory.ps1 -Connect` 5회 | 150 MB 미만. #9 104.9 MB와 비교 |
  | 실행 파일 | 크기 | 기록. 40,551,936 B와 비교 |
  | 10만 행 스크롤 | `measure_scroll.ps1` 1280×800, 2560×1440, 유효 5회씩 | #17 새 기준(S1 0.5%, S2 0.1% 이하). 두 창에서 보이는 열 수를 함께 적고 #17 5단계와 비교 |
  | 쿼리 취소 | `check_cancel.ps1` 1회 | 다음 프레임 "취소 중", 서버 1초 안. 측정 모드 연결이 그대로 도는지 확인 |

- [ ] **4. 문서**
  - `CLAUDE.md` 5절: 크레이트 목록에 `config`(설정 파일과 키체인)를 더한다. app이 쓰는 크레이트에 `config`를 넣는다.
  - `architecture.md`: 크레이트 구조에 `config/`. "app과 드라이버 연결"의 "연결 정보: 저장하지 않는다"를 지우고 새 절 "연결 저장"(파일 형식과 호환 규칙, 키체인 항목 이름과 보관 범위, `dadb-io` 스레드, 연결 흐름 그림, `DADB_CONFIG_DIR`)을 쓴다. 그림의 `ConnectionBar`를 `ConnectionPanel`로.
  - `tech_stack.md`: 자격 증명 줄(`keyring-core` + `windows-native-keyring-store`, `Local`, macOS·Linux는 아직 없음), 설정 줄(`serde` + `toml` 1, `dirs`)
  - `ime_checklist.md`: Windows 자동 확인 대상(연결 이름 포함, 대화상자를 여는 방법)
  - `perf_measurement.md`: 스크립트가 예시 연결 파일을 쓴다는 것, 패널 때문에 표 폭이 줄었다는 것
  - 바꾼 문서의 `last_verified`를 오늘로
- [ ] **5. 공통 확인**: cargo 명령 세 가지, `frame-probe` clippy와 테스트, C1~C4
- [ ] **6. 단계 보고서**: `mydocs/working/task_18_stage5.md`(측정값, 한글 입력 결과, 측정 환경)
- [ ] **7. 커밋**: `Task #18: 5단계 - 확인·측정·문서`
- [ ] **8. G3 게이트**. 측정이 목표를 넘으면 여기서 멈추고 원인과 함께 보고한다.

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `mydocs/report/task_18_report.md`. 남은 일에 적을 것: macOS·Linux 키체인, 앱 두 개 동시 저장, 저장된 비밀번호를 빈 값으로 바꾸는 직접적인 방법, 오른쪽 클릭 메뉴와 패널 너비(#24에서)
- [ ] **2. 커밋**: `Task #18: 최종 보고서`
- [ ] **3. G4 게이트에서 멈추고 승인을 요청한다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **4. push와 PR 생성**: PR 템플릿을 따르고 `closes #18`로 끝낸다. 성능 측정값을 넣는다.
- [ ] **5. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **6. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
