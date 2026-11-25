# Task #20 구현계획서: 안전 장치

| 항목 | 값 |
|---|---|
| 이슈 | #20 |
| 브랜치 | `task/20-safety-guards` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_20.md](task_20.md) |
| 작성일 | 2026-11-25 |
| 승인 | 2026-11-25 (G2, 실행 방식: 이 세션에서 직접 실행) |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).
>
> 이 작업에는 그 예외가 적용된다. 작업지시자가 1단계 승인과 함께 "쭉 진행"을 지시했다(2026-11-25). 2단계부터 G3와 G4(최종 보고서, push, PR 생성)에서 멈추지 않고 G5(머지 승인)에서 멈춘다. 다만 범위나 규칙을 바꿔야 하거나 판정을 통과하지 못하면 그때도 멈춘다. 예: 측정 목표, 테스트 실패, 1단계 시간 기준.

**목표:** 연결별 읽기 전용(DB가 막음), 운영 표시(읽기 전용 기본값), 위험한 SQL과 실행 중인 쓰기의 실행 전 확인을 넣고 "안전 장치 없음" 안내를 뺀다.

**구성**
- 1단계: core 판별 함수. DB 없이 단위 테스트한다.
- 2단계: 읽기 전용 연결(core 약속, PostgreSQL 드라이버). Docker 통합 테스트
- 3단계: 연결 파일 형식 3(`dadb-config`). 단위 테스트
- 4~5단계: 화면(표시, 확인 창). 가짜 드라이버로 헤드리스 테스트하고 실제 앱으로 확인한다.
- 6단계: 한글 입력 확인, 측정, 문서

**도구:** Rust 1.96(stable, MSVC), gpui-kit 0.10.0, Docker 29, PowerShell 7, git, gh

## 공통 제약

- Rust stable, edition 2024. `gpui-kit = "=0.10.0"`을 올리지 않는다. **새 의존성은 넣지 않는다**(dev 포함).
- core 판별 함수는 `std`만 쓴다. I/O, 전역 상태, 할당 외의 부작용이 없다.
- **고정값**

  | 항목 | 값 |
  |---|---|
  | core 접근 방식 | `AccessMode::{ReadWrite, ReadOnly}` |
  | core 방언 | `SqlDialect::Postgres`(지금 하나) |
  | core 판정 종류 | `RiskKind::{UpdateWithoutWhere, DeleteWithoutWhere, Drop, Truncate, DropColumn, DoBlock}` |
  | 연결 표시 | `ConnectionTag::{Untagged, Production}`(`dadb-config`) |
  | 파일 칸과 값 | `access = "read-write" \| "read-only"`, `tag = "none" \| "production"`. 형식 3에서 둘 다 반드시 있다 |
  | 형식 버전 | `FORMAT_VERSION = 3`. 형식 2는 `access = "read-write"`, `tag = "none"`을 넣어 읽는다. 형식 1은 1 → 2 → 3 |
  | PostgreSQL 시작 매개변수 | `options = "-c default_transaction_read_only=on"`(읽기 전용일 때만) |
  | 연결 직후 확인 | `SHOW transaction_read_only`의 값이 `on`이 아니거나 실패하면 `ConnectError::ReadOnlyNotApplied` |
  | 측정 모드 연결 | `AccessMode::ReadWrite`, `ConnectionTag::Untagged` |

- **화면 문구** (그대로 쓴다)

  | 쓰는 곳 | 문구 |
  |---|---|
  | `ReadOnlyNotApplied` | `읽기 전용을 걸지 못했다. 연결 풀러를 거친다면 시작 매개변수(options)를 넘기도록 설정한다` |
  | 상태 줄(읽기 전용) | `연결됨: {이름} · TLS · 읽기 전용` / `연결됨: {이름} · 암호화 안 됨 · 읽기 전용`. 읽기·쓰기면 지금 그대로 |
  | 목록 표시 | 이름 앞 `운영`(위험 색 배경), 연결 대상 뒤 ` · 읽기 전용` |
  | 운영 띠 | `운영 · {이름} · 읽기 전용` / `운영 · {이름} · 쓰기 가능` |
  | 다시 연결 안내 | `다시 연결하면 반영된다` |
  | 대화상자 체크 상자 | `운영 DB`(설명 `목록과 작업 영역에 빨간색으로 보인다`), `읽기 전용`(설명 `DB가 쓰기를 거절한다. 실수를 막는 장치이고 DB 권한을 대신하지 않는다`) |
  | 읽기 전용을 푸는 문장 | `읽기 전용 연결이다. 쓰려면 연결 편집에서 읽기 전용을 끈다` |
  | 위험 확인 창 | 제목 `위험한 SQL 확인`, 첫 줄 `{이름}에서 실행한다`(운영이면 앞에 `운영` 표시), 버튼 `취소`·`실행` |
  | 판정 문구 | `WHERE 없는 UPDATE라 모든 행을 바꾼다` / `WHERE 없는 DELETE라 모든 행을 지운다` / `DROP으로 객체를 지운다` / `TRUNCATE로 모든 행을 지운다` / `열을 지운다. 열의 데이터도 사라진다` / `DO 블록 안에 UPDATE·DELETE·DROP·TRUNCATE가 있다`. 대상을 알면 뒤에 `: {대상}` |
  | 실행 중 쓰기 확인 창 | 제목 `실행 중인 쓰기`, 본문 `실행 중인 쓰기 문장을 취소한다. 자동 커밋이면 되돌려지고, 트랜잭션 안이면 트랜잭션이 중단된다`, 버튼 `계속 기다림`·`취소하고 실행`(연결을 바꿀 때 `취소하고 연결`) |
  | 삭제 확인 창 추가 줄 | `실행 중인 쓰기 문장이 취소된다` |

- **문장 미리 보기**(확인 창): 문장 앞 3줄, 줄마다 120글자. 넘치면 `…`. 제어 문자는 공백 하나로 바꾼다.
- **요소 id**
  - 대화상자: `conn-form-production`, `conn-form-read-only`(`Checkbox`)
  - 목록: `("conn-tag", index)`. 상태: 지금의 `conn-status`. 안내: `conn-reconnect-hint`. 띠: `prod-band`
  - 위험 확인 창: `risk-connection`, `("risk-line", i)`, `risk-preview`, `risk-cancel`, `risk-run`
  - 실행 중 쓰기 확인 창: `running-preview`, `running-keep`, `running-cancel`
  - 삭제 확인 창: `conn-delete-running`
  - 지울 것: `conn-notice`, `SAFETY_NOTICE`
- **GPUI Kit 대화상자는 Enter를 `Confirm`(=`on_ok`)으로 보낸다**(`gpui-base-0.10.0/src/dialog.rs` 92행 `KeyBinding::new("enter", Confirm …)`).
  - 위험 확인 창과 실행 중 쓰기 확인 창은 `on_ok`가 아무것도 하지 않고 `false`(닫지 않음)를 돌려준다.
  - 실행·취소는 `risk-run`·`running-cancel` 버튼의 `on_click`에서만 한다. `DialogAction`으로 감싸지 않는다.
  - Esc(`Cancel`)는 지금처럼 닫는다.
- **`MainView::run`은 확인 없이 보내는 길로 남긴다.** 측정 모드(`probe_query`)와 테스트 `run_all`이 쓴다. Ctrl+Enter는 5단계의 `request_run`을 거친다.
- **확인 명령**
  - 단계마다 커밋 전에 통과한다: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`(Docker 필요)
  - app을 고친 단계는 `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`도 통과한다.
  - 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령))를 실행한다.
- **커밋**: `Task #20: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 같은 커밋에 넣는다.

## 검토 시 주의할 점

1. **한국어 IME가 조합을 확정하며 넘기는 Enter, 습관처럼 다시 누르는 Ctrl+Enter.** 위험 확인 창에서 둘 다 실행하면 안 된다. Kit의 Enter 바인딩이 `on_ok`로 간다. → 5단계 `enter_and_ctrl_enter_do_not_run_risky_sql`
2. **위험한 단어가 문자열·주석·따옴표 식별자 안에만 있는 SQL.** `SELECT 'DROP TABLE x'`, `-- DELETE FROM t`, `SELECT "delete" FROM t`, `$$TRUNCATE$$`는 묻지 않아야 한다. 거짓 경보가 잦으면 습관처럼 누르게 된다. → 1단계 `safe_statements_are_not_flagged`
3. **WHERE가 서브쿼리 안에만 있거나 DML이 괄호 안에 있는 SQL.** `UPDATE t SET a = (SELECT b FROM s WHERE …)`, CTE·`COPY (…)` 안의 `DELETE`는 확인해야 한다. → 1단계 `risky_statements_are_found`
4. **둘째 확인 창에서 취소.** 실행 중인 쓰기가 있고 새 SQL도 위험할 때 둘째 창에서 [취소]를 누르면, 이전 쓰기에 취소가 가지 않아야 한다. → 5단계 `declining_second_dialog_keeps_running_write`
5. **연결된 항목의 읽기 전용이나 운영 표시를 편집으로 바꾼 경우.** 목록은 저장한 값을 보이고, 상태 줄과 띠는 연결할 때의 값을 보이며, 다시 연결 안내가 뜬다. → 4단계 `editing_connected_profile_shows_reconnect_hint`

---

## 1단계: core 판별 함수

**파일**
- 생성: core `src/sql_check/mod.rs`(공개 타입과 판정), `src/sql_check/lexer.rs`(토크나이저), `src/sql_check/tests.rs`(판정 표 테스트)
- 수정: core `src/lib.rs`
- 생성: `mydocs/working/task_20_stage1.md`

**다른 단계와 주고받는 것** (만드는 것, 모두 `dadb_core`에서 내보낸다)
- `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum SqlDialect { Postgres }`
- `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum RiskKind`: 공통 제약의 여섯 갈래
- `#[derive(Debug, Clone, PartialEq, Eq)] pub struct Risk { pub kind: RiskKind, pub statement: Range<usize>, pub target: Option<String> }`
  - `statement`: 그 문장의 첫 토큰 시작부터 마지막 토큰 끝까지의 바이트 범위(`;`는 넣지 않는다)
  - `target`: 쓴 그대로의 이름. 점으로 이은 이름과 따옴표 식별자를 그대로 둔다(`public."Orders"`). 여러 개면 첫 이름. `DropColumn`은 테이블 이름. 모르면 `None`
- `pub fn find_risks(sql: &str, dialect: SqlDialect) -> Vec<Risk>`: 문장 순서대로
- `pub fn is_read_only_sql(sql: &str, dialect: SqlDialect) -> bool`: 모든 문장이 읽기 문장이면 `true`. 빈 SQL(주석만 있어도)도 `true`
- `pub fn lifts_read_only(sql: &str, dialect: SqlDialect) -> bool`
- `lexer.rs`(`pub(crate)`)
  - `struct Token { kind: TokenKind, span: Range<usize> }`
  - `enum TokenKind { Word, QuotedIdent, Str { body: Range<usize> }, LParen, RParen, Semicolon, Comma, Dot, Other }`
  - `fn tokenize(sql: &str, dialect: SqlDialect) -> Vec<Token>`
  - `Word`는 영문자·`_`·비ASCII 문자로 시작하고 영숫자·`_`·`$`·비ASCII가 이어진다. 비교는 ASCII 대소문자 무시(`eq_ignore_ascii_case`)

**판정 방법** (테스트로 다 정해지지 않는 부분)
- 토크나이저는 수행계획서 3.1절의 "건너뛰는 것"을 따른다.
  - 블록 주석은 중첩 깊이를 센다.
  - `E'…'`·`e'…'`만 `\` 이스케이프를 받는다.
  - 달러 따옴표 태그는 `$`, 또는 `$` + 식별자 + `$`다. 숫자 매개변수 `$1`은 `Other`다.
  - 닫히지 않은 문자열·주석·따옴표 식별자·달러 따옴표는 입력 끝까지 한 토큰이다.
- 최상위(깊이 0) `Semicolon`으로 문장을 나눈다. 빈 문장은 버린다.
- **문장 시작점**: 아래 위치마다 규칙을 적용한다. 범위는 같은 깊이가 끝나는 곳(짝이 맞는 `)` 또는 문장 끝)까지다.
  - 문장의 첫 토큰
  - 첫 단어가 `(`인 괄호 묶음의 첫 토큰(CTE 본문, `COPY (…)`, 서브쿼리)
  - `PREPARE 이름 [ ( … ) ] AS` 뒤
  - `EXPLAIN` 뒤 옵션에 `ANALYZE`가 있을 때 그 뒤 문장. 옵션은 `ANALYZE`·`VERBOSE` 단어나 `( … )` 묶음이다.
  - `WITH [RECURSIVE]` 뒤의 본문 문장: CTE 목록 다음, 깊이 0에서 `)` 바로 뒤에 처음 나오는 `SELECT`·`INSERT`·`UPDATE`·`DELETE`·`MERGE`·`VALUES`·`TABLE`
- **규칙**: 시작 단어가
  - `UPDATE`·`DELETE`이고, 범위 안 같은 깊이에 `WHERE`가 없으면 그 판정이다.
  - `DROP`이면 `Drop`, `TRUNCATE`이면 `Truncate`다.
  - `ALTER TABLE`이고 같은 깊이의 `DROP` 뒤 단어가 `COLUMN`이거나, `CONSTRAINT`·`DEFAULT`·`NOT`·`IDENTITY`·`EXPRESSION`이 아닌 이름이면 `DropColumn`이다.
  - `DO`이면 본문 문자열(`Str`의 `body`)을 다시 토큰으로 나눠, `Word` 가운데 `UPDATE`·`DELETE`·`DROP`·`TRUNCATE`가 있으면 `DoBlock`이다.
- **읽기 문장**: 문장의 실제 시작 단어(`WITH` 본문 포함)가 다음 가운데 하나이고, 시작점 괄호 묶음 어디에도 `INSERT`·`UPDATE`·`DELETE`·`MERGE`가 시작 단어로 없을 때다.
  - 깊이 0에 `INTO`가 없는 `SELECT`
  - `VALUES`, `TABLE`, `SHOW`
  - `ANALYZE` 없는 `EXPLAIN`
- **읽기 전용을 푸는 문장**: 다음 가운데 하나면 `true`다.
  - 문장 첫 단어가 `SHOW`가 아니고, `Word`·`QuotedIdent`·`Str` 본문 가운데 하나에 `transaction_read_only`(대소문자 무시)가 들어 있다.
  - `READ` 바로 다음 토큰이 `WRITE`인 `Word`다.

- [ ] **1. 실패하는 테스트 작성**(`sql_check/tests.rs`, `lexer.rs` 단위 테스트)
  - `lexer_skips_comments_and_strings`: `SELECT /* a /* b */ c */ 'it''s' -- x\n "q""d" $t$ x $ y $t$ E'a\'b' $1;`의 토큰 종류가 차례로 `Word`, `Str`, `QuotedIdent`, `Str`, `Str`, `Other`, `Semicolon`이다.
  - `unclosed_literal_runs_to_end`: `DELETE FROM t RETURNING 'a\'b`는 `DeleteWithoutWhere` 하나. `SELECT 1 /* x`는 판정이 없다.
  - `risky_statements_are_found`: (SQL, 종류 목록) 표
    - `UPDATE t SET a = 1` → `[UpdateWithoutWhere]`
    - `update t set a = (select b from s where s.id = 1)` → `[UpdateWithoutWhere]`
    - `DELETE FROM t`, `DELETE FROM t USING s` → `[DeleteWithoutWhere]`
    - `WITH x AS (UPDATE t SET a = 1 RETURNING *) SELECT * FROM x` → `[UpdateWithoutWhere]`
    - `WITH x AS (SELECT 1) DELETE FROM t` → `[DeleteWithoutWhere]`
    - `COPY (DELETE FROM t RETURNING *) TO STDOUT` → `[DeleteWithoutWhere]`
    - `PREPARE p AS DELETE FROM t` → `[DeleteWithoutWhere]`
    - `EXPLAIN ANALYZE DELETE FROM t`, `EXPLAIN (ANALYZE, BUFFERS) DELETE FROM t` → `[DeleteWithoutWhere]`
    - `DROP TABLE t`, `drop schema s cascade`, `DROP DATABASE d`, `DROP INDEX i` → `[Drop]`
    - `TRUNCATE t`, `TRUNCATE TABLE ONLY t1, t2` → `[Truncate]`
    - `ALTER TABLE t DROP COLUMN c`, `ALTER TABLE t DROP c`, `ALTER TABLE IF EXISTS t DROP COLUMN IF EXISTS c` → `[DropColumn]`
    - `DO $$ BEGIN DELETE FROM t; END $$` → `[DoBlock]`
    - `SELECT 1; DELETE FROM t; DROP TABLE u` → `[DeleteWithoutWhere, Drop]`
  - `safe_statements_are_not_flagged`: 판정이 비어 있다.
    - `UPDATE t SET a = 1 WHERE id = 1`, `DELETE FROM t WHERE CURRENT OF c`
    - `INSERT INTO t VALUES (1) ON CONFLICT (id) DO UPDATE SET a = 2`
    - `SELECT * FROM t FOR UPDATE`, `GRANT UPDATE ON t TO u`
    - `CREATE TRIGGER g BEFORE DELETE ON t FOR EACH ROW EXECUTE FUNCTION f()`
    - `CREATE FUNCTION f() RETURNS void AS $$ DELETE FROM t $$ LANGUAGE sql`
    - `EXPLAIN DELETE FROM t`
    - `ALTER TABLE t DROP CONSTRAINT c`, `ALTER TABLE t ALTER COLUMN c DROP DEFAULT`, `ALTER TABLE t ALTER COLUMN c DROP NOT NULL`, `ALTER TABLE t ADD COLUMN c int`
    - `SELECT 'DROP TABLE x'`, `-- DELETE FROM t`, `SELECT "delete" FROM t`, `SELECT $$TRUNCATE$$`
    - `MERGE INTO t USING s ON t.id = s.id WHEN MATCHED THEN DELETE`(수행계획서 3.1절 한계)
    - `DO $$ BEGIN RAISE NOTICE 'x'; END $$`, 빈 문자열
  - `targets_are_named`
    - `DELETE FROM public."Orders"` → `public."Orders"`
    - `UPDATE ONLY t SET a = 1` → `t`
    - `TRUNCATE TABLE ONLY t1, t2` → `t1`
    - `DROP TABLE IF EXISTS 주문` → `주문`
    - `ALTER TABLE IF EXISTS t DROP COLUMN c` → `t`
    - `DO $$ … $$` → `None`
  - `statement_ranges_point_at_the_statement`: `SELECT ';'; DELETE FROM t ; SELECT $$;$$`의 판정 범위가 `DELETE FROM t`를 가리킨다.
  - `read_statements_are_recognized`
    - `true`: `SELECT 1`, `select * from t for update`, `WITH x AS (SELECT 1) SELECT * FROM x`, `VALUES (1)`, `TABLE t`, `SHOW search_path`, `EXPLAIN DELETE FROM t`, `""`, `-- 주석만`, `SELECT f()`
    - `false`: `SELECT * INTO t2 FROM t`, `EXPLAIN ANALYZE DELETE FROM t WHERE id = 1`, `WITH d AS (DELETE FROM t WHERE id = 1 RETURNING *) SELECT * FROM d`, `UPDATE t SET a = 1 WHERE id = 1`, `INSERT INTO t VALUES (1)`, `CALL p()`, `fake sleep`, `SELECT 1; DELETE FROM t WHERE id = 1`
  - `read_only_lifting_is_recognized`
    - `true`
      - `SET default_transaction_read_only = off`, `set DEFAULT_TRANSACTION_READ_ONLY to false`, `SET transaction_read_only = off`
      - `SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE`
      - `BEGIN READ WRITE`, `START TRANSACTION ISOLATION LEVEL SERIALIZABLE, READ WRITE`
      - `SELECT set_config('default_transaction_read_only', 'off', false)`
    - `false`: `SHOW transaction_read_only`, `SELECT 1`, `BEGIN`, `BEGIN READ ONLY`, `SELECT 1 -- READ WRITE`
  - `one_megabyte_is_linear`(`#[ignore = "시간 측정용. release에서 손으로 돌린다"]`): `UPDATE t SET a = 'x;y' WHERE id = 1;\n`을 1 MB가 되도록 이어 붙인다. `find_risks`가 비어 있고 걸린 시간이 100 ms 안이다. 걸린 시간은 단언 실패 문구에 넣는다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core sql_check`. 컴파일 에러(없는 모듈·함수)로 실패한다.
- [ ] **3. 구현**: 위 "만드는 것"과 "판정 방법"대로 한다. 공개 항목에는 문서 주석을 단다(`missing_docs`). 한계(함수 안의 쓰기, `MERGE`, `standard_conforming_strings = off`)를 모듈 주석에 적는다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-core`
- [ ] **5. 시간 측정**: `cargo test -p dadb-core --release one_megabyte_is_linear -- --ignored`. 3회 값을 단계 보고서에 적는다. 100 ms를 넘으면 멈추고 보고한다.
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령
- [ ] **7. 단계 보고서**: `mydocs/working/task_20_stage1.md`
- [ ] **8. 커밋**: `Task #20: 1단계 - core 위험한 SQL 판별`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 2단계: 읽기 전용 연결

**파일**
- 수정: core `src/connection.rs`, `src/error.rs`, `src/driver.rs`, `src/lib.rs`
- 수정: 드라이버 `src/lib.rs`
- 생성: 드라이버 `tests/read_only.rs`
- 수정: 드라이버 `tests/common/mod.rs`(`config_for`에 `access: AccessMode::ReadWrite`)
- 수정: config `src/profile.rs`(`config()`는 이 단계에서 `AccessMode::ReadWrite`. 3단계에서 프로필 값으로 바꾼다)
- 수정: app `src/session.rs`, `src/fake_driver.rs`, `src/probe_connect.rs`, `src/connection_panel.rs`(`connect_error_text`), 테스트의 `ConnectionConfig`
- 생성: `mydocs/working/task_20_stage2.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 1단계 `SqlDialect`
- 만드는 것
  - core `connection.rs`
    - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum AccessMode { ReadWrite, ReadOnly }`
    - `ConnectionConfig`에 `pub access: AccessMode`
  - core `error.rs`: `ConnectError::ReadOnlyNotApplied`, `#[error("읽기 전용을 걸지 못했습니다")]`
  - core `driver.rs`
    - `Driver`에 `fn dialect(&self) -> SqlDialect;`
    - `Driver::connect` 문서 주석에 약속을 적는다: `ReadOnly`면 DB가 쓰기를 거절하게 걸고, 확인하지 못하면 `ReadOnlyNotApplied`
  - 드라이버 `lib.rs`
    - `dialect()`는 `SqlDialect::Postgres`
    - `ReadOnly`면 `pg_config.options("-c default_transaction_read_only=on")`
    - 연결한 뒤 `client.simple_query("SHOW transaction_read_only")`의 첫 행 값이 `on`인지 본다. 아니거나 실패하면 `ConnectError::ReadOnlyNotApplied`
    - 확인 쿼리는 `CONNECT_TIMEOUT`을 거는 같은 `timeout` 안에 넣는다. `ReadWrite`면 쿼리를 보내지 않는다.
  - app `session.rs`
    - `Session::dialect(&self) -> SqlDialect`, `Session::access(&self) -> AccessMode`
    - `session::connect`가 `driver.dialect()`와 `config.access`를 받아 둔다.
  - app `fake_driver.rs`
    - `FakeState.last_access: Mutex<Option<AccessMode>>`
    - `dialect()`는 `Postgres`

- [ ] **1. 실패하는 테스트 작성**
  - `tests/read_only.rs`(Docker). 표와 시퀀스는 관찰용 연결(`common::observer`, 읽기·쓰기)로 먼저 만든다.
    - `read_only_refuses_writes`
      - `ReadOnly`로 연결한다.
      - `INSERT`, `UPDATE … WHERE true`, `DELETE … WHERE true`, `CREATE TABLE u (a int)`, `SELECT nextval('s')`가 모두 `QueryError::Server`이고 SQLSTATE가 `25006`이다.
      - `SELECT count(*) FROM t`는 된다.
    - `read_only_survives_reset_all_and_discard_all`: `RESET ALL`과 `DISCARD ALL`을 각각 실행한 뒤에도 `INSERT`가 `25006`이다.
    - `read_write_connection_is_unchanged`: `ReadWrite`로 `INSERT`가 된다.
    - `read_only_fails_through_pooler_that_ignores_options`
      - PgBouncer를 `ignore_startup_parameters = options`로 PostgreSQL 앞에 둔다. 이미지 태그를 고정하고 같은 Docker 네트워크에 띄운다.
      - 그곳에 `ReadOnly`로 연결하면 `Err(ConnectError::ReadOnlyNotApplied)`다.
      - 1시간 안에 컨테이너 구성이 안 되면 이 테스트를 빼고 6단계 실제 앱 확인으로 옮긴다. 보고서에 적는다.
  - app `session.rs`: `session_keeps_dialect_and_access`. 가짜 드라이버로 `ReadOnly` 연결 → `Session::access()`가 `ReadOnly`, `dialect()`가 `Postgres`, `FakeState.last_access`가 `ReadOnly`
  - app `connection_panel.rs`: `connect_error_texts`에 `ReadOnlyNotApplied` 문구(공통 제약)를 더한다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-postgres --test read_only`, `cargo test -p dadb-app session`. 컴파일 에러로 실패한다.
- [ ] **3. 구현**: 위 "만드는 것"대로 한다.
  - `ConnectionConfig`를 만드는 곳은 모두 `access`를 채운다. 컴파일 에러가 알려 준다.
  - `connect_error_text`는 새 갈래를 `_` 없이 다룬다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 전체 확인**: 공통 제약의 확인 명령
- [ ] **6. 단계 보고서**: `mydocs/working/task_20_stage2.md`. PgBouncer 테스트가 어떻게 됐는지 적는다.
- [ ] **7. 커밋**: `Task #20: 2단계 - 읽기 전용 연결`
- [ ] **8. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 3단계: 연결 파일 형식 3

**파일**
- 수정: config `src/profile.rs`, `src/file.rs`, `src/lib.rs`
- 수정: `scripts/fixtures/measure_connections.toml`(형식 3, 모두 `access = "read-write"`, `tag = "none"`)
- 수정: app `src/connection_dialog.rs`(값을 넘기기만 한다. 아래 3번)
- 생성: `mydocs/working/task_20_stage3.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 2단계 `AccessMode`
- 만드는 것
  - `profile.rs`
    - `#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)] pub enum ConnectionTag { #[serde(rename = "none")] Untagged, #[serde(rename = "production")] Production }`
    - `ConnectionProfile`에 `pub access: AccessMode`, `pub tag: ConnectionTag`
    - `ProfileInput`에 `pub access: AccessMode`, `pub tag: ConnectionTag`
    - `build_profile`은 두 값을 그대로 옮긴다.
    - `config()`는 `access: self.access`
  - `file.rs`
    - `FORMAT_VERSION = 3`
    - `ProfileRecord`에 `access: AccessValue`, `tag: ConnectionTag`
      - `AccessValue`는 파일 전용 enum이다(`#[serde(rename_all = "kebab-case")] enum AccessValue { ReadWrite, ReadOnly }`, `AccessMode`와 서로 바꾼다).
      - core에는 serde를 넣지 않는다.
    - `fn upgrade_v2(table: &mut toml::Table) -> Result<(), LoadError>`
      - 연결마다 `access`나 `tag`가 이미 있으면 `Format`(`{number}번째 연결: version 2 파일에는 access, tag 칸이 없다`)
      - 없으면 `access = "read-write"`, `tag = "none"`을 넣는다.
    - `parse_connections`: `version`이 1이면 `upgrade_v1` 다음 `upgrade_v2`, 2이면 `upgrade_v2`

- [ ] **1. 실패하는 테스트 작성**
  - `profile.rs`: `build_profile_keeps_access_and_tag`(두 값 × 두 값이 프로필로 가고, `config().access`가 같다)
  - `file.rs`
    - `round_trip_keeps_access_and_tag`: 네 조합
    - `version_2_file_becomes_read_write_untagged`: 지금 `ONE_PROFILE_V2`를 읽으면 `ReadWrite`, `Untagged`. 다시 쓰면 `version = 3`, `access = "read-write"`, `tag = "none"`
    - `version_1_file_becomes_version_3`: `ONE_PROFILE`(형식 1) → `Disable`, `ReadWrite`, `Untagged`
    - `missing_access_or_tag_is_refused`, `unknown_access_value_is_refused`(`access = "rw"`): 형식 3. `Format`
    - `version_2_with_access_field_is_refused` → `Format`
    - 기존 테스트를 고친다
      - `rendered_file_starts_with_notice_and_version`: `version = 3`
      - `newer_version_is_refused`: `version = 4`
      - `read_only = true`를 모르는 칸으로 거절하는 테스트는 그대로 통과해야 한다.
      - `measurement_fixture_is_readable`: 고친 예시 파일로 통과
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-config`. 컴파일 에러로 실패한다.
- [ ] **3. 구현**: 위 "만드는 것"대로 한다.
  - app `ConnectionForm`은 이 단계에서 값을 그대로 넘기기만 한다. 화면은 4단계에서 한다.
    - 편집이면 프로필의 `access`·`tag`를 들고 있다가 `input()`에 넣는다.
    - 새 연결이면 `ReadWrite`·`Untagged`를 넣는다.
  - 그래서 중간 커밋에서 편집해도 저장된 값이 바뀌지 않는다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 전체 확인**: 공통 제약의 확인 명령
- [ ] **6. 단계 보고서**: `mydocs/working/task_20_stage3.md`
- [ ] **7. 커밋**: `Task #20: 3단계 - 연결 파일 형식 3`
- [ ] **8. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 4단계: 표시

**파일**
- 수정: app `src/connection_dialog.rs`, `src/connection_panel.rs`, `src/main_view.rs`
- 생성: `mydocs/working/task_20_stage4.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 2단계 `Session::access`, 3단계 `ConnectionTag`, `ProfileInput.access`·`tag`
- 만드는 것
  - `ConnectionForm`
    - 칸 `access: AccessMode`, `tag: ConnectionTag`. 체크 상자 두 개(공통 제약의 id·문구)를 DB 칸 아래에 둔다(수행계획서 3.7절).
    - `운영 DB`를 켜면 `access = ReadOnly`로 바꾼다. 끄면 `access`는 그대로 둔다.
    - 테스트용(`#[cfg(test)]`): `fn set_production(&mut self, on: bool, window, cx)`, `fn set_read_only(&mut self, on: bool, window, cx)`, `fn read_only_checked(&self) -> bool`
  - `ConnectionStatus::Connected { name: String, transport: Transport, access: AccessMode, tag: ConnectionTag }`
    - `start_connect`에 `tag: ConnectionTag` 인자를 더한다. 저장된 연결은 프로필의 값, 측정 모드는 `Untagged`
    - `access`는 `Session::access()`
  - `status_text`: 공통 제약의 상태 줄 문구
  - `pub fn needs_reconnect(profile: &ConnectionProfile, status: &ConnectionStatus) -> bool`(`connection_panel.rs`, 순수 함수): `Connected`인데 `access`나 `tag`가 프로필과 다르면 `true`
  - 패널
    - 목록 항목에 운영 표시와 ` · 읽기 전용`을 붙인다.
    - 활성 항목이 `needs_reconnect`면 상태 줄 아래에 `conn-reconnect-hint`를 보인다.
    - `SAFETY_NOTICE`와 `conn-notice`를 지운다.
  - `MainView::render`: `Connected { tag: Production, .. }`이면 에디터 위에 `prod-band`(테마 `danger` 배경, `danger_foreground` 글자)를 둔다.

- [ ] **1. 실패하는 테스트 작성**
  - `connection_panel.rs` 단위 테스트
    - `status_texts`에 읽기 전용 두 줄을 더한다.
    - `needs_reconnect_compares_access_and_tag`: 같으면 `false`, `access`나 `tag` 하나만 달라도 `true`, `Connected`가 아니면 `false`
  - `main_view.rs` 헤드리스 테스트
    - `production_turns_on_read_only_in_dialog`: 새 연결에서 `운영 DB`를 켜면 `읽기 전용`이 켜진다. `읽기 전용`을 끄고 저장하면 `ReadWrite`·`Production`으로 저장된다. 편집 대화상자를 다시 열면 그대로다.
    - `turning_off_production_keeps_read_only`
    - `saved_access_reaches_driver`: `읽기 전용`으로 저장하고 연결 → `FakeState.last_access == Some(ReadOnly)`
    - `list_shows_production_and_read_only`: `("conn-tag", 0)`이 있고 연결 대상 줄이 ` · 읽기 전용`으로 끝난다. 표시 없는 연결에는 `conn-tag`가 없다.
    - `production_band_shows_only_while_connected_to_production`: 운영 연결에 연결하면 `prod-band`의 문구가 `운영 · {이름} · 읽기 전용`, 운영 + 읽기·쓰기면 `· 쓰기 가능`, 표시 없는 연결과 연결 안 됨에는 띠가 없다.
    - `status_shows_read_only`: 상태 줄이 `연결됨: {이름} · 암호화 안 됨 · 읽기 전용`(가짜 드라이버, `Disable`)
    - `editing_connected_profile_shows_reconnect_hint`(검토 5번): 연결된 읽기 전용 항목을 편집해 읽기 전용을 끈다. 목록은 바로 바뀌고, 상태 줄은 `· 읽기 전용` 그대로이며, `conn-reconnect-hint`가 보인다. 다시 연결하면 안내가 사라진다.
    - `window_shows_safety_notice`를 지우고 `window_has_no_safety_notice`로 바꾼다: `conn-notice`가 없다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app`. 컴파일 에러나 단언으로 실패한다.
- [ ] **3. 구현**: 위 "만드는 것"대로 한다. 대화상자 너비가 모자라면 넓힌다(지금 480px).
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 실제 앱 확인**(로컬 Docker `postgres:18-alpine`)
  - 운영 + 읽기 전용 연결에 연결해 목록, 상태 줄, 띠를 캡처한다(`target/measure/`).
  - `INSERT`가 서버 문구(`cannot execute INSERT in a read-only transaction`)로 실패하는 것을 본다.
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령(frame-probe clippy 포함)
- [ ] **7. 단계 보고서**: `mydocs/working/task_20_stage4.md`
- [ ] **8. 커밋**: `Task #20: 4단계 - 운영·읽기 전용 표시`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 5단계: 실행 전 확인

**파일**
- 생성: app `src/run_guard.rs`(순수 함수), `src/confirm_dialog.rs`(위험 확인 창, 실행 중 쓰기 확인 창)
- 수정: app `src/main.rs`(모듈), `src/main_view.rs`, `src/result_panel.rs`, `src/query_state.rs`, `src/connection_dialog.rs`(삭제 확인 창), `src/fake_driver.rs`
- 생성: `mydocs/working/task_20_stage5.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 1단계 `find_risks`, `is_read_only_sql`, `lifts_read_only`, `Risk`, `RiskKind`. 2단계 `Session::dialect`·`access`. 4단계 `ConnectionStatus::Connected`의 `name`·`tag`
- 만드는 것
  - `run_guard.rs`
    - `pub enum RunCheck { Go, Blocked, Ask { running_write: Option<String>, risks: Vec<RiskLine> } }`
    - `pub struct RiskLine { pub text: String, pub preview: String }`
    - `pub fn check_run(sql: &str, dialect: SqlDialect, access: AccessMode, running: Option<&str>) -> RunCheck`
      - `ReadOnly`: `lifts_read_only`면 `Blocked`, 아니면 `Go`. 확인 창은 띄우지 않는다.
      - `ReadWrite`: `running_write`는 `running`이 읽기 문장이 아닐 때 그 미리 보기다. `risks`는 `find_risks`. 둘 다 없으면 `Go`
    - `pub fn running_write(dialect: SqlDialect, access: AccessMode, running: Option<&str>) -> Option<String>`: 연결을 바꾸거나 지울 때 쓴다.
    - `pub fn risk_text(risk: &Risk) -> String`: 공통 제약의 판정 문구
    - `pub fn statement_preview(sql: &str) -> String`: 공통 제약의 미리 보기 규칙
  - `confirm_dialog.rs`
    - `pub fn open_risk_confirm(window, cx, connection: &str, tag: ConnectionTag, lines: &[RiskLine], on_run: OnConfirm)`
    - `pub fn open_running_write_confirm(window, cx, preview: &str, action: RunningAction, on_cancel_running: OnConfirm)`
    - `pub enum RunningAction { Run, Connect }`: 버튼 문구 `취소하고 실행`/`취소하고 연결`
    - 둘 다 공통 제약의 Enter 규칙을 따른다. 처음 포커스는 `risk-cancel`·`running-keep`
  - `open_delete_confirm`에 `running_write: bool` 인자를 더한다. `true`면 `conn-delete-running` 줄을 보인다.
  - `QueryState::ReadOnlyBlocked`: 상태 문구는 공통 제약의 "읽기 전용을 푸는 문장". `active_run`·`can_cancel`은 `None`·`false`
  - `ResultPanel::show_read_only_blocked(&mut self, cx)`
  - `MainView`
    - `fn request_run(&mut self, sql: String, window: &mut Window, cx: &mut Context<Self>)`: 에디터의 `RunRequested` 구독을 `subscribe_in`으로 바꿔 이 함수를 부른다.
      - 연결이 없으면 `show_not_connected`
      - `check_run`에 따라: `Go`면 `run`, `Blocked`면 `show_read_only_blocked`
      - `Ask`면 실행 중 쓰기 확인 창 → 위험 확인 창 순서로 띄우고, 마지막 확인에서만 `run`을 부른다(검토 4번).
    - `fn running_sql(&self, cx: &App) -> Option<&str>`: 결과 패널 상태가 `can_cancel()`이면 `last_run`의 SQL
    - `connect_saved`의 맨 앞(비밀번호를 얻기 전)에서 `running_write`가 있으면 `open_running_write_confirm(.., RunningAction::Connect, ..)`. 확인하면 지금의 연결 흐름을 이어 간다.
    - `confirm_delete`는 연결된 항목이고 `running_write`가 있으면 `running_write: true`로 삭제 확인 창을 연다.
  - `fake_driver.rs`(모듈 주석의 표에 더한다)
    - `FakeState.executed: Mutex<Vec<String>>`: `execute`가 받은 SQL을 모두 기록한다.
    - 앞의 `select `(대소문자 무시)를 떼고 지금 규칙으로 처리한다. `select fake sleep`은 `fake sleep`과 같다(읽기 문장으로 분류되는 잠자기).
    - `update fake sleep where true`: 취소될 때까지 기다린다(쓰기 문장으로 분류되는 잠자기).
    - 첫 단어가 `insert`·`update`·`delete`·`drop`·`truncate`·`alter`·`create`·`set`·`begin`·`start`이면 `Command { rows_affected: Some(1) }`. 읽기 전용 연결이면 대신 서버 에러 `25006`(`cannot execute {첫 단어 대문자} in a read-only transaction`)

- [ ] **1. 실패하는 테스트 작성**
  - `run_guard.rs` 단위 테스트
    - `check_run_follows_the_rules`: (SQL, 접근 방식, 실행 중 SQL) → 결과 표
      - `SELECT 1`, `ReadWrite`, 없음 → `Go`
      - `DELETE FROM t`, `ReadWrite`, 없음 → `Ask { running_write: None, risks: 1개 }`
      - `SELECT 1`, `ReadWrite`, `UPDATE t SET a = 1 WHERE id = 1` → `Ask { running_write: Some(..), risks: [] }`
      - `SELECT 1`, `ReadWrite`, `SELECT pg_sleep(9)` → `Go`
      - `DELETE FROM t`, `ReadOnly`, 없음 → `Go`
      - `BEGIN READ WRITE`, `ReadOnly`, 없음 → `Blocked`
      - `BEGIN READ WRITE`, `ReadWrite`, 없음 → `Go`
    - `risk_texts`: 여섯 종류 × 대상 있음·없음이 공통 제약 문구와 같다.
    - `statement_preview_limits_lines_and_width`: 5줄 → 3줄 + `…`, 200글자 줄 → 120글자 + `…`, 탭·제어 문자 → 공백, 한글을 글자 단위로 자른다.
  - `main_view.rs` 헤드리스 테스트
    - `risky_sql_asks_before_running`: 연결 후 `DELETE FROM orders` + Ctrl+Enter → 위험 확인 창이 뜨고 `executed`가 비어 있다. `("risk-line", 0)`이 `WHERE 없는 DELETE라 모든 행을 지운다: orders`다. `risk-cancel` → 창이 닫히고 여전히 비어 있다. 다시 Ctrl+Enter → `risk-run` → `executed == ["DELETE FROM orders"]`, 상태 `CommandDone`
    - `enter_and_ctrl_enter_do_not_run_risky_sql`(검토 1번): 창이 뜬 상태에서 `enter`, `ctrl-enter`를 누른다 → 창이 열려 있고 `executed`가 비어 있다.
    - `risk_dialog_shows_production_connection`: 운영 연결에서 `risk-connection`이 `{이름}에서 실행한다`이고 운영 표시가 있다.
    - `read_only_connection_runs_risky_sql_without_asking`: 읽기 전용 연결에서 `DELETE FROM orders` → 창 없이 보내고, 상태가 `오류: cannot execute DELETE in a read-only transaction …`
    - `read_only_lifting_is_blocked`: 읽기 전용 연결에서 `SET default_transaction_read_only = off` → 보내지 않고(`executed` 비어 있음) 상태가 공통 제약 문구다.
    - `rerun_during_write_asks_first`: `update fake sleep where true` 실행 중 `select fake rows 10` → 실행 중 쓰기 확인 창이 뜬다. `running-keep` → 이전 실행이 `Running`이고 `cancels == 0`. 다시 → `running-cancel` → `cancels == 1`, 결과 10행
    - `rerun_during_read_does_not_ask`: `select fake sleep` 실행 중 `select fake rows 10` → 창 없이 바로 다시 실행한다(지금 동작).
    - `declining_second_dialog_keeps_running_write`(검토 4번): `update fake sleep where true` 실행 중 `DELETE FROM orders` → 첫 창 `running-cancel` → 위험 확인 창 → `risk-cancel` → `cancels == 0`, 이전 실행이 `Running`, `executed`에 `DELETE`가 없다.
    - `switching_connection_during_write_asks_before_password`: 쓰기 실행 중 "연결할 때 묻기" 항목에 연결 → 비밀번호 창보다 실행 중 쓰기 확인 창이 먼저 뜬다. `running-keep` → 비밀번호 창이 뜨지 않고 지금 연결이 그대로다.
    - `delete_during_write_mentions_cancel`: 쓰기 실행 중 연결된 항목 삭제 → 삭제 확인 창에 `conn-delete-running`이 있다. 창은 하나다.
  - 기존 테스트 손질
    - `fake sleep`, `fake rows N`은 판별 함수에서 쓰기 문장으로 분류된다(첫 단어가 `fake`).
    - 그래서 실행 중(취소 버튼이 보이는 상태)에 다시 실행하거나 연결을 바꾸는 기존 테스트는 실행 중인 SQL을 `select fake sleep`, `select fake rows N`으로 바꾼다. 예: `rerun_cancels_previous_and_shows_new_result`, `start_sleep`
    - 이 손질로 설명되지 않는 기존 테스트 실패가 나오면 멈추고 원인을 본다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app`. 컴파일 에러나 단언으로 실패한다.
- [ ] **3. 구현**: 위 "만드는 것"대로 한다.
  - `request_run`의 창 순서는 수행계획서 3.5절대로 한다.
  - 창은 한 번에 하나만 띄운다. 다음 창은 앞 창의 버튼 처리 안에서 연다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 실제 앱 확인**(로컬 Docker)
  - 읽기·쓰기 연결에서 `DELETE FROM t`를 실행해 창을 본다. Enter와 Ctrl+Enter로 실행되지 않는 것을 확인하고 캡처한다.
  - 운영 표시 + 읽기·쓰기 연결에서도 같은 창이 운영 표시와 함께 뜬다.
  - `UPDATE t SET a = a WHERE pg_sleep(30) IS NOT NULL` 실행 중 다시 실행하면 실행 중 쓰기 확인 창이 뜬다.
  - 자주 쓰는 SQL(서브쿼리, CTE, 주석이 많은 SQL)에서 거짓 경보가 나오면 보고서에 적고 1단계 규칙을 고친다.
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령(frame-probe clippy 포함)
- [ ] **7. 단계 보고서**: `mydocs/working/task_20_stage5.md`
- [ ] **8. 커밋**: `Task #20: 5단계 - 실행 전 확인`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 6단계: 확인·측정·문서

**파일**
- 수정: `scripts/check_ime.ps1`(필요할 때만)
- 수정: `mydocs/tech/architecture.md`, `mydocs/manual/perf_measurement.md`, `mydocs/manual/ime_checklist.md`(바뀐 것이 있을 때), `mydocs/manual/rust_style.md`(위험 SQL 판별 항목에 모듈 경로)
- 생성: `mydocs/working/task_20_stage6.md`

- [ ] **1. 한글 입력**
  - `cargo build --release -p dadb-app` 뒤 `pwsh scripts/check_ime.ps1`. 모든 대상이 통과한다.
  - 대화상자에 체크 상자가 생겨 Tab 순서나 창을 여는 방법이 바뀌었으면 스크립트를 고친다.
- [ ] **2. 측정**(release, [성능 측정](../manual/perf_measurement.md) 2절 조건)

  | 지표 | 명령 | 기준(#19 최종 보고서) |
  |---|---|---|
  | 콜드 스타트 | `measure_startup.ps1` 10회 | 185.5 ms |
  | 대기 메모리 | `measure_memory.ps1 -Connect … -Container dadb-measure` 5회 | 105.7 MB |
  | 쿼리 취소 | `check_cancel.ps1` 5회 | 다음 프레임 17 ms, 서버 1초 안, 연결 유지 |
  | 실행 파일 크기 | – | 43,421,696 B |

  - 스크롤은 재지 않는다(수행계획서 7절, 작업지시자 결정). 이유를 보고서에 적는다.
  - 목표(CLAUDE.md 3절)를 넘거나 콜드 스타트·메모리가 기준보다 10% 넘게 늘면 멈추고 보고한다.
- [ ] **3. 실제 앱 확인(남은 것)**: 2단계에서 PgBouncer 테스트를 뺐다면 여기서 손으로 확인한다. 명령과 결과를 보고서에 적는다.
- [ ] **4. 문서**
  - 아키텍처
    - Driver trait 절: `Driver::dialect`, `ConnectionConfig.access`, `ConnectError::ReadOnlyNotApplied`, 드라이버 약속
    - 새 절 "안전 장치": 판별 규칙과 한계, 읽기 전용을 거는 방법과 이유, 확인 창 흐름과 순서, 운영 표시. 수행계획서 링크
    - 연결 저장 절: 형식 3과 이전 규칙
  - 성능 측정: 1절의 "이 앱에는 아직 안전 장치가 없다"를 "측정 연결은 읽기·쓰기이고 운영 표시가 없다"로 바꾼다.
  - IME 체크리스트: 대화상자에서 바뀐 것
  - rust_style.md: 위험 SQL 판별 항목에 `dadb_core::sql_check` 경로
  - 각 문서의 `last_verified`를 고친다. C1~C4.
- [ ] **5. #22 이슈**: `gh issue comment 22`. 내용은 수행계획서 5절의 "#22와 이어진다"다. 여러 문장을 실행하게 되면 판별은 실제로 보낼 문장에만 해야 하고, `Risk.statement` 범위를 쓰면 된다는 것. 수행계획서 링크를 붙인다.
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령
- [ ] **7. 단계 보고서**: `mydocs/working/task_20_stage6.md`(측정값 표, 기기 사양)
- [ ] **8. 커밋**: `Task #20: 6단계 - 확인·측정·문서`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 브랜치 전체를 새 리뷰어(서브에이전트)가 읽는다. 나온 지적은 반영하거나 반영하지 않은 이유를 적는다. 반영하면 `Task #20: 최종 검토 반영`으로 커밋한다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_20_report.md`. 남은 일에 후속 이슈 제안(커밋하지 않은 트랜잭션이 있을 때 다시 연결 확인)을 적는다.
- [ ] **3. 커밋**: `Task #20: 최종 보고서`
- [ ] **4. G4 게이트에서 멈추고 승인을 요청한다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **5. push와 PR 생성**: PR 템플릿을 따르고 `closes #20`으로 끝낸다. 측정값 표와, 스크롤을 재지 않은 이유를 넣는다.
- [ ] **6. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **7. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
