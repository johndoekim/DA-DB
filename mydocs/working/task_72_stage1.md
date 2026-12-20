# Task #72 1단계 보고서: 연결 파일과 키체인

| 항목 | 값 |
|---|---|
| 이슈 | #72 |
| 브랜치 | `task/72-connection-polish` |
| 마일스톤 | P2 |
| 수행계획서 | [task_72.md](../plans/task_72.md) |
| 구현계획서 | [task_72_impl.md](../plans/task_72_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 연결 파일 `crates/config/src/file.rs`

- `StoredConnections`(새 타입): 연결 파일 폴더와, 이 앱이 마지막으로 읽거나 쓴 파일 내용(없던 파일은 `None`)을 든다.
  - `load(dir)`: 파일을 읽어 내용을 기억하고 목록을 돌려준다. UTF-8이 아니면 `LoadError::Io(InvalidData)`다.
  - `save(&mut self, profiles)`: 지금 파일을 읽어 기억한 내용과 다르면 `SaveError::Changed`로 쓰지 않는다(18-23). 같으면 지금처럼 임시 파일에 쓰고 이름을 바꾼 뒤 쓴 내용을 기억한다. 실패하면 기억한 내용은 그대로다.
- `SaveError::Changed`(`다른 곳에서 파일이 바뀌었다`).
- `load_connections`는 `StoredConnections::load`를 쓰고, `save_connections`는 쓰기를 `write_connections`로 나눴다. 두 함수의 동작은 그대로다.

### 키체인 `crates/config/src/keychain.rs`, `crates/config/src/profile.rs`

- `Keychain::fail_always`·`stop_failing`(`test`·`test-support`): 켜 둔 항목의 읽기·쓰기·지우기가 모두 접근 실패다. 한 작업 안의 쓰기와 지우기를 함께 실패하게 할 때 쓴다. `fail_next`는 그대로다.
- `SecretChanges::delete_all()`: 연결을 지울 때의 키체인 일(모든 종류 지우기)을 값으로 나타낸다.

### 연결 저장소 `crates/app/src/connection_store.rs`

- 작업 스레드 쪽 상태 `DiskState { file: Option<StoredConnections>, pending: Vec<SecretJob> }`를 `Arc<Mutex>`로 모든 작업에 넘긴다. 읽기 작업이 `file`을 채운다. 잠금 독은 그 값을 그대로 쓴다(파일 내용과 할 일 목록이라 반쯤 바뀐 값이 없다).
- `upsert`·`remove`는 클로저 대신 `SecretJob { id, changes }`를 `persist`에 넘긴다. 작업은 `save_and_sync`다.
  - 파일 저장이 실패하면(`Io`, `Changed`) 키체인 일을 하지 않고 `pending`에 남긴다(18-10, 18-17). 파일에 없는 변경의 비밀번호를 먼저 쓰거나, 파일에 남은 연결의 비밀번호를 먼저 지우지 않는다.
  - 저장이 성공하면 남긴 일을 먼저, 새 일을 뒤에 한다. 다시 한 일이 또 실패하면 버리고(끝없이 다시 하지 않는다) 모두 한 뒤 처음 실패 글을 알린다.
  - 알림 글: 파일 바뀜은 `다른 곳에서 연결 파일이 바뀌어 이 변경을 저장하지 않았다. 앱을 다시 열면 바뀐 파일을 읽는다(이 창의 변경은 잃는다)`, 쓰기 실패는 지금 글(`연결 목록을 저장하지 못했다: {err}. 앱을 닫으면 이 변경은 사라진다`)이다.
- 새 비밀값을 키체인에 쓰지 못하면 옛 항목을 지운다(18-11, `set_secret`). 남겨 두면 다음 연결이 옛 비밀번호를 쓴다.
  - 지웠으면 지금 글 `{label}를 키체인에 저장하지 못했다: {err}. 연결할 때 묻는다`
  - 지우기도 실패하면 `{label}를 키체인에 저장하지 못했고 옛 {label}도 지우지 못했다: {err}. 연결하면 옛 {label}를 쓴다`
- `read_secrets`는 `pending`의 마지막 일부터 그 연결·종류의 일을 본다(`pending_secret`). `Set`이면 그 값, `Delete`면 없음, 없으면 키체인이다. 저장이 실패한 뒤 연결해도 화면의 목록과 같은 비밀번호로 연결한다.

### 시작 `crates/app/src/main.rs` (18-20)

- `ConfigDirLookup`: `main`의 처음에 OS 설정 폴더 찾기(`dadb_config::default_config_dir`, Windows 셸 API, 첫 호출 3.0~4.6 ms)를 `dadb-config-dir` 스레드로 띄우고, `open_main_window`가 드라이버 목록을 만든 뒤 `join`한다. 환경 변수 `DADB_CONFIG_DIR`가 있으면 스레드를 띄우지 않는다. 스레드를 띄우지 못하거나 스레드가 패닉하면 그 자리에서 찾는다.

### 의존성 `Cargo.toml` (18-18)

- `windows-native-keyring-store = { version = "1", default-features = false }`. 기본 기능 `search`(정규식으로 항목 찾기, `regex` 의존)를 끈다. 앱은 항목을 찾지 않는다.

## 2. 계획과 달라진 점

- **`main.rs`의 모양**: 계획은 `spawn_config_dir() -> Option<JoinHandle<Option<PathBuf>>>`였다. 환경 변수로 받은 폴더, 띄운 스레드, 띄우지 못해 바로 찾은 폴더를 한 값으로 넘기려고 열거형 `ConfigDirLookup { Ready, Finding }`으로 했다. 동작은 계획과 같다.
- **`SecretChanges::delete_all()` 추가**: `remove`가 클로저 대신 값을 넘기게 되어 "모두 지우기"를 값으로 나타낼 생성자가 필요했다.
- **저장을 막는 방법**: 계획은 임시 파일 경로에 폴더를 두는 것이었다. 임시 파일 이름은 실행마다 다르므로 연결 파일 자리에 폴더를 두었다. 이러면 저장 전 읽기가 실패해 `Io` 에러가 된다.
- **테스트 나누기**: 계획의 `failed_save_keeps_keychain_work_for_next_save`는 연결 지우기였다. 편집(새 비밀번호, 18-10)과 지우기(18-17)를 따로 보려고 `failed_remove_deletes_password_on_next_save`를 더했다.
- **연결에 쓴 비밀번호 보기**: 가짜 드라이버는 받은 비밀번호를 적지 않는다. 대신 `wrong`으로 시작하는 비밀번호를 거절하므로, 옛 비밀번호를 `wrong-old`, 새 비밀번호를 `pw-new`로 두고 연결이 되는지로 본다.

## 3. 테스트와 확인 결과

### 새 테스트

- config
  - `stale_save_is_refused`: 읽은 뒤 다른 내용으로 파일을 쓰면 `save`가 `Changed`이고 파일은 그 내용 그대로다.
  - `saves_in_a_row_are_not_stale`, `missing_file_then_created_elsewhere_is_stale`, `failed_save_keeps_what_was_read`
  - `fail_always_fails_every_call_until_stopped`
- app(`main_view.rs` 테스트 모듈)
  - `failed_save_keeps_keychain_work_for_next_save`(18-10): 저장이 막힌 채 비밀번호를 바꾸면 `conn-store-error`가 보이고 키체인은 옛 값이다. 막은 것을 풀고 다시 저장하면 새 값이다.
  - `failed_remove_deletes_password_on_next_save`(18-17): 저장이 막힌 채 연결을 지우면 비밀번호가 남는다. 다음 저장이 성공하면 지워진다.
  - `connect_after_failed_save_uses_pending_password`: 저장이 막힌 채 바꾼 비밀번호로 연결한다.
  - `keychain_write_failure_removes_old_password`(18-11): 쓰기가 실패하면 옛 비밀번호를 지우고 알림 글이 `…연결할 때 묻는다`이며, 연결하면 묻는 창이 뜬다. 알림에 새 비밀번호가 없다.
  - `keychain_write_and_delete_failure_tells_old_password_stays`: 지우기도 실패하면 옛 비밀번호가 남았다고 알린다.
  - `file_changed_elsewhere_is_not_overwritten`(18-23): 다른 곳에서 바뀐 파일을 덮어쓰지 않고 바뀜 글을 알린다. 키체인도 바꾸지 않는다.

```text
test file::tests::failed_save_keeps_what_was_read ... ok
test file::tests::missing_file_then_created_elsewhere_is_stale ... ok
test file::tests::saves_in_a_row_are_not_stale ... ok
test file::tests::stale_save_is_refused ... ok
test keychain::tests::fail_always_fails_every_call_until_stopped ... ok
test main_view::tests::connect_after_failed_save_uses_pending_password ... ok
test main_view::tests::failed_remove_deletes_password_on_next_save ... ok
test main_view::tests::failed_save_keeps_keychain_work_for_next_save ... ok
test main_view::tests::file_changed_elsewhere_is_not_overwritten ... ok
test main_view::tests::keychain_write_and_delete_failure_tells_old_password_stays ... ok
test main_view::tests::keychain_write_failure_removes_old_password ... ok
test main_view::tests::rapid_edits_leave_last_state_in_file ... ok
```

### 전체 확인

```text
$ cargo fmt --all --check
(출력 없음)
$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 7.76s
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 10.35s
$ cargo test --workspace --no-fail-fast -- --test-threads=4
58 suites, 1990 passed, 0 failed, 21 ignored
```

### 18-18 기능과 크기

```text
$ cargo tree -e features -i windows-native-keyring-store   (끄기 전)
windows-native-keyring-store v1.1.0
├── windows-native-keyring-store feature "default"
...
└── windows-native-keyring-store feature "search"
$ cargo tree -e features -i windows-native-keyring-store | grep -E "windows-native-keyring-store (v|feature)"   (끈 뒤)
windows-native-keyring-store v1.1.0
```

`cargo build --release -p dadb-app`, 같은 빌드 폴더, 1단계 코드에서 기능만 바꿔 견줬다(앱은 띄우지 않았다).

| | 실행 파일 바이트 |
|---|---|
| `search` 켬 | 56,069,120 |
| `search` 끔 | 56,053,760 (−15,360) |

`regex`는 GPUI(`gpui-base`, `gpui-component`, `gpui-pre`)도 써서 빠지지 않는다. 줄어든 것은 키링 저장소의 찾기 코드다.

### 변이 확인

하나씩 바꾸고 테스트를 돌린 뒤 되돌렸다(`cmp`로 확인). 9개 모두 잡혔다.

| | 바꾼 것 | 잡은 테스트 |
|---|---|---|
| M1 | `save`가 파일을 견주지 않는다 | config `stale_save_is_refused`, app `file_changed_elsewhere_is_not_overwritten` |
| M2 | 쓴 내용을 기억하지 않는다 | `saves_in_a_row_are_not_stale` |
| M3 | 저장 실패 때 키체인 일을 남기지 않는다 | `failed_save_keeps_keychain_work_for_next_save`, `failed_remove_deletes_password_on_next_save`, `connect_after_failed_save_uses_pending_password` |
| M4 | 저장 성공 때 남긴 일을 다시 하지 않는다 | `failed_save_keeps_keychain_work_for_next_save`, `failed_remove_deletes_password_on_next_save` |
| M5 | 비밀값을 읽을 때 남긴 일을 보지 않는다 | `connect_after_failed_save_uses_pending_password` |
| M6 | 쓰기 실패 때 옛 항목을 지우지 않는다(18-11) | `keychain_write_failure_removes_old_password`, `keychain_write_and_delete_failure_tells_old_password_stays` |
| M7 | 바뀜 글을 쓰기 실패 글로 바꾼다 | `file_changed_elsewhere_is_not_overwritten` |
| M8 | `fail_always`가 실패하게 하지 않는다 | `fail_always_fails_every_call_until_stopped` |

M7은 처음에 match 갈래를 막는 변이로 했다가 컴파일 에러가 나서 글을 바꾸는 변이로 다시 했다.

남긴 일을 다시 할 때 하나가 또 실패해도 나머지를 하는 동작(모두 한 뒤 처음 실패를 고르기)은 테스트가 없다. 한 연결 안에서 종류마다 모두 하는 `for_each_secret`도 전부터 직접 보는 테스트가 없다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계는 `TypedSecrets`와 연결 대화상자를 고친다. 저장소의 `upsert`가 받는 `SecretChanges`는 그대로라 1단계와 겹치지 않는다.
- 실행 파일 크기는 5단계에서 main과 다시 견준다.
