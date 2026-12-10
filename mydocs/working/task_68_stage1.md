# Task #68 1단계 보고서: core 카탈로그 타입과 `Connection` 메서드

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

- `crates/core/src/catalog.rs`: 객체 묶음 타입
  - `ObjectGroup { Functions, Procedures, Sequences, Constraints, Indexes, Triggers }`와 `level() -> GroupLevel { Schema, Relation }`
  - `GroupParent { Schema, Relation(RelationKind) }`: 묶음 표의 열쇠라서 `RelationKind`에 `Hash`를 더했다.
  - `ObjectScope<'a> { Schema(&str), Relation { schema, relation } }`
  - `ObjectInfo { name: Option<Box<str>>, detail: ObjectDetail }`
  - `ObjectDetail`
    - `Routine { kind: RoutineKind, arguments }`
    - `Sequence`
    - `Index { key: IndexKey, columns }`
    - `Constraint { kind: ConstraintKind, columns }`
    - `Trigger { timing: TriggerTiming, events }`
    - `group()`: 이 정보가 드는 묶음. 드라이버 통합 테스트가 결과를 확인할 때 쓴다.
  - `RoutineKind`, `IndexKey`, `ConstraintKind`(`ForeignKey(ForeignTarget)` 포함), `ForeignTarget`, `TriggerTiming`, `TriggerEvent`
  - `sort_objects`: 이름은 바이트 순, 같은 이름은 함수 인자 순, 이름이 없는 것은 뒤(원래 순서)
- `crates/core/src/driver.rs`: `Connection`에 두 메서드
  - `fn object_groups(&self, parent: GroupParent) -> &'static [ObjectGroup]`
  - `async fn objects(&mut self, scope: ObjectScope<'_>, group: ObjectGroup) -> Result<Vec<ObjectInfo>, QueryError>`
- `crates/core/src/lib.rs`: 새 타입 내보내기
- 드라이버 세 곳(`postgres`, `mysql`, `sqlite`의 `connection.rs`): 빈 묶음 표와 빈 목록. 2·3단계에서 채운다.
- `crates/app/src/fake_driver.rs`: 시험이 정하는 묶음 표와 객체
  - `FakeCatalog.groups`(부모 → 묶음), `FakeCatalog.objects`(자리와 묶음 → 객체), `set_objects`
  - 기본 카탈로그는 묶음이 없다. 그래서 지금 있는 트리 화면 테스트는 그대로다.
  - 스키마 `broken`의 객체 조회는 서버 에러(42501), `gone`은 연결 끊김이다. 관계 조회와 같다.
  - 부른 것은 `objects:{스키마}[.{관계}]:{묶음}`으로 남긴다.

## 2. 계획과 달라진 점

- **묶음 높이 함수 이름**: 계획의 `ObjectGroup::parent_level` 대신 `ObjectGroup::level`로 했다. 테스트 이름도 `groups_sit_under_schema_or_relation`, `detail_tells_its_group`, `objects_sort_by_name_then_arguments_with_unnamed_last`로 했다. 확인하는 동작은 계획과 같다.
- **실패 확인을 따로 하지 않았다.** 테스트와 타입을 한 번에 넣고 처음 컴파일했다. 테스트가 확인하는 것은 새 타입의 동작이라 타입이 없으면 컴파일되지 않는다.
- **가짜 드라이버 테스트 하나를 더했다**(`fake_objects_return_what_the_test_set`). `set_objects`를 4단계 전까지 쓰는 곳이 없어 clippy(`dead_code`)가 막았고, 시험이 넣은 표와 객체를 그대로 돌려주는지 이 단계에서 확인해 둔다.

## 3. 테스트와 확인 결과

```
cargo test -p dadb-core catalog
test catalog::tests::detail_tells_its_group ... ok
test catalog::tests::groups_sit_under_schema_or_relation ... ok
test catalog::tests::objects_sort_by_name_then_arguments_with_unnamed_last ... ok
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 244 filtered out
```

전체 확인:

```
cargo fmt --all                                         → 바뀐 것 없음
cargo clippy --workspace --all-targets -- -D warnings   → 경고 없음
cargo test --workspace --no-fail-fast                   → 결과 50묶음(테스트 바이너리 42개와 문서 테스트 8개), 1511 통과, 0 실패, 20 무시(측정용)
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2·3단계는 드라이버의 빈 구현을 채운다. 묶음 표는 수행계획서 3.2절 표 그대로이고 드라이버마다 단위 테스트로 확인한다.
- 트리거 사건의 순서는 DB마다 알려 주는 방식이 다르다(PostgreSQL은 비트, MySQL·SQLite는 트리거마다 하나). 그래서 `INSERT`, `UPDATE`, `DELETE`, `TRUNCATE` 순으로 정해 core 문서(`ObjectDetail::Trigger`)에 적었다. 드라이버는 이 순서로 넣는다.
- 4단계 화면 테스트는 `FakeCatalog.groups`와 `set_objects`로 폴더와 객체를 넣는다.
