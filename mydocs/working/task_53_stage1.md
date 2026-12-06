# Task #53 1단계 보고서: core, PostgreSQL 관찰기와 드라이버, MySQL·SQLite 확인

| 항목 | 값 |
|---|---|
| 이슈 | #53 |
| 브랜치 | `task/53-commit-rollback-notice` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_53.md](../plans/task_53.md) |
| 구현계획서 | [task_53_impl.md](../plans/task_53_impl.md) |
| 작성일 | 2026-12-06 |
| 승인 | 작업지시자의 "응 그대로 쭉 진행해" 지시(2026-12-06)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **core**
  - `driver.rs`: `CommandOutcome { Done(기본값), CommitRolledBack }`. `Execution::Command`에 `outcome` 칸을 더하고 `Debug`에도 넣었다.
  - `sql_check/mod.rs`: `is_commit(sql, dialect)`. 첫 문장의 첫 단어가 `COMMIT`(뒤가 `PREPARED`가 아님)이거나, PostgreSQL·SQLite 방언에서 `END`면 `true`다. `client_copy`처럼 기존 lexer와 문장 나누기를 쓴다.
  - `lib.rs`에서 둘을 다시 내보낸다.
- **PostgreSQL 관찰기**(`ready.rs`)
  - 머리가 `CommandComplete`(`C`)이고 길이 칸이 13(본문 `ROLLBACK\0`)이면 `State::Tag`로 가서 본문을 견주며 건너뛴다. 같으면 `Event::Rollback`을 알린다. 다른 메시지는 지금처럼 길이만큼 건너뛴다.
  - `ReadyLog`: `rollback_seen`(지금 응답 주기에 태그를 봄), `last_rolled_back`(마지막으로 끝난 주기). `record`(`ReadyForQuery`)가 앞의 값을 뒤로 옮기고 지운다. `last_cycle_rolled_back()`은 경계를 잃은 연결이면 `false`다(더 기록되지 않아 앞 주기 값이 남으므로).
  - 모듈 문서에 태그를 보는 까닭과 범위를 더했다.
- **PostgreSQL 드라이버**(`connection.rs`): 열 없는 결과를 `ReadyForQuery`까지 받은 뒤, 마지막 응답 주기에 태그가 있었고 `is_commit`이면 `CommitRolledBack`, 아니면 `Done`.
  - `tokio-postgres` 0.7.18의 `RowStream`이 `ReadyForQuery`에서 끝나는 것을 소스(`query.rs` 358행)에서 확인했다.
- **MySQL·SQLite 드라이버**: 늘 `Done`. 해당 경우가 없는 까닭을 주석으로 적었다.
- **app, 가짜 드라이버, 드라이버 테스트 도우미**: 패턴만 고쳤다(`outcome: CommandOutcome::Done`, `..`). 동작은 2단계에서 바꾼다.
- **테스트**
  - core: 방언마다 `is_commit` 표 테스트(PostgreSQL `commit_statements_are_recognized`, MySQL `mysql_commit_statements`, SQLite `commit_statements`)
  - 관찰기 단위: `rollback_tag_is_reported`(한 번에, 한 바이트씩, 본문 중간에서 나눠 읽기), `same_length_tags_are_not_rollback`(`SELECT 1`·`UPDATE 1`·`DELETE 1`·`ROLLBACX`·`rollback`, 그 뒤 경계 유지), `other_messages_with_rollback_text_are_not_tags`(본문이 `ROLLBACK\0`인 행, `ROLLBACK PREPARED`, `COMMIT`, 길이가 다른 태그), `rollback_is_recorded_per_cycle`
  - PostgreSQL 통합(`tests/transaction.rs`)
    - `commit_of_failed_transaction_is_rolled_back`: 실패 상태의 `COMMIT`, `END`, `/* 끝 */ commit work` → `CommitRolledBack`, 칸 `Idle`, 넣은 행 없음. `COMMIT AND CHAIN` → `CommitRolledBack`, 칸 `InTransaction`.
    - `commit_outcome_is_done_otherwise`: 정상 COMMIT, 트랜잭션 밖 COMMIT, 실패 상태의 `ROLLBACK`, 그 다음 COMMIT, `ROLLBACK TO SAVEPOINT`, `ABORT` → 모두 `Done`.
    - `commit_after_cancelled_result_is_rolled_back`: 늦게 넘기는 프록시를 거쳐, `BEGIN` 뒤 첫 묶음만 받고 버린 결과를 서버가 `pg_sleep`에 든 뒤 취소하고 COMMIT → `CommitRolledBack`, 칸 `Idle`.
    - `walk_through`(평문 큰 결과, TLS가 함께 씀)의 끝을 `ROLLBACK`에서 `COMMIT`으로 바꿔 `CommitRolledBack`을 본다.
  - MySQL(`checks`, 네 서버 판): `commit_after_statement_error`(중복 키 1062 뒤 COMMIT → `Done`, 앞의 행이 남음), `commit_after_deadlock`(교착 1213이 한쪽에만 나고, 양쪽 COMMIT → `Done`, 표는 희생된 쪽의 변경이 없는 값)
  - SQLite: `commit_after_errors_is_plain`(중복 키 뒤 COMMIT → `Done`, `INSERT OR ROLLBACK` 충돌 뒤 칸 `Idle`, COMMIT은 서버 에러)

## 2. 계획과 달라진 점

- **늦게 넘기는 프록시 도우미를 나눴다.** 취소 테스트는 관찰용 연결(`observer`)이 설정을 알아야 해서 `late_ready_config()`를 떼고, `connect_with_late_ready()`는 그것을 부르게 했다. 기존 세 테스트는 그대로다.
- **"실패하는 테스트 먼저"는 변이로 확인했다.** 테스트와 구현을 함께 쓴 뒤, 구현의 핵심을 빼고 돌려 테스트가 실패하는 것을 봤다(3절).

## 3. 테스트와 확인 결과

새 테스트

```
test sql_check::sqlite_tests::commit_statements ... ok
test sql_check::tests::commit_statements_are_recognized ... ok
test sql_check::mysql_tests::mysql_commit_statements ... ok
test ready::tests::rollback_is_recorded_per_cycle ... ok
test ready::tests::other_messages_with_rollback_text_are_not_tags ... ok
test ready::tests::rollback_tag_is_reported ... ok
test ready::tests::same_length_tags_are_not_rollback ... ok
     Running tests\transaction.rs (… dadb-driver-postgres …)
test commit_of_failed_transaction_is_rolled_back ... ok
test commit_outcome_is_done_otherwise ... ok
test large_result_keeps_status_plain ... ok
test tls_connection_tracks_status ... ok
test commit_after_cancelled_result_is_rolled_back ... ok
test result: ok. 17 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 18.64s
     Running tests\transaction.rs (… dadb-driver-mysql …)
test mariadb_latest ... ok
test mariadb_previous ... ok
test mysql_previous ... ok
test mysql_latest ... ok
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 28.16s
     Running tests\transaction.rs (… dadb-driver-sqlite …)
test commit_after_errors_is_plain ... ok
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.06s
```

변이 확인

- `connection.rs`에서 `is_commit` 조건을 빼면(태그만 보면) 실패한다.

  ```
  test commit_outcome_is_done_otherwise ... FAILED
  assertion `left == right` failed: 실패 상태의 ROLLBACK
    left: CommitRolledBack
   right: Done
  ```

- `ReadyLog::record`가 주기마다 지우지 않으면(`swap(false)` 대신 `load`) 실패한다.

  ```
  test commit_outcome_is_done_otherwise ... FAILED
  assertion `left == right` failed: ROLLBACK 다음의 COMMIT
    left: CommitRolledBack
   right: Done
  test ready::tests::rollback_is_recorded_per_cycle ... FAILED
  ```

전체 확인
- `cargo fmt --all`: 적용
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과. 처음에는 `doc_markdown`에 두 번 걸렸다(문서 주석의 "PostgreSQL의", "SQLite에는"). 지침대로 "PostgreSQL 서버", "SQLite 엔진에는"으로 띄어 썼다.
- `cargo test --workspace`: 종료 코드 0, 테스트 묶음 48개 모두 `ok`

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계는 `SessionEvent::Command`에 `outcome`을 싣고, `discard`가 `CommitRolledBack`에서 멈추게 한다. 지금 `session.rs`는 `{ rows_affected, .. }`로 받기만 한다.
- 가짜 드라이버는 지금 모든 열 없는 결과에 `Done`을 돌려준다. 2단계에서 실패 상태의 `commit`·`end`를 `CommitRolledBack`으로 바꾼다.
- 어느 쪽이 MySQL 교착의 희생자가 되는지는 테스트가 고정하지 않는다. 두 경우 모두 COMMIT은 `Done`이다.
