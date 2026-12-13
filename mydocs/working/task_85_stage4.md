# Task #85 4단계 보고서: 트리 이름 찾기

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

- `panel_rows`
  - `SearchQuery`: 앞뒤 공백을 빼고 소문자로 바꿔 둔 찾기 글이다. 공백뿐이면 만들지 않는다. 이름도 소문자로 바꿔 견준다(유니코드 소문자).
  - `search_rows(layout, lives, name_of, query) -> Found`
    - 모든 폴더와 불러온 노드를 펼친 것처럼 행을 만들고, 이름이 맞는 행과 그 조상만 남긴다. 조상 쌓기로 행을 한 번 훑는다.
    - 불러오는 중·실패·빈 자리·트리 상태 행은 없다. 이름이 없고 아래에 자식 행을 두지 않아 맞지도, 조상으로 남지도 않는다. 묶음 폴더와 이름 없는 객체는 화면 글로 맞추지 않는다.
    - `Found { rows, first_match }`: 이름이 맞는 첫 행의 자리도 돌려준다.
  - 행 만들기에 `Walk { Shown, Everything }`를 더했다. `panel_rows`는 펼친 자리만(`Shown`), 찾기는 모두 펼친 것처럼(`Everything`) 만든다. 트리 하나의 인자를 `TreeWalk`로 묶었다.
  - `navigate_found`: 찾기 결과에서의 키 이동. 펼치거나 접지 않고, →는 바로 아래 자식으로, ←는 부모로 간다.
- 연결 패널
  - 머리글 아래에 찾기 칸(`conn-search`, 자리표시와 접근성 이름 `이름 찾기`, 지우기 단추)을 둔다. 빈 목록에서도 둔다. 첫 연결을 더할 때 목록 자리가 밀리지 않고, 한글 확인 스크립트가 빈 설정 폴더로 띄운 앱에서도 이 칸을 찾는다.
  - 칸의 글이 바뀌면 거른다. 같은 글이면 다시 거르지 않는다. 한글을 조합하는 중에는 칸이 바뀜을 알리지 않으므로 확정된 글로만 거른다.
  - Esc는 글을 지운다(칸의 `clean_on_escape`). Enter와 ↓는 이름이 맞는 첫 행을 고르고 목록으로 포커스를 옮긴다. ↓는 `ConnectionSearch > Input` 문맥에 묶어 입력란의 ↓보다 먼저 맞는다.
  - 맞는 행이 없으면 목록 자리에 `이름이 맞는 항목이 없다. 펼친 적 없는 노드는 찾지 않는다`(`conn-search-empty`)를 보인다.
  - 찾는 중에 노드가 더 오거나 연결이 바뀌면 같은 글로 다시 거른다(행을 다시 만드는 곳이 모두 `rebuild_rows`다).
  - 찾는 동안에는 펼치거나 접지 않는다. 펼침 화살표를 감추고(자리는 둔다), 두 번 누르기와 Enter의 펼치기·접기도 하지 않는다. 글을 지우면 찾기 전 펼침 그대로다.
  - 찾는 동안 결과에서 빠진 행은 고른 채로 둔다. 글을 지우면 다시 고른 채로 보인다.
- `MainView`: 패널을 만들 때 창을 넘긴다(찾기 칸에 든다).

## 2. 계획과 달라진 점

- **찾는 동안의 펼치기·접기**: 계획에 없던 경우다. 결과는 펼침과 상관없이 모두 보이므로, 찾는 동안 실제 펼침을 바꾸면 화면에 변화가 없는데 지운 뒤에 달라진다. 그래서 찾는 동안에는 펼치거나 접지 않는다(화살표를 감추고, →·←는 자식·부모로만 옮긴다).
- **Enter·↓가 고르는 행**: 계획은 "첫 행"이었다. 첫 행은 늘 조상(연결이나 폴더)이라 이름이 맞는 첫 행을 고른다. 이를 위해 `search_rows`가 `Found`로 그 자리를 함께 돌려준다.
- **결과에서 빠진 고른 행**: 조상으로 옮기지 않고 고른 채로 둔다. 옮기면 지운 뒤 다른 행이 골라져 있다.
- **`search_rows`의 인자**: 계획의 `query: &str` 대신 미리 소문자로 바꾼 `&SearchQuery`를 받는다. 노드 이름은 트리에서 직접 읽고, `name_of`는 폴더·연결 이름만 준다. 측정 연결 행은 이름이 없는 것으로 둔다(측정 모드에서만 있다).
- **한글 조합**: 계획은 바뀜을 받을 때 `marked_text_range`를 보고 조합 중이면 거르지 않는 것이었다. 처음엔 그렇게 넣었으나, 변이 확인에서 그 확인을 빼도 테스트가 통과했다. GPUI Kit 0.10.0의 입력란은 조합 중인 글(`replace_and_mark_text_in_range`)에는 바뀜을 알리지 않고 확정할 때만 알린다(`state.rs`, "Marked text does not emit `InputEvent::Change`"). 그래서 쓰이지 않는 확인을 뺐고, 이 동작은 `composing_text_waits_for_commit`이 지킨다(GPUI Kit을 올려 동작이 바뀌면 이 테스트가 깨진다). Windows IME는 앞 글자를 확정한 뒤 다음 글자를 조합하므로 확정할 때마다 거른다. 화면 확인은 5단계 `check_ime.ps1`에서 한다.
- **상태 행 건너뛰기**: 처음엔 찾기용 행 만들기에서 불러오는 중·실패·빈 자리·트리 상태 행을 만들지 않았다. 변이 확인에서 그 분기를 없애도 결과가 같았다. 상태 행은 이름이 없고 그 아래 더 깊은 행이 없어 거르기에서 늘 빠지기 때문이다. 분기를 빼고 `search_rows` 설명에 그 까닭을 적었다.

## 3. 테스트와 확인 결과

| 확인 | 결과 |
|---|---|
| `cargo test -p dadb-app -- panel_search panel_rows` | 39 통과, 2 무시(측정용) |
| `cargo clippy --workspace --all-targets -- -D warnings` | 경고 없음 |
| `cargo fmt --all -- --check` | 바뀐 것 없음 |
| `cargo test --workspace --no-fail-fast -- --test-threads=4` | 59개 묶음, 2178 통과, 0 실패, 23 무시 |
| 찾기 칸을 빈 목록에서도 보이게 바꾼 뒤 `cargo test -p dadb-app` | 1135 통과, 0 실패, 8 무시 |

새 테스트:
- `panel_rows` 단위
  - `search_keeps_matches_and_ancestors`: 맞는 행과 조상, `first_match`, 결과 없음
  - `search_reveals_collapsed_loaded_nodes`: 접은 연결·노드·폴더 안, 찾은 뒤에도 펼침 그대로
  - `search_ignores_unloaded_and_placeholders`: 불러오는 중·실패·끊김 상태 행이 없다. 열지 못한 트리는 찾지 않는다
  - `search_is_case_insensitive`: `ORDERS`↔`orders`, `USERS`↔`Users`, `주문`, 앞뒤 공백, 공백뿐인 글
  - `search_matches_folders_and_connections`: 맞는 폴더의 안은 남기지 않는다, 하위 폴더
  - `empty_group_folder_kept_only_as_ancestor`: 묶음 이름(`제약`)과 이름 없는 제약의 글(`검사`)로는 맞지 않는다
  - `found_rows_move_without_folding`
  - `search_ten_thousand_relations_time`(무시, 측정용)
- `main_view/tests/panel_search.rs`: `typing_filters_rows`, `clearing_restores_expansion`, `esc_clears_query`, `enter_selects_first_match`, `down_moves_to_results_without_folding`, `no_match_shows_hint`, `selection_survives_filter`, `new_children_loaded_while_searching_are_filtered`, `composing_text_waits_for_commit`

측정(release, 이 PC, `cargo test -p dadb-app --release -- --ignored … --nocapture`):

| 측정 | 값 | 판정 |
|---|---|---|
| `search_ten_thousand_relations_time`: 관계 1만 개와 열 5만 개를 불러 둔 트리에서 찾기 한 번(20번) | 중앙값 3.59 ms, 최대 7.64 ms | 16.7 ms 안, 통과 |

찾기 글이 없을 때 행이 그대로인지(행 만들기에 `Walk`를 더한 영향). 3단계 커밋(`d7d2968`, 찾기 전)을 작업 트리로 꺼내 같은 target 폴더로 빌드하고, 지금 코드와 번갈아 세 번씩 쟀다:

| 측정 | 지금(세 번) | 찾기 전(세 번) |
|---|---|---|
| `ten_thousand_relation_rows_time` 행 목록 중앙값 | 224, 129, 140 µs | 353, 125, 266 µs |
| `ten_thousand_relations_frame_time` 펼치기 전 다시 그리기 중앙값 | 1.80, 1.70, 1.53 ms | 1.62, 1.78, 1.59 ms |
| 같은 측정의 펼치기 | 20.7, 19.3, 17.1 ms | 19.1, 22.4, 21.8 ms |
| 같은 측정의 휠 프레임 중앙값(최대) | 10.64(23.8), 10.57(20.5), 10.22(22.6) ms | 10.25(21.8), 10.62(21.5), 10.28(25.2) ms |

두 쪽 값이 서로 겹친다. 회귀는 보이지 않는다.

변이 확인(바꾼 뒤 테스트를 돌리고 되돌렸다. 모두 되돌린 파일이 원본과 같다):

| 변이 | 바꾼 것 | 결과 |
|---|---|---|
| S4-M1 | 맞는 행만 남기고 조상을 남기지 않음 | `search_keeps_matches_and_ancestors`가 잡음 |
| S4-M2 | 대소문자를 가림 | `search_is_case_insensitive`가 잡음 |
| S4-M3(처음) | 찾기용 행 만들기에서 상태 행도 만듦 | 살아남음. 상태 행은 거르기에서 늘 빠진다. 분기를 뺐다(2절) |
| S4-M3 | 상태 행을 화면 글(`불러오는 중…`)로 맞춤 | `search_ignores_unloaded_and_placeholders`가 잡음(`불러`로 찾기를 더했다) |
| S4-M4 | 찾는 동안 키 이동에 `navigate`를 씀(←가 접는다) | `down_moves_to_results_without_folding`이 잡음(지운 뒤 펼침이 바뀜) |
| S4-M5 | 접은 자리는 찾지 않음 | `search_reveals_collapsed_loaded_nodes`가 잡음 |
| S4-M6 | 조합 중인지 보지 않음 | 살아남음. 입력란이 조합 중에는 바뀜을 알리지 않는다. 확인을 뺐다(2절) |
| S4-M7 | 결과에서 빠진 선택을 조상으로 옮김 | `selection_survives_filter`가 잡음 |
| S4-M8 | Enter가 첫 행(조상)을 고름 | `enter_selects_first_match`가 잡음 |
| S4-M9 | 찾는 동안 펼침 화살표를 보임 | `typing_filters_rows`가 잡음 |

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

5단계 `check_ime.ps1`에 찾기 칸 대상을 더한다.
