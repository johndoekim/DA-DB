# Task #35 3단계 보고서: PostgreSQL Unix 소켓 직접 맺기와 취소

| 항목 | 값 |
|---|---|
| 이슈 | #35 |
| 브랜치 | `task/35-transaction-status` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_35.md](../plans/task_35.md) |
| 구현계획서 | [task_35_impl.md](../plans/task_35_impl.md) |
| 작성일 | 2026-12-05 |
| 승인 | 작업지시자의 "작업 쭉 진행" 지시(2026-12-04)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **`lib.rs`**
  - `base_config(target, access)`: `connect`가 만들던 `tokio_postgres::Config`를 떼어 냈다. 단위 테스트가 협상 방식을 본다.
  - `handshake(...)`: 드라이버가 맺은 소켓을 관찰기(`Watched`)로 감싸 `connect_raw`로 인사하고 연결 작업을 띄운다. TCP·SSH 터널 길과 Unix 소켓 길이 같이 쓴다.
  - Unix 소켓 길(`cfg(unix)`, `/`로 시작하는 호스트)
    - `{호스트}/.s.PGSQL.{포트}`(libpq·tokio-postgres와 같은 경로)를 드라이버가 `tokio::net::UnixStream`으로 맺는다.
    - 그래서 2단계에서 처음부터 두던 `go_blind`를 뺐다. Unix 소켓 연결도 트랜잭션 상태를 본다.
  - Windows에서는 Unix 소켓 길이 없다. `/`로 시작하는 호스트는 TCP 호스트 이름으로 찾다가 닿지 못한다. 전에도 tokio-postgres가 같은 이유로 실패했다.
  - 모든 소켓을 드라이버가 맺으므로 쓰이지 않게 된 tokio-postgres `connect_timeout` 설정을 뺐다. 전체 시간 제한(`CONNECT_TIMEOUT`, 10초)의 주석을 고쳤다(#22 최종 검토 M-6이 지적한 주석).
- **`cancel.rs`**
  - `CancelTarget::Driver`(tokio-postgres의 `cancel_query`에 맡김)를 `#[cfg(unix)] CancelTarget::Unix { path }`로 바꿨다.
  - 그 소켓을 맺어 TCP 길처럼 `cancel_query_raw(UntilClosed::new(stream), tls)`로 보낸다. 그래서 서버가 취소 요청을 처리한 뒤에 돌아온다(#22 최종 검토 M-4가 풀린다).
- **`tls.rs`**: `TrackedConnect`의 설명을 "모든 길을 드라이버가 맺는다"로 고쳤다.
- **`Cargo.toml`**: PostgreSQL 드라이버의 `tokio`에 `sync` 기능을 적었다. 2단계의 `Notify`가 쓴다. 워크스페이스에서 이미 켜져 있어 `Cargo.lock`과 실행 파일은 그대로다.

## 2. 계획과 달라진 점

- **`connect_timeout` 설정을 뺐다**(계획에 없음). 직접 맺기로 바꾸니 쓰는 곳이 없어졌다. 남겨 두면 읽는 사람이 이 값이 걸린다고 오해한다.
- **Linux 테스트의 실패를 구현 전에 보지 못했다.** 계획대로 이 PC에서는 `cfg(target_os = "linux")` 테스트가 컴파일되지 않는다. WSL에는 Docker Desktop용 배포판만 있어 Linux에서 컴파일할 수도 없다. 이 테스트와 `cfg(unix)` 코드는 push 뒤 CI(Linux)에서 처음 컴파일되고 돈다. 결과는 최종 보고서에 적는다.

## 3. 테스트와 확인 결과

먼저 쓴 단위 테스트의 실패(구현 전)

```
error[E0432]: unresolved import `super::base_config`
```

구현 뒤(이 PC, Windows)

```
cargo test -p dadb-driver-postgres --lib
test result: ok. 42 passed; 0 failed; …    (config_uses_postgres_ssl_negotiation 포함)
cargo test -p dadb-driver-postgres --no-fail-fast
13개 묶음 모두 ok (연결 8, 트랜잭션 12, 터널 11, TLS 16, 스트리밍 11, 취소 8 …)
```

Linux 전용 통합 테스트 `unix_socket_tracks_status_and_cancels`(CI에서 돈다)
- 임시 폴더(권한 0o777)를 컨테이너의 `/var/run/postgresql`에 묶고, 그 폴더를 호스트로 `Prefer` 모드로 연결한다.
- `BEGIN` → `InTransaction`, `ROLLBACK` → `Idle`
- `SELECT pg_sleep(30)`을 0.5초 뒤 취소하면 `Cancelled`이고, 바로 다음 `SELECT 1`이 성공한다.

전체 확인
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과(Windows)
- `cargo test --workspace --no-fail-fast`(백그라운드): 48개 묶음 모두 `ok`, `FAILED` 0. 2단계에서 시간 초과로 실패했던 SSH 테스트도 이번에는 통과했다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 드라이버 세 개가 모두 트랜잭션 칸을 채운다. 4단계 앱은 드라이버를 가리지 않고 `Connection::transaction_watch`만 쓴다.
- Linux CI가 `cfg(unix)` 코드를 처음 컴파일한다. 실패하면 PR 단계에서 고친다.
