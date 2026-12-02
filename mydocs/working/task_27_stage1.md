# Task #27 1단계 보고서: core MySQL 방언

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

core에 MySQL·MariaDB 방언(`SqlDialect::MySql`)을 더했다. DB 없이 단위 테스트한다.

**낱말 나누기**(`sql_check/lexer/mysql.rs`, 새 파일)
- 문자열 `'…'`·`"…"`(백슬래시 이스케이프, 겹친 따옴표), `X'…'`·`B'…'`·`N'…'`, 백틱 식별자(`TokenKind::QuotedIdent`), `#`·`-- ` 줄 주석, 중첩하지 않는 `/* */`.
- 실행 주석(`/*!`, `/*!50001`, `/*M!100101`)의 여닫는 표시는 새 토큰 종류 `TokenKind::ExecutableComment`다. 문장 범위에는 들어가서 서버에 보내는 글에 그대로 남고, 판별(`find_risks` 등)은 표시를 빼고 안의 코드를 본다(2절).

**문장 나누기**(`sql_check/mod.rs`): `statement_ranges`가 방언을 받는다. MySQL은 `CREATE`·`ALTER`로 시작해 `PROCEDURE`·`FUNCTION`·`TRIGGER`·`EVENT`가 나온 문장의 `BEGIN`, 그리고 문장을 시작하는 `BEGIN NOT ATOMIC`에서 본문을 열고, 본문 안에서는 `BEGIN`·`CASE`가 열고 `END`가 닫는다(`END IF|LOOP|WHILE|REPEAT`는 세지 않는다). 문장의 첫 단어는 실행 주석 표시를 건너뛰고 본다(mysqldump의 `/*!50003 CREATE*/ /*!50003 PROCEDURE …*/`).

**판별**
- `find_risks`: 여러 테이블 `UPDATE`·`DELETE`, `LOW_PRIORITY`·`QUICK`·`IGNORE` 수식어 뒤의 대상 이름, `DROP TEMPORARY TABLE`·`DROP EVENT`의 대상 이름, `ALTER TABLE … DROP` 가운데 열이 아닌 것(`INDEX`, `KEY`, `PRIMARY KEY`, `FOREIGN KEY`, `CHECK`, `SYSTEM VERSIONING` 등), `DROP PARTITION`은 `Drop`, `PREPARE 이름 FROM '…'`은 문자열 안을 다시 판별, MariaDB `ANALYZE [FORMAT=…] 문장`과 `EXPLAIN ANALYZE`는 실행 문장으로 본다. `DO`는 MySQL에서 블록이 아니다. `DROP PREPARE`는 묻지 않는다.
- `is_read_only_sql`: `DESCRIBE`·`DESC`, `EXPLAIN FORMAT=…`을 더했다.
- `lifts_read_only`: `READ WRITE`가 이어 나오거나, `SET`이 있는 문장에 `transaction_read_only`·`tx_read_only`가 나오거나, 문자열(`PREPARE … FROM`) 안이 그런 문장이면 참이다(2절).
- `client_copy`: MySQL은 늘 `None`이다.

**식별자**(`ident.rs`): `quote_identifier(MySql)`는 `[A-Za-z_][A-Za-z0-9_$]*`이고 예약어가 아니면 그대로(대문자 포함), 아니면 백틱. `preview_select`도 같은 꼴이다.

**예약어·키워드**: 네 서버(`mysql:9.7`, `mysql:8.4`, `mariadb:12.3`, `mariadb:11.8`)의 `information_schema.KEYWORDS` 합집합 867개를 모으고, 단어마다 따옴표 없이 `SELECT 1 AS 단어`와 `CREATE TEMPORARY TABLE t (단어 INT)`를 실행해 한 서버에서라도 문법 오류인 단어 285개를 예약어로 했다(`ident/keywords.rs`의 `MYSQL_RESERVED`). MySQL 두 서버에서는 이 방법의 결과가 서버의 `RESERVED = 1`과 같았고 `absent` 하나만 더 걸려, 방법을 믿을 수 있다고 봤다. 자동완성 키워드는 867개 전부다(`complete/keywords.rs`의 `MYSQL_COMPLETION_KEYWORDS`).

| 서버 | 키워드 | 예약어(확인으로 찾음) |
|---|---|---|
| MySQL 9.7 | 760 | 265 |
| MySQL 8.4 | 734 | 263 |
| MariaDB 12.3 | 696 | 248 |
| MariaDB 11.8 | 700 | 247 |

**자동완성**(`complete.rs`, `complete/site.rs`): MySQL 키워드 목록, 백틱 식별자 안과 `#` 주석 안에서는 후보 없음, 따옴표 없는 이름을 접지 않음, `STRAIGHT_JOIN` 뒤와 문장을 시작하는 `DESCRIBE`·`DESC` 뒤를 관계 자리로 봄. 새 공개 함수 `same_name(name, stored, dialect)`: PostgreSQL은 같은 글자, MySQL은 ASCII 대소문자 무시.

**에러**(`error.rs`): `ServerError.native_code: Option<i32>`. 번호가 있으면 `… (SQLSTATE 42000, 에러 1064)`로 보인다. PostgreSQL 드라이버와 app의 `ServerError`를 만드는 곳은 `None`을 넣었다.

**app**(`completion_items.rs`): 트리에서 이름을 찾는 곳(관계, 스키마, 문장의 별칭과 관계 이름)이 `same_name`을 쓴다. app에 드라이버 이름 분기는 생기지 않았다.

## 2. 계획과 달라진 점

- **실행 주석 표시를 토큰으로 했다.** 계획은 "여는 표시와 `*/`만 주석으로 둔다"였다. 그렇게 하면 문장 범위(토큰의 처음부터 끝까지)가 표시를 빼고 잘려, `/*!40101 SET NAMES utf8mb4 */`를 실행하면 서버에 `SET NAMES utf8mb4`만 간다. 버전 조건이 사라져 조건부 코드가 늘 실행되고, `SELECT 1 /*! , 2 */`는 닫히지 않은 주석을 보내게 된다. 그래서 표시를 `TokenKind::ExecutableComment`로 두어 문장 범위에 넣고, 판별 함수만 표시를 뺀 토큰(`code_tokens`)을 본다. `Risk.statement`는 표시를 뺀 범위인데, app은 이 값을 확인 창의 미리 보기 글자로만 쓴다.
- **`lifts_read_only`(MySQL)는 변수 이름만으로 참이 되지 않는다.** PostgreSQL 규칙은 `SHOW`가 아닌 문장에 `transaction_read_only`가 나오면 참이다. MySQL에서 같은 규칙을 쓰면 읽기 전용인지 확인하는 흔한 문장 `SELECT @@transaction_read_only`가 막힌다. MySQL은 시스템 변수를 `SET`으로만 바꾸므로 `SET`이 함께 있을 때만 참으로 했다. 문자열 안(`PREPARE s FROM 'SET …'`)은 다시 판별한다.
- **`EXPLAIN ANALYZE SELECT 1`은 읽기 문장이다.** 구현계획서의 테스트 예는 "아님"이었으나 PostgreSQL 규칙(실행하는 `EXPLAIN`은 뒤 문장을 본다)과 맞췄다. 쓰기 예는 `EXPLAIN ANALYZE DELETE …`로 바꿨다.
- **`same_name`의 뜻**: 계획은 "PostgreSQL은 소문자로 접어 비교"였다. 자동완성 맥락이 이미 이름을 서버처럼 바꿔 주므로(`identifier_name`), `same_name`은 바꾼 이름을 트리 이름과 비교만 한다(PostgreSQL은 같은 글자).
- **`-- ` 주석**: `--` 바로 뒤가 입력 끝이면 주석이 아니다(MySQL 규칙은 "공백이나 제어 문자가 뒤에 올 때"). 자동완성에서 `SELECT 1--`를 치는 중에 주석으로 보지 않는다.
- 미리 보기 예 ``SELECT * FROM `shop`.`order` …``는 따옴표 규칙대로 ``SELECT * FROM shop.`order` …``다(`shop`은 예약어가 아니다).
- 키워드를 모은 컨테이너는 끝난 뒤 지웠다. 만든 방법은 두 목록 파일의 첫 주석에 적었다.

## 3. 테스트와 확인 결과

`cargo test -p dadb-core`(구현 전): `SqlDialect::MySql`, `native_code`, `same_name`, `MYSQL_RESERVED`가 없어 컴파일 실패 11건을 확인했다.

`cargo test -p dadb-app mysql_names_match`(구현 전):

```
test completion_items::tests::mysql_names_match_ignoring_case ... FAILED
  left: []
 right: ["Total"]
```

구현 뒤 처음 돌렸을 때 실패 3건을 고쳤다: 테스트 글자의 `\\`가 bash heredoc에서 `\`로 바뀐 것(테스트를 고침), 미리 보기 기대값(테스트를 고침), 실행 주석 범위(2절, 구현을 고침).

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings   # 경고 없음
cargo test --workspace                                   # exit=0
test result: ok. 145 passed; 0 failed; 2 ignored   (dadb-core)
test result: ok. 398 passed; 0 failed; 4 ignored   (dadb-app)
그 밖의 결과(dadb-config, PostgreSQL 통합 테스트 등) 모두 ok, 실패 0
```

새 테스트: `sql_check/mysql_tests.rs` 24개, `lexer/mysql.rs` 3개, `ident.rs` 3개, `complete/tests.rs` 5개, `error.rs` 1개, app `mysql_names_match_ignoring_case` 1개.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계 드라이버는 `ServerError.native_code`에 MySQL 에러 번호를 넣는다.
- 3단계 `Driver::dialect()`는 `SqlDialect::MySql`을 돌려준다.
- 5단계 `tests/keywords.rs`는 `MYSQL_RESERVED`·`MYSQL_COMPLETION_KEYWORDS`가 서버와 맞는지 다시 확인한다. 두 목록은 `pub(crate)`라 드라이버 테스트에서는 `quote_identifier`와 `completion_keywords`로 본다.
- 저장 프로그램 나누기를 5단계에서 실제 서버로 확인한다(`stored_program_is_created_through_split`).
