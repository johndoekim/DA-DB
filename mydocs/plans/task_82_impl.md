# Task #82 구현계획서: 결과 표 더하기

| 항목 | 값 |
|---|---|
| 이슈 | #82 |
| 브랜치 | `task/82-result-table-extras` |
| 마일스톤 | P2 |
| 수행계획서 | [task_82.md](task_82.md) |
| 작성일 | 2026-12-12 |
| 승인 | 2026-12-12 작업지시자의 이어서 진행 지시("…계속 머지를 해가면서 쭉 진행해줘")로 진행한다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).

**목표:** `COPY … TO STDOUT`을 표로 보이고, 서버 정렬·범위 선택 복사·고정 탭을 더한다. collation 정렬은 서버 정렬로 한다.

## 공통 제약

- 판정과 해석(COPY 선택지, 줄 해석, 감쌀 수 있는 문장, 감싼 SQL)은 core 순수 함수다. 드라이버와 앱은 부르기만 한다.
- core `Driver`/`Connection` trait은 바꾸지 않는다. `COPY` 결과는 `Execution::Rows`의 새 `ResultStream`이다.
- 새 의존성은 없다(`bytes`가 필요하면 이미 잠금 파일에 있는 워크스페이스 의존성을 쓴다).
- 범위는 delegate가 보이는 행·열 번호로 든다. 행 데이터를 복사하지 않는다.
- 문구는 `query_state.rs`의 순수 함수·상수로 둔다.
- 상태는 `bool` 대신 enum으로 든다.

## 검토 시 주의할 점

- `COPY` `text` 형식: `\N`은 NULL, `\\`·`\t`·`\n`·`\r`·`\b`·`\f`·`\v`, 8진(`\123`)·16진(`\x41`) 이스케이프, `NULL ''`이면 빈 칸이 NULL(1단계).
- `COPY` `csv` 형식: 따옴표 안의 구분자·줄바꿈, `""`, `ESCAPE`가 `QUOTE`와 다를 때, 따옴표 없는 빈 칸은 NULL·따옴표 빈 칸(`""`)은 빈 글자(1단계).
- 선택지 문법: `WITH` 생략, `CSV HEADER`, `(FORMAT 'csv', HEADER true)`, `HEADER MATCH`(COPY FROM 전용이지만 읽기만), `DELIMITER E'\t'`(PostgreSQL 이스케이프 글자), 대소문자(1단계).
- 감쌀 수 있는 문장: `SELECT … INTO`, `SELECT … FOR UPDATE`, `WITH x AS (DELETE … RETURNING *) SELECT …`(쓰기), `EXPLAIN`, `SHOW`, `PRAGMA`는 감싸지 않는다(1단계).
- 서버 정렬의 열 번호는 결과 열 번호 + 1이다. 열을 옮긴 뒤에도 보이는 열이 아니라 결과 열이다(3단계).
- 범위는 정렬·거르기 뒤 보이는 행 번호다. 정렬·거르기가 바뀌면 풀어야 한다(4단계).
- 고정 탭의 표는 마지막 결과의 세션과 이어져 있지 않다. 고정한 열린 결과가 더 받지 않는다(5단계).

---

## 1단계: core - COPY 해석, 읽기 판정, 서버 정렬 SQL

**파일**
- 생성: `crates/core/src/copy_out.rs`(+ `crates/core/src/copy_out/tests.rs`)
- 수정: `crates/core/src/sql_check/mod.rs`(COPY 선택지 범위, 읽기 판정, 감쌀 수 있는 문장), `crates/core/src/lib.rs`
- 테스트: `copy_out/tests.rs`, `sql_check/tests.rs`(+ MySQL·SQLite 테스트)

- [ ] **1. 실패하는 테스트 작성**
  - `copy_options(sql) -> CopyOptions`: 기본 `text`(탭, `\N`), `CSV`·`CSV HEADER`·`WITH (FORMAT csv, HEADER true, DELIMITER ';', NULL 'x', QUOTE '''', ESCAPE '\')`, `BINARY`·`FORMAT binary`, 모르는 선택지면 `Unknown`
  - `CopyLine::decode(line, &CopyOptions, &mut Vec<Value>)`: text 이스케이프와 NULL, csv 따옴표·`""`·구분자·줄바꿈·NULL
  - `copy_source_query(sql)`: `COPY (SELECT 1 a) TO STDOUT` → `SELECT 1 a`, `COPY t (a, b) TO STDOUT` → `SELECT a, b FROM t`, `COPY s.t TO STDOUT` → `SELECT * FROM s.t`
  - `client_copy`: `COPY t TO STDOUT (FORMAT binary)` → `BinaryToStdout`
  - `is_read_only_sql`: `COPY t TO STDOUT`, `COPY (SELECT 1) TO STDOUT`은 읽기, `COPY (DELETE FROM t RETURNING *) TO STDOUT`, `COPY t FROM STDIN`, `COPY t TO '/x'`은 읽기 아님
  - `server_sort_sql(statement, dialect, col, direction) -> Option<String>`: `SELECT`·`WITH … SELECT`·`VALUES`·`TABLE`은 감싼 글, `SELECT … INTO`·`FOR UPDATE`·`WITH … DELETE`·`EXPLAIN`·`SHOW`·`PRAGMA`·`INSERT`는 `None`. 줄 주석으로 끝나는 문장도 감싼 글이 맞다
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core copy` (컴파일 에러)
- [ ] **3. 구현**
  - `pub enum CopyFormat { Text, Csv }`, `pub struct CopyOptions { format, delimiter: char, null: String, header: bool, quote: char, escape: char }`, `pub enum CopyLayout { Columns(CopyOptions), Lines }`(선택지를 읽지 못함), `pub fn copy_layout(sql: &str) -> CopyLayout`
  - `pub fn decode_copy_line(line: &str, options: &CopyOptions, out: &mut Vec<Value>)`
  - `pub fn copy_source_query(sql: &str) -> Option<String>`
  - `ClientCopy::BinaryToStdout`
  - `Statement::is_read_at`에 `COPY … TO STDOUT`(대상이 테이블이거나 읽기 쿼리)
  - `pub fn server_sort_sql(statement: &str, dialect: SqlDialect, col: usize, direction: SortDirection) -> Option<String>`
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-core`
- [ ] **5. 전체 확인**: fmt, clippy, `cargo test --workspace`
- [ ] **6. 단계 보고서**: `mydocs/working/task_82_stage1.md`
- [ ] **7. 커밋**: `Task #82: 1단계 - core COPY 해석과 서버 정렬 SQL`

## 2단계: PostgreSQL 드라이버 - COPY TO STDOUT 결과

**파일**
- 생성: `crates/drivers/postgres/src/copy_out.rs`(`PgCopyStream`)
- 수정: `crates/drivers/postgres/src/connection.rs`(실행 길 나누기), `crates/drivers/postgres/src/lib.rs`
- 테스트: `crates/drivers/postgres/tests/query.rs`(testcontainers), 앱 `query_state.rs`(BINARY 문구)

- [ ] **1. 실패하는 테스트 작성**
  - 통합: `COPY (SELECT 1 AS a, 'x\ty' AS b, NULL::text AS c) TO STDOUT` → 열 `a, b, c`, 값 `1`, `x\ty`(탭 글자), NULL
  - 통합: `COPY t TO STDOUT WITH (FORMAT csv, HEADER)` → 열 이름이 헤더, 따옴표 안 쉼표·줄바꿈
  - 통합: `COPY t (b) TO STDOUT` 열 이름 `b`, `COPY generate_series(…)`처럼 원본을 준비할 수 없으면 `1`, `2`
  - 통합: 3,000행을 묶음(1,000행)으로 받는다. 10만 행 `COPY` 도중 취소 → `Cancelled`, 연결은 다음 문장을 실행한다
  - 통합: `COPY t TO STDOUT (FORMAT binary)` → `ClientCopy(BinaryToStdout)`, 연결 그대로. `FROM STDIN`은 지금처럼
  - 통합: 수동 커밋에서 `COPY … TO STDOUT` 뒤 트랜잭션 상태(열림)
- [ ] **2. 테스트 실패 확인**
- [ ] **3. 구현**
  - `PgConnection::execute`: `client_copy`가 `ToStdout`이면 `copy_out` 길. 열 이름을 얻으려 `copy_source_query`를 `prepare`(실패는 무시). `Client::copy_out(sql)`의 스트림을 `Box::pin`해 첫 줄을 읽어 열 수를 정한다(`HEADER`면 그 줄이 이름). 행이 없으면 열을 알 때 빈 결과, 모를 때 `Command { rows_affected: Some(0) }`
  - `PgCopyStream`: `next_chunk(limit)`가 줄을 `decode_copy_line`으로 풀어 `ResultChunk`를 만든다. 열 수가 다른 줄은 `QueryError::Unexpected`. 바이트는 UTF-8로 읽는다(잘못된 바이트는 대체 글자)
  - 취소·에러는 `query_error`와 `settled`를 지금처럼 거친다
  - 앱 `query_error_text`: `BinaryToStdout` 문구
- [ ] **4~5. 테스트와 전체 확인**(Docker)
- [ ] **6. 단계 보고서**: `mydocs/working/task_82_stage2.md`
- [ ] **7. 커밋**: `Task #82: 2단계 - PostgreSQL COPY TO STDOUT 결과`

## 3단계: 앱 - 서버에서 다시 정렬

**파일**
- 수정: `crates/app/src/result_panel.rs`, `crates/app/src/sql_workspace.rs`(이벤트 전달), `crates/app/src/main_view.rs`(실행 길), `crates/app/src/live.rs`(`LastRun`의 출처), `crates/app/src/query_state.rs`(문구)
- 테스트: `crates/app/src/main_view/tests/server_sort.rs`(새)

- [ ] **1. 실패하는 테스트 작성**
  - `fake rows 2500`을 받은 행으로 정렬하면 `server-sort` 단추가 보이고, 누르면 감싼 SQL(`ORDER BY 1 DESC`)이 실행되고 탭 안내가 `서버에서 정렬했다(id 내림차순)`
  - 열을 옮긴 뒤 정렬해도 결과 열 번호로 감싼다
  - 정렬하지 않았거나, 앞 문장 탭이거나, 감쌀 수 없는 문장(`fake update`, `SHOW`)이면 단추가 없다
  - 서버 정렬한 결과를 다시 정렬해 단추를 누르면 원래 문장을 감싼다
  - 읽기 전용 연결, 다른 탭 실행 중, 트랜잭션 안 열린 결과에서도 에디터 실행과 같은 확인을 거친다
  - 감싼 쿼리가 실패하면 에디터 커서를 옮기지 않는다
  - 에디터 글은 그대로, 실행 기록에는 감싼 SQL
- [ ] **2. 테스트 실패 확인**
- [ ] **3. 구현**
  - `ResultPanel`: 마지막 문장 글(`live_sql`)과 정렬 기준 문장(`sort_base`: 서버 정렬로 온 결과면 원래 문장), 연결 방언. 탭 안내 옆 `서버에서 정렬` 단추. 누르면 `ResultPanelEvent::ServerSort { sql, base, label }`
  - `SqlWorkspace`가 `WorkspaceEvent::RunSql(tab, …)`로 넘기고, `MainView`가 `request_run`과 같은 확인을 거쳐 실행한다(출처 `RunSource::ServerSort`: 커서 이동 없음, 탭 안내)
  - MySQL 이름 겹침 판정
- [ ] **4~5. 테스트와 전체 확인**
- [ ] **6. 단계 보고서**: `mydocs/working/task_82_stage3.md`
- [ ] **7. 커밋**: `Task #82: 3단계 - 서버에서 다시 정렬`

## 4단계: 앱 - 범위 선택과 복사

**파일**
- 수정: `crates/app/src/result_panel.rs`(범위, 키, 덮개, 복사, 메뉴), `crates/app/src/query_state.rs`(문구)
- 테스트: `crates/app/src/main_view/tests/range.rs`(새), `result_panel.rs` 단위 테스트

- [ ] **1. 실패하는 테스트 작성**
  - delegate 단위: 범위 복사 글(보이는 순서, 거른 행, 옮긴 열, 머리글과 함께), 범위 판정
  - 화면: 셀 클릭 후 Shift+클릭 → 범위, Ctrl+C → 클립보드 글과 `범위를 복사했다(3행 × 2열)`. Shift+방향키로 넓히고 줄이기, 방향키만 누르면 풀림, Ctrl+Shift+End로 마지막 행까지
  - 범위 안 우클릭은 범위를 두고 메뉴의 `복사`가 범위를 복사, 범위 밖 우클릭은 그 셀
  - 정렬·거르기·새 실행이 범위를 푼다. 값 패널은 지금 셀
- [ ] **2. 테스트 실패 확인**
- [ ] **3. 구현**
  - delegate `range: Option<CellRange { anchor, focus }>`, `render_td` 덮개(범위가 둘 이상일 때만)
  - 표 `SelectCell` 구독에서 Shift면 넓히고 아니면 붙잡은 셀을 옮긴다. `ResultPanel` 키 `shift-up/down/left/right`, `ctrl-shift-end/home`(macOS `cmd-shift-down/up`)
  - `CopyWork::Range(RangeCopy)`(백그라운드), `Copied::Range { rows, cols }`
- [ ] **4~5. 테스트와 전체 확인**
- [ ] **6. 단계 보고서**: `mydocs/working/task_82_stage4.md`
- [ ] **7. 커밋**: `Task #82: 4단계 - 범위 선택과 복사`

## 5단계: 앱 - 고정 탭

**파일**
- 수정: `crates/app/src/result_panel.rs`(고정 탭, 단추, 탭 줄), `crates/app/src/result_budget.rs`(고정 셈), `crates/app/src/query_state.rs`(문구), `crates/app/src/main_view.rs`(연결 이름)
- 테스트: `crates/app/src/main_view/tests/pinned.rs`(새), `result_budget.rs` 단위 테스트

- [ ] **1. 실패하는 테스트 작성**
  - 마지막 결과를 고정하고 다시 실행하면 고정 탭이 맨 앞에 남고 행이 같다. 앞 문장 탭도 고정된다
  - 고정 탭에서 정렬·거르기·복사·CSV가 된다. `고정 풀기`로 닫는다
  - 연결을 바꿔도 남고, 탭 안내에 고정한 때의 연결 이름
  - 6번째 고정, 합계 256 MiB를 넘는 고정은 하지 않고 알린다(셈 단위 테스트는 작은 상한으로)
  - 고정한 결과가 결과 메모리 셈에 들고, 고정을 풀면 빠진다. 더 받을 행이 남은 결과를 고정하면 받은 행까지
  - 에디터 탭을 닫으면 고정 탭도 버린다
- [ ] **2. 테스트 실패 확인**
- [ ] **3. 구현**
  - `ResultPanel.pinned: Vec<PinnedTab>`, `ShownTab::Pinned(usize)`, `pin_shown`, `unpin`, 탭 줄 순서(고정, 앞 문장, 마지막)
  - `ResultBudget`의 고정 셈(`PinnedShare`, 합계 상한)
- [ ] **4~5. 테스트와 전체 확인**
- [ ] **6. 단계 보고서**: `mydocs/working/task_82_stage5.md`
- [ ] **7. 커밋**: `Task #82: 5단계 - 고정 탭`

## 6단계: 실제 앱 확인과 측정

- [ ] **1. 화면 캡처**(밝게·어둡게): 서버 정렬 단추와 안내, 범위 덮개, 고정 탭 줄과 안내, `COPY` 결과 표
- [ ] **2. 10만 행 스크롤**: release `frame-probe`를 이 브랜치와 `main`으로 각각 만들고 자식 세션에서 번갈아 잰다(S1·S2·S3)
- [ ] **3. 메모리**: 10만 행 결과를 고정하고 다시 실행한 뒤의 메모리(`measure_memory.ps1` 방식), 고정 풀기 뒤
- [ ] **4. COPY**: 10만 행 `COPY … TO STDOUT`을 실제 앱에서 실행해 첫 화면까지 시간과 도중 취소
- [ ] **5. 단계 보고서와 커밋**: `Task #82: 6단계 - 실제 앱 확인과 측정`

## 7단계: 문서와 최종 검토

- [ ] **1. 문서**: `architecture.md`("결과 표"에 서버 정렬·범위·고정 탭, PostgreSQL 드라이버에 COPY), `roadmap.md`, 필요하면 `gpui_guide.md`
- [ ] **2. 최종 검토**: 바뀐 코드를 처음부터 다시 읽고 결함을 고친다(서브에이전트 검토 포함)
- [ ] **3. 단계 보고서와 커밋**: `Task #82: 7단계 - 문서와 최종 검토`

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `mydocs/report/task_82_report.md`
- [ ] **2. 커밋**: `Task #82: 최종 보고서`
- [ ] **3. push와 PR 생성**: PR 템플릿을 따르고 `closes #82`로 끝낸다
- [ ] **4. CI 통과 확인 뒤 머지**: 작업지시자가 머지까지 이어서 하라고 지시했다. `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
