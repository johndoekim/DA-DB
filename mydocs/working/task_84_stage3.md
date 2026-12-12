# Task #84 3단계 보고서: 설정 파일과 자동완성에 쓰기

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

- `crates/config/src/settings.rs`(새), `lib.rs`에서 내보낸다.
  - 설정 폴더의 `settings.toml`, 형식 `version = 1`. 표 `[completion]`에 항목 여섯(`auto_popup`, `single_insert`, `keyword_case`(`auto`·`upper`·`lower`), `table_alias`, `space_after`, `functions`). 기본값은 설정이 생기기 전의 동작이다(모두 켬, 대소문자 `auto`).
  - `read_settings(dir) -> LoadedSettings { settings, problem }`. 없는 파일은 기본값이고 쓸 수 있다. 없는 칸은 기본값이다. 더 높은 버전(`NewerVersion`), 모르는 칸·잘못된 값·버전 없음(`Invalid`), 읽지 못한 파일(`Unreadable`)은 기본값을 쓰고 `problem`을 단다(`writable()`이 거짓). 버전은 모르는 칸 검사보다 먼저 본다. 더 높은 버전 파일은 칸이 달라도 "더 높은 버전"으로 알린다.
  - `write_settings(dir, &Settings)`: 폴더를 만들고 기존 `replace_file`(임시 파일 뒤 이름 바꾸기)로 쓴다.
- `crates/app/src/settings.rs`(새): 전역 `AppSettings { settings, file }`(`Global`). `file`은 `Unread`·`Writable`·`Kept(problem)`·`Unavailable`이다. `load_settings`는 앱이 뜰 때 `dadb-io`에서 읽어 넣는다. 읽기 전에는 기본값이다. 설정 폴더나 파일 스레드가 없으면 `Unavailable`이다.
- `crates/app/src/main_view.rs`: `MainView::new`가 연결 목록·작업 공간과 같은 `dadb-io` 스레드로 설정을 읽는다. 작업 공간 되살리기 뒤에 줄을 세워 콜드 스타트 끝점("입력할 수 있을 때")을 늦추지 않는다.
- 자동완성에 쓰기
  - `completion_items.rs`: `suggest_in`이 `CompletionSettings`를 받는다.
    - 키워드 대소문자: `KeywordCaseMode::resolve`로 자리의 규칙(`auto`)이나 설정(`upper`·`lower`)을 정한다. 키워드와 내장 함수·타입에 쓴다.
    - 별칭: 끄면 `FROM`·`JOIN` 관계에 별칭을 붙이지 않는다.
    - 공백: 끄면 이름·키워드·타입·`*` 펼치기 뒤에 공백을 붙이지 않는다. 함수의 `(`와 스키마 뒤의 `.`은 그대로다.
    - 함수·타입: 끄면 내장·사용자 함수를 내지 않고 함수 폴더도 원하지 않는다. 타입 자리는 그 밖 자리(`Place::General`)로 본다.
    - 넣을 글자를 정하는 값(공백, 괄호, 대소문자, 별칭)을 `Style` 하나로 묶었다(`After`를 바꿨다).
  - `completion.rs`: `suggest_with`가 쓸 때마다 전역 설정을 읽는다. 바꾸면 열린 모든 에디터에 바로 쓰인다. 저절로 띄우기를 끄면 `is_completion_trigger`가 메뉴가 열려 있을 때만 받는다. Ctrl+Space로 연 메뉴는 이어 치는 글자로 좁혀지고, 닫힌 메뉴는 글자로 열리지 않는다.
    - GPUI Kit은 글을 고칠 때마다 메뉴를 닫은 뒤 `is_completion_trigger`를 부르고, 그때 에디터를 빌려 쓰는 중이라 공급자가 메뉴 상태를 읽을 수 없다. 그래서 공급자에 `menu_open`을 두고, 에디터를 지켜보는 쪽(`sql_editor.rs`의 기존 조합 감시)이 바뀔 때마다 적는다. 고치기 전의 값으로 판단한다.
  - `sql_editor.rs`: Ctrl+Space에서 후보가 하나여도 `single_insert`를 끄면 메뉴를 띄운다.
- 테스트
  - config(`settings.rs`): 없는 파일, 쓰고 다시 읽기, 없는 칸, 쓰면 안 되는 파일 여덟 경우(더 높은 버전, 모르는 표, 모르는 칸, 잘못된 값, 잘못된 대소문자, 버전 없음, 버전 0, 깨진 TOML), 읽지 못한 파일(이름이 `settings.toml`인 폴더).
  - 후보 단위 테스트(`completion_items.rs`): `keyword_case_setting`, `table_alias_setting`, `space_after_setting`, `functions_setting_off`, `default_settings_keep_behavior`(기본 설정이 지금 동작과 같다).
  - 화면 테스트(`main_view/tests/settings.rs`, 새): 설정 파일을 둔 채 창을 연다.
    - `auto_popup_off_opens_only_on_request`: 글자로는 열리지 않고, Ctrl+Space로 연 메뉴는 이어 친 글자로 좁혀지고(`se`에 있던 `set`이 `sel`에서 빠짐), Esc로 닫은 뒤에는 글자로 다시 열리지 않는다.
    - `single_insert_off_shows_menu`, `single_insert_by_default`: 같은 글(`selec`)에서 끄면 메뉴(`select` 하나), 기본값이면 바로 넣는다.
    - `newer_settings_file_keeps_defaults`: `version = 2` 파일이면 기본값으로 동작하고(글자로 메뉴가 열림) 파일 상태가 `Kept(NewerVersion { found: 2 })`이며 파일은 그대로다.

## 2. 계획과 달라진 점

- `LoadedSettings`의 `writable` 칸은 두지 않고 `problem`에서 정하는 `writable()`로 했다. 두 값이 어긋날 수 없게 하려는 것이다.
- 전역 설정의 "알림"과 저장(`save_settings`)은 4단계(설정 화면)로 옮겼다. 쓰는 곳이 없는 채로 두면 dead code 경고(`-D warnings`)가 난다. 파일 상태(`AppSettings::file`)는 이 단계에 두었고 설정 화면이 그것으로 알린다.
- 함수·타입 후보를 끄면 `스키마.` 뒤의 사용자 함수도 내지 않는다(계획은 "함수를 내지 않는다"고만 했다).

## 3. 테스트와 확인 결과

```
$ cargo fmt --all -- --check
(출력 없음)
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
(경고 없음)
$ cargo test -p dadb-config
test result: ok. 118 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.56s
$ cargo test -p dadb-app completion_items
test result: ok. 45 passed; 0 failed; 2 ignored; 0 measured; 884 filtered out; finished in 0.03s
$ cargo test -p dadb-app main_view::tests::settings
test main_view::tests::settings::single_insert_off_shows_menu ... ok
test main_view::tests::settings::single_insert_by_default ... ok
test main_view::tests::settings::newer_settings_file_keeps_defaults ... ok
test main_view::tests::settings::auto_popup_off_opens_only_on_request ... ok
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 931 filtered out; finished in 0.79s
$ cargo test -p dadb-app -- --test-threads=4
test result: ok. 928 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out; finished in 206.05s
```

테스트가 잡는지 확인(파일을 고쳐 돌린 뒤 되돌렸다. `git diff --stat`으로 되돌린 것을 확인했다)

| 바꾼 것 | 결과 |
|---|---|
| config: `CompletionFile`의 `deny_unknown_fields`를 뺌 | `unknown_files_are_not_written` 실패 |
| config: 더 높은 버전 기준을 바꿈 | 실패 |
| `is_completion_trigger`가 `menu_open`을 보지 않음 | `auto_popup_off_opens_only_on_request` 실패 |
| `trigger_completion`이 `single_insert`를 보지 않음 | `single_insert_off_shows_menu` 실패 |
| 에디터 감시가 `menu_open`을 적지 않음 | `auto_popup_off_opens_only_on_request` 실패 |

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계는 `crates/app/src/settings.rs`에 `AppSettings::set`과 `save_settings`(쓰기 바로 전에 파일을 다시 읽어 쓰면 안 되는 파일이면 쓰지 않음)를 더하고, `MainView`에 설정 파일 위치(`SettingsStore`)를 들게 한다.
- 설정을 바꾸면 전역 값만 바꾸면 된다. 자동완성은 쓸 때마다 읽는다.
