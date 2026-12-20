# Task #75 구현계획서: 실행·드라이버 다듬기

| 항목 | 값 |
|---|---|
| 이슈 | #75 |
| 브랜치 | `task/75-exec-driver-polish` |
| 마일스톤 | P2 |
| 수행계획서 | [task_75.md](task_75.md) |
| 작성일 | 2026-12-14 |
| 승인 | 2026-12-12 작업지시자의 이어서 진행 지시로 진행한다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외). 이 작업은 예외(이어서 진행 지시)로 단계 보고서를 쓰고 커밋한 뒤 다음 단계로 간다.

**목표:** P1에서 남은 실행·드라이버 결함 21개를 고쳐, #76 SQL Server 드라이버가 따를 취소 순서·문장 판별·드라이버 구조를 바로잡는다.

## 공통 제약

- `app`은 드라이버 크레이트를 직접 쓰지 않는다. 새 드라이버 능력은 core trait의 기본 구현이 있는 메서드로 더한다(`Connection::close`, `ResultStream::fully_read`).
- 악의적·엉뚱한 서버 값은 패닉 없이 `DecodeError`(그 결과의 에러)로 다룬다. 디버그 빌드의 넘침도 패닉이다.
- 비밀번호와 토큰은 새 에러 글·알림에 넣지 않는다. 21-10은 서버가 보낸 메시지(`DbError::message`)만, 22-14는 `CancelError`의 글만 붙인다.
- 테스트 밖에서 `unwrap()`을 쓰지 않는다. 상태는 `bool` 대신 열거형으로 든다. 사용자 글은 지금 말투(평서형 "…다")를 따른다.
- 새 의존성은 없다.
- 단계마다 바꾼 코드를 하나씩 되돌려 새 테스트가 잡는지 본다(변이 확인).

## 검토 시 주의할 점

- **294276년 `timestamptz`**: 글로 보이되 시간대 오프셋 없이 UTC(`+00`)로 보인다(1단계).
- **앞 차원 0 배열**: `[0, 2^31-1, …]` 모양이 빈 배열 `{}`로 보이고 패닉하지 않는다(1단계).
- **본문 안 `NEW.end`**: 트리거 본문에서 `SET NEW.end = 1;`이 블록 끝으로 세지지 않는다(3단계).
- **취소 연결의 DB가 지워짐**: 프로필 DB를 지운 뒤에도 취소가 된다(2단계 통합 테스트).
- **막힌 취소 뒤 세션 버리기**: 5초를 기다리지 않고 `Closed`로 끝난다(5단계).
- **버리는 중 취소**: 앞 결과를 버리는 동안 누른 취소가 새 문장을 실행하지 않는다(5단계 통합 테스트, 두 DB).

---

## 1단계: PostgreSQL 값 읽기(21-1, 21-3, 21-4, 21-5, 21-9)

**파일**
- 수정: `crates/drivers/postgres/src/decode.rs`(`epoch_micros`, `decoder_for`, 새 디코더), `crates/drivers/postgres/src/decode/nested.rs`(깊이), `crates/drivers/postgres/src/connection.rs`(`money_scale`), `crates/core/src/value/nested.rs`(`Array::new`, `write_dims`)
- 새 파일(필요하면): `crates/drivers/postgres/src/decode/extra.rs`(macaddr·bit·pg_lsn·기하·tsvector)
- 테스트: 같은 파일의 `tests`, `crates/drivers/postgres/tests/types.rs`

- [ ] **1. 테스트 작성**
  - `timestamp_beyond_i64_shows_text`: 294276-12-31 23:59:59.999999(2000년 기준 마이크로초)를 `Value::Other("294276-12-31 23:59:59.999999")`로, `timestamptz`는 끝에 `+00`. 294247년 앞의 값은 지금처럼 `Value::Timestamp`. 기존 `timestamp_shifts_epoch_and_keeps_infinity`의 에러 기대를 바꾼다.
  - `zero_length_dimension_is_empty_array`(driver `decode/nested.rs`): 차원 `[0, 2^31-1, 2^31-1, 2^31-1]` → 빈 배열, 표시 `{}`. core `array_new_checks_shape`에 0 길이 차원 → 빈 모양.
  - `nesting_deeper_than_limit_is_an_error`: `record` 안 `record`를 33겹 만든 이진 값 → `DecodeError`, 32겹은 읽힌다.
  - `money_uses_server_scale`(통합): 그대로 통과. 왕복 수는 `simple_query` 사용으로 코드에서 본다(단위로 재지 않는다).
  - 새 타입 단위 테스트: `macaddr`(`08:00:2b:01:02:03`), `macaddr8`, `bit`·`varbit`(`B'101'` → `101`, 길이 0), `pg_lsn`(`16/B374D848`), `point`(`(1,2.5)`), `line`(`{1,-1,0}`), `lseg`(`[(0,0),(1,1)]`), `box`(`(1,1),(0,0)`), `path` 열림·닫힘(`[(0,0),(1,1)]`, `((0,0),(1,1))`), `polygon`(`((0,0),(1,0),(1,1))`), `circle`(`<(0,0),2>`), `tsvector`(`'a':1A,2 'b'`, 위치 없는 어휘, 따옴표·역슬래시 이스케이프).
  - 통합 테스트 `extra_types_match_server_text`(`tests/types.rs`): 위 타입마다 몇 값을 `SELECT v, v::text`로 받아 두 열의 글이 같은지 본다. 배열(`macaddr[]`)과 `record` 안에서도 본다. `float8` 지수 값(`point(1e20, -0.5)`)도 넣는다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-postgres --lib` → 새 디코더가 없어 실패, 범위 밖 시각이 에러.
- [ ] **3. 구현**
  - `epoch_micros`: 넘치면 `Moment::Beyond(String)`. 2000년 기준 마이크로초를 `div_euclid(86_400_000_000)`로 일 수와 하루 안 마이크로초로 나누고, core `Date`·`Time`의 표시로 `"{date} {time}"`을 만든다(`timestamptz`는 `+00`을 붙인다).
  - core `Array::new`와 드라이버 `array()`: 차원 중 길이 0이 있으면 빈 배열로 만든다. `write_dims`는 `saturating_mul`로 곱한다.
  - `record`·`composite`·`array` 디코더에 `depth: u8`를 넘기고 `MAX_NESTING = 32`를 넘으면 `DecodeError::TooDeep`.
  - `money_scale`: `client.simple_query(MONEY_SCALE_SQL)`의 첫 행 첫 열을 읽는다.
  - `decoder_for`에 새 타입 OID(`MACADDR`, `MACADDR8`, `BIT`, `VARBIT`, `PG_LSN`, `POINT`, `LINE`, `LSEG`, `BOX`, `PATH`, `POLYGON`, `CIRCLE`, `TS_VECTOR`)와 그 배열을 더한다. 숫자 글은 지금 `float8` 표시 함수를 쓴다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-core value::`, `cargo test -p dadb-driver-postgres`(Docker).
- [ ] **5. 변이 확인, 단계 보고서, 커밋**: `Task #75: 1단계 - PostgreSQL 값 읽기`

## 2단계: MySQL·MariaDB 드라이버(27-10, 27-11, 27-15, 27-17, 27-16)

**파일**
- 수정: `crates/core/src/driver.rs`(`Connection::close`), `crates/drivers/mysql/src/{connection.rs, cancel.rs, lib.rs, packet.rs, decode.rs, command.rs}`, `crates/app/src/session.rs`(연결을 버리는 자리), `crates/app/src/fake_driver.rs`(닫기 기록)
- 테스트: `crates/drivers/mysql/src/{packet.rs, decode.rs, cancel.rs, tests.rs}`, `crates/drivers/mysql/tests/cancel.rs`, `crates/app/src/session/tests/`

- [ ] **1. 테스트 작성**
  - `quit_is_sent_on_close`(통합, MySQL 최신·MariaDB 최신): 연결 → `close()` → 서버 `SHOW GLOBAL STATUS LIKE 'Aborted_clients'`가 늘지 않는다. 열린 결과가 있으면 보내지 않고 닫는다.
  - `kill_connection_quits`(통합): 취소 뒤 `Aborted_clients`가 늘지 않는다.
  - `cancel_works_after_database_dropped`(통합): 프로필 DB로 연결 → 그 DB를 다른 연결로 지움 → `SELECT SLEEP(30)` 취소가 된다.
  - `payload_buffer_shrinks_after_large_packet`(`packet.rs`): 2 MiB 패킷을 읽은 뒤 작은 패킷을 읽으면 버퍼 용량이 한도 이하다.
  - `huge_time_is_out_of_range`(`decode.rs`): 시 `u32::MAX`인 `TIME` → `DecodeError::OutOfRange`, 패닉 없음.
  - `tls_modes_and_failures`를 MariaDB 최신에서도 돈다. `late_kill_does_not_stop_next_statement`를 이전 LTS(MySQL 8.4, MariaDB 11.8)에서도 돈다.
  - 세션 `close_is_called_when_session_drops`(가짜 드라이버): 끊기·지우기에서 `close`가 한 번 불린다. `close`가 멈춰도 1초 뒤 세션이 끝난다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-mysql --lib`, 세션 테스트.
- [ ] **3. 구현**
  - core `Connection`: `async fn close(&mut self) {}` 기본 구현. 문서에 "버리기 직전에 한 번, 열린 결과가 없을 때만 의미가 있다".
  - MySQL `close`: `leftover`가 비었으면 `COM_QUIT` 패킷을 쓰고 흘려 보낸다(답을 기다리지 않는다). `kill()`도 `KILL QUERY` 뒤 같은 패킷을 쓴다.
  - `lib.rs`: 취소 연결의 대상에서 DB를 비운다.
  - `packet.rs`: 패킷 하나를 읽기 시작할 때 `payload` 용량이 `KEEP_OUT_CAPACITY`보다 크면 그 크기로 줄인다.
  - `decode.rs` `clock_micros`: `checked_mul`·`checked_add`로 넘치면 `OutOfRange`.
  - 세션: 연결을 버리는 자리에서 `tokio::time::timeout(CLOSE_WAIT = 1초, connection.close())`.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-driver-mysql`(Docker), `cargo test -p dadb-app session::`.
- [ ] **5. 변이 확인, 단계 보고서, 커밋**: `Task #75: 2단계 - MySQL 드라이버`

## 3단계: 문장 판별과 확인 창(27-13, 27-14, 20-8)

**파일**
- 수정: `crates/core/src/sql_check/mod.rs`(`Risk`, `mysql_statement_ranges`, 파티션), `crates/app/src/run_guard.rs`(`statement_preview`), `crates/app/src/confirm_dialog.rs`
- 테스트: `crates/core/src/sql_check/{tests.rs, mysql_tests.rs}`, `run_guard.rs` 테스트

- [ ] **1. 테스트 작성**
  - `mysql_truncate_partition_asks`: `ALTER TABLE t TRUNCATE PARTITION p0` → `Truncate` 위험. `ALTER TABLE t ANALYZE PARTITION p0`은 묻지 않는다.
  - `mysql_names_event_begin_end_split`: `CREATE TABLE event (begin INT, end INT); INSERT INTO event VALUES (1, 2); SELECT begin, end FROM event;` → 세 문장. `ALTER TABLE event ADD COLUMN x INT; SELECT 1` → 두 문장.
  - `mysql_trigger_body_with_dotted_end`: `CREATE TRIGGER t BEFORE INSERT ON x FOR EACH ROW BEGIN SET NEW.end = 1; END; SELECT 1` → 두 문장.
  - 기존 `mysql_trigger_and_event_bodies`, `mysql_procedure_body_is_one_statement`, `mysql_begin_transaction_is_not_block`은 그대로 통과.
  - `risk_points_at_keyword`: `WITH a AS (…20줄…) DELETE FROM t` → `Risk`의 위치가 `DELETE` 줄. PostgreSQL·MySQL·SQLite 방언의 `DROP`·`TRUNCATE`·WHERE 없는 `UPDATE`·`DELETE`마다 위치가 그 키워드다.
  - `statement_preview_shows_risky_line`(`run_guard.rs`): 위 문장 → `["WITH a AS (", "…", "DELETE FROM t"]`. 키워드가 첫 3줄 안이면 지금과 같다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core sql_check`, `cargo test -p dadb-app run_guard`.
- [ ] **3. 구현**
  - `Risk`에 `pub at: usize`(문장 안 키워드의 바이트 위치)를 더하고 판별하는 곳마다 채운다.
  - `mysql_statement_ranges`: 문장 첫 단어가 `CREATE`·`ALTER`일 때 건너뛸 단어(`OR`, `REPLACE`, `DEFINER`, `=`, 이름, `AGGREGATE`, `ALGORITHM`, `SQL`, `SECURITY`, `DEFINER`, `IF`, `NOT`, `EXISTS`)를 넘긴 첫 객체 종류 단어가 `PROCEDURE`·`FUNCTION`·`TRIGGER`·`EVENT`일 때만 본문 모드. 본문 안에서 앞 토큰이 `.`인 단어와 따옴표 이름은 블록 단어가 아니다.
  - `TRUNCATE PARTITION`: `ALTER` 문장에서 `TRUNCATE` 다음 `PARTITION`이면 `Truncate` 위험(MySQL).
  - `statement_preview(sql, risk)`: 키워드 줄이 `PREVIEW_LINES` 안이면 지금처럼, 아니면 첫 줄, `…`, 키워드 줄.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-core`, `cargo test -p dadb-app run_guard confirm`.
- [ ] **5. 변이 확인, 단계 보고서, 커밋**: `Task #75: 3단계 - 문장 판별과 확인 창`

## 4단계: 연결 끊김과 읽기 전용 안내(21-10, 20-7, 22-3)

**파일**
- 수정: `crates/core/src/error.rs`(끊긴 까닭), `crates/drivers/postgres/src/{error.rs, lib.rs}`, `crates/drivers/mysql/src/lib.rs`, `crates/app/src/{query_state.rs, connection_panel.rs}`, `crates/drivers/net/src/tcp.rs`, `mydocs/tech/architecture.md`
- 테스트: `query_state.rs`, `connection_panel.rs`, `postgres/tests/query.rs`, `postgres/tests/read_only.rs`, `mysql/tests/read_only.rs`

- [ ] **1. 테스트 작성**
  - `connection_loss_is_reported`(PG 통합): `pg_terminate_backend` 뒤 에러의 서버 메시지가 `terminating connection due to administrator command`다.
  - `query_error_texts`: 서버 메시지가 있는 `ConnectionLost` → `연결이 끊겼습니다(서버: terminating connection due to administrator command). 다시 연결한다`. 없으면 지금 글.
  - `read_only_check_lost_connection_is_not_pooler`(PG·MySQL 통합 또는 단위): 확인 쿼리 전에 서버가 연결을 끊으면 `ConnectionError::Lost`(새 변형, 또는 기존 끊김 변형)이고 `ReadOnlyNotApplied`가 아니다.
  - `connect_error_texts`: 새 변형의 글.
- [ ] **2. 테스트 실패 확인**
- [ ] **3. 구현**
  - core `QueryError::ConnectionLost`의 원인에서 서버 메시지를 꺼내는 길: 드라이버가 `ServerClosed { message }`처럼 서버 메시지를 담은 원인을 넣고, `QueryError::lost_reason() -> Option<&str>`로 꺼낸다(core 타입, app은 그것만 본다).
  - PostgreSQL `verify_read_only`, MySQL `apply_read_only`: 에러가 연결 끊김·입출력이면 끊김 에러, 서버가 설정을 거절했으면 지금처럼 `ReadOnlyNotApplied`.
  - `tcp.rs` 주석과 `architecture.md`의 "tokio-postgres와 같다"를 실제 동작으로 고친다.
- [ ] **4. 테스트 통과 확인**
- [ ] **5. 변이 확인, 단계 보고서, 커밋**: `Task #75: 4단계 - 연결 끊김과 읽기 전용 안내`

## 5단계: 실행·취소(22-2, 27-12, 22-14, 28-8, 22-7)

**파일**
- 수정: `crates/app/src/cancel_gate.rs`, `crates/drivers/{postgres,mysql}/src/connection.rs`, `crates/core/src/driver.rs`(`ResultStream::fully_read`), `crates/drivers/sqlite/src/connection.rs`, `crates/app/src/{session.rs, query_state.rs, result_panel.rs, main_view.rs, fake_driver.rs}`
- 테스트: `cancel_gate.rs` 테스트, `postgres/tests/cancel.rs`, `mysql/tests/cancel.rs`, `sqlite/tests/streaming.rs`, `session/tests/`, `main_view` 화면 테스트

- [ ] **1. 테스트 작성**
  - `cancel_wakes_waiting_begin`·`close_wakes_waiting_begin`(`cancel_gate.rs`): 끝나지 않는 취소가 나가 있는 동안 `begin`을 기다리게 하고, 그 실행을 취소하면 `Cancelled`, 세션을 버리면 `Closed`가 바로(5초 안이 아니라 100 ms 안) 돌아온다.
  - `cancel_while_discarding_does_not_run_next`(PG·MySQL 통합): 큰 결과를 열어 둔 채 다음 문장(`INSERT`)을 실행하고, 앞 결과를 버리는 동안 취소 → `Cancelled`이고 `INSERT`가 실행되지 않았다.
  - `slow_cancel_is_noticed`(세션·화면, 가짜 드라이버): 가짜 취소가 3초 넘게 걸리거나 실패하면 알림 줄에 `취소 요청이 N초 걸렸다` 또는 `취소 요청이 실패했다: …`.
  - `fully_read_result_is_not_idle_closed`(세션): `fully_read`인 열린 결과는 5분 뒤에도 닫지 않고 글에 "5분"이 없다. SQLite 통합: 작은 결과는 미리 읽기가 끝나면 `fully_read() == true`.
  - 22-7 (a) `error_in_second_statement_after_korean_moves_cursor_there`, (b) `fake_cancel_on_idle_connection_is_dropped`, (c) `run_with_no_statements_stays_idle`.
- [ ] **2. 테스트 실패 확인**
- [ ] **3. 구현**
  - `cancel_locked`·`close`가 `settled.notify_waiters()`도 부른다.
  - 드라이버 `execute`: 앞 결과를 버린 뒤 `self.cancel.was_requested()`면 새 문장을 쓰지 않고 `Err(QueryError::Cancelled)`. PostgreSQL은 앞 결과(포털·스트림)를 먼저 끝까지 닫는다.
  - `CancelGate::send`: 걸린 시간과 결과를 재어 느리거나 실패하면 `CancelReport`를 세션 이벤트로 보낸다(만들 때 받은 보고 함수).
  - core `ResultStream::fully_read(&self) -> bool { false }`. SQLite는 미리 읽기가 끝까지 읽었으면 `true`. 세션은 묶음마다 이 값을 `QueryState::Streaming`에 넘기고, `true`면 쉬어도 닫지 않는다. 글은 `N행 받음(더 있음)`.
  - 가짜 취소는 연결이 실행 중일 때만 깨운다. `MainView::run`·`ResultPanel::run`은 빈 목록이면 시작하지 않는다.
- [ ] **4. 테스트 통과 확인**
- [ ] **5. 변이 확인, 단계 보고서, 커밋**: `Task #75: 5단계 - 실행과 취소`

## 6단계: 측정, 문서, 최종 검토

- [ ] 자식 세션에서 `main`과 번갈아: `check_cancel.ps1`(PostgreSQL 컨테이너), 콜드 스타트, 대기 메모리, 실행 파일 크기.
- [ ] 문서: `architecture.md`(값 표시, 문장 판별, 취소 순서, 연결 닫기, 다 읽은 결과), `roadmap.md`.
- [ ] 새 서브에이전트로 최종 검토(읽기만) → 반영.
- [ ] 전체 확인: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, frame-probe clippy, `cargo test --workspace`.
- [ ] 단계 보고서, 커밋: `Task #75: 6단계 - 측정, 문서, 최종 검토`

## 마무리: 최종 보고서와 PR

- [ ] `mydocs/report/task_75_report.md`, 커밋 `Task #75: 최종 보고서`.
- [ ] push, PR(`closes #75`), CI 통과 뒤 머지.
