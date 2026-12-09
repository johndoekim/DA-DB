# Task #64 구현계획서: 실행 기록

| 항목 | 값 |
|---|---|
| 이슈 | #64 |
| 브랜치 | `task/64-run-history` |
| 마일스톤 | P2 |
| 수행계획서 | [task_64.md](task_64.md) |
| 작성일 | 2026-12-09 |
| 승인 | 2026-12-08 작업지시자의 이어서 진행 지시("여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G2에서 멈추지 않고 진행 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외: 이번 작업은 이어서 진행 지시에 따라 멈추지 않는다).

**목표:** 실행한 SQL을 문장마다 연결·시각·결과와 함께 설정 폴더에 남기고, 기록 창에서 찾아 에디터에 넣는다.

## 공통 제약

- 기록 폴더 `history/`(설정 폴더 아래), 파일 `history.jsonl`, 설정 `settings.toml`. 형식 버전 1.
- 한도 1만 개 또는 10 MiB, 넘으면 최근 8천 개. 문장 글 64 KiB.
- 기록 파일과 설정은 앱을 띄울 때 읽지 않는다. 읽기·쓰기는 `dadb-io` 스레드에서 한다(UI 스레드에서 파일 I/O 없음).
- 비밀값 가리기는 core 순수 함수다. 기록에 넣기 전에 늘 거친다.
- 단축키 Ctrl+Shift+H(macOS Cmd+Shift+H), `MainView` 키 문맥.
- 새 패키지 없음. `serde_json`은 워크스페이스 의존성으로 적는다(이미 실행 파일에 있다).

## 검토 시 주의할 점

- 문장 하나를 한 번만 남기는지: 다시 실행이 열린 결과를 닫을 때, 다른 탭 실행, 취소 중 다시 누름, 연결 끊김(이벤트 없이 세션을 버림), 창 닫기(3단계).
- 여러 문장에서 실행되지 않은 문장(앞에서 멈춤)을 남기지 않는지(3단계).
- 비밀값: 가린 뒤에도 문장 꼴(`CREATE USER x PASSWORD '***'`)이 남는지, 비밀번호 낱말이 문자열 안이나 주석 안에만 있을 때 가리지 않아도 되는지(1단계).
- 기록 창을 닫으면 기록을 버리는지(대기 메모리, 4단계).
- 검색칸 한글 조합(5단계 `check_ime.ps1`).

---

## 1단계: core 비밀값 가리기

**파일**
- 생성: `crates/core/src/sql_check/secrets.rs`, `crates/core/src/sql_check/secrets_tests.rs`
- 수정: `crates/core/src/sql_check/mod.rs`(모듈), `crates/core/src/lib.rs`(내보내기)

- [ ] **1. 실패하는 테스트**: 방언별 표.
  - PostgreSQL: `CREATE USER u PASSWORD 'x'`, `ALTER ROLE r WITH PASSWORD 'x' VALID UNTIL '2030-01-01'`(둘 다 가림), `CREATE USER MAPPING … OPTIONS (user 'a', password 'x')`, `SELECT dblink_connect('host=h password=x')`(그 값만), `SELECT 'password'`(가리지 않음, 낱말이 문자열 안), `-- password` 주석만(가리지 않음), 여러 문장(비밀 문장만).
  - MySQL: `CREATE USER u IDENTIFIED BY 'x'`, `ALTER USER u IDENTIFIED WITH caching_sha2_password BY 'x'`, `SET PASSWORD FOR u = 'x'`, `CHANGE REPLICATION SOURCE TO SOURCE_PASSWORD = 'x'`, 큰따옴표 문자열 값.
  - SQLite: `PRAGMA key = 'x'`, `PRAGMA rekey = 'x'`, `ATTACH 'f.db' AS a KEY 'x'`.
- [ ] **2. 구현**: `pub fn mask_secrets(sql: &str, dialect: SqlDialect) -> Cow<'_, str>`. 낱말 나누기로 문장을 나누고, 비밀 문장의 문자열 토큰(달러 따옴표 포함)을 `'***'`로, 그 밖 문장에서 `password=`·`pwd=`가 든 문자열 토큰을 `'***'`로 바꾼다. 바꿀 것이 없으면 빌림을 돌려준다.
- [ ] **3. 전체 확인**, **4. 보고서** `task_64_stage1.md`, **5. 커밋** `Task #64: 1단계 - core 비밀값 가리기`

## 2단계: config 기록 파일과 설정

**파일**
- 생성: `crates/config/src/history.rs`
- 수정: `crates/config/src/lib.rs`, `crates/config/Cargo.toml`, `Cargo.toml`(`serde_json`)

- [ ] **1. 테스트**(임시 폴더): 덧붙이고 읽기(순서, 칸), 깨진 줄·더 높은 `v`·모르는 칸은 건너뛴다, 한도를 넘으면 최근 8천 개만 남는다(개수, 크기), 문장 글 64 KiB 자르기(글자 경계), 지우기, 설정 읽기·쓰기(없으면 켜짐, 더 높은 버전은 켜짐으로 보고 덮어쓰지 않음).
- [ ] **2. 구현**
  - `HistoryEntry { at_ms, connection, connection_id, sql, truncated, result: HistoryResult, error, elapsed_ms }`, `HistoryResult { Command { rows: Option<u64> }, Rows { rows: u64, more: bool }, Failed, Cancelled { rows: u64 } }`
  - `HistoryEntry::new_sql(sql) -> (String, bool)`(자르기)
  - `append_history(dir, entries) -> io::Result<()>`(한도를 넘으면 줄인다), `read_history(dir) -> io::Result<Vec<HistoryEntry>>`(파일 순서, 오래된 것부터), `clear_history(dir)`
  - `HistorySettings { enabled }`, `read_history_settings(dir)`, `write_history_settings(dir, settings)`
- [ ] **3. 전체 확인**, **4. 보고서** `task_64_stage2.md`, **5. 커밋** `Task #64: 2단계 - 기록 파일과 설정`

## 3단계: app 기록하기

**파일**
- 생성: `crates/app/src/history_recorder.rs`(순수 상태 기계), `crates/app/src/history_writer.rs`(`dadb-io`로 덧붙이기, 켜짐 캐시)
- 수정: `crates/app/src/main_view.rs`(실행 시작, 이벤트, 세션 버림), `crates/app/src/main.rs`(모듈)
- 테스트: 상태 기계 단위 테스트, `main_view/tests/history.rs`(새 파일, 가짜 드라이버와 임시 설정 폴더)

- [ ] **1. 상태 기계**: `HistoryRecorder::start(key, run, statements, label, now)`, `on_event(key, &SessionEvent, now) -> Vec<HistoryEntry>`, `abandon(key) -> Vec<HistoryEntry>`(세션을 버릴 때 받은 만큼으로 끝냄). 문장 시작 시각은 `Statement` 때, 마지막 문장의 시간은 `Timing`. 앞 실행이 끝나지 않았는데 새 실행이 시작되면 앞 실행의 남은 문장을 받은 만큼으로 끝낸다.
- [ ] **2. 단위 테스트**: 열 없는 문장, 결과 행(끝까지, 닫음, 오래 열려 닫음), 실패, 취소(실행 중, 받는 중), 여러 문장(앞 결과 행, 앞에서 멈춤, 롤백으로 끝난 커밋), 앞 실행을 닫는 다시 실행, 버린 세션, 같은 문장을 두 번 남기지 않음, 비밀값을 가린다.
- [ ] **3. 연결**: `MainView::run`에서 `start`, `on_session_event`에서 `on_event`, `drop_session`에서 `abandon`. 나온 기록을 `HistoryWriter::append`로 보낸다(켜짐이 아니면 버린다. 켜짐은 첫 덧붙이기 때 그 스레드가 설정을 읽어 정한다).
- [ ] **4. 화면 테스트**: 실행하면 기록 파일에 문장마다 줄이 생긴다, 끄면 남지 않는다, 비밀번호 문장은 가려진다.
- [ ] **5. 전체 확인**, **6. 보고서** `task_64_stage3.md`, **7. 커밋** `Task #64: 3단계 - 실행을 문장마다 기록`

## 4단계: app 기록 창

**파일**
- 생성: `crates/app/src/history_view.rs`(창의 상태와 그리기), 걸러내기·문구 순수 함수
- 수정: `crates/app/src/main_view.rs`(`기록` 단추, `OpenHistory` 동작과 단축키, 에디터에 넣기)
- 테스트: `main_view/tests/history.rs`

- [ ] **1. 순수 함수와 테스트**: `filter_history(entries, filter, now) -> Vec<usize>`(글: 대소문자 없이 포함, 연결, 기간 오늘·7일·30일·전체, 최근 것부터), `result_text(entry)`(예: "1,000행(더 있음)", "영향받은 행 3", "실패: …", "취소됨"), `time_text(at_ms)`(지역 시각).
- [ ] **2. 창**: 열면 `dadb-io`에서 기록과 설정을 읽는다("불러오는 중…"). 검색칸, 연결 고르기, 기간 고르기, 가상 목록(시각, 연결, 결과, 첫 줄), 고른 기록의 SQL 전체(잘렸으면 알림), "에디터에 넣기"(Enter, 두 번 누르기), "기록 끄기"·"기록 켜기", "모두 지우기"(확인), 닫기. 비밀번호 낱말이 있는 문장의 값은 가린다는 안내.
- [ ] **3. 에디터에 넣기**: 고른 탭의 에디터 `insert_statement`(탭 연결의 방언, 없으면 PostgreSQL). 창을 닫고 에디터에 포커스를 준다.
- [ ] **4. 화면 테스트**: 단추와 단축키로 연다, 최근 것부터 보인다, 검색·연결·기간으로 거른다, 에디터에 넣는다, 끄면 다음 실행이 남지 않는다, 지우면 비고 파일도 빈다, 창을 닫으면 기록을 놓는다.
- [ ] **5. 전체 확인**, **6. 보고서** `task_64_stage4.md`, **7. 커밋** `Task #64: 4단계 - 기록 창`

## 5단계: 확인과 문서

- [ ] 자식 세션: 기록 창 화면(두 테마), `check_ime.ps1`에 기록 검색칸을 더해 돌린다.
- [ ] 콜드 스타트·대기 메모리: 자식 세션에서 `main`과 번갈아 잰다. 기록 창을 연 상태(1만 개)의 메모리도 적는다.
- [ ] 바이너리 크기.
- [ ] 문서: 아키텍처(기록 절: 파일 형식과 호환 규칙, 기록하는 때, 비밀값 가리기와 한계, 창), 자식 세션 안내(시드가 있으면).
- [ ] 보고서 `task_64_stage5.md`, 커밋 `Task #64: 5단계 - 확인과 문서`

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 새 리뷰 서브에이전트
- [ ] **2. 최종 보고서**: `mydocs/report/task_64_report.md`
- [ ] **3. 커밋**: `Task #64: 최종 보고서`
- [ ] **4. push와 PR 생성**: PR 템플릿, `closes #64`
- [ ] **5. CI 통과 확인 뒤 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
