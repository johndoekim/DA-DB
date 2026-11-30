# Task #24 1단계 보고서: core 식별자 따옴표와 문장 뒤에 넣기

| 항목 | 값 |
|---|---|
| 이슈 | #24 |
| 브랜치 | `task/24-schema-tree` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_24.md](../plans/task_24.md) |
| 구현계획서 | [task_24_impl.md](../plans/task_24_impl.md) |
| 작성일 | 2026-11-30 |
| 승인 | G3 생략: 작업지시자 지시 "응 쭉 진행해줘"(2026-11-30, 작업 절차 1절 예외)에 따라 멈추지 않고 진행 |

## 1. 한 일

core만 바꿨다. 화면, 드라이버, trait은 그대로다.

- **메타데이터 타입**(새 파일 `catalog.rs`): `SchemaInfo`, `RelationInfo`, `RelationKind { Table, PartitionedTable, View, MaterializedView, ForeignTable }`, `ColumnMeta`, `Nullability { NotNull, Nullable }`, `ColumnKey { Primary, Plain }`. 이름은 `Box<str>`로 든다. 쓰는 곳은 2단계부터다.
- **식별자**(새 파일 `ident.rs`)
  - `quote_identifier(name, dialect) -> Cow<str>`: 서버 `quote_ident()`와 같은 규칙이다. 소문자나 `_`로 시작하고 소문자·숫자·`_`만 있으며 키워드 목록에 없으면 그대로(`Cow::Borrowed`), 아니면 `"…"`로 감싸고 안의 `"`는 `""`로 쓴다.
  - `qualified_name(schema, relation, dialect)` → `스키마.이름`
  - `preview_select(schema, relation, dialect)` → `SELECT * FROM 스키마.이름 LIMIT 200;`, `PREVIEW_ROWS = 200`
- **키워드 목록**(새 파일 `ident/keywords.rs`): PostgreSQL 13~18의 `pg_get_keywords()`에서 `catcode <> 'U'`인 단어의 합집합. 164개이고 바이트 순서로 정렬했다. `cargo fmt`가 한 줄에 하나씩 펼쳤다.
- **문장 뒤에 넣기**(`sql_check/mod.rs`): `StatementInsertion { at, text }`, `insert_after_statement(sql, cursor, statement, dialect)`.
  - 커서가 고르는 문장 영역을 찾는 부분을 `statement_areas`, `area_at`으로 나눠 `statements_to_run`과 함께 쓴다. `statements_to_run`의 동작은 그대로다(지금 테스트가 그대로 통과한다).
  - `;`로 끝나는 문장은 `;` 뒤에 `"\n" + statement`, 아니면 `";\n" + statement`다. 문장이 없으면 커서 자리에 넣고, 커서 앞 글자가 줄바꿈이 아니면 줄바꿈을 붙인다.
  - 커서가 글자 경계가 아니거나 글 밖이면 글 끝을 커서로 본다.
- **이름 표시**(`value.rs`): `display_label(text, max_chars)`. 셀 글자(`display_str`)를 그대로 부른다.

**키워드 모으기**

| 버전 | 서버 | `pg_get_keywords()` 행 수 |
|---|---|---|
| 13 | 13.23 | 450 |
| 14 | 14.25 | 457 |
| 15 | 15.20 | 460 |
| 16 | 16.16 | 471 |
| 17 | 17.12 | 491 |
| 18 | 18.7 | 494 |

- 버전마다 `postgres:{버전}-alpine` 컨테이너를 띄워 `select word || ' ' || catcode::text from pg_get_keywords()`로 받았다. 15부터는 `catcode`를 `text`로 바꾸지 않으면 `||` 연산자가 모호하다는 에러가 난다.
- `catcode <> 'U'`인 단어는 13~18 합집합이 164개이고, 18만의 목록과 같다. **18보다 늘어난 단어는 0개다.** 버전이 오를수록 단어가 더해지기만 했고, 옛 버전에서만 예약어였던 단어는 없었다.

## 2. 계획과 달라진 점

없음.

## 3. 테스트와 확인 결과

**RED**: 테스트를 먼저 쓰고 돌렸다. 새 이름이 없어 컴파일 에러로 실패했다.

```
error[E0432]: unresolved import `super::keywords`
error[E0432]: unresolved imports `super::preview_select`, `super::qualified_name`, `super::quote_identifier`
error[E0432]: unresolved import `super::insert_after_statement`
error[E0425]: cannot find function `display_label` in module `super`
error[E0425]: cannot find function `display_label` in module `super`
error: could not compile `dadb-core` (lib test) due to 5 previous errors
```

**GREEN**: `cargo test -p dadb-core`

```
test ident::tests::keywords_are_quoted_except_unreserved ... ok
test ident::tests::keyword_list_is_sorted_lowercase ... ok
test ident::tests::names_needing_quotes_are_quoted ... ok
test ident::tests::plain_lowercase_names_stay_bare ... ok
test ident::tests::qualified_and_preview ... ok
test sql_check::tests::insertion_goes_after_terminated_statement ... ok
test sql_check::tests::insertion_adds_semicolon_to_open_statement ... ok
test sql_check::tests::insertion_skips_to_end_of_multiline_statement ... ok
test sql_check::tests::insertion_keeps_dollar_quoted_body ... ok
test sql_check::tests::insertion_into_empty_editor ... ok
test sql_check::tests::insertion_after_comment_starts_new_line ... ok
test sql_check::tests::inserted_statement_is_the_one_to_run ... ok
test value::tests::display_label_follows_cell_rules ... ok
test result: ok. 93 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 0.02s
```

**전체 확인**
- `cargo fmt --all`: 바뀐 곳 반영
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과. 처음에는 두 가지가 걸렸다. 문서 주석의 `PostgreSQL이`(`doc_markdown`)는 `(PostgreSQL)`로 고쳤고, 갈래 하나인 `match`(`single_match_else`)는 `if let`으로 고쳤다.
- `cargo test --workspace`(Docker): 모두 통과

```
test result: ok. 93 passed; 0 failed; 2 ignored   (dadb-core)
test result: ok. 265 passed; 0 failed; 1 ignored  (dadb-app)
test result: ok. 52 passed; 0 failed; 0 ignored   (dadb-config)
test result: ok. 33 passed; 0 failed; 0 ignored   (dadb-driver-postgres 단위)
그 밖의 PostgreSQL 통합 테스트 파일 8개: 모두 ok
```

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 2단계의 `quote_identifier_agrees_with_server`는 서버가 감싸지 않는데 우리가 감싸는 키워드가 18에서 0개일 것으로 본다. 목록이 18과 같기 때문이다.
- `display_label`은 4단계에서 트리 이름에, `qualified_name`·`quote_identifier`·`preview_select`·`insert_after_statement`는 5단계에서 쓴다.
