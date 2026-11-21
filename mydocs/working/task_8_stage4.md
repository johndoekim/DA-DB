# Task #8 4단계 보고서: 스트리밍 확인과 측정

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

- **`crates/drivers/postgres/tests/streaming.rs`** (새 파일)
  - `HUNDRED_K_SQL`: 10만 행 × 20열. 열은 구현계획서 4단계 표 그대로이고, `expected_row(g)`가 기대값을 만든다.
  - `hundred_thousand_rows_arrive_in_chunks`: 1,000행 묶음 100개를 `ResultRows`에 붙인다. 묶음마다 20열·1,000행이고, 5개 행(1, 1000, 1001, 50000, 100000)의 20열이 기대값과 같다. UUID 열은 변형만 본다.
  - `large_result_is_not_read_ahead`: 1천만 행 쿼리에서 첫 묶음을 받은 뒤 백엔드 상태가 `active`다. 취소하면 `Cancelled`로 끝나고, 같은 연결로 다음 쿼리가 된다.
  - `dropped_stream_leaves_connection_usable`: 10만 행 결과를 한 묶음만 받고 버린 뒤, 다음 쿼리가 30초 안에 끝난다.
  - `large_values_arrive_intact`: 100만 글자(약 3MB) `text` 5행, 200만 바이트 `bytea`가 온전하다.
  - `measure_receive_time`(`#[ignore]`, 측정용): 10만 행 수신 5회와 서버 실행 시간(`EXPLAIN ANALYZE`)
- 드라이버 코드는 바꾸지 않았다. 2·3단계 구현으로 모두 통과했다.

## 2. 계획과 달라진 점

- **`measure_receive_time`에 서버 실행 시간을 더했다.** 수신 시간 가운데 서버가 값을 만드는 몫을 가르려고 `EXPLAIN (ANALYZE, TIMING OFF)`의 `Execution Time`을 함께 찍는다.

## 3. 테스트와 확인 결과

**테스트가 실제로 잡는지 확인**: 처음부터 통과했으므로 `next_chunk`가 `max_rows`의 두 배를 모으도록 잠시 바꿔 돌렸다. 확인한 뒤 `git checkout`으로 되돌렸다.

```
test hundred_thousand_rows_arrive_in_chunks ... FAILED
assertion `left == right` failed
  left: (20, 2000)
 right: (20, 1000)
```

**GREEN**: `cargo test -p dadb-driver-postgres --test streaming -- --nocapture`

```
test measure_receive_time ... ignored, 측정용. release 빌드에서 --ignored로 돌린다
test large_values_arrive_intact ... ok
test dropped_stream_leaves_connection_usable ... ok
test hundred_thousand_rows_arrive_in_chunks ... ok
취소 전까지 받은 행: 35000
test large_result_is_not_read_ahead ... ok
test result: ok. 4 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 8.75s
```

`cargo test --workspace`: app 22, core 26, 드라이버 단위 12, cancel 6, connect 4, query 8, streaming 4(+측정 1 무시), types 2 모두 통과.

- `cargo fmt --all`: 적용
- `cargo clippy --workspace --all-targets -- -D warnings`: 경고 없음(`expected_row`의 `unwrap` 3곳을 `expect`로 바꾼 뒤)

### 측정 (release, Windows, Docker Desktop의 `postgres:18-alpine`)

**쿼리 취소**: `cargo test --release -p dadb-driver-postgres --test cancel -- --nocapture`

| 항목 | 값 | 기준 |
|---|---|---|
| 취소를 부른 뒤 `state`가 `active`가 아니게 될 때까지, 10회 최댓값 | **30.2 ms** | 1초 미만(로드맵 합격 기준) |
| 같은 10회 중앙값 | 28.9 ms | - |

상태는 10ms마다 확인하므로 실제 시간은 이보다 최대 10ms 짧다. debug 빌드(2단계)도 최댓값 30.8ms로 거의 같다. 시간은 대부분 취소 요청용 새 TCP 연결과 서버의 신호 처리이고 드라이버 코드는 아니다.

**10만 행 × 20열 수신** (목표 없음, 참고값): `cargo test --release -p dadb-driver-postgres --test streaming measure_receive_time -- --ignored --nocapture`

```
10만 행 수신: [382.23ms, 381.8243ms, 386.2081ms, 393.6302ms, 389.1773ms]
중앙값 386.2081ms
서버 [Text("Execution Time: 196.051 ms")]
```

- 중앙값 386ms 가운데 196ms는 서버가 값을 만드는 시간이다(`md5`, `json_build_object` 등). 나머지 약 190ms가 전송(Docker Desktop 포트 포워딩)과 드라이버 변환이다.
- 실제 원격 DB에서는 네트워크가 정한다. 이 값은 드라이버 변환이 화면 체감에 걸림돌이 되지 않는지 보는 참고값이다.

**스트리밍**: 1천만 행 쿼리에서 첫 1,000행을 받았을 때 서버는 아직 `active`였다. 취소하기까지 받은 행은 35,000행(전체의 0.35%)이다. 결과 전체를 미리 읽어 오지 않는다.

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 큰 값(검토 5): 묶음은 행 수로만 자른다. 3MB짜리 값 1,000행이면 묶음 하나가 3GB가 된다. 이번에는 값이 온전한지만 확인했다. 바이트 기준 묶음은 최종 보고서 남은 일(Phase 1)에 적는다.
- 버린 결과(`dropped_stream_leaves_connection_usable`): 10만 행은 남은 행을 버리는 데 금방 끝났다. 1천만 행을 버리면 남은 행을 모두 받아서 버리므로 오래 걸린다. 버릴 때 자동으로 취소할지는 #9에서 정한다(수행계획서 3.5절).
