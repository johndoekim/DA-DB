# Task #179 구현계획서: 작업 저장과 다시 실행

| 항목 | 값 |
|---|---|
| 이슈 | #179 |
| 브랜치 | `task/179-saved-tasks` |
| 마일스톤 | P4 |
| 수행계획서 | [task_179.md](task_179.md) |
| 작성일 | 2026-12-27 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

**목표:** 스크립트, 내보내기, CSV 가져오기, 백업을 이름 붙여 저장하고 목록에서 다시 실행한다.

## 공통 제약

- 작업 파일에 비밀번호를 넣지 않는다. 비밀값이 든 SQL은 저장하지 않는다.
- 읽기 전용과 실행 전 확인을 건너뛰지 않는다. 실행은 이미 있는 길(`request_run`, 가져오기 창, 백업 창)로만 한다.
- 작업 파일은 `dadb-io`에서 읽고 쓴다. 쓰기 바로 전에 다시 읽는다.
- 새 의존성을 넣지 않는다. 문구는 두 언어로 쓴다. 메뉴는 `저장한 작업…`(Saved tasks…), `작업으로 저장…`(Save as task…)다.

## 검토 시 주의할 점

- 비밀번호를 묻는 창에서 취소한 뒤 그 연결을 따로 연결할 때(1단계). 작업이 실행되지 않아야 한다
- 작업을 실행하고 연결하는 동안 탭을 닫거나 연결을 끊을 때(1단계)
- 목록을 연 채로 다른 창이 같은 파일을 고쳤을 때(1단계)
- 저장한 폴더가 없어졌거나 쓸 수 없을 때(2단계)
- 파일의 칸 순서가 바뀐 CSV, 테이블에 열이 는 때(3단계)

---

## 1단계: 작업 파일, 목록, 스크립트 (config, app)

**파일**
- 생성: `crates/config/src/tasks.rs`, `crates/app/src/saved_tasks.rs`(읽고 쓰기), `crates/app/src/task_dialog.rs`(저장하는 창)와 `task_list.rs`(목록 창), `crates/app/src/main_view/tasks.rs`
- 수정: `crates/config/src/lib.rs`, `crates/app/src/main_view.rs`(`실행` 메뉴, 연결 요청)
- 테스트: `crates/app/src/main_view/tests/tasks.rs`

**내보내는 것**
- `SavedTask { id: TaskId, name, place: TaskPlace, job: TaskJob }`, `TaskPlace { connection: ConnectionId, connection_name, database: Option }`, `TaskJob::Script { sql }`
- `read_tasks(dir) -> LoadedTasks { tasks, problem: Option<SettingsProblem> }`, `change_tasks(dir, TaskChange) -> Result<Vec<SavedTask>, TaskError>`. `TaskChange { Put(SavedTask), Remove(TaskId) }`
- `ConnectRequest`에 이을 작업을 담는다. 연결되면 그 작업을, 실패하면 아무 일도 하지 않는다

- [ ] **1. 테스트**: 저장하고 다시 읽으면 같다. 더 새 버전, 모르는 칸, 깨진 파일은 쓰지 않는다. 에디터의 SQL을 저장하고 실행하면 새 탭에서 그 연결로 실행된다. 비밀값이 든 SQL은 저장하지 못한다. 위험한 SQL은 묻고, 읽기 전용 연결에서는 막히고, 매개변수는 묻는다. 연결되지 않은 연결은 연결한 뒤 실행하고, 비밀번호 창에서 취소하면 나중에 연결해도 실행되지 않는다. 지운 연결의 작업은 실행할 수 없다. 이름과 SQL을 고치고, 지우기 전에 묻는다
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 2단계: 내보내기 (config, app)

**파일**
- 수정: `tasks.rs`, `export_dialog.rs`, `result_panel.rs`, `live.rs`, `sql_workspace.rs`, `main_view/tasks.rs`, `task_dialog.rs`

**내보내는 것**
- `TaskJob::Export { sql, format, separator, encoding, table, output }`, `OutputFile { folder, name, naming: FileNaming }`, `FileNaming { Dated, Same }`, `OutputFile::path(at, extension) -> PathBuf`
- `RunOrigin::File(Arc<RerunFile>)`: 에디터에서 실행한 것과 같지만 결과를 표 대신 파일에 쓴다. `RerunFile`의 열 이름은 있을 때만 견준다

- [ ] **1. 테스트**: 내보내기 창에서 저장한 작업을 실행하면 저장 창 없이 파일이 생기고 내용이 같다. 두 번 실행하면 파일이 둘이고, 덮어쓰기를 고르면 하나다. 폴더가 없으면 실행하기 전에 알린다. 읽기가 아닌 SQL은 저장하지 못한다. 이름에 파일 이름으로 쓸 수 없는 글자가 있으면 알린다
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 3단계: CSV 가져오기와 백업 (config, app)

**파일**
- 수정: `tasks.rs`, `csv_file.rs`, `csv_import.rs`와 하위 파일, `backup_dialog.rs`와 하위 파일, `main_view/{csv_import,backup,tasks}.rs`
- 문서: `README.md`, `mydocs/tech/{architecture,roadmap}.md`

**내보내는 것**
- `TaskJob::ImportCsv { file, schema, relation, encoding, separator, first_line, empty, null_text, fields: Vec<SavedField { column, field, header }> }`
- `TaskJob::Backup { scope, format, content, options, output }`
- 두 창을 만들 때 처음 값을 줄 수 있다

- [ ] **1. 테스트**: 저장한 가져오기를 실행하면 창이 같은 선택으로 열리고 넣는 문장이 같다. 칸의 순서가 바뀐 파일은 머리글로 다시 잇고, 없어진 칸은 잇지 않고 알린다. 파일이나 테이블이 없으면 이유를 알린다. 저장한 백업은 창이 같은 선택으로 열리고, 시작하면 저장 창 없이 정한 파일에 쓴다. 읽기 전용 연결의 가져오기는 막힌다
- [ ] **2. 구현**
- [ ] **3. 화면을 PNG로 뽑아 두 테마로 본다. 실행 파일 크기, 확인, 단계 보고서, 커밋**

---

## 마무리: 최종 보고서와 PR

- [ ] 전체 확인(Windows, Linux), 최종 보고서, push와 PR(`closes #179`), 머지
