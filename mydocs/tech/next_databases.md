---
title: 다음에 지원할 DB
description: 로드맵에 정해진 DB 다음에 무엇을 넣을지. 후보마다 쓰는 사람, 드라이버, 취소와 읽기 전용, 시험 방법을 조사한 결과와 권하는 순서.
last_verified: 2026-12-30
---

# 다음에 지원할 DB

#187에서 조사했다. 지금 지원하는 DB는 PostgreSQL, MySQL, MariaDB, SQLite, SQL Server, ClickHouse(#185), DuckDB(#186)이고, 로드맵에 MongoDB, Redis(전용 화면 필요)와 Oracle(#78, 드라이버에 취소가 생기면)이 있다.

## 1. 결론

| 순서 | DB | 까닭 | 이슈 |
|---|---|---|---|
| 1 | CockroachDB, TiDB, YugabyteDB | 지금 드라이버로 SQL 실행, 결과 받기, 취소가 이미 된다. 조회문 몇 개를 고치면 트리와 정보 화면도 쓸 수 있고, Docker로 시험할 수 있다. 새 의존성이 없다 | [#231](https://github.com/johndoekim/DA-DB/issues/231) |
| 2 | BigQuery | 로드맵에 없는 DB 가운데 설문에서 가장 많이 쓴다(6.7%). 서버가 취소와 읽기 전용을 지켜 준다. **시험할 계정이 있어야 시작한다** | [#232](https://github.com/johndoekim/DA-DB/issues/232) |

**요청이 오면 다시 볼 것**

- **Snowflake**: 순위는 가장 높다(6위). 계정이 필요하고, 연결에 읽기 전용을 거는 방법을 찾지 못했다. 계정이 생기면 읽기 전용부터 확인한다.
- **Databricks**: 아래 표에서 1년 사이 점수가 가장 많이 올랐다. Snowflake와 같은 두 가지가 걸린다.
- **Trino**: 취소, 읽기 전용, Docker 시험이 모두 된다. 쓰는 사람이 적어 뒤로 둔다.
- **Redshift**: 카탈로그만 따로 쓰면 되지만 시험에 비용이 든다.
- **큐브리드**: 국내 공공부문에서 2위다. 프로토콜을 직접 말해야 하고, 앱이 읽기 전용을 걸 수 없다. 국내 사용자의 요청이 있으면 읽기 전용 연결을 거절하는 방식(TiDB와 같다)으로 시작할 수 있다.

**넣지 않을 것**: Db2(사용자가 IBM 드라이버를 설치해야 한다), SAP HANA(크레이트에서 취소를 찾지 못했다). 사정이 바뀌면 다시 본다. Firebird, Teradata, 티베로, 알티베이스는 자세히 보지 않아 정하지 않았다.

아직 베타 사용자의 요구가 없다. 출시한 뒤 요청이 모이면 이 순서를 바꾼다.

## 2. 거르는 기준

1. **취소**: 도는 쿼리를 다른 연결이나 요청으로 멈출 수 있는가. 못 하면 넣지 않는다.
2. **읽기 전용**: 서버가 막아 주는가. 앱의 SQL 판별만으로는 약속하지 않는다.
3. **시험**: Docker로 실제 서버를 띄울 수 있는가. 계정이 필요하면 계정과 비용을 작업지시자가 정해야 한다.
4. **쓰는 사람**: 아래 3절.
5. **값**: 새 의존성, 실행 파일 크기, 만드는 데 드는 일.

ODBC로 한 번에 여럿을 붙이는 길은 고르지 않았다. 사용자가 DB마다 ODBC 드라이버를 설치해야 하고, 취소와 읽기 전용이 드라이버마다 달라 약속할 수 없다.

## 3. 쓰는 사람

두 지표는 재는 것이 다르다. DB-Engines는 검색 결과와 구인 글 등에 나온 정도이고, 설문은 "지난 1년에 많이 썼다"고 답한 개발자의 비율이다.

| DB | DB-Engines 2026-12 순위(점수, 1년 변화) | Stack Overflow 설문 2026(2025) |
|---|---|---|
| Snowflake | 6위(216.5, +14.1) | 4.5%(4.1%) |
| Databricks | 7위(183.8, +45.8) | 4.2%(3.4%) |
| IBM Db2 | 9위(101.2, -14.6) | 2.2%(2.4%) |
| Google BigQuery | 19위(46.8, -16.0) | 6.7%(6.5%) |
| SAP HANA | 21위(32.1, -0.3) | 문항에 없음 |
| Teradata | 23위(30.4, -3.6) | 문항에 없음 |
| Firebird | 32위(18.7, +1.8) | 문항에 없음 |
| Amazon Redshift | 35위(15.8, +1.0) | 2.2%(2.3%) |
| Trino | 48위(8.4, +1.4) | 문항에 없음 |
| CockroachDB | 68위(4.6, -0.2) | 1.0%(1.0%) |
| TiDB | 82위(3.3, +0.1) | 문항에 없음 |
| YugabyteDB | 105위(2.6, +0.4) | 문항에 없음 |
| *견줄 것: ClickHouse* | *25위(27.2, +5.9)* | *3.6%(2.4%)* |
| *견줄 것: DuckDB* | *41위(12.0, +2.5)* | *5.7%(3.3%)* |

**국내**: 행정안전부와 NIA의 「2026년도 범정부EA기반 공공부문 정보자원 현황 통계보고서」에서 큐브리드는 2025년 말 공공부문 DBMS의 13.24%로 2위다(전해 10.6%). 보도는 큐브리드의 발표를 옮긴 것이고 보고서 원문은 보지 않았다. 티베로와 알티베이스도 공공·금융에서 쓰지만 점유율은 찾지 못했다.

## 4. 후보마다 본 것

| DB | 붙는 길과 Rust 크레이트 | 취소 | 읽기 전용 | 시험 |
|---|---|---|---|---|
| Snowflake | HTTP SQL API. 결과를 조각으로 나눠 받는다. `snowflake-connector-rs` 1.3.0(2026-12-26)이 있다 | 된다(`POST …/statements/{handle}/cancel`) | 연결에 거는 방법을 찾지 못했다. 역할(role)의 권한으로 막는다 | 계정이 필요하다. 로그인은 OAuth나 키 쌍이다. 비밀번호만 쓰는 로그인은 2026년에 단계적으로 막힌다 |
| BigQuery | REST. 공식 크레이트 `google-cloud-bigquery` 0.21.0(2026-12-15)이 있다 | 된다(`jobs.cancel`). 취소해도 요금이 나올 수 있다 | 토큰의 범위를 `bigquery.readonly`로 청한다 | 계정이 필요하다. 샌드박스는 카드 없이 된다. 읽은 양만큼 요금이 나와 실행 전에 양을 알려야 한다(`maximumBytesBilled`로 막을 수 있다) |
| Databricks | Statement Execution API(HTTP). 응답에 바로 담는 결과는 25 MiB까지다 | 된다 | 연결에 거는 방법을 찾지 못했다 | 계정이 필요하다. Free Edition이 있다 |
| Amazon Redshift | PostgreSQL 프로토콜. 지금 드라이버의 연결 부분을 쓸 수 있다. 카탈로그는 따로 써야 한다 | 된다(`PG_CANCEL_BACKEND`) | 된다(`BEGIN READ ONLY`) | 계정과 비용이 필요하다. Docker 이미지가 없다 |
| Trino | HTTP(`/v1/statement`와 `nextUri`). `trino-rust-client` 0.13.0(2026-12-16)이 있다. 프로토콜이 단순해 ClickHouse처럼 직접 말할 수도 있다 | 된다(`DELETE nextUri`) | 된다(`START TRANSACTION READ ONLY`). 커넥터가 지키는지는 해 봐야 한다 | Docker 이미지가 있다(484, 약 1 GB) |
| SAP HANA | 순수 Rust 크레이트 `hdbconnect_async` 0.33.0(2026-10-01) | 크레이트의 변경 기록과 문서에서 찾지 못했다 | 찾지 못했다 | 확인하지 않았다 |
| IBM Db2 | `ibm_db` 1.0.8. IBM의 CLI 드라이버를 사용자가 설치해야 한다. 순수 Rust로 DRDA 프로토콜을 말하는 크레이트는 없다 | CLI에 있다. 해 보지 않았다 | 확인하지 않았다 | 확인하지 않았다 |
| 큐브리드 | Rust 크레이트가 없다. 공식 JDBC 드라이버의 소스(BSD)를 보고 프로토콜을 직접 말해야 한다 | 된다(소스에 취소 요청이 있다) | **클라이언트가 걸 수 없다.** JDBC의 `setReadOnly`는 아무 일도 하지 않는다. 브로커의 `ACCESS_MODE=RO`는 관리자가 정한다 | Docker 이미지가 있다(`cubrid/cubrid:11.4`) |
| Firebird | `rsfbclient` 0.31.0 | 확인하지 않았다 | 확인하지 않았다 | 확인하지 않았다 |

크레이트의 버전과 배포일은 crates.io에서 봤다. 크레이트를 실제로 써 보지는 않았다. Teradata, 티베로, 알티베이스는 공개된 프로토콜 문서나 소스를 찾아보지 않았다.

## 5. 지금 드라이버로 붙여 본 호환 DB

2026-12-30에 `main`(#184까지)의 드라이버로 붙여 봤다. PostgreSQL 18과 MySQL 8.4에서 같은 확인을 돌려 견줬다. 서버는 한 대짜리 Docker 컨테이너이고 앱의 화면은 띄우지 않았다.

| 확인 | CockroachDB 26.4.3 | YugabyteDB 2026.1.3.3 | TiDB 8.5.8 |
|---|---|---|---|
| 드라이버 | PostgreSQL | PostgreSQL | MySQL |
| 연결, 타입 있는 결과, 20만 행 받기 | 된다 | 된다 | 된다 |
| 취소 | 된다(2 ms) | 된다(10 ms) | 된다(11 ms) |
| 수동 커밋, 저장점 | 된다 | 된다 | 된다 |
| 읽기 전용 | 된다(서버가 거절) | 된다(서버가 거절) | **연결이 거절된다.** 세션을 읽기 전용으로 바꾸는 문장이 듣지 않는다 |
| 트리의 테이블과 뷰 | **보이지 않는다.** `relispartition`이 NULL이라 조건에서 빠진다 | 된다 | 된다 |
| 열, 제약, 인덱스 | 된다 | 된다 | 된다. 검사 제약은 보이지 않는다 |
| 이름 찾기, 다이어그램 | 비어 있다(위와 같은 까닭으로 보인다) | 된다 | 된다 |
| DDL 보기 | 오류 | 된다 | 된다 |
| 객체 정보 | 오류(`pg_partition_tree`가 없다) | 된다 | 된다 |
| 셀 편집에 쓰는 열 출처 | 된다 | 된다 | 된다 |
| 구조 비교 | 비어 있다 | 된다 | 오류(`srs_id` 열이 없다) |
| 세션 목록 | 오류(`pg_blocking_pids`의 꼴이 다르다) | 된다 | 오류(`INNODB_TRX`가 없다) |
| 서버 상태 그래프 | 오류 | 오류(`pg_current_wal_lsn`이 없다) | 값이 모두 비어 있다 |
| 실행 계획 | 오류(`FORMAT JSON`이 없다) | 된다 | 예상 계획은 오류. 실제 실행 계획은 표로 온다 |

- 셀 저장, 가져오기, 테이블 만들기와 고치기는 해 보지 않았다.
- Aurora, Supabase, Neon처럼 PostgreSQL이나 MySQL 서버를 그대로 쓰는 서비스는 여기서 따로 보지 않았다.

## 6. 출처

2026-12-29에 확인했다.

- 순위: [DB-Engines Ranking](https://db-engines.com/en/ranking)
- 설문: [Stack Overflow Developer Survey 2017~2026 모음](https://datahub.io/core/developer-survey)의 `databases-over-time.csv`. 설문 원문의 표가 아니라 다른 곳에서 정리한 자료다
- 국내: [디지털투데이](https://www.digitaltoday.co.kr/en/view/101651/cubrid-ranks-second-in-public-sector-dbms-market-share-targets-legacy-system-replacement-demand), [바이라인네트워크](https://byline.network/2025/09/9086/)
- Snowflake: [SQL API](https://docs.snowflake.com/en/developer-guide/sql-api/reference), [취소](https://docs.snowflake.com/developer-guide/sql-api/cancelling-requests), [인증](https://docs.snowflake.com/en/developer-guide/sql-api/authenticating), [비밀번호 로그인 중단 계획](https://docs.snowflake.com/en/user-guide/security-mfa-rollout)
- BigQuery: [jobs.query](https://docs.cloud.google.com/bigquery/docs/reference/rest/v2/jobs/query), [jobs.cancel](https://docs.cloud.google.com/bigquery/docs/reference/v2/jobs/cancel), [샌드박스](https://docs.cloud.google.com/bigquery/docs/sandbox)
- Databricks: [Statement Execution API](https://docs.databricks.com/aws/en/dev-tools/sql-execution-tutorial), [Free Edition](https://docs.databricks.com/aws/en/getting-started/free-edition)
- Trino: [클라이언트 프로토콜](https://trino.io/docs/current/develop/client-protocol.html), [START TRANSACTION](https://trino.io/docs/current/sql/start-transaction.html)
- 큐브리드: [JDBC 드라이버 소스](https://github.com/CUBRID/cubrid-jdbc)(`UConnection.java`의 `cancel`), [CAS 프로토콜 정리](https://cubrid-lab.github.io/pycubrid/PROTOCOL/), [브로커](https://cubrid.org/manual/en/11.4/admin/control.html)
- SAP HANA: [hdbconnect_async](https://docs.rs/crate/hdbconnect_async/latest)의 변경 기록
- Db2: [ibm_db](https://docs.rs/crate/ibm_db/latest)
- Redshift: [PG_CANCEL_BACKEND](https://docs.aws.amazon.com/redshift/latest/dg/PG_CANCEL_BACKEND.html), [BEGIN](https://docs.aws.amazon.com/redshift/latest/dg/r_BEGIN.html), [지원하지 않는 PostgreSQL 기능](https://docs.aws.amazon.com/redshift/latest/dg/c_unsupported-postgresql-features.html)
