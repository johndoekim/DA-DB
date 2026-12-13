# Task #73 1단계 보고서: 파일 형식 7과 폴더 모델

| 항목 | 값 |
|---|---|
| 이슈 | #73 |
| 브랜치 | `task/73-connection-folders` |
| 마일스톤 | P2 |
| 수행계획서 | [task_73.md](../plans/task_73.md) |
| 구현계획서 | [task_73_impl.md](../plans/task_73_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 폴더 모델 `crates/config/src/folder.rs`(새 파일)

- `FolderId(u64)`: 연결 id처럼 만든 시각의 나노초이고, 파일에는 10진 문자열로 쓴다. 나노초를 고르는 부분은 `profile.rs`의 `unique_nanos`로 빼서 연결 id와 함께 쓴다.
- `ConnectionFolder { id, name, parent }`, `FolderItem { Connection, Folder }`, `MoveTarget { to, current }`, `FolderContents { folders, connections }`, `FolderError`(`EmptyName`, `NameTaken`, `NoSuchFolder`, `NoSuchConnection`, `IntoItself`, 화면 글 `text()`).
- `ConnectionList`: 연결(파일 순서), 폴더(파일 순서), 배치(연결 id → 폴더 id). 필드는 비공개이고 아래 함수로만 바꾼다.
  - `from_parts(entries, folders)`: 파일 읽기가 쓴다. 겹치는 폴더 id, 없는 위 폴더, 순환(자기 자신이 위 폴더인 것, 순환 아래에 매달린 것 포함), 없는 폴더에 든 연결을 거절한다. 순환은 "위 폴더를 폴더 수만큼 따라가도 맨 위에 닿지 않는다"로 본다.
  - `upsert(profile, folder)`: 있는 연결은 같은 자리를 바꾸고 폴더는 그대로다. 새 연결은 `folder`에 둔다(없는 폴더면 맨 위).
  - `remove_connection`, `add_folder(name, parent, now) -> FolderId`, `rename_folder`, `remove_folder`(바로 아래 폴더와 연결을 위 폴더나 맨 위로), `contents`, `move_item(item, to)`, `path`, `move_targets(item)`, `is_within`.
  - 이름 검사(앞뒤 공백 떼기, 빈 이름, 같은 위 폴더의 같은 이름)는 만들기·이름 바꾸기·폴더 옮기기에서만 한다. 파일에서 읽은 이름은 그대로 받는다.

### 파일 형식 7 `crates/config/src/file.rs`

- `FORMAT_VERSION = 7`. `[[folders]]`(`id`, `name`, `parent`)와 연결의 `folder` 칸(`commit` 뒤, `ssh` 표 앞). 폴더가 없으면 `[[folders]]`를, 맨 위면 `parent`·`folder`를 쓰지 않는다.
- 형식 6 이하에 `folders` 표나 연결의 `folder` 칸이 있으면 `refuse_folders`가 거절한다(`version 6 파일에는 folders 표가 없다`, `1번째 연결: version 6 파일에는 folder 칸이 없다`).
- `parse_connections`, `render_connections`, `load_connections`, `save_connections`, `StoredConnections::load`·`save`가 `ConnectionList`를 주고받는다. 폴더 나무 오류는 `LoadError::Format`이라 파일을 읽지 않고 덮어쓰지 않는다.
- 측정 스크립트의 예시 파일 `scripts/fixtures/measure_connections.toml`을 형식 7로 올리고 폴더 3개(중첩 하나)를 넣었다. 콜드 스타트·메모리 측정이 폴더 행이 있는 패널로 잰다. `measurement_fixture_is_readable`이 폴더를 본다.

### 앱 저장소 `crates/app/src/connection_store.rs`

- `profiles: Vec<ConnectionProfile>` → `list: ConnectionList`. `profiles()`는 `list().connections()`다. `upsert`는 `list.upsert(profile, None)`, `remove`는 `remove_connection`이다. 저장 사본은 목록 전체다.
- 화면 동작은 바뀌지 않는다(폴더 행은 2단계).

### 테스트

- `folder.rs`: `add_rename_remove_folder`, `names_are_trimmed_and_checked`, `remove_folder_moves_contents_up`, `contents_count_direct_children`, `move_folder_refuses_itself_and_below`, `move_connection_to_root_and_back`, `upsert_keeps_folder`, `new_connection_goes_to_folder`, `removing_connection_drops_placement`, `path_and_move_targets`, `from_parts_rejects_bad_tree`, `folder_hanging_below_a_loop_is_rejected`, `duplicate_names_are_read`.
- `file.rs`: `folders_round_trip`, `folder_field_comes_before_ssh_table`, `file_without_folders_has_no_folder_table`, `version_6_file_is_read_without_folders`, `version_6_with_folder_fields_is_refused`, `folder_errors_are_format_errors`, `duplicate_folder_names_are_read`. `newer_version_is_refused`는 8을 본다. 기존 테스트는 폴더 없는 목록을 다루는 도우미(`parse_profiles`, `render_profiles`, `load_profiles`, `save_profiles`, `list_of`)를 쓰도록 이름만 바꿨다.
- 앱 `main_view/tests/folders.rs`(새 파일): `saving_keeps_folders`(형식 7 파일로 띄워 연결을 고쳐 저장해도 폴더와 배치가 파일에 남는다).

## 2. 계획과 달라진 점

- `add_folder`가 id를 받지 않고 시각(`now`)을 받아 스스로 만든다. 구현계획서의 `new_folder_id`는 두지 않았다. 부르는 쪽이 id를 따로 만들다 겹칠 일이 없다.
- `from_parts`가 연결·폴더·배치 세 목록 대신 `(entries: Vec<(ConnectionProfile, Option<FolderId>)>, folders)`를 받는다. 파일의 연결 기록이 자기 폴더를 함께 가지므로 배치를 따로 모으지 않고, "없는 연결을 가리키는 배치"라는 경우가 생기지 않는다.
- `MoveTarget`의 `current: bool`은 4단계 검토에서 `state: TargetState`(`Open`, `Current`, `NameTaken`)로 바뀌었다(같은 이름이 있는 곳을 메뉴에서 미리 막으려고). 4단계 보고서 5절에 있다.
- `move_connection`·`move_folder` 두 함수 대신 `move_item(FolderItem, to)` 하나다. 패널 메뉴가 연결과 폴더를 같은 길로 옮긴다.
- `persist`의 키체인 일 없는 저장(`Option<SecretJob>`)은 3단계에서 폴더 조작과 함께 더한다(1단계에서는 쓰는 곳이 없다).
- 측정용 예시 연결 파일을 형식 7로 올렸다(계획에는 4단계에 씨앗을 따로 만든다고 했다). 형식을 올리면 이 파일도 올리게 테스트가 막는다.

## 3. 테스트와 확인 결과

```
$ cargo fmt --all
(출력 없음)
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings
(경고 없음)
$ cargo test -p dadb-config
test result: ok. 154 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
$ cargo test --workspace --no-fail-fast -- --test-threads=4   (묶음별 "test result" 합계)
58 suites, 2034 passed, 0 failed, 21 ignored
```

변이 확인(하나씩 망가뜨리고 그 테스트를 돌린 뒤 되돌렸다. 되돌린 파일은 `cmp`로 원본과 같음을 확인했다):

| 변이 | 바꾼 곳 | 잡은 테스트 |
|---|---|---|
| M1 | `from_parts`의 순환 검사를 끈다 | `from_parts_rejects_bad_tree`, `folder_hanging_below_a_loop_is_rejected`, `folder_errors_are_format_errors` |
| M2 | 폴더 칸 거절을 형식 5 이하로만 | `version_6_with_folder_fields_is_refused` |
| M3 | 폴더를 자기 아래로 옮기기를 막지 않는다 | `move_folder_refuses_itself_and_below` |
| M4 | 있는 연결을 `upsert`하면 배치를 지운다 | `upsert_keeps_folder`(config), `saving_keeps_folders`(앱, M4b) |
| M5 | 파일에 연결의 `folder`를 쓰지 않는다 | `folders_round_trip` |

6개 모두 잡혔다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 패널은 `ConnectionStore::list()`로 폴더와 배치를 읽어 `Layout`을 만든다(2단계).
- 형식 6을 읽는 main 빌드는 형식 7 예시 파일을 읽지 못한다. 4단계 측정에서 main에는 형식 6 파일을 준다.
