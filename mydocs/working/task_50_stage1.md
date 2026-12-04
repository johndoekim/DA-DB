# Task #50 1단계 보고서: 작업 공간 파일과 SQL 파일 읽기·쓰기

| 항목 | 값 |
|---|---|
| 이슈 | #50 |
| 브랜치 | `task/50-sql-persist-file` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_50.md](../plans/task_50.md) |
| 구현계획서 | [task_50_impl.md](../plans/task_50_impl.md) |
| 작성일 | 2026-12-04 |
| 승인 | 2026-12-04 (G3) |

## 1. 한 일

- **작업 공간 파일**(`crates/config/src/workspace.rs`, 새 파일)
  - 형식: `editor/workspace.toml`(`version = 1`, `[[tabs]]`의 `id`, `file`(없을 수 있음), `modified`, `cursor`)과 탭마다 `editor/tab-{id}.sql`
  - `parse_workspace`, `render_workspace`, `load_workspace`, `save_workspace`
    - 더 높은 버전과 모르는 칸은 읽지 않는다. 오류 문구는 연결 목록과 같은 방식이다(원문 없이 줄 번호와 설명).
    - 저장은 내용 파일 → 목록 파일 순서다. 파일마다 같은 폴더의 임시 파일(`{이름}.{pid}.tmp`)에 다 쓴 뒤 이름을 바꾼다.
  - `lock_workspace`: `editor/workspace.lock`을 `File::try_lock`으로 잡는다. 다른 앱이 잡고 있으면 `LockError::Held`다. 버리면 놓는다.
  - `lib.rs`에서 내보낸다. `file.rs`의 `write_synced`를 크레이트 안에서 함께 쓰게 `pub(crate)`로 바꿨다.
- **SQL 파일 읽기·쓰기**(`crates/app/src/sql_file.rs`, 새 파일)
  - `decode`: BOM을 떼고 기억한다. `\r\n`이 있으면 CRLF로 기억하고 `\n`으로 바꾼다. UTF-8이 아니면 `OpenError::NotUtf8`
  - `encode`: 기억한 줄바꿈과 BOM으로 되돌린다. 에디터에 붙여 넣은 `\r\n`도 그 파일의 줄바꿈으로 맞춘다.
  - `read_sql_file(path, limit)`: 읽기 전에 크기를 본다. `write_sql_file`: 임시 파일에 다 쓴 뒤 이름을 바꾼다.
  - `OPEN_LIMIT_BYTES = 5 MiB`(3절)
  - 3단계 전까지는 테스트만 쓰므로 모듈에 `expect(dead_code)`를 달았다. 3단계에서 쓰기 시작하면 lint가 이 표시를 지우게 만든다.
- **큰 글 시간 재기**(`sql_editor.rs`, `#[ignore]` 테스트 `large_sql_set_value_time`)

## 2. 계획과 달라진 점

- **`render_workspace`가 `String`이 아니라 `Result<String, WorkspaceError>`를 돌려준다.** Windows 경로는 유니코드가 아닐 수 있고(짝 없는 서로게이트), 그런 경로는 TOML에 쓸 수 없다. `expect`로 패닉하는 길을 남기지 않으려고 바꿨다. 저장할 때 `WorkspaceError::Format`이 된다.
- clippy가 잡은 두 곳을 고쳤다: `map(..).unwrap_or_default()` → `map_or_else`, 테스트의 `.tmp` 비교를 확장자 비교로.

## 3. 테스트와 확인 결과

**작업 공간**: 고치기 전 `cargo test -p dadb-config workspace`

```
error[E0432]: unresolved imports `super::LockError`, `super::SavedTab`, `super::SavedWorkspace`, `super::TabId`, `super::WORKSPACE_DIR`, `super::WorkspaceError`, `super::load_workspace`, `super::lock_workspace`, `super::parse_workspace`, `super::render_workspace`, `super::save_workspace`
```

구현 뒤

```
test workspace::tests::newer_version_is_refused ... ok
test workspace::tests::untitled_tab_has_no_file_field ... ok
test workspace::tests::workspace_round_trips_tab_fields ... ok
test workspace::tests::unknown_field_is_refused ... ok
test workspace::tests::missing_workspace_is_none ... ok
test workspace::tests::lock_is_released_on_drop ... ok
test workspace::tests::second_lock_is_held ... ok
test workspace::tests::save_then_load_returns_text ... ok
test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 80 filtered out; finished in 0.03s
```

**SQL 파일**: 고치기 전 `cargo test -p dadb-app sql_file`

```
error[E0432]: unresolved imports `super::FileFormat`, `super::LineEnding`, `super::OpenError`, `super::decode`, `super::encode`, `super::read_sql_file`, `super::write_sql_file`
```

구현 뒤

```
test sql_file::tests::invalid_utf8_is_refused ... ok
test sql_file::tests::bom_is_removed_and_remembered ... ok
test sql_file::tests::lf_file_stays_lf ... ok
test sql_file::tests::crlf_is_normalized_and_remembered ... ok
test sql_file::tests::encode_restores_crlf_and_bom ... ok
test sql_file::tests::too_large_file_is_refused ... ok
test sql_file::tests::write_replaces_file_and_leaves_no_temp ... ok
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 442 filtered out; finished in 0.01s
```

**큰 글 한도**: `cargo test -p dadb-app --release -- --ignored large_sql_set_value_time --nocapture` (같은 `INSERT` 줄 반복, 한 에디터에 차례로 넣음)

```
1 MB: set_value 104.7995ms, 첫 그리기 1.7844ms
5 MB: set_value 206.6054ms, 첫 그리기 8.0712ms
10 MB: set_value 449.7455ms, 첫 그리기 20.957ms
20 MB: set_value 1.1760997s, 첫 그리기 39.0929ms
```

- 계획의 규칙(넣기와 그리기를 합쳐 300 ms 이하인 가장 큰 크기)대로 5 MB로 정했다.
- 헤드리스 테스트의 글자 그리기는 실제 글꼴 처리보다 가볍다. 실제 앱의 첫 그리기는 이보다 길 수 있다. 한도는 넣기(`set_value`) 시간이 정했고, 이 값은 헤드리스와 실제가 같은 코드다.
- 1 MB의 105 ms에는 에디터의 첫 준비가 함께 들어갔다(처음 넣은 크기다).

**전체 확인**
- `cargo fmt --all`: 바뀐 곳 없음
- `cargo clippy --workspace --all-targets -- -D warnings`: 경고 없음
- `cargo test --workspace`: `mariadb_latest_admin_statements` 하나만 실패하고 나머지는 모두 통과했다(app 444 통과·5 무시, config 88, core 177, 드라이버 통합 테스트).
  - 실패 이유: `Docker가 켜져 있어야 한다: Docker Desktop을 켜고 다시 실행한다: WaitContainer(StartupTimeout)`. 여러 테스트 컨테이너가 함께 뜨는 동안 MariaDB 컨테이너가 시간 안에 준비되지 않았다. 이 단계는 드라이버를 건드리지 않았다.
  - 그 테스트만 다시 돌리니 통과했다: `cargo test -p dadb-driver-mysql --test '*' mariadb_latest_admin_statements` → `test mariadb_latest_admin_statements ... ok`, `1 passed; 0 failed`(13.88 s)

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2·3단계는 `dadb_config::{SavedTab, SavedWorkspace, LoadedTab, TabId, load_workspace, save_workspace, lock_workspace, WorkspaceLock, LockError, WorkspaceError}`와 app `sql_file::{FileFormat, LineEnding, SqlText, OpenError, read_sql_file, write_sql_file, OPEN_LIMIT_BYTES}`를 쓴다.
- `save_workspace`는 `render_workspace` 오류(쓸 수 없는 경로)를 `WorkspaceError::Format`으로 돌려준다. 2단계 저장 실패 문구에 이 경우도 들어간다.
- 3단계에서 `sql_file`을 쓰기 시작하면 모듈의 `expect(dead_code)`와 상수의 `expect(dead_code)`를 지워야 한다(남기면 lint가 실패한다).
