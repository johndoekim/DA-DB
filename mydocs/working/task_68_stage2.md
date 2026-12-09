# Task #68 2단계 보고서: PostgreSQL 객체 조회

| 항목 | 값 |
|---|---|
| 이슈 | #68 |
| 브랜치 | `task/68-tree-object-kinds` |
| 마일스톤 | P2 |
| 수행계획서 | [task_68.md](../plans/task_68.md) |
| 구현계획서 | [task_68_impl.md](../plans/task_68_impl.md) |
| 작성일 | 2026-12-10 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/drivers/postgres/src/catalog.rs`
  - `object_groups`: 수행계획서 3.2절 표의 PostgreSQL 줄
    - 스키마: 함수, 프로시저, 시퀀스
    - 테이블·파티션 테이블: 제약, 인덱스, 트리거
    - 뷰: 트리거
    - 구체화 뷰: 인덱스
    - 외부 테이블: 제약, 트리거
  - `objects`: 묶음마다 조회 하나. 이름은 매개변수로 넘긴다.
    - 함수·프로시저(`pg_proc`): `prokind`로 보통·집계·윈도·프로시저를 가른다. 인자는 `pg_get_function_identity_arguments`이다. 같은 이름 안에서도 바이트 순이 되게 인자를 `"C"` 정렬로 견준다.
    - 시퀀스: `pg_class.relkind = 'S'`
    - 제약(`pg_constraint`): 기본 키, 고유, 외래 키, 검사, 배제. 열은 제약에 적은 순서(`unnest … WITH ORDINALITY`)다. 외래 키는 대상 스키마·관계·열도 같은 순서로 가져온다.
      - PostgreSQL 18의 NOT NULL 제약(`n`)은 뺀다. 열 행에 이미 보인다.
      - 제약 트리거(`t`)도 뺀다. 트리거 묶음에 보인다.
    - 인덱스(`pg_index`): 기본 키·고유·보통. 열은 키 열(`indnkeyatts`)만이고, 식 인덱스는 `pg_get_indexdef(…, 열 번호, true)`의 식 글자다.
    - 트리거(`pg_trigger`): 내부 트리거(`tgisinternal`, 외래 키가 만든 것)는 뺀다. `tgtype` 비트에서 때와 사건을 읽는다(`trigger_shape`).
  - **조회를 이름 없는 문장(`query_typed`)으로 바꿨다.** 원래 있던 스키마·관계·열·`search_path` 조회도 함께 바꿨다. 아래 pgbouncer 확인 결과 때문이다.
- `crates/drivers/postgres/src/connection.rs`: 1단계의 빈 구현을 `catalog::object_groups`, `catalog::objects`로 바꿨다.
- 테스트
  - 단위(`catalog.rs`): `object_groups_follow_relation_kind`, `routine_kinds_map_from_prokind`, `trigger_type_bits`
  - 통합(`tests/catalog.rs`)
    - `schema_objects_list_routines_and_sequences`: 같은 이름의 함수 둘(인자만 다름), 집계, 한글 이름 함수, 프로시저, 시퀀스(`serial`이 만든 것과 따옴표 이름 포함)
    - `table_objects_list_constraints_indexes_and_triggers`
      - 제약: 기본 키, 고유, 여러 열 외래 키(대상 열 순서가 다름), 검사, 배제
      - 인덱스: 식 인덱스, 부분 인덱스, `INCLUDE` 인덱스
      - 트리거: BEFORE·AFTER 트리거
    - `internal_triggers_hide_and_views_show_their_objects`: 외래 키 대상 테이블에 내부 트리거가 보이지 않는다. 뷰의 `INSTEAD OF` 트리거, 구체화 뷰의 인덱스가 보인다.
    - `object_names_arrive_unquoted_and_missing_places_are_empty`: 공백·한글 관계와 따옴표가 든 제약 이름. 없는 스키마와 관계는 묶음마다 빈 목록이다.
  - 통합(`tests/pgbouncer.rs`, 새 파일): pgbouncer 컨테이너(`edoburu/pgbouncer:latest`, PgBouncer 1.26.1)를 PostgreSQL 컨테이너 앞에 둔다.
    - 둘은 같은 Docker 네트워크에 둔다.
    - 설정은 `pool_mode = transaction`, `min_pool_size = 3`, `server_round_robin = 1`이다. 그래서 한 연결의 조회가 여러 서버 연결에 흩어진다.
    - `tree_works_without_prepared_statement_tracking`: `max_prepared_statements = 0`에서 트리 조회 전부(스키마, 관계, 열, `search_path`, 새 묶음 여섯)를 세 번 돈다.
    - `tree_editor_and_read_only_work_with_defaults`: 기본 설정에서 트리 조회, 에디터 실행(`SELECT`, `INSERT`)을 확인한다. 읽기 전용 연결의 `SHOW transaction_read_only`와 쓰기 거절(25006)도 세 번씩 본다.

## 2. 계획과 달라진 점

- **pgbouncer 확인(24-8)에서 카탈로그가 깨져 고쳤다.** 계획에 적어 둔 경우다("카탈로그가 실패하면 조회를 이름 없는 문장으로 바꾸고 다시 본다"). 확인한 결과는 다음과 같다.

  | pgbouncer 설정 | 트리(바꾸기 전) | 트리(바꾼 뒤) | 에디터 실행 | 읽기 전용 |
  |---|---|---|---|---|
  | 기본(1.26.1, 준비 문장을 따라감) | 됨 | 됨 | 됨 | 지켜짐(쓰기 25006) |
  | `max_prepared_statements = 0` | 두 번째 바퀴부터 `prepared statement "s38" does not exist (26000)` | 됨 | `prepared statement "s0" does not exist (26000)` | 연결은 맺히나 모든 실행이 같은 에러 |

  - 원인: `tokio-postgres`의 `client.query(&str, …)`는 이름 있는 준비 문장(`s0`, `s1`, …)을 만들고 다음 왕복에서 실행한다. 준비 문장을 따라가지 않는 pgbouncer는 두 왕복을 다른 서버 연결로 보낼 수 있다.
  - 고친 것: 카탈로그 조회를 `query_typed`(이름 없는 문장, 한 번 왕복)로 바꿨다. 매개변수 타입은 `text`(프로시저 여부만 `bool`)로 넘긴다.
  - `name = text` 비교도 시스템 카탈로그 인덱스를 쓰는지 임시 컨테이너(PostgreSQL 18)의 `EXPLAIN`으로 확인했다(`Index Scan using pg_class_relname_nsp_index … Index Cond: (relname = $2)`).
- **에디터 실행 경로는 고치지 않았다.** 이번 이슈 범위는 카탈로그다(수행계획서 3.6절). PgBouncer 1.21 앞이나 `max_prepared_statements = 0`이면 에디터 실행이 모두 실패한다. 최종 보고서의 남은 일로 올린다.
  - 에디터는 열 정보를 먼저 얻으려고 `prepare`를 쓴다(`connection.rs`의 주석). 그래서 단순히 `query_typed`로 바꿀 수 없다.
- **관계 묶음 통합 테스트를 둘로 나눴다.** 하나로 두면 clippy `too_many_lines`(100줄)를 넘는다. 준비 SQL은 상수(`RELATION_SEED`)로 함께 쓴다.
- 윈도 함수는 C 언어 함수로만 만들 수 있어 통합 테스트에 넣지 않았다. `prokind` `w` → `Window`는 단위 테스트가 본다.

## 3. 테스트와 확인 결과

TDD 순서: 통합 테스트만 넣고 빈 구현에서 돌렸다.

```
cargo test -p dadb-driver-postgres --test catalog objects
test missing_objects_are_empty ... ok
test schema_objects_list_routines_and_sequences ... FAILED
test relation_objects_list_constraints_indexes_and_triggers ... FAILED
test result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 11 filtered out
```

구현한 뒤:

```
cargo test -p dadb-driver-postgres --lib catalog
test catalog::tests::object_groups_follow_relation_kind ... ok
test catalog::tests::relation_kinds_map_from_relkind ... ok
test catalog::tests::routine_kinds_map_from_prokind ... ok
test catalog::tests::trigger_type_bits ... ok
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 52 filtered out

cargo test -p dadb-driver-postgres --test pgbouncer
test tree_works_without_prepared_statement_tracking ... ok
test tree_editor_and_read_only_work_with_defaults ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

전체 확인:

```
cargo fmt --all                                         → 바뀐 것 없음
cargo clippy --workspace --all-targets -- -D warnings   → 경고 없음
cargo test --workspace --no-fail-fast                   → 결과 51묶음(테스트 바이너리 43개와 문서 테스트 8개), 1520 통과, 0 실패, 20 무시(측정용)
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계 트리는 `object_groups`가 정한 순서대로 폴더를 놓는다. PostgreSQL 함수는 같은 이름이 여럿일 수 있어 인자로 가른다.
- CI(Linux)도 `pgbouncer.rs`를 돌린다. 테스트마다 컨테이너 둘(PostgreSQL, pgbouncer)과 네트워크 하나를 만들고 끝나면 지운다.
- 큰 스키마의 조회 시간(`catalog_timing`)은 6단계에서 잰다. 조회 방식(`query_typed`)이 바뀌었으므로 관계 1만 개 조회도 다시 잰다.
