# Task #84 구현계획서: 자동완성 넓히기

| 항목 | 값 |
|---|---|
| 이슈 | #84 |
| 브랜치 | `task/84-completion-extras` |
| 수행계획서 | [task_84.md](task_84.md) |
| 작성일 | 2026-12-13 |
| 승인 | 2026-12-12 작업지시자의 이어서 진행 지시로 진행한다 |

단계마다 실패하는 테스트를 먼저 쓰고, 구현한 뒤 `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, frame-probe clippy, 관련 테스트를 돌린다. 단계 보고서는 그 단계 커밋에 넣는다.

---

## 1단계: core 내장 목록과 타입 자리

- [ ] **1. 목록**: `crates/core/src/complete/builtins.rs`(새)
  - `BuiltinFunction { name: &'static str, kind: FunctionKind }`(`Scalar`, `Aggregate`, `Window`), `builtin_functions(dialect) -> &'static [BuiltinFunction]`, `builtin_types(dialect) -> &'static [&'static str]`. 이름은 대문자로 둔다(키워드와 같이 `KeywordCase`로 바꾼다).
  - PostgreSQL(13부터 있는 것), MySQL·MariaDB(네 서버 모두에 있는 것), SQLite(내장 엔진의 함수, 관례 타입 이름).
- [ ] **2. 타입 자리**: `complete/site.rs`에 `Place::Type`. `::` 뒤, `CAST ( … AS` 뒤(같은 괄호 깊이의 `AS`), `CREATE [TEMP…] TABLE 이름 (` 안 요소의 첫 낱말(열 이름) 뒤(제약 낱말로 시작하는 요소 빼기), `ALTER TABLE … ADD [COLUMN] [IF NOT EXISTS] 이름` 뒤, `ALTER [COLUMN] 이름 [SET DATA] TYPE` 뒤. 이미 타입 낱말을 친 뒤(`int ` 다음)는 그 밖 자리다.
- [ ] **3. 키워드 대소문자 모드**: `KeywordCaseMode { Auto, Upper, Lower }`와 `completion_site_with(…, mode)` 또는 `CompletionSite::keyword_case`를 모드로 덮는 순수 함수.
- [ ] **4. 테스트**(`complete/tests.rs`): 목록에 겹침·빈 이름이 없고 정렬 규칙을 지킴, 타입 자리 맞는 경우와 오판 사례(제약 절, `CREATE TABLE … AS`, 별칭 `AS`, 문자열 안의 `::`), 모드.
- [ ] **5. 보고서와 커밋**: `Task #84: 1단계 - core 내장 목록과 타입 자리`

## 2단계: 함수·타입 후보

- [ ] **1. 후보**: `completion_items.rs`
  - `Kind::Function { detail }`(내장, `CandidateGroup::Keyword`), `Kind::UserFunction { arguments, schema }`(`CandidateGroup::Name`), `Kind::Type`.
  - 그 밖 자리에서 내장 함수와 `search_path` 스키마의 함수 폴더 자식(없으면 `missing`), `스키마.` 뒤에서 그 스키마의 함수. 같은 이름은 한 번.
  - 타입 자리에서 내장 타입만.
  - 넣는 글자: 함수는 `이름(`(커서 뒤가 `(`면 이름), 타입은 이름과 공백 규칙.
- [ ] **2. 드라이버 통합 테스트**: `crates/drivers/*/tests/` 목록 확인.
  - PostgreSQL: 함수마다 `pg_proc`(`pg_catalog`)에 그 이름과 종류(집계·창)가 있는지, 타입마다 `to_regtype`.
  - MySQL·MariaDB(네 서버): 함수마다 `SELECT 이름()`의 에러가 1305가 아님(없는 이름은 1305), 타입마다 임시 테이블 열(인자가 필요한 타입은 테스트가 길이를 붙임).
  - SQLite: 함수마다 `pragma function_list`(없으면 부르기 에러 글로), 타입은 단위 테스트만.
- [ ] **3. 화면 테스트**: 가짜 드라이버 카탈로그의 함수 폴더로 사용자 함수 후보가 불러온 뒤 메뉴에 채워지는지.
- [ ] **4. 키 입력 측정**: `ten_thousand_relations_suggest_time`, `big_script_suggest_time`(release) 전후.
- [ ] **5. 보고서와 커밋**: `Task #84: 2단계 - 함수·타입 후보`

## 3단계: 설정 파일과 자동완성에 쓰기

- [ ] **1. config**: `crates/config/src/settings.rs`(새). `Settings { completion: CompletionSettings }`, `CompletionSettings { auto_popup, single_insert, keyword_case, table_alias, space_after, functions }`, `read_settings(dir) -> LoadedSettings { settings, writable, problem }`, `write_settings(dir, &Settings)`. 형식 1, 호환 규칙(더 높은 버전·모르는 칸·깨진 파일 → 기본값, 쓰지 않음). 없는 칸은 기본값.
- [ ] **2. 앱 상태**: `app/src/settings.rs`(새). 전역 `AppSettings`(`Global`): 지금 값, 쓸 수 있는지, 알림. 앱이 뜰 때 `dadb-io`에서 읽어 넣는다.
- [ ] **3. 자동완성에 쓰기**: `completion.rs`의 `is_completion_trigger`(저절로 띄우기), `sql_editor.rs`(하나면 바로 넣기), `completion_items`에 설정 넘기기(대소문자 모드, 별칭, 공백, 함수·타입).
- [ ] **4. 테스트**: config 단위 테스트(왕복, 없는 파일, 없는 칸, 더 높은 버전, 모르는 칸, 깨진 파일), 후보 단위 테스트(설정마다), 화면 테스트(설정 파일이 있으면 그대로 동작).
- [ ] **5. 보고서와 커밋**: `Task #84: 3단계 - 설정 파일과 자동완성에 쓰기`

## 4단계: 설정 화면

- [ ] **1. 화면**: `app/src/settings_dialog.rs`(새). 대화상자, 왼쪽 묶음 목록(`SettingsSection::Completion`), 오른쪽 항목(체크 상자 다섯, 키워드 대소문자 고르기), [취소]·[저장]. 쓸 수 없는 파일이면 그렇다고 보이고 [저장]은 이번 실행에만 쓴다.
- [ ] **2. 열기**: 에디터 위 줄의 `설정` 단추, Ctrl+,(macOS Cmd+,) 동작 `OpenSettings`.
- [ ] **3. 저장**: `dadb-io`에서 쓰고, 끝나면 전역 설정을 바꿔 모든 에디터에 쓴다. 실패는 알림.
- [ ] **4. 테스트**: 화면 테스트(단추·키로 열기, 바꾸고 저장하면 파일과 자동완성이 바뀜, 취소는 그대로, 쓸 수 없는 파일 안내).
- [ ] **5. 보고서와 커밋**: `Task #84: 4단계 - 설정 화면`

## 5단계: 실제 앱 확인과 측정

- [ ] **1. 화면**: 자식 세션에서 설정 화면(밝게·어둡게), PostgreSQL 연결에서 함수 후보(내장·사용자 함수), `::`·`CAST AS`·`CREATE TABLE` 타입 후보, 설정을 바꾼 뒤의 동작(소문자, 별칭 끔, 저절로 띄우기 끔).
- [ ] **2. PostgreSQL 13**: 13 컨테이너에 내장 함수·타입 목록이 모두 있는지 한 번 확인.
- [ ] **3. 측정**: 실행 파일 크기, 콜드 스타트, 대기 메모리를 `main`과 번갈아(자식 세션).
- [ ] **4. 보고서와 커밋**: `Task #84: 5단계 - 실제 앱 확인과 측정`

## 6단계: 문서와 최종 검토

- [ ] **1. 문서**: `architecture.md`(자동완성: 함수·타입 후보, 타입 자리, 설정. 설정 파일 절), `roadmap.md`(#84 메모), 필요하면 `child_session.md`
- [ ] **2. 최종 검토**: 서브에이전트에 변경 전체를 맡겨 읽게 하고(결론을 주지 않는다), 맞는 지적은 고친다
- [ ] **3. 전체 확인**: fmt, clippy(두 구성), `cargo test --workspace`(Docker)
- [ ] **4. 보고서와 커밋**: `Task #84: 6단계 - 문서와 최종 검토`

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `mydocs/report/task_84_report.md`
- [ ] **2. 커밋**: `Task #84: 최종 보고서`
- [ ] **3. G4**: 이어서 진행 지시에 push와 PR 생성이 들어 있다.
- [ ] **4. push와 PR 생성**: PR 템플릿을 따르고 `closes #84`로 끝낸다.
- [ ] **5. G5**: 작업지시자가 머지까지 지시했다("계속 머지를 해가면서"). PR의 CI가 통과한 뒤 머지한다.
- [ ] **6. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
