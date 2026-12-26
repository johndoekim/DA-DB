# Task #158 1단계 보고서: core와 드라이버의 외래 키 조회

| 항목 | 값 |
|---|---|
| 이슈 | #158 |
| 브랜치 | `task/158-related-rows` |
| 마일스톤 | P4 |
| 수행계획서 | [task_158.md](../plans/task_158.md) |
| 구현계획서 | 수행계획서 5절에 합쳤다(간소 경로) |
| 작성일 | 2026-12-26 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

## 1. 한 일

- core `links.rs`: 결과의 열 출처로 셀이 온 테이블을 정하고(`linked_relation`), 그 테이블이 가진 외래 키와 그 테이블을 참조하는 외래 키를 목록 하나로 만들고(`relation_links`), 한 행의 값으로 여는 문장을 쓴다(`Link::values`, `Link::select_sql`). 열 수 없으면 까닭(`LinkGap`)을 준다.
- `Connection::referencing_keys(스키마, 관계)`를 더했다. 드라이버마다 카탈로그 조회 하나다.

  | DB | 읽는 곳 | 다루는 것 |
  |---|---|---|
  | PostgreSQL | `pg_constraint` | 파티션의 외래 키는 부모 것 하나로 |
  | MySQL·MariaDB | `information_schema.KEY_COLUMN_USAGE` | 다른 데이터베이스의 테이블 |
  | SQLite | `pragma_foreign_key_list` | 대상 열을 적지 않은 외래 키는 기본 키로 |
  | SQL Server | `sys.foreign_keys` | 다른 스키마 |

- 조건은 셀 편집의 `WHERE`를 쓰는 함수(`write_key`)를 함께 쓴다.

## 2. 계획과 달라진 점

- **SQLite의 글자 값에는 `COLLATE BINARY`를 붙이지 않는다.** 셀 편집은 고칠 행 하나를 정확히 집으려고 붙이지만, 외래 키는 열의 정렬로 견준다. `COLLATE NOCASE` 열을 `BINARY`로 찾으면 이어진 행이 빠진다.
- **PostgreSQL의 실수 키를 따옴표로 쓴다.** 실제 DB에서 이어진 행을 여는 시험이 찾았다. `real` 열을 `= 0.1`로 견주면 서버가 배정밀도로 바꿔 맞는 행이 없다. `= '0.1'`은 열의 타입으로 바뀐다. 셀 편집도 같은 함수를 쓰므로, `real`이 키에 든 테이블의 편집이 행을 찾지 못하던 것도 함께 고쳐졌다.

## 3. 테스트와 확인 결과

```text
dadb-core
test links::tests::links_of_the_cell_come_first ... ok
test links::tests::relation_comes_from_the_cell ... ok
test links::tests::repeated_columns_must_agree ... ok
test links::tests::select_quotes_names_and_values ... ok
test links::tests::values_need_every_column_once ... ok
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 455 filtered out; finished in 0.01s

dadb-driver-sqlite
test linked_rows_open ... ok
test referencing_keys_are_found ... ok
```

실제 서버(testcontainers)로 돌린 시험:

```text
PostgreSQL 18
test linked_rows_open ... ok
test referencing_keys_are_found ... ok

MySQL 9.7, MariaDB 12.3(두 시험이 이 안에서 돈다)
test mariadb_latest_catalog ... ok
test mysql_latest_catalog ... ok

SQL Server 2022(두 시험이 이 안에서 돈다)
test catalog_is_listed ... ok
```

- `referencing_keys_are_found`: 여러 열, 자기 참조, 다른 스키마, PostgreSQL의 파티션, SQLite의 적지 않은 대상 열
- `linked_rows_open`: 따옴표와 백슬래시가 든 글자, 소수, 시각, UUID, 바이트가 든 여러 열 키로 만든 문장을 실행해 양쪽의 행이 열리는지 본다. 앱과 같은 차례(열의 출처 → 제약과 참조하는 외래 키 → 값 → 문장)를 밟는다.

전체 시험은 2단계 뒤에 함께 돌린다.

**참조하는 외래 키를 찾는 시간**(release, 테이블 1,000개가 `parent` 하나를 참조하는 DB, `catalog_timing.rs`의 `referencing_keys_time`)

| 서버 | 찾는 테이블 | 처음 | 그 뒤 다섯 번 |
|---|---|---|---|
| MySQL 9.7 | `parent`(외래 키 1,000개) | 22.2 ms | 8.6~9.3 ms |
| MySQL 9.7 | `c0500`(0개) | 4.6 ms | 3.4~4.3 ms |
| MariaDB 12.3 | `parent`(외래 키 1,000개) | 43.9 ms | 9.0~10.6 ms |
| MariaDB 12.3 | `c0500`(0개) | 22.2 ms | 7.6~8.5 ms |

계획서 4절에서 걱정한 만큼 느리지 않아 조회를 고치지 않았다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 상속 자식이 있는 PostgreSQL 테이블은 열의 출처를 알 수 없어(셀 편집과 같은 한계) 찾지 못한다. 화면은 까닭을 보인다.
- MySQL·MariaDB의 `FLOAT` 열이 외래 키에 들면 행을 찾지 못할 수 있다. 서버가 배정밀도로 견주는데, 받은 값만으로는 `FLOAT`인지 `DOUBLE`인지 알 수 없다. 외래 키에 `FLOAT`를 쓰는 일이 드물어 그대로 둔다.
