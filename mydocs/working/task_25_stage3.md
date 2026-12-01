# Task #25 3단계 보고서: 이름 후보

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

- **`search_path` 조회**
  - core `Connection::search_path(&mut self) -> Result<Vec<SchemaInfo>, QueryError>`(문서 주석 포함)
  - PostgreSQL: `SEARCH_PATH_SQL`(`unnest(current_schemas(false)) WITH ORDINALITY … ORDER BY n`), `catalog::search_path`
  - fake: `FakeCatalog.search_path`(기본 `[public]`). 부르면 `catalog_calls`에 `search_path`를 남긴다.
- **트리 저장소와 모델**
  - `LoadTarget::SearchPath`, `Loaded::SearchPath`. 트리 작업의 `fetch`가 `search_path()`를 부른다.
  - `CatalogTree::request_search_path`, `search_path()`. 응답은 노드 대신 `search_path`에 넣는다. 실패하면 전 값을 두고, 연결이 끊겼으면 `lose`도 부른다. 늦은 응답은 번호가 맞지 않아 버린다.
  - `CatalogModel::new`는 `search_path`를 스키마 목록보다 먼저 요청한다. `refresh(Root)`는 `search_path`도 다시 읽는다.
- **후보 모으기**(`completion_items::suggest`에 `names`)
  - `Relation`: 스키마 이름(넣을 글자 `스키마.`)과 `search_path` 스키마의 관계. 앞 스키마의 같은 이름이 가리는 관계는 뺀다. `FROM`·`JOIN` 뒤면 별칭을 붙인다(`suggest_alias`, 문장의 별칭과 관계 이름을 피한다).
  - `Member`: 문장의 별칭 → 문장의 관계 이름 → 스키마 → `스키마.관계` 순서로 찾는다. `FROM 스키마.` 뒤는 그 스키마의 관계(별칭 붙음)다.
  - `General`: 키워드, 문장 관계의 열, 문장의 별칭과 관계 이름. 같은 이름의 열이 문장의 관계 여럿에 있으면 `별칭.열`(별칭이 없으면 `관계.열`)로 넣는다.
  - 관계 찾기는 `search_path` 순서다. 앞 스키마를 아직 불러오지 않았으면 거기서 멈추고 `missing`에 넣는다. 루트가 오지 않았으면 `Parent::Root`를 넣는다. 실패한 자리는 없는 것으로 본다.
  - 거르기·정렬은 트리 이름을 빌려 하고, 글자(`String`)는 메뉴에 남은 행(최대 500)만 만든다. 설명 글자는 구현계획서 공통 제약의 표대로다.
- **공급자**(`completion.rs`)
  - `SqlCompletion`에 모델과 기다리는 요청(`Pending`: 글, 커서, 방법, 기다리는 자리, 시작 시각)을 둔다.
  - **`completions`**
    - 앞 요청이 기다리던 자리의 관심을 거둔다.
    - 이번에 없는 자리는 `CatalogModel::request`로 요청한다.
    - 지금 후보는 바로 돌려준다.
  - **`refill`**(모델이 바뀔 때)
    - 글이나 커서가 다르면 관심을 거두고 버린다.
    - 기다리던 자리가 하나라도 끝났으면 다음을 한다.
      1. 끝난 자리의 관심을 거둔다.
      2. 후보를 다시 만든다. 새로 없는 자리는 요청한다.
      3. 메뉴를 채운다(`present_completion_items`). 시작 자리와 `query`는 GPUI Kit 메뉴의 지금 값을 넘긴다.
    - 닫힌 메뉴는 1초(`LATE_OPEN_LIMIT`)가 지나면 열지 않고 기다리기를 버린다.
    - 포커스가 없거나 한글을 조합하는 중이면 보이지 않는다.
  - 트리 연결이 `Unavailable`·`Lost`면 `names`를 넘기지 않아 키워드만 나온다.
- **에디터와 화면**
  - `SqlEditor::set_catalog`(모델을 `observe_in`해서 `refill`), `SqlEditor::clear_catalog`
  - `MainView`는 연결 결과를 받은 뒤 `set_catalog`나 `clear_catalog`를, `disconnect`에서 `clear_catalog`를 부른다.
  - 테스트용 `SqlEditor::set_text`, `set_cursor`, `menu_labels`를 더했다(`#[cfg(test)]`).
- **문서**: 아키텍처 Driver trait 코드 블록에 `search_path`를 더하고, 아래 목록에 `search_path` 줄을 더했다.

## 2. 계획과 달라진 점

- **`tree_view_keeps_load_after_completion_withdraws`를 결정적으로 바꿨다.**
  - 구현계획서는 `catalog_delay` 300 ms를 두고 트리의 관계 행이 보일 때까지 기다리라고 했다. 그러면 5회 중 4회 실패했다(`catalog_cancels` 1).
  - 원인: 디버그 빌드에서 글자를 칠 때마다 프레임을 그려, 300 ms가 지나 관계가 먼저 오는 경우가 있다. 그때 공급자는 다음 자리(`users`의 열)를 요청하고, `x`를 칠 때 그것을 거둔다. 아무도 원하지 않는 열 조회라 취소한다. 이것은 맞는 동작이다.
  - 바꾼 것: `Duration::MAX`로 트리의 불러오기가 끝나지 않게 두고, 자동완성이 관심을 거둔 뒤 취소가 0이며 트리의 자리가 여전히 불러오는 중인지 본다. 자동완성의 거두기가 트리의 불러오기를 취소하면 이 테스트는 여전히 실패한다.
- **`late_names_refill_open_menu`의 지연을 300 → 500 ms, `member_menu_opens_when_names_arrive_in_time`을 100 → 250 ms로 늘렸다.** 친 직후의 첫 확인이 지연보다 늦어지는 느린 경우를 피한다. 이 둘과 위 테스트를 포함한 새 화면 테스트 9개를 8번 되풀이해 모두 통과했다.
- **테스트를 더했다**: `member_after_relation_name_gives_columns`, `statement_aliases_and_relations_are_candidates`, `unloaded_root_is_reported`. 구현계획서 규칙 가운데 테스트 이름이 없던 것이다.
- `member_after_relation_name_gives_columns`의 기대값을 처음에 `["email"]`로 잘못 적었다. 포함 일치라 `note`도 맞아 `["email", "note"]`로 고쳤다(코드가 아니라 테스트 잘못).

## 3. 테스트와 확인 결과

**실패 확인**
- 데이터 쪽: `request_search_path`, `search_path`, `LoadTarget::SearchPath`, `Loaded::SearchPath`, `Connection::search_path`가 없어 컴파일 에러(14건)로 실패했다.
- 후보: `names`를 쓰지 않아 `test result: FAILED. 9 passed; 14 failed`
- 화면: 공급자가 모델을 몰라 `test result: FAILED. 3 passed; 6 failed`(`settle` 시간 초과)

**통과**
- `cargo test -p dadb-app --bin dadb-app search_path`: `5 passed`(트리 3, 세션 1, fake 1)
- `cargo test -p dadb-driver-postgres --test catalog search_path`: `search_path_defaults_to_public ... ok`, `search_path_follows_set_and_skips_missing ... ok`
- `cargo test -p dadb-app --bin dadb-app completion_items`: `23 passed; 0 failed; 1 ignored`
- 새 화면 테스트 9개 8회 되풀이: 모두 `test result: ok. 9 passed; 0 failed`
- `cargo test --workspace`: 모두 통과(app `384 passed; 0 failed; 4 ignored`, core `110 passed`, PG `catalog` `11 passed`, 나머지 통합 테스트 `0 failed`)
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 통과
- 문서 확인 C1~C4: C2~C4 출력 없음. C1은 `templates/`의 자리표시 링크(`task_{이슈}.md`) 다섯 줄로, 원래부터 나오는 것이다.

**후보 만들기 시간**(release, `cargo test -p dadb-app --release -- --ignored ten_thousand_relations_suggest_time --nocapture`, 관계 1만 개, `t00001`의 열 20개, 20회)

```
SELECT * FROM t|: 중앙값 1.4056ms, 최대 1.6806ms
SELECT c| FROM t00001: 중앙값 33.9µs, 최대 89.6µs
```

관계 1만 개가 모두 맞는 경우도 한 프레임(16 ms)의 10분의 1이다. 백그라운드 실행기로 옮기지 않는다(수행계획서 5절 4번).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계 `check_ime.ps1`의 연결 모드에서 영문 `SELECT 1 AS `를 칠 때, 연결되어 있으면 이름 후보도 섞이지만 `SELECT`, `AS`는 다 친 단어라 메뉴가 닫힌다.
- 실제 앱에서 볼 것: 트리 연결이 바쁠 때 늦게 채워지는 메뉴, 1초 규칙, 별칭이 붙는 `FROM`·`JOIN`.
