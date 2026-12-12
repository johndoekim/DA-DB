# Task #84 6단계 보고서: 문서와 최종 검토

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

### 문서

- `mydocs/tech/architecture.md`
  - 크레이트 구조: `config`에 앱 설정(`settings.toml`, #84)을 더했다.
  - "자동완성": 구성(내장 목록, `KeywordCaseMode`, `CompletionSettings`, `AppSettings`), 타입 자리(`Place::Type(TypeSlot)`, 열 정의가 아닌 요소, SQLite의 키워드), 그 밖 자리의 함수, 새 묶음 "함수·타입"(목록과 확인 방법, 자리마다의 타입, 함수로만 쓰는 키워드, 사용자 함수, 넣는 글자), 설정이 별칭·공백·키워드 대소문자·띄우기·바로 넣기에 미치는 효과.
  - 새 절 "앱 설정": 나누는 곳, 파일 형식과 호환 규칙, 읽기와 저장(읽기 전에 연 창, 저장하는 사이 바뀐 파일), 설정 화면. 실행 기록의 설정(`history/settings.toml`)은 옮기지 않은 까닭(실패 규칙이 다름)을 적었다.
- `mydocs/tech/roadmap.md`: #84 메모(한 일, 설정을 더 붙이는 길, 사용자 정의 타입).

### 최종 검토

서브에이전트에 `main...HEAD` 변경 전체를 맡겨 읽게 했다(결론을 주지 않고, 코드를 고치거나 빌드하지 않게 했다). 지적마다 코드로 확인했다.

| # | 지적 | 판단 | 한 일 |
|---|---|---|---|
| 1 | 앱이 뜰 때 설정 파일을 다 읽기 전에 설정 창을 열면 창이 기본값을 들고, 저장하면 파일의 값(`auto_popup = false` 등)을 기본값으로 덮는다 | 맞음 | 파일을 읽는 중이면 창에 "설정 파일을 읽는 중이다"를 보이고 [저장]을 막는다. 다 읽으면(`observe_global_in::<AppSettings>`) 읽은 값과 파일 상태로 바꾼다 |
| 2 | 타입 자리 오판: SQLite `CREATE TABLE t (id pri`에 타입만 나와 `PRIMARY` 등이 사라짐, PostgreSQL `ALTER COLUMN c ADD GENERATED`·MariaDB `ADD SYSTEM VERSIONING`을 열 정의로 봄, PostgreSQL·SQLite의 열 이름 `key`·`index`를 놓침 | 맞음 | SQLite 열 정의는 타입과 키워드를 함께 낸다(`type_may_be_omitted`). `ALTER [COLUMN] 이름 ADD`는 열 정의가 아니다. 열 정의가 아닌 낱말을 방언마다 나눴다(`INDEX`·`KEY`·`SYSTEM` 등은 MySQL 방언만) |
| 3 | 타입 목록이 자리마다 같다: PostgreSQL `SERIAL`을 `::`·`CAST`·`ALTER … TYPE`에 내고(서버가 받지 않음), MySQL `SIGNED`를 열 정의에, `VARCHAR`·`INT`를 `CAST`에 낸다. 통합 테스트는 열이나 `CAST` 중 하나만 되면 통과시켰다 | 맞음 | 타입 자리의 종류 `TypeSlot`(`Column`, `Conversion`)을 두고 `builtin_types(dialect, slot)`가 자리마다의 목록을 낸다. MySQL `CAST` 목록(`MYSQL_CAST_TYPES`)을 따로 두고, 통합 테스트는 자리마다 따로 확인한다(PostgreSQL `NULL::타입`과 열 정의에만 내는 타입이 `::`에서 실패하는지, MySQL 열과 `CAST`) |
| 4 | 키워드이자 함수인 이름이 두 번 나온다. `COALESCE`처럼 함수로만 쓰는 이름도 키워드가 앞이라 Enter가 `COALESCE `(괄호 없음)를 넣고, Ctrl+Space가 바로 넣지 못한다 | 맞음 | 함수로만 쓰는 키워드 목록(`is_function_keyword`)을 DB마다 두고, 함수를 내는 자리에서는 그 키워드를 내지 않는다. `LEFT`·`REPLACE`·`IF`·`MOD`처럼 키워드로도 쓰는 이름은 둘 다 낸다 |
| 5 | 저절로 띄우기를 끈 채 Ctrl+Space로 연 메뉴에서, 글자로 요청한 메뉴가 열리기 전에 다음 글자를 치면 메뉴가 닫힌 채 남는다 | 맞음. GPUI Kit `hide_context_menu`가 편집마다 요청한 메뉴 작업을 버리는 것을 확인했다 | 공급자가 글자로 메뉴를 요청했으면 다음에 적는 "닫힘"을 열린 것으로 둔다(`requested`). 두 글자를 실행기를 돌리지 않고 따로 치는 화면 테스트로 재현했다 |
| 6 | 테스트 둘이 기능이 깨져도 통과한다: `default_settings_keep_behavior`(두 호출이 같은 기본값을 씀), 설정 창 테스트가 문서와 달리 떠 있는 창에서 Ctrl+,를 누르지 않음 | 맞음 | 앞의 것은 지웠다(기본값은 config 테스트 `missing_file_gives_writable_defaults`가 묶는다). 뒤의 것은 떠 있는 창에서 Ctrl+,를 눌러 같은 창인지 본다 |
| 7a | 창을 연 뒤 파일이 쓰면 안 되는 파일이 되면(더 새 앱이 씀) [저장]이 아무 말 없이 창을 닫는다 | 맞음 | 그 경우 창을 열어 두고 파일 안내("…이번 실행에만 쓰고 파일은 그대로 둔다")를 보인다. 다시 [저장]하면 닫는다 |
| 7b | 기본 설정에서도 식 자리의 Ctrl+Space가 함수 폴더를 불러오기 전에는 하나뿐인 후보를 바로 넣지 않고, 식 자리에서 `search_path` 스키마의 함수 폴더를 원한다 | 의도(5단계 보고서에 적음) | 최종 보고서의 남은 일·동작 변화에 적는다. 폴더는 스키마마다 한 번 불러오면 트리에 남는다 |

검토가 문제없다고 본 것: 이 빌드가 쓰면 안 되는 파일을 덮지 않음(같은 `dadb-io` 스레드에서 쓰기 전에 다시 읽음), 늦은 처음 읽기가 사용자 값을 덮지 않음, 함수·타입 후보를 끄면 예전 자리로 돌아감, 제약 절·`REFERENCES`·`INSERT INTO t (` 등이 타입 자리가 아님, 메뉴 열림 기록의 순서, `unwrap` 규칙, 포커스 되돌리기.

## 2. 계획과 달라진 점

- 최종 검토에서 고친 것(1절 표)이 계획보다 컸다. core에 `TypeSlot`, `type_may_be_omitted`, `is_function_keyword`를 더했고 `Place::Type`가 `Place::Type(TypeSlot)`이 되었다.
- MySQL `CAST` 목록은 MySQL 문서의 타입으로 시작했고, 통합 테스트에서 MariaDB 두 서버가 `JSON`·`REAL`·`YEAR`를 받지 않아 뺐다(11개).
- `::` 확인을 새로 넣어 PostgreSQL 13에서 `builtin_functions_and_types_exist`를 다시 돌렸다.
- 고친 것 가운데 화면에 보이는 것은 읽는 중 안내와 저장 뒤 파일 안내뿐이라 실제 앱 캡처는 다시 하지 않고 화면 테스트로 확인했다. 자동완성 띄우기 판단의 변경(5번)은 저절로 띄우기를 끈 때만 쓰는 값이라, 기본 설정의 한글 입력 동작(5단계 `check_ime.ps1` 통과)은 바뀌지 않는다.

## 3. 테스트와 확인 결과

### 고치기 전 트리(5단계 코드 + 6단계 문서)의 전체 테스트

```
$ cargo test --workspace -- --test-threads=4
(테스트 묶음 55개) 1,832 통과, 0 실패, 21 무시
```

### 고친 뒤

```
$ cargo test -p dadb-core
test result: ok. 310 passed; 0 failed; 3 ignored; 0 measured; 0 filtered out; finished in 1.56s
$ cargo test -p dadb-config
test result: ok. 118 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.57s
$ cargo test -p dadb-app -- --test-threads=4
test result: ok. 939 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out; finished in 192.40s
$ cargo test -p dadb-driver-sqlite
(테스트 묶음 13개) 93 통과, 0 실패, 3 무시
```

- `dadb-app`은 5개 늘었다(새 테스트 6개, 지운 테스트 1개). `dadb-core`는 1개 늘었다.
- 바꾼 드라이버 테스트(PostgreSQL `catalog`, MySQL `keywords`)는 아래와 같다. 그 밖의 드라이버 코드는 바꾸지 않아 위 고치기 전 전체 테스트로 갈음했다.

```
$ cargo test -p dadb-driver-postgres --test catalog builtin_functions_and_types_exist
test builtin_functions_and_types_exist ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 16 filtered out; finished in 4.58s
(POSTGRES_TAG를 잠깐 13-alpine으로 바꿔서)
test builtin_functions_and_types_exist ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 16 filtered out; finished in 4.68s

$ cargo test -p dadb-driver-mysql --test keywords
(MySQL `CAST` 목록을 줄이기 전)
MariaDb("12.3"): 서버에 없는 내장 이름 ["JSON", "REAL", "YEAR"]
MariaDb("11.8"): 서버에 없는 내장 이름 ["JSON", "REAL", "YEAR"]
(줄인 뒤)
test mariadb_previous_keywords ... ok
test mariadb_latest_keywords ... ok
test mysql_previous_keywords ... ok
test mysql_latest_keywords ... ok
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 23.06s

$ cargo fmt --all -- --check
$ cargo clippy --workspace --all-targets -- -D warnings
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
(출력 없음)
```

새 테스트:

- core: `function_keywords_are_keywords_and_functions`, `type_place`·`not_type_place`·`type_place_in_other_dialects`(자리 종류, `ADD GENERATED`, `ADD SYSTEM`, `PERIOD`, 열 이름 `key`·`index`), `builtin_lists_hold_common_names`(자리마다 있는 것과 없는 것)
- app: `type_slots_offer_types_valid_there`, `sqlite_column_definition_offers_keywords_too`, `function_only_keyword_is_one_candidate`, `settings::tests::form_opened_before_load_takes_loaded_values`, `main_view::tests::settings::requested_menu_survives_fast_typing`, `file_kept_while_open_is_announced`

고친 것을 되돌려 테스트가 잡는지 보았다(파일을 복사해 두고 고친 줄을 되돌린 뒤 되살림, `git diff`로 확인).

```
(requested 무시, 읽기 전 [저장] 허용, 저장 뒤 Kept 안내 없이 닫기를 한 번에 되돌림)
test settings::tests::form_opened_before_load_takes_loaded_values ... FAILED
test main_view::tests::settings::file_kept_while_open_is_announced ... FAILED
test main_view::tests::settings::requested_menu_survives_fast_typing ... FAILED
test result: FAILED. 0 passed; 3 failed; 0 ignored; 0 measured; 943 filtered out; finished in 5.38s
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 최종 보고서: 검토로 고친 것과 기본 설정의 동작 변화(7b)를 적는다.
- PR 전에 측정 컨테이너(`dadb-measure`)를 지운다. `main` 작업 트리(`target/wt-main`)는 이 단계 처음에 지웠다.
