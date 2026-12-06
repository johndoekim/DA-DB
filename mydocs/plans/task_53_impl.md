# Task #53 구현계획서: 실패한 트랜잭션의 COMMIT이 롤백이면 알리기

| 항목 | 값 |
|---|---|
| 이슈 | #53 |
| 브랜치 | `task/53-commit-rollback-notice` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_53.md](task_53.md) |
| 작성일 | 2026-12-06 |
| 승인 | 2026-12-06 작업지시자의 "응 그대로 쭉 진행해" 지시로 G2에서 멈추지 않고 진행. 이 세션에서 직접 실행하고, 끝에 새 검토자가 브랜치 전체를 본다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외). 이번 작업은 "쭉 진행" 지시를 받아 PR 생성까지 멈추지 않는다. 판정을 통과하지 못하면 멈춘다.

**목표:** PostgreSQL에서 실패한 트랜잭션의 `COMMIT`·`END`가 롤백으로 끝나면, 드라이버가 core 타입으로 알리고 앱은 상태 줄에 "커밋하지 못하고 롤백했다(트랜잭션이 실패 상태였다)"를 보인다. 여러 문장 실행은 거기서 멈춘다.

**구성**
- 1단계: core, PostgreSQL 관찰기와 드라이버, MySQL·SQLite 확인 테스트
- 2단계: app(세션, 실행 상태, 상태 줄, 가짜 드라이버)
- 3단계: 실제 앱 확인, 측정, 문서

## 공통 제약

- Rust stable, edition 2024. **새 의존성 없음.**
- 크레이트 경계(CLAUDE.md 5절): app은 드라이버를 모른다. 결과 갈래는 core 타입으로만 오간다. 드라이버 이름이나 태그 문자열로 분기하지 않는다.
- **core 인터페이스**(`crates/core/src/driver.rs`, `sql_check/mod.rs`. `lib.rs`에서 다시 내보낸다)

  ```rust
  /// 열 없는 문장이 어떻게 끝났는지.
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
  pub enum CommandOutcome {
      /// 보낸 대로 끝났다.
      #[default]
      Done,
      /// 커밋 문장을 보냈지만 서버가 트랜잭션을 롤백했다. 에러가 아니다.
      CommitRolledBack,
  }

  pub enum Execution<'c> {
      Rows(Box<dyn ResultStream + 'c>),
      Command { rows_affected: Option<u64>, outcome: CommandOutcome },
  }

  /// 트랜잭션을 커밋하는 문장이면 `true`. 첫 문장의 첫 단어로 본다.
  /// `COMMIT`(뒤에 `PREPARED`가 오면 아니다), PostgreSQL·SQLite의 `END`.
  #[must_use]
  pub fn is_commit(sql: &str, dialect: SqlDialect) -> bool;
  ```

- **고정값**

  | 항목 | 값 |
  |---|---|
  | 상태 줄(문장 하나, 여러 문장의 마지막) | `커밋하지 못하고 롤백했다(트랜잭션이 실패 상태였다)`. 여러 문장이면 지금처럼 `문장 N개 실행 · ` 뒤에 붙는다 |
  | 상태 줄(여러 문장의 중간에서 멈춤) | `문장 {n}/{count}에서 멈춤: {위 문구}`. 앞 문장이 있으면 `문장 {n}/{count}에서 멈춤(앞 {k}개는 실행됨): {위 문구}` |
  | 관찰기가 비교하는 태그 | `CommandComplete`(`C`) 가운데 길이 칸이 13인 것의 본문이 `ROLLBACK\0` |

- 걸린 시간(` · 35 ms`)은 지금처럼 끝난 문구 뒤에 붙는다.
- 코드 규칙은 CLAUDE.md 8절과 [Rust 스타일](../manual/rust_style.md)을 따른다. 테스트 밖 `unwrap()` 금지, lint 예외는 `#[expect(lint, reason = "...")]`, 상태 `match`에 `_` 갈래를 두지 않는다. `core` 공개 항목에는 문서 주석을 단다.

## 검토 시 주의할 점

- **마지막 응답 주기가 이 문장의 것인가**(1단계): `execute`는 열 없는 결과를 `ReadyForQuery`까지 받은 뒤 관찰기 기록을 읽는다. 앞의 응답 주기(버린 결과의 남은 응답, prepare 주기, 앞 문장 `Statement`의 Close 주기)는 서버가 순서대로 보내므로 모두 먼저 기록된다. 태그가 없는 주기는 "롤백 아님"으로 덮어써 앞 주기의 태그가 남지 않아야 한다.
- **관찰기가 본문을 보는 범위**(1단계): 길이가 13인 `C`만 본다. 같은 길이의 다른 태그(`SELECT 1`, `UPDATE 1`, `DELETE 1`), 행(`D`) 본문 안의 `ROLLBACK`, 길이가 다른 태그(`ROLLBACK PREPARED`), 읽기 경계에서 잘린 본문을 단위 테스트로 본다.
- **잘못 알리지 않는다**(1단계): 태그가 `ROLLBACK`이어도 문장이 `ROLLBACK`·`ABORT`·`ROLLBACK TO SAVEPOINT`·`PREPARE TRANSACTION`이면 `Done`이다.
- **TLS 연결**(1단계): 관찰기는 복호화된 스트림에 붙는다. TLS 테스트에서 롤백된 COMMIT을 본다.
- **여러 문장 멈춤**(2단계): 마지막이 아닌 문장의 `CommitRolledBack`만 멈춘다. `Done`인 열 없는 결과는 지금처럼 다음 문장으로 간다. 멈출 때 걸린 시간(`Timing`)도 보낸다.
- **상태 줄의 진행 표시**(2단계): 멈춘 문장의 번호는 그 문장의 `Statement` 이벤트가 정한 진행 그대로다.

---

## 1단계: core, PostgreSQL 관찰기와 드라이버, MySQL·SQLite 확인

**파일**
- 수정: `crates/core/src/driver.rs`(`CommandOutcome`, `Execution::Command`, `Debug`), `crates/core/src/sql_check/mod.rs`(`is_commit`, `Statement::is_commit`), `crates/core/src/lib.rs`(다시 내보내기)
- 수정: `crates/drivers/postgres/src/ready.rs`(`ROLLBACK` 태그), `crates/drivers/postgres/src/connection.rs`(결과 갈래)
- 수정: `crates/drivers/mysql/src/connection.rs`, `crates/drivers/sqlite/src/connection.rs`(늘 `Done`)
- 수정(패턴): `crates/app/src/session.rs`, `crates/app/src/fake_driver.rs`(컴파일만 되게 `outcome: CommandOutcome::Done`이나 `..`. 동작은 2단계), 드라이버 테스트 도우미(`tests/common/mod.rs` 셋)
- 테스트: `crates/core/src/sql_check/tests.rs`, `mysql_tests.rs`, `sqlite_tests.rs`, `crates/drivers/postgres/src/ready.rs`(단위), `crates/drivers/postgres/tests/transaction.rs`, `crates/drivers/mysql/tests/transaction.rs`, `crates/drivers/sqlite/tests/transaction.rs`

- [ ] **1. 실패하는 테스트 작성**
  - core `is_commit`
    - PostgreSQL: `COMMIT`, `commit`, `END`, `COMMIT WORK`, `END TRANSACTION`, `COMMIT AND CHAIN`, `/* 끝 */ COMMIT`, `-- 끝\nEND`는 `true`. `COMMIT PREPARED 'x'`, `ROLLBACK`, `ABORT`, `ROLLBACK TO SAVEPOINT s`, `PREPARE TRANSACTION 'x'`, `BEGIN`, `SELECT 'COMMIT'`, 빈 글, 주석만은 `false`.
    - MySQL: `COMMIT`, `COMMIT WORK AND NO CHAIN`, `/*!40101 COMMIT */`는 `true`. `END`, `XA COMMIT 'x'`, `ROLLBACK`은 `false`.
    - SQLite: `COMMIT`, `END`, `END TRANSACTION`은 `true`. `ROLLBACK`은 `false`.
  - 관찰기 단위 테스트(`reported`가 `ROLLBACK` 태그를 `R`로 적는다)
    - `rollback_tag_is_reported`: `[CommandComplete "ROLLBACK", Z 'I']` → `RI`. 한 바이트씩 나눠 읽어도 같다.
    - `same_length_tags_are_not_rollback`: `SELECT 1`, `UPDATE 1`, `DELETE 1` 태그 → `R` 없음.
    - `other_messages_with_rollback_text_are_not_tags`: 본문이 `ROLLBACK\0`인 `D`, 태그 `ROLLBACK PREPARED`, `COMMIT` → `R` 없음. 그 뒤 메시지 경계를 잃지 않는다(`Z`를 읽는다).
    - `ReadyLog`: 태그 뒤 `Z`면 `last_cycle_rolled_back()`이 `true`, 다음 `Z`(태그 없음)에서 `false`. 태그만 오고 `Z`가 아직이면 앞 주기 값 그대로.
  - PostgreSQL 통합(`tests/transaction.rs`)
    - `commit_of_failed_transaction_is_rolled_back`: `BEGIN; INSERT; SELECT 1/0` 뒤 `COMMIT` → `CommitRolledBack`, 칸 `Idle`, 넣은 행 없음. 같은 흐름으로 `END`, `/* 끝 */ COMMIT` → `CommitRolledBack`. `COMMIT AND CHAIN` → `CommitRolledBack`, 칸 `InTransaction`.
    - `commit_outcome_is_done_otherwise`: 정상 `COMMIT`(행이 남음), 트랜잭션 밖 `COMMIT`(경고), 실패 상태의 `ROLLBACK`, 실패 상태의 `ROLLBACK TO SAVEPOINT` → 모두 `Done`.
    - `commit_after_cancelled_result_is_rolled_back`(늦게 넘기는 프록시): `BEGIN` 뒤 첫 묶음을 받고 버린 결과(`… UNION ALL SELECT 0 FROM pg_sleep(30)`)를 서버가 `pg_sleep`에 들어간 뒤 취소한다. 취소 표시를 지우고 `COMMIT` → `CommitRolledBack`, 칸 `Idle`. 세션이 다시 실행할 때와 같은 차례다.
    - `walk_through`(평문 큰 결과, TLS가 함께 씀)의 끝을 `ROLLBACK`에서 `COMMIT`으로 바꿔 `CommitRolledBack`을 본다.
  - MySQL(`checks`에 더한다. 네 서버 판에서 돈다)
    - 문장 에러(중복 키) 뒤 `COMMIT` → `Done`, 앞에서 넣은 행이 남는다.
    - 교착: 연결 둘이 서로의 행을 잠그게 한다. 첫 연결이 잠금을 기다리는 것을 root 연결로 `information_schema.INNODB_TRX`(`trx_state = 'LOCK WAIT'`)에서 본 뒤 둘째 잠금을 건다. 한쪽만 에러 1213이다. 양쪽 `COMMIT` → `Done`. 표의 값은 희생된 쪽의 변경이 없는 두 경우 가운데 하나다.
  - SQLite(`commit_after_errors_is_plain`)
    - 문장 에러(중복 키) 뒤 `COMMIT` → `Done`, 앞에서 넣은 행이 남는다.
    - `INSERT OR ROLLBACK`의 충돌 → 에러, 칸 `Idle`. 그 뒤 `COMMIT` → 서버 에러(트랜잭션 없음). 넣은 행 없음.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core is_commit`(함수 없음으로 컴파일 실패), `cargo test -p dadb-driver-postgres --lib ready`(`R` 없음)
- [ ] **3. 구현**
  - core: 위 인터페이스. `is_commit`은 `client_copy`처럼 `statements(…).first()`에 `Statement::is_commit`을 부른다. MySQL은 `END`를 보지 않는다.
  - `ready.rs`
    - `const COMMAND_COMPLETE: u8 = b'C'`, `const ROLLBACK_TAG: &[u8] = b"ROLLBACK\0"`.
    - `State::Tag { got: usize, same: bool }`: 머리가 `C`이고 길이가 `4 + ROLLBACK_TAG.len()`이면 들어간다. 본문을 `ROLLBACK_TAG`와 견주며 건너뛰고, 다 읽으면 같을 때 `Event::Rollback`을 알린 뒤 다음 머리로 간다.
    - `ReadyLog`: `rollback_seen: AtomicBool`(이번 주기에 태그를 봄), `last_rolled_back: AtomicBool`(마지막으로 끝난 주기). `record_rollback()`은 `rollback_seen`을 켠다. `record(status)`는 `last_rolled_back`에 `rollback_seen.swap(false)`를 옮긴 뒤 지금처럼 상태를 쓴다. `pub(crate) fn last_cycle_rolled_back(&self) -> bool`.
    - `Watched::poll_read`가 `Event::Rollback`을 `record_rollback`에 잇는다. 모듈 문서에 태그를 보는 까닭과 범위를 적는다.
  - `connection.rs`: 열 없는 결과를 다 받은 뒤 `self.ready.last_cycle_rolled_back() && is_commit(sql, SqlDialect::Postgres)`이면 `CommitRolledBack`, 아니면 `Done`.
  - MySQL·SQLite: `outcome: CommandOutcome::Done`. 해당 경우가 없는 까닭을 한 줄 주석으로 둔다.
  - app·가짜 드라이버·테스트 도우미: 패턴만 고친다(`Done`을 넣거나 `..`).
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-core`, `cargo test -p dadb-driver-postgres`, `cargo test -p dadb-driver-mysql --test transaction`, `cargo test -p dadb-driver-sqlite`
- [ ] **5. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] **6. 단계 보고서**: `mydocs/working/task_53_stage1.md`
- [ ] **7. 커밋**: `Task #53: 1단계 - core 결과 갈래와 PostgreSQL 롤백 태그`

---

## 2단계: app

**파일**
- 수정: `crates/app/src/session.rs`(`SessionEvent::Command`, `execute`, `discard`, `run_batch` 문서), `crates/app/src/query_state.rs`(`CommandDone`, 문구), `crates/app/src/fake_driver.rs`(실패 상태의 `commit`·`end`)
- 테스트: `session.rs`, `query_state.rs`, `main_view.rs`(헤드리스)

- [ ] **1. 실패하는 테스트 작성**
  - `query_state.rs`
    - `Command { outcome: CommitRolledBack }` → `CommandDone { outcome: CommitRolledBack, .. }`.
    - 문구: 문장 하나 → 고정값 문구. 여러 문장의 마지막(`index 4, count 5`) → `문장 5개 실행 · {문구}`. 중간(`index 0, count 5`) → `문장 1/5에서 멈춤: {문구}`. 중간(`index 2, count 5`) → `문장 3/5에서 멈춤(앞 2개는 실행됨): {문구}`. 걸린 시간이 붙는다.
  - `session.rs`
    - `commit_rolled_back_is_reported`: 가짜 드라이버로 `begin`, `fake error`, `commit` → `Command { outcome: CommitRolledBack }`.
    - `batch_stops_at_rolled_back_commit`: 실패 상태에서 `["commit", "fake update"]` → `Statement 0/2`, `Timing`, `Command { CommitRolledBack }`. `fake update`는 실행되지 않는다.
    - `batch_goes_on_after_plain_commit`: 트랜잭션 안에서 `["commit", "fake update"]` → 마지막 `Command { rows_affected: Some(3), Done }`.
  - `main_view.rs`
    - `rolled_back_commit_shows_in_status_line`: `begin`, `fake error`, `commit` → 상태 줄이 고정값 문구, 연결 상태 줄에 트랜잭션 표시가 없다. 실패 상태에서 `end` → 같은 문구.
    - `script_stops_at_rolled_back_commit`: 실패 상태에서 `commit;\nfake update`를 선택해 실행 → `문장 1/2에서 멈춤: {문구}`, `fake update`는 실행되지 않는다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app query_state session rolled_back`
- [ ] **3. 구현**
  - `SessionEvent::Command { run, rows_affected, outcome }`. 문서: 마지막이 아닌 문장이면 커밋 문장이 롤백된 때만 보내고 실행을 멈춘다.
  - `execute`(마지막 문장): `outcome`을 그대로 보낸다.
  - `discard`(마지막이 아닌 문장): `CommitRolledBack`이면 `Timing`과 `Command`를 보내고 `false`. 문서와 `run_batch`·`Timing` 문서에 멈추는 경우를 더한다.
  - `QueryState::CommandDone { rows_affected, outcome }`. `plain_text`는 `CommitRolledBack`이면 고정값 문구. `status_text`는 여러 문장에서 `CommitRolledBack`이고 마지막 문장이 아니면 멈춤 문구.
  - 가짜 드라이버: `commit`·`end`를 실패 상태에서 실행하면 칸을 `Idle`로 두고 `CommitRolledBack`을 돌려준다. `rollback`은 지금처럼 `Done`.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app`
- [ ] **5. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] **6. 단계 보고서**: `mydocs/working/task_53_stage2.md`
- [ ] **7. 커밋**: `Task #53: 2단계 - 상태 줄 알림과 여러 문장 멈춤`

---

## 3단계: 실제 앱 확인, 측정, 문서

**파일**
- 수정: `mydocs/tech/architecture.md`(Driver trait의 `Execution`, 여러 문장 실행, PostgreSQL 관찰기)
- 생성: `mydocs/working/task_53_stage3.md`

- [ ] **1. 실제 앱 확인**(release, 자식 세션, 확인용 PostgreSQL 18 컨테이너를 따로 띄운다): 측정 모드로 연결해 `BEGIN`, 큰 결과(더 받을 행이 남음)를 연 채 `COMMIT`을 실행하고 상태 줄과 연결 상태 줄을 찍는다. 실패 상태에서 `COMMIT; SELECT 1`을 선택 실행해 멈춤 문구를 찍는다. 스크립트는 저장소에 두지 않는다([자식 세션](../manual/child_session.md)).
- [ ] **2. 쿼리 취소**: `check_cancel.ps1`을 자식 세션에서 5회. 판정(다음 프레임에 취소 상태, 서버 1초 안, 연결 유지)을 통과해야 한다.
- [ ] **3. PostgreSQL 결과 받기 시간**: `cargo test -p dadb-driver-postgres --release --test streaming measure_receive_time -- --ignored --nocapture`를 `main`(별도 worktree)과 이 브랜치에서 번갈아 3번씩 돌려 중앙값을 비교한다. 5% 넘게 느려지면 멈추고 원인을 본다.
- [ ] **4. 문서**: 아키텍처 문서. 로드맵에 이 작업이 따로 있는지 확인하고, 있으면 고친다.
- [ ] **5. 전체 확인**: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`(코드를 바꾸면 `cargo test --workspace`도)
- [ ] **6. 단계 보고서**: `mydocs/working/task_53_stage3.md`
- [ ] **7. 커밋**: `Task #53: 3단계 - 확인, 측정, 문서`

---

## 마무리: 최종 검토, 최종 보고서와 PR

- [ ] **1. 최종 검토**: 새 검토자(서브에이전트)가 브랜치 전체(`main...HEAD`)를 본다. 반영한 것은 `Task #53: 최종 검토 반영`으로 커밋한다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_53_report.md`
- [ ] **3. 커밋**: `Task #53: 최종 보고서`
- [ ] **4. push와 PR 생성**("쭉 진행" 지시로 G4에서 멈추지 않는다): PR 템플릿을 따르고 `closes #53`으로 끝낸다. 재지 않은 성능 지표와 그 이유를 적는다.
- [ ] **5. CI 확인**: `gh run list --branch task/53-commit-rollback-notice --limit 3`. 실패하면 고치고 다시 확인한다.
- [ ] **6. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **7. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
