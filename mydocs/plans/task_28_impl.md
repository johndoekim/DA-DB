# Task #28 구현계획서: SQLite 드라이버

| 항목 | 값 |
|---|---|
| 이슈 | #28 |
| 브랜치 | `task/28-sqlite-driver` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_28.md](task_28.md) |
| 작성일 | 2026-12-03 |
| 승인 | 작업지시자 지시 "추천대로 쭉 진행"(2026-12-03)에 따라 G2·G3·G4에서 멈추지 않고 PR 생성까지 진행한다(작업 절차 1절 예외). 실행 방식: 이 세션에서 직접 실행하고, 끝에 새 검토자가 브랜치 전체를 본다(AI 권고). G5 머지는 따로 승인받는다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).

**목표:** SQLite 파일을 경로로 열어 PostgreSQL·MySQL과 같은 약속으로 쓰게 하고, `crates/app`을 고치지 않고 붙는지 확인한다.

**구성:** core가 SQLite 방언을 알고, 드라이버는 연결마다 스레드 하나에서 `rusqlite` 연결과 열린 결과를 든다. `Connection`·`ResultStream` 구현은 채널로 요청을 보내고 `oneshot`으로 답을 기다린다.

**도구:** Rust 1.100.1(stable, MSVC), rusqlite 0.43.0(SQLite 3.54.1), tokio 1, PowerShell 7, git, gh, Docker(기존 PostgreSQL·MySQL 테스트와 측정용)

## 공통 제약

- **`crates/app`과 `crates/config`를 고치지 않는다.** `git diff main --stat -- crates/app crates/config`가 비어야 한다. 고쳐야 하면 멈추고 보고한다.
- **새 의존성**: `rusqlite = { version = "=0.43.0", default-features = false, features = ["bundled", "hooks", "column_decltype"] }`를 드라이버 크레이트에만 더한다. 다른 직접 의존성은 워크스페이스에 이미 있는 것(`tokio`, `async-trait`, `thiserror`, dev `tempfile`)만 쓴다.
- 드라이버 크레이트에 `unsafe`를 쓰지 않는다.
- tokio 작업 스레드에서 SQLite를 부르지 않는다. 모든 SQLite 호출은 연결 스레드 안에서 한다(`InterruptHandle::interrupt`만 예외).
- `rusqlite` 타입을 core 공개 타입에 드러내지 않는다. 테스트 밖에서 `unwrap()`을 쓰지 않는다.
- **고정 값과 이름**

  | 항목 | 값 |
  |---|---|
  | 방언 | `SqlDialect::Sqlite` |
  | 크레이트 | `crates/drivers/sqlite`, `dadb-driver-sqlite`, `pub struct SqliteDriver;`, `id` `sqlite`, `name` `SQLite`, `target_form` `TargetForm::File` |
  | 시간 | `pub const CONNECT_TIMEOUT: Duration` = 10초, `pub const BUSY_WAIT: Duration` = 5초, 잠금 대기 간격 10 ms |
  | 미리 읽기 | `pub const READ_AHEAD_BYTES: usize = 16 * 1024 * 1024` |
  | 진행 처리기 | 10,000 명령마다 |
  | 스레드 이름 | `dadb-sqlite` |
  | 레지스트리 기능 | `sqlite`(기본으로 켬). 목록 순서는 PostgreSQL, MySQL/MariaDB, SQLite |

## 검토 시 주의할 점

1. **문장을 시작하기 직전이나 잠금을 기다리는 동안 누른 취소**: 그 문장이 멈추고, 다음 문장은 멈추지 않는다(2단계 `cancel_before_start_stops_the_statement`, `cancel_while_waiting_for_lock`, `cancel_does_not_stop_next_statement`).
2. **미리 읽는 중에 결과를 버리고 바로 쓰기**: 잠금이 남지 않는다(2단계 `dropped_result_releases_lock`).
3. **연결을 끊은 뒤 파일 지우기·옮기기(Windows)**: 곧 된다(2단계 `dropping_connection_closes_file`).
4. **한글 경로와 한글 테이블·열 이름, 이모지 값**: 깨지지 않는다(2단계 `korean_path_names_and_values`).
5. **UTF-8이 아닌 TEXT와 한 열에 섞인 타입**: 결과 전체가 실패하지 않는다(2단계 `mixed_and_invalid_values_are_shown`).

---

## 1단계: core SQLite 방언과 공통 규칙

**파일**
- 생성: `crates/core/src/sql_check/lexer/sqlite.rs`, `crates/core/src/sql_check/sqlite_tests.rs`
- 수정: `crates/core/src/sql_check/mod.rs`, `sql_check/lexer.rs`, `ident.rs`, `ident/keywords.rs`, `complete.rs`, `complete/site.rs`, `complete/keywords.rs`, `complete/tests.rs`, `error.rs`, `value/order.rs`

**만드는 것**
- `pub(super) fn lex_sqlite(sql: &str) -> Lexed`(수행계획서 3.8절). `"…"`·`` `…` ``·`[…]`는 `QuotedIdent`, `'…'`·`X'…'`는 `Str { body }`.
- `sqlite_statement_ranges(sql, tokens)`: `CREATE [TEMP|TEMPORARY] TRIGGER`로 시작하는 문장(앞의 `EXPLAIN [QUERY PLAN]` 포함)에서 `BEGIN`이 본문을 열고, 바로 앞 토큰이 `;`인 `END`가 닫는다.
- `Statement`의 판별에 SQLite 갈래. `EXPLAIN`은 실행하지 않는 것으로 본다.
- `SQLITE_RESERVED`(73개: 64개와 `cross full indexed inner left natural outer right window`), `SQLITE_COMPLETION_KEYWORDS`(147개).
- `ServerError` 표시: `{message}` 뒤에 있는 것만 괄호에 쓴다.
- `compare_values`: `Int`와 `Float`를 같은 순위로 두고 정확히 비교한다(`fn compare_int_float(int: i64, float: f64) -> Ordering`. `NaN`이 가장 크다).

- [ ] **1. 실패하는 테스트 작성**
  - `sqlite_tests.rs`
    - `quoted_names_hide_semicolons`: ``SELECT "a;b", `c;d`, [e;f]; SELECT 2`` → 두 문장
    - `backslash_is_not_an_escape`: `SELECT 'a\'; SELECT 2` → 두 문장
    - `comments`: `SELECT 1 -- x;\n; SELECT 2` → 두 문장. `--`는 `\r`에서 끝나지 않는다(`SELECT 1 --x\rDROP TABLE t` → 한 문장, 위험 없음). `/* a /* b */ ; SELECT 2` → `SELECT 2` 하나
    - `bom_is_space`: `"\u{feff}DELETE FROM t"` → `DeleteWithoutWhere`
    - `trigger_body_is_one_statement`: `CREATE TEMP TRIGGER g AFTER INSERT ON t WHEN new.a > (SELECT 1) BEGIN UPDATE t SET a = CASE WHEN 1 THEN 2 END; DELETE FROM u; END; SELECT 2` → 두 문장, 위험 없음
    - `begin_transaction_is_not_a_body`: `BEGIN; UPDATE t SET a = 1 WHERE b = 1; END` → 세 문장. `CREATE TABLE t(a); BEGIN; COMMIT` → 세 문장
    - `risks`(표): `UPDATE t SET a = 1` → Update, `UPDATE OR REPLACE t SET a = 1` → Update(대상 `t`), `DELETE FROM main.t` → Delete(대상 `main.t`), `WITH x AS (SELECT 1) DELETE FROM t` → Delete, `DELETE FROM t WHERE a = 1` → 없음, `DROP TABLE IF EXISTS t`·`DROP INDEX i`·`DROP TRIGGER g`·`DROP VIEW v` → Drop, `ALTER TABLE t DROP c`·`ALTER TABLE t DROP COLUMN identity`·`ALTER TABLE t DROP identity` → DropColumn, `ALTER TABLE t DROP CONSTRAINT c`·`ALTER TABLE t ALTER COLUMN c DROP NOT NULL` → 없음, `EXPLAIN DELETE FROM t`·`EXPLAIN QUERY PLAN DELETE FROM t` → 없음
    - `read_statements`(표): 읽기 `SELECT 1`, `VALUES (1)`, `WITH x AS (SELECT 1) SELECT * FROM x`, `EXPLAIN QUERY PLAN DELETE FROM t`, `PRAGMA journal_mode`, `PRAGMA main.table_info(t)`, `PRAGMA integrity_check`. 쓰기 `PRAGMA journal_mode = WAL`, `PRAGMA journal_mode(WAL)`, `PRAGMA optimize`, `PRAGMA wal_checkpoint`, `REPLACE INTO t VALUES (1)`, `VACUUM`, `ATTACH 'x' AS y`
    - `nothing_lifts_read_only`: `PRAGMA query_only = OFF`, `BEGIN` → 거짓. `client_copy` → `None`
  - `ident.rs`: `sqlite_quote_identifier`(`users`→`users`, `Users`→`Users`, `a$1`→`a$1`, `order`→`"order"`, `Left`→`"Left"`, `key`→`key`, `a"b`→`"a""b"`, `한글`→`"한글"`, `1a`→`"1a"`, 빈 이름→`""`), `sqlite_preview_select`(`SELECT * FROM main."order" LIMIT 200;`), 예약어 정렬·소문자
  - `complete/tests.rs`: 키워드 정렬·대문자·147개, `[a b|`·`"a|`·`-- c|` → `Nothing`, `SELECT * FROM [Order Items] AS oi WHERE |` → 관계 `Order Items`/`oi`, `SELECT * FROM users LEFT JOIN |` → 관계 자리이고 `users`의 별칭은 없음, `same_name("users", "Users", Sqlite)` 참
  - `error.rs`: `sqlstate` 빈 글자 + 번호 1 → `near "x": syntax error (에러 1)`, 둘 다 없음 → 문구만
  - `value/order.rs`: `Int(10)` < `Float(10.5)` < `Int(11)`, `Int(1)` = `Float(1.0)`, `Float(-1.5)` < `Int(-1)`, `Int(i64::MAX)` < `Float(9223372036854775808.0)`, `Float(-inf)` < `Int(i64::MIN)`, `Int(1)` < `Float(NaN)`, `Float(1e300)` < `Decimal("1")`(그대로)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core` → `SqlDialect::Sqlite`가 없어 컴파일 실패
- [ ] **3. 구현**: 위 "만드는 것". `match dialect`는 `_` 없이 쓴다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-core`
- [ ] **5. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] **6. 단계 보고서**: `mydocs/working/task_28_stage1.md`
- [ ] **7. 커밋**: `Task #28: 1단계 - core SQLite 방언`

---

## 2단계: SQLite 드라이버

**파일** (모두 `crates/drivers/sqlite/`)

| 파일 | 맡는 것 |
|---|---|
| `src/lib.rs` | `SqliteDriver`(`Driver`), 시간 제한과 대상 모양 확인 |
| `src/open.rs` | 파일 열기: 절대 경로, 플래그, 외래 키, 잠금 대기·진행 처리기, 파일 확인, 읽기 전용 확인 |
| `src/worker.rs` | 연결 스레드: 요청 `Request`, 문장 실행, 열린 결과의 반복 |
| `src/ahead.rs` | 미리 읽은 행(`ReadAhead`). I/O 없는 순수 자료 구조 |
| `src/connection.rs` | `SqliteConnection`(`Connection`), `SqliteResultStream`(`ResultStream`) |
| `src/cancel.rs` | `SqliteCancelHandle`(`CancelHandle`), 문장 번호 |
| `src/value.rs` | 값과 열 정보 바꾸기(순수) |
| `src/catalog.rs` | 스키마 트리 조회 |
| `src/error.rs` | `rusqlite` 에러를 core 에러로 |
| `tests/` | `common/mod.rs`, `connect.rs`, `query.rs`, `streaming.rs`, `cancel.rs`, `read_only.rs`, `catalog.rs`, `keywords.rs`, `timing.rs`(측정용, `#[ignore]`) |

- 수정: 루트 `Cargo.toml`(멤버, `rusqlite`), `Cargo.lock`

**정한 인터페이스**
- `pub(crate) struct StatementId(u64)`: 문장마다 하나씩 는다. 열린 결과에 온 요청이 이 번호와 다르면 버린다.
- `pub(crate) enum Request { Execute { id, sql, reply }, NextChunk { id, limit, reply }, Close { id }, Run(Box<dyn FnOnce(&rusqlite::Connection) + Send>) }`. 카탈로그 조회는 `Run`으로 보낸다.
- `OpenResult`(결과 손잡이)를 `Execute`의 답에 실어, 버리면 `Close { id }`를 보낸다. 답을 받지 않고 버린 실행도 결과가 닫힌다.
- 취소: `cancel`은 `requested`를 세우고 `cancelled`를 마지막 문장 번호까지 올린 뒤 `interrupt`를 부른다. `execute`는 번호를 낸 뒤 `requested`가 서 있으면 그 번호도 취소로 둔다. `reset`은 `requested`만 지운다. 잠금 대기·진행 처리기와 에러 바꾸기는 `cancelled >= 지금 번호`로 본다. 그래서 `reset` 뒤에도 앞 문장의 취소가 남고 다음 문장에는 걸리지 않는다.
- `ReadAhead`: `push(row: 값들)`, `is_full() -> bool`(메모리 어림이 `READ_AHEAD_BYTES` 이상), `satisfies(limit) -> bool`, `take(limit) -> Option<ResultChunk>`.

- [ ] **1. 실패하는 테스트 작성**
  - `ahead.rs`: 행·바이트 한도에서 자른다, 적어도 1행, 다 꺼내면 `None`, `is_full`
  - `cancel.rs`: 문장 번호 규칙(시작 전 취소, `reset` 뒤 앞 문장의 취소 유지, 다음 문장은 걸리지 않음)
  - `value.rs`: 친화도 규칙 표(`INTEGER`, `BIGINT`, `VARCHAR(20)`, `DOUBLE`, `BLOB`, `DECIMAL(10,2)`, 없음)
  - `connect.rs`: `opens_existing_file`(`Transport::Local`), `missing_file_is_rejected_and_not_created`(번호 14, 파일이 생기지 않음), `directory_is_rejected`, `non_database_file_is_rejected`(26), `empty_file_is_an_empty_database`, `special_names_are_plain_files`(`:memory:`, `file:x?mode=memory`), `network_target_is_unsupported`, `foreign_keys_are_on`, `extension_loading_is_off`, `dropping_connection_closes_file`(파일 지우기), `dropping_connection_stops_running_statement`
  - `query.rs`: `values_and_columns`, `mixed_and_invalid_values_are_shown`, `korean_path_names_and_values`, `rows_affected`(INSERT 2, UPDATE 0, CREATE·ALTER·BEGIN 0), `second_statement_is_refused_and_first_not_run`, `parameters_are_unsupported`, `syntax_error_position`(`SELECT '한글', FROM t` → 글자 위치 14), `constraint_error_has_extended_code`(2067), `returning_dropped_early_is_committed`, `trigger_body_runs_as_one_statement`
  - `streaming.rs`: `chunks_follow_limits`, `finished_is_known_at_the_last_chunk`, `error_after_rows_comes_next`, `dropped_chunk_future_keeps_the_stream_usable`, `small_result_releases_lock`(1,000행만 받고 1만 행을 다 읽었을 때 다른 연결의 쓰기가 된다), `big_result_holds_lock_until_closed`, `dropped_result_releases_lock`
  - `cancel.rs`: `running_query_is_cancelled`(1초 안), `cancel_before_start_stops_the_statement`, `cancel_while_waiting_for_lock`, `cancel_does_not_stop_next_statement`(20회), `idle_cancel_is_harmless`, `open_result_is_cancelled`, `cancelled_write_rolls_back_the_transaction`, `cancelled_read_keeps_the_transaction`
  - `read_only.rs`: 수행계획서 3.7절의 거절 목록, `ATTACH`한 DB, 임시 테이블과 `VACUUM INTO`(한계로 고정), WAL DB
  - `catalog.rs`: `main` 하나, 테이블·뷰·FTS5와 그림자 테이블, 열(타입, NOT NULL, 기본 키, 생성 열), 없는 이름은 빈 목록, `search_path`, 조회 취소
  - `keywords.rs`: 내장 SQLite의 키워드가 `completion_keywords(Sqlite)`와 같고, `quote_identifier`가 낸 이름을 테이블·열·별칭으로 쓸 수 있다
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-sqlite` → 크레이트가 없어 실패
- [ ] **3. 구현**: 위 표와 인터페이스
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-driver-sqlite`, 측정용 `cargo test -p dadb-driver-sqlite --release --test timing -- --ignored --nocapture`(10만 행, 취소 시간, 1만 테이블)
- [ ] **5. 전체 확인**: 1단계와 같다
- [ ] **6. 단계 보고서**: `mydocs/working/task_28_stage2.md`
- [ ] **7. 커밋**: `Task #28: 2단계 - SQLite 드라이버`

---

## 3단계: 등록, 실제 앱 확인, 측정, 문서

**파일**
- 수정: `crates/drivers/registry/Cargo.toml`, `crates/drivers/registry/src/lib.rs`, `mydocs/tech/architecture.md`, `mydocs/tech/tech_stack.md`, `mydocs/README.md`(날짜), 필요하면 `mydocs/manual/*`

- [ ] **1. 실패하는 테스트**: `drivers_are_registered_in_order`가 `["postgres", "mysql", "sqlite"]`, `["PostgreSQL", "MySQL/MariaDB", "SQLite"]`를 기대한다
- [ ] **2. 실패 확인 → 등록 → 통과 확인**
- [ ] **3. app이 그대로인지**: `git diff main --stat -- crates/app crates/config`가 빈 출력
- [ ] **4. 실제 앱 확인**(자식 세션, [안내](../manual/child_session.md)): 새 연결 대화상자에서 SQLite 고르기와 경로 칸, 저장된 연결로 연결, 트리, 미리 보기, 1만 행 넘는 결과와 다른 프로그램의 쓰기, 한글, 취소, 위험 SQL 확인, 서버 에러 문구, 읽기 전용, 운영 표시. 화면을 찍어 본다
- [ ] **5. 한글 입력 확인**: `check_ime.ps1`을 돌리고, 파일 모양의 경로 칸에 한글 경로를 넣어 본다
- [ ] **6. 측정**: 수행계획서 6절 표. 기준 빌드(`main`)와 같은 날 번갈아 잰다. 기준을 넘으면 멈추고 보고한다
- [ ] **7. 문서**
- [ ] **8. 전체 확인, 단계 보고서(`task_28_stage3.md`), 커밋**: `Task #28: 3단계 - 등록, 확인, 측정, 문서`

---

## 마무리: 최종 검토, 최종 보고서, PR

- [ ] **1. 최종 검토**: 새 검토자에게 브랜치 전체를 맡기고 반영한다. 커밋 `Task #28: 최종 검토 반영`
- [ ] **2. 최종 보고서**: `mydocs/report/task_28_report.md`, 커밋 `Task #28: 최종 보고서`
- [ ] **3. push와 PR 생성**: PR 템플릿, `closes #28`. CI가 통과하는지 본다(실패하면 고친다)
- [ ] **4. G5 게이트에서 멈추고 머지 승인을 요청한다**
- [ ] **5. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
