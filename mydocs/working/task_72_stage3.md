# Task #72 3단계 보고서: 경로와 대화상자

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

### 경로 `crates/config/src/path.rs`(새 파일)

- `clean_path(text) -> &str`: 앞뒤 공백을 떼고 같은 따옴표(`"`, `'`) 한 쌍으로 감쌌으면 벗긴다(29-6). 따옴표 안의 공백은 둔다.
- `is_usable_path(path) -> bool`: 절대 경로이거나 `~`, `~/…`, `~\…`로 시작한다. `~user/…`는 아니다.
- `expand_home(path, home)`: 앞의 `~`를 `home`으로 바꾼다. `~`인데 `home`이 없으면 `PathProblem::NoHome`.
- `resolve_path(path, home)`: `expand_home` 뒤에 절대 경로인지 본다. 아니면 `PathProblem::Relative`.
- `PathError { field: PathField, path, problem }`와 `PathField::{CaFile, KeyFile, DbFile}`. 글은 경로만 담는다.
  - `{CA 파일|SSH 키 파일|DB 파일} 경로가 상대 경로라 연결하지 않았다: {path}. 연결을 편집해 절대 경로로 고친다`
  - `사용자 폴더를 찾지 못해 {…} 경로의 ~를 풀 수 없다: {path}`
- 테스트 도우미 `abs(name)`(Windows `C:\dadb\{name}`, 그 밖 `/dadb/{name}`). Linux CI에서 `C:\…`는 상대 경로라서다.

### 폼 `crates/config/src/profile.rs`, `crates/config/src/ssh.rs` (19-4, 29-6)

- CA 파일·키 파일·파일 DB 칸은 `clean_path`로 다듬어 저장한다.
- 검증 모드의 CA 파일이 쓸 수 없는 경로면 `FieldError::RelativeCaFile`(`CA 파일은 절대 경로로 쓴다(~로 시작해도 된다)`), 키 파일이면 `FieldError::RelativeKeyFile`(`키 파일은 절대 경로로 쓴다(~로 시작해도 된다)`, `is_ssh()`가 참이라 SSH 탭을 연다). 파일 DB는 상대 경로도 받는다(지금처럼).
- `ConnectionProfile::with_home(home) -> Result<ConnectionProfile, PathError>`: 연결할 때 쓸 사본. CA·키 경로는 `resolve_path`, 파일 DB 경로는 `expand_home`만 한다. 저장한 프로필은 `~` 그대로다.

### 연결 파일 읽기 `crates/config/src/file.rs` (19-2, 29-6)

- `tls_ca_file`, `key_file`, `path`의 따옴표 한 쌍을 벗겨 읽는다. `~`는 그대로 둔다.
- 빈 `tls_ca_file`(공백뿐 포함)은 없는 것으로 읽는다. "전체 검증"이면 OS 인증서 저장소로 검증하고, "CA만 검증"이면 지금의 "tls_ca_file이 있어야 한다" 오류다. 빈 `key_file`도 없는 것으로 본다(키 방식이면 지금의 오류).
- 손으로 고친 상대 경로는 읽기는 한다. 연결할 때 거절한다(수행계획서 3.4절 A).

### 앱 `crates/app/src/main_view.rs`, `main.rs`, `connection_dialog.rs`, `connection_panel.rs`

- `Storage.home: Option<PathBuf>`(새 칸). `main.rs`는 `std::env::home_dir()`(환경 변수만 읽는다)를, 테스트는 임시 폴더 아래 `home`을 넣는다. `MainView.home`에 둔다.
- `connect_saved_now`: 드라이버를 찾은 뒤 `with_home`을 부른다. 거절이면 `request_blocked`로 연결 행에 까닭을 보이고 멈춘다. 키체인을 읽거나 SSH에 로그인하기 전이다. 통과하면 푼 사본으로 연결한다.
- 연결 편집 대화상자와 비밀번호 묻는 창에 `overlay_closable(false)`(18-16). Esc와 취소·닫기 단추는 그대로 닫는다.
- 연결 행의 파일 DB 대상은 `text_ellipsis_middle()`(28-7). 네트워크 대상은 지금처럼 끝을 줄인다. 행 그리기가 clippy `too_many_lines`에 걸려 대상 줄을 `target_line`으로 뺐다.

### `scripts/check_ime.ps1`

- C3(Enter로 저장)의 CA 파일·키 파일 칸은 영문 `~/`를 먼저 넣고 저장된 값 `~/한글`을 본다. `Send-Text`에 `/`(VK_OEM_2)와 `~`(Shift+VK_OEM_3)를 더했다.
- SSH 탭을 열 때 키 파일 칸에 `x` 대신 `~/x`를 넣는다. CA·키 파일 칸의 케이스가 끝나면 `~/x`로 되돌려 다음 칸의 C3 저장이 상대 경로로 막히지 않게 한다.
- 실행은 5단계에서 한다. 이 단계에서는 구문만 확인했다.

## 2. 계획과 달라진 점

- **사용자 폴더를 `Storage`로 받음**: 계획은 `MainView::new`에서 `std::env::home_dir()`를 부르는 것이었다. 테스트가 `~` 경로로 연결할 때 실제 사용자 폴더에 기대지 않게 `Storage.home`으로 받는다. 실행 파일의 동작은 같다.
- **`expand_home` 공개**: 파일 DB는 상대 경로를 받으므로 `~`만 푸는 함수가 따로 필요했다.
- **`check_ime.ps1`의 앞부분**: 계획은 절대 경로 앞부분(`C:\…`)을 넣는 것이었다. `Send-Text`는 `:`와 `\`를 보내지 못하고, `~/`는 글쇠 두 개로 보낼 수 있으며 새 규칙에 맞는 경로라서 `~/`로 했다. UI Automation `ValuePattern`은 쓰지 않았다.
- **바뀐 지금 테스트**: 폼을 거치는 CA·키 파일 경로를 `abs(…)`로 바꿨다(`ssh_input`, `build_profile_builds_tls_mode`, `ssh_form.rs`, `edit_dialog_shows_saved_tls_mode`). `saved_tls_mode_reaches_driver`는 `~/certs/ca.pem`을 저장해 파일에는 `~` 그대로, 드라이버에는 푼 경로가 가는지 본다. `missing_secrets_are_asked_together`의 키 파일 `id_ed25519`(상대 경로)는 `~/.ssh/id_ed25519`로 바꿔 SSH 연결기에 푼 경로가 가는지 본다.

## 3. 테스트와 확인 결과

### 새 테스트

- config `path`
  - `clean_path_strips_one_pair_of_quotes`: `"C:\a b\k"`→`C:\a b\k`, `'~/k'`→`~/k`, 짝이 맞지 않으면 그대로, 한 쌍만 벗긴다, 따옴표 안 공백은 둔다.
  - `tilde_is_expanded_with_home`: `~/.ssh/id`·`~\.ssh\id`·`~`를 푼다. `~user/x`와 `id_ed25519`는 `Relative`, 사용자 폴더가 없으면 `NoHome`. `expand_home`은 상대 경로를 그대로 둔다.
  - `usable_paths_are_absolute_or_home`, `path_error_tells_field_and_path`
- config `file`
  - `empty_ca_file_is_none`(19-2): `verify-full`의 `tls_ca_file = ""`는 CA 없음, `verify-ca`의 공백뿐인 CA는 오류.
  - `quoted_paths_in_file_are_cleaned`(29-6): CA·키·파일 DB 경로의 따옴표를 벗기고 `~`는 둔다.
- config `profile`
  - `relative_paths_are_refused_in_form`(19-4): 상대 CA는 `RelativeCaFile`, 상대 키는 `RelativeKeyFile`(`is_ssh`), `~`와 절대 경로와 따옴표로 감싼 경로는 받는다. 검증하지 않는 모드는 CA 칸을 보지 않는다. 파일 DB는 상대 경로도 받는다.
  - `with_home_resolves_and_refuses`: `~` 키 파일을 풀고 저장한 프로필은 그대로다. 사용자 폴더가 없으면 `NoHome`, 손으로 고친 상대 CA는 `Relative`, 파일 DB는 `~`만 푼다.
- app
  - `relative_ca_file_is_refused_before_connect`: 상대 CA 경로를 담은 파일을 미리 쓰고 연결하면 연결 행에 까닭이 보이고, 묻는 창이 뜨지 않으며(키체인을 읽지 않았다) 연결기가 불리지 않는다.
  - `outside_click_keeps_connection_dialog`(18-16): 편집 대화상자와 묻는 창이 바깥(`conn-status`)을 눌러도 남는다. 취소는 닫는다.

```text
test file::tests::empty_ca_file_is_none ... ok
test file::tests::quoted_paths_in_file_are_cleaned ... ok
test main_view::tests::edit_dialog_shows_saved_tls_mode ... ok
test main_view::tests::outside_click_keeps_connection_dialog ... ok
test main_view::tests::relative_ca_file_is_refused_before_connect ... ok
test main_view::tests::saved_tls_mode_reaches_driver ... ok
test main_view::tests::ssh::missing_secrets_are_asked_together ... ok
test path::tests::clean_path_strips_one_pair_of_quotes ... ok
test path::tests::path_error_tells_field_and_path ... ok
test path::tests::tilde_is_expanded_with_home ... ok
test path::tests::usable_paths_are_absolute_or_home ... ok
test profile::tests::relative_paths_are_refused_in_form ... ok
test profile::tests::with_home_resolves_and_refuses ... ok
```

28-7(가운데 줄임)은 헤드리스로 볼 수 없다(접근성 글은 전체다). 5단계 화면 캡처로 본다.

### 전체 확인

```text
$ cargo fmt --all --check
(출력 없음)
$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 14.35s
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 15.53s
$ cargo test --workspace --no-fail-fast -- --test-threads=4
58 suites, 2005 passed, 0 failed, 21 ignored
$ pwsh -NoProfile -Command '[System.Management.Automation.Language.Parser]::ParseFile(... scripts/check_ime.ps1 ...)'
parse errors: 0
```

clippy가 처음에 `needless_pass_by_value`(`network_tls`가 CA 경로를 소비하지 않음, `&str`로 받게 고침)와 `too_many_lines` 둘(연결 행 그리기는 `target_line`으로 빼고, `MainView::new`는 드라이버 선택지를 한 줄로 넣음)을 냈다.

### 변이 확인

하나씩 바꾸고 테스트를 돌린 뒤 되돌렸다(`cmp`로 확인). 9개 모두 잡혔다.

| | 바꾼 것 | 잡은 테스트 |
|---|---|---|
| M1 | 따옴표를 떼지 않음(파일 읽기로 봄) | `quoted_paths_in_file_are_cleaned` |
| M1b | 같은 변이(순수 함수로 봄) | `clean_path_strips_one_pair_of_quotes` |
| M2 | 폼이 상대 CA 경로를 받음 | `relative_paths_are_refused_in_form` |
| M3 | 폼이 상대 키 경로를 받음 | `relative_paths_are_refused_in_form` |
| M4 | 연결 전 `with_home`을 빼기(거절) | `relative_ca_file_is_refused_before_connect` |
| M4b | 같은 변이(`~` 풀기) | `saved_tls_mode_reaches_driver` |
| M5 | 편집 대화상자의 `overlay_closable(false)` 빼기 | `outside_click_keeps_connection_dialog` |
| M6 | 묻는 창의 `overlay_closable(false)` 빼기 | `outside_click_keeps_connection_dialog` |
| M7 | 빈 CA 경로를 없는 것으로 보지 않음 | `empty_ca_file_is_none` |

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계의 `load_ca_roots`(TLS)와 SSH 키 파일 읽기는 이제 절대 경로만 받는다. 드라이버·SSH 크레이트는 바꾸지 않는다.
- 28-7(가운데 줄임)과 `check_ime.ps1`은 5단계에서 화면 캡처와 실행으로 본다.
