# Task #155 구현계획서: 서버 메시지 보기(NOTICE, PRINT)

| 항목 | 값 |
|---|---|
| 이슈 | #155 |
| 브랜치 | `task/155-server-messages` |
| 마일스톤 | P3 |
| 수행계획서 | [task_155.md](task_155.md) |
| 작성일 | 2026-12-26 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

> 작업 절차 1절의 예외에 따라 단계 사이에서 멈추지 않는다. 확인이 통과하지 못하면 멈춘다.

**목표:** 실행 중에 서버가 보낸 메시지를 상한이 있는 칸으로 모아 결과 패널의 `메시지` 탭에 보인다.

## 공통 제약

- 상한: 마지막 1,000개, 합쳐서 256 KiB, 메시지 하나는 16 KiB. 넘으면 오래된 것부터 지우고 수를 센다.
- 메시지 글은 로그, 실행 기록, 오류 보고에 남기지 않는다. `Debug`는 길이만 보인다.
- 화면은 드라이버를 모른다. 방언마다 다르게 할 일은 드라이버 안에서 끝낸다.
- 화면 글은 `tr!`로 두 언어를 함께 쓴다. 서버가 준 글은 옮기지 않는다.

## 검토 시 주의할 점

- 메시지는 그 문장의 끝(`End`, `Command`, `Failed`)보다 먼저 화면에 닿아야 한다(2단계 시험). MySQL 경고만 끝난 뒤에 온다.
- 같은 연결을 쓰는 다른 탭의 메시지가 섞이지 않아야 한다(2단계 시험).
- 취소하거나 실패한 문장의 메시지도 남아야 한다(2단계 시험).
- 결과를 다 받지 않고 버릴 때 `SHOW WARNINGS`가 남은 응답과 섞이지 않아야 한다(1단계 시험).
- 사용자가 직접 실행한 `SHOW WARNINGS` 뒤에 같은 경고를 또 보이지 않아야 한다(1단계 시험).
- `SHOW WARNINGS`는 `ROW_COUNT()`를 -1로 바꾼다. `FOUND_ROWS()`, `LAST_INSERT_ID()`, `@@warning_count`는 그대로다(MySQL 9.7, MariaDB 12.3에서 확인). 함께 실행한 다음 문장에 `ROW_COUNT`가 있으면 묻지 않는다(1단계 시험). 따로 실행한 문장은 막지 못해 README의 "알려진 한계"에 적는다.

---

## 1단계: core 타입과 드라이버

**파일**
- 생성: `crates/core/src/message.rs`, `crates/drivers/postgres/tests/messages.rs`, `crates/drivers/sqlserver/tests/messages.rs`, `crates/drivers/mysql/tests/messages.rs`
- 수정: `crates/core/src/driver.rs`, `crates/drivers/postgres/src/{lib,connection,error}.rs`, `crates/drivers/sqlserver/src/connection.rs`, `crates/drivers/mysql/src/{command,connection}.rs`

**정할 이름**

| 이름 | 내용 |
|---|---|
| `ServerMessage` | 이름표(`NOTICE`, `Warning 1265` 등, 없을 수 있다), 글, `DETAIL`, `HINT`. `write_to(&mut String)`이 화면에 보일 글을 쓴다 |
| `MessageTail` | 상한까지 담는 마지막 메시지들과 지운 수. `push`, `append`, `iter`, `total`, `dropped` |
| `MessageLog` | 드라이버와 세션이 나눠 갖는 칸. `listen`을 부른 뒤부터 담는다. `push`, `take` |
| `Connection::message_log()` | 기본은 `None`(메시지가 없는 DB) |
| `Connection::fetch_warnings(next)` | 방금 끝난 문장의 경고를 물어 칸에 넣는다. `next`는 이어서 보낼 문장이다. 기본은 아무 일도 하지 않는다 |

- [ ] **1. 실패하는 시험**: core 단위 시험(상한, 자르기, 지운 수, `append`의 순서, 듣지 않는 칸, `Debug`). 드라이버 통합 시험(PostgreSQL `RAISE`의 등급과 `DETAIL`·`HINT`, 오래 걸리는 문장이 끝나기 전에 온 메시지, SQL Server `PRINT`와 `RAISERROR ... WITH NOWAIT`, MySQL·MariaDB의 잘린 값 경고, 경고가 없으면 아무 문장도 더 보내지 않음, 다 받지 않은 결과)
- [ ] **2. 구현**
- [ ] **3. 확인과 단계 보고서, 커밋**

## 2단계: 세션과 `메시지` 탭

**파일**
- 생성: `crates/app/src/session/messages.rs`, `crates/app/src/result_panel/messages.rs`, `crates/app/src/main_view/tests/server_messages.rs`
- 수정: `crates/app/src/{session,result_panel,main_view,fake_driver}.rs`, `README.md`, `mydocs/tech/{architecture,roadmap}.md`

**정할 이름**

| 이름 | 내용 |
|---|---|
| `SessionEvent::Messages { run, messages }` | 그 실행의 메시지 묶음 |
| `MessageRelay` | 칸을 비워 이벤트로 보낸다. 다른 이벤트를 보내기 바로 앞, 그리고 메시지가 온 뒤 100 ms마다 |
| `ShownTab::Messages` | 결과 탭 줄 끝의 `메시지 (n)` |
| `ResultPanel::started_run(run)`, `add_messages(messages, cx)` | 이 패널의 마지막 실행인지 보고 담는다 |

- [ ] **1. 실패하는 시험**: 결과가 있는 실행과 없는 실행의 탭, 실행 중에 온 메시지, 실패·취소한 문장의 메시지, 새 실행이 앞 메시지를 지움, 다른 탭과 섞이지 않음, 상한을 넘었을 때의 안내, 메시지를 보는 동안 표의 단추(필터, 내보내기, 고정)가 없음, 복사
- [ ] **2. 구현**
- [ ] **3. 측정**: `NOTICE` 100만 개의 메모리와 화면 갱신 시간, 10만 행 결과의 묶음 시간
- [ ] **4. 확인과 단계 보고서, 커밋**

---

## 마무리: 최종 보고서와 PR

- [ ] 최종 보고서, 커밋, push, PR(`closes #155`), 머지
