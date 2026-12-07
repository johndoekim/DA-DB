# Task #54 1단계 보고서: 관찰기의 모르는 상태와 취소 전제 확인

| 항목 | 값 |
|---|---|
| 이슈 | #54 |
| 브랜치 | `task/54-idle-cancel-stale-result` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_54.md](../plans/task_54.md) |
| 구현계획서 | [task_54_impl.md](../plans/task_54_impl.md) |
| 작성일 | 2026-12-07 |
| 승인 | 작업지시자의 "응 쭉 진행해줘" 지시(2026-12-07)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **PostgreSQL 관찰기**(`ready.rs`): `ReadyLog::go_blind`가 상태 칸을 "트랜잭션 안"으로 둔다(수행계획서 3.3 A).
  - 경계를 잃으면 앞으로의 상태를 알 수 없다. 잃을 작업이 있다고 보는 쪽이 안전하다. 화면은 연결을 버리기 전에 묻고, 2단계부터는 오래 열린 결과를 취소하지 않고 받아서 버린다.
  - 테스트: `blind_log_is_in_transaction`(유휴 기록 뒤 경계를 잃으면 "트랜잭션 안"). 실제 바이트로 경계를 잃는 기존 `lost_frames_make_log_blind`에도 같은 확인을 더했다.
- **드라이버 전제 확인 테스트**
  - PostgreSQL `large_result_is_not_read_ahead`(기존, 트랜잭션 밖에서 받기를 멈춘 1천만 행 결과를 취소): 받는 동안과 취소로 끝난 뒤 상태 칸이 `Idle`인지 확인을 더했다.
  - PostgreSQL `returning_rows_ignore_cancel_while_sending`(새): 트랜잭션 밖의 `DELETE FROM big RETURNING id, pad`(100만 행)를 첫 묶음 뒤 서버가 `ClientWrite`로 기다리는 중에 취소하고 이어 읽는다. **결과는 끝까지 오고(`Ok(None)`) `DELETE`는 커밋된다**(2절).
  - MySQL `open_result_cancel`(새, MySQL 9.7과 MariaDB 12.3). 넓은 10만 행(약 100 MB)의 첫 묶음을 받고 500 ms 둔 뒤 취소하고 끝까지 읽는다.
    - 트랜잭션 밖: `Cancelled`로 끝나고 받은 행이 10만보다 적다. 칸은 `Idle`이고 다음 `SELECT 1`이 된다.
    - 트랜잭션 안(`BEGIN`, `INSERT INTO kept VALUES (1)` 뒤): `Cancelled`, 칸은 `InTransaction`. `COMMIT` 뒤 `kept`에 1이 남는다. `KILL QUERY`는 그 문장만 멈춘다(이슈의 조사와 같다).
    - MariaDB만: 트랜잭션 밖의 `DELETE FROM wide RETURNING n, pad`를 같은 방법으로 취소하면 `Cancelled`로 끝나고 문장이 되돌려진다(10만 행이 남는다).
  - SQLite `open_result_is_cancelled`(기존, 트랜잭션 밖 읽기 취소): 취소로 끝난 뒤 칸이 `Idle`이고 다음 `SELECT 1`이 되는지 확인을 더했다. 트랜잭션 안 읽기 취소(`cancelled_read_keeps_the_transaction`)와 열린 `RETURNING` 취소(`cancelled_returning_is_rolled_back`)는 기존 테스트가 이미 본다.

**드라이버마다 확인한 취소의 영향**(오래 열린 결과를 받다가 멈춘 상태에서 취소)

| | 트랜잭션 밖의 읽기 | 트랜잭션 안의 읽기 | 트랜잭션 밖의 쓰기 결과(`RETURNING`) |
|---|---|---|---|
| PostgreSQL | 곧 취소로 끝남, 유휴 | 트랜잭션이 실패 상태(기존 `cancel_inside_transaction_aborts_it`) | 취소를 받지 않음. 끝까지 보내고 커밋 |
| MySQL·MariaDB | 곧 취소로 끝남, 유휴 | 문장만 멈춤, 트랜잭션과 앞의 변경은 남음 | MariaDB: 취소로 끝나고 되돌려짐 |
| SQLite | 곧 취소로 끝남, 유휴 | 문장만 멈춤(기존) | 취소로 끝나고 되돌려짐(기존) |

## 2. 계획과 달라진 점

- **PostgreSQL `RETURNING`은 예상과 달랐다.** 계획은 "취소로 끝나고 되돌려진다"를 기대했고, 다르면 관찰한 동작으로 고정하고 멈추지 않기로 했다(구현계획서 1단계 5).
  - 세 번 돌려 세 번 모두 `ended=Ok(None) left=[[Int(0)]]`였다. PostgreSQL 서버는 `RETURNING` 행을 문장을 끝까지 실행해 모아 둔 뒤 보낸다. 보내는 동안에는 취소를 받지 않고, 문장 끝에 커밋한다.
  - 그래서 테스트 이름을 `cancelled_returning_after_first_chunk`에서 `returning_rows_ignore_cancel_while_sending`으로 바꾸고 "끝까지 오고 커밋된다"를 고정했다.
  - 설계(쓰기 결과는 취소하지 않는다)는 바뀌지 않는다. PostgreSQL에서는 쓰기 결과를 취소해도 잃지 않지만 멈추지도 않는다. SQLite와 MariaDB는 취소하면 되돌린다.
- **MariaDB `RETURNING` 확인을 더했다.** PostgreSQL 결과로 "쓰기를 빼는 까닭" 하나가 빠져서, 같은 컨테이너에서 근거를 하나 더 확인했다. 계획에는 없었다.

## 3. 테스트와 확인 결과

관찰기 단위 테스트(구현 전, RED):

```
test ready::tests::blind_log_does_not_wait ... ok
test ready::tests::blind_log_is_in_transaction ... FAILED
test ready::tests::lost_frames_make_log_blind ... FAILED
  left: Idle
 right: InTransaction
test result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 47 filtered out
```

구현 뒤(GREEN): `cargo test -p dadb-driver-postgres --lib` → `test result: ok. 50 passed; 0 failed`

PostgreSQL `RETURNING` 확인(처음 쓴 기대값 "취소로 끝나고 되돌려짐"으로 세 번):

```
PROBE ended=Ok(None) left=[[Int(0)]]
PROBE ended=Ok(None) left=[[Int(0)]]
PROBE ended=Ok(None) left=[[Int(0)]]
```

MariaDB `RETURNING` 확인(처음 돌림):

```
PROBE MariaDb("12.3") ended=Err(Cancelled) received=21000 left=[[Int(100000)]]
test mariadb_latest_open_result_cancel ... ok
test mysql_latest_open_result_cancel ... ok
```

고정한 뒤 전제 테스트:

```
cargo test -p dadb-driver-postgres --test cancel --test streaming -- returning_rows_ignore_cancel_while_sending large_result_is_not_read_ahead
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 8 filtered out; finished in 12.36s
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 7 filtered out; finished in 7.89s
cargo test -p dadb-driver-sqlite --test cancel
test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 5.35s
cargo test -p dadb-driver-mysql --test cancel -- open_result_cancel
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 17.62s
```

전체 확인: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`(종료 코드 0), `cargo test --workspace`(아래)

```
cargo test --workspace → 종료 코드 0
테스트 바이너리 68개: 통과 1,154, 실패 0, 무시 18(측정용)
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계의 판단(유휴이고 읽기 문장이거나 읽기 전용 연결이면 취소)은 이 단계에서 확인한 전제 위에 선다. 기준은 바꾸지 않는다.
- PostgreSQL에서 오래 열린 쓰기 결과(`RETURNING`)는 받아서 버리든 취소하든 서버가 끝까지 보낸다. 쓰기 결과는 지금처럼 받아서 버린다.
- MySQL `autocommit = 0`(구현계획서 검토 시 주의할 점 5): 칸이 `Idle`인 채 SELECT가 트랜잭션을 열어도, `KILL QUERY`는 트랜잭션 안에서도 그 문장만 멈춘다(위 표). 그래서 잃는 것이 없다.
