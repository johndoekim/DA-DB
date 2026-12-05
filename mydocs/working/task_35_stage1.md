# Task #35 1단계 보고서: core 타입, MySQL·SQLite·가짜 드라이버

| 항목 | 값 |
|---|---|
| 이슈 | #35 |
| 브랜치 | `task/35-transaction-status` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_35.md](../plans/task_35.md) |
| 구현계획서 | [task_35_impl.md](../plans/task_35_impl.md) |
| 작성일 | 2026-12-04 |
| 승인 | 작업지시자의 "작업 쭉 진행" 지시(2026-12-04)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **core**(`crates/core/src/transaction.rs`, 새 파일)
  - `TransactionStatus { Idle, InTransaction, Failed }`(기본값 `Idle`)
  - `TransactionWatch`: `AtomicU8` 하나. `new`(`Idle`), `get`, `set`. `SeqCst`로 읽고 쓴다.
  - `Connection::transaction_watch(&self) -> Arc<TransactionWatch>`(필수 메서드). 문서 주석에 약속을 적었다. 드라이버는 `execute`·`next_chunk`가 돌아오기 전에 칸을 맞춘다. 다 받지 않은 결과를 버린 뒤 뒤에서 받은 응답의 상태는 나중에 맞춰질 수 있다.
- **MySQL**(`connection.rs`, `command.rs`)
  - 순수 함수 `transaction_status(StatusFlags)`: `SERVER_STATUS_IN_TRANS`면 `InTransaction`
  - 상태 플래그를 읽는 다섯 곳에서 칸을 바꾼다.
    - `discard`의 두 곳과 결과 스트림의 끝: `after_result`를 부르던 곳을 `result_ended`로 묶었다.
    - `execute`의 OK 패킷
    - 연결할 때의 `command`(`run_command`): `CommandOk`에 `status`를 더했다.
  - ERR 패킷에는 상태가 없어 이전 값을 둔다.
- **SQLite**(`worker.rs`, `connection.rs`, `lib.rs`)
  - 연결 스레드의 `serve`가 칸을 받는다.
  - `Running::note_transaction`이 `is_autocommit()`으로 칸을 맞춘다. 문장의 답을 보내기 직전마다 부른다(준비 실패, 열 없는 문장, 결과 열기 실패, 결과 열림, 묶음 답).
  - 스키마 트리 조회(`Run`)는 트랜잭션을 바꾸지 않아 부르지 않는다.
- **PostgreSQL**: 늘 `Idle`인 칸만 둔다. 2단계에서 채운다.
- **가짜 드라이버**(`fake_driver.rs`)
  - `begin`·`start` → 트랜잭션 안, `commit`·`rollback`·`end` → 밖. 읽기 전용 연결에서도 된다. 그래서 `begin`·`start`를 쓰기 단어 목록에서 뺐다.
  - 트랜잭션 안에서 서버 에러나 취소로 끝난 문장은 실패 상태로 만든다(PostgreSQL 서버처럼).
  - 모듈 문서의 표를 고쳤다.

## 2. 계획과 달라진 점

- **MySQL 테스트의 가정을 고쳤다.** 계획은 "`SET autocommit = 0` 뒤 `SELECT 1`이면 트랜잭션 안"이었다.
  - 네 서버 모두 `Idle`을 돌려주었다. 테이블을 읽지 않는 문장은 서버가 트랜잭션을 열지 않는다.
  - 그래서 `SELECT 1` 뒤는 `Idle`, 테이블을 읽는 `SELECT id FROM tx` 뒤는 `InTransaction`인지 함께 본다. 코드는 고치지 않았다.
- **SQLite 취소 테스트에 확인 두 줄을 더했다**(계획에 없음, `tests/cancel.rs`).
  - 트랜잭션 안의 쓰기를 취소하면 엔진이 트랜잭션을 되돌리므로 칸이 `Idle`인지 본다.
  - 조회를 취소하면 트랜잭션이 남으므로 `InTransaction`인지 본다.
  - `note_transaction`을 비워 둔 변이로 돌려 `cancelled_read_keeps_the_transaction`이 실패하는 것을 확인했다.
- **가짜 드라이버 `execute`를 둘로 나눴다.** 트랜잭션 처리를 더하니 clippy `too_many_lines`(101/100)에 걸렸다. 본문은 `FakeConnection::run`으로 옮기고, `execute`는 실패 상태 처리만 한다. 트랜잭션 단어 판정은 `transaction_word`로 뗐다.

## 3. 테스트와 확인 결과

새 테스트(먼저 쓰고 실패를 확인했다. core·SQLite·가짜 드라이버·MySQL 모두 `transaction_watch`가 없어 컴파일 에러)

```
test transaction::tests::watch_starts_idle_and_keeps_last_set ... ok
test connection::tests::transaction_status_follows_in_trans_flag ... ok
test fake_driver::tests::fake_transaction_follows_begin_commit_and_error ... ok
     Running tests\transaction.rs (… dadb-driver-mysql …)
test mariadb_previous ... ok
test mariadb_latest ... ok
test mysql_latest ... ok
test mysql_previous ... ok
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 32.42s
     Running tests\transaction.rs (… dadb-driver-sqlite …)
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.05s
```

가정을 고치기 전의 MySQL 실패(네 서버 같음)

```
thread 'mysql_latest' panicked at crates\drivers\mysql\tests\transaction.rs:44:5:
assertion `left == right` failed: autocommit=0
  left: Idle
 right: InTransaction
```

전체 확인
- `cargo fmt --all --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test --workspace --no-fail-fast`: 테스트 묶음 47개 모두 `ok`, `FAILED` 0(로그 `.superpowers/sdd/task_35_impl/stage1_test.log`)
- 처음 돌린 `cargo test --workspace`에서는 `main_view::tests::cancel_when_small_result_ends_shows_result`가 한 번 실패했다(`Cancelled { received: 0 }`).
  - 혼자 6번 돌리면 6번 모두 통과했다.
  - #23 3·4단계 보고서에 같은 테스트가 부하가 큰 때 실제 시간 한도에 걸린다고 기록되어 있다. Docker 테스트와 함께 돌아 부하가 컸다.
  - 이번 변경은 가짜 드라이버 실행 앞뒤에 칸 읽기만 더했다. 그대로 두고 다음 단계에서도 지켜본다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계는 `PgConnection`의 칸(지금은 늘 `Idle`)을 관찰기와 이어야 한다. `PgConnection::new`에 칸을 넘기는 모양으로 바꾼다.
- 4단계 헤드리스 테스트는 가짜 드라이버의 `begin`·`commit`·`rollback`·`fake error`를 쓴다. 읽기 전용 연결에서도 `begin`이 된다.
