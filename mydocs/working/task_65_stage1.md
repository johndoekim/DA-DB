# Task #65 1단계 보고서: core 맥락 판정 고치기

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

- **관계 자리 판정**(`core/src/complete/site.rs` `relation_slots`): 괄호 깊이마다 절과 함께 "이 깊이에 쿼리가 나왔는지"를 든다. 쿼리는 `SELECT`, `DELETE`, 문장 `UPDATE`다. 맨 바깥 깊이는 늘 쿼리로 본다.
  - 25-3 `FROM`은 같은 깊이에 쿼리가 있을 때만 관계 자리다. 그래서 함수 괄호 안(`extract(year FROM`, `trim(both 'x' FROM`, `substring(s FROM`, `overlay(… FROM`)은 관계 자리가 아니다. 서브쿼리 괄호(`(SELECT … FROM`, `ARRAY(SELECT … FROM`, `WITH c AS (DELETE FROM`)는 그대로다.
  - 25-3 `IS [NOT] DISTINCT FROM`의 `FROM`은 관계 자리가 아니다.
  - 25-3 `FOR UPDATE`, `FOR NO KEY UPDATE`, `DO UPDATE`, `ON UPDATE`의 `UPDATE`는 관계 자리가 아니다.
  - 25-2 관계 자리가 아닌 `FROM`·`UPDATE`와 `DISTINCT ON`의 `ON`은 절을 바꾸지 않는다. 그래서 `SELECT DISTINCT ON (u.id) u.name, u.`의 쉼표를 `FROM` 목록으로 읽지 않고 `u.` 뒤에 열이 나온다. `extract(year FROM ts), `의 쉼표도 같다.
- **열 별칭 자리**(25-10): 새 맥락 `Place::ColumnAlias`. `SELECT`·`RETURNING` 절의 `AS` 바로 뒤다. 그 깊이의 절로 가리므로 `CAST(a AS`(괄호 안이라 절이 없음), `WITH c AS`, `CREATE TABLE t AS`는 아니다. app은 `RelationAlias`처럼 글자를 칠 때 저절로 띄우지 않고 Ctrl+Space로만 띄운다(`completion_items.rs`).
- **닫히지 않은 중첩 주석**(25-9): 낱말 나누기 결과(`Lexed`)에 `open_comment`를 더했다. 마지막 주석이 닫히지 않은 블록 주석인지다.
  - PostgreSQL 낱말 나누기는 중첩 깊이가 0이 되었는지로 정한다.
  - MySQL·SQLite는 중첩이 없어 `*/`로 끝나는지로 정한다(지금과 같다).
  - 맥락 판정의 `inside_comment`가 글자 대신 이 값을 본다. 그래서 `/* a /* b */` 끝은 PostgreSQL에서 주석 안이다.
- **별칭**(25-6, `complete.rs` `suggest_alias`): 글자(한글 포함)로 시작하지 않는 낱말은 건너뛴다. `2024_sales` → `s`, `2024` → `t`, `sales_2024` → `s`(전에는 `s2`).

## 2. 계획과 달라진 점

- 25-3의 판정을 계획의 "함수 괄호인지 기억" 대신 "같은 깊이에 쿼리가 나왔는지"로 했다.
  - 함수 이름 목록이나 괄호 앞 낱말을 보지 않아 더 단순하다.
  - `JOIN (a JOIN b)`처럼 쿼리가 없는 괄호는 `JOIN`이 늘 관계 자리라 영향이 없다.
- 25-6은 계획의 "영문자나 `_`" 대신 "글자(`char::is_alphabetic`)"로 했다. 지금 별칭 규칙이 한글 낱말을 쓰기(`한글_표` → `한표`) 때문이다. `_`로 시작하는 낱말은 지금도 빈 낱말이라 건너뛴다.

## 3. 테스트와 확인 결과

- 새 테스트(`core/src/complete/tests.rs`)
  - `from_and_update_outside_relation_clauses`: 11개 꼴과 쉼표
  - `subquery_and_join_parens_keep_relation_places`: 13개 꼴과 관계 모으기
  - `distinct_on_stays_in_select_list`
  - `unclosed_nested_comment_is_inside`: 세 방언
  - `column_alias_slots`: 6개 꼴과 아닌 꼴 5개
  - `alias_starts_with_a_letter`
- `core/src/sql_check/lexer.rs` `open_block_comment_is_reported`: 세 방언
- app `completion_items.rs` `column_alias_slot_opens_only_on_request`: 열 별칭 자리는 저절로 띄우지 않고 Ctrl+Space로는 띄운다. `CAST(1 AS inte`는 그대로 띄운다.
- 기존 자동완성 테스트는 고치지 않고 모두 통과했다.
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test -p dadb-core --lib`: 통과 200, 제외 2
- `cargo test -j 4 --workspace --no-fail-fast`(Docker 켬): 통과 1,397, 실패 0, 제외 18
  - MySQL `read_only` 묶음 8개 가운데 4개가 PC 부하로 컨테이너 시작 시간 초과가 났다. `--test-threads=2`로 다시 돌려 8개 모두 통과했다(위 수에 넣었다).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계(범위)는 같은 괄호 깊이 상태(`Frame`)를 쿼리 블록 나누기에 쓸 수 있다.
- `Place`에 `ColumnAlias`가 늘었다. `Place`를 `match`하는 곳은 app `completion_items.rs` 세 곳이다.
