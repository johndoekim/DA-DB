# Task #69 3단계 보고서: MySQL·MariaDB와 SQLite DDL과 객체 정보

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

### MySQL·MariaDB(`crates/drivers/mysql/src/ddl.rs`)

DDL은 서버의 `SHOW CREATE …` 글이다. 있는지는 `information_schema`에서 이름을 바이트로 견줘 먼저 본다(#68의 이름 리터럴). 그래서 대소문자만 다른 테이블(`Case`, `case`)을 가른다.

| 대상 | 글 |
|---|---|
| 테이블 | `SHOW CREATE TABLE` 뒤에 그 테이블의 트리거(`SHOW CREATE TRIGGER`). 트리거는 사건·때마다 실행 순서(`ACTION_ORDER`)대로 둔다 |
| 뷰 | `SHOW CREATE VIEW` |
| 함수, 프로시저 | `SHOW CREATE FUNCTION`·`PROCEDURE`. 서버가 글을 NULL로 주면(남이 만든 루틴을 볼 권한이 없다) `Unavailable(NoPrivilege)` |
| MariaDB 시퀀스 | `SHOW CREATE SEQUENCE`. MySQL 서버에서는 늘 `Missing`이다 |
| 인덱스, 제약 | `SHOW CREATE TABLE` 글에서 그 이름의 줄로 만든 `ALTER TABLE 관계 ADD 줄`. 기본 키는 두 묶음 모두 `PRIMARY`이고, 고유 인덱스는 제약이기도 하다. 이름이 같은 고유 키와 외래 키는 제약 DDL에 둘 다 나온다 |
| 트리거 | `SHOW CREATE TRIGGER` |

- 앞의 소유자(`DEFINER=…`)는 뺀다. 다른 서버나 사용자에게 옮겨 실행할 때 걸리기 때문이다. 이름이나 본문 안의 같은 글자는 건드리지 않도록, 앞에 따옴표가 없을 때만 뺀다.
- 서버가 권한 없음 에러(1044, 1142, 1143, 1227, 1370)를 내면 `NoPrivilege`, 없음 에러(1049, 1146, 1305, 1360, 4089, 4091)를 내면 `Missing`이다.
- 테이블 제약 목록에는 있는데 `SHOW CREATE TABLE`에 줄이 없는 제약은 `Unavailable(PartOfTable)`이다. MariaDB 서버의 열 검사 제약(`qty INT CHECK (…)`)이 열 줄 안에 있는 경우다.

**관계 정보**

- 열: 트리와 같은 `ColumnMeta`(`catalog::column_meta`로 뽑았다), 값의 출처, 주석
  - 출처: `EXTRA`의 `auto_increment`는 `Identity(AutoIncrement)`, `VIRTUAL`·`STORED`·`PERSISTENT GENERATED`는 생성 열(`GENERATION_EXPRESSION`)이다. 그 밖은 `COLUMN_DEFAULT`이다.
  - MariaDB 서버는 기본값 없는 열을 `NULL`이라는 글로 줘서 없음으로 본다.
- 테이블은 `TABLE_ROWS`(행 수 어림), `DATA_LENGTH`·`INDEX_LENGTH`(크기), 엔진, 주석이 있다. 뷰는 없다(뷰의 `TABLE_COMMENT`는 `VIEW`라는 글이다).

### SQLite(`crates/drivers/sqlite/src/ddl.rs`)

DDL은 `sqlite_schema`에 저장된 글 그대로다.

- 테이블 뒤에는 그 테이블의 인덱스(이름순)와 트리거(만든 순서)가, 뷰 뒤에는 트리거가 온다.
- 테이블 정의가 만든 인덱스(글이 NULL인 `sqlite_autoindex_…`)와 제약은 `PartOfTable`이다. 제약은 이름이 없어(#68) 관계가 테이블이면 늘 그렇다.
- 함수·프로시저·시퀀스, 없는 스키마는 `Missing`이다.
- 이름은 SQLite 엔진처럼 ASCII 대소문자를 가리지 않는다.
- 작업은 연결 스레드에서 한다. 대상의 이름을 가진 `Wanted`로 바꿔 보낸다.

**관계 정보**

- 열: 트리와 같은 `ColumnMeta`에 출처를 더한다. 기본값은 `pragma_table_xinfo`의 `dflt_value`, 생성 열은 `hidden` 2(읽을 때 계산)·3(저장)이다. 생성 열의 식과 `AUTOINCREMENT`는 저장된 `CREATE TABLE` 글에서 읽는다(아래 core 함수). 식을 읽지 못하면 `?`다.
- 행 수 어림은 `sqlite_stat1`이 있을 때만 그 `stat`의 첫 수다. 빈 테이블은 `ANALYZE`가 줄을 남기지 않아 없다.
- 크기, 저장 방식, 주석은 없다.

### core와 그 밖

- `Ddl::from_statements`: 문장마다 `;`로 끝내고 빈 줄 하나로 잇는다. 세 드라이버가 같은 꼴을 쓰도록 2단계 PostgreSQL의 문장 잇기도 이것으로 바꿨다.
- `create_table_columns`(`sql_check/ddl.rs`): `CREATE TABLE` 글의 열 정의마다 생성 식과 `AUTOINCREMENT`를 읽는다. 테이블 제약은 건너뛴다.
- MySQL `catalog.rs`
  - `name_literal`, `text_rows`, `cell`, `TextRow`를 `ddl.rs`가 쓰도록 `pub(crate)`로 열었다.
  - `column_meta`를 뽑아 냈다.
  - 결과 칸이 `Decimal`(부호 없는 큰 수)일 때도 글로 읽는다.
- SQLite `catalog.rs`: `SCHEMA_EXISTS_SQL`, `schema_table`, `text`를 `pub(crate)`로 열었다.
- 시험
  - MySQL 단위 5: 키·제약 줄 찾기(백틱·한글·쉼표가 든 이름, 열 줄과 주석 속 글은 줄이 아님), 같은 이름의 고유 키와 외래 키, 이름 없는 줄, 소유자 빼기, 값의 출처
  - MySQL·MariaDB 통합(`tests/ddl.rs`, 9.7과 12.3): 아래를 서버마다 확인한다.
    - 되돌려 확인: 테이블(트리거 포함), 뷰, 함수, 프로시저, MariaDB 시퀀스, 인덱스, 외래 키, 검사 제약, 트리거, 이름에 백틱이 든 테이블
    - 키 줄의 DDL과 열 검사 제약
    - 없는 객체와 대소문자만 다른 이름
    - 관계 정보와 이름 범위 표
    - 권한이 적은 사용자의 함수
  - SQLite 단위 2(값의 출처, `stat`의 첫 수)와 통합 4: 되돌려 확인(테이블, 뷰, 인덱스, 뷰 트리거, 따옴표 이름), 테이블 정의의 일부와 없는 객체, 붙인 스키마, 관계 정보와 `ANALYZE`
  - core 단위 3: `from_statements`, `create_table_columns` 둘

되돌려 확인은 2단계와 같다. DDL을 읽고 지운 뒤 에디터의 문장 나누기대로 실행한다. 그다음 다시 읽은 DDL과 트리(관계마다 열, DDL, 묶음의 객체)를 처음과 견준다. MySQL·SQLite는 서버가 아는 것을 DDL 글(`SHOW CREATE`, 저장된 글)이 다 담는다. 그래서 2단계의 서버 카탈로그 목록 대신 관계 DDL을 견준다.

## 2. 계획과 달라진 점

- **이름 표기**: MySQL·MariaDB와 SQLite의 DDL은 이름에 스키마를 붙이지 않는다. `SHOW CREATE`와 저장된 글이 그렇다(`mysqldump`, SQLite `.schema`와 같다). 인덱스·제약의 `ALTER TABLE`도 맞춰 관계 이름만 쓴다. 지금 DB(붙인 SQLite DB는 `main`)에서 실행하는 글이다. 6단계 문서에 적는다.
- **소유자 빼기**: 계획에 없던 처리다. 1절의 까닭으로 뺐다. `SQL SECURITY DEFINER` 뷰·루틴을 다른 사용자가 다시 만들면 소유자가 그 사용자로 바뀐다.
- **권한이 적은 사용자**: 계획은 시험 사용자(`dadb`, DB `test`의 모든 권한)였다. MariaDB 서버는 그 권한에 루틴 글 보기가 들어 있어 남의 함수 글도 준다. 그래서 함수 실행 권한만 가진 사용자를 따로 만들어 두 서버 모두 `NoPrivilege`를 확인했다. `dadb`가 만든 자기 함수는 글이 온다.
- **MySQL `TABLE_CONSTRAINTS`**: MySQL 서버는 `CONSTRAINT_NAME`의 정렬을 `utf8mb3_tolower_ci`로 못박아 두어 이름 리터럴과 바로 견주면 에러(1267)다. 열을 `utf8mb4_bin`으로 바꿔 견준다. 첫 통합 실행에서 드러났다.
- **SQLite 인덱스 순서**: 테이블 DDL의 인덱스는 이름순이다. 만든 순서(`rowid`)로 두면 인덱스 하나를 지우고 다시 만들 때 테이블 DDL이 바뀐다. 트리거는 만든 순서다. 같은 사건의 트리거가 실행되는 순서는 만든 순서로 정해져, 그 순서대로 다시 만들면 실행 순서도 같다.
- **core 추가**: 계획의 파일 목록에 없던 core 함수 둘(`Ddl::from_statements`, `create_table_columns`)을 더하고 PostgreSQL 문장 잇기를 그것으로 바꿨다. SQLite 엔진은 생성 식과 `AUTOINCREMENT`를 표 모양으로 알려 주지 않는다. 그래서 저장된 글을 읽어야 하고, core의 SQL 토큰 나누기를 쓴다.
- **시험 순서**: MySQL은 통합 시험을 먼저 썼고, 첫 실행이 위의 두 가지로 실패했다. SQLite는 구현과 함께 썼다. 그래서 두 드라이버의 연결을 빈 구현으로 되돌려 새 시험이 실패하는 것을 따로 확인했다(3절).

## 3. 테스트와 확인 결과

```
cargo test -p dadb-driver-mysql --lib ddl: 5 passed
cargo test -p dadb-driver-mysql --test ddl(첫 실행): 2 failed
  mysql_latest: Illegal mix of collations (utf8mb3_tolower_ci, utf8mb4_bin) — TABLE_CONSTRAINTS 비교
  mariadb_latest: 권한 시험에서 Text(...)가 옴 — MariaDB는 ALL에 루틴 글 보기가 있다
cargo test -p dadb-driver-mysql --test ddl: 2 passed
cargo test -p dadb-driver-sqlite --lib ddl, --test ddl: 2 passed, 4 passed
두 드라이버 연결을 빈 구현으로 되돌려 실행: SQLite 4 failed, MySQL·MariaDB 2 failed(DDL 글이 와야 한다), 되돌림
cargo fmt --all, cargo clippy --workspace --all-targets -- -D warnings: 통과
cargo test --workspace --no-fail-fast -- --test-threads=4(Docker 켬): 통과 1,597, 실패 0, 제외 20
```

- 앱 코드는 고치지 않아 frame-probe 빌드는 돌리지 않았다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계 패널은 SQLite 제약(이름 없음)에서 `DDL 보기`를 부르면 `PartOfTable` 알림을 보인다. 이름 없는 객체에 DDL 메뉴를 둘지는 4단계에서 정한다.
- 6단계 문서(아키텍처 드라이버 절)에 이름 표기(MySQL·SQLite는 스키마 없음), 소유자 빼기, 빠진 것을 적는다.
