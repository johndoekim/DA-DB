# Task #8 2단계 보고서: PostgreSQL 연결·실행·취소

| 항목 | 값 |
|---|---|
| 이슈 | #8 |
| 브랜치 | `task/8-pg-driver-cancel` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_8.md](../plans/task_8.md) |
| 구현계획서 | [task_8_impl.md](../plans/task_8_impl.md) |
| 작성일 | 2026-11-21 |
| 승인 | 작업지시자 지시 "쭉 진행"(2026-11-21, PR 생성까지)으로 G3에서 멈추지 않음 |

## 1. 한 일

- **`crates/drivers/postgres/src/lib.rs`**: `PostgresDriver`(`id() == "postgres"`), `CONNECT_TIMEOUT = 10초`, `APPLICATION_NAME = "DA-DB"`. 연결 작업은 `tokio::spawn`으로 띄운다.
- **`src/connection.rs`**: `PgConnection`, `PgResultStream<'c>`.
  - `execute`: 취소 표시를 지우고, prepare로 열 정보를 얻은 뒤 `query_raw`로 실행한다. 열이 없으면 끝까지 읽고 `Command`를 돌려준다.
  - `next_chunk`: 최대 `max_rows`행을 `Vec` 하나에 모은다. 미리 잡는 크기는 `PREALLOC_MAX_ROWS = 10,000`행까지다. 다 채우지 못하면 `shrink_to_fit`. 에러나 끝 뒤에는 `None`이다.
  - `RawValue`: 어느 타입이든 바이트를 그대로 꺼내는 `FromSql`
- **`src/cancel.rs`**: `PgCancelHandle`(`CancelToken`과 "취소를 요청했다" 표시). 요청을 보내기 전에 표시를 남긴다.
- **`src/error.rs`**: `server_error`, `connect_error`, `query_error`, `cancel_error`.
  - `query_error`는 이 순서로 가른다: 57014이고 취소 요청이 있었으면 `Cancelled` → 08xxx·57P01~57P03이면 `ConnectionLost` → 그 밖의 DB 에러는 `Server` → 닫힌 연결이나 IO 원인이면 `ConnectionLost` → 나머지는 `Unexpected`.
- **`src/decode.rs`**: `Decoder`(`Int4`, `Int8`, `Text`, `Void`, `Unsupported`), `decoder_for`, `Decoder::kind`, `Decoder::decode`, `DecodeError`. 나머지 타입은 3단계에서 넣는다(2절).
- **통합 테스트** (`crates/drivers/postgres/tests/`, 18개)
  - `common/mod.rs`: 컨테이너 띄우기, 관찰용 연결, `pg_stat_activity` 조회, `cancel_during`, `first_chunk` 등. `unwrap()` 대신 `expect("이유")`를 쓴다.
  - `connect.rs` 4개, `cancel.rs` 6개, `query.rs` 8개(구현계획서 2단계 목록 그대로)
- **의존성**: `tokio-postgres 0.7.18`, `tokio 1.54.1`(`rt`), `futures-util 0.3.34`, dev는 `testcontainers-modules 0.15.0`(testcontainers 0.27.3). 새 크레이트 목록은 5단계에서 센다.
- **core·문서**: `Connection::execute` 문서 주석과 [아키텍처](../tech/architecture.md)에 "오래 걸리는 쿼리는 `execute`에서도 기다릴 수 있다"를 더했다(2절).

## 2. 계획과 달라진 점

- **`SELECT pg_sleep(60)`은 `next_chunk`가 아니라 `execute`에서 기다린다.**
  - 수행계획서 3.5절은 `execute`가 결과 스트림을 바로 돌려주고 `next_chunk`가 기다린다고 봤다.
  - 실제로는 서버가 BindComplete 응답을 출력 버퍼에 쌓아 두었다가 첫 행이나 에러가 나올 때 함께 보낸다. `tokio-postgres`의 `query_raw`는 BindComplete를 기다리므로 `execute`가 60초 동안 기다린다.
  - 처음 쓴 테스트는 `execute`가 끝난 뒤에 취소를 준비해서, 60초 뒤 "pg_sleep에 들어가야 한다"로 실패했다. 드라이버는 맞게 동작했다. 열 없는 `DO` 블록 테스트는 `execute`를 기다리는 중에 취소해 통과했다.
  - 고친 것: 테스트 도우미 `first_chunk`(실행과 첫 묶음 받기)를 만들어 한 덩어리로 취소한다. core trait 문서와 아키텍처에 이 동작을 적었다.
  - #9에 주는 영향: 화면은 `execute`를 부른 때부터 실행 중으로 보여야 한다. 취소 핸들은 `execute`와 `next_chunk` 어느 쪽을 기다리든 쓸 수 있다.
- **`Decoder` 변형은 이 단계 테스트가 쓰는 것만 두었다.** 구현계획서는 `Bool`, `Int2`, `Oid`도 이 단계에 넣기로 했다. 쓰지 않는 변형은 `dead_code`로 clippy를 깨고, 테스트가 없는 변환을 미리 쓰지 않으려고 3단계로 미뤘다.
- **문서 주석의 "PostgreSQL은"을 "PostgreSQL 서버는"으로 썼다.** clippy `doc_markdown`이 조사가 붙은 "PostgreSQL은"을 코드 식별자로 본다(`doc-valid-idents`는 띄어 쓴 이름만 알아본다). "PostgreSQL과"는 걸리지 않았다. 5단계에서 지침 8절에 한 줄 적는다.

## 3. 테스트와 확인 결과

**RED**: 테스트를 먼저 쓰고 `cargo test -p dadb-driver-postgres --no-run`

```
error[E0432]: unresolved import `dadb_driver_postgres::PostgresDriver`
error[E0432]: unresolved imports `dadb_driver_postgres::CONNECT_TIMEOUT`, `dadb_driver_postgres::PostgresDriver`
error: could not compile `dadb-driver-postgres` (test "cancel") due to 1 previous error
error: could not compile `dadb-driver-postgres` (test "connect") due to 2 previous errors
error: could not compile `dadb-driver-postgres` (test "query") due to 1 previous error
```

**첫 실행** (구현 뒤, 테스트 고치기 전): 행을 돌려주는 취소 테스트 2개 실패(2절)

```
test cancel_inside_transaction_aborts_it has been running for over 60 seconds
test cancel_stops_running_query_and_keeps_connection has been running for over 60 seconds
thread 'cancel_inside_transaction_aborts_it' (11228) panicked at crates\drivers\postgres\tests\common\mod.rs:172:10:
쿼리가 pg_sleep에 들어가야 한다
test result: FAILED. 4 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 75.57s
```

**GREEN**: `cargo test --workspace -- --nocapture`

```
     Running tests\cancel.rs
cancel→idle: max 30.8486ms, median 28.7562ms
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 10.77s
     Running tests\connect.rs
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 6.92s
     Running tests\query.rs
test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 11.45s
```

app 22개, core 26개도 통과했다.

**취소 시간** (debug 빌드, 10회): 취소를 부른 뒤 `pg_stat_activity.state`가 `active`가 아니게 될 때까지 **최댓값 30.8ms, 중앙값 28.8ms**. 앞선 실행은 최댓값 28.8ms, 중앙값 28.3ms였다. 상태는 10ms마다 확인하므로 실제 시간은 이보다 최대 10ms 짧다. 기준은 1초다. release 측정은 4단계에서 한다.

**테스트 시간**: 이미지(`postgres:18-alpine`)를 받아 둔 뒤 드라이버 테스트 바이너리 세 개가 10.8초, 6.9초, 11.5초다. 테스트마다 컨테이너를 띄워도 바이너리 안에서는 병렬로 돈다.

- `cargo fmt --all`: 적용
- `cargo clippy --workspace --all-targets -- -D warnings`: 경고 없음(`doc_markdown` 3곳을 고친 뒤)
- `query_typed_raw`는 쓰지 않았다(`grep` 결과 주석 한 곳뿐).

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 3단계는 `Decoder`에 `Bool`, `Int2`, `Oid`, `Float4`, `Float8`, `Numeric`, `Json`, `Jsonb`, `Bytea`, `Uuid`, `Date`, `Time`, `Timestamp`, `TimestampTz`를 더하고 `DecodeError`에 `UnknownJsonbVersion`, `BadNumeric`, `OutOfRange`를 더한다.
- 4단계의 스트리밍 테스트는 `execute`가 첫 출력까지 기다린다는 점을 전제로 쓴다. 1천만 행 쿼리는 첫 8KB가 나오면 곧바로 `execute`가 돌아온다.
