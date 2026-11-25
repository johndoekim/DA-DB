# Task #20 2단계 보고서: 읽기 전용 연결

| 항목 | 값 |
|---|---|
| 이슈 | #20 |
| 브랜치 | `task/20-safety-guards` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_20.md](../plans/task_20.md) |
| 구현계획서 | [task_20_impl.md](../plans/task_20_impl.md) |
| 작성일 | 2026-11-25 |
| 승인 | 작업지시자의 "쭉 진행" 지시(2026-11-25)로 멈추지 않고 진행 |

## 1. 한 일

- **core**
  - `AccessMode { ReadWrite, ReadOnly }`. 실수를 막는 장치이고 권한 경계가 아니라고 문서 주석에 적었다.
  - `ConnectionConfig.access`
  - `ConnectError::ReadOnlyNotApplied`("읽기 전용을 걸지 못했습니다")
  - `Driver::dialect()`
  - `Driver::connect` 문서 주석에 드라이버 약속을 적었다: `ReadOnly`면 DB가 쓰기를 거절하게 걸고, 확인하지 못하면 쓰기가 되는 연결을 돌려주지 않는다.
- **PostgreSQL 드라이버** `lib.rs`
  - `dialect()`는 `SqlDialect::Postgres`
  - 읽기 전용이면 시작 매개변수 `options = "-c default_transaction_read_only=on"`을 넘긴다.
  - 연결한 뒤 `SHOW transaction_read_only`가 `on`인지 확인한다. 아니거나 묻지 못하면 `ReadOnlyNotApplied`
  - 확인 쿼리는 연결 시간 제한(10초) 안에 함께 묶었다. 읽기·쓰기 연결은 쿼리를 더 보내지 않는다.
- **config** `profile.rs`: `config()`는 이 단계에서 `AccessMode::ReadWrite`를 넘긴다. 3단계에서 프로필 값으로 바꾼다.
- **app**
  - `Session::dialect()`, `Session::access()`: `session::connect`가 `driver.dialect()`와 `config.access`를 받아 둔다.
  - 가짜 드라이버: `FakeState.last_access`, `dialect()`
  - 측정 모드 연결과 테스트의 `ConnectionConfig`는 `ReadWrite`다.
  - `connect_error_text`: `ReadOnlyNotApplied` 문구(구현계획서 공통 제약)
- **드라이버 통합 테스트** `tests/read_only.rs`(새 파일)
  - 시작 매개변수를 무시하는 연결 풀러를 흉내 내는 프록시를 테스트 안에 뒀다. 시작 메시지에서 `options` 쌍만 빼고 나머지는 그대로 서버에 넘긴다.

## 2. 계획과 달라진 점

- **PgBouncer 컨테이너 대신 테스트 안의 프록시**
  - 바꾼 이유
    - PgBouncer 이미지가 이 PC에 없어 새로 받아야 했다.
    - 이미지마다 설정 방법(환경변수 이름)이 달라 이미지 버전에 묶인다.
    - 테스트가 확인할 조건은 "연결 풀러가 `options`를 버린다" 하나다. PgBouncer의 `ignore_startup_parameters = options`가 하는 일이 바로 이것이다.
  - 프록시는 시작 메시지만 고치고 나머지 바이트는 그대로 잇는다. 그래서 같은 조건을 외부 이미지 없이 정확히 만든다. CI(#26)에서도 그대로 돈다.
  - 프록시가 제대로 잇는지는 같은 테스트 안에서 먼저 확인한다. 읽기·쓰기 연결로 `SELECT 1`이 되는지 본다.
  - 이 프록시 때문에 드라이버 dev-dependency인 tokio에 `net`, `io-util` 기능을 켰다. 새 크레이트는 아니고 테스트 빌드에만 쓴다.
- **`Session::dialect`·`access`에 임시 lint 예외**
  - 두 메서드는 화면(4·5단계)이 쓰기 전까지 테스트에서만 쓴다. 그래서 테스트가 아닌 빌드에서 `dead_code`가 걸린다.
  - `#[cfg_attr(not(test), expect(dead_code, reason = …))]`를 달았다. 4·5단계에서 쓰기 시작하면 예외가 걸리지 않아 경고가 나므로 그때 지운다.

## 3. 테스트와 확인 결과

**실패 확인** (구현 전)

```
$ cargo test -p dadb-driver-postgres --test read_only
error[E0432]: unresolved import `dadb_core::AccessMode`
error[E0599]: no variant, associated function, or constant named `ReadOnlyNotApplied` found for enum `ConnectError` in the current scope
error[E0609]: no field `access` on type `ConnectionConfig`   (4곳)
$ cargo test -p dadb-app session
error[E0599]: no method named `access` found for struct `Session` in the current scope
error[E0599]: no method named `dialect` found for struct `Session` in the current scope
error[E0609]: no field `last_access` on type `std::sync::Arc<FakeState>`
(그 밖에 같은 원인의 에러)
```

**통과**

```
$ cargo test -p dadb-driver-postgres --test read_only
test read_only_fails_through_pooler_that_ignores_options ... ok
test read_write_connection_is_unchanged ... ok
test read_only_survives_reset_all_and_discard_all ... ok
test read_only_refuses_writes ... ok
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 9.17s

$ cargo test -p dadb-app session
test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 99 filtered out; finished in 0.46s
$ cargo test -p dadb-app connect_error_texts
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 110 filtered out; finished in 0.00s
```

- `read_only_refuses_writes`: 다섯 문장이 모두 SQLSTATE `25006`이다. 대상은 `INSERT`, `UPDATE … WHERE true`, `DELETE … WHERE true`, `CREATE TABLE`, `SELECT nextval('s')`다. `SELECT count(*)`는 된다.
- `read_only_survives_reset_all_and_discard_all`: `RESET ALL`과 `DISCARD ALL`을 각각 실행한 뒤에도 `INSERT`가 `25006`이다.

**변이 확인**: 드라이버 코드를 하나씩 빼고 돌렸다. 되돌린 뒤 다시 통과한다.

| 뺀 것 | 실패한 테스트 |
|---|---|
| 연결 직후 확인(`verify_read_only`) | `read_only_fails_through_pooler_that_ignores_options` |
| 시작 매개변수(`options`) | `read_only_refuses_writes`, `read_only_survives_reset_all_and_discard_all`(확인에서 연결이 실패한다) |

**전체 확인**
- `cargo fmt --all`
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과
  - 처음에는 테스트 문서 주석의 `PgBouncer`에 백틱이 없어 걸렸고, 백틱을 붙였다.
- `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 통과
- `cargo test --workspace`(Docker): 모두 통과, 실패 0
  - app 111, config 45, core 35(+1 무시), 드라이버 단위 17, 드라이버 목록 1
  - 통합 테스트: 취소 6, 연결 5, 쿼리 9, 읽기 전용 4, 스트리밍 4(+1 무시), TLS 16, 타입 2

## 4. 피드백과 반영

- 1단계 승인과 함께 작업지시자가 "쭉 진행"을 지시했다(2026-11-25). 구현계획서 맨 위에 적었다.

## 5. 다음 단계에 미치는 영향

- 3단계: `ConnectionProfile::config()`가 `AccessMode::ReadWrite`로 고정돼 있다. 프로필의 `access`로 바꾼다.
- 4·5단계: `Session::access()`·`dialect()`를 쓰기 시작하면 `cfg_attr(not(test), expect(dead_code))` 두 개를 지운다.
- 드라이버를 더할 때(#27, #28) `Driver::dialect`와 읽기 전용 약속을 구현해야 한다.
