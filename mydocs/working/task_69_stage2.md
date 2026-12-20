# Task #69 2단계 보고서: PostgreSQL DDL과 객체 정보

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

`crates/drivers/postgres/src/ddl.rs`를 새로 만들어 `ddl`과 `relation_details`를 채웠다. 조회는 #68처럼 이름 없는 문장(`query_typed`)이다. 대상을 이름으로 찾고, 없으면 `Missing`이다.

**관계의 DDL**

- 테이블(`CREATE [UNLOGGED | FOREIGN] TABLE`)은 카탈로그로 짓는다.
  - 열: `format_type`, 타입의 기본과 다른 정렬(`COLLATE`), identity, 생성 열(`STORED`, 18의 `VIRTUAL`), `DEFAULT`, `NOT NULL`. 물려받기만 한 열은 뺀다.
  - 테이블 제약: `pg_get_constraintdef`. 기본 키, 고유, 배제, 검사, 외래 키 순이다. 검증하지 않은 제약(`NOT VALID`)은 테이블 뒤에 `ALTER TABLE … ADD CONSTRAINT`로 붙인다.
  - 뒤 줄: `INHERITS`, `PARTITION BY`, 기본(`heap`)이 아닌 `USING`, `WITH (저장 옵션)`, 외부 테이블의 `SERVER`·`OPTIONS`(열 옵션 포함)
  - 그 뒤: 주석(테이블, 열, 제약), 파티션(`pg_partition_tree`의 깊이 순, 경계와 하위 파티션 키, 외부 파티션), 제약이 만들지 않은 인덱스, 내부가 아닌 트리거와 그 주석
- 대상이 파티션이면 `CREATE TABLE … PARTITION OF 부모 경계` 꼴이다.
- 뷰는 `pg_get_viewdef` 앞뒤를 붙인다. 저장 옵션의 검사 옵션(`check_option`)은 뒤의 `WITH … CHECK OPTION`으로 옮긴다. 구체화된 뷰는 채우지 않았으면 `WITH NO DATA`다. 인덱스와 `INSTEAD OF` 트리거가 뒤에 온다.

**객체 하나의 DDL**

| 묶음 | 글 |
|---|---|
| 함수, 프로시저 | `pg_get_functiondef`. 인자 표기로 겹친 함수를 가른다. 인자가 없으면 같은 이름의 첫 함수다. 집계 함수는 `Unavailable(Unsupported)` |
| 시퀀스 | `pg_sequence`의 값을 모두 적고 `OWNED BY`를 붙인다. identity 열의 시퀀스는 `Unavailable(PartOfTable)` |
| 인덱스 | `pg_get_indexdef`. 제약이 만든 인덱스는 그 제약(`ALTER TABLE … ADD CONSTRAINT`)이다 |
| 제약 | `ALTER TABLE … ADD CONSTRAINT 이름 정의` |
| 트리거 | `pg_get_triggerdef`. 예쁘게 쓰기를 꺼서 테이블에 늘 스키마가 붙는다 |

- 주석은 `COMMENT ON … IS '…'`다. 리터럴은 서버 `quote_literal`과 같게 쓴다(역슬래시가 있으면 `E'…'`).
- 문장은 `;`로 끝내고 문장 사이에 빈 줄 하나를 둔다.

**관계 정보**(`relation_details`)

- 열: 트리의 열 정보(`columns`)와 같은 `ColumnMeta`, 값의 출처(identity, 생성 열, 기본값), 주석
- 행 수 어림: `reltuples`. `ANALYZE` 전(음수)이면 없다. 파티션 테이블은 리프 파티션의 합이다.
- 크기: 테이블·구체화된 뷰는 `pg_table_size`·`pg_indexes_size`·`pg_total_relation_size`, 파티션 테이블은 파티션 트리의 합이다. 뷰와 외부 테이블은 없다.
- 저장 방식은 접근 방법 이름(`heap`), 주석은 `obj_description`이다.

**그 밖**

- `catalog.rs`의 `query`·`unexpected`를 `ddl.rs`가 쓰도록 `pub(crate)`로 열었다.
- `connection.rs`의 빈 구현을 `ddl.rs` 호출로 바꿨다.
- 시험
  - 단위 10: 테이블 글(열 표기, 제약 순서, 저장 옵션, 상속, 파티션 키, 접근 방법, 외부 테이블), 파티션 글, 뷰 글, 시퀀스 글, `ON ONLY` 빼기, 리터럴, 문장 잇기, 값의 출처
  - 통합(`tests/ddl.rs`) 6: 되돌려 확인 넷(테이블, 상속·파티션·외부 테이블, 뷰, 객체), 보일 수 없는 DDL과 이름 찾기, 관계 정보와 이름 범위 표
  - pgbouncer: 트리 조회 세 바퀴에 테이블 DDL, 함수 DDL, 관계 정보를 더했다.

## 2. 계획과 달라진 점

- **되돌려 확인의 비교 대상**: 계획은 다시 읽은 DDL과 트리(`columns`·`objects`)였다. 여기에 서버 함수로 스키마 `d` 전체를 적은 목록을 더했다(열 속성, 정렬, 저장 옵션, 파티션 경계, 인덱스 정의와 유효 여부, 시퀀스 값, 소유 관계, 주석). DDL끼리만 견주면 처음 읽을 때와 다시 읽을 때 똑같이 빠진 것이 드러나지 않는다.
- **파티션 테이블의 인덱스**: `pg_get_indexdef`는 파티션 테이블의 인덱스를 `ON ONLY`로 쓴다. 파티션을 만든 뒤 그대로 실행하면 파티션에 인덱스가 생기지 않고 부모 인덱스가 무효로 남는다. 그래서 `ON`으로 바꿨다. `ON ONLY`를 그대로 두면 되돌려 확인이 서버 목록 비교에서 실패하는 것을 한 번 확인하고 되돌렸다.
- **제약이 만든 인덱스**: 계획표는 인덱스를 `pg_get_indexdef`로 적었다. 하지만 `CREATE UNIQUE INDEX`로는 기본 키가 되지 않아 그 제약의 DDL을 보인다.
- **주석의 범위**: 계획은 테이블·열 주석이었다. 같은 DDL이 만드는 인덱스·제약·트리거의 주석도 넣었다. 되돌려 확인에서 이 주석이 사라지지 않게 하기 위해서다.
- **이름 표기**: 서버 함수는 외래 키 대상, 뷰 본문, 타입, 식에 연결의 `search_path`에서 보이는 이름을 스키마 없이 쓴다(psql `\d+`와 같다). `search_path`를 비우는 트랜잭션으로 감싸면 늘 스키마가 붙는다. 하지만 왕복이 늘고 pgbouncer statement 모드에서는 `BEGIN`이 막혀 감싸지 않았다. 드라이버가 짓는 이름(테이블, 인덱스, 시퀀스, 주석 대상)은 늘 스키마를 붙인다.
- **권한 없음**: PostgreSQL 카탈로그와 `pg_get_*def`는 권한 없이 읽힌다. 그래서 이 드라이버는 `NoPrivilege`를 내지 않는다.
- **넣지 않은 것**: 계획의 범위 밖(소유자, 권한, 행 보안 정책, 규칙, 확장 통계, 발행)에 더해 아래도 넣지 않는다. 6단계 문서에 적는다.
  - 테이블스페이스
  - 파티션에만 있는 인덱스·제약·트리거
  - `serial` 열의 시퀀스: 시퀀스 DDL로 본다.
  - 18의 NOT NULL 제약 이름: 열의 `NOT NULL`로 적어 다시 만들면 기본 이름이 된다.
  - 꺼 둔 트리거, `REPLICA IDENTITY`, `CLUSTER ON`

## 3. 테스트와 확인 결과

```
cargo test -p dadb-driver-postgres --test ddl(구현 전): 5 failed
  (DDL 글이 와야 한다: Unavailable(Unsupported), 관계 정보 None 등)
cargo test -p dadb-driver-postgres --lib ddl: 10 passed
cargo test -p dadb-driver-postgres --test ddl: 6 passed
  변이 확인: index_statement가 ON ONLY를 두면 inherited_partitioned_and_foreign_tables_round_trip 실패
  (서버 카탈로그 비교), 되돌림
cargo test -p dadb-driver-postgres --test pgbouncer: 2 passed
cargo fmt --all, cargo clippy --workspace --all-targets -- -D warnings: 통과
cargo test --workspace --no-fail-fast -- --test-threads=4(Docker 켬): 통과 1,581, 실패 0, 제외 20
```

- 통합 테스트는 하나로 시작했다가 clippy 줄 수 한도(100줄)를 넘어 테이블 되돌려 확인을 둘로 나눴다(구현 전 실패 확인은 다섯 개일 때 했다).
- 앱 코드는 고치지 않아 frame-probe 빌드는 돌리지 않았다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계 MySQL·MariaDB·SQLite도 같은 방식으로 되돌려 확인한다: DDL을 실행한 뒤 다시 읽은 DDL, 트리, 서버 카탈로그를 견준다.
- 4단계 패널의 알림 `소유자·권한·정책은 넣지 않는다`는 2절의 빠짐을 모두 말하지 않는다. 문구는 계획대로 두고, 빠짐은 6단계 문서(아키텍처 드라이버 절)에 적는다.
