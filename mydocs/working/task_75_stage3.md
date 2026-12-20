# Task #75 3단계 보고서: 문장 판별과 확인 창

| 항목 | 값 |
|---|---|
| 이슈 | #75 |
| 브랜치 | `task/75-exec-driver-polish` |
| 마일스톤 | P2 |
| 수행계획서 | [task_75.md](../plans/task_75.md) |
| 구현계획서 | [task_75_impl.md](../plans/task_75_impl.md) |
| 작성일 | 2026-12-14 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **27-13 `TRUNCATE PARTITION`**(`core/src/sql_check/mod.rs`): MySQL 방언의 `ALTER TABLE … TRUNCATE PARTITION`을 `Truncate` 위험으로 본다(`DROP PARTITION`은 지금처럼 `Drop`). 대상은 테이블 이름이다. `ANALYZE PARTITION` 등 다른 파티션 작업은 묻지 않는다.
- **27-14 MySQL 문장 나누기**
  - 본문 모드는 `CREATE`·`ALTER` 다음 객체 종류가 `PROCEDURE`·`FUNCTION`·`TRIGGER`·`EVENT`일 때만 켠다(`creates_program`). 앞에 붙는 `OR REPLACE`, `AGGREGATE`, `DEFINER = 사용자`(`'u'@'h'`, `u@h`, `` `u`@`h` ``, `CURRENT_USER()`)와 실행 주석 표시(mysqldump 꼴)는 건너뛴다. 전에는 문장 안 아무 자리의 `event` 같은 단어로 켜져 `CREATE TABLE event (begin INT, …)` 뒤의 문장이 모두 한 문장이 되었다.
  - 본문을 여는 `BEGIN`은 괄호 밖이어야 한다(`PROCEDURE p(begin INT)`).
  - `.` 뒤의 이름(`NEW.end`, `y.case`)은 블록 단어로 세지 않는다. 따옴표 이름은 원래 단어가 아니다.
- **20-8 확인 창 미리 보기**
  - core `Risk`에 `at`(위험한 키워드의 SQL 안 바이트 위치)을 더했다. `UPDATE`·`DELETE`·`DROP`·`TRUNCATE`·`DO`는 그 단어, 열 지우기와 파티션은 `ALTER TABLE` 안의 `DROP`·`TRUNCATE`, MySQL `PREPARE … FROM '…'`은 문자열 안의 키워드다.
  - 앱 `run_guard`: 위험한 문장의 미리 보기는 키워드 줄이 앞 3줄 안이면 지금과 같고, 밖이면 첫 줄, `…`, 그 줄을 보인다. 그 뒤에 줄이 더 있으면 `…`를 붙인다. 실행 중인 쓰기 문장의 미리 보기(`statement_preview`)는 그대로다.
- **테스트**
  - core: `risk_points_at_keyword`(세 방언, 긴 `WITH` 뒤 `DELETE` 등 16경우), `mysql_truncate_partition_asks`, `mysql_names_event_begin_end_split`, `mysql_trigger_body_with_dotted_end`. 기존 프로시저·트리거·이벤트·`BEGIN NOT ATOMIC`·트랜잭션 `BEGIN` 테스트는 그대로 통과한다.
  - 앱: `statement_preview_shows_risky_line`.

## 2. 계획과 달라진 점

- 건너뛸 말: 구현계획서는 `ALGORITHM`, `SQL SECURITY`도 건너뛰려 했다. 둘은 뷰에만 붙어 뒤에 저장 프로그램이 오지 않으므로, 건너뛰지 않고 "저장 프로그램이 아니다"로 본다. 변이 확인에서 건너뛰기를 빼도 결과가 같아 뺐다(아래).
- 확인 창(`confirm_dialog.rs`)은 고치지 않았다. 미리 보기 글만 바뀌고 그리는 방법은 같다.
- 미리 보기 함수는 `statement_preview(sql)`를 그대로 두고 `risk_preview(sql, risk)`를 더했다. 실행 중인 쓰기 문장에는 `Risk`가 없다.

## 3. 테스트와 확인 결과

```text
$ cargo test --no-fail-fast -p dadb-app -p dadb-core   (묶음별 "test result" 합계)
3 suites, 1529 passed, 0 failed, 11 ignored
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo fmt --all -- --check
(출력 없음)
```

**변이 확인**(`scratchpad/mut75_3.sh`, 바꾼 코드를 하나씩 되돌려 테스트가 잡는지 봄)

| 바꾼 곳 | 바꾼 내용 | 결과 |
|---|---|---|
| 파티션 비우기 | `TRUNCATE` 빼기 | `mysql_truncate_partition_asks`, `risk_points_at_keyword` |
| 파티션 종류 | 늘 `Drop` | `mysql_truncate_partition_asks` |
| `PREPARE` 위치 | 문자열 시작을 더하지 않기 | `risk_points_at_keyword` |
| 열 지우기 위치 | `ALTER` 자리 | `risk_points_at_keyword` |
| 괄호 안 `begin` | 괄호 확인 빼기 | `mysql_names_event_begin_end_split` |
| 본문을 여는 `.` 뒤 `begin` | 확인 빼기 | `mysql_trigger_body_with_dotted_end` |
| 본문 안 `.` 뒤 단어 | 확인 빼기 | `mysql_trigger_body_with_dotted_end` |
| `AGGREGATE` 건너뛰기 | 빼기 | `mysql_names_event_begin_end_split` |
| `ALGORITHM`·`SQL` 건너뛰기 | `ALGORITHM` 빼기 | 살아남음 → 건너뛰기를 뺐다(위) |
| 정의자 `@호스트` | 건너뛰지 않기 | `mysql_names_event_begin_end_split` |
| 정의자 `()` | 건너뛰지 않기 | `mysql_names_event_begin_end_split` |
| 객체 종류 | 늘 저장 프로그램 | `mysql_names_event_begin_end_split` |
| 실행 주석 건너뛰기 | 빼기 | `mysql_names_event_begin_end_split`, `mysqldump_style_executable_comments` |
| 키워드 줄 보이기 | 늘 앞 3줄 | `statement_preview_shows_risky_line` |
| 키워드 줄 뒤 `…` | 앞 3줄 기준 | `statement_preview_shows_risky_line` |

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- core `Risk`에 공개 필드 `at`이 늘었다. `Risk`를 직접 만드는 곳(지금은 앱 테스트 하나)은 값을 채워야 한다.
