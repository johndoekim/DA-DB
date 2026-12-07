# Task #54 구현계획서: 트랜잭션 밖이면 오래 열린 결과를 취소로 닫기

| 항목 | 값 |
|---|---|
| 이슈 | #54 |
| 브랜치 | `task/54-idle-cancel-stale-result` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_54.md](task_54.md) |
| 작성일 | 2026-12-07 |
| 승인 | 2026-12-07 작업지시자의 "응 쭉 진행해줘" 지시로 G2에서 멈추지 않고 진행. 이 세션에서 직접 실행하고, 끝에 새 검토자가 브랜치 전체를 본다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외). 이번 작업은 "쭉 진행" 지시를 받아 PR 생성까지 멈추지 않는다. 판정을 통과하지 못하면 멈춘다.

**목표:** 오래 열린 결과를 닫을 때 상태가 유휴이고 문장이 읽기(또는 연결이 읽기 전용)면 세션이 취소를 보낸 뒤 끝날 때까지 이어 읽는다. 그 밖은 지금처럼 받아서 버린다. PostgreSQL 관찰기가 경계를 잃으면 상태 칸을 "트랜잭션 안"으로 둔다.

**구성**
- 1단계: 드라이버(PostgreSQL 관찰기, 세 드라이버의 전제 확인 테스트)
- 2단계: app(판단 함수, 세션)
- 3단계: 실제 앱 확인, 측정, 문서

## 공통 제약

- Rust stable, edition 2024. **새 의존성 없음.** core는 고치지 않는다.
- 크레이트 경계(CLAUDE.md 5절): 판단은 app이 core 타입(`TransactionStatus`, `AccessMode`, `SqlDialect`)과 core 함수(`is_read_only_sql`)로 한다. 드라이버 이름으로 분기하지 않는다.
- **app 인터페이스**(`crates/app/src/run_guard.rs`)

  ```rust
  /// 오래 열린 결과를 닫는 방법.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum IdleClose {
      /// 취소를 보내고 결과가 끝날 때까지 받는다. 잃을 작업이 없다.
      Cancel,
      /// 취소하지 않고 남은 행을 끝까지 받아서 버린다.
      Drain,
  }

  /// 오래 열린 결과를 닫는 방법. `transaction`은 그 결과를 받는 동안의 상태 칸 값(문장 앞의 상태)이다.
  pub fn idle_close(dialect: SqlDialect, access: AccessMode, sql: &str, transaction: TransactionStatus) -> IdleClose;
  ```

  - `Idle`이고 쓰기 문장이 아니면 `Cancel`, 그 밖은 `Drain`이다. "쓰기 문장"은 `running_write`와 같은 판정이다. 읽기 전용 연결이면 쓰기가 없고, 아니면 `!is_read_only_sql(sql, dialect)`이다. 두 함수가 같이 쓰도록 비공개 `fn is_write(dialect, access, sql) -> bool`로 뗀다.
  - `match transaction`에 `_` 갈래를 두지 않는다.
- **세션**(`crates/app/src/session.rs`)
  - 세션 작업이 판단 재료를 든다: 비공개 `struct CloseRule { dialect: SqlDialect, access: AccessMode, transaction: Arc<TransactionWatch> }`와 `fn for_result(&self, sql: &str) -> IdleClose`. `Exchange`의 칸으로 둔다.
  - `start_session(connection, options, tunnel, dialect, access)`. `connect`(테스트)와 `open`이 이미 가진 `dialect`, `access`를 넘긴다. 상태 칸은 `start_session`이 이미 받는 `connection.transaction_watch()`를 같이 쓴다.
  - 닫는 곳(`execute`의 시간 초과 갈래, 한 묶음을 더 받아 남은 행이 있을 때): `IdleClosed`를 보낸 뒤 `Cancel`이면 `exchange.gate.cancel(run)`을 부르고, 어느 쪽이든 `drain`으로 끝까지 받는다(수행계획서 3.2 A). 취소가 걸리면 드라이버가 `Cancelled`를 돌려주고 `drain`은 지금처럼 조용히 끝난다.
  - 화면 이벤트(`SessionEvent`)와 상태 줄 문구는 바꾸지 않는다.
- **가짜 드라이버는 고치지 않는다.** 가짜 스트림은 취소에 멈추지 않는다. 세션 테스트는 취소 요청 수(`FakeState.cancels`)와 받은 행 수(`read_rows`)를 본다. 취소가 결과를 실제로 멈추는지는 1단계 드라이버 테스트가 본다.
- 코드 규칙은 CLAUDE.md 8절과 [Rust 스타일](../manual/rust_style.md)을 따른다. 테스트 밖 `unwrap()` 금지, lint 예외는 `#[expect(lint, reason = "...")]`, `tests/` 도우미에서는 `expect("...")`.

## 검토 시 주의할 점

1. **취소가 서버에 닿지 않을 때**: 취소 요청이 끝나지 않아도 세션은 지금처럼 끝까지 받아서 버려야 한다. 2단계 `idle_cancel_that_never_arrives_still_drains`가 본다.
2. **취소한 뒤 버리는 동안 새로 실행할 때**: 새 실행이 늦지 않게 시작해야 한다. 그 실행은 나가 있는 취소가 끝난 뒤에 보낸다(`CancelGate::begin`). 2단계 `execute_after_idle_cancel_runs`가 본다.
3. **주석이나 `WITH`로 시작하는 읽기, 데이터를 바꾸는 `WITH`**: 판별은 core lexer가 한다. 2단계 단위 테스트에 앞 주석, `WITH … SELECT`, `WITH d AS (DELETE … RETURNING *) SELECT …`를 넣는다.
4. **결과를 받는 동안 상태 칸이 문장 앞 값이라는 가정**: PostgreSQL에서 트랜잭션 밖의 큰 결과를 받는 동안 칸이 `Idle`이어야 한다. 1단계에서 기존 `large_result_is_not_read_ahead`에 확인을 더한다. 트랜잭션 안은 기존 `dropped_result_then_next_statement`가 본다.
5. **MySQL `autocommit = 0`**: 첫 문장 앞에는 칸이 `Idle`인데 그 SELECT가 트랜잭션을 연다. `KILL QUERY`가 그 문장만 멈추면 잃는 것이 없다. 1단계 MySQL 테스트의 "트랜잭션 안에서 읽기를 취소해도 남는다"가 같은 성질을 본다. 보고서에 근거를 적는다.

---

## 1단계: 드라이버

**파일**
- 수정: `crates/drivers/postgres/src/ready.rs`(`go_blind`, 테스트)
- 테스트: `crates/drivers/postgres/tests/streaming.rs`, `crates/drivers/postgres/tests/cancel.rs`, `crates/drivers/mysql/tests/cancel.rs`, `crates/drivers/sqlite/tests/cancel.rs`

- [ ] **1. 실패하는 테스트 작성(관찰기)**: `ready.rs` 테스트 모듈에 `blind_log_is_in_transaction`
  - `log.record(b'I')` 뒤 `log.go_blind()`면 `log.watch().get() == TransactionStatus::InTransaction`
  - 기존 `lost_frames_make_log_blind`에도 같은 확인을 더한다(실제 바이트로 경계를 잃은 경우).
- [ ] **2. 실패 확인**: `cargo test -p dadb-driver-postgres --lib blind` → 상태가 `Idle`이라 실패
- [ ] **3. 구현**: `ReadyLog::go_blind`가 `self.status.set(TransactionStatus::InTransaction)`을 한다. 주석: 더 기록되지 않으므로 모르는 상태를 안전한 쪽(받아서 버리고, 연결을 버릴 때 묻는다)으로 둔다. 문서 주석의 "경계를 잃은 연결은 칸이 마지막 값에 머문다"류 문장이 있으면 맞춘다.
- [ ] **4. 통과 확인**: 같은 명령
- [ ] **5. 전제 확인 테스트**(Docker). 이슈의 조사와 다른 결과가 나오면 멈추고 보고한다(아래 PostgreSQL `RETURNING`만 예외).
  - PostgreSQL `streaming.rs`의 `large_result_is_not_read_ahead`: 받기 전 `conn.transaction_watch()`를 받아 두고, 취소로 끝난 뒤 `TransactionStatus::Idle`인지 본다.
  - PostgreSQL `cancel.rs`에 `cancelled_returning_after_first_chunk`
    - 테이블 `big(id int8, pad text)`에 100만 행(`repeat('x', 100)`)을 넣고 `DELETE FROM big RETURNING id, pad`를 실행한다.
    - 첫 묶음을 받고, 백엔드의 `wait_event`가 `ClientWrite`가 될 때까지 기다린 뒤(`wait_until`) 취소하고 끝까지 읽는다.
    - 기대: `Cancelled`로 끝나고 `SELECT count(*) FROM big`이 100만(되돌려짐). 다르면(예: 서버가 보내는 중의 취소를 받지 않아 끝까지 보내고 커밋함) 관찰한 동작과 "취소로 끝났으면 되돌려졌다"를 함께 고정한다. 이 경우는 멈추지 않는다. 쓰기를 빼는 까닭은 SQLite(`cancelled_returning_is_rolled_back`)와 `CALL`에도 있기 때문이다. 보고서에 적는다.
  - MySQL `cancel.rs`에 `open_result_cancel(server)`를 두고 `MYSQL_LATEST`, `MARIADB_LATEST`로 돌린다(컨테이너 하나로 두 경우를 본다).
    - 큰 결과: `numbers_sql(conn, 100_000)`을 감싼 `SELECT n, REPEAT('x', 1000) AS pad FROM (…) AS t`(약 100 MB)
    - 트랜잭션 밖: 첫 묶음을 받고 500 ms 뒤 취소, 끝까지 읽으면 `Cancelled`이고 받은 행이 10만보다 적다. 칸은 `Idle`이고 다음 `SELECT 1`이 된다.
    - 트랜잭션 안: `BEGIN` → `INSERT INTO kept VALUES (1)` → 같은 큰 결과를 열고 같은 방법으로 취소 → `Cancelled`, 칸은 `InTransaction`, `COMMIT` 뒤 `SELECT id FROM kept`가 `[[1]]`.
  - SQLite `cancel.rs`의 `open_result_is_cancelled`: 취소로 끝난 뒤 칸이 `Idle`이고, 회마다 다음 문장(`SELECT 1`)이 되는지 본다. 트랜잭션 안의 읽기 취소와 열린 `RETURNING` 취소는 기존 테스트가 본다.
- [ ] **6. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] **7. 단계 보고서**: `mydocs/working/task_54_stage1.md`(테스트로 확인한 각 드라이버 동작, PostgreSQL `RETURNING`의 관찰 결과)
- [ ] **8. 커밋**: `Task #54: 1단계 - 관찰기의 모르는 상태와 취소 전제 확인`
- [ ] **9. G3**: "쭉 진행" 지시로 멈추지 않는다.

---

## 2단계: app(판단 함수와 세션)

**파일**
- 수정: `crates/app/src/run_guard.rs`, `crates/app/src/session.rs`
- 테스트: 같은 파일의 테스트 모듈

- [ ] **1. 실패하는 테스트 작성(판단 함수)**: `run_guard.rs`
  - `idle_read_outside_transaction_is_cancelled`: `Idle`, 읽기·쓰기 연결에서 `SELECT * FROM t`, `/* 앞 주석 */ SELECT 1`, `WITH a AS (SELECT 1) SELECT * FROM a`, `SHOW search_path`, `EXPLAIN SELECT 1` → `Cancel`
  - `write_result_outside_transaction_is_drained`: `Idle`에서 `DELETE FROM t RETURNING *`, `WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d`, MySQL `CALL p()`, `EXPLAIN ANALYZE DELETE FROM t` → `Drain`
  - `open_transaction_is_drained`: `InTransaction`, `Failed`에서 `SELECT * FROM t` → `Drain`(읽기 전용 연결이어도)
  - `read_only_connection_cancels_any_statement_outside_transaction`: 읽기 전용 연결, `Idle`에서 `CALL p()`(MySQL), `SELECT f()` → `Cancel`
- [ ] **2. 실패 확인**: `cargo test -p dadb-app run_guard` → `idle_close`가 없어 컴파일 실패
- [ ] **3. 구현**: 공통 제약의 `IdleClose`, `idle_close`, `is_write`. `running_write`는 `is_write`를 쓴다(동작 같음).
- [ ] **4. 통과 확인**: 같은 명령
- [ ] **5. 실패하는 테스트 작성(세션)**: `session.rs` 테스트 모듈. 모두 `idle_after(200 ms)`
  - `idle_read_outside_transaction_is_cancelled`: `select fake rows 5000` → 첫 묶음 1,000행 → `IdleClosed` → `cancels == 1`이 될 때까지 기다린다(`wait_for`)
  - `idle_read_inside_transaction_is_drained`: `RunId(1)`로 `begin` → `Command` → `RunId(2)`로 `select fake rows 5000` → `IdleClosed { run: RunId(2) }` → `read_rows == 5_000`이 되고 `cancels == 0`
  - `idle_close_on_read_only_connection_cancels`: 읽기 전용 설정으로 연결(`connect`), `fake rows 5000`(쓰기로 분류됨) → `IdleClosed` → `cancels == 1`
  - `idle_cancel_that_never_arrives_still_drains`: `cancel_delay = Duration::MAX`, `select fake rows 5000` → `IdleClosed` → `cancels == 1`이고 `read_rows == 5_000`이 된다
  - `execute_after_idle_cancel_runs`: `select fake slow rows 5000` → `IdleClosed` → `RunId(2)`로 `fake update` → `Command { run: RunId(2) }`가 온다. `read_rows < 5_000`
  - 기존 `idle_close_drains_without_cancel`은 `fake rows 5000`이 쓰기로 분류되어 받아서 버리는 경우다. 이름을 `idle_write_result_is_drained`로 바꾸고 그 뜻을 주석에 적는다. `idle_result_is_closed_and_drained`, `fetch_restarts_idle_timer`, `execute_during_drain_runs_after_cancel`, `idle_close_of_complete_result_reports_end`는 그대로 통과해야 한다.
- [ ] **6. 실패 확인**: `cargo test -p dadb-app session::tests::idle` → 취소 수가 0이라 실패(컴파일은 된다)
- [ ] **7. 구현**: 공통 제약의 세션 항목. `IdleClosed`, `execute`, `drain`의 문서 주석을 새 동작으로 고친다(받아서 버리는 경우와 취소하는 경우, 그 까닭).
- [ ] **8. 통과 확인**: `cargo test -p dadb-app`
- [ ] **9. 변이 확인**: `idle_close`가 늘 `Drain`이거나 늘 `Cancel`을 돌려주게 잠깐 바꿔 세션 테스트가 잡는지 본다. 되돌린다.
- [ ] **10. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] **11. 단계 보고서**: `mydocs/working/task_54_stage2.md`
- [ ] **12. 커밋**: `Task #54: 2단계 - 트랜잭션 밖의 읽기 결과는 취소로 닫기`
- [ ] **13. G3**: "쭉 진행" 지시로 멈추지 않는다.

---

## 3단계: 실제 앱 확인, 측정, 문서

**파일**
- 수정: `mydocs/tech/architecture.md`, 필요하면 `mydocs/README.md`
- 생성: `mydocs/working/task_54_stage3.md`

- [ ] **1. 실제 앱 확인**(release, 자식 세션, 확인용 PostgreSQL 18 컨테이너 `dadb-tx54`, `127.0.0.1:55454`)
  - 임시 스크립트(저장소에 두지 않는다, [자식 세션](../manual/child_session.md))가 측정 모드 연결에 SQL을 치고 상태 줄을 UI Automation으로 읽는다.
  - 서버에 시퀀스 `produced`를 만들고 `SELECT nextval('produced'), repeat('x', 100) FROM (SELECT generate_series(1, 10000000)) s`를 실행한다.
  - 경우 A(트랜잭션 밖): 첫 묶음 뒤 5분이 지나 상태 줄이 "5분 동안 더 받지 않아 결과를 닫았다"가 되면, `produced`와 그 백엔드의 `pg_stat_activity.state`를 본다. 기대: `produced`가 1천만보다 훨씬 작고 곧 `idle`.
  - 경우 B(트랜잭션 안): `BEGIN` 뒤 같은 SQL. 기대: `produced`가 1천만이 되고 `idle in transaction`, 연결 상태 줄에 "트랜잭션 안"이 남는다.
  - 경우 A의 상태 줄 화면을 찍는다.
- [ ] **2. 쿼리 취소**: `check_cancel.ps1`을 자식 세션에서 5회(같은 컨테이너). 판정: 5회 모두 다음 프레임에 취소 상태, 1초 안에 서버 쿼리 멈춤, 연결 유지. 실패하면 멈춘다.
- [ ] **3. 문서**: [아키텍처](../tech/architecture.md)
  - app과 드라이버 연결의 "오래 열린 결과": 취소로 닫는 기준과 까닭(트랜잭션 밖의 쓰기 결과, 취소 뒤 이어 읽기, `SELECT f()` 한계). "#54로 남겼다" 문장을 바꾼다.
  - PostgreSQL 관찰기: 경계를 잃으면 칸이 "트랜잭션 안"
  - 세 드라이버 절: 1단계에서 확인한 취소의 영향(필요한 곳만)
  - `last_verified`를 고치고 [문서 목록](../README.md)을 맞춘다.
- [ ] **4. 정리**: 확인용 컨테이너를 지운다. 작업지시자의 측정 컨테이너에는 손대지 않는다.
- [ ] **5. 단계 보고서**: `mydocs/working/task_54_stage3.md`(실제 앱의 `produced`·상태 값, 취소 측정, 재지 않은 지표와 이유)
- [ ] **6. 커밋**: `Task #54: 3단계 - 확인, 측정, 문서`
- [ ] **7. G3**: "쭉 진행" 지시로 멈추지 않는다.

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 새 검토자(서브에이전트)가 브랜치 전체를 본다. 반영할 것이 있으면 고치고 `Task #54: 최종 검토 반영`으로 커밋한다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_54_report.md`. 후속 제안: 트랜잭션 안에서 결과를 연 채 다시 실행할 때의 취소(커서로 받기), MySQL·SQLite의 트랜잭션 안 읽기 취소, 내보내기 실패로 닫는 결과.
- [ ] **3. 커밋**: `Task #54: 최종 보고서`
- [ ] **4. G4**: "쭉 진행" 지시로 멈추지 않는다.
- [ ] **5. push와 PR 생성**: PR 템플릿을 따르고 `closes #54`로 끝낸다. PR 머리 커밋의 CI 결과를 확인하고 최종 보고서에 적는다.
- [ ] **6. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **7. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
