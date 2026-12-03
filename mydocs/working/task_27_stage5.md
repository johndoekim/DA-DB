# Task #27 5단계 보고서: 카탈로그와 이름 규칙 확인

| 항목 | 값 |
|---|---|
| 이슈 | #27 |
| 브랜치 | `task/27-mysql-driver` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_27.md](../plans/task_27.md) |
| 구현계획서 | [task_27_impl.md](../plans/task_27_impl.md) |
| 작성일 | 2026-12-02 |
| 승인 | G1 때의 지시 "응 A로 쭉 진행하자 푸쉬 전까지 ㅇㅇ"에 따라 멈추지 않고 진행(작업 절차 1절 예외) |

## 1. 한 일

3단계의 메타데이터 조회와 1단계의 MySQL 이름 규칙을 서버로 확인했다. 드라이버·core 코드는 고치지 않았다(시험이 모두 통과했다).

- `tests/catalog.rs`(MySQL 9.7, MariaDB 12.3)
  - 시스템 DB(`mysql`, `information_schema`, `performance_schema`, `sys`)는 숨기고 `test`는 보인다.
  - 관계 종류와 이름순: 뷰 → `View`, 테이블 → `Table`, MariaDB 시스템 버전 테이블 → `Table`, MariaDB 시퀀스 → 빠짐.
  - 열: 정의 순서, 타입(`COLUMN_TYPE` 그대로), NOT NULL, 기본 키.
  - 없는 스키마·관계는 빈 목록.
  - 이름: 한글(`주문`·`금액`), 따옴표와 백슬래시(`` a'b\c ``), 대소문자만 다른 테이블(`Case`, `case`)이 모두 목록에 보이고, 열을 물으면 그 테이블의 열만 온다. 16진 리터럴로 이름을 넣는 방법이 맞다는 확인이다.
  - `search_path`: DB `test`로 연결하면 `["test"]`, DB 없이 연결하면 빈 목록.
  - 저장 프로그램: 에디터가 나누는 그대로(`statements_to_run`) 실행한 `CREATE PROCEDURE`(`DECLARE`, `IF … END IF`, `CASE … END CASE`, 빈 `BEGIN END`)와 `CREATE TRIGGER … BEGIN … END`가 만들어지고, `CALL add_audit(-7)`이 트리거를 거쳐 `7`을 넣는다. 스크립트 하나가 네 문장으로 나뉜다.
- `tests/keywords.rs`(네 버전): 서버의 `information_schema.KEYWORDS` 단어마다
  - 자동완성 키워드(`completion_keywords(MySql)`)에 있다.
  - `quote_identifier`가 따옴표 없이 남기는 단어는 서버가 따옴표 없이 열 별칭과 열 이름으로 받고, 감싸는 단어는 감싼 이름으로 받는다.
- `tests/catalog_timing.rs`(측정용): 테이블 1만 개 DB의 `relations` 시간.

## 2. 계획과 달라진 점

- **`catalog_query_can_be_cancelled`는 두지 않았다.** `information_schema` 조회를 시험에서 오래 걸리게 할 방법이 없다(1만 테이블도 수십 ms다, 3절). 메타데이터 조회는 `execute`와 같은 길(`text_rows` → `execute` → `next_chunk`)을 써서, 3·4단계의 취소 시험이 같은 길을 확인한다.
- **MariaDB의 열 타입은 정수 표시 폭을 붙인다**(`int(10) unsigned`). MySQL 8.0.19부터는 붙이지 않는다(`int unsigned`). 트리는 서버가 준 `COLUMN_TYPE`을 그대로 보이므로 시험의 기대값을 서버마다 나눴다.
- 1만 테이블 측정 준비는 DDL마다 디스크에 쓰지 않게 서버 설정(`innodb_flush_log_at_trx_commit = 0`, `sync_binlog = 0`)을 바꾸고 만든다. 처음에는 그대로 만들다가 MySQL 9.7에서 9분이 넘게 걸려 멈추고 다시 돌렸다. 잰 것은 만든 뒤의 조회 시간이라 결과와 상관없다.

## 3. 테스트와 확인 결과

```
cargo test -p dadb-driver-mysql --no-fail-fast --test catalog --test keywords
test mariadb_latest_catalog ... FAILED      (MariaDB의 int(10) unsigned, 2절)
test mysql_latest_catalog ... ok
test mariadb_previous_keywords ... ok
test mariadb_latest_keywords ... ok
test mysql_latest_keywords ... ok
test mysql_previous_keywords ... ok

(기대값을 서버마다 나눈 뒤)
cargo test -p dadb-driver-mysql --no-fail-fast --test catalog
test mariadb_latest_catalog ... ok
test mysql_latest_catalog ... ok
test result: ok. 2 passed; 0 failed
```

**테이블 1만 개 관계 목록 시간**(release, 로컬 컨테이너, 5회)

```
cargo test -p dadb-driver-mysql --release --test catalog_timing -- --ignored --nocapture
MySql("9.7"): 테이블 10000개 관계 목록 중앙값 20.7524ms (5회 [20.3567ms, 20.4345ms, 20.7524ms, 20.9999ms, 44.9944ms]), 만드는 데 431.4151337s
MariaDb("12.3"): 테이블 10000개 관계 목록 중앙값 63.8592ms (5회 [62.8994ms, 63.0744ms, 63.8592ms, 65.4001ms, 944.0426ms]), 만드는 데 273.0737114s
test result: ok. 1 passed; 0 failed
```

MariaDB의 첫 조회(944 ms)는 테이블 정의 캐시가 비어 있을 때다. 트리를 처음 펼칠 때 1초 가까이 걸릴 수 있고, 그동안 트리 자리는 `불러오는 중…`이다(조회는 트리 전용 연결에서 하므로 에디터는 막히지 않는다). PostgreSQL 1만 관계 측정(#24)과 같은 크기의 DB다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 6단계에서 `ConnectionConfig`가 바뀌면 `tests/catalog.rs`의 `config.database = …`를 새 모양에 맞춘다.
- 8단계 아키텍처 문서: MySQL 트리는 `information_schema`라 권한 있는 객체만 보인다. MariaDB 열 타입은 표시 폭을 붙인다.
