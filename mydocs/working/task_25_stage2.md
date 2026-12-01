# Task #25 2단계 보고서: core 맥락 판정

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

- **core `complete.rs`**: 공개 타입 `CompletionSite { typed, place, relations }`, `Place { Nothing, Relation(RelationPlace), Member { path, relation }, General }`, `RelationPlace { WithAlias, Plain }`, `RelationRef { schema, name, alias }`. 함수 `completion_site`, `suggest_alias`.
- **core `complete/site.rs`**(맥락 판정)
  - **문장**: 커서 앞의 마지막 `;`와 커서 뒤의 첫 `;` 사이다. 문자열·주석 안의 `;`는 토크나이저가 이미 묶어 세지 않는다.
  - **`Nothing`**: 커서가 주석, 문자열, 달러 따옴표, 따옴표 식별자 안이거나, 친 단어가 숫자로 시작할 때다. 닫히지 않은 것은 끝(글 끝)도 안이고, 줄 주석은 줄 끝도 안이다.
  - **관계 자리**: 괄호 깊이마다 지금 절을 들고 토큰을 앞에서부터 한 번 본다.
    - `FROM`, `JOIN`, 그리고 `FROM` 목록의 쉼표 뒤는 `WithAlias`다.
    - `UPDATE`, `INTO`, `TABLE` 뒤는 `Plain`이다.
    - `ONLY`, `LATERAL`은 건너뛴다.
  - **`Member`**: `.` 앞의 이름을 두 개까지 모은다. 그 앞이 관계 자리면 `relation`에 종류를 둔다.
  - **문장의 관계**
    - 관계 자리마다 `[스키마 .] 이름 [AS] [별칭]`을 모은다.
    - 이름은 서버가 읽는 이름으로 바꾼다. 따옴표 없는 단어는 ASCII 소문자로, 따옴표 식별자는 따옴표를 벗기고 `""`를 `"`로 바꾼다.
    - 예약어와 `set`은 별칭이 아니다. 친 단어와 겹치는 토큰은 모으지 않는다.
    - `FROM`·`JOIN` 뒤에서 이름 바로 뒤가 `(`이면 함수라서 뺀다. `INTO t (열…)`은 관계로 둔다.
- **core `sql_check/lexer.rs`**: `Lexed { tokens, comments }`, `lex`. `tokenize`는 `lex(..).tokens`다. 주석 범위는 자동완성만 쓴다. `sql_check`의 판정은 그대로다(지금 테스트 모두 통과).
- **core `ident.rs`**: `is_quoted_keyword(word, dialect)`(crate 안). 별칭과 문장의 별칭을 가릴 때 예약어 목록을 쓴다.
- **app `completion_items.rs`**: `suggest`가 `completion_site`를 쓴다. 친 단어 범위도 core에서 받는다.
  - `Nothing`과 `Member`이면 후보가 없다. `Member`의 이름은 3단계에서 낸다.
  - 글자를 쳐서 띄웠는데 친 단어가 비면(`1.` 뒤) 후보가 없다.

## 2. 계획과 달라진 점

- **`FROM` 목록의 쉼표**: 구현계획서는 가장 가까운 절 키워드가 `FROM`일 때라고 했다. `FROM`, `JOIN`, `ON`, `USING` 가운데 하나일 때로 넓혔다. 구현계획서의 테스트 `… JOIN users AS u ON o.uid = u.id, items`에서 `items`를 모으려면 필요하다.
- **`ONLY`·`LATERAL`**: 구현계획서는 `ONLY` 뒤를 `Plain`이라고 했다. 둘 다 건너뛰고 그 앞 키워드로 정한다. `FROM ONLY t`에도 별칭이 붙어야 한다.
- **`이름.` 뒤에는 키워드를 내지 않는다.** 구현계획서 3단계의 "`names`가 없으면 `Nothing`이 아닌 모든 자리에서 키워드만"을 좁혔다. 연결하지 않은 채 `o.`을 치면 키워드 목록이 뜨는 것은 쓸모가 없다. 같은 까닭으로, 글자를 쳐서 띄웠는데 친 단어가 비면 띄우지 않는다.
- **함수를 관계에서 뺐다**(`functions_in_from_are_not_relations`를 더함). 구현계획서 규칙의 "관계 자리 바로 뒤가 `(`이면(서브쿼리, 함수)"는 `FROM (SELECT …)`만 다뤘고, `FROM f(…)`는 이름 뒤에 `(`가 온다.
- 테스트를 더했다.
  - `relation_places`: `DELETE FROM o|`, `SELECT f(a, b|`, `INSERT INTO t (a, b|`
  - `nothing_inside_strings_and_comments`: 닫힌 블록 주석과 닫힌 따옴표 식별자 뒤는 `General`이다.
  - app `dot_without_names_gives_no_keywords`

## 3. 테스트와 확인 결과

**실패 확인**: 새 이름이 없어 컴파일 에러로 실패했다.

```
error[E0432]: unresolved import `super::lex`
error[E0432]: unresolved imports `super::CompletionSite`, `super::Place`, `super::RelationPlace`, `super::RelationRef`, `super::completion_site`, `super::suggest_alias`
test completion_items::tests::no_items_inside_string ... FAILED
test completion_items::tests::dot_without_names_gives_no_keywords ... FAILED
```

함수 테스트는 구현 전에 이렇게 실패했다.

```
test complete::tests::functions_in_from_are_not_relations ... FAILED
  left: [RelationRef { schema: None, name: "generate_series", alias: None }, RelationRef { schema: None, name: "t", alias: None }]
```

**통과**
- `cargo test -p dadb-core complete`: `16 passed; 0 failed`
- `cargo test --workspace`: 모두 통과(app `355 passed; 0 failed; 3 ignored`, core `109 passed`, 함수 테스트를 더한 뒤 core 완성 테스트 `16 passed`, 통합 테스트 모두 `0 failed`)
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 통과

**알려진 근사**(수행계획서 5절 5번. 실행에는 영향이 없다)
- **CTE 이름**: `WITH x AS (…) SELECT * FROM x`의 `x`도 관계로 모은다. 3단계에서 트리에서 찾지 못하면 열이 없다.
- **서브쿼리 범위**: 안쪽 서브쿼리의 관계 열이 바깥 `SELECT`에도 나온다(범위 밖으로 정함).
- **관계 뒤의 예약어 아닌 단어**: `TRUNCATE TABLE a RESTART IDENTITY`의 `restart`를 별칭으로 읽는다. 별칭은 3단계에서 별칭 후보와 별칭 겹침 검사에만 쓴다.
- **새 테이블 이름**: `CREATE TABLE x (…)`의 `x`도 관계로 모은다.
- **`FROM a JOIN b ON f(x, y)`**: 괄호 안이라 쉼표를 `FROM` 목록으로 보지 않는다(맞다). 괄호 없이 `ON` 조건 안에 쉼표가 오는 SQL은 없다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계의 `suggest`는 `Place::Member`와 `Place::Relation`에서 이름을 낸다. 연결되어 이름이 있으면 이 두 자리에서는 키워드를 내지 않는다(구현계획서대로).
- `RelationRef`의 이름은 서버가 읽는 이름이라 트리 노드 이름과 그대로 비교한다.
