# Task #69 1단계 보고서: core 타입과 `Connection` 메서드

| 항목 | 값 |
|---|---|
| 이슈 | #69 |
| 브랜치 | `task/69-ddl-object-info` |
| 마일스톤 | P2 |
| 수행계획서 | [task_69.md](../plans/task_69.md) |
| 구현계획서 | [task_69_impl.md](../plans/task_69_impl.md) |
| 작성일 | 2026-12-10 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/core/src/catalog.rs`: 구현계획서 공통 제약의 타입
  - `NameScope`
  - `DdlTarget`
  - `Ddl`, `DdlGap`
  - `RelationDetails`, `ColumnDetail`
  - `ColumnSource`, `IdentityKind`
  - `RelationSizes`
- `crates/core/src/driver.rs`: `Connection`에 세 메서드를 더했다.
  - `name_scope(묶음)`
  - `ddl(대상)`
  - `relation_details(스키마, 관계)`
- `crates/core/src/ident.rs`: `scoped_name(범위, 스키마, 이름, 방언)`. 스키마 안의 이름은 `스키마.이름`, 관계 안의 이름은 이름만 쓴다. 화면의 이름 넣기·복사가 4단계에서 쓴다.
- 드라이버
  - `name_scope` 표를 넣었다(수행계획서 3.5절). PostgreSQL·MySQL은 `catalog.rs`의 단위 테스트, SQLite는 통합 테스트로 확인한다.
  - `ddl`은 우선 `Unavailable(Unsupported)`, `relation_details`는 `None`을 돌려준다. 2·3단계에서 채운다.
- 가짜 드라이버(`crates/app/src/fake_driver.rs`)
  - 시험이 넣은 DDL·관계 정보·이름 범위를 돌려준다(`FakeCatalog.ddl`·`details`·`name_scopes`, `set_ddl`).
  - 넣지 않은 묶음의 이름 범위는 묶음 높이를 따른다.
  - 부른 것을 `ddl:…`·`details:…`로 남긴다.
  - 스키마 `broken`·`gone`은 다른 조회처럼 권한 에러·연결 끊김을 낸다.

## 2. 계획과 달라진 점

- 이름 범위 표는 2·3단계로 미루지 않고 이 단계에서 넣었다. 서버를 읽지 않는 고정 표라 빈 구현을 두는 것보다 간단하다.
- 실패를 먼저 확인한 것은 core `scoped_name_follows_name_scope`(컴파일 실패 `unresolved import super::scoped_name`)다. 가짜 드라이버와 이름 범위 표의 테스트는 구현과 함께 썼다.

## 3. 테스트와 확인 결과

```
cargo test -p dadb-core --lib ident(구현 전): error[E0432]: unresolved import `super::scoped_name`
cargo test -p dadb-core --lib: 250 passed; 0 failed; 2 ignored
cargo test -p dadb-app --bin dadb-app fake_: 12 passed (fake_ddl_and_details_return_what_the_test_set 포함)
cargo test -p dadb-driver-postgres --lib name_scope: 1 passed
cargo test -p dadb-driver-mysql --lib name_scope: 1 passed
cargo test -p dadb-driver-sqlite --test catalog name_scope: 1 passed
cargo fmt --all, cargo clippy --workspace --all-targets -- -D warnings: 통과
cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings: 통과
cargo test --workspace --no-fail-fast -- --test-threads=4(Docker 켬): 통과 1,564, 실패 1, 제외 20
  실패 1은 dadb-ssh tests/openssh.rs의 paused_channel_survives_server_keepalive
  (SSH 서버 로그 "Timeout, client not responding"). 따로 다시 돌려 통과(39.09s)
```

- 전체 실행은 테스트 파일마다 스레드를 4개로 줄였다(`--test-threads=4`). #68 최종 실행에서 MySQL 취소 테스트의 컨테이너 여럿이 함께 뜨다가 시작 시간을 넘겼기 때문이다.
- 실패한 SSH 테스트는 이 단계가 고치지 않은 크레이트다. #29 3단계에서도 전체 실행 중 한 번 실패한 적이 있다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2·3단계는 드라이버의 빈 `ddl`·`relation_details`를 채운다. 대상 객체는 #68과 같은 열쇠로 찾는다: 스키마, 관계, 묶음, 이름, 함수 인자 표기.
- 4단계의 이름 넣기는 `scoped_name`과 트리 작업이 읽어 둔 이름 범위를 쓴다.
