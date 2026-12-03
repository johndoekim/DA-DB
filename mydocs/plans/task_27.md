# Task #27 수행계획서: DB 고르기와 MySQL/MariaDB 드라이버

| 항목 | 값 |
|---|---|
| 이슈 | #27 |
| 브랜치 | `task/27-mysql-driver` |
| 마일스톤 | P1 MVP |
| 작성일 | 2026-12-02 |
| 승인 | 2026-12-02 (G1). 작업지시자: "응 A로 쭉 진행하자 푸쉬 전까지 ㅇㅇ"(파일 DB 모양은 4.5절 A안, 나머지는 제안대로. 푸시 전까지 멈추지 않고 진행) |

## 1. 목적

로드맵 Phase 1 순서안 2번의 첫 작업이다([Phase 0 판정](../tech/phase0_verdict.md) 4절 P1-11). 두 번째 DB를 붙이면서 core 추상화를 처음으로 검증한다. 연결 화면에 DB를 고르는 칸을 한 번 만들고, 그 뒤로는 드라이버를 더해도 app을 고치지 않는다(CLAUDE.md 5절). 이 약속이 지켜지는지는 #28(SQLite)이 확인한다.

지금 상태는 다음과 같다.
- **새 연결은 목록의 첫 드라이버(PostgreSQL)로만 만든다.** 대화상자의 기본값(포트 5432, 사용자·DB `postgres`)이 app에 박혀 있다(`connection_dialog.rs`).
- **방언은 이미 끝까지 전달되지만 값이 하나다.** `Driver::dialect()`는 세션, 실행 전 확인, 트리, 자동완성까지 넘어간다. 하지만 `SqlDialect`는 `Postgres` 하나이고, 문장 나누기·위험 SQL 판별·따옴표·키워드가 모두 PostgreSQL 규칙이다.
- **연결 설정은 네트워크 DB 한 모양이다.** `ConnectionConfig`, 연결 목록 파일, 대화상자가 모두 호스트·포트·사용자·TLS를 전제한다. 파일 경로로 여는 SQLite(#28)를 app을 고치지 않고 더하려면 이번에 모양을 넓혀야 한다(4.5절).
- **MySQL용 Rust 크레이트는 안전 장치와 부딪힌다.** `mysql_async`와 `sqlx-mysql`은 연결할 때 다중 문장(`CLIENT_MULTI_STATEMENTS`)과 LOCAL INFILE(`CLIENT_LOCAL_FILES`)을 늘 켜고, 끄는 옵션이 없다(두 크레이트 소스로 확인, 4.1절).

## 2. 범위

**포함**
- core: `SqlDialect::MySql`과 MySQL 방언 규칙(3.9절), Driver trait의 화면 이름과 기본값, DB 고유 에러 번호(3.2절)
- 공용 네트워크 크레이트 `dadb-driver-net`: PostgreSQL 드라이버의 TCP·TLS 코드를 옮긴다(3.3절)
- MySQL 드라이버 `dadb-driver-mysql`: 연결(3.4절), 실행과 스트리밍(3.5절), 값 대응(3.6절), 취소(3.7절), 읽기 전용(3.8절), 카탈로그(3.10절)
- core·config: 연결 설정의 두 모양(네트워크 DB, 파일 DB), 연결 목록 파일 형식 4(3.11절)
- app: DB 고르는 칸, 드라이버가 알려 준 모양대로 입력 칸 그리기, 파일 고르기, 연결 행의 DB 표시(3.12절)
- 레지스트리 `dadb-drivers`의 `mysql` 기능(기본으로 켠다)
- 테스트: 단위 테스트, testcontainers 통합 테스트, CI(3.13절)
- 측정(7절)
- 문서: [아키텍처](../tech/architecture.md)(크레이트 구조, Driver trait, 에러, 연결 저장의 비밀번호 예외, 안전 장치의 방언, 새 "MySQL 드라이버" 절), [기술 스택](../tech/tech_stack.md)의 MySQL 줄

**범위 밖**
- **`DELIMITER` 명령**: mysql 클라이언트의 명령이고 서버 문법이 아니다. 저장 프로그램 본문은 3.9절 규칙으로 나누지 않으므로 없어도 프로시저를 만들 수 있다. mysqldump 출력처럼 `DELIMITER` 줄이 든 스크립트는 서버 문법 오류가 된다. 후속으로 제안한다.
- **둘째 이후 결과 집합**: 프로시저(`CALL`)가 결과 집합을 여럿 내면 첫 결과만 보인다(3.5절). 후속으로 제안한다.
- **그 밖의 인증 방식**: MariaDB `client_ed25519`·`parsec`, `sha256_password`, 평문 비밀번호 방식(`mysql_clear_password`), PAM·LDAP 등. 지원하는 방식을 안내하는 에러(`AuthFailure::UnsupportedMethod`)로 알린다. 후속으로 제안한다.
- **TCP가 아닌 연결**: 유닉스 소켓, Windows 이름 있는 파이프, 공유 메모리.
- **압축 프로토콜, 준비된 문장과 매개변수(`?`)**: `?`가 든 SQL은 서버가 문법 오류로 거절한다.
- **SSH 터널**: P1-13.
- **MySQL용 확인·측정 스크립트**: `check_cancel.ps1`, `measure_memory.ps1`, `measure_scroll.ps1`은 PostgreSQL 기준 그대로 둔다. MySQL 취소는 통합 테스트와 실제 앱에서 확인한다(7절).
- **에디터 연결의 `USE`를 트리·자동완성에 반영하기**: 트리 연결의 기본 DB를 쓴다. PostgreSQL에서 에디터 연결의 `SET search_path`가 보이지 않는 것과 같다.
- **시험하지 않는 버전**: MySQL 8.0 이하, MariaDB 11.4 이하. 막지는 않는다.
- **에디터 문법 강조의 방언**: 에디터는 지금처럼 일반 SQL 문법(`tree-sitter-sql`)으로 칠한다. MySQL의 `#` 주석과 백틱 이름이 주석·식별자 색으로 보이지 않을 수 있다. 실행과 판별에는 영향이 없다. 후속으로 제안한다.
- **SQLite 드라이버**: #28. 이번에는 파일 DB 모양을 core·config·app에 두고, 가짜 파일 드라이버로만 시험한다.
- **파일 DB의 비밀번호와 암호화(SQLCipher 등), 새 파일 만들기 옵션**: 파일 DB 모양은 경로 하나만 받는다(3.11절). 필요해지면 #28이나 후속에서 core 모양을 넓힌다.

## 3. 정한 내용

### 3.1 작업지시자가 정한 것

2026-12-02 대화에서 AI가 낸 안과 제안을 작업지시자가 "그래 너가 하는데로 진행"으로 받아들였다.
- **통신 구현**: 패킷 해석과 인증 암호는 `mysql_common`에 맡기고, 연결과 주고받기는 직접 짠다(4.1절 C안).
- **취소**: 누를 때마다 새 연결로 `KILL QUERY`를 보낸다. 그래서 MySQL 연결만 연결이 열려 있는 동안 비밀번호를 메모리에 둔다(4.2절 A안). 지금 원칙("연결을 맺은 뒤 비밀번호를 버린다", #24)의 예외다.
- **DB 종류**: 새 연결에서만 고르고 편집에서는 바꾸지 않는다(4.3절 A안).
- **트리**: MySQL의 database를 스키마 자리에 보이고, 시스템 DB는 숨긴다.
- **시험 대상**: MySQL과 MariaDB의 최신 LTS(버전은 3.13절).
- **범위 밖**: `DELIMITER`, 둘째 이후 결과 집합, SSH 터널.
- **파일 DB 모양**: 이번에 연결 설정을 네트워크 DB와 파일 DB 두 모양으로 넓힌다. #28은 드라이버와 레지스트리 등록만 한다(4.5절 A안). 작업지시자가 2026-12-02 AI의 추천안을 골랐다.
- **진행**: G1부터 최종 보고서까지 멈추지 않고 진행하고, 푸시와 PR 생성 전에 멈춘다(작업지시자 "푸쉬 전까지").

3.2절부터의 세부는 AI가 정했다. 작업지시자가 따로 봐 주면 좋을 것에는 "(G1 확인)"을 붙였다. "쭉 진행" 지시에 따라 모두 제안대로 정했다.

### 3.2 core: Driver trait, 방언, 에러

```rust
#[async_trait::async_trait]
pub trait Driver: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;      // 화면 이름. "PostgreSQL", "MySQL/MariaDB"
    fn form(&self) -> ConnectionForm;    // 연결 설정의 모양과 새 연결 폼의 처음 값(3.11절)
    fn dialect(&self) -> SqlDialect;
    async fn connect(&self, config: &ConnectionConfig) -> Result<Box<dyn Connection>, ConnectError>;
}

pub enum ConnectionForm {
    Network(NetworkDefaults),  // 호스트·포트·사용자·비밀번호·DB·TLS
    File,                      // 파일 경로
}

pub struct NetworkDefaults {
    pub port: u16,
    pub user: &'static str,
    pub database: &'static str,  // 빈 값이면 기본 DB 없이 연결한다
}
```

| 드라이버 | `name` | 모양 | 포트 | 사용자 | DB |
|---|---|---|---|---|---|
| PostgreSQL | `PostgreSQL` | 네트워크 | 5432 | `postgres` | `postgres` |
| MySQL | `MySQL/MariaDB` | 네트워크 | 3306 | `root` | 빈 값 |

- **방언**: `SqlDialect::MySql`을 더한다. MariaDB도 같은 값이다. 규칙은 3.9절.
- **DB 고유 에러 번호**: `ServerError`에 `native_code: Option<i32>`를 더한다. MySQL은 SQLSTATE가 `HY000`처럼 뭉뚱그린 값인 경우가 많아, 사용자는 에러 번호(예: 1064)로 찾는다. 표시는 `{message} (SQLSTATE 42000, 에러 1064)` 꼴이다. PostgreSQL은 `None`이다. SQL Server·SQLite도 고유 번호가 있어 같은 칸을 쓴다.
- `Connection` trait은 바꾸지 않는다. `search_path`는 "스키마 없이 쓴 이름을 찾는 스키마"라는 뜻 그대로 MySQL에서도 쓴다(3.10절).

### 3.3 공용 네트워크 크레이트

`crates/drivers/net`(`dadb-driver-net`)을 만들고, PostgreSQL 드라이버의 `net.rs`·`tls.rs`에서 tokio-postgres에 묶이지 않은 부분을 옮긴다.
- TCP 연결: 주소를 차례로 시도하고, nodelay·keepalive를 걸고, 연결한 주소를 돌려준다(취소 요청을 같은 주소로 보내려고).
- TLS 모드별 rustls 설정: 암호 구현(`ring`)을 설정마다 넘기고 프로세스 기본값은 건드리지 않는다. 검증기는 지금과 같다(검증 안 함, CA 체인만, CA 파일로 전체, OS 검증).
- CA 파일 읽기, rustls 에러를 `TlsFailure`로 바꾸기.

PostgreSQL 드라이버는 이 크레이트를 쓰게 바꾸고 동작은 바꾸지 않는다. 기존 TLS·연결 통합 테스트가 그대로 통과해야 한다. app은 이 크레이트를 의존하지 않는다. 정한 이유는 4.4절.

### 3.4 MySQL 연결

- **의존성**: `mysql_common`(기본 기능 끔), `tokio`, `tokio-rustls`(tokio-postgres-rustls가 이미 가져오는 크레이트), `dadb-driver-net`. `mysql_common`은 0.x라 버전마다 API가 바뀐다. 정확한 버전으로 고정하고 올릴 때는 따로 커밋한다.
- **순서**: TCP → 서버 인사(handshake) → 모드에 따라 TLS 요청 → 인증 → 세션 설정 → 읽기 전용 걸기(3.8절). 전체 10초 제한(PostgreSQL과 같다).
- **세션 설정**: `SET SESSION net_write_timeout = 600`. 서버는 클라이언트가 결과를 읽지 않으면 `net_write_timeout`(기본 60초) 뒤 쓰기를 포기하고 연결을 끊는다. app은 다 받지 않은 결과를 최대 5분 열어 두고, 정렬하거나 보기만 하는 동안에는 다음 묶음을 당기지 않는다. 기본값이면 큰 결과를 1분 넘게 보다가 스크롤할 때 에디터 연결이 끊긴다. 600초는 MySQL JDBC 드라이버가 스트리밍할 때 쓰는 값(`netTimeoutForStreamingResults`)이고 app의 5분보다 길다. 사용자가 `SHOW VARIABLES`로 바뀐 값을 볼 수 있다는 것을 아키텍처 문서에 적는다.
  - 쉬는 연결은 서버의 `wait_timeout`(기본 8시간)이 지나면 끊긴다. 다음 실행이 `ConnectionLost`가 되고, 화면은 지금처럼 다시 연결하게 한다.
- **능력 플래그**: 다중 문장과 LOCAL INFILE은 켜지 않는다. 프로시저 결과를 받으려고 `CLIENT_MULTI_RESULTS`는 켠다.
  - 서버는 한 번에 문장 하나만 실행한다. core가 문장을 잘못 나눠도 서버가 문법 오류로 거절하므로, 확인을 거치지 않은 둘째 문장이 실행되는 일이 없다.
  - `LOAD DATA LOCAL INFILE`은 서버가 거절한다. 서버가 그래도 파일을 요청하면(LOCAL INFILE 요청 패킷) 파일을 읽지 않고 빈 응답을 보낸 뒤 에러로 끝낸다. 연결은 어긋나지 않는다.
- **TLS**: PostgreSQL과 같은 다섯 모드와 같은 뜻이다(아키텍처 문서 TLS 표).

  | `TlsMode` | MySQL에서 |
  |---|---|
  | `Disable` | TLS 요청을 보내지 않는다 |
  | `Prefer` | 서버 인사에 TLS 능력이 있으면 TLS(검증 안 함), 없으면 평문 |
  | `Require` | TLS 능력이 없으면 `TlsFailure::ServerRefused` |
  | `VerifyCa`, `VerifyFull` | PostgreSQL과 같은 검증기(3.3절) |

  `Connection::transport`는 실제로 TLS로 바꿨는지로 정한다.
- **인증**: `caching_sha2_password`(MySQL 8.0+ 기본)와 `mysql_native_password`(MariaDB 기본). 서버가 방식을 바꾸자고 하면(auth switch) 이 둘 사이에서 따른다. 그 밖은 `AuthFailure::UnsupportedMethod { supported }`다.
  - **(G1 확인) 평문 연결의 `caching_sha2_password` 전체 인증**: 서버 캐시에 없는 사용자는 비밀번호 자체를 보내야 한다. TLS 연결이면 그대로 보내고, 평문이면 서버 공개키를 받아 RSA로 암호화해 보낸다. 공개키는 검증하지 않으므로, 중간자가 TLS를 막고("가능하면" 모드) 자기 키를 내밀면 비밀번호를 얻는다. mysql CLI와 JDBC는 이 경우 기본으로 거절한다(`Public Key Retrieval is not allowed`). 이 앱은 받는다.
    - 이유 1: "가능하면" 모드의 PostgreSQL도 서버가 평문 비밀번호를 요구하면 보내므로 위험 수준이 같다.
    - 이유 2: 거절하면 TLS를 끈 서버에 처음 연결하는 사용자가 이유를 모른 채 막힌다(DBeaver 사용자가 자주 겪는 에러다).
    - 막고 싶은 연결은 "필수" 이상을 쓴다. 아키텍처 문서에 적는다.
- **문자셋**: 연결 문자셋을 `utf8mb4`로 한다. 문자열 열은 UTF-8로 온다.
- **연결 속성**: `program_name=DA-DB`를 보낸다. PostgreSQL의 `application_name`처럼 `performance_schema.session_connect_attrs`에서 이 앱의 연결을 알아볼 수 있다.
- **호스트**: `/`로 시작하는 경로(유닉스 소켓)는 연결할 때 `ConnectError::Unreachable`로 알린다.
- **에러 대응**

  | MySQL | core |
  |---|---|
  | 닿지 못함(주소, 포트, 시간 초과) | `ConnectError::Unreachable` |
  | 연결할 때 서버가 보낸 에러 패킷(인증 실패 1045, DB 없음 1049, 연결 수 초과 1040 등) | `ConnectError::Rejected` |
  | 실행 중 에러 패킷 | `QueryError::Server`. `native_code`에 번호, `position`은 없다(MySQL은 위치를 주지 않는다) |
  | 서버가 연결을 끊음(소켓 닫힘, 종료·끊김 에러 1053·1927·4031 등) | `QueryError::ConnectionLost` |
  | 취소 표시가 있고 1317(`ER_QUERY_INTERRUPTED`) | `QueryError::Cancelled`. 표시가 없으면(`max_execution_time`의 3024 등) `Server` |

### 3.5 실행과 스트리밍

- 문장 하나를 `COM_QUERY`(텍스트 프로토콜)로 보낸다. 열 정의가 오면 `Execution::Rows`, OK 패킷이면 `Command { rows_affected }`다.
- 행은 `next_chunk`가 당길 때만 소켓에서 읽는다. 묶음 한도는 PostgreSQL과 같다(행 수, 또는 값 바이트 합. 바이트는 선 위로 온 값의 길이이고 NULL은 0).
- **다 받지 않은 결과를 버리면** 다음 명령 전에 남은 행을 받아서 버린다. 그동안 같은 연결의 다음 명령은 기다린다. PostgreSQL 드라이버와 같은 뜻이라 세션은 그대로다.
- **여러 결과 집합**(`CALL`): 열이 있는 첫 결과 집합을 돌려주고, 그 뒤의 결과는 첫 결과가 끝날 때 받아서 버린다. `finished()`는 모두 버린 뒤에 참이다. 열 있는 결과가 없으면 마지막 OK의 행 수로 `Command`다.
- 서버는 행을 만들면서 보내므로 첫 행이 PostgreSQL보다 일찍 올 수 있다. 화면의 상태 흐름은 그대로다.

### 3.6 값 대응

텍스트 프로토콜은 값을 서버가 만든 문자열로 보낸다. 열 정의의 타입·플래그·문자셋을 보고 `Value`로 바꾼다. 바꾸는 함수는 I/O 없는 순수 함수이고, 표시 문자열이 서버 문자열과 같은지 통합 테스트로 확인한다(PostgreSQL 드라이버와 같은 방법).

| MySQL 타입 | `Value` | `ColumnKind` | 비고 |
|---|---|---|---|
| `TINYINT`~`BIGINT`, `YEAR` | `Int` | `Int` | `TINYINT(1)`도 `Int`다. mysql CLI처럼 `0`/`1`로 보인다 |
| `BIGINT UNSIGNED` | `Int`, 넘치면 `Decimal` | `Int` | `i64`에 안 들어가는 값만 `Decimal`(아키텍처 문서 결과 타입 표) |
| `DECIMAL` | `Decimal` | `Decimal` | 서버 문자열 그대로 |
| `FLOAT`, `DOUBLE` | `Float` | `Float` | 지수 표기는 서버와 다를 수 있다(아래) |
| `CHAR`, `VARCHAR`, `TEXT` 계열, `ENUM`, `SET` | `Text` | `Text` | |
| `BINARY`, `VARBINARY`, `BLOB` 계열(문자셋 `binary`) | `Bytes` | `Bytes` | |
| `BIT` | `Bytes` | `Bytes` | 서버가 바이트로 보낸다 |
| `JSON`(MySQL) | `Json` | `Json` | MariaDB의 `JSON`은 `LONGTEXT`라 `Text`다 |
| `DATE` | `Date` | `Date` | `0000-00-00`처럼 0이 든 날짜는 서버 문자열로 `Other` |
| `DATETIME`, `TIMESTAMP` | `Timestamp` | `Timestamp` | `TIMESTAMP`는 세션 `time_zone`으로 바꾼 값이다. 서버 문자열과 같게 오프셋 없이 보인다 |
| `TIME` | `Time`, 범위 밖이면 `Other` | `Time` | MySQL `TIME`은 `-838:59:59`~`838:59:59`다. 0~24시간 밖은 서버 문자열로 `Other` |
| `GEOMETRY` 계열, `VECTOR` 등 | `Other` | `Other` | `(geometry)`처럼 타입 이름. PostgreSQL 드라이버와 같은 규칙 |

- **표시가 서버 문자열과 다른 경우**: 값은 타입대로 넣고 표시는 core 규칙을 따른다. 정렬과 `ColumnKind`가 DB마다 같게 동작하게 하려는 것이다. 그래서 다음은 mysql CLI와 다르게 보이고, 아키텍처 문서의 타입 표에 적는다.
  - 소수 초: core는 끝의 0을 지운다(`DATETIME(3)`의 `.500`은 `.5`, `.000`은 없음). MySQL은 열의 자릿수만큼 채운다.
  - `ZEROFILL` 정수(`00042`는 `42`. MySQL 8.0.17부터 쓰지 않기로 한 속성이다), `YEAR`의 `0000`(`0`), `FLOAT`·`DOUBLE`의 지수 표기
  - 통합 테스트는 이 목록 밖의 값이 서버 문자열과 같은지 보고, 목록 안의 값은 위 규칙대로 보이는지 본다.
- `ColumnInfo`의 DB 타입 이름은 `information_schema.COLUMNS.DATA_TYPE`과 같은 소문자 이름에 `unsigned`를 붙인다(예: `int unsigned`, `varchar`).
- 해석하지 못한 값은 `QueryError::Decode`이고 그 뒤 행은 받지 않는다(PostgreSQL과 같다).

### 3.7 취소

- 연결할 때 서버 인사의 연결 번호(connection id)를 기억한다.
- `cancel`은 같은 설정(TLS 모드 포함)으로 새 연결을 맺고 `KILL QUERY {번호}`를 보낸 뒤, OK를 받으면 닫고 돌아온다. 서버는 KILL을 처리한 뒤 OK를 보내므로 "서버가 처리한 뒤에 돌아온다"는 약속(아키텍처 문서 "Driver trait")을 지킨다.
- **시간 제한은 전체 4초다.** 세션의 `CancelGate`는 나가 있는 취소를 최대 5초 기다린 뒤 다음 문장을 보낸다. 취소가 그보다 오래 걸리면 늦게 닿은 KILL이 다음 문장을 멈출 수 있다. 그래서 4초 안에 KILL을 보내고 OK를 받지 못하면 취소 연결을 버리고 `CancelError::Unreachable`로 돌아온다.
- 취소 요청 표시(`reset`, 사용자 취소와 서버 에러 가르기)는 PostgreSQL 드라이버와 같다. 세션의 `CancelGate`는 그대로 쓴다.
- **비밀번호**: 취소 핸들이 연결 설정을 든다. `Password` newtype이라 `Debug`·로그에 나오지 않는다. 연결(에디터, 트리)을 버리면 함께 버린다. app은 지금처럼 설정을 버린다.
- **늦은 취소**: 쉬는 연결에 닿은 `KILL QUERY`가 다음 문장을 멈추지 않는지, 문장 사이에 보낸 취소가 다음 문장에 걸리지 않는지 통합 테스트로 확인한다(위험 4).
- **한계**(아키텍처 문서에 적는다)
  - 연결 수 한도(`max_connections`)에 닿으면 취소 연결을 맺지 못한다(`CancelError::Unreachable`).
  - 프록시(ProxySQL, MaxScale, RDS Proxy 등)를 거치면 연결 번호가 서버의 번호와 달라 취소가 닿지 않을 수 있다.
  - 취소에 연결을 새로 맺는 시간(TCP, TLS, 인증)이 더해져 PostgreSQL보다 서버에 늦게 닿는다. 화면은 누르는 즉시 "취소 중"이 되는 그대로다.
  - 창을 닫을 때 app은 취소를 최대 1초, 앱 종료 훅은 약 200 ms 기다린다. 그 안에 KILL이 닿지 않으면 실행 중이던 쓰기는 서버에서 끝까지 실행되어 커밋될 수 있다. 4단계에서 로컬 컨테이너의 평문·TLS 취소 시간을 재어 함께 적는다.

### 3.8 읽기 전용

- 인증한 뒤 `SET SESSION TRANSACTION READ ONLY`를 보내고, `SELECT @@SESSION.transaction_read_only`가 1인지 본다. 아니거나 확인하지 못하면 `ConnectError::ReadOnlyNotApplied`다. 연결 시간 제한 안에서 한다.
- 쓰기는 서버가 거절한다(1792, SQLSTATE `25006`). 화면은 서버 문구를 그대로 보인다.
- MySQL에는 PostgreSQL의 시작 매개변수처럼 연결과 함께 거는 길이 없어 `SET`으로 건다. 그래서 다음 문장으로 풀 수 있고, core `lifts_read_only`가 보내기 전에 막는다(3.9절).
  - `SET [SESSION] TRANSACTION READ WRITE`, `START TRANSACTION READ WRITE`
  - `transaction_read_only`·`tx_read_only`를 바꾸는 문장
- **약속의 범위**: PostgreSQL과 같이 데이터와 스키마 쓰기(DML, DDL, DB 만들기·지우기)를 DB가 거절하게 하는 것이다. 서버 관리 문장은 약속에 넣지 않는다.
- **시험**: MySQL·MariaDB에서 두 묶음을 실행해 본다.
  - 약속: `INSERT`·`UPDATE`·`DELETE`·`REPLACE`, `CREATE`·`ALTER`·`DROP TABLE`, `TRUNCATE`, `CREATE`·`DROP DATABASE`. 하나라도 통과하면 읽기 전용 약속을 지킬 수 없으므로 멈추고 보고한다(위험 5).
  - 기록: `SET GLOBAL`·`SET PERSIST`, `SELECT … INTO OUTFILE`, `CREATE USER`·`GRANT`, `KILL`(다른 세션), `FLUSH`. 거절되는지 결과만 적는다. 통과하는 것은 한계로 적는다. core가 보내기 전에 막지는 않는다(PostgreSQL도 서버 관리 함수를 막지 않는다).
- **한계**(아키텍처 문서에 적는다): 임시 테이블의 DML은 MySQL이 허용한다. 저장 프로시저·함수 안에서 푸는 것은 막지 못한다. 위 기록 묶음에서 통과한 문장. PostgreSQL과 같이 권한 경계가 아니다. 새 연결의 기본 사용자가 `root`라 권한이 넓다는 것도 적는다.

### 3.9 core: MySQL 방언

`sql_check`, `ident`, `complete`의 `match dialect`에 MySQL 갈래를 더한다. 판별은 MySQL 기본 `sql_mode`(백슬래시 이스케이프 켬, `ANSI_QUOTES` 끔)를 기준으로 한다. PostgreSQL이 `standard_conforming_strings = on`을 기준으로 하는 것과 같다.

**낱말 나누기**
- 문자열: `'…'`, `"…"`, 백슬래시 이스케이프, 겹친 따옴표(`''`). 접두어가 붙은 `_utf8mb4'…'`, `X'…'`, `B'…'`, `N'…'`
- 식별자: `` `…` ``(안의 백틱은 둘로)
- 주석: `#`부터 줄 끝, `-- `(`--` 뒤에 공백이나 제어 문자)부터 줄 끝, `/* … */`(중첩 없음)
- 실행 주석: `/*! … */`, `/*!80000 … */`, MariaDB `/*M! … */`는 안을 코드로 본다. 서버가 실행하므로 그 안의 `DROP`도 판별한다.
- 달러 따옴표와 `E'…'`는 없다.

**문장 나누기**: 최상위 `;`로 나눈다. 저장 프로그램 본문 안에서는 나누지 않는다.
- 본문이 열리는 곳: `CREATE … PROCEDURE|FUNCTION|TRIGGER|EVENT` 문장 안의 `BEGIN`, 그리고 문장을 시작하는 `BEGIN NOT ATOMIC`(MariaDB 익명 블록). 문장을 시작하는 그냥 `BEGIN`은 트랜잭션 시작이다.
- 짝 세기: `BEGIN`과 `CASE`가 열고 `END`가 닫는다(`END CASE` 포함). `END IF`, `END LOOP`, `END WHILE`, `END REPEAT`는 세지 않는다(그 블록을 여는 단어도 세지 않는다).
- 잘못 세면 서버가 문법 오류로 거절할 뿐이다(다중 문장이 꺼져 있다, 3.4절). MySQL 문서의 예문을 단위 테스트에 넣고, 5단계에서 실제로 만들어 본다.

**위험한 SQL**(`find_risks`): 종류는 PostgreSQL과 같다.
- `UpdateWithoutWhere`, `DeleteWithoutWhere`: 같은 깊이에 `WHERE`가 없으면 묻는다. 여러 테이블 문법(`UPDATE t1, t2 SET …`, `DELETE t1 FROM t1 JOIN t2 ON …`)도 같다. `ORDER BY … LIMIT`만 있어도 묻는다.
- `Drop`, `Truncate`: 문장을 시작하는 `DROP`, `TRUNCATE`
- `DropColumn`: `ALTER TABLE … DROP [COLUMN]`. `DROP INDEX`·`KEY`·`PRIMARY KEY`·`FOREIGN KEY`·`CHECK`·`CONSTRAINT`는 아니다. `DROP PARTITION`은 데이터를 지우므로 `Drop`으로 묻는다.
- `DoBlock`은 MySQL에 없다(MySQL `DO`는 식을 계산할 뿐이다).
- 규칙을 적용하는 시작점: 문장의 처음, `WITH` 뒤 본문 문장, 실행하는 `EXPLAIN ANALYZE`와 MariaDB `ANALYZE` 뒤(`ANALYZE TABLE`은 아니다), `PREPARE 이름 FROM '…'`의 문자열 안. `PREPARE … FROM @변수`는 판별하지 못한다(한계).

**읽기 문장**(`is_read_only_sql`): `INTO` 없는 `SELECT`, `TABLE`, `VALUES`, `SHOW`, `DESCRIBE`·`DESC`, 실행하지 않는 `EXPLAIN`, 이들을 본문으로 하는 `WITH`. 그 밖은 쓰기로 본다.

**읽기 전용을 푸는 문장**(`lifts_read_only`): `READ WRITE`가 이어서 나오거나, `SHOW`가 아닌 문장에 `transaction_read_only`·`tx_read_only`가 들어 있다(문자열 안 포함).

**클라이언트 파일 전송**(`client_copy`): MySQL은 `None`이다. LOCAL INFILE은 능력 플래그로 끈다(3.4절).

**따옴표**(`quote_identifier`): `[A-Za-z_][A-Za-z0-9_$]*`이고 예약어가 아니면 그대로, 아니면 백틱으로 감싼다. MySQL은 따옴표 없는 이름을 소문자로 바꾸지 않으므로 대문자도 그대로 둔다.
- 예약어 목록: MySQL 8.4·9.7 `information_schema.KEYWORDS`의 `RESERVED = 1`과 MariaDB 11.8·12.3 예약어의 합집합. MariaDB의 `KEYWORDS`에는 예약 여부 칸이 없어 MariaDB 문서의 예약어 표를 쓰고, 5단계 통합 테스트로 빠진 것이 없는지 본다(3.13절).

**미리 보기 SQL**(`preview_select`): ``SELECT * FROM `db`.`t` LIMIT 200;``. 이름은 위 따옴표 규칙을 따른다.

**자동완성**
- 키워드: MySQL 8.4·9.7과 MariaDB 11.8·12.3 `information_schema.KEYWORDS` 전체의 합집합
- 이름 비교: 따옴표 없는 이름을 소문자로 바꾸지 않고, 트리 이름과 ASCII 대소문자를 가리지 않고 비교한다. MySQL은 열 이름이 대소문자를 가리지 않고, 테이블 이름은 서버 설정(`lower_case_table_names`)에 따라 다르기 때문이다.
- 관계 자리를 여는 키워드는 PostgreSQL과 같은 갈래를 쓴다(`FROM`, `JOIN`, `UPDATE`, `INTO`, `TABLE`). MySQL에만 있는 것(`STRAIGHT_JOIN`, `DESCRIBE` 등)은 2단계에서 고른다.

### 3.10 카탈로그

모두 `information_schema`를 읽는다. MySQL에는 PostgreSQL 시스템 카탈로그처럼 권한과 상관없이 읽을 곳이 없어, 권한이 있는 객체만 보인다(PostgreSQL과 다르다. 아키텍처 문서에 적는다).
- `schemas`: `SCHEMATA`에서 시스템 DB(`mysql`, `information_schema`, `performance_schema`, `sys`)를 뺀 이름순
- `relations`: `TABLES`의 이름과 종류. `BASE TABLE`과 MariaDB `SYSTEM VERSIONED`는 `Table`, `VIEW`와 `SYSTEM VIEW`는 `View`다. MariaDB `SEQUENCE`는 넣지 않는다(PostgreSQL에서도 시퀀스 노드는 없다). MySQL 파티션은 따로 된 테이블이 아니라 그대로다. 이름순
- `columns`: `COLUMNS`의 정의 순서(`ORDINAL_POSITION`). 타입은 `COLUMN_TYPE`(예: `int unsigned`, `varchar(255)`), NULL 여부, 키는 `COLUMN_KEY = 'PRI'`
- `search_path`: `SELECT DATABASE()`가 NULL이 아니면 그 하나, NULL이면 빈 목록
- MariaDB는 테이블 파일을 열어야 하는 열(`TABLE_ROWS` 등)을 고르면 느려지므로 이름과 종류만 읽는다. 1만 테이블 DB에서 관계 목록 시간을 잰다(7절).

### 3.11 연결 설정의 두 모양

SQLite(#28)가 app을 고치지 않고 들어오도록, 이번에 연결 설정을 네트워크 DB와 파일 DB 두 모양으로 넓힌다(4.5절). 파일 DB를 쓰는 드라이버는 이번에 없으므로 app 테스트의 가짜 파일 드라이버로 시험한다.

**core**
```rust
pub struct ConnectionConfig {
    pub target: Target,
    pub access: AccessMode,
}

pub enum Target {
    Network(NetworkTarget),  // host, port, user, password, database, tls (지금의 칸 그대로)
    File(FileTarget),        // path
}
```
- 비밀번호는 `NetworkTarget` 안으로 옮긴다. 파일 DB는 비밀번호를 받지 않는다.
- 드라이버는 자기 모양이 아닌 대상을 받으면 `ConnectError::UnsupportedTarget`으로 실패한다. app은 연결하기 전에 프로필 모양과 드라이버 모양이 맞는지 보므로 보통은 닿지 않는다.
- `Transport::Local`을 더한다. 네트워크를 거치지 않는 연결(파일)이다. 상태 줄은 암호화 표시 없이 `연결됨: 이름`이다. 지금 SQLite를 더하면 `Plain`이라 "암호화 안 됨"으로 보이게 된다.

**config**(연결 목록 파일 형식 4)
- 프로필의 대상도 두 모양이다. 네트워크 항목은 형식 3과 같은 칸(`host`, `port`, `user`, `database`, `password`, `tls`, `tls_ca_file`)이고, 파일 항목은 `path`만 둔다. 둘을 섞은 항목은 읽지 않는다.

  ```toml
  [[connections]]
  id = "1764000000000000001"
  name = "로컬 파일"
  driver = "sqlite"
  path = 'C:\data\app.db'
  access = "read-write"
  tag = "none"
  ```
- 칸을 더하므로 `version`을 4로 올린다(아키텍처 문서 "호환 규칙"). 형식 3 파일은 모든 항목을 네트워크 항목으로 읽고 다음 저장 때 형식 4로 쓴다. 형식 4 파일은 옛 빌드가 읽지 않는다(지금 규칙대로).
- 입력값 검증(`build_profile`)은 모양을 받는다. 파일 모양은 경로가 비었으면 거절한다. 측정 예시 파일(`scripts/fixtures/measure_connections.toml`)도 형식 4로 고친다.
- 연결 라벨은 파일 모양이면 경로다.

**app**: 3.12절. 비밀번호 얻기(키체인, 묻기)는 네트워크 모양에서만 한다.

### 3.12 app: DB 고르기

- **새 연결 대화상자**: 맨 위에 "DB" 선택 칸을 둔다. TLS 칸과 같은 GPUI Kit `Select`다. 목록은 `drivers()` 순서의 `Driver::name()`이고, 처음 값은 첫 드라이버다.
- **드라이버의 모양대로 칸을 그린다.** 네트워크 모양은 지금 칸 그대로다. 파일 모양은 경로 칸과 "찾아보기" 버튼(OS 파일 열기 창)이다. 읽기 전용과 운영 표시는 두 모양에 같다.
- **DB를 바꾸면** 포트·사용자·DB 칸 가운데 앞 드라이버의 기본값 그대로인 칸만 새 드라이버의 기본값으로 바꾼다. 사용자가 고친 값은 그대로 둔다. 모양이 다른 드라이버로 바꾸면 칸이 바뀌고, 앞 모양에서 친 값은 대화상자를 닫을 때까지 남는다.
- **편집 대화상자**: DB 칸은 보이기만 하고 바꿀 수 없다(3.1절).
- **연결 목록 행**: 둘째 줄의 연결 대상 앞에 DB 이름을 붙인다(`MySQL/MariaDB · root@localhost:3306`). 읽기 전용이면 그 앞에 `읽기 전용 · `가 온다. 패널 폭에서 긴 줄은 지금처럼 끝이 잘린다.
- **연결 라벨**: DB 이름이 비면 `/DB`를 붙이지 않는다(`root@localhost:3306`). `dadb-config`의 라벨 함수를 고친다.
- **측정 모드 연결**(`DADB_PROBE_CONNECT`)은 지금처럼 첫 드라이버(PostgreSQL)를 쓴다.
- 이번에 고치는 app 코드는 드라이버 이름을 모른다. 드라이버 크레이트를 직접 의존하지 않는 것도 그대로다.
- **연결 흐름**: 파일 모양이면 비밀번호를 얻지 않고 바로 연결한다. 프로필 모양이 드라이버 모양과 다르면(손으로 고친 파일) 연결 버튼을 끄고 패널에 이유를 보인다("이 빌드에 없는 드라이버"와 같은 자리).
- **테스트**: 이름과 기본값이 다른 가짜 네트워크 드라이버 둘과 가짜 파일 드라이버 하나로 고르기, 기본값 바꾸기, 모양 바꾸기, 편집 고정, 파일 연결(비밀번호 묻지 않음), 목록 표시를 화면 없이 확인한다.

`driver` 칸은 이미 있고 `mysql`은 새 값일 뿐이다. 형식 4를 읽는 빌드 가운데 MySQL 드라이버를 끈 빌드는 그 연결을 "이 빌드에 없는 드라이버: mysql"로 보인다(지금 동작).

### 3.13 테스트

- **단위**(DB 없이): core 방언 규칙, 드라이버의 패킷 처리와 값 변환(순수 함수)
- **통합**(testcontainers, Docker): `mysql`·`mariadb` 이미지

  | 묶음 | 버전 | 내용 |
  |---|---|---|
  | 전체 | MySQL 9.7, MariaDB 12.3(지금 각 `lts` 태그) | 연결, TLS 5모드와 인증서 에러, 인증 두 방식, 실행·스트리밍·값, 취소, 읽기 전용, 카탈로그, 예약어·키워드 |
  | 기본 | MySQL 8.4, MariaDB 11.8(이전 LTS, 아직 많이 쓴다) | 연결, 실행, 취소, 읽기 전용 |

  - **(G1 확인)** 버전 고르기: 최신 LTS는 전체를, 많이 쓰는 이전 LTS는 기본만 시험해 CI 시간을 줄였다.
  - TLS는 PostgreSQL TLS 테스트처럼 `rcgen`으로 만든 인증서를 서버에 넣어 시험한다.
  - 예약어: 목록에 없는 모든 키워드를 따옴표 없이 열 별칭으로 써서(`SELECT 1 AS 단어`) 네 서버가 모두 받는지 본다. 빠진 예약어를 찾는다.
- **CI**: 같은 테스트가 Linux 러너에서 돈다. 늘어난 시간을 기록한다.
- **실제 앱**(8단계): MySQL·MariaDB 컨테이너에 앱으로 연결해 실행, 취소, 트리, 자동완성, 읽기 전용, 운영 표시를 본다.

## 4. 검토한 방식

### 4.1 MySQL 통신 구현

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | `mysql_async`를 그대로 쓴다(텍스트 프로토콜) | 코드가 가장 적다. 많이 쓰인 구현이다 | 다중 문장과 LOCAL INFILE을 끌 수 없다. 다중 문장이 켜져 있으면, 서버의 `sql_mode`가 core 판별의 기준과 다를 때 확인을 거치지 않은 둘째 문장이 실행될 수 있다. LOCAL INFILE은 처리기를 두지 않으면 서버 요청에 응답하지 않은 채 에러를 내 연결이 어긋난다(거절 처리기로 막을 수는 있다). TLS 검증이 OS 저장소 대신 내장 루트(webpki-roots)를 쓰고, "가능하면" 모드가 없고, 프로세스 기본 암호 공급자를 설치한다 | |
| B | `mysql_async`의 준비된 문장(prepare)으로 실행한다 | 서버가 문장 하나만 받는다. 값이 바이너리로 와 타입이 분명하다 | `USE`처럼 준비할 수 없는 문장은 텍스트로 다시 보내야 한다. 문장마다 왕복 두 번과 닫기가 더해진다. 날짜·소수 표시를 서버 문자열에 맞추는 코드가 는다. TLS와 LOCAL INFILE은 A와 같다 | |
| C | 패킷 해석과 인증 암호는 `mysql_common`(mysql_async 아래의, 네트워크 입출력을 하지 않는 크레이트)에 맡기고, 연결과 주고받기는 직접 짠다 | 능력 플래그를 직접 정해 두 기능을 끈다. TLS가 PostgreSQL과 같은 설정과 에러 안내다. 값을 서버가 만든 문자열에서 읽어 바이너리 해석이 없다. 묶음 바이트를 선 위 크기로 센다. 의존성이 적다 | 연결 수립, 인증, 결과 해석, 결과 버리기를 직접 관리하고, MySQL·MariaDB 차이를 시험해야 한다. 단계가 하나 는다 | **채택**(작업지시자) |
| D | `sqlx-mysql` | 많이 쓰인다 | 다중 문장과 LOCAL INFILE을 끌 수 없다(A와 같다). 서버 측 취소가 없다. `sqlx-core`를 함께 가져와 크다. PostgreSQL에서 sqlx를 쓰지 않아 같은 크레이트를 쓰는 이점이 없다 | |

DBeaver가 쓰는 MySQL 공식 JDBC 드라이버도 다중 문장(`allowMultiQueries`)과 LOCAL INFILE(`allowLoadLocalInfile`)을 기본으로 끈다.

### 4.2 취소를 보내는 연결

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | 누를 때마다 새 연결로 `KILL QUERY`. 취소 핸들이 비밀번호를 포함한 연결 설정을 든다 | 서버 연결 수가 늘지 않는다. mysql CLI와 JDBC 드라이버와 같은 방식이다 | 비밀번호가 연결 동안 메모리에 남는다(#24 원칙의 예외). 연결을 맺는 시간만큼 취소가 늦게 닿는다. 연결 수 한도에 닿으면 취소를 못 보낸다 | **채택**(작업지시자) |
| B | 연결할 때 취소용 제어 연결을 하나 더 열어 둔다 | 비밀번호를 버릴 수 있다. 취소가 빠르다 | 창마다 서버 연결이 셋이다. 제어 연결이 `wait_timeout`(기본 8시간, 클라우드는 더 짧다)으로 끊기면 취소를 못 보내고, 다시 열 비밀번호도 없다 | |
| C | 트리 연결로 에디터 연결의 `KILL QUERY`를 보낸다 | 연결이 늘지 않고 비밀번호를 버린다 | 트리 조회 중이면 기다려야 한다. 트리 연결 자신의 조회는 취소할 곳이 없다. 트리 연결이 실패한 연결에서는 취소가 없다 | |

### 4.3 DB 종류 바꾸기

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | 새 연결에서만 고른다. 편집에서는 보이기만 한다 | 포트·TLS·키체인 항목의 뜻이 바뀌는 경우를 다루지 않아도 된다 | 잘못 골랐으면 연결을 새로 만든다 | **채택**(작업지시자) |
| B | 편집에서도 바꾼다 | 고치기 쉽다 | 바꿀 때 기본값을 어떻게 할지, 연결 중인 항목을 바꾸면 어떻게 할지를 정해야 한다 | |

### 4.4 TLS·네트워크 코드

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | 공용 크레이트로 옮겨 두 드라이버가 함께 쓴다 | TLS 모드의 뜻과 인증서 에러 안내가 한 곳에 있다. 다음 네트워크 DB(SQL Server 등)도 쓴다 | PostgreSQL 드라이버를 고친다. 기존 TLS 통합 테스트로 지킨다 | **채택** |
| B | MySQL 드라이버에 복사한다 | PostgreSQL 드라이버를 건드리지 않는다 | 300줄이 넘는 검증기 코드가 두 벌이 되고, 고칠 때 한쪽을 빠뜨리기 쉽다 | |

### 4.5 파일 DB(SQLite)의 연결 설정 모양

로드맵과 [Phase 0 판정](../tech/phase0_verdict.md) 4절은 "#27에서 app을 한 번 고치고, #28(SQLite)은 app을 고치지 않고 붙는지로 검증한다"고 정했다. 그런데 DB마다 기본값만 다르게 하면 화면은 늘 호스트·포트·사용자·TLS 칸을 보이고, 파일 경로로 여는 SQLite를 담지 못한다(계획 점검에서 찾았다).

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | 이번에 연결 설정을 네트워크와 파일 두 모양으로 넓힌다. 드라이버가 모양을 알려 주고, 연결 목록 파일에 경로 칸을 더하고(형식 4), 대화상자가 그 모양대로 칸을 그린다. 가짜 파일 드라이버로 시험한다 | #28은 드라이버와 등록만 해서 판정 문서의 검증이 그대로 성립한다 | 단계가 하나 는다. SQLite 드라이버 없이 파일 쪽을 설계하므로 #28에서 빠진 것이 나오면 그때 app을 고칠 수 있다 | **채택**(작업지시자) |
| B | 이번에는 네트워크 DB만 다룬다. #28이 core·config·app을 함께 고쳐 파일 모양을 더하고, 로드맵과 판정 문서의 문구를 바꾼다 | #27이 커지지 않는다. 파일 쪽을 실제 드라이버와 함께 설계한다 | "app을 고치지 않는다"는 검증이 다음 네트워크 DB(Phase 2 SQL Server)로 밀린다 | |

## 5. 위험 요소

1. **직접 짠 통신의 호환성**: MySQL과 MariaDB는 서버 인사, 능력 플래그, 인증 전환, EOF 처리가 조금씩 다르다. 1단계에서 네 버전에 연결, TLS 다섯 모드, 인증 두 방식, `KILL QUERY`를 먼저 확인한다. 막히면 멈추고 보고한다. A안으로 돌아가면 4.1절의 틈을 어떻게 다룰지 다시 정해야 하므로 승인을 받는다.
2. **`mysql_common`이 맞지 않을 수 있다**: 필요한 패킷과 인증 함수를 공개하지 않거나, 기본 기능을 꺼도 큰 의존성(C 빌드가 필요한 zlib 등)을 끌고 올 수 있다. 1단계에서 확인한다. 맞지 않으면 그 부분만 직접 짜고 보고한다.
3. **비밀번호를 메모리에 둔다**(3.7절): MySQL 연결에 한한 예외다. 아키텍처 문서의 "연결 저장"과 "app과 드라이버 연결" 절에 적는다.
4. **`KILL QUERY`의 동작**: 취소 시간 제한(4초)은 `CancelGate`의 대기(5초)보다 짧게 두었다(3.7절). 쉬는 연결에 닿은 KILL이 다음 문장을 멈추면 `CancelGate`만으로는 부족하다. 4단계 통합 테스트로 확인하고, 멈추면 멈추고 보고한다. 프록시와 연결 수 한도는 한계로 적는다(3.7절).
5. **읽기 전용을 `SET`으로 건다**(3.8절): DDL이 거절되지 않으면 약속을 지킬 수 없다. 4단계에서 두 서버로 확인하고, 통과하는 쓰기가 있으면 멈추고 보고한다.
6. **`sql_mode` 차이**: core는 기본 `sql_mode`를 기준으로 판별한다. 다중 문장이 꺼져 있어 잘못 나눠도 문법 오류일 뿐이다. 다만 `NO_BACKSLASH_ESCAPES`에서 `\`로 끝나는 문자열은 `WHERE` 판별을 속일 수 있다. 한계로 적는다(PostgreSQL의 `standard_conforming_strings`와 같다).
7. **저장 프로그램 본문 나누기**: `BEGIN … END` 짝을 잘못 세면 프로시저 만들기가 문법 오류가 된다. 단위 테스트와 5단계 실제 생성으로 확인한다.
8. **`information_schema`**: 권한 있는 객체만 보이고, MariaDB는 고른 열에 따라 느리다. 이름과 종류만 읽고 1만 테이블에서 시간을 잰다.
9. **값 표시**: `TIMESTAMP`는 세션 `time_zone` 기준이고, `TIME`은 하루를 넘을 수 있고, 0 날짜가 있고, `FLOAT` 표시가 서버와 다를 수 있다. 서버 문자열과 같은지 통합 테스트로 본다.
10. **실행 파일 크기**: `mysql_common`이 새로 가져오는 크레이트(sha1 등)와 크기 변화를 1단계에서 잰다. regex, serde_json, num-bigint 등은 이미 실행 파일에 들어 있다.
11. **CI 시간**: 컨테이너가 넷 늘어난다. 시간을 기록하고 이전 LTS는 기본 묶음만 돌린다(3.13절).
12. **trait과 타입 변경**: `Driver`(이름, 모양), `ConnectionConfig`(대상 두 모양), `Transport::Local`, `ServerError`(에러 번호)를 구현하거나 만드는 곳(PostgreSQL 드라이버, app의 세션·측정 연결·가짜 드라이버, config, 테스트)을 모두 고친다.
13. **대화상자 변경**: 선택 칸이 늘고, 모양에 따라 칸이 바뀌고, 기본값이 바뀐다. 입력란 포커스와 한글 입력을 [IME 체크리스트](../manual/ime_checklist.md)로 다시 본다.
14. **파일 모양을 실제 드라이버 없이 설계한다**(4.5절): #28에서 빠진 것(예: 새 파일 만들기, 파일 DB 비밀번호)이 나오면 그때 고친다. 이번에는 경로 하나만 두어 넓힐 여지를 남긴다.
15. **연결 목록 파일 형식 4**: 형식을 올리면 옛 빌드가 그 파일을 읽지 못한다(지금 규칙). 형식 3에서 읽기, 섞인 항목 거절, 측정 예시 파일을 테스트로 지킨다.

## 6. 단계 개요

1. **공용 네트워크 크레이트와 MySQL 연결**(통신 확인): `dadb-driver-net`으로 TCP·TLS 코드를 옮기고 PostgreSQL 드라이버가 쓰게 한다(기존 테스트 통과). `dadb-driver-mysql`의 연결 계층(서버 인사, 능력 플래그, TLS 다섯 모드, 인증 두 방식, `COM_QUERY` 한 번, 다른 연결의 `KILL QUERY`)을 네 버전 컨테이너로 확인한다. `Driver` 구현은 3단계다. 새로 들어오는 의존성과 실행 파일 크기를 잰다.
2. **core MySQL 방언**: `SqlDialect::MySql`, 낱말 나누기, 문장 나누기(저장 프로그램 본문), 위험 판별, 읽기 문장, 읽기 전용을 푸는 문장, 따옴표, 예약어·키워드 목록, 자동완성 이름 비교, `ServerError`의 에러 번호. DB 없이 단위 테스트한다.
3. **실행과 값**: `Driver`·`Connection` 구현(메타데이터 조회는 5단계), 결과 스트림과 묶음 한도, 열 없는 문장, 결과 버리기, 여러 결과 집합, 값 대응, 에러 대응. 10만 행을 받는 시간을 잰다.
4. **취소와 읽기 전용**: `KILL QUERY` 취소 핸들, 취소 표시, 늦은 취소, 취소 왕복 시간. 읽기 전용 걸기와 확인, 쓰기 거절 확인(3.8절).
5. **카탈로그**: `schemas`·`relations`·`columns`·`search_path`, 저장 프로그램 생성, 예약어·키워드를 서버로 확인, 1만 테이블 조회 시간.
6. **연결 설정의 두 모양(core·config)**: `Driver`의 이름과 모양, `ConnectionConfig`의 대상 두 모양, `Transport::Local`, `ConnectError::UnsupportedTarget`, 연결 목록 파일 형식 4, 라벨. PostgreSQL·MySQL 드라이버와 app이 새 모양으로 컴파일되고 지금처럼 동작하게 맞춘다(화면은 7단계).
7. **DB 고르기(app)**: 대화상자의 DB 칸, 모양대로 칸 그리기, 파일 고르기, 편집 고정, 파일 연결 흐름, 모양 불일치 표시, 연결 행 표시, 상태 줄, 레지스트리 등록, 가짜 드라이버 셋으로 테스트.
8. **확인, 측정, 문서**: 실제 앱 확인(3.13절), 7절 측정, IME 체크리스트, 아키텍처·기술 스택 문서.

## 7. 성능 영향

| 지표 | 예상 영향 | 측정 |
|---|---|---|
| 콜드 스타트 | 시작할 때 드라이버 목록에 단위 구조체 하나가 는다. 연결 전에는 MySQL 코드를 부르지 않는다 | `measure_startup.ps1`, 가장 최근 측정값과 비교 |
| 대기 메모리 | 연결 전과 PostgreSQL 연결 상태는 그대로다 | `measure_memory.ps1 -Connect`(PostgreSQL), 기준 150 MB 미만. MySQL 연결 상태는 앱에서 연결한 뒤 같은 방법(작업 집합)으로 한 번 기록한다 |
| 10만 행 스크롤 | 결과 표는 그대로다 | `measure_scroll.ps1`(PostgreSQL), 1280×800과 2560×1440. 기준은 CLAUDE.md 3절 |
| 쿼리 취소 | 화면 쪽 길은 그대로다. MySQL은 서버에 닿기까지 연결을 맺는 시간이 더해진다 | `check_cancel.ps1`(PostgreSQL). MySQL은 통합 테스트에서 `KILL QUERY` 왕복 시간(로컬 컨테이너, 평문과 TLS)을 기록한다 |
| 기록만 | – | 실행 파일 크기, MySQL 10만 행을 받는 시간, 1만 테이블 관계 목록 시간, CI 시간 |
