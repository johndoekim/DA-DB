# Task #85 2단계 보고서: 연결 복제와 새 SQLite 파일

| 항목 | 값 |
|---|---|
| 이슈 | #85 |
| 브랜치 | `task/85-panel-conveniences` |
| 마일스톤 | P2 |
| 수행계획서 | [task_85.md](../plans/task_85.md) |
| 구현계획서 | [task_85_impl.md](../plans/task_85_impl.md) |
| 작성일 | 2026-12-14 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `config/src/folder.rs`
  - `ConnectionList::unique_name`: 가져오기(`dbeaver/plan.rs`)의 비공개 함수를 옮겼다. 가져오기는 이 함수를 쓴다.
  - `ConnectionList::copy_name`: 끝의 ` (번호)`를 떼고 `이름 (2)`부터 빈 첫 번호를 붙인다. `A (2)`를 복제해도 `A (3)`이다. 번호가 아닌 괄호(`B (운영)`)와 떼면 비는 이름(`(7)`)은 그대로 줄기로 쓴다.
  - 번호는 연결 수 + 1개까지만 본다. 그 안에 빈 번호가 꼭 있다(clippy `maybe_infinite_iter`).
- core
  - `CreateFileError { Unsupported, Exists, Io(BoxError) }`. 글에 경로를 넣지 않는다.
  - `Driver::create_file(&self, path)`: 기본값은 `Unsupported`라 다른 드라이버는 고치지 않았다.
- SQLite 드라이버(`create.rs`, 새 파일)
  - `create_new`로 빈 파일을 만든다. 이미 있으면 OS가 거절해 `Exists`다. 확인과 만들기 사이에 다른 프로그램이 만든 파일도 덮어쓰지 않는다.
  - 엔진으로 열어 `PRAGMA user_version = 0`을 쓰면 엔진이 첫 페이지(DB 머리 `SQLite format 3\0`)를 쓴다. 0바이트 파일은 다른 도구가 DB로 알아보지 못한다.
  - 머리를 쓰지 못하면 방금 만든 빈 파일을 지운다. 연결처럼 절대 경로로 바꿔 쓴다.
  - 블로킹 일은 연결처럼 따로 OS 스레드(`dadb-sqlite-create`)에서 하고, 연결과 같은 시간(10초)에 포기한다.
- app 복제
  - 연결 행 메뉴에 `복제`(편집 다음). `PanelEvent::Duplicate`.
  - `ConnectionStore::duplicate`: 원본이 키체인에 둔 종류만 `dadb-io`에서 읽고, 읽은 뒤 `이름 (2)`, 새 id로 원본 폴더의 끝에 더한다. 대상, 드라이버, 읽기 전용, 운영 표시, 커밋 방식, SSH 설정은 그대로다. 비밀값은 새 연결 저장과 같은 길(파일을 쓴 뒤 키체인)로 쓴다.
  - 키체인에 둔 값이 없으면(묻기) 키체인을 읽지 않고 바로 더한다. 없는 항목은 건너뛰고, 읽지 못한 종류는 빼고 만든 뒤 알린다: `SSH 비밀번호를 키체인에서 읽지 못해 복제본에 옮기지 못했다. 편집에서 다시 넣는다`. 알림에 값은 넣지 않는다.
  - 패널 `reveal_connection`: 복제본의 폴더를 펼치고 그 행을 고른 뒤 보이게 스크롤한다. 포커스는 옮기지 않는다.
  - 알림을 띄우는 `push_note`를 만들어 가져오기 완료 알림도 이 함수를 쓴다.
- app 새 SQLite 파일
  - 파일 폼의 `찾아보기…` 옆에 `새 파일…`(`conn-form-new-file`). 저장 창(처음 이름 `새 DB.sqlite`, 처음 폴더는 경로 칸의 폴더나 사용자 폴더)에서 고르면 드라이버 런타임에서 `create_file`을 부른다.
  - 만들면 경로 칸에 넣고 결과 줄에 `빈 DB 파일을 만들었다: {경로}`. 대화상자를 취소해도 파일은 남으므로 경로를 알린다.
  - 이미 있으면 `이미 있는 파일이라 만들지 않았다. 그 파일을 쓰려면 찾아보기로 고른다`, 그 밖은 `파일을 만들지 못했다: {까닭}`. 경로 칸은 그대로다.
  - 저장 창이 떠 있거나 만드는 동안 버튼을 끈다.
- 가짜 드라이버(테스트): 파일 모양이면 `create_new`로 파일을 만든다.
- 메뉴 순서를 확인하던 테스트 세 곳(`menus_show_folder_items`, `tree_gaps`, `connection_row_menu_has_actions`)에 `복제`를 넣었다.

## 2. 계획과 달라진 점

- **드라이버를 폼에 넘기는 방법**: 계획은 `DriverChoice`에 `driver: Arc<dyn Driver>` 칸을 더하는 것이었다. `DriverChoice`는 `Copy`·`Eq`이고 테스트가 상수로 쓰며 패널도 쓴다. 이 성질을 깨지 않으려고 `ConnectionForm::new`가 드라이버 목록(`&[Arc<dyn Driver>]`)을 받아 고르기 목록을 스스로 만들고, 새 파일에는 고른 드라이버를 id로 찾아 쓴다. 3단계 연결 테스트도 이 목록을 쓴다.
- **SQLite 블로킹 일**: 계획은 `spawn_blocking`이었다. SQLite 드라이버 크레이트는 tokio의 `rt` 기능 없이 연결마다 OS 스레드를 쓴다. 기능을 늘리지 않고 같은 방식(스레드와 `oneshot`)을 썼다.
- **새 파일 화면 테스트의 자리**: 계획은 `tests/duplicate.rs`였다. 연결 대화상자의 일이라 `tests/new_file.rs`로 나눴다. 저장 창 취소 테스트를 더했다.
- **결과 글의 경로**: 성공 글에 만든 경로를 넣었다(수행계획서 3.6절 "결과 글에 그 경로를 알린다").

## 3. 테스트와 확인 결과

```text
$ cargo test -p dadb-config -- copy_name unique_name dbeaver
test result: ok. 40 passed; 0 failed; 1 ignored; 0 measured; 163 filtered out
$ cargo test -p dadb-core default_create_file
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 342 filtered out
$ cargo test -p dadb-driver-sqlite --test create_file
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
$ cargo test -p dadb-app -- duplicate menus_show_folder_items connection_row_menu_has_actions tree_gaps
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 1098 filtered out
$ cargo test -p dadb-app -- new_sqlite_file file_driver_shows_path_field
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 1107 filtered out
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음. 처음에는 `copy_name`의 끝없는 번호 반복을 `maybe_infinite_iter`로 지적해 범위를 묶었다)
$ cargo fmt --all -- --check
(출력 없음)
$ cargo test --workspace --no-fail-fast -- --test-threads=4   (묶음별 "test result" 합계)
59 suites, 2147 passed, 0 failed, 22 ignored
```

새 테스트:
- `config/src/folder.rs`: `copy_name_numbers_from_two`(`A` → `A (2)`, 이어 번호, 복제본의 복제, 빈 번호 먼저, 번호가 아닌 괄호), `unique_name_keeps_free_name`
- core `driver.rs`: `default_create_file_is_unsupported`
- SQLite `tests/create_file.rs`: `create_file_makes_empty_database`(머리, 연결해 `sqlite_master` 0행), `create_file_refuses_existing`(내용 그대로), `create_file_missing_folder_fails`(`Io`, 폴더를 만들지 않음)
- `main_view/tests/duplicate.rs`
  - `duplicate_copies_profile_and_secrets`: 이름, 같은 폴더의 끝, 운영·읽기 전용·수동 커밋·TLS·SSH 그대로, 비밀번호와 SSH 비밀번호를 새 id로, 원본 값 그대로, 파일, 고른 행. 복제본을 복제하면 `(3)`
  - `duplicate_without_saved_secrets`: 묻기 연결은 키체인을 읽지 않는다(읽기를 모두 실패하게 걸어도 알림이 없다). 맨 위 연결은 맨 위에
  - `duplicate_reports_unread_secret`: SSH 비밀번호 읽기 실패 → 비밀번호만 옮기고 알림에 종류만
- `main_view/tests/new_file.rs`: `new_sqlite_file_fills_path`, `new_sqlite_file_refuses_existing`, `new_sqlite_file_cancel_changes_nothing`

**변이 확인**(하나씩 망가뜨리고 해당 테스트를 돌린 뒤 되돌렸다. 되돌린 파일은 `cmp`로 원본과 같음을 확인했다):

| 변이 | 바꾼 곳 | 잡은 테스트 |
|---|---|---|
| S2-M1 | 복제가 비밀값을 넘기지 않음 | `duplicate_copies_profile_and_secrets` |
| S2-M2 | 복제가 운영 표시를 버림 | `duplicate_copies_profile_and_secrets` |
| S2-M3 | SQLite가 `create_new` 대신 `create`+`truncate` | `create_file_refuses_existing` |
| S2-M4 | 복제 번호를 1부터 | `copy_name_numbers_from_two` |
| S2-M5 | 묻기 연결도 키체인을 읽음 | `duplicate_without_saved_secrets` |
| S2-M6 | 읽지 못한 종류를 알리지 않음 | `duplicate_reports_unread_secret` |
| S2-M7 | 만든 경로를 경로 칸에 넣지 않음 | `new_sqlite_file_fills_path` |
| S2-M8 | SQLite가 DB 머리를 쓰지 않음(0바이트 파일) | `create_file_makes_empty_database` |
| S2-M9 | 복제본을 고르지 않음 | `duplicate_copies_profile_and_secrets` |

S2-M3과 S2-M8은 처음에 패키지 전체를 이름으로 걸러 돌렸더니, 변이 도우미가 앞 네 줄만 남겨 `create_file` 묶음의 결과가 잘렸다. 그 묶음(`--test create_file`)만 다시 돌려 확인했다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 연결 대화상자가 드라이버 목록(`engines`)을 들고 있어 3단계의 `연결 테스트`가 고른 드라이버로 연결할 수 있다.
- 알림은 `push_note`로 띄운다.
