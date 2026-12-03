# Task #27 4단계 보고서: 취소와 읽기 전용

| 항목 | 값 |
|---|---|
| 이슈 | #27 |
| 브랜치 | `task/27-mysql-driver` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_27.md](../plans/task_27.md) |
| 구현계획서 | [task_27_impl.md](../plans/task_27_impl.md) |
| 작성일 | 2026-12-02 |
| 승인 | G1 때의 지시 "응 A로 쭉 진행하자 푸쉬 전까지 ㅇㅇ"에 따라 멈추지 않고 진행(작업 절차 1절 예외) |

## 1. 한 일

**판정: 통과.** 읽기 전용 연결에서 약속한 데이터·스키마 쓰기 10가지가 네 버전 모두에서 거절된다(1792). 늦게 닿은 취소는 다음 문장을 멈추지 않는다(두 서버 20회씩).

- **읽기 전용**(`lib.rs`): 연결 설정 뒤 `SET SESSION TRANSACTION READ ONLY`, 이어 `SELECT @@SESSION.transaction_read_only`가 `1`인지 본다. 아니거나 확인하지 못하면 `ConnectError::ReadOnlyNotApplied`. 연결 시간 제한 안에서 한다. `MySqlConnection::single_value`(첫 행 첫 칸)를 더했다.
- **취소**: 취소 핸들은 3단계에서 만들었다. 이 단계는 늦은 취소, 서버가 멈춘 것과 사용자 취소의 구분, 왕복 시간을 확인했다. 코드 변경은 없다.

**읽기 전용 약속 묶음**(`root`로 연결해 권한 때문에 거절되는 경우를 뺐다)

| 문장 | MySQL 9.7 | MySQL 8.4 | MariaDB 12.3 | MariaDB 11.8 |
|---|---|---|---|---|
| `INSERT`, `UPDATE`, `DELETE`, `REPLACE` | 1792 | 1792 | 1792 | 1792 |
| `CREATE TABLE`, `ALTER TABLE`, `DROP TABLE`, `TRUNCATE` | 1792 | 1792 | 1792 | 1792 |
| `CREATE DATABASE`, `DROP DATABASE` | 1792 | 1792 | 1792 | 1792 |

**기록 묶음**(약속에 넣지 않는다. 결과만 적는다)

| 문장 | MySQL 9.7 | MariaDB 12.3 |
|---|---|---|
| `SET GLOBAL max_connections = …` | 통과 | 통과 |
| `SET PERSIST …`(MySQL) | 통과 | – |
| `SELECT 1 INTO OUTFILE '/tmp/…'` | 거절 1290(`secure_file_priv`, 읽기 전용이 아니다) | **통과**(서버에 파일을 쓴다) |
| `CREATE USER`, `GRANT` | 1792 | 1792 |
| `FLUSH PRIVILEGES` | 통과 | 통과 |
| `CREATE TEMPORARY TABLE` | 1792 | 1792 |

**취소 왕복 시간**(release, 로컬 컨테이너, 쉬는 연결 대상, 20회)

| 서버 | 평문 중앙값 / 최대 | TLS 중앙값 / 최대 |
|---|---|---|
| MySQL 9.7 | 2.74 ms / 25.0 ms | 4.46 ms / 7.1 ms |
| MariaDB 12.3 | 2.71 ms / 23.5 ms | 7.25 ms / 29.1 ms |

새 연결(TCP, TLS, 인증)을 맺어도 로컬에서는 PostgreSQL 취소 요청(6~8 ms)과 비슷하다. 원격 서버에서는 왕복 시간만큼 는다. 4초 제한, 창 닫기 1초 대기와의 관계는 수행계획서 3.7절대로 한계로 적는다(8단계 아키텍처 문서).

## 2. 계획과 달라진 점

- **임시 테이블**: 계획은 "임시 테이블의 DML은 MySQL이 허용한다(한계)"였다. 두 서버 모두 읽기 전용에서 `CREATE TEMPORARY TABLE` 자체를 거절해(1792), 그 한계는 없다. 대신 기록 묶음에서 통과한 것(`SET GLOBAL`·`SET PERSIST`, `FLUSH`, MariaDB `SELECT … INTO OUTFILE`)을 한계로 적는다.
- **`cancel_while_streaming` 시험은 따로 두지 않았다.** 서버는 행을 네트워크 버퍼(약 16 KB)가 찰 때 보내므로 "행을 받는 중의 취소"는 `next_chunk`를 기다리는 동안의 취소다. 3단계 `cancel_stops_query`가 바로 그 경우다(멈춤 에러가 `next_chunk`에서 온다).
- `cancel_on_idle_connection_is_harmless`는 `late_kill_does_not_stop_next_statement`(쉬는 연결에 취소 → 다음 문장 정상, 20회)에 합쳤다.
- 읽기 전용 시험은 `root`로 연결했다. 시험 사용자(`dadb`)는 DB를 만들 권한이 없어, 거절이 읽기 전용 때문인지 권한 때문인지 가를 수 없기 때문이다.
- 결과를 출력하는 시험 도우미 둘은 `clippy::print_stdout`을 `expect`로 두었다(보고서에 옮길 출력).

## 3. 테스트와 확인 결과

구현 전(읽기 전용 걸기 없음):

```
cargo test -p dadb-driver-mysql --no-fail-fast --test read_only --test cancel
test mariadb_previous_refuses_writes ... FAILED
test mariadb_latest_refuses_writes ... FAILED
test mysql_previous_refuses_writes ... FAILED
test mysql_latest_refuses_writes ... FAILED
test result: FAILED. 3 passed; 4 failed
(tests\cancel.rs: ok. 8 passed; 1 ignored — 3단계 취소 핸들로 통과)
```

구현 뒤:

```
cargo test -p dadb-driver-mysql --no-fail-fast --test read_only -- --nocapture
MySql("9.7") 거절 번호: [("INSERT INTO ro VALUES (2, 2)", Some(1792)), … ("DROP DATABASE ro_db", Some(1792))]
MySql("8.4") 거절 번호: [… 모두 Some(1792)]
MariaDb("12.3") 거절 번호: [… 모두 Some(1792)]
MariaDb("11.8") 거절 번호: [… 모두 Some(1792)]
test result: ok. 7 passed; 0 failed

cargo test -p dadb-driver-mysql --release --test cancel -- --ignored cancel_round_trip_time --nocapture
MySql("9.7") Disable: 취소 왕복 중앙값 2.7391ms, 최대 25.0301ms
MySql("9.7") Require: 취소 왕복 중앙값 4.4552ms, 최대 7.1107ms
MariaDb("12.3") Disable: 취소 왕복 중앙값 2.7113ms, 최대 23.4602ms
MariaDb("12.3") Require: 취소 왕복 중앙값 7.2493ms, 최대 29.1077ms
```

`tests/cancel.rs`에 더한 것: `late_kill_does_not_stop_next_statement`(MySQL 9.7·MariaDB 12.3, 20회), `server_stops_are_not_cancelled`(MySQL `max_execution_time` → 3024, MariaDB `max_statement_time` → 1969, 다른 세션의 `KILL QUERY` → 1317, 셋 다 `Cancelled`가 아니라 서버 에러), `cancel_round_trip_time`(측정용).

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings   # 경고 없음
cargo test --workspace --no-fail-fast                    # exit=0
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 8단계 아키텍처 문서의 MySQL 읽기 전용 한계: `SET GLOBAL`·`SET PERSIST`·`FLUSH`는 막지 않고, MariaDB는 `SELECT … INTO OUTFILE`로 서버에 파일을 쓸 수 있다. 권한 경계가 아니다.
- 6단계에서 `ConnectionConfig`가 바뀌면 `apply_read_only`가 읽는 `config.access`는 그대로다(대상 밖의 칸).
