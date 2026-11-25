# Task #22 4단계 보고서: 드라이버 결과 경로

| 항목 | 값 |
|---|---|
| 이슈 | #22 |
| 브랜치 | `task/22-run-result-policy` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_22.md](../plans/task_22.md) |
| 구현계획서 | [task_22_impl.md](../plans/task_22_impl.md) |
| 작성일 | 2026-11-25 |
| 승인 | 2026-11-25 (G3, "ㄱㄱㄱ") |

## 1. 한 일

- **core**
  - `ChunkLimit { rows, bytes }`: 묶음 하나의 한도. 행 수와 값 바이트 가운데 먼저 닿는 쪽에서 자른다.
  - `ResultStream::next_chunk(limit: ChunkLimit)`: 값 바이트의 합이 `bytes` 이상이 되면 그 행까지 넣고 멈춘다. 묶음은 적어도 1행이다. 요청보다 적게 온 묶음이 결과의 끝을 뜻하지 않는다.
  - `ResultStream::finished()`: 결과의 끝을 이미 읽었는지
  - `QueryError::ClientCopy(ClientCopy)`("COPY의 STDIN·STDOUT은 실행할 수 없습니다"). `Unexpected`의 문서 주석에서 "예: COPY"를 뺐다.
- **PostgreSQL 드라이버**
  - `collect`가 서버가 보낸 값의 바이트(NULL은 0)를 더하고, 행을 넣은 뒤 한도를 본다.
  - `finished()`는 스트림 상태가 `Finished`인지다.
  - `execute`가 `prepare` 전에 `client_copy`를 불러 `STDIN`·`STDOUT` COPY를 보내지 않는다.
- **app**
  - `query_state`: `CHUNK_BYTES`(4 MiB), `CHUNK`, `load_more_threshold(last_chunk_rows)`(마지막 묶음의 절반, 1~500). COPY 문구, `Unexpected` 문구(`드라이버가 처리하지 못한 SQL입니다`)
  - 세션: 명령의 묶음 크기가 `ChunkLimit`이다. 묶음을 보낸 뒤 `finished()`면 바로 `End`를 보낸다. "요청보다 적으면 다시 부르기"를 없앴다.
  - 결과 표: 마지막 묶음의 행 수를 기억하고 `load_more_threshold`로 다음 묶음을 요청한다.
  - 가짜 스트림: 행 하나를 1,024바이트로 세고 `finished()`를 구현했다.
- **`query_typed_raw` 확인**: 쓰지 않는다(3절). 드라이버 주석에 쓰지 않는 이유 셋을 적었다.

## 2. 계획과 달라진 점

- **`FakeState.read_rows`는 5단계에서 더한다.** 이번 단계에는 읽는 곳이 없어 `dead_code`가 된다.
- **`query_typed_raw` 주석에 확인 날짜와 보고서 경로를 쓰지 않았다.** [Rust 코딩 지침](../manual/rust_style.md) 6절이 주석에 작업 경과를 쓰지 않게 한다. 쓰지 않는 이유만 적었고, 날짜와 결과는 이 보고서와 7단계 아키텍처 문서에 남긴다.
- **COPY 테스트**는 `execute`의 결과를 `.err()`로 받았다. `Execution`이 연결을 빌려, 결과를 들고 있으면 같은 연결로 다음 문장을 보낼 수 없다.
- **테스트 주석의 `MiB`**를 "메비바이트"로 썼다. clippy `doc_markdown`이 `MiB`를 코드 이름으로 본다.

## 3. 테스트와 확인 결과

**새 테스트**
- 드라이버 통합
  - `tests/streaming.rs`: `byte_limit_cuts_chunks`(1 MiB 값 10행, 한도 4 MiB → `[(4, 끝 아님), (4, 끝 아님), (2, 끝)]`), `row_bigger_than_limit_is_its_own_chunk`(한도 10바이트 → 1행씩 10묶음)
  - `tests/query.rs`: `finished_is_known_without_extra_call`, `client_copy_is_refused_and_connection_survives`, `server_file_copy_runs_as_command`
- app: `session.rs` `byte_cut_chunk_does_not_end_result`, `query_state.rs` `load_more_threshold_follows_last_chunk`, `query_error_texts`(COPY, 새 `Unexpected` 문구)
- 기존 드라이버 테스트 19곳의 `next_chunk(행 수)`를 `next_chunk(CHUNK)`(바이트로는 자르지 않는 한도)로 바꿨다.

**RED 확인**: 테스트를 먼저 쓰고 돌렸다. 새 이름이 없어 컴파일 에러로 실패했다(`unresolved import dadb_core::ChunkLimit`, `no method named finished`, `no variant … ClientCopy`, `unresolved import super::load_more_threshold`).

**변이 확인**: 세 가지를 하나씩 빼고 돌렸다. 되돌린 뒤 모두 통과한다.

```
# 드라이버의 COPY 검사를 뺌
thread 'client_copy_is_refused_and_connection_survives' panicked at crates\drivers\postgres\tests\query.rs:335:5:
Some(Unexpected(Error { kind: UnexpectedMessage, cause: None }))
test client_copy_is_refused_and_connection_survives ... FAILED

# 드라이버의 바이트 한도 검사를 뺌
test row_bigger_than_limit_is_its_own_chunk ... FAILED
test byte_limit_cuts_chunks ... FAILED

# 세션을 "요청 행 수보다 적으면 끝"으로 되돌림
test session::tests::byte_cut_chunk_does_not_end_result ... FAILED
```

**바꾸기 전 COPY 동작**(COPY 검사를 뺀 드라이버로 임시 확인): `FROM STDIN` 뒤에는 연결이 닫혔고, `TO STDOUT` 뒤에는 연결이 살아 있었다. 이슈의 "연결이 끊긴다"는 `FROM STDIN`의 경우다.

```
COPY c FROM STDIN: Some(Unexpected(Error { kind: UnexpectedMessage, cause: None })) / 다음 SELECT 1: Ok(Err(ConnectionLost(Error { kind: Closed, cause: None })))
COPY (SELECT 1) TO STDOUT: Some(Unexpected(Error { kind: UnexpectedMessage, cause: None })) / 다음 SELECT 1: Ok(Ok(Some(1)))
```

**받는 시간**(`measure_receive_time`, release, 10만 행 × 20열, 회마다 5번 받은 중앙값)

| | 1 | 2 | 3 |
|---|---|---|---|
| 변경 전(단계 시작 때) | 391.5 ms | 421.9 ms | 412.5 ms |
| 변경 후 | 422.0 ms | 468.2 ms | 430.1 ms |

회차 사이 흔들림(약 8%)이 판정 기준(5%)보다 커서, 전과 후를 번갈아 세 번 다시 쟀다(`git stash`로 바꿔 가며).

| 번갈아 잼 | 1 | 2 | 3 | 중앙값 |
|---|---|---|---|---|
| 변경 전 | 436.3 ms | 420.9 ms | 438.5 ms | 436.3 ms |
| 변경 후 | 434.1 ms | 417.4 ms | 460.2 ms | 434.1 ms |

번갈아 잰 중앙값이 436.3 ms와 434.1 ms라 바이트를 세는 비용은 흔들림 안에 있다. 첫 묶음 크기(측정 쿼리는 1,000행이 4 MiB보다 훨씬 작다)도 그대로다.

**`query_typed_raw` 확인**(2026-11-25, 임시 통합 테스트로 tokio-postgres를 직접 불렀다. 확인 뒤 지웠다)
- 처음 보는 enum 타입(`CREATE TYPE mood AS ENUM ('a', 'b')`) 열을 새 연결에서 받았다.

  ```
  TYPED 10행: Ok(Ok(10)), 5.8146ms
  TYPED 20000행: Err(Elapsed(())), 10.0073674s
  TYPED 200000행: Err(Elapsed(())), 10.0149502s
  ```

  - 2만 행부터 10초 안에 끝나지 않았다. tokio-postgres는 열 정보(RowDescription)를 받은 뒤 모르는 타입을 같은 연결로 조회한다. 그 응답은 지금 결과 뒤에 줄을 서는데, 결과의 응답 채널(크기 1)이 차서 연결 작업이 더 읽지 못한다.
- **열 정보를 얻을 수 없다**: tokio-postgres 0.7.18의 `RowStream`은 열 정보를 내주는 메서드가 없다(`rows_affected`만 있다). 행이 없는 결과는 열 머리글을 알 수 없다.
- **money**: 열 타입을 실행 전에 알아야 소수 자리 질의를 끼울 수 있다. 위와 같은 이유로 끼울 곳이 없다.
- **판단**: 수행계획서 3.10절의 조건(왕복을 늘리지 않고 풀 수 있을 때만 바꾼다)을 맞추지 못해 `prepare` 방식을 둔다. 7단계에서 아키텍처 문서에 적는다.

**전체 확인**

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings                        → 통과
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → 통과
cargo test --workspace                                                       → 모두 통과, 실패 0
  app 169(+1 무시), config 52, core 60(+1 무시), 드라이버 단위 33, 드라이버 목록 1
  드라이버 통합: 취소 8, 연결 7, 쿼리 15, 읽기 전용 4, 스트리밍 6(+2 무시), TLS 16, 타입 7
cargo test -p dadb-app --features frame-probe                                → 194 통과(+1 무시)
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 5단계: 오래 열린 결과를 받아서 버릴 때도 `CHUNK` 한도로 받는다. 가짜 드라이버에 `read_rows`와 `fake slow rows N`을 더한다.
- 7단계 아키텍처 문서: Driver trait(`ChunkLimit`, `finished`, `ClientCopy`), "다음 묶음" 기준, `query_typed_raw`를 쓰지 않는 이유, "결과 메모리의 상한은 #22에서 본다"를 고친다.
