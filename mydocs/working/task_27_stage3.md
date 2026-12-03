# Task #27 3단계 보고서: MySQL 드라이버 - 실행과 값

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

`MySqlDriver`가 `Driver`를, `MySqlConnection`이 `Connection`을 구현한다. 레지스트리 등록은 7단계다.

- **연결**(`lib.rs`): `establish` → `SET SESSION net_write_timeout = 600`(수행계획서 3.4절) → 연결. 전체 `CONNECT_TIMEOUT`(10초). 설정 문장이 서버 에러면 `Rejected`. `id()` = `mysql`, `dialect()` = `SqlDialect::MySql`.
- **실행**(`connection.rs`): `COM_QUERY` 하나. OK면 `Command { rows_affected }`, 열 수 패킷이면 열 정의를 읽고 `Rows`. 프로시저(`CALL`)는 열 있는 첫 결과를 돌려주고, 그 결과가 끝날 때 뒤의 결과를 받아서 버린다. 열 있는 결과가 없는 프로시저는 마지막 OK의 행 수다.
- **결과 스트림**: `next_chunk`가 당길 때만 행 패킷을 읽는다. 행 한도(0이면 1)와 값 바이트 한도(선 위 값 길이, NULL 0)를 지키고 묶음은 적어도 1행이다. 다 받지 않고 버리면(`Drop`) 연결에 "남은 행"을 표시하고 다음 명령 전에 받아서 버린다. 버리는 결과의 서버 에러는 그 결과를 끝낼 뿐이라 다음 명령에 넘기지 않는다.
- **값**(`decode.rs`, 순수): 수행계획서 3.6절 표. 정수(부호 없는 큰 값은 `Decimal`), 소수, 실수, 문자열(문자셋 63이면 바이트), `BIT`, `JSON`, 날짜·시각(0이 든 날짜와 하루를 넘는 `TIME`은 서버 문자열로 `Other`), `GEOMETRY`·`VECTOR`는 `(geometry)`·`(vector)`. 열의 DB 타입 이름은 `int unsigned`, `varchar` 같은 소문자 이름이다. 행 해석은 `columns.rs`(길이 정수, NULL 표시, 칸 수 확인).
- **에러**: 서버 에러 → `Server`(에러 번호 포함), 사용자가 취소한 뒤의 1317 → `Cancelled`, 소켓 에러·세션을 끝내는 에러 → `ConnectionLost`, 값 해석 실패 → `Decode { column, source }`(그 뒤 행은 다음 명령 전에 버린다).
- **메타데이터 조회**(`catalog.rs`): `schemas`·`relations`·`columns`·`search_path`. 이름은 `CONVERT(X'…' USING utf8mb4) COLLATE utf8mb4_bin`으로 넣는다(`sql_mode`와 상관없고 대소문자만 다른 이름을 가른다). 서버로 확인하는 시험은 5단계다.
- **취소 핸들**(`cancel.rs`): `reset`/`cancel`, 같은 설정으로 새 연결을 맺어 `KILL QUERY {번호}`, 전체 4초(`CANCEL_TIMEOUT`). KILL이 서버 에러(대상 연결이 이미 없음 등)면 멈출 것이 없으므로 성공으로 본다. `Debug`에 비밀번호가 나오지 않는다.

## 2. 계획과 달라진 점

- **취소 핸들을 이 단계에서 만들었다.** `Connection::cancel_handle`은 trait이 요구해, 빈 구현을 두면 틀린 동작이 커밋된다. 취소 핸들과 "실행 중인 문장을 멈춘다" 시험(네 버전)을 여기 두고, 4단계는 늦은 취소, 왕복 시간, 서버 시간 제한, 읽기 전용을 한다.
- **취소 시험에 쓰는 문장을 서버로 확인해 골랐다.** 컨테이너에서 KILL을 보내 본 결과:

  | 문장 | MySQL 9.7 | MariaDB 12.3 |
  |---|---|---|
  | `SELECT SLEEP(30)` | `1`(에러 없음) | 1317 |
  | `SELECT BENCHMARK(1e11, SHA2(…))` | `0`(에러 없음) | `0`(에러 없음) |
  | 10억 행 교차 조인 `COUNT(*)` | 곧바로 답(스캔하지 않음) | 1317 |
  | `SELECT * FROM … WHERE SLEEP(5) = 0` | 1317 | 1317 |

  그래서 시험은 행마다 SLEEP을 부르는 조건을 쓴다. **MySQL에서 `SELECT SLEEP(n)`을 취소하면 에러 없이 `1`이 온다.** 화면은 결과가 먼저 끝난 것으로 보고 `Done`을 보인다(지금 규칙). 아키텍처 문서의 한계에 적는다(8단계).
- **지수 표기**: `DOUBLE 1e20`은 `1e+20`, `1.5e-7`은 `1.5e-07`로 보인다(서버는 `1e20`, `0.00000015`). core 실수 표시 규칙이다. 시험의 "다르게 보이는 값" 목록에 넣었다(수행계획서 3.6절의 지수 표기 항목).
- **`ColumnDef.decimals`를 뺐다.** 값 해석에 쓰지 않는다(소수 자리는 서버 문자열에 있다).
- `Established.auth`는 시험만 읽어, 테스트가 아닌 빌드에서 `dead_code`를 `expect`로 두었다(이유를 붙였다). 2단계의 크레이트 전체 `expect`는 지웠다.
- `catalog.rs`의 순수 함수 시험(16진 리터럴, 종류 대응)은 구현과 함께 썼다. 서버 확인은 5단계다.
- 통합 테스트 도우미(`tests/common/mod.rs`)의 `unwrap`은 `expect`로 썼다(코딩 지침 5절, `#[test]` 밖의 함수).

## 3. 테스트와 확인 결과

구현 전: `cargo test -p dadb-driver-mysql --tests --no-run`이 `MySqlDriver`가 없어 컴파일 실패, 단위 테스트는 `column_kind`·`decode_text`·`type_name`·`lenenc_int`·`split_row`·`MySqlCancelHandle`이 없어 컴파일 실패를 확인했다.

처음 실행에서 고친 것
- 취소 시험 4개 실패: `execute`가 열 정의를 받자마자 돌아와 멈춤 에러는 `next_chunk`에서 온다. 시험이 결과를 끝까지 받게 고쳤다. 그 뒤에도 `BENCHMARK`가 에러 없이 끝나 위 표대로 문장을 바꿨다.
- 타입 시험(MariaDB): MariaDB는 `GEOMETRY`를 `CAST(… AS CHAR)`하지 못한다(4079). 서버 문자열과 견주지 않는 값은 CAST하지 않게 고쳤다.

```
cargo test -p dadb-driver-mysql --no-fail-fast
unittests src\lib.rs   test result: ok. 39 passed
tests\cancel.rs        test result: ok. 4 passed      (네 버전, 1317 → Cancelled, 5초 안, 연결 계속 사용)
tests\query.rs         test result: ok. 4 passed      (네 버전)
tests\streaming.rs     test result: ok. 2 passed; 1 ignored
tests\types.rs         test result: ok. 3 passed      (MySQL 9.7, MariaDB 12.3, utf8mb4)
```

`tests/query.rs`(네 버전): 열 이름과 종류, 열 없는 문장의 행 수(CREATE 0, INSERT 3, UPDATE 2), 문법 오류 1064·42000 뒤 연결 계속 사용, 5만 행에서 10행만 받고 버린 뒤 다음 문장, 결과 집합 둘을 내는 `CALL`(첫 결과만, 뒤 문장 정상), 열 있는 결과가 없는 `CALL` → `Command`, `@@SESSION.net_write_timeout` = 600, 관리 연결의 `KILL {id}` 뒤 → `ConnectionLost`.

`tests/types.rs`: 31가지 타입·값. 서버 문자열과 같은 값, 정한 대로 다르게 보이는 값(`DATETIME(6)`의 `.5`, `YEAR 0`, 지수 표기 둘), 값 자체를 보는 것(`VARBINARY`, `BIT`, `GEOMETRY`, NULL).

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings   # 경고 없음
cargo test --workspace --no-fail-fast                    # exit=0
dadb-core 145, dadb-app 398(4 ignored), dadb-driver-mysql 39+4+4+2+3, dadb-driver-net 4, PostgreSQL 전부 ok
```

**10만 행 받는 시간**(release, 정수 한 열, 로컬 컨테이너, 5회 중앙값)

```
cargo test -p dadb-driver-mysql --release --test streaming -- --ignored hundred_thousand_rows_receive_time --nocapture
MySql("9.7"): 10만 행 받기 중앙값 10.8007ms (5회 [10.5178ms, 10.6944ms, 10.8007ms, 11.2531ms, 12.2901ms])
MariaDb("12.3"): 10만 행 받기 중앙값 14.6116ms (5회 [14.5345ms, 14.5623ms, 14.6116ms, 15.1642ms, 21.7455ms])
```

정수 한 열이라 PostgreSQL 측정(여러 타입 열, 약 434 ms)과 견줄 수 없다. 기록만 한다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계: 읽기 전용은 `connect`의 설정 문장 뒤에 건다. 늦은 취소 시험은 위 표의 문장(행마다 SLEEP)을 쓴다. MySQL `SELECT SLEEP(n)` 취소 동작을 한계로 적는다.
- 5단계: `catalog.rs`를 서버로 확인한다(시스템 DB, 종류, 키, 한글·따옴표·백슬래시 이름, 대소문자만 다른 이름).
- 6단계: `connect`가 `config.host` 등을 읽는 곳(`handshake.rs`, `cancel.rs`)을 대상 두 모양에 맞춘다.
