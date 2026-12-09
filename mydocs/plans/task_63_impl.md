# Task #63 구현계획서: 수동 커밋 모드

| 항목 | 값 |
|---|---|
| 이슈 | #63 |
| 브랜치 | `task/63-manual-commit` |
| 마일스톤 | P2 |
| 수행계획서 | [task_63.md](task_63.md) |
| 작성일 | 2026-12-08 |
| 승인 | 2026-12-08 작업지시자의 이어서 진행 지시("여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘") |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다(작업 절차 1절의 예외 제외). 이번 작업은 그 예외로 진행한다.

**목표:** 연결마다 자동·수동 커밋을 고르고 커밋·롤백을 버튼과 단축키로 하며, 열린 결과를 닫는 규칙을 드라이버 능력에 맞춰 하나로 둔다.

## 공통 제약

- 커밋 방식은 에디터 연결에만 쓴다. 트리 연결(`ConnectionPurpose::Catalog`)은 늘 자동 커밋이다.
- 수동 커밋의 `BEGIN` 규칙과 닫기 규칙은 순수 함수로 두고 DB 없이 테스트한다(CLAUDE.md 8절).
- 커밋·롤백은 결과 패널의 실행이 아니다. 보이던 결과를 바꾸지 않는다.
- 운영 연결의 실행 전 확인은 수동 커밋에서도 그대로다(CLAUDE.md 7절).

## 검토 시 주의할 점

- PostgreSQL 수동 커밋에서 트랜잭션 안에 들어갈 수 없는 문장(`VACUUM`, `CREATE DATABASE`, `CREATE INDEX CONCURRENTLY` 등)에는 `BEGIN`을 붙이지 않는다. 1단계 테스트.
- 커밋할 때 열린 결과를 취소하지 않는다(PostgreSQL에서 취소하면 커밋이 롤백된다). 2단계 테스트.
- 열린 트랜잭션이 있으면 자동 커밋으로 바꾸지 못한다(MySQL `SET autocommit = 1`은 저절로 커밋한다). 3단계 테스트.
- 받아서 버리는 중인 쓰기를 새 실행이 취소하지 않는다(22-1). 2단계 테스트.

---

## 1단계: core·드라이버

- core `transaction.rs`: `CommitMode { Auto, Manual }`(기본 `Auto`).
- core `connection.rs`: `ConnectionConfig::commit: CommitMode`. 리터럴은 모두 고친다.
- core `driver.rs`
  - `Driver::read_cancel_keeps_transaction(&self) -> bool`: 트랜잭션 안의 읽기 문장을 취소해도 트랜잭션이 남는지. 기본 구현은 `false`(안전 쪽: 받아서 버린다). PostgreSQL `false`, MySQL `true`, SQLite `true`.
  - `Connection::set_commit_mode(&mut self, mode) -> Result<(), QueryError>`, `Connection::commit_mode(&self) -> CommitMode`. 열린 결과가 있으면 부를 수 없다(결과가 연결을 빌린다).
- core `sql_check`: `begins_implicitly(sql, dialect) -> bool`. 수동 커밋에서 트랜잭션 밖의 이 문장 앞에 `BEGIN`을 보낼지. 거짓: 트랜잭션 명령(`BEGIN`, `START`, `COMMIT`, `END`, `ROLLBACK`, `ABORT`, `SAVEPOINT`, `RELEASE`, `PREPARE TRANSACTION`, `COMMIT PREPARED`, `ROLLBACK PREPARED`), PostgreSQL에서 트랜잭션 블록 안에 둘 수 없는 문장(`VACUUM`, `CREATE DATABASE`, `DROP DATABASE`, `CREATE TABLESPACE`, `DROP TABLESPACE`, `CREATE INDEX CONCURRENTLY`, `DROP INDEX CONCURRENTLY`, `REINDEX … CONCURRENTLY`, `REINDEX DATABASE`, `REINDEX SYSTEM`, `ALTER SYSTEM`, `DISCARD ALL`, `CLUSTER`(대상 없음), `CREATE SUBSCRIPTION`, `ALTER SUBSCRIPTION … REFRESH`, `DROP SUBSCRIPTION`), SQLite `VACUUM`. 빈 문장과 주석만 있는 문장도 거짓. 단위 테스트.
- PostgreSQL: 수동이면 `execute`에서 상태가 `Idle`이고 `begins_implicitly`면 `BEGIN`을 먼저 보낸다(그 결과는 버린다). 연결 설정의 커밋 방식으로 시작한다.
- SQLite: PostgreSQL과 같다(작업 스레드에서).
- MySQL·MariaDB: 연결할 때와 바꿀 때 `SET autocommit = 0|1`.
- 35-3: PostgreSQL 프레임 관찰자가 읽기 끝(0바이트)이나 소켓 에러에서도 `settle`을 깨운다. 테스트(끊는 프록시).
- 35-4: SQLite가 취소로 닫은 뒤(`abort`) 상태 칸을 맞춘다. 테스트.
- 53-1: PostgreSQL 명령의 행 수는 명령 태그에 행 수가 있을 때만 준다(`INSERT`, `UPDATE`, `DELETE`, `SELECT`, `MERGE`, `COPY`, `FETCH`, `MOVE`). 나머지는 `None`. 테스트(`COMMIT`, `CREATE TABLE`, `BEGIN`).
- 통합 테스트(드라이버마다): 수동이면 첫 쓰기 뒤 `InTransaction`, 커밋하면 다른 연결에서 보이고 롤백하면 안 보인다, 자동으로 바꾸면 다음 문장은 바로 커밋된다, 트리 연결은 자동이다, PostgreSQL `VACUUM`은 수동에서도 실행된다.
- 보고서 `task_63_stage1.md`, 커밋 `Task #63: 1단계 - core 커밋 방식과 드라이버 구현`

## 2단계: 설정·세션

- config: 연결 목록 형식 6, `commit = "auto" | "manual"`(형식 5 이하는 자동). `ConnectionProfile::commit`, `config()`가 넣는다. 테스트(읽기·쓰기, 형식 5 파일).
- 연결 대화상자: "수동 커밋" 칸. 새 연결은 꺼짐. 운영 표시를 켜면 켜진다(끌 수 있다).
- 세션
  - 명령 `SetCommitMode(mode)`, `Finish(Commit | Rollback)`. 이벤트 `CommitModeSet { result }`, `Finished { kind, result: Result<CommandOutcome, QueryError> }`. 커밋은 열린 결과를 취소하지 않고 닫고(남은 행을 받아서 버린다), 롤백은 취소하고 닫는다. 롤백 앞에 상태가 이미 `Idle`이면 보내지 않는다.
  - `Session`이 지금 커밋 방식을 든다(바꾸기가 성공하면 바뀐다).
  - 닫기 규칙 `run_guard::close_rule`(수행계획서 4절)과 세션의 `CloseRule`. 오래 열린 결과, 다시 실행(`Execute`가 올 때 열린 결과), 받아서 버리는 중의 새 실행(22-1: 쓰기는 끝까지 받은 뒤 새 실행), 닫기 명령(54-4: `Close`가 규칙을 따른다).
  - `IdleClosed { run, how }`(54-2).
  - 앱: 결과 패널의 다시 실행·다른 탭 닫기·내보내기 실패가 규칙을 따른다(취소할 때만 취소를 보낸다).
- 가짜 드라이버: 수동 커밋(`begins_implicitly`로 `InTransaction`), `set_commit_mode`, 35-5(`next_chunk` 에러가 트랜잭션 안이면 `Failed`).
- 테스트: 커밋·롤백 이벤트, 커밋할 때 열린 결과를 취소하지 않음, 받아서 버리는 쓰기를 새 실행이 취소하지 않음, 닫기 규칙 표(순수 함수), 오래 열린 결과의 닫은 방법 문구.
- 보고서 `task_63_stage2.md`, 커밋 `Task #63: 2단계 - 설정, 세션 명령, 열린 결과 닫기 규칙`

## 3단계: 화면

- 에디터 위 줄(고른 탭의 연결): 커밋 방식 단추(`자동 커밋` / `수동 커밋`, 누르면 바꾼다. 열린 트랜잭션이 있거나 실행 중이면 꺼짐), `커밋`·`롤백` 버튼(트랜잭션이 열려 있고 실행 중(첫 응답 대기, 취소 중)이 아니면 켜짐). 연결이 없거나 읽기 전용이 아니어도 같은 규칙이다(읽기 전용 트랜잭션도 끝낼 수 있다).
- 단축키: Ctrl+Shift+C 커밋, Ctrl+Shift+R 롤백(macOS Cmd). `MainView` 키 문맥이라 대화상자 안에서는 듣지 않는다.
- 아래 상태 줄: 수동 커밋이면 `· 수동 커밋`. 연결 행 표시(#62)는 그대로.
- 결과 알림 줄(커밋·롤백을 누른 탭): "커밋했다", "롤백했다", "커밋이 롤백으로 끝났다(실패한 트랜잭션)", 에러면 그 문구.
- 28-1: 취소로 끝난 실행 뒤 그 연결의 상태가 트랜잭션 안(실패 포함)에서 `Idle`이 됐으면 그 탭 알림 줄에 "취소로 트랜잭션이 롤백됐다".
- 잃는 작업 확인: 받아서 버리는 중인 쓰기도 실행 중인 쓰기로 묻는다(22-1, 창 닫기·다시 연결·끊기).
- 화면 테스트: 단추와 버튼의 켜짐, 커밋·롤백 알림, 단축키, 열린 트랜잭션에서 자동으로 못 바꿈, 운영 연결은 수동으로 시작, 28-1 알림(가짜 드라이버로 흉내).
- 보고서 `task_63_stage3.md`, 커밋 `Task #63: 3단계 - 커밋 방식 단추, 커밋·롤백, 알림`

## 4단계: 확인과 문서

- 자식 세션: 화면(두 테마, 수동 커밋 연결에서 쓰기 → 커밋·롤백), `check_cancel.ps1`, `check_ime.ps1`.
- 문서: 아키텍처(Driver trait의 커밋 방식과 능력, 오래 열린 결과 → 열린 결과 닫기 규칙, 안전 장치, 연결 저장 형식 6), 바이너리 크기 기록.
- 보고서 `task_63_stage4.md`, 커밋 `Task #63: 4단계 - 확인과 문서`

## 마무리

- 최종 검토(새 검토자)와 반영, 최종 보고서, push와 PR(`closes #63`), CI 통과 뒤 머지(작업지시자의 "머지까지 진행" 지시).
