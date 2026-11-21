# Task #8 1단계 보고서: core 계약과 app 열 종류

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

- **`crates/core/src/connection.rs`** (새 파일): `Password`(`Debug`는 `Password(****)`), `ConnectionConfig`(호스트, 포트, 사용자, 비밀번호, DB 이름)
- **`crates/core/src/error.rs`** (새 파일): `BoxError`, `ServerError`(SQLSTATE, 메시지, 자세한 설명, 힌트, 글자 위치), `ConnectError`(`Unreachable`, `Rejected`), `QueryError`(`Cancelled`, `Server`, `ConnectionLost`, `Unexpected`), `CancelError`(`Unreachable`)
- **`crates/core/src/driver.rs`** (새 파일): `Driver`, `Connection`, `Execution`, `ResultStream`, `CancelHandle`. 모두 `async-trait`. 문서 주석에 계약을 적었다.
  - `next_chunk`: `max_rows`가 0이면 1, 끝난 뒤와 에러 뒤에는 `None`
  - `cancel`: 실행 중인 쿼리가 없으면 아무 일도 하지 않는다
  - 드라이버 구현은 tokio 런타임 안에서 부른다
  - `Execution`의 `Debug`는 직접 구현했다(`Rows`는 열 이름 목록).
- **`crates/core/src/result.rs`**: `ColumnKind`(13개, `Value` 변형과 짝)를 더하고, `ColumnInfo`에 `kind` 필드를 넣었다. `ColumnInfo::new(name, db_type, kind)`.
- **`crates/core/src/lib.rs`**: 새 타입을 크레이트 루트에서 다시 내보낸다.
- **의존성**: 워크스페이스에 `async-trait = "0.1"`을 넣고 core가 받는다. 0.1.92가 이미 GPUI 의존성 트리를 통해 잠금 파일에 있어 `Cargo.lock`에는 core의 의존성 한 줄만 늘었다. 새로 받는 크레이트는 없다.
- **app**
  - `fake_result.rs`: 열 정의를 `(이름, DB 타입, ColumnKind)`로 바꿨다. `wait`(interval)는 `Other`, `payload`(jsonb)는 `Json`.
  - `result_panel.rs`: `column_width`, `is_numeric`이 DB 타입 이름 대신 `ColumnKind`를 받는다. `_` 갈래가 없다.
- **문서**
  - [아키텍처](../tech/architecture.md): "Driver trait 초안" 절을 확정한 trait, 설계 이유 요약, 연결 설정, 에러 표로 바꿨다. `ColumnInfo` 설명에 `ColumnKind`를 더하고, "`ResultStream`은 #8에서 정한다" 문장을 지웠다.
  - [Rust 코딩 지침](../manual/rust_style.md) 3절: `QueryError` 예시를 실제 enum(`Server(ServerError)`, `Unexpected`)으로 바꾸고, 문법 오류를 따로 두지 않은 이유를 적었다. app `match` 예시도 맞췄다. "#8에서 나눈다" 문단을 아키텍처 링크로 바꿨다.
  - 두 문서의 `last_verified`와 문서 목록 날짜는 이미 2026-11-21이라 그대로다.

**열 너비 변화** (값 종류로 묶이면서 바뀐 것)

| 열 타입 | 전 | 후 |
|---|---|---|
| `int4` | 90 | 130 (`Int`) |
| `interval` | 130 | 200 (`Other`) |
| 나머지 | 같음 | 같음 |

**기준 실행 파일 크기** (5단계 비교용): 바꾸기 전 `cargo build --release -p dadb-app`의 `target/release/dadb-app.exe` = **39,201,280 바이트**(37.4 MB). #7 최종 보고서의 37.4 MB와 같다.

## 2. 계획과 달라진 점

없음.

## 3. 테스트와 확인 결과

**RED**: 테스트만 쓰고 `cargo test -p dadb-core`

```
error[E0432]: unresolved imports `super::ConnectionConfig`, `super::Password`
error[E0432]: unresolved imports `super::CancelHandle`, `super::Connection`, `super::Driver`, `super::Execution`
error[E0432]: unresolved imports `super::ConnectError`, `super::QueryError`, `super::ServerError`
error: could not compile `dadb-core` (lib test) due to 3 previous errors
```

**GREEN**: `cargo test --workspace`

```
test connection::tests::password_exposes_its_text ... ok
test error::tests::server_error_displays_message_and_sqlstate ... ok
test error::tests::query_server_error_is_transparent ... ok
test driver::tests::trait_objects_are_send ... ok
test error::tests::rejected_connect_error_shows_server_message ... ok
test connection::tests::password_is_hidden_in_debug ... ok
...
test result: ok. 22 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 5.96s   (dadb-app)
test result: ok. 26 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s   (dadb-core)
```

- `cargo fmt --all`: 적용
- `cargo clippy --workspace --all-targets -- -D warnings`: 경고 없음(`Finished`)
- C1: 템플릿 자리표시자 5건만(판정에서 뺌). C2, C3, C4: 출력 없음

## 4. 피드백과 반영

- G2 승인 때 작업지시자가 "쭉 진행"은 "머지 PR 전까지"라고 밝혔다. 남은 G3와 G4(최종 보고서, push, PR 생성)에서 멈추지 않고, G5 머지 앞에서 멈춘다. 구현계획서 머리 안내와 승인 칸에 적었다. 작업 절차 문서(1절)는 아직 "G3에만 적용"이라 마무리에서 고칠지 묻는다.

## 5. 다음 단계에 미치는 영향

- 2단계는 `ColumnInfo::new(name, type.name(), decoder.kind())`로 열 정보를 만든다.
- `Execution::Rows`의 스트림은 연결의 수명 `'c`를 빌리므로, 통합 테스트에서 취소는 `tokio::spawn` 없이 같은 작업 안에서 `join!`으로 돌린다(구현계획서 `cancel_during`).
