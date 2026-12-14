# Task #75 2단계 보고서: MySQL·MariaDB 드라이버

| 항목 | 값 |
|---|---|
| 이슈 | #75 |
| 브랜치 | `task/75-exec-driver-polish` |
| 마일스톤 | P2 |
| 수행계획서 | [task_75.md](../plans/task_75.md) |
| 구현계획서 | [task_75_impl.md](../plans/task_75_impl.md) |
| 작성일 | 2026-12-14 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **27-10 끝 인사(`COM_QUIT`)**
  - core `Connection::close(&mut self)`: 연결을 버리기 직전에 부른다. 기본 구현은 아무것도 하지 않는다(PostgreSQL·SQLite는 지금과 같다).
  - 앱: 세션(`session.rs`), 연결 시험(`try_connect`), 트리 세션(`catalog_session.rs`)이 연결을 버리기 전에 `close_quietly`로 `close`를 부른다. `CLOSE_WAIT`(1초)이 지나면 그만두고 버린다. 세션 본문은 `serve_session`·`serve`로 옮겨 어떤 길로 끝나도 끝 인사를 한 번 한다.
  - MySQL `close`: 다 읽지 않은 결과가 없을 때(`Leftover::Nothing`)만 `COM_QUIT` 패킷을 쓰고 답을 기다리지 않는다. 결과가 남았으면 보내다 만 패킷 뒤에 섞일 수 있어 그냥 끊는다.
  - 취소 연결: `KILL QUERY`가 닿은 뒤(성공 또는 서버 에러) `COM_QUIT`을 쓰고 닫는다.
- **27-11 취소 연결의 DB**(`cancel.rs`): `MySqlCancelHandle::new`가 대상의 DB를 비운다. `KILL`에는 DB가 필요 없어, 프로필의 DB를 지웠거나 권한을 잃어도 취소가 된다.
- **27-15 읽기 버퍼**(`packet.rs`): 패킷 하나를 읽기 시작할 때 `payload` 용량이 `KEEP_CAPACITY`(1 MiB, 쓰기 버퍼와 같은 한도, 이름을 `KEEP_OUT_CAPACITY`에서 바꿈)보다 크면 그만큼으로 줄인다.
- **27-17 시각 넘침**(`decode.rs`): `clock_micros`가 `checked_mul`·`checked_add`로 세고, `i64`에 담기지 않으면 `None`이다. `TIME`·`DATETIME`은 하루를 넘는 `TIME`처럼 서버 글을 그대로 `Value::Other`로 둔다. 패닉이나 결과 전체의 에러가 되지 않는다.
- **27-16 시험 범위**: TLS 모드·인증서 에러 시험(`tls_modes_and_failures`)을 MariaDB 최신에서도 돈다(sha2 전체 인증 TLS 확인은 MySQL만). 늦은 `KILL` 시험을 이전 LTS(MySQL 8.4, MariaDB 11.8)에서도 돈다.
- **테스트**
  - 단위: `packet.rs` `read_buffer_shrinks_after_large_packet`, `cancel.rs` `cancel_connection_opens_without_database`, `decode.rs` `TIME` 범위 밖 목록에 `4294967295:59:59`·`-4294967295:00:00`, `DATETIME` 넘침.
  - 앱(가짜 드라이버): `dropped_session_closes_connection`(끝 인사 한 번, `close`가 멈춰도 `CLOSE_WAIT` 뒤 연결을 버림), `dropped_catalog_session_closes_connection`, `try_connect_opens_one_connection_and_drops_it`에 끝 인사 한 번.
  - 통합(Docker, `tests/cancel.rs`): 서버마다 컨테이너 하나에서 경우를 차례로 본다.
    - 최신(`mysql_latest_cancel`, `mariadb_latest_cancel`): `quit_on_close`(쉬는 연결에 취소를 보내고 닫으면 서버 `Aborted_clients`가 늘지 않는다. 다 읽지 않은 결과가 있으면 인사 없이 끊어 하나 는다), `cancel_after_database_dropped`, 실행 중 취소, 늦은 `KILL`.
    - 이전 LTS(`mysql_previous_cancel`, `mariadb_previous_cancel`): 실행 중 취소, 늦은 `KILL`.
  - 통합(Docker, `src/tests.rs`): `mysql_latest_tls_modes_and_failures`, `mariadb_latest_tls_modes_and_failures`.
  - 시험 도우미(`tests/common/mod.rs`): 컨테이너 준비 한도를 180초로 늘렸다(아래).

## 2. 계획과 달라진 점

- 27-17: 구현계획서는 넘침을 `OutOfRange` 에러로 다루려 했다. MySQL 드라이버는 하루를 넘거나 음수인 `TIME`을 이미 서버 글(`Value::Other`)로 보이므로, 넘치는 시각도 같은 길로 두었다. 셀 하나 때문에 결과 전체가 에러가 되지 않는다.
- 27-11: 구현계획서는 `lib.rs`에서 대상의 DB를 비우려 했다. 취소 연결을 만드는 `MySqlCancelHandle::new` 한 곳에서 비워, 다른 호출 자리가 생겨도 빠지지 않게 했다.
- 시험 묶음: 처음에는 새 경우마다 `#[tokio::test]`를 따로 두어 `tests/cancel.rs`가 컨테이너 17개를 함께 띄웠다. MySQL 컨테이너 여럿이 준비 한도(60초)를 넘어 기존 시험까지 실패했다(`WaitContainer(StartupTimeout)`). 구현계획서 4절(위험 요소)대로 서버마다 컨테이너 하나에서 경우를 차례로 보게 묶어 9개로 줄였다(전에는 11개). 그래도 전체를 한 번에 돌릴 때 MySQL 최신 하나가 한도를 넘은 적이 있어 준비 한도를 180초로 늘렸다.
- 시험 이름: `quit_is_sent_on_close`와 `kill_connection_quits`를 `quit_on_close` 하나로 묶었다. `cancel_works_after_database_dropped`는 `cancel_after_database_dropped`, `close_is_called_when_session_drops`는 `dropped_session_closes_connection`이다.

## 3. 테스트와 확인 결과

```text
$ cargo test --no-fail-fast -p dadb-driver-mysql   (묶음별 "test result" 합계, Docker MySQL 9.7·8.4, MariaDB 12.3·11.8)
14 suites, 109 passed, 0 failed, 3 ignored
$ cargo test --no-fail-fast -p dadb-app -p dadb-core
3 suites, 1524 passed, 0 failed, 11 ignored
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo fmt --all -- --check
(출력 없음)
```

**변이 확인**(`scratchpad/mut75_2.sh`, 바꾼 코드를 하나씩 되돌려 테스트가 잡는지 봄)

| 바꾼 곳 | 바꾼 내용 | 결과 |
|---|---|---|
| MySQL `close` | 다 읽지 않은 결과가 있어도 인사 | `mysql_latest_cancel`, `mariadb_latest_cancel`(`Aborted_clients`가 늘지 않음) |
| MySQL `close` | `COM_QUIT`을 보내지 않기 | 같은 둘(`Aborted_clients`가 늚) |
| 취소 연결 `kill` | `KILL` 뒤 `COM_QUIT`을 보내지 않기 | 같은 둘 |
| 취소 연결 | DB를 비우지 않기 | 같은 둘(`cancel_after_database_dropped`에서 취소 요청 실패) |
| 읽기 버퍼 | 줄이지 않기 | `read_buffer_shrinks_after_large_packet` |
| `DATETIME` 넘침 | 넘치면 에러 | `dates_and_times` |
| `TIME` 넘침 | 곱셈을 검사 없이 | `dates_and_times`(넘침 패닉) |
| 세션 끝 인사 | `close`를 부르지 않기 | `dropped_session_closes_connection` |
| 연결 시험 끝 인사 | `close`를 부르지 않기 | `try_connect_opens_one_connection_and_drops_it` |
| 끝 인사 한도 | 한도 없이 기다리기 | `dropped_session_closes_connection`(세션이 끝나지 않음) |
| 트리 세션 끝 인사 | `close`를 부르지 않기 | `dropped_catalog_session_closes_connection` |

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- core `Connection::close`가 생겼다. #76(SQL Server)도 끝 인사를 여기에 둔다.
