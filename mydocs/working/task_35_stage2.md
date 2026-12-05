# Task #35 2단계 보고서: PostgreSQL 관찰기(TCP·TLS)

| 항목 | 값 |
|---|---|
| 이슈 | #35 |
| 브랜치 | `task/35-transaction-status` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_35.md](../plans/task_35.md) |
| 구현계획서 | [task_35_impl.md](../plans/task_35_impl.md) |
| 작성일 | 2026-12-05 |
| 승인 | 작업지시자의 "작업 쭉 진행" 지시(2026-12-04)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **`crates/drivers/postgres/src/ready.rs`**(새 파일)
  - `Frames`: 서버가 보낸 바이트에서 메시지 경계를 따라가는 상태 기계다. I/O는 없다.
    - 상태는 `SslReply`, `Header`, `Body`, `Handed`, `Lost`다.
    - 머리(종류 1바이트 + 길이 4바이트)만 모으고 본문은 길이만큼 건너뛴다. 길이 5인 `Z` 메시지의 본문 한 바이트만 넘긴다.
    - `SSLRequest`의 답이 `S`면 `Handed`(TLS 층이 맡는다), `N`이면 메시지 틀을 읽기 시작한다. 그 밖의 바이트나 4보다 작은 길이를 받으면 `Lost`다.
  - `ReadyLog`
    - 상태 칸(`TransactionWatch`)과 지금까지 본 `ReadyForQuery` 수를 든다.
    - `record`가 `I`·`T`·`E`를 `Idle`·`InTransaction`·`Failed`로 바꾸고 수를 센다.
    - `settle(mark)`는 수가 `mark`보다 커질 때까지 기다린다. 상한은 `SETTLE_LIMIT`(1초)다.
    - 경계를 잃었거나 보지 않는 연결(`go_blind`)은 기다리지 않는다.
  - `Watched<S>`: 읽은 바이트를 `Frames`에 먹이고 그대로 넘긴다. 쓰기는 그대로 넘긴다. `Lost`가 되면 로그를 `go_blind`로 둔다. TLS 층에 쓸 수 있도록 `tokio_postgres::tls::TlsStream`도 구현한다(채널 바인딩은 안쪽 스트림의 것).
- **연결 경로**(`lib.rs`, `tls.rs`)
  - TCP·SSH 터널 길: 직접 맺은 스트림을 `Watched`로 감싼다. 모드가 `Disable`이 아니면 `SSLRequest` 답부터 읽는다.
  - TLS: `TrackedTlsConnect`가 핸드셰이크를 마친 스트림을 `Watched`(메시지 틀부터)로 감싼다. 두 층이 같은 `ReadyLog`를 쓴다.
  - Unix 소켓 길은 아직 `tokio-postgres`가 맺어 감쌀 수 없다. 로그를 처음부터 `go_blind`로 두어 에러 뒤에 기다리지 않게 했다(3단계에서 바꾼다).
- **에러 뒤 맞추기**(`connection.rs`)
  - `PgConnection`이 `ReadyLog`를 든다. `transaction_watch`는 그 칸을 내준다.
  - `prepare`, money 소수 자리 질의, `query_raw` 앞에서 `mark`를 적는다. 결과 스트림도 `query_raw` 앞의 `mark`를 든다.
  - 돌려줄 에러가 `Server`나 `Cancelled`면 `settled`가 `settle(mark)`를 기다린 뒤 돌려준다.

## 2. 계획과 달라진 점

- **통합 테스트 `late_ready_after_error_is_awaited`를 더했다**(계획에 없음).
  - 에러를 돌려받은 그때의 상태를 보는 `*_at_once` 테스트 셋은 `settle`을 빼도 세 번 모두 통과했다. 로컬 Docker에서는 에러 응답과 `ReadyForQuery`가 한 번에 읽히기 때문이다.
  - 그래서 테스트 안에 프록시를 두었다. 서버가 보내는 메시지를 하나씩 넘기되, 에러 응답 바로 뒤의 `ReadyForQuery`만 200 ms 늦게 넘긴다.
  - 이 테스트는 `settle`을 빼면 실패한다(`left: InTransaction, right: Failed`). 원래 코드에서는 통과한다.
- **스트리밍 중 에러 테스트를 하나 더했다**: `error_while_streaming_is_failed_at_once`. 첫 묶음 뒤에 0으로 나누는 행이 오는 결과에서, `next_chunk`가 에러를 돌려준 그때 실패 상태인지 본다.
- **Unix 소켓 길의 `go_blind`**: 계획은 "3단계까지 그 길만 `Idle`이 남는다"였다. 그대로 두면 그 길에서는 에러마다 `settle`이 상한(1초)까지 기다린다. 그래서 처음부터 보지 않는 로그로 둔다.

## 3. 테스트와 확인 결과

먼저 쓴 테스트의 실패(구현 전)

```
test result: FAILED. 0 passed; 11 failed; …  (tests/transaction.rs)
      1 assertion `left == right` failed   left: Idle  right: Failed
      4 assertion `left == right` failed   left: Idle  right: InTransaction
      3 assertion `left == right` failed: BEGIN 뒤   left: Idle  right: InTransaction
      2 assertion `left == right` failed: 에러를 돌려받은 그때   left: Idle  right: Failed
      1 assertion `left == right` failed: 취소를 돌려받은 그때   left: Idle  right: Failed
error[E0432]: unresolved imports `super::Frames`, `super::ReadyLog`, `super::SETTLE_LIMIT`, `super::Watched`   (단위 테스트)
```

`settle` 변이(기다리지 않게 바꿈)

```
cargo test -p dadb-driver-postgres --test transaction -- at_once   (3회)
test result: ok. 3 passed; 0 failed; …   ← 로컬에서는 잡지 못함
test late_ready_after_error_is_awaited ... FAILED
assertion `left == right` failed: 에러를 돌려받은 그때
  left: InTransaction
 right: Failed
```

구현 뒤

```
test ready::tests::bad_length_stops_watching ... ok
test ready::tests::blind_log_does_not_wait ... ok
test ready::tests::header_split_byte_by_byte ... ok
test ready::tests::long_body_across_reads_is_skipped ... ok
test ready::tests::lost_frames_make_log_blind ... ok
test ready::tests::settle_returns_after_next_ready ... ok
test ready::tests::several_messages_in_one_read ... ok
test ready::tests::ssl_reply_n_then_frames ... ok
test ready::tests::ssl_reply_s_hands_over ... ok
test ready::tests::watched_stream_passes_bytes_and_records ... ok
test cancel_in_transaction_is_failed_at_once ... ok
test disabled_tls_tracks_status ... ok
test dropped_result_then_next_statement ... ok
test error_in_transaction_is_failed_at_once ... ok
test error_while_streaming_is_failed_at_once ... ok
test failed_commit_is_idle ... ok
test large_result_keeps_status_plain ... ok
test late_ready_after_error_is_awaited ... ok
test read_only_connection_tracks_status ... ok
test savepoint_recovers_failed_transaction ... ok
test status_follows_begin_commit_rollback ... ok
test tls_connection_tracks_status ... ok
```

PostgreSQL 드라이버 전체(`cargo test -p dadb-driver-postgres --no-fail-fast`): 13개 묶음 모두 `ok`(TLS 16, 스트리밍 11, 취소 8, 터널 11 포함).

전체 확인
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과. 문서 주석의 `ReadyForQuery`, `SSLRequest`에 백틱을 붙였다(`doc_markdown`).
- `cargo test --workspace --no-fail-fast`(백그라운드로 돌림): 46개 묶음 `ok`, 2개 묶음에서 SSH 테스트가 실패했다.
  - `dadb-driver-postgres` `tests/tunnel.rs` 5개, `dadb-ssh` `tests/openssh.rs` 5개
  - 모두 SSH 테스트 컨테이너가 120초 안에 뜨지 않은 것이다(`WaitContainer(StartupTimeout)`, `ssh/tests/common/mod.rs:79`). 컨테이너가 시작할 때 `apk add`로 Alpine 저장소에서 패키지를 받는데 그 설치가 끝나지 않았다.
  - 작업지시자가 다시 시도하라고 해서 그 묶음만 다시 돌렸다. 모두 통과했다.

```
cargo test -p dadb-driver-postgres --test tunnel
test result: ok. 11 passed; 0 failed; 1 ignored; …
cargo test -p dadb-ssh -p dadb-driver-mysql --test openssh --test tunnel
     Running tests\tunnel.rs (… dadb-driver-mysql …)
test result: ok. 4 passed; 0 failed; 0 ignored; …
     Running tests\openssh.rs (… dadb-ssh …)
test result: ok. 7 passed; 0 failed; 1 ignored; …
```

## 4. 피드백과 반영

- 전체 테스트가 SSH 컨테이너 시작 시간 초과로 실패한 뒤 작업지시자가 "다시 시도해 주세요"라고 했다. 실패한 묶음(터널, OpenSSH)만 다시 돌려 모두 통과한 것을 3절에 적었다.

## 5. 다음 단계에 미치는 영향

- 3단계는 Unix 소켓 길을 직접 맺어 `Watched`로 감싸고, 처음부터 두던 `go_blind`를 뺀다.
- `ReadyLog`·`Watched`·`Frames`는 길(소켓 종류)과 상관없이 그대로 쓴다.
