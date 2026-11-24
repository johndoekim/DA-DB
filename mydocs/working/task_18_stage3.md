# Task #18 3단계 보고서: 연결 패널과 편집 대화상자

| 항목 | 값 |
|---|---|
| 이슈 | #18 |
| 브랜치 | `task/18-connection-management` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_18.md](../plans/task_18.md) |
| 구현계획서 | [task_18_impl.md](../plans/task_18_impl.md) |
| 작성일 | 2026-11-24 |
| 승인 | 2026-11-24 (G3) |

## 1. 한 일

- **`io_worker.rs`**: 이름이 `dadb-io`인 스레드 하나가 받은 일을 받은 순서대로 한다.
  - `run(job)`은 기다릴 수 있는 future를 돌려준다. 스레드가 없어졌으면 `None`이다.
  - `IoWorker`를 버려도 줄 서 있던 일은 마치고 끝난다.
- **`connection_store.rs`** (`ConnectionStore`, 화면이 아닌 모델)
  - 앱을 띄울 때 `dadb-io` 스레드에서 연결 파일을 읽는다.
  - 상태는 `Loading`, `Ready`, `Unreadable { message }` 셋이다. 설정 폴더가 없거나 스레드를 띄우지 못해도 `Unreadable`이다.
  - `upsert`, `remove`
    - 목록은 바로 바꾸고, 파일 저장과 키체인 변경은 `dadb-io` 스레드에 차례로 보낸다(파일이 먼저).
    - 실패하면 `save_error`에 문구를 두고, 다음 저장이 성공하면 지운다.
    - `Ready`가 아니면 아무것도 하지 않는다. 그래서 읽지 못한 파일을 덮어쓰지 않는다.
  - `read_password`: 같은 `dadb-io` 줄을 거친다. 그래서 방금 저장한 값을 읽는다.
  - `CONFIG_DIR_ENV = "DADB_CONFIG_DIR"`
- **`connection_panel.rs`** (`ConnectionPanel`, 창 왼쪽 240px)
  - 머리글과 `+ 새 연결` 버튼, 목록, 연결·편집·삭제 버튼, 저장 실패 문구, 연결 상태, 안전 안내를 둔다.
  - 목록 항목은 두 줄이다: 이름(지금 연결이면 앞에 `●`, 연결 중이면 뒤에 `연결 중…`)과 `사용자@호스트:포트/DB`. 이 빌드에 없는 드라이버면 둘째 줄이 `이 빌드에 없는 드라이버: {id}`다.
  - 클릭하면 선택하고, 두 번 클릭하면 연결한다.
  - 버튼은 선택이 없거나 목록을 고칠 수 없으면 비활성이다. 연결 버튼은 없는 드라이버 항목에서도 비활성이다.
  - 할 일은 `PanelEvent { New, Edit, Delete, Connect }`로 `MainView`에 알린다.
  - `connection_bar.rs`의 `ConnectionStatus`, `status_text`, `connect_error_text`, `SAFETY_NOTICE`를 옮겼다.
    - `ConnectionStatus`의 `Connecting`·`Connected`가 이름을 든다.
    - `연결됨: {이름}`으로 보인다. 전에는 `사용자@호스트:포트/DB`였다.
- **`connection_dialog.rs`**
  - `ConnectionForm`
    - 입력란 여섯 개와 "비밀번호를 키체인에 저장" 체크 상자를 둔다. 체크를 끄면 비밀번호 입력란이 비활성이 된다. 키체인이 없는 OS에서는 체크 상자가 비활성이고 미지원 문구를 보인다.
    - 편집할 때 비밀번호는 비어 있다. 원래 키체인 방식이면 안내 문구 "비워 두면 바꾸지 않는다"를 보인다.
  - `open_connection_dialog`
    - 저장 버튼은 `DialogAction` 안에 있어 `on_ok`로 이어진다. Enter도 저장이다.
    - `build_profile`로 검증하고, 실패하면 폼 안에 문구를 보이고 닫지 않는다(연결 상태는 건드리지 않는다).
    - 통과하면 `secret_change`로 키체인에 할 일을 정해 `ConnectionStore::upsert`에 넘긴다.
    - 열면 연결 이름 칸에 포커스를 준다.
  - `open_delete_confirm`: `'{이름}' 연결을 삭제할까요?`
- **`main_view.rs`**
  - 배치: 왼쪽 연결 패널, 오른쪽 위아래로 에디터(35%)와 결과 표
  - `MainView::new(.., drivers: Vec<Arc<dyn Driver>>, storage: Storage)`
  - 새 연결은 목록의 첫 드라이버 id로 만든다. 연결할 때는 저장된 `driver` id로 드라이버를 찾는다.
  - **연결**: 두 번 클릭이나 연결 버튼으로 시작한다.
    - 키체인 방식이면 `read_password`로 비밀번호를 얻은 뒤에 지금 연결을 닫고 연결한다.
    - "연결할 때 묻기", 항목 없음, 읽기 실패는 4단계에서 채운다. 지금은 아무 일도 하지 않는다.
  - 공통 연결 시작 함수 `start_connect(config, driver, name, active)`를 두었다. 측정 모드 연결도 이 함수를 쓴다(이름은 `connection_label`, 활성 항목 없음).
  - **삭제**: 확인을 받은 뒤, 지금 연결된 항목이면 먼저 연결을 끊고 지운다.
- **`main.rs`**: `DADB_CONFIG_DIR`가 있고 비어 있지 않으면 그 폴더, 없으면 `default_config_dir()`를 쓴다. 키체인은 `Keychain::platform()`이고, 드라이버는 목록 전체를 넘긴다.
- **`connection_bar.rs`를 지웠다.** 검증은 `dadb_config::build_profile`, 라벨은 `dadb_config::connection_label`로 옮겼다(1단계).
- **`scripts/check_ime.ps1`**
  - 대상에 연결 이름을 더했다. 대상은 에디터, 연결 이름, 호스트, 사용자, DB다.
  - 대화상자 입력란 앞에서 `+ 새 연결`을 UI Automation `InvokePattern`으로 눌러 대화상자를 연다. 그 패턴이 없을 때 쓰려고 버튼 가운데를 마우스로 누르는 길도 넣었다.
  - 앱은 빈 임시 폴더를 `DADB_CONFIG_DIR`로 받는다.
  - 대화상자를 열면 "비밀번호를 키체인에 저장"을 끈다(`TogglePattern`).
  - 대화상자의 C3는 다르게 판정한다(2절).
  - 끝난 뒤 임시 연결 파일의 id로 키체인 항목이 남았는지 보고, 남았으면 지우고 실패로 센다.

## 2. 계획과 달라진 점

- **대화상자에서 C3(조합 중 Enter)는 저장이다.**
  - 첫 실행에서 연결 이름 C3가 대화상자를 닫고 연결을 저장했다. 한국어 IME는 조합을 확정하면서 Enter도 앱에 넘긴다. 대화상자는 Enter를 저장으로 받는다(GPUI Kit `Dialog`의 `enter` → `Confirm`).
  - 이것은 정상 동작으로 봤다. 브라우저 검색창에 "한글"을 치고 Enter를 누르면 바로 검색되는 것과 같다.
  - 저장된 이름이 `한글`이어서 마지막 글자도 사라지지 않았다.
  - 그래서 대화상자 입력란의 C3는 "Enter로 저장되고 저장된 칸 값이 `한글`"로 판정하고, 대화상자를 다시 열어 다음 케이스를 돈다.
- **첫 실행이 실제 키체인에 항목을 남겼다.**
  - 첫 실행의 C3 저장은 체크 상자가 켜진 채라, 빈 비밀번호를 실제 자격 증명 관리자에 썼다(`connection/1795504805648471200/password.DA-DB`).
  - 바로 `cmdkey /delete`로 지웠다. 지운 뒤 `DA-DB` 항목은 0개였다.
  - 스크립트가 대화상자를 열면 체크 상자를 끄고, 끝난 뒤 남은 항목을 확인하게 고쳤다. 고친 뒤 실행에서는 항목이 생기지 않았다(3절).
- **`check_ime.ps1`은 대화상자를 취소로 닫지 않는다.** 마지막에 앱을 끝내고, 설정 폴더는 임시 폴더라 정리할 것이 없다. `InvokePattern`이 동작해서 단축키(`ctrl-alt-n`)는 넣지 않았다.
- **저장 실패는 알림 대신 패널의 문구(`conn-store-error`)로 보인다.** 다음 저장이 성공할 때까지 남아 있어야 해서다. 수행계획서 3.2절의 "알림"을 이렇게 구체화했다.
- **새 문구 하나**: 키체인 항목을 지우지 못하면 `비밀번호를 키체인에서 지우지 못했다: {원인}`. 구현계획서 문구표에 없던 경우다.
- **인터페이스를 조금 더했다**
  - `ConnectionPanel::active()`: 지금 연결된 항목을 지울 때 쓴다.
  - 테스트 전용 `ConnectionStore::is_idle()`와 저장 수 `pending`: 테스트가 파일·키체인 쓰기가 끝날 때까지 기다린다.
  - `ConnectionForm::password_placeholder()`(테스트 전용), `focus_name()`
  - 목록 항목 라벨 id `("conn-name", 순번)`, `("conn-target", 순번)`: 테스트가 보이는 문구를 읽는다.
- **`set_save_password`는 테스트 전용이 아니다.** 체크 상자도 이 함수를 쓴다.
- **`FormField`는 테스트가 쓰는 세 칸(이름, 포트, 비밀번호)만 둔다.** 쓰지 않는 변형이 경고(`dead_code`)를 낸다.
- **`IoWorker::run`을 제네릭으로 바꿨다.** edition 2024에서는 반환 future가 `&self` 수명을 잡는다. 그래서 `impl FnOnce` 인자 대신 이름 있는 타입 매개변수로 받고 `use<R, F>`로 캡처를 밝혔다.
- **테스트를 더했다**
  - `queued_jobs_finish_after_worker_is_dropped`
  - `edit_form_shows_blank_password_hint`
- **기존 테스트의 연결 도우미**: 연결 상태가 이제 비밀번호를 읽은 뒤에야 바뀐다. 그래서 도우미(`connect_with`)는 가짜 드라이버의 연결 횟수가 늘 때까지 기다린다.
- **바뀐 기존 테스트**
  - `connect_button_connects_and_shows_label`은 `double_click_connects_with_keychain_password`로 바뀌었다.
  - `password_field_is_masked`는 `dialog_password_field_is_masked`로 바뀌었다.
  - `config_requires_host_and_numeric_port`, `label_never_contains_password`는 1단계에서 `dadb-config`로 옮겼다.

## 3. 테스트와 확인 결과

**처음 실패 확인**: 테스트를 먼저 고친 뒤 `cargo test -p dadb-app --no-run`은 컴파일에 실패했다.

```
error[E0432]: unresolved import `crate::connection_dialog`
error[E0432]: unresolved import `crate::connection_panel`
error[E0432]: unresolved import `crate::connection_store`
error[E0432]: unresolved import `super::Storage`
error[E0609]: no field `dialog_form` on type `&MainView`
error[E0609]: no field `panel` on type `&MainView`
error[E0609]: no field `store` on type `&MainView` (5건)
error[E0061]: this function takes 4 arguments but 5 arguments were supplied
```

`IoWorker`는 따로 먼저 확인했다(`unresolved import super::IoWorker` → 구현 → 3개 통과).

**테스트가 실제로 잡는지 확인**: `open_connection_dialog`에서 `secret_change`에 원래 저장 방식 대신 `None`을 넘기게 일부러 틀렸다. 그러자 `editing_keeps_password_when_left_blank`가 실패했다(`left: Some("")`, `right: Some("s3cr3t-77")`). 코드는 되돌렸다.

**`cargo test -p dadb-app`**: 85개 모두 통과했다. 새로 생기거나 옮긴 테스트는 다음과 같다.

```
test connection_panel::tests::connect_error_texts ... ok
test connection_panel::tests::status_texts ... ok
test io_worker::tests::job_result_comes_back ... ok
test io_worker::tests::jobs_run_in_submission_order ... ok
test io_worker::tests::queued_jobs_finish_after_worker_is_dropped ... ok
test main_view::tests::connections_survive_reopening ... ok
test main_view::tests::delete_asks_then_removes ... ok
test main_view::tests::dialog_password_field_is_masked ... ok
test main_view::tests::double_click_connects_with_keychain_password ... ok
test main_view::tests::edit_form_shows_blank_password_hint ... ok
test main_view::tests::editing_keeps_password_when_left_blank ... ok
test main_view::tests::empty_store_shows_empty_message ... ok
test main_view::tests::invalid_port_keeps_dialog_open ... ok
test main_view::tests::new_connection_is_listed_and_saved ... ok
test main_view::tests::rapid_edits_leave_last_state_in_file ... ok
test main_view::tests::switching_to_ask_deletes_keychain_entry ... ok
test main_view::tests::unreadable_file_is_not_overwritten ... ok
test main_view::tests::wrong_password_shows_server_message_without_password ... ok
test result: ok. 85 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.76s
```

기존 실행·취소·스크롤 테스트(`ctrl_enter_*`, `cancel_*`, `rerun_*`, `reconnect_while_running_ends_previous_run`, `closing_window_cancels_running_query`, `lost_connection_*` 등)는 새 연결 도우미로 그대로 통과했다.

**공통 확인**
- `cargo fmt --all`: 적용
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과(exit 0). 처음에는 6건이 걸려 고쳤다.
  - `type_complexity`: 콜백 별칭 `OnSave`, `OnConfirm`을 두었다.
  - `needless_pass_by_value` 두 건: 폼 엔티티와 문구를 참조로 받는다.
  - `used_underscore_binding`: 읽기 작업을 띄운 뒤 구조체를 한 번에 만든다.
  - `single_match_else`
- `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 통과(exit 0)
- `cargo test --workspace`(Docker 29.0.1): 모두 통과

  ```
  test result: ok. 85 passed; 0 failed; 0 ignored    (dadb-app)
  test result: ok. 34 passed; 0 failed; 0 ignored    (dadb-config)
  test result: ok. 26 passed; 0 failed; 0 ignored    (dadb-core)
  test result: ok. 12 passed; 0 failed; 0 ignored    (dadb-driver-postgres 단위)
  test result: ok. 6 passed; 0 failed; 0 ignored     (통합: cancel)
  test result: ok. 5 passed; 0 failed; 0 ignored     (통합: connect)
  test result: ok. 9 passed; 0 failed; 0 ignored     (통합: query)
  test result: ok. 4 passed; 0 failed; 1 ignored     (통합: streaming, 측정용 1개 무시)
  test result: ok. 2 passed; 0 failed; 0 ignored     (통합: types)
  test result: ok. 1 passed; 0 failed; 0 ignored     (dadb-drivers)
  ```

**한글 입력(실제 앱, release, Windows Microsoft IME)**: `pwsh scripts/check_ime.ps1 -Targets '연결 이름'`

```
IME 모드(시작): 0
새 연결 대화상자를 열었다(UI Automation Invoke)
연결 이름 C1: 통과 '한글 '
연결 이름 C2: 통과 '한글 입력 '
연결 이름 C3: 통과 (Enter로 저장, name = '한글')
새 연결 대화상자를 열었다(UI Automation Invoke)
연결 이름 C4: 통과 '한글,'
연결 이름 C5: 통과 '한글;'
연결 이름 C6: 통과 '한글''
연결 이름 C7: 통과 'SELECT '한글 입력 테스트', 이름 FROM 사용자;'
연결 이름 C8: 통과 '韓'
판정(값 비교 케이스): 모두 통과
```

- 캡처로 판정한 체크리스트 1번과 5번
  - 1번(조합 표시): C1 캡처에서 "한ㄱ"의 "ㄱ"에 조합 밑줄이 보인다.
  - 5번(후보창 위치): C8 캡처에서 한자 후보창이 연결 이름 칸의 조합 글자 바로 아래에 뜬다. 대화상자는 위에 겹쳐 그리는 층인데도 위치가 맞다. 수행계획서 5절에서 위험으로 적었던 일은 생기지 않았다.
- 끝난 뒤 키체인의 `DA-DB` 항목은 0개였다(PowerShell `(cmdkey /list | Select-String 'DA-DB').Count`).
- 다른 대상(에디터, 호스트, 사용자, DB)까지 기록용으로 도는 전체 실행은 5단계에서 한다.

**실행 파일 크기**(`cargo build --release -p dadb-app`)

| | 크기 | 차이 |
|---|---|---|
| 기준(#17) | 40,551,936 B | |
| 3단계 | 41,329,664 B | +777,728 B (+1.9%) |
| 그 가운데 `toml` | | 33,280 B |

- **`toml` 몫을 잰 방법**
  - `parse_connections`와 `render_connections`가 `toml`을 부르지 않고 바로 돌아가게 잠깐 바꿨다. 그 빌드는 41,296,384 B였다. 원래대로 돌린 빌드는 41,329,664 B로 돌아왔다.
  - 구현계획서의 기준(300 KB)보다 훨씬 작아 TOML을 그대로 쓴다.
- **나머지 늘어난 몫**: 이번에 처음 쓰는 GPUI Kit 대화상자·체크 상자 코드, 키체인 크레이트, `dadb-config`다.
- **새로 링크된 패키지**: `cargo tree -p dadb-app -e normal`에서 작업 전과 비교했다.

  ```
  dadb-config v0.1.0
  keyring-core v1.1.0
  serde_spanned v1.1.3
  toml v1.2.1+spec-1.1.0
  toml_writer v1.2.0+spec-1.1.0
  windows-native-keyring-store v1.1.0
  zeroize v1.9.2
  ```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- **4단계에서 채울 연결 경로**: "연결할 때 묻기", 키체인 항목 없음, 키체인 읽기 실패는 지금 아무 일도 하지 않는다. 비밀번호 묻기 대화상자를 만들어 `MainView::connect_saved`의 두 갈래를 채운다.
- **이미 있는 동작**: 연결된 항목을 지우면 연결을 끊는 동작과, 없는 드라이버 항목을 막는 동작은 이미 있다. 4단계는 이 둘을 테스트로 고정한다(`deleting_connected_profile_disconnects`, `unknown_driver_cannot_connect`).
- **겹친 연결 요청**: `MainView::pending`이 비밀번호를 얻는 작업을 들고 있고, 새 요청이 오면 바꿔 끼운다. `later_connect_request_wins`가 이것을 확인한다.
- **비밀번호 묻기 대화상자에서 Enter**: 연결 이름 칸과 마찬가지로 Enter는 "확인(연결)"이 된다. 한국어 IME와 함께 써도 마지막 글자가 사라지지 않는 것을 이번에 봤다.
