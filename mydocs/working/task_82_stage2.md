# Task #82 2단계 보고서: PostgreSQL 드라이버 - COPY TO STDOUT 결과

| 항목 | 값 |
|---|---|
| 이슈 | #82 |
| 브랜치 | `task/82-result-table-extras` |
| 마일스톤 | P2 |
| 수행계획서 | [task_82.md](../plans/task_82.md) |
| 구현계획서 | [task_82_impl.md](../plans/task_82_impl.md) |
| 작성일 | 2026-12-12 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/drivers/postgres/src/copy_out.rs`(새)
  - `execute(client, cancel, ready, sql)`: `COPY … TO STDOUT`을 실행하고 첫 줄까지 읽어 열을 정한다.
    - 모양은 `copy_layout`(없으면 `Lines`)으로 정한다.
    - 열 이름: `HEADER`면 첫 줄을 같은 규칙으로 풀어 이름으로 쓴다. 아니면 `copy_source_query`로 같은 열을 내는 조회를 준비(`prepare`)해 이름을 얻는다. 준비가 실패하면 그 에러를 알린다. 같은 까닭으로 `COPY`도 실패하고, 트랜잭션 안이면 실패한 준비가 트랜잭션을 깨서 `COPY`의 에러가 가려지기 때문이다. 이름을 모르면 첫 줄의 칸 수로 `1`, `2`, …를 붙이고, 줄도 없으면 `Command { rows_affected: Some(0) }`다. 줄을 통째로 보일 때(`Lines`)는 열 하나 `COPY`다.
    - 열 타입 이름은 `text`, 종류는 `ColumnKind::Text`다. 값은 서버가 글자로 보낸 그대로라 정렬도 글자 순서다.
    - `tokio-postgres`의 `Client::copy_out`을 쓴다. 이 함수가 `COPY` 문장을 준비해 실행하고 `CopyData` 하나를 줄 하나로 내준다. 에러는 `query_error`와 `settled`(에러 뒤 `ReadyForQuery` 기다림)를 지금 결과처럼 거친다.
  - `PgCopyStream`: `next_chunk(limit)`가 줄을 `decode_copy_line`으로 풀어 묶음을 만든다. 행 수·바이트 한도는 일반 결과와 같다(바이트는 줄 길이). 칸 수가 열 수와 다른 줄은 `QueryError::Unexpected`다.
- `crates/drivers/postgres/src/connection.rs`
  - `execute`: `client_copy`가 `FromStdin`·`BinaryToStdout`이면 지금처럼 실행 전에 거절한다. `ToStdout`이면 수동 커밋의 `BEGIN`을 보낸 뒤 `copy_out::execute`로 간다.
  - `PREALLOC_MAX_ROWS`, `StreamState`, `settled`, `unexpected`를 crate 안에 공개했다.
- `crates/drivers/postgres/Cargo.toml`: `bytes`(워크스페이스 의존성). `tokio-postgres`가 이미 쓰는 크레이트라 바이너리에 더해지는 것이 없다.
- `crates/app/src/query_state.rs`: `QueryError::ClientCopy` 문구를 방향마다 나눴다.
  - `FromStdin`: "COPY … FROM STDIN은 이 앱에서 쓸 수 없다. 서버 파일 경로를 쓴다"
  - `ToStdout`: "COPY … TO STDOUT은 이 연결에서 쓸 수 없다. SELECT로 조회한다"(PostgreSQL 드라이버는 이제 내지 않는다)
  - `BinaryToStdout`: "binary 형식은 글자로 보일 수 없다. text나 csv 형식으로 COPY한다"
- 테스트
  - `crates/drivers/postgres/tests/copy_out.rs`(새, testcontainers 9개): text 값·NULL·이스케이프와 표 열 이름, 열 목록 순서, csv 따옴표·줄바꿈과 `HEADER` 이름, 빈 결과의 열, 모르는 선택지(`NULL U&'…'`)의 줄 통째 보이기, 2,500행 묶음 나누기와 바이트 한도, 없는 표·줄 중간 에러·binary 거절 뒤 연결 유지, `pg_sleep` 중 취소, 수동 커밋 뒤 트랜잭션 상태, 읽기 전용 연결에서 실행.
  - `tests/query.rs`: `TO STDOUT` 거절 확인을 뺐다(`FROM STDIN` 거절은 그대로).

## 2. 계획과 달라진 점

- **원본 조회의 준비 실패를 무시하지 않고 알린다.** 계획은 "실패는 무시"였다. 트랜잭션 안에서 실패한 준비는 트랜잭션을 깨서, 이어서 보내는 `COPY`가 "current transaction is aborted"로 실패해 진짜 까닭이 가려진다. 준비가 실패하는 경우는 `COPY`도 같은 까닭으로 실패하는 경우라서(같은 표·열·쿼리) 그 에러를 바로 알린다. 1단계 끝에 `copy_source`가 열 목록 모양을 엄격히 보게 해, 잘못 만든 조회의 에러가 서버의 `COPY` 문법 오류를 가리는 경우(`COPY f(1, 3) TO STDOUT`)를 없앴다.
- **열 타입 이름을 `text`로 둔다.** 준비한 조회는 실제 타입(`int4` 등)을 알려 주지만 값은 글자이고 정렬·거르기도 글자로 한다. 머리글에 `int4`를 보이면 숫자처럼 정렬될 것으로 오해하게 된다.
- **`HEADER`면 원본 조회를 준비하지 않는다.** 머리글 줄이 사용자가 고른 이름이고 왕복이 한 번 준다.
- **"10만 행 COPY 도중 취소"는 `pg_sleep` 취소로 확인했다.** 줄을 다 보낸 뒤의 취소는 서버에서 멈출 것이 없어 결과가 그냥 끝난다. 서버가 일하는 중인 취소는 `COPY (SELECT pg_sleep(60)) TO STDOUT`으로 확인했다. 열린 결과를 닫는 일은 세션의 지금 규칙(읽기면 취소, 아니면 받아서 버림)을 그대로 탄다. 10만 행 `COPY`와 앱에서의 취소는 6단계 실제 앱 확인에서 본다.
- 계획의 `COPY generate_series(…)`(원본을 준비할 수 없음) 경우는 서버가 문법 오류로 거절하는 문장이다. 이름을 모를 때 `1`, `2`를 붙이는 길은 남겼고 실제 서버로는 만들 수 없어 통합 테스트는 없다.
- 실패를 먼저 확인하지 않았다. 2단계 전에는 `COPY … TO STDOUT`이 모두 거절되므로 새 통합 테스트는 모두 실패하는 상태였다.

## 3. 테스트와 확인 결과

```
cargo test -p dadb-driver-postgres --test copy_out --test query -- --test-threads=4
  copy_out: 9 passed; 0 failed
    (csv_copy_reads_quotes_and_header, empty_copy_has_columns_and_no_rows,
     copy_errors_keep_the_connection, copy_can_be_cancelled, large_copy_arrives_in_chunks,
     manual_commit_copy_opens_transaction, text_copy_shows_rows_named_by_the_table,
     read_only_connection_can_copy_out, unknown_options_show_whole_lines)
  query: 15 passed; 0 failed
cargo test -p dadb-app query_state: 45 passed; 0 failed
cargo fmt --all, cargo clippy --workspace --all-targets -- -D warnings: 통과
```

```
cargo test --workspace -- --test-threads=4 (Docker 켬)
  "test result:" 줄 55개: 1,710 passed; 0 failed; 21 ignored  (1단계 1,701 + copy_out 9)
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 앱은 바꾼 것이 없다. `COPY … TO STDOUT`의 결과는 일반 결과처럼 표에 오고, 받은 행 정렬·거르기·복사·CSV가 그대로 된다. 서버에서 정렬(3단계)은 `COPY`를 감싸지 않는다(1단계 `server_sort_sql`).
- 6단계 실제 앱 확인에 `COPY` 10만 행 받기와 취소를 넣는다.
