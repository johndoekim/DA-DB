# Task #63 1단계 보고서: core 커밋 방식과 드라이버 구현

| 항목 | 값 |
|---|---|
| 이슈 | #63 |
| 브랜치 | `task/63-manual-commit` |
| 마일스톤 | P2 |
| 수행계획서 | [task_63.md](../plans/task_63.md) |
| 구현계획서 | [task_63_impl.md](../plans/task_63_impl.md) |
| 작성일 | 2026-12-08 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08, "여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 1.1 core

- `CommitMode { Auto, Manual }`(`transaction.rs`, 기본 `Auto`), `ConnectionConfig::commit`. 연결 설정 리터럴은 모두 `Auto`를 넣었다(앱의 저장 연결 값은 2단계).
- `Connection::commit_mode()`, `Connection::set_commit_mode(mode)`. 열린 결과가 연결을 빌리는 동안에는 부를 수 없다(타입으로 막힌다).
- `Driver::read_cancel_keeps_transaction()`: 트랜잭션 안의 읽기를 취소해도 트랜잭션이 남는지(54-3). 기본 `false`(받아서 버림, 안전 쪽). PostgreSQL `false`, MySQL·SQLite `true`.
- `begins_implicitly(sql, dialect)`(`sql_check`): 수동 커밋에서 트랜잭션 밖의 이 문장 앞에 `BEGIN`을 보낼지. psql `AUTOCOMMIT off`와 같은 규칙이다. 트랜잭션 명령과 PostgreSQL에서 트랜잭션 블록에 둘 수 없는 문장(`VACUUM`, 대상 없는 `CLUSTER`, `CREATE`·`DROP DATABASE`·`TABLESPACE`, `ALTER SYSTEM`, `DISCARD ALL`, `… CONCURRENTLY`, `REINDEX DATABASE`·`SYSTEM`, `… SUBSCRIPTION`), SQLite `VACUUM`은 거짓.

### 1.2 드라이버

- **PostgreSQL**: 수동이면 `execute`가 트랜잭션 밖(`I`)이거나 상태를 모를 때(경계를 잃음) `BEGIN`을 먼저 보낸다. 이미 트랜잭션 안이면 서버는 경고만 낸다. 실패한 트랜잭션에서는 보내지 않는다. 트리 연결은 늘 자동이다.
- **SQLite**: 연결 스레드가 엔진의 `is_autocommit()`을 보고 `BEGIN`을 실행한다(`Request::Execute::begin`). 화면 쪽 상태 칸은 앞서 닫은 결과(취소로 트랜잭션이 되돌려졌을 수 있다)를 아직 반영하지 않았을 수 있어 엔진 상태로 정한다.
- **MySQL·MariaDB**: 수동이면 연결할 때와 바꿀 때 `SET autocommit = 0|1`(`apply_commit_mode`). DDL은 그래도 저절로 커밋된다.
- **35-3**: PostgreSQL 프레임 관찰자가 읽기 끝(0바이트)이나 소켓 에러를 보면 `ReadyLog::close`로 기다림을 깨우고 앞으로 기다리지 않는다.
- **35-4**: SQLite 연결 스레드가 열린 결과를 닫을 때마다(취소로 닫음 포함) 상태 칸을 맞춘다.
- **53-1**: PostgreSQL 프레임 관찰자가 64바이트 이하의 `CommandComplete` 본문을 읽어 행 수가 없는 태그(`COMMIT`, `CREATE TABLE`, `SET` 등)를 응답 주기마다 적는다(`Event::Uncounted`, `last_cycle_uncounted`). 그 주기의 명령은 `rows_affected: None`이다. 행 수를 싣는 태그는 `INSERT`, `UPDATE`, `DELETE`, `SELECT`, `MERGE`, `COPY`, `FETCH`, `MOVE`다.

### 1.3 가짜 드라이버

- 커밋 방식과 `set_commit_mode`(기록 `commit-mode:…`). 수동이면 PostgreSQL 드라이버처럼 트랜잭션 밖의 `begins_implicitly` 문장 앞에서 트랜잭션을 연다(기록 `begin`). 35-5는 2단계.

### 1.4 테스트

- core: `postgres_begins_implicitly_except_transaction_and_block_outside_statements`, `sqlite_begins_implicitly_except_transaction_and_vacuum`, `mysql_begins_implicitly_only_skips_transaction_words`
- PostgreSQL(`tests/commit_mode.rs`, 새 파일): 수동 커밋이 커밋·롤백까지 트랜잭션을 연다(다른 연결로 확인, 읽기도 연다), 블록 밖 문장(`VACUUM`, `CREATE DATABASE`)은 수동에서도 실행되고 바로 커밋된다, 연결 중 바꾸기, 트리 연결은 자동, 행 수 없는 명령은 `None`(53-1, `CREATE TABLE AS`는 행 수가 있다). 관찰자 단위 테스트: 행 수 없는 태그(나뉘어 와도), 주기마다 기록, 읽기 끝에서 기다림을 멈춤(35-3).
- SQLite(`tests/commit_mode.rs`, 새 파일): 수동 커밋의 커밋·롤백(다른 프로그램으로 확인), `VACUUM`, 연결 중 바꾸기, 트리 연결은 자동, 트랜잭션 안의 `DELETE … RETURNING`을 취소로 닫으면 다음 문장 없이 상태 칸이 `Idle`(35-4).
- MySQL(`tests/transaction.rs`의 `checks`, MySQL 8.4·9.7, MariaDB 11.8·12.3): 수동 커밋의 커밋·롤백, 자동으로 바꾸기, 트리 연결은 자동.

## 2. 계획과 달라진 점

- SQLite의 `BEGIN` 판단을 연결 쪽이 아니라 연결 스레드(엔진 상태)에서 한다. 상태 칸으로 정하면 앞서 닫은 결과가 반영되기 전이라 트랜잭션 밖인데도 `BEGIN`을 빼고 바로 커밋할 수 있다.
- PostgreSQL은 경계를 잃은 연결(상태 칸이 "트랜잭션 안"으로 고정)에서도 `BEGIN`을 보낸다. 그렇지 않으면 수동 커밋인데 바로 커밋될 수 있다.
- 가짜 드라이버의 수동 커밋 흉내를 2단계에서 1단계로 당겼다(trait을 구현해야 앱이 컴파일된다).

## 3. 테스트와 확인 결과

- `cargo test -p dadb-driver-postgres --test commit_mode`: 5 통과. `--lib ready`: 21 통과
- `cargo test -p dadb-driver-sqlite --test commit_mode`: 4 통과
- `cargo test -p dadb-driver-mysql --test transaction`: 4 통과(서버 넷)
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test --workspace --no-fail-fast`(Docker 켬): 테스트 묶음 59개, 통과 1282, 실패 1, 제외 18. 실패는 PostgreSQL `commands_report_rows_affected`가 `CREATE TEMP TABLE`의 행 수를 `Some(0)`으로 기대한 것이다(53-1의 옛 동작). `None`으로 고치고 `--test query` 15 통과

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계: 연결 목록 형식 6과 대화상자, 세션 명령(`SetCommitMode`, `Finish`), 열린 결과 닫기 규칙(`close_rule`, `read_cancel_keeps_transaction`을 세션이 연결할 때 받아 둔다), 35-5.
- 53-1로 PostgreSQL `COMMIT`·`BEGIN`의 상태 줄이 "영향받은 행 0" 대신 행 수 없는 완료가 된다. 화면 문구는 2·3단계에서 확인한다.
