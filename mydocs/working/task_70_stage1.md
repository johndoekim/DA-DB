# Task #70 1단계 보고서: core 출처 타입

| 항목 | 값 |
|---|---|
| 이슈 | #70 |
| 브랜치 | `task/70-result-column-source` |
| 마일스톤 | P2 |
| 수행계획서 | [task_70.md](../plans/task_70.md) |
| 구현계획서 | [task_70_impl.md](../plans/task_70_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/core/src/result.rs`
  - `ColumnOrigin`을 더했다.
    - `Named(OriginName)`: 이름을 아는 출처
    - `Numbered { relation: u32, column: i16 }`: PostgreSQL 테이블 OID와 열 번호
  - `OriginName { schema, relation, column }`과 `OriginName::new`를 더했다.
  - `ColumnInfo`에 `origin: Option<ColumnOrigin>`을 더했다.
    - `ColumnInfo::new`는 출처 없이 만든다.
    - `with_origin`으로 붙인다.
  - `ColumnOrigin::name()`은 이름 출처일 때만 이름을 준다.
- `crates/core/src/driver.rs`: `Connection::column_origins(&mut self, columns) -> Result<Vec<Option<OriginName>>, QueryError>`를 더했다.
  - 기본 구현은 이름 출처를 그대로, 번호 출처와 출처 없음은 `None`으로 돌려준다.
  - MySQL·SQLite 드라이버와 앱의 가짜 드라이버는 기본 구현을 쓴다.
- `crates/core/src/lib.rs`: `ColumnOrigin`, `OriginName`을 내보낸다.
- `crates/drivers/sqlite/src/value.rs`: `ColumnInfo` 구조체 리터럴을 `ColumnInfo::new`로 바꿨다. 새 칸이 생겨도 이 자리를 고치지 않는다.
- 테스트 `result::tests::origin_is_added_separately_and_named_only_when_known`
  - `new`는 출처가 없다.
  - `with_origin`은 다른 칸을 그대로 둔다.
  - 이름은 `Named`에서만 나온다.

## 2. 계획과 달라진 점

- SQLite 드라이버의 구조체 리터럴은 `origin: None`을 적지 않고 `ColumnInfo::new`로 바꿨다. 결과는 같다. 2단계에서 `with_origin`을 붙인다.
- 기본 구현은 트레이트를 구현한 가짜 연결 없이 확인할 수 없다.
  - 그래서 그 핵심인 `ColumnOrigin::name`을 단위 테스트했다.
  - 기본 구현 자체는 2단계에서 MySQL·SQLite 드라이버 통합 테스트로 확인한다.

## 3. 테스트와 확인 결과

먼저 테스트만 넣고 돌린 결과:

```
error[E0432]: unresolved imports `super::ColumnOrigin`, `super::OriginName`
error[E0609]: no field `origin` on type `ColumnInfo`
error[E0599]: no method named `with_origin` found for struct `ColumnInfo` in the current scope
```

구현한 뒤 결과:

```
$ cargo test -p dadb-core --lib result::tests
test result::tests::origin_is_added_separately_and_named_only_when_known ... ok
(result::tests 10개 통과, 측정용 1개 무시)

$ cargo fmt --all
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)

$ cargo test -p dadb-core -p dadb-driver-sqlite
passed 404 failed 0 ignored 6
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계에서 할 일
  - 드라이버 셋이 `with_origin`으로 출처를 붙인다.
  - PostgreSQL 드라이버는 `column_origins`를 구현한다.
- 출처가 붙으면 `ColumnInfo`를 통째로 비교하는 드라이버 테스트(예: `crates/drivers/sqlite/tests/query.rs`)의 기대값을 고쳐야 한다.
