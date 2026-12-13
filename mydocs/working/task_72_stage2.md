# Task #72 2단계 보고서: 비밀값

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

### 비밀번호 지우기 `crates/core/src/connection.rs` (18-29)

- `impl Drop for Password`: 버릴 때 내용을 `zeroize`로 0으로 덮는다. 공개 API(`new`, `expose`, 가린 `Debug`, `Clone`)는 그대로다.
- 이 값 밖의 사본(만들 때 넘긴 `String`의 원래 버퍼, 입력란의 글, 드라이버 크레이트가 만든 사본)은 덮지 못한다. 주석에 적었다.
- 의존성: 워크스페이스 `zeroize = { version = "1.9", default-features = false, features = ["alloc"] }`, core가 쓴다. 키링·russh·rustls가 이미 쓰던 1.9.2라 새 패키지가 없고, `Cargo.lock`에는 dadb-core의 의존성 한 줄만 늘었다(`cargo tree -p dadb-core -i zeroize -e normal`).

### 친 비밀값 `crates/config/src/profile.rs`

- `TypedPassword<'a> { Typed(&'a str), ClearToEmpty }`(18-24). `Debug`를 두지 않아 비밀번호가 찍히지 않는다.
- `secret_change(previous, next, typed: TypedPassword)`: 키체인→키체인 편집에서 `Typed("")`는 지금처럼 `Keep`, `ClearToEmpty`는 `Set("")`이다. 키체인에 두지 않으면 지금 규칙(`Delete`·`Keep`)을 따른다.
- `TypedSecrets { password: TypedPassword, ssh_password, ssh_passphrase }`(29-7). `secret_changes`는 종류마다 제 칸을 쓴다.

### 연결 대화상자 `crates/app/src/connection_dialog.rs`, `connection_dialog/ssh.rs`

- `ConnectionForm`
  - `save_password: bool` → `password_storage: PasswordStorage`(18-19).
  - 새 확인란 `빈 비밀번호로 바꾸기`(id `conn-clear-password`, 상태 `PasswordClear { Keep, ClearToEmpty }`). 원래 키체인에 둔 연결의 편집이고 지금도 키체인에 둘 때만 보인다. 켜면 비밀번호 칸을 비우고 막으며 "비워 두면 바꾸지 않는다" 안내를 뗀다. 확인란이 보이지 않을 때는 켜 두었어도 따르지 않는다.
  - 저장할 때 `TypedSecrets`를 SSH 두 칸으로 만든다.
- `SshForm`(29-7)
  - `secret` 한 칸 → `password`(접근성 이름 `SSH 비밀번호`, id `conn-form-ssh-password`)와 `passphrase`(접근성 이름 `키 암호`, id `conn-form-ssh-passphrase`). 지금 방식의 칸만 그린다. 방식을 오가도 각 칸의 값이 남는다.
  - `save_secret: bool` → `storage: PasswordStorage`(18-19). 확인란 이름(`키 암호를 키체인에 저장` 등)과 id는 그대로다(`check_ime.ps1`이 이름으로 찾는다).
  - `typed_secret` → `typed_password`, `typed_passphrase`. 키 암호 칸의 안내는 늘 키 암호 칸에 붙는다.
- 테스트용 `FormField::SshSecret` → `SshPassword`, `SshPassphrase`.

### 폼 참조 `crates/app/src/main_view.rs` (18-15, 29-4)

- `dialog_form`, `prompt`를 `Option<WeakEntity<…>>`로 바꿨다. 대화상자가 닫혀 빌더가 버려지면 폼과 입력란(친 DB·SSH 비밀값)도 버려진다. 테스트는 `upgrade`해서 쓴다. 설정 폼(`settings_form`)이 이미 같은 방식이다.

## 2. 계획과 달라진 점

- **SSH 칸의 접근성 이름**: 비밀번호 방식의 칸 이름이 "비밀번호"에서 "SSH 비밀번호"로 바뀌었다(계획대로). `check_ime.ps1`의 `$DialogFields`의 '비밀번호'는 연결 탭의 DB 비밀번호 칸이라 영향이 없다. 5단계 `check_ime`로 다시 본다.
- **빈 비밀번호 확인란의 안내**: 계획에 없던 것으로, 켜면 "비워 두면 바꾸지 않는다" 안내를 뗀다. 막힌 빈 칸에 그 안내가 남으면 확인란과 어긋나서다.
- **`add_key_connection`**: 계획대로 키 방식으로 바꾼 뒤 키 암호 칸을 채운다. 비밀번호 방식에서 친 `ssh-pw`가 저장되지 않는지(파일과 키체인)도 `saving_ssh_connection_writes_file_and_keychain`에서 본다.

## 3. 테스트와 확인 결과

### 새 테스트와 고친 테스트

- config
  - `clear_to_empty_sets_empty_password`(새): 키체인→키체인의 `ClearToEmpty`는 `Set("")`, `Typed("")`는 `Keep`, 묻기→키체인과 새 연결의 `ClearToEmpty`도 `Set("")`, 키체인→묻기는 `Delete`.
  - `ssh_kinds_use_their_own_typed_secret`(새): 두 칸에 `pw`·`pp`를 두면 키 방식은 키 암호만 `pp`, 비밀번호 방식은 SSH 비밀번호만 `pw`, 비밀번호→키는 SSH 비밀번호 `Delete`.
  - `ssh_secrets_follow_the_profile`, `secret_change_follows_the_table`: 새 타입으로 고쳤다. 표의 결과는 그대로다.
- app
  - `password_can_be_cleared_to_empty`(새, 18-24): 확인란을 켜면 비밀번호 칸이 비고 막히며 안내가 없다. 키체인을 끄면 확인란이 사라진다. 저장하면 키체인 값이 빈 글이다. 새 연결과 "연결할 때 묻기" 연결의 편집에는 확인란이 없다.
  - `closed_dialog_drops_form`(새, 18-15, 29-4): 편집 대화상자를 취소로 닫고 닫는 애니메이션 뒤에 그리면 폼이 버려진다. 묻는 창은 열려 있는 동안 살아 있고, 취소하면 버려진다.
  - `ssh_secrets_keep_separate_fields`(새, 29-7): 비밀번호 방식에서 `pw`, 키 방식에서 `pp`를 치고 오가면 각 칸이 남고, 지금 방식의 칸만 보인다. 키 방식으로 저장하면 키 암호만 `pp`이고 SSH 비밀번호 항목은 없다.
  - `add_key_connection`: 비밀번호 방식에서 `ssh-pw`를 친 뒤 키 방식으로 바꿔 키 암호를 채운다. `saving_ssh_connection_writes_file_and_keychain`이 `ssh-pw`가 파일에 없고 SSH 비밀번호 항목도 없는지 본다.
  - `ssh_fields_follow_checkbox_and_auth`: 키 방식에서 키 암호 칸만 보이는지 더 본다.

```text
test main_view::tests::closed_dialog_drops_form ... ok
test main_view::tests::edit_form_shows_blank_password_hint ... ok
test main_view::tests::editing_keeps_password_when_left_blank ... ok
test main_view::tests::password_can_be_cleared_to_empty ... ok
test main_view::tests::ssh_form::connection_row_shows_ssh ... ok
test main_view::tests::ssh_form::editing_ssh_keeps_secret_when_left_blank ... ok
test main_view::tests::ssh_form::error_in_hidden_tab_switches_to_it ... ok
test main_view::tests::ssh_form::saving_ssh_connection_writes_file_and_keychain ... ok
test main_view::tests::ssh_form::ssh_fields_follow_checkbox_and_auth ... ok
test main_view::tests::ssh_form::ssh_secrets_keep_separate_fields ... ok
test main_view::tests::ssh_form::tabs_are_shown_for_network_only ... ok
test main_view::tests::ssh_form::turning_off_tunnel_removes_ssh ... ok
test main_view::tests::ssh_form::typed_ssh_values_survive_toggle ... ok
test main_view::tests::switching_to_ask_deletes_keychain_entry ... ok
test profile::tests::clear_to_empty_sets_empty_password ... ok
test profile::tests::secret_change_follows_the_table ... ok
test profile::tests::ssh_kinds_use_their_own_typed_secret ... ok
test profile::tests::ssh_secrets_follow_the_profile ... ok
test connection::tests::password_exposes_its_text ... ok
test connection::tests::password_is_hidden_in_debug ... ok
```

`Password`가 버릴 때 0으로 덮는지는 테스트하지 않는다(버린 메모리를 읽는 것은 정의되지 않은 동작이다). 공개 동작은 core 테스트(`password_exposes_its_text`, `password_is_hidden_in_debug`)와 전체 테스트가 지킨다.

### 전체 확인

```text
$ cargo fmt --all --check
(출력 없음)
$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 24.51s
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 21.39s
$ cargo tree -p dadb-core -i zeroize -e normal
zeroize v1.9.2
└── dadb-core v0.1.0 (D:\BAK\Source\DA-DB\crates\core)
$ cargo test --workspace --no-fail-fast -- --test-threads=4
58 suites, 1995 passed, 0 failed, 21 ignored
```

### 변이 확인

하나씩 바꾸고 테스트를 돌린 뒤 되돌렸다(`cmp`로 확인). 7개 모두 잡혔다.

| | 바꾼 것 | 잡은 테스트 |
|---|---|---|
| M1 | config가 `ClearToEmpty`를 `Keep`으로 | `clear_to_empty_sets_empty_password` |
| M2 | 폼이 `ClearToEmpty`를 넘기지 않음 | `password_can_be_cleared_to_empty` |
| M3 | 키 암호가 SSH 비밀번호 칸을 씀(config) | `ssh_kinds_use_their_own_typed_secret` |
| M4 | 저장이 SSH 비밀번호 칸만 읽음(app, 칸을 하나로 되돌림) | `saving_ssh_connection_writes_file_and_keychain`, `ssh_secrets_keep_separate_fields`, `editing_ssh_keeps_secret_when_left_blank` |
| M5 | 편집 폼을 강한 참조로 붙잡음(`forget(clone)`) | `closed_dialog_drops_form` |
| M6 | 묻는 폼을 강한 참조로 붙잡음 | `closed_dialog_drops_form` |
| M7 | 확인란을 원래 키체인이 아닌 연결에도 보임 | `password_can_be_cleared_to_empty` |

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계는 같은 대화상자의 CA 파일·키 파일 칸과 `overlay_closable`을 고친다. 이 단계의 칸 이름·id를 그대로 쓴다.
