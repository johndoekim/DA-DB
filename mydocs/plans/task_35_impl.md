# Task #35 구현계획서: 커밋하지 않은 트랜잭션이 있을 때 연결 바꾸기 확인

| 항목 | 값 |
|---|---|
| 이슈 | #35 |
| 브랜치 | `task/35-transaction-status` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_35.md](task_35.md) |
| 작성일 | 2026-12-04 |
| 승인 | 2026-12-04 작업지시자의 "작업 쭉 진행" 지시로 G2에서 멈추지 않고 진행. 실행 방식은 이 세션에서 직접 실행하고, 끝에 새 검토자가 브랜치 전체를 본다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외). 이번 작업은 "쭉 진행" 지시를 받아 PR 생성까지 멈추지 않는다. 판정을 통과하지 못하면 멈춘다.

**목표:** 드라이버가 트랜잭션 상태를 알려 주고, 앱은 트랜잭션이 열린 연결을 버리기 전에 확인을 받고 상태 줄에 보인다.

**구성**
- 1단계: core 타입, MySQL·SQLite 드라이버, 가짜 드라이버
- 2단계: PostgreSQL 관찰기(TCP·TLS)
- 3단계: PostgreSQL Unix 소켓 직접 맺기와 취소
- 4단계: app(상태 줄, 합친 확인 창, 연결·삭제·창 닫기)
- 5단계: 실제 앱 확인, 측정, 문서

## 공통 제약

- Rust stable, edition 2024. **새 의존성 없음.** PostgreSQL 드라이버의 `tokio`에 `sync` 기능만 더한다(워크스페이스에서 이미 켜져 있어 실행 파일은 같다).
- 크레이트 경계(CLAUDE.md 5절): app은 드라이버를 모른다. 상태는 core 타입으로만 오간다. 드라이버 이름으로 분기하지 않는다.
- **core 인터페이스**(`crates/core/src/transaction.rs`, `lib.rs`에서 다시 내보낸다)

  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
  pub enum TransactionStatus { #[default] Idle, InTransaction, Failed }

  /// 연결과 따로 트랜잭션 상태를 읽는 칸. 드라이버가 응답을 받을 때 바꾸고, 화면은 언제든 읽는다.
  #[derive(Debug, Default)]
  pub struct TransactionWatch(AtomicU8);
  impl TransactionWatch {
      pub fn new() -> Self;                              // Idle
      pub fn get(&self) -> TransactionStatus;
      pub fn set(&self, status: TransactionStatus);
  }

  // Connection trait에 더한다(필수 메서드)
  fn transaction_watch(&self) -> Arc<TransactionWatch>;
  ```

  - 약속(문서 주석): 드라이버는 `execute`·`next_chunk`가 돌아오기 전에 칸을 그 응답까지의 상태로 맞춘다. 다 받지 않은 결과를 버린 뒤 서버가 뒤에서 보내는 응답의 상태는 나중에 맞춰질 수 있다.
  - 읽기·쓰기는 `Ordering::SeqCst`(취소 핸들의 표시와 같다).
- **고정값**

  | 항목 | 값 |
  |---|---|
  | 상태 줄 | `· 트랜잭션 안`, `· 실패한 트랜잭션(ROLLBACK 필요)`. `읽기 전용` 뒤에 붙인다 |
  | 확인 창 제목 | 실행 중인 쓰기만이면 `실행 중인 쓰기`(그대로), 트랜잭션이 있으면 `커밋하지 않은 트랜잭션` |
  | 확인 창 줄 | 실행 중인 쓰기: 지금 문구(`RUNNING_TEXT`)와 미리 보기(`running-preview`). 트랜잭션 안: `커밋하지 않은 트랜잭션이 롤백된다`(`losing-transaction`). 실패: `실패한 트랜잭션이 롤백된다. ROLLBACK TO SAVEPOINT로 되살릴 수 있던 변경도 사라진다`(같은 id) |
  | 확인 창 버튼 | 남기기 `losing-keep`: 실행 중인 쓰기만이면 `계속 기다림`, 아니면 `돌아가기`. 버리기 `losing-confirm`(danger): 실행 `취소하고 실행`, 연결 `취소하고 연결`/`롤백하고 연결`, 닫기 `취소하고 닫기`/`롤백하고 닫기`(트랜잭션이 있으면 롤백) |
  | 삭제 확인 창 | 실행 중인 쓰기 줄 `conn-delete-running`(그대로), 트랜잭션 줄 `conn-delete-transaction`(위 트랜잭션 문구와 같다). 둘 중 하나라도 있으면 `on_ok`는 아무것도 하지 않는다 |
  | PostgreSQL 에러 뒤 기다림 상한 | 1초(`SETTLE_LIMIT`) |

- 확인 창 두 개 모두 Enter(`on_ok`)로 확인되지 않는다. 읽기 전용 연결은 묻지 않는다.
- 코드 규칙은 CLAUDE.md 8절과 [Rust 스타일](../manual/rust_style.md)을 따른다. 테스트 밖 `unwrap()` 금지, lint 예외는 `#[expect(lint, reason = "...")]`, 상태 `match`에 `_` 갈래를 두지 않는다. `core` 공개 항목에는 문서 주석을 단다.
- **단계마다 커밋 전**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`(Docker 필요). 3단계의 `cfg(unix)` 코드는 이 PC에서 컴파일되지 않으므로 push 뒤 CI로 확인한다.
- 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령))를 실행한다.
- 커밋 메시지: `Task #35: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 같은 커밋에 넣는다.

## 검토 시 주의할 점

1. **에러 바로 뒤에 읽은 상태.** 트랜잭션 안에서 에러나 취소가 나면 `execute`가 돌아온 직후 칸이 이미 `Failed`여야 한다. 서버가 상태를 늦게 보내도 그렇다. → 2단계 `error_in_transaction_is_failed_at_once`, `cancel_in_transaction_is_failed_at_once`
2. **COMMIT이 실패하는 경우.** 지연 제약에 걸린 `COMMIT`은 에러를 내고 트랜잭션을 끝낸다. 칸은 `Failed`가 아니라 `Idle`이어야 한다. → 2단계 `failed_commit_is_idle`
3. **읽기 경계에 걸친 메시지.** 큰 결과와 TLS 레코드 경계에서 메시지 머리가 잘려도 경계를 놓치지 않아야 한다. → 2단계 단위 테스트 `header_split_byte_by_byte`, 통합 `large_result_keeps_status_plain`·`tls_connection_tracks_status`
4. **확인을 거쳐도 실행 중이던 문장이 남는 경우.** 트랜잭션 안에서 실행 중인 쓰기가 있으면 한 창에 두 줄이 다 보이고, [돌아가기]는 실행을 그대로 둔다. → 4단계 `running_write_in_transaction_shows_both_lines`
5. **Enter로 롤백되는 경우.** 트랜잭션이 열린 상태의 연결 바꾸기·삭제 창에서 Enter가 아무것도 하지 않아야 한다. 잃는 것이 없는 삭제는 지금처럼 Enter로 지운다. → 4단계 `enter_does_not_confirm_transaction`, `delete_in_transaction_ignores_enter`, `delete_idle_still_deletes_on_enter`

---

## 1단계: core 타입, MySQL·SQLite·가짜 드라이버

**파일**
- 생성: `crates/core/src/transaction.rs`, `crates/drivers/mysql/tests/transaction.rs`, `crates/drivers/sqlite/tests/transaction.rs`
- 수정: `crates/core/src/lib.rs`, `crates/core/src/driver.rs`(trait 메서드와 문서), `crates/drivers/mysql/src/connection.rs`, `crates/drivers/mysql/src/command.rs`(상태 플래그를 읽는 곳), `crates/drivers/sqlite/src/{connection,worker,lib}.rs`, `crates/drivers/postgres/src/connection.rs`(이 단계에서는 늘 `Idle`인 칸만 둔다. 2단계에서 채운다), `crates/app/src/fake_driver.rs`

- [ ] **1. 실패하는 테스트 작성**
  - core `transaction.rs`: `watch_starts_idle_and_keeps_last_set`(새 칸은 `Idle`, `set`한 세 값을 `get`으로 그대로 읽는다)
  - MySQL `transaction.rs`(네 서버, `query.rs`처럼 `checks(server)` 하나에 서버별 `#[tokio::test]`): `status_follows_statements`
    - 연결 직후 `Idle` → `BEGIN` 뒤 `InTransaction` → `INSERT` 뒤 `InTransaction` → `COMMIT` 뒤 `Idle`
    - `START TRANSACTION` → `ROLLBACK` 뒤 `Idle`
    - 트랜잭션 안에서 없는 테이블 조회 에러 뒤 `InTransaction`(ERR 패킷은 이전 값을 둔다)
    - `SET autocommit = 0` 뒤 `SELECT 1`을 다 받으면 `InTransaction`, `COMMIT` 뒤 `Idle`
    - 트랜잭션 안에서 큰 결과(`numbers_sql`, 1만 행)를 연 채 첫 묶음만 받았을 때 `InTransaction`, 버린 뒤 `COMMIT`하면 `Idle`
  - SQLite `transaction.rs`: `status_follows_statements`
    - 같은 차례(`BEGIN`·`INSERT`·`COMMIT`·`ROLLBACK`). 에러 뒤 `InTransaction`
    - 미리 읽기 한도를 넘는 결과(`numbers`)를 연 채 `InTransaction`
    - 읽기 전용 연결에서도 `BEGIN` 뒤 `InTransaction`
    - 연결 직후 `Idle`
  - 가짜 드라이버: `fake_transaction_follows_begin_commit_and_error`(`begin` → `InTransaction`, `fake error` → `Failed`, `rollback` → `Idle`, `start` → `InTransaction`, `commit` → `Idle`, 트랜잭션 밖의 `fake error` → `Idle`)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core transaction`, `cargo test -p dadb-driver-mysql --test transaction`, `cargo test -p dadb-driver-sqlite --test transaction`, `cargo test -p dadb-app fake_transaction` → 컴파일 에러(`TransactionWatch` 없음)
- [ ] **3. 구현**
  - core: 공통 제약의 인터페이스. `TransactionStatus`를 `u8`로 바꾸는 일은 이 파일 안의 비공개 함수로 둔다.
  - MySQL: `fn transaction_status(flags: StatusFlags) -> TransactionStatus`(순수 함수, `SERVER_STATUS_IN_TRANS`면 `InTransaction`, 아니면 `Idle`)와 단위 테스트. `MySqlConnection`에 `transaction: Arc<TransactionWatch>`를 두고, 상태 플래그를 읽는 곳(`after_result`을 부르는 곳, `run_command`의 OK)마다 칸을 바꾼다. `after_result` 호출을 `fn result_ended(&mut self, status: StatusFlags)`로 묶어 빠뜨리지 않게 한다.
  - SQLite: `serve`가 `Arc<TransactionWatch>`를 받는다. `worker.rs`에서 `reply.send`를 부르기 직전마다 `conn.is_autocommit()`으로 칸을 맞춘다(`fn note_transaction(conn, watch)` 하나를 부른다). 실패 상태는 쓰지 않는다.
  - 가짜 드라이버: 연결마다 칸을 두고 위 규칙대로 바꾼다. 모듈 문서의 표에 `commit`·`rollback`(열 없는 결과)과 트랜잭션 규칙을 더한다.
- [ ] **4. 테스트 통과 확인**: 2번 명령이 모두 통과
- [ ] **5. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] **6. 단계 보고서**: `mydocs/working/task_35_stage1.md`
- [ ] **7. 커밋**: `Task #35: 1단계 - 트랜잭션 상태 타입과 MySQL·SQLite 구현`
- [ ] **8. G3 게이트**(쭉 진행이라 멈추지 않는다)

---

## 2단계: PostgreSQL 관찰기(TCP·TLS)

**파일**
- 생성: `crates/drivers/postgres/src/ready.rs`(경계 따라가기, 스트림 감싸기, 기다리기), `crates/drivers/postgres/tests/transaction.rs`
- 수정: `crates/drivers/postgres/src/{lib,connection,tls}.rs`, `crates/drivers/postgres/Cargo.toml`(`tokio`에 `sync`)
- 테스트: `ready.rs`의 단위 테스트, `tests/transaction.rs`

**Interfaces**(`ready.rs`, 모두 `pub(crate)`)

```rust
/// 서버가 보낸 바이트에서 메시지 경계를 따라간다. I/O가 없는 순수 상태 기계다.
struct Frames { /* SslReply | Header { buf: [u8; 5], got } | Body { kind, left } | Handed | Lost */ }
impl Frames {
    fn new(ssl_request: bool) -> Self;                         // true면 SSLRequest 답 한 바이트부터
    fn feed(&mut self, bytes: &[u8], on_ready: impl FnMut(u8)); // 끝난 ReadyForQuery마다 상태 바이트
    fn handed(&self) -> bool;                                  // 'S'를 받아 TLS 층이 맡았다
}

/// 연결 하나의 상태 기록. 관찰기 둘(소켓 층, TLS 층)이 같이 쓴다.
struct ReadyLog { status: Arc<TransactionWatch>, seen: AtomicU64, arrived: tokio::sync::Notify }
impl ReadyLog {
    fn mark(&self) -> u64;                 // 지금까지 본 ReadyForQuery 수
    async fn settle(&self, mark: u64);     // 수가 mark보다 커질 때까지, 최대 SETTLE_LIMIT
}

/// 읽은 바이트를 `Frames`에 먹이는 스트림. 쓰기는 그대로 넘긴다.
struct Watched<S> { inner: S, frames: Frames, log: Arc<ReadyLog> }
impl<S: AsyncRead + AsyncWrite + Unpin> AsyncRead + AsyncWrite for Watched<S>
```

- 상태 바이트 `I` → `Idle`, `T` → `InTransaction`, `E` → `Failed`. 다른 바이트는 무시한다.
- 길이가 4보다 작으면 `Lost`로 가고 더 보지 않는다. 칸은 마지막 값으로 둔다(tokio-postgres도 같은 바이트에서 실패해 연결을 끝낸다).
- 소켓 층: `Frames::new(ssl_mode != Disable)`. `S`를 받으면 `Handed`. TLS 층(`TrackedTlsConnect::Stream`을 `Watched<…>`로 감싼다): `Frames::new(false)`.
- 에러 뒤 기다리기: `PgConnection::execute`는 `prepare` 앞과 `query_raw` 앞(money 소수 자리 질의 뒤)에서 `mark`를 적는다. `PgResultStream`은 `query_raw` 앞의 `mark`를 든다. 돌려줄 에러가 `QueryError::Server`나 `QueryError::Cancelled`일 때만 `settle(mark)`한다.

- [ ] **1. 실패하는 테스트 작성**
  - 단위(`ready.rs`): 서버 메시지 바이트를 손으로 만든다(`Z` 5바이트, `D` 행, `C` 완료, `E` 에러).
    - `header_split_byte_by_byte`: `[행, 완료, Z(T)]`를 한 바이트씩 먹이면 `T` 하나
    - `long_body_across_reads_is_skipped`: 본문 10만 바이트인 `D`를 세 번에 나눠 먹인 뒤 `Z(I)` → `I` 하나. 본문 안의 `Z` 바이트는 세지 않는다
    - `several_messages_in_one_read`: `[Z(I), 행, Z(T), 에러, Z(E)]` 한 번에 → `I`, `T`, `E` 차례
    - `ssl_reply_n_then_frames`: `Frames::new(true)`에 `N` 뒤 `Z(I)` → `I`, `handed()`는 거짓
    - `ssl_reply_s_hands_over`: `S` 뒤 아무 바이트 → 보고 없음, `handed()`는 참
    - `bad_length_stops_watching`: 길이 3인 머리 뒤 `Z(T)` → 보고 없음
    - `settle_returns_after_next_ready`: `mark` 뒤 다른 작업에서 기록하면 `settle`이 돌아온다(`tokio::time::pause`로 상한 1초 전에 돌아옴을 본다). 기록이 없으면 상한에서 돌아온다
  - 통합(`tests/transaction.rs`, `start_postgres()` = "가능하면" 거절로 평문)
    - `status_follows_begin_commit_rollback`: 연결 직후 `Idle`, `BEGIN` → `InTransaction`, `COMMIT` → `Idle`, `BEGIN`·`ROLLBACK` → `Idle`
    - `error_in_transaction_is_failed_at_once`: `BEGIN` 뒤 `SELECT 1/0`이 에러를 돌려준 바로 그때 `Failed`. `ROLLBACK` → `Idle`. 트랜잭션 밖의 같은 에러 뒤는 `Idle`
    - `savepoint_recovers_failed_transaction`: `BEGIN`, `SAVEPOINT s`, 에러 → `Failed`, `ROLLBACK TO SAVEPOINT s` → `InTransaction`
    - `failed_commit_is_idle`: `DEFERRABLE INITIALLY DEFERRED` 외래 키를 어기는 `INSERT` 뒤 `COMMIT`이 에러 → `Idle`
    - `cancel_in_transaction_is_failed_at_once`: `BEGIN`, `SELECT pg_sleep(30)`을 취소 → `Cancelled`가 돌아온 그때 `Failed`
    - `large_result_keeps_status_plain`: `BEGIN` 뒤 10만 행(긴 글자 열 포함) 결과를 끝까지 받으면 `InTransaction`, `COMMIT` → `Idle`
    - `dropped_result_then_next_statement`: `BEGIN` 뒤 큰 결과를 첫 묶음만 받고 버린 다음 `SELECT 1`을 받으면 `InTransaction`
    - `read_only_connection_tracks_status`: 읽기 전용 연결에서 `BEGIN` → `InTransaction`
    - `tls_connection_tracks_status`: `common::tls`의 TLS 컨테이너에 `Require`로 붙어 위 `BEGIN`·큰 결과·에러·`ROLLBACK` 차례를 본다. `ssl_in_use`가 참인지도 본다
    - `disabled_tls_tracks_status`: 같은 평문 서버에 `TlsMode::Disable`로 붙어 `BEGIN` → `InTransaction`(SSLRequest를 보내지 않는 길)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-postgres ready`, `cargo test -p dadb-driver-postgres --test transaction` → 컴파일 에러나 `Idle`만 나와 실패
- [ ] **3. 구현**: 위 Interfaces. `lib.rs`의 `connect`에서 `ReadyLog`를 만들어 소켓 스트림을 `Watched`로 감싸고, `TrackedConnect`에 같은 `ReadyLog`를 넘긴다. `PgConnection::new`가 `Arc<ReadyLog>`를 받는다. Unix 소켓 길은 3단계까지 감싸지 않는다(그 길만 `Idle`이 남는다).
- [ ] **4. 테스트 통과 확인**: 2번 명령이 통과. 기존 `tls`, `streaming`, `cancel`, `query`도 통과
- [ ] **5. 전체 확인**
- [ ] **6. 단계 보고서**: `mydocs/working/task_35_stage2.md`
- [ ] **7. 커밋**: `Task #35: 2단계 - PostgreSQL 트랜잭션 상태 관찰`
- [ ] **8. G3 게이트**(쭉 진행)

---

## 3단계: PostgreSQL Unix 소켓 직접 맺기와 취소

**파일**
- 수정: `crates/drivers/postgres/src/{lib,cancel}.rs`, `crates/drivers/postgres/tests/transaction.rs`(Linux 전용 테스트), 필요하면 `tests/common/mod.rs`

**Interfaces**
- `fn base_config(target: &NetworkTarget, access: AccessMode) -> tokio_postgres::Config`(`lib.rs`): 지금 `connect`가 만드는 설정을 떼어 낸다. 단위 테스트가 협상 방식을 본다.
- `CancelTarget::Driver`를 `#[cfg(unix)] CancelTarget::Unix { path: PathBuf }`로 바꾼다. 취소는 그 소켓을 맺어 `cancel_query_raw(UntilClosed::new(stream), tls)`로 보낸다(TCP 길과 같은 방식).
- Unix 소켓 경로: `{host}/.s.PGSQL.{port}`(libpq·tokio-postgres와 같다). `Watched<UnixStream>`을 `connect_raw`에 넘긴다. Windows에서는 지금처럼 Unix 소켓 길이 없다(`is_unix_socket`이 참이어도 tokio-postgres가 실패시키던 동작과 같은 에러를 낸다).

- [ ] **1. 실패하는 테스트 작성**
  - 단위(`lib.rs`): `config_uses_postgres_ssl_negotiation`(`base_config(...).get_ssl_negotiation() == SslNegotiation::Postgres`, 모드 `Disable`·`Prefer`·`Require`마다)
  - 통합(`#[cfg(target_os = "linux")]`): `unix_socket_tracks_status_and_cancels`
    - 임시 폴더(권한 0o777)를 컨테이너의 `/var/run/postgresql`에 묶고 그 폴더를 호스트로 연결한다(`TlsMode::Prefer`)
    - `BEGIN` → `InTransaction`, `ROLLBACK` → `Idle`
    - `SELECT pg_sleep(30)`을 취소하면 `Cancelled`, 바로 다음 `SELECT 1`이 성공한다(취소가 서버 처리 뒤에 돌아온다)
- [ ] **2. 테스트 실패 확인**: 단위 테스트는 이 PC에서 `cargo test -p dadb-driver-postgres config_uses` → `base_config` 없음. Linux 테스트는 CI에서 확인한다(구현 전 커밋을 따로 push하지 않는다. 단계 보고서에 적는다)
- [ ] **3. 구현**: 위 Interfaces
- [ ] **4. 테스트 통과 확인**: 이 PC의 전체 확인. Linux 테스트는 push 뒤 CI(`gh run list --branch task/35-transaction-status --limit 3`)로 확인하고 결과를 최종 보고서에 적는다
- [ ] **5. 전체 확인**
- [ ] **6. 단계 보고서**: `mydocs/working/task_35_stage3.md`
- [ ] **7. 커밋**: `Task #35: 3단계 - PostgreSQL Unix 소켓 직접 맺기`
- [ ] **8. G3 게이트**(쭉 진행)

---

## 4단계: app

**파일**
- 수정: `crates/app/src/session.rs`, `crates/app/src/run_guard.rs`, `crates/app/src/confirm_dialog.rs`, `crates/app/src/connection_dialog.rs`(`open_delete_confirm`), `crates/app/src/connection_panel.rs`(`ConnectionStatus::Connected`, `status_text`), `crates/app/src/main_view.rs`
- 테스트: `run_guard.rs`, `connection_panel.rs` 단위 테스트, `main_view.rs` 헤드리스 테스트

**Interfaces**
- `Session::transaction(&self) -> TransactionStatus`: 연결할 때 받은 `Arc<TransactionWatch>`를 읽는다(`start_session`이 `connection.transaction_watch()`를 받아 `Started`에 싣는다).
- `ConnectionStatus::Connected`에 `transaction: TransactionStatus`를 더한다. `status_text`가 공통 제약의 문구를 붙인다.
- `MainView::sync_transaction(&mut self, cx)`: 세션 이벤트를 처리할 때마다와 연결 직후에 부른다. 칸의 값이 패널의 값과 다르면 `set_status`로 바꾼다.
- `run_guard.rs`
  ```rust
  pub struct LosingWork { pub running_write: Option<String>, pub transaction: Option<TransactionStatus> }
  /// 연결을 버리면 잃는 작업. 없거나 읽기 전용 연결이면 None. `transaction`에 Idle은 넣지 않는다.
  pub fn losing_work(dialect: SqlDialect, access: AccessMode, running: Option<&str>, transaction: TransactionStatus) -> Option<LosingWork>
  ```
- `confirm_dialog.rs`: `open_running_write_confirm`을 `open_losing_work_confirm(window, cx, work: &LosingWork, action: RunningAction, on_confirm: OnConfirm)`로 바꾼다. 다시 실행(`RunningAction::Run`)은 `transaction: None`으로 부른다.
- `open_delete_confirm(window, cx, name, losing: Option<&LosingWork>, on_confirm)`
- `MainView::running_write_preview`를 `losing_work(&self, cx) -> Option<LosingWork>`로 바꾼다. `connect_saved`, `confirm_delete`, `close_from`이 쓴다. `CloseStep::RunningWrite`는 `CloseStep::LosingWork`가 된다(차례: 바뀐 파일 → 잃는 작업 → 닫기).

- [ ] **1. 실패하는 테스트 작성**
  - `run_guard.rs`: `losing_work_lists_what_is_lost`(유휴·쓰기 없음 → `None`, 트랜잭션 안 → 트랜잭션만, 실패 → `Failed`, 실행 중인 쓰기와 트랜잭션 → 둘 다, 실행 중인 읽기 문장 → 트랜잭션만, 읽기 전용 → 늘 `None`)
  - `connection_panel.rs`: `status_texts`에 `연결됨: 로컬 PG · 암호화 안 됨 · 트랜잭션 안`, `… · 읽기 전용 · 실패한 트랜잭션(ROLLBACK 필요)` 경우를 더한다
  - `main_view.rs` 헤드리스(가짜 드라이버)
    - `status_line_shows_transaction`: `begin` 실행 뒤 `conn-status`에 `트랜잭션 안`, `fake error` 뒤 `실패한 트랜잭션`, `rollback` 뒤 없음
    - `connect_in_transaction_asks_then_switches`: `begin` 뒤 다른 항목 연결 → `losing-transaction` 문구와 `롤백하고 연결`. [돌아가기]면 연결 그대로, 다시 눌러 [롤백하고 연결]이면 새 연결
    - `reconnect_in_failed_transaction_mentions_savepoint`: `begin`, `fake error` 뒤 연결 버튼 → 실패 문구
    - `running_write_in_transaction_shows_both_lines`: `begin` 뒤 `update fake sleep where true` 실행 중 연결 → `running-preview`와 `losing-transaction`이 한 창에. [돌아가기] 뒤 실행이 남는다
    - `enter_does_not_confirm_transaction`: 위 창에서 Enter → 창이 남고 연결 그대로
    - `read_only_transaction_does_not_ask`: 읽기 전용 연결에서 `begin` 뒤 다른 항목 연결 → 창 없이 연결
    - `idle_after_commit_does_not_ask`: `begin`, `commit` 뒤 연결 → 창 없이 연결
    - `delete_in_transaction_ignores_enter`: 연결된 항목 삭제 창에 `conn-delete-transaction`, Enter → 지워지지 않음, [삭제] → 지워짐
    - `delete_idle_still_deletes_on_enter`: 잃는 것이 없으면 Enter로 지운다
    - `close_in_transaction_asks`: `begin` 뒤 창 닫기 → `롤백하고 닫기`. 바뀐 파일이 있으면 파일 창이 먼저다
  - 지금 `running-keep`·`running-cancel`을 쓰는 헤드리스 테스트는 새 id로 바꾸고 동작 확인은 그대로 둔다
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app` → 새 테스트가 컴파일 에러나 실패
- [ ] **3. 구현**: 위 Interfaces
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app` 전체 통과
- [ ] **5. 전체 확인**(측정용 빌드 lint 포함: `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`)
- [ ] **6. 단계 보고서**: `mydocs/working/task_35_stage4.md`
- [ ] **7. 커밋**: `Task #35: 4단계 - 트랜잭션 확인 창과 상태 줄`
- [ ] **8. G3 게이트**(쭉 진행)

---

## 5단계: 실제 앱 확인, 측정, 문서

**파일**
- 수정: `mydocs/tech/architecture.md`, 필요하면 `mydocs/tech/roadmap.md`, `mydocs/manual/gpui_guide.md`(새로 알게 된 것이 있을 때만)

- [ ] **1. 실제 앱 확인**(release, 자식 세션, 로컬 PostgreSQL 컨테이너): `scripts/capture_app.ps1`로 화면을 찍는다. 트랜잭션 안 상태 줄, 다른 항목 연결 때의 확인 창, 실패한 트랜잭션 상태 줄. 스크립트가 SQL을 넣지 못하면 확인 방법을 단계 보고서에 적고 헤드리스 테스트 결과로 갈음한다.
- [ ] **2. 쿼리 취소**: `pwsh scripts/run_in_child.ps1 scripts/check_cancel.ps1 -Connect … -Password … -Container …` 5회 모두 판정 통과
- [ ] **3. PostgreSQL 결과 받기 시간**: `cargo test -p dadb-driver-postgres --release --test streaming measure_receive_time -- --ignored --nocapture`를 `main`(별도 worktree)과 이 브랜치에서 번갈아 3번씩 돌려 중앙값을 비교한다. 5% 넘게 느려지면 원인을 본다.
- [ ] **4. 문서**: 아키텍처의 Driver trait(트랜잭션 칸), 세 드라이버 절, 안전 장치(잃는 작업 확인, 상태 줄), app과 드라이버 연결(창 닫기, "오래 열린 결과"의 "#35" 문구), PostgreSQL 절의 Unix 소켓 문구. C1~C4
- [ ] **5. 전체 확인**
- [ ] **6. 단계 보고서**: `mydocs/working/task_35_stage5.md`
- [ ] **7. 커밋**: `Task #35: 5단계 - 확인, 측정, 문서`

---

## 마무리: 최종 검토, 최종 보고서와 PR

- [ ] **1. 최종 검토**: 새 검토자(서브에이전트)가 브랜치 전체를 본다. 찾은 것은 고칠 때마다 실패하는 테스트를 먼저 넣는다. 커밋 `Task #35: 최종 검토 반영`
- [ ] **2. 최종 보고서**: `mydocs/report/task_35_report.md`. 후속 이슈(#22 후속 제안 둘)를 등록하고 번호를 적는다
- [ ] **3. 커밋**: `Task #35: 최종 보고서`
- [ ] **4. push와 PR 생성**(쭉 진행이라 G4에서 멈추지 않는다): PR 템플릿을 따르고 `closes #35`로 끝낸다. CI(Linux의 Unix 소켓 테스트 포함)가 통과하는지 본다
- [ ] **5. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **6. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
