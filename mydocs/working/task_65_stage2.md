# Task #65 2단계 보고서: core 서브쿼리·CTE 범위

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

- **새 모듈 `core/src/complete/scope.rs`**: 쿼리 블록과 커서에서 보이는 관계를 정한다(25-14). 관계 모으기(`collect_relations`)를 `site.rs`에서 옮겼다.
  - **쿼리 블록**
    - `SELECT`·`WITH`·`VALUES`·`INSERT`·`UPDATE`·`DELETE`로 시작하는 괄호가 블록이다.
    - 함수 인자, 조인 묶음(`FROM (a JOIN b)`), 열 목록 괄호는 감싼 블록에 든다.
    - `UNION`·`INTERSECT`·`EXCEPT`는 같은 깊이에서 새 블록(형제)을 연다.
  - **보이는 블록**: 커서 블록과, 그 블록이 바깥을 보면 바깥 블록이다. 가까운 블록부터, 블록 안에서는 나온 순서다.
    - 식 안의 서브쿼리(`IN (…)`, `EXISTS (…)`, `ARRAY(…)`)와 `LATERAL (…)`은 바깥을 본다(상관 서브쿼리).
    - CTE 본문(`AS (`, `AS MATERIALIZED (`)과 파생 테이블(관계 자리 바로 뒤의 괄호)은 보지 않는다. 서버와 같다.
  - **조인 묶음**: `FROM (a JOIN b ON …) JOIN c`의 `a`를 이제 관계로 모은다. 전에는 괄호 뒤라 빠졌다.
  - **CTE**: `WITH [RECURSIVE] 이름 [(열…)] AS [[NOT] MATERIALIZED] (…) [, …]`를 정의 순서대로 모은다. 스키마 없이 쓴 같은 이름의 관계는 CTE다. 같은 이름의 테이블은 가린다.
  - **파생 테이블**: `FROM (쿼리) [AS] 별칭 [(열…)]`. 이름은 별칭이다. 별칭이 없으면 모으지 않는다. 커서가 그 괄호 안이면 아직 만드는 중이라 모으지 않는다(`LATERAL (SELECT |`).
  - **열 이름**(첫 `SELECT` 목록)
    - 열 목록이 있으면 그것이다.
    - 아니면 항목마다 `AS 별칭`, 별칭(식 뒤의 이름), 열 참조의 마지막 이름이다.
    - 연산자 뒤의 이름(`a + b`)과 별칭 없는 식(`count(*)`)은 이름을 모르므로 넣지 않는다.
    - `*`, `t.*`는 그 블록의 관계를 `stars`로 넘긴다. 그 관계가 파생 테이블·CTE면 그 열을 펼쳐 넣는다.
- **타입**(`core/src/complete.rs`, 내보냄)
  - `RelationRef::source: RelationSource`: `Catalog`(트리에서 찾음)나 `Derived(DerivedColumns)`
  - `DerivedColumns { cte, columns, stars }`
- `CompletionSite::relations`의 뜻이 "문장의 모든 관계"에서 "커서에서 보이는 관계"로 바뀌었다(문서 주석).

## 2. 계획과 달라진 점

- 계획의 검토 항목 `DELETE FROM t USING u`의 `u`는 지금도 관계로 모으지 않는다(`USING`은 관계 자리가 아니다). 이번 범위 판정과 상관없는 기존 동작이라 그대로 뒀다.
- 조인 묶음 괄호 안의 첫 관계를 모으게 됐다(계획에 없음). 같은 블록으로 보면서 함께 고쳤다.

## 3. 테스트와 확인 결과

- 새 테스트(`core/src/complete/tests.rs`): 11개
  - `subquery_relations_are_scoped`: 안쪽은 바깥에서 안 보임, 바깥은 안에서 보임(3단), 조인 묶음
  - `union_branches_are_separate_blocks`
  - `cte_columns_come_from_select_list`: 목록, 열 목록, `RECURSIVE`, `MATERIALIZED`와 별칭
  - `cte_star_points_to_inner_relations`: `*`, `u.*`
  - `derived_tables_have_select_list_columns`: `VALUES` 열 목록 포함
  - `cte_and_derived_bodies_do_not_see_outer_relations`: `LATERAL`은 봄
  - `write_statements_keep_their_relations`: `INSERT … SELECT`, `UPDATE … FROM`, `DELETE … WHERE IN (…)`
  - `cte_shadows_table_of_same_name`
  - `mysql_cte_and_derived_tables`
  - 바꾼 기존 테스트 둘: `relations_are_collected_at_any_depth`는 `relations_follow_query_blocks`로 바꿨다. 이제 바깥에서는 안쪽 관계가 안 보이고, 안에서는 바깥 관계도 보인다. `subqueries_and_keywords_are_not_relations`에서는 `(SELECT 1) s`가 열 이름을 모르는 파생 테이블로 나온다.
- `cargo test -p dadb-core --lib complete`: 42개 통과
- app 자동완성 테스트(`cargo test -p dadb-app -- completion`): 28개 통과(고치지 않음)
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test -j 2 --workspace --no-fail-fast`(Docker 켬): 통과 1,406, 실패 0, 제외 18
  - PC 메모리가 모자라(커밋 81/88 GB, 다른 프로젝트의 개발 서버) 첫 실행은 빌드 중 os error 1455로 멈췄다. `-j 2`로 다시 돌렸다.
  - MySQL 묶음 24개가 컨테이너 시작 시간 초과(`StartupTimeout`)로 실패했다. MySQL 패키지를 `--test-threads=1`로 다시 돌려 83개가 통과하고 3개가 또 시간 초과였다. 그 셋(`cancel`의 둘, `transaction`의 하나)을 따로 돌려 통과했다. 이 단계는 MySQL 드라이버를 바꾸지 않았다(위 수에 넣었다).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- app은 아직 `RelationSource`를 보지 않는다. CTE·파생 테이블 이름을 트리에서 찾으려다 못 찾아 열을 내지 않는다. 같은 이름의 테이블이 있으면 그 열을 낸다. 3단계에서 `Derived`는 트리에서 찾지 않고 그 열과 `stars`의 트리 열을 내게 한다.
- `stars`의 관계는 트리에서 열을 읽어야 한다(아직 불러오지 않았으면 `missing`).
