# Task #25 1단계 보고서: 키워드 자동완성

| 항목 | 값 |
|---|---|
| 이슈 | #25 |
| 브랜치 | `task/25-editor-autocomplete` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_25.md](../plans/task_25.md) |
| 구현계획서 | [task_25_impl.md](../plans/task_25_impl.md) |
| 작성일 | 2026-12-01 |
| 승인 | G3 생략: 작업지시자 지시 "g3 까지 계속 승인해"(2026-12-01, 작업 절차 1절 예외)에 따라 멈추지 않고 진행 |

## 1. 한 일

에디터에 GPUI Kit 자동완성 메뉴를 달고 키워드를 낸다. 이름(스키마, 관계, 열)과 맥락 판정은 2·3단계에서 더한다.

- **GPUI Kit 가정 확인(먼저)**: 구현계획서 1단계 1번의 다섯 가지를 키워드 셋만 내는 임시 공급자로 확인했다. 모두 된다. 그래서 동작은 수행계획서 3.2절대로다.
  - Tab: 메뉴가 열렸으면 `route_overlay_action`으로 Enter처럼 넣는다. 닫혔으면 `cx.propagate()`로 넘겨 GPUI Kit 들여쓰기가 받는다.
  - 공백: 글을 고치면 GPUI Kit이 메뉴를 닫고, 공백은 다시 띄우는 글자가 아니라 닫힌 채다.
  - Ctrl+Enter: 메뉴가 받지 않고 넘긴다. 에디터가 실행을 내기 전에 메뉴를 닫는다.
  - 한글 조합: GPUI Kit은 조합 중에 메뉴를 닫지 않는다. 에디터 상태를 지켜보다 조합이 시작되면 닫는다.
  - 다시 채우기: `present_completion_items`로 바꾼 후보를 Enter가 넣는다.
- **core**(새 파일 `complete.rs`, `complete/keywords.rs`, `complete/tests.rs`)
  - `completion_keywords(dialect)`: PostgreSQL 13~18 `pg_get_keywords()` 전부(비예약어 포함)의 합집합, 495개, 대문자. 13~17에만 있는 단어는 `RECHECK` 하나이고, 18이 13보다 더한 단어는 `JSON_*`, `MERGE` 등 45개다.
  - `MatchRank { Prefix, Contains }`, `CandidateGroup { Name, Keyword }`, `match_rank`, `rank_candidates`, `is_exact_match`. 대소문자는 ASCII만 무시하고, 후보마다 새 글자를 만들지 않는다.
- **app**
  - `completion_items.rs`(순수): `Trigger { Typed, Invoked }`, `Suggestions { typed, items, missing }`, `suggest`, `highlight_typed`, `MAX_ITEMS = 500`. 1단계에서는 `names`를 쓰지 않고 `missing`은 비어 있다.
    - 친 단어는 커서 앞의 단어 글자(core 토크나이저와 같은 글자)다. 숫자로 시작하면 후보가 없다.
    - 넣을 범위는 `text_edit`로 준다. 커서 바로 뒤가 공백·`)`·`,`·`;`이면 뒤 공백을 붙이지 않는다.
    - 자동으로 띄웠는데 친 단어가 후보와 똑같으면 후보를 비워 메뉴를 닫는다.
  - `completion.rs`: `SqlCompletion`(`CompletionProvider`). 영문 글자, 숫자, `_`, `.`을 하나 칠 때만 띄운다. 한글은 띄우지 않는다.
  - `sql_editor.rs`
    - 공급자, 일치 칠하기(`highlight_typed`), 메뉴 최대 너비(`MENU_MAX_WIDTH = 480px`)를 단다.
    - 동작 `TriggerCompletion`(Ctrl+Space, 모든 OS), `AcceptCompletion`(Tab)을 키 문맥 `Input && mode == editor`에 묶는다(`bind_keys`, `SqlEditor::new`에서 부른다).
    - Ctrl+Space는 이미 있는 후보가 하나면 바로 넣고, 아니면 메뉴를 띄운다. 한글 조합 중이면 하지 않는다.
- **의존성**: 워크스페이스에 `lsp-types = "=0.97.0"`, app이 쓴다. `Cargo.lock`은 `dadb-app`의 의존 목록에 `lsp-types` 한 줄만 늘었다. GPUI Kit이 이미 쓰는 같은 패키지라 새 패키지는 없다.
- **PG 통합 테스트**(`tests/catalog.rs`): `completion_keywords_cover_server`. 서버의 모든 키워드가 목록에 있는지 본다.

## 2. 계획과 달라진 점

- **화면 테스트의 Enter·Tab은 GPUI Kit `press`로 누른다.** GPUI `simulate_keystrokes`는 키를 처리한 뒤에도 흉내 낸 IME 글자(`\n`)를 다시 넣는다. 메뉴가 Enter를 받아 넣은 뒤 줄바꿈이 하나 더 들어가 처음에 `refilled_menu_accepts_new_item`이 실패했다. GPUI Kit의 테스트 도우미는 같은 까닭으로 Enter·Tab에 흉내 낸 글자를 넣지 않는다(`gpui-kit` `test.rs`의 `press_key` 주석). 실제 Windows에서는 줄바꿈이 더 들어가지 않는 것을 확인했다(3절).
- **Tab으로 넣은 뒤 `cx.stop_propagation()`을 부른다.** GPUI Kit 메뉴는 키를 처리하기 전에 `cx.propagate()`를 불러 두어, 멈추지 않으면 넣은 뒤 들여쓰기까지 된다.
- **`SqlCompletion::new`는 아직 상태가 없다.** 연결의 스키마 트리를 드는 일은 3단계에서 한다. 그때까지 `suggest_now`에 `#[expect(clippy::unused_self)]`를 둔다(3단계에서 지운다).
- core `exact_match_ignores_ascii_case`에 빈 글자 경우(`("FROM", "")` → `false`)를 더했다.

## 3. 테스트와 확인 결과

**가정 확인(임시 공급자, 연결 전)**: `cargo test -p dadb-app --bin dadb-app sql_editor`

```
test sql_editor::tests::composition_closes_open_menu ... FAILED
test sql_editor::tests::ctrl_enter_with_menu_open_runs_and_closes ... FAILED
test sql_editor::tests::tab_accepts_only_when_menu_open ... FAILED
test result: FAILED. 7 passed; 3 failed; ...
```

세 가지는 에디터 연결이 없어 실패했다(공백 닫기와 다시 채우기는 GPUI Kit 동작이라 처음부터 통과). 연결 뒤 `test result: ok. 10 passed`.

**새 테스트**(`cargo test --workspace`의 해당 줄)

```
test complete::tests::exact_match_ignores_ascii_case ... ok
test complete::tests::keyword_list_is_sorted_uppercase ... ok
test complete::tests::match_rank_prefers_prefix ... ok
test complete::tests::ranking_keeps_order_of_equal_labels ... ok
test complete::tests::ranking_orders_prefix_group_then_name ... ok
test complete::tests::ranking_truncates_to_limit ... ok
test completion_items::tests::exact_word_gives_no_items_when_typed ... ok
test completion_items::tests::highlight_uses_word_after_dot ... ok
test completion_items::tests::keywords_replace_typed_word_in_upper_case ... ok
test completion_items::tests::no_space_before_whitespace_or_closer ... ok
test completion_items::tests::number_gives_no_items ... ok
test completion_items::tests::positions_count_characters ... ok
test completion_keywords_cover_server ... ok
test sql_editor::tests::composition_closes_open_menu ... ok
test sql_editor::tests::ctrl_enter_with_menu_open_runs_and_closes ... ok
test sql_editor::tests::ctrl_space_inserts_single_candidate ... ok
test sql_editor::tests::ctrl_space_opens_menu_without_typing ... ok
test sql_editor::tests::enter_accepts_candidate ... ok
test sql_editor::tests::escape_closes_menu_only ... ok
test sql_editor::tests::exact_word_closes_menu_and_enter_breaks_line ... ok
test sql_editor::tests::hangul_does_not_open_menu ... ok
test sql_editor::tests::refilled_menu_accepts_new_item ... ok
test sql_editor::tests::space_closes_menu ... ok
test sql_editor::tests::tab_accepts_only_when_menu_open ... ok
test sql_editor::tests::typing_letters_opens_filtered_menu ... ok
```

`completion_keywords_cover_server`는 목록이 먼저 있어 처음부터 통과했다. 목록에서 `ZONE`을 잠시 지우고 돌려 `자동완성 키워드 목록에 서버 키워드가 빠졌다: ["ZONE"]`로 실패하는 것을 본 뒤 되돌렸다.

**전체 확인**
- `cargo fmt --all`: 바뀐 것 없음
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 통과
- `cargo test --workspace`: 모두 통과(app `353 passed; 0 failed; 3 ignored`, core `99 passed; 0 failed; 2 ignored`, PG `catalog` `9 passed`, 나머지 통합 테스트 모두 `0 failed`)

**실제 앱 확인**(release, Windows, Microsoft IME 영문 모드, 연결하지 않음): `check_ime.ps1`의 도우미로 실제 키(SendInput)를 보내고 UI Automation으로 에디터 값을 읽었다.

```
Tab으로 넣기: 통과 'SELECT '
Enter로 넣기(줄바꿈 없음): 통과 'SELECT '
다 친 단어 + Enter = 줄바꿈: 통과 'from\n'
Esc는 메뉴만 닫음: 통과 'sel'
Ctrl+Space 후보 하나 바로 넣기: 통과 'SELECT '
Ctrl+Enter는 실행(글 그대로): 통과 'sel'
Ctrl+Enter 뒤 상태 줄 '먼저 연결한다': True
```

캡처(저장소에 넣지 않음)로 메뉴를 봤다. `SELECT * ` 뒤 Ctrl+Space에서 키워드가 이름순으로 나오고, 오른쪽에 흐린 기울임꼴로 `키워드`가 보인다. 메뉴 너비는 내용에 맞고 480px을 넘지 않는다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계는 `suggest`에서 친 단어를 core `completion_site`의 `typed`로 바꾸고, `Place::Nothing`이면 후보를 내지 않는다.
- 3단계는 `SqlCompletion`에 모델과 기다리기 상태를 넣고 `suggest_now`의 `#[expect]`를 지운다.
- 4단계의 C10·C3에서 한국어 IME의 Enter가 메뉴를 거치는 길을 실제로 본다. 1단계에서는 영문 모드만 봤다.
