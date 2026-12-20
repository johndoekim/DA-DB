# Task #76 1단계 보고서: core 방언

| 항목 | 값 |
|---|---|
| 이슈 | #76 |
| 브랜치 | `task/76-sqlserver-driver` |
| 마일스톤 | P2 |
| 수행계획서 | [task_76.md](../plans/task_76.md) |
| 구현계획서 | [task_76_impl.md](../plans/task_76_impl.md) |
| 작성일 | 2026-12-19 |
| 승인 | 2026-12-19 작업지시자의 이어서 진행 지시("Phase2 남은 이슈들을 머지까지 계속 해 가면서 쭉 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **`SqlDialect::SqlServer`와 T-SQL 낱말 나누기**(새 파일 `sql_check/lexer/sqlserver.rs`): `[a]]b]`, `"…"`, `N'…'`, 겹친 블록 주석, `@변수`, `#임시`. 줄 전체가 `GO [숫자]`면 `TokenKind::Separator`다. 문자열과 주석 안의 `GO`는 아니다.
- **문장 나누기와 판별**(새 파일 `sql_check/tsql.rs`)
  - `;`, `GO`, "빈 줄 + 문장을 시작하는 예약어"에서 나눈다. `IF…ELSE`·`BEGIN…END`·`TRY…CATCH`는 한 덩어리, `CREATE PROCEDURE` 등은 배치 끝까지다.
  - 변수와 커서는 선언부터 마지막으로 쓰는 문장까지 묶고, `RETURN`이 있으면 배치 끝까지, `GOTO`가 있으면 배치 전체를 묶는다.
  - `MERGE`는 끝의 `;`까지 보낸다(없으면 서버가 10713으로 거절한다).
  - `;` 없이 이어 쓴 문장도 하나씩 본다. `DELETE`가 다음 문장의 `WHERE`를 빌려 오지 않는다.
  - `EXEC ('…')`와 `sp_executesql N'…'`은 문자열 안도 본다. 위치는 원래 글로 되돌린다.
  - 읽기 전용에서 막을 것: `ROLLBACK`, 안을 모르는 `EXEC`, 다른 서버에 글을 그대로 보내는 것(2절).
- **`GO 숫자`**: 고른 영역에서 실행하면 그만큼 되풀이한다(상한 10,000번). 위험 확인 창은 같은 문장을 한 번만 보인다(`app`의 `statements_to_check`).
- **MySQL `DELIMITER`**: 줄 처음의 `DELIMITER 글자`를 알아듣고 그 줄은 서버에 보내지 않는다. mysqldump가 쓴 루틴이 실행된다(27-7).
- **이름과 리터럴**: `[이름]`, `N'…'`, 불린 `1`/`0`, `0x…`, 시각은 `T`로 잇는 ISO 8601. 테이블 미리 보기는 `SELECT TOP (200) * FROM …`.
- **비밀값 가리기**: `PASSWORD =`, `SECRET =`, 해시(`0x… HASHED`), `sp_addlogin`·`sp_addlinkedsrvlogin` 등의 인자, `EncryptByPassPhrase`, `OPENROWSET`의 연결 글.
- **자동완성**: 키워드와 타입. 내장 함수 목록은 #77이다(지금은 빈 목록이라 함수 후보가 나오지 않는다).
- `StatementIndex`는 구분 줄도 경계로 본다. 무작위 편집 테스트를 PostgreSQL·SQL Server·MySQL 세 방언으로 돈다.

## 2. 계획과 달라진 점

- **읽기 전용에서 빠져나가는 길이 하나 더 있었다.** 수행계획서 1절은 `ROLLBACK`뿐이라고 적었다. 이 서버 안에서는 맞지만, 연결된 서버에 글을 그대로 보내는 `OPENQUERY`는 그 서버가 이 트랜잭션 밖에서 실행한다. 자기 자신을 가리키는 연결된 서버로 확인했다(2022).

  | 보낸 글(읽기 전용 머리글 뒤) | 결과 |
  |---|---|
  | `OPENQUERY(LOOP, 'INSERT …; COMMIT; SELECT 1')` | **행이 남는다** |
  | `OPENQUERY(LOOP, 'INSERT …; SELECT 1')` | 남지 않는다(제공자가 되돌린다) |
  | `INSERT`·`DELETE LOOP.db.dbo.t`, `INSERT OPENQUERY(…)` | 3930으로 거절 |
  | `EXEC LOOP.master.sys.sp_executesql N'…'` | 3930으로 거절 |
  | `SELECT … FROM LOOP.db.dbo.t` | 된다 |

  그래서 `OPENQUERY`·`OPENROWSET`의 글이 조회로 읽히지 않으면 읽기 전용 연결에서 막는다. `EXEC`의 네 부분 이름(`서버.DB.스키마.이름`)도 막는다. 지금 설정에서는 서버가 거절하지만, 연결된 서버의 "원격 프로시저 트랜잭션 승격"을 끄면 트랜잭션 밖에서 실행되기 때문이다.
- `{call p}`(ODBC 이스케이프)는 서버가 모르는 문법이다(102). 따로 막지 않는다.
- 앞말이 쉼표면 문장의 시작으로 보지 않는 규칙은 하는 일이 없어 넣지 않았다(변이 확인).
- `clippy.toml`은 고칠 것이 없었다.

## 3. 테스트와 확인 결과

```text
$ cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
(묶음별 "test result" 합계)
59 suites, 2299 passed, 0 failed, 24 ignored (Docker: PostgreSQL 18, MySQL 9.7·8.4, MariaDB 12.3·11.8, sshd)
$ cargo test --release -p dadb-core --lib one_megabyte -- --ignored --nocapture
1048580 바이트 판별에 14.0097ms
나뉜 문장: 문장 28340개, 나누기 18.8871ms, 판별까지 65.9194ms
이어 쓴 문장: 문장 1개, 나누기 15.4429ms, 판별까지 59.3438ms
묶인 문장: 문장 1개, 나누기 12.7162ms, 판별까지 53.7957ms
MERGE: 문장 20561개, 나누기 18.6682ms, 판별까지 69.5394ms
```

처음 쓴 나누기는 문장마다 예약어 목록을 뒤에서부터 훑어 문장 수의 제곱으로 느려졌다. 이분 탐색으로 바꾼 뒤의 값이다.

**새 테스트**: `sqlserver_tests.rs` 22개(나누기·되풀이 13, 위험 3, 읽기·읽기 전용 2, 커밋, 다른 방언 규칙, 배포 스크립트, 시간 측정), MySQL `DELIMITER` 2개, 비밀값·이름·리터럴·키워드 정렬·`GO` 자동완성 경계, `app`의 `repeated_batches_are_checked_once`.

**변이 확인**(바꾼 코드를 하나씩 되돌려 테스트가 잡는지 봄)

| 바꾼 곳 | 결과 |
|---|---|
| `RETURN`·`GOTO` 묶기, 묶음의 묶음 | `return_guards_the_rest_of_the_batch`, `cursor_scripts_stay_together` |
| `MERGE`의 `;` | `merge_keeps_its_semicolon` |
| `OFFSET … ROWS FETCH`, `GRANT`가 삼키는 예약어 | `clauses_after_a_blank_line_stay` |
| `ALTER … DROP` 뒤의 새 문장 | `risks_are_found_between_unseparated_statements` |
| `EXEC`의 매개변수 이름, `EXEC @r = p` | `variables_join_statements` |
| `; ELSE`, `IF`의 본문, `END TRY` 뒤의 빈 줄 | `control_flow_stays_together` |
| 네 부분 이름, `OPENQUERY`, `EXEC (…) AT` | `statements_that_leave_read_only` |
| `EXEC` 문자열의 겹친 따옴표와 위치 | `risks_inside_executed_text_are_found` |
| `DELIMITER`를 줄 처음에서만 | `delimiter_is_a_command_only_at_a_statement_line_start` |
| 쉼표 뒤의 예약어 | 살아남음 → 규칙을 지웠다 |
| `INNER MERGE JOIN`, `;` 앞에서 끊기, `DELIMITER ;`로 돌아오기 | 살아남음 → 테스트를 더해 잡음 |

## 4. 피드백과 반영

없음(이어서 진행).

## 5. 다음 단계에 미치는 영향

- 5단계: 드라이버도 `lifts_read_only`를 보므로 `OPENQUERY` 규칙이 함께 적용된다. 통합 테스트에 넣는다.
- 4단계: 나눈 문장을 실제 서버가 받아들이는지는 드라이버가 생긴 뒤 통합 테스트로 본다.
- #77: 자동완성은 커서의 문장을 `;`와 `GO`로만 나눈다. `;` 없이 빈 줄로 나눈 스크립트에서는 앞뒤 문장의 테이블도 후보에 든다.
