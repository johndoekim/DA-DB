# Task #65 3단계 보고서: 후보 다듬기, `*` 펼치기, 키워드 대소문자, 범위 반영

| 항목 | 값 |
|---|---|
| 이슈 | #65 |
| 브랜치 | `task/65-completion-polish` |
| 마일스톤 | P2 |
| 수행계획서 | [task_65.md](../plans/task_65.md) |
| 구현계획서 | [task_65_impl.md](../plans/task_65_impl.md) |
| 작성일 | 2026-12-09 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08, "여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **core**
  - 새 맥락 `Place::Star { qualifier }`(25-12): 커서 바로 앞이 `SELECT` 목록의 `*`나 `이름.*`다. 목록 자리는 `*`(또는 이름) 앞이 `SELECT`·`DISTINCT`·`ALL`이나 쉼표인 것으로 본다. 곱하기(`a *`), `count(*)`, `*` 뒤의 공백은 아니다.
    - 바꿀 범위(`typed`)는 `*`나 `이름.*`다.
    - 한정자 없는 `*`면 `relations`는 커서 블록의 관계만이다(`scope::Reach::OwnBlock`). 안쪽 서브쿼리의 `*`가 바깥 관계를 펼치지 않게 한다.
  - `CompletionSite::keyword_case: KeywordCase`(25-13)
    - 친 단어에 대문자가 있으면 대문자다.
    - 아니면 커서 앞의 가장 가까운 예약어를 따른다. `name` 같은 비예약 키워드는 보지 않는다.
    - 앞 예약어가 없으면(문장 맨 앞) 친 단어가 소문자일 때 소문자다. 기본은 대문자다.
  - `KeywordCase::apply`로 대문자 키워드를 그 대소문자로 쓴다.
- **app 후보**(`completion_items.rs`)
  - 25-5: 넣은 뒤 공백을 붙이지 않는 다음 글자에 단어 글자(영숫자, 한글, `_`, `$`), `.`, `(`를 더했다. `SELECT em|ail`에서 Ctrl+Space로 `email`을 넣으면 `emailail`이 된다. 지금처럼 뒤 글자는 바꾸지 않고 공백만 없앴다.
  - 25-7: 같은 관계를 별칭 없이 다시 쓰면(바깥 쿼리와 서브쿼리의 `FROM users`) 열을 한 번만 낸다. 한정자도 붙지 않는다.
  - 25-12 `*` 펼치기: Ctrl+Space에서만 후보 하나 "열 N개로 펼치기"(설명 "모든 열")를 낸다. 넣으면 열 목록으로 바꾼다.
    - 관계가 여럿이면 `별칭.열`(별칭이 없으면 관계 이름), `이름.*`면 쓴 그대로의 `이름.`을 붙인다.
    - CTE·파생 테이블이면 그 열과 `stars`의 트리 열이다.
    - 열을 아직 불러오지 않았으면 기다렸다(`missing`) 다시 채운다. 트리에서 찾지 못한 관계가 있으면 틀린 목록을 넣지 않게 내지 않는다.
    - 후보가 하나라 Ctrl+Space가 바로 넣는다(기존 동작). 열을 기다려야 했으면 메뉴로 보인다.
  - 25-13: 키워드의 보이는 글자와 넣는 글자를 `keyword_case`로 쓴다.
  - 25-14 범위 반영
    - `RelationSource::Derived`는 트리에서 찾지 않는다. 같은 이름의 테이블을 가린다.
    - 열은 그 열 이름(설명 "CTE · c"나 "서브쿼리 · x")과 `stars` 관계의 트리 열이다.
    - 문장 관계 이름의 설명은 "CTE"·"서브쿼리"다.
- **app 공급자**(`completion.rs`, 25-8): 기다리던 자리가 끝났는데 모두 실패면 메뉴를 다시 채우지 않는다. 다시 채우면 고른 줄이 첫 행으로 돌아간다.
- **가짜 드라이버**: `FakeState::fail_catalog_calls`. 이름을 넣은 메타데이터 조회는 서버 에러로 실패한다(그 자리만 실패, 연결은 그대로).
- **에디터**: 테스트용 `SqlEditor::menu_revision`(GPUI Kit 메뉴 판, 다시 채울 때마다 는다).

## 2. 계획과 달라진 점

- **25-13 규칙**: 계획(3.4 A)은 "친 단어를 따르고, 친 글자가 없으면 앞 키워드를 따른다"였다. 그렇게 하면 대문자로 키워드를 쓰는 사람이 열 이름을 소문자로 칠 때(`SELECT e`) 키워드가 소문자(`else`)로 바뀐다. 기존 테스트 셋이 이것으로 실패했다. 그래서 친 단어는 대문자가 있을 때만 보고, 소문자면 앞 예약어를 먼저 따르게 바꿨다. 문장 맨 앞에서 소문자로 치면(`sel`) 소문자다.
  - 이 규칙에 맞춰 기존 테스트 일곱의 기댓값을 바꿨다. 모두 문장 맨 앞에서 소문자로 친 경우다.
    - `completion_items.rs`: `keywords_replace_typed_word`(이름도 바꿈, 입력 `SEL`), `exact_word_gives_no_items_when_typed`(`from`), `no_space_before_whitespace_or_closer`(`select`)
    - `sql_editor.rs`: `tab_accepts_only_when_menu_open`, `typing_letters_opens_filtered_menu`, `enter_accepts_candidate`, `ctrl_space_inserts_single_candidate`(`select`)
- **25-5**: 계획은 공백만 없애는 것이었다. 뒤 글자를 바꾸는 방식(단어 전체 바꾸기)은 빈 글자에서 Ctrl+Space를 누를 때 뒤 단어를 지우게 되어 넣지 않았다.
- **25-11**: 계획대로 화면 테스트를 더했다(`reconnect_drops_waiting_completion`). 다시 연결하면 옛 트리 모델이 버려진다. 옛 트리의 늦은 응답이 메뉴를 채우지 않고, 기다리던 요청이 새 트리에 넘어가지 않는다.

## 3. 테스트와 확인 결과

- core(`complete/tests.rs`): `star_slots`, `keyword_case_follows_typing`. 자동완성 44개가 통과했다.
- app 단위(`completion_items.rs`)
  - `no_space_before_word_dot_or_paren`
  - `same_relation_twice_gives_columns_once`
  - `keywords_follow_typed_case`
  - `star_expands_to_columns_on_request`: 관계 하나·둘, `u.*`, 글자로는 띄우지 않음, 기다림, 모르는 관계
  - `cte_and_derived_columns_are_candidates`: CTE 열과 설명, 파생 테이블, CTE 안 `*`, CTE가 테이블을 가림
- app 화면(`main_view.rs`)
  - `failed_names_do_not_refill_menu`: 실패한 자리로 메뉴 판이 바뀌지 않는다.
    - 처음에는 열 조회만 실패하게 했다. 전체 테스트의 부하에서 관계 목록이 늦게 와 정상으로 다시 채우면서 판이 늘어 실패했다.
    - 그래서 관계 목록과 열을 모두 실패하게 하고, 판은 조회를 붙잡아 둔 채 키 처리가 끝난 뒤 읽게 했다.
    - 고치기 전 코드로 돌리면 판이 1 → 2가 되어 실패한다. 고친 코드로 세 번 돌려 모두 통과했다.
  - `reconnect_drops_waiting_completion`
- `cargo test -p dadb-app -- completion`: 34개 통과
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test -j 4 --workspace --no-fail-fast`(Docker 켬): 통과 1,415, 실패 0, 제외 18
  - 첫 실행은 세션이 다시 시작되며(PC 재시작으로 보임) Docker가 꺼져 드라이버 테스트가 모두 실패했다. Docker Desktop을 켜고 다시 돌렸다.
  - MySQL 묶음 넷(`cancel`, `keywords`, `read_only`, `transaction`)의 15개가 컨테이너 시작 시간 초과로 실패했다. 넷을 `--test-threads=1`로 다시 돌려 모두 통과했다(위 수에 넣었다).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 키마다 하는 일이 늘었다. 쿼리 블록 나누기, CTE 정의 모으기, 키워드 대소문자 판정이다. 4단계에서 관계 1만 개 측정과 큰 스크립트 측정을 함께 다시 잰다.
