# Task #73 4단계 보고서: 측정, 확인, 문서, 최종 검토

| 항목 | 값 |
|---|---|
| 이슈 | #73 |
| 브랜치 | `task/73-connection-folders` |
| 마일스톤 | P2 |
| 수행계획서 | [task_73.md](../plans/task_73.md) |
| 구현계획서 | [task_73_impl.md](../plans/task_73_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 측정(자식 세션, `main`과 번갈아)

`main`(`92df2c5`)은 `git worktree add --detach target/wt-main origin/main`으로 꺼내 같은 빌드 폴더에서 release로 빌드했다. 실행 파일은 `target/measure-main/`, `target/measure-branch/`에 복사해 `-Exe`로 넘겼다. 측정 스크립트는 각자 자기 저장소의 것을 썼다. 그래서 `main`은 형식 6 예시 연결 파일(연결 10개)을, 브랜치는 형식 7 예시 연결 파일(같은 연결 10개, 폴더 3개에 7개)을 읽는다. 자식 세션 값은 원래 세션 기준값과 견주지 않는다.

- **빌드 폴더를 같이 쓸 때의 함정**: `main` 작업 트리를 같은 빌드 폴더에서 빌드한 뒤 브랜치를 빌드하니 2초 만에 끝나고 `main`의 실행 파일이 그대로 남았다. 경로 패키지의 빌드 해시가 작업 공간 기준 상대 경로로 같아, 브랜치 빌드가 `main` 작업 트리 파일로 만든 결과를 새것으로 본 것이다. 브랜치 소스를 건드려도(`touch`) 마찬가지였다. `cargo clean -p dadb-app -p dadb-config --release`로 두 패키지를 지우고 다시 빌드했고, 브랜치 실행 파일에만 `폴더로 옮기기` 글이 든 것을 확인했다. #72 5단계는 브랜치를 먼저 빌드해 이 일을 겪지 않았다.

### 실행 파일 크기

| `main` | 브랜치 | 차이 |
|---|---|---|
| 56,140,800 B | 56,360,960 B | +220,160 B(+0.39%) |

새 의존성은 없다. 폴더 모델과 파일 칸, 패널의 폴더 행·메뉴·하위 메뉴, 폴더 대화상자가 늘린 몫이다.

### 콜드 스타트(`measure_startup.ps1 -Runs 20`, 중앙값 ms)

| 묶음 | 순서 | `main` | 브랜치 |
|---|---|---|---|
| 1 | `main` 먼저 | 305 | 303.5 |
| 2 | `main` 먼저 | 304.5 | 305.5 |
| 3 | 브랜치 먼저 | 307.5 | 301.5 |
| 4 | 브랜치 먼저 | 305.5 | 305.5 |

같다. 연결 파일 읽기에 폴더 표와 배치 검사(순환 검사 포함)가 더해졌지만 폴더 3개, 연결 10개에서는 드러나지 않는다.

### 대기 메모리(`measure_memory.ps1 -Runs 5 -Connect`, 중앙값)

| 묶음 | 순서 | `main` Private Bytes | 브랜치 Private Bytes |
|---|---|---|---|
| 1 | `main` 먼저 | 100.5 MB | 100.1 MB |
| 2 | 브랜치 먼저 | 100.4 MB | 100.5 MB |

같다. 늘어난 상태는 폴더 목록, 배치 표, 접은 폴더 집합뿐이다.

## 2. 한글 입력(Windows Microsoft IME, 자식 세션, release)

```
& ./scripts/run_in_child.ps1 -JobTimeoutSeconds 900 scripts/check_ime.ps1 -Exe <브랜치 실행 파일> -Targets '폴더 이름,연결 이름'
```

`폴더 이름`(새 대상)과 `연결 이름`(머리글에 `+ 폴더`가 생겨도 `+ 새 연결`로 대화상자가 열리는지) 모두 C1~C8 통과(`판정(값 비교 케이스): 모두 통과`). 폴더 이름의 C3는 Enter로 저장해 연결 파일에 `name = "한글"` 폴더가 생겼다. 조합 표시(1번)는 `폴더 이름-C1-gksr.png`에서 `한ㄱ`가 조합 중으로 보이고, 후보창(5번)은 `폴더 이름-C8-hanja.png`에서 칸 바로 아래에 뜬다. 그 캡처에서 C3로 만든 `한글` 폴더 안에 새 폴더를 만들려는 대화상자(`위치: 한글`)가 보인다.

## 3. 화면 확인(자식 세션, `capture_app.ps1`, 폴더 3개·연결 4개 씨앗)

| 캡처 | 본 것 |
|---|---|
| `folders` | `운영` ⊃ `서울` ⊃ `서울 PG`, `운영 PG`, `개발` ⊃ `개발 MySQL`, 맨 위 `로컬 파일`. 폴더 먼저, 깊이만큼 들여쓰고 화살표와 연결 이름이 줄을 맞춘다 |
| `folder-menu` | `서울` 오른쪽 클릭: 새 폴더, 이름 바꾸기, 폴더로 옮기기 ▸, 삭제. 하위 메뉴는 `맨 위`, `✓ 운영`(지금 자리), `개발`이고 `서울` 자신은 없다 |
| `conn-menu` | `로컬 파일` 오른쪽 클릭: 연결, 편집, 폴더로 옮기기 ▸, 삭제. 하위 메뉴는 `✓ 맨 위`, `운영`, `운영 / 서울`, `개발` |
| `folder-delete` | `'운영' 폴더를 삭제할까요?`와 `안의 폴더 1개와 연결 1개는 지우지 않고 '맨 위'에 둔다`, 위험 색 `삭제` |
| `folder-error` | 빈 이름으로 Enter: `폴더 이름을 입력한다`(빨강), 대화상자는 그대로, `위치: 개발` |
| `folder-open` | `서울 PG`를 연결하는 중에 `서울`을 접으면 `▸ 서울 열림 1`, 아래 상태 줄 `연결 중...` |

한글 입력 캡처에서 결함 하나를 찾았다. 연결 없이 폴더만 있으면 폴더 행 위에 `저장된 연결이 없다`가 떴다. 폴더가 있으면 그 글을 띄우지 않게 고쳤다(`folder_only_list_is_not_empty`).

## 4. 문서

- `architecture.md` "연결 저장": 나누는 곳 표의 `ConnectionStore`(폴더), 파일 예시를 형식 7로(`[[folders]]`, `folder`), 형식 7 규칙, "연결 폴더" 문단(배치를 `ConnectionList`에 둔 이유, 폴더 조작 규칙, 패널, 만들 자리와 옮기기). "패널 행"에 폴더 행과 깊이, 숨은 선택, 폴더 행의 편집·삭제(연결 버튼과 편집·삭제 버튼이 켜지는 행을 나눠 적었다), 키와 마우스. 아래 5절의 고침(같은 이름이 있는 곳 막기, 숨은 운영 연결 표시, 바뀐 것이 없으면 쓰지 않기)도 "연결 폴더" 문단에 적었다.
- `task_73_stage1.md` 2절: `from_parts`가 받는 꼴이 구현계획서와 다른 점, `MoveTarget`이 4단계에서 `state`로 바뀐 점.
- `roadmap.md`: #73 행의 형식 버전을 7로(6은 #63이 썼다), #73 메모(후속 제안: 끌어 놓기, 펼침 되살리기는 #85와 함께).
- `ime_checklist.md`, `check_ime.ps1`: 대상 `폴더 이름`(`+ 폴더`로 열고, C3는 저장된 폴더 이름, 끝나면 Esc).

## 5. 최종 검토

브랜치 전체(`main`과의 차이)를 새 검토자(서브에이전트)에게 맡겼다. 결론을 주지 않고 코드와 계획서만 줬다. 찾은 8가지를 아래처럼 다뤘다.

| # | 찾은 것 | 다룬 것 |
|---|---|---|
| 1 | 옮겨 갈 곳에 같은 이름의 폴더가 있으면 하위 메뉴에서 눌러도 아무 일 없이 닫힌다(`move_item`이 `NameTaken`으로 거절하고 알림이 없다) | 고침. `MoveTarget`의 `current: bool`을 `state: TargetState`(`Open`, `Current`, `NameTaken`)로 바꿨다. 하위 메뉴는 그 자리에 `(같은 이름이 있다)`를 붙이고 누를 수 없게 한다. `move_targets_mark_taken_names`(config), `move_folder_menu_marks_taken_names`(화면) |
| 2 | 트리 행을 고른 채 위 폴더를 접을 때 선택이 폴더로 가는 길(트리 → 연결 → 폴더)에 테스트가 없다 | 테스트 더함. `tree_selection_moves_to_folder_when_hidden` |
| 3 | `change_folders`가 목록이 그대로여도(같은 이름으로 이름 바꾸기) 파일을 쓴다 | 고침. 바꾸기 전 목록과 같으면 쓰지 않고 알리지도 않는다. `unchanged_rename_does_not_write` |
| 4 | 지운 폴더의 id가 접은 폴더 집합에 남는다 | 고침. 저장소가 바뀌면 없는 폴더를 뺀다(`forget_removed_folders`). 폴더 id는 만든 시각의 나노초라 다시 쓰이지 않아 화면에 드러나지 않는다. 그래서 테스트는 없다(변이 S4-M6이 산다) |
| 5 | 접은 폴더 안에 열린 운영 연결이 있어도 폴더 행은 `열림 N`뿐이라 운영 연결이 눈에 띄지 않는다(CLAUDE.md 7절) | 고침. 그 경우 폴더 행에 빨간 `운영` 표시를 붙인다. `hidden_production_connection_is_marked`, `hidden_plain_connection_has_no_mark` |
| 6 | `architecture.md`의 버튼 문장이 앞뒤가 맞지 않고, 1단계 보고서에 `from_parts` 꼴이 계획과 다른 점이 없다 | 고침(4절) |
| 7 | 측정에서 `main`과 브랜치의 예시 연결 파일이 다르다 | 이미 다뤘다. 각자 자기 저장소의 스크립트와 예시 파일을 썼고 1절에 적었다. 형식 7 파일을 `main`이 읽지 못하므로 같은 파일로 잴 수 없다 |
| 8 | 연결 없이 폴더만 있는 파일의 읽기·쓰기 왕복 테스트가 없다 | 테스트 더함. `folders_without_connections_round_trip` |

### 검토 고침의 변이 확인(`scratchpad/mut73_s4.sh`, 고친 뒤 원래 파일로 되돌린 것을 `cmp`로 확인)

| # | 변이 | 잡은 테스트 |
|---|---|---|
| S4-M1 | `move_targets`가 이름이 겹치는 곳도 `Open`으로 둔다 | `move_targets_mark_taken_names` |
| S4-M2 | 하위 메뉴가 `Current`만 막는다(`NameTaken`을 누를 수 있다) | `move_folder_menu_marks_taken_names` |
| S4-M3 | `change_folders`가 늘 쓴다 | `unchanged_rename_does_not_write` |
| S4-M4 | 운영 표시를 열린 연결이 있으면 붙인다 | 처음엔 살았다. `hidden_plain_connection_has_no_mark`를 더해 잡았다 |
| S4-M5 | 숨은 연결 행에서 폴더로 가지 않고 선택을 없앤다 | `tree_selection_moves_to_folder_when_hidden` |
| S4-M6 | 지운 폴더를 접은 집합에서 빼지 않는다 | 산다(위 4번, 화면에 드러나지 않는다) |
| S4-M7 | 빈 목록 글을 폴더가 있어도 띄운다 | `folder_only_list_is_not_empty` |

## 6. 테스트와 확인 결과

- 새 테스트 8개: `dadb-config` 2개(`move_targets_mark_taken_names`, `folders_without_connections_round_trip`), 화면 6개(`folder_only_list_is_not_empty`, `move_folder_menu_marks_taken_names`, `tree_selection_moves_to_folder_when_hidden`, `hidden_production_connection_is_marked`, `hidden_plain_connection_has_no_mark`, `unchanged_rename_does_not_write`). `main_view::tests::folders` 26개 통과.
- `cargo test --workspace --no-fail-fast -- --test-threads=4`: 58개 묶음, 2068 통과, 0 실패, 21 무시(3단계 2060 + 새 테스트 8).
- `cargo clippy --workspace --all-targets -- -D warnings`, `frame-probe` 기능 빌드의 clippy, `cargo fmt --all --check` 통과.
- 측정(1절), 한글 입력(2절), 화면(3절)은 검토 고침 앞에 했다. 고침은 메뉴 항목 상태, 폴더 행 표시 하나, 저장 생략이라 시작 경로와 대기 상태를 바꾸지 않아 다시 재지 않았다.

## 7. 피드백과 반영

없음

## 8. 다음 단계에 미치는 영향

- #74(DBeaver 가져오기)는 DBeaver 폴더를 `ConnectionList`의 폴더로 옮긴다. `add_folder`와 `upsert`(새 연결의 폴더)를 쓴다.
- #85(연결 패널 편의)의 패널 상태 저장에서 폴더 펼침 되살리기를 함께 본다.
