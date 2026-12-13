# Task #73 2단계 보고서: 패널 행과 키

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

### 행 만들기 `crates/app/src/panel_rows.rs`

- `FolderFold { Open, Closed }`, `FolderSlot { parent, fold }`, `Layout { folders, connections }`. 번호는 저장소 목록의 폴더·연결 자리다. `Layout::flat(n)`은 테스트용(폴더 없음)이다.
- `panel_rows(&Layout, lives)`: 측정 모드 연결(맨 앞, 깊이 0) 다음에 맨 위 폴더들, 맨 위 연결들. 펼친 폴더 안도 하위 폴더 먼저, 연결 나중이고 같은 종류는 목록 순서다. 접은 폴더 안(하위 폴더, 연결, 그 트리)은 모두 숨긴다.
  - 자리마다 바로 아래의 폴더·연결 번호를 한 번 나눠 두고(`Shelves`) 내려간다. 폴더마다 목록 전체를 다시 훑지 않는다. 깊이는 폴더 수를 넘지 않게 막았다(순환은 파일을 읽을 때 거른다).
- `PanelRow::Folder { index, depth }`를 더하고, `Connection`과 `TreeStatus`에 `depth`를 더했다. 트리 행의 깊이는 연결 행 깊이에 지금 값(스키마 1부터)을 더한다. 폴더가 없으면 행과 깊이가 지금과 같다(기존 테스트가 그대로 통과).
- `navigate(…, layout)`: 폴더 행의 →는 접혀 있으면 `Nav::ExpandFolder`, 펼쳐 있으면 첫 자식(비었으면 그대로), ←는 펼쳐 있으면 `Nav::CollapseFolder`, 접혀 있으면 위 폴더 행이다. 폴더 안 연결의 ←(트리가 접혀 있거나 없을 때)는 깊이로 찾으므로 그 폴더로 간다.

### 패널 `crates/app/src/connection_panel.rs`

- `collapsed: HashSet<FolderId>`(접은 폴더). 처음엔 비어 모두 펼친다. 앱이 떠 있는 동안 남고, 연결을 더하거나 고치거나 지워도 그대로다.
- `layout()`: 저장소의 `list()`와 접은 폴더로 `Layout`을 만든다. 목록을 읽기 전이나 읽지 못했으면 비었다(지금과 같다).
- `RowKey::Folder(FolderId)`. 고른 행이 접은 폴더 안으로 숨으면(`fallback`) 가장 가까운 보이는 위 폴더를 고른다. 트리 노드는 지금처럼 남은 조상 노드, 그다음 연결 행, 그 행도 숨었으면 폴더다. 지운 연결이나 폴더면 든 폴더가 없어 선택이 없어진다(지금과 같다).
- `toggle_folder`: 폴더 행의 화살표(`folder-toggle`), 두 번 누르기, Enter, ←·→가 부른다. 트리의 접기와 달리 아래 트리의 불러오기를 거두지 않는다. 폴더는 화면에서 숨기기만 하고 연결은 그대로다.
- `render_folder`: 화살표, 이름(`folder-name`, 끝 말줄임), 접혀 있고 안(아래 폴더 포함)에 열린 연결(연결 중, 연결됨)이 있으면 흐린 `열림 N`(`folder-open`). 행 모양(바깥 들여쓰기, 안쪽 여백)이 연결 행과 같아 화살표가 줄을 맞춘다.
- 연결 행은 깊이만큼 바깥을 들여쓴다(`indent_width`). 트리 상태 줄(`TreeStatus`)은 그 연결 깊이 + 1로 들여쓴다.
- 테스트 전용 `outline()`: 행마다 깊이만큼 들여쓴 글(`▾ 운영`, `  서울 PG`, 고른 행은 `*`).

### 테스트

- `panel_rows.rs`: `folders_come_first_then_connections`, `closed_folder_hides_everything_below`, `tree_under_folder_is_indented`(트리 노드와 `TreeStatus` 깊이, 접은 폴더면 트리도 숨김), `probes_stay_first`, `right_expands_folder_then_enters`(빈 폴더 포함), `left_collapses_folder_then_goes_up`. 기존 테스트는 `Layout::flat`과 `depth` 칸만 바꿨다.
- `main_view/tests/folders.rs`(헤드리스): `seeded_folders_are_listed`, `folder_toggles_by_mouse_and_keys`(화살표, ←·→, Enter, 두 번 누르기, 연결의 ←), `collapse_keeps_connection_and_selection_moves_to_folder`(연결한 연결의 폴더를 접으면 연결은 그대로, 선택은 폴더로, `열림 1`, 다시 펼치면 트리 펼침이 되살아남), `expansion_survives_edits`.

## 2. 계획과 달라진 점

- `reveal_folder`(폴더와 위 폴더 펼치기)는 3단계로 미뤘다. 2단계에는 부르는 곳이 없다.
- 구현계획서의 "Enter는 폴더 행에서 펼치기·접기" 테스트를 화면 테스트(`folder_toggles_by_mouse_and_keys`)에 넣었다.
- 2단계를 커밋하기 전에 3단계를 시작해, 2단계 코드는 3단계와 한 커밋(`Task #73: 2·3단계 - 패널 행과 키, 폴더 다루기`)에 들어갔다. 위 전체 테스트는 3단계 변경 전에 빌드한 2단계 코드로 돌렸다.

## 3. 테스트와 확인 결과

```
$ cargo fmt --all
(출력 없음)
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings
(경고 없음)
$ cargo test -p dadb-app panel_rows
test result: ok. 23 passed; 0 failed; 1 ignored
$ cargo test -p dadb-app folders   (main_view::tests::folders와 이름에 folders가 든 트리 테스트)
test result: ok. 14 passed; 0 failed; 0 ignored
$ cargo test --workspace --no-fail-fast -- --test-threads=4   (묶음별 "test result" 합계, 2단계 코드)
58 suites, 2044 passed, 0 failed, 21 ignored
```

변이 확인(하나씩 망가뜨리고 그 테스트를 돌린 뒤 되돌렸다. 되돌린 파일은 `cmp`로 원본과 같음을 확인했다. 3단계 코드가 함께 있는 작업 트리에서 돌렸다, 2절):

| 변이 | 바꾼 곳 | 잡은 테스트 |
|---|---|---|
| S2-M1 | 접은 폴더 안도 행을 만든다 | `closed_folder_hides_everything_below`, `tree_under_folder_is_indented` |
| S2-M2 | 트리 행 깊이에 연결 깊이를 더하지 않는다 | `tree_under_folder_is_indented` |
| S2-M3 | 펼친 폴더의 ←가 접지 않고 위로 간다 | `left_collapses_folder_then_goes_up` |
| S2-M4 | 숨은 연결 행의 선택을 폴더로 옮기지 않는다 | `collapse_keeps_connection_and_selection_moves_to_folder` |
| S2-M5 | 연결을 폴더보다 먼저 둔다 | `folders_come_first_then_connections` 외 3개 |
| S2-M6 | 보이는 위 폴더를 찾지 않는다 | `collapse_keeps_connection_and_selection_moves_to_folder` |

6개 모두 잡혔다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계의 메뉴·버튼은 `RowKey::Folder`로 고른 폴더를 안다. 새 연결·새 폴더의 위치(`place_for_new`)도 고른 행에서 정한다.
- 옮기거나 만든 뒤 그 폴더를 보이게 하는 `reveal_folder`를 3단계에서 더한다.
