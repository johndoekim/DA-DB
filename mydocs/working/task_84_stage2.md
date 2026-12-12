# Task #84 2단계 보고서: 함수·타입 후보

| 항목 | 값 |
|---|---|
| 이슈 | #84 |
| 브랜치 | `task/84-completion-extras` |
| 마일스톤 | P2 |
| 수행계획서 | [task_84.md](../plans/task_84.md) |
| 구현계획서 | [task_84_impl.md](../plans/task_84_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/app/src/completion_items.rs`
  - 후보 종류 셋을 더했다. `Kind::Function(FunctionKind)`(내장 함수), `Kind::Type`(내장 타입), `Kind::UserFunction { arguments, overloads }`(트리 함수 폴더의 함수). 내장 함수·타입은 키워드와 같은 묶음(`CandidateGroup::Keyword`)이라 이름 뒤에 줄 선다. 사용자 함수는 이름 묶음이다.
  - 후보 모으기를 `candidates_at`으로 뺐다.
    - 타입 자리(`Place::Type`): 내장 타입만.
    - 식 자리(`Place::General`): 지금 것(문장 관계의 열·별칭·관계 이름, 키워드)에 `search_path` 스키마의 사용자 함수와 내장 함수를 더한다. 내장 함수는 키워드 뒤에 넣어, 이름이 같으면(`LEFT`, `REPLACE`) 키워드가 앞이다.
    - `스키마.` 뒤(문장 관계가 아닐 때): 그 스키마의 관계에 그 스키마의 사용자 함수를 더한다.
    - 관계 자리, 별칭 자리, `별칭.` 뒤는 그대로다(함수를 내지 않는다).
  - 사용자 함수(`push_functions`): 스키마 자식에서 함수 폴더(`NodeKind::Group(ObjectGroup::Functions)`)를 찾아 그 객체 중 프로시저가 아닌 것을 낸다. 같은 이름은 한 후보로 모으고 정의 수를 센다(`search_path` 스키마가 달라도 모은다. 서버가 함수는 모든 스키마에서 인자로 골라 부르기 때문이다). 스키마나 폴더를 아직 불러오지 않았으면 `missing`으로 원한다(관계를 원할 때와 같은 길).
  - 넣는 글자와 설명(`describe`)
    - 내장 함수: 키워드 대소문자를 따른 이름 + `(`. 설명은 `함수`·`집계 함수`·`창 함수`.
    - 사용자 함수: `quote_identifier` 이름 + `(`. 설명은 인자 표기 `(integer)`이고, 겹쳐 정의했으면 `(integer) 외 1개`.
    - 내장 타입: 키워드 대소문자를 따른 이름 + 공백 규칙(`needs_space_after`). 설명은 `타입`.
    - 여는 괄호는 커서 바로 뒤가 `(`이거나 단어 중간이면 붙이지 않는다(`needs_paren_after`).
- `crates/core/src/complete/builtins.rs`: MySQL 목록에서 `MD5`·`SHA1`을 뺐다. MySQL 9.7 서버에 없다(통합 테스트가 잡았다). 함수는 PostgreSQL 198개, MySQL·MariaDB 162개, SQLite 75개다.
- 드라이버 통합 테스트
  - `crates/drivers/postgres/tests/catalog.rs` `builtin_functions_and_types_exist`: 함수마다 `pg_proc`(`pg_catalog`)에 그 이름과 종류(`prokind`)가 있는지. 없으면 문법 함수 표(`COALESCE`, `EXTRACT`, `GREATEST`, `LEAST`, `NULLIF`, `TRIM`)의 예로 불러 본다. 타입마다 임시 테이블 열로 만든다.
  - `crates/drivers/mysql/tests/keywords.rs` `builtins`(네 서버의 키워드 확인 뒤): 없는 이름 `dadb_no_such_function()`이 1305인지 먼저 보고, 함수마다 `SELECT 이름()`이 1305가 아닌지 본다. 타입마다 임시 테이블 열(`VARCHAR`·`VARBINARY`는 `(10)`, `ENUM`·`SET`은 `('a')`)이나 `CAST(1 AS 타입)`으로 확인한다.
  - `crates/drivers/sqlite/tests/keywords.rs` `builtin_functions_are_in_the_bundled_library`: `pragma_function_list`에 그 종류(`s`, 집계는 `a`나 `w`, 창은 `w`)로 있는지.
- 화면 테스트 `crates/app/src/main_view/tests/tree_objects.rs` `completion_offers_user_functions_from_folder`: 함수 폴더가 있는 가짜 카탈로그로 연결하고, 폴더를 펼치지 않은 채 `SELECT ` 뒤에 `add_`를 치면 폴더를 한 번 불러와 메뉴에 `add_one`이 나온다. Enter로 넣으면 `SELECT add_one(`이다.

## 2. 계획과 달라진 점

- 계획의 `Kind::UserFunction { arguments, schema }`에서 `schema`는 두지 않았다. 넣는 글자에 스키마를 붙이지 않고(`search_path`로 부른다), 설명에도 쓰지 않는다. 대신 겹친 정의 수(`overloads`)를 든다.
- 함수는 식 자리에서만 낸다. 별칭 자리(`FROM t u`, `SELECT 1 AS x`)는 Ctrl+Space에서 그 밖 자리처럼 키워드를 내지만 함수는 내지 않는다. 별칭을 치는 자리라 함수가 올 일이 없다.

## 3. 테스트와 확인 결과

```
$ cargo test -p dadb-app -- --test-threads=4 completion_items
test completion_items::tests::builtin_functions_in_expression_place ... ok
test completion_items::tests::function_paren_is_not_doubled ... ok
test completion_items::tests::functions_only_in_expression_place ... ok
test completion_items::tests::keyword_comes_before_function_of_same_name ... ok
test completion_items::tests::type_place_offers_builtin_types_only ... ok
test completion_items::tests::unloaded_function_folder_is_requested ... ok
test completion_items::tests::user_functions_from_search_path ... ok
test result: ok. 40 passed; 0 failed; 2 ignored; 0 measured; 884 filtered out; finished in 0.03s

$ cargo test -p dadb-app -- --test-threads=4 completion_offers_user_functions
test main_view::tests::tree_objects::completion_offers_user_functions_from_folder ... ok

$ cargo test -p dadb-app -- --test-threads=4
test result: ok. 919 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out; finished in 211.83s

$ cargo test -p dadb-driver-postgres --test catalog builtin_functions_and_types_exist
test builtin_functions_and_types_exist ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 16 filtered out; finished in 5.58s

$ cargo test -p dadb-driver-mysql --test keywords      (MD5·SHA1을 빼기 전)
test mysql_latest_keywords ... FAILED
MySql("9.7"): 서버에 없는 내장 이름 ["MD5", "SHA1"]
$ cargo test -p dadb-driver-mysql --test keywords      (뺀 뒤)
test mariadb_previous_keywords ... ok
test mariadb_latest_keywords ... ok
test mysql_previous_keywords ... ok
test mysql_latest_keywords ... ok
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 24.67s

$ cargo test -p dadb-driver-sqlite --test keywords
test completion_keywords_match_the_bundled_library ... ok
test builtin_functions_are_in_the_bundled_library ... ok
test quoted_keywords_work_as_names ... ok
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s

$ cargo fmt --all --check
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
(경고 없음)
```

**키 입력 측정**(`cargo test -p dadb-app --release -- --ignored suggest_time --nocapture --test-threads=1`, 이 세션, 중앙값/최대)

| 측정 | 1단계 커밋(변경 전) | 2단계 첫 구현 | 2단계(폴더 찾기 고친 뒤) |
|---|---|---|---|
| 관계 1만 개 `SELECT * FROM t\|` | 1.99ms / 3.20ms | 1.90ms / 2.91ms | 0.94ms / 1.34ms |
| 관계 1만 개 `SELECT c\| FROM t00001`(식 자리) | 84.1µs / 144.9µs | 168.1µs / 281.9µs | 58.1µs / 216µs |
| 1 MB 스크립트, 검사점, 키마다 | 458.8µs / 8.58ms | 444.7µs / 9.37ms | 646.4µs / 12.25ms |
| 10 MB 스크립트, 검사점, 키마다 | 553.8µs / 93.1ms | 489.7µs / 80.2ms | 457.8µs / 86.5ms |

- 첫 구현에서 식 자리가 두 배(84 → 168µs)가 되었다. 함수 폴더를 찾으려고 스키마 자식(관계 1만 개)을 키마다 다 훑었기 때문이다. 폴더는 스키마 자식 중 관계 앞에 오므로 폴더 노드까지만 보게 고쳤고(`take_while`), 변경 전 수준으로 돌아왔다. 같은 세션에서 다른 빌드와 번갈아 잰 값이라 흔들림이 크다(관계 자리는 바꾸지 않았는데 1.99 → 0.94ms). 키 한 번에 1ms 안팎이라 체감 차이는 없다.

```

- 처음 쓴 단위 테스트 넷이 실패했고 모두 테스트 쪽 잘못이었다. `SELECT coun`은 앞 키워드 `SELECT`를 따라 대문자로 넣는다(기대를 소문자로 썼다), `FROM t lef`의 `lef`는 별칭 자리다, 글 끝에서는 타입 뒤에 공백이 붙는다, `FROM orders`가 있으면 열을 불러오려고 `missing`이 찬다. 테스트 글을 고쳤다.
- 변이 확인: 식 자리의 `search_path_functions` 부르기를 빼면 `user_functions_from_search_path`, `unloaded_function_folder_is_requested`, 화면 테스트 `completion_offers_user_functions_from_folder`가 실패했다. 되돌렸다.
- 앱 전체 테스트를 처음 돌렸을 때 `superseded_request_withdraws_interest`가 실패했다. 두 번째 문장에서 친 `x`(식 자리)가 이제 함수 폴더를 찾으려고 같은 스키마를 원해, 앞 요청의 관심을 거둬도 조회가 취소되지 않는다. 동작이 바뀐 것이라 테스트의 두 번째 요청을 `x` 뒤 `.`(모르는 이름 뒤, 아무 자리도 원하지 않음)까지 치게 고쳤다. 같은 모양의 `tree_view_keeps_load_after_completion_withdraws`도 같게 고쳐, 자동완성이 관심을 거둔 경우를 계속 시험하게 했다.
- clippy: `too_many_lines`(`suggest_in`)는 `candidates_at`으로 나눠, `match_same_arms`는 타입 자리를 `*` 자리와 한 갈래로, 빈 목록 `assert!`는 `assert_ne!`으로 고쳤다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계 설정은 `candidates_at`(함수·타입 켜고 끄기: 끄면 `Place::Type`을 `Place::General`로 보고 함수를 내지 않음), `describe`(키워드 대소문자 모드, 별칭, 공백)에 넘긴다.
- 식 자리에서 `search_path` 스키마의 관계 목록과 함수 폴더를 원하게 되었다. 설정에서 함수를 끄면 원하지 않게 한다.
