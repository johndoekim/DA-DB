# Task #24 2단계 보고서: 조회 메서드와 PostgreSQL 카탈로그

| 항목 | 값 |
|---|---|
| 이슈 | #24 |
| 브랜치 | `task/24-schema-tree` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_24.md](../plans/task_24.md) |
| 구현계획서 | [task_24_impl.md](../plans/task_24_impl.md) |
| 작성일 | 2026-11-30 |
| 승인 | G3 생략: 작업지시자 지시 "응 쭉 진행해줘"(2026-11-30, 작업 절차 1절 예외)에 따라 멈추지 않고 진행 |

## 1. 한 일

- **trait**(core `driver.rs`): `Connection`에 `schemas`, `relations(schema)`, `columns(schema, relation)`을 더했다. 문서 주석에 순서, 시스템 스키마, 빈 목록, 취소를 적었다.
- **PostgreSQL**(새 파일 `src/catalog.rs`): 시스템 카탈로그를 직접 읽는다.
  - `SCHEMAS_SQL`: `pg_catalog`, `information_schema`, `pg_toast`, `^pg_temp_`, `^pg_toast_temp_`를 뺀다. `ORDER BY nspname`.
  - `RELATIONS_SQL`: `relkind IN ('r','p','v','m','f') AND NOT relispartition`, `ORDER BY relname`. `relkind`(`"char"`)는 `i8`로 읽어 `RelationKind`로 바꾸고, 모르는 값은 `QueryError::Unexpected`다.
  - `COLUMNS_SQL`: `attnum > 0 AND NOT attisdropped`, `ORDER BY attnum`. 타입은 `format_type(atttypid, atttypmod)`, PK는 기본 키 인덱스(`indisprimary`)의 `indkey`에 든 열이다.
  - 이름은 매개변수로 넘긴다. `name` 열은 `::text`로 바꿔 읽는다. 에러는 `query_error(err, cancel.was_requested())`로 바꾼다(`execute`와 같다).
  - `PgConnection`의 `impl Connection`이 이 함수들을 부른다.
- **fake 드라이버**(`fake_driver.rs`)
  - `FakeCatalog`(기본값: `audit`·`public`, 관계 4개, `users`의 열 3개)와 테스트가 바꿔 넣는 도우미(`with_schemas`, `set_relations`, `set_columns`)
  - 스키마 `broken`의 관계 조회는 서버 에러(42501), `gone`은 연결 끊김
  - `catalog_calls`, `catalog_delay`(`Duration::MAX`면 취소될 때까지 기다림), `catalog_cancels`
  - **연결 역할**: 연결마다 `ConnState`(역할, 깨우기 신호)를 두고 취소 핸들과 함께 든다. 처음 받은 호출로 역할을 정한다. 트리 역할 연결의 취소는 `catalog_cancels`에 센다. `fake sleep`은 그 연결의 신호로 깨우므로, 트리 연결의 취소가 에디터의 `fake sleep`을 깨우지 않는다.
- **문서**: 아키텍처의 Driver trait 코드 블록과 목록에 메타데이터 조회를 적었다.

## 2. 계획과 달라진 점

- **`relkind` 바꾸기 단위 테스트를 더했다**(`catalog::tests::relation_kinds_map_from_relkind`). 계획에 없던 것이다. 통합 테스트는 다섯 가지가 바르게 오는 것만 보고, 모르는 값의 에러 갈래는 보지 못하기 때문이다.
- **`quote_identifier_agrees_with_server`에서 "우리만 감싼 단어 수"를 실패 메시지에 넣지 않았다.** 계획은 그 수를 실패 메시지에 넣으라고 했다. 하지만 1단계의 키워드 목록이 18과 같아 그 수는 늘 0이다. 그래서 단어마다 "우리만 감싼 이름은 비예약어 키워드뿐"인지만 확인한다. 수를 0으로 못 박는 단언은 넣지 않았다. 다른 버전의 예약어를 더하는 것을 허용한 계획 규칙과 맞지 않기 때문이다.
- **이번 변경과 상관없이 시간에 따라 실패하는 기존 테스트 하나를 고쳤다**(`main_view::tests::closing_during_export_removes_part_file`, #23에서 넣은 테스트).
  - 첫 전체 실행에서 `assertion failed: part_path(&path).exists()`로 실패했다. 따로 6번 돌리면 모두 통과했고, 전체를 다시 돌려도 통과했다.
  - 원인: 내보내기를 고른 직후 `.part`가 있는지 바로 본다. 그런데 이 파일은 쓰는 작업(다른 스레드)이 만들고, `run_until_parked`는 그 스레드를 기다리지 않는다.
  - 고친 것: 테스트의 전제 조건만 `settle`로 파일이 생길 때까지 기다리게 했다. 제품 코드는 그대로다.

## 3. 테스트와 확인 결과

**RED**: `cargo test -p dadb-driver-postgres --test catalog`, `cargo test -p dadb-app fake_catalog`. 메서드가 없어 컴파일 에러로 실패했다.

```
error[E0599]: no method named `schemas` found for struct `Box<dyn dadb_core::Connection>` in the current scope
error[E0599]: no method named `relations` found for struct `Box<dyn dadb_core::Connection>` in the current scope
error[E0599]: no method named `columns` found for struct `Box<dyn dadb_core::Connection>` in the current scope
error[E0609]: no field `catalog_calls` on type `std::sync::Arc<FakeState>`
```

**GREEN**: `cargo test -p dadb-driver-postgres --test catalog`

```
test quote_identifier_agrees_with_server ... ok
test missing_objects_are_empty ... ok
test catalog_works_on_read_only_connection ... ok
test names_arrive_unquoted ... ok
test relations_list_kinds_and_hide_partitions ... ok
test schemas_hide_system_schemas ... ok
test columns_follow_definition_order ... ok
test schemas_query_can_be_cancelled ... ok

test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 14.12s
```

- `schemas_query_can_be_cancelled`: 관찰용 연결이 `LOCK TABLE pg_catalog.pg_namespace IN ACCESS EXCLUSIVE MODE`로 잠갔다(슈퍼유저라 잠글 수 있었다). 조회 백엔드의 `wait_event`가 `relation`인 것을 본 뒤 취소했고, 1초 안에 `Err(Cancelled)`가 왔다. `ROLLBACK` 뒤 같은 연결의 `schemas()`가 성공했다.
- `quote_identifier_agrees_with_server`: `pg_get_keywords()` 494개와 이름 10개. 서버가 감싸지 않는데 우리가 감싼 이름은 0개다(목록이 18과 같다).

`cargo test -p dadb-app fake_catalog`

```
test fake_driver::tests::fake_catalog_returns_fixture ... ok
```

**전체 확인**
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 통과
- `cargo test --workspace`: 첫 실행은 위의 기존 테스트 하나가 실패했다(`265 passed; 1 failed`). 다시 돌렸을 때 모두 통과했다.

```
test result: ok. 266 passed; 0 failed; 1 ignored   (dadb-app)
test result: ok. 93 passed; 0 failed; 2 ignored    (dadb-core)
test result: ok. 34 passed; 0 failed; 0 ignored    (dadb-driver-postgres 단위, relkind 테스트 포함)
test result: ok. 8 passed; 0 failed; 0 ignored     (tests/catalog.rs)
그 밖의 통합 테스트 파일과 dadb-config: 모두 ok
```

- C1~C4: 템플릿의 자리표시 링크(원래 있던 것) 말고는 출력이 없다.

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 3단계의 트리 작업은 `Connection`의 세 메서드와 `cancel_handle`을 쓴다.
- 화면 테스트의 `cancels` 기대값은 그대로 둘 수 있다. 트리 연결의 취소는 `catalog_cancels`에 센다.
- 3단계에서 `refuse_catalog`와 `connect_accesses`를 fake에 더한다.
