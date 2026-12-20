# Task #75 4단계 보고서: 연결 끊김과 읽기 전용 안내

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

- **21-10 끊긴 까닭을 화면에**
  - core: `ServerClosed { message, source }`(서버가 끊으며 보낸 메시지를 담은 끊김 원인)와 `QueryError::lost_reason() -> Option<&str>`. 드라이버가 `ConnectionLost`에 `ServerClosed`를 담으면 화면이 그 메시지를 꺼낸다.
  - PostgreSQL: 실행 중에 FATAL·PANIC을 받으면 그 메시지를 담는다. 쉬는 연결을 서버가 끊으면(관리자 종료, `idle_session_timeout` 등) tokio-postgres는 그 에러를 연결 작업의 결과로만 알리고 다음 호출은 까닭 없는 `closed`를 받는다. 그래서 연결 작업을 띄울 때 결과의 서버 메시지를 `Farewell`에 남기고, 취소 핸들(`PgCancelHandle`)이 에러를 바꿀 때 함께 본다. `query_error`는 취소 여부(`bool`) 대신 취소 핸들을 받는다.
  - 앱: `연결이 끊겼습니다(서버: terminating connection due to administrator command). 다시 연결한다`. 까닭이 없으면 지금 글, SSH 터널이 끊긴 것이면 지금처럼 터널 까닭이다.
- **20-7 읽기 전용 확인 중 끊김**
  - PostgreSQL `verify_read_only`: 확인 쿼리가 연결 끊김(입출력, `closed`, FATAL)으로 실패하면 연결 실패(`connect_error`: 서버 에러면 `Rejected`, 아니면 `Unreachable`)다. 서버가 답하지 못한 것과 `off`만 `ReadOnlyNotApplied`(연결 풀러 안내)다.
  - MySQL `apply_read_only`: 거는 문장이나 확인 쿼리가 `ConnectionLost`면 `Unreachable`, 그 밖은 지금처럼 `ReadOnlyNotApplied`다.
- **22-3 "tokio-postgres와 같다"**: `drivers/net/src/tcp.rs` 주석과 `architecture.md`를 실제 동작으로 고쳤다. 다음 주소로 넘어가는 것은 TCP 연결이 실패할 때뿐이다(tokio-postgres는 주소마다 TLS·인증까지 해 보고 넘어간다). keepalive 간격은 OS 기본값이다(주요 OS 모두 2시간, tokio-postgres는 2시간을 직접 건다).
- **테스트**
  - core `lost_reason_is_the_server_message`, 앱 `query_error_texts`에 까닭 있는 끊김.
  - PostgreSQL 통합 `connection_loss_is_reported`: 쉬는 연결을 `pg_terminate_backend`로 끊은 뒤와 `pg_sleep` 실행 중에 끊은 뒤 둘 다 `lost_reason()`이 `terminating connection due to administrator command`다.
  - PostgreSQL 통합 `read_only_check_lost_connection_is_not_pooler`: 인증은 잇고 첫 쿼리(`Q`)에서 양쪽을 끊는 프록시로 연결하면 `Unreachable`이다.
  - MySQL 통합 `read_only_lost_connection_is_not_pooler`(MariaDB 최신): 읽기 전용을 거는 `COM_QUERY`에서 끊는 프록시로 연결하면 `Unreachable`이다.

## 2. 계획과 달라진 점

- 끊김 연결 에러: 구현계획서는 `ConnectError`에 새 변형을 둘 수도 있다고 했다. 기존 `Unreachable`(서버 에러면 `Rejected`)로 충분해 새 변형을 두지 않았고, 그래서 `connection_panel.rs`의 글도 고치지 않았다(`connect_error_texts` 테스트를 더하지 않음).
- 21-10은 PostgreSQL만 고쳤다. MySQL·MariaDB는 끊기 전에 보내는 에러 패킷(4031 등)을 지금도 서버 에러 글로 보인다.
- 쉬는 동안 끊긴 PostgreSQL 연결의 까닭은 구현계획서에 없던 길(연결 작업의 결과를 남김)로 얻었다. 실행 중 끊김만 고치면 계획서의 시험(쉬는 연결을 끊은 뒤 실행)을 통과하지 못한다.

## 3. 테스트와 확인 결과

```text
$ cargo test --no-fail-fast -p dadb-driver-postgres -p dadb-core -p dadb-app   (묶음별 "test result" 합계, Docker PostgreSQL 18)
21 suites, 1754 passed, 0 failed, 15 ignored
$ cargo test --no-fail-fast -p dadb-driver-mysql -p dadb-driver-net   (Docker MySQL 9.7·8.4, MariaDB 12.3·11.8)
16 suites, 122 passed, 0 failed, 3 ignored
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo fmt --all -- --check
(출력 없음)
```

**변이 확인**(`scratchpad/mut75_4.sh`, 바꾼 코드를 하나씩 되돌려 테스트가 잡는지 봄)

| 바꾼 곳 | 바꾼 내용 | 결과 |
|---|---|---|
| PostgreSQL 실행 중 끊김 | 서버 메시지를 담지 않기 | `connection_loss_is_reported`(실행 중) |
| PostgreSQL 쉬는 동안 끊김 | 남긴 메시지를 보지 않기 | `connection_loss_is_reported`(쉬는 동안) |
| 연결 작업 결과 | 메시지를 남기지 않기 | `connection_loss_is_reported`(쉬는 동안) |
| PostgreSQL 확인 중 끊김 | 늘 `ReadOnlyNotApplied` | `read_only_check_lost_connection_is_not_pooler` |
| MySQL 읽기 전용 중 끊김 | 늘 `ReadOnlyNotApplied` | `read_only_lost_connection_is_not_pooler` |
| 화면 글 | 까닭을 보지 않기 | `query_error_texts` |
| core `lost_reason` | 늘 `None` | `lost_reason_is_the_server_message` |

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- PostgreSQL 드라이버의 `query_error`가 취소 핸들을 받는다. 5단계(27-12)에서 취소 표시를 볼 때도 같은 핸들을 쓴다.
- core `ServerClosed`는 다른 드라이버(#76 SQL Server 등)도 끊김 까닭을 담을 때 쓴다.
