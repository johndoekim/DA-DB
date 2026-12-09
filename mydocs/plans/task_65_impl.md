# Task #65 구현계획서: 자동완성 다듬기

| 항목 | 값 |
|---|---|
| 이슈 | #65 |
| 브랜치 | `task/65-completion-polish` |
| 마일스톤 | P2 |
| 수행계획서 | [task_65.md](task_65.md) |
| 작성일 | 2026-12-09 |
| 승인 | 2026-12-08 작업지시자의 이어서 진행 지시("여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G2에서 멈추지 않고 진행 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외: 이번 작업은 이어서 진행 지시에 따라 멈추지 않는다).

**목표:** 자동완성의 맥락 오판과 큰 스크립트 비용을 고치고, `*` 펼치기, 키워드 대소문자 따르기, 서브쿼리·CTE 범위를 넣는다.

## 공통 제약

- 맥락 판정과 범위는 core `complete`의 순수 함수다. DB 없이 표 테스트로 고정한다(CLAUDE.md 8절).
- 기존 테스트(`core/src/complete/tests.rs`, `app/src/completion_items.rs`, `main_view` 자동완성 화면 테스트)는 모두 지킨다. 바꿔야 하면 단계 보고서에 까닭을 적는다.
- 메뉴 띄우기 규칙(영문 글자·숫자·`_`·`.`로만 저절로 띄움, 한글로는 띄우지 않음)은 바꾸지 않는다.
- 키워드 기본 대소문자는 대문자다.
- 새 의존성 없음.

## 검토 시 주의할 점

- `FROM (SELECT …) 별칭`, `JOIN (a JOIN b ON …)`, `FROM a, LATERAL (SELECT …) x`가 함수 괄호 규칙에 걸리지 않는지(1단계).
- 상관 서브쿼리(`WHERE EXISTS (SELECT 1 FROM o WHERE o.uid = u.id)`) 안에서 바깥 관계 `u`가 보이는지(2단계).
- `INSERT INTO t (열…) SELECT …`, `UPDATE t SET … FROM u`, `DELETE FROM t USING u`의 관계가 그대로 보이는지(2단계).
- `UNION`의 둘째 `SELECT` 안에 커서가 있을 때 그 블록의 관계를 보는지(2단계).
- 검사점 캐시가 방언 변경, 탭 바꾸기, 글 전체 바꾸기(파일 열기)에서 틀린 결과를 내지 않는지(4단계).
- 한글 조합 중 메뉴, Enter(5단계 `check_ime.ps1`).

---

## 1단계: core 맥락 판정

**파일**
- 수정: `crates/core/src/complete/site.rs`, `crates/core/src/complete.rs`(`suggest_alias`), `crates/core/src/sql_check/lexer.rs`(+ `mysql.rs`, `sqlite.rs`)
- 테스트: `crates/core/src/complete/tests.rs`

- [ ] **1. 실패하는 테스트**
  - 25-2: `SELECT DISTINCT ON (u.id) u.name, u.| FROM users u` → `Member { path: ["u"], relation: None }`. 쉼표 뒤가 관계 자리가 아니다.
  - 25-3: `SELECT extract(year FROM |`, `SELECT trim(both 'x' FROM |`, `SELECT substring(s FROM |`, `SELECT * FROM t WHERE a IS DISTINCT FROM |`, `… IS NOT DISTINCT FROM |` → `General`. `SELECT * FROM t FOR UPDATE |`, `… FOR NO KEY UPDATE |`, `INSERT … ON CONFLICT (id) DO UPDATE |`, MySQL `… ON UPDATE |` → `General`. 그대로인 것: `SELECT * FROM (SELECT * FROM |`, `DELETE FROM |`, `UPDATE |`, `SELECT a FROM t, |`.
  - 25-9: `/* a /* b */|`(PostgreSQL) → `Nothing`. MySQL·SQLite는 중첩이 없어 `/* a /* b */|`는 닫힌 주석 밖이다.
  - 25-10: `SELECT 1 AS x|`, `SELECT a AS |` → `Place::ColumnAlias`(새 종류, 저절로 띄우지 않음). `SELECT CAST(a AS |` → `General`. `WITH c AS |`는 `General`.
  - 25-6: `suggest_alias("2024_sales", …)` → `s`, `suggest_alias("2024", …)` → `t`, `suggest_alias("_tmp", …)` → `t`(빈 낱말 건너뜀, 지금과 같은지 확인).
  - 낱말 나누기: `Lexed::open_comment`가 닫히지 않은 블록 주석이면 참이다(세 방언).
- [ ] **2. 구현**
  - `Lexed`에 `open_comment: bool`(마지막 주석이 닫히지 않은 블록 주석). `inside_comment`는 글자 대신 이 값을 본다.
  - `relation_slots`: 괄호마다 그 괄호가 함수 호출인지(앞 토큰이 단어이고 `SELECT`·관계 자리 키워드가 아님) 기억한다. 함수 괄호 안의 `FROM`은 같은 깊이에 `SELECT`·`DELETE`가 나왔을 때만 관계 자리다. `DISTINCT` 뒤의 `FROM`은 관계 자리가 아니다. `UPDATE` 앞이 `FOR`·`KEY`·`DO`·`ON`이면 관계 자리가 아니다. `DISTINCT` 뒤의 `ON`은 절을 바꾸지 않는다.
  - `Place::ColumnAlias`: 친 단어 바로 앞이 `AS`이고 그 깊이의 절이 `select`·`returning`이며 그 괄호가 함수 괄호가 아닐 때. app은 `RelationAlias`와 같게 다룬다(1단계에서 app의 `match`에 더한다).
  - `suggest_alias`: 첫 글자가 영문자나 `_`가 아닌 낱말은 건너뛴다.
- [ ] **3. 전체 확인**, **4. 보고서** `task_65_stage1.md`, **5. 커밋** `Task #65: 1단계 - core 맥락 판정 고치기`

## 2단계: core 범위(서브쿼리·CTE)

**파일**
- 수정: `crates/core/src/complete.rs`(`RelationRef`), `crates/core/src/complete/site.rs`
- 생성: `crates/core/src/complete/scope.rs`(쿼리 블록과 열 이름)
- 테스트: `crates/core/src/complete/tests.rs`(또는 `scope_tests.rs`)

- [ ] **1. 실패하는 테스트**
  - 안쪽 관계는 바깥에 보이지 않는다: `SELECT | FROM a WHERE id IN (SELECT a_id FROM b)` → 관계 `[a]`.
  - 바깥 관계는 안에서 보인다: `SELECT * FROM a WHERE EXISTS (SELECT 1 FROM b WHERE b.x = |)` → `[b, a]`(가까운 블록 먼저).
  - CTE: `WITH c AS (SELECT id, name AS n, count(*) FROM t GROUP BY 1) SELECT | FROM c` → 관계 `c`, 출처 `Cte`, 열 `["id", "n"]`. `WITH c(a, b) AS (…)` → 열 `["a", "b"]`.
  - 파생 테이블: `SELECT x.| FROM (SELECT u.id, u.name FROM users u) x` → `x`의 열 `["id", "name"]`.
  - `*`: `WITH c AS (SELECT * FROM t) …` → `c`의 열 출처는 "`t`의 모든 열"(`stars: [RelationRef t]`).
  - `UNION`: `SELECT a FROM t UNION SELECT | FROM u` → 관계 `[u]`.
  - CTE 안에 커서: `WITH c AS (SELECT | FROM t) SELECT * FROM c` → `[t]`.
  - 기존 테스트(관계 순서, 별칭)는 그대로다.
- [ ] **2. 구현**
  - `RelationRef`에 `source: RelationSource`를 더한다: `Catalog`(트리에서 찾는다), `Derived { columns: Vec<Box<str>>, stars: Vec<RelationRef>, cte: bool }`.
  - `scope.rs`: 문장 토큰을 괄호로 블록 트리로 나눈다(`SELECT`·`WITH`로 시작하는 괄호만 쿼리 블록). 커서 블록과 그 조상 블록의 관계 자리만 모은다. `WITH` 이름과 `FROM (…) 별칭`은 그 블록의 `SELECT` 목록에서 열 이름을 뽑는다.
  - `completion_site`의 `relations`는 가까운 블록부터, 블록 안에서는 나온 순서다.
- [ ] **3. 전체 확인**, **4. 보고서** `task_65_stage2.md`, **5. 커밋** `Task #65: 2단계 - core 서브쿼리·CTE 범위`

## 3단계: app 후보

**파일**
- 수정: `crates/app/src/completion_items.rs`, `crates/app/src/completion.rs`, `crates/app/src/sql_editor.rs`(필요하면), `crates/core/src/complete.rs`(`keyword_case`, `star_site`)
- 테스트: `completion_items.rs` 테스트, `crates/app/src/main_view.rs` 자동완성 화면 테스트

- [ ] **1. 실패하는 테스트**
  - 25-5: `SELECT em|ail`에서 Ctrl+Space로 넣은 글에 공백이 없다. `u|.id`, `coun|(*)`도.
  - 25-7: `SELECT | FROM t WHERE id IN (SELECT id FROM t)`… 커서가 안쪽일 때 `t`의 열이 한 번씩.
  - 25-8: 기다리던 자리가 실패로 끝나면 `refill`이 메뉴를 다시 채우지 않는다(선택이 그대로).
  - 25-11: 다시 연결하는 동안 옛 트리의 응답이 와도 메뉴가 바뀌지 않는다.
  - 25-12: `SELECT *| FROM users u`에서 Ctrl+Space → 후보 하나 "열 3개로 펼치기", 넣으면 `id, name, email`. 관계가 둘이면 `u.id, …, o.id`. `SELECT u.*|` → `u.id, u.name, u.email`. 열을 아직 불러오지 않았으면 기다렸다 채운다.
  - 25-13: `sel` → `select `, `SEL` → `SELECT `, `Sel` → `SELECT `. 빈 글자에서 Ctrl+Space: 앞 키워드가 `from`이면 소문자.
  - 범위: CTE 열이 `General`과 `c.` 뒤에 나온다(설명 "CTE"). CTE 안의 `*`는 트리 관계의 열로 낸다.
- [ ] **2. 구현**
  - `needs_space_after`: 다음 글자가 단어 글자(`_`, `$`, 영숫자, 비ASCII), `.`, `(`이면 붙이지 않는다.
  - `statement_names`: 같은 트리 노드를 별칭 없이 두 번 가리키면 한 번만 쓴다.
  - `SqlCompletion::refill`: 끝난 자리가 모두 `LoadState::Failed`면 다시 채우지 않는다.
  - core `keyword_case(typed, sql_before, dialect) -> KeywordCase`(순수). app이 키워드를 넣을 때 따른다.
  - core `star_site(sql, cursor, dialect) -> Option<StarSite { span, qualifier }>`. app이 Ctrl+Space(`Trigger::Invoked`)에서만 후보를 만든다.
  - `RelationSource::Derived`의 열을 후보로 낸다. `stars`는 트리에서 찾는다.
- [ ] **3. 전체 확인**, **4. 보고서** `task_65_stage3.md`, **5. 커밋** `Task #65: 3단계 - 후보 다듬기, * 펼치기, 키워드 대소문자, 범위 반영`

## 4단계: 큰 스크립트의 키 입력 비용

**파일**
- 수정: `crates/app/src/completion.rs`, `crates/app/src/completion_items.rs`
- 생성: core `crates/core/src/complete/statement_index.rs`(검사점)
- 테스트: core 검사점 테스트(무작위 편집이 전체 나누기와 같은지), app 측정 테스트(`#[ignore]`, release)

- [ ] **1. 측정(고치기 전)**: `INSERT INTO t VALUES (…);` 줄로 만든 1 MB·10 MB 글의 맨 끝 문장에서 `suggest`를 키마다 부르는 시간(중앙값, 최댓값). `cargo test -p dadb-app --release -- --ignored big_script_suggest_time --nocapture`.
- [ ] **2. 실패하는 테스트**: `StatementIndex::statement_at(text, cursor)`가 같은 글에서 전체를 나눈 결과의 문장 범위와 같다. 글을 무작위로 고치며(넣기·지우기, 문자열·주석·달러 따옴표 안팎) 비교한다.
- [ ] **3. 구현**
  - core `StatementIndex { dialect, text_len, checkpoints: Vec<usize> }`: `update(prefix_len)`(같은 앞부분 뒤의 검사점 버림), `statement_at(chunk_fn, cursor) -> Range<usize>`. 검사점은 64 KiB마다 하나, `;` 바로 뒤에만 둔다.
  - app `SqlCompletion`: 에디터의 지난 글(`Rope`)과 검사점을 들고, 같은 앞부분 길이를 구해 검사점을 고친 뒤 커서 문장만 `String`으로 꺼내 `suggest`에 넘긴다. 방언이나 연결이 바뀌면 버린다.
- [ ] **4. 측정(고친 뒤)**와 관계 1만 개 측정(`ten_thousand_relations_suggest_time`)
- [ ] **5. 전체 확인**, **6. 보고서** `task_65_stage4.md`, **7. 커밋** `Task #65: 4단계 - 큰 스크립트에서 커서 문장만 나누기`

## 5단계: 확인과 문서

- [ ] 25-18: 앱·GPUI Kit의 `shift-space` 바인딩과 메뉴의 공백 처리를 코드로 확인한다. 결과와 실제 확인 방법을 보고서에 적는다(IME 설정은 바꾸지 않는다).
- [ ] 25-19: 자식 세션에서 임시 PostgreSQL(무작위 비밀번호, 끝나면 지움)에 관계 수천 개 스키마를 만들고, 트리에서 그 스키마를 펼치는 중에 에디터에서 다른 스키마의 `스키마.`을 쳐서 메뉴가 채워지는지 화면으로 본다.
- [ ] `check_ime.ps1`(에디터 C1~C9), 화면(두 테마, `*` 펼치기, CTE 열)
- [ ] 바이너리 크기(main과 비교)
- [ ] 문서: `mydocs/tech/architecture.md` "자동완성" 절(맥락 규칙, 범위, 키워드 대소문자, `*` 펼치기, 검사점, 성능)
- [ ] 보고서 `task_65_stage5.md`, 커밋 `Task #65: 5단계 - 확인과 문서`

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**(새 서브에이전트)와 반영
- [ ] **2. 최종 보고서**: `mydocs/report/task_65_report.md`
- [ ] **3. 커밋**: `Task #65: 최종 보고서`
- [ ] **4. push와 PR 생성**: PR 템플릿을 따르고 `closes #65`로 끝낸다.
- [ ] **5. CI 통과 뒤 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
