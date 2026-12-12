# Task #84 4단계 보고서: 설정 화면

| 항목 | 값 |
|---|---|
| 이슈 | #84 |
| 브랜치 | `task/84-completion-extras` |
| 마일스톤 | P2 |
| 수행계획서 | [task_84.md](../plans/task_84.md) |
| 구현계획서 | [task_84_impl.md](../plans/task_84_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/app/src/settings_dialog.rs`(새): 설정 창.
  - 왼쪽은 묶음 목록(`SettingsSection`, 지금은 `자동완성` 하나), 오른쪽은 고른 묶음의 항목이다. 묶음을 더하려면 `SettingsSection`에 하나를 더하고 `render_section`에 그 내용을 더한다.
  - 자동완성 항목은 수행계획서 2절 순서다. 체크 상자 다섯(저절로 띄우기, 하나면 바로 넣기, 별칭, 공백, 함수·타입)과 키워드 대소문자 고르기(`자동`·`대문자`·`소문자`)이고, 항목마다 한 줄 설명을 단다.
  - 창은 열 때의 설정을 처음 값으로 고친 것(`draft`)을 든다. [저장]을 누를 때만 쓴다. [취소]와 Esc는 아무것도 바꾸지 않는다. Enter는 아무것도 하지 않는다(내보내기 창과 같다).
  - 이 빌드가 고쳐 쓸 수 없는 설정 파일(더 높은 버전, 알 수 없는 칸, 읽지 못함)이나 설정 폴더가 없으면 그렇다고 안내하고 "저장한 설정은 이번 실행에만 쓰고 파일은 그대로 둔다"고 알린다(`settings-file-notice`).
  - 저장하는 동안 [저장]을 막는다. 파일에 쓰지 못하면 창에 까닭을 보이고 열어 둔다(`settings-error`). 바꾼 설정은 이미 이번 실행에 쓰고 있고, 다시 [저장]할 수 있다.
- `crates/app/src/settings.rs`
  - `AppSettings::set`(사용자가 바꾼 값), `save_settings`(전역에 바로 넣고 `dadb-io`에서 쓰기 바로 전에 파일을 다시 읽어, 쓰면 안 되는 파일이면 두고 그 상태를 넣음), `Saved`(`Written`·`Kept`·`Failed`·`Unavailable`). 3단계에서 옮겨 둔 것을 되살렸다.
  - `edited`: 사용자가 이번 실행에서 설정을 바꿨으면, 그 뒤에 온 처음 읽기 결과는 값을 덮지 않고 파일 상태만 넣는다. 3단계는 파일 상태가 `Unread`인지로 판단했는데, 읽기 전에 저장하면 상태가 여전히 `Unread`라 읽은 값이 사용자가 바꾼 값을 덮었다.
- `crates/app/src/main_view.rs`
  - 동작 `OpenSettings`, 단축키 Ctrl+,(macOS Cmd+,), 에디터 위 줄 오른쪽 끝의 `설정` 단추(도움말 `설정(Ctrl+,)`). 다른 대화상자가 떠 있으면 열지 않는다. 열기 전에 에디터에 포커스를 줘, 닫으면 에디터로 돌아간다(기록 창과 같다).
  - `MainView`가 설정 파일 위치(`SettingsStore`)와 떠 있는 창(`WeakEntity<SettingsForm>`)을 든다. [저장]은 `save_settings`를 부르고, 끝나면 창을 닫는다. 쓰지 못했으면 창에 알린다. 그사이 창을 닫았으면 할 일이 없다(설정은 이미 썼다).
- 테스트
  - `main_view/tests/settings.rs`에 화면 테스트 다섯을 더했다.
    - `settings_dialog_opens_by_button_and_key`: 단추로 열고 [취소]로 닫는다. 단축키로 연다.
    - `saved_settings_change_file_and_completion`: 저절로 띄우기·별칭을 끄고 대문자를 골라 저장하면 파일과 전역 설정이 그 값이다. 열린 에디터에서 글자로는 메뉴가 열리지 않고, Ctrl+Space 메뉴는 `SELECT`(대문자)다.
    - `cancel_keeps_settings`: [취소]는 전역 설정을 바꾸지 않고 파일을 만들지 않는다. 다시 열면 지금 설정이다.
    - `kept_file_is_announced_and_not_written`: `version = 2` 파일이면 안내가 보이고, 저장한 설정은 이번 실행에 쓰고 파일은 그대로다.
    - `failed_write_is_shown_and_can_retry`: 바꿔 쓰기의 임시 파일 자리에 폴더를 두어 쓰기를 실패시키면 창에 까닭이 보이고 열려 있다. 설정은 이번 실행에 쓰고 파일은 그대로다. 폴더를 치우고 다시 [저장]하면 쓰고 닫힌다.
  - `settings.rs` 단위 테스트 `late_load_keeps_edited_values`: 바꾸기 전에 온 읽기 결과는 값을 쓰고, 바꾼 뒤에 온 결과는 상태만 넣는다.

## 2. 계획과 달라진 점

- 쓰기 실패는 "알림"(토스트) 대신 설정 창 안에 보이고 창을 열어 둔다. 수행계획서 6절("쓰기 실패는 설정 화면에 알리고")을 따랐다. 다시 저장할 수 있다.
- 처음 읽기와 저장이 겹칠 때의 판단을 `edited`로 바꿨다(1절). 3단계 코드의 잠재 버그다. 앱이 뜬 직후 되살리기가 끝나기 전에 설정 창에서 저장해야 드러난다.

## 3. 테스트와 확인 결과

```
$ cargo fmt --all -- --check
(출력 없음)
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
(경고 없음)
$ cargo test -p dadb-app main_view::tests::settings
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 931 filtered out; finished in 1.27s
$ cargo test -p dadb-app settings::tests
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 940 filtered out; finished in 0.00s
$ cargo test -p dadb-app -- --test-threads=4
test result: ok. 934 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out; finished in 212.40s
```

테스트가 잡는지 확인(파일을 고쳐 돌린 뒤 되돌렸다. `git diff --stat`으로 되돌린 것을 확인했다)

| 바꾼 것 | 결과 |
|---|---|
| `AppSettings::loaded`가 `edited`를 보지 않음 | `late_load_keeps_edited_values` 실패 |
| 저장 실패에도 창을 닫음 | `failed_write_is_shown_and_can_retry` 실패 |
| 키워드 대소문자를 골라도 `draft`에 넣지 않음 | `saved_settings_change_file_and_completion` 실패 |

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 5단계 실제 앱 확인: 설정 창(밝게·어둡게)은 `설정` 단추(`settings-open`)를 눌러 찍는다. 자식 세션에서 앱 설정 폴더를 쓰므로, 찍은 뒤 설정 파일을 되돌린다(또는 빈 설정 폴더로 띄운다).
