# Task #73 3단계 보고서: 폴더 다루기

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

### 저장소 `crates/app/src/connection_store.rs`

- `add_folder(name, parent) -> Result<FolderId, String>`, `rename_folder`, `remove_folder`, `move_item(item, to)`. 모두 `change_folders`를 거친다: 목록을 고칠 수 있는 상태(`Ready`)인지 보고, 모델의 `FolderError`를 화면 글(`text()`)로 바꾸고, 바뀌었으면 키체인 일 없이 파일만 쓴다(`persist(None)`).
- 목록을 읽지 못한 상태면 `Err("연결 목록을 고칠 수 없다(파일을 읽지 못했다)")`이고 파일을 쓰지 않는다.
- `upsert_in(profile, folder, secrets)`: 새 연결을 `folder`에 둔다. 있는 연결은 폴더를 바꾸지 않는다. 앱은 이것만 쓰고, 지금 `upsert`(맨 위)는 테스트 전용이 됐다.

### 대화상자 `crates/app/src/folder_dialog.rs`(새 모듈)

- `open_folder_dialog(window, cx, &FolderRequest { title, name, place }, on_save)`: 위치 글(`위치: 운영 / 서울`, 맨 위면 `위치: 맨 위`), 이름 칸(접근성 이름 `폴더 이름`), 취소·저장 버튼. Enter와 저장이 `on_save`를 부르고, `Err`면 그 글을 빨갛게 보이고 닫지 않는다. 바깥을 눌러도 닫지 않는다. 열면 이름 칸에 초점이 간다.
- `open_folder_delete_confirm`: "'운영' 폴더를 삭제할까요?"와, 안에 든 것이 있으면 "안의 폴더 1개와 연결 1개는 지우지 않고 '맨 위'에 둔다"(`folder_delete_text`). 삭제 버튼은 위험 색이고 Enter로 지운다(연결은 지우지 않아 잃는 것이 없다).

### 패널 `crates/app/src/connection_panel.rs`

- 머리글에 `+ 폴더`(`conn-new-folder`)를 `+ 새 연결` 앞에 둔다. 둘 다 `place_for_new`로 만들 곳을 정한다: 고른 행이 폴더면 그 폴더, 저장된 연결이나 그 트리 행이면 그 연결이 든 폴더, 그 밖(선택 없음, 측정 모드 연결)은 맨 위.
- `+ 새 연결`은 `PanelEvent::New(Option<FolderId>)`를 보낸다. `main_view.open_editor`가 그 폴더를 `upsert_in`에 넘기고, 저장하면 패널의 `reveal_folder`로 그 폴더와 위 폴더를 펼친다.
- 아래 `편집`·`삭제`는 폴더 행에서 이름 바꾸기·지우기 확인이다. `연결`은 폴더 행에서 꺼진다.
- 폴더 행 오른쪽 클릭 메뉴: `새 폴더`(그 폴더 안), `이름 바꾸기`, `폴더로 옮기기` ▸, `삭제`.
- 연결 행 메뉴: `편집` 뒤에 `폴더로 옮기기` ▸. 폴더가 하나도 없으면 넣지 않는다(지금 메뉴 그대로).
- 하위 메뉴(`move_menu`)는 모델의 `move_targets`대로 `맨 위`와 폴더 경로(`운영 / 서울`)를 행 순서로 보인다. 폴더를 옮길 때는 자기와 자기 아래 폴더가 없다. 지금 있는 곳은 체크 표시하고 누를 수 없다.
- 옮기면(`move_item`) 옮겨 간 폴더와 그 위 폴더를 펼치고 옮긴 행을 고른다. 새 폴더를 만들면 위 폴더를 펼치고 새 폴더를 고른다.
- `reveal_folder(id)`: 접은 폴더 가운데 `id`와 그 위 폴더만 편다.

## 2. 계획과 달라진 점

- **지우기 확인 글**: 구현계획서의 "안의 폴더 N개와 연결 M개는 '맨 위'로 옮긴다. 연결은 지우지 않는다"를 한 문장 "안의 폴더 N개와 연결 M개는 지우지 않고 '맨 위'에 둔다"로 줄였다. 하나만 있으면 그것만 적고(`연결 2개는`), 비었으면 덧붙이는 글이 없다. 그래서 `open_folder_delete_confirm`은 수와 위치 대신 만든 글(`Option<String>`)을 받는다.
- **2·3단계 커밋**: 2단계를 커밋하기 전에 3단계를 시작해 같은 파일(`connection_panel.rs`, `folders.rs`)에 두 단계의 변경이 섞였다. 한 커밋(`Task #73: 2·3단계 - 패널 행과 키, 폴더 다루기`)으로 묶었다. 2단계의 작업 공간 전체 테스트는 3단계 변경 전에 빌드한 2단계 코드로 돌렸고, 2단계 변이 확인과 3단계 확인은 합친 코드에서 했다.
- **옮기기 메뉴 테스트**: 하위 메뉴가 마우스 올리기로 열리고 항목을 누를 수 있어, 폴더 목록 대화상자로 바꾸지 않았다. `move_folder_menu_excludes_itself_and_below`는 모델 함수가 아니라 화면의 하위 메뉴 글을 본다.
- **더한 테스트**: `delete_empty_folder_has_no_detail_and_cancel_keeps_it`, `menus_show_folder_items`, `folder_menu_new_folder_goes_inside`, `move_into_nested_folder_reveals_its_parents`(접은 위 폴더까지 펼침), `folders_cannot_change_unreadable_list`.
- 저장소 단위 테스트(`connection_store.rs`)는 따로 두지 않았다. 저장소의 폴더 함수는 화면 테스트가 파일 내용까지 본다.

## 3. 테스트와 확인 결과

```
$ cargo fmt --all
(출력 없음)
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음. 처음에 나온 render 함수 길이, 세미콜론, 밑줄 이름 사용 셋은 머리글을 render_header로 빼고 고쳤다)
$ cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings
(경고 없음)
$ cargo test -p dadb-app main_view::tests::folders
test result: ok. 20 passed; 0 failed; 0 ignored
$ cargo test --workspace --no-fail-fast -- --test-threads=4   (묶음별 "test result" 합계, 2·3단계 코드)
58 suites, 2060 passed, 0 failed, 21 ignored
```

변이 확인(하나씩 망가뜨리고 그 테스트를 돌린 뒤 되돌렸다. 되돌린 파일은 `cmp`로 원본과 같음을 확인했다):

| 변이 | 바꾼 곳 | 잡은 테스트 |
|---|---|---|
| S3-M1 | 폴더 행을 골라도 새 것을 맨 위에 만든다(`place_for_new`) | `new_folder_is_saved_in_selected_folder`, `folder_dialog_refuses_empty_and_taken_names`, `new_connection_goes_to_selected_folder` |
| S3-M2 | 새 폴더를 만든 뒤 위 폴더를 펼치지 않는다 | `new_folder_is_saved_in_selected_folder` |
| S3-M3 | 폴더를 바꾼 뒤 파일을 쓰지 않는다 | `delete_folder_moves_contents_up`, `rename_folder_keeps_contents`, `new_folder_is_saved_in_selected_folder` 외 |
| S3-M4 | 옮기기 메뉴의 지금 자리도 누를 수 있다 | `move_connection_by_menu_reveals_target` |
| S3-M5 | 폴더가 없어도 연결 메뉴에 옮기기를 넣는다 | `tree_gaps::menus_show_their_items` |
| S3-M6 | 지우기 확인 글의 옮겨 갈 곳을 그 폴더로 적는다 | `delete_folder_moves_contents_up` |
| S3-M7 | 폴더 행에서 편집·삭제를 끈다 | `folder_buttons_follow_selection`, `delete_folder_moves_contents_up`, `delete_empty_folder_has_no_detail_and_cancel_keeps_it` |
| S3-M8 | 새 연결을 고른 폴더가 아니라 맨 위에 둔다 | `new_connection_goes_to_selected_folder` |
| S3-M9 | 편집 버튼이 폴더 행에서 이름 바꾸기를 열지 않는다 | `rename_folder_keeps_contents` |
| S3-M10 | 저장하지 못해도 대화상자를 닫는다 | `folder_dialog_refuses_empty_and_taken_names` |
| S3-M11 | `reveal_folder`가 그 폴더만 펼치고 위 폴더는 두지 않는다 | `move_into_nested_folder_reveals_its_parents` |

11개 모두 잡혔다. S3-M11은 처음에 바꿀 줄이 `cargo fmt` 뒤 모양과 달라 적용되지 않았고(스크립트가 바꾸지 못한 것을 알렸다), 줄을 맞춰 다시 돌렸다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계의 한글 입력 확인은 `+ 폴더`(`conn-new-folder`)로 대화상자를 연다. 이름 칸의 접근성 이름은 `폴더 이름`이다.
- 화면 캡처 대상: 폴더 메뉴와 `폴더로 옮기기` 하위 메뉴, 지우기 확인 창, 대화상자 오류 글.
